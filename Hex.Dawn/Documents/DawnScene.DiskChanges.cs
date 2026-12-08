using System.Text;
using Horizon.UI.Components;

namespace Hex.Dawn;

// A file that's open being written by something else. The explorer's watcher only heard about files made and deleted,
// so a file changed under Hex (the game writing its options, git, Syncthing bringing the other machine's edit over) kept
// what Hex had read, and saving it put the old text back over the new without anybody seeing it go. Now a file with
// nothing changed in Hex is read again quietly, one step of its undo, and one with changes asks with a card. Saving
// over a file that changed on the disk since Hex last read it asks first, whether or not the watcher heard.
internal sealed partial class DawnScene
{
    private readonly HexDiskWatch disk = new();
    private readonly List<string> openWatchedPaths = [];
    private readonly Dictionary<HexDocument, UINotification> diskChangeCards = [];

    // Where the disk's side of a file is put for comparing it with Hex's
    private static string CompareFolder { get; } = Path.Combine(Path.GetTempPath(), "Hex", "on the disk");

    /// <summary>The open files with a file of their own watched, after a file is opened, closed or saved somewhere.</summary>
    private void WatchOpenFiles()
    {
        openWatchedPaths.Clear();
        for (int i = 0; i < documents.Count; i++)
        {
            if (documents[i].Path is { } path)
                openWatchedPaths.Add(path);
        }
        disk.Watch(openWatchedPaths);
    }

    /// <summary>What the watch says changed on the disk, acted on. Nothing most ticks.</summary>
    private void UpdateDiskChanges()
    {
        IReadOnlyList<string> changed = disk.Settled();
        for (int i = 0; i < changed.Count; i++)
            DiskChanged(changed[i]);

        if (disk.TryNextSettleSeconds(out float wait))
            Engine.WindowManager.RequestTickIn(wait);
    }

    private void DiskChanged(string path)
    {
        HexDocument? open = documents.Find(other => other.Path is not null && Path.GetFullPath(other.Path).Equals(path, PlatformPaths.Comparison));
        if (open is null)
            return;

        // A picture isn't text to read again, the tab keeps the picture it opened with
        if (open.Picture is not null)
            return;

        if (IsLinkLiveSaveInFlight(open))
        {
            disk.Again(path);
            return;
        }
        if (!File.Exists(path))
        {
            if (open.DiskText is not null)
            {
                open.DiskText = null;
                Notify(Said("disk_changes.deleted", ("name", Path.GetFileName(path))));
            }
            return;
        }

        string? text = ReadNow(path);
        if (text is null)
        {
            disk.Again(path);
            return;
        }

        // Hex's own save, or a write that left it as it was
        if (open.DiskText is { } known && MatchesDisk(text, known))
            return;

        if (TryLinkLiveApplyObservedDiskChange(open, path, text))
            return;

        DiskChangedText(open, text);
    }

    private void DiskChangedText(HexDocument open, string text)
    {
        if (!HasChanges(open))
        {
            if (TakeFromDisk(open, text))
            {
                bool hotReloadOwned = open.Path is { Length: > 0 } reloadedPath
                    && (horizonPreview is { IsSessionActive: true } && horizonPreview.OwnsHotReloadSourceFile(reloadedPath)
                        || debugger.OwnsHotReloadFile(reloadedPath));
                if (hotReloadOwned)
                    Context.Notices.Note(Said("disk_changes.read_again", ("name", open.Name)));
                else
                    Say(Said("disk_changes.read_again", ("name", open.Name)));
            }
            return;
        }

        AskAboutDisk(open, text);
    }

    /// <summary>A file's text off the disk as it is, null when it can't be read just now (somebody is writing it).</summary>
    private static string? ReadNow(string path)
    {
        try
        {
            return ReadTextAndEncoding(path).Text;
        }
        catch (IOException)
        {
            return null;
        }
        catch (UnauthorizedAccessException)
        {
            return null;
        }
    }

