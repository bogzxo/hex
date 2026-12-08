using System.Globalization;

using Hex.Core;

using Horizon.Platform;

namespace Hex.Shell;

internal enum AppearanceReason
{
    None,
    Unsupported,
    SingleMode,
    Contrast,
    ReduceTransparency,
    UserTransparency,
    ReduceMotion,
    ThermalCritical,
    EnergySaver,
    LowPower,
    ThermalSerious,
    SdrDisplay,
    Material,
    Inactive,
    Battery,
    EnvironmentOverride
}

/// <summary>The platform facts needed to decide appearance, independent of the saved choices.</summary>
internal sealed record HexAppearanceEnvironment(
    bool? SystemDark = null,
    bool Windows = false,
    int WindowsBuild = 0,
    bool ReduceTransparency = false,
    bool Contrast = false,
    bool ReduceMotion = false,
    bool OnBattery = false,
    bool LowPower = false,
    bool EnergySaver = false,
    ThermalLevel Thermal = ThermalLevel.Nominal,
    bool HdrDisplay = false,
    bool Focused = true,
    bool BackdropAvailable = true,
    double DisplayHz = 60,
    string TerminalTheme = AppearanceMigration.Match,
    bool PauseGlassInLowPower = true,
    string? MaterialOverride = null)
{
    private static readonly IReadOnlySet<string> Fake = ParseFake(Environment.GetEnvironmentVariable("HEX_FAKE_ENVIRONMENT"));

    internal static IReadOnlySet<string> ParseFake(string? value) =>
        new HashSet<string>((value ?? string.Empty).Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries),
            StringComparer.OrdinalIgnoreCase);

    internal static HexAppearanceEnvironment Current(bool? dark, bool reduceTransparency, bool contrast, bool reduceMotion,
        DisplayColorInfo display, bool focused, double displayHz, string terminalTheme)
    {
        bool windows = OperatingSystem.IsWindows();
        if (double.TryParse(Environment.GetEnvironmentVariable("HORIZON_DISPLAY_HZ"), NumberStyles.Float,
            CultureInfo.InvariantCulture, out double forcedHz) && forcedHz is >= 1 and <= 1000)
            displayHz = forcedHz;

        bool lowPower = PlatformPower.IsLowPowerMode;
        bool forceSdr = Environment.GetEnvironmentVariable("HORIZON_HDR") == "off";
        bool forceHdr = Environment.GetEnvironmentVariable("HORIZON_HDR") == "on";
        return new HexAppearanceEnvironment(
            SystemDark: dark,
            Windows: windows,
            WindowsBuild: windows ? Environment.OSVersion.Version.Build : 0,
            ReduceTransparency: reduceTransparency || (windows && Environment.GetEnvironmentVariable("HORIZON_WIN_BACKDROP_TRANSPARENCY") == "off"),
            Contrast: contrast,
            ReduceMotion: reduceMotion,
            OnBattery: PlatformPower.IsOnBattery,
            LowPower: lowPower && !windows,
            EnergySaver: lowPower && windows,
            Thermal: PlatformPower.Thermal,
            HdrDisplay: !forceSdr && (forceHdr || display.IsHdrActive || display.MaxPotentialHeadroom > 1.0f),
            Focused: focused && !(windows && Environment.GetEnvironmentVariable("HORIZON_WIN_BACKDROP_FOCUS") == "inactive"),
            DisplayHz: displayHz,
            TerminalTheme: terminalTheme,
            MaterialOverride: windows ? Environment.GetEnvironmentVariable("HORIZON_WIN_BACKDROP") switch
            {
                "mica" or "mica_alt" => "mica",
                "acrylic" => "acrylic",
                "off" => "solid",
                _ => null
            } : null).WithFake(Fake);
    }

    internal HexAppearanceEnvironment WithFake(IReadOnlySet<string> fake) => this with
    {
        OnBattery = OnBattery || fake.Contains("battery"),
        LowPower = LowPower || fake.Contains("low_power"),
        ReduceMotion = ReduceMotion || fake.Contains("reduce_motion"),
        ReduceTransparency = ReduceTransparency || fake.Contains("reduce_transparency"),
        Contrast = Contrast || fake.Contains("contrast"),
        HdrDisplay = HdrDisplay || fake.Contains("hdr_display"),
        Windows = Windows || fake.Contains("old_windows"),
        WindowsBuild = fake.Contains("old_windows") ? 19045 : WindowsBuild
    };
}

