using System.Numerics;

using Horizon.Platform;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// The system's light or dark appearance, accent colour, and accessibility traits (Reduce Motion, Reduce Transparency,
// Increase Contrast) via IPlatformAppearance / PlatformAppearance. The platform raises Changed on its own thread, so
// here it only sets a flag and wakes the editor, and the editor's own thread applies skin, motion, glass, and contrast
// on the next tick. Self-tests stay deterministic by ignoring ambient OS accessibility overrides.
internal sealed partial class DawnScene
{
    // The host's appearance where available. Windows registers a provider through PlatformAppearance.
    private IPlatformAppearance? systemAppearance;

    // Set by the platform's thread when the system changed, taken by the editor's
    private int appearanceChanged;
    private bool platformAppearanceHooked;
    private Hex.Shell.HexAppearance.ContrastColors? windowsContrast;

    private IPlatformAppearance? ThemeAppearance => options.SelfTest ? null : systemAppearance ??
        (OperatingSystem.IsWindows() && PlatformAppearance.IsSupported ? PlatformAppearance.Current : null);

    private bool WindowsHighContrast => OperatingSystem.IsWindows() && OsIncreaseContrast;

    /// <summary>Whether OS accessibility requests reduced motion (disabled during self-tests for determinism).</summary>
    private bool OsReduceMotion => !options.SelfTest && (systemAppearance?.ReduceMotion == true || PlatformAppearance.ReduceMotion);

    /// <summary>Whether OS accessibility requests reduced transparency (disabled during self-tests for determinism).</summary>
    private bool OsReduceTransparency => !options.SelfTest && (systemAppearance?.ReduceTransparency == true || PlatformAppearance.ReduceTransparency);

    /// <summary>Whether OS accessibility requests increased contrast (disabled during self-tests for determinism).</summary>
    private bool OsIncreaseContrast => !options.SelfTest && (systemAppearance?.IncreaseContrast == true || PlatformAppearance.IncreaseContrast);

    /// <summary>Pure helper computing effective motion, glass, and contrast boost from OS accessibility traits.</summary>
    internal static (bool MotionEnabled, bool GlassEnabled, bool HighContrast) ResolveAccessibilityTraits(
        bool userGlass,
        bool osReduceMotion,
        bool osReduceTransparency,
        bool osIncreaseContrast,
        bool selfTest) =>
        selfTest
            ? (true, userGlass, false)
            : (!osReduceMotion, userGlass && !osReduceTransparency, osIncreaseContrast);

    /// <summary>Boosts an outline colour when OS Increase Contrast is enabled, keeping crisp legibility on light and dark skins.</summary>
    internal static Vector4 ApplyContrastOutline(Vector4 outline, Vector4 textColor, bool increaseContrast) =>
        increaseContrast
            ? Vector4.Lerp(outline, textColor, 0.35f) with { W = MathF.Max(outline.W, 0.72f) }
            : outline;

    /// <summary>The theme the editor is drawn in for the one picked: the same, or its other half in the system's mode while following it (explicit look or theme picks turn following off).</summary>
    private string ThemeShown(string skin, string theme) =>
        Hex.Shell.HexAppearance.ThemeFor(settings.ThemeFollowSystem, ThemeAppearance?.IsDark, skin, theme);

    /// <summary>Every tick, OS appearance and accessibility traits are taken once available and applied on change.</summary>
    private void UpdateAppearance()
    {
        UpdateWindowsBackdropProbe();
        if (!options.SelfTest && !platformAppearanceHooked)
        {
            platformAppearanceHooked = true;
            PlatformAppearance.Changed += OnPlatformAppearanceChanged;
            Interlocked.Exchange(ref appearanceChanged, 1);
        }

        if (systemAppearance is null && (OperatingSystem.IsMacOS() || OperatingSystem.IsWindows()) &&
            !options.SelfTest && Engine.WindowManager.Host.Appearance is { } found)
        {
            systemAppearance = found;
            found.Changed += OnPlatformAppearanceChanged;
            Interlocked.Exchange(ref appearanceChanged, 1);
        }

        if (Interlocked.Exchange(ref appearanceChanged, 0) == 0)
            return;

        ApplyAppearance();
    }

    private void OnPlatformAppearanceChanged()
    {
        Interlocked.Exchange(ref appearanceChanged, 1);
        Engine.WindowManager?.Wake();
    }

    /// <summary>Applies system accent, light/dark mode, and OS accessibility traits (Reduce Motion, Reduce Transparency, Increase Contrast). Not saved.</summary>
    private void ApplyAppearance()
    {
        if (!options.SelfTest)
            UIDrawList.Motion = !OsReduceMotion;

        if (systemAppearance?.Accent is { } accent)
            UISkin.SetSystemAccent(new Vector4(accent.R, accent.G, accent.B, 1.0f));
        else if (!options.SelfTest && PlatformAppearance.Accent is { } platformAccent)
            UISkin.SetSystemAccent(new Vector4(platformAccent.R, platformAccent.G, platformAccent.B, 1.0f));

        if (OperatingSystem.IsWindows())
        {
            var contrast = WindowsHighContrast ? Hex.Shell.HexAppearance.ReadContrastColors() : (Hex.Shell.HexAppearance.ContrastColors?)null;
            if (windowsContrast != contrast)
            {
                windowsContrast = contrast;
                if (contrast is { } colors)
                    compositor.SetPaletteSkin(TOOL_SKIN_DIRECTORY, TOOL_SKIN, colors.Apply);
                else
                    compositor.SetPaletteSkin(TOOL_SKIN_DIRECTORY, TOOL_SKIN, null);
            }
        }

        if (!WindowsHighContrast)
            UseEditorSkin(settings.EditorSkin, settings.EditorTheme, save: false);
        ApplyEffects();
    }

    /// <summary>Following the system was turned on or off, the theme drawn changes at once.</summary>
    internal void AppearanceSettingChanged()
    {
        if (systemAppearance is not null || platformAppearanceHooked)
            ApplyAppearance();
    }

    /// <summary>Unsubscribes platform appearance listeners when the scene is disposed.</summary>
    private void DisposeAppearance()
    {
        FinishWindowsBackdropProbe();
        compositor.DisposePaletteSkins();
        if (platformAppearanceHooked)
        {
            platformAppearanceHooked = false;
            PlatformAppearance.Changed -= OnPlatformAppearanceChanged;
        }

        if (systemAppearance is not null)
        {
            systemAppearance.Changed -= OnPlatformAppearanceChanged;
            systemAppearance = null;
        }
    }
}