    internal static (string Text, Encoding Encoding) ReadTextAndEncoding(string path)
    {
        byte[] bytes;
        using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        {
            using var buffer = new MemoryStream(stream.Length is > 0 and < int.MaxValue ? (int)stream.Length : 0);
            stream.CopyTo(buffer);
            bytes = buffer.ToArray();
        }
        return DecodeText(bytes);
    }

    internal static (string Text, Encoding Encoding) DecodeText(byte[] bytes)
    {
        if (bytes is [0x00, 0x00, 0xFE, 0xFF, ..])
            return DecodeWithBom(bytes, 4, new UTF32Encoding(true, true, true), new UTF32Encoding(true, true, false));
        if (bytes is [0xFF, 0xFE, 0x00, 0x00, ..])
            return DecodeWithBom(bytes, 4, new UTF32Encoding(false, true, true), new UTF32Encoding(false, true, false));
        if (bytes is [0xFF, 0xFE, ..])
            return DecodeWithBom(bytes, 2, new UnicodeEncoding(false, true, true), new UnicodeEncoding(false, true, false));
        if (bytes is [0xFE, 0xFF, ..])
            return DecodeWithBom(bytes, 2, new UnicodeEncoding(true, true, true), new UnicodeEncoding(true, true, false));
        if (bytes is [0xEF, 0xBB, 0xBF, ..])
            return DecodeWithBom(bytes, 3, new UTF8Encoding(true, true), new UTF8Encoding(true, false));

        try
        {
            return (new UTF8Encoding(false, true).GetString(bytes), new UTF8Encoding(false, true));
        }
        catch (DecoderFallbackException)
        {
            return (Encoding.Latin1.GetString(bytes), Encoding.Latin1);
        }
    }

    private static (string Text, Encoding Encoding) DecodeWithBom(byte[] bytes, int bomLength, Encoding strict, Encoding lenient)
    {
        try
        {
            return (strict.GetString(bytes, bomLength, bytes.Length - bomLength), strict);
        }
        catch (DecoderFallbackException)
        {
            return (lenient.GetString(bytes, bomLength, bytes.Length - bomLength), lenient);
        }
    }

    private static Encoding ReadEncodingOf(string path)
    {
        try
        {
            return ReadTextAndEncoding(path).Encoding;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return Hex.Core.DocumentFile.EncodingOf(path);
        }
    }

    internal static bool MatchesDisk(string? onDisk, string known) =>
        onDisk is not null && (onDisk == known || (onDisk.Contains('\0') && onDisk.Replace('\0', NOTHING_SHOWN) == known));

    /// <summary>
    /// Whether a document has anything in it that isn't in its file. Its text is compared line by line where it is, the
    /// backups asked it of every changed file every few seconds and joined the whole of each to ask.
    /// </summary>
    internal static bool HasChanges(HexDocument open) => open.IsText
        ? !open.Editor.Document.TextEquals(open.SavedCode) || open.CrLf != open.SavedCrLf
        : open.Modified || open.CodeEdited || open.GenerateCode() != open.SavedCode;

    /// <summary>A document made what its file says on the disk, as a step of its undo, the caret kept where it can be.</summary>
    private bool TakeFromDisk(HexDocument open, string text)
    {
        if (open.IsText)
        {
            SetCode(open, text, fresh: false);
            open.SavedCode = open.Editor.Text;
        }
        else
        {
            var (success, message) = open.Load(text.Replace("\r\n", "\n"), open.Path, keepHistory: true);
            if (!success)
            {
                Say(Said("disk_changes.does_not_build", ("name", open.Name), ("message", message)), error: true);
                // Keep the last accepted disk snapshot so saving still asks before overwriting
                // the external edit that could not be loaded.
                return false;
            }

            open.SavedCode = open.GenerateCode();
            open.CodeEdited = false;
            SetCode(open, open.SavedCode, fresh: false);
        }

        open.CrLf = open.SavedCrLf = text.Contains("\r\n", StringComparison.Ordinal);
        open.DiskText = text;
        open.DiskEncoding = ReadEncodingOf(open.Path!);
        open.Modified = false;
        if (diskChangeCards.Remove(open, out UINotification? prior) && !prior.Closed)
            prior.Close();
        tabsDirty = true;
        if (open == document)
            treeDirty = inspectorDirty = codeDirty = true;
        return true;
    }

