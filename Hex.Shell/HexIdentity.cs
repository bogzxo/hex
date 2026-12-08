using System.Runtime.InteropServices;

using Hex.Platform;

using Horizon.Logging;

namespace Hex.Shell;

/// <summary>Which of Hex's two modes a process is, Dawn the editor or Dusk the terminal.</summary>
public enum HexMode
{
    Dawn,
    Dusk
}

/// <summary>
/// Who the process is to Windows. Dawn and Dusk are one exe, and Windows would group their windows under one taskbar
/// button and pin them as one, so each says an AppUserModelID of its own before its window is made, and they are two
/// programs to the taskbar.
/// </summary>
public static partial class HexIdentity
{
    /// <summary>
    /// The icon of the windows of both modes, Hex's own, Dusk is no other program for having a terminal in it. The nightly
    /// build's is grey with a yellow H, so it's never taken for the stable one beside it, and a Debug build's all grey, the
    /// Hex being worked on told from the one it's worked on in.
    /// </summary>
    public static string ICON { get; } =
#if DEBUG
        "Assets/hex_icon_gray.png";
#else
        HexVersion.Dev ? "Assets/hex_icon_dev.png" : "Assets/hex_icon.png";
#endif

    /// <summary>
    /// What the window shows before Hex draws its first frame, the ground of its dark look, so a start or a wake goes from
    /// this straight to Hex rather than through the engine's picture.
    /// </summary>
    public static readonly System.Numerics.Vector3 LOADING_COLOR = new(0.094f, 0.090f, 0.122f);

    /// <summary>The mode the process was started in, Dawn until <see cref="Claim"/> says otherwise.</summary>
    public static HexMode Mode { get; private set; } = HexMode.Dawn;

    // Which build this is to the system, so a Debug Hex's windows (and a nightly's) are a program of their own beside the
    // installed one: Windows grouped the Hex being worked on with the one it's worked in under one taskbar button, which
    // of the two came up on a click a toss-up. Nothing for the stable build, whose ids pins and shortcuts already know
    private static string BuildSuffix { get; } =
#if DEBUG
        "Debug";
#else
        HexVersion.Dev ? "Dev" : string.Empty;
#endif

    /// <summary>
    /// Suffix appended to single-instance named pipes so Debug and nightly Dev builds run alongside an installed
    /// Release Hex without forwarding their launch to it (empty for stable Release).
    /// </summary>
    public static string PipeSuffix { get; } =
        BuildSuffix.Length == 0 ? string.Empty : "-" + BuildSuffix.ToLowerInvariant();

    private static HexAppIdentity IdentityOf(HexMode mode) =>
        mode == HexMode.Dusk ? HexAppIdentity.Dusk : HexAppIdentity.Dawn;

    /// <summary>The id Windows knows a mode by, a Debug or nightly build's its own.</summary>
    public static string AppIdOf(HexMode mode) => AppIdOf(IdentityOf(mode));

    public static string AppIdOf(HexAppIdentity identity) => identity.AppIdFor(BuildSuffix);

    /// <summary>
    /// The id a mode's windows go by on Linux, X11's WM_CLASS and Wayland's app id (hex-dawn, hex-dusk), the desktop
    /// entry's StartupWMClass. A Debug or nightly build's has its own ending, so it isn't grouped with the installed Hex.
    /// </summary>
    public static string WindowIdOf(HexMode mode) => WindowIdOf(IdentityOf(mode));

    public static string WindowIdOf(HexAppIdentity identity) => identity.WindowIdFor(BuildSuffix);

    /// <summary>The id Windows knows Hex Photos by, a program of its own on the taskbar beside Dawn and Dusk.</summary>
    public static string PhotosAppId => AppIdOf(HexAppIdentity.Photos);

    /// <summary>Hex Photos' window id on Linux, hex-photos with the build's ending.</summary>
    public static string PhotosWindowId => WindowIdOf(HexAppIdentity.Photos);

    /// <summary>Says to Windows that this process is Hex Photos, its own taskbar button and pin. Before the window is made.</summary>
    public static void ClaimPhotos() => Claim(HexAppIdentity.Photos, ICON);

    /// <summary>Says which mode this is, to the program and to Windows. Before the window is made.</summary>
    public static void Claim(HexMode mode) => Claim(IdentityOf(mode), ICON, mode);

    public static void Claim(HexAppIdentity identity, string icon, HexMode? mode = null)
    {
        if (mode is { } legacyMode)
            Mode = legacyMode;

        if (OperatingSystem.IsWindows())
            ClaimWindows(AppIdOf(identity), identity.ShellName, icon);
    }

    [System.Runtime.Versioning.SupportedOSPlatform("windows")]
    private static void ClaimWindows(string appId, string caption, string icon)
    {
        bool isolated = false;
#if DEBUG
        if (TryGetWindowsShellTestId(out string testId))
        {
            appId = testId;
            caption = "Hex Windows Shell Test";
            isolated = true;
        }
#endif
        int hr = SetCurrentProcessExplicitAppUserModelID(appId);
        if (hr < 0)
        {
            Log.Warning($"[Windows] Could not claim the Hex app identity (0x{hr:X8}).");
            return;
        }

        bool selfTest = Environment.GetCommandLineArgs().Contains("--selftest", StringComparer.Ordinal);
        if (Environment.GetEnvironmentVariable("HORIZON_WIN_SHELL") != "off" && (!selfTest || isolated))
            HexAppRegistration.Register(appId, caption, Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, icon)));
    }

    internal static bool TryGetWindowsShellTestId(out string appId)
    {
        appId = string.Empty;
#if DEBUG
        const string prefix = "bogzxo.Hex.W3Test.";
        string? requested = Environment.GetEnvironmentVariable("HEX_WIN_SHELL_TEST_ID");
        if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("HEX_HOME"))
            && requested is { Length: <= 128 } && requested.Length > prefix.Length
            && requested.StartsWith(prefix, StringComparison.Ordinal)
            && requested.All(ch => char.IsAsciiLetterOrDigit(ch) || ch == '.'))
        {
            appId = requested;
            return true;
        }
#endif
        return false;
    }

    /// <summary>The mode the command line asks for, Dusk for --dusk or an exe called dusk, Dawn otherwise.</summary>
    public static HexMode ModeOf(string[] args, string? processPath) =>
        args.Contains("--dusk", StringComparer.OrdinalIgnoreCase)
        || processPath is not null && Path.GetFileNameWithoutExtension(processPath).Equals("dusk", StringComparison.OrdinalIgnoreCase)
            ? HexMode.Dusk
            : HexMode.Dawn;

    [LibraryImport("shell32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int SetCurrentProcessExplicitAppUserModelID(string id);
}
