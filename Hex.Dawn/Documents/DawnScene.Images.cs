using System.Numerics;

using Hex.Core.Photos;

using Horizon.Graphics;

namespace Hex.Dawn;

// Pictures, a .png or a .jpg opened from the explorer shown as the picture it is in a tab of its own, where it used to be
// asked about as a file of nothing but bytes and opened as nonsense. Fitted to the view, a small one (pixel art, a sprite)
// made bigger by whole steps so its pixels stay sharp, a big one made smaller and smoothed. Its size, its pixels and how
// big it's drawn in the corner. The tab is the picture's to look at, it's never saved.
internal sealed partial class DawnScene
{
    // The kinds of picture the engine reads (stb_image), by the end of their name
    private static readonly HashSet<string> PictureKinds = new(StringComparer.OrdinalIgnoreCase) { ".png", ".jpg", ".jpeg", ".bmp", ".tga", ".gif" };

    // Bigger than this either way and a picture is drawn smoothed, it's going to be shrunk to fit and nearest would shimmer
    private const int SMOOTH_FROM = 512;

    private Panel imageView = null!;
    // The picture itself, the same viewer the agents' pictures are seen full screen in: the wheel zooms round the pointer,
    // a drag looks round, + - 0 and 1 and the arrows do the same from the keyboard (HexPictureView)
    private HexPictureView imagePicture = null!;
    private Label imageInfo = null!;

    /// <summary>Whether a file is one of the pictures (standard or HDR/EXR) that's shown rather than opened as text.</summary>
    internal static bool IsPicture(string path) =>
        PictureKinds.Contains(Path.GetExtension(path)) || HexHdrInspector.IsHdrExtension(path);

    // Pictures asked for before there was a GPU to put them on (Hex started with one to open), opened once there is
    private readonly List<string> picturesWaiting = [];

    // Pictures whose tabs were closed, freed on the thread that draws a few frames later, frames are drawn from the last
    // two snapshots and one of them can still have the picture in it
    private readonly List<(Texture Picture, int Frames)> picturesToFree = [];
    private const int FREE_AFTER_FRAMES = 4;

    private void BuildImageView()
    {
        imageView = layout.Get<Panel>("image_view");
        imageInfo = layout.Get<Label>("image_info");

        // Under the line that says how big it is, which is taken out and put back over it
        imagePicture = imageView.Add(new HexPictureView { Fill = UIFill.Both, Padding = new UIEdges(24.0f) });
        imageView.Remove(imageInfo);
        imageView.Add(imageInfo);
        documentClosed += FreePicture;
        Engine.WindowManager.Exclusive += picturesFreed = _ => FreeClosedPictures();
    }

    /// <summary>
    /// A closed picture's texture let go of when no other tab shows it, a big one is hundreds of megabytes and it stayed
    /// for as long as Hex did. Only the thread that draws may free it, so it's asked for there.
    /// </summary>
    private void FreePicture(HexDocument closed)
    {
        if (closed.Picture is not { } picture || documents.Any(open => ReferenceEquals(open.Picture, picture)))
            return;

        if (ReferenceEquals(imagePicture.Picture, picture))
            imagePicture.Picture = null;
        closed.Picture = null;
        lock (picturesToFree)
            picturesToFree.Add((picture, FREE_AFTER_FRAMES));
        Engine.WindowManager.RequestExclusive();
    }

    private void FreeClosedPictures()
    {
        lock (picturesToFree)
        {
            for (int i = picturesToFree.Count - 1; i >= 0; i--)
            {
                var (picture, frames) = picturesToFree[i];
                if (frames > 0)
                {
                    picturesToFree[i] = (picture, frames - 1);
                    continue;
                }

                picture.Dispose();
                picturesToFree.RemoveAt(i);
            }

            if (picturesToFree.Count > 0)
                Engine.WindowManager.RequestExclusive();
        }
    }

    /// <summary>Opens a picture (SDR or .hdr/.exr) in a tab of its own, or shows the one it has open already. False when it couldn't be read.</summary>
    private bool OpenPicture(string path)
    {
        if (HexHdrInspector.IsHdrExtension(path))
            return OpenHdrPicture(path);

        // Too early, there's nowhere to put a picture before the GPU is made, so it waits for it
        if (Engine.WindowManager.Graphics is not { } graphics)
        {
            picturesWaiting.Add(path);
            return true;
        }

        int maxSide = (int)Math.Min(graphics.MaxTextureSize, 16384u);
        if (!PhotoDecoder.TryDecode(path, PhotoFit.Whole(maxSide), out PhotoDecoded? decoded, out string? problem) || decoded is null)
        {
            Say(Said("images.not_read", ("name", Path.GetFileName(path))), error: true, details: problem);
            return false;
        }

        bool smooth = decoded.Pixels.Width > SMOOTH_FROM || decoded.Pixels.Height > SMOOTH_FROM;
        TextureDefinition definition = smooth ? TextureDefinition.RgbaUnsignedBytePicture : TextureDefinition.RgbaUnsignedByteNearest;
        Texture picture = Texture.FromPixels((uint)decoded.Pixels.Width, (uint)decoded.Pixels.Height, decoded.Pixels.Rgba, definition);
        if (!picture.IsValid)
        {
            Say(Said("images.not_read", ("name", Path.GetFileName(path))), error: true);
            return false;
        }

        // The empty layout Hex started with goes, the same as for a file of code
        if (document is { Path: null, IsText: false } && !document.Module.Root.Children.Any() && !document.Modified)
        {
            stage.RemoveModule(document.Module);
            documents.Remove(document);
        }

        var opened = new HexDocument(Path.GetFileNameWithoutExtension(path), stage.CreateModule())
        {
            IsText = true,
            Path = path,
            Picture = picture,
            FallbackDirectory = browseDirectory
        };

        opened.Module.Interactive = false;
        PrepareEditor(opened);
        opened.Editor.ReadOnly = true;
        opened.Editor.Highlighter = null;
        opened.SavedCode = opened.Editor.Text;

        documents.Add(opened);
        Show(opened);
        Remember(path);

        long bytes = new FileInfo(path).Length;
        Say(Said("images.opened", ("name", Path.GetFileName(path)), ("width", picture.Width.ToString()), ("height", picture.Height.ToString())));
        Console.WriteLine($"[Hex] Opened '{path}' as a picture, {picture.Width} by {picture.Height}, {bytes / 1024} KB.");
        return true;
    }

