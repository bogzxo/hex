using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;

using Key = Horizon.Input.Key;

namespace Hex.Dusk;

internal sealed partial class DuskScene
{
    private void TestStart(DuskScript test)
    {
        test.Check("starts with one tab of the usual shell", () => panel.Tabs.Count == 1 && panel.FocusedView?.Process is { IsRunning: true });
        test.Check("the shell wrote a prompt", () => panel.FocusedView?.Screen.Text().Trim().Length > 0);
        test.Check("the panel is fitted between the bars", () => Math.Abs(panel.Bounds.Height - (chrome.Root.Bounds.Height - top.Bounds.Height - statusBar.Bounds.Height)) < 3.0f);
        test.Check("the window says which tab, and after it that it's Dusk's", () => top.Title.Length > 0 && top.Caption.Contains("Dusk"));
        test.Check("the terminal has the keyboard", () => compositor.Focus == panel.FocusedView);
    }

    private void TestPlugins(DuskScript test)
    {
        test.Check("the core, themes and profiles plugins started", () => host.Plugins.Count(plugin => plugin.Enabled && plugin.Failed is null && plugin.Runtime is not null) >= 3);
        test.Check("the plugins registered the commands", () => host.Commands.Contains("new_tab") && host.Commands.Contains("split_right") && host.Commands.Contains("theme_next") && host.Commands.Count > 25);
        test.Check("keys.hor put new_tab on Ctrl+Shift+T", () => KeyOf("new_tab") == "Ctrl+Shift+T" && KeyOf("palette") == "Ctrl+Shift+P");
        test.Check("the window plugin puts the swap to Dawn on Ctrl+Alt+Shift+D", () => UIKeys.Read(KeyOf("dawn_mode")) == UIKeys.Read("Ctrl+Alt+Shift+D"));
        test.Check("the menus say the keys", () => menu.Menus[0].Items.First(item => item.Label == "New tab").Shortcut == "Ctrl+Shift+T");
        test.Check("a profile a shell, the machine's in it", () => OperatingSystem.IsWindows()
            ? panel.Profiles.Count >= 2 && panel.Profiles.Exists(profile => profile.Id == "cmd")
            : panel.Profiles.Exists(profile => profile.Id == Path.GetFileName(Environment.GetEnvironmentVariable("SHELL") ?? "sh") || profile.Id is "bash" or "zsh"));
        test.Check("the dusk object has exactly the names the tests know it by", () =>
            host.AnyObject is { } any && any.Properties.Keys.Order().SequenceEqual(ApiNames.Order()));
        test.Check("every command keys.hor names is one a plugin registered", () =>
            TerminalCommands.ReadKeys(Path.Combine(AppContext.BaseDirectory, DEFAULT_KEYS)).All(bound => host.Commands.Contains(bound.Name)));
    }

