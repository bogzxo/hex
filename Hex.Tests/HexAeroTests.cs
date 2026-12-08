using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.Platform;
using Horizon.UI.Skinning;

namespace Hex.Tests;

public sealed class HexAeroTests
{
    private static readonly HexAppearanceEnvironment Windows = new(Windows: true, WindowsBuild: 22621, SystemDark: true);

    [Theory]
    [InlineData(true, "acrylic")]
    [InlineData(false, "glass")]
    public void Preset_picks_platform_glass_and_matches_the_light_terminal(bool windows, string material)
    {
        var settings = new HexSettings(null) { VisualStudioKeys = true };
        HexLook preset = Assert.Single(HexPresets.All(settings, windows), look => look.Name == HexAeroColors.Name);
        string? terminal = HexPresets.Apply(preset, settings);
        Assert.Equal(AppearanceMigration.Match, terminal);

        settings.ThemeMode = "system";
        var state = HexAppearanceState.Resolve(settings, Windows with { Windows = windows });
        Assert.Equal(HexAeroColors.Theme, state.EditorTheme);
        Assert.Equal(HexAeroColors.Theme, state.TerminalTheme);
        Assert.Equal("light", state.Mode);
        Assert.Equal(material, state.Material);
        Assert.True(settings.VisualStudioKeys);
    }

    [Fact]
    public void Aero_glass_stays_live_inactive_and_obeys_power_and_privacy_settings()
    {
        var settings = new HexSettings(null) { Theme = HexAeroColors.Theme, Material = "acrylic" };
        var inactive = Windows with { Focused = false };
        var state = HexAppearanceState.Resolve(settings, inactive);
        Assert.Equal("acrylic", state.Material);
        Assert.Equal(WindowsBackdrop.Status.Off, HexFrame.BackdropRequest(state).Pause);

        Assert.Equal(AppearanceReason.ReduceTransparency,
            HexAppearanceState.Resolve(settings, inactive with { ReduceTransparency = true }).MaterialReason);
        Assert.Equal(AppearanceReason.Contrast,
            HexAppearanceState.Resolve(settings, inactive with { Contrast = true }).MaterialReason);
        Assert.Equal(AppearanceReason.EnergySaver,
            HexAppearanceState.Resolve(settings, inactive with { EnergySaver = true }).MaterialReason);
        Assert.Equal(AppearanceReason.Battery,
            HexAppearanceState.Resolve(settings, inactive with { OnBattery = true }).MaterialReason);

        settings.AeroTransparency = false;
        state = HexAppearanceState.Resolve(settings, inactive);
        Assert.Equal("solid", state.Material);
        Assert.Equal("acrylic", state.ChosenMaterial);
        Assert.Equal(WindowsBackdrop.Status.TransparencyDisabled, HexFrame.BackdropRequest(state).Pause);
    }

    [Fact]
    public void Changing_swatch_restores_its_intensity_and_a_saved_preset_keeps_the_custom_value()
    {
        var settings = new HexSettings(null) { Theme = HexAeroColors.Theme };
        Assert.Equal(HexAeroColors.DefaultIntensity, settings.AeroIntensity);
        Assert.True(settings.TryApply(HexAeroColors.ColorKey, new StringValue("ruby")));
        Assert.Equal(66.0f, settings.AeroIntensity);
        Assert.True(settings.TryApply(HexAeroColors.IntensityKey, new NumberValue(33.0f)));
        Assert.True(HexPresets.Save(settings, "My Aero", AppearanceMigration.Match));

        Assert.True(settings.TryApply(HexAeroColors.ColorKey, new StringValue("sea")));
        HexPresets.Apply(Assert.Single(HexPresets.All(settings, windows: true), preset => preset.Name == "My Aero"), settings);

        Assert.Equal("ruby", settings.AeroColor);
        Assert.Equal(33.0f, settings.AeroIntensity);
    }

    [Fact]
    public void The_focus_tint_reverses_in_place_and_stops_animating_at_its_endpoint()
    {
        var fade = new HexGlassFade();
        fade.Update(0, focused: false, glassLive: true, animate: true, keepGlassWhenInactive: true);
        fade.Update(0.11, focused: false, glassLive: true, animate: true, keepGlassWhenInactive: true);
        float reached = fade.Fallback;
        Assert.InRange(reached, 0.5f, 0.99f);

        fade.Update(0.11, focused: true, glassLive: true, animate: true, keepGlassWhenInactive: true);
        Assert.Equal(reached, fade.Fallback);
        fade.Update(0.40, focused: true, glassLive: true, animate: true, keepGlassWhenInactive: true);
        Assert.Equal(0.0f, fade.Fallback);
        Assert.False(fade.Running);
        Assert.False(fade.Update(0.75, focused: true, glassLive: true, animate: true, keepGlassWhenInactive: true));
    }

    [Fact]
    public void Four_colour_surface_ramp_has_distinct_edges_on_both_sides_of_its_split()
    {
        Vector4 top = Vector4.One, upper = Vector4.One * 0.9f, lower = Vector4.One * 0.6f, bottom = Vector4.One * 0.8f;
        Assert.Equal(top, UISurfaceStyles.Sample(top, bottom, upper, lower, 0));
        Assert.Equal(upper, UISurfaceStyles.Sample(top, bottom, upper, lower, 63));
        Assert.Equal(lower, UISurfaceStyles.Sample(top, bottom, upper, lower, 64));
        Assert.Equal(bottom, UISurfaceStyles.Sample(top, bottom, upper, lower, 127));
        Assert.InRange(UISurfaceStyles.Sample(top, bottom, null, null, 64).X, 0.89f, 0.91f);
    }
}