    /// <summary>A file with changes in Hex that changed on the disk too, a card that stays until it's answered.</summary>
    private void AskAboutDisk(HexDocument open, string text)
    {
        string name = Path.GetFileName(open.Path!);
        string message = Said("disk_changes.changed_both", ("name", name));
        Note(message, error: false);

        if (diskChangeCards.Remove(open, out UINotification? prior) && !prior.Closed)
            prior.Close();

        UINotification? card = null;
        card = toasts.Show(message, "warning", null, 0.0f,
            (Said("disk_changes.take_disks"), () =>
            {
                card?.Close();
                diskChangeCards.Remove(open);
                if (documents.Contains(open) && open.Path is { } path && ReadNow(path) is { } now)
                    TakeFromDisk(open, now);
            }),
            (Said("disk_changes.keep_mine"), () =>
            {
                // Saving then writes over the disk's without asking again, that's what was said
                card?.Close();
                diskChangeCards.Remove(open);
                if (open.Path is { } path)
                    open.DiskText = ReadNow(path) ?? text;
            }),
            (Said("disk_changes.compare"), () => CompareWithDisk(open)));
        diskChangeCards[open] = card;
    }

    /// <summary>What the disk has for a file opened next to it, to look at the two.</summary>
    private void CompareWithDisk(HexDocument open)
    {
        if (open.Path is not { } path || ReadNow(path) is not { } text)
            return;

        Directory.CreateDirectory(CompareFolder);
        string copy = Path.Combine(CompareFolder, $"{Path.GetFileNameWithoutExtension(path)}.on-disk{Path.GetExtension(path)}");
        File.WriteAllText(copy, text);

        // A copy opened before is read again rather than opened twice, and goes next to the file, mine on the left
        HexDocument? copied = documents.Find(other => other.Path is not null && PlatformPaths.Same(other.Path, copy));
        if (copied is not null)
        {
            if (!TakeFromDisk(copied, text))
                return;
        }
        else
        {
            OpenText(copy, text, show: false);
            copied = documents.Find(other => other.Path is not null && PlatformPaths.Same(other.Path, copy));
        }

        if (documents.Contains(open))
            Show(open);
        if (copied is not null)
            OpenToSide(copied);
        Say(Said("disk_changes.compared", ("name", open.Name), ("copy", Path.GetFileName(copy))));
    }

    /// <summary>
    /// Whether saving to a path would write over something written there since Hex last read the file, and if so the
    /// question asked. True when it's fine to go on.
    /// </summary>
    private bool SafeToSave(string path, Action? retrySave = null)
    {
        if (document.DiskText is not { } known || document.Path is not { } own
            || !(PlatformPaths.Same(own, path) || IsRedirectedEditorLayoutSave(own, path))
            || !File.Exists(path) || ReadNow(path) is not { } now || MatchesDisk(now, known))
            return true;

        HexDocument saving = document;
        UIDialog.Show(chrome, Said("disk_changes.save_title"), Said("disk_changes.save_text", ("name", Path.GetFileName(path))),
            new DialogChoice(Said("disk_changes.save_over"), () =>
            {
                if (!documents.Contains(saving))
                    return;
                saving.DiskText = ReadNow(path) ?? now;
                Show(saving);
                if (retrySave is not null)
                    retrySave();
                else
                    SaveTo(path);
            }),
            new DialogChoice(Said("disk_changes.take_disks"), () =>
            {
                if (documents.Contains(saving) && ReadNow(path) is { } latest)
                    TakeFromDisk(saving, latest);
            }),
            new DialogChoice(Said("keys.leave_it")));
        return false;
    }

    private bool IsRedirectedEditorLayoutSave(string own, string target) =>
        SameDirectory(own, EDITOR_LAYOUT)
        && Path.GetDirectoryName(Path.GetFullPath(target)) is { } folder
        && PlatformPaths.Same(folder, Path.GetFullPath(options.Workspace))
        && Path.GetFileName(target).EndsWith("_edited.hor", PlatformPaths.Comparison);
}
