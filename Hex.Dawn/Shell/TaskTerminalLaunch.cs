using System.Text;
using System.Text.RegularExpressions;

using Horizon.UI.Components;

namespace Hex.Dawn;

internal static class TaskTerminalLaunch
{
    internal const int ProcessExit = int.MaxValue;

    internal enum Route { Wait, Interactive, Process }

    internal static Route Choose(TerminalScreen screen, bool deadlineReached)
    {
        if (screen.MarksSeen && (screen.AtPrompt || deadlineReached))
            return Route.Interactive;
        return deadlineReached ? Route.Process : Route.Wait;
    }

    internal static bool IsRunning(TerminalView view, int before) =>
        view.IsRunning && (view.Screen.Finished <= before || !view.Screen.AtPrompt);

    internal static string Command(TerminalProfile profile, string command)
    {
        string shell = profile.Command;
        string kind = TerminalIntegration.KindOf(profile);
        if (kind == "powershell")
        {
            // PowerShell's -Command reduces native failures to 1 unless the script exits explicitly.
            string script = "$global:LASTEXITCODE = 0\n" + command +
                "\nif ($?) { exit 0 }\nif ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }\nexit 1";
            return shell + " -EncodedCommand " + Convert.ToBase64String(Encoding.Unicode.GetBytes(script));
        }
        if (kind == "cmd")
            return shell + " /s /c \"" + command + "\"";

        if (profile.Id.StartsWith("wsl:", StringComparison.Ordinal))
            shell += " --exec bash";

        // The PTY splits POSIX command lines itself. CreateProcess uses Windows argv quoting.
        string argument = OperatingSystem.IsWindows()
            ? "\"" + Regex.Replace(command, "(\\\\*)(\"|$)", "$1$1$2").Replace("\"", "\\\"") + "\""
            : "'" + command.Replace("'", "'\\''", StringComparison.Ordinal) + "'";
        return shell + " -c " + argument;
    }
}
