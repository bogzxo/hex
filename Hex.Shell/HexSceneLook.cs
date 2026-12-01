using System.Numerics;

using Hex.Core;

using Horizon.Core;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Skinning;

namespace Hex.Shell;

internal readonly record struct HexLookSkin(string Name, string Directory, string File,
    bool UseTerminalTheme = false, bool SystemContrast = false);

internal readonly record struct HexLookInputs(string TerminalTheme, bool Animations = true);

/// <summary>Applies the Hex frame's shared appearance and lets a scene dress its own surfaces.</summary>
internal sealed class HexSceneLook(UICompositor compositor, WindowManager window, bool selfTest,
    HexLookSkin skin, Action dress, Action dressFade, Func<Vector2?>? caret = null,
    string? initialTheme = null, (float R, float G, float B)? initialAccent = null) : IDisposable
{
    private IPlatformAppearance? systemAppearance;
    private (float R, float G, float B)? systemAccent = initialAccent;
    private HexAppearance.ContrastColors? windowsContrast;
    private string? drawnTheme = initialTheme;
    private bool lightsPaused;

    internal HexFrame Frame { get; } = new(compositor);
    internal float AnimationSpeed { get; private set; }

    // Seed the compositor once so the first update can reuse its skin.
    internal static (float R, float G, float B)? ApplyInitialAccent(bool selfTest)
    {
        if (selfTest || PlatformAppearance.Accent is not { } accent)
            return null;
        SetAccent(accent);
        return accent;
    }

    private static void SetAccent((float R, float G, float B) color) =>
        UISkin.SetSystemAccent(new Vector4(color.R, color.G, color.B, 1.0f));

    // The effect layer goes over the scene's own content. The field of light goes under it.
    internal void BuildEffects() => Frame.BuildEffects();

    internal void FollowAppearance()
    {
        if (selfTest)
            return;

        PlatformAppearance.Changed += Wake;
        WindowsBackdrop.Changed += Wake;
    }

    internal void Apply(HexSettings settings, HexLookInputs inputs)
    {
        Resolve(settings, inputs);
        DrawTheme();
        Frame.UpdateBackdrop(selfTest);
        AnimationSpeed = inputs.Animations ? Frame.Appearance.AnimationSpeed : 0.0f;
        Frame.ApplyEffects(settings, AnimationSpeed, selfTest);
        dress();
    }

    /// <summary>Refreshes appearance after focus and platform changes. Returns whether the scene can animate its effects.</summary>
    internal bool Tick(HexSettings settings, HexLookInputs inputs, bool sceneActive = true)
    {
        bool faded = Frame.UpdateGlassFade(window, selfTest);
        bool changed = Resolve(settings, inputs);
        bool backdropChanged = Frame.UpdateBackdrop(selfTest);
        if (changed || backdropChanged || !Frame.IsCurrent || Frame.LowLatencyChanged(settings) || DrawTheme())
            Apply(settings, inputs);
        else if (faded)
            dressFade();

        bool active = selfTest || (sceneActive && window.IsFocused && !window.IsMinimized);
        if (active && Frame.Appearance.DecorativeEffects)
        {
            lightsPaused = false;
            Frame.UpdateLights(caret?.Invoke());
        }
        else if (!lightsPaused)
        {
            lightsPaused = true;
            Frame.Lights?.Clear();
            Frame.Sparks?.Clear();
        }

        return active;
    }

    private bool Resolve(HexSettings settings, HexLookInputs inputs)
    {
        if (!selfTest && systemAppearance is null && window.Host.Appearance is { } found)
        {
            systemAppearance = found;
            found.Changed += Wake;
        }

        IPlatformAppearance? platform = selfTest ? null : systemAppearance ??
            (PlatformAppearance.IsSupported ? PlatformAppearance.Current : null);
        return Frame.ResolveAppearance(settings, window, selfTest, platform?.IsDark,
            platform?.ReduceTransparency == true, platform?.IncreaseContrast == true, platform?.ReduceMotion == true,
            inputs.TerminalTheme);
    }

    private bool DrawTheme()
    {
        bool paletteChanged = false;
        if (skin.SystemContrast && OperatingSystem.IsWindows())
        {
            var contrast = Frame.Appearance.SystemColors ? HexAppearance.ReadContrastColors() : (HexAppearance.ContrastColors?)null;
            if (windowsContrast != contrast)
            {
                windowsContrast = contrast;
                compositor.SetPaletteSkin(skin.Directory, skin.File, contrast is { } colors ? colors.Apply : null);
                paletteChanged = true;
            }
        }

        var accent = selfTest ? null : systemAppearance?.Accent ?? PlatformAppearance.Accent;
        if (systemAccent != accent)
        {
            systemAccent = accent;
            if (accent is { } color)
                SetAccent(color);
            paletteChanged = true;
        }

        string wanted = skin.UseTerminalTheme ? Frame.Appearance.TerminalTheme : Frame.Appearance.EditorTheme;
        UISkinChoice? available = UISkins.Find(skin.Name);
        string theme = available is not null && available.Has(wanted) ? wanted : available?.UsualTheme ?? wanted;
        if (!paletteChanged && drawnTheme == theme)
            return false;

        drawnTheme = theme;
        compositor.SetSkin(skin.Directory, skin.File, theme);
        return true;
    }

    private void Wake() => window.Wake();

    public void Dispose()
    {
        PlatformAppearance.Changed -= Wake;
        WindowsBackdrop.Changed -= Wake;
        if (systemAppearance is not null)
            systemAppearance.Changed -= Wake;
    }
}
