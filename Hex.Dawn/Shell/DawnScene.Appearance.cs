using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.Platform;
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
    private (float R, float G, float B)? systemAccent;
    private (string Skin, string Theme)? drawnAppearance;

    private IPlatformAppearance? ThemeAppearance => options.SelfTest ? null : systemAppearance ??
        (OperatingSystem.IsWindows() && PlatformAppearance.IsSupported ? PlatformAppearance.Current : null);

    private HexAppearanceState Appearance => frame.Appearance;
    private bool UseLiveAppearance => !options.SelfTest || appearanceStressContrast.HasValue;

    private bool RefreshAppearance() => frame.ResolveAppearance(settings, Engine.WindowManager, !UseLiveAppearance,
        ThemeAppearance?.IsDark, OsReduceTransparency, OsIncreaseContrast, OsReduceMotion,
        terminals?.Settings.ThemeChoice ?? AppearanceMigration.Match);

    /// <summary>Whether OS accessibility requests reduced motion (disabled during self-tests for determinism).</summary>
    private bool OsReduceMotion => !options.SelfTest && (systemAppearance?.ReduceMotion == true || PlatformAppearance.ReduceMotion);

    /// <summary>Whether OS accessibility requests reduced transparency (disabled during self-tests for determinism).</summary>
    private bool OsReduceTransparency => !options.SelfTest && (systemAppearance?.ReduceTransparency == true || PlatformAppearance.ReduceTransparency);

    /// <summary>Whether OS accessibility requests increased contrast (disabled during self-tests for determinism).</summary>
    private bool OsIncreaseContrast => appearanceStressContrast ??
        (!options.SelfTest && (systemAppearance?.IncreaseContrast == true || PlatformAppearance.IncreaseContrast));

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

    /// <summary>Every tick, OS appearance and accessibility traits are taken once available and applied on change.</summary>
    private void UpdateAppearance()
    {
        if (!options.SelfTest && !platformAppearanceHooked)
        {
            platformAppearanceHooked = true;
            PlatformAppearance.Changed += OnPlatformAppearanceChanged;
            WindowsBackdrop.Changed += OnPlatformAppearanceChanged;
            Interlocked.Exchange(ref appearanceChanged, 1);
        }

        if (systemAppearance is null && (OperatingSystem.IsMacOS() || OperatingSystem.IsWindows()) &&
            !options.SelfTest && Engine.WindowManager.Host.Appearance is { } found)
        {
            systemAppearance = found;
            found.Changed += OnPlatformAppearanceChanged;
            Interlocked.Exchange(ref appearanceChanged, 1);
        }

        bool systemChanged = Interlocked.Exchange(ref appearanceChanged, 0) != 0;

        // The glass's fade as focus comes and goes first, it says what focus the appearance is resolved with
        bool faded = frame.UpdateGlassFade(Engine.WindowManager, !UseLiveAppearance);
        bool changed = RefreshAppearance();
        bool backdropChanged = UpdateWindowsBackdropProbe();
        if (changed || systemChanged)
            ApplyAppearance();
        else if (backdropChanged || !frame.IsCurrent || frame.LowLatencyChanged(settings))
            ApplyEffects();
        else if (faded)
            DressGlassFallback();
    }

    private void OnPlatformAppearanceChanged()
    {
        Interlocked.Exchange(ref appearanceChanged, 1);
        Engine.WindowManager?.Wake();
    }

    /// <summary>Applies system accent, light/dark mode, and OS accessibility traits (Reduce Motion, Reduce Transparency, Increase Contrast). Not saved.</summary>
    private void ApplyAppearance()
    {
        bool paletteChanged = false;
        var accent = ThemeAppearance?.Accent;
        if (systemAccent != accent)
        {
            systemAccent = accent;
            if (accent is { } color)
                UISkin.SetSystemAccent(new Vector4(color.R, color.G, color.B, 1.0f));
            paletteChanged = true;
        }

        if (OperatingSystem.IsWindows())
        {
            var contrast = Appearance.SystemColors ? Hex.Shell.HexAppearance.ReadContrastColors() : (Hex.Shell.HexAppearance.ContrastColors?)null;
            if (windowsContrast != contrast)
            {
                windowsContrast = contrast;
                paletteChanged = true;
                if (contrast is { } colors)
                    compositor.SetPaletteSkin(TOOL_SKIN_DIRECTORY, TOOL_SKIN, colors.Apply);
                else
                    compositor.SetPaletteSkin(TOOL_SKIN_DIRECTORY, TOOL_SKIN, null);
            }
        }

        bool aeroCodeChanged = (drawnAppearance?.Theme == Hex.Core.HexAeroColors.Theme)
            != (Appearance.EditorTheme == Hex.Core.HexAeroColors.Theme);
        if (paletteChanged || drawnAppearance != (Appearance.Skin, Appearance.EditorTheme))
            DrawEditorSkin();
        if (aeroCodeChanged)
        {
            codeEditing.ApplyCodeFont();
            languages.ApplyCSharpColors();
        }
        ApplyEffects();
    }

    /// <summary>Applies a changed appearance choice without rewriting it.</summary>
    internal void AppearanceSettingChanged()
    {
        RefreshAppearance();
        frame.UpdateBackdrop(!UseLiveAppearance);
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
            WindowsBackdrop.Changed -= OnPlatformAppearanceChanged;
        }

        if (systemAppearance is not null)
        {
            systemAppearance.Changed -= OnPlatformAppearanceChanged;
            systemAppearance = null;
        }
    }
}
