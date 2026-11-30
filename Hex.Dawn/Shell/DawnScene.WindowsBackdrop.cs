using System.Numerics;

using Horizon.Core.Diagnostics;
using Horizon.Logging;
using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private bool backdropProbeStarted;
    private (bool Desired, bool Active) backdropState;
    private string? backdropTracePath;

    private bool HasWindowsBackdrop => !options.SelfTest && WindowsBackdrop.Active;

    private void UpdateWindowsBackdropProbe()
    {
        if (!WindowsBackdrop.ProbeEnabled || options.SelfTest)
            return;

        if (!backdropProbeStarted)
        {
            backdropProbeStarted = true;
            backdropTracePath = Environment.GetEnvironmentVariable("HORIZON_WIN_BACKDROP_TRACE");
            if (!string.IsNullOrWhiteSpace(backdropTracePath))
                FrameTrace.On = true;
        }

        var next = (WindowsBackdrop.Desired, WindowsBackdrop.Active);
        if (next == backdropState)
            return;

        backdropState = next;
        ApplyTextSmoothing();
        ApplyEffects();
    }

    private static Vector4 BackdropTint(Vector4 surface, bool dark, bool sidebar) =>
        surface with { W = sidebar ? 0.82f : dark ? 0.72f : 0.76f };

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
