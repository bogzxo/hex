using Hex.Core;
using Hex.Shell;

using Horizon.Platform;

namespace Hex.Tests;

public class AppearanceStateTests
{
    private static readonly HexAppearanceEnvironment Windows = new(SystemDark: true, Windows: true, WindowsBuild: 22621, DisplayHz: 165);

    [Fact]
    public void Fresh_settings_use_solid_and_follow_the_platform_default()
    {
        var settings = new HexSettings(null);
        Assert.Equal("solid", settings.Material);
        Assert.Equal(HexSettings.FollowsSystemByDefault ? "system" : "dark", settings.ThemeMode);
        Assert.Equal("solstice_dusk", HexAppearanceState.Resolve(settings, Windows).TerminalTheme);
        Assert.False(settings.DecorativeEffects);
    }

    [Theory]
    [InlineData("solstice", "solstice_day", "solstice_day_dusk", "None")]
    [InlineData("fluent", "acrylic_light", "acrylic_light", "None")]
    [InlineData("classic", "light", "light", "None")]
    [InlineData("graphite", "graphite", "graphite", "SingleMode")]
    public void Families_keep_their_own_palette_and_terminal_variant(string family, string editor, string terminal, string expectedReason)
    {
        var settings = new HexSettings(null) { Theme = family, ThemeMode = "light" };
        var resolved = HexAppearanceState.Resolve(settings, Windows);
        Assert.Equal(editor, resolved.EditorTheme);
        Assert.Equal(terminal, resolved.TerminalTheme);
        Assert.Equal(expectedReason, resolved.ThemeReason.ToString());
        Assert.Equal("light", settings.ThemeMode);
        Assert.Equal(family, settings.Theme);
    }

    [Fact]
    public void System_mode_resolves_in_family_and_explicit_terminal_theme_wins()
    {
        var settings = new HexSettings(null) { Theme = "fluent", ThemeMode = "system" };
        var resolved = HexAppearanceState.Resolve(settings, Windows with { SystemDark = false, TerminalTheme = "graphite" });
        Assert.Equal("acrylic_light", resolved.EditorTheme);
        Assert.Equal("graphite", resolved.TerminalTheme);
        Assert.True(resolved.FollowsSystem);
        Assert.Equal("solid", resolved.Material);
    }

    [Fact]
    public void Material_wins_on_hdr_and_inactive_acrylic_keeps_its_sdr_surface()
    {
        var settings = new HexSettings(null) { Material = "acrylic", TextSmoothing = "subpixel" };
        var facts = Windows with { HdrDisplay = true };
        var active = HexAppearanceState.Resolve(settings, facts);
        Assert.Equal("acrylic", active.Material);
        Assert.Equal(AppearanceReason.Material, active.HdrReason);
        Assert.Equal("HDR paused: Acrylic needs a standard-range surface.",
            SettingsPageTexts.AppearanceStatus("hdr", active, facts));
        Assert.Equal("grayscale", active.TextSmoothing);
        Assert.Equal(AppearanceReason.Material, active.TextSmoothingReason);

        var inactive = HexAppearanceState.Resolve(settings, Windows with { HdrDisplay = true, Focused = false });
        Assert.Equal("solid", inactive.Material);
        Assert.True(inactive.BackdropTint);
        Assert.Equal(AppearanceReason.Inactive, inactive.MaterialReason);
        Assert.Equal(AppearanceReason.Material, inactive.HdrReason);
    }

    [Fact]
    public void Unsupported_material_is_reported_before_accessibility_and_power()
    {
        var settings = new HexSettings(null) { Material = "acrylic", DecorativeEffects = true };
        var state = HexAppearanceState.Resolve(settings, Windows with
        {
            WindowsBuild = 22000, Contrast = true, ReduceTransparency = true, EnergySaver = true, HdrDisplay = true
        });
        Assert.Equal(AppearanceReason.Unsupported, state.MaterialReason);
        Assert.True(state.SystemColors);
        Assert.Equal(AppearanceReason.Contrast, state.EffectsReason);
        Assert.Equal(AppearanceReason.EnergySaver, state.HdrReason);
        Assert.Equal("acrylic", settings.Material);

        state = HexAppearanceState.Resolve(settings, Windows with { BackdropAvailable = false, HdrDisplay = true });
        Assert.Equal("solid", state.Material);
        Assert.True(state.Hdr);
    }

    [Fact]
    public void Mica_is_only_available_as_a_diagnostic_override()
    {
        var settings = new HexSettings(null);
        Assert.True(settings.TryApply("material", new Horizon.HIDL.Runtime.StringValue("mica")));
        Assert.Equal("solid", settings.Material);
        var state = HexAppearanceState.Resolve(settings, Windows with { MaterialOverride = "mica", HdrDisplay = true });
        Assert.Equal("mica", state.Material);
        Assert.Equal(AppearanceReason.EnvironmentOverride, state.MaterialReason);
        Assert.Equal(AppearanceReason.Material, state.HdrReason);
    }

