using System.Globalization;
using System.Numerics;
using System.Runtime.InteropServices;

using Hex.Core;
using Hex.Core.Photos;
using Hex.Shell;

using Horizon.Core;
using Horizon.Engine;
using Horizon.UI.Components;

namespace Hex.Photos;

/// <summary>
/// Hex Photos, the picture viewer that Hex.exe is when it's started on a picture: <c>Hex --photo picture</c> (what the
/// ProgID's open command says), or a line of nothing but pictures while the Photos module is on. A Hex Photos running
/// already takes the picture down its pipe and this start leaves; otherwise the picture's decode starts at once, on a
/// thread of its own, while the engine makes the device and the window, and the window comes up on it.
/// </summary>
public static partial class PhotoProgram
{
    private const string ARGUMENT_SELF_TEST = "--selftest", ARGUMENT_EXIT = "--exit", ARGUMENT_SIZE = "--size";

    /// <summary>
    /// Runs Hex Photos when the command line is its, true then (the program ends after), false for a line that's
    /// Dawn's or Dusk's. Called by Hex.exe before either of them is made, the log not started yet.
    /// </summary>
    public static bool TryRun(string[] args)
    {
        if (args.Length == 0)
            return false;

        PhotoLaunch? launch = PhotoLaunch.Parse(args, Directory.GetCurrentDirectory(), moduleOn: true);
        if (launch is null)
            return false;

        // A picture on its own is Hex Photos' only while the module is on, Dawn opens it in a tab otherwise
        string settingsPath = SettingsPath();
        HexSettings? settings = null;
        if (!launch.Explicit)
        {
            settings = ReadSettings(settingsPath);
            if (!settings.ModulePhotos)
                return false;
        }

        Run(launch, settings, settingsPath);
        return true;
    }

    /// <summary>The settings file Dawn and Dusk keep, next to Hex.exe.</summary>
    internal static string SettingsPath() => TerminalFiles.Settings(HexHost.ProgramFolder);

    /// <summary>The settings as they are in the file, read and never written.</summary>
    internal static HexSettings ReadSettings(string path) =>
        new(path, Path.Combine(HexHost.ProgramFolder, HexSettings.FILE));

    private static void Run(PhotoLaunch launch, HexSettings? settings, string settingsPath)
    {
        bool selfTest = launch.Rest.Contains(ARGUMENT_SELF_TEST, StringComparer.OrdinalIgnoreCase);
        bool exit = launch.Rest.Contains(ARGUMENT_EXIT, StringComparer.OrdinalIgnoreCase);

        // The Hex Photos running already shows it, and this one goes, before it starts a log that would wipe that one's
        if (!launch.Window && !selfTest && HexInstance.Tell(PhotoLaunch.Pipe, PhotoLaunch.Line(launch.Picture)))
            return;

        HexLog.Initialize(HexBundle.Inside ? HexBundle.LogFolder : AppContext.BaseDirectory, "photos.log");
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: main");
        HexIdentity.ClaimPhotos();

        Directory.SetCurrentDirectory(HexHost.ProgramFolder);

        // The self test works on pictures of its own, made in a folder of its own, whatever picture it was started on
        if (selfTest)
            launch = launch with { Picture = Path.Combine(PhotoScene.MakeTestFolder(), "photo1.png") };

        // The picture's first look decoded while the device and the window are made, at the screen's size, which is
        // what a maximised window has (the scene asks for the same, so it's not decoded twice)
        using var loader = new PhotoLoader();
        var (screenWidth, screenHeight) = ScreenSize();
        PhotoFit firstFit = PhotoScene.QuickLook(screenWidth, screenHeight - 40, 16384);
        loader.Want([new PhotoJob(launch.Picture, PhotoQuality.Fit, firstFit)]);

        settings ??= ReadSettings(settingsPath);
        Vector2? size = ParseSize(ValueOf(launch.Rest, ARGUMENT_SIZE));
        if (selfTest)
            Environment.SetEnvironmentVariable("HORIZON_AUDIO", "off");

        using var engine = new GameEngine(GameEngineConfiguration.Default with
        {
            // A picture viewer, no controller and no sound
            Gamepads = false,
            FilesBesideProgram = !HexBundle.Inside,
            WindowConfiguration = WindowManagerConfiguration.Default1600x900 with
            {
                WindowTitle = "Hex Photos",
                WindowIcon = HexIdentity.ICON,
                CustomFrame = true,
                ScaleToDisplay = !selfTest,
                AppId = HexIdentity.PhotosWindowId,
                Mode = RunMode.Application,
                Behaviour = ApplicationBehaviour.All,
                WindowSize = size ?? WindowManagerConfiguration.Default1600x900.WindowSize,
                Maximized = size is null,
                VSync = true,
                FramesPerSecond = WindowManager.LegacyFramePacing ? 120.0 : 0.0,
                UpdatesPerSecond = 120.0
            }
        });

        engine.ScreenshotKey = null;
        engine.LoadingScreen.Color = new Vector3(0.075f, 0.075f, 0.085f);
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: engine made");

        var scene = new PhotoScene(new PhotoOptions(launch.Picture, selfTest, exit, firstFit), loader, settings, settingsPath);
        engine.SetScene(scene);
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: scene made");
        engine.Run();
        scene.Stop();
    }

    // The primary screen's size in pixels, before there's a window to ask; a usual one where the system can't say
    private static (int Width, int Height) ScreenSize()
    {
        if (OperatingSystem.IsWindows())
        {
            int width = GetSystemMetrics(0), height = GetSystemMetrics(1);
            if (width > 0 && height > 0)
                return (width, height);
        }
        return (1920, 1080);
    }

    private static string? ValueOf(string[] args, string name)
    {
        int index = Array.FindIndex(args, arg => arg.Equals(name, StringComparison.OrdinalIgnoreCase));
        return index >= 0 && index + 1 < args.Length ? args[index + 1] : null;
    }

    private static Vector2? ParseSize(string? text)
    {
        if (text?.Split('x', 'X') is [var width, var height]
            && float.TryParse(width, CultureInfo.InvariantCulture, out float x)
            && float.TryParse(height, CultureInfo.InvariantCulture, out float y)
            && x >= 320 && y >= 200)
            return new Vector2(x, y);
        return null;
    }

    [LibraryImport("user32.dll")]
    private static partial int GetSystemMetrics(int index);
}
