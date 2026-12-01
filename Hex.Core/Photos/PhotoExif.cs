using System.Buffers.Binary;

namespace Hex.Core.Photos;

/// <summary>
/// The EXIF orientation of a JPEG read off its first bytes, for the engine's reader, which turns nothing (WIC's metadata
/// says it on Windows). Only the orientation: the APP1 segment's TIFF header and the first IFD's tag 274.
/// </summary>
internal static class PhotoExif
{
    /// <summary>How much of a file is read for it, EXIF has to be in the first 64 KB of a JPEG.</summary>
    public const int READ = 64 * 1024;

    private const ushort ORIENTATION = 0x0112;

    /// <summary>A JPEG file's orientation, 1 to 8, or 1 when it says none or it isn't a JPEG.</summary>
    public static int Orientation(string path)
    {
        try
        {
            using FileStream stream = File.OpenRead(path);
            byte[] head = new byte[(int)Math.Min(READ, stream.Length)];
            stream.ReadExactly(head);
            return Orientation(head);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or EndOfStreamException)
        {
            return 1;
        }
    }

    /// <summary>A JPEG's orientation out of its first bytes, 1 when there's none.</summary>
    public static int Orientation(ReadOnlySpan<byte> jpeg)
    {
        if (jpeg.Length < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8)
            return 1;

        int at = 2;
        while (at + 4 <= jpeg.Length)
        {
            if (jpeg[at] != 0xFF)
                return 1;
            byte marker = jpeg[at + 1];
            if (marker == 0xFF)
            {
                at++;
                continue;
            }
            // The picture's data starts, or it ends: no EXIF before it
            if (marker is 0xDA or 0xD9)
                return 1;
            if (marker is >= 0xD0 and <= 0xD7 or 0x01)
            {
                at += 2;
                continue;
            }

            int length = BinaryPrimitives.ReadUInt16BigEndian(jpeg[(at + 2)..]);
            if (length < 2)
                return 1;
            int body = at + 4, end = Math.Min(jpeg.Length, at + 2 + length);
            if (marker == 0xE1 && end - body > 6 && jpeg.Slice(body, 6).SequenceEqual("Exif\0\0"u8))
                return OrientationInTiff(jpeg[(body + 6)..end]);
            at += 2 + length;
        }
        return 1;
    }

    /// <summary>The orientation in a TIFF header's first IFD, 1 when it has none.</summary>
    internal static int OrientationInTiff(ReadOnlySpan<byte> tiff)
    {
        if (tiff.Length < 8)
            return 1;
        bool little;
        if (tiff[0] == 'I' && tiff[1] == 'I')
            little = true;
        else if (tiff[0] == 'M' && tiff[1] == 'M')
            little = false;
        else
            return 1;

        if (Read16(tiff[2..], little) != 42)
            return 1;
        long ifd = Read32(tiff[4..], little);
        if (ifd < 8 || ifd + 2 > tiff.Length)
            return 1;

        int count = Read16(tiff[(int)ifd..], little);
        for (int i = 0; i < count; i++)
        {
            int entry = (int)ifd + 2 + i * 12;
            if (entry + 12 > tiff.Length)
                return 1;
            if (Read16(tiff[entry..], little) != ORIENTATION)
                continue;
            // A SHORT, one of it, kept in the first two bytes of the value
            if (Read16(tiff[(entry + 2)..], little) != 3)
                return 1;
            int value = Read16(tiff[(entry + 8)..], little);
            return value is >= 1 and <= 8 ? value : 1;
        }
        return 1;
    }

    private static int Read16(ReadOnlySpan<byte> at, bool little) =>
        little ? BinaryPrimitives.ReadUInt16LittleEndian(at) : BinaryPrimitives.ReadUInt16BigEndian(at);

    private static long Read32(ReadOnlySpan<byte> at, bool little) =>
        little ? BinaryPrimitives.ReadUInt32LittleEndian(at) : BinaryPrimitives.ReadUInt32BigEndian(at);
}
