namespace Hex.Core.Photos;

/// <summary>
/// Pixels made smaller by averaging every source pixel under each one made (a box filter over fractional areas, what WIC's
/// Fant does), for the engine's reader, which has no scaling of its own: a picture bigger than the GPU takes, and the
/// fitted first look. A row at a time, so a big picture takes two rows of floats beside it, not a second copy of itself.
/// </summary>
internal static class PhotoScale
{
    /// <summary>The pixels at the size asked, never bigger than they are (asking for bigger hands them back as they are).</summary>
    public static PhotoPixels Down(PhotoPixels source, int width, int height)
    {
        if (width <= 0 || height <= 0 || width >= source.Width && height >= source.Height)
            return source;
        width = Math.Min(width, source.Width);
        height = Math.Min(height, source.Height);

        (int First, float[] Weights)[] across = Spans(source.Width, width);
        (int First, float[] Weights)[] down = Spans(source.Height, height);

        byte[] made = GC.AllocateUninitializedArray<byte>(width * height * 4);
        var scaledRow = new float[width * 4];
        var sum = new float[width * 4];
        byte[] pixels = source.Rgba;
        int sourceStride = source.Width * 4;

        for (int y = 0; y < height; y++)
        {
            Array.Clear(sum);
            var (firstRow, rowWeights) = down[y];
            for (int r = 0; r < rowWeights.Length; r++)
            {
                ScaleRow(pixels.AsSpan((firstRow + r) * sourceStride, sourceStride), across, scaledRow);
                float weight = rowWeights[r];
                for (int i = 0; i < sum.Length; i++)
                    sum[i] += scaledRow[i] * weight;
            }

            Span<byte> output = made.AsSpan(y * width * 4, width * 4);
            for (int i = 0; i < output.Length; i++)
                output[i] = (byte)Math.Clamp((int)(sum[i] + 0.5f), 0, 255);
        }

        return new PhotoPixels(width, height, made);
    }

    private static void ScaleRow(ReadOnlySpan<byte> row, (int First, float[] Weights)[] across, float[] scaled)
    {
        for (int x = 0; x < across.Length; x++)
        {
            var (first, weights) = across[x];
            float r = 0, g = 0, b = 0, a = 0;
            for (int k = 0; k < weights.Length; k++)
            {
                int at = (first + k) * 4;
                float weight = weights[k];
                r += row[at] * weight;
                g += row[at + 1] * weight;
                b += row[at + 2] * weight;
                a += row[at + 3] * weight;
            }
            int to = x * 4;
            scaled[to] = r;
            scaled[to + 1] = g;
            scaled[to + 2] = b;
            scaled[to + 3] = a;
        }
    }

    /// <summary>
    /// For each of <paramref name="to"/> pixels made out of <paramref name="from"/>, the first source pixel under it and how
    /// much of it each one under it covers, adding up to one.
    /// </summary>
    internal static (int First, float[] Weights)[] Spans(int from, int to)
    {
        var spans = new (int, float[])[to];
        double scale = (double)from / to;
        for (int i = 0; i < to; i++)
        {
            double left = i * scale, right = Math.Min(from, (i + 1) * scale);
            int first = (int)Math.Floor(left);
            int last = Math.Min(from - 1, (int)Math.Ceiling(right) - 1);
            var weights = new float[last - first + 1];
            for (int k = first; k <= last; k++)
                weights[k - first] = (float)((Math.Min(right, k + 1) - Math.Max(left, k)) / scale);
            spans[i] = (first, weights);
        }
        return spans;
    }
}
