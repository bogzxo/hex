using System.Buffers.Binary;
using System.Text;

using Hex.Core.Photos;
using Hex.Photos;

namespace Hex.Tests;

public sealed class PhotosAuditFixesTests
{
    [Fact]
    public void PlanWant_DoesNotExceedTextureBudgetOrThrashOn50MpFolder()
    {
        const long fiftyMpWeight = 250L * 1024 * 1024; // 3 fit in 768 MiB (750 MiB), 4th (1000 MiB) exceeds budget
        var folder = new PhotoFolder(@"C:\photos", _ => true, StringComparer.OrdinalIgnoreCase);
        string[] files = [.. Enumerable.Range(0, 6).Select(i => $@"C:\photos\img{i}.jpg")];
        folder.Arrange(files, files[2]);

        var cache = new PhotoCache<PhotoCacheKey, long>(PhotoScene.TEXTURE_BUDGET, w => w, PhotoCacheKeyComparer.Instance);
        var knownFull = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
        foreach (string f in files)
            knownFull[f] = fiftyMpWeight;

        var quick = new PhotoFit(960, 540, 16384);
        var whole = PhotoFit.Whole(16384);

        cache.Put(new PhotoCacheKey(files[2], PhotoQuality.Full), fiftyMpWeight);

        PhotoWantPlan plan = PhotoBudget.PlanWant(
            folder, PhotoScene.TEXTURE_BUDGET, quick, whole, ahead: 2, behind: 1, includeNeighbours: true,
            _ => false,
            k => cache.TryPeek(k, out long w) ? w : null,
            _ => false,
            p => knownFull.TryGetValue(p, out long w) ? w : null);

        // Around(2, 1) from index 2 yields: 3 (+1), 1 (-1), 4 (+2).
        // 2 (250M) + 3 (250M) + 1 (250M) = 750M <= 768M; 4 at Full would be 1000M > 768M so it falls back to Fit.
        Assert.Contains(new PhotoJob(files[3], PhotoQuality.Full, whole), plan.Jobs);
        Assert.Contains(new PhotoJob(files[1], PhotoQuality.Full, whole), plan.Jobs);
        Assert.DoesNotContain(new PhotoJob(files[4], PhotoQuality.Full, whole), plan.Jobs);
        Assert.Contains(new PhotoJob(files[4], PhotoQuality.Fit, quick), plan.Jobs);

        List<PhotoCacheKey> evicted = [];
        cache.Evicted = (k, _) => evicted.Add(k);
        cache.Put(new PhotoCacheKey(files[3], PhotoQuality.Full), fiftyMpWeight);
        cache.Put(new PhotoCacheKey(files[1], PhotoQuality.Full), fiftyMpWeight);
        cache.Put(new PhotoCacheKey(files[4], PhotoQuality.Fit), PhotoBudget.EstimateFitBytes(quick));

        Assert.Empty(evicted);
        Assert.True(cache.Weight <= PhotoScene.TEXTURE_BUDGET);

        // Next tick PlanWant settles with zero jobs — no infinite decode-upload-evict thrash loop.
        PhotoWantPlan settled = PhotoBudget.PlanWant(
            folder, PhotoScene.TEXTURE_BUDGET, quick, whole, ahead: 2, behind: 1, includeNeighbours: true,
            _ => false,
            k => cache.TryPeek(k, out long w) ? w : null,
            _ => false,
            p => knownFull.TryGetValue(p, out long w) ? w : null);
        Assert.Empty(settled.Jobs);
    }

