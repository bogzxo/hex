namespace Hex.Core.Modules;

public static partial class HexModules
{
    private static readonly Dictionary<string, Action> EnabledHooks = new(StringComparer.OrdinalIgnoreCase);
    private static readonly Dictionary<string, Action> DisabledHooks = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Registers an action for a configured live enable on the simulation thread.</summary>
    public static IDisposable OnEnabled(string id, Action action, bool runForCurrentState = false) =>
        OnConfigured(id, action, enabled: true, runForCurrentState);

    /// <summary>Registers an action for a configured live disable on the simulation thread.</summary>
    public static IDisposable OnDisabled(string id, Action action, bool runForCurrentState = false) =>
        OnConfigured(id, action, enabled: false, runForCurrentState);

    private static IDisposable OnConfigured(string id, Action action, bool enabled, bool runForCurrentState)
    {
        ArgumentNullException.ThrowIfNull(action);
        bool configured = EnabledMap.GetValueOrDefault(id, HexModuleCatalog.ConfiguredDefault(id));
        if (runForCurrentState && configured == enabled)
            action();

        var hooks = enabled ? EnabledHooks : DisabledHooks;
        lock (HostsLock)
            hooks[id] = hooks.GetValueOrDefault(id) + action;

        return new HookRegistration(hooks, id, action);
    }

    private sealed class HookRegistration(Dictionary<string, Action> hooks, string id, Action action) : IDisposable
    {
        private Action? registered = action;

        public void Dispose()
        {
            if (Interlocked.Exchange(ref registered, null) is not { } remove)
                return;

            lock (HostsLock)
            {
                Action? remaining = hooks.GetValueOrDefault(id) - remove;
                if (remaining is null)
                    hooks.Remove(id);
                else
                    hooks[id] = remaining;
            }
        }
    }

    /// <summary>Applies a changed live preference. Restart-only modules keep their startup state.</summary>
    internal static void ApplyConfiguredTransition(HexModule module, bool previous, bool current)
    {
        if (module.RestartRequired || previous == current)
            return;

        SetEnabled(module.Id, current);
        Action? action;
        lock (HostsLock)
            action = (current ? EnabledHooks : DisabledHooks).GetValueOrDefault(module.Id);

        ReconcileHosts();
        if (current && IsEnabled(module.Id))
        {
            foreach (IHexModuleHost host in hostSnapshot)
                if (host is DeferredHost { WasCreated: true } && HostMatches(host, module.Id))
                    host.Activate();
        }

        action?.Invoke();
    }

    internal static void ApplyLiveSettings(HexSettings previous, HexSettings current)
    {
        foreach (HexModule module in HexModuleCatalog.Definitions)
            if (!module.RestartRequired)
                ApplyConfiguredTransition(module, previous.ModuleEnabled(module.Id), current.ModuleEnabled(module.Id));
    }

    /// <summary>Registers a factory. The host is first created when the feature asks to activate it.</summary>
    public static void RegisterHost(string id, Func<IHexModuleHost> factory)
    {
        ArgumentNullException.ThrowIfNull(factory);
        RegisterHost(new DeferredHost(id, factory));
    }

    /// <summary>Activates an enabled feature's registered host on demand, on the simulation thread.</summary>
    public static IHexModuleHost? ActivateHost(string id)
    {
        if (!IsEnabled(id))
            return null;

        foreach (IHexModuleHost host in hostSnapshot)
        {
            if (!HostMatches(host, id))
                continue;

            if (!host.IsActive)
                host.Activate();
            return host is DeferredHost deferred ? deferred.Instance : host;
        }
        return null;
    }

    private static bool HostMatches(IHexModuleHost host, string id) =>
        string.Equals(host.Id, id, StringComparison.OrdinalIgnoreCase);

    private sealed class DeferredHost(string id, Func<IHexModuleHost> factory) : IHexModuleHost
    {
        public string Id => id;
        public bool IsActive => Instance?.IsActive ?? false;
        public bool WasCreated => Instance is not null;
        public IHexModuleHost? Instance { get; private set; }

        public void Activate()
        {
            if (Instance is null)
            {
                IHexModuleHost host = factory();
                if (!HostMatches(host, id))
                    throw new InvalidOperationException($"The host for '{id}' identifies itself as '{host.Id}'.");
                Instance = host;
            }
            if (!Instance.IsActive)
                Instance.Activate();
        }

        public void Deactivate() => Instance?.Deactivate();

        public void Tick(float dt) => Instance?.Tick(dt);
    }
}
