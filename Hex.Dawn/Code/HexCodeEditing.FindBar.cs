using Key = Horizon.Input.Key;
using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// The find bar, laid over the top right of the code (Assets/hex/find_bar.hor). It was a dialog, enter found the next one
// and the dialog went, nothing was lit, there was no count, no case, no whole words, no regex, and replacing was two
// dialogs ending in replace all. Now every match is lit as the query is typed, the match grows from where the bar was
// opened rather than hopping on with every letter, "3 of 17", enter and shift enter, three toggles, a row to replace
// one at a time or all of them, and escape puts it away with the caret left on the match.
internal sealed partial class HexCodeEditing
{
    private const string FIND_BAR = "find_bar.hor";

    internal Panel findBar = null!;
    internal TextBox findBox = null!, replaceBox = null!;
    internal Button findCase = null!, findWord = null!, findRegex = null!, findExpand = null!;
    internal Label findCount = null!;
    internal StackPanel replaceRow = null!;
    private FindBarLine findLine = null!, replaceLine = null!;
    internal Button findPrevious = null!, findNext = null!, findClose = null!, replaceOne = null!, replaceAll = null!;

    // How it's looked for, and where the caret was when the bar was opened, which the match grows from
    internal UIFindOptions findOptions;
    private UITextPosition findStart;

    // What the count says, written again only when it changes, and the editor the bar was last looking in
    private (int Index, int Count, bool Error) findCountShown = (-2, -2, false);
    private CodeEditor? findEditor;
    private CodeEditor? insetEditor;
    private UIEdges paddingBeforeFind;

    internal bool FindBarOpen => findBar.Visible;

    internal void BuildFindBar()
    {
        UILayout made = layout.Instantiate(FIND_BAR, codeScroll);
        findBar = made.Get<Panel>("find_bar");
        findBox = made.Get<TextBox>("find_query");
        replaceBox = made.Get<TextBox>("replace_with");
        findCase = made.Get<Button>("find_case");
        findWord = made.Get<Button>("find_word");
        findRegex = made.Get<Button>("find_regex");
        findExpand = made.Get<Button>("find_expand");
        findCount = made.Get<Label>("find_count");
        replaceRow = made.Get<StackPanel>("replace_row");
        findLine = FindBarLine.Take(made.Get<StackPanel>("find_row"), 0);
        replaceLine = FindBarLine.Take(replaceRow, 1);
        replaceRow = replaceLine;
        findPrevious = made.Get<Button>("find_previous");
        findNext = made.Get<Button>("find_next");
        findClose = made.Get<Button>("find_close");
        replaceOne = made.Get<Button>("replace_one");
        replaceAll = made.Get<Button>("replace_all");
        findLine.CompactGroups = [[findExpand, findBox, findClose], [findCase, findWord, findRegex], [findCount], [findPrevious, findNext]];
        findLine.BreakAfterFirstGroup = true;
        replaceLine.CompactGroups = [[made.Get<UIComponent>("replace_gap"), replaceBox, replaceOne, replaceAll]];
        findBar.Visible = false;

        findBox.OnChanged = FindTyped;
        findBox.OnSubmitted = _ => FindStep(forward: !context.Keyboard.Shift);
        replaceBox.OnSubmitted = _ => ReplaceOne();
        findCase.OnPressed = () => ToggleFindOption(findOptions with { MatchCase = !findOptions.MatchCase });
        findWord.OnPressed = () => ToggleFindOption(findOptions with { WholeWord = !findOptions.WholeWord });
        findRegex.OnPressed = () => ToggleFindOption(findOptions with { Regex = !findOptions.Regex });
        findExpand.OnPressed = () => ShowReplace(!replaceRow.Visible);
        made.Get<Button>("find_previous").OnPressed = () => FindStep(forward: false);
        made.Get<Button>("find_next").OnPressed = () => FindStep(forward: true);
        made.Get<Button>("find_close").OnPressed = CloseFindBar;
        made.Get<Button>("replace_one").OnPressed = ReplaceOne;
        made.Get<Button>("replace_all").OnPressed = ReplaceEvery;
        OrderFindTabs(made.Get<Button>("find_close"), made.Get<Button>("replace_one"));

        commands.Add("Edit/find", context.Strings.Said("code_findbar.find"), FindInFile, "Ctrl+F", "search", UIKeyUse.BoundWhileTyping);
        commands.Add("Edit/find", context.Strings.Said("code_findbar.find_next"), () => FindAgain(forward: true), "F3", "chevron-down", UIKeyUse.BoundWhileTyping);
        commands.Add("Edit/find", context.Strings.Said("code_findbar.find_previous"), () => FindAgain(forward: false), "Shift+F3", "chevron-up", UIKeyUse.BoundWhileTyping);
        commands.Add("Edit/find", context.Strings.Said("code_findbar.replace"), ReplaceInFile, "Ctrl+H", "replace", UIKeyUse.BoundWhileTyping).IsVisible = () => !LayoutTools;

        // While the bar is open, from the boxes and from the code
        commands.Bind(Key.C, () => { if (FindBarOpen) ToggleFindOption(findOptions with { MatchCase = !findOptions.MatchCase }); }, whileTyping: true, alt: true);
        commands.Bind(Key.W, () => { if (FindBarOpen) ToggleFindOption(findOptions with { WholeWord = !findOptions.WholeWord }); }, whileTyping: true, alt: true);
        commands.Bind(Key.R, () => { if (FindBarOpen) ToggleFindOption(findOptions with { Regex = !findOptions.Regex }); }, whileTyping: true, alt: true);
        // Replace all owns Ctrl+Alt+Enter from the bar's boxes, asked before Source Control's commit on the same key. It
        // was bound alongside it and both went off, the replace and a Stage All and Commit
        commands.Keys.Add(Key.Enter, ReplaceEveryFromBar, control: true, alt: true, whileTyping: true, first: true);
        commands.Bind(Key.Escape, EscapeFindBar, whileTyping: true);
    }

