using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Saving, Save As, closing documents and handling modal file dialogs.
internal sealed partial class DawnScene
{
    private void Save()
    {
        if (document.Merge is not null)
        {
            // A Link conflict is saved by saving it, any other merge by its own button
            if (document.Merge.Session.LinkDevice is not null)
                CompleteMergeEditor(document);
            else
                Say("Use Save merged file to write the result.");
            return;
        }
        // A picture or a diff is looked at, there's nothing of Hex's in it to write
        if (document.Picture is not null || document.DiffOf is not null || document.Editor.ReadOnly)
            return;

        // A file of code that has had #define layout typed into it is a layout the next time it is opened, which it is
        // told before it is saved that way
        if (document.IsText && document.Path is { } typed && !layoutWarned.Contains(typed)
            && Horizon.HIDL.Preprocessing.HIDLPreprocessor.IsLayout(document.Editor.Text)
            && !Horizon.HIDL.Preprocessing.HIDLPreprocessor.IsLayout(document.SavedCode))
        {
            HexDocument warned = document;
            UIDialog.Show(chrome, Said("documents.layout_title"), LayoutWarning(Path.GetFileName(typed)),
                new DialogChoice(Said("documents.save_it"), () =>
                {
                    layoutWarned.Add(typed);
                    if (documents.Contains(warned))
                    {
                        Show(warned);
                        Save();
                    }
                }),
                new DialogChoice(Said("keys.leave_it")));
            return;
        }

        // Back to where it came from, unless it has been given another name since. That is saving a copy
        if (document.Path is { } known && Path.GetFileNameWithoutExtension(known) == document.Name)
            SaveTo(known);
        else if (document.Path is null && !options.SelfTest)
            SaveAs();
        else
            SaveTo(Path.Combine(document.Path is { } copyOf ? Path.GetDirectoryName(Path.GetFullPath(copyOf))! : browseDirectory, document.Name + ".hor"));
    }

    /// <summary>
    /// Ctrl+S, the file on screen formatted by its server first when format on save is on and it has one that formats,
    /// then saved, VS Code's editor.formatOnSave. A file with no such server is saved straight away. The rest of saving
    /// (Save All, closing, quitting) has to be done there and then and saves as it is.
    /// </summary>
    private void SaveFormatted()
    {
        HexDocument saving = document;
        if (saving.Editor.ReadOnly) return;
        if (!settings.FormatOnSave || !saving.IsText || saving.Path is null)
        {
            Save();
            return;
        }

        bool asked = languages.FormatThen(saving, () =>
        {
            // The answer took a moment, by now another file may be on screen or this one closed
            if (!documents.Contains(saving))
                return;

            HexDocument was = document;
            if (was != saving)
                Show(saving);
            Save();
            if (was != saving && documents.Contains(was))
                Show(was);
        });
        if (!asked)
            Save();
    }

    private void SaveAs()
    {
        if (document.Editor.ReadOnly) return;
        // A file of code keeps its own name and kind, a layout is a .hor. A D file was offered as app.hor and saved so
        HexDocument saved = document;
        string? kind = saved.IsText && saved.Path is { } own && Path.GetExtension(own) is { Length: > 0 } extension ? extension : null;
        string fileName = kind is not null ? Path.GetFileName(saved.Path!) : saved.Name + ".hor";
        if (options.SelfTest)
        {
            SaveTo(Path.Combine(browseDirectory, fileName));
            return;
        }

        string directory = saved.Path is { } known ? Path.GetDirectoryName(Path.GetFullPath(known))! : browseDirectory;
        Task<string?> asked = kind is not null
            ? HexDialogs.SaveFile(directory, fileName, [(Said("dialogs.files_of_kind", ("kind", kind)), "*" + kind)], DialogHost)
            : HexDialogs.Save(directory, fileName, DialogHost);

        Ask(asked, path =>
        {
            // The dialog was open for a while, the layout it was about may not be the one on screen any more
            if (!documents.Contains(saved))
                return;

            Show(saved);
            string targetName = Path.GetFileNameWithoutExtension(path);
            if (SaveTo(path, targetName))
                browseDirectory = Path.GetDirectoryName(Path.GetFullPath(saved.Path ?? path)) ?? browseDirectory;
        });
    }

    /// <summary>Helper to show a dialog of Windows and do something with the file that is picked in it, one at a time.</summary>
    private void Ask(Task<string?> asked, Action<string> picked)
    {
        if (dialog is not null)
        {
            Say(Said("documents.dialog_open"), error: true);
            return;
        }

        dialog = asked;
        dialogPicked = picked;
    }

    private void UpdateDialog()
    {
        if (dialog is not { IsCompleted: true } answered)
            return;

        Action<string>? picked = dialogPicked;
        dialog = null;
        dialogPicked = null;

        if (answered.IsFaulted)
            Say(Said("documents.dialog_failed", ("message", answered.Exception?.InnerException?.Message ?? "")), error: true);
        // A dialog that was cancelled picked nothing, its Result would throw
        else if (answered.IsCompletedSuccessfully && answered.Result is { } path)
            picked?.Invoke(path);
    }

