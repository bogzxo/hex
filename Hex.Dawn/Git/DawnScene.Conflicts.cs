using System.Numerics;

using Hex.Core.Git;
using Horizon.Rendering;

namespace Hex.Dawn;

// Merge conflicts, the blocks a merge leaves for somebody to decide. What's current (ours) is lit in one colour and
// what's incoming (theirs) in another, the markers dimmed, and the first marker of each has VS Code's lenses after it to
// click, Accept Current, Accept Incoming, Accept Both. Alt+1 keeps the current side, Alt+2 the incoming, Alt+3 both, for
// the conflict the caret is in (or the next one after it), one step to undo each, from the right click as well. Alt+F5
// goes from one conflict to the next. Once the last of a file is settled a card offers to stage it.
internal sealed partial class DawnScene
{
    // The conflicts of the file on screen, and the version of its text they were found in
    private List<GitConflict> conflicts = [];
    private (HexDocument? Of, int Version) conflictsFor = (null, -1);
    private Panel? gitConflictBanner;
    private const float GIT_CONFLICT_BANNER_HEIGHT = 32.0f;

    // When the text last changed, to look again once the typing stops
    private const long CONFLICTS_SETTLE_MS = 300;
    private int conflictsSeenVersion = -1;
    private long conflictsChangedAt;

    // How many were said last and of which file, said again only when that changes and not on every relight
    private (HexDocument? Of, int Count) conflictsSaid = (null, 0);

    // The card offering to stage a file once its last conflict is settled, one at a time
    private UINotification? settledCard;

    // The three Accept commands of the Git menu, greyed out in a file with no conflicts
    private readonly List<MenuItem> acceptCommands = [];

    private void BuildConflicts()
    {
        // Greyed out in a file with none, and the key does nothing there either (the menu's greying doesn't reach the keys)
        acceptCommands.Add(commands.Add("Git/conflicts", Said("conflicts.accept_current"), () => SettleIfAny(GitConflictPick.Current), "Alt+1", "arrow-up", UIKeyUse.BoundWhileTyping));
        acceptCommands.Add(commands.Add("Git/conflicts", Said("conflicts.accept_incoming"), () => SettleIfAny(GitConflictPick.Incoming), "Alt+2", "arrow-down", UIKeyUse.BoundWhileTyping));
        acceptCommands.Add(commands.Add("Git/conflicts", Said("conflicts.accept_both"), () => SettleIfAny(GitConflictPick.Both), "Alt+3", "arrow-both", UIKeyUse.BoundWhileTyping));
        foreach (MenuItem accept in acceptCommands)
            accept.IsEnabled = accept.IsVisible = HasConflicts;
    }

    /// <summary>Whether the file on screen has conflicts to settle, as they were last looked for.</summary>
    private bool HasConflicts() => conflicts.Count > 0 && conflictsFor.Of == document;

    private void SettleIfAny(GitConflictPick pick)
    {
        // Looked at again first, a Ctrl+Z a moment ago has the conflict back before the typing pause would notice
        UpdateConflicts(now: true);
        if (HasConflicts())
            SettleConflict(pick);
    }

    /// <summary>Every tick, the file on screen looked through for conflicts again when its text changed, and lit.</summary>
    private void UpdateConflicts(bool now = false)
    {
        if (conflictsFor == (document, code.Document.Version))
            return;

        // Looked for once the typing stops for a moment, a file just shown at once. Looking every key was a good part of a
        // millisecond a key in a big file
        long time = System.Environment.TickCount64;
        if (!now && conflictsFor.Of == document && code.Document.Version != conflictsSeenVersion)
        {
            conflictsSeenVersion = code.Document.Version;
            conflictsChangedAt = time;
            return;
        }
        if (!now && conflictsFor.Of == document && time - conflictsChangedAt < CONFLICTS_SETTLE_MS)
            return;

        bool had = conflicts.Count > 0 && conflictsFor.Of == document;
        conflictsFor = (document, code.Document.Version);

        // Most files have none, which costs a look at the start of each line and nothing put together (the whole text as one
        // string every key was what made typing in a big file slow before)
        if (!document.IsText || document.Merge is not null || document.DiffOf is not null || document.Picture is not null || !HasConflictMarker())
        {
            conflicts = [];
            ShowGitConflictBanner(false);
            if (had)
                LightConflicts();
            return;
        }

        conflicts = GitConflicts.Find(SplitLines(code.Text));
        ShowGitConflictBanner(conflicts.Count > 0);
        LightConflicts();
    }

