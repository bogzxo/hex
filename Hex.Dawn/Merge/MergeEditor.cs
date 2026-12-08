using System.Buffers.Binary;
using System.Numerics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using Hex.Core.Merge;
using Horizon.Rendering;
using Block = Hex.Core.Merge.MergeBlock;

namespace Hex.Dawn;

internal sealed partial class MergeEditor
{
    private const float PaneLabelHeight = 26, Gap = 6, ControlHeight = 26;
    private const int HistoryLimit = 301;

    private readonly record struct TextHash(int Length, ulong A, ulong B, ulong C, ulong D);

    private readonly MergeSession session;
    private readonly bool isLink;
    private readonly CodeEditor result, mine, theirs, basis;
    private readonly Panel header, body, resultPane, minePane, theirsPane, basePane;
    private readonly List<(int Block, Panel Top, Panel Bottom, Panel Left, Panel Right)> outlines = [];
    private readonly Label count;
    private readonly Button complete, cancel;
    private readonly Button? showBase;
    private readonly List<(UIComponent Item, float Width)> controls = [];
    private readonly List<Button> textActions = [];
    private readonly List<Button> resolutionActions = [];
    private readonly List<Block> blocks = [];
    private readonly Dictionary<TextHash, Block[]> history = new();
    private readonly Queue<TextHash> historyOrder = new();
    private readonly Action requestComplete, requestCancel;
    private readonly Func<Vector4> warning, success;
    private string text = "";
    private bool applying, wide, showingBase, compact, sidesShaded;
    private (Vector4 Warning, Vector4 Success) sideTheme;
    private Vector2 fitted;
    private (CodeEditor? Editor, int Block) scrolled = (null, -1);
    private int selected, decorateRevision;
    private readonly int[] mineLines, theirLines, baseLines;