    /// <summary>
    /// Helper method for where Tab goes in the bar, VS Code's order. The find box, the replace box under it when that's
    /// open, then the toggles and the buttons along the find row, then the replace row's. It went by the layout, through
    /// the three toggles and the arrows before it ever got to the replace box.
    /// </summary>
    private void OrderFindTabs(Button close, Button replaceOne)
    {
        findBox.TabTo = by => by > 0 && replaceRow.Visible ? replaceBox : null;
        replaceBox.TabTo = by => by > 0 ? findCase : findBox;
        findCase.TabTo = by => by < 0 ? (replaceRow.Visible ? replaceBox : findBox) : null;
        close.TabTo = by => by > 0 && replaceRow.Visible ? replaceOne : null;
        replaceOne.TabTo = by => by < 0 ? close : null;
    }

    // Ctrl+Alt+Enter, taken only while the replace row is up and the keyboard's in one of the bar's boxes
    private bool ReplaceEveryFromBar()
    {
        if (!FindBarOpen || !replaceRow.Visible || (compositor.Focus != replaceBox && compositor.Focus != findBox))
            return false;

        ReplaceEvery();
        return true;
    }

    /// <summary>Ctrl+F, the bar opened over the code with what's selected (a word, a line of it) to look for, its text picked out.</summary>
    internal void FindInFile() => OpenFindBar(replacing: replaceRow.Visible && FindBarOpen);

    /// <summary>Ctrl+H, the bar with its replace row.</summary>
    internal void ReplaceInFile() => OpenFindBar(replacing: true);

    private Panel? NotebookPanel => layout.Parts.TryGetValue("notebook_view", out UIComponent? part) && part is Panel panel ? panel : null;
    private bool NotebookActive => document.View == HexView.Notebook && NotebookPanel is { Visible: true };

    private bool IsNotebookCellEditor(CodeEditor editor)
    {
        if (NotebookPanel is not { Visible: true } notebook || ReferenceEquals(editor, code))
            return false;

        for (UIComponent? at = editor; at is not null; at = at.Parent)
        {
            if (ReferenceEquals(at, notebook))
                return true;
        }
        return false;
    }

    private CodeEditor? ActiveNotebookEditor()
    {
        if (!NotebookActive)
            return null;
        if (compositor.Focus is CodeEditor focused && IsNotebookCellEditor(focused))
            return focused;
        if (findEditor is not null && IsNotebookCellEditor(findEditor) && findEditor.VisibleInHierarchy)
            return findEditor;
        return null;
    }

    private CodeEditor? ActiveFindTarget() =>
        NotebookActive ? ActiveNotebookEditor() : codeScroll.Visible ? code : null;

    private void EnsureFindBarHost(Panel host)
    {
        if (ReferenceEquals(findBar.Parent, host))
            return;
        findBar.Parent?.Remove(findBar);
        host.Add(findBar);
    }

