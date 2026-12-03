using System.Buffers.Binary;

using Hex.Core.Photos;

namespace Hex.Tests;

/// <summary>Hex Photos' arithmetic of pixels: how big a picture is decoded, turned the right way up, made smaller, and its EXIF read.</summary>
public sealed class PhotoPixelsTests
{
    [Fact]
    public void APictureFitsTheBoxAndTheGpuButIsNeverMadeBigger()
    {
        Assert.Equal((1440, 1080), new PhotoFit(1920, 1080, 16384).For(4000, 3000));
        Assert.Equal((2048, 1536), PhotoFit.Whole(2048).For(4000, 3000));
        Assert.Equal((640, 480), new PhotoFit(1920, 1080, 16384).For(640, 480));
        Assert.Equal((4000, 3000), PhotoFit.Whole(0).For(4000, 3000));
        // A sliver keeps at least a pixel the short way
        Assert.Equal((10, 1), new PhotoFit(10, 10, 0).For(100000, 1));
        Assert.Equal((0, 0), new PhotoFit(10, 10, 0).For(0, 5));
    }

    // A picture three across and two down whose pixels are numbered 0 to 5, row by row
    private static PhotoPixels Numbered()
    {
        byte[] rgba = new byte[3 * 2 * 4];
        for (int i = 0; i < 6; i++)
            rgba[i * 4] = (byte)i;
        return new PhotoPixels(3, 2, rgba);
    }

    private static int[] Numbers(PhotoPixels pixels) => [.. Enumerable.Range(0, pixels.Width * pixels.Height).Select(i => (int)pixels.Rgba[i * 4])];

    [Theory]
    [InlineData(1, 3, 2, new[] { 0, 1, 2, 3, 4, 5 })]
    [InlineData(2, 3, 2, new[] { 2, 1, 0, 5, 4, 3 })]
    [InlineData(3, 3, 2, new[] { 5, 4, 3, 2, 1, 0 })]
    [InlineData(4, 3, 2, new[] { 3, 4, 5, 0, 1, 2 })]
    [InlineData(5, 2, 3, new[] { 0, 3, 1, 4, 2, 5 })]
    [InlineData(6, 2, 3, new[] { 3, 0, 4, 1, 5, 2 })]
    [InlineData(7, 2, 3, new[] { 5, 2, 4, 1, 3, 0 })]
    [InlineData(8, 2, 3, new[] { 2, 5, 1, 4, 0, 3 })]
    public void EachExifOrientationIsTurnedTheRightWayUp(int orientation, int width, int height, int[] expected)
    {
        PhotoPixels upright = PhotoOrientation.Apply(Numbered(), orientation);
        Assert.Equal((width, height), (upright.Width, upright.Height));
        Assert.Equal(expected, Numbers(upright));
        Assert.Equal((width, height), PhotoOrientation.Upright(3, 2, orientation));
    }

    [Fact]
    public void AHeifsTurnIsItsDecodersAndNotAppliedAgain()
    {
        Assert.True(PhotoOrientation.AppliedByDecoder("HEIF"));
        Assert.True(PhotoOrientation.AppliedByDecoder("AVIF"));
        Assert.False(PhotoOrientation.AppliedByDecoder("JPEG"));
        Assert.Equal(1, PhotoOrientation.StillToApply(PhotoKinds.Label("phone.heic"), 6));
        Assert.Equal(1, PhotoOrientation.StillToApply(PhotoKinds.Label("phone.avif"), 8));
        Assert.Equal(6, PhotoOrientation.StillToApply(PhotoKinds.Label("camera.jpg"), 6));
        Assert.Equal(6, PhotoOrientation.StillToApply(PhotoKinds.Label("scan.tiff"), 6));
    }

    [Fact]
    public void MadeSmallerEachPixelIsTheAverageOfWhatWasUnderIt()
    {
        byte[] rgba = new byte[4 * 2 * 4];
        byte[] reds = [0, 10, 20, 30, 40, 50, 60, 70];
        for (int i = 0; i < reds.Length; i++)
        {
            rgba[i * 4] = reds[i];
            rgba[i * 4 + 3] = 255;
        }

        PhotoPixels small = PhotoScale.Down(new PhotoPixels(4, 2, rgba), 2, 1);
        Assert.Equal((2, 1), (small.Width, small.Height));
        Assert.Equal(25, small.Rgba[0]);
        Assert.Equal(45, small.Rgba[4]);
        Assert.Equal(255, small.Rgba[3]);

        // Asked for bigger it's left as it is
        var same = new PhotoPixels(4, 2, rgba);
        Assert.Same(same, PhotoScale.Down(same, 8, 8));
    }