    private static string[] SplitLines(string text)
    {
        ReadOnlySpan<char> span = text.AsSpan();
        int count = 1;
        for (int i = 0; i < span.Length; i++)
        {
            if (span[i] == '\n')
                count++;
        }

        var lines = new string[count];
        int index = 0;
        int pos = 0;
        while (index < count)
        {
            int nl = span[pos..].IndexOf('\n');
            ReadOnlySpan<char> line;
            if (nl < 0)
            {
                line = span[pos..];
                pos = span.Length;
            }
            else
            {
                line = span.Slice(pos, nl);
                if (line.Length > 0 && line[^1] == '\r')
                    line = line[..^1];
                pos += nl + 1;
            }

            lines[index++] = line.IsEmpty ? string.Empty : line.ToString();
        }

        return lines;
    }

    private void ShowGitConflictBanner(bool show)
    {
        if ((gitConflictBanner?.Visible ?? false) == show)
            return;

        if (show && gitConflictBanner is null)
        {
            gitConflictBanner = codeScroll.Add(new Panel
            {
                Anchor = Origin.Top,
                Pivot = Origin.Top,
                Fill = UIFill.Horizontal,
                Size = new Vector2(0, GIT_CONFLICT_BANNER_HEIGHT),
                Position = new Vector2(0, GIT_CONFLICT_BANNER_HEIGHT),
                Padding = new UIEdges(10, 2, 10, 2),
            });
            var row = gitConflictBanner.Add(new StackPanel { Direction = UIDirection.Horizontal, Spacing = 14, Fill = UIFill.Both });
            row.Add(new Label { Text = "This file has merge conflicts", TextScale = 0.13f, Align = Origin.Left });
            row.Add(new Button
            {
                Label = "Open merge editor",
                Tooltip = "Open merge editor",
                LabelScale = 0.13f,
                OnPressed = OpenMarkedMergeEditor,
            });
        }

        if (gitConflictBanner is { } banner)
        {
            banner.Visible = show;
            banner.Color = WarningColor with { W = 0.14f };
        }
        codeScroll.Padding = new UIEdges(0, show ? GIT_CONFLICT_BANNER_HEIGHT : 0, 0, 0);
    }

    private bool HasConflictMarker()
    {
        for (int i = 0; i < code.Document.LineCount; i++)
        {
            if (code.Document.LineAt(i).StartsWith("<<<<<<<", StringComparison.Ordinal))
                return true;
        }

        return false;
    }

    // The colours behind each side and the markers, and the first marker's note of what does what
    private void LightConflicts()
    {
        Vector4 current = (compositor.Skin?.Palette.Link ?? new Vector4(0.4f, 0.6f, 1.0f, 1.0f)) with { W = 0.2f };
        Vector4 incoming = (compositor.Skin?.Palette.Success ?? new Vector4(0.36f, 0.85f, 0.45f, 1.0f)) with { W = 0.16f };
        Vector4 marker = DimColor with { W = 0.18f };

        var lit = new List<UICodeLineHighlight>();
        var lenses = new List<UICodeLens>();
        string[] actions = [Said("conflicts.lens_current"), Said("conflicts.lens_incoming"), Said("conflicts.lens_both"), "Open merge editor"];
        foreach (GitConflict conflict in conflicts)
        {
            lit.Add(new UICodeLineHighlight(conflict.Start, 1, marker));
            lit.Add(new UICodeLineHighlight(conflict.Start + 1, conflict.CurrentEnd - conflict.Start - 1, current));
            if (conflict.Base >= 0)
                lit.Add(new UICodeLineHighlight(conflict.Base, conflict.Middle - conflict.Base + 1, marker));
            else
                lit.Add(new UICodeLineHighlight(conflict.Middle, 1, marker));
            lit.Add(new UICodeLineHighlight(conflict.Middle + 1, conflict.End - conflict.Middle - 1, incoming));
            lit.Add(new UICodeLineHighlight(conflict.End, 1, marker));
            lenses.Add(new UICodeLens(conflict.Start, actions));
        }

        code.LineHighlights = lit;

        // The lenses say what does what on the first marker of each, in HIDL's files too. The note that said it before
        // went where the values of a run go, so those went without
        code.Lenses = lenses;
        code.OnLensPressed = lenses.Count > 0 ? PressConflictLens : null;

        if (conflicts.Count > 0 && conflictsSaid != (document, conflicts.Count))
            Say(Said("conflicts.found", ("count", HexText.Count("conflict", conflicts.Count))));
        conflictsSaid = (document, conflicts.Count);
    }

    /// <summary>A lens of a conflict pressed, the caret put in its block and the block settled the way the lens says.</summary>
    private void PressConflictLens(UICodeLens lens, int action)
    {
        if (action == 3)
        {
            OpenMarkedMergeEditor();
            return;
        }
        code.Document.CollapseCarets();
        code.Document.MoveTo(new UITextPosition(lens.Line, 0));
        SettleConflict(action switch
        {
            0 => GitConflictPick.Current,
            1 => GitConflictPick.Incoming,
            _ => GitConflictPick.Both
        });
    }

