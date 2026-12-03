using Hex.Dawn;

namespace Hex.Tests;

public class TallMenuSelfTestTests
{
    [Fact]
    public void The_tall_menu_fixture_overflows_a_retina_frame_at_one_ui_unit_per_pixel()
    {
        const float logicalHeight = 1000f, backingScale = 2f, rowHeight = 28f;
        float frameHeight = logicalHeight * backingScale;

        Assert.Equal(60, DawnScene.TallMenuRows(logicalHeight, rowHeight));
        Assert.True(DawnScene.TallMenuRows(frameHeight, rowHeight) * rowHeight > frameHeight);
    }
}
