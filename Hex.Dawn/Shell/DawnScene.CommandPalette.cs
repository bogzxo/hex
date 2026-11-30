using System.Numerics;

using Horizon.Engine;
using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// The command palette (Ctrl+Shift+P), every item of every menu that means something right now in a list that narrows as
// it is typed into, and the list it's shown in, which whatever else wants a few letters to pick from uses too.
internal sealed partial class DawnScene
{
    /* The command palette */

    /// <summary>
    /// Ctrl+Shift+P, every item of every menu there is right now in a list that narrows as it is typed into, with the
    /// menus it is in and its keys, the way VS Code's does.
    /// </summary>
    private void CommandPalette() =>
        ChooseFrom(Said("palette.title"), Said("palette.message"), PaletteChoices(), recent: RecentCommands, inlineCalc: true);

    /// <summary>
    /// The palette's commands each written as one line, <c>"File: Save   (Ctrl+S)"</c>, the way they were before rows had
    /// parts, for whatever looks one up by what it says.
    /// </summary>
    private List<(string Text, Action Picked)> AllCommands() => [.. PaletteChoices().Select(choice => (choice.Id, choice.Picked))];

    /// <summary>
    /// Every item of every menu that means something right now, and what the extensions added. The menu goes quiet in
    /// front, the keys as keycaps and the item's own icon in front of it all. Each is known by the text it was written as
    /// before rows had parts (UIChoice.Id), so the commands picked last before still go over the rest.
    /// </summary>
    private List<UIChoice> PaletteChoices()
    {
        List<UIChoice> commands = [];
        foreach (Menu bar in menu.Menus)
        {
            if (bar.IsVisible is { } shown && !shown())
                continue;

            foreach (var (item, path) in bar.Everything())
            {
                if ((item.IsVisible?.Invoke() ?? true) && (item.IsEnabled?.Invoke() ?? true))
                    commands.Add(new UIChoice(item.Label, item.OnPicked!) { Quiet = path, Keys = item.Shortcut, Icon = item.Icon });
            }
        }

        commands.AddRange(UIChooser.Rows([.. extensions.Commands()]).Select(choice => choice with { Icon = "extensions" }));
        commands.AddRange(tasks.AutomationChoices());
        if (OperatingSystem.IsMacOS()) commands.Add(new UIChoice("List Delivered Notifications", ListMacNotifications) { Quiet = "Developer" });
        commands.AddRange(UIChooser.Rows(SettingsPaletteCommands()).Select(choice => choice with { Icon = "settings-gear" }));
        commands.AddRange(UIChooser.Rows(LinkPaletteCommands()).Select(choice => choice with { Icon = "link" }));

        // The terminal's commands, the same ones Dusk has, under a heading of their own, a title once (Dusk's palette has why)
        terminals.EnsureStarted();
        var titles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        string terminal = Said("palette.terminal");
        foreach (TerminalCommand command in terminals.Commands.All)
        {
            if (!titles.Add(command.Title))
                continue;

            string name = command.Name;
            commands.Add(new UIChoice(HexText.TitleCase(command.Title), () =>
            {
                ShowPanel(CONSOLE_PAGE);
                terminals.Run(name);
            }) { Quiet = terminal, Keys = command.Key, Icon = "terminal" });
        }

        return commands;
    }

    /// <summary>
    /// Helper method to ask for one of a list of things, Hex.Shell's chooser (the same Dusk asks with), narrowed down by
    /// what is typed, enter, the first button or a double click picks.
    /// </summary>
    /// <param name="shortestFirst">Whether what is left is put shortest first, the nearest to what was typed for a file's name.</param>
    /// <param name="prefixed">
    /// Other lists for what is typed starting with a character of their own, VS Code's quick open (> for commands, @ for
    /// something in the file), null for the list the dialog started with. The rest of what is typed narrows them down.
    /// </param>
    /// <param name="recent">The ones picked last, over the rest and remembered in it, the palette's commands, quick open's files.</param>
    private void ChooseFrom(string title, string message, List<(string Text, Action Picked)> choices, bool shortestFirst = false,
        Func<char, List<UIChoice>?>? prefixed = null, UIRecentList? recent = null, string typed = "", bool inlineCalc = false) =>
        ChooseFrom(title, message, UIChooser.Rows(choices), shortestFirst, prefixed, recent, typed, inlineCalc: inlineCalc);

