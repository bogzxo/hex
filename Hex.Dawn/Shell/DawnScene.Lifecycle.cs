using Hex.Shell;

namespace Hex.Dawn;

// Shared scene teardown for sleep (Unload) and final disposal (DisposeOther) so background workers, servers,
// watchers, native hooks and process-wide state are always released cleanly and idempotently.
internal sealed partial class DawnScene
{
    private volatile bool unloaded;

    /// <summary>
    /// Stops everything the editor started that outlives it otherwise: its agents, language servers, kernels, shells,
    /// debugger, MCP server, watchers and timers, and what it left with things that are the process's.
    /// </summary>
    private void Unload()
    {
        if (unloaded)
            return;
        unloaded = true;

        // What closing keeps, said once here as the scene's disposal says it again
        FlushZoomSettings(report: false);
        KeepChats();
        FlushChatsKept();
        harness?.SaveCache();
        explorer.FlushKept();

        StopSubsystems(sleep: true);

        // What this editor left with the modes, which would call it and keep it
        if (leavingMode is not null)
            HexModes.Leaving -= leavingMode;
        HexModes.Forget(HexMode.Dawn);
        HexModes.Forget(HexMode.Dusk);

        // And what it left with the engine and the process, which outlive it
        LetGo();
        properties.Forget();
        HexHost.Report = null;
        HexSearch.Excluded = static () => HexExcludes.Usual;
        if (picturesFreed is not null)
            Engine.WindowManager.Exclusive -= picturesFreed;
        if (renderPlanHeard is not null)
            Engine.WindowManager.Scaling.PlanChanged -= renderPlanHeard;
        if (harnessExit is not null)
            AppDomain.CurrentDomain.ProcessExit -= harnessExit;
        AppDomain.CurrentDomain.ProcessExit -= ForgetMcpFile;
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
        FlushChatsKept();

        if (!unloaded)
        {
            unloaded = true;
            StopSubsystems(sleep: false);
        }

        DisposeMacNative();
        DisposeWindowsNative();
        DisposeAppearance();
        DisposeModuleContributions();
        notebooks?.Dispose();
        agentic?.Dispose();
        base.DisposeOther();
    }

    private void StopSubsystems(bool sleep)
    {
        Quietly("mcp", StopMcp);
        Quietly("horizon preview", StopHorizonPreview);
        Quietly("link", StopLink);
        Quietly("discord", StopDiscord);
        Quietly("spelling", () => ResetSpelling(null));
        agentic?.StopSubsystems();

        if (sleep)
            Quietly("debugger", () => debugger?.Quit());
        else
            Quietly("debugger detach", () => debugger?.DetachOnClose());

        notebooks?.StopAllKernels();
        Quietly("language servers", Horizon.UI.Scripting.LanguageServers.StopAll);

        if (terminals is not null)
            Quietly("terminals", terminals.Dispose);
        if (terminalPanel is not null)
            Quietly("terminal panel", terminalPanel.Dispose);

        work.Woken = null;
        if (folders is not null)
            folders.Woken = null;
        if (disk is not null)
            disk.Woken = null;
        Quietly("settings watch", StopWatchingSettings);
        Quietly("workspace settings watch", StopWatchingWorkspaceSettings);
        Quietly("extensions watch", () => extensions?.StopWatching());
        Quietly("remote", StopRemote);
        Quietly("folders", () => folders?.Dispose());
        Quietly("disk", () => disk?.Dispose());
        // The llama-server Hex started goes with it, its memory and the card let go
        Quietly("llama-server", ShutDownLlamaServer);
    }

    private static void Quietly(string what, Action stop)
    {
        try
        {
            stop();
        }
        catch (Exception e)
        {
            Console.WriteLine($"[Hex] putting the editor away ({what}), {e.Message}");
        }
    }
}
