using System.Buffers.Binary;
using System.Text;

namespace Hex.Shell;

internal sealed partial class HexHdrInspector
{
    private readonly record struct ExrChannel(string Name, int PixelType, int BytesPerSample);

    /// <summary>
    /// Decodes a scanline OpenEXR (.exr) image with uncompressed (NONE) or RLE compression and HALF (16F) or FLOAT (32F) channels.
    /// </summary>
    public static bool TryDecodeOpenExr(ReadOnlySpan<byte> data, out HdrImageBuffer buffer, out string? error)
    {
        buffer = default;
        error = null;

        if (data.Length < 16 || data[0] != 0x76 || data[1] != 0x2F || data[2] != 0x31 || data[3] != 0x01)
        {
            error = "Invalid OpenEXR signature.";
            return false;
        }

        int versionField = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(4, 4));
        int version = versionField & 0xFF;
        if (version != 2)
        {
            error = $"Unsupported OpenEXR version {version}.";
            return false;
        }

        if ((versionField & 0x200) != 0 || (versionField & 0x800) != 0 || (versionField & 0x1000) != 0)
        {
            error = "Tiled, deep, and multi-part OpenEXR files are not supported by the built-in scanline decoder.";
            return false;
        }

        int pos = 8;
        var channels = new List<ExrChannel>();
        byte compression = 0;
        int xMin = 0, yMin = 0, xMax = -1, yMax = -1;
        bool hasDataWindow = false;

        while (pos < data.Length)
        {
            if (!TryReadNullTerminatedAscii(data, ref pos, out string attrName))
            {
                error = "Truncated OpenEXR attribute name.";
                return false;
            }

            if (attrName.Length == 0)
                break;

            if (!TryReadNullTerminatedAscii(data, ref pos, out _))
            {
                error = "Truncated OpenEXR attribute type.";
                return false;
            }

            if (pos + 4 > data.Length)
            {
                error = "Truncated OpenEXR attribute size.";
                return false;
            }

            int attrSize = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(pos, 4));
            pos += 4;
            if (attrSize < 0 || attrSize > data.Length - pos)
            {
                error = "Invalid OpenEXR attribute payload size.";
                return false;
            }

            ReadOnlySpan<byte> payload = data.Slice(pos, attrSize);
            pos += attrSize;

