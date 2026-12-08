using System.Numerics;

using Hex.Dawn;

using Horizon.Engine;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

using Xunit;

namespace Hex.Tests;

public sealed class HexDesignerRevampTests
{
    private static UISkin CreateTestSkin()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        return new UISkin(font);
    }

    [Fact]
    public void DragResizeAnchored_keeps_opposite_edge_pinned_for_center_and_edge_pivots_and_supports_aspect_lock()
    {
        UISkin skin = CreateTestSkin();
        var root = new Panel { Size = new Vector2(800.0f, 600.0f) };
        var box = root.Add(new Panel
        {
            Anchor = Origin.Center,
            Pivot = Origin.Center,
            Position = new Vector2(100.0f, 50.0f),
            Size = new Vector2(200.0f, 100.0f)
        });
        root.MeasureTree(skin);
        root.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(800.0f, 600.0f)));

        float initialRight = box.Bounds.Max.X;
        float initialBottom = box.Bounds.Min.Y;

        // Dragging Left edge left by -40 grows width to 240 and shifts centered Pivot by -20 so Right stays pinned!
        box.BeginResize(UIResize.Left, new Vector2(box.Bounds.Min.X, box.Bounds.Center.Y));
        Assert.True(box.DragResizeAnchored(new Vector2(box.Bounds.Min.X - 40.0f, box.Bounds.Center.Y)));
        box.EndResize();

        root.MeasureTree(skin);
        root.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(800.0f, 600.0f)));
        Assert.Equal(240.0f, box.Size.X, 1);
        Assert.Equal(initialRight, box.Bounds.Max.X, 1);

        // Dragging Top-Right corner with lockAspect=true preserves 2.4:1 aspect ratio
        float prevAspect = box.Size.X / box.Size.Y;
        box.BeginResize(UIResize.Right | UIResize.Top, new Vector2(box.Bounds.Max.X, box.Bounds.Max.Y));
        Assert.True(box.DragResizeAnchored(new Vector2(box.Bounds.Max.X + 48.0f, box.Bounds.Max.Y + 5.0f), lockAspect: true));
        box.EndResize();

        Assert.Equal(prevAspect, box.Size.X / box.Size.Y, 2);
        Assert.True(box.Bounds.Min.Y >= initialBottom - 1.0f);
    }

    [Fact]
    public void Designer_expanded_palette_includes_modern_widgets_and_descriptions()
    {
        Assert.Contains("dock_workspace", HexDesigner.Palette);
        Assert.Contains("window", HexDesigner.Palette);
        Assert.Contains("tab_strip", HexDesigner.Palette);
        Assert.Contains("table", HexDesigner.Palette);
        Assert.Contains("tree_view", HexDesigner.Palette);
        Assert.Contains("symbol", HexDesigner.Palette);
        Assert.True(HexDesigner.Palette.Length >= 33);
    }
}
