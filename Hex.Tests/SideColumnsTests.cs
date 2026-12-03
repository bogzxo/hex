using Hex.Dawn;

namespace Hex.Tests;

public sealed class SideColumnsTests
{
    [Theory]
    [InlineData(300.0f, 1.0f, 300.0f)]
    [InlineData(300.7f, 1.0f, 300.0f)]
    [InlineData(300.5f, 1.5f, 300.0f)]
    [InlineData(300.9f, 1.5f, 300.6666667f)]
    public void A_dragged_width_lands_on_whole_device_pixels(float drag, float pixels, float expected)
    {
        float snapped = HexSideColumns.Snap(drag, pixels);
        Assert.Equal(expected, snapped, 3);
        float devicePixels = snapped * pixels;
        Assert.Equal(MathF.Round(devicePixels), devicePixels, 3);
        Assert.True(snapped <= drag);
    }

    [Fact]
    public void The_dragged_side_stops_where_the_middle_would_go_under_its_least()
    {
        // 1000 of room for this side and the middle, the middle's least 400: no wider than 600
        Assert.Equal(600.0f, HexSideColumns.Dragged(900.0f, 90.0f, 640.0f, 1000.0f, 400.0f, 1.0f));
        Assert.Equal(350.0f, HexSideColumns.Dragged(350.4f, 90.0f, 640.0f, 1000.0f, 400.0f, 1.0f));
        Assert.Equal(90.0f, HexSideColumns.Dragged(10.0f, 90.0f, 640.0f, 1000.0f, 400.0f, 1.0f));
        Assert.Equal(640.0f, HexSideColumns.Dragged(900.0f, 90.0f, 640.0f, 3000.0f, 400.0f, 1.0f));
        // No room at all, it keeps its least rather than going under it
        Assert.Equal(90.0f, HexSideColumns.Dragged(300.0f, 90.0f, 640.0f, 200.0f, 400.0f, 1.0f));
    }

    [Fact]
    public void Through_a_drag_the_middle_alone_gives_and_takes_and_the_side_across_stays_put()
    {
        // The arithmetic Dawn lays its columns out with: the right side kept, the left dragged, the middle the rest
        const float available = 1600.0f, right = 360.0f, least = 300.0f;
        float pixels = 1.5f;
        float drag = 250.0f;
        for (int step = 1; step <= 30; step++)
        {
            drag += step <= 20 ? 6.3f : -9.1f;
            float left = HexSideColumns.Dragged(drag, 90.0f, 640.0f, available - right, least, pixels);
            float middle = available - left - right;
            Assert.True(middle >= least - 0.001f);
            Assert.Equal(available, left + middle + right, 3);
            Assert.Equal(MathF.Round(left * pixels), left * pixels, 3);
        }
    }
}
