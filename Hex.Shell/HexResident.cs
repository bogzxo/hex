using System.Collections.Concurrent;

using Horizon.Core;

namespace Hex.Shell;

/// <summary>Lets a face dispose of its resources before the window manager sleeps.</summary>
internal sealed record HexResidentPolicy(Action DropResources, Func<bool> ResourcesReleased,
    float ReleaseTimeoutSeconds, Action? Sleeping = null, Action<bool>? Leaving = null);

/// <summary>Receives a face's existing pipe protocol and optionally keeps its window asleep between uses.</summary>
internal sealed class HexResident : IDisposable
{
    private readonly string pipe;
    private readonly string threadName;
    private readonly Action wake;
    private readonly WindowManager? window;
    private readonly HexResidentPolicy? policy;
    private readonly ConcurrentQueue<string> heard = new();
    private readonly Dictionary<string, Action<string>> verbs = new(StringComparer.Ordinal);
    private readonly CancellationTokenSource stop = new();
    private Func<bool>? requested;
    private volatile bool ownsPipe;
    private volatile bool persistent;
    private volatile bool quitting;
    private volatile bool sleepAsked;
    private float fallingFor;

    internal HexResident(string pipe, Action wake, string? threadName = null)
    {
        this.pipe = pipe;
        this.wake = wake;
        this.threadName = threadName ?? $"{pipe} instance";
    }

    internal HexResident(WindowManager window, string pipe, HexResidentPolicy policy, string? threadName = null)
        : this(pipe, window.Wake, threadName)
    {
        this.window = window;
        this.policy = policy;
    }

    internal bool Asleep { get; private set; }
    internal bool FallingAsleep { get; private set; }

    internal static bool WantsToStay(bool persistentProcess, string? persistentVariable) =>
        persistentProcess || persistentVariable == "1";

    /// <summary>The handler receives the original line on the simulation thread.</summary>
    internal void OnVerb(string verb, Action<string> receive) => verbs.Add(verb, receive);

    internal void Start()
    {
        new Thread(Listen) { IsBackground = true, Name = threadName }.Start();
        if (window is not null)
        {
            requested = MayClose;
            window.CloseRequested = requested;
        }
    }

    private void Listen()
    {
        HexInstance.Serve(pipe, line =>
        {
            heard.Enqueue(line);
            wake();
        }, stop.Token, () => ownsPipe = true);
        ownsPipe = false;
    }

    private bool MayClose()
    {
        if (quitting || !ownsPipe || !persistent)
            return true;

        sleepAsked = true;
        wake();
        return false;
    }

    internal void Tick(float dt)
    {
        if (window is not null && Hex.Platform.HexUpdateShutdown.TakeRequest())
        {
            Quit();
            return;
        }

        while (heard.TryDequeue(out string? line))
        {
            int separator = line.IndexOf('|');
            string verb = separator < 0 ? line : line[..separator];
            if (verbs.TryGetValue(verb, out Action<string>? receive))
                receive(line);
        }

        if (window is null || policy is null)
            return;

        if (sleepAsked)
        {
            sleepAsked = false;
            window.Hide();
            policy.DropResources();
            FallingAsleep = true;
            fallingFor = 0.0f;
        }

        if (!FallingAsleep)
            return;

        fallingFor += dt;
        if (policy.ResourcesReleased() || fallingFor >= policy.ReleaseTimeoutSeconds)
        {
            FallingAsleep = false;
            Asleep = true;
            policy.Sleeping?.Invoke();
            window.Sleep();
        }
        else
        {
            window.RequestTickIn(1.0f / 60.0f);
        }
    }

    internal void ApplySettings(bool persistentProcess, bool moduleEnabled)
    {
        persistent = moduleEnabled && WantsToStay(persistentProcess, Environment.GetEnvironmentVariable("HEX_PERSISTENT"));
        if (!persistent && (Asleep || FallingAsleep || sleepAsked))
        {
            policy?.Leaving?.Invoke(moduleEnabled);
            Quit();
        }
    }

    internal void Resume()
    {
        FallingAsleep = false;
        if (!Asleep)
            return;

        Asleep = false;
        window?.Resume();
    }

    internal void Quit()
    {
        quitting = true;
        sleepAsked = false;
        Resume();
        window?.Close();
    }

    public void Dispose()
    {
        stop.Cancel();
        if (window is not null && window.CloseRequested == requested)
            window.CloseRequested = null;
    }
}