    private void OpenFindBar(bool replacing)
    {
        CodeEditor? target;
        if (NotebookActive)
        {
            target = ActiveNotebookEditor();
            if (target is null)
            {
                if (FindBarOpen)
                    CloseFindBar();
                return;
            }
            EnsureFindBarHost(NotebookPanel!);
        }
        else
        {
            if (document.View != HexView.Code && !document.IsText)
                window.SwitchView(HexView.Code);
            EnsureFindBarHost(codeScroll);
            target = code;
        }

        // What's selected is looked for, unless it's a match of what's looked for already (Ctrl+H with the bar up), and
        // as itself when the bar is on regexes
        UITextDocument text = target.Document;
        bool onAMatch = FindBarOpen && lastFind.Length > 0 && target.FoundIndex >= 0;
        if (text.HasSelection && text.SelectionStart.Line == text.SelectionEnd.Line && !onAMatch)
            lastFind = findOptions.Regex ? System.Text.RegularExpressions.Regex.Escape(text.SelectedText) : text.SelectedText;

        findStart = text.SelectionStart;
        findBar.Visible = true;
        findEditor = target;
        PlaceFindBar();
        ShowReplace(replacing);
        findBox.Text = lastFind;
        findBox.Focus();
        findBox.SelectAll();
        ApplyFind(grow: true);
    }

    private void ShowReplace(bool shown)
    {
        replaceRow.Visible = shown;
        findExpand.Icon = shown ? "chevron-down" : "chevron-right";
        if (shown && FindBarOpen && compositor.Focus != findBox)
            replaceBox.Focus();
    }

    internal void CloseFindBar()
    {
        findBar.Visible = false;
        ReserveFindSpace(0);
        if (findEditor is not null)
            findEditor.FindQuery = string.Empty;
        code.FindQuery = string.Empty;
        CodeEditor? returnFocus = findEditor is not null && IsNotebookCellEditor(findEditor) && findEditor.VisibleInHierarchy
            ? findEditor
            : (codeScroll.Visible ? code : null);
        findEditor = null;
        EnsureFindBarHost(codeScroll);
        returnFocus?.Focus();
    }

    // Escape puts the bar away from its boxes, or from the code when nothing else there wants it (the list of what can be
    // completed has escape first)
    internal void EscapeFindBar()
    {
        if (!FindBarOpen)
            return;

        CodeEditor target = findEditor ?? code;
        if (compositor.Focus == findBox || compositor.Focus == replaceBox || (compositor.Focus == target && !target.CompletionOpen))
            CloseFindBar();
    }

    private void FindTyped(string typed)
    {
        lastFind = typed;
        ApplyFind(grow: true);
    }

    private void ToggleFindOption(UIFindOptions options)
    {
        findOptions = options;
        ApplyFind(grow: true);
    }

    // What's looked for handed to the code, every match lit, and the first from where the bar was opened selected
    private void ApplyFind(bool grow)
    {
        CodeEditor? target = ActiveFindTarget() ?? (NotebookActive ? null : code);
        if (target is null)
            return;

        target.FindQuery = lastFind;
        target.FindOptions = findOptions;
        findCase.Selected = findOptions.MatchCase;
        findWord.Selected = findOptions.WholeWord;
        findRegex.Selected = findOptions.Regex;

        if (grow && lastFind.Length > 0)
            target.FindFrom(findStart);
        UpdateFindCount();
    }

    /// <summary>F3, enter in the bar, the next match or the one before. The bar opened if it wasn't.</summary>
    internal void FindAgain(bool forward)
    {
        if (NotebookActive && ActiveNotebookEditor() is null)
            return;

        if (lastFind.Length == 0)
        {
            FindInFile();
            return;
        }

        CodeEditor? target = ActiveFindTarget() ?? (NotebookActive ? null : code);
        if (target is null)
            return;

        target.FindQuery = lastFind;
        target.FindOptions = findOptions;
        FindStep(forward);
    }

    internal void FindStep(bool forward)
    {
        CodeEditor? target = ActiveFindTarget();
        if (lastFind.Length == 0 || target is null)
            return;

        if (!target.FindNext(forward))
        {
            context.Notices.Say(target.FindError is { } bad
                ? context.Strings.Said("code_findbar.bad_regex", ("query", lastFind), ("error", bad.ToString()))
                : context.Strings.Said("code_findbar.not_found", ("query", lastFind), ("file", document.Name)), error: true);
        }
        else if (target.Document.HasSelection && target.Document.SelectionStart.Line == target.Document.SelectionEnd.Line)
        {
            target.TriggerMatchPulse(target.Document.SelectionStart.Line, target.Document.SelectionStart.Column, target.Document.SelectionEnd.Column);
        }

        findStart = target.Document.SelectionStart;
        UpdateFindCount();
    }