    [Fact]
    public void PlanWant_DoesNotPrefetchNeighboursWhenCurrentExceedsBudget()
    {
        const long hugeWeight = 800L * 1024 * 1024;
        var folder = new PhotoFolder(@"C:\photos", _ => true, StringComparer.OrdinalIgnoreCase);
        string[] files = [@"C:\photos\a.jpg", @"C:\photos\b.jpg"];
        folder.Arrange(files, files[0]);

        var cache = new PhotoCache<PhotoCacheKey, long>(PhotoScene.TEXTURE_BUDGET, w => w, PhotoCacheKeyComparer.Instance);
        cache.Put(new PhotoCacheKey(files[0], PhotoQuality.Full), hugeWeight);

        PhotoWantPlan plan = PhotoBudget.PlanWant(
            folder, PhotoScene.TEXTURE_BUDGET, new PhotoFit(960, 540, 16384), PhotoFit.Whole(16384),
            ahead: 2, behind: 1, includeNeighbours: true,
            _ => false,
            k => cache.TryPeek(k, out long w) ? w : null,
            _ => false,
            _ => null);

        Assert.Empty(plan.Jobs);
        Assert.False(PhotoBudget.CanFitNeighbour(
            files[0], files[1], 1024 * 1024, plan.PriorityOrder, PhotoScene.TEXTURE_BUDGET,
            k => cache.TryPeek(k, out long w) ? w : null, _ => hugeWeight));
    }

    [Fact]
    public void ShouldKeepTexture_PreservesUntouchedLruEntriesWhileDroppingSupersededFit()
    {
        var cache = new PhotoCache<PhotoCacheKey, long>(100, w => w, PhotoCacheKeyComparer.Instance);
        var aFull = new PhotoCacheKey(@"C:\photos\a.jpg", PhotoQuality.Full);
        var bFull = new PhotoCacheKey(@"C:\photos\b.jpg", PhotoQuality.Full);
        var cFit = new PhotoCacheKey(@"C:\photos\c.jpg", PhotoQuality.Fit);
        var cFull = new PhotoCacheKey(@"C:\photos\c.jpg", PhotoQuality.Full);
        var dFull = new PhotoCacheKey(@"C:\photos\d.jpg", PhotoQuality.Full);

        cache.Put(aFull, 30);
        cache.Put(bFull, 30);
        cache.Put(cFit, 10);
        cache.Put(cFull, 30);

        cache.Keep(k => PhotoBudget.ShouldKeepTexture(k, cache.Contains));

        Assert.False(cache.Contains(cFit));
        Assert.True(cache.Contains(aFull));
        Assert.True(cache.Contains(bFull));
        Assert.True(cache.Contains(cFull));

        // Exceeding budget (90 + 30 = 120 > 100) evicts LRU entry aFull while preserving bFull and cFull.
        cache.Put(dFull, 30);
        Assert.False(cache.Contains(aFull));
        Assert.True(cache.Contains(bFull));
        Assert.True(cache.Contains(cFull));
        Assert.True(cache.Contains(dFull));
    }

    [Fact]
    public void PlanWant_SkipsDuplicateFullWhenFitAlreadyDecodedFullResolution()
    {
        var folder = new PhotoFolder(@"C:\photos", _ => true, StringComparer.OrdinalIgnoreCase);
        string small = @"C:\photos\small.png";
        folder.Arrange([small], small);

        var cache = new PhotoCache<PhotoCacheKey, long>(PhotoScene.TEXTURE_BUDGET, w => w, PhotoCacheKeyComparer.Instance);
        var quick = new PhotoFit(960, 540, 16384);
        var whole = PhotoFit.Whole(16384);

        // Initially only Fit is queued (no simultaneous Full decode).
        PhotoWantPlan initial = PhotoBudget.PlanWant(
            folder, PhotoScene.TEXTURE_BUDGET, quick, whole, 2, 1, includeNeighbours: false,
            _ => false, k => cache.TryPeek(k, out long w) ? w : null, _ => false, _ => null);
        PhotoJob onlyJob = Assert.Single(initial.Jobs);
        Assert.Equal(PhotoQuality.Fit, onlyJob.Quality);

        // Small image: Fit returned decoded.Full == true, so it was promoted to Full in cache -> zero further jobs.
        cache.Put(new PhotoCacheKey(small, PhotoQuality.Full), 400 * 300 * 4 * 4 / 3);
        PhotoWantPlan afterSmall = PhotoBudget.PlanWant(
            folder, PhotoScene.TEXTURE_BUDGET, quick, whole, 2, 1, includeNeighbours: false,
            _ => false, k => cache.TryPeek(k, out long w) ? w : null, _ => false, _ => null);
        Assert.Empty(afterSmall.Jobs);

        // Large image: Fit was not full resolution, so Fit is cached and Full is then queued.
        cache.Clear();
        cache.Put(new PhotoCacheKey(small, PhotoQuality.Fit), 960 * 540 * 4 * 4 / 3);
        PhotoWantPlan afterLargeFit = PhotoBudget.PlanWant(
            folder, PhotoScene.TEXTURE_BUDGET, quick, whole, 2, 1, includeNeighbours: false,
            _ => false, k => cache.TryPeek(k, out long w) ? w : null, _ => false, _ => null);
        PhotoJob fullJob = Assert.Single(afterLargeFit.Jobs);
        Assert.Equal(PhotoQuality.Full, fullJob.Quality);
    }