    private void TestTabs(DuskScript test)
    {
        test.Run(() => Run("new_tab"));
        test.Settle(settle);
        test.Check("new_tab opens a second tab and selects it", () => panel.Tabs.Count == 2 && panel.CurrentIndex == 1);
        test.Check("the strip shows two tabs", () => Descendants(panel).OfType<TabStrip>().First().Tabs.Count == 2);

        test.Run(() => KeyPressed(Press(Key.T)));
        test.Settle(settle);
        test.Check("Ctrl+Shift+T in a terminal opens a third", () => panel.Tabs.Count == 3 && panel.CurrentIndex == 2);
        test.Check("a key the shell wants goes to the shell", () => !KeyPressed(new UIKeyPress(Key.C, true, false, false, false)));
        test.Check("so does Return", () => !KeyPressed(new UIKeyPress(Key.Enter, false, false, false, false)));

        test.Run(() => KeyPressed(Press(Key.Tab, shift: false)));
        test.Settle(settle);
        test.Check("Ctrl+Tab goes round to the first", () => panel.CurrentIndex == 0);

        test.Run(() => Run("tab_3"));
        test.Settle(settle);
        test.Check("tab_3 picks the third", () => panel.CurrentIndex == 2);
        test.Check("the selected tab's terminal has the keyboard", () => compositor.Focus == panel.FocusedView);

        // More than fit, named long enough that three don't even across a 4K screen, and a chevron lists them all
        test.Check("tabs that fit have no chevron", () => !panel.TabsOverflow);
        test.Run(() =>
        {
            foreach (TerminalTab tab in panel.Tabs)
                panel.Rename(tab, string.Concat(Enumerable.Repeat("a tab with a name long enough that three run off the strip ", 10)) + panel.IndexOf(tab));
        });
        test.Wait();
        test.Check("tabs that don't fit bring up a chevron before the plus", () => panel.TabsOverflow && panel.TabsListBounds.Width > 0.0f);
        test.Run(() => Shot("tabs-overflow"));
        test.Click(At(() => panel.TabsListBounds));
        test.Wait();
        test.Check("which lists every tab, the open one ticked", () =>
            chrome.Root.Children.OfType<ContextMenu>().FirstOrDefault()?.Showing is { } shown && shown.Items.Count == panel.Tabs.Count
            && shown.Items[panel.CurrentIndex].IsChecked?.Invoke() == true);
        test.Click(At(() => chrome.Root.Children.OfType<ContextMenu>().First().ItemBounds(0)));
        test.Wait();
        test.Settle(settle);
        test.Check("and a pick opens that one", () => panel.CurrentIndex == 0);
        test.Run(() =>
        {
            foreach (TerminalTab tab in panel.Tabs)
                panel.Rename(tab, null);
        });
        test.Wait();
        test.Check("named short again, the chevron goes", () => !panel.TabsOverflow);
    }

    private void TestSplits(DuskScript test)
    {
        test.Run(() => Run("split_right"));
        test.Settle(settle);
        test.Check("split_right makes two panes side by side, the new one focused", () => Shape() == "[o|F]");
        test.WaitFor(() => panel.FocusedView?.Process is { IsRunning: true }, 3.0f);
        test.Check("the new pane has a shell of its own", () => panel.FocusedView?.Process is { IsRunning: true });

        test.Run(() => KeyPressed(Press(Key.E)));
        test.Settle(settle);
        test.Check("Ctrl+Shift+E splits the focused pane down", () => Shape() == "[o|[o/F]]");
        test.Check("the panes have edges to drag between them", () => panel.FocusedView?.Resizable == (UIResize.Left | UIResize.Top));
        test.Check("the new panes are on screen", () => panel.Current!.Views.All(view => view.Visible));
        test.WaitFor(() => panel.FocusedView?.Screen.Text().Trim().Length > 0, 8.0f);

        // The test's pointer starts in the middle of the window, which is right on the edge between the panes, and lit it
        // up in every shot. Put over the status bar it's on no edge, and none of them shows its handle
        test.Move(At(() => statusBar.Bounds, 0.5f, 0.5f));
        test.Wait();
        test.Check("the edges between the panes show nothing while the pointer isn't on them", () =>
            panel.Current!.Views.All(view => view.ActiveGrip == UIResize.None));
        test.Run(() => Shot("splits"));
        test.Check("every pane has its title along its top, split or not", () => panel.Current!.Views.All(view => view.ShowPaneTitle && view.PaneBadge.Height > 0.0f));

        test.Run(() => Run("focus_left"));
        test.Check("focus_left goes to the pane on the left", () => Shape() == "[F|[o/o]]");
        test.Run(() => Run("focus_right"));
        test.Run(() => Run("focus_down"));
        test.Check("focus_right and focus_down come back", () => Shape() == "[o|[o/F]]");
        test.Check("the focused pane is framed, the panel knows which", () => panel.Current?.Focused?.Content == panel.FocusedView);
        test.Run(() => KeyPressed(Press(Key.Up)));
        test.Check("Ctrl+Shift+Up goes up a pane", () => Shape() == "[o|[F/o]]");
    }

