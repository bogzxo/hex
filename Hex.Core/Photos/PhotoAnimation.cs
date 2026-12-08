using System.Buffers.Binary;

namespace Hex.Core.Photos;

/// <summary>An animated picture's frames, each the whole canvas as it's seen, with how long it stays, in milliseconds.</summary>
internal sealed record PhotoAnimation(int Width, int Height, IReadOnlyList<PhotoPixels> Frames, IReadOnlyList<int> Delays, int LoopCount = 0)
{
    /// <summary>How long a frame that says nothing, or next to nothing (browsers' rule for 0 and 1), stays.</summary>
    public const int USUAL_DELAY = 100;

    /// <summary>The fewest milliseconds a frame stays, a delay under it taken as <see cref="USUAL_DELAY"/>.</summary>
    public const int LEAST_DELAY = 20;

    /// <summary>A frame's delay as a GIF says it, in hundredths of a second, made milliseconds the way browsers do.</summary>
    public static int DelayOf(int hundredths) => hundredths * 10 < LEAST_DELAY ? USUAL_DELAY : hundredths * 10;

    /// <summary>What all the frames weigh.</summary>
    public long Bytes
    {
        get
        {
            long bytes = 0;
            foreach (PhotoPixels frame in Frames)
                bytes += frame.Bytes;
            return bytes;
        }
    }
}

/// <summary>Per-frame placement, blend, disposal, and timing extracted from a WebP ANMF chunk.</summary>
internal readonly record struct WebPFrameMeta(int Left, int Top, int Width, int Height, int DurationMs, bool Blend, int Disposal);

/// <summary>Canvas dimensions, loop count, and frame metadata extracted from an animated WebP container.</summary>
internal sealed record WebPAnimationMeta(int CanvasWidth, int CanvasHeight, int LoopCount, IReadOnlyList<WebPFrameMeta> Frames);

