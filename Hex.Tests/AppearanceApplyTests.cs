using Hex.Core;
using Hex.Shell;

using Horizon.Platform;

namespace Hex.Tests;

public sealed class AppearanceApplyTests
{
    [Theory]
    [InlineData("solid", false, false, ThermalLevel.Nominal, "solid", 165, 1.0f)]
    [InlineData("glass", true, false, ThermalLevel.Nominal, "solid", 165, 1.0f)]
    [InlineData("glass", false, true, ThermalLevel.Nominal, "solid", 60, 0.0f)]
    [InlineData("glass", false, false, ThermalLevel.Serious, "solid", 60, 0.0f)]
    [InlineData("glass", false, false, ThermalLevel.Critical, "solid", 30, 0.0f)]
    public void ResolvesDrawingAndPacingTogether(string material, bool transparent, bool lowPower, ThermalLevel thermal,
        string effective, int ceiling, float glow)
    {
        var settings = new HexSettings(null) { Material = material };
        var environment = new HexAppearanceEnvironment(Windows: true, WindowsBuild: 22621, DisplayHz: 165,
            ReduceTransparency: transparent, LowPower: lowPower, Thermal: thermal);

        var state = HexAppearanceState.Resolve(settings, environment);

        Assert.Equal(effective, state.Material);
        Assert.Equal(ceiling, state.FrameCeiling);
        Assert.Equal(glow, state.GlowStrength);
        Assert.Equal(material, settings.Material);
    }

    [Theory]
    [InlineData(true, false, true)]
    [InlineData(true, true, false)]
    [InlineData(false, false, false)]
    public void LowLatencyRespectsTheDisplayPacer(bool selected, bool legacy, bool enabled) =>
        Assert.Equal(enabled, HexFrame.LowLatencyAllowed(selected, legacy));
}
