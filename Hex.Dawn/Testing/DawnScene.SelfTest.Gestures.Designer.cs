#nullable enable

using System.Numerics;
using System.Text.Json.Nodes;

using Horizon.Input;
using Horizon.Platform;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestDesignerGestures(HexPointerScript test)
    {
        string path = Path.Combine(testFolder, "gestures_designer.hor");
        Vector2 beforePan = default, start = default, aligned = default, away = default;
        float originalSnap = 0;
        UIComponent? box = null;
        IPlatformHaptics? before = null;
        var taps = new GestureTestHaptics();

        test.Run(() =>
        {
            File.WriteAllText(path, """
                #define layout
                let stage = compositor.panel({ size: vec(900, 600), anchor: "top_left" });
                let a = compositor.panel({ parent: stage, size: vec(180, 90), pos: vec(80, 80), anchor: "top_left" });
                let b = compositor.panel({ parent: stage, size: vec(183, 97), pos: vec(390, 115), anchor: "top_left" });
                """);
            originalSnap = settings.Snap;
            settings.Snap = 0;
            Open(path);
            SwitchView(HexView.Design);
        });
        test.Settle(0.4f);
        test.Hover(() => chrome.ToWorld(canvas.Bounds.Center));
        test.Run(() =>
        {
            beforePan = document.Module.Position;
            Engine.Input.Post(new InputEvent { Kind = InputEventKind.Scroll, ScrollX = 1, ScrollY = -1, ScrollPrecise = true });
        });
        test.Wait();
        test.Check("gestures: precise two-axis scrolling pans the designer", () =>
            LayoutTools && document.Module.Position.X > beforePan.X && document.Module.Position.Y > beforePan.Y);
        test.Run(() =>
        {
            designer!.ZoomToFit();
            before = PlatformHaptics.Current;
            PlatformHaptics.Current = taps;
        });
        test.Wait();
        test.Run(() =>
        {
            var children = document.Module.Root.Children.FirstOrDefault()?.Children;
            if (children is not { Count: >= 2 })
                return;

            box = children[1];
            designer!.Select(box);
            Vector2 at = box.Bounds.Center;
            float dy = children[0].Bounds.Max.Y - box.Bounds.Max.Y;
            start = document.Module.ToWorld(at);
            aligned = document.Module.ToWorld(at + new Vector2(0, dy));
            away = document.Module.ToWorld(at + new Vector2(0, dy + 55));
        });
        test.Wait();
        test.Press(() => start);
        test.MoveHeld(() => aligned);
        test.Settle(0.15f);
        test.Check("gestures: a scripted designer drag taps once while staying aligned", () => box is not null && taps.Alignment == 1);
        test.MoveHeld(() => away);
        test.Settle(0.10f);
        test.MoveHeld(() => aligned);
        test.Settle(0.15f);
        test.Release(() => aligned);
        test.Check("gestures: re-entering the designer guide taps once", () => taps.Alignment == 2);

        Task<McpToolResult>? drag = null;
        Task<McpToolResult>? counts = null;
        long expectedAlignment = 0;
        test.Settle(0.10f);
        JsonObject WindowPoint(Vector2 point)
        {
            Vector2 window = camera.WorldToScreen(point);
            return new JsonObject { ["x"] = (double)window.X, ["y"] = (double)window.Y };
        }

        test.Run(() =>
        {
            expectedAlignment = PlatformHaptics.PerformedCount(HapticPattern.Alignment) + 1;
            drag = McpTools.Call("hex_drag",
                new JsonObject { ["points"] = new JsonArray(WindowPoint(aligned), WindowPoint(away), WindowPoint(aligned)) },
                CancellationToken.None);
        });
        test.WaitFor(() => drag?.IsCompleted == true, 5.0f);
        test.Run(() => counts = McpTools.Call("hex_haptics", [], CancellationToken.None));
        test.WaitFor(() => counts?.IsCompleted == true, 5.0f);
        test.Check("gestures: an MCP designer drag registers one alignment pulse", () =>
            drag is { IsCompletedSuccessfully: true, Result.IsError: false } &&
            counts is { IsCompletedSuccessfully: true, Result.IsError: false } &&
            counts.Result.Content[0]?["text"]?.GetValue<string>().Split('\n').Contains($"Alignment {expectedAlignment}") == true &&
            taps.Alignment == 3);

        test.Settle(0.10f);
        test.Run(() =>
        {
            Vector2 across = aligned - (away - aligned);
            drag = McpTools.Call("hex_drag",
                new JsonObject { ["points"] = new JsonArray(WindowPoint(aligned), WindowPoint(across), WindowPoint(away)) },
                CancellationToken.None);
        });
        test.WaitFor(() => drag?.IsCompleted == true, 5.0f);
        test.Check("gestures: an MCP drag that jumps over an alignment guide taps once", () =>
            drag is { IsCompletedSuccessfully: true, Result.IsError: false } && taps.Alignment == 4);

        test.Run(() =>
        {
            agentPointerMade?.Release();
            PlatformHaptics.Current = before;
            settings.Snap = originalSnap;
            if (document.Path == path)
                CloseNow();
        });
        test.Wait();
    }

    private sealed class GestureTestHaptics : IPlatformHaptics
    {
        public int Alignment { get; private set; }

        public void Perform(HapticPattern pattern)
        {
            if (pattern == HapticPattern.Alignment)
                Alignment++;
        }
    }
}