    [Fact]
    public void AFractionalScaleSharesOutEachSourcePixel()
    {
        var spans = PhotoScale.Spans(3, 2);
        Assert.Equal(0, spans[0].First);
        Assert.Equal(1, spans[1].First);
        foreach (var (_, weights) in spans)
            Assert.Equal(1.0f, weights.Sum(), 4);
        Assert.Equal(2.0f / 3.0f, spans[0].Weights[0], 4);
        Assert.Equal(1.0f / 3.0f, spans[0].Weights[1], 4);
    }

    /// <summary>The APP1 segment of a JPEG that says an orientation, in either byte order.</summary>
    internal static byte[] ExifSegment(int orientation, bool little = true)
    {
        byte[] tiff = new byte[26];
        if (little)
        {
            "II"u8.CopyTo(tiff);
            BinaryPrimitives.WriteUInt16LittleEndian(tiff.AsSpan(2), 42);
            BinaryPrimitives.WriteUInt32LittleEndian(tiff.AsSpan(4), 8);
            BinaryPrimitives.WriteUInt16LittleEndian(tiff.AsSpan(8), 1);
            BinaryPrimitives.WriteUInt16LittleEndian(tiff.AsSpan(10), 0x0112);
            BinaryPrimitives.WriteUInt16LittleEndian(tiff.AsSpan(12), 3);
            BinaryPrimitives.WriteUInt32LittleEndian(tiff.AsSpan(14), 1);
            BinaryPrimitives.WriteUInt16LittleEndian(tiff.AsSpan(18), (ushort)orientation);
        }
        else
        {
            "MM"u8.CopyTo(tiff);
            BinaryPrimitives.WriteUInt16BigEndian(tiff.AsSpan(2), 42);
            BinaryPrimitives.WriteUInt32BigEndian(tiff.AsSpan(4), 8);
            BinaryPrimitives.WriteUInt16BigEndian(tiff.AsSpan(8), 1);
            BinaryPrimitives.WriteUInt16BigEndian(tiff.AsSpan(10), 0x0112);
            BinaryPrimitives.WriteUInt16BigEndian(tiff.AsSpan(12), 3);
            BinaryPrimitives.WriteUInt32BigEndian(tiff.AsSpan(14), 1);
            BinaryPrimitives.WriteUInt16BigEndian(tiff.AsSpan(18), (ushort)orientation);
        }

        byte[] segment = new byte[4 + 6 + tiff.Length];
        segment[0] = 0xFF;
        segment[1] = 0xE1;
        BinaryPrimitives.WriteUInt16BigEndian(segment.AsSpan(2), (ushort)(2 + 6 + tiff.Length));
        "Exif\0\0"u8.CopyTo(segment.AsSpan(4));
        tiff.CopyTo(segment.AsSpan(10));
        return segment;
    }

    [Fact]
    public void AJpegsOrientationIsReadOffItsExif()
    {
        byte[] app0 = [0xFF, 0xE0, 0, 16, .. "JFIF\0"u8, 1, 1, 0, 0, 1, 0, 1, 0, 0];
        byte[] scan = [0xFF, 0xDA, 0, 2];
        Assert.Equal(6, PhotoExif.Orientation([0xFF, 0xD8, .. app0, .. ExifSegment(6), .. scan]));
        Assert.Equal(8, PhotoExif.Orientation([0xFF, 0xD8, .. ExifSegment(8, little: false), .. scan]));
        Assert.Equal(1, PhotoExif.Orientation([0xFF, 0xD8, .. app0, .. scan, .. ExifSegment(6)]));
        Assert.Equal(1, PhotoExif.Orientation([0x89, (byte)'P', (byte)'N', (byte)'G']));
        Assert.Equal(1, PhotoExif.Orientation([0xFF, 0xD8, .. ExifSegment(9)]));
    }

    [Fact]
    public void KindsAreNamedTheWayPeopleKnowThem()
    {
        Assert.Equal("JPEG", PhotoKinds.Label("a.JPG"));
        Assert.Equal("HEIF", PhotoKinds.Label("a.heic"));
        Assert.Equal("PNG", PhotoKinds.Label("a.png"));
        Assert.True(PhotoKinds.IsPhoto("a.Png"));
        Assert.False(PhotoKinds.IsPhoto("a.cs"));
        Assert.False(PhotoKinds.IsPhoto(null));
        Assert.Equal(OperatingSystem.IsWindows(), PhotoKinds.IsPhoto("raw.cr3"));
        Assert.True(PhotoKinds.ReadByEngine("sky.exr"));
    }
}
