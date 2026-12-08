using System.Numerics;

using Hex.Core.Modules;
using Hex.Shell;

using Horizon.Engine;
using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// The menu bar and the toolbar. The bar's menus are declared here and filled by the parts of the editor, each adding its
// own commands and keys (UICommands), the window's own are here. Only what means something for what is open is on the
// bar, the Layout menu is the designer's. Every item of every menu in a list is CommandPalette, their keys put where
// somebody wants them is Keys.
internal sealed partial class DawnScene
{
    private void AddInterfaceSoundsCommand()
    {
        MenuItem sounds = commands.Add("View/appearance", "Toggle Interface Sounds", ToggleInterfaceSounds, icon: "unmute");
        sounds.PaletteOnly = true;
        sounds.IsChecked = () => HexAcoustics.Enabled;
    }

    private void ToggleInterfaceSounds()
    {
        HexAcoustics.Enabled = !HexAcoustics.Enabled;
        if (HexAcoustics.Enabled)
            HexAcoustics.Play(HexAcousticKind.Detent);
        Say(HexAcoustics.Enabled ? "Interface sounds enabled." : "Interface sounds muted.");
    }

    private void WireToolbar()
    {
        layout.Get<Button>("play_button").OnPressed = RunOrPlay;
        WireRunTarget();
        WireExplorerMenu();
    }

    /// <summary>
    /// What the explorer's menu does with the rest of the editor, Open in Terminal a terminal tab in the folder and Find in
    /// Folder the search view looking only in it.
    /// </summary>
    private void WireExplorerMenu()
    {
        explorer.OpenTerminalIn = folder =>
        {
            ShowPanel(CONSOLE_PAGE);
            terminalPanel.NewTab(terminals.UsualProfile, folder);
        };

        explorer.FindInFolder = (_, scope) =>
        {
            FindInFiles();
            if (searchView is null)
                return;

            ShowSearchScope(true);
            searchInclude.Text = scope;
            if (searchQuery.Text.Length > 0)
                SearchNow();
        };
    }

    /// <summary>
    /// F5, the file run, or the entrances of a layout played in its designer. A file that isn't HIDL runs the run task,
    /// and with no run task Set Up F5 comes up for it. It was run as HIDL, which no D or Python ever was. Something picked
    /// beside the Run button runs instead of the file (DawnScene.RunTarget), unless a layout is in its designer.
    /// </summary>
    private void RunOrPlay()
    {
        // A layout is played in its designer whichever of its views is up, its code goes over to the designer first
        bool playsLayout = InDawnDesigner || (InDawnCode && LayoutShown);
        if (!debugger.DebugStopped && !playsLayout && RunChosen(debug: true))
            return;
        if (HexDebugging.IsDebuggerSourcePath(document.Path))
        {
            if (debugger.DebugStopped) debugger.DebugOrContinue();
            else if (!debugger.Debugging) Say(Said("debugging.source_cannot_run"));
            return;
        }

        // C# and D are debugged when there's a debugger to do it with (netcoredbg, lldb-dap), breakpoints or not, the way F5
        // is in VS Code, and Ctrl+F5 runs without it. While something is being debugged F5 goes on from where it stopped.
        // D was only debugged with a breakpoint and C# always, F5 meant two things. Without netcoredbg the first F5 installs
        // it and goes on into the debug session (HexDebugging.InstallingFirst), and only where it can't be installed does F5
        // build and run C# the way any other program is, saying once that it isn't being debugged
        bool debuggable = debugger.CanDebug(document.Path);
        if (!playsLayout && HexDebugging.IsCSharp(document.Path) && !debuggable && !debugger.DebugStopped)
        {
            if (debugger.InstallingFirst(RunOrPlay))
                return;
            debugger.SayRunWithoutDebugger();
        }

        if (debugger.DebugStopped || (!playsLayout && (debuggable || HexDebugging.IsPython(document.Path)))) debugger.DebugOrContinue();
        else if (playsLayout)
        {
            // Code that doesn't build stays up with what's wrong with it said, there is nothing to play yet
            if (!InDawnDesigner)
                SwitchView(HexView.Design);
            if (InDawnDesigner)
                designer?.PlayIntros();
        }
        else if (document.IsText && document.Path is { } path && !IsHidl(path))
        {
            if (tasks.RunTaskFor(path) is { } task) tasks.Run(task);
            else tasks.SetUpRun(path);
        }
        else running.RunCode();
    }

