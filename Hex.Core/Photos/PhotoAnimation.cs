namespace Hex.Core.Photos;

/// <summary>An animated picture's frames, each the whole canvas as it's seen, with how long it stays, in milliseconds.</summary>
internal sealed record PhotoAnimation(int Width, int Height, IReadOnlyList<PhotoPixels> Frames, IReadOnlyList<int> Delays)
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

/// <summary>
/// The canvas a GIF's frames are drawn onto, one after another, the way a browser plays it: each frame at its place,
/// its see-through pixels leaving what was under them, and after it's been shown what its disposal says (1 leave it,
/// 2 clear its rectangle, 3 put back what was there before it). Pure, the frames' pixels come from WIC.
/// </summary>
internal sealed class PhotoCanvas
{
    private readonly byte[] canvas;
    private byte[]? before;

    public int Width { get; }
    public int Height { get; }

    public PhotoCanvas(int width, int height)
    {
        Width = width;
        Height = height;
        canvas = new byte[width * height * 4];
    }

    /// <summary>
    /// Draws a frame of <paramref name="frame"/> at its place and hands back the canvas as it's seen then, a copy; the
    /// disposal is done to the canvas after, ready for the next frame.
    /// </summary>
    public byte[] Draw(PhotoPixels frame, int left, int top, int disposal)
    {
        if (disposal == 3)
            before = (byte[])canvas.Clone();

        int stride = Width * 4;
        for (int y = 0; y < frame.Height; y++)
        {
            int cy = top + y;
            if (cy < 0 || cy >= Height)
                continue;
            for (int x = 0; x < frame.Width; x++)
            {
                int cx = left + x;
                if (cx < 0 || cx >= Width)
                    continue;
                int from = (y * frame.Width + x) * 4, to = cy * stride + cx * 4;
                // A GIF's pixel is there or it isn't, a see-through one leaves what's under it
                if (frame.Rgba[from + 3] == 0)
                    continue;
                canvas[to] = frame.Rgba[from];
                canvas[to + 1] = frame.Rgba[from + 1];
                canvas[to + 2] = frame.Rgba[from + 2];
                canvas[to + 3] = frame.Rgba[from + 3];
            }
        }

        byte[] seen = (byte[])canvas.Clone();

        if (disposal == 2)
        {
            for (int y = Math.Max(0, top); y < Math.Min(Height, top + frame.Height); y++)
                Array.Clear(canvas, y * stride + Math.Max(0, left) * 4, (Math.Min(Width, left + frame.Width) - Math.Max(0, left)) * 4);
        }
        else if (disposal == 3 && before is not null)
        {
            Buffer.BlockCopy(before, 0, canvas, 0, canvas.Length);
            before = null;
        }

        return seen;
    }
}
