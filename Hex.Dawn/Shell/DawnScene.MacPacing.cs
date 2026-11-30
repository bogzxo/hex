using Horizon.Core;
using Horizon.Logging;
using Horizon.Logging.Loggers;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void AddFramePacingCommand()
    {
        Engine.WindowManager.ApplicationFrameRateLimit = () => Volatile.Read(ref settings).FrameRate switch
        {
            "60" => 60.0,
            "30" => 30.0,
            _ => 0.0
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
        Say(window.RecordFramePacing(path, TimeSpan.FromSeconds(10))
            ? $"Recording frame pacing for 10 s. Output: {path}"
            : "A frame pacing recording is already running.");
    }
}
