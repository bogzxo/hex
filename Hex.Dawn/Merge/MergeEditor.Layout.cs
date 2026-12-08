using System.Numerics;
using Hex.Core.Merge;
using Horizon.Rendering;
using Block = Hex.Core.Merge.MergeBlock;

namespace Hex.Dawn;

// Pane layout, scroll synchronization, conflict outlines and line-start mapping for MergeEditor.
internal sealed partial class MergeEditor
{
    private int[] resultStarts = [];
    private bool resultStartsDirty = true;
    private (float ScrollY, UIRect CodeBounds, UIRect PaneBounds, float LineHeight, int DocVersion, int DecorateRevision, Vector4 Color) outlinesFor;
    private (CodeEditor? From, float ScrollY, UIRect CodeBounds, int DocVersion, int DecorateRevision) followScrollFor;

    public void Fit(Vector2 size)
    {
        if (size.X <= 0 || size.Y <= 0)
            return;
        bool wasWide = wide;
        wide = size.X >= 1100;
        if (size == fitted && wide == wasWide)
            return;
        fitted = size;
        float x = Gap, y = Gap;
        Button? firstResolution = resolutionActions.FirstOrDefault();
        foreach (var (item, wanted) in controls)
        {
            if (!item.Visible)
                continue;
            if (ReferenceEquals(item, firstResolution))
            {
                x = Gap;
                y += ControlHeight + 3;
            }
            float width = MathF.Min(wanted, MathF.Max(1, size.X - Gap * 2));
            if (x > Gap && x + width + Gap > size.X)
            {
                x = Gap;
                y += ControlHeight + 3;
            }
            Place(item, x, y, width, ControlHeight);
            x += width + Gap;
        }
        float top = y + ControlHeight + Gap;
        Place(header, 0, 0, size.X, top);
        Place(body, 0, top, size.X, MathF.Max(1, size.Y - top));
        PlacePanes();
        if (wide != wasWide)
            Decorate();
    }

    public void FollowScroll()
    {
        Vector4? back = result.Color;
        if (mine.Color != back) mine.Color = back;
        if (theirs.Color != back) theirs.Color = back;
        if (basis.Color != back) basis.Color = back;
        PlaceOutlines();
        // A pane too narrow for the whole header bar gets the short one with a More menu
        bool narrowBar = result.CodeBounds.Width is > 0 and < 960;
        if (narrowBar != compact && !session.IsBinary && blocks.Count > 0)
        {
            compact = narrowBar;
            Decorate();
        }
        if (!wide || session.IsBinary || blocks.Count == 0)
            return;
        CodeEditor from = mine.IsFocused ? mine : theirs.IsFocused ? theirs : basis.IsFocused ? basis : result;
        UIRect codeBounds = from.CodeBounds;
        if (codeBounds.Height <= 0)
            return;
        var scrollState = (from, from.ScrollPixels, codeBounds, from.Document.Version, decorateRevision);
        if (scrollState == followScrollFor)
            return;
        followScrollFor = scrollState;

        int line = from.PositionAt(new(codeBounds.Min.X + 2, codeBounds.Max.Y - 2)).Line;
        int region = from == result
            ? AtLine(ResultStarts(), blocks, line, selected)
            : SideAtLine(from == mine ? mineLines : from == theirs ? theirLines : baseLines, blocks, line, selected);
        if (scrolled == (from, region))
            return;
        scrolled = (from, region);
        if (minePane.Visible && from != mine)
            Reveal(mine, mineLines[region]);
        if (theirsPane.Visible && from != theirs)
            Reveal(theirs, theirLines[region]);
        if (basePane.Visible && from != basis)
            Reveal(basis, baseLines[region]);
        if (from != result)
            Reveal(result, ResultStarts()[region]);
    }

    private Panel Edge() => resultPane.Add(new Panel { Color = Vector4.Zero });

