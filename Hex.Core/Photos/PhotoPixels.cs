namespace Hex.Core.Photos;

/// <summary>A picture's pixels, four bytes a pixel red first and not premultiplied (what Texture.FromPixels takes), top row first.</summary>
internal sealed record PhotoPixels(int Width, int Height, byte[] Rgba)
{
    /// <summary>Maximum pixel buffer allocation accepted for a single decoded picture (1 GiB, matching 16384x16384 RGBA8).</summary>
    public const long MAX_PIXEL_BYTES = 1024L * 1024 * 1024;

    /// <summary>How many bytes it holds, what the decoded cache weighs it by.</summary>
    public long Bytes => Rgba.LongLength;

    /// <summary>Checks whether <paramref name="width"/> by <paramref name="height"/> at <paramref name="bytesPerPixel"/> fits within <paramref name="maxBytes"/> without overflowing.</summary>
    public static bool TryCheckedByteSize(int width, int height, int bytesPerPixel, long maxBytes, out long stride, out long totalBytes)
    {
        stride = 0;
        totalBytes = 0;
        if (width <= 0 || height <= 0 || bytesPerPixel <= 0 || maxBytes <= 0)
            return false;

        long limit = Math.Min(maxBytes, Array.MaxLength);
        if (width > limit / bytesPerPixel)
            return false;

        stride = (long)width * bytesPerPixel;
        if (height > limit / stride)
        {
            stride = 0;
            return false;
        }

        totalBytes = stride * height;
        return true;
    }

    /// <summary>Returns the checked RGBA8 byte count, throwing <see cref="ArgumentOutOfRangeException"/> if dimensions overflow or exceed <paramref name="maxBytes"/>.</summary>
    public static long CheckedByteSize(int width, int height, int bytesPerPixel = 4, long maxBytes = MAX_PIXEL_BYTES)
    {
        if (!TryCheckedByteSize(width, height, bytesPerPixel, maxBytes, out _, out long totalBytes))
            throw new ArgumentOutOfRangeException(nameof(width), $"Pixel dimensions {width}x{height} ({bytesPerPixel} bpp) exceed valid buffer bounds.");
        return totalBytes;
    }
}

/// <summary>
/// What the info overlay says of a picture: its size the way up it's shown (an EXIF orientation applied), its kind, how
/// many frames (more than one for an animated GIF or WebP), and when and with what it was taken when the file says.
/// </summary>
internal sealed record PhotoFacts(int Width, int Height, string Format, int Frames = 1, int Orientation = 1, DateTime? Taken = null, string? Camera = null);

/// <summary>A decode: the pixels (made smaller than the picture when asked to fit, or to fit the GPU), and the facts of the picture.</summary>
internal sealed record PhotoDecoded(PhotoPixels Pixels, PhotoFacts Facts)
{
    /// <summary>Whether the pixels are the whole picture at its own size, not a fitted first look.</summary>
    public bool Full => Pixels.Width == Facts.Width && Pixels.Height == Facts.Height;
}

/// <summary>How big a picture is decoded: to fit a box (the window, for the first look), and never bigger than a side (the GPU's most).</summary>
internal readonly record struct PhotoFit(int Width, int Height, int MaxSide)
{
    /// <summary>The whole picture, only kept within the GPU's most.</summary>
    public static PhotoFit Whole(int maxSide) => new(0, 0, maxSide);

    /// <summary>
    /// The size a picture of <paramref name="width"/> by <paramref name="height"/> is decoded at: never bigger than itself,
    /// within the box when there is one, within the most a side may be, and at least a pixel each way.
    /// </summary>
    public (int Width, int Height) For(int width, int height)
    {
        if (width <= 0 || height <= 0)
            return (0, 0);

        double scale = 1.0;
        if (Width > 0 && Height > 0)
            scale = Math.Min(scale, Math.Min((double)Width / width, (double)Height / height));
        if (MaxSide > 0)
            scale = Math.Min(scale, Math.Min((double)MaxSide / width, (double)MaxSide / height));
        if (scale >= 1.0)
            return (width, height);
        return (Math.Max(1, (int)Math.Round(width * scale)), Math.Max(1, (int)Math.Round(height * scale)));
    }
}
