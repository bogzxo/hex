using Hex.Dawn;

namespace Hex.Tests;

public sealed class PictureBarTests
{
    [Theory]
    [InlineData(0.0f, 12.0f)]
    [InlineData(38.0f, 50.0f)]
    [InlineData(-5.0f, 12.0f)]
    public void The_full_pictures_bar_sits_clear_of_the_window_title_bar(float titleBar, float barTop)
    {
        Assert.Equal(barTop, DawnScene.PictureBarTop(titleBar));
        Assert.True(DawnScene.PictureBarTop(titleBar) >= MathF.Max(0.0f, titleBar));
    }
}
