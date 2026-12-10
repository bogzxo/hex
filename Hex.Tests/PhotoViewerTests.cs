using System.Buffers.Binary;
using System.Text;

using Hex.Core.Photos;
using Hex.Photos;
using Hex.Shell;

namespace Hex.Tests;

/// <summary>Hex Photos' viewer: the quick look's size, the information it says, and the loader's order of work.</summary>
public sealed class PhotoViewerTests
{
    [Fact]
    public void TheQuickLookIsHalfTheRoom()
    {
        Assert.Equal(new PhotoFit(960, 520, 16384), PhotoScene.QuickLook(1920, 1040, 16384));
        Assert.Equal(new PhotoFit(64, 64, 8192), PhotoScene.QuickLook(10, 10, 8192));
    }

    [Fact]
    [Trait("Category", "Integration")]
    public void ALoaderLetGoOfMidDecodeStopsItsWorkersAndTellsNobodyAfter()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-photo-dispose-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            byte[] pixels = new byte[2048 * 2048 * 4];
            string[] paths = [.. Enumerable.Range(0, 6).Select(i => Path.Combine(folder, $"big{i}.png"))];
            foreach (string path in paths)
                Horizon.Graphics.ImageFile.SavePng(path, pixels, 2048, 2048);

            for (int round = 0; round < 5; round++)
            {
                var ready = new SemaphoreSlim(0);
                var loader = new PhotoLoader(threads: 2) { Ready = () => ready.Release() };
                loader.Want([.. paths.Select(path => new PhotoJob(path, PhotoQuality.Full, PhotoFit.Whole(16384)))]);
                Thread.Sleep(round * 7);
                loader.Dispose();
                // Nothing may touch it after Dispose returned, or this throws on a worker and takes the run down
                ready.Dispose();
                loader.Dispose();
            }
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    [Fact]
    public void TheHdrButtonIsOnlyForPicturesBeyondSdr()
    {
        Assert.False(Hex.Shell.HexPictureView.ShowsHdrControls(null));
        // An 8-bit sRGB picture: nothing to inspect
        byte[] grey = [128, 128, 128, 255, 200, 100, 50, 255];
        Assert.False(Hex.Shell.HexPictureView.ShowsHdrControls(Hex.Shell.HexHdrInspector.FromSrgbRgba8(2, 1, grey)));
        // Light past SDR white, and an HDR file
        Assert.True(Hex.Shell.HexPictureView.ShowsHdrControls(Hex.Shell.HexHdrInspector.FromLinearRgba(1, 1, [4.0f, 4.0f, 4.0f, 1.0f], isHdrAsset: false)));
        Assert.True(Hex.Shell.HexPictureView.ShowsHdrControls(Hex.Shell.HexHdrInspector.FromLinearRgba(1, 1, [0.5f, 0.5f, 0.5f, 1.0f])));
    }

    [Fact]
    public void TheStageIsTheWindowsMaterialOnlyWhereThereIsOne()
    {
        var field = new System.Numerics.Vector4(0.1f, 0.1f, 0.12f, 1.0f);
        Assert.Equal(0.70f, PhotoScene.StageColor("theme", false, "acrylic", true, true, 0.0f, field).W, 3);
        Assert.Equal(1.0f, PhotoScene.StageColor("theme", false, "acrylic", true, true, 1.0f, field).W, 3); // unfocused, faded solid
        Assert.Equal(0.80f, PhotoScene.StageColor("theme", false, "mica", true, false, 0.0f, field).W, 3);
        Assert.Equal(0.80f, PhotoScene.StageColor("theme", false, "glass", false, false, 0.0f, field).W, 3);
        Assert.Equal(1.0f, PhotoScene.StageColor("theme", false, "solid", false, false, 0.0f, field).W, 3);
        Assert.Equal(new System.Numerics.Vector4(0, 0, 0, 1), PhotoScene.StageColor("theme", true, "acrylic", true, true, 0.0f, field));
        Assert.Equal(1.0f, PhotoScene.StageColor("dark", false, "acrylic", true, true, 0.0f, field).W, 3);
        Assert.Equal("theme", Hex.Core.Modules.PhotosModule.Stage.Default);
    }

