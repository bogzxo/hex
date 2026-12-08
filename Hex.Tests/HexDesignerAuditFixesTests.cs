using System.Numerics;

using Hex.Core;
using Hex.Dawn;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Tests;

public sealed class HexDesignerAuditFixesTests
{
    [Fact]
    public void Palette_uses_window_component_name_and_all_palette_kinds_resolve()
    {
        Assert.DoesNotContain("window_panel", HexDesigner.Palette);
        Assert.Contains("window", HexDesigner.Palette);

        (string Key, string[] Kinds) containers = Assert.Single(HexDesigner.PaletteGroups, g => g.Key == "designer_selection.add_containers");
        Assert.DoesNotContain("window_panel", containers.Kinds);
        Assert.Contains("window", containers.Kinds);

        UIComponent? createdWindow = UIModule.CreateDetached("window");
        Assert.IsType<WindowPanel>(createdWindow);

        Assert.False(string.IsNullOrWhiteSpace(HidlComponents.Describe("window")));
        Assert.NotEqual("symbol-misc", HidlComponents.KindIcon("window"));

        foreach (string kind in HexDesigner.Palette)
            Assert.Contains(kind, UIModule.Kinds);
    }

    [Fact]
    public void Include_validation_rejects_empty_missing_and_self_paths_and_accepts_valid_relative_paths()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), "hex-include-test-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(tempDir);
        try
        {
            string mainLayout = Path.Combine(tempDir, "main.hor");
            string subDir = Path.Combine(tempDir, "parts");
            Directory.CreateDirectory(subDir);
            string subLayout = Path.Combine(subDir, "header.hor");
            File.WriteAllText(mainLayout, "#define layout\n");
            File.WriteAllText(subLayout, "#define layout\nlet title = compositor.label({ text: \"Hi\" });\n");

            Assert.False(HexDesigner.CanUseIncludeFile(mainLayout, "", out _, out string emptyProblem));
            Assert.NotEmpty(emptyProblem);

            Assert.False(HexDesigner.CanUseIncludeFile(mainLayout, "   ", out _, out _));
            Assert.False(HexDesigner.CanUseIncludeFile(mainLayout, "parts/missing.hor", out _, out _));
            Assert.False(HexDesigner.CanUseIncludeFile(mainLayout, mainLayout, out _, out string selfProblem));
            Assert.Contains("itself", selfProblem);

            Assert.True(HexDesigner.CanUseIncludeFile(mainLayout, subLayout, out string relFromFull, out string okProblem));
            Assert.Equal(string.Empty, okProblem);
            Assert.Equal("parts/header.hor", relFromFull);

            Assert.True(HexDesigner.CanUseIncludeFile(mainLayout, "parts/header.hor", out string relFromRelative, out _));
            Assert.Equal("parts/header.hor", relFromRelative);
        }
        finally
        {
            Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void Palette_hit_test_clips_to_visible_scroll_viewport()
    {
        var viewport = new UIRect(new Vector2(10.0f, 100.0f), new Vector2(210.0f, 300.0f));
        var scrolledOffTop = new UIRect(new Vector2(12.0f, 305.0f), new Vector2(108.0f, 335.0f));
        var scrolledOffBottom = new UIRect(new Vector2(12.0f, 60.0f), new Vector2(108.0f, 92.0f));
        var visibleButton = new UIRect(new Vector2(12.0f, 150.0f), new Vector2(108.0f, 180.0f));

        Assert.False(HexDesigner.HitTestPaletteButton(viewport, scrolledOffTop, new Vector2(50.0f, 320.0f), viewportVisible: true, buttonVisible: true));
        Assert.False(HexDesigner.HitTestPaletteButton(viewport, scrolledOffBottom, new Vector2(50.0f, 75.0f), viewportVisible: true, buttonVisible: true));
        Assert.False(HexDesigner.HitTestPaletteButton(viewport, visibleButton, new Vector2(50.0f, 165.0f), viewportVisible: false, buttonVisible: true));
        Assert.False(HexDesigner.HitTestPaletteButton(viewport, visibleButton, new Vector2(50.0f, 165.0f), viewportVisible: true, buttonVisible: false));
        Assert.True(HexDesigner.HitTestPaletteButton(viewport, visibleButton, new Vector2(50.0f, 165.0f), viewportVisible: true, buttonVisible: true));
    }

    [Fact]
    public void Smart_guide_drag_snaps_without_drift_and_combines_cleanly_with_grid_snap()
    {
        var guides = new List<HexDesigner.SmartGuideLine>();
        var parentBounds = new UIRect(new Vector2(-400.0f, -300.0f), new Vector2(400.0f, 300.0f));
        var siblingBounds = new UIRect[] { new(new Vector2(100.0f, 20.0f), new Vector2(200.0f, 80.0f)) };
        var startBounds = new UIRect(new Vector2(0.0f, 0.0f), new Vector2(50.0f, 40.0f));

        // Moving +98 in X brings max.X to 148, within tolerance 3 of sibling min.X (100)? No, min.X=98 -> snaps +2 to X=100.
        HexDesigner.DragMoveResult snapped = HexDesigner.ComputeDragMove(
            startBounds,
            new Vector2(98.0f, 10.0f),
            parentBounds,
            siblingBounds,
            gridSnap: 0.0f,
            smartGuides: true,
            tolerance: 3.0f,
            shiftAxisLock: false,
            guides);

        Assert.True(snapped.SnappedX);
        Assert.Equal(100.0f, snapped.AppliedDelta.X, 2);
        Assert.Equal(100.0f, snapped.ProjectedBounds.Min.X, 2);
        Assert.Equal(10.0f, snapped.AppliedDelta.Y, 2);

        // Moving past the guide tolerance releases cleanly back to raw unsnapped pointer delta (no permanent cursor drift).
        HexDesigner.DragMoveResult released = HexDesigner.ComputeDragMove(
            startBounds,
            new Vector2(106.0f, 10.0f),
            parentBounds,
            siblingBounds,
            gridSnap: 0.0f,
            smartGuides: true,
            tolerance: 3.0f,
            shiftAxisLock: false,
            guides);

        Assert.False(released.SnappedX);
        Assert.Equal(106.0f, released.AppliedDelta.X, 2);

        // With 8px grid snap enabled, X still snaps to sibling edge (100) within tolerance while Y (far from sibling Y=20) snaps to 8px grid (16).
        HexDesigner.DragMoveResult withGrid = HexDesigner.ComputeDragMove(
            startBounds,
            new Vector2(98.5f, 15.0f),
            parentBounds,
            siblingBounds,
            gridSnap: 8.0f,
            smartGuides: true,
            tolerance: 3.0f,
            shiftAxisLock: false,
            guides);

        Assert.True(withGrid.SnappedX);
        Assert.False(withGrid.SnappedY);
        Assert.Equal(100.0f, withGrid.AppliedDelta.X, 2);
        Assert.Equal(8.0f, withGrid.AppliedDelta.Y, 2);
    }

    [Fact]
    public void Resize_projection_and_smart_guide_snap_only_snap_active_edges()
    {
        var guides = new List<HexDesigner.SmartGuideLine>();
        var parentBounds = new UIRect(new Vector2(-400.0f, -300.0f), new Vector2(400.0f, 300.0f));
        var siblingBounds = new UIRect[] { new(new Vector2(150.0f, 20.0f), new Vector2(220.0f, 80.0f)) };
        var startBounds = new UIRect(new Vector2(0.0f, 0.0f), new Vector2(80.0f, 40.0f));

        // Resizing Right edge to width 148 projects Max.X = 148 (within 3 of sibling Min.X = 150)
        UIRect projected = HexDesigner.ProjectResizedBounds(startBounds, new Vector2(148.0f, 40.0f), UIResize.Right, fromCenter: false);
        Assert.Equal(0.0f, projected.Min.X, 2);
        Assert.Equal(148.0f, projected.Max.X, 2);

        Vector2 guideSnap = HexDesigner.ComputeSmartGuideSnap(
            projected,
            parentBounds,
            siblingBounds,
            tolerance: 3.0f,
            guides,
            UIResize.Right,
            out bool snapX,
            out bool snapY);

        Assert.True(snapX);
        Assert.False(snapY);
        Assert.Equal(2.0f, guideSnap.X, 2);

        Vector2 adjusted = HexDesigner.ComputeSnappedResizePoint(
            new Vector2(148.0f, 20.0f),
            new Vector2(80.0f, 20.0f),
            startBounds.Size,
            UIResize.Right,
            guideSnap,
            snapX,
            snapY,
            gridSnap: 0.0f,
            fromCenter: false);

        Assert.Equal(150.0f, adjusted.X, 2);
        Assert.Equal(20.0f, adjusted.Y, 2);
    }

    [Fact]
    public void Inspector_classifies_outline_and_fill_color_as_color_properties()
    {
        Assert.True(HexDesigner.IsColorProperty("color"));
        Assert.True(HexDesigner.IsColorProperty("tint"));
        Assert.True(HexDesigner.IsColorProperty("outline"));
        Assert.True(HexDesigner.IsColorProperty("fill_color"));
        Assert.True(HexDesigner.IsColorProperty("title_color"));
        Assert.True(HexDesigner.IsColorProperty("track_color"));
        Assert.False(HexDesigner.IsColorProperty("padding"));
        Assert.False(HexDesigner.IsColorProperty("margin"));
    }

    [Fact]
    public void LayoutEdits_ignores_define_inside_line_and_block_comments()
    {
        string text = """
            // Note: #define layout in line comment
            /* Block comment with
            #define layout
            inside it */
            #define layout

            let panel = compositor.panel({ size: vec(100, 100) });
            """.ReplaceLineEndings("\n") + "\n";

        int index = HexLayoutEdits.FindDefineDirective(text);
        Assert.True(index >= 0);
        Assert.StartsWith("#define layout", text[index..]);

        var before = new HexLayoutShape(
            [new HexLayoutPart("panel", "panel", [new("size", "vec(100, 100)")], "")],
            null,
            null);
        var after = before with { Design = "compositor.design({ size: vec(1600, 900), fit: \"contain\" });" };

        string? edited = HexLayoutEdits.Rewrite(text, before, after, [], null, out string why);
        Assert.NotNull(edited);
        Assert.Equal(string.Empty, why);
        Assert.Contains("#define layout\n\ncompositor.design({ size: vec(1600, 900), fit: \"contain\" });\n\nlet panel", edited);
        Assert.Contains("/* Block comment with\n#define layout\ninside it */", edited);
    }

    [Fact]
    public void Hud_zoom_percent_and_split_canvas_area_account_for_scale_and_split_width()
    {
        Assert.Equal(100.0f, HexDesigner.HudZoomPercent(1.0f, 1.0f), 2);
        Assert.Equal(100.0f, HexDesigner.HudZoomPercent(2.0f, 2.0f), 2);
        Assert.Equal(50.0f, HexDesigner.HudZoomPercent(0.75f, 1.5f), 2);

        var fullCanvas = new UIRect(new Vector2(100.0f, 50.0f), new Vector2(1100.0f, 650.0f));
        Assert.Equal(fullCanvas, HexDesigner.EffectiveCanvasArea(fullCanvas, 0.0f));

        UIRect splitArea = HexDesigner.EffectiveCanvasArea(fullCanvas, 400.0f);
        Assert.Equal(100.0f, splitArea.Min.X, 2);
        Assert.Equal(700.0f, splitArea.Max.X, 2);
        Assert.Equal(600.0f, splitArea.Width, 2);
        Assert.Equal(400.0f, splitArea.Center.X, 2);
    }
}
