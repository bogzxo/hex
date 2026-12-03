using System.Numerics;

using Hex.Shell;

using Horizon.Core.Processes;

namespace Hex.Dusk;

// The consoles Windows passes on while Dusk is the default terminal (DuskHandoff), a tab each, the window brought to the
// front. A Dusk Windows started for one waits for it rather than starting a shell, and gives up and starts one after a
// while if it never comes (the console host went before it could pass it on).
// Also surfaces a lightweight Continuity Handoff chip on the mode switch when Dusk sees a clickable diagnostic location.
internal sealed partial class DuskScene
{
    // How long a Dusk started for a console waits for it before it starts a shell of its own
    private const long HANDOFF_PATIENCE_MS = 15000;

    // How long a terminal-to-Dawn diagnostic handoff chip stays active before fading away
    private const long DAWN_HANDOFF_TTL_MS = 30000;

    // When a Dusk started for a console began waiting for it, 0 for not waiting
    private long handoffWaitingSince;

    // Expiry timestamp for the active Dawn continuity handoff chip (0 when none is shown)
    private long dawnHandoffExpiresAt;

    private void UpdateHandoffs()
    {
        if (dawnHandoffExpiresAt != 0 && System.Environment.TickCount64 >= dawnHandoffExpiresAt)
            ClearDawnHandoff();

        if (!OperatingSystem.IsWindows())
            return;

        while (DuskHandoff.TryTake(out PseudoTerminal console, out string title))
        {
            handoffWaitingSince = 0;
            panel.AdoptTab(console);
            Say(HexText.Get("dusk_scene.handed_over", ("title", title)));
            Engine.WindowManager.BringToFront();
        }

        if (handoffWaitingSince != 0 && System.Environment.TickCount64 - handoffWaitingSince > HANDOFF_PATIENCE_MS)
        {
            handoffWaitingSince = 0;
            if (panel.Tabs.Count == 0)
                panel.NewTab(host.UsualProfile, options.StartIn);
        }
    }

    /// <summary>
    /// Surfaces a Continuity Handoff chip on Dusk's mode switch that opens <paramref name="path"/> at
    /// <paramref name="line"/> in Dawn when pressed.
    /// </summary>
    internal void OfferDawnHandoff(string path, int line, int column = 1)
    {
        if (string.IsNullOrWhiteSpace(path))
            return;

        string targetPath = path;
        int targetLine = Math.Max(1, line);
        string label = $"{Path.GetFileName(targetPath)}:{targetLine}";
        Vector4? color = compositor.Skin?.ErrorColor;
        dawnHandoffExpiresAt = System.Environment.TickCount64 + DAWN_HANDOFF_TTL_MS;

        HexModeSwitch.SetHandoff(modeToggle, label, "go-to-file", color, () =>
        {
            ClearDawnHandoff();
            if (!HexLauncher.Open(targetPath, targetLine))
                SwapMode();
        });
    }

    /// <summary>Clears any active Continuity Handoff chip on Dusk's mode switch.</summary>
    internal void ClearDawnHandoff()
    {
        dawnHandoffExpiresAt = 0;
        HexModeSwitch.SetHandoff(modeToggle, null, null, null, null);
    }

    /// <summary>
    /// Extracts a file path and 1-based line and column from a compiler or runtime diagnostic line
    /// (<c>path(line,col)</c> or <c>path:line[:col]</c>).
    /// </summary>
    internal static (string Path, int Line, int Column)? ParseDiagnosticLocation(string line)
    {
        if (string.IsNullOrWhiteSpace(line))
            return null;

        ReadOnlySpan<char> span = line.AsSpan().Trim();
        if (span.Length < 4)
            return null;

        for (int open = 0; open < span.Length; open++)
        {
            if (span[open] != '(')
                continue;

            int close = span.Slice(open + 1).IndexOf(')');
            if (close <= 0)
                continue;

            ReadOnlySpan<char> inside = span.Slice(open + 1, close);
            int comma = inside.IndexOf(',');
            ReadOnlySpan<char> linePart = comma < 0 ? inside : inside.Slice(0, comma);
            if (!int.TryParse(linePart, out int parsedLine) || parsedLine <= 0)
                continue;

            int parsedCol = 1;
            if (comma >= 0)
            {
                ReadOnlySpan<char> rest = inside.Slice(comma + 1);
                int nextComma = rest.IndexOf(',');
                ReadOnlySpan<char> colPart = nextComma < 0 ? rest : rest.Slice(0, nextComma);
                if (!int.TryParse(colPart, out parsedCol) || parsedCol <= 0)
                    continue;
            }

            ReadOnlySpan<char> rawPath = span.Slice(0, open).Trim().Trim('"');
            if (rawPath.Length >= 3 && !rawPath.Contains("://", StringComparison.Ordinal) && rawPath.IndexOfAny('.', '\\', '/') >= 0)
                return (rawPath.ToString(), parsedLine, parsedCol);
        }

        for (int colon = 1; colon < span.Length - 1; colon++)
        {
            if (span[colon] != ':')
                continue;
            if (colon == 1 && char.IsLetter(span[0]) && span.Length > 2 && (span[2] == '\\' || span[2] == '/'))
                continue;
            if (colon + 2 < span.Length && span[colon + 1] == '/' && span[colon + 2] == '/')
                return null;
            if (!char.IsAsciiDigit(span[colon + 1]))
                continue;

            int lineEnd = colon + 1;
            while (lineEnd < span.Length && char.IsAsciiDigit(span[lineEnd]))
                lineEnd++;
            if (!int.TryParse(span.Slice(colon + 1, lineEnd - colon - 1), out int parsedLine) || parsedLine <= 0)
                continue;

            int parsedCol = 1;
            if (lineEnd + 1 < span.Length && span[lineEnd] == ':' && char.IsAsciiDigit(span[lineEnd + 1]))
            {
                int colEnd = lineEnd + 1;
                while (colEnd < span.Length && char.IsAsciiDigit(span[colEnd]))
                    colEnd++;
                if (!int.TryParse(span.Slice(lineEnd + 1, colEnd - lineEnd - 1), out parsedCol) || parsedCol <= 0)
                    continue;
            }

            ReadOnlySpan<char> rawPath = span.Slice(0, colon).Trim().Trim('"');
            if (rawPath.Length >= 3 && !rawPath.Contains("://", StringComparison.Ordinal) && rawPath.IndexOfAny('.', '\\', '/') >= 0)
                return (rawPath.ToString(), parsedLine, parsedCol);
        }

        return null;
    }
}
