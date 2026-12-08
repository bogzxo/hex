using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Text;

namespace Hex.Core.Photos;

/// <summary>
/// Pictures read through Windows Imaging Component, every kind Windows has a codec for (its own, and HEIF, AVIF, WebP and
/// a camera's RAW once their extensions are installed). One chain per decode, pulled through by a single CopyPixels:
/// the frame (a JPEG made smaller in the decoder itself, by its DCT, when only a fitted look is wanted), its colour turned
/// to sRGB when it carries a profile that isn't, premultiplied and scaled when it's still too big, and handed over as RGBA
/// straight (what Texture.FromPixels takes), the EXIF orientation applied last. COM through the vtables, no runtime COM,
/// which a NativeAOT Hex hasn't. On whatever thread decodes, each with a factory of its own.
/// </summary>
[SupportedOSPlatform("windows")]
internal static unsafe partial class PhotoWic
{
    private static readonly Guid FactoryClass2 = new("317d06e8-5f24-433d-bdf7-79ce68d8abc2");
    private static readonly Guid FactoryClass1 = new("cacaf262-9370-4615-a13b-9f5539da4c0a");
    private static readonly Guid FactoryInterface = new("ec5ec8a9-c395-4314-9c77-54d7a935ff70");
    private static readonly Guid SourceTransformInterface = new("3b16811b-6a43-4ec9-b713-3d5a0c13b940");

    // Pixel formats
    private static readonly Guid Rgba = new("f5c7ad2d-6a8d-43dd-a7a8-a29935261ae9");
    private static readonly Guid Bgra = new("6fddc324-4e03-4bfe-b185-3d77768dc90f");
    private static readonly Guid PremultipliedBgra = new("6fddc324-4e03-4bfe-b185-3d77768dc910");
    private static readonly Guid Bgr24 = new("6fddc324-4e03-4bfe-b185-3d77768dc90c");
    private static readonly Guid Bgr32 = new("6fddc324-4e03-4bfe-b185-3d77768dc90e");
    private static readonly Guid Gray8 = new("6fddc324-4e03-4bfe-b185-3d77768dc908");

    private const uint GENERIC_READ = 0x80000000;
    private const int DECODE_METADATA_ON_DEMAND = 0;
    private const int INTERPOLATION_FANT = 3, INTERPOLATION_HIGH_QUALITY_CUBIC = 4;
    private const int COLOR_CONTEXT_PROFILE = 1, COLOR_CONTEXT_EXIF = 2;
    private const ushort VT_I2 = 2, VT_UI2 = 18, VT_UI4 = 19, VT_LPSTR = 30, VT_LPWSTR = 31, VT_FILETIME = 64;

    // Vtable slots: IUnknown 0-2, then each interface's own in the order wincodec.h declares them
    private const int QUERY_INTERFACE = 0, RELEASE = 2;
    private const int FACTORY_DECODER_FROM_FILENAME = 3, FACTORY_FORMAT_CONVERTER = 10, FACTORY_SCALER = 11,
        FACTORY_COLOR_CONTEXT = 15, FACTORY_COLOR_TRANSFORMER = 16, FACTORY_BITMAP_FROM_MEMORY = 20;
    private const int DECODER_FRAME_COUNT = 12, DECODER_FRAME = 13;
    private const int SOURCE_SIZE = 3, SOURCE_PIXEL_FORMAT = 4, SOURCE_COPY_PIXELS = 7;
    private const int FRAME_QUERY_READER = 8, FRAME_COLOR_CONTEXTS = 9, FRAME_THUMBNAIL = 10;
    private const int INITIALIZE = 8;
    private const int TRANSFORM_COPY_PIXELS = 3, TRANSFORM_CLOSEST_SIZE = 4, TRANSFORM_CLOSEST_FORMAT = 5;
    private const int CONTEXT_FROM_EXIF = 5, CONTEXT_TYPE = 6, CONTEXT_PROFILE_BYTES = 7, CONTEXT_EXIF = 8;
    private const int READER_BY_NAME = 5;