    private bool SaveTo(string path, string? targetName = null)
    {
        if (document.Editor.ReadOnly) return false;
        if (LinkLiveTrySave(document, path)) return true;

        string? oldPath = document.Path;
        string oldName = document.Name;

        // Saving the editor over itself with something broken would be the end of it, that is only ever saved as a copy
        if (SameDirectory(path, EDITOR_LAYOUT))
            path = Path.Combine(Path.GetFullPath(options.Workspace), (targetName ?? oldName) + "_edited.hor");

        // Something else wrote the file since Hex read it, that isn't written over without asking
        Action? retry = targetName is not null ? () => SaveTo(path, targetName) : null;
        if (!SafeToSave(path, retry))
            return false;

        try
        {
            if (targetName is not null && !document.IsText)
                document.Name = targetName;

            // The code typed into a layout by hand goes into it first, what is saved is the layout. Code that doesn't
            // build is saved as it was typed, what somebody typed never goes for a save
            if (document.CodeEdited)
                ApplyCode();

            // A file of code tidied first, one step to undo, the auto save leaves it be (see DawnScene.Conveniences)
            // A notebook's cells written into its JSON first, and the JSON left as Jupyter would write it
            FlushNotebook(document);
            if (document.IsText && !savingQuietly && !IsNotebook(document) && Tidied(document.Editor.Text) is { } tidy)
                document.Editor.Document.Replace(tidy);

            string written = document.CodeEdited ? document.Editor.Text : document.GenerateCode();
            SayTurnedDown(document);

            // Nothing changed since the file was read is the file as it is, the same bytes and not the text written out again
            // (a mark at the start, line endings that are a mix of both)
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(path))!);
            string onDisk = Hex.Core.DocumentFile.WithLineEndings(written, document.DiskText, document.CrLf, document.SavedCrLf);
            if (Untouched(document, path, written))
                onDisk = document.DiskText!;
            else if (!Hex.Core.DocumentFile.Write(path, onDisk, document.DiskEncoding, () => SafeToSave(path, retry)))
            {
                document.Name = oldName;
                return false;
            }
            UILayout.Forget(path);

            document.Path = path;
            if (targetName is not null)
            {
                document.Name = targetName;
                nameBox.Text = targetName;
            }
            document.DiskText = onDisk;
            document.SavedCode = written;
            document.SavedCrLf = document.CrLf;
            codeEditing.ForgetVocabulary();
            document.Modified = false;

            // Its templates are looked for next to it, which may be somewhere else now
            document.RefreshPreviews();
            tabsDirty = treeDirty = true;
            Remember(path);
            WatchOpenFiles();
            documentSaved?.Invoke(document);
            DropSavedBackup(document, oldPath, oldName);
            extensions.Raise("on_save", new StringValue(Path.GetFullPath(path)));

            Console.WriteLine($"[Hex] Saved '{path}'.");
            if (!savingQuietly)
                Say(Said("documents.saved", ("path", path)));
            SavedEffects();
            return true;
        }
        catch (Exception e)
        {
            document.Name = oldName;
            Notify(Said("documents.save_failed", ("path", path), ("error", e.Message)), error: true, (Said("documents.save_as_button"), SaveAs));
            return false;
        }
    }

    private void Close()
    {
        if (document.Merge is not null)
        {
            CancelMergeEditor(document);
            return;
        }
        FlushNotebook(document);
        // A scratchpad is saved or thrown out without asking
        if (ClosedScratchpad())
            return;

        // The code on screen is the newest word on whether there is anything to lose
        if (document.Modified || document.CodeEdited || document.GenerateCode() != document.SavedCode)
        {
            HexDocument closing = document;
            UIDialog.ShowSheet(chrome, Said("documents.unsaved_title"), Said("documents.unsaved_text", ("name", closing.Name)),
                new DialogChoice(Said("documents.save"), () =>
                {
                    Save();

                    // Saved on the spot it can go. Waiting on a dialog of Windows it stays until that is answered
                    if (document == closing && !document.Modified && document.GenerateCode() == document.SavedCode) CloseNow();
                }),
                new DialogChoice(Said("documents.dont_save"), () => { if (document == closing) CloseNow(); }, Risky: true),
                new DialogChoice(Said("keys.leave_it")));
            return;
        }

        CloseNow();
    }

    private void CloseNow()
    {
        RememberClosed(document);
        stage.Highlighted = null;
        stage.Highlights = [];

        stage.RemoveModule(document.Module);
        documents.Remove(document);
        documentClosed?.Invoke(document);
        ForgetExtensionViews(document);
        DropBackup(document);
        if (designer is not null)
            designer.RecordPending = false;
        ForgetClosed(document);

        if (documents.Count > 0)
        {
            Show(documents[^1]);
            return;
        }

        // The last tab gone is the welcome again, the same as Hex starting with nothing open, not a blank layout in the
        // designer. Hex is a code editor before it's anything else
        Show(NewDocument());
        startedWith = document;
    }
}
