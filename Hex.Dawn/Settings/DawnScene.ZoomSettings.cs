namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private HexSettings? zoomSettingsPending;
    private float zoomSettingsWait;
    private long settingsRetryAt;
    private const float ZOOM_SAVE_DELAY = 0.3f;

    private void QueueZoomSettings()
    {
        // A workspace/settings replacement must not redirect an earlier pending save.
        if (zoomSettingsPending is not null && !ReferenceEquals(zoomSettingsPending, settings))
            FlushZoomSettings();
        zoomSettingsPending = settings;
        zoomSettingsWait = ZOOM_SAVE_DELAY;
        settingsRetryAt = 0;
    }

    // The agent data folder as typed, taken up once the typing has paused: it's made (and written to) when it's taken up,
    // and the box commits as the typing goes
    private bool agentFolderPending;
    private float agentFolderWait;

    private void AgentFolderTyped()
    {
        agentFolderPending = true;
        agentFolderWait = 1.5f;
    }

    private void FlushAgentFolder()
    {
        if (!agentFolderPending)
            return;
        agentFolderPending = false;
        Hex.Core.HexData.UseAgentFolder(settings.AgentDataFolder);
    }

    private void UpdateZoomSettings(float dt)
    {
        if (agentFolderPending && (agentFolderWait -= dt) <= 0)
            FlushAgentFolder();
        CompleteSettingsWrite(wait: false, report: true);
        if (zoomSettingsPending is null || settingsWrite is not null)
            return;

        long retryIn = settingsRetryAt - System.Environment.TickCount64;
        if (retryIn > 0)
        {
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(retryIn / 1000.0);
            return;
        }

        // Counted down by frames, and the engine may be asleep while nothing else moves.
        // Hold off composing/reading settings.hor while the pointer is held down on a slider drag.
        Horizon.Engine.GameEngine.Instance?.WindowManager.RequestFrames();
        if (compositor?.Pointer.Down == true)
            zoomSettingsWait = MathF.Max(zoomSettingsWait, 0.05f);
        else if ((zoomSettingsWait -= dt) <= 0)
            WriteSettings(report: true, background: true);
    }

    // One write is on the pool at a time. Changes made while it is there share the pending slot and are composed together
    // from the latest settings once the disk is ready for them.
    private (HexSettings Target, Task<(string? Text, string? Problem)> Write)? settingsWrite;
    private bool settingsWriteWarned;

    private bool SettingsBeingKept => zoomSettingsPending is not null || settingsWrite is not null;

    private void FlushZoomSettings(bool report = true) => WriteSettings(report, background: false);

    private void WaitForSettingsWrite() => CompleteSettingsWrite(wait: true, report: true);

    private void CompleteSettingsWrite(bool wait, bool report)
    {
        if (settingsWrite is not { } saving || (!wait && !saving.Write.IsCompleted))
            return;

        settingsWrite = null;
        var (text, problem) = saving.Write.GetAwaiter().GetResult();
        SettingsWriteFinished(saving.Target, text, problem, report);
    }

    private void WriteSettings(bool report, bool background)
    {
        if (!background)
            CompleteSettingsWrite(wait: true, report);
        if (zoomSettingsPending is not { } pending)
            return;

        zoomSettingsPending = null;
        settingsRetryAt = 0;
        if (pending.FilePath is null)
            return;
        var sections = pending.SectionsForWrite();

        if (background)
        {
            Task<(string? Text, string? Problem)> write = Task.Run(() => pending.WriteSections(sections));
            settingsWrite = (pending, write);
            _ = write.ContinueWith(_ => Horizon.Engine.GameEngine.Instance?.WindowManager.Wake(), TaskScheduler.Default);
            return;
        }

        var (text, problem) = pending.WriteSections(sections);
        SettingsWriteFinished(pending, text, problem, report);
    }

    private void SettingsWriteFinished(HexSettings target, string? text, string? problem, bool report)
    {
        if (problem is null)
        {
            settingsWriteWarned = false;
            if (text is not null && ReferenceEquals(target, settings) && settingsWatched is { } watched)
            {
                settingsKnown = text;
                if (settingsProblems.ContainsKey(watched))
                    CheckSettingsFiles();
            }
            return;
        }

        if (zoomSettingsPending is not null)
            return;

        // Keep the in-memory choice and retry it later. A new change can take the pending slot immediately.
        if (ReferenceEquals(target, settings))
        {
            zoomSettingsPending = target;
            zoomSettingsWait = 0;
            settingsRetryAt = System.Environment.TickCount64 + 1000;
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(1.0);
        }

        if (settingsWriteWarned)
            return;
        settingsWriteWarned = true;
        if (report)
            Notify(problem, error: true);
        else
            HexLogLine(problem);
    }

    protected override void DisposeOther()
    {
        // Scene disposal runs after updates have stopped, including close before the debounce expires.
        FlushZoomSettings(report: false);
        settings?.RetryWorkspaceWrites(force: true);
        FlushAgentFolder();
        explorer?.FlushKept();
        // The chats as they are at the last, what moved since the last few seconds' write
        KeepChats();
        // Written on a thread of their own, waited for so the last of them is on the disk before Hex goes
        chatsKept?.Flush();
        debugger?.DetachOnClose();
        extensions?.StopWatching();
        DisposeMacNative();
        DisposeWindowsNative();
        DisposeAppearance();
        DisposeModuleContributions();
        StopRemote();
        _ = linkPortMapping?.SetPort(0);
        // The llama-server Hex started goes with it, its memory and the card let go
        ShutDownLlamaServer();
        base.DisposeOther();
    }
}
