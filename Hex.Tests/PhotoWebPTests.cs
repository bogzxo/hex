using System.Buffers.Binary;
using System.Text;

using Hex.Core.Photos;

namespace Hex.Tests;

/// <summary>
/// WebP pictures, still and animated, made here byte by byte (nothing on a machine encodes WebP, WIC can't): lossless
/// VP8L bitstreams of one colour each, every prefix code a single symbol so the pixels take no bits at all, in a RIFF
/// container, the animated one with VP8X, ANIM and an ANMF per frame.
/// </summary>
public sealed class PhotoWebPTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-photo-webp-" + Guid.NewGuid().ToString("N"));

    public PhotoWebPTests() => Directory.CreateDirectory(folder);

    public void Dispose() => Directory.Delete(folder, recursive: true);

    /// <summary>A lossless bitstream (the VP8L chunk's payload) of one colour.</summary>
    internal static byte[] Lossless(int width, int height, byte r, byte g, byte b, byte a)
    {
        var bits = new BitWriter();
        bits.Write(0x2F, 8);
        bits.Write((uint)(width - 1), 14);
        bits.Write((uint)(height - 1), 14);
        bits.Write(a == 255 ? 0u : 1u, 1); // alpha used
        bits.Write(0, 3); // version
        bits.Write(0, 1); // no transform
        bits.Write(0, 1); // no colour cache
        bits.Write(0, 1); // no meta prefix codes
        // Green (and lengths), red, blue, alpha: a simple code of one 8-bit symbol each; distance: one 1-bit symbol 0
        foreach (byte symbol in (ReadOnlySpan<byte>)[g, r, b, a])
        {
            bits.Write(1, 1); // simple
            bits.Write(0, 1); // one symbol
            bits.Write(1, 1); // eight bits
            bits.Write(symbol, 8);
        }
        bits.Write(1, 1);
        bits.Write(0, 1);
        bits.Write(0, 1);
        bits.Write(0, 1);
        return bits.ToArray();
    }

    private static void Chunk(MemoryStream into, string fourCc, ReadOnlySpan<byte> payload)
    {
        into.Write(Encoding.ASCII.GetBytes(fourCc));
        Span<byte> size = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(size, (uint)payload.Length);
        into.Write(size);
        into.Write(payload);
        if (payload.Length % 2 == 1)
            into.WriteByte(0);
    }

    private static byte[] Riff(Action<MemoryStream> chunks)
    {
        using var body = new MemoryStream();
        body.Write("WEBP"u8);
        chunks(body);
        using var file = new MemoryStream();
        file.Write("RIFF"u8);
        Span<byte> size = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(size, (uint)body.Length);
        file.Write(size);
        file.Write(body.ToArray());
        return file.ToArray();
    }

    private static void Put24(Span<byte> at, int value)
    {
        at[0] = (byte)value;
        at[1] = (byte)(value >> 8);
        at[2] = (byte)(value >> 16);
    }

    /// <summary>A still lossless WebP file of one colour.</summary>
    internal static byte[] Still(int width, int height, byte r, byte g, byte b) =>
        Riff(file => Chunk(file, "VP8L", Lossless(width, height, r, g, b, 255)));

    /// <summary>An animated WebP: whole-canvas frames of one colour each with their durations, looping forever.</summary>
    internal static byte[] Animated(int width, int height, params (byte R, byte G, byte B, int Milliseconds)[] frames) =>
        Placed(width, height, [.. frames.Select(frame => (0, 0, width, height, frame.R, frame.G, frame.B, frame.Milliseconds))]);

    /// <summary>An animated WebP whose frames each cover a rectangle of the canvas (x and y even, as WebP keeps them halved).</summary>
    internal static byte[] Placed(int width, int height, (int X, int Y, int Width, int Height, byte R, byte G, byte B, int Milliseconds)[] frames) =>
        Riff(file =>
        {
            byte[] header = new byte[10];
            header[0] = 0x02; // animation
            Put24(header.AsSpan(4), width - 1);
            Put24(header.AsSpan(7), height - 1);
            Chunk(file, "VP8X", header);
            Chunk(file, "ANIM", [0, 0, 0, 0, 0, 0]);
            foreach (var (x, y, w, h, r, g, b, milliseconds) in frames)
            {
                using var frame = new MemoryStream();
                byte[] place = new byte[16];
                Put24(place.AsSpan(0), x / 2);
                Put24(place.AsSpan(3), y / 2);
                Put24(place.AsSpan(6), w - 1);
                Put24(place.AsSpan(9), h - 1);
                Put24(place.AsSpan(12), milliseconds);
                place[15] = 0x02; // no blending, no disposal
                frame.Write(place);
                Chunk(frame, "VP8L", Lossless(w, h, r, g, b, 255));
                Chunk(file, "ANMF", frame.ToArray());
            }
        });

    private sealed class BitWriter
    {
        private readonly List<byte> bytes = [];
        private int used;

        public void Write(uint value, int count)
        {
            for (int i = 0; i < count; i++)
            {
                if (used == 0)
                    bytes.Add(0);
                if (((value >> i) & 1) != 0)
                    bytes[^1] |= (byte)(1 << used);
                used = (used + 1) % 8;
            }
        }

        public byte[] ToArray() => [.. bytes];
    }

    private static byte[] PixelAt(PhotoPixels pixels, int x, int y) => pixels.Rgba.AsSpan((y * pixels.Width + x) * 4, 4).ToArray();

    // Windows decodes WebP with a codec that comes with its desktop editions. Windows Server, GitHub's runner, has only
    // the stub of it, which fails as it starts (0x88982F8B) or is not there at all (0x88982F50): nothing to test there.
    // Any other failure is a failure, and the tests go on to say so
    private bool DecodesWebP()
    {
        if (!OperatingSystem.IsWindows())
            return false;
        string probe = Path.Combine(folder, "probe.webp");
        File.WriteAllBytes(probe, Still(2, 2, 1, 2, 3));
        if (PhotoDecoder.TryDecode(probe, PhotoFit.Whole(16384), out _, out string? problem))
            return true;
        return problem is null || !(problem.Contains("0x88982F8B", StringComparison.OrdinalIgnoreCase) || problem.Contains("0x88982F50", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public void AnAnimatedWebPsSmallerFramesAreDrawnAtTheirPlaceOverWhatWasThere()
    {
        if (!DecodesWebP())
            return;
        string path = Path.Combine(folder, "placed.webp");
        File.WriteAllBytes(path, Placed(8, 6, [(0, 0, 8, 6, 255, 0, 0, 100), (2, 2, 4, 2, 0, 255, 0, 100)]));

        PhotoAnimation? animation = PhotoDecoder.Frames(path, PhotoFit.Whole(16384), 64L * 1024 * 1024);
        Assert.NotNull(animation);
        Assert.Equal((8, 6), (animation.Width, animation.Height));
        Assert.Equal((8, 6), (animation.Frames[1].Width, animation.Frames[1].Height));
        Assert.Equal([0, 255, 0, 255], PixelAt(animation.Frames[1], 3, 3));
        Assert.Equal([255, 0, 0, 255], PixelAt(animation.Frames[1], 0, 0));
        Assert.Equal([255, 0, 0, 255], PixelAt(animation.Frames[1], 7, 5));
    }

    [Fact]
    public void AStillWebPDecodes()
    {
        if (!DecodesWebP())
            return;
        string path = Path.Combine(folder, "still.webp");
        File.WriteAllBytes(path, Still(6, 4, 200, 40, 10));
        Assert.True(PhotoDecoder.TryDecode(path, PhotoFit.Whole(16384), out PhotoDecoded? decoded, out string? problem), problem);
        Assert.Equal((6, 4), (decoded!.Pixels.Width, decoded.Pixels.Height));
        Assert.Equal([200, 40, 10, 255], PixelAt(decoded.Pixels, 3, 2));
        Assert.Equal("WEBP", decoded.Facts.Format);
    }

    [Fact]
    public void AnAnimatedWebPPlaysEveryFrameForItsDuration()
    {
        if (!DecodesWebP())
            return;
        string path = Path.Combine(folder, "spin.webp");
        File.WriteAllBytes(path, Animated(8, 6, (255, 0, 0, 50), (0, 255, 0, 120), (0, 0, 255, 300)));

        // The still is the first frame
        Assert.True(PhotoDecoder.TryDecode(path, PhotoFit.Whole(16384), out PhotoDecoded? still, out string? problem), problem);
        Assert.Equal((8, 6), (still!.Pixels.Width, still.Pixels.Height));
        Assert.Equal([255, 0, 0, 255], PixelAt(still.Pixels, 4, 3));
        Assert.Equal(3, still.Facts.Frames);

        PhotoAnimation? animation = PhotoDecoder.Frames(path, PhotoFit.Whole(16384), 64L * 1024 * 1024);
        Assert.NotNull(animation);
        Assert.Equal(3, animation.Frames.Count);
        Assert.Equal([50, 120, 300], animation.Delays);
        Assert.Equal([255, 0, 0, 255], PixelAt(animation.Frames[0], 4, 3));
        Assert.Equal([0, 255, 0, 255], PixelAt(animation.Frames[1], 4, 3));
        Assert.Equal([0, 0, 255, 255], PixelAt(animation.Frames[2], 4, 3));
    }
}