    public MergeEditor(MergeSession session, CodeEditor result, Action complete, Action cancel,
        Action<MergeSide> side, Func<Vector4> warning, Func<Vector4> success)
    {
        this.session = session;
        isLink = session.LinkDevice is not null;
        this.result = result;
        requestComplete = complete;
        requestCancel = cancel;
        this.warning = warning;
        this.success = success;
        Root = new Panel { Fill = UIFill.Both, Color = Vector4.Zero, Clip = true };
        header = Root.Add(PlainPanel());
        body = Root.Add(PlainPanel());
        count = header.Add(new Label { Align = Origin.Left, TextScale = 0.145f });
        controls.Add((count, 150));

        if (!session.IsBinary)
        {
            textActions.Add(AddButton("Previous", "Go to the previous conflict.", 72, () => Go(-1)));
            textActions.Add(AddButton("Next", "Go to the next conflict.", 60, () => Go(1)));
            // Every choice is on the bar above each conflict, the buttons here are for the conflict the caret is in and for all
            if (!isLink)
            {
                textActions.Add(AddButton("Use yours for all", "Resolve every conflict with yours.", 130, () => AcceptAll(MergeChoice.Mine)));
                textActions.Add(AddButton("Use theirs for all", "Resolve every conflict with theirs.", 130, () => AcceptAll(MergeChoice.Theirs)));
            }
            if (session.Model.Regions.Any(region => region is MergeRegion.Conflict { BaseLines: not null } or MergeRegion.Clean { BaseLines: not null }))
                showBase = isLink ? AddButton("Show original", "Show or hide the file as it was before either copy changed.", 104, ToggleBase)
                    : AddButton("Base", "Show or hide the common ancestor.", 62, ToggleBase);

            blocks.AddRange(Block.From(session.Model));
            selected = Math.Max(0, blocks.FindIndex(block => block.IsConflict));
        }

        if (isLink)
        {
            this.complete = AddButton("Save merged file", "Write the merged file here and on " + session.LinkDevice + ".", 220, requestComplete);
            this.complete.Primary = true;
            this.cancel = AddButton("Close without saving", "Close the merge editor and leave both copies as they are.", 150, requestCancel);
        }
        else
        {
            this.complete = AddButton("Save merged file", "Write the resolved result and close the merge editor.", 220, requestComplete);
            this.cancel = AddButton("Close without saving", "Close the merge editor and leave the file as it is.", 150, requestCancel);
        }

        if (!session.IsBinary)
        {
            string device = session.LinkDevice ?? string.Empty;
            resolutionActions.Add(AddButton("Use yours", isLink ? "Use your copy for the current conflict." : "Keep yours in the current conflict.", 84, () => AcceptCurrent(MergeChoice.Mine)));
            resolutionActions.Add(AddButton(isLink ? $"Use {device}'s" : "Use theirs", isLink ? $"Use {device}'s copy for the current conflict." : "Keep theirs in the current conflict.", isLink ? 100 : 90, () => AcceptCurrent(MergeChoice.Theirs)));
            resolutionActions.Add(AddButton(isLink ? "Use both" : "Use both (yours first)", isLink ? "Keep both copies, yours first. Press it again to put the other copy first." : "Keep both versions, with yours first.", isLink ? 80 : 154, () => AcceptCurrent(MergeChoice.BothMineFirst)));
            if (!isLink)
            {
                resolutionActions.Add(AddButton("Use both (theirs first)", "Keep both versions, with theirs first.", 156, () => AcceptCurrent(MergeChoice.BothTheirsFirst)));
                resolutionActions.Add(AddButton("Reset this conflict", "Make the current conflict unresolved again.", 132, () => AcceptCurrent(MergeChoice.Unresolved)));
            }
        }

        if (session.IsBinary && session.Model.BinarySides is { } sides)
        {
            this.complete.Visible = false;
            count.Text = session.SideChoices is { MineDeleted: true } or { TheirsDeleted: true } ? "One side deleted the file" : "Choose a file version";
            string mineDescription = session.SideChoices?.MineDescription ?? Describe(session.MineLabel, sides.Mine, session.MineModified, session.SideChoices?.MineDeleted == true);
            string theirsDescription = session.SideChoices?.TheirsDescription ?? Describe(session.TheirsLabel, sides.Theirs, session.TheirsModified, session.SideChoices?.TheirsDeleted == true);
            AddButton(session.SideChoices?.MineButton ?? (session.SideChoices is { MineDeleted: true } ? "Delete file" :
                session.SideChoices is { TheirsDeleted: true } ? "Keep file" : "Keep mine"),
                mineDescription, 104, () => side(MergeSide.Mine));
            AddButton(session.SideChoices?.TheirsButton ?? (session.SideChoices is { TheirsDeleted: true } ? "Delete file" :
                session.SideChoices is { MineDeleted: true } ? "Keep file" : "Take theirs"),
                theirsDescription, 104, () => side(MergeSide.Theirs));
            foreach (var (description, width) in new[]
            {
                (mineDescription, 300f),
                (theirsDescription, 300f),
            })
            {
                var line = header.Add(new Label { Text = description, Align = Origin.Left, TextScale = 0.135f });
                controls.Add((line, width));
            }
        }

        mine = SideEditor(result);
        theirs = SideEditor(result);
        basis = SideEditor(result);
        minePane = MakePane(session.MineLabel, mine);
        resultPane = MakePane("Result", result);
        for (int i = 0; i < blocks.Count; i++)
        {
            if (blocks[i].IsConflict)
                outlines.Add((i, Edge(), Edge(), Edge(), Edge()));
        }
        theirsPane = MakePane(session.TheirsLabel, theirs);
        basePane = MakePane(session.BaseLabel, basis);
        mineLines = ReadOnlyText(mine, MergeSide.Mine);
        theirLines = ReadOnlyText(theirs, MergeSide.Theirs);
        baseLines = ReadOnlyText(basis, null);

        if (!session.IsBinary)
        {
            text = string.Concat(blocks.Select(block => block.Text));
            result.Text = text;
            Remember();
            result.Document.Changed += TextChanged;
            result.OnLensAbovePressed = (lens, box) => PressLens(lens.Id, box);
            Decorate();
        }
        else
            body.Visible = false;
        Fit(new(800, 500));
    }

    public Panel Root { get; }
    public MergeSession Session => session;
    public bool IsNarrow => !wide;
    public int ConflictCount => blocks.Count(block => block.IsConflict);
    public int UnresolvedCount => blocks.Count(block => block.IsConflict && !block.Resolved);
    public bool Changed => blocks.Any(block => block.Text != Lines(Initial(block.Region)) || block.IsConflict && block.Resolved);
    public bool CanComplete => !session.IsBinary && complete.Enabled;
    public bool Busy { get; private set; }

