using Hex.Core.Photos;
using Hex.Photos;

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
            Assert.True(ready.Wait(TimeSpan.FromSeconds(10)));
            Assert.True(loader.TryTake(out PhotoResult? failed));
            Assert.Null(failed.Decoded);
            Assert.False(string.IsNullOrEmpty(failed.Problem));
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }
}
