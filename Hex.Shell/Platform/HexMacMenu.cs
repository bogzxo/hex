namespace Hex.Shell;

/// <summary>
/// Shared macOS native menu-bar visibility rules used by Dawn, Agentic, and Dusk so every face hides its
/// in-window <c>MenuBar</c> consistently when macOS native menus are active.
/// </summary>
internal static class HexMacMenu
{
    /// <summary>
    /// Whether the in-window <c>MenuBar</c> should be visible. Hidden on macOS when <paramref name="nativeMenu"/> is
    /// enabled (outside self-tests), matching the system menu bar at the top of the screen.
    /// </summary>
    public static bool ShowInWindowMenu(bool isMac, bool nativeMenu, bool selfTest = false) =>
        selfTest || !(isMac && nativeMenu);

    /// <summary>Whether File -> Exit is shown (macOS with native menu uses Quit Hex / Cmd+Q instead).</summary>
    public static bool ShowExitItem(bool isMac, bool nativeMenu) => !(isMac && nativeMenu);
}