    public void SetBusy(bool busy)
    {
        Busy = busy;
        cancel.Enabled = !busy;
        result.ReadOnly = busy;
        foreach (var (item, _) in controls)
            if (item is Button button && !ReferenceEquals(button, cancel))
                button.Enabled = !busy;
        Decorate();
    }

    public void Go(int direction)
    {
        if (Busy || ConflictCount == 0)
            return;
        int[] starts = ResultStarts();
        int current = AtLine(starts, blocks, result.Document.Caret.Line, selected);
        for (int step = 1; step <= blocks.Count; step++)
        {
            int index = (current + direction * step + blocks.Count) % blocks.Count;
            if (!blocks[index].IsConflict)
                continue;
            selected = index;
            Reveal(result, starts[index]);
            result.Focus();
            return;
        }
    }

    public void AcceptCurrent(MergeChoice choice)
    {
        if (Busy || blocks.Count == 0)
            return;
        int current = AtLine(ResultStarts(), blocks, result.Document.Caret.Line, selected);
        if (blocks[current].IsConflict)
            Accept(current, choice);
        else if (blocks[selected].IsConflict)
            Accept(selected, choice);
    }

    internal void Accept(int block, MergeChoice choice)
    {
        if (Busy || !blocks[block].IsConflict)
            return;
        blocks[block] = blocks[block].Choose(choice);
        selected = block;
        WriteBlocks();
        result.GoTo(Math.Min(ResultStarts()[block], result.Document.LineCount - 1));
        result.Focus();
        // Answered: on to the next conflict still to answer
        if (choice != MergeChoice.Unresolved)
            GoToUnresolved(block);
    }

    /// <summary>Edit by hand: the region becomes resolved with its text as it is (both sides when it has none), the caret in it.</summary>
    internal void Edit(int block)
    {
        if (Busy || !blocks[block].IsConflict)
            return;
        if (!blocks[block].Resolved)
        {
            blocks[block] = blocks[block].Seed();
            selected = block;
            WriteBlocks();
        }
        result.GoTo(Math.Min(ResultStarts()[block], result.Document.LineCount - 1));
        result.Focus();
    }

    private void GoToUnresolved(int after)
    {
        for (int step = 1; step < blocks.Count; step++)
        {
            int index = (after + step) % blocks.Count;
            if (!blocks[index].IsConflict || blocks[index].Resolved)
                continue;
            selected = index;
            Reveal(result, ResultStarts()[index]);
            return;
        }
    }

    public byte[] ResultBytes() => session.Model.EncodeResult(result.Text);

    private void AcceptAll(MergeChoice choice)
    {
        if (Busy)
            return;
        for (int i = 0; i < blocks.Count; i++)
        {
            if (blocks[i].IsConflict)
                blocks[i] = blocks[i].Choose(choice);
        }
        WriteBlocks();
    }

    /// <summary>Opens the menu the narrow header bar has in place of the rest of its choices.</summary>
    private void ShowMore(int index, UIRect box)
    {
        var menu = new Menu("merge_more");
        menu.Add("Use both (yours first)", () => Accept(index, MergeChoice.BothMineFirst));
        menu.Add("Use both (theirs first)", () => Accept(index, MergeChoice.BothTheirsFirst));
        menu.Add("Edit", () => Edit(index));
        Vector2 at = result.Module is { } module ? module.ToWorld(new Vector2(box.Min.X, box.Min.Y)) : Vector2.Zero;
        ShowMenu?.Invoke(menu, at);
    }

    /// <summary>Shows a menu at a point, set by the scene that owns the editor.</summary>
    public Action<Menu, Vector2>? ShowMenu { get; set; }

    /// <summary>Edit the conflict the caret is in (or the selected one) by hand.</summary>
    public void EditCurrent()
    {
        if (Busy || blocks.Count == 0)
            return;
        int current = AtLine(ResultStarts(), blocks, result.Document.Caret.Line, selected);
        if (blocks[current].IsConflict)
            Edit(current);
        else if (blocks[selected].IsConflict)
            Edit(selected);
    }

