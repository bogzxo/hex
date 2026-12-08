using System.Diagnostics.CodeAnalysis;
using System.Numerics;

using Horizon.Engine;
using Horizon.Graphics;
using Horizon.Input;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>
/// A picture to look at closely, the whole of it fitted at first (a small one at its own size) and zoomed by the wheel
/// round the pointer, by + and - and their buttons round the middle of what's in sight, 0 back to fitted and 1 to one pixel a pixel, dragged to see another
/// part of it, Escape asking for it to be closed. For the pictures in the agents' chat seen full screen and HDR/EXR asset inspection.
/// </summary>
internal sealed partial class HexPictureView : UIComponent
{
    // The most and least it's zoomed, and by how much a step
    private const float MOST = 32.0f, LEAST = 0.05f, STEP = 1.25f;
    private const float SPLIT_HIT_HALF_WIDTH = 12.0f;
    private const float PILL_HEIGHT = 26.0f;
    private const float PILL_MARGIN = 12.0f;
    private const float PILL_TEXT_SCALE = 0.125f;
    private const double DOUBLE_CLICK = 0.4;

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
            {
                if (!LoadHdrFile(value))
                    ResetHdrInspector();
            }
            else
            {
                ResetHdrInspector();
            }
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
    private Vector2 laid;
    private long lastDown;
    private Vector2 lastDownAt;

    // Synchronizes HDR preview double-buffers, active GPU textures, and render-thread retirement across sim/render threads.
    private struct PreviewSlot
    {
        public Texture? Texture;
        public byte[]? Pending;
        public byte[]? Spare;

        public void Recycle(ref byte[]? buffer)
        {
            if (buffer is null)
                return;
            if (Spare is null || buffer.Length > Spare.Length)
                Spare = buffer;
            buffer = null;
        }

        public byte[]? TakeScratch(int neededBytes)
        {
            if (Spare is { Length: int sl } && sl == neededBytes)
            {
                byte[] buf = Spare;
                Spare = null;
                return buf;
            }
            if (Pending is { Length: int pl } && pl == neededBytes)
            {
                byte[] buf = Pending;
                Pending = null;
                return buf;
            }
            return null;
        }

        public byte[]? TakePending()
        {
            byte[]? buf = Pending;
            Pending = null;
            return buf;
        }

        public void ClearPending() => Recycle(ref Pending);
    }

    private readonly Lock previewLock = new();
    private PreviewSlot hdrSlot;
    private PreviewSlot sdrSlot;
    private int pendingWidth;
    private int pendingHeight;
    private bool pendingSplitPair;
    private int renderedRevision = -1;
    private int renderedVisualRevision = -1;
    private bool renderedSplitPair;
    private readonly List<(Texture Texture, int Frames)> retiredPreviewTextures = [];
    private Action<float>? previewUploadHook;
    private bool previewUploadPending;
    private bool detached;
    private bool wasAttached;

    protected override void OnModuleChanged(UIModule? previous)
    {
        base.OnModuleChanged(previous);
        if (Module is null)
        {
            ClearHdrPreview(detaching: true);
            return;
        }

        lock (previewLock)
            detached = false;
        wasAttached = true;

        if (Inspector.Source is { Width: > 0, Height: > 0 } && !HasCurrentPreview())
            SchedulePreviewUpload();
    }

    protected override void OnParentChanged()
    {
        if (Parent is null)
        {
            ClearHdrPreview(detaching: true);
            return;
        }

        lock (previewLock)
            detached = false;
        if (Module is not null)
            wasAttached = true;

        if (Inspector.Source is { Width: > 0, Height: > 0 } && !HasCurrentPreview())
            SchedulePreviewUpload();
    }

    /// <summary>Retires HDR preview GPU resources and detaches the render-thread hook.</summary>
    public void Dispose() => ClearHdrPreview(detaching: true);

    private void ResetHdrInspector()
    {
        Inspector.SetSource(null);
        HdrInspectorOpen = false;
        ClearHdrPreview();
    }

    private bool HasCurrentPreview()
    {
        bool splitPair = HdrInspectorOpen && Inspector.SplitCompare;
        lock (previewLock)
        {
            if (hdrSlot.Texture is not { IsValid: true })
                return false;
            if (splitPair && sdrSlot.Texture is not { IsValid: true })
                return false;
            return splitPair
                ? renderedSplitPair && renderedVisualRevision == Inspector.VisualRevision
                : !renderedSplitPair && renderedRevision == Inspector.Revision;
        }
    }

