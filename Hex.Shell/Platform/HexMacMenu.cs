namespace Hex.Shell;

/// <summary>
/// Shared macOS menu visibility rules for Dawn, Agentic, and Dusk.
/// </summary>
internal static class HexMacMenu
{
    /// <summary>
    /// Whether the in-window <c>MenuBar</c> should be visible. In macOS fullscreen, the system bar slides away,
    /// so keep menus accessible in the window even when <paramref name="nativeMenu"/> is enabled.
    /// </summary>
    public static bool ShowInWindowMenu(bool isMac, bool nativeMenu, bool fullScreen, bool selfTest = false) =>
        selfTest || fullScreen || !isMac || !nativeMenu;

    /// <summary>Whether File -> Exit is shown (macOS with native menu uses Quit Hex / Cmd+Q instead).</summary>
    public static bool ShowExitItem(bool isMac, bool nativeMenu) => !(isMac && nativeMenu);
}
