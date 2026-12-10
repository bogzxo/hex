using System.Collections.Concurrent;
using System.Collections.Frozen;

using Horizon.Logging;

namespace Hex.Core.Modules;

public static partial class HexModules
{
    private static readonly ConcurrentDictionary<string, bool> Configured = new(StringComparer.OrdinalIgnoreCase);
    private static readonly HashSet<string> ReportedDependencyProblems = new(StringComparer.Ordinal);
    private static readonly Func<string, bool> SessionPolicy = SessionSelected;
    private static readonly Func<string, bool> RunOverrides = ForcedByRun;
    private static volatile EnabledSnapshot? enabledSnapshot;
    private static bool initialized;

    private sealed class EnabledSnapshot(
        HexModuleGraph graph,
        bool aiOff,
        uint builtInMask,
        FrozenDictionary<string, bool> custom)
    {
        public HexModuleGraph Graph { get; } = graph;
        public bool AiOff { get; } = aiOff;
        public uint BuiltInMask { get; } = builtInMask;
        public FrozenDictionary<string, bool> Custom { get; } = custom;
    }

    private static EnabledSnapshot CurrentSnapshot()
    {
        EnabledSnapshot? snap = enabledSnapshot;
        if (snap is not null && ReferenceEquals(snap.Graph, HexModuleCatalog.Graph) && snap.AiOff == HexAi.Off)
            return snap;

        enabledSnapshot = null;
        snap = BuildSnapshot();
        enabledSnapshot = snap;
        return snap;
    }

    private static EnabledSnapshot BuildSnapshot()
    {
        HexModuleGraph graph = HexModuleCatalog.Graph;
        bool aiOff = HexAi.Off;
        uint builtInMask = 0;
        if (graph.IsActive(HexModuleId.Link, SessionPolicy, RunOverrides)) builtInMask |= 1u << 0;
        if (graph.IsActive(HexModuleId.LocalAi, SessionPolicy, RunOverrides)) builtInMask |= 1u << 1;
        if (graph.IsActive(HexModuleId.Agentic, SessionPolicy, RunOverrides)) builtInMask |= 1u << 2;
        if (graph.IsActive(HexModuleId.Notebooks, SessionPolicy, RunOverrides)) builtInMask |= 1u << 3;
        if (graph.IsActive(HexModuleId.Designer, SessionPolicy, RunOverrides)) builtInMask |= 1u << 4;
        if (graph.IsActive(HexModuleId.Photos, SessionPolicy, RunOverrides)) builtInMask |= 1u << 5;
        if (graph.IsActive(HexModuleId.Graphics, SessionPolicy, RunOverrides)) builtInMask |= 1u << 6;
        if (graph.IsActive(HexModuleId.Horizon, SessionPolicy, RunOverrides)) builtInMask |= 1u << 7;

        FrozenDictionary<string, bool> custom = FrozenDictionary<string, bool>.Empty;
        if (graph.TopologicalOrder.Count > 8)
        {
            var map = new Dictionary<string, bool>(graph.TopologicalOrder.Count - 8, StringComparer.OrdinalIgnoreCase);
            foreach (HexModuleDescriptor module in graph.TopologicalOrder)
            {
                if (!TryGetBuiltInBit(module.Id, out _))
                    map[module.Id] = graph.IsActive(module.Id, SessionPolicy, RunOverrides);
            }
            if (map.Count > 0)
                custom = map.ToFrozenDictionary(StringComparer.OrdinalIgnoreCase);
        }

        return new EnabledSnapshot(graph, aiOff, builtInMask, custom);
    }

    private static bool TryGetBuiltInBit(string id, out uint bit)
    {
        switch (id)
        {
            case HexModuleId.Link: bit = 1u << 0; return true;
            case HexModuleId.LocalAi: bit = 1u << 1; return true;
            case HexModuleId.Agentic: bit = 1u << 2; return true;
            case HexModuleId.Notebooks: bit = 1u << 3; return true;
            case HexModuleId.Designer: bit = 1u << 4; return true;
            case HexModuleId.Photos: bit = 1u << 5; return true;
            case HexModuleId.Graphics: bit = 1u << 6; return true;
            case HexModuleId.Horizon: bit = 1u << 7; return true;
            default:
                return TryGetBuiltInBitIgnoreCase(id, out bit);
        }
    }

