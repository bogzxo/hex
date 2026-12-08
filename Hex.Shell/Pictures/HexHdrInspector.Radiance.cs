using System.Globalization;
using System.Text;

namespace Hex.Shell;

internal sealed partial class HexHdrInspector
{
    /// <summary>
    /// Decodes a Radiance RGBE / XYZE .hdr image supporting both new-style adaptive scanline RLE and uncompressed/old-RLE formats.
    /// </summary>
    public static bool TryDecodeRadianceHdr(ReadOnlySpan<byte> data, out HdrImageBuffer buffer, out string? error)
    {
        buffer = default;
        error = null;

        int pos = 0;
        if (!TryReadAsciiLine(data, ref pos, out string firstLine))
        {
            error = "Missing Radiance HDR header.";
            return false;
        }

        if (!firstLine.StartsWith("#?RADIANCE", StringComparison.Ordinal) && !firstLine.StartsWith("#?RGBE", StringComparison.Ordinal))
        {
            error = "Invalid Radiance HDR signature.";
            return false;
        }

        bool isXyze = false;
        float headerExposure = 1.0f;

        // Read header lines until empty line
        while (TryReadAsciiLine(data, ref pos, out string line))
        {
            if (line.Length == 0)
                break;

            if (line.StartsWith('#'))
                continue;

            if (line.StartsWith("FORMAT=", StringComparison.OrdinalIgnoreCase))
            {
                string fmt = line[7..].Trim();
                if (fmt.Equals("32-bit_rle_xyze", StringComparison.OrdinalIgnoreCase))
                    isXyze = true;
                else if (!fmt.Equals("32-bit_rle_rgbe", StringComparison.OrdinalIgnoreCase))
                {
                    error = $"Unsupported Radiance HDR format '{fmt}'.";
                    return false;
                }
            }
            else if (line.StartsWith("EXPOSURE=", StringComparison.OrdinalIgnoreCase))
            {
                if (float.TryParse(line[9..].Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out float exp) && exp > 0.0f && float.IsFinite(exp))
                    headerExposure *= exp;
            }
        }

        // Resolution line: typically "-Y <height> +X <width>"
        if (!TryReadAsciiLine(data, ref pos, out string resLine))
        {
            error = "Missing Radiance HDR resolution line.";
            return false;
        }

        string[] parts = resLine.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length != 4
            || (parts[0] is not ("-Y" or "+Y"))
            || (parts[2] is not ("+X" or "-X"))
            || !int.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out int height)
            || !int.TryParse(parts[3], NumberStyles.None, CultureInfo.InvariantCulture, out int width)
            || width <= 0 || height <= 0 || width > MAX_DIMENSION || height > MAX_DIMENSION || (long)width * height > MAX_PIXELS)
        {
            error = $"Invalid Radiance HDR resolution '{resLine}'.";
            return false;
        }

        // Validate minimum encoded byte budget before allocating the multi-megabyte linear RGBA buffer.
        long minRowBytes = width == 1 ? 4L : (width <= 256 ? 8L : 12L);
        if ((long)(data.Length - pos) < (long)height * minRowBytes)
        {
            error = "Truncated Radiance HDR pixel payload.";
            return false;
        }

        bool flipY = parts[0] == "+Y";
        bool flipX = parts[2] == "-X";

        var rgba = new float[width * height * 4];
        var scanline = new byte[width * 4];
        float invExposure = headerExposure > 0.0f ? 1.0f / headerExposure : 1.0f;

        for (int row = 0; row < height; row++)
        {
            if (pos + 4 > data.Length)
            {
                error = "Unexpected end of Radiance HDR pixel data.";
                return false;
            }

            bool adaptiveRle = width >= 8 && width <= 0x7FFF
                && data[pos] == 2 && data[pos + 1] == 2
                && (data[pos + 2] & 0x80) == 0
                && ((data[pos + 2] << 8) | data[pos + 3]) == width;

            if (adaptiveRle)
            {
                pos += 4;
                for (int ch = 0; ch < 4; ch++)
                {
                    int x = 0;
                    while (x < width)
                    {
                        if (pos >= data.Length)
                        {
                            error = "Truncated Radiance RLE scanline.";
                            return false;
                        }

                        byte code = data[pos++];
                        if (code > 128)
                        {
                            int count = code - 128;
                            if (pos >= data.Length || x + count > width)
                            {
                                error = "Invalid Radiance RLE run length.";
                                return false;
                            }

                            byte val = data[pos++];
                            for (int k = 0; k < count; k++)
                                scanline[(x++) * 4 + ch] = val;
                        }
                        else
                        {
                            int count = code;
                            if (count == 0 || pos + count > data.Length || x + count > width)
                            {
                                error = "Invalid Radiance RLE literal run.";
                                return false;
                            }

                            for (int k = 0; k < count; k++)
                                scanline[(x++) * 4 + ch] = data[pos++];
                        }
                    }
                }
            }
            else
            {
                int x = 0;
                int rleShift = 0;
                while (x < width)
                {
                    if (pos + 4 > data.Length)
                    {
                        error = "Truncated Radiance raw scanline.";
                        return false;
                    }

                    byte r = data[pos++];
                    byte g = data[pos++];
                    byte b = data[pos++];
                    byte e = data[pos++];

                    if (r == 1 && g == 1 && b == 1 && x > 0)
                    {
                        int repeat = e << rleShift;
                        rleShift += 8;
                        if (x + repeat > width)
                        {
                            error = "Old-style Radiance RLE overflow.";
                            return false;
                        }

                        int prev = (x - 1) * 4;
                        byte pr = scanline[prev];
                        byte pg = scanline[prev + 1];
                        byte pb = scanline[prev + 2];
                        byte pe = scanline[prev + 3];
                        for (int k = 0; k < repeat; k++)
                        {
                            int dst = (x++) * 4;
                            scanline[dst] = pr;
                            scanline[dst + 1] = pg;
                            scanline[dst + 2] = pb;
                            scanline[dst + 3] = pe;
                        }
                    }
                    else
                    {
                        rleShift = 0;
                        int dst = (x++) * 4;
                        scanline[dst] = r;
                        scanline[dst + 1] = g;
                        scanline[dst + 2] = b;
                        scanline[dst + 3] = e;
                    }
                }
            }

            int dstY = flipY ? (height - 1 - row) : row;
            for (int x = 0; x < width; x++)
            {
                int src = x * 4;
                byte rb = scanline[src];
                byte gb = scanline[src + 1];
                byte bb = scanline[src + 2];
                byte eb = scanline[src + 3];

                float rf, gf, bf;
                if (eb == 0)
                {
                    rf = gf = bf = 0.0f;
                }
                else
                {
                    float scale = MathF.ScaleB(1.0f, eb - 136) * invExposure;
                    rf = rb * scale;
                    gf = gb * scale;
                    bf = bb * scale;

                    if (isXyze)
                    {
                        float xC = rf, yC = gf, zC = bf;
                        rf = 3.2404542f * xC - 1.5371385f * yC - 0.4985314f * zC;
                        gf = -0.9692660f * xC + 1.8760108f * yC + 0.0415560f * zC;
                        bf = 0.0556434f * xC - 0.2040259f * yC + 1.0572252f * zC;
                    }
                }

                int dstX = flipX ? (width - 1 - x) : x;
                int outIdx = (dstY * width + dstX) * 4;
                rgba[outIdx] = rf;
                rgba[outIdx + 1] = gf;
                rgba[outIdx + 2] = bf;
                rgba[outIdx + 3] = 1.0f;
            }
        }

        buffer = FromLinearRgba(width, height, rgba, isXyze ? "Radiance HDR (XYZE)" : "Radiance HDR (RGBE)", isHdrAsset: true);
        return true;
    }

    /// <summary>Encodes a linear RGBA float image into Radiance .hdr RGBE format (raw or adaptive RLE).</summary>
    internal static byte[] EncodeRadianceHdrRgbe(int width, int height, ReadOnlySpan<float> linearRgba, bool useRle = true)
    {
        using var ms = new MemoryStream(width * height * 4 + 128);
        byte[] header = Encoding.ASCII.GetBytes($"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n");
        ms.Write(header);

        bool rle = useRle && width >= 8 && width <= 0x7FFF;
        var scanline = new byte[width * 4];

        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                int idx = (y * width + x) * 4;
                float r = MathF.Max(0.0f, linearRgba[idx]);
                float g = MathF.Max(0.0f, linearRgba[idx + 1]);
                float b = MathF.Max(0.0f, linearRgba[idx + 2]);

                float max = MathF.Max(r, MathF.Max(g, b));
                int dst = x * 4;
                if (max < 1e-32f || !float.IsFinite(max))
                {
                    scanline[dst] = scanline[dst + 1] = scanline[dst + 2] = scanline[dst + 3] = 0;
                }
                else
                {
                    int exp = (int)MathF.Floor(MathF.Log2(max)) + 1;
                    float scale = MathF.ScaleB(256.0f, -exp);
                    scanline[dst] = (byte)Math.Clamp((int)MathF.Floor(r * scale), 0, 255);
                    scanline[dst + 1] = (byte)Math.Clamp((int)MathF.Floor(g * scale), 0, 255);
                    scanline[dst + 2] = (byte)Math.Clamp((int)MathF.Floor(b * scale), 0, 255);
                    scanline[dst + 3] = (byte)Math.Clamp(exp + 128, 1, 255);
                }
            }

            if (!rle)
            {
                ms.Write(scanline);
                continue;
            }

            ms.WriteByte(2);
            ms.WriteByte(2);
            ms.WriteByte((byte)(width >> 8));
            ms.WriteByte((byte)(width & 0xFF));

            for (int ch = 0; ch < 4; ch++)
            {
                int x = 0;
                while (x < width)
                {
                    byte first = scanline[x * 4 + ch];
                    int run = 1;
                    while (x + run < width && run < 127 && scanline[(x + run) * 4 + ch] == first)
                        run++;

                    if (run >= 4)
                    {
                        ms.WriteByte((byte)(128 + run));
                        ms.WriteByte(first);
                        x += run;
                    }
                    else
                    {
                        int litStart = x;
                        int lit = 0;
                        while (x + lit < width && lit < 128)
                        {
                            byte cur = scanline[(x + lit) * 4 + ch];
                            int ahead = 1;
                            while (x + lit + ahead < width && ahead < 4 && scanline[(x + lit + ahead) * 4 + ch] == cur)
                                ahead++;
                            if (ahead >= 4 && lit > 0)
                                break;
                            lit++;
                        }

                        ms.WriteByte((byte)lit);
                        for (int k = 0; k < lit; k++)
                            ms.WriteByte(scanline[(litStart + k) * 4 + ch]);
                        x += lit;
                    }
                }
            }
        }

        return ms.ToArray();
    }

    private static bool TryReadAsciiLine(ReadOnlySpan<byte> data, ref int pos, out string line)
    {
        if (pos >= data.Length)
        {
            line = string.Empty;
            return false;
        }

        int start = pos;
        while (pos < data.Length && data[pos] != (byte)'\n')
            pos++;

        int end = pos;
        if (end > start && data[end - 1] == (byte)'\r')
            end--;

        if (pos < data.Length && data[pos] == (byte)'\n')
            pos++;

        line = Encoding.ASCII.GetString(data[start..end]);
        return true;
    }
}
