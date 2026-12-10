using System.Collections.Concurrent;

namespace Hex.Core.Modules;

/// <summary>
/// Runtime feature gate and host registry for Hex's optional modules. Checked on startup and on live toggles so
/// disabled modules allocate nothing, register no ticks, and never load optional native libraries.
/// </summary>
public static partial class HexModules
{
    /// <summary>CLI flag to disable a module for this run: <c>--no-module link</c> or <c>--no-module=link,notebooks</c>.</summary>
    public const string DISABLE_ARGUMENT = "--no-module";
    public const string DISABLE_ARGUMENT_ALIAS = "--disable-module";
    /// <summary>CLI flag to enable a module for this run: <c>--enable-module link</c> or <c>--enable-module=link,notebooks</c>.</summary>
    public const string ENABLE_ARGUMENT = "--enable-module";

    private static readonly ConcurrentDictionary<string, bool> EnabledMap = new(StringComparer.OrdinalIgnoreCase);
    private static readonly ConcurrentDictionary<string, bool> ForcedOff = new(StringComparer.OrdinalIgnoreCase);
    private static readonly ConcurrentDictionary<string, bool> ForcedOn = new(StringComparer.OrdinalIgnoreCase);
    private static readonly Lock HostsLock = new();
    private static readonly List<IHexModuleHost> Hosts = [];
    private static volatile IHexModuleHost[] hostSnapshot = [];

    /// <summary>Parses <c>--no-module</c>, <c>--disable-module</c>, and <c>--enable-module</c> CLI flags before the editor starts.</summary>
    public static void ApplyArguments(string[] args)
    {
        for (int i = 0; i < args.Length; i++)
        {
            string arg = args[i];
            int equals = arg.IndexOf('=');
            string flag = equals < 0 ? arg : arg[..equals];
            bool isDisable = flag.Equals(DISABLE_ARGUMENT, StringComparison.OrdinalIgnoreCase)
                || flag.Equals(DISABLE_ARGUMENT_ALIAS, StringComparison.OrdinalIgnoreCase);
            bool isEnable = flag.Equals(ENABLE_ARGUMENT, StringComparison.OrdinalIgnoreCase);
            if (!isDisable && !isEnable)
                continue;

            string? value = equals >= 0
                ? arg[(equals + 1)..]
                : i + 1 < args.Length && !args[i + 1].StartsWith('-') ? args[++i] : null;
            if (value is null)
                continue;

            if (isDisable)
                ForceOffList(value);
            else
                ForceOnList(value);
        }
    }

