using Hex.Core;
using Hex.Shell;
using Horizon.Platform;

namespace Hex.Dusk;

internal sealed partial class DuskScene
{
    private WorkActivity.Source? workActivity;
    private bool backgroundRegistered;

    private void UpdateWorkActivity()
    {
        if (HexModes.Together && !backgroundRegistered)
        {
            backgroundRegistered = true;
            HexModes.InBackground(HexMode.Dusk, _ => UpdateBackground());
        }

        if (!PlatformActivity.IsSupported)
            return;

        workActivity ??= WorkActivity.Shared.Track();
        SampleWorkActivity(offscreen: false);
    }

    private void UpdateBackground()
    {
        if (IsDisposed || !started)
            return;

        UpdateInstance();
        UpdateHandoffs();
        SampleWorkActivity(offscreen: true);
    }

    private void SampleWorkActivity(bool offscreen)
    {
        if (workActivity is { } source && source.SamplingDue())
            source.Update(foregroundJob: panel.SampleForegroundJobs(offscreen));
    }

    private void DisposeWorkActivity()
    {
        backgroundRegistered = false;
        workActivity?.Dispose();
        workActivity = null;
        HexModes.Forget(HexMode.Dusk);
    }
}
