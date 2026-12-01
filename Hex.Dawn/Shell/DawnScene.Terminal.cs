using System.Numerics;

using Horizon.HIDL.Library;
using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// The terminal page of the panel under the editor, Dusk's terminal in Hex. It is the engine's TerminalPanel on the
// engine's TerminalHost, the same host Dusk is a window round, so the plugins, the keys, the settings and the history are
// Dusk's (the user's folder, %AppData%\Dusk) and a command written for one is in the other's palette too. The console
// is a profile of it (DawnScene.Console). The first tab opens the first time the page is looked at, in the workspace's
// folder or the file's (start_in in settings.hor). While a terminal has the keyboard Hex's own keys stay out of the
// shell's way, the few that have to work from a terminal (the panel away, F6, Ctrl+`) are terminal commands of Hex's.
internal sealed partial class DawnScene : ITerminalHostUi
{
    private TerminalPanel terminalPanel = null!;
    private TerminalHost terminals = null!;

    // Hex's own commands on the host, owned by this so a plugin can't take them away
    private static readonly object HexOwns = new();

    // The terminal's own files the engine ships (TerminalHost.EnginePlugins and EngineKeys), from Hex's program folder
    private static string EngineTerminal => Path.Combine(Hex.Core.HexHost.ProgramFolder, TerminalHostOptions.ENGINE_ASSETS);

    private void BuildTerminal()
    {
        terminalPanel = layout.Get<TerminalPanel>("terminal");
        HexTerminalStatus.AddLive(statusBar, terminalPanel, () => PanelOpen && bottom.Selected == CONSOLE_PAGE);
        terminals = new TerminalHost(terminalPanel, new TerminalHostOptions
        {
            Name = "hex",
            Version = HexAbout.Version,
            ObjectNames = ["terminal"],
            // The engine's terminal files out of Hex's program folder, which on a tablet isn't where the assemblies are
            PluginFolders = [(Path.Combine(EngineTerminal, "plugins"), true), (Path.Combine(TerminalFiles.UserFolder, TerminalFiles.PLUGINS), false)],
            KeysFiles = [Path.Combine(EngineTerminal, "keys.hor"), TerminalFiles.Keys()],
            SettingsFile = TerminalFiles.Settings(),
            HistoryFile = TerminalFiles.History(),
            Say = (message, error) => Say(message, error),
            Notify = (message, error) => Notify(message, error),
            Ui = this,
            Api = HexTerminalApi,
            ApiFunctions = HexApiFunctions,
            ApiFile = Path.Combine(TerminalFiles.UserFolder, TerminalApiDescription.FILE),
            ProgramFor = profile => profile.Id == HexRunning.CONSOLE_PROFILE ? running.MakeConsole() : null,

            // What a compiler in a terminal says is wrong goes in the Problems panel, until a line is run again
            Problem = (problem, _) => AddTerminalProblem(problem.File, problem.Line, Math.Max(1, problem.Column), problem.Message, problem.Warning, read: true),
            ProblemsCleared = _ => ClearTerminalProblems(),
            SettingsChanged = ApplyTerminalMotion,
            DeferStartup = !options.SelfTest
        });

        // The host closes a pane whose shell ended, except a task's, kept so what it printed can still be read
        Func<TerminalView, int, bool>? hostExited = terminalPanel.OnExited;
        terminalPanel.OnExited = (view, code) =>
        {
            bool kept = TaskShellEnded(view, code);
            return (hostExited?.Invoke(view, code) ?? true) && !kept;
        };

        terminalPanel.OnTabMenu = (tab, point) =>
        {
            var shown = new Menu("terminal tab");
            shown.Add(Said("terminal_menu.rename"), () => terminals.AskRename(tab), icon: "edit");
            shown.Add(Said("terminal_page.split_right"), () => terminals.Run("split_right"), terminals.Commands.KeyOf("split_right"), icon: "split-horizontal");

            // Ending the shell and whatever runs in it goes last, on its own and in the error colour
            shown.AddSeparator();
            shown.Add(Said("terminal_menu.kill"), () => terminalPanel.CloseTab(tab), terminals.Commands.KeyOf("close_tab"), icon: "trash", destructive: true);
            ContextMenu.Show(chrome, point, shown);
        };

        terminals.Blocked = () => chrome.Dialog is not null;
        terminals.Start();
        WirePythonTerminal();
        WireDotnetTerminal();

        // What it says is wrong is underlined in the files that are open too, until they're saved
        diagnosticSources.Add(TerminalDiagnosticsOf);
        documentSaved += ForgetTerminalProblemsOf;
        languages.ServerSaid += ServerSaidOf;

        // The console after the machine's shells, a new terminal is a shell and the console is asked for by name
        terminalPanel.Profiles.Add(new TerminalProfile(Said("terminal_page.console_profile"), string.Empty, "symbol-namespace", HexRunning.CONSOLE_PROFILE) { Kind = TerminalProfileKind.Embedded });
        terminals.Watch();

        // The keys of Hex's that have to work while a terminal has the keyboard, as commands of the terminal so the shell
        // never sees them. A keys.hor can move them like any other
        terminals.Commands.Register("hex_panel", Said("terminal_page.command_panel"), TogglePanel, "Ctrl+J", HexOwns);
        terminals.Commands.Register("hex_terminal", Said("terminal_page.command_terminal"), ToggleTerminalPage, "F6", HexOwns);
        terminals.Commands.Register("hex_terminal_focus", Said("terminal_page.command_terminal_focus"), ToggleTerminalFocus, "Ctrl+`", HexOwns);
        terminals.Commands.Register("hex_new_terminal", Said("terminal_page.command_new_terminal"), NewTerminal, "Ctrl+Shift+`", HexOwns);
        terminals.Commands.Register("hex_run", Said("terminal_page.command_run"), RunOrPlay, "F5", HexOwns);
        terminals.Commands.Register("hex_stop", Said("terminal_page.command_stop"), () => debugger.StopDebugging(), "Shift+F5", HexOwns);
        terminals.Commands.Register("hex_palette", Said("terminal_page.command_palette"), CommandPalette, "F1", HexOwns);
        terminals.Commands.Register("hex_run_to_terminal", Said("terminal_page.command_run_to_terminal"), () =>
        {
            settings.RunToTerminal = !settings.RunToTerminal;
            SaveSettings();
            Say(settings.RunToTerminal ? Said("terminal_page.runs_to_terminal") : Said("terminal_page.runs_to_output"));
        }, string.Empty, HexOwns);

        // And the same keys from the editor
        commands.Bind(Key.F6, ToggleTerminalPage, whileTyping: true);
        commands.Bind(Key.GraveAccent, ToggleTerminalFocus, control: true, whileTyping: true, shift: false);
        commands.Bind(Key.GraveAccent, NewTerminal, control: true, whileTyping: true, shift: true);
    }