    private static bool TryGetBuiltInBitIgnoreCase(string id, out uint bit)
    {
        if (string.Equals(id, HexModuleId.Link, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 0; return true; }
        if (string.Equals(id, HexModuleId.LocalAi, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 1; return true; }
        if (string.Equals(id, HexModuleId.Agentic, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 2; return true; }
        if (string.Equals(id, HexModuleId.Notebooks, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 3; return true; }
        if (string.Equals(id, HexModuleId.Designer, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 4; return true; }
        if (string.Equals(id, HexModuleId.Photos, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 5; return true; }
        if (string.Equals(id, HexModuleId.Graphics, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 6; return true; }
        if (string.Equals(id, HexModuleId.Horizon, StringComparison.OrdinalIgnoreCase)) { bit = 1u << 7; return true; }
        bit = 0;
        return false;
    }

    /// <summary>The user's raw switch, including changes that take effect after a restart.</summary>
    public static bool IsConfigured(string id) =>
        Configured.GetValueOrDefault(id, HexModuleCatalog.ConfiguredDefault(id));

    private static bool SessionSelected(string id) =>
        IsForcedOn(id)
        || (EnabledMap.TryGetValue(id, out bool enabled) ? enabled : HexModuleCatalog.Graph.Find(id)?.DefaultEnabled ?? true);

    private static bool ForcedByRun(string id) => IsForcedOff(id)
        || HexAi.Off && (id.Equals(HexModuleId.Agentic, StringComparison.OrdinalIgnoreCase)
            || id.Equals(HexModuleId.LocalAi, StringComparison.OrdinalIgnoreCase));

    /// <summary>The first unavailable direct requirement in this session, if any.</summary>
    public static string? BlockingRequirement(string id) =>
        HexModuleCatalog.Graph.BlockingRequirement(id, SessionPolicy, RunOverrides);

    internal static void InitializeSettings(HexSettings settings)
    {
        if (!initialized)
        {
            initialized = true;
            foreach (HexModule module in HexModuleCatalog.Definitions)
                SeedModule(module.Id, settings.ModuleEnabled(module.Id));
        }
        else
            ApplyLiveSettings(settings, settings);
        enabledSnapshot = null;
        ReportDependencyProblems();
    }

    private static void ReportDependencyProblems()
    {
        HexModuleGraph graph = HexModuleCatalog.Graph;
        foreach (HexModuleDependencyIssue issue in graph.Issues)
            Report(issue.ToString());
        foreach (HexModuleDescriptor module in graph.TopologicalOrder)
            if (SessionSelected(module.Id) && !ForcedByRun(module.Id) && BlockingRequirement(module.Id) is { } requirement)
                Report($"Module '{module.Id}' is inactive because it requires '{requirement}'"
                    + (ForcedByRun(requirement) ? ", which is forced off for this run." : "."));

        static void Report(string message)
        {
            lock (ReportedDependencyProblems)
                if (ReportedDependencyProblems.Add(message))
                    Log.Warning($"[Hex modules] {message}");
        }
    }

    /// <summary>Whether the effective state would change on restart given all the configured switches.</summary>
    internal static bool NeedsRestart(string id, Func<string, bool> configured)
    {
        HexModuleGraph graph = HexModuleCatalog.Graph;
        return graph.IsActive(id, configured, RunOverrides) != graph.IsActive(id, LiveState, RunOverrides);

        bool LiveState(string each) => graph.Find(each)?.RestartRequired == true ? SessionSelected(each) : configured(each);
    }

    private static void ApplyEffectiveChanges(Action update)
    {
        var order = HexModuleCatalog.Graph.TopologicalOrder;
        var before = new bool[order.Count];
        for (int i = 0; i < order.Count; i++)
            before[i] = IsEnabled(order[i].Id);

        update();
        enabledSnapshot = null;

        var after = new bool[order.Count];
        for (int i = 0; i < order.Count; i++)
            after[i] = IsEnabled(order[i].Id);
        for (int i = order.Count - 1; i >= 0; i--)
            if (before[i] && !after[i])
                NotifyTransition(order[i].Id, enabled: false);
        for (int i = 0; i < order.Count; i++)
            if (!before[i] && after[i])
                NotifyTransition(order[i].Id, enabled: true);
    }

    private static void NotifyTransition(string id, bool enabled)
    {
        foreach (IHexModuleHost host in hostSnapshot)
        {
            if (!HostMatches(host, id))
                continue;

            if (!enabled && host.IsActive)
                host.Deactivate();
            else if (enabled && host is DeferredHost { WasCreated: true, IsActive: false })
                host.Activate();
        }

        Action? action;
        lock (HostsLock)
            action = (enabled ? EnabledHooks : DisabledHooks).GetValueOrDefault(id);
        action?.Invoke();
    }

    internal static void ApplyModuleChoices(IReadOnlyList<HexModuleChange> changes)
    {
        if (changes.Count == 0)
            return;
        ApplyEffectiveChanges(() =>
        {
            foreach (var (module, enabled) in changes)
            {
                Configured[module.Id] = enabled;
                if (!module.RestartRequired)
                    EnabledMap[module.Id] = enabled;
            }
        });
    }
}
