using System.Numerics;

using Hex.Core.Git;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Diffs, a file's changes in a tab of their own, the whole of it as it is now with what was taken out put back in
// above what replaced it, red behind what went and green behind what came, VS Code's inline diff. What's changed and
// not staged against what git has, what's staged against the last commit, or what isn't saved against the disk. Read
// only, coloured as the file is, and opened at the change that was asked for. Alt+F5 and Shift+Alt+F5 go from one
// change to the next, in a diff or in a file with changes of git's.
internal sealed partial class DawnScene
{
    private void BuildDiffs()
    {
        git.ShowChange = (repository, path, staged) => ShowGitDiff(repository, path, staged);
        git.ShowChangeAt = (repository, path, line) => ShowGitDiff(repository, path, staged: false, line);
        git.ShowMergeConflict = (repository, path) => OpenGitMergeEditor(repository, path);
        git.Discarded += CloseChangesOf;
        commands.Add("Git/menus/changes:open", Said("diff.open_changes"), OpenChangesHere, icon: "diff");
        commands.Add("File/path", Said("diff.compare_saved"), CompareWithSaved, icon: "diff");
        commands.Add("Go/places", Said("diff.next_change"), () => GoToChange(1), "Alt+F5", "triangle-down", UIKeyUse.BoundWhileTyping);
        commands.Add("Go/places", Said("diff.previous_change"), () => GoToChange(-1), "Shift+Alt+F5", "triangle-up", UIKeyUse.BoundWhileTyping);
    }

    /// <summary>The changes of the file on screen that aren't staged, in a diff.</summary>
    private void OpenChangesHere()
    {
        if (document.Path is not { } path || git.RepositoryFor(path) is not { } repository)
        {
            Say(Said("diff.not_in_git"));
            return;
        }

        ShowGitDiff(repository, path, staged: false, code.Document.Caret.Line);
    }

    /// <summary>
    /// A file's changes of git's in a diff, the ones not staged (against the index, with the editor's text when the file's
    /// open) or the staged ones (the index against the last commit). <paramref name="line"/> is a line of the file as it
    /// is now to open the diff at, -1 for the first change.
    /// </summary>
    private void ShowGitDiff(GitRepository repository, string path, bool staged, int line = -1)
    {
        // A file a merge left conflicts in is settled in the file itself, the way VS Code opens it from Merge Changes,
        // its blocks lit and their lenses there to click, rather than a diff of it nobody can settle anything in
        if (!staged && git.StateOf(path).Change == GitChange.Conflicted && File.Exists(path))
        {
            OpenConflicted(path);
            return;
        }

        string? editorText = staged ? null : documents.Find(open => open.Path is { } openPath && open.Picture is null && PlatformPaths.Same(openPath, path))?.Editor.Text;
        InBackground("git diff", () =>
        {
            string before = (staged ? repository.AtCommit(path, "HEAD") : repository.Staged(path)) ?? string.Empty;
            string after = staged ? repository.Staged(path) ?? string.Empty : editorText ?? (File.Exists(path) ? File.ReadAllText(path) : string.Empty);
            return GitDiffText.Of(before, after);
        }, diff => OpenDiff(path, staged ? "staged" : "changes", Said(staged ? "diff.title_staged" : "diff.title", ("name", Path.GetFileName(path))), diff, line));
    }

    /// <summary>
    /// The diffs of what isn't staged in some files closed, their changes were thrown away and there's nothing left in
    /// them. One left open said the changes were still there. The tab that was on screen stays on screen when it isn't one.
    /// </summary>
    private void CloseChangesOf(string[] paths)
    {
        HexDocument was = document;
        List<HexDocument> stale = [.. documents.Where(open => open.DiffOf is { } of && open.DiffKind == "changes" && paths.Any(path => PlatformPaths.Same(path, of)))];
        foreach (HexDocument diff in stale)
            CloseDocument(diff);

        if (stale.Count > 0 && !stale.Contains(was) && documents.Contains(was))
            Show(was);
    }

    /// <summary>What isn't saved of the file on screen against what's on the disk, in a diff.</summary>
    private void CompareWithSaved()
    {
        if (document.Path is not { } path || !document.IsText || document.Picture is not null || document.DiffOf is not null)
            return;

        string disk;
        try
        {
            disk = File.Exists(path) ? File.ReadAllText(path) : string.Empty;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Say(Said("diff.unreadable", ("name", Path.GetFileName(path)), ("reason", e.Message)), error: true);
            return;
        }

        OpenDiff(path, "saved", Said("diff.title_saved", ("name", Path.GetFileName(path))), GitDiffText.Of(disk, code.Text), code.Document.Caret.Line);
    }

