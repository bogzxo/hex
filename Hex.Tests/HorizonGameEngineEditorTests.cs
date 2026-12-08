// The engine's debugger (Horizon.Engine.Debugging) is only in a Debug build of it, and so is every test here that stands on it
#if DEBUG
using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Dawn;

using Horizon.Core;
using Horizon.Core.Components;
using Horizon.Engine;
using Horizon.Engine.Debugging;
using Horizon.Rendering.Spriting.Components;
using Horizon.UI;
using Horizon.UI.Drawing;

using Xunit;

namespace Hex.Tests;

public sealed class HorizonGameEngineEditorTests
{
    [Fact]
    public async Task HorizonUndoStack_executes_undo_redo_and_coalesces_same_key()
    {
        var stack = new HorizonUndoStack();
        int value = 10;

        // Three rapid scrubbed edits with same coalesceKey collapse into one undo step (10 -> 40)
        stack.Push("Move X", () => { value = 10; return Task.CompletedTask; }, () => { value = 20; return Task.CompletedTask; }, "move:1:x");
        value = 20;
        stack.Push("Move X", () => { value = 20; return Task.CompletedTask; }, () => { value = 30; return Task.CompletedTask; }, "move:1:x");
        value = 30;
        stack.Push("Move X", () => { value = 30; return Task.CompletedTask; }, () => { value = 40; return Task.CompletedTask; }, "move:1:x");
        value = 40;

        Assert.Equal(1, stack.UndoCount);
        Assert.True(await stack.UndoAsync());
        Assert.Equal(10, value);
        Assert.True(stack.CanRedo);

        Assert.True(await stack.RedoAsync());
        Assert.Equal(40, value);
        Assert.False(stack.CanRedo);
    }

    [Fact]
    public void Scale_mode_center_handle_is_ScaleUniform_and_scales_both_axes_plus_grid_angle_snap()
    {
        var center = new Vector2(200.0f, 200.0f);
        Assert.Equal(HorizonGizmoHandle.Center, HorizonViewportView.HitTestGizmoHandle(center, center, HorizonGizmoMode.Move));
        Assert.Equal(HorizonGizmoHandle.ScaleUniform, HorizonViewportView.HitTestGizmoHandle(center, center, HorizonGizmoMode.Scale));

        var start = new HorizonGizmoStateResult(
            Found: true, Id: 42, Is3D: false,
            ScreenX: 200, ScreenY: 200,
            WorldX: 10.0, WorldY: 20.0, WorldZ: 0.0,
            Rotation: 0.0, ScaleX: 2.0, ScaleY: 4.0, ScaleZ: 1.0,
            UnitsPerPixelX: 1.0, UnitsPerPixelY: 1.0);
        var drawRect = new UIRect(Vector2.Zero, new Vector2(400.0f, 400.0f));

        // Uniform scale scales both X and Y proportionally (not WorldX/WorldY)
        var (wx, wy, rot, sx, sy) = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleUniform, start, center, center + new Vector2(25.0f, 25.0f), center, drawRect, 400, 400);
        Assert.Null(wx);
        Assert.Null(wy);
        Assert.NotNull(sx);
        Assert.NotNull(sy);
        Assert.Equal(2.0f, sy!.Value / sx!.Value, 2);
        Assert.True(sx.Value > 2.0f);

