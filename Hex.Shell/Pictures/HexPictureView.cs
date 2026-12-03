using System.Globalization;
using System.Numerics;

using Horizon.Engine;
using Horizon.Graphics;
using Horizon.Input;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>
/// A picture to look at closely, the whole of it fitted at first (a small one at its own size) and zoomed by the wheel
/// round the pointer, by + and - and their buttons round the middle of what's in sight, 0 back to fitted and 1 to one pixel a pixel, dragged to see another
/// part of it, Escape asking for it to be closed. For the pictures in the agents' chat seen full screen and HDR/EXR asset inspection.
/// </summary>
internal sealed class HexPictureView : UIComponent
{
    // The most and least it's zoomed, and by how much a step
    private const float MOST = 32.0f, LEAST = 0.05f, STEP = 1.25f;
    private const float SPLIT_HIT_HALF_WIDTH = 12.0f;
    private const float PILL_HEIGHT = 26.0f;
    private const float PILL_MARGIN = 12.0f;
    private const float PILL_TEXT_SCALE = 0.125f;

    /// <summary>The picture, null for none.</summary>
    public Texture? Picture { get; set; }

    /// <summary>Optional path of the loaded asset; automatically activates HDR inspection for .hdr/.exr files.</summary>
    public string? ImagePath
    {
        get => imagePath;
        set
        {
            if (string.Equals(imagePath, value, StringComparison.Ordinal))
                return;
            imagePath = value;
            RotationRadians = 0.0f;
            if (HexHdrInspector.IsHdrExtension(value) && value is not null)
                LoadHdrFile(value);
        }
    }

    /// <summary>Pure HDR asset decoder and preview math controller attached to this picture view.</summary>
    public HexHdrInspector Inspector { get; } = new();

    /// <summary>Whether the HDR inspector bar is expanded (auto-opened for .hdr/.exr, opt-in toggle for SDR images).</summary>
    public bool HdrInspectorOpen { get; set; }
    public string? DisplayHeadroomLabel { get; set; }

    /// <summary>How big it's drawn, a pixel of it to so many of the screen's, 0 for fitted to the room.</summary>
    public float Zoom { get; private set; }

    internal float RotationRadians { get; private set; }

    // Keep the HDR comparison divider vertical while its two panes are in use.
    private float ImageAngle => HdrInspectorOpen && Inspector.SplitCompare ? 0.0f : RotationRadians;

    /// <summary>Told when Escape is pressed or the picture is double clicked out of.</summary>
    public Action? OnClose { get; set; }

    /// <summary>Told whenever the zoom moves, for a line saying how far.</summary>
    public Action? OnZoomed { get; set; }

    /// <summary>
    /// Whether the arrow keys walk to the next or the previous picture rather than look round this one, a picture viewer's
    /// keys (Hex Photos): Left, Right, Page Up and Page Down a picture at a time and Home and End to the first and the
    /// last, told to <see cref="OnWalk"/>, with Control the arrows looking round as they do otherwise, and a double click
    /// going between fitted and a pixel a pixel. Off, Dawn's tab.
    /// </summary>
    public bool ArrowsWalk { get; set; }

    /// <summary>Told of a walk when <see cref="ArrowsWalk"/> is on: -1 or 1 a picture, <see cref="int.MinValue"/> to the first, <see cref="int.MaxValue"/> to the last.</summary>
    public Action<int>? OnWalk { get; set; }

    /// <summary>Whether the picture is being dragged round, for an animation to hold still meanwhile.</summary>
    public bool Dragging => grabbed is not null || draggingSplit;

