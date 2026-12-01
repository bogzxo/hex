using Horizon.Logging;
using Horizon.Logging.Loggers;

namespace Hex.Shell;

/// <summary>
/// One debug.log beside Hex, truncated by every GUI launch; MCP bridges never initialize this logger. Hex Photos keeps a
/// log of its own (photos.log), a picture opened while the editor runs mustn't wipe the editor's.
/// </summary>
internal static class HexLog
{
    internal static void Initialize(string folder, string file = "debug.log")
    {
        Directory.CreateDirectory(folder);
        foreach (string path in Directory.EnumerateFiles(folder, "debug-*.log"))
        {
            string suffix = Path.GetFileNameWithoutExtension(path)[6..];
            if (suffix.Length == 0 || !suffix.All(char.IsAsciiDigit)) continue;
            try
            {
                if (!System.IO.File.GetAttributes(path).HasFlag(FileAttributes.ReparsePoint)) System.IO.File.Delete(path);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { /* An older running process may still own its log. */ }
        }
        Logger.InitializeLogger(new ConcurrentLogger(Path.Combine(folder, file), singleFile: true));
    }
}