    private void PlaceOutlines()
    {
        if (outlines.Count == 0 || result.CodeBounds.IsEmpty)
            return;
        float lineHeight = MathF.Max(1f, result.CaretLineHeight);
        Vector4 color = warning() with { W = 0.68f };
        var state = (result.ScrollPixels, result.CodeBounds, resultPane.Bounds, lineHeight, result.Document.Version, decorateRevision, color);
        if (state == outlinesFor)
            return;
        outlinesFor = state;

        int[] starts = ResultStarts();
        float left = result.CodeBounds.Min.X - resultPane.Bounds.Min.X, width = result.CodeBounds.Width;
        foreach (var (index, top, bottom, first, last) in outlines)
        {
            Block block = blocks[index];
            int start = Math.Min(starts[index], result.Document.LineCount - 1);
            int span = LineSpan(block.Text);
            int end = Math.Clamp(start + span - 1, start, result.Document.LineCount - 1);
            float upper = result.PlaceOf(new(start, 0)).Y + lineHeight * 0.5f;
            float lower = result.PlaceOf(new(end, 0)).Y - lineHeight * 0.5f;
            bool visible = !block.Resolved && block.Text.Length > 0 && upper > result.CodeBounds.Min.Y && lower < result.CodeBounds.Max.Y;
            top.Visible = bottom.Visible = first.Visible = last.Visible = visible;
            if (!visible)
                continue;
            float y = resultPane.Bounds.Max.Y - MathF.Min(upper, result.CodeBounds.Max.Y);
            float height = MathF.Min(upper, result.CodeBounds.Max.Y) - MathF.Max(lower, result.CodeBounds.Min.Y);
            top.Color = bottom.Color = first.Color = last.Color = color;
            Place(top, left, y, width, 1);
            Place(bottom, left, y + MathF.Max(0, height - 1), width, 1);
            Place(first, left, y, 1, height);
            Place(last, left + width - 1, y, 1, height);
        }
    }

    private void ToggleBase()
    {
        showingBase = !showingBase;
        if (showBase is not null)
            showBase.Selected = showingBase;
        PlacePanes();
    }

    private void PlacePanes()
    {
        resultPane.Visible = !session.IsBinary;
        basePane.Visible = !session.IsBinary && showingBase;
        minePane.Visible = wide && !showingBase && !session.IsBinary;
        theirsPane.Visible = minePane.Visible;
        if (!resultPane.Visible)
            return;
        float width = body.Size.X, height = body.Size.Y;
        if (basePane.Visible)
        {
            if (wide)
            {
                float half = (width - Gap) / 2;
                Place(basePane, 0, 0, half, height);
                Place(resultPane, half + Gap, 0, half, height);
            }
            else
            {
                float upper = MathF.Min(150, height / 3);
                Place(basePane, 0, 0, width, upper);
                Place(resultPane, 0, upper + Gap, width, MathF.Max(1, height - upper - Gap));
            }
        }
        else if (wide)
        {
            float side = (width - Gap * 2) * 0.30f;
            Place(minePane, 0, 0, side, height);
            Place(resultPane, side + Gap, 0, width - 2 * (side + Gap), height);
            Place(theirsPane, width - side, 0, side, height);
        }
        else
            Place(resultPane, 0, 0, width, height);

        foreach (var (pane, editor) in new[] { (minePane, mine), (resultPane, result), (theirsPane, theirs), (basePane, basis) })
            Place(editor, 0, PaneLabelHeight, pane.Size.X, MathF.Max(1, pane.Size.Y - PaneLabelHeight));
    }

    private Panel MakePane(string label, CodeEditor editor)
    {
        var pane = body.Add(PlainPanel());
        var title = pane.Add(new Label { Text = label, Align = Origin.Left, TextScale = 0.15f });
        Place(title, 8, 0, 350, PaneLabelHeight);
        pane.Add(editor);
        return pane;
    }

    private Button AddButton(string label, string tooltip, float width, Action pressed)
    {
        var button = header.Add(new Button { Label = label, Tooltip = tooltip, OnPressed = pressed, Style = "button_flat" });
        controls.Add((button, width));
        return button;
    }

