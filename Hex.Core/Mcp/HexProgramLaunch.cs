using System.Diagnostics;
using System.Text;

namespace Hex.Core;

/// <summary>Shared executable discovery and process launch configuration for MCP servers and agent runners.</summary>
internal static class HexProgramLaunch
{
    public static string? Find(string program, string? path = null, string? endings = null, HexAgentProgramPaths? fallback = null)
    {
        if (program.Length == 0)
            return null;
        if (Path.IsPathRooted(program) || program.Contains('/') || program.Contains('\\'))
            return File.Exists(program) ? Path.GetFullPath(program) : null;

        bool windows = fallback?.Windows ?? OperatingSystem.IsWindows();
        string[] tried = windows
            ? [.. (endings ?? Environment.GetEnvironmentVariable("PATHEXT") ?? ".COM;.EXE;.BAT;.CMD").Split(';', StringSplitOptions.RemoveEmptyEntries).Select(ending => ending.ToLowerInvariant())]
            : [string.Empty];
        if (Path.HasExtension(program))
            tried = [string.Empty, .. tried];

        char separator = windows ? ';' : ':';
        string[] folders = HexAgentProgramPaths.Split(path ?? Environment.GetEnvironmentVariable("PATH"), separator);
        if (FindOn(folders, program, tried) is { } found)
            return found;

        fallback ??= path is null ? HexAgentProgramPaths.Current() : null;
        return fallback is null ? null : FindOn(fallback.Folders(), program, tried);
    }

    private static string? FindOn(IEnumerable<string> folders, string program, string[] tried)
    {
        foreach (string folder in folders)
        {
            foreach (string ending in tried)
            {
                try
                {
                    string candidate = Path.Combine(folder.Trim().Trim('"'), program + ending);
                    if (File.Exists(candidate))
                        return Path.GetFullPath(candidate);
                }
                catch (ArgumentException)
                {
                }
            }
        }

        return null;
    }

    public static ProcessStartInfo StartInfo(string found, IReadOnlyList<string> arguments, string folder)
    {
        var info = new ProcessStartInfo
        {
            WorkingDirectory = folder,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
            StandardOutputEncoding = new UTF8Encoding(false),
            StandardErrorEncoding = new UTF8Encoding(false),
            StandardInputEncoding = new UTF8Encoding(false)
        };

        if (OperatingSystem.IsWindows() && Path.GetExtension(found).ToLowerInvariant() is ".cmd" or ".bat")
        {
            info.FileName = Environment.GetEnvironmentVariable("ComSpec") ?? "cmd.exe";
            info.Arguments = $"/d /s /c \"{CmdQuote(found)} {string.Join(' ', arguments.Select(CmdQuote))}\"";
            info.Environment["PATH"] = Environment.GetEnvironmentVariable("PATH") + ";" + HexAgentProgramPaths.WindowsPath();
        }
        else
        {
            info.FileName = found;
            foreach (string argument in arguments)
                info.ArgumentList.Add(argument);
        }

        return info;
    }

    internal static string CmdQuote(string argument)
    {
        if (argument.Length > 0 && !argument.Any(c => char.IsWhiteSpace(c) || c is '"' or '&' or '|' or '<' or '>' or '^' or '(' or ')' or ',' or ';' or '='))
            return argument;
        return "\"" + argument.Replace("\"", "\"\"") + "\"";
    }
}