    /// <summary>The same with rows in their parts, a symbol, a folder or an author dim after, each piece of a commit in its colour.</summary>
    /// <param name="searched">The lists searched off the editor's thread rather than narrowed down, by prefix, Go to All's.</param>
    private void ChooseFrom(string title, string message, List<UIChoice> choices, bool shortestFirst = false,
        Func<char, List<UIChoice>?>? prefixed = null, UIRecentList? recent = null, string typed = "", Func<char, UIChoiceSearch?>? searched = null,
        Action? escaped = null, string chosen = "", bool inlineCalc = false)
    {
        if (textDialog is { IsOpen: true })
            textDialog.Close();

        UIChooser.OnQuickLook = HandleChooserQuickLook;
        UIChooser.OnInlineEvaluate = inlineCalc ? EvaluateSpotlightChoice : null;
        textDialog = UIChooser.Show(chrome, title, message, choices, "@choose.placeholder", shortestFirst, prefixed, recent, typed, searched, escaped, chosen);
        UIDialog opened = textDialog;
        opened.Closed += () =>
        {
            if (ReferenceEquals(textDialog, opened))
            {
                UIChooser.OnInlineEvaluate = null;
                if (quickLookFromPalette)
                    CloseQuickLook();
            }
        };
    }

    /// <summary>Evaluates math expressions, color literals, and developer unit conversions as a Spotlight row inside scoped palettes.</summary>
    internal UIChoice? EvaluateSpotlightChoice(string query)
    {
        if (!HexSpotlightCalc.TryEvaluate(query, out SpotlightCalcResult res))
            return null;

        string copyText = res.CopyText;
        return new UIChoice($"= {res.Answer}", () =>
        {
            UIClipboard.Copy(copyText);
            Say($"Copied {copyText}");
        })
        {
            Id = $"__spotlight:{copyText}",
            Detail = res.Secondary,
            Quiet = "Spotlight",
            Keys = "Enter to Copy",
            Icon = res.Icon,
            IconColor = res.SwatchColor,
            Preview = res.MarkdownDetail
        };
    }

    /// <summary>
    /// A chooser hung from a place (a status bar item, a chip) rather than from the top of the window, null for the top.
    /// <paramref name="escaped"/> runs when escape closes it, to go back to what opened it.
    /// </summary>
    internal void ChooseAt(string title, string message, List<UIChoice> choices, UIRect? anchor, Action? escaped = null, string typed = "", string chosen = "")
    {
        ChooseFrom(title, message, choices, typed: typed, escaped: escaped, chosen: chosen);
        if (anchor is { IsEmpty: false } where && textDialog is { IsOpen: true } shown)
            shown.PlaceAt(where.Min, where.Height);
    }

    /// <summary>The same for rows written the old way.</summary>
    internal void ChooseAt(string title, string message, List<(string Text, Action Picked)> choices, UIRect? anchor, Action? escaped = null) =>
        ChooseAt(title, message, UIChooser.Rows(choices), anchor, escaped);

    /// <summary>Where a component is, in the window's units, for anchoring a chooser to it. Null before it has been laid out.</summary>
    internal UIRect? AnchorOf(UIComponent component)
    {
        if (component.Module is not { } from || component.Bounds.IsEmpty)
            return null;

        Vector2 a = chrome.ToLocal(from.ToWorld(component.Bounds.Min)), b = chrome.ToLocal(from.ToWorld(component.Bounds.Max));
        return new UIRect(Vector2.Min(a, b), Vector2.Max(a, b));
    }

    void IWindows.Choose(string title, string message, List<UIChoice> choices) => ChooseFrom(title, message, choices);

    void IWindows.ChooseAtCaret(string title, string message, List<UIChoice> choices, CodeEditor editor)
    {
        ChooseFrom(title, message, choices);

        // Under the caret's line, put from the editor's module into the one the list is in. An editor that hasn't been
        // drawn yet has nowhere to say, the list hangs from the top as ever
        if (textDialog is not { IsOpen: true } shown || editor.Module is not { } from || editor.CaretLineHeight <= 0.0f)
            return;

        float half = editor.CaretLineHeight * 0.5f;
        Vector2 under = chrome.ToLocal(from.ToWorld(editor.CaretPoint - new Vector2(0.0f, half)));
        Vector2 over = chrome.ToLocal(from.ToWorld(editor.CaretPoint + new Vector2(0.0f, half)));
        shown.PlaceAt(under, over.Y - under.Y);
    }
}
