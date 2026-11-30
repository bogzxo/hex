using Horizon.Core;
using Horizon.Logging;
using Horizon.Logging.Loggers;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void AddFramePacingCommand()
    {
        var scene = new WeakReference<DawnScene>(this);
        Engine.WindowManager.ApplicationFrameRateLimit = () =>
        {
            if (!scene.TryGetTarget(out DawnScene? current))
                return 0.0;
            return Volatile.Read(ref Volatile.Read(ref current.settings).FrameRate) switch
            {
                "60" => 60.0,
                "30" => 30.0,
                _ => 0.0
            };
        };
        commands.Add("Help/developer/developer", "Record Frame Pacing (10 s)", RecordFramePacing);
    }

    private void RecordFramePacing()
    {
        if (Engine.WindowManager is not { } window)
            return;

        string directory = OperatingSystem.IsMacOS()
            ? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Library", "Logs", "Hex")
            : Logger.Instance is ConcurrentLogger { File.Length: > 0 } logger
                ? Path.GetDirectoryName(Path.GetFullPath(logger.File))!
                : AppContext.BaseDirectory;

        string path = Path.Combine(directory, "frame-pacing.txt");
        if (window.RecordFramePacing(path, TimeSpan.FromSeconds(10)))
            Log.Info($"[Hex] Recording frame pacing for 10 s. Output: {path}");
    }
}