internal sealed record HexAppearanceState(
    string Family, string Skin, string EditorTheme, string TerminalTheme, string Mode, bool FollowsSystem,
    AppearanceReason ThemeReason, bool SystemColors, string ChosenMaterial, string Material, AppearanceReason MaterialReason,
    bool BackdropTint, bool ReducedMotion, AppearanceReason MotionReason, float AnimationSpeed, float CaretGlide,
    bool DecorativeEffects, AppearanceReason EffectsReason, bool CaretGlow, bool Spotlight, bool Ripples, bool Trail,
    bool SaveSparks, bool TypingSparks, bool Hdr, bool SimulatedHdr, AppearanceReason HdrReason,
    double FrameCeiling, AppearanceReason FrameReason, float GlowStrength, string TextSmoothing,
    AppearanceReason TextSmoothingReason)
{
    public HexBackdropLook? BackdropLook { get; init; }

    public static HexAppearanceState Resolve(HexSettings settings, HexAppearanceEnvironment environment)
    {
        var (skin, family) = HexSettings.SkinAndFamily(settings.Theme);
        bool flat = skin == HexSettings.USUAL_SKIN;
        bool follows = settings.ThemeMode == "system" && environment.SystemDark.HasValue;
        bool light = settings.ThemeMode == "light" || follows && environment.SystemDark == false;
        string? variant = flat ? HexSettings.VariantOf(family, light) : null;
        string editor = variant ?? family;
        string terminal = environment.TerminalTheme == AppearanceMigration.Match
            ? HexSettings.MatchingTerminalTheme(skin, editor) : environment.TerminalTheme;
        bool actualLight = variant is not null ? light : flat && HexSettings.ModeOf(skin, editor) == "light";
        AppearanceReason themeReason = actualLight != light ? AppearanceReason.SingleMode :
            environment.Contrast ? AppearanceReason.Contrast : AppearanceReason.None;

        AppearanceReason power = environment.Thermal == ThermalLevel.Critical ? AppearanceReason.ThermalCritical
            : environment.EnergySaver ? AppearanceReason.EnergySaver
            : environment.LowPower ? AppearanceReason.LowPower
            : environment.Thermal == ThermalLevel.Serious ? AppearanceReason.ThermalSerious : AppearanceReason.None;
        bool conserving = power != AppearanceReason.None;
        bool onBattery = environment.OnBattery && settings.ReduceOnBattery;
        string requested = environment.MaterialOverride ?? settings.Material;
        bool native = requested is "mica" or "acrylic";
        HexBackdropLook? backdropLook = flat ? HexBackdropLook.For(family, settings) : null;
        AppearanceReason materialReason = requested == "solid" ? AppearanceReason.None
            : !flat || native && (!environment.Windows || environment.WindowsBuild < 22621 || !environment.BackdropAvailable) ? AppearanceReason.Unsupported
            : environment.Contrast ? AppearanceReason.Contrast
            : environment.ReduceTransparency ? AppearanceReason.ReduceTransparency
            : backdropLook.HasValue && !settings.AeroTransparency ? AppearanceReason.UserTransparency
            : conserving && (power == AppearanceReason.ThermalCritical || native || environment.PauseGlassInLowPower) ? power
            : backdropLook.HasValue && onBattery ? AppearanceReason.Battery
            : requested == "acrylic" && !environment.Focused && backdropLook?.KeepWhenInactive != true ? AppearanceReason.Inactive
            : AppearanceReason.None;
        string material = materialReason == AppearanceReason.None ? requested : "solid";
        if (materialReason == AppearanceReason.None && requested != settings.Material)
            materialReason = AppearanceReason.EnvironmentOverride;
        bool tint = materialReason == AppearanceReason.Inactive;
        bool backdrop = tint || material is "mica" or "acrylic";

        bool reduced = settings.Motion == "reduced" || environment.ReduceMotion;
        AppearanceReason motionReason = settings.Motion != "reduced" && environment.ReduceMotion
            ? AppearanceReason.ReduceMotion : AppearanceReason.None;
        AppearanceReason effectsReason = !settings.DecorativeEffects ? AppearanceReason.None
            : environment.Contrast ? AppearanceReason.Contrast : power;
        bool effects = settings.DecorativeEffects && effectsReason == AppearanceReason.None;

        AppearanceReason hdrReason = settings.Hdr == "off" ? AppearanceReason.None
            : !environment.HdrDisplay && !settings.HdrSimulate ? AppearanceReason.SdrDisplay
            : conserving ? power
            : backdrop ? AppearanceReason.Material
            : onBattery ? AppearanceReason.Battery
            : AppearanceReason.None;
        bool hdr = settings.Hdr == "auto" && hdrReason == AppearanceReason.None;

        double display = double.IsFinite(environment.DisplayHz) && environment.DisplayHz > 0 ? environment.DisplayHz : 60;
        double frame = settings.FrameRate switch { "30" => Math.Min(display, 30), "60" => Math.Min(display, 60), _ => display };
        double powerCeiling = power == AppearanceReason.ThermalCritical ? 30 : 60;
        AppearanceReason frameReason = conserving && frame > powerCeiling ? power : AppearanceReason.None;

        return new(family, skin, editor, terminal, actualLight ? "light" : "dark", follows,
            themeReason, environment.Windows && environment.Contrast, settings.Material, material, materialReason, tint, reduced, motionReason,
            reduced ? 0 : settings.AnimationSpeed, reduced ? 0 : settings.CaretGlide, effects, effectsReason,
            effects && settings.EffectCaretGlow, effects && settings.EffectSpotlight, effects && settings.EffectRipples,
            effects && settings.EffectTrail, effects && settings.EffectSparks, effects && settings.EffectTypingSparks,
            hdr, hdr && settings.HdrSimulate && !environment.HdrDisplay, hdrReason, frameReason == AppearanceReason.None ? frame : powerCeiling,
            frameReason, conserving ? 0 : onBattery ? 0.5f : 1, backdrop ? "grayscale" : settings.TextSmoothing,
            backdrop && settings.TextSmoothing != "grayscale" ? AppearanceReason.Material : AppearanceReason.None)
        {
            BackdropLook = environment.Contrast ? null : backdropLook
        };
    }

    public string Describe()
    {
        static string Status(AppearanceReason reason) => reason == AppearanceReason.None ? string.Empty : $"({KeyOf(reason)})";
        string theme = SystemColors ? "system(contrast)" : EditorTheme;
        string mode = (FollowsSystem, ThemeReason) switch
        {
            (true, AppearanceReason.SingleMode) => $"{Mode}(system; single_mode)",
            (true, _) => $"{Mode}(system)",
            (false, AppearanceReason.SingleMode) => $"{Mode}(single_mode)",
            _ => Mode
        };
        string material = MaterialReason == AppearanceReason.None ? Material : $"{Material}(chosen {ChosenMaterial}; {KeyOf(MaterialReason)})";
        string motion = ReducedMotion ? MotionReason == AppearanceReason.ReduceMotion ? "reduced(system)" : "reduced" : "full";
        string hdr = Hdr ? SimulatedHdr ? "simulated" : "on" : "off";
        return $"theme={theme} mode={mode} material={material} motion={motion} effects={(DecorativeEffects ? "on" : "off")}{Status(EffectsReason)} " +
            $"hdr={hdr}{Status(HdrReason)} frame_ceiling={FrameCeiling.ToString("0.##", CultureInfo.InvariantCulture)}{Status(FrameReason)}";
    }

    private static string KeyOf(AppearanceReason reason) => reason switch
    {
        AppearanceReason.ReduceTransparency => "reduce_transparency",
        AppearanceReason.UserTransparency => "user_transparency",
        AppearanceReason.ReduceMotion => "reduce_motion",
        AppearanceReason.ThermalCritical => "thermal_critical",
        AppearanceReason.EnergySaver => "energy_saver",
        AppearanceReason.LowPower => "low_power",
        AppearanceReason.ThermalSerious => "thermal_serious",
        AppearanceReason.SdrDisplay => "sdr_display",
        AppearanceReason.SingleMode => "single_mode",
        AppearanceReason.EnvironmentOverride => "environment_override",
        _ => reason.ToString().ToLowerInvariant()
    };
}