    private void TestMouse(DuskScript test)
    {
        test.Run(() => Run("new_tab"));
        test.Settle(settle);
        test.Click(At(() => Descendants(panel).OfType<TabStrip>().First().TabBounds(0)));
        test.Wait();
        test.Settle(settle);
        test.Check("a click on a tab selects it", () => panel.CurrentIndex == 0);
        test.Check("and its terminal has the keyboard", () => compositor.Focus == panel.FocusedView);

        test.Run(() => Run("split_right"));
        test.Settle(settle);
        test.Click(At(() => panel.Current!.Tree.Leaves.First().Bounds));
        test.Wait();
        test.Check("a click into a pane gives it the keyboard", () => panel.Current?.Tree.Leaves.First().Content == panel.FocusedView && compositor.Focus == panel.FocusedView);

        // The edge is taken hold of where it is and let go 120 pixels to the right, both worked out before the drag,
        // a target read off the pane as it widens would run away from the pointer
        float before = 0.0f;
        Vector2 grab = Vector2.Zero, drop = Vector2.Zero;
        test.Run(() =>
        {
            before = panel.Current!.Tree.Leaves.First().Bounds.Width;
            grab = At(() => panel.Current!.Tree.Leaves.First().Bounds, 1.0f, 0.5f)();
            drop = At(() => panel.Current!.Tree.Leaves.First().Bounds, 1.0f, 0.5f, 120.0f)();
        });
        test.Drag(() => grab, () => drop);
        test.Wait();
        test.Run(() => Shot("dragged"));
        test.Check("dragging the edge widens the pane by as far as the pointer went", () => Math.Abs(panel.Current!.Tree.Leaves.First().Bounds.Width - (before + 120.0f)) < 12.0f);
        test.Check("and the ratio of the split says so", () => panel.Current!.Tree.Root!.Ratio > 0.55f);

        // The x on the other tab
        test.Click(At(() => Descendants(panel).OfType<TabStrip>().First().CloseBounds(1)));
        test.Wait();
        test.Settle(settle);
        test.Check("the x on a tab closes it", () => panel.Tabs.Count == 1);

        // The dropdown chooses a profile; the plus starts the default shell directly.
        test.Click(At(() => panel.ProfilePickerBounds));
        test.Wait();
        test.Check("the dropdown lists the profiles", () => chrome.Root.Children.OfType<ContextMenu>().FirstOrDefault()?.Showing is { } shown && shown.Items.Count == panel.Profiles.Count);
        test.Click(At(() => chrome.Root.Children.OfType<ContextMenu>().First().ItemBounds(0)));
        test.Wait();
        test.Settle(settle);
        test.Check("and a pick opens a tab of that profile", () => panel.Tabs.Count == 2 && panel.Current?.Profile == panel.Profiles[0]);
    }