    /// <summary>Opens a diff in its tab, the one it had already if it's open (made again), at a line of the file as it is now.</summary>
    private void OpenDiff(string path, string kind, string title, GitDiffText diff, int line)
    {
        if (diff.Runs.Count == 0)
        {
            Say(Said("diff.no_changes", ("name", Path.GetFileName(path))));
            return;
        }

        HexDocument? shown = documents.Find(open => open.DiffOf is { } of && PlatformPaths.Same(of, path) && open.DiffKind == kind);
        if (shown is null)
        {
            shown = new HexDocument(title, stage.CreateModule(), new HexDiffCodeEditor { Fill = UIFill.Both })
            {
                IsText = true,
                DiffOf = path,
                DiffKind = kind,
                FallbackDirectory = Path.GetDirectoryName(path) ?? browseDirectory
            };
            shown.Module.Interactive = false;
            PrepareEditor(shown);
            documents.Add(shown);
        }

        shown.Name = title;
        shown.Editor.ReadOnly = true;
        shown.Editor.CheckSyntax = false;
        shown.Editor.Highlighter = CodeLanguages.ForFile(path);
        SetCode(shown, diff.Text, fresh: true);
        shown.SavedCode = shown.Editor.Text;
        shown.DiffChanges = diff.Changes;

        // Two columns of numbers, the old version's and the new one's, a line taken out numbered only in the first
        shown.Editor.DiffLineNumbers = diff.Numbers();

        Vector4 gone = ErrorColor with { W = 0.18f }, came = (compositor.Skin?.Palette.Success ?? new Vector4(0.36f, 0.85f, 0.45f, 1.0f)) with { W = 0.16f };
        shown.Editor.LineHighlights = [.. diff.Runs.Select(run => new UICodeLineHighlight(run.Line, run.Count, run.Added ? came : gone))];
        shown.Editor.LineChanges = [.. diff.Runs.Select(run => new UICodeLineChange(run.Line, run.Count, run.Added ? UILineChangeKind.Added : UILineChangeKind.Removed))];

        // The words that changed stronger over the lines they changed in, a number changed is the number and not the line
        Vector4 goneWord = gone with { W = 0.38f }, cameWord = came with { W = 0.34f };
        shown.Editor.RangeHighlights = [.. diff.Words.Select(word => new UICodeRangeHighlight(word.Line, word.Column, word.Length, word.Added ? cameWord : goneWord))];

        // Opened from the Source Control side it stays on that side, going to a tab put the side back to the one of its kind
        HexSide was = Side;
        Show(shown);
        if (was == HexSide.SourceControl)
            Side = was;
        tabsDirty = true;

        // At the change the line asked about is in or nearest after it, the first change when there's no line
        int at = line >= 0 && diff.NewLines.Length > 0 ? diff.NewLines[Math.Clamp(line, 0, diff.NewLines.Length - 1)] : diff.Changes[0];
        if (line >= 0)
        {
            int change = diff.Changes.FirstOrDefault(start => start >= at - 1, -1);
            if (change >= 0 && change - at <= 1)
                at = change;
        }
        code.GoTo(at, 0);
        Say(Said("diff.shown", ("name", Path.GetFileName(path)), ("count", HexText.Count("change", diff.Changes.Count))));
    }

    /// <summary>The caret to the next change or the one before, a diff's or git's in a file.</summary>
    private void GoToChange(int direction)
    {
        IEnumerable<int> starts = document.DiffOf is not null ? document.DiffChanges
            : conflicts.Count > 0 && conflictsFor.Of == document ? conflicts.Select(conflict => conflict.Start)
            : git.HunksOf(document).Select(hunk => hunk.NewStart);
        int caret = code.Document.Caret.Line;
        int? next = direction > 0
            ? starts.Where(start => start > caret).Cast<int?>().FirstOrDefault()
            : starts.Where(start => start < caret).Cast<int?>().LastOrDefault();

        if (next is { } line)
            code.GoTo(line, 0);
        else
            Say(Said(direction > 0 ? "diff.last_change" : "diff.first_change"));
    }
}

/// <summary>
/// Diff-tab code editor that paints subtle <c>+</c>/<c>-</c> glyphs in the left gutter column beside added and removed
/// lines so diffs remain distinguishable without relying on green/red colour alone.
/// </summary>
internal sealed class HexDiffCodeEditor : CodeEditor
{
    protected override void Paint(UIDrawList list)
    {
        base.Paint(list);
        if (!LineNumbers || LineChanges.Count == 0 || Document.LineCount == 0)
            return;

        UISkin skin = list.Skin;
        float codeScale = TextScale > 0.0f ? TextScale : skin.TextScale;
        float gutterScale = MostGutterScale > 0.0f ? MathF.Min(codeScale, MostGutterScale) : codeScale;
        UIFont font = Font ?? skin.Font;
        float lineHeight = font.LineHeight * gutterScale;
        UIRect content = Bounds.Shrink(Padding);
        float glyphX = content.Min.X + 1.0f;
        float glyphSide = MathF.Round(lineHeight * 0.65f);
        Vector4 addedColor = skin.Palette.Success with { W = 0.9f };
        Vector4 removedColor = skin.ErrorColor with { W = 0.9f };
        float plusWidth = font.Measure("+", gutterScale, markup: false).X;
        float minusWidth = font.Measure("-", gutterScale, markup: false).X;

        list.PushClip(content);
        list.PushFont(font);
        foreach (UICodeLineChange change in LineChanges)
        {
            if (change.Kind is not (UILineChangeKind.Added or UILineChangeKind.Removed))
                continue;
            bool added = change.Kind == UILineChangeKind.Added;
            string mark = added ? "+" : "-";
            Vector4 color = added ? addedColor : removedColor;
            float markX = MathF.Round(glyphX + (glyphSide - (added ? plusWidth : minusWidth)) * 0.5f);
            int end = Math.Min(Document.LineCount, change.Line + change.Count);
            for (int line = Math.Max(0, change.Line); line < end; line++)
            {
                float middleY = PlaceOf(new UITextPosition(line, 0)).Y;
                if (middleY + lineHeight < content.Min.Y || middleY - lineHeight > content.Max.Y)
                    continue;
                list.Text(mark, new Vector2(markX, middleY + lineHeight * 0.5f), gutterScale, color, markup: false);
            }
        }
        list.PopFont();
        list.PopClip();
    }
}