            if (attrName == "channels")
            {
                int cp = 0;
                while (cp < payload.Length)
                {
                    if (!TryReadNullTerminatedAscii(payload, ref cp, out string chName))
                        break;
                    if (chName.Length == 0)
                        break;
                    if (cp + 16 > payload.Length)
                    {
                        error = "Truncated OpenEXR channel descriptor.";
                        return false;
                    }

                    int pixelType = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(cp, 4));
                    if (pixelType is not (0 or 1 or 2))
                    {
                        error = $"Unsupported OpenEXR pixel type {pixelType} for '{chName}'.";
                        return false;
                    }
                    int xSampling = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(cp + 8, 4));
                    int ySampling = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(cp + 12, 4));
                    if (xSampling != 1 || ySampling != 1)
                    {
                        error = $"Unsupported OpenEXR channel subsampling ({xSampling}x{ySampling}) for '{chName}'.";
                        return false;
                    }

                    int bytesPerSample = pixelType == 1 ? 2 : 4;
                    channels.Add(new ExrChannel(chName, pixelType, bytesPerSample));
                    cp += 16;
                }
            }
            else if (attrName == "compression" && payload.Length >= 1)
            {
                compression = payload[0];
            }
            else if (attrName == "dataWindow" && payload.Length >= 16)
            {
                xMin = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(0, 4));
                yMin = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(4, 4));
                xMax = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(8, 4));
                yMax = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(12, 4));
                hasDataWindow = true;
            }
        }

        if (!hasDataWindow || channels.Count == 0)
        {
            error = "Missing OpenEXR dataWindow or channels attribute.";
            return false;
        }

        if (compression is not (0 or 1))
        {
            error = $"Unsupported OpenEXR compression mode {compression} (supported: NONE, RLE).";
            return false;
        }

        long widthLong = (long)xMax - xMin + 1;
        long heightLong = (long)yMax - yMin + 1;
        if (widthLong <= 0 || heightLong <= 0 || widthLong > MAX_DIMENSION || heightLong > MAX_DIMENSION || widthLong * heightLong > MAX_PIXELS)
        {
            error = $"Invalid OpenEXR dimensions {widthLong}x{heightLong}.";
            return false;
        }

        int width = (int)widthLong;
        int height = (int)heightLong;

        long bytesPerScanlineLong = 0;
        bool hasHalf = false, hasFloat = false;
        foreach (ExrChannel ch in channels)
        {
            bytesPerScanlineLong += (long)width * ch.BytesPerSample;
            if (ch.PixelType == 1) hasHalf = true;
            else if (ch.PixelType == 2) hasFloat = true;
        }
        if (bytesPerScanlineLong <= 0 || bytesPerScanlineLong > int.MaxValue)
        {
            error = "OpenEXR scanline size out of range.";
            return false;
        }
        int bytesPerScanline = (int)bytesPerScanlineLong;

        long lineOffsetTableBytes = (long)height * 8;
        if (lineOffsetTableBytes > data.Length - pos)
        {
            error = "Truncated OpenEXR scanline offset table.";
            return false;
        }

        long minPayloadPerScanline = compression == 0
            ? bytesPerScanlineLong
            : Math.Min(bytesPerScanlineLong, ((bytesPerScanlineLong + 127) / 128) * 2);
        long minTotalScanlineBytes = (long)height * (8L + minPayloadPerScanline);
        if ((long)(data.Length - pos) - lineOffsetTableBytes < minTotalScanlineBytes)
        {
            error = "Truncated OpenEXR scanline payload.";
            return false;
        }

        var offsets = new ulong[height];
        for (int i = 0; i < height; i++)
        {
            ulong off = BinaryPrimitives.ReadUInt64LittleEndian(data.Slice(pos, 8));
            if (off > (ulong)(data.Length - 8))
            {
                error = "OpenEXR scanline offset out of bounds.";
                return false;
            }
            int spCheck = (int)off;
            int chunkSize = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(spCheck + 4, 4));
            if (chunkSize < 0 || chunkSize > data.Length - (spCheck + 8) || (compression == 0 && chunkSize < bytesPerScanline))
            {
                error = "Truncated OpenEXR scanline payload.";
                return false;
            }
            offsets[i] = off;
            pos += 8;
        }

        var rgba = new float[width * height * 4];
        // Default alpha to 1.0f for images without an A channel
        for (int i = 3; i < rgba.Length; i += 4)
            rgba[i] = 1.0f;

        byte[]? rleScratch = compression == 1 ? new byte[bytesPerScanline] : null;
        byte[]? unpacked = compression == 1 ? new byte[bytesPerScanline] : null;

        for (int row = 0; row < height; row++)
        {
            int sp = (int)offsets[row];
            int y = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(sp, 4));
            int packedSize = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(sp + 4, 4));
            sp += 8;

            int dstY = y - yMin;
            if ((uint)dstY >= (uint)height)
                continue;

            ReadOnlySpan<byte> scanBytes;
            if (compression == 0 || packedSize == bytesPerScanline)
            {
                if (packedSize < bytesPerScanline)
                {
                    error = "Truncated uncompressed OpenEXR scanline.";
                    return false;
                }
                scanBytes = data.Slice(sp, bytesPerScanline);
            }
            else
            {
                if (!TryDecodeExrRle(data.Slice(sp, packedSize), rleScratch!, unpacked!))
                {
                    error = "Corrupt RLE-compressed OpenEXR scanline.";
                    return false;
                }
                scanBytes = unpacked;
            }

            int channelOffset = 0;
            int rowBase = dstY * width * 4;
            foreach (ExrChannel ch in channels)
            {
                int chBytes = width * ch.BytesPerSample;
                int targetSlot = ch.Name switch
                {
                    "R" => 0,
                    "G" => 1,
                    "B" => 2,
                    "A" => 3,
                    "Y" => 4, // Luminance replicated to RGB
                    _ => -1
                };

                if (targetSlot >= 0)
                {
                    ReadOnlySpan<byte> chSpan = scanBytes.Slice(channelOffset, chBytes);
                    for (int x = 0; x < width; x++)
                    {
                        float sample = ch.PixelType switch
                        {
                            1 => (float)BitConverter.UInt16BitsToHalf(BinaryPrimitives.ReadUInt16LittleEndian(chSpan.Slice(x * 2, 2))),
                            2 => BinaryPrimitives.ReadSingleLittleEndian(chSpan.Slice(x * 4, 4)),
                            _ => BinaryPrimitives.ReadUInt32LittleEndian(chSpan.Slice(x * 4, 4)) / (float)uint.MaxValue
                        };

                        int outIdx = rowBase + x * 4;
                        if (targetSlot == 4)
                        {
                            rgba[outIdx] = sample;
                            rgba[outIdx + 1] = sample;
                            rgba[outIdx + 2] = sample;
                        }
                        else
                        {
                            rgba[outIdx + targetSlot] = sample;
                        }
                    }
                }

                channelOffset += chBytes;
            }
        }

        string label = (hasHalf, hasFloat) switch
        {
            (true, false) => "OpenEXR (Half16)",
            (false, true) => "OpenEXR (Float32)",
            _ => "OpenEXR (Mixed)"
        };
        buffer = FromLinearRgba(width, height, rgba, label, isHdrAsset: true);
        return true;
    }

    private static bool TryDecodeExrRle(ReadOnlySpan<byte> packed, byte[] scratch, byte[] output)
    {
        int src = 0;
        int dst = 0;
        while (src < packed.Length && dst < scratch.Length)
        {
            sbyte count = unchecked((sbyte)packed[src++]);
            if (count < 0)
            {
                int lit = -count;
                if (src + lit > packed.Length || dst + lit > scratch.Length)
                    return false;
                packed.Slice(src, lit).CopyTo(scratch.AsSpan(dst, lit));
                src += lit;
                dst += lit;
            }
            else
            {
                int run = count + 1;
                if (src >= packed.Length || dst + run > scratch.Length)
                    return false;
                byte val = packed[src++];
                scratch.AsSpan(dst, run).Fill(val);
                dst += run;
            }
        }

        if (dst != scratch.Length)
            return false;

        // OpenEXR predictor inverse
        for (int i = 1; i < dst; i++)
            scratch[i] = unchecked((byte)(scratch[i - 1] + scratch[i] - 128));

        // OpenEXR byte-reorder inverse
        int half = (dst + 1) / 2;
        int t1 = 0;
        int t2 = half;
        int outPos = 0;
        while (outPos < dst)
        {
            output[outPos++] = scratch[t1++];
            if (outPos < dst)
                output[outPos++] = scratch[t2++];
        }

        return true;
    }

    private static bool TryReadNullTerminatedAscii(ReadOnlySpan<byte> data, ref int pos, out string text)
    {
        int start = pos;
        while (pos < data.Length && data[pos] != 0)
            pos++;

        if (pos >= data.Length)
        {
            text = string.Empty;
            return false;
        }

        text = Encoding.ASCII.GetString(data[start..pos]);
        pos++; // skip null terminator
        return true;
    }
}
