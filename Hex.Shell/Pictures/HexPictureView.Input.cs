using System.Diagnostics;
using System.Numerics;

using Horizon.Engine;
using Horizon.Input;
using Horizon.UI;

namespace Hex.Shell;

internal sealed partial class HexPictureView
{
    /// <summary>How big it's drawn now, the fitted size worked out for the room it has, never bigger than itself.</summary>
    public new float Shown
    {
        get
        {
            if (Zoom > 0.0f || Bounds.IsEmpty)
                return Zoom > 0.0f ? Zoom : 1.0f;

            if (ActiveTexture is { Width: > 0, Height: > 0 } texture)
            {
                float scale = PictureScale;
                return float.IsFinite(scale) && scale > 0.0f
                    ? FitScale(texture.Width * scale, texture.Height * scale)
                    : 1.0f;
            }

            if (Inspector.Source is { Width: > 0, Height: > 0 } src)
                return FitScale(src.Width, src.Height);

            return 1.0f;
        }
    }

    private float FitScale(float width, float height) =>
        TryGetRoomRatios(width, height, out float rx, out float ry) ? MathF.Min(1.0f, MathF.Min(rx, ry)) : 1.0f;

    private bool TryGetRoomRatios(float width, float height, out float ratioX, out float ratioY)
    {
        ratioX = ratioY = 1.0f;
        if (!float.IsFinite(width) || !float.IsFinite(height) || width <= 0.0f || height <= 0.0f)
            return false;
        Vector2 room = RoomPixels;
        if (!float.IsFinite(room.X) || !float.IsFinite(room.Y) || room.X <= 0.0f || room.Y <= 0.0f)
            return false;
        var (sin, cos) = MathF.SinCos(ImageAngle);
        float across = MathF.Abs(cos) * width + MathF.Abs(sin) * height;
        float up = MathF.Abs(sin) * width + MathF.Abs(cos) * height;
        if (across <= 0.0f || up <= 0.0f)
            return false;
        ratioX = room.X / across;
        ratioY = room.Y / up;
        return true;
    }

    /// <summary>The view turned by a quarter, clockwise or back, the picture left as it is.</summary>
    public void Turn(bool clockwise)
    {
        RotationRadians = MathF.IEEERemainder(RotationRadians + (clockwise ? 0.5f : -0.5f) * MathF.PI, MathF.Tau);
        OnZoomed?.Invoke();
    }

    /// <summary>Zoomed so the picture covers the whole room, cut at its edges rather than leaving bands.</summary>
    public void Cover()
    {
        if (ActiveTexture is not { Width: > 0, Height: > 0 } texture || Bounds.IsEmpty)
            return;
        float picScale = PictureScale;
        if (!float.IsFinite(picScale) || picScale <= 0.0f)
            return;
        if (!TryGetRoomRatios(texture.Width * picScale, texture.Height * picScale, out float rx, out float ry))
            return;
        Zoom = Math.Clamp(MathF.Max(rx, ry), LEAST, MOST);
        offset = Vector2.Zero;
        OnZoomed?.Invoke();
    }

    /// <summary>
    /// Zoomed by a factor from how it's drawn now, round a point of the room (the middle of what's in sight when none),
    /// what's under that point staying under it.
    /// </summary>
    public void ZoomBy(float factor, Vector2? around = null)
    {
        float was = Shown;
        if (!float.IsFinite(was) || was <= 0.0f)
            was = 1.0f;
        Zoom = Math.Clamp(was * factor, LEAST, MOST);
        Vector2 from = (around ?? Bounds.Center) - Bounds.Center;
        offset = from - (from - offset) * (Zoom / was);
        OnZoomed?.Invoke();
    }

    /// <summary>Back to fitted, in the middle.</summary>
    public void Fit()
    {
        Zoom = 0.0f;
        RotationRadians = 0.0f;
        offset = Vector2.Zero;
        OnZoomed?.Invoke();
    }

    /// <summary>A pixel of it a pixel of the screen, in the middle.</summary>
    public void Actual()
    {
        Zoom = 1.0f;
        offset = Vector2.Zero;
        OnZoomed?.Invoke();
    }

    public override bool OnRotate(float degrees, Vector2 point)
    {
        if (!float.IsFinite(degrees) || HdrInspectorOpen && Inspector.SplitCompare)
            return false;

        RotationRadians = MathF.IEEERemainder(RotationRadians + degrees * (MathF.PI / 180.0f), MathF.Tau);
        OnZoomed?.Invoke();
        return true;
    }

    protected override bool OnMagnify(float amount)
    {
        Vector2? pointer = Module is { } module ? module.ToLocal(module.Compositor.Pointer.Position) : null;
        ZoomBy(PreciseScroll.PinchFactor(amount), pointer is { } at && Bounds.Contains(at) ? at : null);
        return true;
    }

    // Smart zoom goes between what fits and a pixel for a pixel, round the pointer's picture
    protected override bool OnSmartMagnify()
    {
        if (Zoom > 0.0f && MathF.Abs(Zoom - 1.0f) < 0.01f)
            Fit();
        else
            Actual();
        return true;
    }

    protected override bool OnScroll(float delta)
    {
        // Round the pointer, the way a picture viewer zooms
        Vector2? pointer = Module is { } module ? module.ToLocal(module.Compositor.Pointer.Position) : null;
        // A trackpad's fractions of a notch zoom by that fraction of a step, not a whole step for each of them
        ZoomBy(PreciseWheel ? MathF.Pow(STEP, delta) : delta > 0 ? STEP : 1.0f / STEP, pointer is { } at && Bounds.Contains(at) ? at : null);
        return true;
    }