        // Move with 16u grid snap snaps cleanly to nearest multiple of 16
        var (snappedX, snappedY, _, _, _) = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.Center, start, center, center + new Vector2(13.0f, 11.0f), center, drawRect, 400, 400, gridSnap: 16.0f);
        Assert.Equal(16.0f, snappedX!.Value, 2);
        Assert.Equal(32.0f, snappedY!.Value, 2);

        // Rotate with 15-degree snap snaps cleanly
        var (_, _, snappedRot, _, _) = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.RotateRing, start, center + new Vector2(44.0f, 0.0f), center + new Vector2(40.0f, 18.0f), center, drawRect, 400, 400, angleSnap: 15.0f);
        Assert.NotNull(snappedRot);
        Assert.Equal(0.0f, MathF.Abs(snappedRot!.Value % 15.0f), 2);
    }

    [Fact]
    public void SkylineBridgeService_supports_presets_rename_duplicate_reparent_components_and_prefabs()
    {
        var root = new SceneNode2D("RootScene");
        var svc = new SkylineBridgeService(root);
        long rootId = svc.GetOrAssignId(root);

        JsonObject created = svc.CreateEntityPreset(rootId, "Sprite2D", "HeroSprite");
        Assert.True(created["ok"]!.GetValue<bool>());
        long heroId = created["id"]!.GetValue<long>();

        JsonObject renamed = svc.RenameEntity(heroId, "PlayerHero");
        Assert.True(renamed["ok"]!.GetValue<bool>());
        Assert.Equal("PlayerHero", root.FindEntityByName("PlayerHero")?.Name);

        JsonObject addedComp = svc.AddComponent(heroId, nameof(SpriteAnimatorComponent));
        Assert.True(addedComp["ok"]!.GetValue<bool>());
        long animCompId = addedComp["id"]!.GetValue<long>();
        Assert.NotNull(root.FindEntityByName("PlayerHero")!.GetComponent<SpriteAnimatorComponent>());

        JsonObject types = svc.ListComponentTypes();
        Assert.True((types["components"] as JsonArray)!.Count >= 5);

        JsonObject dup = svc.DuplicateEntity(heroId);
        Assert.True(dup["ok"]!.GetValue<bool>());
        long cloneId = dup["id"]!.GetValue<long>();
        Assert.NotEqual(heroId, cloneId);

        JsonObject reparent = svc.ReparentEntity(cloneId, heroId);
        Assert.True(reparent["ok"]!.GetValue<bool>());
        Assert.Single(root.FindEntityByName("PlayerHero")!.Children);

        string tempPrefab = Path.Combine(Path.GetTempPath(), $"hex-prefab-{Guid.NewGuid():N}.prefab.hor");
        try
        {
            JsonObject saved = svc.SavePrefabHor(heroId, tempPrefab);
            Assert.True(saved["ok"]!.GetValue<bool>());
            Assert.True(File.Exists(tempPrefab));

            JsonObject spawned = svc.InstantiatePrefabHor(rootId, tempPrefab, 128.0, 64.0);
            Assert.True(spawned["ok"]!.GetValue<bool>());
        }
        finally
        {
            if (File.Exists(tempPrefab)) File.Delete(tempPrefab);
        }

        JsonObject removed = svc.RemoveComponent(animCompId);
        Assert.True(removed["ok"]!.GetValue<bool>());
        Assert.Null(root.FindEntityByName("PlayerHero")!.GetComponent<SpriteAnimatorComponent>());
    }

    [Fact]
    public void Rect_gizmo_resizes_edges_with_opposite_edge_pinned_and_hits_8_handles()
    {
        var center = new Vector2(200.0f, 200.0f);
        var start = new HorizonGizmoStateResult(
            Found: true, Id: 42, Is3D: false,
            ScreenX: 200.0, ScreenY: 200.0,
            WorldX: 100.0, WorldY: 50.0, WorldZ: 0.0,
            Rotation: 0.0, ScaleX: 80.0, ScaleY: 40.0, ScaleZ: 1.0,
            UnitsPerPixelX: 1.0, UnitsPerPixelY: 1.0);
        var drawRect = new UIRect(Vector2.Zero, new Vector2(400.0f, 400.0f));

        UIRect rectUi = HorizonViewportView.ComputeEntityRectUi(start, center, drawRect, 400, 400);
        Assert.Equal(80.0f, rectUi.Width, 1);
        Assert.Equal(40.0f, rectUi.Height, 1);

        Assert.Equal(HorizonGizmoHandle.RectE, HorizonViewportView.HitTestGizmoHandle(new Vector2(rectUi.Max.X, rectUi.Center.Y), center, HorizonGizmoMode.Rect, rectUi: rectUi));
        Assert.Equal(HorizonGizmoHandle.RectNW, HorizonViewportView.HitTestGizmoHandle(new Vector2(rectUi.Min.X, rectUi.Max.Y), center, HorizonGizmoMode.Rect, rectUi: rectUi));
        Assert.Equal(HorizonGizmoHandle.Center, HorizonViewportView.HitTestGizmoHandle(center, center, HorizonGizmoMode.Rect, rectUi: rectUi));

        // Dragging East handle +20u increases width 80 -> 100 and shifts center +10u so West edge stays at 60
        var (wx, wy, _, sx, sy) = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.RectE, start, new Vector2(rectUi.Max.X, rectUi.Center.Y),
            new Vector2(rectUi.Max.X + 20.0f, rectUi.Center.Y), center, drawRect, 400, 400);
        Assert.Equal(100.0f, sx!.Value, 2);
        Assert.Equal(110.0f, wx!.Value, 2);
        Assert.Null(wy);
        Assert.Null(sy);
    }

    [Fact]
    public void EditorCamera_protocol_roundtrips_cleanly()
    {
        JsonObject req = Horizon.Engine.Bridge.HorizonBridgeProtocol.CreateSetEditorCamera(
            enabled: true, x: 120.5, y: -40.0, zoom: 0.5, deltaX: 10.0, deltaY: -5.0, frameEntityId: 77, reset: false, requestId: 9);
        Assert.Equal("set_editor_camera", req["type"]!.GetValue<string>());
        Assert.True(req["enabled"]!.GetValue<bool>());
        Assert.Equal(120.5, req["x"]!.GetValue<double>(), 3);
        Assert.Equal(77L, req["frameEntityId"]!.GetValue<long>());
        Assert.Equal(9L, req["requestId"]!.GetValue<long>());

        JsonObject reply = Horizon.Engine.Bridge.HorizonBridgeProtocol.CreateEditorCameraResult(true, true, 120.5, -40.0, 0.5, requestId: 9);
        Assert.Equal("editor_camera", reply["type"]!.GetValue<string>());
        Assert.True(reply["ok"]!.GetValue<bool>());
        Assert.Equal(0.5, reply["zoom"]!.GetValue<double>(), 3);
    }
}
#endif