    private bool RetireLocked(ref Texture? tex)
    {
        if (tex is not { IsValid: true } current)
        {
            tex = null;
            return false;
        }
        retiredPreviewTextures.Add((current, 4));
        tex = null;
        return true;
    }

    private void ClearHdrPreview(bool detaching = false)
    {
        bool needExclusive;
        Action<float>? hookToRemove = null;
        var window = GameEngine.Instance?.WindowManager;

        lock (previewLock)
        {
            if (detaching)
                detached = true;
            previewUploadPending = false;
            hdrSlot.ClearPending();
            sdrSlot.ClearPending();
            renderedRevision = -1;
            renderedVisualRevision = -1;
            renderedSplitPair = false;

            needExclusive = RetireLocked(ref hdrSlot.Texture) | RetireLocked(ref sdrSlot.Texture);
            if (retiredPreviewTextures.Count > 0)
                needExclusive = true;
            else if (detaching && previewUploadHook is not null)
            {
                hookToRemove = previewUploadHook;
                previewUploadHook = null;
            }
        }

        if (hookToRemove is not null && window is not null)
            window.Exclusive -= hookToRemove;
        if (needExclusive)
            window?.RequestExclusive();
    }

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
    private Texture? ActiveTexture
    {
        get
        {
            if (Inspector.Source is null)
                return Picture;
            lock (previewLock)
                return hdrSlot.Texture is { IsValid: true } preview ? preview : Picture;
        }
    }

    private bool TryGetSplitTextures([NotNullWhen(true)] out Texture? sdrTexture, [NotNullWhen(true)] out Texture? hdrTexture)
    {
        lock (previewLock)
        {
            if (sdrSlot.Texture is { IsValid: true } sdr && hdrSlot.Texture is { IsValid: true } hdr)
            {
                sdrTexture = sdr;
                hdrTexture = hdr;
                return true;
            }
        }
        sdrTexture = null;
        hdrTexture = null;
        return false;
    }

    protected override bool HitTestVisible => true;
    protected override bool Focusable => true;
    protected override bool TakesRawKeys => true;
    protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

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
        if (Module is not null)
        {
            wasAttached = true;
        }
        else if (wasAttached)
        {
            ClearHdrPreview(detaching: true);
            return;
        }

        // Walked on to an SDR picture: its inspector closes, the controls went with the HDR one
        if (HdrInspectorOpen && !HdrControlsShown)
            HdrInspectorOpen = false;

        if (Inspector.Source is null)
        {
            ClearHdrPreview();
            return;
        }