    /// <summary>
    /// Ctrl+F5, the file run without the debugger, its run task in the terminal (Set Up F5 when there isn't one), VS Code's
    /// key for it. A HIDL file has its behaviour run, the runner, as Ctrl+F5 always did.
    /// </summary>
    private void RunWithoutDebugging()
    {
        if (InDawnDesigner || RunChosen(debug: false))
            return;
        if (HexDebugging.IsDebuggerSourcePath(document.Path)) { Say(Said("debugging.source_cannot_run")); return; }

        if (document.IsText && document.Path is { } path && !IsHidl(path))
        {
            if (tasks.RunTaskFor(path) is { } task) tasks.Run(task);
            else tasks.SetUpRun(path);
        }
        else
        {
            running.OpenRunner();
        }
    }

    // Whether a file is HIDL, which F5 runs itself, by its extension
    private static bool IsHidl(string path) =>
        Path.GetExtension(path).ToLowerInvariant() is ".hor" or ".jab" or ".hex-workspace";

    /// <summary>
    /// The menus of the bar and their groups, before anything adds its commands to them. Everything the editor does that
    /// isn't done to something on screen directly is a command of one of these, added by the part that does it. No menu
    /// lists more than twenty rows (the menus self-test holds it to that), what's rarer goes in a menu of its own inside
    /// one or only in the command palette.
    /// </summary>
    private void DeclareMenus()
    {
        commands.Declare("File", "new", "open", "save", "close", "path", "workspace", "exit");
        commands.Declare("Edit", "history", "clipboard", "selection", "find", "files", "comment");
        commands.Declare("Selection", "select", "lines", "carets");
        if (HexModules.IsEnabled(HexModuleId.Designer))
            commands.Declare("Layout", "add", "group", "move", "select", "screen", "skin");
        if (HexModules.IsEnabled(HexModuleId.Notebooks))
            commands.Declare("Notebook", "run", "cells", "clear", "export", "kernel");
        commands.Declare("View", "palette", "sides", "panels", "appearance", "editor");
        commands.Declare("Go", "places", "open", "symbols", "problems");
        // The debugger's own groups first, the session, stepping through it and what's looked at on the way, then
        // running without it
        commands.Declare("Run", "debug", "step", "inspect", "run", "tasks", "check", "apply");
        commands.Declare("Test", "tests");
        commands.Declare("Terminal", "terminals", "tasks", "pane", "options");
        commands.Declare("Git", "commit", "conflicts", "operation", "menus", "settings");
        // The agents' own menu, bringing them up or asking one about the code, going between their chats, what the harness
        // saved, and their data on the disk. Not there at all with Agentic or No AI off, nothing goes in it
        if (HexModules.IsEnabled(HexModuleId.Agentic))
            commands.Declare("Agents", "open", "chats", "harness", "data");
        commands.Declare("Help", "help", "developer", "about");

        // The menus inside the bar's, each after what is added to the group it's in
        commands.DeclareSubmenu("File/new", "make", Said("menus.new"), "new-file");
        commands.DeclareSubmenu("File/new", "scratch", Said("menus.scratchpads"), "note");
        commands.DeclareSubmenu("File/workspace", "workspace", Said("menus.workspace"), "folder-library");
        commands.DeclareSubmenu("File/workspace", "prefs", Said("menus.preferences"), "settings-gear", "main", "files");
        commands.DeclareSubmenu("Run/debug", "cmake", Said("menus.cmake"), "tools");
        commands.DeclareSubmenu("Run/inspect", "breakpoints", Said("menus.breakpoints"), "debug-breakpoint");
        commands.DeclareSubmenu("Run/inspect", "views", Said("menus.debug_views"), "debug-console");
        commands.DeclareSubmenu("View/appearance", "look", Said("menus.appearance"), "layout", "screen", "parts", "zoom");
        if (HexModules.IsEnabled(HexModuleId.Designer))
            commands.DeclareSubmenu("Layout/skin", "debugger", Said("menus.layout_debugger"), "debug", "switch", "options");
        commands.DeclareSubmenu("Git/menus", "changes", Said("menus.git_changes"), "diff", "open", "file", "all");
        commands.DeclareSubmenu("Git/menus", "commit", Said("menus.git_commit"), "git-commit", "commit", "fix", "flags");
        commands.DeclareSubmenu("Git/menus", "branches", Said("menus.git_branches"), "git-branch", "switch", "change", "commits");
        commands.DeclareSubmenu("Git/menus", "remote", Said("menus.git_remote"), "cloud", "sync", "publish");
        commands.DeclareSubmenu("Git/menus", "stash", Said("menus.git_stash"), "git-stash", "stash", "pick");
        commands.DeclareSubmenu("Git/menus", "history", Said("menus.git_history"), "history");
        commands.DeclareSubmenu("Git/menus", "tags", Said("menus.git_tags"), "tag");
        if (HexModules.IsEnabled(HexModuleId.Agentic))
            commands.DeclareSubmenu("Agents/data", "agent_data", Said("agent_data.title"), "database", "folder", "usage", "clean");
        commands.DeclareSubmenu("Help/developer", "developer", Said("menus.developer"), "tools");
        AddFramePacingCommand();
    }

