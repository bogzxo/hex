using System.Runtime.InteropServices;

namespace Hex.Core.Photos;

/// <summary>
/// A picture turned the way its EXIF orientation says it was held, applied once at decode so everything after (the
/// texture, the size said, the fit) has it the right way up. The eight values: 1 as stored, 2 mirrored left to right, 3
/// upside down, 4 mirrored top to bottom, 5 transposed, 6 a quarter turn clockwise, 7 transversed, 8 a quarter turn back.
/// </summary>
internal static class PhotoOrientation
{
    /// <summary>
    /// Whether the container's decoder has turned the picture already, so an EXIF orientation it also carries is not
    /// applied a second time. HEIF and AVIF keep their turn as the irot and imir transforms of the image item, which a
    /// decoder applies as it decodes (ISO/IEC 23008-12), and the EXIF orientation a phone writes as well is only a copy of
    /// them. Not proven on a machine with the HEIF extension yet: no HEIC and no HEIF codec were on the one this was
    /// written on, so this is the format's rule.
    /// </summary>
    public static bool AppliedByDecoder(string format) => format is "HEIF" or "AVIF";

    /// <summary>The orientation still to be applied after decoding, 1 when the decoder has done it (<see cref="AppliedByDecoder"/>).</summary>
    public static int StillToApply(string format, int orientation) => AppliedByDecoder(format) ? 1 : orientation;

    /// <summary>Whether an orientation swaps width and height (5 to 8).</summary>
    public static bool Swaps(int orientation) => orientation is >= 5 and <= 8;

    /// <summary>The size a picture stored at <paramref name="width"/> by <paramref name="height"/> is the right way up.</summary>
    public static (int Width, int Height) Upright(int width, int height, int orientation) =>
        Swaps(orientation) ? (height, width) : (width, height);

    /// <summary>The pixels the right way up, the same array for 1 (or an unknown value), a new one otherwise.</summary>
    public static PhotoPixels Apply(PhotoPixels stored, int orientation)
    {
        if (orientation is < 2 or > 8)
            return stored;

        int width = stored.Width, height = stored.Height;
        if (!PhotoPixels.TryCheckedByteSize(width, height, 4, Array.MaxLength, out _, out long byteCount)
            || stored.Rgba.LongLength < byteCount)
            throw new ArgumentOutOfRangeException(nameof(stored), $"Pixel dimensions {width}x{height} exceed valid buffer bounds.");

        var (uprightWidth, uprightHeight) = Upright(width, height, orientation);
        byte[] turned = GC.AllocateUninitializedArray<byte>((int)byteCount);
        ReadOnlySpan<uint> from = MemoryMarshal.Cast<byte, uint>(stored.Rgba.AsSpan(0, (int)byteCount));
        Span<uint> to = MemoryMarshal.Cast<byte, uint>(turned.AsSpan(0, (int)byteCount));

        // Where the stored pixel (x, y) goes the right way up, (ux, uy) = (ax + bx x + cx y, ay + by x + cy y), as one
        // index that moves by a step for each x and another for each y
        var (ax, bx, cx, ay, by, cy) = orientation switch
        {
            2 => (width - 1, -1, 0, 0, 0, 1),
            3 => (width - 1, -1, 0, height - 1, 0, -1),
            4 => (0, 1, 0, height - 1, 0, -1),
            5 => (0, 0, 1, 0, 1, 0),
            6 => (height - 1, 0, -1, 0, 1, 0),
            7 => (height - 1, 0, -1, width - 1, -1, 0),
            _ => (0, 0, 1, width - 1, -1, 0)
        };
        long stepX = (long)by * uprightWidth + bx, stepY = (long)cy * uprightWidth + cx;
        long rowStart = (long)ay * uprightWidth + ax;
        for (int y = 0; y < height; y++, rowStart += stepY)
        {
            ReadOnlySpan<uint> row = from.Slice((int)((long)y * width), width);
            long at = rowStart;
            for (int x = 0; x < width; x++, at += stepX)
                to[(int)at] = row[x];
        }

        return new PhotoPixels(uprightWidth, uprightHeight, turned);
    }
}