    private void ApplyTerminalMotion()
    {
        if (terminals is not null)
            HexMotion.Apply(terminalPanel, terminals.Settings, Appearance.AnimationSpeed);
    }

    /// <summary>F6, the terminal page brought up with the keyboard in it, or the editor back when it is up.</summary>
    private void ToggleTerminalPage()
    {
        if (PanelOpen && bottom.Selected == CONSOLE_PAGE && compositor.Focus is TerminalView)
        {
            FocusEditor();
            return;
        }

        // Asked for by name, by whoever pressed it or ran it (an agent's hex_run_command or hex_key too)
        using HexPanelReveal.Scope asked = HexPanelReveal.AsPerson();
        ShowPanel(CONSOLE_PAGE);
        FocusTerminal();
    }

    /// <summary>Ctrl+`, the panel up on the terminal with the keyboard in it, or away when a terminal has the keyboard.</summary>
    private void ToggleTerminalFocus()
    {
        if (compositor.Focus is TerminalView && PanelOpen)
        {
            CollapsePanel(true);
            FocusEditor();
            return;
        }

        using HexPanelReveal.Scope asked = HexPanelReveal.AsPerson();
        ShowPanel(CONSOLE_PAGE);
        FocusTerminal();
    }

    /// <summary>
    /// A terminal tab for whoever's asking: the person's brought up with the keyboard in it, an agent's opened behind the
    /// tab that's up, the panel and the keyboard left as they are.
    /// </summary>
    private TerminalTab OpenTerminalTab(TerminalProfile? profile, string? folder)
    {
        terminals.EnsureStarted();
        bool quiet = HexPanelReveal.Quiet;
        UIComponent? had = compositor.Focus;
        TerminalTab tab = terminalPanel.NewTab(profile ?? terminals.UsualProfile, folder, background: quiet);
        if (quiet && compositor.Focus != had)
            compositor.Focus = had;
        return tab;
    }

    /// <summary>
    /// A shell for an agent's command when there's none: what the terminal page coming up would have opened (the tabs the
    /// workspace kept, or a shell), opened without it coming up and without the keyboard going there.
    /// </summary>
    private void OpenTerminalsQuietly()
    {
        if (terminalPanel.Tabs.Count > 0)
            return;

        terminals.EnsureStarted();
        UIComponent? had = compositor.Focus;
        if (terminals.Settings.RestoreSessions && explorer.workspace.Terminal is { } kept && TerminalSessions.Restore(terminalPanel, kept, RestoredTerminalProfile))
        {
            if (compositor.Focus != had)
                compositor.Focus = had;
            return;
        }

        terminalPanel.NewTab(terminals.UsualProfile, TerminalFolder(), background: true);
        if (compositor.Focus != had)
            compositor.Focus = had;
    }