    [Fact]
    public void PhotoCanvas_PorterDuffSourceOverAndReplaceAndDisposalWorkCorrectly()
    {
        var canvas = new PhotoCanvas(2, 1);

        // Frame 0: opaque blue across [2x1], disposal=1 (none).
        byte[] seen0 = canvas.Draw(new PhotoPixels(2, 1, [0, 0, 255, 255, 0, 0, 255, 255]), 0, 0, disposal: 1, blend: true);
        Assert.Equal([0, 0, 255, 255], seen0[..4]);

        // Frame 1: semi-transparent red over (0,0) with Porter-Duff source-over, disposal=3 (restore previous).
        byte[] seen1 = canvas.Draw(new PhotoPixels(1, 1, [255, 0, 0, 128]), 0, 0, disposal: 3, blend: true);
        Assert.InRange(seen1[0], (byte)127, (byte)129);
        Assert.Equal(0, seen1[1]);
        Assert.InRange(seen1[2], (byte)126, (byte)128);
        Assert.Equal(255, seen1[3]);
        Assert.Equal([0, 0, 255, 255], seen1[4..8]);

        // Frame 2: transparent pixel over (1,0) with source-over verifies Frame 1 was restored to opaque blue at (0,0).
        // Disposal=2 (background) on (1,0) clears (1,0) after snapshot.
        byte[] seen2 = canvas.Draw(new PhotoPixels(1, 1, [0, 0, 0, 0]), 1, 0, disposal: 2, blend: true);
        Assert.Equal([0, 0, 255, 255], seen2[..4]);
        Assert.Equal([0, 0, 255, 255], seen2[4..8]);

        // Frame 3: verify (1,0) was cleared to transparent by Frame 2's disposal=2, then test replace (blend=false)
        // overwriting opaque blue at (0,0) with transparent [0, 0, 0, 0].
        byte[] seen3 = canvas.Draw(new PhotoPixels(1, 1, [0, 0, 0, 0]), 0, 0, disposal: 1, blend: false);
        Assert.Equal([0, 0, 0, 0], seen3[..4]);
        Assert.Equal([0, 0, 0, 0], seen3[4..8]);
    }

    [Fact]
    public void PhotoCanvas_PorterDuffSourceOverBlendsSemiTransparentOverSemiTransparent()
    {
        var canvas = new PhotoCanvas(1, 1);
        canvas.Draw(new PhotoPixels(1, 1, [200, 100, 50, 128]), 0, 0, disposal: 1, blend: true);
        byte[] seen = canvas.Draw(new PhotoPixels(1, 1, [40, 80, 160, 128]), 0, 0, disposal: 1, blend: true);

        Assert.InRange(seen[0], (byte)93, (byte)95);
        Assert.InRange(seen[1], (byte)86, (byte)88);
        Assert.InRange(seen[2], (byte)122, (byte)124);
        Assert.InRange(seen[3], (byte)191, (byte)193);
    }