    /// <summary>
    /// The commands of the window itself, the palette, the sides and the panel, what's shown and how big, and leaving.
    /// The ones with control work whatever is going on, the others keep out of the way while something is being typed.
    /// </summary>
    private void AddWindowCommands()
    {
        commands.Add("View/palette", Said("menus.command_palette"), CommandPalette, "Ctrl+Shift+P", "symbol-misc", UIKeyUse.BoundWhileTyping);
        commands.Bind(Key.F1, CommandPalette, whileTyping: true);

        // VS Code's keys for the side bar, the panel and the command palette (Source Control is git's, HexGit)
        commands.Add("View/sides", Said("menus.explorer"), explorer.ShowExplorer, "Ctrl+Shift+E", "files", UIKeyUse.BoundWhileTyping);
        commands.Add("View/sides", Said("menus.search"), () => ShowSide(HexSide.Search), icon: "search");
        commands.Add("View/sides", Said("menus.debug"), () => ShowSide(HexSide.Debug), icon: "debug-alt");
        commands.Add("View/sides", Said("menus.outline"), explorer.ShowOutline, "Ctrl+Shift+O", "list-tree", UIKeyUse.BoundWhileTyping).IsVisible = () => InDawn && !InDawnDesigner;
        commands.Add("View/sides", Said("menus.toolbox"), explorer.ShowOutline, "Ctrl+Shift+O", "layout").IsVisible = () => InDawnDesigner;
        commands.Add("View/panels", Said("menus.problems"), () => ShowPanelAsked(PROBLEMS_PAGE), icon: "error");
        commands.Add("View/panels", Said("menus.output"), () => ShowPanelAsked(OUTPUT_PAGE), icon: "output");

        // Ctrl+` is bound on its own with the terminal's keys (BuildTerminal), the menu only says it
        commands.Add("View/panels", Said("menus.terminal"), ToggleTerminalFocus, "Ctrl+`", "terminal");

        // VS Code's chord for Zen Mode, F11 was Step Into's too and the keys window had the two in conflict out of the box.
        // F11 still goes quiet when nothing is being debugged, see BuildQuiet
        commands.Add("View/appearance/look:screen", Said("menus.zen_mode"), ToggleQuiet, "Ctrl+K Z", "screen-full", UIKeyUse.BoundWhileTyping).IsChecked = () => Quiet;
        MenuItem sideBarToggle = commands.Add("View/appearance/look:parts", Said("menus.side_bar"), ToggleSideBar, "Ctrl+B", "layout-sidebar-left", UIKeyUse.BoundWhileTyping);
        sideBarToggle.IsChecked = () => left.Shown;
        sideBarToggle.IsEnabled = () => InDawn;
        MenuItem panelToggle = commands.Add("View/appearance/look:parts", Said(HexWhatsChanged.PanelCommand), TogglePanel, "Ctrl+J", "layout-panel", UIKeyUse.BoundWhileTyping);
        panelToggle.IsChecked = () => PanelOpen;
        panelToggle.IsEnabled = () => InDawn;
        releaseCommands.Add(HexWhatsChanged.PanelCommand, panelToggle);
        // Not in Agentic, which covers the body and has Ctrl+Alt+B for its fleet: the two share the key, each in its face
        MenuItem properties = commands.Add("View/appearance/look:parts", Said("menus.properties"), ToggleProperties, "Ctrl+Alt+B", "layout-sidebar-right", UIKeyUse.BoundWhileTyping);
        properties.IsChecked = () => right.Shown;
        properties.IsEnabled = () => InDawn;

        MenuItem wordWrap = commands.Add("View/editor", Said("menus.word_wrap"), ToggleWrap, "Alt+Z", "word-wrap", UIKeyUse.BoundWhileTyping);
        wordWrap.IsChecked = () => settings.WrapCode;
        wordWrap.IsEnabled = () => InDawn;
        commands.Add("View/editor", Said("menus.code_in_hack"), codeEditing.ToggleCodeFont, string.Empty, "text-size").IsChecked = () => settings.CodeFont.Length > 0;
        MenuItem splitEditor = commands.Add("View/editor", Said("menus.split_editor"), ToggleSplit, "Ctrl+\\", "split-horizontal", UIKeyUse.BoundWhileTyping);
        splitEditor.IsChecked = () => Split;
        splitEditor.IsEnabled = () => InDawn;

        // Tab out of the code to the rest of the window, see DawnScene.TabFocus
        commands.Add("View/editor", Said("menus.tab_moves_focus"), ToggleTabMovesFocus, "Ctrl+M", "arrow-right", UIKeyUse.BoundWhileTyping).IsChecked = () => tabMovesFocus;

        // F7 flips a layout between its designer and its code, the way Visual Studio's designers go
        commands.Add("View/editor", Said("menus.toggle_designer_code"), ToggleView, "F7", "layout", UIKeyUse.BoundWhileTyping).IsEnabled =
            () => InDawn && (!document.IsText || IsNotebook(document) || IsMarkdown(document) || running.HasTable || ViewsFor(document).Any());

        // The size of everything, beside Appearance rather than inside it, a menu in a menu in a menu is a long way down
        Menu size = commands.AddMenu("View/appearance", Said("menus.interface_size"), "zoom-in");
        foreach (float scale in Scales)
            size.Add(DescribeSize(scale), () => SetInterfaceSize(scale, remember: true)).IsChecked = () => compositor.Scale == scale;

        // The layout debugger and layout skin menu belong to the Designer module
        if (HexModules.IsEnabled(HexModuleId.Designer))
        {
            layoutDebugger?.AddTo(commands, "Layout/skin/debugger:switch", "Layout/skin/debugger:options",
                () => Say(layoutDebugger.IsOn ? Said("menus.layout_debugger_on") : Said("menus.layout_debugger_off")));

            // The skin the layouts are shown in, every one there is under Assets/uix and every theme of each, a menu a skin.
            // It is the game's setting (UISkins) and not the editor's own, a layout looks here the way it will in a game set
            // to the same, and the editor itself stays in its flat one
            AddSkins(commands.AddMenu("Layout/skin", Said("menus.layout_skin"), "paintcan"));
        }

        // The canvas in the designer, the code in code, each with a zoom of its own. Strictly scoped to Dawn so zooming in Noon doesn't mutate hidden Dawn views.
        commands.Bind(Key.Number0, () => { if (!InDawn) return; if (InDawnDesigner) designer?.ZoomToFit(); else if (InDawnCode || InDawnNotebook) ZoomCode(0.0f); }, control: true, whileTyping: true);
        commands.Bind(Key.Equal, () => { if (!InDawn) return; if (InDawnDesigner) designer?.ZoomCanvasIn(); else if (InDawnCode || InDawnNotebook) ZoomCode(CODE_ZOOM_STEP); }, control: true, whileTyping: true);
        commands.Bind(Key.Minus, () => { if (!InDawn) return; if (InDawnDesigner) designer?.ZoomCanvasOut(); else if (InDawnCode || InDawnNotebook) ZoomCode(1.0f / CODE_ZOOM_STEP); }, control: true, whileTyping: true);

        // Nothing types an F5, so it plays the entrances from a text box as well, see RunOrPlay
        commands.Bind(Key.F5, RunOrPlay, whileTyping: true, shift: false);

        AddTerminalCommands();

        // Closed for real, asking first about anything unsaved, where the window's x only hides a Hex that stays running
        // A Mac has Hex, Quit Hex in its menu bar for that, and no Alt+F4
        commands.Add("File/exit", Said("menus.exit"), Quit, "Alt+F4", "close").IsVisible = () => ExitShown(OperatingSystem.IsMacOS(), MacMenuIsNative);
    }