    private void PressLens(int id, UIRect box)
    {
        if (Busy || id <= 0)
            return;
        int index = (id - 1) / 8, action = (id - 1) % 8;
        if (index >= blocks.Count)
            return;
        if (action == 7)
            ShowMore(index, box);
        else if (action == 6)
            Edit(index);
        else if (action == 5)
        {
            if (blocks[index].Region is MergeRegion.Clean { BaseLines: { } original })
            {
                blocks[index] = blocks[index] with { Text = Lines(original) };
                WriteBlocks();
            }
        }
        else
            Accept(index, action switch
            {
                0 => MergeChoice.Mine, 1 => MergeChoice.Theirs, 2 => MergeChoice.BothMineFirst,
                3 => MergeChoice.BothTheirsFirst, _ => MergeChoice.Unresolved,
            });
    }

    private void WriteBlocks()
    {
        applying = true;
        try
        {
            text = string.Concat(blocks.Select(block => block.Text));
            result.Document.Replace(text);
            resultStartsDirty = true;
            Remember();
        }
        finally { applying = false; }
        Decorate();
    }

    private void TextChanged()
    {
        if (applying)
            return;
        string next = result.Text;
        if (text == next)
            return;
        TextHash key = TextKey(next);
        if (history.TryGetValue(key, out Block[]? known))
        {
            blocks.Clear();
            blocks.AddRange(known);
            resultStartsDirty = true;
        }
        else if (blocks.Count > 0)
        {
            int start = 0, oldEnd = text.Length, newEnd = next.Length;
            while (start < oldEnd && start < newEnd && text[start] == next[start])
                start++;
            while (oldEnd > start && newEnd > start && text[oldEnd - 1] == next[newEnd - 1])
            {
                oldEnd--;
                newEnd--;
            }
            ReplaceRange(start, oldEnd, next[start..newEnd]);
            resultStartsDirty = true;
            string resolved = string.Concat(blocks.Select(block => block.Text));
            if (resolved != next)
            {
                applying = true;
                try { result.Document.ApplyExternal(resolved, static (_, older, _) => older); }
                finally { applying = false; }
                next = resolved;
                key = TextKey(next);
            }
        }
        text = next;
        Remember(key);
        Decorate();
    }

    private void ReplaceRange(int start, int end, string inserted) => Block.ApplyEdit(blocks, start, end, inserted, ref selected);

    private void Remember(TextHash? key = null)
    {
        TextHash entry = key ?? TextKey(text);
        bool known = history.ContainsKey(entry);
        history[entry] = [.. blocks];
        if (!known)
            historyOrder.Enqueue(entry);
        if (historyOrder.Count > HistoryLimit)
            history.Remove(historyOrder.Dequeue());
    }

