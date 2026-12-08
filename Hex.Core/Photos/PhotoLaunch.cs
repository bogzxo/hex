namespace Hex.Core.Photos;

/// <summary>
/// Whether a start of Hex.exe is Hex Photos and on which picture, read off its command line before anything of Dawn's is
/// made. <c>--photo picture</c> always is (what the ProgID's open command says). A start with nothing but pictures on its
/// line (dropped on Hex.exe, an Open with) is too while the Photos module is on, a picture among other files or options
/// is Dawn's to open as a tab. And the line a second start says down the photo process's pipe, see <see cref="Line"/>.
/// </summary>
internal sealed record PhotoLaunch(string Picture, bool Explicit, bool Window, string[] Rest)
{
    /// <summary>The option that says Hex Photos, with the picture after it.</summary>
    public const string ARGUMENT = "--photo";

    /// <summary>The editor rather than Hex Photos for the pictures on the line, a tab of Dawn's each.</summary>
    public const string EDITOR = "--editor";

    /// <summary>A window of its own rather than the photo process that's running, as for Dawn and Dusk.</summary>
    public const string WINDOW = "--window";

    // What can go with pictures on a line that is still Hex Photos' (each with a value after it when it takes one)
    private static readonly HashSet<string> Allowed = new(StringComparer.OrdinalIgnoreCase) { WINDOW, "--exit", "--selftest", "--size", "--scale", "--fresh" };
    private static readonly HashSet<string> WithValue = new(StringComparer.OrdinalIgnoreCase) { "--size", "--scale" };

    /// <summary>
    /// Reads a command line. <paramref name="startedIn"/> is where relative paths are from, <paramref name="moduleOn"/>
    /// whether the Photos module is enabled (a bare picture only goes to Hex Photos then), <paramref name="exists"/> how a
    /// file is looked for (File.Exists, a fake in tests). Null when the line is Dawn's or Dusk's.
    /// </summary>
    public static PhotoLaunch? Parse(string[] args, string startedIn, bool moduleOn, Func<string, bool>? exists = null, Func<string, bool>? isPhoto = null)
    {
        exists ??= File.Exists;
        isPhoto ??= PhotoKinds.IsPhoto;

        // The editor asked for outright: the pictures open as its tabs, whatever else the line says
        if (args.Any(arg => arg.Equals(EDITOR, StringComparison.OrdinalIgnoreCase)))
            return null;
        bool window = args.Contains(WINDOW, StringComparer.OrdinalIgnoreCase);

        // Said outright, whatever else is on the line: the open command of the ProgID, the Open in Hex Photos command
        int asked = Array.FindIndex(args, arg => arg.Equals(ARGUMENT, StringComparison.OrdinalIgnoreCase));
        if (asked >= 0)
        {
            if (asked + 1 >= args.Length || args[asked + 1].StartsWith("--", StringComparison.Ordinal))
                return null;
            string? picture = Full(args[asked + 1], startedIn);
            if (picture is null)
                return null;
            string[] rest = [.. args[..asked], .. args[(asked + 2)..]];
            return new PhotoLaunch(picture, Explicit: true, window, rest);
        }

        if (!moduleOn || args.Length == 0)
            return null;

        // Nothing but pictures that are there, and options Hex Photos takes
        string? first = null;
        List<string> others = [];
        for (int i = 0; i < args.Length; i++)
        {
            string arg = args[i];
            if (arg.StartsWith('-'))
            {
                if (!Allowed.Contains(arg))
                    return null;
                others.Add(arg);
                if (WithValue.Contains(arg) && i + 1 < args.Length)
                    others.Add(args[++i]);
                continue;
            }

            string? full = Full(arg, startedIn);
            if (full is null || !isPhoto(full) || !exists(full))
                return null;
            first ??= full;
        }

        return first is null ? null : new PhotoLaunch(first, Explicit: false, window, [.. others]);
    }

    private static string? Full(string path, string startedIn)
    {
        try
        {
            return Path.GetFullPath(Path.Combine(startedIn, path.Trim('"')));
        }
        catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return null;
        }
    }

    private static string BuildPipeSuffix { get; } =
#if DEBUG
        "-debug";
#else
        typeof(PhotoLaunch).Assembly.GetCustomAttributes(typeof(System.Reflection.AssemblyMetadataAttribute), false)
            .OfType<System.Reflection.AssemblyMetadataAttribute>()
            .Any(meta => meta.Key == "Channel" && meta.Value == "dev")
            ? "-dev"
            : string.Empty;
#endif

    /// <summary>The photo process's pipe, its own and never Dawn's, scoped by build channel so Debug/Dev runs beside Release. HEX_PHOTOS_PIPE names another, for tests.</summary>
    public static string Pipe =>
        System.Environment.GetEnvironmentVariable("HEX_PHOTOS_PIPE") is { Length: > 0 } named
            ? named
            : "horizon-hex-photos-" + System.Environment.UserName.ToLowerInvariant() + BuildPipeSuffix;

    /// <summary>What a start with nothing to show says, to bring the window up.</summary>
    public const string SHOW = "show";

    /// <summary>What a start says to find out whether the photo process is there, nobody acts on it.</summary>
    public const string PING = "ping";

    /// <summary>The line a second start says down the pipe for a picture.</summary>
    public static string Line(string picture) => "photo|" + picture;

    /// <summary>The picture a line asks for, null for a line that asks for none (show, ping, nonsense).</summary>
    public static string? PictureOf(string line) =>
        line.StartsWith("photo|", StringComparison.Ordinal) && line.Length > 6 ? line[6..] : null;
}
