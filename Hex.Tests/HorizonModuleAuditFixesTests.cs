// The engine's debugger (Horizon.Engine.Debugging) is only in a Debug build of it, and so is every test here that stands on it
#if DEBUG
using System.Diagnostics;
using System.IO.Pipes;
using System.Net.Sockets;
using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Dawn;

using Horizon.Core;
using Horizon.Core.Components;
using Horizon.Engine;
using Horizon.Engine.Bridge;
using Horizon.Engine.Debugging;
using Horizon.Input;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Tests;

[Collection("HexModules")]
[Trait("Category", "Integration")]
public sealed class HorizonModuleAuditFixesTests : IDisposable
{
    public HorizonModuleAuditFixesTests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    // =========================================================================
    // Fix 1: Input-focus guard prevents raw-key / shortcut hijacking
    // =========================================================================

    [Fact]
    public void Editor_shortcut_guard_blocks_text_inputs_popups_dialogs_and_out_of_focus_controls()
    {
        var textBox = new TextBox("entity_name");
        var numberBox = new NumberBox();
        var codeEditor = new CodeEditor("int x = 1;");
        var button = new Button("Inspector Action");

        Assert.True(HorizonViewportView.IsTextEditingControl(textBox));
        Assert.True(HorizonViewportView.IsTextEditingControl(numberBox));
        Assert.True(HorizonViewportView.IsTextEditingControl(codeEditor));
        Assert.False(HorizonViewportView.IsTextEditingControl(button));
        Assert.False(HorizonViewportView.IsTextEditingControl(null));

        // Never fire shortcuts when a text-editing control holds focus, even inside Horizon.
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: textBox,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: true,
            isPointerOverHorizonViewportOrHierarchy: true));
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: numberBox,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: true,
            isPointerOverHorizonViewportOrHierarchy: true));
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: codeEditor,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: true,
            isPointerOverHorizonViewportOrHierarchy: true));

        // Block when popup menu, modal dialog, or game-input surface capture is active.
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: button,
            keysToPopup: true,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: true,
            isPointerOverHorizonViewportOrHierarchy: true));
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: button,
            keysToPopup: false,
            hasModalDialog: true,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: true,
            isPointerOverHorizonViewportOrHierarchy: true));
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: null,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: true,
            isFocusInHorizonViewportOrHierarchy: false,
            isPointerOverHorizonViewportOrHierarchy: true));

        // Focus outside Horizon viewport/hierarchy must block shortcuts even if pointer hovers viewport.
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: button,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: false,
            isPointerOverHorizonViewportOrHierarchy: true));

        // Non-text focus inside Horizon viewport/hierarchy allows shortcuts.
        Assert.True(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: button,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: true,
            isPointerOverHorizonViewportOrHierarchy: false));

        // Null focus falls back cleanly to whether the pointer is over Horizon viewport/hierarchy.
        Assert.True(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: null,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: false,
            isPointerOverHorizonViewportOrHierarchy: true));
        Assert.False(HorizonViewportView.ShouldHandleEditorShortcut(
            focused: null,
            keysToPopup: false,
            hasModalDialog: false,
            isSurfaceFocused: false,
            isFocusInHorizonViewportOrHierarchy: false,
            isPointerOverHorizonViewportOrHierarchy: false));
    }

    // =========================================================================
    // Fix 3: World-space parent transform accumulation, inverse write-back,
    //        3D gizmo axes/rings, and world-aligned grid lines
    // =========================================================================

    [Fact]
    public void Skyline_2d_picking_gizmo_state_and_apply_use_world_space_and_parent_inverse()
    {
        var root = new TestEntity("Root") { Enabled = true };
        var parent = new TestEntity("Parent") { Enabled = true };
        var child = new TestEntity("Child") { Enabled = true };

        var tParent = new TransformComponent2D
        {
            Position = new Vector2(100.0f, 50.0f),
            Rotation = 90.0f,
            LocalScale = new Vector2(2.0f, 2.0f),
            Size = new Vector2(10.0f, 10.0f)
        };
        var tChild = new TransformComponent2D
        {
            Position = new Vector2(15.0f, 0.0f),
            Rotation = 30.0f,
            Size = new Vector2(24.0f, 24.0f)
        };

        parent.AddComponent(tParent);
        child.AddComponent(tChild);
        parent.AddEntity(child);
        root.AddEntity(parent);
        parent.Enabled = true;
        child.Enabled = true;

        // Parent rotated +90 deg and scaled 2x at (100, 50): local (15, 0) maps to world (100, 50 + 30) = (100, 80).
        Assert.Equal(100.0f, tChild.WorldPosition.X, 2);
        Assert.Equal(80.0f, tChild.WorldPosition.Y, 2);

        var camera = new Camera2D(new Vector2(800.0f, 600.0f))
        {
            Position = new Vector3(0.0f, 0.0f, 10.0f)
        };
        camera.Initialize();

        var service = new SkylineBridgeService(root);
        long childId = service.GetOrAssignId(child);

        // Gizmo state must report world coordinates (100, 80) and world rotation (120 deg).
        JsonObject gizmoJson = service.GetGizmoState(childId, camera, 800.0, 600.0);
        HorizonGizmoStateResult gizmo = HorizonBridgeJsonParsers.ParseGizmoStateResult(gizmoJson, childId);
        Assert.True(gizmo.Found);
        Assert.False(gizmo.Is3D);
        Assert.Equal(100.0, gizmo.WorldX, 1);
        Assert.Equal(80.0, gizmo.WorldY, 1);
        Assert.Equal(120.0, gizmo.Rotation, 1);

        // Pick at projected world screen position of the child.
        JsonObject picked = service.PickEntity(root, camera, gizmo.ScreenX, gizmo.ScreenY, 800.0, 600.0);
        Assert.True(HorizonBridgeProtocol.TryGetBool(picked, "found", false));
        Assert.Equal(childId, HorizonBridgeProtocol.TryGetInt64(picked, "id"));

        // Dragged target in world space (e.g. world = (140, 80), worldRot = 135) must convert back
        // through the rotated/scaled parent inverse transform rather than corrupting local coords.
        JsonObject applied = service.ApplyGizmoTransform(
            childId,
            worldX: 140.0,
            worldY: 80.0,
            worldZ: null,
            rotation: 135.0,
            scaleX: null,
            scaleY: null,
            scaleZ: null,
            requestId: null);
        Assert.True(HorizonBridgeProtocol.TryGetBool(applied, "ok", false));

        Assert.Equal(140.0f, tChild.WorldPosition.X, 2);
        Assert.Equal(80.0f, tChild.WorldPosition.Y, 2);
        Assert.Equal(15.0f, tChild.Position.X, 2);
        Assert.Equal(-20.0f, tChild.Position.Y, 2);
        Assert.Equal(45.0f, tChild.Rotation, 2);
    }

    [Fact]
    public void Skyline_3d_parent_inverse_math_gizmo_state_and_apply_preserve_world_space()
    {
        var root = new TestEntity("Root3D") { Enabled = true };
        var parent = new TestEntity("Parent3D") { Enabled = true };
        var child = new TestEntity("Child3D") { Enabled = true };

        var tParent = new TransformComponent3D
        {
            Position = new Vector3(2.0f, 1.0f, 0.0f),
            Rotation = Quaternion.CreateFromAxisAngle(Vector3.UnitY, MathF.PI * 0.5f),
            Scale = new Vector3(2.0f, 2.0f, 2.0f)
        };
        var tChild = new TransformComponent3D
        {
            Position = new Vector3(3.0f, 0.5f, 1.0f),
            Rotation = Quaternion.Identity,
            Scale = new Vector3(1.0f, 1.0f, 1.0f)
        };

        parent.AddComponent(tParent);
        child.AddComponent(tChild);
        parent.AddEntity(child);
        root.AddEntity(parent);
        parent.Enabled = true;
        child.Enabled = true;

        SkylineBridgeService.GetWorldTransform3D(
            tChild,
            out Vector3 worldPos,
            out Quaternion worldRot,
            out Vector3 worldScale,
            out Matrix4x4 parentWorldMatrix,
            out _,
            out _);

        Matrix4x4 expectedWorld = tChild.Model * tParent.Model;
        Assert.True(Matrix4x4.Decompose(expectedWorld, out Vector3 expectedScale, out Quaternion expectedRot, out Vector3 expectedPos));
        Assert.Equal(expectedPos.X, worldPos.X, 3);
        Assert.Equal(expectedPos.Y, worldPos.Y, 3);
        Assert.Equal(expectedPos.Z, worldPos.Z, 3);
        Assert.Equal(expectedScale.X, worldScale.X, 3);
        Assert.Equal(expectedScale.Y, worldScale.Y, 3);
        Assert.Equal(expectedScale.Z, worldScale.Z, 3);
        Assert.True(MathF.Abs(Quaternion.Dot(Quaternion.Normalize(expectedRot), Quaternion.Normalize(worldRot))) > 0.999f);
        Assert.True(Matrix4x4.Invert(parentWorldMatrix, out _));

        // Write back a world-space override and verify localPosition converts cleanly through inverse(parent).
        var desiredWorldPos = new Vector3(10.0f, 5.0f, -4.0f);
        var desiredWorldScale = new Vector3(4.0f, 6.0f, 2.0f);
        Quaternion desiredWorldRot = Quaternion.CreateFromAxisAngle(Vector3.UnitY, MathF.PI * 0.25f);
        SkylineBridgeService.ApplyWorldTransform3D(tChild, desiredWorldPos, desiredWorldRot, desiredWorldScale);

        SkylineBridgeService.GetWorldTransform3D(
            tChild,
            out Vector3 recomputedPos,
            out Quaternion recomputedRot,
            out Vector3 recomputedScale,
            out _,
            out _,
            out _);

        Assert.Equal(desiredWorldPos.X, recomputedPos.X, 2);
        Assert.Equal(desiredWorldPos.Y, recomputedPos.Y, 2);
        Assert.Equal(desiredWorldPos.Z, recomputedPos.Z, 2);
        Assert.Equal(desiredWorldScale.X, recomputedScale.X, 2);
        Assert.Equal(desiredWorldScale.Y, recomputedScale.Y, 2);
        Assert.Equal(desiredWorldScale.Z, recomputedScale.Z, 2);
        Assert.True(MathF.Abs(Quaternion.Dot(Quaternion.Normalize(desiredWorldRot), Quaternion.Normalize(recomputedRot))) > 0.999f);

        // Verify GetGizmoState + ApplyGizmoTransform RPCs in 3D with a Perspective Camera3D.
        var cam3 = new Camera3D(16.0f / 9.0f)
        {
            Position = new Vector3(10.0f, 5.0f, 15.0f)
        };
        cam3.LookAt(desiredWorldPos);
        cam3.Initialize();

        var service = new SkylineBridgeService(root);
        long childId = service.GetOrAssignId(child);

        HorizonGizmoStateResult gz = HorizonBridgeJsonParsers.ParseGizmoStateResult(
            service.GetGizmoState(childId, cam3, 1280.0, 720.0),
            childId);
        Assert.True(gz.Found);
        Assert.True(gz.Is3D);
        Assert.Equal(desiredWorldPos.X, gz.WorldX, 1);
        Assert.Equal(desiredWorldPos.Y, gz.WorldY, 1);
        Assert.Equal(desiredWorldPos.Z, gz.WorldZ, 1);
        Assert.True(Math.Abs(gz.AxisXX) + Math.Abs(gz.AxisXY) > 0.1);
        Assert.True(Math.Abs(gz.AxisZX) + Math.Abs(gz.AxisZY) > 0.1);

        JsonObject applied3D = service.ApplyGizmoTransform(
            childId,
            worldX: 12.0,
            worldY: 7.0,
            worldZ: -2.0,
            rotation: null,
            scaleX: null,
            scaleY: null,
            scaleZ: 3.0,
            requestId: null);
        Assert.True(HorizonBridgeProtocol.TryGetBool(applied3D, "ok", false));

        SkylineBridgeService.GetWorldTransform3D(tChild, out Vector3 postPos, out _, out Vector3 postScale, out _, out _, out _);
        Assert.Equal(12.0f, postPos.X, 2);
        Assert.Equal(7.0f, postPos.Y, 2);
        Assert.Equal(-2.0f, postPos.Z, 2);
        Assert.Equal(3.0f, postScale.Z, 2);
    }

    [Fact]
    public void Viewport_3d_gizmo_hit_test_drag_math_and_world_aligned_grid_work()
    {
        var centerUi = new Vector2(400.0f, 300.0f);
        var axisXUi = new Vector2(1.0f, 0.0f);
        var axisYUi = new Vector2(0.0f, 1.0f);
        var axisZUi = Vector2.Normalize(new Vector2(-0.7f, -0.7f));

        Assert.Equal(HorizonGizmoHandle.AxisZ, HorizonViewportView.HitTestGizmoHandle(
            centerUi + axisZUi * 36.0f,
            centerUi,
            HorizonGizmoMode.Move,
            is3D: true,
            axisXUi: axisXUi,
            axisYUi: axisYUi,
            axisZUi: axisZUi));

        Assert.Equal(HorizonGizmoHandle.ScaleZ, HorizonViewportView.HitTestGizmoHandle(
            centerUi + axisZUi * 36.0f,
            centerUi,
            HorizonGizmoMode.Scale,
            is3D: true,
            axisXUi: axisXUi,
            axisYUi: axisYUi,
            axisZUi: axisZUi));

        // 3D Rotate rings: pitch (~30 radius), yaw (~44 radius), roll (~58 radius).
        Assert.Equal(HorizonGizmoHandle.RotatePitch, HorizonViewportView.HitTestGizmoHandle(
            centerUi + new Vector2(44.0f * 0.68f, 0.0f),
            centerUi,
            HorizonGizmoMode.Rotate,
            is3D: true));
        Assert.Equal(HorizonGizmoHandle.RotateRing, HorizonViewportView.HitTestGizmoHandle(
            centerUi + new Vector2(44.0f, 0.0f),
            centerUi,
            HorizonGizmoMode.Rotate,
            is3D: true));
        Assert.Equal(HorizonGizmoHandle.RotateRoll, HorizonViewportView.HitTestGizmoHandle(
            centerUi + new Vector2(44.0f * 1.32f, 0.0f),
            centerUi,
            HorizonGizmoMode.Rotate,
            is3D: true));

        // 3D drag transforms emit WorldZ, ScaleZ, Pitch, and Roll deltas cleanly.
        var drawRect = new UIRect(new Vector2(0.0f, 0.0f), new Vector2(800.0f, 600.0f));
        var startState = new HorizonGizmoStateResult(
            Found: true,
            Id: 7,
            Is3D: true,
            ScreenX: 400.0,
            ScreenY: 300.0,
            WorldX: 1.0,
            WorldY: 2.0,
            WorldZ: 3.0,
            Rotation: 15.0,
            ScaleX: 1.0,
            ScaleY: 1.0,
            ScaleZ: 2.0,
            UnitsPerPixelX: 0.05,
            UnitsPerPixelY: 0.05,
            Pitch: 10.0,
            Roll: 5.0,
            AxisXX: 1.0,
            AxisXY: 0.0,
            AxisYX: 0.0,
            AxisYY: -1.0,
            AxisZX: -0.70710678,
            AxisZY: 0.70710678);

        HorizonViewportView.GizmoDragTransformResult moveZ = HorizonViewportView.ComputeGizmoDragTransform3D(
            HorizonGizmoHandle.AxisZ,
            startState,
            centerUi,
            centerUi + axisZUi * 40.0f,
            centerUi,
            drawRect,
            800,
            600);
        Assert.NotNull(moveZ.WorldZ);
        Assert.Null(moveZ.WorldX);
        Assert.Null(moveZ.WorldY);
        Assert.NotEqual(3.0f, moveZ.WorldZ!.Value);

        HorizonViewportView.GizmoDragTransformResult scaleZ = HorizonViewportView.ComputeGizmoDragTransform3D(
            HorizonGizmoHandle.ScaleZ,
            startState,
            centerUi,
            centerUi + axisZUi * 50.0f,
            centerUi,
            drawRect,
            800,
            600);
        Assert.NotNull(scaleZ.ScaleZ);
        Assert.True(scaleZ.ScaleZ!.Value > 2.0f);

        HorizonViewportView.GizmoDragTransformResult rotPitch = HorizonViewportView.ComputeGizmoDragTransform3D(
            HorizonGizmoHandle.RotatePitch,
            startState,
            centerUi + new Vector2(30.0f, 0.0f),
            centerUi + new Vector2(0.0f, 30.0f),
            centerUi,
            drawRect,
            800,
            600);
        Assert.NotNull(rotPitch.Pitch);
        Assert.NotEqual(10.0f, rotPitch.Pitch!.Value);

        // World-aligned grid lines must track the panned world origin rather than staying fixed to viewport origin.
        var vLines = new List<(float UiX, bool IsOrigin)>();
        var hLines = new List<(float UiY, bool IsOrigin)>();
        HorizonViewportView.ComputeWorldAlignedGridLines(
            drawRect,
            gameWidth: 800,
            gameHeight: 600,
            worldGridStep: 32.0f,
            refWorldX: 64.0,
            refWorldY: 96.0,
            refScreenX: 400.0,
            refScreenY: 300.0,
            unitsPerPixelX: 1.0,
            unitsPerPixelY: 1.0,
            vLines,
            hLines);

        // With 1 world unit == 1 pixel and refWorld (64, 96) at screen center (400, 300),
        // world X = 0 sits at UI X = 400 - 64 = 336, and world Y = 0 sits at UI Y = 300 - 96 = 204.
        Assert.Contains(vLines, l => l.IsOrigin && MathF.Abs(l.UiX - 336.0f) < 0.01f);
        Assert.Contains(hLines, l => l.IsOrigin && MathF.Abs(l.UiY - 204.0f) < 0.01f);
    }

    // =========================================================================
    // Fix 5: Undo/Redo ID remapping, split IPC channels, and non-blocking Stop
    // =========================================================================

    [Fact]
    public async Task Undo_stack_tracks_remapped_ids_across_redo_then_undo_and_marshals_changed()
    {
        int marshalledCount = 0;
        int changedEvents = 0;
        var stack = new HorizonUndoStack(action =>
        {
            marshalledCount++;
            action();
        });
        stack.Changed += () => changedEvents++;

        long liveEntityId = 100L;
        var destroyedIds = new List<long>();
        var respawnIds = new Queue<long>([205L, 310L]);

        long recordedId = liveEntityId;
        stack.Push(
            "Create Entity",
            undoAsync: () =>
            {
                destroyedIds.Add(stack.ResolveId(recordedId));
                liveEntityId = 0;
                return Task.CompletedTask;
            },
            redoAsync: () =>
            {
                long nextId = respawnIds.Dequeue();
                stack.RemapId(stack.ResolveId(recordedId), nextId);
                liveEntityId = nextId;
                return Task.CompletedTask;
            });

        Assert.Equal(1, marshalledCount);
        Assert.Equal(1, changedEvents);

        // Undo -> Redo (respawns under ID 205) -> Undo again -> Redo (respawns under ID 310) -> Undo again.
        Assert.True(await stack.UndoAsync());
        Assert.Equal([100L], destroyedIds);

        Assert.True(await stack.RedoAsync());
        Assert.Equal(205L, stack.ResolveId(100L));

        Assert.True(await stack.UndoAsync());
        Assert.Equal([100L, 205L], destroyedIds);

        Assert.True(await stack.RedoAsync());
        Assert.Equal(310L, stack.ResolveId(100L));
        Assert.Equal(310L, stack.ResolveId(205L));

        Assert.True(await stack.UndoAsync());
        Assert.Equal([100L, 205L, 310L], destroyedIds);

        stack.Clear();
        Assert.Equal(100L, stack.ResolveId(100L));
        Assert.False(stack.CanUndo);
        Assert.False(stack.CanRedo);
    }

    [Fact]
    public async Task Bridge_server_input_burst_never_evicts_control_or_correlated_rpc_commands()
    {
        using var server = new HorizonBridgeServer(initialWidth: 640, initialHeight: 480);

        // Queue control + correlated RPC BEFORE flooding 600 input events (> MAX_INPUT_QUEUE = 256).
        Assert.True(server.SendControl(BridgeControlAction.Pause));
        Task<JsonObject> rpcTask = server.SendRequestAsync(id => HorizonBridgeProtocol.CreateGetSceneTree(id), timeoutMs: 5000);

        for (int i = 0; i < 600; i++)
        {
            Assert.True(server.SendInput(new InputEvent
            {
                Kind = InputEventKind.PointerDown,
                PointerKind = PointerKind.Mouse,
                Button = MouseButton.Left,
                Position = new Vector2(i, i * 0.5f)
            }));
        }

        // Queue another control command AFTER the 600-event input flood.
        Assert.True(server.SendControl(BridgeControlAction.Stop));

        server.Start();

        await using Stream clientStream = await ConnectBridgeClientAsync(server.Endpoint);
        await HorizonBridgeProtocol.WriteFrameAsync(
            clientStream,
            HorizonBridgeProtocol.CreateHello(Environment.ProcessId, "AuditGame", "SceneA", 640, 480));
        await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));

        var receivedTypes = new List<string>();
        int inputFrames = 0;
        bool sawPause = false;
        bool sawStop = false;
        bool sawRpc = false;

        using var readCts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        while (!sawPause || !sawStop || !sawRpc)
        {
            JsonObject? frame = await HorizonBridgeProtocol.ReadFrameAsync(clientStream, readCts.Token);
            if (frame is null)
                break;

            string? type = HorizonBridgeProtocol.TryGetString(frame, "type");
            if (type is null)
                continue;

            receivedTypes.Add(type);
            if (type == "control")
            {
                string? action = HorizonBridgeProtocol.TryGetString(frame, "action");
                if (action == "pause") sawPause = true;
                if (action == "stop") sawStop = true;
            }
            else if (type == "get_scene_tree")
            {
                sawRpc = true;
                long? reqId = HorizonBridgeProtocol.TryGetInt64(frame, "requestId");
                Assert.NotNull(reqId);
                await HorizonBridgeProtocol.WriteFrameAsync(clientStream, new JsonObject
                {
                    ["type"] = "scene_tree",
                    ["requestId"] = reqId,
                    ["sceneName"] = "SceneA",
                    ["root"] = null
                }, readCts.Token);
            }
            else if (type == "input")
            {
                inputFrames++;
            }
        }

        Assert.True(sawPause);
        Assert.True(sawStop);
        Assert.True(sawRpc);

        // Drain any remaining buffered input frames briefly to verify input queue stayed bounded (~256)
        // and control/RPC messages were prioritized ahead of the input flood.
        int firstInputIdx = receivedTypes.IndexOf("input");
        int pauseIdx = receivedTypes.IndexOf("control");
        int rpcIdx = receivedTypes.IndexOf("get_scene_tree");
        Assert.True(pauseIdx >= 0 && rpcIdx >= 0);
        if (firstInputIdx >= 0)
        {
            Assert.True(pauseIdx < firstInputIdx);
            Assert.True(rpcIdx < firstInputIdx);
        }

        JsonObject rpcReply = await rpcTask.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal("SceneA", HorizonBridgeProtocol.TryGetString(rpcReply, "sceneName"));
        Assert.True(inputFrames <= 256);
    }

    [Fact]
    public async Task Session_host_debugger_disconnect_transitions_to_stopped_and_stop_is_non_blocking()
    {
        using var host = new HorizonSessionHost();
        string? capturedEndpoint = null;
        var stoppedTcs = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        host.StartWithDebuggerHandler = (_, _, env) =>
        {
            env.TryGetValue(HorizonBridgeProtocol.ENVIRONMENT_VARIABLE, out capturedEndpoint);
            return true;
        };
        host.StateChanged += () =>
        {
            if (host.State == HorizonSessionState.Stopped)
                stoppedTcs.TrySetResult();
        };

        var project = new HorizonGameProject(
            Path.Combine(Path.GetTempPath(), "FakeHorizonAuditGame.csproj"),
            "FakeHorizonAuditGame",
            Path.GetTempPath(),
            "net11.0");

        host.Start(project, initialWidth: 640, initialHeight: 360, debug: true, enableHotReload: false);
        Assert.Equal(HorizonSessionState.Starting, host.State);
        Assert.False(string.IsNullOrWhiteSpace(capturedEndpoint));

        await using (Stream clientStream = await ConnectBridgeClientAsync(capturedEndpoint!))
        {
            await HorizonBridgeProtocol.WriteFrameAsync(
                clientStream,
                HorizonBridgeProtocol.CreateHello(Environment.ProcessId, "FakeGame", "Main", 640, 360, debugger: "vsdbg"));

            JsonObject? ack = await HorizonBridgeProtocol.ReadFrameAsync(clientStream).WaitAsync(TimeSpan.FromSeconds(5));
            Assert.NotNull(ack);
            SpinWait.SpinUntil(() => host.State == HorizonSessionState.Running, TimeSpan.FromSeconds(5));
            Assert.Equal(HorizonSessionState.Running, host.State);
        }

        // Pipe closes cleanly with no Process handle owned by HorizonSessionHost:
        // OnBridgeDisconnected(null) must transition from Running -> Stopped rather than hanging.
        await stoppedTcs.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(HorizonSessionState.Stopped, host.State);

        // Verify Stop() does not block the caller thread even when called repeatedly or during teardown.
        var sw = Stopwatch.StartNew();
        host.Start(project, initialWidth: 640, initialHeight: 360, debug: true, enableHotReload: false);
        host.Stop();
        sw.Stop();

        Assert.Equal(HorizonSessionState.Stopped, host.State);
        Assert.True(sw.ElapsedMilliseconds < 250, $"Stop() blocked for {sw.ElapsedMilliseconds}ms");
    }

    private static async Task<Stream> ConnectBridgeClientAsync(string endpoint)
    {
        if (HorizonBridgeServer.IsUnixSocketEndpoint(endpoint, out string socketPath))
        {
            var sock = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
            await sock.ConnectAsync(new UnixDomainSocketEndPoint(socketPath)).WaitAsync(TimeSpan.FromSeconds(5));
            return new NetworkStream(sock, ownsSocket: true);
        }

        string pipeName = HorizonBridgeServer.NormalizePipeName(endpoint);
        var pipe = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous);
        await pipe.ConnectAsync(5000);
        return pipe;
    }

    private sealed class TestEntity : Entity
    {
        public TestEntity(string name)
        {
            Name = name;
        }
    }
}
#endif
