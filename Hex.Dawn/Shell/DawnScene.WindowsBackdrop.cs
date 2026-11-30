using Horizon.Core.Diagnostics;
using Horizon.Logging;
using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private bool backdropProbeStarted;
    private string? backdropTracePath;

    private bool HasWindowsBackdrop => frame.HasWindowsBackdrop;
    private bool AcrylicLook => frame.AcrylicLook;

    private bool UpdateWindowsBackdropProbe()
    {
        if (!UseLiveAppearance)
            return false;

        if (!backdropProbeStarted && WindowsBackdrop.ProbeEnabled)
        {
            backdropProbeStarted = true;
            backdropTracePath = Environment.GetEnvironmentVariable("HORIZON_WIN_BACKDROP_TRACE");
            if (!string.IsNullOrWhiteSpace(backdropTracePath))
                FrameTrace.On = true;
        }

        return frame.UpdateBackdrop(!UseLiveAppearance);
    }

    private void FinishWindowsBackdropProbe()
    {
        if (string.IsNullOrWhiteSpace(backdropTracePath))
            return;

        FrameTrace.On = false;
        FrameTrace.Frame[] frames = FrameTrace.Take();
        try
        {
            using var output = new StreamWriter(backdropTracePath);
            output.WriteLine("timestamp,painted,empty");
            foreach (FrameTrace.Frame frame in frames)
                output.WriteLine(FormattableString.Invariant($"{frame.At},{frame.Painted},{(frame.Empty ? 1 : 0)}"));
        }
        catch (IOException e)
        {
            Log.Warning($"[Hex] Writing the Windows backdrop trace failed: {e.Message}");
        }
    }
}
