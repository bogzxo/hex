namespace Hex.Core.Photos;

/// <summary>
/// Which files are pictures to Hex Photos, by the end of their name. On Windows it is whatever Windows Imaging Component
/// can read, its own codecs and the ones a person installs (HEIC, AVIF, a camera's RAW), and anywhere else what the
/// engine's own reader (stb_image) takes. A file of a kind with no codec on this machine is still listed, its decode
/// fails and says so, the way Explorer lists it with a blank thumbnail.
/// </summary>
internal static class PhotoKinds
{
    /// <summary>What Windows reads out of the box, or with a codec from the Store (HEIF, AVIF, WebP's, RAW).</summary>
    public static readonly IReadOnlySet<string> Windows = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
    {
        ".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".bmp", ".dib", ".gif", ".tif", ".tiff", ".ico", ".webp",
        ".heic", ".heif", ".hif", ".avif", ".jxr", ".wdp", ".hdp", ".dds",
        // Cameras' own, read by the Raw Image Extension
        ".dng", ".cr2", ".cr3", ".crw", ".nef", ".nrw", ".arw", ".srf", ".sr2", ".orf", ".rw2", ".raf", ".pef",
        ".srw", ".x3f", ".3fr", ".erf", ".kdc", ".dcr", ".mrw", ".mos", ".rwl", ".iiq"
    };

    /// <summary>What the engine's own reader takes, everywhere (ImageFile: stb_image, OpenEXR and Radiance HDR).</summary>
    public static readonly IReadOnlySet<string> Engine = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
    {
        ".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".bmp", ".gif", ".tga", ".psd", ".hdr", ".exr"
    };

    /// <summary>The kinds Hex Photos offers to open on Windows, the ones put under its ProgID. RAW and the rest included.</summary>
    public static IEnumerable<string> Registered => Windows;

    /// <summary>Whether the file is a picture Hex Photos shows on this system.</summary>
    public static bool IsPhoto(string? path)
    {
        if (string.IsNullOrEmpty(path))
            return false;
        string extension = Path.GetExtension(path);
        if (extension.Length < 2)
            return false;
        return Engine.Contains(extension) || OperatingSystem.IsWindows() && Windows.Contains(extension);
    }

    /// <summary>Whether a file of this kind is read by the engine's reader rather than Windows', its HDR ones always.</summary>
    public static bool ReadByEngine(string path)
    {
        string extension = Path.GetExtension(path);
        return extension.Equals(".hdr", StringComparison.OrdinalIgnoreCase)
            || extension.Equals(".exr", StringComparison.OrdinalIgnoreCase)
            || extension.Equals(".tga", StringComparison.OrdinalIgnoreCase)
            || extension.Equals(".psd", StringComparison.OrdinalIgnoreCase)
            || !OperatingSystem.IsWindows();
    }

    /// <summary>What a kind is called in the info overlay, JPEG for a .jpg, the end of its name in capitals otherwise.</summary>
    public static string Label(string path)
    {
        string extension = Path.GetExtension(path).TrimStart('.').ToLowerInvariant();
        return extension switch
        {
            "jpg" or "jpeg" or "jpe" or "jfif" => "JPEG",
            "tif" or "tiff" => "TIFF",
            "heic" or "heif" or "hif" => "HEIF",
            "jxr" or "wdp" or "hdp" => "JPEG XR",
            "dib" => "BMP",
            "" => "",
            _ => extension.ToUpperInvariant()
        };
    }
}