    protected override void OnPointerDown(Vector2 point)
    {
        if (TryHandleInspectorClick(point))
            return;

        if (HdrInspectorOpen && Inspector.SplitCompare && !lastImageRect.IsEmpty)
        {
            float splitX = lastImageRect.Min.X + lastImageRect.Width * Inspector.SplitRatio;
            if (MathF.Abs(point.X - splitX) <= SPLIT_HIT_HALF_WIDTH && point.Y >= lastImageRect.Min.Y && point.Y <= lastImageRect.Max.Y)
            {
                draggingSplit = true;
                UpdateSplitFromPointer(point);
                return;
            }
        }

        // A viewer's double click goes between fitted and a pixel a pixel, the way the trackpad's smart zoom does
        long now = Stopwatch.GetTimestamp();
        if (ArrowsWalk && Stopwatch.GetElapsedTime(lastDown, now).TotalSeconds < DOUBLE_CLICK && Vector2.Distance(point, lastDownAt) < 6.0f)
        {
            lastDown = 0;
            OnSmartMagnify();
            return;
        }
        lastDown = now;
        lastDownAt = point;

        grabbed = point;
    }

    protected override void OnPointerDrag(Vector2 point)
    {
        if (draggingSplit)
        {
            UpdateSplitFromPointer(point);
            return;
        }

        if (grabbed is not { } from)
            return;
        offset += point - from;
        grabbed = point;
    }

    protected override void OnPointerUp(Vector2 point)
    {
        draggingSplit = false;
        grabbed = null;
    }

    protected override void OnKeyDown(in UIKeyPress press)
    {
        if (KeyFirst?.Invoke(press) == true)
            return;

        // A viewer's keys: the arrows and the page keys walk the folder, with Control they look round as below
        if (ArrowsWalk && !press.Control && !press.Alt)
        {
            int walk = press.Key switch
            {
                Key.Left or Key.PageUp => -1,
                Key.Right or Key.PageDown => 1,
                Key.Home => int.MinValue,
                Key.End => int.MaxValue,
                _ => 0
            };
            if (walk != 0)
            {
                OnWalk?.Invoke(walk);
                return;
            }
        }

        switch (press.Key)
        {
            case Key.Escape:
                OnClose?.Invoke();
                break;
            case Key.Equal or Key.KeypadAdd:
                ZoomBy(STEP);
                break;
            case Key.Minus or Key.KeypadSubtract:
                ZoomBy(1.0f / STEP);
                break;
            case Key.D0 or Key.Keypad0:
                Fit();
                break;
            case Key.Number1 or Key.Keypad1:
                Actual();
                break;
            case Key.Left:
                offset.X += 40.0f;
                break;
            case Key.Right:
                offset.X -= 40.0f;
                break;
            case Key.Up:
                offset.Y -= 40.0f;
                break;
            case Key.Down:
                offset.Y += 40.0f;
                break;
            case Key.I when HdrControlsShown:
                HdrInspectorOpen = !HdrInspectorOpen;
                if (Inspector.SplitCompare)
                    SchedulePreviewUpload();
                break;
            case Key.LeftBracket when HdrInspectorOpen:
                Inspector.StepExposure(-1);
                SchedulePreviewUpload();
                break;
            case Key.RightBracket when HdrInspectorOpen:
                Inspector.StepExposure(1);
                SchedulePreviewUpload();
                break;
            case Key.F when HdrInspectorOpen:
                Inspector.FalseColor = !Inspector.FalseColor;
                SchedulePreviewUpload();
                break;
            case Key.Z when HdrInspectorOpen:
                Inspector.OutOfGamutZebras = !Inspector.OutOfGamutZebras;
                SchedulePreviewUpload();
                break;
            case Key.S when HdrInspectorOpen:
                Inspector.SplitCompare = !Inspector.SplitCompare;
                SchedulePreviewUpload();
                break;
        }
    }

    private bool TryHandleInspectorClick(Vector2 point)
    {
        if (!togglePillRect.IsEmpty && togglePillRect.Contains(point))
        {
            HdrInspectorOpen = !HdrInspectorOpen;
            if (Inspector.SplitCompare)
                SchedulePreviewUpload();
            return true;
        }

        if (!HdrInspectorOpen)
            return false;

        if (!evMinusRect.IsEmpty && evMinusRect.Contains(point))
        {
            Inspector.StepExposure(-1);
            SchedulePreviewUpload();
            return true;
        }

        if (!evResetRect.IsEmpty && evResetRect.Contains(point))
        {
            Inspector.ResetExposure();
            SchedulePreviewUpload();
            return true;
        }

        if (!evPlusRect.IsEmpty && evPlusRect.Contains(point))
        {
            Inspector.StepExposure(1);
            SchedulePreviewUpload();
            return true;
        }

        if (!falseColorRect.IsEmpty && falseColorRect.Contains(point))
        {
            Inspector.FalseColor = !Inspector.FalseColor;
            SchedulePreviewUpload();
            return true;
        }

        if (!zebrasRect.IsEmpty && zebrasRect.Contains(point))
        {
            Inspector.OutOfGamutZebras = !Inspector.OutOfGamutZebras;
            SchedulePreviewUpload();
            return true;
        }

        if (!splitToggleRect.IsEmpty && splitToggleRect.Contains(point))
        {
            Inspector.SplitCompare = !Inspector.SplitCompare;
            SchedulePreviewUpload();
            return true;
        }

        return false;
    }

    private void UpdateSplitFromPointer(Vector2 point)
    {
        if (lastImageRect.Width <= 1.0f)
            return;

        Inspector.SplitRatio = (point.X - lastImageRect.Min.X) / lastImageRect.Width;
        if (!HdrInspectorOpen)
            SchedulePreviewUpload();
        else
            GameEngine.Instance?.WindowManager?.NoteChange();
    }
}