    /// <summary>Ctrl+Shift+`, another terminal in the page.</summary>
    private void NewTerminal()
    {
        ShowPanel(CONSOLE_PAGE);
        terminalPanel.NewTab(terminals.UsualProfile, TerminalFolder());
    }

    private void FocusTerminal()
    {
        if (terminalPanel.Tabs.Count == 0)
            terminalPanel.NewTab(terminals.UsualProfile, TerminalFolder());
        else if (terminalPanel.FocusedView is { } view)
            terminalPanel.FocusPane(view);
    }

    private void FocusEditor()
    {
        if (!LayoutTools)
            code.Focus();
        else
            compositor.Focus = null;
    }

    /// <summary>Where a new terminal starts, the workspace's folder or the file's, as the settings say.</summary>
    private string TerminalFolder()
    {
        string? file = document.Path is { } path ? Path.GetDirectoryName(path) : null;
        string? root = explorer.workspace.Folders.FirstOrDefault();
        return terminals.Settings.StartIn == "file" ? file ?? root ?? browseDirectory : root ?? file ?? browseDirectory;
    }

    // Whether the font has been built, which wants a tick with the device up, and the skin the palette was taken from
    private bool terminalFontSet;
    private UISkin? terminalColouredFor;
    private string? terminalPaletteTheme;

    /// <summary>Every tick. The host, the font once, the colours after a change of skin, the first tab when the page is looked at.</summary>
    private void UpdateTerminal(float dt)
    {
        terminals.Update(dt);

        // Only once a terminal is wanted, its page up or a tab made (a task, an agent's), not as Hex starts. Built at the
        // first tick it was half a second of a first launch for a terminal nobody had opened, the code font's box drawing,
        // blocks and braille made into its field
        bool wanted = terminalPanel.Tabs.Count > 0 || (PanelOpen && bottom.Selected == CONSOLE_PAGE);
        if (wanted)
            terminals.EnsureStarted();
        if (!terminalFontSet && wanted && Horizon.Graphics.GraphicsDevice.IsAvailable)
        {
            terminalFontSet = true;
            terminalPanel.Font = UIFont.Shared(Path.Combine(Hex.Core.HexHost.ProgramFolder, "Assets", "fonts", HexCodeEditing.HACK), HexCodeEditing.HACK + ".ttf", HexCodeEditing.CODE_FONT_EM, terminal: true);
        }

        if (compositor.Skin is { } skin && (!ReferenceEquals(skin, terminalColouredFor) || terminalPaletteTheme != Appearance.TerminalTheme))
        {
            terminalColouredFor = skin;
            terminalPaletteTheme = Appearance.TerminalTheme;
            UIPalette palette = Appearance.SystemColors
                ? skin.Palette
                : UISkin.PaletteOf(TOOL_SKIN_DIRECTORY, TOOL_SKIN, terminalPaletteTheme);
            terminalPanel.Palette = TerminalPalette.FromPalette(palette);
            terminalPanel.ApplyPalette();
            if (AcrylicLook)
                DressTerminalBackdrop(terminalPanel, HasWindowsBackdrop);
        }

        // The page looked at with nothing in it opens the tabs the workspace kept, or a shell, nothing is started before
        // somebody wants one
        if (terminalPanel.Tabs.Count == 0 && PanelOpen && bottom.Selected == CONSOLE_PAGE && terminalFontSet && !options.SelfTest)
            OpenTerminals();

        UpdateTerminalSession(dt);
        UpdateTerminalPredictions();
    }

    /// <summary>The tabs the workspace kept when the settings say so and there are any, a shell in the workspace's folder otherwise.</summary>
    private void OpenTerminals()
    {
        if (terminals.Settings.RestoreSessions && explorer.workspace.Terminal is { } kept && TerminalSessions.Restore(terminalPanel, kept, RestoredTerminalProfile))
        {
            return;
        }

        terminalPanel.NewTab(terminals.UsualProfile, TerminalFolder());
    }

    // The tabs and splits as they were last kept, worked out every tick without allocating, and the workspace written a
    // few seconds after they changed
    private int terminalShape;
    private float terminalKeepIn = -1.0f;

    private void UpdateTerminalSession(float dt)
    {
        int shape = terminalPanel.Tabs.Count * 7919 + terminalPanel.CurrentIndex;
        for (int i = 0; i < terminalPanel.Tabs.Count; i++)
            shape = shape * 31 + terminalPanel.Tabs[i].Tree.Count;

        if (shape != terminalShape)
        {
            terminalShape = shape;
            if (terminalPanel.Tabs.Count > 0)
                terminalKeepIn = 3.0f;
        }

        if (terminalKeepIn > 0.0f && (terminalKeepIn -= dt) <= 0.0f)
            explorer.KeepWorkspace();
    }

