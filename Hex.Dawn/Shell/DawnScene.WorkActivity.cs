using Hex.Core;
using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private WorkActivity.Source? workActivity;

    partial void InitWorkActivity();
    partial void UpdateWorkActivity();
    partial void DisposeWorkActivity();

    partial void InitWorkActivity() => workActivity ??= WorkActivity.Shared.Track();

    partial void UpdateWorkActivity() => SampleWorkActivity(offscreen: false);

    partial void DisposeWorkActivity()
    {
        workActivity?.Dispose();
        workActivity = null;
    }

    private void SampleWorkActivity(bool offscreen)
    {
        if (!PlatformActivity.IsSupported || workActivity is not { } source || !source.SamplingDue())
            return;

        bool terminalRunning = terminals.Panel.SampleForegroundJobs(offscreen);
        source.Update(HasWorkingAgent(), HasRunningTask(), terminalRunning);
    }

    private bool HasWorkingAgent()
    {
        var sessions = hub.Sessions;
        for (int i = 0; i < sessions.Count; i++)
            if (sessions[i].Chat.Running)
                return true;
        return false;
    }

    private bool HasRunningTask()
    {
        foreach (var (view, before, _) in taskWatches)
            if (view.IsRunning && (view.Screen.Finished <= before || !view.Screen.AtPrompt))
                return true;
        return false;
    }
}