    [Fact]
    public void PhotoAnimationMetadata_ParsesWebPFlagsAndLoopCounts()
    {
        byte[] webp = BuildWebPContainer(16, 12, loopCount: 3,
        [
            (0, 0, 16, 12, 80, 0x00),  // blend=true, disposal=1
            (2, 4, 8, 6, 120, 0x03)    // blend=false (replace), disposal=2 (background)
        ]);

        WebPAnimationMeta? meta = PhotoAnimationMetadata.ReadWebP(webp);
        Assert.NotNull(meta);
        Assert.Equal(16, meta.CanvasWidth);
        Assert.Equal(12, meta.CanvasHeight);
        Assert.Equal(3, meta.LoopCount);
        Assert.Equal(2, meta.Frames.Count);
        Assert.Equal(new WebPFrameMeta(0, 0, 16, 12, 80, Blend: true, Disposal: 1), meta.Frames[0]);
        Assert.Equal(new WebPFrameMeta(2, 4, 8, 6, 120, Blend: false, Disposal: 2), meta.Frames[1]);

        Assert.Equal(0, PhotoAnimationMetadata.ReadGifLoopCount(BuildGifHeader(hasNetscape: true, repeats: 0)));
        Assert.Equal(4, PhotoAnimationMetadata.ReadGifLoopCount(BuildGifHeader(hasNetscape: true, repeats: 3)));
        Assert.Equal(1, PhotoAnimationMetadata.ReadGifLoopCount(BuildGifHeader(hasNetscape: false, repeats: 0)));
    }

    [Fact]
    public void OverflowGuards_RejectInvalidAndOverflowingPixelDimensions()
    {
        Assert.False(PhotoPixels.TryCheckedByteSize(32768, 32768, 4, PhotoPixels.MAX_PIXEL_BYTES, out _, out _));
        Assert.False(PhotoPixels.TryCheckedByteSize(46341, 46341, 4, Array.MaxLength, out _, out _));
        Assert.False(PhotoPixels.TryCheckedByteSize(0, 100, 4, PhotoPixels.MAX_PIXEL_BYTES, out _, out _));
        Assert.False(PhotoPixels.TryCheckedByteSize(-10, -10, 4, PhotoPixels.MAX_PIXEL_BYTES, out _, out _));

        Assert.Throws<ArgumentOutOfRangeException>(() => new PhotoCanvas(32768, 32768));
        Assert.Throws<ArgumentOutOfRangeException>(() => new PhotoCanvas(PhotoCanvas.MAX_CANVAS_DIMENSION + 1, 10));
        Assert.Throws<ArgumentOutOfRangeException>(() => PhotoScale.Down(new PhotoPixels(32768, 32768, new byte[16]), 16384, 16384));
        Assert.Throws<ArgumentOutOfRangeException>(() => PhotoOrientation.Apply(new PhotoPixels(32768, 32768, new byte[16]), 6));
    }

    [Fact]
    public void SaysSrgb_RejectsWideGamutAndLinearProfilesMentioningSrgb()
    {
        Assert.True(PhotoWic.SaysSrgb("....desc....sRGB IEC61966-2.1...."u8));
        Assert.True(PhotoWic.SaysSrgb([0, (byte)'s', 0, (byte)'R', 0, (byte)'G', 0, (byte)'B']));

        Assert.False(PhotoWic.SaysSrgb("....desc....Display P3...."u8));
        Assert.False(PhotoWic.SaysSrgb("....desc....Display P3 (sRGB)...."u8));
        Assert.False(PhotoWic.SaysSrgb("....desc....Linear sRGB...."u8));
        Assert.False(PhotoWic.SaysSrgb("....desc....sRGB-elle-V4-g10.icc...."u8));
        Assert.False(PhotoWic.SaysSrgb("....desc....Adobe RGB (sRGB compatible)...."u8));
        Assert.False(PhotoWic.SaysSrgb("....desc....Extended sRGB...."u8));
        Assert.False(PhotoWic.SaysSrgb("....desc....scRGB...."u8));

        // Full ICC v2 profile where 'desc' is Display P3 even though another tag mentions sRGB.
        Assert.False(PhotoWic.SaysSrgb(BuildIccProfileV2("RGB ", "Display P3", extraCprt: "Converted from sRGB")));
        // Full ICC v2 CMYK profile must not be treated as sRGB.
        Assert.False(PhotoWic.SaysSrgb(BuildIccProfileV2("CMYK", "sRGB")));
        // Full ICC v4 profile with mluc UTF-16BE description.
        Assert.True(PhotoWic.SaysSrgb(BuildIccProfileV4("RGB ", "sRGB IEC61966-2.1")));
    }

