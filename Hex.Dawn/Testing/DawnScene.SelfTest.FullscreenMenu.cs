using Horizon.Core;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    // The normal self-test keeps the in-window menus so scripts can click them. This suite exercises the live rule.
    private bool testNativeMenuVisibility;

    private void TestFullscreenMenu(HexPointerScript test)
    {
        if (!OperatingSystem.IsMacOS())
        {
            test.Run(() => Console.WriteLine("[Hex self-test] fullscreen-menu skipped: requires macOS."));
            return;
        }

        WindowManager window = Engine.WindowManager;
        DisplaySettings before = window.Display;
        bool nativeMenuBefore = settings.MacNativeMenu;

        bool IsWindowedAndMenuHidden() => window.Host.Window is { IsFullscreen: false } && !menu.Visible;
        bool IsFullscreenAndMenuVisible() => window.Host.Window is { IsFullscreen: true }
            && menu.Visible && !menu.Bounds.IsEmpty && menu.Parent == top;

        test.Run(() =>
        {
            settings.MacNativeMenu = true;
            testNativeMenuVisibility = true;
            window.Apply(before with { Fullscreen = false });
        });
        test.WaitFor(IsWindowedAndMenuHidden, 5.0f);
        test.Check("fullscreen-menu: native menu hides the windowed strip", IsWindowedAndMenuHidden);

        test.Run(() => window.Apply(before with { Fullscreen = true }));
        test.WaitFor(IsFullscreenAndMenuVisible, 5.0f);
        test.Check("fullscreen-menu: the strip appears in the existing title bar", IsFullscreenAndMenuVisible);

        test.Run(() => window.Apply(before with { Fullscreen = false }));
        test.WaitFor(IsWindowedAndMenuHidden, 5.0f);
        test.Check("fullscreen-menu: the strip is hidden again after leaving fullscreen", IsWindowedAndMenuHidden);

        test.Run(() =>
        {
            window.Apply(before);
            settings.MacNativeMenu = nativeMenuBefore;
            testNativeMenuVisibility = false;
            menu.Visible = true;
        });
        test.Wait();
    }
}
