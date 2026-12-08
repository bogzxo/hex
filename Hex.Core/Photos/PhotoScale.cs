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
        if (source.Width <= 0 || source.Height <= 0 || width <= 0 || height <= 0 || width >= source.Width && height >= source.Height)
            return source;
        if (!PhotoPixels.TryCheckedByteSize(source.Width, source.Height, 4, Array.MaxLength, out long sourceStride, out long sourceBytes)
            || source.Rgba.LongLength < sourceBytes)
            throw new ArgumentOutOfRangeException(nameof(source), $"Source dimensions {source.Width}x{source.Height} exceed valid pixel buffer bounds.");

        width = Math.Min(width, source.Width);
        height = Math.Min(height, source.Height);

        long destBytes = PhotoPixels.CheckedByteSize(width, height);
        long destStride = (long)width * 4;

        (int First, float[] Weights)[] across = Spans(source.Width, width);
        (int First, float[] Weights)[] down = Spans(source.Height, height);

        byte[] made = GC.AllocateUninitializedArray<byte>((int)destBytes);
        var scaledRow = new float[(int)destStride];
        var sum = new float[(int)destStride];
        byte[] pixels = source.Rgba;

        for (int y = 0; y < height; y++)
        {
            Array.Clear(sum);
            var (firstRow, rowWeights) = down[y];
            for (int r = 0; r < rowWeights.Length; r++)
            {
                long rowOffset = (long)(firstRow + r) * sourceStride;
                ScaleRow(pixels.AsSpan((int)rowOffset, (int)sourceStride), across, scaledRow);
                float weight = rowWeights[r];
                for (int i = 0; i < sum.Length; i++)
                    sum[i] += scaledRow[i] * weight;
            }

            Span<byte> output = made.AsSpan((int)((long)y * destStride), (int)destStride);
            for (int x = 0; x < width; x++)
            {
                int o = x * 4;
                float a = sum[o + 3];
                byte alphaByte = (byte)Math.Clamp((int)(a + 0.5f), 0, 255);
                if (alphaByte == 0 || a <= 0.0f)
                {
                    output[o] = 0;
                    output[o + 1] = 0;
                    output[o + 2] = 0;
                    output[o + 3] = 0;
                }
                else
                {
                    float invAlpha = 255.0f / a;
                    output[o] = (byte)Math.Clamp((int)(sum[o] * invAlpha + 0.5f), 0, 255);
                    output[o + 1] = (byte)Math.Clamp((int)(sum[o + 1] * invAlpha + 0.5f), 0, 255);
                    output[o + 2] = (byte)Math.Clamp((int)(sum[o + 2] * invAlpha + 0.5f), 0, 255);
                    output[o + 3] = alphaByte;
                }
            }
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
                float alpha = row[at + 3];
                float premul = weight * (alpha * (1.0f / 255.0f));
                r += row[at] * premul;
                g += row[at + 1] * premul;
                b += row[at + 2] * premul;
                a += alpha * weight;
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
