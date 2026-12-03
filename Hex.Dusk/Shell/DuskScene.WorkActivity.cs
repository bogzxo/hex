using Hex.Core;
using Hex.Shell;
using Horizon.Platform;

namespace Hex.Dusk;

internal sealed partial class DuskScene
{
    private WorkActivity.Source? workActivity;

    private void UpdateWorkActivity()
    {
        if (!PlatformActivity.IsSupported)
            return;

        if (workActivity is null)
        {
            workActivity = WorkActivity.Shared.Track();
            if (HexModes.Together)
                HexModes.InBackground(HexMode.Dusk, _ => SampleWorkActivity(offscreen: true));
        }
        SampleWorkActivity(offscreen: false);
    }

    private void SampleWorkActivity(bool offscreen)
    {
        if (workActivity is { } source && source.SamplingDue())
            source.Update(foregroundJob: panel.SampleForegroundJobs(offscreen));
    }

    private void DisposeWorkActivity()
    {
        workActivity?.Dispose();
        workActivity = null;
        if (HexModes.Together)
            HexModes.Forget(HexMode.Dusk);
    }
}