    internal void ReplaceOne()
    {
        CodeEditor? target = ActiveFindTarget();
        if (lastFind.Length == 0 || target is null || target.ReadOnly)
            return;

        target.ReplaceNext(replaceBox.Text);
        findStart = target.Document.SelectionStart;
        UpdateFindCount();
    }

    internal void ReplaceEvery()
    {
        CodeEditor? target = ActiveFindTarget();
        if (lastFind.Length == 0 || target is null || target.ReadOnly)
            return;

        int count = target.ReplaceAll(replaceBox.Text);
        context.Notices.Say(count > 0
            ? context.Strings.Said("code_findbar.replaced", ("count", count.ToString()), ("query", lastFind))
            : context.Strings.Said("code_findbar.not_found", ("query", lastFind), ("file", document.Name)), error: count == 0);
        UpdateFindCount();
    }

    /// <summary>Every tick the bar is open, "3 of 17" kept up with the code, written again only when it changed.</summary>
    internal void UpdateFindBar()
    {
        if (!FindBarOpen)
            return;

        // A file with no code on screen (the designer, a table) has nothing to find in
        CodeEditor? target = ActiveFindTarget();
        if (target is null)
        {
            CloseFindBar();
            return;
        }

        EnsureFindBarHost(IsNotebookCellEditor(target) ? NotebookPanel! : codeScroll);

        // Another file or cell came to the front, the bar looks in that one now and the last one stops being lit
        if (findEditor != target)
        {
            if (findEditor is not null)
                findEditor.FindQuery = string.Empty;
            findEditor = target;
            ApplyFind(grow: false);
        }

        PlaceFindBar();
        UpdateFindCount();
    }

    // How far the bar keeps from the minimap, or the scroll bar without one
    private const float FIND_BAR_GAP = 12.0f;

    /// <summary>
    /// Helper method to keep the bar left of the editor's minimap and scroll bar, VS Code keeps its find widget clear of
    /// the scroll bar. It was laid over the top of both, the matches ticked down the bar under it.
    /// </summary>
    private void PlaceFindBar()
    {
        CodeEditor target = findEditor ?? ActiveFindTarget() ?? code;
        if (IsNotebookCellEditor(target) && NotebookPanel is { } notebookPanel)
        {
            if (notebookPanel.Bounds.Width <= 0)
                return;

            float availableNotebook = MathF.Max(28, notebookPanel.Bounds.Width - FIND_BAR_GAP * 2 - 12);
            bool compactNotebook = availableNotebook < FindBarLine.WideWidth;
            findLine.AvailableWidth = replaceLine.AvailableWidth = availableNotebook;
            findBox.Size = new Vector2(compactNotebook ? MathF.Min(220, MathF.Max(28, availableNotebook - 56)) : 220, 26);
            replaceBox.Size = new Vector2(compactNotebook ? MathF.Min(220, MathF.Max(28, availableNotebook - 88)) : 220, 26);
            float nbOptionButtons = findCase.Size.X + findWord.Size.X + findRegex.Size.X + findPrevious.Size.X + findNext.Size.X + 10;
            findCount.Size = new Vector2(MathF.Min(availableNotebook, Math.Clamp(availableNotebook - nbOptionButtons, 64, 84)), 26);
            var nbPos = new Vector2(-18.0f, -40.0f);
            if (MathF.Abs(findBar.Position.X - nbPos.X) > 0.5f || MathF.Abs(findBar.Position.Y - nbPos.Y) > 0.5f)
                findBar.Position = nbPos;
            ReserveFindSpace(0);
            return;
        }

        if (codeScroll.Bounds.Width <= 0 || code.CodeBounds.Width <= 0)
            return;
        float right = code.CodeBounds.Max.X - FIND_BAR_GAP;
        float available = MathF.Max(28, right - code.CodeBounds.Min.X - FIND_BAR_GAP - 12);
        // Keep the same fields alive through reflow, including their focus, selection and IME state.
        bool compact = available < FindBarLine.WideWidth;
        // In compact mode the bar owns a band above the editor, so it may also use the gutter's width.
        if (compact)
            available = MathF.Max(28, right - code.Bounds.Min.X - FIND_BAR_GAP - 12);
        findLine.AvailableWidth = replaceLine.AvailableWidth = available;
        // The room the chevron (26) and the close (26) and their gaps take beside the box, and the replace row's gap and two buttons
        findBox.Size = new Vector2(compact ? MathF.Min(220, MathF.Max(28, available - 56)) : 220, 26);
        replaceBox.Size = new Vector2(compact ? MathF.Min(220, MathF.Max(28, available - 88)) : 220, 26);
        // Leave the two arrows together on the options line when the number fits beside them.
        float optionButtons = findCase.Size.X + findWord.Size.X + findRegex.Size.X + findPrevious.Size.X + findNext.Size.X + 10;
        findCount.Size = new Vector2(MathF.Min(available, Math.Clamp(available - optionButtons, 64, 84)), 26);
        float x = right - codeScroll.Bounds.Max.X;
        if (MathF.Abs(findBar.Position.X - x) > 0.5f || MathF.Abs(findBar.Position.Y - (-8.0f)) > 0.5f)
            findBar.Position = new Vector2(x, -8.0f);
        ReserveFindSpace(compact && FindBarOpen ? findBar.DesiredSize.Y + 16 : 0);
    }

