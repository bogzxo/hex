namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private HexSettings? zoomSettingsPending;
    private long zoomSettingsDueAt;
    private long settingsRetryAt;
    private int settingsRetryFailures;
    private const float ZOOM_SAVE_DELAY = 0.3f;
    private const int MAX_SETTINGS_RETRIES = 8;
    private const int MAX_RETRY_BACKOFF_SECONDS = 60;

    private void QueueZoomSettings()
    {
        // A workspace/settings replacement must not redirect an earlier pending save.
        if (zoomSettingsPending is not null && !ReferenceEquals(zoomSettingsPending, settings))
            FlushZoomSettings();
        zoomSettingsPending = settings;
        zoomSettingsDueAt = System.Environment.TickCount64 + (long)(ZOOM_SAVE_DELAY * 1000.0f);
        settingsRetryAt = 0;
        settingsRetryFailures = 0;
        Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(ZOOM_SAVE_DELAY);
    }

    private void ClearPendingSettingsSave()
    {
        zoomSettingsPending = null;
        zoomSettingsDueAt = 0;
        settingsRetryAt = 0;
        settingsRetryFailures = 0;
    }

    // The agent data folder as typed, taken up once the typing has paused: it's made (and written to) when it's taken up,
    // and the box commits as the typing goes
    private bool agentFolderPending;
    private long agentFolderDueAt;
    private const float AGENT_FOLDER_DELAY = 1.5f;

    private void AgentFolderTyped()
    {
        agentFolderPending = true;
        agentFolderDueAt = System.Environment.TickCount64 + (long)(AGENT_FOLDER_DELAY * 1000.0f);
        Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(AGENT_FOLDER_DELAY);
    }

    private void FlushAgentFolder()
    {
        if (!agentFolderPending)
            return;
        agentFolderPending = false;
        agentFolderDueAt = 0;
        Hex.Core.HexData.UseAgentFolder(settings.AgentDataFolder);
    }

    private void UpdateZoomSettings(float dt)
    {
        long now = System.Environment.TickCount64;
        if (agentFolderPending)
        {
            long agentRemainingMs = agentFolderDueAt - now;
            if (agentRemainingMs <= 0)
                FlushAgentFolder();
            else
                Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(agentRemainingMs / 1000.0);
        }
        CompleteSettingsWrite(wait: false, report: true);
        if (zoomSettingsPending is null || settingsWrite is not null)
            return;

        long retryIn = settingsRetryAt - now;
        if (retryIn > 0)
        {
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(retryIn / 1000.0);
            return;
        }

        // Hold off composing/reading settings.hor while the pointer is held down on a slider drag.
        if (compositor?.Pointer.Down == true)
        {
            long holdUntil = now + 50;
            if (zoomSettingsDueAt < holdUntil)
                zoomSettingsDueAt = holdUntil;
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(0.05);
            return;
        }

        long remainingMs = zoomSettingsDueAt - now;
        if (remainingMs <= 0)
            WriteSettings(report: true, background: true);
        else
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(remainingMs / 1000.0);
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
            settingsRetryFailures = 0;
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

        // Keep the in-memory choice and retry with exponential backoff up to a cap. A new change restarts retries.
        settingsRetryFailures++;
        if (ReferenceEquals(target, settings) && settingsRetryFailures <= MAX_SETTINGS_RETRIES)
        {
            int delaySeconds = Math.Min(MAX_RETRY_BACKOFF_SECONDS, 1 << Math.Min(settingsRetryFailures - 1, 6));
            zoomSettingsPending = target;
            zoomSettingsDueAt = 0;
            settingsRetryAt = System.Environment.TickCount64 + delaySeconds * 1000L;
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(delaySeconds);
        }

        if (settingsWriteWarned)
            return;
        settingsWriteWarned = true;
        if (report)
            Notify(problem, error: true);
        else
            HexLogLine(problem);
    }
}
