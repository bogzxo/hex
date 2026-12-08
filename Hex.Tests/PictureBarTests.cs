using Hex.Module.Agentic;

namespace Hex.Tests;

public sealed class PictureBarTests
{
    [Theory]
    [InlineData(0.0f, 12.0f)]
    [InlineData(38.0f, 50.0f)]
    [InlineData(-5.0f, 12.0f)]
    public void The_full_pictures_bar_sits_clear_of_the_window_title_bar(float titleBar, float barTop)
    {
        Assert.Equal(barTop, AgenticController.PictureBarTop(titleBar));
        Assert.True(AgenticController.PictureBarTop(titleBar) >= MathF.Max(0.0f, titleBar));
    }
}
