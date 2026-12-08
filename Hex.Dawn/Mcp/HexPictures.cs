using Horizon.Graphics;

namespace Hex.Dawn;

/// <summary>Pixel-level visual diff between a captured screenshot and a saved baseline PNG.</summary>
internal sealed record ScreenshotDiffResult(
    int ChangedPixels,
    int TotalPixels,
    double PercentDiff,
    int MinX,
    int MinY,
    int MaxX,
    int MaxY,
    int Width,
    int Height,
    int BaselineWidth,
    int BaselineHeight,
    string? Error = null);

/// <summary>A screenshot cut down to the part asked for and shrunk, as a PNG, for an agent to look at.</summary>
internal static class HexPictures
{
    /// <summary>
    /// A region of a frame shrunk by a scale (1 for as it is), each pixel of what comes out the average of the ones it
    /// covers, so text stays readable rather than every other pixel thrown away.
    /// </summary>
    public static (byte[] Png, int Width, int Height) Cut(ImagePixels frame, int x, int y, int width, int height, float scale)
    {
        var (pixels, outWidth, outHeight) = CutPixels(frame, x, y, width, height, scale);
        return (ImageFile.EncodePng(pixels, outWidth, outHeight), outWidth, outHeight);
    }

    /// <summary>Same as <see cref="Cut"/>, returning raw RGBA8 pixels before PNG encoding.</summary>
    public static (byte[] Rgba, int Width, int Height) CutPixels(ImagePixels frame, int x, int y, int width, int height, float scale)
    {
        int outWidth = Math.Max(1, (int)MathF.Round(width * scale)), outHeight = Math.Max(1, (int)MathF.Round(height * scale));
        byte[] pixels = new byte[outWidth * outHeight * 4];
        float step = 1.0f / scale;

        for (int oy = 0; oy < outHeight; oy++)
        {
            int y0 = y + (int)(oy * step), y1 = Math.Min(y + height, Math.Max(y0 + 1, y + (int)((oy + 1) * step)));
            for (int ox = 0; ox < outWidth; ox++)
            {
                int x0 = x + (int)(ox * step), x1 = Math.Min(x + width, Math.Max(x0 + 1, x + (int)((ox + 1) * step)));
                int r = 0, g = 0, b = 0, count = 0;
                for (int sy = y0; sy < y1; sy++)
                {
                    int row = sy * frame.Width * 4;
                    for (int sx = x0; sx < x1; sx++)
                    {
                        int at = row + sx * 4;
                        r += frame.Pixels[at];
                        g += frame.Pixels[at + 1];
                        b += frame.Pixels[at + 2];
                        count++;
                    }
                }

                // The window's alpha is whatever the last thing drawn left in it, a picture of it is opaque
                int to = (oy * outWidth + ox) * 4;
                pixels[to] = (byte)(r / Math.Max(1, count));
                pixels[to + 1] = (byte)(g / Math.Max(1, count));
                pixels[to + 2] = (byte)(b / Math.Max(1, count));
                pixels[to + 3] = 255;
            }
        }

        return (pixels, outWidth, outHeight);
    }

    /// <summary>
    /// Compares <paramref name="currentRgba"/> against an on-disk baseline image (PNG/JPEG/BMP) and reports how many
    /// pixels differ beyond <paramref name="tolerance"/> per RGB channel plus the tight bounding box of changes.
    /// </summary>
    public static ScreenshotDiffResult Diff(byte[] currentRgba, int width, int height, string baselinePath, int tolerance = 4)
    {
        if (string.IsNullOrWhiteSpace(baselinePath) || !File.Exists(baselinePath))
            return new ScreenshotDiffResult(0, width * height, 0, -1, -1, -1, -1, width, height, 0, 0, $"Baseline image not found: {baselinePath}");

        ImagePixels baseline;
        try
        {
            using FileStream stream = File.OpenRead(baselinePath);
            baseline = ImageFile.Load(stream);
        }
        catch (Exception e)
        {
            return new ScreenshotDiffResult(0, width * height, 0, -1, -1, -1, -1, width, height, 0, 0, $"Could not read baseline image '{baselinePath}': {e.Message}");
        }

        return DiffPixels(currentRgba, width, height, baseline.Pixels, baseline.Width, baseline.Height, tolerance);
    }

    /// <summary>Compares two RGBA8 buffers and returns changed-pixel count, percentage, and changed bounding box.</summary>
    public static ScreenshotDiffResult DiffPixels(byte[] currentRgba, int width, int height, byte[] baselineRgba, int baseWidth, int baseHeight, int tolerance = 4)
    {
        int tol = Math.Clamp(tolerance, 0, 255);
        int maxW = Math.Max(width, baseWidth), maxH = Math.Max(height, baseHeight);
        int total = Math.Max(1, maxW * maxH);
        int changed = 0;
        int minX = int.MaxValue, minY = int.MaxValue, maxX = -1, maxY = -1;

        for (int y = 0; y < maxH; y++)
        {
            bool curY = y < height, baseY = y < baseHeight;
            int curRow = y * width * 4;
            int baseRow = y * baseWidth * 4;
            for (int x = 0; x < maxW; x++)
            {
                bool differs;
                if (curY && baseY && x < width && x < baseWidth)
                {
                    int ci = curRow + x * 4;
                    int bi = baseRow + x * 4;
                    differs = Math.Abs(currentRgba[ci] - baselineRgba[bi]) > tol
                        || Math.Abs(currentRgba[ci + 1] - baselineRgba[bi + 1]) > tol
                        || Math.Abs(currentRgba[ci + 2] - baselineRgba[bi + 2]) > tol;
                }
                else
                {
                    differs = true;
                }

                if (differs)
                {
                    changed++;
                    if (x < minX) minX = x;
                    if (y < minY) minY = y;
                    if (x > maxX) maxX = x;
                    if (y > maxY) maxY = y;
                }
            }
        }

        if (changed == 0)
            minX = minY = maxX = maxY = -1;

        return new ScreenshotDiffResult(changed, total, 100.0 * changed / total, minX, minY, maxX, maxY, width, height, baseWidth, baseHeight);
    }
}