    [ThreadStatic] private static nint factory;
    [ThreadStatic] private static bool comReady;

    /// <summary>
    /// The picture's first frame decoded to fit, its facts with it. Throws <see cref="IOException"/> when Windows can't
    /// read it (no codec, a broken file) and <see cref="OperationCanceledException"/> when the token says it's no longer
    /// wanted, between the steps (a CopyPixels under way runs to its end).
    /// </summary>
    public static PhotoDecoded Decode(string path, PhotoFit fit, CancellationToken token = default)
    {
        using var chain = new Chain();
        nint frame = OpenFrame(path, chain, out uint frames);
        token.ThrowIfCancellationRequested();

        uint width, height;
        Check(((delegate* unmanaged[Stdcall]<nint, uint*, uint*, int>)Slot(frame, SOURCE_SIZE))(frame, &width, &height), "reading its size");
        if (width == 0 || height == 0 || width > int.MaxValue || height > int.MaxValue)
            throw new IOException("It's too big to hold in memory at once.");
        var facts = Facts(path, frame, (int)width, (int)height, (int)frames);

        // What it's decoded at, as stored (the turn comes last)
        var (uprightWidth, uprightHeight) = fit.For(facts.Width, facts.Height);
        var (wantWidth, wantHeight) = PhotoOrientation.Upright(uprightWidth, uprightHeight, facts.Orientation);

        nint source = frame;
        uint sourceWidth = width, sourceHeight = height;
        if (wantWidth < width || wantHeight < height)
        {
            if (Reduced(frame, (uint)wantWidth, (uint)wantHeight, chain, token) is { } reduced)
                (source, sourceWidth, sourceHeight) = reduced;
            token.ThrowIfCancellationRequested();
        }

        source = ToSrgb(frame, source, chain);

        if (wantWidth < sourceWidth || wantHeight < sourceHeight)
        {
            source = Convert(source, PremultipliedBgra, chain);
            source = Scale(source, (uint)wantWidth, (uint)wantHeight, chain);
            sourceWidth = (uint)wantWidth;
            sourceHeight = (uint)wantHeight;
        }

        source = Convert(source, Rgba, chain);
        token.ThrowIfCancellationRequested();

        PhotoPixels stored = Copy(source, sourceWidth, sourceHeight);
        token.ThrowIfCancellationRequested();
        return new PhotoDecoded(PhotoOrientation.Apply(stored, facts.Orientation), facts);
    }

