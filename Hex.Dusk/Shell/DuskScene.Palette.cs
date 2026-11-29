using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dusk;

// The command palette (Ctrl+Shift+P), every command there is in a list that narrows as it is typed into, with its key,
// and the chooser it is shown in, which whatever else wants a few letters to pick from (a profile, a theme) uses too.
internal sealed partial class DuskScene
{
    private UIDialog? chooser;

    // The commands used last, over the rest of the palette, kept in Dusk's home (a self test has a home of its own)
    private UIRecentList? recentCommands;
    private UIRecentList RecentCommands => recentCommands ??= new(Path.Combine(TerminalFiles.UserFolder, "recent_commands.txt"));

    /// <summary>Ctrl+Shift+P, every command with its key, a few letters narrow it down.</summary>
    private void CommandPalette()
    {
        // A title once, the first command that has it with its key. Close pane is on two keys, and said twice it read as
        // two things
        var choices = new List<UIChoice>();
        var titles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (TerminalCommand command in host.Commands.All)
        {
            // Tab 1 to Tab whatever stay on their keys, nobody looks one up in here and they just cluttered the list
            if (IsTabNumber(command.Name))
                continue;

            if (!titles.Add(command.Title))
                continue;

            string name = command.Name;
            choices.Add(new UIChoice(command.Title, () => Run(name)) { Keys = command.Key, Icon = CommandIcon(command.Name) });
        }

        // Every look there is, Hex's and the user's, a few letters away like everything else (see DuskScene.Looks)
        foreach (Hex.Shell.HexLook look in Hex.Shell.HexLooks.All(new Hex.Core.HexSettings(host.Settings.Path)))
        {
            Hex.Shell.HexLook picked = look;
            choices.Add(UIChoice.Of(HexText.Get("looks.command", ("name", look.Name)), () => PickLook(picked)) with { Icon = "color-mode" });
        }

        // The picture behind the terminals laid out with the mouse, see DuskScene.BackdropArrange
        choices.Add(UIChoice.Of(HexText.Get("settings_palette.arrange_backdrop"), ArrangeBackdrop) with { Icon = "layout" });

        ChooseFrom(HexText.Get("dusk_chrome.command_palette"), HexText.Get("dusk_chrome.palette_hint"), choices, RecentCommands, inlineCalc: true);
    }

    // Menu-wired commands share their glyph with the menu. Names, rather than translated titles, identify the
    // remaining built-ins; unknown extension actions still get a recognizable command glyph.
    private string CommandIcon(string name)
    {
        foreach (var (item, command) in wiredItems)
            if (string.Equals(command, name, StringComparison.OrdinalIgnoreCase))
                return item.Icon;

        return name switch
        {
            "next_tab" or "move_tab_right" or "next_command" => "arrow-right",
            "previous_tab" or "move_tab_left" or "previous_command" => "arrow-left",
            "rename_pane" => "edit",
            "zoom_pane" or "quake" => "screen-normal",
            "settings" or "tui_settings" => "settings-gear",
            "dawn_mode" or "tui_repl" => "code",
            "copy" or "copy_output" => "copy",
            "paste" => "paste",
            "clear" or "clear_history" => "trash",
            "history_toggle" or "list_commands" => "history",
            "find" or "find_next" or "find_previous" or "history_search" => "search",
            "rerun" => "play",
            "tui_files" => "folder",
            "tui_help" => "info",
            _ when name.StartsWith("new_tab_", StringComparison.Ordinal) => "add",
            _ when name.StartsWith("split_right_", StringComparison.Ordinal) || name == "run_in_split" => "split-horizontal",
            _ when name.StartsWith("theme_", StringComparison.Ordinal) => "color-mode",
            _ when name.StartsWith("swap_pane_", StringComparison.Ordinal) => "layout",
            _ when name.StartsWith("scroll_", StringComparison.Ordinal) => "list-selection",
            _ => "extensions"
        };
    }

    /// <summary>Whether a command is one of the core plugin's tab_1, tab_2 and so on, which pick a tab by its number.</summary>
    private static bool IsTabNumber(string name) =>
        name.Length > 4 && name.StartsWith("tab_", StringComparison.Ordinal) && name.Skip(4).All(char.IsAsciiDigit);

    /// <summary>
    /// Helper method to ask for one of a list of things, Hex.Shell's chooser (the same Dawn asks with), narrowed down by
    /// what is typed, enter, the first button or a double click picks.
    /// </summary>
    private void ChooseFrom(string title, string message, List<(string Text, Action Picked)> choices, UIRecentList? recent = null, bool inlineCalc = false)
        => ChooseFrom(title, message, UIChooser.Rows(choices), recent, inlineCalc);

    private void ChooseFrom(string title, string message, List<UIChoice> choices, UIRecentList? recent = null, bool inlineCalc = false)
    {
        if (chooser is { IsOpen: true })
            chooser.Close();

        UIChooser.OnInlineEvaluate = inlineCalc ? EvaluateSpotlightChoice : null;
        chooser = UIChooser.Show(chrome, title, message, choices, recent: recent);
        UIDialog opened = chooser;
        opened.Closed += () =>
        {
            if (ReferenceEquals(chooser, opened))
                UIChooser.OnInlineEvaluate = null;
        };
    }

    /// <summary>Evaluates math expressions, color literals, and developer unit conversions inline in Dusk's Command Palette.</summary>
    private UIChoice? EvaluateSpotlightChoice(string query)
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
}
