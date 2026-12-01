using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Photos;

// Hex Photos dressed as Dawn and Dusk are, out of the same settings and Hex.Shell's HexFrame: the look's theme (light or
// dark as the system says when it follows it), the field of light under glass, Windows' own Acrylic or Mica behind the
// window with its fade as focus comes and goes, the pointer's light, the frame's colours. The picture's stage on top: a
// neutral dark or black under the picture, or the window's own material through it ("theme").
internal sealed partial class PhotoScene
{
    private static readonly HexLookInputs LookInputs = new(HexSettings.USUAL_TERMINAL_THEME);
    private HexSceneLook look = null!;
    private HexFrame frame = null!;
    // The frame dresses a status bar with the title bar, Hex Photos has none of its own to show
    private readonly StatusBar noStatusBar = new() { Visible = false };

    private bool Glassy => frame.Glassy;
    private bool AcrylicLook => frame.AcrylicLook;
    private bool HasWindowsBackdrop => frame.HasWindowsBackdrop;
    private HexAppearanceState Appearance => frame.Appearance;

    // The field of light goes under the viewer's own module.
    private void BuildFrame(string initialTheme, (float R, float G, float B)? initialAccent)
    {
        look = new HexSceneLook(compositor, Engine.WindowManager, options.SelfTest,
            new(SKIN_NAME, SKIN_DIRECTORY, SKIN_FILE), DressChrome, DressGlassFallback,
            initialTheme: initialTheme, initialAccent: initialAccent);
        frame = look.Frame;
    }

    private void BuildLook()
    {
        look.BuildEffects();
        look.FollowAppearance();
    }

    private void ApplyLook() => look.Apply(settings, LookInputs);

    private void UpdateLook() => look.Tick(settings, LookInputs, sceneActive: !Asleep);

    /// <summary>The window dressed for the skin and the material: its tone, the title bar on it, the stage and the strip.</summary>
    private void DressChrome()
    {
        if (compositor.Skin is not { } skin)
            return;

        HexFrameShape shape = frame.Dress(skin, Glassy, settings.GlassClarity, noStatusBar, null, title);
        Engine.Graphics.ClearColor = HasWindowsBackdrop ? HexFrame.BackdropClear(shape.Window, AcrylicLook, frame.Fallback)
            : Appearance.BackdropTint ? shape.Window : shape.Card;
        DressStage(skin, shape);
        DressGlassFallback();
        Engine.WindowManager.NoteChange();
    }

    /// <summary>What's under the picture, and the strip and the information's ground, for the stage setting and the material.</summary>
    private void DressStage(UISkin skin, HexFrameShape shape)
    {
        room.Color = settings.PhotosStage switch
        {
            "black" => new Vector4(0.0f, 0.0f, 0.0f, 1.0f),
            // The window's own: its material through, the field of light or the tone
            "theme" => Vector4.Zero,
            _ => new Vector4(0.075f, 0.075f, 0.085f, 1.0f)
        };

        Vector4 bar = HasWindowsBackdrop
            ? HexFrame.BackdropTint(shape.Window, skin.Palette.IsDark, AcrylicLook, fallback: frame.Fallback)
            : shape.Window with { W = Glassy ? 0.78f : 0.92f };
        strip.Ground = bar;
        overlay.Ground = bar with { W = MathF.Max(bar.W, 0.82f) };
        overlay.TextColor = skin.TextColor with { W = 1.0f };
    }

    /// <summary>What's see-through over the window's own Acrylic, as opaque as the fade of focus has it now.</summary>
    private void DressGlassFallback()
    {
        if (compositor.Skin is not { } skin || frame.Shape is not { } shape || !HasWindowsBackdrop || !AcrylicLook)
            return;
        float fallback = frame.Fallback;
        Vector4 bar = HexFrame.BackdropTint(shape.Window, skin.Palette.IsDark, acrylicLook: true, fallback: fallback);
        title.Color = bar;
        Engine.Graphics.ClearColor = HexFrame.BackdropClear(shape.Window, acrylicLook: true, fallback);
        strip.Ground = bar;
    }

    private void StopLook() => look.Dispose();
}
