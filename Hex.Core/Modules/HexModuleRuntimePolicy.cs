using System.Collections.Concurrent;

using Horizon.Logging;

namespace Hex.Core.Modules;

public static partial class HexModules
{
    private static readonly ConcurrentDictionary<string, bool> Configured = new(StringComparer.OrdinalIgnoreCase);
    private static readonly HashSet<string> ReportedDependencyProblems = new(StringComparer.Ordinal);
    private static readonly Func<string, bool> SessionPolicy = SessionSelected;
    private static readonly Func<string, bool> RunOverrides = ForcedByRun;
    private static bool initialized;

    /// <summary>The user's raw switch, including changes that take effect after a restart.</summary>
    public static bool IsConfigured(string id) =>
        Configured.GetValueOrDefault(id, HexModuleCatalog.ConfiguredDefault(id));

    private static bool SessionSelected(string id) =>
        EnabledMap.TryGetValue(id, out bool enabled) ? enabled : HexModuleCatalog.Graph.Find(id)?.DefaultEnabled ?? true;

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