    private void TestPalette(DuskScript test)
    {
        test.Run(() => { panel.FocusedView?.Focus(); Run("palette"); });
        test.Wait();
        test.Run(() => Shot("palette"));
        // A title once, Close pane is on two keys and the palette lists it the one time. Not Tab 1 to Tab 9, their keys are enough.
        // The appearance commands and the backdrop arranger share the same palette.
        test.Check("the command palette comes up with the terminal and appearance commands", () => chrome.Dialog is { IsOpen: true }
            && Descendants(chrome.Dialog).OfType<ListBox>().First().Items.Length == host.Commands.All.Where(command => !IsTabNumber(command.Name)).Select(command => command.Title).Distinct(StringComparer.OrdinalIgnoreCase).Count()
                + AppearancePaletteChoices().Count() + 1);
        test.Check("menu commands share their semantic icons and keep their shortcuts", () =>
        {
            var list = Descendants(chrome.Dialog!).OfType<ListBox>().First();
            return list.Items.Select(id => list.Choice!(id)).Any(choice => choice?.Text == "New tab" && choice.Icon == "add" && choice.Keys == KeyOf("new_tab"))
                && CommandIcon("split_right") == "split-horizontal" && CommandIcon("split_down") == "split-vertical"
                && CommandIcon("rename_tab") == "edit" && CommandIcon("extension_test_action") == "extensions";
        });
        test.Check("a few letters narrow it down", () =>
        {
            var box = Descendants(chrome.Dialog!).OfType<TextBox>().First();
            box.Text = "splitr";
            box.OnChanged?.Invoke(box.Text);
            var list = Descendants(chrome.Dialog!).OfType<ListBox>().First();
            return list.Items.Length > 0 && list.Items.Length < host.Commands.Count && list.Items[0].StartsWith("Split right");
        });
        test.Run(() => chrome.Dialog?.Cancel());
        test.Wait();
        test.Check("and goes away with terminal focus restored", () => chrome.Dialog is null && compositor.Focus == panel.FocusedView);

        bool picked = false;
        object owner = new();
        test.Run(() =>
        {
            host.Commands.Register("palette_test_first", "Palette test first", () => { }, owner: owner);
            host.Commands.Register("palette_test_second", "Palette test second", () => picked = true, owner: owner);
            Run("palette");
        });
        test.Wait();
        test.Check("unknown extension commands have an icon and keyboard navigation selects a row", () =>
        {
            var box = Descendants(chrome.Dialog!).OfType<TextBox>().First();
            box.Text = "Palette test";
            box.OnChanged?.Invoke(box.Text);
            var list = Descendants(chrome.Dialog!).OfType<ListBox>().First();
            box.OnKey?.Invoke(UIKeyboard.DOWN);
            bool moved = list.Index == 1;
            box.OnKey?.Invoke(UIKeyboard.UP);
            bool returned = list.Index == 0;
            box.OnKey?.Invoke(UIKeyboard.DOWN);
            return moved && returned && list.Index == 1 && list.Items.Length == 2 && list.Choice!(list.Value)?.Icon == "extensions";
        });
        test.Run(() => Descendants(chrome.Dialog!).OfType<TextBox>().First().OnSubmitted?.Invoke("Palette test"));
        test.Wait();
        test.Check("Enter executes the selection and restores terminal focus", () => picked && chrome.Dialog is null && compositor.Focus == panel.FocusedView);
        test.Run(() => Run("palette"));
        test.Wait();
        test.Check("the selected command returns as a recent", () =>
        {
            var list = Descendants(chrome.Dialog!).OfType<ListBox>().First();
            return list.Lead > 0 && list.Choice!(list.Items[0])?.Text == "Palette test second";
        });
        test.Run(() => { chrome.Dialog?.Cancel(); host.Commands.Unregister(owner); });
        test.Wait();
    }

    private void TestThemes(DuskScript test)
    {
        string themeBefore = string.Empty;
        test.Run(() => themeBefore = settings.Theme);
        test.Run(() => Run("theme_next"));
        test.Wait();
        test.Wait();
        test.Check("theme_next changes the theme", () => settings.Theme != themeBefore && compositor.Skin?.Theme == settings.Theme);
        test.Check("the terminals take their colours from it", () => panel.Palette.Background == (compositor.Skin!.PanelColor with { W = 1.0f }) && panel.FocusedView?.Palette == panel.Palette);

        // Visual Studio's, the panes flush and square and the terminals in Campbell, its magenta not the keywords' blue
        test.Run(() => UseTheme(Hex.Shell.HexLooks.VISUAL_STUDIO_THEME));
        test.Wait();
        test.Wait();
        test.Settle(0.5f);
        test.Run(() => Shot("visual_studio"));
        test.Check("Visual Studio's theme has the panes square and the terminals in Campbell", () =>
            compositor.Skin is { CornerRadius: 0.0f } && panel.PaneRadius == 0.0f
            && System.Numerics.Vector4.Distance(panel.Palette.Ansi[5], new System.Numerics.Vector4(0x88 / 255.0f, 0x17 / 255.0f, 0x98 / 255.0f, 1.0f)) < 0.01f);
        test.Run(() => UseTheme(themeBefore));
        test.Wait();
        test.Wait();
        test.Check("and back", () => settings.Theme == themeBefore);

        // One setting, the panel's tweens and the cursor's glide together, on and off and back to how the test has them
        bool animated = false;
        test.Run(() => animated = settings.Animations);
        test.Run(() => Run("animations"));
        test.Check("the animations go on and off with one setting", () => settings.Animations != animated
            && (panel.AnimationTime > 0.0f) == (settings.Animations && uiAnimation > 0.0f)
            && panel.FocusedView?.Animated == (settings.Animations && uiAnimation > 0.0f));
        test.Run(() => Run("animations"));
        test.Check("and back", () => settings.Animations == animated && panel.AnimationTime == animation);
    }