        bool splitPair = HdrInspectorOpen && Inspector.SplitCompare;
        if (HdrInspectorOpen && Inspector.AdvanceZebraAnimation(dt))
        {
            SchedulePreviewUpload();
            GameEngine.Instance?.WindowManager?.RequestSmooth();
        }
        else if (splitPair
            ? (!renderedSplitPair || renderedVisualRevision != Inspector.VisualRevision)
            : (renderedSplitPair || renderedRevision != Inspector.Revision))
        {
            SchedulePreviewUpload();
        }
    }

    private void SchedulePreviewUpload()
    {
        if (Inspector.Source is not { Width: > 0, Height: > 0 } src)
            return;
        if (Module is not null)
            wasAttached = true;

        bool splitPair = HdrInspectorOpen && Inspector.SplitCompare;
        int neededBytes = src.Width * src.Height * 4;
        byte[]? scratchHdr, scratchSdr = null;

        lock (previewLock)
        {
            if (detached || (wasAttached && Module is null))
                return;
            scratchHdr = hdrSlot.TakeScratch(neededBytes);
            if (splitPair)
                scratchSdr = sdrSlot.TakeScratch(neededBytes);
        }

        byte[]? hdrBytes = Inspector.RenderPreviewRgba8Core(src, scratchHdr, allowSplit: !splitPair, forceSdrClamp: false);
        byte[]? sdrBytes = splitPair
            ? Inspector.RenderPreviewRgba8Core(src, scratchSdr, allowSplit: false, forceSdrClamp: true)
            : null;

        var window = GameEngine.Instance?.WindowManager;
        Action<float>? hookToAdd = null;

        lock (previewLock)
        {
            if (detached || (wasAttached && Module is null))
            {
                hdrSlot.Recycle(ref hdrBytes);
                sdrSlot.Recycle(ref sdrBytes);
                return;
            }

            hdrSlot.ClearPending();
            hdrSlot.Pending = hdrBytes;
            sdrSlot.ClearPending();
            sdrSlot.Pending = sdrBytes;
            pendingWidth = src.Width;
            pendingHeight = src.Height;
            pendingSplitPair = splitPair;
            renderedRevision = Inspector.Revision;
            renderedVisualRevision = Inspector.VisualRevision;
            renderedSplitPair = splitPair;

            if (window?.Graphics is null)
                return;

            previewUploadPending = true;
            if (previewUploadHook is null)
            {
                hookToAdd = _ => ProcessPreviewGpuQueue();
                previewUploadHook = hookToAdd;
            }
        }

        if (hookToAdd is not null)
            window!.Exclusive += hookToAdd;
        window?.RequestExclusive();
    }

    // Runs exclusively on the render thread so GPU texture creation and retirement follow Horizon threading invariants.
    private void ProcessPreviewGpuQueue()
    {
        byte[]? hdrPixels = null, sdrPixels = null;
        int w = 0, h = 0;
        bool splitPair = false, isDetached;

        lock (previewLock)
        {
            isDetached = detached || (wasAttached && Module is null);
            if (isDetached)
            {
                detached = true;
                previewUploadPending = false;
                hdrSlot.ClearPending();
                sdrSlot.ClearPending();
                RetireLocked(ref hdrSlot.Texture);
                RetireLocked(ref sdrSlot.Texture);
            }
            else if (previewUploadPending && hdrSlot.Pending is { Length: > 0 })
            {
                hdrPixels = hdrSlot.TakePending();
                sdrPixels = sdrSlot.TakePending();
                w = pendingWidth;
                h = pendingHeight;
                splitPair = pendingSplitPair;
                previewUploadPending = false;
            }
        }

        bool uploaded = false;
        if (!isDetached && hdrPixels is not null && w > 0 && h > 0)
        {
            TextureDefinition def = (w > 512 || h > 512) ? TextureDefinition.RgbaUnsignedByte : TextureDefinition.RgbaUnsignedByteNearest;
            Texture nextHdr = Texture.FromPixels((uint)w, (uint)h, hdrPixels, def);
            Texture? nextSdr = splitPair && sdrPixels is { Length: > 0 } ? Texture.FromPixels((uint)w, (uint)h, sdrPixels, def) : null;

            lock (previewLock)
            {
                hdrSlot.Recycle(ref hdrPixels);
                sdrSlot.Recycle(ref sdrPixels);

                if (detached || (wasAttached && Module is null) || Inspector.Source is null)
                {
                    if (nextHdr.IsValid) nextHdr.Dispose();
                    if (nextSdr is { IsValid: true } sdrToDispose) sdrToDispose.Dispose();
                }
                else
                {
                    if (nextHdr.IsValid)
                    {
                        RetireLocked(ref hdrSlot.Texture);
                        hdrSlot.Texture = nextHdr;
                        uploaded = true;
                    }

                    if (splitPair && nextSdr is { IsValid: true } validSdr)
                    {
                        RetireLocked(ref sdrSlot.Texture);
                        sdrSlot.Texture = validSdr;
                        uploaded = true;
                    }
                    else if (!splitPair)
                    {
                        RetireLocked(ref sdrSlot.Texture);
                    }
                }
            }
        }

        bool hasRetired;
        Action<float>? hookToRemove = null;
        lock (previewLock)
        {
            for (int i = retiredPreviewTextures.Count - 1; i >= 0; i--)
            {
                var (tex, frames) = retiredPreviewTextures[i];
                if (frames > 0) { retiredPreviewTextures[i] = (tex, frames - 1); continue; }
                tex.Dispose();
                retiredPreviewTextures.RemoveAt(i);
            }

            hasRetired = retiredPreviewTextures.Count > 0;
            if (!hasRetired && (detached || (wasAttached && Module is null)) && previewUploadHook is not null)
            {
                hookToRemove = previewUploadHook;
                previewUploadHook = null;
            }
        }

        var window = GameEngine.Instance?.WindowManager;
        if (uploaded) window?.Wake();
        if (hasRetired) window?.RequestExclusive();
        if (hookToRemove is not null && window is not null) window.Exclusive -= hookToRemove;
    }
}
