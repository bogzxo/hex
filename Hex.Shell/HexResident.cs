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
    private readonly ConcurrentDictionary<string, Action<string>> verbs = new(StringComparer.Ordinal);
    private readonly CancellationTokenSource stop = new();
    private readonly Lock stateLock = new();
    private readonly Lock stopLock = new();
    private Thread? listenThread;
    private Func<bool>? requested;
    private bool ownsPipe;
    private bool persistent;
    private bool quitting;
    private bool sleepAsked;
    private volatile bool asleep;
    private volatile bool fallingAsleep;
    private float fallingFor;
    private int disposed;
    private bool stopDisposed;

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

    internal bool Asleep => asleep;
    internal bool FallingAsleep => fallingAsleep;

    internal static bool WantsToStay(bool persistentProcess, string? persistentVariable) =>
        persistentProcess || persistentVariable == "1";

    /// <summary>The handler receives the original line on the simulation thread.</summary>
    internal void OnVerb(string verb, Action<string> receive)
    {
        if (!verbs.TryAdd(verb, receive))
            throw new ArgumentException($"An item with the same key has already been added. Key: {verb}", nameof(verb));
    }

    internal void Start()
    {
        CancellationToken token = stop.Token;
        listenThread = new Thread(() => Listen(token)) { IsBackground = true, Name = threadName };
        listenThread.Start();
        if (window is not null)
        {
            requested = MayClose;
            window.CloseRequested = requested;
        }
    }

    private void Listen(CancellationToken token)
    {
        try
        {
            HexInstance.Serve(pipe, line =>
            {
                heard.Enqueue(line);
                wake();
            }, token, () =>
            {
                lock (stateLock)
                    ownsPipe = true;
            });
        }
        finally
        {
            lock (stateLock)
                ownsPipe = false;

            lock (stopLock)
            {
                if (Volatile.Read(ref disposed) != 0 && !stopDisposed)
                {
                    stopDisposed = true;
                    stop.Dispose();
                }
            }
        }
    }

    private bool MayClose()
    {
        lock (stateLock)
        {
            if (quitting || !ownsPipe || !persistent)
                return true;

            sleepAsked = true;
        }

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

        bool startSleep = false;
        lock (stateLock)
        {
            if (sleepAsked)
            {
                sleepAsked = false;
                if (persistent && !quitting)
                {
                    fallingAsleep = true;
                    fallingFor = 0.0f;
                    startSleep = true;
                }
            }
        }

        if (startSleep)
        {
            window.Hide();
            policy.DropResources();
        }

        if (!fallingAsleep)
            return;

        fallingFor += dt;
        if (policy.ResourcesReleased() || fallingFor >= policy.ReleaseTimeoutSeconds)
        {
            bool enterSleep = false;
            lock (stateLock)
            {
                if (fallingAsleep && persistent && !quitting)
                {
                    fallingAsleep = false;
                    asleep = true;
                    enterSleep = true;
                }
            }

            if (enterSleep)
            {
                policy.Sleeping?.Invoke();
                window.Sleep();
            }
        }
        else
        {
            window.RequestTickIn(1.0f / 60.0f);
        }
    }

    internal void ApplySettings(bool persistentProcess, bool moduleEnabled)
    {
        bool shouldLeave = false;
        bool stays = moduleEnabled && WantsToStay(persistentProcess, Environment.GetEnvironmentVariable("HEX_PERSISTENT"));
        lock (stateLock)
        {
            persistent = stays;
            if (!persistent && (asleep || fallingAsleep || sleepAsked))
                shouldLeave = true;
        }

        if (shouldLeave)
        {
            policy?.Leaving?.Invoke(moduleEnabled);
            Quit();
        }
    }

    internal void Resume()
    {
        bool wasAsleep;
        lock (stateLock)
        {
            fallingAsleep = false;
            wasAsleep = asleep;
            asleep = false;
        }

        if (wasAsleep)
            window?.Resume();
    }

    internal void Quit()
    {
        lock (stateLock)
        {
            quitting = true;
            sleepAsked = false;
        }

        Resume();
        window?.Close();
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0)
            return;

        if (window is not null && window.CloseRequested == requested)
            window.CloseRequested = null;

        lock (stopLock)
        {
            if (!stopDisposed)
                stop.Cancel();
        }

        if (listenThread is { } thread && Thread.CurrentThread != thread && thread.IsAlive)
            thread.Join(TimeSpan.FromSeconds(2));

        lock (stopLock)
        {
            if ((listenThread is null || !listenThread.IsAlive) && !stopDisposed)
            {
                stopDisposed = true;
                stop.Dispose();
            }
        }
    }
}
