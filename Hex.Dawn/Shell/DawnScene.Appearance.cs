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
    // The system's, null on everything but a Mac and while the editor is under test
    private IPlatformAppearance? systemAppearance;

    // Set by the platform's thread when the system changed, taken by the editor's
    private volatile bool appearanceChanged;
    private bool platformAppearanceHooked;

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
        systemAppearance is { } system ? Hex.Shell.HexAppearance.ThemeFor(settings.ThemeFollowSystem, system.IsDark, skin, theme) : theme;

    /// <summary>Every tick, OS appearance and accessibility traits are taken once available and applied on change.</summary>
    private void UpdateAppearance()
    {
        if (!options.SelfTest && !platformAppearanceHooked)
        {
            platformAppearanceHooked = true;
            PlatformAppearance.Changed += OnPlatformAppearanceChanged;
            appearanceChanged = true;
        }

        if (systemAppearance is null && OperatingSystem.IsMacOS() && !options.SelfTest && Engine.WindowManager.Host.Appearance is { } found)
        {
            systemAppearance = found;
            found.Changed += OnPlatformAppearanceChanged;
            appearanceChanged = true;
        }

        if (!appearanceChanged)
            return;

        appearanceChanged = false;
        ApplyAppearance();
    }

    private void OnPlatformAppearanceChanged()
    {
        appearanceChanged = true;
        Engine.WindowManager?.Wake();
    }

    /// <summary>Applies system accent, light/dark mode, and OS accessibility traits (Reduce Motion, Reduce Transparency, Increase Contrast). Not saved.</summary>
    private void ApplyAppearance()
    {
        if (!options.SelfTest)
            UIDrawList.Motion = !OsReduceMotion;

        if (systemAppearance?.Accent is { } accent)
            UIPalette.SystemAccent = new Vector4(accent.R, accent.G, accent.B, 1.0f);
        else if (!options.SelfTest && PlatformAppearance.Accent is { } platformAccent)
            UIPalette.SystemAccent = new Vector4(platformAccent.R, platformAccent.G, platformAccent.B, 1.0f);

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