    /// <summary>
    /// A file a merge left conflicts in, opened as itself with the caret on its first conflict, which is what clicking it
    /// under Merge Changes does rather than show a diff of it.
    /// </summary>
    private void OpenConflicted(string path)
    {
        // Opened from the Source Control side it stays on that side, the way a diff opened from there does
        HexSide was = Side;
        bool opened = Open(path);
        if (was == HexSide.SourceControl)
            Side = was;
        if (!opened || document.Path is not { } open || !PlatformPaths.Same(open, path))
            return;

        UpdateConflicts(now: true);
        if (HasConflicts())
            code.GoTo(conflicts[0].Start, 0);
    }

    /// <summary>The card's Stage, the file saved and staged, which is how git hears it's settled, and git asked to look again.</summary>
    private void StageSettled(HexDocument settled)
    {
        settledCard?.Close();
        settledCard = null;
        if (settled.Path is not { } path || git.RepositoryFor(path) is not { } repository)
            return;

        if (documents.Contains(settled))
        {
            HexSide was = Side;
            if (settled != document)
                Show(settled);
            Save();
            Side = was;
        }

        InBackground("git add", () => repository.Stage([path]), failed =>
        {
            if (failed is not null)
            {
                int nl = failed.IndexOf('\n');
                string why = (nl >= 0 ? failed.AsSpan(0, nl) : failed.AsSpan()).Trim().ToString();
                Say(Said("conflicts.stage_failed", ("why", why)), error: true);
            }
            git.Refresh(path);
        });
    }

    /// <summary>The conflict the caret is in, or the next one after it, settled with a side kept, one step to undo.</summary>
    private void SettleConflict(GitConflictPick pick)
    {
        UpdateConflicts(now: true);
        int caret = code.Document.Caret.Line;
        GitConflict? at = null;
        GitConflict? next = null;
        for (int i = 0; i < conflicts.Count; i++)
        {
            GitConflict c = conflicts[i];
            if (caret >= c.Start && caret <= c.End)
            {
                at = c;
                break;
            }
            if (next is null && c.Start > caret)
                next = c;
        }
        at ??= next;
        if (at is not { } conflict)
        {
            Say(Said("conflicts.none"));
            return;
        }

        // Only the block's lines swapped for what's kept of them, the rest of the file (its folds, the scroll, what's
        // kept by line) left alone, one step to undo
        string[] lines = SplitLines(code.Text);
        List<string> settled = GitConflicts.Settle(lines, conflict, pick);
        int kept = settled.Count - (lines.Length - (conflict.End - conflict.Start + 1));
        string block = string.Join('\n', settled.GetRange(conflict.Start, kept));

        UITextDocument text = code.Document;
        text.CollapseCarets();
        if (conflict.End + 1 < text.LineCount)
        {
            text.Select(new UITextPosition(conflict.Start, 0), new UITextPosition(conflict.End + 1, 0));
            text.Insert(kept > 0 ? block + "\n" : string.Empty);
        }
        else
        {
            text.Select(new UITextPosition(conflict.Start, 0), new UITextPosition(conflict.End, text.LineAt(conflict.End).Length));
            text.Insert(block);
        }
        UpdateConflicts(now: true);
        code.GoTo(conflict.Start, 0);
        Say(Said(pick switch
        {
            GitConflictPick.Current => "conflicts.kept_current",
            GitConflictPick.Incoming => "conflicts.kept_incoming",
            _ => "conflicts.kept_both"
        }));

        // The last of the file settled, a card offers to stage it, which is what tells git the file is settled
        if (conflicts.Count == 0 && document.Path is { } path && git.RepositoryFor(path) is not null)
        {
            HexDocument done = document;
            settledCard?.Close();
            settledCard = Notify(Said("conflicts.all_settled", ("name", Path.GetFileName(path))), actions: (Said("conflicts.stage"), () => StageSettled(done)));
        }
    }

    /// <summary>The right click's ways of settling the conflict the caret is in, when it's in one.</summary>
    private void AddConflictMenu(Menu menu)
    {
        int caret = code.Document.Caret.Line;
        bool inConflict = false;
        for (int i = 0; i < conflicts.Count; i++)
        {
            GitConflict c = conflicts[i];
            if (caret >= c.Start && caret <= c.End)
            {
                inConflict = true;
                break;
            }
        }
        if (!inConflict)
            return;

        menu.Add(Said("conflicts.accept_current"), () => SettleConflict(GitConflictPick.Current), "Alt+1", "arrow-up");
        menu.Add(Said("conflicts.accept_incoming"), () => SettleConflict(GitConflictPick.Incoming), "Alt+2", "arrow-down");
        menu.Add(Said("conflicts.accept_both"), () => SettleConflict(GitConflictPick.Both), "Alt+3", "arrow-both");
        menu.AddSeparator();
    }
}
