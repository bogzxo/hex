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
        Engine.WindowManager.SetStreamingFrames(false);
        workActivity?.Dispose();
        workActivity = null;
    }

    private void SampleWorkActivity(bool offscreen)
    {
        bool supported = PlatformActivity.IsSupported;
        bool due = workActivity?.SamplingDue() == true;
        bool agentRunning = (!offscreen || supported && due) && HasWorkingAgent();
        if (!offscreen)
            Engine.WindowManager.SetStreamingFrames(agentRunning);

        bool terminalRunning = due && (supported || offscreen && pendingTerminalTasks.Count > 0) &&
            terminals.Panel.SampleForegroundJobs(offscreen);
        if (!offscreen || due)
            UpdatePendingTerminalTasks();
        if (supported && due)
            workActivity!.Update(agentRunning, HasRunningTask(), terminalRunning);
    }

    private bool HasWorkingAgent()
    {
        if (!AgenticEnabled || !HasAgentHub || agentic?.Sessions is not { } sessions)
            return false;
        for (int i = 0; i < sessions.Count; i++)
            if (sessions[i].Chat.Running)
                return true;
        return false;
    }

    private bool HasRunningTask()
    {
        foreach (var (view, before, _) in taskWatches)
            if (TaskTerminalLaunch.IsRunning(view, before))
                return true;
        return false;
    }
}