    [Fact]
    public void PhotoScaleDown_UsesPremultipliedAlphaWithoutDarkHaloOrTransparentBleed()
    {
        // Opaque red next to transparent green (dirty RGB): straight averaging produces [128, 128, 0, 128];
        // premultiplied downscaling produces [255, 0, 0, 128].
        var dirtyEdge = new PhotoPixels(2, 1, [255, 0, 0, 255, 0, 255, 0, 0]);
        PhotoPixels scaledDirty = PhotoScale.Down(dirtyEdge, 1, 1);
        Assert.Equal([255, 0, 0, 128], scaledDirty.Rgba);

        // Opaque red next to transparent black: no dark fringe halo.
        var blackEdge = new PhotoPixels(2, 1, [255, 0, 0, 255, 0, 0, 0, 0]);
        PhotoPixels scaledBlack = PhotoScale.Down(blackEdge, 1, 1);
        Assert.Equal([255, 0, 0, 128], scaledBlack.Rgba);

        // Fully transparent pixels collapse cleanly to [0, 0, 0, 0].
        var allTransparent = new PhotoPixels(2, 1, [255, 255, 255, 0, 10, 20, 30, 0]);
        PhotoPixels scaledTransparent = PhotoScale.Down(allTransparent, 1, 1);
        Assert.Equal([0, 0, 0, 0], scaledTransparent.Rgba);
    }

    private static byte[] BuildWebPContainer(int width, int height, int loopCount,
        (int X, int Y, int W, int H, int Duration, byte Flags)[] frames)
    {
        using var body = new MemoryStream();
        body.Write("WEBP"u8);

        byte[] vp8x = new byte[10];
        vp8x[0] = 0x02;
        WriteUInt24(vp8x.AsSpan(4), width - 1);
        WriteUInt24(vp8x.AsSpan(7), height - 1);
        WriteChunk(body, "VP8X", vp8x);

        byte[] anim = new byte[6];
        BinaryPrimitives.WriteUInt16LittleEndian(anim.AsSpan(4), (ushort)loopCount);
        WriteChunk(body, "ANIM", anim);

        foreach (var f in frames)
        {
            byte[] anmf = new byte[16];
            WriteUInt24(anmf.AsSpan(0), f.X / 2);
            WriteUInt24(anmf.AsSpan(3), f.Y / 2);
            WriteUInt24(anmf.AsSpan(6), f.W - 1);
            WriteUInt24(anmf.AsSpan(9), f.H - 1);
            WriteUInt24(anmf.AsSpan(12), f.Duration);
            anmf[15] = f.Flags;
            WriteChunk(body, "ANMF", anmf);
        }

        using var riff = new MemoryStream();
        riff.Write("RIFF"u8);
        Span<byte> size = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(size, (uint)body.Length);
        riff.Write(size);
        riff.Write(body.ToArray());
        return riff.ToArray();
    }

    private static void WriteChunk(Stream into, string fourCc, ReadOnlySpan<byte> payload)
    {
        into.Write(Encoding.ASCII.GetBytes(fourCc));
        Span<byte> size = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(size, (uint)payload.Length);
        into.Write(size);
        into.Write(payload);
        if ((payload.Length & 1) == 1)
            into.WriteByte(0);
    }

    private static void WriteUInt24(Span<byte> dst, int value)
    {
        dst[0] = (byte)value;
        dst[1] = (byte)(value >> 8);
        dst[2] = (byte)(value >> 16);
    }