    private static void ForceOffList(string csv)
    {
        foreach (string raw in csv.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            ForceOff(raw);
    }

    private static void ForceOnList(string csv)
    {
        foreach (string raw in csv.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            ForceOn(raw);
    }

    /// <summary>Forces a module off for the lifetime of this process (used by CLI overrides and tests).</summary>
    public static void ForceOff(string id)
    {
        if (IsForcedOff(id))
            return;
        ApplyEffectiveChanges(() =>
        {
            ForcedOn.TryRemove(id, out _);
            ForcedOff[id] = true;
        });
        if (initialized)
            ReportDependencyProblems();
    }

    /// <summary>Forces a module on for the lifetime of this process (used by <c>--enable-module</c>).</summary>
    public static void ForceOn(string id)
    {
        if (IsForcedOn(id) && !IsForcedOff(id))
            return;
        ApplyEffectiveChanges(() =>
        {
            ForcedOff.TryRemove(id, out _);
            ForcedOn[id] = true;
        });
        if (initialized)
            ReportDependencyProblems();
    }

    /// <summary>Whether the named module was forced off by a CLI override for this process.</summary>
    public static bool IsForcedOff(string id) => ForcedOff.ContainsKey(id);

    /// <summary>Whether the named module was forced on by a CLI override for this process.</summary>
    public static bool IsForcedOn(string id) => ForcedOn.ContainsKey(id);

    /// <summary>
    /// Whether the saved setting for <paramref name="moduleId"/> differs from the active session's state, meaning a
    /// restart is needed for the change to take effect. Returns false when the module is forced off for this run.
    /// </summary>
    public static bool IsConfiguredDifferent(string moduleId, bool configuredEnabled)
    {
        return HexModuleCatalog.Graph.IsActive(moduleId,
            id => id.Equals(moduleId, StringComparison.OrdinalIgnoreCase) ? configuredEnabled : IsConfigured(id), RunOverrides)
            != IsEnabled(moduleId);
    }

    /// <summary>Maps a settings key (such as <c>module_agentic</c>) to its registered module identifier.</summary>
    public static bool TryGetModuleIdForSettingKey(string key, out string moduleId)
    {
        foreach (HexModuleDescriptor descriptor in HexModuleCatalog.All)
        {
            if (string.Equals(descriptor.SettingKey, key, StringComparison.OrdinalIgnoreCase))
            {
                moduleId = descriptor.Id;
                return true;
            }
        }

        moduleId = string.Empty;
        return false;
    }

    /// <summary>
    /// Whether a module's configured value waits for Hex to restart: it differs from the active session and the module
    /// is one that only changes on a restart (<see cref="HexModuleDescriptor.RestartRequired"/>). A module that changes
    /// at once never waits, whatever the session has.
    /// </summary>
    public static bool NeedsRestart(string moduleId, bool configuredEnabled) =>
        NeedsRestart(moduleId, id => id.Equals(moduleId, StringComparison.OrdinalIgnoreCase) ? configuredEnabled : IsConfigured(id));

    /// <summary>Whether the given settings key is a module toggle whose configured value waits for a restart (<see cref="NeedsRestart"/>).</summary>
    public static bool ModuleKeyNeedsRestart(string key, bool configuredValue) =>
        TryGetModuleIdForSettingKey(key, out string moduleId) && NeedsRestart(moduleId, configuredValue);

    /// <summary>Counts how many registered optional modules have a configured value that waits for a restart.</summary>
    public static int PendingRestartCount(Func<string, bool> configuredOf)
    {
        ArgumentNullException.ThrowIfNull(configuredOf);
        HexModuleGraph graph = HexModuleCatalog.Graph;
        return CountPending(graph, id => configuredOf(graph.Find(id)!.SettingKey));
    }

    /// <summary>Counts how many optional module flags in <paramref name="settings"/> wait for a restart.</summary>
    internal static int PendingModuleRestartCount(HexSettings settings) => CountPending(HexModuleCatalog.Graph, settings.ModuleEnabled);

    private static int CountPending(HexModuleGraph graph, Func<string, bool> configured)
    {
        int count = 0;
        foreach (HexModuleDescriptor module in graph.TopologicalOrder)
            if (NeedsRestart(module.Id, configured))
                count++;
        return count;
    }

    /// <summary>Whether any optional module flag in <paramref name="settings"/> requires a restart to take effect.</summary>
    internal static bool HasPendingModuleRestart(HexSettings settings) => PendingModuleRestartCount(settings) > 0;

    /// <summary>Applies user settings to the runtime module flags. CLI forced-off overrides always win.</summary>
    public static void SetEnabled(string id, bool enabled) => ApplyEffectiveChanges(() => SeedModule(id, enabled));

    private static void SeedModule(string id, bool enabled)
    {
        Configured[id] = enabled;
        EnabledMap[id] = enabled;
        enabledSnapshot = null;
    }

    /// <summary>
    /// Whether the named module is enabled right now. Respects CLI overrides, <see cref="HexAi.Off"/> (which turns off
    /// <see cref="HexModuleId.Agentic"/> and <see cref="HexModuleId.LocalAi"/>), and defaults from <see cref="HexModuleCatalog"/>.
    /// Zero allocations on the hot path.
    /// </summary>
    public static bool IsEnabled(string id)
    {
        EnabledSnapshot snap = CurrentSnapshot();
        if (TryGetBuiltInBit(id, out uint bit))
            return (snap.BuiltInMask & bit) != 0;
        if (snap.Custom.TryGetValue(id, out bool enabled))
            return enabled;
        return !ForcedByRun(id) && SessionSelected(id);
    }

    /// <summary>
    /// Whether a module's optional native DLL is present on disk (or the module has no separate native library).
    /// Does NOT load the native library into the process.
    /// </summary>
    public static bool IsInstalled(string id, string? programFolder = null)
    {
        HexModuleGraph graph = HexModuleCatalog.Graph;
        return graph.Find(id) is null || graph.IsActive(id, each =>
            graph.Find(each)?.NativeLibrary is not { Length: > 0 } lib || HasModuleFiles(lib));

        bool HasModuleFiles(string library)
        {
            string root = programFolder ?? HexHost.ProgramFolder;
            if (HexNativeModule.ExistsOnDisk(library, root))
                return true;
            if (File.Exists(Path.Combine(root, "modules", library, library + ".dll")))
                return true;
            if (HexModuleDiscovery.Find(id, root, programFolder is null ? HexData.Root : null) is { } discovered
                && discovered.EntryAssemblyPath is { Length: > 0 } asm && File.Exists(asm))
                return true;
            return false;
        }
    }

    /// <summary>Registers a module host for centralized activation, deactivation, and ticking.</summary>
    public static void RegisterHost(IHexModuleHost host)
    {
        ArgumentNullException.ThrowIfNull(host);
        lock (HostsLock)
        {
            Hosts.RemoveAll(existing => string.Equals(existing.Id, host.Id, StringComparison.OrdinalIgnoreCase));
            Hosts.Add(host);
            hostSnapshot = [.. Hosts];
        }
    }

    /// <summary>Reconciles all registered hosts with the current enabled state. Simulation thread.</summary>
    public static void ReconcileHosts()
    {
        foreach (IHexModuleHost host in hostSnapshot)
        {
            bool wanted = IsEnabled(host.Id);
            if (!wanted && host.IsActive)
                host.Deactivate();
        }
    }

    /// <summary>Ticks only currently active registered hosts. Zero allocations.</summary>
    public static void TickActiveHosts(float dt)
    {
        IHexModuleHost[] current = hostSnapshot;
        for (int i = 0; i < current.Length; i++)
        {
            IHexModuleHost host = current[i];
            if (host.IsActive && IsEnabled(host.Id))
                host.Tick(dt);
        }
    }

    /// <summary>Resets runtime state. For unit tests only.</summary>
    internal static void ResetForTests()
    {
        EnabledMap.Clear();
        Configured.Clear();
        ForcedOff.Clear();
        ForcedOn.Clear();
        initialized = false;
        enabledSnapshot = null;
        lock (ReportedDependencyProblems)
            ReportedDependencyProblems.Clear();
        lock (HostsLock)
        {
            Hosts.Clear();
            hostSnapshot = [];
            EnabledHooks.Clear();
            DisabledHooks.Clear();
        }
    }
}
