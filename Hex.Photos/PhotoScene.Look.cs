using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.Platform;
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
    private HexFrame frame = null!;
    // The frame dresses a status bar with the title bar, Hex Photos has none of its own to show
    private readonly StatusBar noStatusBar = new() { Visible = false };
    private IPlatformAppearance? systemAppearance;
    private (float R, float G, float B)? systemAccent;
    private string? drawnTheme;
    private bool lightsPaused;

    private bool Glassy => frame.Glassy;
    private bool AcrylicLook => frame.AcrylicLook;
    private bool HasWindowsBackdrop => frame.HasWindowsBackdrop;
    private HexAppearanceState Appearance => frame.Appearance;

    /// <summary>The field of light under everything, made before the scene's own module so it's under it.</summary>
    private void BuildFrame() => frame = new HexFrame(compositor);

    /// <summary>The lights over everything, made after the scene's module, and the system's changes listened for.</summary>
    private void BuildLook()
    {
        frame.BuildEffects();
        if (!options.SelfTest)
        {
            PlatformAppearance.Changed += WakeLook;
            WindowsBackdrop.Changed += WakeLook;
        }
    }

    private void WakeLook() => Engine.WindowManager?.Wake();

    /// <summary>The look as the settings and the system have it now, put in force.</summary>
    private void ApplyLook()
    {
        ResolveLook();
        DrawTheme();
        frame.UpdateBackdrop(options.SelfTest);
        frame.ApplyEffects(settings, Appearance.AnimationSpeed, options.SelfTest);
        DressChrome();
    }

    /// <summary>Every tick: the glass's fade as focus comes and goes, the appearance, the backdrop, the pointer's light.</summary>
    private void UpdateLook()
    {
        bool faded = frame.UpdateGlassFade(Engine.WindowManager, options.SelfTest);
        bool changed = ResolveLook();
        bool backdropChanged = frame.UpdateBackdrop(options.SelfTest);
        if (changed || backdropChanged || !frame.IsCurrent || DrawTheme())
            ApplyLook();
        else if (faded)
            DressGlassFallback();

        bool active = options.SelfTest || (Engine.WindowManager.IsFocused && !Engine.WindowManager.IsMinimized && !asleep);
        if (!active || !Appearance.DecorativeEffects)
        {
            if (!lightsPaused)
            {
                lightsPaused = true;
                frame.Lights?.Clear();
                frame.Sparks?.Clear();
            }
            return;
        }
        lightsPaused = false;
        frame.UpdateLights(null);
    }

    private bool ResolveLook()
    {
        if (!options.SelfTest && systemAppearance is null && Engine.WindowManager.Host.Appearance is { } found)
        {
            systemAppearance = found;
            found.Changed += WakeLook;
        }

        IPlatformAppearance? platform = options.SelfTest ? null : systemAppearance ?? (PlatformAppearance.IsSupported ? PlatformAppearance.Current : null);
        return frame.ResolveAppearance(settings, Engine.WindowManager, options.SelfTest, platform?.IsDark,
            platform?.ReduceTransparency == true, platform?.IncreaseContrast == true, platform?.ReduceMotion == true,
            HexSettings.USUAL_TERMINAL_THEME);
    }

    /// <summary>The editor's theme of the look on the compositor, and the system's accent. True when either changed.</summary>
    private bool DrawTheme()
    {
        bool accentChanged = false;
        var accent = options.SelfTest ? null : systemAppearance?.Accent ?? PlatformAppearance.Accent;
        if (systemAccent != accent)
        {
            systemAccent = accent;
            if (accent is { } colour)
                UISkin.SetSystemAccent(new Vector4(colour.R, colour.G, colour.B, 1.0f));
            accentChanged = true;
        }

        UISkinChoice? flat = UISkins.Find(SKIN_NAME);
        string theme = flat is not null && flat.Has(Appearance.EditorTheme) ? Appearance.EditorTheme : flat?.UsualTheme ?? Appearance.EditorTheme;
        if (!accentChanged && drawnTheme == theme)
            return false;
        drawnTheme = theme;
        compositor.SetSkin(SKIN_DIRECTORY, SKIN_FILE, theme);
        return true;
    }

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

    private void StopLook()
    {
        PlatformAppearance.Changed -= WakeLook;
        WindowsBackdrop.Changed -= WakeLook;
        if (systemAppearance is not null)
            systemAppearance.Changed -= WakeLook;
    }
}
