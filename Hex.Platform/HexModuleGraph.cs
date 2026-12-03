namespace Hex.Core.Modules;

/// <summary>A planned change to a configured module switch, in dependency order.</summary>
public sealed record HexModuleChange(HexModuleDescriptor Module, bool Enabled);

/// <summary>A dependency declaration that cannot be resolved.</summary>
public sealed record HexModuleDependencyIssue(string ModuleId, string Requirement, bool Cycle)
{
    public override string ToString() => Cycle
        ? $"Module '{ModuleId}' is in a dependency cycle through '{Requirement}'."
        : $"Module '{ModuleId}' requires unknown module '{Requirement}'.";
}

/// <summary>A validated graph over one catalog snapshot. Settings and installer display order are independent of this order.</summary>
public sealed class HexModuleGraph
{
    private readonly Dictionary<string, HexModuleDescriptor> modules;
    private readonly Dictionary<string, string[]> requirements;
    private readonly Dictionary<string, HexModuleDependencyIssue> invalid = new(StringComparer.OrdinalIgnoreCase);

    public HexModuleGraph(IEnumerable<HexModuleDescriptor> definitions)
    {
        modules = definitions.ToDictionary(module => module.Id, StringComparer.OrdinalIgnoreCase);
        requirements = modules.ToDictionary(pair => pair.Key, pair => pair.Value.Requires
            .Distinct(StringComparer.OrdinalIgnoreCase).ToArray(), StringComparer.OrdinalIgnoreCase);

        var visiting = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var visited = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var path = new List<string>();
        var order = new List<HexModuleDescriptor>();
        var issues = new List<HexModuleDependencyIssue>();
        foreach (string id in modules.Keys)
            Visit(id);
        TopologicalOrder = order.AsReadOnly();
        Issues = issues.AsReadOnly();

        void Visit(string id)
        {
            if (visited.Contains(id))
                return;
            if (!visiting.Add(id))
            {
                int start = path.FindIndex(part => part.Equals(id, StringComparison.OrdinalIgnoreCase));
                for (int i = start; i < path.Count; i++)
                    Report(new(path[i], i + 1 < path.Count ? path[i + 1] : id, Cycle: true));
                return;
            }

            path.Add(id);
            foreach (string required in requirements[id])
            {
                if (modules.TryGetValue(required, out HexModuleDescriptor? dependency))
                    Visit(dependency.Id);
                else
                    Report(new(id, required, Cycle: false));
            }
            path.RemoveAt(path.Count - 1);
            visiting.Remove(id);
            visited.Add(id);
            order.Add(modules[id]);
        }

        void Report(HexModuleDependencyIssue issue)
        {
            if (invalid.TryAdd(issue.ModuleId, issue))
                issues.Add(issue);
        }
    }

    /// <summary>Requirements precede dependents wherever the graph permits it. Invalid entries remain inspectable.</summary>
    public IReadOnlyList<HexModuleDescriptor> TopologicalOrder { get; }
    public IReadOnlyList<HexModuleDependencyIssue> Issues { get; }

    public HexModuleDescriptor? Find(string id) => modules.GetValueOrDefault(id);

    /// <summary>Whether a known module and all its requirements can run under the supplied policy.</summary>
    public bool IsActive(string id, Func<string, bool> selected, Func<string, bool>? forcedOff = null)
    {
        if (!requirements.TryGetValue(id, out string[]? required) || invalid.ContainsKey(id)
            || forcedOff?.Invoke(id) == true || !selected(id))
            return false;
        foreach (string requirement in required)
            if (!IsActive(requirement, selected, forcedOff))
                return false;
        return true;
    }

    /// <summary>The first unavailable direct requirement, if any.</summary>
    public string? BlockingRequirement(string id, Func<string, bool> selected, Func<string, bool>? forcedOff = null)
    {
        if (!requirements.TryGetValue(id, out string[]? required))
            return null;
        foreach (string requirement in required)
            if (!IsActive(requirement, selected, forcedOff))
                return requirement;
        return null;
    }

    public HexModuleDependencyIssue? IssueOf(string id) => invalid.GetValueOrDefault(id);

    /// <summary>All transitive dependents in display order.</summary>
    public IEnumerable<HexModuleDescriptor> Dependents(string id)
    {
        var reached = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { id };
        bool added;
        do
        {
            added = false;
            foreach (var (module, required) in requirements)
                if (!reached.Contains(module) && required.Any(reached.Contains))
                    added |= reached.Add(module);
        } while (added);

        reached.Remove(id);
        return modules.Values.Where(module => reached.Contains(module.Id));
    }

    /// <summary>
    /// Plans a UI switch change. Enabling includes transitive requirements; disabling includes configured dependents.
    /// Null means enabling is impossible because the declaration itself is invalid.
    /// </summary>
    public IReadOnlyList<HexModuleChange>? Plan(string id, bool enabled, Func<string, bool> selected)
    {
        if (Find(id) is not { } module)
            return null;

        if (enabled && !IsActive(id, static _ => true))
            return null;

        var affected = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { module.Id };
        if (enabled)
            IncludeRequirements(module.Id);
        else
            affected.UnionWith(Dependents(module.Id).Select(dependent => dependent.Id));

        IEnumerable<HexModuleDescriptor> order = enabled ? TopologicalOrder : TopologicalOrder.Reverse();
        return order.Where(each => affected.Contains(each.Id) && selected(each.Id) != enabled)
            .Select(each => new HexModuleChange(each, enabled)).ToArray();

        void IncludeRequirements(string id)
        {
            foreach (string required in requirements[id])
                if (affected.Add(required))
                    IncludeRequirements(required);
        }
    }
}