/// <summary>Pure container metadata readers for animated WebP (RIFF VP8X/ANIM/ANMF) and GIF loop extensions.</summary>
internal static class PhotoAnimationMetadata
{
    public static WebPAnimationMeta? ReadWebPFile(string path)
    {
        try
        {
            using FileStream stream = File.OpenRead(path);
            return ReadWebP(stream);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    public static WebPAnimationMeta? ReadWebP(ReadOnlySpan<byte> data)
    {
        using var stream = new MemoryStream(data.ToArray(), writable: false);
        return ReadWebP(stream);
    }

    public static WebPAnimationMeta? ReadWebP(Stream stream)
    {
        if (!stream.CanSeek || stream.Length < 12)
            return null;

        Span<byte> header = stackalloc byte[12];
        stream.Position = 0;
        if (stream.Read(header) != 12)
            return null;
        if (!header[..4].SequenceEqual("RIFF"u8) || !header[8..12].SequenceEqual("WEBP"u8))
            return null;

        int canvasWidth = 0, canvasHeight = 0, loopCount = 0;
        List<WebPFrameMeta> frames = [];
        Span<byte> chunkHeader = stackalloc byte[8];
        Span<byte> payload = stackalloc byte[16];

        while (stream.Position + 8 <= stream.Length)
        {
            if (stream.Read(chunkHeader) != 8)
                break;

            uint size = BinaryPrimitives.ReadUInt32LittleEndian(chunkHeader[4..8]);
            long payloadStart = stream.Position;
            long remaining = stream.Length - payloadStart;
            if (size > remaining)
                break;

            if (chunkHeader[..4].SequenceEqual("VP8X"u8) && size >= 10)
            {
                if (stream.Read(payload[..10]) != 10)
                    break;
                canvasWidth = 1 + ReadUInt24(payload[4..7]);
                canvasHeight = 1 + ReadUInt24(payload[7..10]);
            }
            else if (chunkHeader[..4].SequenceEqual("ANIM"u8) && size >= 6)
            {
                if (stream.Read(payload[..6]) != 6)
                    break;
                loopCount = BinaryPrimitives.ReadUInt16LittleEndian(payload[4..6]);
            }
            else if (chunkHeader[..4].SequenceEqual("ANMF"u8) && size >= 16)
            {
                if (stream.Read(payload[..16]) != 16)
                    break;
                int left = 2 * ReadUInt24(payload[..3]);
                int top = 2 * ReadUInt24(payload[3..6]);
                int width = 1 + ReadUInt24(payload[6..9]);
                int height = 1 + ReadUInt24(payload[9..12]);
                int duration = ReadUInt24(payload[12..15]);
                byte flags = payload[15];
                bool blend = (flags & 0x02) == 0;
                int disposal = (flags & 0x01) != 0 ? 2 : 1;
                frames.Add(new WebPFrameMeta(left, top, width, height, duration, blend, disposal));
            }

            long next = payloadStart + size + (size & 1u);
            if (next <= payloadStart || next > stream.Length)
                break;
            stream.Position = next;
        }

        if (frames.Count == 0)
            return null;
        return new WebPAnimationMeta(canvasWidth, canvasHeight, loopCount, frames);
    }

    public static int ReadGifLoopCountFile(string path)
    {
        try
        {
            using FileStream stream = File.OpenRead(path);
            byte[] head = new byte[(int)Math.Min(4096, stream.Length)];
            int read = stream.Read(head, 0, head.Length);
            return ReadGifLoopCount(head.AsSpan(0, read));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return 0;
        }
    }

    /// <summary>Returns 0 for infinite Netscape loops, or total play count (&gt;= 1) when specified or absent.</summary>
    public static int ReadGifLoopCount(ReadOnlySpan<byte> data)
    {
        if (data.Length < 13 || (!data[..6].SequenceEqual("GIF89a"u8) && !data[..6].SequenceEqual("GIF87a"u8)))
            return 0;

        int pos = 13;
        byte packed = data[10];
        if ((packed & 0x80) != 0)
        {
            int gctBytes = 3 * (1 << ((packed & 0x07) + 1));
            pos += gctBytes;
        }

        while (pos < data.Length)
        {
            byte intro = data[pos++];
            if (intro == 0x3B || intro == 0x2C)
                break;
            if (intro != 0x21)
                break;
            if (pos >= data.Length)
                break;

            byte label = data[pos++];
            if (label == 0xFF && pos < data.Length)
            {
                int blockSize = data[pos++];
                if (blockSize == 11 && pos + 11 <= data.Length)
                {
                    ReadOnlySpan<byte> appId = data.Slice(pos, 11);
                    if (appId.SequenceEqual("NETSCAPE2.0"u8) || appId.SequenceEqual("ANIMEXTS1.0"u8))
                    {
                        int subPos = pos + 11;
                        if (subPos + 4 <= data.Length && data[subPos] == 3 && data[subPos + 1] == 1)
                        {
                            ushort repeats = BinaryPrimitives.ReadUInt16LittleEndian(data.Slice(subPos + 2, 2));
                            return repeats == 0 ? 0 : repeats + 1;
                        }
                    }
                }
                pos += blockSize;
            }

            while (pos < data.Length)
            {
                int subLen = data[pos++];
                if (subLen == 0)
                    break;
                pos += subLen;
            }
        }

        return 1;
    }

    private static int ReadUInt24(ReadOnlySpan<byte> bytes) =>
        bytes[0] | (bytes[1] << 8) | (bytes[2] << 16);
}

/// <summary>
/// The canvas a GIF's or animated WebP's frames are drawn onto, one after another, the way a browser plays it: each frame
/// at its place, blended with Porter-Duff source-over or copied directly (replace), and after it's been shown what its
/// disposal says (1 leave it, 2 clear its rectangle, 3 put back what was there before it). Pure, the frames' pixels come from WIC.
/// </summary>
internal sealed class PhotoCanvas
{
    public const int MAX_CANVAS_DIMENSION = 16384;
    public const long MAX_CANVAS_BYTES = 512L * 1024 * 1024;

    private readonly byte[] canvas;
    private byte[]? before;

    public int Width { get; }
    public int Height { get; }

    public PhotoCanvas(int width, int height)
    {
        if (width <= 0 || height <= 0 || width > MAX_CANVAS_DIMENSION || height > MAX_CANVAS_DIMENSION)
            throw new ArgumentOutOfRangeException(nameof(width), $"Canvas dimensions {width}x{height} exceed maximum {MAX_CANVAS_DIMENSION}.");
        long totalBytes = PhotoPixels.CheckedByteSize(width, height, 4, MAX_CANVAS_BYTES);
        Width = width;
        Height = height;
        canvas = new byte[(int)totalBytes];
    }

    /// <summary>
    /// Draws <paramref name="frame"/> at (<paramref name="left"/>, <paramref name="top"/>) using Porter-Duff source-over
    /// when <paramref name="blend"/> is true or direct copy (replace) when false, returns a snapshot of the canvas, and
    /// then applies <paramref name="disposal"/> (1 none, 2 clear rectangle, 3 restore previous).
    /// </summary>
    public byte[] Draw(PhotoPixels frame, int left, int top, int disposal, bool blend = true)
    {
        if (frame.Width <= 0 || frame.Height <= 0
            || !PhotoPixels.TryCheckedByteSize(frame.Width, frame.Height, 4, Array.MaxLength, out long frameStride, out long frameBytes)
            || frame.Rgba.LongLength < frameBytes)
            throw new ArgumentOutOfRangeException(nameof(frame), $"Frame dimensions {frame.Width}x{frame.Height} exceed valid buffer bounds.");

        if (disposal == 3)
            before = (byte[])canvas.Clone();
        else
            before = null;

        int minX = Math.Max(0, left);
        int minY = Math.Max(0, top);
        int maxX = (int)Math.Min(Width, (long)left + frame.Width);
        int maxY = (int)Math.Min(Height, (long)top + frame.Height);
        long canvasStride = (long)Width * 4;

        if (minX < maxX && minY < maxY)
        {
            byte[] src = frame.Rgba;
            for (int cy = minY; cy < maxY; cy++)
            {
                long fromRow = (long)(cy - top) * frameStride;
                long toRow = (long)cy * canvasStride;
                for (int cx = minX; cx < maxX; cx++)
                {
                    int from = (int)(fromRow + (long)(cx - left) * 4);
                    int to = (int)(toRow + (long)cx * 4);
                    byte sr = src[from];
                    byte sg = src[from + 1];
                    byte sb = src[from + 2];
                    byte sa = src[from + 3];

                    if (!blend)
                    {
                        canvas[to] = sr;
                        canvas[to + 1] = sg;
                        canvas[to + 2] = sb;
                        canvas[to + 3] = sa;
                        continue;
                    }

                    if (sa == 0)
                        continue;

                    byte da = canvas[to + 3];
                    if (sa == 255 || da == 0)
                    {
                        canvas[to] = sr;
                        canvas[to + 1] = sg;
                        canvas[to + 2] = sb;
                        canvas[to + 3] = sa;
                        continue;
                    }

                    float saF = sa * (1.0f / 255.0f);
                    float daF = da * (1.0f / 255.0f);
                    float daTerm = daF * (1.0f - saF);
                    float outA = saF + daTerm;
                    if (outA <= 0.0f)
                    {
                        canvas[to] = 0;
                        canvas[to + 1] = 0;
                        canvas[to + 2] = 0;
                        canvas[to + 3] = 0;
                    }
                    else
                    {
                        float invOutA = 1.0f / outA;
                        canvas[to] = (byte)Math.Clamp((int)((sr * saF + canvas[to] * daTerm) * invOutA + 0.5f), 0, 255);
                        canvas[to + 1] = (byte)Math.Clamp((int)((sg * saF + canvas[to + 1] * daTerm) * invOutA + 0.5f), 0, 255);
                        canvas[to + 2] = (byte)Math.Clamp((int)((sb * saF + canvas[to + 2] * daTerm) * invOutA + 0.5f), 0, 255);
                        canvas[to + 3] = (byte)Math.Clamp((int)(outA * 255.0f + 0.5f), 0, 255);
                    }
                }
            }
        }

        byte[] seen = (byte[])canvas.Clone();

        if (disposal == 2)
        {
            if (minX < maxX && minY < maxY)
            {
                int clearLen = (maxX - minX) * 4;
                for (int cy = minY; cy < maxY; cy++)
                    Array.Clear(canvas, (int)((long)cy * canvasStride + (long)minX * 4), clearLen);
            }
        }
        else if (disposal == 3 && before is not null)
        {
            Buffer.BlockCopy(before, 0, canvas, 0, canvas.Length);
            before = null;
        }

        return seen;
    }
}
