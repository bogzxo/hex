using System.Numerics;

using Hex.Platform;

using Horizon.Core;

namespace Hex.Shell;

/// <summary>The arguments a face inspects before a logger, identity, or window has been chosen.</summary>
internal readonly record struct HexAppArgs(string[] Arguments, string? ProcessPath);

internal readonly record struct HexAppTrace(string Main, string Engine, string Scene);

/// <summary>A face's identity, window title, log and route through the desktop entry point.</summary>
internal abstract class HexAppSpec(string title, HexAppIdentity identity, string icon, Vector3 loadingColor,
    string logFile, HexAppTrace trace, HexMode? legacyMode, HexChildSelfTestSuite? childSelfTest)
{
    internal string Title { get; } = title;
    internal HexAppIdentity Identity { get; } = identity;
    internal string Icon { get; } = icon;
    internal Vector3 LoadingColor { get; } = loadingColor;
    internal string LogFile { get; } = logFile;
    internal HexAppTrace Trace { get; } = trace;
    internal HexMode? LegacyMode { get; } = legacyMode;
    internal HexChildSelfTestSuite? ChildSelfTest { get; } = childSelfTest;

    internal abstract bool TryRun(HexAppArgs args, Action<HexAppArgs>? initializeLegacyFaces);
}

/// <summary>The app parses its arguments once and keeps their meaning in its own launch type.</summary>
internal sealed class HexAppSpec<TLaunch>(string title, HexAppIdentity identity, string icon, Vector3 loadingColor,
    string logFile, HexAppTrace trace, Func<HexAppArgs, TLaunch?> match, Action<TLaunch> run,
    Func<TLaunch, bool>? forwardBeforeLog = null, HexMode? legacyMode = null, HexChildSelfTestSuite? childSelfTest = null)
    : HexAppSpec(title, identity, icon, loadingColor, logFile, trace, legacyMode, childSelfTest)
    where TLaunch : class
{
    internal override bool TryRun(HexAppArgs args, Action<HexAppArgs>? initializeLegacyFaces)
    {
        if (match(args) is not { } launch)
            return false;

        if (forwardBeforeLog?.Invoke(launch) != true)
        {
            HexAppHost.Begin(this, args, initializeLegacyFaces);
            run(launch);
        }

        return true;
    }
}

/// <summary>A face's choice of desktop window and timing for this launch.</summary>
internal readonly record struct HexAppWindow(bool SelfTest, RunMode Mode = RunMode.Application,
    Vector2? Size = null, bool StartHidden = false, bool FastFrames = false, bool FastUpdates = false);