    /// <summary>
    /// The small picture a camera or Windows kept inside the file (a JPEG's EXIF thumbnail, 160 by 120 or so), the right
    /// way up, for a look at once while the real decode runs and for the filmstrip. Null for a file with none.
    /// </summary>
    public static PhotoPixels? Thumbnail(string path)
    {
        using var chain = new Chain();
        nint frame;
        try
        {
            frame = OpenFrame(path, chain, out _);
        }
        catch (IOException)
        {
            return null;
        }

        nint thumbnail;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(frame, FRAME_THUMBNAIL))(frame, &thumbnail) < 0 || thumbnail == 0)
            return null;
        chain.Add(thumbnail);

        uint width, height;
        if (((delegate* unmanaged[Stdcall]<nint, uint*, uint*, int>)Slot(thumbnail, SOURCE_SIZE))(thumbnail, &width, &height) < 0 || width == 0 || height == 0)
            return null;

        try
        {
            nint rgba = Convert(thumbnail, Rgba, chain);
            return PhotoOrientation.Apply(Copy(rgba, width, height), PhotoOrientation.StillToApply(PhotoKinds.Label(path), Orientation(frame)));
        }
        catch (IOException)
        {
            return null;
        }
    }

    // The decoder of the file and its first frame, both kept by the chain
    private static nint OpenFrame(string path, Chain chain, out uint frames)
    {
        nint wic = Factory();
        nint decoder;
        fixed (char* name = path)
            Check(((delegate* unmanaged[Stdcall]<nint, char*, Guid*, uint, int, nint*, int>)Slot(wic, FACTORY_DECODER_FROM_FILENAME))(
                wic, name, null, GENERIC_READ, DECODE_METADATA_ON_DEMAND, &decoder), "opening it");
        chain.Add(decoder);

        uint count;
        Check(((delegate* unmanaged[Stdcall]<nint, uint*, int>)Slot(decoder, DECODER_FRAME_COUNT))(decoder, &count), "counting its frames");
        if (count == 0)
            throw new IOException("It has no pictures in it.");
        frames = count;

        nint frame;
        Check(((delegate* unmanaged[Stdcall]<nint, uint, nint*, int>)Slot(decoder, DECODER_FRAME))(decoder, 0, &frame), "reading its first frame");
        chain.Add(frame);
        return frame;
    }

    /// <summary>
    /// The frame made smaller by its decoder (a JPEG's DCT scaling, a half, a quarter or an eighth), the smallest it can do
    /// that is still at least as big as wanted. Null for a decoder that can't, or when nothing smaller is to be had.
    /// </summary>
    private static (nint Source, uint Width, uint Height)? Reduced(nint frame, uint wantWidth, uint wantHeight, Chain chain, CancellationToken token)
    {
        Guid asked = SourceTransformInterface;
        nint transform;
        if (((delegate* unmanaged[Stdcall]<nint, Guid*, nint*, int>)Slot(frame, QUERY_INTERFACE))(frame, &asked, &transform) < 0 || transform == 0)
            return null;
        chain.Add(transform);

        uint fullWidth, fullHeight;
        if (((delegate* unmanaged[Stdcall]<nint, uint*, uint*, int>)Slot(frame, SOURCE_SIZE))(frame, &fullWidth, &fullHeight) < 0)
            return null;

        // The biggest divisor whose size the decoder can make and still covers what's wanted
        uint width = fullWidth, height = fullHeight;
        foreach (uint divisor in (ReadOnlySpan<uint>)[8, 4, 2])
        {
            uint tryWidth = (fullWidth + divisor - 1) / divisor, tryHeight = (fullHeight + divisor - 1) / divisor;
            if (tryWidth < wantWidth || tryHeight < wantHeight)
                continue;
            if (((delegate* unmanaged[Stdcall]<nint, uint*, uint*, int>)Slot(transform, TRANSFORM_CLOSEST_SIZE))(transform, &tryWidth, &tryHeight) < 0)
                return null;
            if (tryWidth >= wantWidth && tryHeight >= wantHeight && tryWidth < fullWidth)
            {
                width = tryWidth;
                height = tryHeight;
                break;
            }
        }
        if (width == fullWidth)
            return null;

        Guid format = Bgra;
        if (((delegate* unmanaged[Stdcall]<nint, Guid*, int>)Slot(transform, TRANSFORM_CLOSEST_FORMAT))(transform, &format) < 0)
            return null;
        int bytesPerPixel = format == Bgra || format == Bgr32 ? 4 : format == Bgr24 ? 3 : format == Gray8 ? 1 : 0;
        if (bytesPerPixel == 0)
            return null;

        token.ThrowIfCancellationRequested();
        if (width == 0 || height == 0)
            return null;
        long strideLong = ((long)width * bytesPerPixel + 3) & ~3L;
        if (strideLong > uint.MaxValue || height > long.MaxValue / strideLong)
            return null;
        long sizeLong = strideLong * height;
        if (sizeLong <= 0 || sizeLong > PhotoPixels.MAX_PIXEL_BYTES || sizeLong > uint.MaxValue)
            return null;
        uint stride = (uint)strideLong;
        uint size = (uint)sizeLong;
        byte[] pixels = GC.AllocateUninitializedArray<byte>((int)sizeLong);
        nint bitmap;
        fixed (byte* buffer = pixels)
        {
            if (((delegate* unmanaged[Stdcall]<nint, void*, uint, uint, Guid*, int, uint, uint, byte*, int>)Slot(transform, TRANSFORM_COPY_PIXELS))(
                    transform, null, width, height, &format, 0, stride, size, buffer) < 0)
                return null;

            // A bitmap of its own made of them (WIC copies the pixels), what the rest of the chain reads
            nint wic = Factory();
            if (((delegate* unmanaged[Stdcall]<nint, uint, uint, Guid*, uint, uint, byte*, nint*, int>)Slot(wic, FACTORY_BITMAP_FROM_MEMORY))(
                    wic, width, height, &format, stride, size, buffer, &bitmap) < 0)
                return null;
        }
        chain.Add(bitmap);
        return (bitmap, width, height);
    }

    /// <summary>
    /// The pixels turned to sRGB when the frame carries a colour profile that's another (Adobe RGB, Display P3, a
    /// camera's), the source as it is when it has none, says sRGB, or the transform can't be made.
    /// </summary>
    private static nint ToSrgb(nint frame, nint source, Chain chain)
    {
        uint count;
        if (((delegate* unmanaged[Stdcall]<nint, uint, nint*, uint*, int>)Slot(frame, FRAME_COLOR_CONTEXTS))(frame, 0, null, &count) < 0 || count == 0)
            return source;

        nint wic = Factory();
        var contexts = new nint[count];
        for (int i = 0; i < count; i++)
        {
            nint made;
            if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(wic, FACTORY_COLOR_CONTEXT))(wic, &made) < 0)
                return source;
            contexts[i] = made;
            chain.Add(made);
        }

        fixed (nint* list = contexts)
            if (((delegate* unmanaged[Stdcall]<nint, uint, nint*, uint*, int>)Slot(frame, FRAME_COLOR_CONTEXTS))(frame, count, list, &count) < 0 || count == 0)
                return source;

        nint profile = 0;
        nint exifFallback = 0;
        for (int i = 0; i < count; i++)
        {
            nint context = contexts[i];
            int type;
            if (((delegate* unmanaged[Stdcall]<nint, int*, int>)Slot(context, CONTEXT_TYPE))(context, &type) < 0)
                continue;
            if (type == COLOR_CONTEXT_PROFILE)
            {
                if (HasProfileBytes(context))
                {
                    profile = context;
                    break;
                }
            }
            else if (type == COLOR_CONTEXT_EXIF && exifFallback == 0)
            {
                uint space;
                if (((delegate* unmanaged[Stdcall]<nint, uint*, int>)Slot(context, CONTEXT_EXIF))(context, &space) >= 0 && space == 2)
                    exifFallback = context;
            }
        }

        if (profile == 0)
            profile = exifFallback;
        if (profile == 0 || IsSrgb(profile))
            return source;

        nint srgb;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(wic, FACTORY_COLOR_CONTEXT))(wic, &srgb) < 0)
            return source;
        chain.Add(srgb);
        if (((delegate* unmanaged[Stdcall]<nint, uint, int>)Slot(srgb, CONTEXT_FROM_EXIF))(srgb, 1) < 0)
            return source;

        // Straight from what it was decoded as first (a CMYK JPEG wants its own profile on its own pixels), and from
        // BGRA when the transform takes nothing else
        if (Transform(source, profile, srgb, chain) is { } turned)
            return turned;
        try
        {
            nint bgra = Convert(source, Bgra, chain);
            return Transform(bgra, profile, srgb, chain) ?? source;
        }
        catch (IOException)
        {
            return source;
        }
    }

    private static nint? Transform(nint source, nint from, nint to, Chain chain)
    {
        nint wic = Factory();
        nint transform;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(wic, FACTORY_COLOR_TRANSFORMER))(wic, &transform) < 0)
            return null;
        chain.Add(transform);
        Guid format = Bgra;
        return ((delegate* unmanaged[Stdcall]<nint, nint, nint, nint, Guid*, int>)Slot(transform, INITIALIZE))(transform, source, from, to, &format) < 0
            ? null
            : transform;
    }

    private static bool HasProfileBytes(nint context)
    {
        uint size;
        return ((delegate* unmanaged[Stdcall]<nint, uint, byte*, uint*, int>)Slot(context, CONTEXT_PROFILE_BYTES))(context, 0, null, &size) >= 0
            && size > 0 && size <= 4 * 1024 * 1024;
    }

    /// <summary>Whether a colour context is sRGB already: EXIF's colour space 1, or an ICC profile that says so in its description.</summary>
    private static bool IsSrgb(nint context)
    {
        int type;
        if (((delegate* unmanaged[Stdcall]<nint, int*, int>)Slot(context, CONTEXT_TYPE))(context, &type) < 0)
            return true;

        if (type == COLOR_CONTEXT_EXIF)
        {
            uint space;
            return ((delegate* unmanaged[Stdcall]<nint, uint*, int>)Slot(context, CONTEXT_EXIF))(context, &space) < 0 || space == 1;
        }

        if (type != COLOR_CONTEXT_PROFILE)
            return true;

        uint size;
        if (((delegate* unmanaged[Stdcall]<nint, uint, byte*, uint*, int>)Slot(context, CONTEXT_PROFILE_BYTES))(context, 0, null, &size) < 0 || size == 0 || size > 4 * 1024 * 1024)
            return true;
        byte[] bytes = new byte[size];
        fixed (byte* buffer = bytes)
            if (((delegate* unmanaged[Stdcall]<nint, uint, byte*, uint*, int>)Slot(context, CONTEXT_PROFILE_BYTES))(context, size, buffer, &size) < 0)
                return true;
        return SaysSrgb(bytes);
    }

    /// <summary>Whether an ICC profile's bytes name sRGB, in a v2 profile's ASCII description or a v4 one's UTF-16, excluding wide-gamut or linear variants.</summary>
    internal static bool SaysSrgb(ReadOnlySpan<byte> profile)
    {
        // Full ICC profile: verify RGB color space and inspect only its actual 'desc' tag.
        if (profile.Length >= 132 && profile[36..40].SequenceEqual("acsp"u8))
        {
            if (!profile[16..20].SequenceEqual("RGB "u8))
                return false;
            return TryReadIccDescription(profile, out string? desc) && IsSrgbDescription(desc);
        }

        // Raw description span (e.g. unit tests or standalone 'desc' chunks).
        if (profile.IndexOf("\0s\0R\0G\0B"u8) is int utf16At && utf16At >= 0)
        {
            int start = utf16At & 1;
            int byteLen = (profile.Length - start) & ~1;
            if (byteLen > 0)
            {
                string decoded = Encoding.BigEndianUnicode.GetString(profile.Slice(start, byteLen));
                if (IsSrgbDescription(decoded))
                    return true;
            }
        }

        if (profile.IndexOf("sRGB"u8) >= 0)
            return IsSrgbDescription(Encoding.ASCII.GetString(profile));

        return false;
    }

    private static bool TryReadIccDescription(ReadOnlySpan<byte> profile, out string description)
    {
        description = string.Empty;
        uint tagCount = BinaryPrimitives.ReadUInt32BigEndian(profile[128..132]);
        uint maxTags = (uint)((profile.Length - 132) / 12);
        if (tagCount > maxTags)
            tagCount = maxTags;

        for (int i = 0; i < (int)tagCount; i++)
        {
            int entry = 132 + i * 12;
            if (!profile.Slice(entry, 4).SequenceEqual("desc"u8))
                continue;

            uint offset = BinaryPrimitives.ReadUInt32BigEndian(profile.Slice(entry + 4, 4));
            uint size = BinaryPrimitives.ReadUInt32BigEndian(profile.Slice(entry + 8, 4));
            if (size < 12 || (long)offset + size > profile.Length)
                return false;

            ReadOnlySpan<byte> tag = profile.Slice((int)offset, (int)size);
            if (tag[..4].SequenceEqual("desc"u8))
            {
                uint asciiLen = BinaryPrimitives.ReadUInt32BigEndian(tag[8..12]);
                if (asciiLen == 0 || 12L + asciiLen > tag.Length)
                    return false;
                description = Encoding.ASCII.GetString(tag.Slice(12, (int)asciiLen)).TrimEnd('\0', ' ');
                return description.Length > 0;
            }

            if (tag[..4].SequenceEqual("mluc"u8) && tag.Length >= 28)
            {
                uint recordCount = BinaryPrimitives.ReadUInt32BigEndian(tag[8..12]);
                uint recordSize = BinaryPrimitives.ReadUInt32BigEndian(tag[12..16]);
                if (recordCount < 1 || recordSize < 12 || 16L + recordSize > tag.Length)
                    return false;
                uint strLen = BinaryPrimitives.ReadUInt32BigEndian(tag[20..24]);
                uint strOffset = BinaryPrimitives.ReadUInt32BigEndian(tag[24..28]);
                if (strLen == 0 || (long)strOffset + strLen > tag.Length)
                    return false;
                description = Encoding.BigEndianUnicode.GetString(tag.Slice((int)strOffset, (int)strLen)).TrimEnd('\0', ' ');
                return description.Length > 0;
            }
        }

        return false;
    }

    private static bool IsSrgbDescription(string description)
    {
        if (string.IsNullOrWhiteSpace(description))
            return false;

        int at = description.IndexOf("sRGB", StringComparison.OrdinalIgnoreCase);
        if (at < 0)
            return false;
        if (at > 0 && char.IsLetter(description[at - 1]))
            return false;

        foreach (string disqualifier in (ReadOnlySpan<string>)
        [
            "display p3", "dci-p3", "dci p3", "adobe", "prophoto", "rec2020", "rec.2020",
            "bt2020", "bt.2020", "rec709", "rec.709", "bt709", "bt.709", "wide", "romm",
            "aces", "cmyk", "linear", "g10", "gamma 1", "gamma=1", "gamma1",
            "pq", "hlg", "st2084", "2084", "scrgb", "extended", "not srgb", "non-srgb",
            "from srgb", "to srgb"
        ])
        {
            if (description.Contains(disqualifier, StringComparison.OrdinalIgnoreCase))
                return false;
        }

        return !ContainsWord(description, "p3");
    }

    private static bool ContainsWord(string text, string word)
    {
        int index = 0;
        while ((index = text.IndexOf(word, index, StringComparison.OrdinalIgnoreCase)) >= 0)
        {
            bool leftOk = index == 0 || !char.IsLetterOrDigit(text[index - 1]);
            int after = index + word.Length;
            bool rightOk = after >= text.Length || !char.IsLetterOrDigit(text[after]);
            if (leftOk && rightOk)
                return true;
            index = after;
        }
        return false;
    }

    private static nint Convert(nint source, Guid format, Chain chain)
    {
        nint wic = Factory();
        nint converter;
        Check(((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(wic, FACTORY_FORMAT_CONVERTER))(wic, &converter), "making a converter");
        chain.Add(converter);
        Check(((delegate* unmanaged[Stdcall]<nint, nint, Guid*, int, nint, double, int, int>)Slot(converter, INITIALIZE))(
            converter, source, &format, 0, 0, 0.0, 0), "converting its pixels");
        return converter;
    }

    private static nint Scale(nint source, uint width, uint height, Chain chain)
    {
        nint wic = Factory();
        nint scaler;
        Check(((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(wic, FACTORY_SCALER))(wic, &scaler), "making a scaler");
        chain.Add(scaler);
        // High quality cubic where Windows has it (10 and later), Fant's box average otherwise
        if (((delegate* unmanaged[Stdcall]<nint, nint, uint, uint, int, int>)Slot(scaler, INITIALIZE))(scaler, source, width, height, INTERPOLATION_HIGH_QUALITY_CUBIC) >= 0)
            return scaler;
        Check(((delegate* unmanaged[Stdcall]<nint, nint, uint, uint, int, int>)Slot(scaler, INITIALIZE))(scaler, source, width, height, INTERPOLATION_FANT), "scaling it");
        return scaler;
    }

    private static PhotoPixels Copy(nint source, uint width, uint height)
    {
        if (width == 0 || height == 0 || width > int.MaxValue || height > int.MaxValue
            || !PhotoPixels.TryCheckedByteSize((int)width, (int)height, 4, PhotoPixels.MAX_PIXEL_BYTES, out long stride, out long bytes)
            || stride > uint.MaxValue || bytes > uint.MaxValue)
            throw new IOException("It's too big to hold in memory at once.");

        byte[] pixels = GC.AllocateUninitializedArray<byte>((int)bytes);
        fixed (byte* buffer = pixels)
            Check(((delegate* unmanaged[Stdcall]<nint, void*, uint, uint, byte*, int>)Slot(source, SOURCE_COPY_PIXELS))(
                source, null, (uint)stride, (uint)bytes, buffer), "decoding it");
        return new PhotoPixels((int)width, (int)height, pixels);
    }

    /// <summary>What the frame's metadata says, through WIC's photo policies, which read EXIF, XMP and IPTC alike.</summary>
    private static PhotoFacts Facts(string path, nint frame, int width, int height, int frames)
    {
        nint reader;
        int orientation = 1;
        DateTime? taken = null;
        string? camera = null;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(frame, FRAME_QUERY_READER))(frame, &reader) >= 0 && reader != 0)
        {
            try
            {
                orientation = OrientationOf(reader);
                if (Read(reader, "System.Photo.DateTaken") is DateTime at)
                    taken = at;
                string? make = Read(reader, "System.Photo.CameraManufacturer") as string;
                string? model = Read(reader, "System.Photo.CameraModel") as string;
                camera = CameraName(make, model);
            }
            finally
            {
                Release(reader);
            }
        }
        else if (path.EndsWith(".jpg", StringComparison.OrdinalIgnoreCase) || path.EndsWith(".jpeg", StringComparison.OrdinalIgnoreCase))
        {
            orientation = PhotoExif.Orientation(path);
        }

        // A HEIF's or an AVIF's decoder turned it already, its EXIF orientation is a copy of that (PhotoOrientation.AppliedByDecoder)
        string format = PhotoKinds.Label(path);
        orientation = PhotoOrientation.StillToApply(format, orientation);
        var (uprightWidth, uprightHeight) = PhotoOrientation.Upright(width, height, orientation);
        return new PhotoFacts(uprightWidth, uprightHeight, format, Math.Max(1, frames), orientation, taken, camera);
    }

    private static int Orientation(nint frame)
    {
        nint reader;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(frame, FRAME_QUERY_READER))(frame, &reader) < 0 || reader == 0)
            return 1;
        try
        {
            return OrientationOf(reader);
        }
        finally
        {
            Release(reader);
        }
    }

    private static int OrientationOf(nint reader)
    {
        foreach (string name in (ReadOnlySpan<string>)["System.Photo.Orientation", "/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"])
            if (Read(reader, name) is int value)
                return value is >= 1 and <= 8 ? value : 1;
        return 1;
    }

    /// <summary>"Canon EOS R5" out of a make and a model, the make left off when the model says it already.</summary>
    internal static string? CameraName(string? make, string? model)
    {
        make = make?.Trim('\0', ' ');
        model = model?.Trim('\0', ' ');
        if (string.IsNullOrEmpty(model))
            return string.IsNullOrEmpty(make) ? null : make;
        if (string.IsNullOrEmpty(make) || model.StartsWith(make.Split(' ')[0], StringComparison.OrdinalIgnoreCase))
            return model;
        return $"{make} {model}";
    }

    // One metadata value by its query name: a whole number, a string or a time, null for none or another kind
    private static object? Read(nint reader, string name)
    {
        PropVariant value = default;
        int result;
        fixed (char* query = name)
            result = ((delegate* unmanaged[Stdcall]<nint, char*, PropVariant*, int>)Slot(reader, READER_BY_NAME))(reader, query, &value);
        if (result < 0)
            return null;
        try
        {
            return value.Type switch
            {
                VT_UI1 => (int)(byte)value.Value,
                VT_UI2 => (int)(ushort)value.Value,
                VT_I2 => (int)(short)value.Value,
                VT_UI4 => (int)(uint)value.Value,
                VT_LPWSTR when value.Pointer != 0 => Marshal.PtrToStringUni(value.Pointer),
                VT_LPSTR when value.Pointer != 0 => Marshal.PtrToStringAnsi(value.Pointer),
                VT_FILETIME => DateTime.FromFileTimeUtc((long)value.Value).ToLocalTime(),
                _ => null
            };
        }
        catch (ArgumentOutOfRangeException)
        {
            return null;
        }
        finally
        {
            PropVariantClear(&value);
        }
    }

    // PROPVARIANT, its type and the first eight bytes of its value (24 bytes on 64 bits, room enough on 32)
    [StructLayout(LayoutKind.Explicit, Size = 24)]
    private struct PropVariant
    {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(8)] public ulong Value;
        [FieldOffset(8)] public nint Pointer;
    }

    /// <summary>This thread's factory, COM started on it first (multithreaded, unless it's a thread that chose already).</summary>
    private static nint Factory()
    {
        if (factory != 0)
            return factory;

        if (!comReady)
        {
            // S_OK, S_FALSE, or RPC_E_CHANGED_MODE on a thread that's single threaded already, all of them fine for WIC
            _ = CoInitializeEx(0, 0);
            comReady = true;
        }

        nint made;
        Guid interfaceId = FactoryInterface;
        foreach (Guid each in (ReadOnlySpan<Guid>)[FactoryClass2, FactoryClass1])
        {
            Guid classId = each;
            if (CoCreateInstance(&classId, 0, 1, &interfaceId, &made) >= 0 && made != 0)
                return factory = made;
        }
        throw new IOException("Windows Imaging Component isn't there.");
    }

    private static void* Slot(nint instance, int slot) => (*(void***)instance)[slot];

    private static void Release(nint instance)
    {
        if (instance != 0)
            ((delegate* unmanaged[Stdcall]<nint, uint>)Slot(instance, RELEASE))(instance);
    }

    private static void Check(int result, string doing)
    {
        if (result < 0)
            throw new IOException($"Windows couldn't read the picture {doing} (0x{result:X8}).");
    }

    /// <summary>Everything a decode made, released together, last made first.</summary>
    private sealed class Chain : IDisposable
    {
        private readonly List<nint> made = [];

        public void Add(nint instance)
        {
            if (instance != 0)
                made.Add(instance);
        }

        public void Dispose()
        {
            for (int i = made.Count - 1; i >= 0; i--)
                Release(made[i]);
            made.Clear();
        }
    }

    [LibraryImport("ole32.dll")]
    private static partial int CoInitializeEx(nint reserved, uint model);

    [LibraryImport("ole32.dll")]
    private static partial int CoCreateInstance(Guid* classId, nint outer, uint context, Guid* interfaceId, nint* made);

    [LibraryImport("ole32.dll")]
    private static partial int PropVariantClear(PropVariant* value);
}
