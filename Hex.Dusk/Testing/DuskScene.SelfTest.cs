using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;

using Key = Horizon.Input.Key;

namespace Hex.Dusk;

/// <summary>
/// Dusk testing itself, started with <c>--selftest</c>, in parts that run in the order <see cref="SelfTestSuites"/>
/// lists them, any of them on their own with <c>--selftest keys history</c>. Between two parts Dusk is put back to one
/// tab of one shell, so a part never leans on what the one before it left. The keys and history parts press keys for
/// real, through Windows into Dusk's own window (<see cref="RealKeys"/>), the way a person's keys go, everything else
/// drives Dusk from inside. Every check is printed as it runs, with a tally at the end and an exit code of 1 with
/// <c>--exit</c> if anything failed.
/// </summary>
internal sealed partial class DuskScene
{
    private DuskScript? selfTest;
    private bool selfTestReported;
    private float settle;
    private float animation;

    private void UpdateSelfTest(float dt)
    {
        if (selfTest is null)
            return;

        selfTest.Update(dt);
        if (selfTest.IsFinished && !selfTestReported)
        {
            selfTestReported = true;
            if (options.Exit)
                Quit(selfTest.Failed);
        }
    }

    /// <summary>The parts of the self test, in the order they run.</summary>
    private (string Name, string About, Action<DuskScript> Run)[] SelfTestSuites =>
    [
        ("graphite", "the shared Graphite profile, terminal palette and readable neutral chrome", TestGraphite),
        ("solstice", "the Solstice looks, Dusk's violet accent and flush panes", TestSolstice),
        ("bell", "terminal cursor movement and visual bell", TestBell),
        ("interactions", "palette dismissal, single-click results, empty queries and focus restoration", TestInteractions),
        ("ux", "inline search and returning from scrollback to live output", TestUx),
        ("symbols", "triangle and arrow glyphs on the terminal cell grid", TestSymbols),
        ("start", "the first tab, its shell, the window fitted round it", TestStart),
        ("plugins", "the plugins started, their commands registered, keys.hor read", TestPlugins),
        ("tabs", "tabs by command and by key", TestTabs),
        ("splits", "splits by command and by key, the focus moved about", TestSplits),
        ("mouse", "the strip, a pane and the plus clicked, an edge dragged", TestMouse),
        ("palette", "the command palette up and down", TestPalette),
        ("themes", "a theme stepped, the animations off and on", TestThemes),
        ("closing", "panes and tabs closed by command, by key and by the x", TestClosing),
        ("shell", "a line sent to the shell comes back", TestShell),
        ("keys", "keys pressed for real, typing, Return, a command's key", TestRealKeys),
        ("history", "the arrows through the lines run, the file it is kept in", TestHistory),
        ("files", "keys.hor, settings.hor and a plugin written from outside and taken in", TestFiles),
        ("sessions", "the tabs and their splits kept and put back, a pane zoomed", TestSessions),
        ("repl", "the HIDL REPL as a profile, typed into for real", TestRepl),
        ("line", "the line typed at a prompt coloured, in PowerShell and cmd, cmd's marks out of its prompt", TestLine),
        ("output", "what programs write coloured by rules, the shipped ones and a plugin's", TestOutput),
        ("scroll", "the scroll bar and the minimap, the thumb dragged, the track paged, the minimap pressed and dragged, reading up while more is written", TestScroll),
        ("panes", "tabs moved, panes swapped and renamed, the settings window, the mouse and the bell, the drop down", TestPanes),
        ("tui", "the programs with a screen of their own, the file picker, git, the processes, the REPL and the settings", TestTui),
        ("blocks", "the shell's marks, the commands as blocks, find, rerun, a line in a split, typing into every pane", TestBlocks),
        ("dawn", "the dawn command typed into every shell there is, a file edited in place and saved, no Dawn said", TestDawn),
        ("effects", "the palette over glass, sparks off the cursor at a prompt, a burst for a long command that went well", TestEffects),
        ("path", "a new shell gets the PATH the system has now, not the one Dusk was started with", TestPath),
        ("filedrop", "files dragged onto Dusk from outside: held over a pane its shell is said, dropped there the path typed at the prompt quoted for the shell, over the title bar Hex is said", TestFileDrop),
        ("micro", "micro in the shell, every key, the mouse, a paste, its splits and colours, how a console TUI gets on in Dusk", TestMicro),
        ("tuikeys", "the arrows pressed for real into micro, the whole way a person's keys go", TestTuiKeys),
        ("claude", "Claude Code in the shell, a TUI drawn on the main screen, its list moved with the arrows", TestClaude),
        ("backdrop", "the picture behind the terminals, switched on, moved and made fainter in the one window of settings, laid out by hand with the mouse, and Editor · Text in it as Dawn has", test =>
        {
            TestBackdrop(test);
            TestBackdropArrange(test);
            TestSettingsText(test);
        }),
        ("states", "a tab's icon for a running command, an unseen bell and a failed program, an ended pane kept and started again with Enter, find over the pane", TestStates),
        ("throughput", "a long build's output typed out by the shell, timed in MB a second, only when asked for by name", TestThroughput),
        ("looks", "the tabs, a split, an exited program and a bell in every look Hex comes with at 100, 150 and 200%", TestLooks)
    ];