    private static byte[] BuildGifHeader(bool hasNetscape, ushort repeats)
    {
        using var ms = new MemoryStream();
        ms.Write("GIF89a"u8);
        ms.Write([4, 0, 4, 0, 0x00, 0, 0]);
        if (hasNetscape)
        {
            ms.Write([0x21, 0xFF, 11]);
            ms.Write("NETSCAPE2.0"u8);
            ms.Write([3, 1, (byte)repeats, (byte)(repeats >> 8), 0]);
        }
        ms.WriteByte(0x2C);
        return ms.ToArray();
    }

    private static byte[] BuildIccProfileV2(string colorSpace, string description, string? extraCprt = null)
    {
        byte[] ascii = Encoding.ASCII.GetBytes(description + "\0");
        byte[] descTag = new byte[12 + ascii.Length];
        Encoding.ASCII.GetBytes("desc").CopyTo(descTag, 0);
        BinaryPrimitives.WriteUInt32BigEndian(descTag.AsSpan(8), (uint)ascii.Length);
        ascii.CopyTo(descTag, 12);

        byte[]? cprtTag = null;
        if (extraCprt is not null)
        {
            byte[] cprtBytes = Encoding.ASCII.GetBytes(extraCprt + "\0");
            cprtTag = new byte[8 + cprtBytes.Length];
            Encoding.ASCII.GetBytes("text").CopyTo(cprtTag, 0);
            cprtBytes.CopyTo(cprtTag, 8);
        }

        int tagCount = cprtTag is null ? 1 : 2;
        int descOffset = 132 + tagCount * 12;
        int totalSize = descOffset + descTag.Length + (cprtTag?.Length ?? 0);
        byte[] profile = new byte[totalSize];
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(0), (uint)totalSize);
        Encoding.ASCII.GetBytes(colorSpace).CopyTo(profile, 16);
        Encoding.ASCII.GetBytes("acsp").CopyTo(profile, 36);
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(128), (uint)tagCount);

        Encoding.ASCII.GetBytes("desc").CopyTo(profile, 132);
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(136), (uint)descOffset);
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(140), (uint)descTag.Length);
        descTag.CopyTo(profile, descOffset);

        if (cprtTag is not null)
        {
            int cprtOffset = descOffset + descTag.Length;
            Encoding.ASCII.GetBytes("cprt").CopyTo(profile, 144);
            BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(148), (uint)cprtOffset);
            BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(152), (uint)cprtTag.Length);
            cprtTag.CopyTo(profile, cprtOffset);
        }

        return profile;
    }

    private static byte[] BuildIccProfileV4(string colorSpace, string description)
    {
        byte[] utf16 = Encoding.BigEndianUnicode.GetBytes(description);
        byte[] mlucTag = new byte[28 + utf16.Length];
        Encoding.ASCII.GetBytes("mluc").CopyTo(mlucTag, 0);
        BinaryPrimitives.WriteUInt32BigEndian(mlucTag.AsSpan(8), 1);
        BinaryPrimitives.WriteUInt32BigEndian(mlucTag.AsSpan(12), 12);
        Encoding.ASCII.GetBytes("enUS").CopyTo(mlucTag, 16);
        BinaryPrimitives.WriteUInt32BigEndian(mlucTag.AsSpan(20), (uint)utf16.Length);
        BinaryPrimitives.WriteUInt32BigEndian(mlucTag.AsSpan(24), 28);
        utf16.CopyTo(mlucTag, 28);

        int descOffset = 132 + 12;
        int totalSize = descOffset + mlucTag.Length;
        byte[] profile = new byte[totalSize];
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(0), (uint)totalSize);
        Encoding.ASCII.GetBytes(colorSpace).CopyTo(profile, 16);
        Encoding.ASCII.GetBytes("acsp").CopyTo(profile, 36);
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(128), 1);
        Encoding.ASCII.GetBytes("desc").CopyTo(profile, 132);
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(136), (uint)descOffset);
        BinaryPrimitives.WriteUInt32BigEndian(profile.AsSpan(140), (uint)mlucTag.Length);
        mlucTag.CopyTo(profile, descOffset);
        return profile;
    }
}
