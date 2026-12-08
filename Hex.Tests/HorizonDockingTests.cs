using System.Numerics;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Dawn;

using Horizon.Engine;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class HorizonDockingTests : IDisposable
{
    public HorizonDockingTests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    private static UISkin CreateTestSkin()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        return new UISkin(font);
    }

    private static HorizonViewportView CreateViewport(
        HorizonSessionHost host,
        string? dockLayoutPath = null,
        bool loadSaved = true,
        IDawnExternalDockHost? externalDockHost = null) =>
        new(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { },
            showGizmosDefault: false,
            dockLayoutPath: dockLayoutPath,
            loadSavedDockLayout: loadSaved,
            externalDockHost: externalDockHost);

    private static Button FindToolbarToggleButton(HorizonViewportView viewport, string icon)
    {
        UIComponent toolbar = viewport.Children[0];
        return Assert.Single(toolbar.Children.OfType<Button>(), button => button.Icon == icon);
    }

    private static DockTabGroupNode? FindGroupForPane(DockLayoutNode? node, string paneId)
    {
        if (node is DockTabGroupNode group)
            return group.PaneIds.Contains(paneId, StringComparer.Ordinal) ? group : null;
        if (node is DockSplitNode split)
            return FindGroupForPane(split.First, paneId) ?? FindGroupForPane(split.Second, paneId);
        return null;
    }

    [Fact]
    public void HorizonViewportView_hosts_dock_workspace_with_center_and_three_panes()
    {
        using var host = new HorizonSessionHost();
        using var viewport = CreateViewport(host);

        DockWorkspace dock = viewport.DockWorkspace;
        Assert.Same(viewport.Surface, dock.CenterContent);
        Assert.True(viewport.Surface.MinSize.X >= 240.0f && viewport.Surface.MinSize.Y >= 140.0f);

        DockPane hierarchy = Assert.Single(dock.Panes, p => p.Id == HorizonViewportView.PANE_HIERARCHY);
        Assert.Equal("Hierarchy", hierarchy.Title);
        Assert.Equal("list-tree", hierarchy.Icon);
        Assert.Equal(DockSide.Left, hierarchy.DefaultSide);
        Assert.Equal(0.21f, hierarchy.DefaultRatio, 3);
        Assert.Equal(new Vector2(170.0f, 110.0f), hierarchy.MinSize);

        DockPane inspector = Assert.Single(dock.Panes, p => p.Id == HorizonViewportView.PANE_INSPECTOR);
        Assert.Equal("Inspector", inspector.Title);
        Assert.Equal("settings", inspector.Icon);
        Assert.Equal(DockSide.Right, inspector.DefaultSide);
        Assert.Equal(0.24f, inspector.DefaultRatio, 3);
        Assert.Equal(new Vector2(190.0f, 110.0f), inspector.MinSize);

        DockPane tools = Assert.Single(dock.Panes, p => p.Id == HorizonViewportView.PANE_TOOLS);
        Assert.Equal("Tools", tools.Title);
        Assert.Equal("debug-console", tools.Icon);
        Assert.Equal(DockSide.Bottom, tools.DefaultSide);
        Assert.Equal(0.26f, tools.DefaultRatio, 3);
        Assert.Equal(new Vector2(220.0f, 110.0f), tools.MinSize);
    }

    [Fact]
    public void HorizonViewportView_dock_tab_float_visibility_and_reset_round_trip()
    {
        UISkin skin = CreateTestSkin();
        string tempDir = Path.Combine(Path.GetTempPath(), $"hex-dock-test-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        string dockFile = Path.Combine(tempDir, "horizon_preview_dock.json");

        try
        {
            using (var host1 = new HorizonSessionHost())
            using (var vp1 = CreateViewport(host1, dockFile, loadSaved: true))
            {
                vp1.Visible = true;
                vp1.MeasureTree(skin);
                vp1.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(1280.0f, 760.0f)));

                vp1.ToggleHierarchy();
                vp1.ToggleInspector();
                vp1.ToggleTools();

                Button hierarchyBtn = FindToolbarToggleButton(vp1, "list-tree");
                Button inspectorBtn = FindToolbarToggleButton(vp1, "settings");
                Button toolsBtn = FindToolbarToggleButton(vp1, "debug-console");
                Assert.True(hierarchyBtn.Selected);
                Assert.True(inspectorBtn.Selected);
                Assert.True(toolsBtn.Selected);

                // Drag/dock hierarchy to Right, tab inspector onto hierarchy, and float tools.
                vp1.DockWorkspace.DockPaneTo(HorizonViewportView.PANE_HIERARCHY, DockSide.Right, ratio: 0.28f);
                vp1.DockWorkspace.DockPaneTo(HorizonViewportView.PANE_INSPECTOR, DockSide.Center, targetPaneId: HorizonViewportView.PANE_HIERARCHY);
                var floatRect = new UIRect(new Vector2(120.0f, 90.0f), new Vector2(520.0f, 350.0f));
                vp1.DockWorkspace.FloatPane(HorizonViewportView.PANE_TOOLS, floatRect);

                vp1.MeasureTree(skin);
                vp1.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(1280.0f, 760.0f)));

                // Verify hierarchy sits on the right half and inspector shares the exact same tab body.
                Assert.True(vp1.HierarchyPanel.Bounds.Min.X > vp1.Surface.Bounds.Max.X - 1.0f);

                // Closing inspector via pane close updates toolbar toggle button immediately, and reopening restores tab group!
                vp1.DockWorkspace.SetPaneVisible(HorizonViewportView.PANE_INSPECTOR, false);
                Assert.False(vp1.InspectorVisible);
                Assert.False(inspectorBtn.Selected);

                vp1.ToggleInspector();
                Assert.True(vp1.InspectorVisible);
                Assert.True(inspectorBtn.Selected);

                DockTabGroupNode? group = FindGroupForPane(vp1.DockWorkspace.CaptureLayout().Root, HorizonViewportView.PANE_INSPECTOR);
                Assert.NotNull(group);
                Assert.Contains(HorizonViewportView.PANE_HIERARCHY, group!.PaneIds);
                Assert.Contains(HorizonViewportView.PANE_INSPECTOR, group.PaneIds);

                Assert.True(File.Exists(dockFile));
            }

            // Recreate fresh viewport from saved JSON file and verify exact placements, tab group, floating coords, and visibility.
            using (var host2 = new HorizonSessionHost())
            using (var vp2 = CreateViewport(host2, dockFile, loadSaved: true))
            {
                vp2.Visible = true;
                vp2.MeasureTree(skin);
                vp2.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(1280.0f, 760.0f)));

                Assert.True(vp2.HierarchyVisible);
                Assert.True(vp2.InspectorVisible);
                Assert.True(vp2.ToolsVisible);
                Assert.True(FindToolbarToggleButton(vp2, "list-tree").Selected);
                Assert.True(FindToolbarToggleButton(vp2, "settings").Selected);
                Assert.True(FindToolbarToggleButton(vp2, "debug-console").Selected);

                DockLayoutState restored = vp2.DockWorkspace.CaptureLayout();
                DockTabGroupNode? tabGroup = FindGroupForPane(restored.Root, HorizonViewportView.PANE_HIERARCHY);
                Assert.NotNull(tabGroup);
                Assert.Contains(HorizonViewportView.PANE_INSPECTOR, tabGroup!.PaneIds);

                DockFloatingState restoredFloat = Assert.Single(restored.Floating, f => f.PaneId == HorizonViewportView.PANE_TOOLS);
                Assert.Equal(120.0f, restoredFloat.X, 1);
                Assert.Equal(90.0f, restoredFloat.Y, 1);
                Assert.Equal(400.0f, restoredFloat.Width, 1);
                Assert.Equal(260.0f, restoredFloat.Height, 1);

                // Reset Game Preview Layout restores defaults cleanly and persists the reset.
                vp2.ResetDockLayout();
                Assert.False(vp2.HierarchyVisible);
                Assert.False(vp2.InspectorVisible);
                Assert.False(vp2.ToolsVisible);

                DockLayoutState afterReset = vp2.DockWorkspace.CaptureLayout();
                Assert.Empty(afterReset.Floating);
                Assert.Equal(DockSide.Left, afterReset.RememberedPlacements[HorizonViewportView.PANE_HIERARCHY].Side);
                Assert.Equal(DockSide.Right, afterReset.RememberedPlacements[HorizonViewportView.PANE_INSPECTOR].Side);
                Assert.Equal(DockSide.Bottom, afterReset.RememberedPlacements[HorizonViewportView.PANE_TOOLS].Side);

                vp2.ToggleHierarchy();
                vp2.ToggleInspector();
                vp2.ToggleTools();
                vp2.MeasureTree(skin);
                vp2.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(1280.0f, 760.0f)));

                Assert.True(vp2.HierarchyPanel.Bounds.Max.X <= vp2.Surface.Bounds.Min.X + 6.0f);
                Assert.True(vp2.InspectorPanel.Bounds.Min.X >= vp2.Surface.Bounds.Max.X - 6.0f);
                Assert.True(vp2.ToolsPanel.Bounds.Max.Y <= vp2.Surface.Bounds.Min.Y + 6.0f);
            }
        }
        finally
        {
            if (Directory.Exists(tempDir))
                Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void HorizonViewportView_narrow_viewport_preserves_center_surface()
    {
        UISkin skin = CreateTestSkin();
        using var host = new HorizonSessionHost();
        using var viewport = CreateViewport(host);

        viewport.Visible = true;
        viewport.ToggleHierarchy();
        viewport.ToggleInspector();
        viewport.ToggleTools();

        viewport.MeasureTree(skin);
        viewport.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(560.0f, 600.0f)));
        Assert.True(viewport.Surface.Bounds.Width >= 200.0f, $"Narrow surface width at 560px was {viewport.Surface.Bounds.Width}");
        Assert.True(viewport.Surface.Bounds.Height >= 140.0f, $"Narrow surface height at 600px was {viewport.Surface.Bounds.Height}");
    }

    [Fact]
    public void Dawn_shell_dock_layout_round_trips_side_assignment_sizes_and_visibility()
    {
        Assert.EndsWith(Path.Combine("layouts", "dawn_panels.json"), DawnScene.DefaultDawnDockLayoutPath, StringComparison.OrdinalIgnoreCase);
        Assert.EndsWith(Path.Combine("layouts", "horizon_preview_dock.json"), HorizonViewportView.DefaultDockLayoutPath, StringComparison.OrdinalIgnoreCase);

        string tempDir = Path.Combine(Path.GetTempPath(), $"hex-dawn-dock-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        string dawnFile = Path.Combine(tempDir, "dawn_panels.json");

        try
        {
            var initial = new DawnDockSnapshot(
                SidebarOnRight: true,
                SidebarVisible: true,
                PropertiesVisible: false,
                BottomVisible: true,
                LeftWidth: 340.0f,
                RightWidth: 390.0f,
                BottomHeight: 240.0f,
                ActiveSide: HexSide.SourceControl);

            DockLayoutState state = DawnScene.BuildDawnDockLayoutState(in initial, refWidth: 1600.0f, refHeight: 900.0f);
            DockLayoutSerializer.SaveToFile(dawnFile, state);

            DockLayoutState? loaded = DockLayoutSerializer.LoadFromFile(dawnFile);
            Assert.NotNull(loaded);

            DawnDockSnapshot restored = DawnScene.ReadDawnDockLayoutState(loaded!, refWidth: 1600.0f, refHeight: 900.0f);
            Assert.True(restored.SidebarOnRight);
            Assert.True(restored.SidebarVisible);
            Assert.False(restored.PropertiesVisible);
            Assert.True(restored.BottomVisible);
            Assert.Equal(340.0f, restored.LeftWidth, 1);
            Assert.Equal(390.0f, restored.RightWidth, 1);
            Assert.Equal(240.0f, restored.BottomHeight, 1);
            Assert.Equal(HexSide.SourceControl, restored.ActiveSide);
        }
        finally
        {
            if (Directory.Exists(tempDir))
                Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void HorizonViewportView_external_docking_moves_panes_to_left_right_and_persists_reset()
    {
        UISkin skin = CreateTestSkin();
        string tempDir = Path.Combine(Path.GetTempPath(), $"hex-ext-dock-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        string layoutPath = Path.Combine(tempDir, "horizon_preview_dock.json");

        try
        {
            var compositor = new UICompositor(new Camera2D(new Vector2(1400.0f, 800.0f)));
            UIModule ui = compositor.CreateModule();
            ui.Skin = skin;
            var host1 = new FakeExternalDockHost(ui.Root);

            using var session1 = new HorizonSessionHost();
            using var vp1 = CreateViewport(session1, layoutPath, loadSaved: false, externalDockHost: host1);
            ui.AddComponent(vp1);
            vp1.Visible = true;
            vp1.ToggleHierarchy();
            vp1.ToggleInspector();
            vp1.MeasureTree(skin);
            vp1.ArrangeTree(new UIRect(new Vector2(280.0f, 40.0f), new Vector2(1120.0f, 760.0f)));

            Assert.Same(ui.Root, vp1.DockWorkspace.DragOverlayHost);

            // Drag Hierarchy into dawn.left external zone
            Assert.True(vp1.DockWorkspace.BeginExternalPaneDrag(HorizonViewportView.PANE_HIERARCHY, new Vector2(360.0f, 400.0f)));
            var leftPoint = new Vector2(120.0f, 360.0f);
            vp1.DockWorkspace.UpdateExternalPaneDrag(leftPoint);
            Assert.True(vp1.DockWorkspace.EndExternalPaneDrag(leftPoint));

            Assert.True(host1.HasDockedPanes(IDawnExternalDockHost.LEFT_ZONE_ID));
            Assert.True(vp1.HasExternalDockedPanes);
            Assert.Equal(IDawnExternalDockHost.LEFT_ZONE_ID, vp1.DockWorkspace.GetExternalZone(HorizonViewportView.PANE_HIERARCHY));

            // Drag Inspector into dawn.left alongside Hierarchy, then drag it out across into dawn.right
            Assert.True(vp1.DockWorkspace.BeginExternalPaneDrag(HorizonViewportView.PANE_INSPECTOR, new Vector2(1020.0f, 400.0f)));
            vp1.DockWorkspace.UpdateExternalPaneDrag(leftPoint);
            Assert.True(vp1.DockWorkspace.EndExternalPaneDrag(leftPoint));
            Assert.Equal(2, host1.HostedIds(IDawnExternalDockHost.LEFT_ZONE_ID).Count);

            var rightPoint = new Vector2(1260.0f, 360.0f);
            Assert.True(vp1.DockWorkspace.BeginExternalPaneDrag(HorizonViewportView.PANE_INSPECTOR, leftPoint));
            vp1.DockWorkspace.UpdateExternalPaneDrag(rightPoint);
            Assert.True(vp1.DockWorkspace.EndExternalPaneDrag(rightPoint));

            Assert.Single(host1.HostedIds(IDawnExternalDockHost.LEFT_ZONE_ID));
            Assert.Equal(HorizonViewportView.PANE_HIERARCHY, host1.HostedIds(IDawnExternalDockHost.LEFT_ZONE_ID)[0]);
            Assert.Single(host1.HostedIds(IDawnExternalDockHost.RIGHT_ZONE_ID));
            Assert.Equal(HorizonViewportView.PANE_INSPECTOR, host1.HostedIds(IDawnExternalDockHost.RIGHT_ZONE_ID)[0]);
            Assert.True(File.Exists(layoutPath));

            // Dispose vp1 cleanly undocks host1 panes
            vp1.Dispose();
            Assert.False(host1.HasDockedPanes(IDawnExternalDockHost.LEFT_ZONE_ID));
            Assert.False(host1.HasDockedPanes(IDawnExternalDockHost.RIGHT_ZONE_ID));

            // Restore into a second viewport: ExternalZones reload straight into left & right external dock zones
            var host2 = new FakeExternalDockHost(ui.Root);
            using var session2 = new HorizonSessionHost();
            using var vp2 = CreateViewport(session2, layoutPath, loadSaved: true, externalDockHost: host2);
            ui.AddComponent(vp2);
            vp2.Visible = true;
            vp2.MeasureTree(skin);
            vp2.ArrangeTree(new UIRect(new Vector2(280.0f, 40.0f), new Vector2(1120.0f, 760.0f)));

            Assert.Equal([HorizonViewportView.PANE_HIERARCHY], host2.HostedIds(IDawnExternalDockHost.LEFT_ZONE_ID));
            Assert.Equal([HorizonViewportView.PANE_INSPECTOR], host2.HostedIds(IDawnExternalDockHost.RIGHT_ZONE_ID));

            // ResetDockLayout returns externally docked panes cleanly
            vp2.ResetDockLayout();
            Assert.False(host2.HasDockedPanes(IDawnExternalDockHost.LEFT_ZONE_ID));
            Assert.False(host2.HasDockedPanes(IDawnExternalDockHost.RIGHT_ZONE_ID));
            Assert.False(vp2.HasExternalDockedPanes);

            compositor.RemoveModule(ui);
        }
        finally
        {
            if (Directory.Exists(tempDir))
                Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void DawnScene_MeasureTreeTitleRoom_ignores_SidebarDragHandle_and_preserves_heading_space()
    {
        UISkin skin = CreateTestSkin();
        var head = new Panel
        {
            Size = new Vector2(280.0f, 24.0f),
            Anchor = Origin.TopLeft,
            Pivot = Origin.TopLeft
        };
        var dragHandle = new DawnScene.SidebarDragHandle(
            () => new UIRect(Vector2.Zero, new Vector2(1400.0f, 800.0f)),
            () => false,
            _ => { },
            _ => { });
        var title = new Label("Explorer")
        {
            Anchor = Origin.Left,
            Pivot = Origin.Left
        };
        var leftMostBtn = new Button
        {
            Anchor = Origin.Right,
            Pivot = Origin.Right,
            Position = new Vector2(-100.0f, 0.0f),
            Size = new Vector2(24.0f, 24.0f)
        };
        var rightMostBtn = new Button
        {
            Anchor = Origin.Right,
            Pivot = Origin.Right,
            Size = new Vector2(24.0f, 24.0f)
        };

        head.Add(title);
        head.Add(leftMostBtn);
        head.Add(rightMostBtn);
        head.Insert(0, dragHandle);

        head.MeasureTree(skin);
        head.ArrangeTree(new UIRect(new Vector2(56.0f, 50.0f), new Vector2(336.0f, 74.0f)));

        Assert.False(DawnScene.IsTreeTitleSibling(dragHandle, title));
        Assert.True(DawnScene.IsTreeTitleSibling(leftMostBtn, title));
        Assert.True(DawnScene.IsTreeTitleSibling(rightMostBtn, title));

        float roomWithButtons = DawnScene.MeasureTreeTitleRoom(title, head);
        Assert.InRange(roomWithButtons, 140.0f, 160.0f);

        leftMostBtn.Visible = false;
        rightMostBtn.Visible = false;
        float roomWithoutButtons = DawnScene.MeasureTreeTitleRoom(title, head);
        Assert.InRange(roomWithoutButtons, 268.0f, 280.0f);
    }

    private sealed class FakeExternalDockHost : IDawnExternalDockHost
    {
        private readonly DockZoneHost leftZone;
        private readonly DockZoneHost rightZone;
        private readonly DockZoneHost bottomZone;
        private readonly DockZoneHost[] zones;

        public FakeExternalDockHost(UIComponent overlayRoot)
        {
            OverlayRoot = overlayRoot;
            leftZone = new DockZoneHost(IDawnExternalDockHost.LEFT_ZONE_ID, "Left Sidebar", DockSide.Left)
            {
                DropBoundsProvider = () => new UIRect(new Vector2(40.0f, 40.0f), new Vector2(260.0f, 760.0f))
            };
            rightZone = new DockZoneHost(IDawnExternalDockHost.RIGHT_ZONE_ID, "Right Sidebar", DockSide.Right)
            {
                DropBoundsProvider = () => new UIRect(new Vector2(1140.0f, 40.0f), new Vector2(1380.0f, 760.0f))
            };
            bottomZone = new DockZoneHost(IDawnExternalDockHost.BOTTOM_ZONE_ID, "Bottom Drawer", DockSide.Bottom)
            {
                DropBoundsProvider = () => new UIRect(new Vector2(280.0f, 0.0f), new Vector2(1120.0f, 120.0f))
            };
            zones = [leftZone, rightZone, bottomZone];
        }

        public UIComponent OverlayRoot { get; }

        public IReadOnlyList<DockZoneHost> Zones => zones;

        public bool HasDockedPanes(string zoneId) => ResolveZone(zoneId)?.HasPanes == true;

        public List<string> HostedIds(string zoneId) =>
            ResolveZone(zoneId) is { } z ? [.. z.PaneIds] : [];

        private DockZoneHost? ResolveZone(string zoneId) => zoneId switch
        {
            IDawnExternalDockHost.LEFT_ZONE_ID => leftZone,
            IDawnExternalDockHost.RIGHT_ZONE_ID => rightZone,
            IDawnExternalDockHost.BOTTOM_ZONE_ID => bottomZone,
            _ => null
        };
    }
}
