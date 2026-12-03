using System.Runtime.CompilerServices;

using Hex.Core;

using Horizon.Core;
using Horizon.Core.Diagnostics;
using Horizon.Engine;

namespace Hex.Shell;

/// <summary>Starts the first face that takes the desktop command line and gives it a Hex window.</summary>
internal static class HexAppHost
{
    internal static int Run(HexAppArgs args, IReadOnlyList<Func<HexAppSpec>> routes, Action<HexAppArgs>? initializeLegacyFaces = null)
    {
        foreach (Func<HexAppSpec> route in routes)
            if (route().TryRun(args, initializeLegacyFaces))
                break;

        return Environment.ExitCode;
    }

    internal static void Begin(HexAppSpec app, HexAppArgs args, Action<HexAppArgs>? initializeLegacyFaces)
    {
        HexLog.Initialize(HexBundle.Inside ? HexBundle.LogFolder : AppContext.BaseDirectory, app.LogFile);
        // Tracing first would create the default logger and hold debug.log open.
        StartupTrace.Mark(app.Trace.Main);
        if (app.LegacyMode.HasValue)
            initializeLegacyFaces?.Invoke(args);

        HexIdentity.Claim(app.Identity, app.Icon, app.LegacyMode);
    }

    internal static GameEngineConfiguration Configuration(HexAppSpec app, HexAppWindow window)
    {
        WindowManagerConfiguration defaults = WindowManagerConfiguration.Default1600x900;
        return GameEngineConfiguration.Default with
        {
            Gamepads = false,
            FilesBesideProgram = !HexBundle.Inside,
            WindowConfiguration = defaults with
            {
                WindowTitle = app.Title,
                WindowIcon = app.Icon,
                AppId = HexIdentity.WindowIdOf(app.Identity),
                CustomFrame = true,
                ScaleToDisplay = !window.SelfTest,
                Mode = window.Mode,
                Behaviour = ApplicationBehaviour.All,
                WindowSize = window.Size ?? defaults.WindowSize,
                Maximized = window.Size is null,
                StartHidden = window.StartHidden,
                VSync = true,
                FramesPerSecond = window.FastFrames ? 240.0 : WindowManager.LegacyFramePacing ? 120.0 : 0.0,
                UpdatesPerSecond = window.FastUpdates ? 240.0 : 120.0
            }
        };
    }

    internal static void RunWindow(HexAppSpec app, HexAppWindow window, Func<Scene> createScene,
        Action<GameEngine>? configure = null, Action? stopped = null, Action<Scene>? stopScene = null)
    {
        // A game-paced self-test has no audio to exercise.
        if (window.SelfTest)
            Environment.SetEnvironmentVariable("HORIZON_AUDIO", "off");

        using var engine = new GameEngine(Configuration(app, window));
        engine.ScreenshotKey = null;
        engine.LoadingScreen.Color = app.LoadingColor;
        StartupTrace.Mark(app.Trace.Engine);
        configure?.Invoke(engine);

        Scene? cleanup = SetFirstScene(engine, app, createScene, stopScene is not null);
        engine.Run();
        if (cleanup is not null)
            stopScene!(cleanup);
        stopped?.Invoke();
    }

    // A face that can replace its first scene must be able to collect it while Run is still on the stack.
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static Scene? SetFirstScene(GameEngine engine, HexAppSpec app, Func<Scene> createScene, bool keepForCleanup)
    {
        Scene scene = createScene();
        engine.SetScene(scene);
        StartupTrace.Mark(app.Trace.Scene);
        return keepForCleanup ? scene : null;
    }
}
