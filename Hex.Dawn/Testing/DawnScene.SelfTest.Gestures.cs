using System.Numerics;
using Hex.Shell;
using Horizon.Input;

namespace Hex.Dawn;

// The self test, a trackpad's gestures reaching the code: its pixel scrolling (the wheel event a Mac's trackpad makes, flagged
// precise), the pinch (zoom by the change of size) and the smart zoom (the usual size and a bigger one). They are posted as the
// platform's input events, which is what the Mac's view makes of the real ones, and go through the compositor to the editor
// under the pointer, so the engine's routing is what's tested; what the hardware says is only tried by a person.
internal sealed partial class DawnScene
{
    private void TestGestures(HexPointerScript test)
    {
        string file = Path.Combine(testFolder, "gestures_long.txt");
        float before = 0.0f;
        Vector2 editorPoint = default;
        bool peekCancelledAtSwitch = false;

        void PostSwipe(ScrollPhase phase) => Engine.Input.Post(new InputEvent
        {
            Kind = InputEventKind.Scroll,
            ScrollX = phase == ScrollPhase.Touching ? 20.0f : 0.0f,
            ScrollPrecise = true,
            ScrollPhase = phase
        });

        test.Run(() =>
        {
            File.WriteAllText(file, string.Join('\n', Enumerable.Range(1, 600).Select(i => $"line {i} of a long file")));
            Open(file);
            ZoomCode(0.0f);
        });
        test.Settle(0.4f);
        test.Hover(() => code.Module is { } module ? module.ToWorld(code.Bounds.Center) : Vector2.Zero);
        test.Settle(0.3f);

        // Precise scrolling: 10 points of finger are 10 points of code, whatever the interface size and screen scale
        test.Run(() =>
        {
            before = code.ScrollPixels;
            Engine.Input.Post(new InputEvent { Kind = InputEventKind.Scroll, ScrollY = -1.0f, ScrollPrecise = true, Position = Vector2.Zero });
        });
        test.Settle(0.3f);
        test.Check("gestures: a precise scroll moves the code by the finger's distance", () =>
        {
            float unitsPerPoint = compositor.UIScale > 0.0f ? compositor.DisplayScale / compositor.UIScale : 1.0f;
            float expected = PreciseScroll.ToNotchesAt(1.0f, unitsPerPoint) * 48.0f;
            return code.ScrollPixels > before && MathF.Abs(code.ScrollPixels - before - expected) < 0.5f;
        });

        // The pinch: five per cent bigger, three times in one frame (the changes of a frame add up), smoothly (a size between the
        // steps of the keys), then a little back
        test.Run(() =>
        {
            for (int i = 0; i < 3; i++)
                Engine.Input.Post(new InputEvent { Kind = InputEventKind.Magnify, Magnification = 0.05f });
        });
        test.Settle(0.3f);
        test.Check("gestures: a pinch out zooms the code smoothly", () => MathF.Abs(settings.CodeZoom - 1.15f) < 0.005f);
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.Magnify, Magnification = -0.01f }));
        test.Settle(0.3f);
        test.Check("gestures: a small pinch in is not rounded away", () => settings.CodeZoom < 1.15f && settings.CodeZoom > 1.13f);

        test.Run(() => ZoomCode(0.0f));
        // The displayed zoom catches at 100%, while the underlying zoom accumulates each small change.
        for (int i = 0; i < 7; i++)
        {
            test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.Magnify, Magnification = 0.004f }));
            test.Wait();
        }
        test.Settle(0.3f);
        test.Check("gestures: small pinches accumulate past the usual-size detent", () =>
            MathF.Abs(settings.CodeZoom - MathF.Pow(1.004f, 7)) < 0.001f);

        // Smart zoom goes to a bigger size and back (from a size within two per cent of the usual one it is already "usual")
        test.Run(() => ZoomCode(1.3f, smooth: true));
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.SmartMagnify }));
        test.Settle(0.3f);
        test.Check("gestures: smart zoom from a pinched size goes to the usual size", () => settings.CodeZoom == 1.0f);
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.SmartMagnify }));
        test.Settle(0.3f);
        test.Check("gestures: smart zoom from the usual size goes to a bigger one", () => settings.CodeZoom > 1.5f);
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.SmartMagnify }));
        test.Settle(0.3f);
        test.Check("gestures: and back again", () => settings.CodeZoom == 1.0f);

        // Ctrl and the wheel: a notch is a step, a trackpad's fraction of one is that fraction of a step
        test.Run(() =>
        {
            code.OnZoom!(1.0f);
            code.OnZoom!(0.1f);
        });
        test.Settle(0.3f);
        test.Check("gestures: the zoom of a wheel notch is a step and of a tenth of a notch a tenth of one", () =>
            MathF.Abs(settings.CodeZoom - CODE_ZOOM_STEP * MathF.Pow(CODE_ZOOM_STEP, 0.1f)) < 0.002f);

        test.Run(() =>
        {
            editorPoint = compositor.Pointer.Position;
            Remember(placesBack, new HexPlace(file, 30, 0));
            PostSwipe(ScrollPhase.Touching);
        });
        test.Wait();
        test.Check("gestures: a horizontal swipe opens the places peek over the editor", () => swipePeekOverlay is { Visible: true });
        test.Run(() =>
        {
            before = settings.CodeZoom;
            bool animateBefore = facesMoveInTest;
            facesMoveInTest = true;
            SwitchFace(HexFace.Noon);
            facesMoveInTest = animateBefore;
            peekCancelledAtSwitch = InAgentic() && swipePeekOverlay is not { Visible: true } && !swipeTracking && !swipeAnimating;
        });
        test.Check("gestures: opening Agentic immediately cancels the places peek", () => peekCancelledAtSwitch);
        test.Hover(() => editorPoint);
        test.Run(() =>
        {
            PostSwipe(ScrollPhase.Touching);
            Engine.Input.Post(new InputEvent { Kind = InputEventKind.Magnify, Magnification = 0.2f });
        });
        test.Wait();
        test.Check("gestures: a swipe and pinch over Agentic leave the places peek hidden and editor zoom unchanged", () =>
            InAgentic() && swipePeekOverlay is not { Visible: true } && settings.CodeZoom == before);
        test.Run(() => PostSwipe(ScrollPhase.Released));
        test.Run(() => SwitchFace(HexFace.Dawn));
        test.Settle(0.3f);
        test.Hover(() => code.Module is { } module ? module.ToWorld(code.Bounds.Center) : Vector2.Zero);
        test.Run(() => PostSwipe(ScrollPhase.Touching));
        test.Wait();
        test.Check("gestures: a horizontal swipe opens the places peek again after leaving Agentic", () =>
            Face == HexFace.Dawn && swipePeekOverlay is { Visible: true });

        int lookupLine = -1;
        test.Run(CancelSwipePlace);
        test.Hover(() =>
        {
            lookupLine = code.PositionAt(code.CodeBounds.Center).Line;
            var target = new Horizon.UI.Components.UITextPosition(lookupLine, 2);
            Vector2 point = code.PlaceOf(target);
            return code.Module?.ToWorld(point) ?? Vector2.Zero;
        });
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.Pressure, PressureStage = 2, Pressure = 0.8f }));
        test.Wait();
        test.Check("gestures: crossing pressure stage two looks up the word under the pointer", () =>
            IsLookUpOpen && lookupLine > 0 && code.Document.Caret.Line == lookupLine);
        test.Run(CloseLookUp);
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.Pressure, PressureStage = 2, Pressure = 0.9f }));
        test.Wait();
        test.Check("gestures: pressure held at stage two does not reopen Look Up", () => !IsLookUpOpen);
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.Pressure, PressureStage = 0 }));
        test.Settle(0.25f);

        string picture = Path.Combine(testFolder, "gestures_picture.png");
        test.Run(() =>
        {
            CancelSwipePlace();
            File.WriteAllBytes(picture, Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="));
            Open(picture);
        });
        test.Wait();
        test.Hover(() => imagePicture.Module is { } module ? module.ToWorld(imagePicture.Bounds.Center) : Vector2.Zero);
        test.Run(() => Engine.Input.Post(new InputEvent { Kind = InputEventKind.Rotate, RotationDelta = 30 }));
        test.Wait();
        test.Check("gestures: rotate reaches the open picture", () =>
            document.Path == picture && MathF.Abs(imagePicture.RotationRadians - MathF.PI / 6) < 0.001f);
        test.Run(() =>
        {
            Remember(placesBack, new HexPlace(file, 0, 0));
            PostSwipe(ScrollPhase.Touching);
        });
        test.Wait();
        test.Check("gestures: the places peek opens over a picture", () =>
            document.Path == picture && swipePeekOverlay is { Visible: true } && swipeArmed);
        test.Run(() => PostSwipe(ScrollPhase.Released));
        test.Wait();
        test.Check("gestures: swiping back from a picture returns to the file", () =>
            document.Path == file && placesForward.Count > 0 && placesForward[^1] == new HexPlace(picture, -1, 0));
        test.Run(() =>
        {
            Open(picture);
            if (document.Path == picture)
                CloseNow();
            Open(file);
        });
        test.Wait();

        test.Run(() =>
        {
            CancelSwipePlace();
            ZoomCode(0.0f);
            if (document.Path is { } open && PlatformPaths.Same(open, file))
                CloseNow();
        });
        test.Wait();
        TestActivityHaptics(test);
        TestDesignerGestures(test);
    }
}