    [Fact]
    public void Accessibility_beats_power_and_disables_motion_and_effects()
    {
        var settings = new HexSettings(null)
        {
            Theme = "graphite", ThemeMode = "light", Material = "glass", DecorativeEffects = true,
            EffectSparks = true, EffectTypingSparks = true, CaretGlide = 0.12f
        };
        var state = HexAppearanceState.Resolve(settings, Windows with
        {
            Contrast = true, ReduceTransparency = true, ReduceMotion = true, Thermal = ThermalLevel.Critical, HdrDisplay = true
        });
        Assert.True(state.SystemColors);
        Assert.Equal(AppearanceReason.Contrast, state.MaterialReason);
        Assert.False(state.SaveSparks);
        Assert.False(state.TypingSparks);
        Assert.Equal(AppearanceReason.ReduceMotion, state.MotionReason);
        Assert.Equal(0, state.AnimationSpeed);
        Assert.Equal(0, state.CaretGlide);
        Assert.Equal(30, state.FrameCeiling);
        Assert.Equal(AppearanceReason.ThermalCritical, state.FrameReason);
        Assert.Contains("motion=reduced(system)", state.Describe());
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Reduced_transparency_pauses_glass_on_both_desktop_platforms(bool windows)
    {
        var settings = new HexSettings(null) { Material = "glass" };
        var facts = new HexAppearanceEnvironment(Windows: windows, ReduceTransparency: true);
        var state = HexAppearanceState.Resolve(settings, facts);
        Assert.Equal("solid", state.Material);
        Assert.Equal(AppearanceReason.ReduceTransparency, state.MaterialReason);
        Assert.Contains("chosen glass; reduce_transparency", state.Describe());
        Assert.Contains(windows ? "Transparency effects are off" : "Reduce Transparency is on",
            SettingsPageTexts.AppearanceStatus("material", state, facts));
        Assert.Equal("glass", settings.Material);
    }

    [Fact]
    public void Serious_and_low_power_pause_glass_by_default()
    {
        var settings = new HexSettings(null) { Material = "glass", FrameRate = "30" };
        var serious = HexAppearanceState.Resolve(settings, Windows with { Thermal = ThermalLevel.Serious });
        Assert.Equal(AppearanceReason.ThermalSerious, serious.MaterialReason);
        Assert.Equal(AppearanceReason.None, serious.FrameReason);
        Assert.Equal(30, serious.FrameCeiling);

        var saverFacts = Windows with { EnergySaver = true };
        var saver = HexAppearanceState.Resolve(settings, saverFacts);
        Assert.Equal(AppearanceReason.EnergySaver, saver.MaterialReason);
        Assert.Contains("Energy Saver is on", SettingsPageTexts.AppearanceStatus("material", saver, saverFacts));

        var glass = HexAppearanceState.Resolve(settings, Windows with { LowPower = true, PauseGlassInLowPower = false });
        Assert.Equal("glass", glass.Material);
        Assert.Equal(0, glass.GlowStrength);
    }

    [Fact]
    public void Battery_alone_only_dims_glow_and_pauses_hdr_when_enabled()
    {
        var settings = new HexSettings(null) { Material = "glass", LowLatency = true, FrameRate = "60" };
        var environment = Windows with { OnBattery = true, HdrDisplay = true };
        var state = HexAppearanceState.Resolve(settings, environment);
        Assert.Equal("glass", state.Material);
        Assert.Equal(0.5f, state.GlowStrength);
        Assert.Equal(60, state.FrameCeiling);
        Assert.Equal(AppearanceReason.Battery, state.HdrReason);

        settings.ReduceOnBattery = false;
        state = HexAppearanceState.Resolve(settings, environment);
        Assert.True(state.Hdr);
        Assert.Equal(1, state.GlowStrength);
    }

    [Fact]
    public void Fakes_add_facts_without_changing_the_input()
    {
        var fake = HexAppearanceEnvironment.ParseFake(" battery, low_power, REDUCE_MOTION, reduce_transparency,, contrast, hdr_display, old_windows ");
        var changed = Windows.WithFake(fake);
        Assert.True(changed.OnBattery && changed.LowPower && changed.ReduceMotion && changed.ReduceTransparency && changed.Contrast && changed.HdrDisplay);
        Assert.False(Windows.OnBattery);
        Assert.True(changed.WindowsBuild < 22621);
    }

    [Fact]
    public void Presets_keep_the_requested_built_ins_and_save_the_canonical_choices()
    {
        var settings = new HexSettings(null);
        var presets = HexPresets.All(settings, windows: true);
        Assert.Contains(presets, preset => preset.Name == "Windows Aero" && preset.BuiltIn);
        Assert.Contains(HexPresets.All(settings, windows: false), preset => preset.Name == "Windows Aero" && preset.BuiltIn);
        Assert.DoesNotContain(HexPresets.All(settings, windows: false), preset => preset.Name == HexPresets.WindowsAcrylic);
        Assert.Contains(HexAppearance.Families, family => family is { Key: "fluent", Title: "Fluent" });

        settings.Theme = "graphite";
        Assert.Null(HexPresets.Apply(presets[1], settings));
        Assert.Equal("graphite", settings.Theme);
        Assert.Equal("glass", settings.Material);
        Assert.Equal("fluid", HexGlass.Style(settings.GlassBlur, settings.GlassClarity, settings.GlassBend));
        Assert.True(HexPresets.Save(settings, "My setup", AppearanceMigration.Match));
        settings.Material = "solid";
        Assert.Equal(AppearanceMigration.Match, HexPresets.Apply(HexPresets.All(settings, windows: true)[^1], settings));
        Assert.Equal("glass", settings.Material);

        Assert.Equal(AppearanceMigration.Match, HexPresets.Apply(presets[^1], settings));
        Assert.Equal("visual_studio", settings.Theme);
        Assert.Equal("cascadia_mono", settings.CodeFont);
        Assert.Equal("skin", settings.CSharpColors);
        Assert.True(settings.VisualStudioKeys);
    }
}
