using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.Platform;
using Horizon.UI.Skinning;

namespace Hex.Tests;

public sealed class WindowsAppearanceTests
{
    [Theory]
    [InlineData(true, true, "light", "dark")]
    [InlineData(true, false, "solstice", "solstice_day")]
    [InlineData(false, false, "dark", "dark")]
    [InlineData(true, null, "graphite", "graphite")]
    public void The_drawn_theme_follows_the_provider_only_when_enabled(bool follow, bool? dark, string chosen, string expected)
    {
        Assert.Equal(expected, HexAppearance.ThemeFor(follow, dark, "flat", chosen));
    }

    [Fact]
    public void Contrast_uses_system_background_text_and_highlight_and_the_default_DWM_border()
    {
        var colors = new HexAppearance.ContrastColors(Vector4.One, new(0, 0, 0, 1), new(0, 0, .5f, 1), new(.2f, 0, 0, 1), new(.5f, .5f, .5f, 1));
        var palette = new UIPalette();
        colors.Apply(palette);

        Assert.Equal(colors.Background, palette.Field);
        Assert.Equal(colors.Background, palette.Panel);
        Assert.Equal(colors.Text, palette.Text);
        Assert.Equal(colors.Text, palette.ControlText);
        Assert.Equal(colors.Highlight, palette.Highlight);
        Assert.Equal(colors.Link, palette.Link);
        Assert.True(palette.LightField);

        Assert.Null(HexAppearance.FrameFor(false, palette.Panel, palette.Border, highContrast: true).Border);
        Assert.Equal((0f, 0f, 0f), HexAppearance.FrameFor(false, palette.Panel, palette.Border, highContrast: false).Border);
        Assert.True(HexAppearance.FrameFor(true, palette.Panel, palette.Border, highContrast: false).Dark);
    }

    [Fact]
    public void The_opaque_DWM_border_preserves_the_tone_of_the_theme_s_translucent_edge()
    {
        var surface = new Vector4(.125f, .25f, .5f, 1f);
        Assert.Equal((.5625f, .625f, .75f), HexAppearance.FrameFor(true, surface, new Vector4(1f, 1f, 1f, .5f), highContrast: false).Border);
    }
    [Theory]
    [InlineData("solstice", "acrylic", true, false, false, WindowsBackdrop.Kind.Acrylic, WindowsBackdrop.Status.Off)]
    [InlineData("fluent", "solid", true, false, false, WindowsBackdrop.Kind.None, WindowsBackdrop.Status.Off)]
    [InlineData("solstice", "acrylic", false, false, false, WindowsBackdrop.Kind.Acrylic, WindowsBackdrop.Status.Inactive)]
    [InlineData("solstice", "acrylic", true, true, false, WindowsBackdrop.Kind.Acrylic, WindowsBackdrop.Status.EnergySaver)]
    [InlineData("solstice", "acrylic", true, false, true, WindowsBackdrop.Kind.Acrylic, WindowsBackdrop.Status.HighContrast)]
    public void RequestedBackdropComesFromTheResolvedMaterial(string theme, string material, bool focused, bool lowPower,
        bool contrast, WindowsBackdrop.Kind request, WindowsBackdrop.Status pause)
    {
        var settings = new HexSettings(null) { Theme = theme, Material = material };
        var environment = new HexAppearanceEnvironment(Windows: true, WindowsBuild: 22621, HdrDisplay: true,
            Focused: focused, LowPower: lowPower, Contrast: contrast);
        var state = HexAppearanceState.Resolve(settings, environment);

        Assert.Equal((request, pause), HexFrame.BackdropRequest(state));
        Assert.Equal(material == "acrylic" && !focused, state.BackdropTint);
    }

}