    private int[] ReadOnlyText(CodeEditor editor, MergeSide? side)
    {
        var lines = new List<string>();
        var starts = new int[blocks.Count];
        for (int i = 0; i < blocks.Count; i++)
        {
            starts[i] = lines.Count;
            var region = blocks[i].Region;
            lines.AddRange(region switch
            {
                MergeRegion.Conflict conflict => side switch
                {
                    MergeSide.Mine => conflict.MineLines, MergeSide.Theirs => conflict.TheirsLines, _ => conflict.BaseLines ?? [],
                },
                MergeRegion.Clean clean => side is null ? clean.BaseLines ?? clean.Lines : clean.Lines,
                _ => [],
            });
        }
        string[]? original = session.Model.Originals is { } sources ? side switch
        {
            MergeSide.Mine => sources.Mine, MergeSide.Theirs => sources.Theirs, _ => sources.Base,
        } : null;
        if (original is not null)
            MergeModel.AlignStarts(lines, original, starts);
        editor.Text = Lines(original ?? (IReadOnlyList<string>)lines);
        return starts;
    }

    private int[] ResultStarts()
    {
        if (!resultStartsDirty)
            return resultStarts;
        if (resultStarts.Length != blocks.Count)
            resultStarts = new int[blocks.Count];
        FillResultStarts(blocks, resultStarts);
        resultStartsDirty = false;
        return resultStarts;
    }

    internal static int[] ResultStarts(IReadOnlyList<Block> blocks)
    {
        var starts = new int[blocks.Count];
        FillResultStarts(blocks, starts);
        return starts;
    }

    private static void FillResultStarts(IReadOnlyList<Block> blocks, int[] starts)
    {
        int line = 0;
        for (int i = 0; i < blocks.Count; i++)
        {
            starts[i] = line;
            line += CountNewlines(blocks[i].Text);
        }
    }

    internal static int AtLine(int[] starts, int line)
    {
        if (starts.Length == 0)
            return -1;
        int index = 0;
        while (index + 1 < starts.Length && starts[index + 1] <= line)
            index++;
        return index;
    }

    internal static int AtLine(int[] starts, IReadOnlyList<Block> blocks, int line, int preferred = -1) =>
        FindBlockAtLine(starts, blocks, line, preferred, sidePane: false);

    private static int SideAtLine(int[] starts, IReadOnlyList<Block> blocks, int line, int preferred) =>
        FindBlockAtLine(starts, blocks, line, preferred, sidePane: true);

    private static int FindBlockAtLine(int[] starts, IReadOnlyList<Block> blocks, int line, int preferred, bool sidePane)
    {
        int index = AtLine(starts, line);
        if (index < 0 || blocks.Count != starts.Length || blocks[index].IsConflict)
            return index;
        if (preferred >= 0 && preferred < blocks.Count && blocks[preferred].IsConflict
            && ContainsLine(starts, blocks, preferred, line, sidePane))
            return preferred;
        for (int i = 0; i < blocks.Count; i++)
        {
            if (blocks[i].IsConflict && ContainsLine(starts, blocks, i, line, sidePane))
                return i;
        }
        return index;
    }

    private static bool ContainsLine(int[] starts, IReadOnlyList<Block> blocks, int index, int line, bool sidePane)
    {
        int start = starts[index];
        int span = sidePane
            ? (index + 1 < starts.Length ? starts[index + 1] - start : 0)
            : LineSpan(blocks[index].Text);
        return span <= 0 ? start == line : line >= start && line < start + span;
    }

    private static void Reveal(CodeEditor editor, int line)
    {
        editor.GoTo(Math.Clamp(line, 0, editor.Document.LineCount - 1));
        editor.RevealCaret(center: true);
    }

    private static string Describe(string label, byte[] bytes, DateTimeOffset? modified, bool deleted) =>
        deleted ? $"{label}  Deleted" : modified is { } date
            ? $"{label}  {bytes.LongLength:N0} bytes · {date.ToLocalTime():g}" : $"{label}  {bytes.LongLength:N0} bytes";

    private static Panel PlainPanel() => new() { Color = Vector4.Zero, Clip = true };

    private static CodeEditor SideEditor(CodeEditor reference) => new()
    {
        Highlighter = reference.Highlighter, TextScale = reference.TextScale, Font = reference.Font,
        Color = reference.Color, ReadOnly = true, CheckSyntax = false, Minimap = false,
        WordWrap = false, StickyScroll = false, Padding = reference.Padding,
    };

    private static void Place(UIComponent item, float x, float y, float width, float height)
    {
        item.Fill = UIFill.None;
        item.Anchor = Origin.TopLeft;
        item.Pivot = Origin.TopLeft;
        item.Position = new Vector2(x, -y);
        item.Size = new Vector2(width, height);
    }
}