    /* What Hex adds to the terminal object */

    /// <summary>What Hex adds, for api.hor.</summary>
    public static readonly TerminalApiFunction[] HexApiFunctions =
    [
        new("file", "", "The path of the file on screen in Hex, \"\" for one that was never saved."),
        new("workspace", "", "The folders of Hex's workspace."),
        new("problem", "path, line, column, message, warning?", "Puts a problem in Hex's Problems panel, from a terminal's output say."),
        new("clear_problems", "", "Takes the problems the terminal put in Hex's Problems panel out again.")
    ];

    private IEnumerable<(string, IRuntimeValue)> HexTerminalApi(TerminalPlugin plugin) =>
    [
        ("file", Natives.Function("file", _ => new StringValue(document.Path ?? string.Empty))),
        ("workspace", Natives.Function("workspace", _ => Natives.List(explorer.workspace.Folders))),
        ("problem", Natives.Action("problem", args => AddTerminalProblem(args.Text(0), (int)args.Number(1), (int)args.Number(2, 1), args.Text(3), args.Bool(4, false)))),
        ("clear_problems", Natives.Action("clear_problems", _ => ClearTerminalProblems()))
    ];

    /* What the host asks of Hex */

    void ITerminalHostUi.Palette() => CommandPalette();

    void ITerminalHostUi.Choose(string title, string message, IReadOnlyList<string> items, Action<int> picked)
    {
        List<(string Text, Action Picked)> choices = [];
        for (int i = 0; i < items.Count; i++)
        {
            int index = i;
            choices.Add((items[i], () => picked(index)));
        }

        ChooseFrom(title, message, choices);
    }

    void ITerminalHostUi.AskText(string title, string message, string initial, Action<string> answered)
    {
        UIDialog dialog = UIDialog.Show(chrome, title, message, new DialogChoice(Said("dusk_plugins.ok")), new DialogChoice(Said("keys.leave_it")));
        var box = dialog.Body.Add(new TextBox { Text = initial, Size = new Vector2(360, 30), TextScale = 0.14f });
        dialog.Buttons[0].OnPressed = () =>
        {
            dialog.Close();
            answered(box.Text);
        };
        box.OnSubmitted = text =>
        {
            dialog.Close();
            answered(text);
        };
        box.Focus();
    }

    /// <summary>
    /// What the terminal's dawn command asks for. A file opens here, a folder becomes the workspace, and a new window is
    /// another Dawn of its own (Hex.exe --window) on the file or the folder.
    /// </summary>
    bool ITerminalHostUi.OpenInDawn(string path, bool newWindow)
    {
        if (newWindow)
            return StartWindow(path);

        if (Directory.Exists(path))
        {
            explorer.OpenFolder(path);
            return true;
        }

        if (!File.Exists(path))
            return false;

        Open(path);
        return true;
    }

    /// <summary>Starts another Dawn of its own on a file or a folder, false when the exe couldn't be started.</summary>
    internal static bool StartWindow(string path)
    {
        if (System.Environment.ProcessPath is not { } exe)
            return false;

        try
        {
            var start = new System.Diagnostics.ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = Path.GetDirectoryName(exe)! };
            start.ArgumentList.Add("--window");
            start.ArgumentList.Add(Directory.Exists(path) ? "--folder" : "--open");
            start.ArgumentList.Add(path);
            System.Diagnostics.Process.Start(start);
            return true;
        }
        catch (Exception)
        {
            return false;
        }
    }

    /// <summary>
    /// The terminal's settings asked for (open_settings, a plugin's or a key's), Hex's own settings window at the terminal's
    /// rows. settings.hor was opened to edit before the window had them.
    /// </summary>
    bool ITerminalHostUi.ShowSettings()
    {
        OpenSettings(TerminalSettingsGroup);
        return true;
    }

    /// <summary>The group of the settings window the terminal's own rows start at, its theme being under how Hex looks.</summary>
    internal static string TerminalSettingsGroup =>
        "Terminal · " + TerminalSettingsForm.Group(Array.Find(TerminalSettings.Described, setting => setting.Key != "theme")!.Key);

    /// <summary>A file a terminal asks to have opened, in Hex itself, at its line (1 for the first).</summary>
    bool ITerminalHostUi.OpenFile(string path, int line)
    {
        if (!File.Exists(path))
            return false;

        OpenAt(path, Math.Max(0, line - 1), 0);
        return true;
    }
}