    private void Decorate()
    {
        if (session.IsBinary)
            return;
        decorateRevision++;
        int unresolved = UnresolvedCount, total = ConflictCount;
        count.Text = isLink
            ? unresolved == 0 ? "Ready to save" : unresolved == 1 ? "1 conflict left" : $"{unresolved} conflicts left"
            : total == 1 ? unresolved == 1 ? "1 conflict left" : "Conflict answered" : $"{unresolved} of {total} conflicts left";
        complete.Enabled = unresolved == 0 && !Busy;
        // Said on the button itself when it is not ready, so the way to it is in sight
        complete.Label = "Save merged file" + (unresolved > 0 ? $" ({unresolved} unresolved)" : "");
        foreach (Button action in textActions)
            action.Enabled = total > 0 && !Busy;
        foreach (Button action in resolutionActions)
            action.Enabled = total > 0 && !Busy;
        int[] starts = ResultStarts();
        var lenses = new List<UICodeLensAbove>();
        var tint = new List<UICodeLineHighlight>();
        var markers = new List<UICodeLineChange>();
        Vector4 warn = warning(), ok = success();
        int conflictNumber = 0;
        for (int i = 0; i < blocks.Count; i++)
        {
            Block block = blocks[i];
            int line = Math.Min(starts[i], result.Document.LineCount - 1);
            int length = LineSpan(block.Text);
            if (block.Region is MergeRegion.Conflict)
            {
                // The header bar over the region: an unresolved one offers every answer, a resolved one only takes it back.
                // Columns only order the lenses of one line, so each block has a range of its own.
                int id = i * 8 + 1, column = i * 10;
                conflictNumber++;
                string theirs = isLink ? $"Use {session.LinkDevice}'s" : "Use theirs";
                if (length > 0)
                {
                    Vector4 color = (block.Resolved ? ok : warn) with { W = block.Resolved ? 0.15f : 0.22f };
                    tint.Add(new(line, length, color));
                    markers.Add(new(line, length, block.Resolved ? UILineChangeKind.Added : UILineChangeKind.Modified));
                }
                if (block.Resolved)
                {
                    lenses.Add(new(line, column, $"Conflict {conflictNumber} of {total} · resolved", -1));
                    lenses.Add(new(line, column + 1, "Undo choice", id + 4));
                }
                else
                {
                    lenses.Add(new(line, column, $"Conflict {conflictNumber} of {total} · unresolved", -1));
                    lenses.Add(new(line, column + 1, "Use yours", id));
                    lenses.Add(new(line, column + 2, theirs, id + 1));
                    if (compact)
                        lenses.Add(new(line, column + 3, "More…", id + 7));
                    else
                    {
                        lenses.Add(new(line, column + 3, "Use both (yours first)", id + 2));
                        lenses.Add(new(line, column + 4, "Use both (theirs first)", id + 3));
                        lenses.Add(new(line, column + 5, "Edit", id + 6));
                    }
                }
            }
            else if (block.Region is MergeRegion.Clean { BaseLines: not null })
            {
                if (length > 0)
                    tint.Add(new(line, length, ok with { W = 0.13f }));
                lenses.Add(new(line, i * 10, "Use base", i * 8 + 6));
            }
        }
        result.LineHighlights = tint;
        result.LineChanges = markers;
        result.LensesAbove = lenses;
        if (!sidesShaded || sideTheme != (warn, ok))
        {
            sidesShaded = true;
            sideTheme = (warn, ok);
            ShadeSide(mine, mineLines, warn, ok);
            ShadeSide(theirs, theirLines, warn, ok);
            ShadeSide(basis, baseLines, warn, ok);
        }
    }

    private void ShadeSide(CodeEditor editor, int[] starts, Vector4 warn, Vector4 ok)
    {
        var tinted = new List<UICodeLineHighlight>();
        for (int i = 0; i < blocks.Count; i++)
        {
            if (blocks[i].Region is not MergeRegion.Conflict && blocks[i].Region is not MergeRegion.Clean { BaseLines: not null })
                continue;
            int end = i + 1 == starts.Length ? editor.Document.LineCount - 1 : starts[i + 1];
            if (end > starts[i])
                tinted.Add(new(starts[i], end - starts[i], (blocks[i].IsConflict ? warn : ok) with { W = 0.13f }));
        }
        editor.LineHighlights = tinted;
    }

    private static IReadOnlyList<string> Initial(MergeRegion region) =>
        region is MergeRegion.Clean clean ? clean.Lines : ((MergeRegion.Conflict)region).BaseLines ?? [];

    private static TextHash TextKey(string value)
    {
        Span<byte> digest = stackalloc byte[32];
        SHA256.HashData(MemoryMarshal.AsBytes(value.AsSpan()), digest);
        return new(value.Length,
            BinaryPrimitives.ReadUInt64LittleEndian(digest),
            BinaryPrimitives.ReadUInt64LittleEndian(digest[8..]),
            BinaryPrimitives.ReadUInt64LittleEndian(digest[16..]),
            BinaryPrimitives.ReadUInt64LittleEndian(digest[24..]));
    }

    private static string Lines(IReadOnlyList<string> lines) => lines.Count == 0 ? "" : string.Join('\n', lines) + "\n";

    private static int CountNewlines(string value)
    {
        int total = 0;
        for (int i = 0; i < value.Length; i++)
        {
            if (value[i] == '\n')
                total++;
        }
        return total;
    }

    private static int LineSpan(string value) =>
        value.Length == 0 ? 0 : CountNewlines(value) + (value[^1] == '\n' ? 0 : 1);
}