    /// <summary>A point inside a rectangle, as far along and up as the shares say, moved across by so much, where the pointer goes.</summary>
    private Func<Vector2> At(Func<UIRect> bounds, float x = 0.5f, float y = 0.5f, float across = 0.0f) => () =>
    {
        UIRect rect = bounds();
        return chrome.ToWorld(new Vector2(rect.Min.X + rect.Width * x + across, rect.Min.Y + rect.Height * y));
    };

    private static UIKeyPress Press(Key key, bool control = true, bool shift = true, bool alt = false) => new(key, control, shift, alt, false);

    private string Shape() => panel.Current?.Tree.Describe(view => view == panel.FocusedView ? "F" : "o") ?? string.Empty;

    private void StartSelfTest()
    {
        var test = selfTest = new DuskScript { Pace = options.Watch ? 8 : 1 };
        compositor.PointerSource = () => test.Pointer;

        // A quick run goes without the animations, a watched one keeps them and waits them out. In the settings and not
        // only on the panel, a settings.hor taken in (the files part writes one) puts the panel back to what they say
        settings.Animations = options.Watch;
        host.ApplySettings();
        animation = panel.AnimationTime;
        settle = animation + 0.1f;

        var known = SelfTestSuites.Select(suite => suite.Name).ToHashSet();
        string[] asked = options.Suites ?? [];
        string[] unknown = [.. asked.Where(name => !known.Contains(name))];
        if (unknown.Length > 0)
        {
            test.Check($"the parts asked for are parts of it ({string.Join(", ", unknown)} aren't, the parts are {string.Join(", ", known)})", () => false);
            return;
        }

        test.Settle(0.5f);
        test.WaitFor(() => started && chrome.Root.Bounds.Width > 0 && panel.Bounds.Width > 100, 5.0f);
        test.Settle(0.2f);

        foreach (var (name, _, run) in SelfTestSuites)
        {
            if (asked.Length > 0 && !asked.Contains(name))
                continue;

            // The parts that press keys for real take the machine's keyboard, so they run only when they are asked for by
            // name or with --realkeys, never in a plain run on a machine somebody is using
            if (RealKeyParts.Contains(name) && !asked.Contains(name) && !options.RealKeys)
            {
                test.Run(() => Console.WriteLine($"[Dusk self-test] {name} left out, it presses real keys, --realkeys or --selftest {name} runs it"));
                continue;
            }

            // Claude Code is somebody's own, signed in, it's only started when it's asked for by name
            if (name == "throughput" && !asked.Contains(name))
                continue;

            if (name == "claude" && !asked.Contains(name))
            {
                test.Run(() => Console.WriteLine("[Dusk self-test] claude left out, it starts your own Claude Code, --selftest claude runs it"));
                continue;
            }

            var took = new System.Diagnostics.Stopwatch();
            test.Run(() =>
            {
                Console.WriteLine($"[Dusk self-test] {name}");
                took.Restart();
            });
            OneShell(test);
            run(test);
            test.Run(() => Console.WriteLine($"[Dusk self-test] {name} took {took.Elapsed.TotalSeconds:0.0} s"));
        }
    }

    /// <summary>Dusk put back to one tab of the usual shell with the keyboard in it, waited for until its prompt is there.</summary>
    private void OneShell(DuskScript test)
    {
        test.Run(() =>
        {
            chrome.Dialog?.Cancel();
            if (panel.Tabs.Count == 1 && panel.Current?.Tree.Count == 1 && panel.FocusedView?.Process is { IsRunning: true })
                return;

            foreach (TerminalTab tab in panel.Tabs.ToArray())
                panel.CloseTab(tab);
            panel.NewTab(host.UsualProfile, options.StartIn);
        });
        test.Settle(settle);
        test.WaitFor(() => panel.FocusedView?.Screen.Text().Trim().Length > 0, 10.0f);
        test.Run(() =>
        {
            if (panel.FocusedView is { } view)
                panel.FocusPane(view);
        });
        test.Wait();
    }

    /// <summary>The text of the line the cursor of the focused terminal is on, trimmed at its end.</summary>
    private string PromptLine()
    {
        if (panel.FocusedView is not { } view)
            return string.Empty;

        TerminalScreen screen = view.Screen;
        return screen.Grid[screen.CursorY].Text().TrimEnd();
    }

    /// <summary>How many times a text is on a terminal's screen and in its scrollback, a row the edge wrapped joined to the next.</summary>
    private static int Count(TerminalView? view, string text)
    {
        if (view is null)
            return 0;

        string all = view.Screen.AllText();
        int count = 0;
        for (int at = all.IndexOf(text, StringComparison.Ordinal); at >= 0; at = all.IndexOf(text, at + text.Length, StringComparison.Ordinal))
            count++;
        return count;
    }

    /// <summary>A screenshot of this moment into the folder DUSK_SELFTEST_SHOTS names, for whoever wants to see, nothing without it.</summary>
    private void Shot(string name)
    {
        if (System.Environment.GetEnvironmentVariable("DUSK_SELFTEST_SHOTS") is { Length: > 0 } folder)
        {
            Engine.CaptureScreenshot(Path.Combine(folder, name + ".png"));
            Engine.WindowManager.RequestFrames(0.2);
            Engine.WindowManager.Wake();
        }
    }

    /// <summary>Everything inside of a component, all the way down.</summary>
    private static IEnumerable<UIComponent> Descendants(UIComponent of)
    {
        foreach (UIComponent child in of.Children)
        {
            yield return child;
            foreach (UIComponent inside in Descendants(child))
                yield return inside;
        }
    }
}