    /// <summary>
    /// The Terminal menu, the panel's terminals and Dusk. The keys Hex binds itself (BuildTerminal) are only said here,
    /// the ones of the terminal's own commands go off inside a terminal.
    /// </summary>
    private void AddTerminalCommands()
    {
        commands.Add("Terminal/terminals", Said("terminal_menu.new_terminal"), NewTerminal, "Ctrl+Shift+`", "add");
        commands.Add("Terminal/terminals", Said("terminal_menu.new_with_profile"), () => InTerminal(terminals.NewTabWith), icon: "terminal");
        commands.Add("Terminal/terminals", Said("terminal_menu.split"), () => InTerminal(() => terminals.Run("split_right")), icon: "split-horizontal");
        commands.Add("Terminal/terminals", Said("menus.dusk_terminal"), SwapMode, "Ctrl+Alt+Shift+D", "terminal", UIKeyUse.BoundWhileTyping);
        commands.Add("Terminal/pane", Said("terminal_menu.clear"), () => InTerminal(() => terminals.Run("clear")), icon: "clear-all");
        commands.Add("Terminal/pane", Said("terminal_menu.rename"), () => InTerminal(() => terminals.Run("rename_tab")), icon: "edit");
        commands.Add("Terminal/pane", Said("terminal_menu.kill"), () => InTerminal(() => terminals.Run("close_tab")), icon: "trash")
            .IsEnabled = () => terminalPanel.Tabs.Count > 0;
        commands.Add("Terminal/options", Said("terminal_menu.settings"), () => Open(TerminalFiles.Settings()), icon: "settings-gear");
    }

    // The terminal page up with a terminal in it and the keyboard there, then something done to it
    private void InTerminal(Action then)
    {
        ShowPanel(CONSOLE_PAGE);
        FocusTerminal();
        then();
    }
}