    /// <summary>Asked first of every key, true when it took it and the view does nothing with it (a viewer's own keys).</summary>
    public Func<UIKeyPress, bool>? KeyFirst { get; set; }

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
        var (sin, cos) = MathF.SinCos(ImageAngle);
        float across = (MathF.Abs(cos) * texture.Width + MathF.Abs(sin) * texture.Height) * PictureScale;
        float up = (MathF.Abs(sin) * texture.Width + MathF.Abs(cos) * texture.Height) * PictureScale;
        Vector2 room = RoomPixels;
        Zoom = Math.Clamp(MathF.Max(room.X / across, room.Y / up), LEAST, MOST);
        offset = Vector2.Zero;
        OnZoomed?.Invoke();
    }

    /// <summary>
    /// How much bigger than its texture the picture is, for a texture that is a fitted first look at a bigger picture: the
    /// zoom said and the fit worked out in the picture's own pixels, so the full one coming in after changes nothing seen.
    /// </summary>
    public float PictureScale { get; set; } = 1.0f;

    private float PixelsPerUnit => Module?.UnitScale ?? 1.0f;
    private Vector2 RoomPixels => Bounds.Size * PixelsPerUnit;

    // Where its middle is from the room's, moved by dragging, and where the pointer was as the drag went on
    private Vector2 offset;
    private Vector2? grabbed;
    private bool draggingSplit;
    private string? imagePath;

    // Preview texture generated from Inspector.Source on demand; replaced textures are queued for render-thread disposal.
    private Texture? hdrPreviewTexture;
    private byte[]? hdrPreviewBytes;
    private int renderedRevision = -1;
    private readonly List<(Texture Texture, int Frames)> retiredPreviewTextures = [];
    private Action<float>? previewUploadHook;
    private bool previewUploadPending;
    private bool detached;

    protected override void OnParentChanged()
    {
        detached = Parent is null;
        if (detached && previewUploadHook is not null)
        {
            previewUploadPending = false;
            if (hdrPreviewTexture is { IsValid: true } current)
            {
                retiredPreviewTextures.Add((current, 4));
                hdrPreviewTexture = null;
            }
            GameEngine.Instance?.WindowManager?.RequestExclusive();
        }
    }

    // Cached interactive rects computed during Paint for crisp hit testing without extra child widgets.
    private UIRect togglePillRect;
    private UIRect evMinusRect;
    private UIRect evResetRect;
    private UIRect evPlusRect;
    private UIRect falseColorRect;
    private UIRect zebrasRect;
    private UIRect splitToggleRect;
    private UIRect lastImageRect;

    /// <summary>Loads an .hdr or .exr asset from disk into the HDR inspector and opens the inspector bar.</summary>
    public bool LoadHdrFile(string path)
    {
        imagePath = path;
        if (!HexHdrInspector.TryLoadFile(path, out HdrImageBuffer buffer, out _))
            return false;

        LoadHdrBuffer(buffer);
        return true;
    }

    /// <summary>
    /// Whether the HDR controls (the pill and its inspector bar) are there: only for a picture beyond SDR sRGB 8-bit as the
    /// inspector classifies it, an HDR asset (.hdr, .exr), colours outside sRGB, or light brighter than SDR white. An 8-bit
    /// picture (every one Hex Photos and the picture tab decode through WIC or stb) has none: the pill offered an
    /// inspector there with nothing to inspect.
    /// </summary>
    public static bool ShowsHdrControls(HdrImageBuffer? source) =>
        source is { Width: > 0, Height: > 0 } hdr && (hdr.IsHdrAsset || hdr.Gamut != HdrGamutClass.Srgb || hdr.PeakFactor > 1.0f);

    /// <summary>Whether this view's picture has the HDR controls, see <see cref="ShowsHdrControls"/>.</summary>
    public bool HdrControlsShown => ShowsHdrControls(Inspector.Source);

    /// <summary>Attaches a decoded linear float buffer to the inspector and activates the inspector bar for HDR assets.</summary>
    public void LoadHdrBuffer(in HdrImageBuffer buffer)
    {
        Inspector.SetSource(buffer);
        if (buffer.IsHdrAsset)
            HdrInspectorOpen = true;
        SchedulePreviewUpload();
    }

    /// <summary>The active texture drawn by the view: HDR inspector preview when an HDR buffer is loaded, else <see cref="Picture"/>.</summary>
    private Texture? ActiveTexture => hdrPreviewTexture is { IsValid: true } preview ? preview : Picture;

    /// <summary>How big it's drawn now, the fitted size worked out for the room it has, never bigger than itself.</summary>
    public new float Shown
    {
        get
        {
            if (Zoom > 0.0f || Bounds.IsEmpty)
                return Zoom > 0.0f ? Zoom : 1.0f;

            if (ActiveTexture is { Width: > 0, Height: > 0 } texture)
                return FitScale(texture.Width * PictureScale, texture.Height * PictureScale);

            if (Inspector.Source is { Width: > 0, Height: > 0 } src)
                return FitScale(src.Width, src.Height);

            return 1.0f;
        }
    }

    /// <summary>
    /// Zoomed by a factor from how it's drawn now, round a point of the room (the middle of what's in sight when none),
    /// what's under that point staying under it. It zoomed round the picture's own middle, so a part dragged into sight
    /// went off to one side with every step.
    /// </summary>
    public void ZoomBy(float factor, Vector2? around = null)
    {
        float was = Shown;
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

    protected override bool HitTestVisible => true;

    protected override bool Focusable => true;

    protected override bool TakesRawKeys => true;

    protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

    // The room it was last laid out in, its fitted zoom said again when that changes (first of all as it comes up)
    private Vector2 laid;

    protected override void Arrange(UIRect content)
    {
        base.Arrange(content);
        Vector2 size = RoomPixels;
        if (size == laid)
            return;
        laid = size;
        OnZoomed?.Invoke();
    }

    protected override void Update(float dt)
    {
        // Walked on to an SDR picture: its inspector closes, the controls went with the HDR one
        if (HdrInspectorOpen && !HdrControlsShown)
            HdrInspectorOpen = false;

        if (Inspector.Source is not null)
        {
            if (HdrInspectorOpen && Inspector.AdvanceZebraAnimation(dt))
            {
                SchedulePreviewUpload();
                GameEngine.Instance?.WindowManager?.RequestSmooth();
            }
            else if (renderedRevision != Inspector.Revision)
            {
                SchedulePreviewUpload();
            }
        }
    }

    private float FitScale(float width, float height)
    {
        var (sin, cos) = MathF.SinCos(ImageAngle);
        float across = MathF.Abs(cos) * width + MathF.Abs(sin) * height;
        float up = MathF.Abs(sin) * width + MathF.Abs(cos) * height;
        Vector2 room = RoomPixels;
        return MathF.Min(1.0f, MathF.Min(room.X / across, room.Y / up));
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
        ZoomBy(Horizon.Input.PreciseScroll.PinchFactor(amount), pointer is { } at && Bounds.Contains(at) ? at : null);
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
        long now = System.Diagnostics.Stopwatch.GetTimestamp();
        if (ArrowsWalk && System.Diagnostics.Stopwatch.GetElapsedTime(lastDown, now).TotalSeconds < DOUBLE_CLICK && Vector2.Distance(point, lastDownAt) < 6.0f)
        {
            lastDown = 0;
            OnSmartMagnify();
            return;
        }
        lastDown = now;
        lastDownAt = point;

        grabbed = point;
    }

    private const double DOUBLE_CLICK = 0.4;
    private long lastDown;
    private Vector2 lastDownAt;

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
        SchedulePreviewUpload();
    }

    private void SchedulePreviewUpload()
    {
        if (Inspector.Source is not { Width: > 0, Height: > 0 } src)
            return;

        hdrPreviewBytes = Inspector.RenderPreviewRgba8(src, hdrPreviewBytes);
        renderedRevision = Inspector.Revision;

        var window = GameEngine.Instance?.WindowManager;
        if (window?.Graphics is null)
            return;

        if (previewUploadHook is null)
        {
            previewUploadHook = _ => ProcessPreviewGpuQueue();
            window.Exclusive += previewUploadHook;
        }

        previewUploadPending = true;
        window.RequestExclusive();
    }

    // Runs exclusively on the render thread so GPU texture creation and retirement follow Horizon threading invariants.
    private void ProcessPreviewGpuQueue()
    {
        if (previewUploadPending && Inspector.Source is { Width: > 0, Height: > 0 } src && hdrPreviewBytes is { Length: > 0 } pixels)
        {
            previewUploadPending = false;
            bool smooth = src.Width > 512 || src.Height > 512;
            TextureDefinition def = smooth ? TextureDefinition.RgbaUnsignedByte : TextureDefinition.RgbaUnsignedByteNearest;
            Texture next = Texture.FromPixels((uint)src.Width, (uint)src.Height, pixels, def);
            if (next.IsValid)
            {
                if (hdrPreviewTexture is { IsValid: true } old)
                    retiredPreviewTextures.Add((old, 4));
                hdrPreviewTexture = next;
            }
        }

        for (int i = retiredPreviewTextures.Count - 1; i >= 0; i--)
        {
            var (tex, frames) = retiredPreviewTextures[i];
            if (frames > 0)
            {
                retiredPreviewTextures[i] = (tex, frames - 1);
                continue;
            }

            tex.Dispose();
            retiredPreviewTextures.RemoveAt(i);
        }

        if (retiredPreviewTextures.Count > 0)
        {
            GameEngine.Instance?.WindowManager?.RequestExclusive();
        }
        else if (detached && previewUploadHook is not null && GameEngine.Instance?.WindowManager is { } window)
        {
            window.Exclusive -= previewUploadHook;
            previewUploadHook = null;
        }
    }

    protected override void Paint(UIDrawList list)
    {
        Texture? picture = ActiveTexture;
        lastImageRect = default;
        togglePillRect = default;
        evMinusRect = evResetRect = evPlusRect = falseColorRect = zebrasRect = splitToggleRect = default;

        if (picture is not { IsValid: true })
            return;

        float shown = Shown * PictureScale;
        Vector2 size = new Vector2(picture.Width, picture.Height) * (shown / PixelsPerUnit);
        UIRect imageRect = UIRect.FromCenter(Bounds.Center + offset, size);
        float angle = ImageAngle;
        if (shown == 1.0f)
        {
            // At actual size, center on the pixel grid even when the room and image have different parity.
            Vector2 orientedSize = MathF.Abs(angle) == MathF.PI / 2.0f ? new Vector2(size.Y, size.X) : size;
            Vector2 corner = imageRect.Center - orientedSize * 0.5f;
            Vector2 shift = list.OnScreenPixel(corner) - corner;
            imageRect = new UIRect(imageRect.Min + shift, imageRect.Max + shift);
        }
        lastImageRect = imageRect;

        list.PushClip(Bounds);
        list.RotatedImage(picture, imageRect, angle, Vector4.One);

        if (Bounds.Width >= 180.0f && Bounds.Height >= 100.0f && HdrControlsShown)
        {
            if (HdrInspectorOpen && Inspector.SplitCompare)
                PaintSplitWipeHandle(list, imageRect);

            PaintInspectorTogglePill(list);

            if (HdrInspectorOpen)
            {
                PaintInspectorToolbar(list);
                PaintHoverProbePill(list, imageRect, (int)picture.Width, (int)picture.Height);
            }
        }

        list.PopClip();
    }

    private void PaintInspectorTogglePill(UIDrawList list)
    {
        UISkin skin = list.Skin;
        string label = DisplayHeadroomLabel ?? "HDR Inspect";
        float textW = skin.Font.Measure(label, PILL_TEXT_SCALE, markup: false).X;
        float width = textW + 20.0f;
        float right = Bounds.Max.X - PILL_MARGIN;
        float top = Bounds.Max.Y - PILL_MARGIN;
        togglePillRect = new UIRect(new Vector2(right - width, top - PILL_HEIGHT), new Vector2(right, top));

        bool active = HdrInspectorOpen;
        Vector4 fill = active
            ? skin.AccentColor with { W = 0.88f }
            : skin.Palette.Raised with { W = 0.72f };
        Vector4 outline = active
            ? new Vector4(1.0f, 1.0f, 1.0f, 0.35f)
            : skin.BorderColor;
        Vector4 textColor = active
            ? new Vector4(1.0f, 1.0f, 1.0f, 1.0f)
            : skin.TextColor with { W = 0.88f };

        PaintGlassPill(list, togglePillRect, fill, outline);
        DrawCenteredText(list, togglePillRect, label, PILL_TEXT_SCALE, textColor);
    }

    private void PaintInspectorToolbar(UIDrawList list)
    {
        UISkin skin = list.Skin;
        float top = Bounds.Max.Y - PILL_MARGIN;
        float bottom = top - PILL_HEIGHT;
        float x = Bounds.Min.X + PILL_MARGIN;
        float maxRight = togglePillRect.Min.X - 8.0f;

        if (maxRight - x < 180.0f)
            return;

        string evLabel = string.Create(CultureInfo.InvariantCulture, $"{(Inspector.ExposureEv >= 0.0f ? "+" : string.Empty)}{Inspector.ExposureEv:0.00} EV");
        float evTextW = MathF.Max(66.0f, skin.Font.Measure(evLabel, PILL_TEXT_SCALE, markup: false).X + 12.0f);

        evMinusRect = new UIRect(new Vector2(x, bottom), new Vector2(x + 24.0f, top));
        x = evMinusRect.Max.X + 2.0f;
        evResetRect = new UIRect(new Vector2(x, bottom), new Vector2(x + evTextW, top));
        x = evResetRect.Max.X + 2.0f;
        evPlusRect = new UIRect(new Vector2(x, bottom), new Vector2(x + 24.0f, top));
        x = evPlusRect.Max.X + 8.0f;

        float fcW = skin.Font.Measure("False Color", PILL_TEXT_SCALE, markup: false).X + 16.0f;
        if (x + fcW <= maxRight)
        {
            falseColorRect = new UIRect(new Vector2(x, bottom), new Vector2(x + fcW, top));
            x = falseColorRect.Max.X + 6.0f;
        }

        float zbW = skin.Font.Measure("Zebras", PILL_TEXT_SCALE, markup: false).X + 16.0f;
        if (x + zbW <= maxRight)
        {
            zebrasRect = new UIRect(new Vector2(x, bottom), new Vector2(x + zbW, top));
            x = zebrasRect.Max.X + 6.0f;
        }

        float spW = skin.Font.Measure("SDR | HDR", PILL_TEXT_SCALE, markup: false).X + 16.0f;
        if (x + spW <= maxRight)
        {
            splitToggleRect = new UIRect(new Vector2(x, bottom), new Vector2(x + spW, top));
            x = splitToggleRect.Max.X + 8.0f;
        }

        Vector4 pillFill = skin.Palette.Raised with { W = 0.78f };
        Vector4 activeFill = skin.AccentColor with { W = 0.85f };
        Vector4 outline = skin.BorderColor;
        Vector4 textColor = skin.TextColor;
        Vector4 activeText = Vector4.One;

        PaintGlassPill(list, evMinusRect, pillFill, outline);
        DrawCenteredText(list, evMinusRect, "−", PILL_TEXT_SCALE, textColor);

        PaintGlassPill(list, evResetRect, pillFill, outline);
        DrawCenteredText(list, evResetRect, evLabel, PILL_TEXT_SCALE, textColor);

        PaintGlassPill(list, evPlusRect, pillFill, outline);
        DrawCenteredText(list, evPlusRect, "+", PILL_TEXT_SCALE, textColor);

        if (!falseColorRect.IsEmpty)
        {
            PaintGlassPill(list, falseColorRect, Inspector.FalseColor ? activeFill : pillFill, outline);
            DrawCenteredText(list, falseColorRect, "False Color", PILL_TEXT_SCALE, Inspector.FalseColor ? activeText : textColor);
        }

        if (!zebrasRect.IsEmpty)
        {
            PaintGlassPill(list, zebrasRect, Inspector.OutOfGamutZebras ? activeFill : pillFill, outline);
            DrawCenteredText(list, zebrasRect, "Zebras", PILL_TEXT_SCALE, Inspector.OutOfGamutZebras ? activeText : textColor);
        }

        if (!splitToggleRect.IsEmpty)
        {
            PaintGlassPill(list, splitToggleRect, Inspector.SplitCompare ? activeFill : pillFill, outline);
            DrawCenteredText(list, splitToggleRect, "SDR | HDR", PILL_TEXT_SCALE, Inspector.SplitCompare ? activeText : textColor);
        }

        if (Inspector.Source is { Width: > 0 } src)
        {
            string badge = string.Create(
                CultureInfo.InvariantCulture,
                $"Peak {src.PeakFactor:0.0}× ({(src.PeakStops >= 0.0f ? "+" : string.Empty)}{src.PeakStops:0.0} EV) · {HexHdrInspector.GamutLabel(src.Gamut)}");
            float badgeW = skin.Font.Measure(badge, PILL_TEXT_SCALE, markup: false).X + 16.0f;
            if (x + badgeW <= maxRight)
            {
                var badgeRect = new UIRect(new Vector2(x, bottom), new Vector2(x + badgeW, top));
                PaintGlassPill(list, badgeRect, skin.Palette.Raised with { W = 0.62f }, outline);
                DrawCenteredText(list, badgeRect, badge, PILL_TEXT_SCALE, skin.DimTextColor);
            }
        }
    }

    private void PaintSplitWipeHandle(UIDrawList list, UIRect imageRect)
    {
        float splitX = imageRect.Min.X + imageRect.Width * Inspector.SplitRatio;
        UIRect clamped = imageRect.Intersect(Bounds);
        if (clamped.IsEmpty)
            return;

        // Vertical hairline divider with subtle dark halo for legibility on bright HDR highlights
        list.Rect(new UIRect(new Vector2(splitX - 2.0f, clamped.Min.Y), new Vector2(splitX + 2.0f, clamped.Max.Y)), new Vector4(0.0f, 0.0f, 0.0f, 0.35f));
        list.Rect(new UIRect(new Vector2(splitX - 0.75f, clamped.Min.Y), new Vector2(splitX + 0.75f, clamped.Max.Y)), new Vector4(1.0f, 1.0f, 1.0f, 0.88f));

        // Center draggable frosted handle pill
        var handle = UIRect.FromCenter(new Vector2(splitX, clamped.Center.Y), new Vector2(18.0f, 36.0f));
        PaintGlassPill(list, handle, new Vector4(0.12f, 0.13f, 0.16f, 0.72f), new Vector4(1.0f, 1.0f, 1.0f, 0.45f));
        list.Rect(new UIRect(new Vector2(splitX - 2.5f, handle.Center.Y - 6.0f), new Vector2(splitX - 1.0f, handle.Center.Y + 6.0f)), new Vector4(1.0f, 1.0f, 1.0f, 0.75f));
        list.Rect(new UIRect(new Vector2(splitX + 1.0f, handle.Center.Y - 6.0f), new Vector2(splitX + 2.5f, handle.Center.Y + 6.0f)), new Vector4(1.0f, 1.0f, 1.0f, 0.75f));

        // Left "SDR 1.0×" and right "EDR {headroom:0.0}×" floating labels, falling back to concise "SDR"/"EDR"
        // when a compact image doesn't leave room for the headroom suffix inside the clipped image bounds.
        float labelTop = MathF.Min(clamped.Max.Y - 10.0f, Bounds.Max.Y - PILL_MARGIN - PILL_HEIGHT - 10.0f);
        float labelBottom = labelTop - 22.0f;
        if (labelBottom <= clamped.Min.Y + 24.0f)
            return;

        const string leftFull = "SDR 1.0×";
        const string leftCompact = "SDR";
        string rightFull = DisplayHeadroomLabel ?? string.Create(CultureInfo.InvariantCulture, $"EDR {Inspector.DisplayHeadroom:0.0}×");
        string rightCompact = DisplayHeadroomLabel ?? "EDR";

        float leftFullW = list.Skin.Font.Measure(leftFull, PILL_TEXT_SCALE, markup: false).X + 14.0f;
        float leftCompactW = list.Skin.Font.Measure(leftCompact, PILL_TEXT_SCALE, markup: false).X + 12.0f;
        float rightFullW = list.Skin.Font.Measure(rightFull, PILL_TEXT_SCALE, markup: false).X + 14.0f;
        float rightCompactW = list.Skin.Font.Measure(rightCompact, PILL_TEXT_SCALE, markup: false).X + 12.0f;

        if (TryFitHdrSplitBadge(clamped, splitX, rightSide: false, dividerGap: 8.0f, edgeInset: 4.0f,
                leftFull, leftFullW, leftCompact, leftCompactW, labelBottom, labelTop,
                out string leftLabel, out UIRect leftRect))
        {
            PaintGlassPill(list, leftRect, new Vector4(0.08f, 0.09f, 0.12f, 0.72f), new Vector4(1.0f, 1.0f, 1.0f, 0.24f));
            DrawCenteredText(list, leftRect, leftLabel, PILL_TEXT_SCALE, Vector4.One);
        }

        if (TryFitHdrSplitBadge(clamped, splitX, rightSide: true, dividerGap: 8.0f, edgeInset: 4.0f,
                rightFull, rightFullW, rightCompact, rightCompactW, labelBottom, labelTop,
                out string rightLabel, out UIRect rightRect))
        {
            PaintGlassPill(list, rightRect, new Vector4(0.08f, 0.09f, 0.12f, 0.72f), new Vector4(1.0f, 1.0f, 1.0f, 0.24f));
            DrawCenteredText(list, rightRect, rightLabel, PILL_TEXT_SCALE, Vector4.One);
        }
    }

    // One side's SDR/EDR badge, the full label or the short one, kept inside the clipped picture (DawnScene.Hdr's own,
    // for the view that came out of Dawn into the shell)
    private static bool TryFitHdrSplitBadge(UIRect clippedImage, float splitX, bool rightSide, float dividerGap, float edgeInset,
        string fullLabel, float fullWidth, string compactLabel, float compactWidth, float bottom, float top, out string label, out UIRect rect)
    {
        float minX = clippedImage.Min.X + edgeInset;
        float maxX = clippedImage.Max.X - edgeInset;
        float available = rightSide ? maxX - (splitX + dividerGap) : (splitX - dividerGap) - minX;
        label = string.Empty;
        rect = default;
        if (available <= 0.0f)
            return false;

        float width;
        if (fullWidth <= available)
            (label, width) = (fullLabel, fullWidth);
        else if (compactWidth <= available)
            (label, width) = (compactLabel, compactWidth);
        else
            return false;

        if (rightSide)
        {
            float x0 = splitX + dividerGap;
            rect = new UIRect(new Vector2(x0, bottom), new Vector2(MathF.Min(x0 + width, maxX), top));
        }
        else
        {
            float x1 = splitX - dividerGap;
            rect = new UIRect(new Vector2(MathF.Max(x1 - width, minX), bottom), new Vector2(x1, top));
        }
        return rect.Width > 0.0f;
    }

    private void PaintHoverProbePill(UIDrawList list, UIRect imageRect, int texWidth, int texHeight)
    {
        if (!IsHovered || Module is not { } module || texWidth <= 0 || texHeight <= 0 || imageRect.IsEmpty)
            return;

        Vector2 pointer = module.ToLocal(module.Compositor.Pointer.Position);
        if (ImageAngle != 0.0f)
            pointer = imageRect.Center + Vector2.Transform(pointer - imageRect.Center, Matrix3x2.CreateRotation(-ImageAngle));
        if (!imageRect.Contains(pointer))
            return;

        float u = (pointer.X - imageRect.Min.X) / imageRect.Width;
        float v = (imageRect.Max.Y - pointer.Y) / imageRect.Height; // UI Y points up, texture row 0 is top
        int px = Math.Clamp((int)MathF.Floor(u * texWidth), 0, texWidth - 1);
        int py = Math.Clamp((int)MathF.Floor(v * texHeight), 0, texHeight - 1);

        string telemetry;
        if (Inspector.Source is { Width: > 0, Height: > 0 } src)
        {
            int sx = Math.Clamp((int)MathF.Floor(u * src.Width), 0, src.Width - 1);
            int sy = Math.Clamp((int)MathF.Floor(v * src.Height), 0, src.Height - 1);
            HdrPixelProbe probe = Inspector.ProbePixel(src, sx, sy);
            telemetry = HexHdrInspector.FormatProbeTelemetry(probe);
        }
        else
        {
            telemetry = string.Create(
                CultureInfo.InvariantCulture,
                $"({px}, {py}) | {(Inspector.ExposureEv >= 0.0f ? "+" : string.Empty)}{Inspector.ExposureEv:0.00} EV | {Inspector.SdrWhiteNits:0} nits | sRGB");
        }

        UISkin skin = list.Skin;
        float pillW = MathF.Min(Bounds.Width - PILL_MARGIN * 2.0f, skin.Font.Measure(telemetry, PILL_TEXT_SCALE, markup: false).X + 24.0f);
        float bottom = Bounds.Min.Y + PILL_MARGIN;
        var pillRect = new UIRect(new Vector2(Bounds.Center.X - pillW * 0.5f, bottom), new Vector2(Bounds.Center.X + pillW * 0.5f, bottom + PILL_HEIGHT));

        PaintGlassPill(list, pillRect, skin.Palette.Raised with { W = 0.80f }, skin.BorderColor);
        DrawCenteredText(list, pillRect, telemetry, PILL_TEXT_SCALE, skin.TextColor);
    }

    private static void PaintGlassPill(UIDrawList list, UIRect rect, Vector4 fill, Vector4 outline)
    {
        float radius = rect.Height * 0.5f;
        list.Glass(rect, radius, blur: 14.0f, bend: 4.0f);
        list.RoundRect(rect, radius, fill);
        list.RoundOutline(rect, radius, 1.0f, outline);
    }

    private static void DrawCenteredText(UIDrawList list, UIRect rect, string text, float scale, Vector4 color)
    {
        Vector2 measured = list.Skin.Font.Measure(text, scale, markup: false);
        var pos = new Vector2(rect.Center.X - measured.X * 0.5f, rect.Center.Y + measured.Y * 0.5f);
        list.Text(text, pos, scale, color, markup: false);
    }
}