    private void TestClosing(DuskScript test)
    {
        test.Run(() => Run("split_right"));
        test.Settle(settle);
        test.Run(() => Run("split_down"));
        test.Settle(settle);
        test.Run(() => Run("close_pane"));
        test.Settle(settle);
        test.Check("close_pane leaves two panes, the sibling taking the room", () => panel.Current?.Tree.Count == 2 && panel.FocusedView is not null);
        test.Run(() => KeyPressed(Press(Key.Q)));
        test.Settle(settle);
        test.Check("Ctrl+Shift+Q closes another", () => panel.Current?.Tree.Count == 1);
        test.Check("the last pane has no edges", () => panel.FocusedView?.Resizable == UIResize.None);

        // Closing closes the active pane, the newest split unless another was picked, the tab only with its last
        test.Run(() => Run("split_right"));
        test.Settle(settle);
        test.Run(() => Run("split_down"));
        test.Settle(settle);
        TerminalView? innermost = null;
        test.Run(() => innermost = panel.FocusedView);
        test.Check("a new split is the active pane", () => Shape() == "[o|[o/F]]");
        test.Run(() => KeyPressed(Press(Horizon.Input.Key.W)));
        test.Settle(settle);
        test.Check("Ctrl+Shift+W closes the active pane and not the tab", () => panel.Tabs.Count == 1 && panel.Current?.Tree.Count == 2 && panel.TabOf(innermost!) is null);
        test.Check("and the keyboard goes to the innermost pane left", () => Shape() == "[o|F]");
        test.Run(() => panel.FocusPane(panel.Current!.Tree.Leaves.First().Content!));
        test.Run(() => Run("close_tab"));
        test.Settle(settle);
        test.Check("one picked by hand is the one closed", () => panel.Current?.Tree.Count == 1 && Shape() == "F");
        test.Run(() => Run("split_right"));
        test.Settle(settle);
        test.Run(() => Run("close_whole_tab"));
        test.Settle(settle);
        test.Check("close_whole_tab takes the tab with all its panes", () => panel.Tabs.Count == 0);
        test.Run(() => panel.NewTab(host.UsualProfile, options.StartIn));
        test.Settle(settle);

        test.Run(() => Run("new_tab"));
        test.Settle(settle);
        test.Run(() => Run("close_tab"));
        test.Settle(settle);
        test.Check("close_tab on a tab of one pane closes the tab, its neighbour selected", () => panel.Tabs.Count == 1 && panel.Current is not null && panel.FocusedView?.Visible == true);
        test.Check("and it has the keyboard", () => compositor.Focus == panel.FocusedView);
    }

    private void TestShell(DuskScript test)
    {
        test.Run(() => panel.FocusedView?.Send("echo dusk-self-test\r"));
        test.WaitFor(() => Count(panel.FocusedView, "dusk-self-test") >= 2, 8.0f);
        test.Check("a line sent to the shell runs and comes back", () => Count(panel.FocusedView, "dusk-self-test") >= 2);
    }
}