    private void ReserveFindSpace(float height)
    {
        if (insetEditor is not null && (insetEditor != code || height <= 0))
        {
            insetEditor.Padding = paddingBeforeFind;
            insetEditor.RevealCaret();
            insetEditor = null;
        }
        if (height <= 0) return;
        if (insetEditor is null)
        {
            insetEditor = code;
            paddingBeforeFind = code.Padding;
        }
        var padding = paddingBeforeFind with { Top = paddingBeforeFind.Top + height };
        if (MathF.Abs(code.Padding.Top - padding.Top) < 0.5f) return;
        code.Padding = padding;
        code.RevealCaret(center: true);
    }

    // Keep source order for keyboard traversal and wide layout. Compact visual groups keep dismissal
    // beside the query and navigation paired. Reparenting and group arrays happen only at construction.
    private sealed class FindBarLine : StackPanel
    {
        internal float AvailableWidth = 620;
        // Every part on one line, the chevron 26 wide for a target of 24 and more
    internal const float WideWidth = 608;
        internal UIComponent[][] CompactGroups = [];
        internal bool BreakAfterFirstGroup;

        internal static FindBarLine Take(StackPanel original, int index)
        {
            var line = new FindBarLine { Anchor = original.Anchor, Pivot = original.Pivot, Visible = original.Visible };
            UIComponent parent = original.Parent!;
            while (original.Children.Count > 0)
                line.Add(original.Children[0]);
            parent.Remove(original);
            parent.Insert(index, line);
            return line;
        }

        protected override Vector2 Measure(UISkin skin) => Layout(default, arrange: false);

        protected override void Arrange(UIRect content) => Layout(content, arrange: true);

        private Vector2 Layout(UIRect content, bool arrange)
        {
            float x = 0, y = 0, height = 0, width = 0;
            if (AvailableWidth >= WideWidth)
            {
                foreach (UIComponent child in ChildSpan)
                    Place(child);
            }
            else
            {
                for (int i = 0; i < CompactGroups.Length; i++)
                {
                    UIComponent[] group = CompactGroups[i];
                    float groupWidth = -2;
                    foreach (UIComponent child in group)
                        if (child.Visible) groupWidth += child.DesiredSize.X + 2;
                    if (x > 0 && ((BreakAfterFirstGroup && i == 1) || x + groupWidth > AvailableWidth))
                        NextLine();
                    foreach (UIComponent child in group)
                        Place(child);
                }
            }
            return new Vector2(width, y + height);

            void NextLine()
            {
                y += height + 4;
                x = height = 0;
            }

            void Place(UIComponent child)
            {
                if (!child.Visible) return;
                Vector2 size = child.DesiredSize;
                if (x > 0 && x + size.X > AvailableWidth)
                    NextLine();
                if (arrange)
                    child.ArrangeTree(UIRect.FromCenter(new Vector2(content.Min.X + x + size.X / 2, content.Max.Y - y - size.Y / 2), size));
                width = MathF.Max(width, x + size.X);
                x += size.X + 2;
                height = MathF.Max(height, size.Y);
            }
        }
    }

    private void UpdateFindCount()
    {
        CodeEditor? target = findEditor ?? ActiveFindTarget();
        if (target is null)
            return;

        bool error = target.FindError is not null && findOptions.Regex;
        int count = lastFind.Length == 0 ? -1 : target.FoundCount;
        int index = count > 0 ? target.FoundIndex : -1;
        if (findCountShown == (index, count, error))
            return;

        findCountShown = (index, count, error);
        findCount.Text = error ? context.Strings.Said("find.bad_regex")
            : count < 0 ? string.Empty
            : count == 0 ? context.Strings.Said("find.none")
            : index < 0 ? context.Strings.Said("find.count", ("count", HexText.Count("result", count)))
            : context.Strings.Said("find.of", ("index", (index + 1).ToString()), ("count", count.ToString()));
        findCount.Color = error || count == 0 ? context.Panels.Error : context.Panels.Dim;
    }
}