    [Fact]
    public void HexPhotosSleepsOnlyWhileHexStaysRunningAndItsModuleIsOn()
    {
        Assert.True(PhotoScene.Stays(persistentProcess: true, modulePhotos: true, persistentVariable: null));
        Assert.True(PhotoScene.Stays(persistentProcess: false, modulePhotos: true, persistentVariable: "1"));
        Assert.False(PhotoScene.Stays(persistentProcess: false, modulePhotos: true, persistentVariable: null));
        // The module off: it leaves, asleep or as its window closes, whatever else says stay
        Assert.False(PhotoScene.Stays(persistentProcess: true, modulePhotos: false, persistentVariable: "1"));
    }

    [Fact]
    public void TheInformationSaysSizeKindCameraAndPlace()
    {
        string path = Path.Combine(Path.GetTempPath(), "hex-photo-info-" + Guid.NewGuid().ToString("N") + ".jpg");
        File.WriteAllBytes(path, new byte[3 * 1024 * 1024]);
        try
        {
            var facts = new PhotoFacts(4000, 3000, "JPEG", Taken: new DateTime(2026, 3, 12, 14, 3, 0), Camera: "Canon EOS R5");
            string[] lines = PhotoScene.InfoLines(path, facts, (3, 12));
            Assert.Equal(Path.GetFileName(path), lines[0]);
            Assert.Contains("4000 × 3000", lines[1], StringComparison.Ordinal);
            Assert.Contains("12 MP", lines[1], StringComparison.Ordinal);
            Assert.Contains("JPEG", lines[1], StringComparison.Ordinal);
            Assert.Contains("3.0 MB", lines[1], StringComparison.Ordinal);
            Assert.Contains(lines, line => line.Contains("12 Mar 2026", StringComparison.Ordinal));
            Assert.Contains("Canon EOS R5", lines);
            Assert.Equal("3 of 12", lines[^1]);

            // Facts not known yet (nothing decoded), the size of the file still
            string[] early = PhotoScene.InfoLines(path, null, (1, 1));
            Assert.Equal("3.0 MB", early[1]);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void TheLoaderDecodesWhatIsWantedAndDropsWhatIsNot()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-photo-loader-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string a = Path.Combine(folder, "a.png"), b = Path.Combine(folder, "b.png");
            byte[] pixels = new byte[32 * 16 * 4];
            Array.Fill(pixels, (byte)200);
            Horizon.Graphics.ImageFile.SavePng(a, pixels, 32, 16);
            Horizon.Graphics.ImageFile.SavePng(b, pixels, 32, 16);

            // The loader let go of first (the last declared goes first): its Dispose waits for its worker, so nothing tells the
            // semaphore after; the other way round a late Ready hit a disposed semaphore
            using var ready = new SemaphoreSlim(0);
            using var loader = new PhotoLoader(threads: 1);
            loader.Ready = () => ready.Release();
            loader.Want([new PhotoJob(a, PhotoQuality.Full, PhotoFit.Whole(16384)), new PhotoJob(b, PhotoQuality.Fit, new PhotoFit(8, 8, 0))]);

            List<PhotoResult> results = [];
            while (results.Count < 2 && ready.Wait(TimeSpan.FromSeconds(10)))
                while (loader.TryTake(out PhotoResult? result))
                    results.Add(result);

            Assert.Equal(2, results.Count);
            Assert.Equal((32, 16), (results[0].Decoded!.Pixels.Width, results[0].Decoded!.Pixels.Height));
            Assert.Equal((8, 4), (results[1].Decoded!.Pixels.Width, results[1].Decoded!.Pixels.Height));

            // A file that's no picture comes back as a problem, not a throw
            string bad = Path.Combine(folder, "bad.png");
            File.WriteAllText(bad, "nope");
            loader.Want([new PhotoJob(bad, PhotoQuality.Full, PhotoFit.Whole(16384))]);
            // The two before may have been taken on one telling, which leaves a telling over: waited on by itself it came
            // back at once with nothing to take yet, and the test failed whenever both pictures were ready together
            PhotoResult? failed = null;
            while (failed is null && ready.Wait(TimeSpan.FromSeconds(10)))
                loader.TryTake(out failed);
            Assert.NotNull(failed);
            Assert.Null(failed.Decoded);
            Assert.False(string.IsNullOrEmpty(failed.Problem));
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    [Fact]
    public void Truncated_huge_hdr_and_exr_are_rejected_before_allocating_pixel_buffer()
    {
        byte[] truncatedHdr = Encoding.ASCII.GetBytes("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 16384 +X 3900\n\x02\x02\x0f\x3c\x00");
        long beforeHdr = GC.GetAllocatedBytesForCurrentThread();
        bool hdrOk = HexHdrInspector.TryDecodeRadianceHdr(truncatedHdr, out _, out string? hdrError);
        long hdrAlloc = GC.GetAllocatedBytesForCurrentThread() - beforeHdr;
        Assert.False(hdrOk);
        Assert.False(string.IsNullOrEmpty(hdrError));
        Assert.True(hdrAlloc < 1_000_000L, $"Unexpected allocation {hdrAlloc} bytes for truncated HDR.");

        byte[] truncatedExr = BuildExrHeaderOnly(width: 16384, height: 3900, compression: 1, xSampling: 1);
        long beforeExr = GC.GetAllocatedBytesForCurrentThread();
        bool exrOk = HexHdrInspector.TryDecodeOpenExr(truncatedExr, out _, out string? exrError);
        long exrAlloc = GC.GetAllocatedBytesForCurrentThread() - beforeExr;
        Assert.False(exrOk);
        Assert.False(string.IsNullOrEmpty(exrError));
        Assert.True(exrAlloc < 1_000_000L, $"Unexpected allocation {exrAlloc} bytes for truncated EXR.");

        // Unsupported channel subsampling and overflowing dataWindow are also rejected cleanly.
        byte[] subsampledExr = BuildExrHeaderOnly(width: 4, height: 4, compression: 0, xSampling: 2);
        Assert.False(HexHdrInspector.TryDecodeOpenExr(subsampledExr, out _, out _));

        byte[] overflowExr = BuildExrHeaderOnly(width: 4, height: 4, compression: 0, xSampling: 1, xMin: int.MinValue, xMax: 10);
        Assert.False(HexHdrInspector.TryDecodeOpenExr(overflowExr, out _, out _));
    }

    [Fact]
    public void OpenExr_rle_mode_decodes_incompressible_raw_scanlines()
    {
        // When RLE output >= uncompressed bytesPerScanline, OpenEXR stores the raw scanline with packedSize == bytesPerScanline.
        const int width = 3;
        const int height = 1;
        float[] r = [0.25f, 1.5f, 3.75f];
        float[] g = [0.5f, 0.75f, 2.25f];
        float[] b = [0.125f, 0.25f, 1.0f];

        using var ms = new MemoryStream();
        using var bw = new BinaryWriter(ms, Encoding.ASCII, leaveOpen: true);
        WriteExrHeader(bw, width, height, compression: 1, xSampling: 1, xMin: 0, xMax: width - 1);

        long offsetPos = ms.Position;
        bw.Write(0UL);

        ulong chunkOffset = (ulong)ms.Position;
        int bytesPerScanline = width * 3 * 2;
        bw.Write(0); // y
        bw.Write(bytesPerScanline); // packedSize == bytesPerScanline (uncompressed raw fallback)
        foreach (float[] ch in new[] { b, g, r })
        {
            for (int x = 0; x < width; x++)
                bw.Write(BitConverter.HalfToUInt16Bits((Half)ch[x]));
        }

        ms.Position = offsetPos;
        bw.Write(chunkOffset);

        Assert.True(HexHdrInspector.TryDecodeOpenExr(ms.ToArray(), out HdrImageBuffer decoded, out string? error), error);
        Assert.Equal(width, decoded.Width);
        Assert.Equal(height, decoded.Height);
        Assert.InRange(decoded.LinearRgba[0], 0.24f, 0.26f);
        Assert.InRange(decoded.LinearRgba[4], 1.48f, 1.52f);
        Assert.InRange(decoded.LinearRgba[8], 3.70f, 3.80f);
        Assert.InRange(decoded.LinearRgba[9], 2.20f, 2.30f);
        Assert.InRange(decoded.LinearRgba[10], 0.98f, 1.02f);
    }

    [Fact]
    public void ProbePixel_sanitizes_nan_and_infinity_and_zebras_stay_idle_in_gamut()
    {
        var buffer = HexHdrInspector.FromLinearRgba(3, 1,
        [
            float.NaN, float.PositiveInfinity, float.NegativeInfinity, 1.0f,
            1e38f, 1.0f, 1.0f, 1.0f,
            0.5f, 0.5f, 0.5f, 1.0f
        ]);

        var inspector = new HexHdrInspector { ExposureEv = 6.0f };
        HdrPixelProbe p0 = inspector.ProbePixel(buffer, 0, 0);
        Assert.True(float.IsFinite(p0.R) && float.IsFinite(p0.G) && float.IsFinite(p0.B));
        Assert.True(float.IsFinite(p0.ExposedR) && float.IsFinite(p0.ExposedG) && float.IsFinite(p0.ExposedB));
        Assert.True(float.IsFinite(p0.Luminance) && float.IsFinite(p0.Stops) && float.IsFinite(p0.Nits));
        Assert.DoesNotContain("NaN", HexHdrInspector.FormatProbeTelemetry(p0), StringComparison.Ordinal);

        // Exposure gain overflowing 1e38f * 64 -> Infinity must also stay finite.
        HdrPixelProbe p1 = inspector.ProbePixel(buffer, 1, 0);
        Assert.True(float.IsFinite(p1.ExposedR) && float.IsFinite(p1.Luminance) && float.IsFinite(p1.Stops) && float.IsFinite(p1.Nits));

        // Pure in-gamut SDR image should not advance zebra animation at 0 EV.
        var inGamut = HexHdrInspector.FromSrgbRgba8(2, 1, [64, 128, 192, 255, 200, 150, 100, 255]);
        Assert.False(inGamut.HasOutOfGamutPixels);
        var idleInspector = new HexHdrInspector { OutOfGamutZebras = true };
        idleInspector.SetSource(inGamut);
        Assert.False(idleInspector.AdvanceZebraAnimation(0.5f));
    }

    [Fact]
    public void HexPictureView_clears_hdr_state_when_switching_image_path_to_sdr()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-hdr-switch-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string hdrPath = Path.Combine(folder, "sample.hdr");
            string sdrPath = Path.Combine(folder, "sample.png");
            byte[] hdrBytes = HexHdrInspector.EncodeRadianceHdrRgbe(2, 1, [2.0f, 1.0f, 0.5f, 1.0f, 0.25f, 0.5f, 0.75f, 1.0f]);
            File.WriteAllBytes(hdrPath, hdrBytes);
            File.WriteAllBytes(sdrPath, []);

            var view = new HexPictureView { ImagePath = hdrPath };
            Assert.NotNull(view.Inspector.Source);
            Assert.True(view.HdrInspectorOpen);
            Assert.True(view.HdrControlsShown);

            view.ImagePath = sdrPath;
            Assert.Null(view.Inspector.Source);
            Assert.False(view.HdrInspectorOpen);
            Assert.False(view.HdrControlsShown);

            // Also verify PictureScale <= 0 divide-by-zero guard in Shown/Cover.
            view.PictureScale = 0.0f;
            Assert.True(float.IsFinite(view.Shown));
            view.Cover();
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    private static byte[] BuildExrHeaderOnly(int width, int height, byte compression, int xSampling, int xMin = 0, int? xMax = null)
    {
        using var ms = new MemoryStream();
        using var bw = new BinaryWriter(ms, Encoding.ASCII, leaveOpen: true);
        WriteExrHeader(bw, width, height, compression, xSampling, xMin, xMax ?? (xMin + width - 1));
        return ms.ToArray();
    }

    private static void WriteExrHeader(BinaryWriter bw, int width, int height, byte compression, int xSampling, int xMin, int xMax)
    {
        bw.Write([0x76, 0x2F, 0x31, 0x01]);
        bw.Write(2);

        using (var chMs = new MemoryStream())
        using (var chBw = new BinaryWriter(chMs, Encoding.ASCII, leaveOpen: true))
        {
            foreach (string name in new[] { "B", "G", "R" })
            {
                chBw.Write(Encoding.ASCII.GetBytes(name));
                chBw.Write((byte)0);
                chBw.Write(1); // HALF
                chBw.Write((byte)0);
                chBw.Write([0, 0, 0]);
                chBw.Write(xSampling);
                chBw.Write(1);
            }
            chBw.Write((byte)0);
            WriteExrAttr(bw, "channels", "chlist", chMs.ToArray());
        }

        WriteExrAttr(bw, "compression", "compression", [compression]);

        var box = new byte[16];
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(0, 4), xMin);
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(4, 4), 0);
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(8, 4), xMax);
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(12, 4), height - 1);
        WriteExrAttr(bw, "dataWindow", "box2i", box);
        bw.Write((byte)0);
    }

    private static void WriteExrAttr(BinaryWriter bw, string name, string type, byte[] payload)
    {
        bw.Write(Encoding.ASCII.GetBytes(name));
        bw.Write((byte)0);
        bw.Write(Encoding.ASCII.GetBytes(type));
        bw.Write((byte)0);
        bw.Write(payload.Length);
        bw.Write(payload);
    }
}
