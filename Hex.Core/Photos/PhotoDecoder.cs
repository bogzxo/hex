using Horizon.Graphics;

namespace Hex.Core.Photos;

/// <summary>
/// A picture's pixels for Hex Photos, off the simulation thread (the texture is made of them later, on the thread that
/// draws). Windows Imaging Component on Windows, the engine's own reader everywhere else and for the kinds only it reads
/// (Radiance HDR and OpenEXR tone-mapped, TGA, PSD), and for a JPEG, PNG, BMP or GIF Windows failed on.
/// </summary>
internal static class PhotoDecoder
{
    /// <summary>
    /// Decodes a picture to fit, the right way up. False with what went wrong when it can't be read. Throws
    /// <see cref="OperationCanceledException"/> when the token says it's not wanted any more (walked past).
    /// </summary>
    public static bool TryDecode(string path, PhotoFit fit, out PhotoDecoded? decoded, out string? problem, CancellationToken token = default)
    {
        decoded = null;
        problem = null;
        if (OperatingSystem.IsWindows() && !PhotoKinds.ReadByEngine(path))
        {
            try
            {
                decoded = PhotoWic.Decode(path, fit, token);
                return true;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or OutOfMemoryException)
            {
                problem = e.Message;
                if (!PhotoKinds.Engine.Contains(Path.GetExtension(path)))
                    return false;
            }
        }

        try
        {
            decoded = Engine(path, fit, token);
            problem = null;
            return true;
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            // stb says what it didn't like with exceptions of its own kinds, Windows' reason first when it tried
            problem ??= e.Message;
            return false;
        }
    }

    /// <summary>Whether a kind of picture can move (GIF, WebP), the only ones whose frames are played rather than paged.</summary>
    public static bool CanAnimate(string path) =>
        Path.GetExtension(path).Equals(".gif", StringComparison.OrdinalIgnoreCase) || Path.GetExtension(path).Equals(".webp", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// An animated GIF or WebP's frames to fit, null when it isn't one, can't be read as one, its frames would weigh more
    /// than the cap, or there's no Windows to read them (its first frame is what's shown then).
    /// </summary>
    public static PhotoAnimation? Frames(string path, PhotoFit fit, long byteCap, CancellationToken token = default)
    {
        if (!OperatingSystem.IsWindows() || !CanAnimate(path))
            return null;
        try
        {
            return PhotoWic.Frames(path, fit, byteCap, token);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or OutOfMemoryException)
        {
            return null;
        }
    }

    /// <summary>The picture a file keeps of itself, small and at once, null for one with none (and anywhere but Windows).</summary>
    public static PhotoPixels? Thumbnail(string path)
    {
        if (!OperatingSystem.IsWindows() || PhotoKinds.ReadByEngine(path))
            return null;
        try
        {
            return PhotoWic.Thumbnail(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    /// <summary>The engine's reader: the whole picture decoded, made smaller in managed code, a JPEG turned by its EXIF.</summary>
    internal static PhotoDecoded Engine(string path, PhotoFit fit, CancellationToken token = default)
    {
        ImagePixels read;
        using (FileStream stream = File.OpenRead(path))
            read = ImageFile.Load(stream);
        token.ThrowIfCancellationRequested();

        string label = PhotoKinds.Label(path);
        int orientation = label == "JPEG" ? PhotoExif.Orientation(path) : 1;
        var (uprightWidth, uprightHeight) = PhotoOrientation.Upright(read.Width, read.Height, orientation);
        var facts = new PhotoFacts(uprightWidth, uprightHeight, label, 1, orientation);

        var (fitWidth, fitHeight) = fit.For(uprightWidth, uprightHeight);
        var (storedWidth, storedHeight) = PhotoOrientation.Upright(fitWidth, fitHeight, orientation);
        PhotoPixels pixels = PhotoScale.Down(new PhotoPixels(read.Width, read.Height, read.Pixels), storedWidth, storedHeight);
        token.ThrowIfCancellationRequested();
        return new PhotoDecoded(PhotoOrientation.Apply(pixels, orientation), facts);
    }
}