    private bool OpenHdrPicture(string path)
    {
        if (!HexHdrInspector.TryLoadFile(path, out HdrImageBuffer hdr, out string? error))
        {
            Say(Said("images.not_read", ("name", Path.GetFileName(path))), error: true, details: error);
            return false;
        }

        if (document is { Path: null, IsText: false } && !document.Module.Root.Children.Any() && !document.Modified)
        {
            stage.RemoveModule(document.Module);
            documents.Remove(document);
        }

        var opened = new HexDocument(Path.GetFileNameWithoutExtension(path), stage.CreateModule())
        {
            IsText = true,
            Path = path,
            HdrImage = hdr,
            FallbackDirectory = browseDirectory
        };

        opened.Module.Interactive = false;
        PrepareEditor(opened);
        opened.Editor.ReadOnly = true;
        opened.Editor.Highlighter = null;
        opened.SavedCode = opened.Editor.Text;

        documents.Add(opened);
        Show(opened);
        Remember(path);

        long bytes = new FileInfo(path).Length;
        Say(Said("images.opened", ("name", Path.GetFileName(path)), ("width", hdr.Width.ToString()), ("height", hdr.Height.ToString())));
        Console.WriteLine($"[Hex] Opened '{path}' as an HDR picture ({hdr.FormatLabel}), {hdr.Width} by {hdr.Height}, peak {hdr.PeakFactor:0.0}x, {bytes / 1024} KB.");
        return true;
    }

    private HdrImageBuffer? imageHdrShown;
    private (int Width, int Height, float Zoom, HdrImageBuffer? Hdr) imageInfoFor = (-1, -1, -1.0f, null);

    /// <summary>Every tick a picture is on screen, it's fitted to the view and its size said in the corner.</summary>
    private void UpdateImageView()
    {
        if (picturesWaiting.Count > 0 && Engine.WindowManager.Graphics is not null)
        {
            string[] waiting = [.. picturesWaiting];
            picturesWaiting.Clear();
            foreach (string path in waiting)
                OpenPicture(path);
        }

        if (!imageView.Visible)
            return;

        if (document.HdrImage is { } hdr)
        {
            imagePicture.Inspector.DisplayHeadroom = MathF.Max(1.0f, EffectiveHdrHeadroom);
            imagePicture.Inspector.SdrWhiteNits = hdrSdrWhiteNits;

            if (imageHdrShown != hdr)
            {
                imageHdrShown = hdr;
                imagePicture.Picture = null;
                imagePicture.LoadHdrBuffer(hdr);
                imagePicture.Fit();
            }

            float zoom = imagePicture.Shown;
            if (imageInfoFor != (hdr.Width, hdr.Height, zoom, hdr))
            {
                imageInfoFor = (hdr.Width, hdr.Height, zoom, hdr);
                string hdrInfo = $"{hdr.FormatLabel} · {hdr.Width} × {hdr.Height} px · Peak {hdr.PeakFactor:0.0}× · {zoom * 100.0f:0}%";
                if (imageInfo.Text != hdrInfo)
                    imageInfo.Text = hdrInfo;
            }
            return;
        }

        if (document.Picture is not { } picture)
            return;

        // Another picture starts fitted, a tab gone back to keeps nothing of how the last one was looked at
        if (imageHdrShown is not null || !ReferenceEquals(imagePicture.Picture, picture))
        {
            imageHdrShown = null;
            imagePicture.Inspector.SetSource(null);
            imagePicture.HdrInspectorOpen = false;
            imagePicture.Picture = picture;
            imagePicture.Fit();
        }

        float sdrZoom = imagePicture.Shown;
        if (imageInfoFor != ((int)picture.Width, (int)picture.Height, sdrZoom, null))
        {
            imageInfoFor = ((int)picture.Width, (int)picture.Height, sdrZoom, null);
            string info = Said("images.info", ("width", picture.Width.ToString()), ("height", picture.Height.ToString()), ("zoom", (sdrZoom * 100.0f).ToString("0")));
            if (imageInfo.Text != info)
                imageInfo.Text = info;
        }
    }
}
