using System.Numerics;

using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dusk;

// What Dusk's frame is made of, Dawn's the same way (DawnScene.Materials). The window is one surface, the title bar, the
// row of tabs, the status bar and the gaps between the panes all the one tone, and every pane is a card on it with round
// corners. With the glass on the window is a field of soft light in the theme's colours under a veil of its tone, with it
// off it's the tone alone. The panes are solid either way so what the shells write reads.
internal sealed partial class DuskScene
{
    // What Dusk's window has in common with Dawn's: the field of light under everything, the lights and sparks over
    // everything, the bars dressed for the skin, the line under the title bar (Hex.Shell's HexFrame)
    private HexSceneLook look = null!;
    private HexFrame frame = null!;

    // How round a pane is, and the room round the panes inside the panel, under the tabs and along the window's edges
    private const float PANE_RADIUS = 14.0f;
    private static readonly UIEdges PaneRoom = new(6.0f, 0.0f, 6.0f, 6.0f);

    /// <summary>The field of light, a module of the compositor under Dusk's own, behind everything.</summary>
    private void BuildGlow()
    {
        look = new HexSceneLook(compositor, Engine.WindowManager, options.SelfTest,
            new(SKIN_NAME, SKIN_DIRECTORY, SKIN_FILE, UseTerminalTheme: true, SystemContrast: true),
            DressAppearance, DressGlassFallback, CaretForLights);
        frame = look.Frame;
    }

    /// <summary>The window dressed for the skin and the glass as they are now, its tone, the bars on it and the panes as cards.</summary>
    private void DressChrome()
    {
        if (compositor.Skin is not { } skin || frame is null)
            return;

        // The window and the bars along its edges, the same as Dawn's: its tone, the field of light under a veil of it on
        // glass, the title bar and the status bar the one surface. And what shape the skin makes it
        bool nativeBackdrop = HasWindowsBackdrop;
        bool decorated = frame.DecoratedFrame;
        bool glassy = Glassy && !decorated;
        frame.SetDecorationRoot(root, menu);
        Hex.Shell.HexFrameShape shape = frame.Dress(skin, Glassy, shared.GlassClarity, statusBar, modeToggle, top);
        Engine.Graphics.ClearColor = nativeBackdrop ? frame.WindowClear(shape.Window)
            : Appearance.BackdropTint ? shape.Window : shape.Card;

        panel.StripColor = decorated ? shape.Card : null;

        // The panes float as cards on the aurora veil, or sit flush in Solstice/square looks.
        // Align the tab strip horizontally with the terminal pane (PaneRoom.Left in carded looks, 10pt in flush looks to match Dawn).
        // Keep terminal panes subtly translucent in glass mode while preserving crisp text contrast.
        panel.PaneRadius = shape.Flush ? 0.0f : AcrylicLook ? 8.0f : PANE_RADIUS;
        panel.Padding = shape.Flush
            ? new UIEdges(10.0f, 0.0f, 10.0f, 0.0f)
            : new UIEdges(PaneRoom.Left, 0.0f, PaneRoom.Right, 0.0f);
        panel.RoomPadding = shape.Flush
            ? default
            : new UIEdges(0.0f, 0.0f, 0.0f, PaneRoom.Bottom);

        float paneAlpha = nativeBackdrop && AcrylicLook && !decorated ? 0.95f : glassy && !shape.Flush ? 0.88f : 1.0f;
        Vector4 targetBg = TerminalPalette.FromPalette(skin.Palette).Background with { W = paneAlpha };
        if (panel.Palette.Background != targetBg)
        {
            panel.Palette.Background = targetBg;
            panel.ApplyPalette();
        }

        if (settingsView?.Window is { } settingsWindow)
            settingsWindow.Glass = glassy ? Hex.Shell.HexGlass.Window(popupGlass) : compositor.PopupGlass;

        // What is see-through over the window's own Acrylic, as opaque as the fade of focus has it now
        DressGlassFallback();
    }

    /// <summary>
    /// The surfaces that are see-through over the window's own Acrylic, as opaque as the fade of focus has them
    /// (<see cref="Hex.Shell.HexFrame.Fallback"/>), Dawn's the same way (DawnScene.DressGlassFallback): their own tints at 0,
    /// at 1 the opaque look the window has unfocused. DressChrome ends with it, and it alone is what a tick of the fade runs.
    /// </summary>
    private void DressGlassFallback()
    {
        if (compositor.Skin is not { } skin || frame?.Shape is not { } shape || !HasWindowsBackdrop || !AcrylicLook)
            return;

        if (frame.DecoratedFrame)
        {
            Engine.Graphics.ClearColor = frame.WindowClear(shape.Window);
            return;
        }

        float fallback = frame.Fallback;
        Vector4 bar = Hex.Shell.HexFrame.BackdropTint(shape.Window, skin.Palette.IsDark, acrylicLook: true, fallback: fallback);
        top.Color = statusBar.Color = bar;
        Engine.Graphics.ClearColor = frame.WindowClear(shape.Window);

        // The panes, a touch see-through over the glass, in hundredths so a fade hands the terminals a new palette a
        // handful of times rather than every frame
        float paneAlpha = MathF.Round(Hex.Shell.HexGlassFade.Solid(0.95f, fallback), 2);
        if (panel.Palette.Background.W != paneAlpha)
        {
            panel.Palette.Background = panel.Palette.Background with { W = paneAlpha };
            panel.ApplyPalette();
        }
    }
}
