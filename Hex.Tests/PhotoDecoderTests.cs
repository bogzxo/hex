using Hex.Core.Photos;
using Horizon.Graphics;

namespace Hex.Tests;

/// <summary>
/// Hex Photos' decodes, through Windows Imaging Component on Windows and the engine's reader everywhere: the pixels as
/// they were saved, fitted when asked, a JPEG turned by its EXIF orientation, and a file that's no picture said so.
/// </summary>
public sealed class PhotoDecoderTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-photo-decode-" + Guid.NewGuid().ToString("N"));

    public PhotoDecoderTests() => Directory.CreateDirectory(folder);

    public void Dispose() => Directory.Delete(folder, recursive: true);

    private static readonly byte[] Red = [255, 0, 0, 255];
    private static readonly byte[] HalfBlue = [0, 0, 255, 128];

    // The left half opaque red, the right half blue half see-through
    private static byte[] Halves(int width, int height, byte[] left, byte[] right)
    {
        byte[] rgba = new byte[width * height * 4];
        for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
                (x < width / 2 ? left : right).CopyTo(rgba, (y * width + x) * 4);
        return rgba;
    }

    private static byte[] PixelAt(PhotoPixels pixels, int x, int y) => pixels.Rgba.AsSpan((y * pixels.Width + x) * 4, 4).ToArray();

    private static void Near(byte[] expected, byte[] actual, int tolerance)
    {
        for (int i = 0; i < 4; i++)
            Assert.InRange(actual[i], Math.Max(0, expected[i] - tolerance), Math.Min(255, expected[i] + tolerance));
    }

    private string Png(int width, int height)
    {
        string path = Path.Combine(folder, $"halves-{width}x{height}.png");
        ImageFile.SavePng(path, Halves(width, height, Red, HalfBlue), width, height);
        return path;
    }

    // A JPEG red on the left and blue on the right, with an EXIF orientation when it's given one
    private string Jpeg(int width, int height, int orientation)
    {
        using var encoded = new MemoryStream();
        new StbImageWriteSharp.ImageWriter().WriteJpg(Halves(width, height, Red, [0, 0, 255, 255]), width, height,
            StbImageWriteSharp.ColorComponents.RedGreenBlueAlpha, encoded, 95);
        byte[] jpeg = encoded.ToArray();
        string path = Path.Combine(folder, $"turned-{orientation}-{width}x{height}.jpg");
        File.WriteAllBytes(path, orientation == 1 ? jpeg : [.. jpeg[..2], .. PhotoPixelsTests.ExifSegment(orientation), .. jpeg[2..]]);
        return path;
    }

    [Fact]
    public void APngComesBackAsItWasSaved()
    {
        string path = Png(64, 32);
        Assert.True(PhotoDecoder.TryDecode(path, PhotoFit.Whole(16384), out PhotoDecoded? decoded, out string? problem), problem);
        Assert.NotNull(decoded);
        Assert.True(decoded.Full);
        Assert.Equal((64, 32), (decoded.Pixels.Width, decoded.Pixels.Height));
        Assert.Equal(Red, PixelAt(decoded.Pixels, 5, 5));
        Assert.Equal(HalfBlue, PixelAt(decoded.Pixels, 60, 20));
        Assert.Equal("PNG", decoded.Facts.Format);
        Assert.Equal(1, decoded.Facts.Frames);

        PhotoDecoded engine = PhotoDecoder.Engine(path, PhotoFit.Whole(16384));
        Assert.Equal(decoded.Pixels.Rgba, engine.Pixels.Rgba);
    }

    [Fact]
    public void AFittedDecodeIsSmallerAndTheFactsStillSayTheWhole()
    {
        string path = Png(256, 128);
        Assert.True(PhotoDecoder.TryDecode(path, new PhotoFit(32, 32, 16384), out PhotoDecoded? decoded, out string? problem), problem);
        Assert.NotNull(decoded);
        Assert.False(decoded.Full);
        Assert.Equal((32, 16), (decoded.Pixels.Width, decoded.Pixels.Height));
        Assert.Equal((256, 128), (decoded.Facts.Width, decoded.Facts.Height));
        Near(Red, PixelAt(decoded.Pixels, 4, 8), 3);
        Near(HalfBlue, PixelAt(decoded.Pixels, 28, 8), 3);

        PhotoDecoded engine = PhotoDecoder.Engine(path, new PhotoFit(32, 32, 16384));
        Assert.Equal((32, 16), (engine.Pixels.Width, engine.Pixels.Height));
        Near(Red, PixelAt(engine.Pixels, 4, 8), 1);
    }

    [Fact]
    public void AJpegIsTurnedTheWayItsExifSays()
    {
        // Red on the left turned a quarter clockwise is red on top
        string path = Jpeg(64, 32, 6);
        Assert.True(PhotoDecoder.TryDecode(path, PhotoFit.Whole(16384), out PhotoDecoded? decoded, out string? problem), problem);
        Assert.NotNull(decoded);
        Assert.Equal(6, decoded.Facts.Orientation);
        Assert.Equal((32, 64), (decoded.Facts.Width, decoded.Facts.Height));
        Assert.Equal((32, 64), (decoded.Pixels.Width, decoded.Pixels.Height));
        Near(Red, PixelAt(decoded.Pixels, 16, 8), 40);
        Near([0, 0, 255, 255], PixelAt(decoded.Pixels, 16, 56), 40);

        PhotoDecoded engine = PhotoDecoder.Engine(path, PhotoFit.Whole(16384));
        Assert.Equal((32, 64), (engine.Pixels.Width, engine.Pixels.Height));
        Near(Red, PixelAt(engine.Pixels, 16, 8), 40);
    }

    [Fact]
    public void ABigJpegFittedComesOutAtTheFittedSize()
    {
        string path = Jpeg(512, 256, 1);
        Assert.True(PhotoDecoder.TryDecode(path, new PhotoFit(128, 128, 16384), out PhotoDecoded? decoded, out string? problem), problem);
        Assert.NotNull(decoded);
        Assert.Equal((128, 64), (decoded.Pixels.Width, decoded.Pixels.Height));
        Assert.Equal((512, 256), (decoded.Facts.Width, decoded.Facts.Height));
        Near(Red, PixelAt(decoded.Pixels, 10, 32), 40);

        // A fit that isn't the decoder's own fraction is scaled the rest of the way
        Assert.True(PhotoDecoder.TryDecode(path, new PhotoFit(100, 100, 16384), out decoded, out problem), problem);
        Assert.Equal((100, 50), (decoded!.Pixels.Width, decoded.Pixels.Height));
    }

    [Fact]
    public void AFileThatIsNoPictureSaysSo()
    {
        string path = Path.Combine(folder, "fake.png");
        File.WriteAllText(path, "not a picture at all");
        Assert.False(PhotoDecoder.TryDecode(path, PhotoFit.Whole(16384), out PhotoDecoded? decoded, out string? problem));
        Assert.Null(decoded);
        Assert.False(string.IsNullOrEmpty(problem));

        Assert.False(PhotoDecoder.TryDecode(Path.Combine(folder, "missing.jpg"), PhotoFit.Whole(16384), out _, out problem));
        Assert.False(string.IsNullOrEmpty(problem));
    }

    [Fact]
    public void ADecodeNoLongerWantedStops()
    {
        string path = Png(16, 16);
        using var cancelled = new CancellationTokenSource();
        cancelled.Cancel();
        Assert.ThrowsAny<OperationCanceledException>(() => PhotoDecoder.TryDecode(path, PhotoFit.Whole(16384), out _, out _, cancelled.Token));
        Assert.ThrowsAny<OperationCanceledException>(() => PhotoDecoder.Engine(path, PhotoFit.Whole(16384), cancelled.Token));
    }

    [Fact]
    public void APngHasNoThumbnailOfItsOwn()
    {
        Assert.Null(PhotoDecoder.Thumbnail(Png(16, 16)));
    }

    [Fact]
    public void ColourProfilesAndCamerasAreToldApart()
    {
        if (!OperatingSystem.IsWindows())
            return;
        Assert.True(PhotoWic.SaysSrgb("....desc....sRGB IEC61966-2.1...."u8));
        Assert.True(PhotoWic.SaysSrgb([0, (byte)'s', 0, (byte)'R', 0, (byte)'G', 0, (byte)'B']));
        Assert.False(PhotoWic.SaysSrgb("....desc....Display P3...."u8));

        Assert.Equal("Canon EOS R5", PhotoWic.CameraName("Canon", "Canon EOS R5"));
        Assert.Equal("NIKON Z 6", PhotoWic.CameraName("NIKON CORPORATION", "NIKON Z 6"));
        Assert.Equal("Apple iPhone 15 Pro", PhotoWic.CameraName("Apple", "iPhone 15 Pro"));
        Assert.Equal("Sony", PhotoWic.CameraName("Sony\0", ""));
        Assert.Null(PhotoWic.CameraName(null, null));
    }
}
