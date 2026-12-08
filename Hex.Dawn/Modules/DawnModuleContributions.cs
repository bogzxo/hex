using Hex.Core.Modules;

namespace Hex.Dawn;

/// <summary>Registers a module's commands and menu items in a Dawn window.</summary>
public interface IDawnModuleContribution
{
    void Register(DawnModuleUi ui);
}

/// <summary>Additional contributions supplied by modules at application startup.</summary>
public static class DawnModuleContributions
{
    private static readonly Lock Gate = new();
    private static readonly List<(string Id, Func<IDawnModuleContribution> Create)> Additional = [];
    private static volatile (string Id, Func<IDawnModuleContribution> Create)[] snapshot = [];

    /// <summary>Registers a contribution for a module already in the module catalog.</summary>
    public static void Register(string id, Func<IDawnModuleContribution> create)
    {
        ArgumentNullException.ThrowIfNull(create);
        if (HexModuleCatalog.Find(id) is not { } module)
            throw new ArgumentException($"Unknown module '{id}'. Register its definition first.", nameof(id));
        if (HexModuleCatalog.BuiltIns.Any(builtIn => string.Equals(builtIn.Id, id, StringComparison.OrdinalIgnoreCase)))
            throw new ArgumentException($"'{id}' is a built-in module.", nameof(id));

        lock (Gate)
        {
            int existing = Additional.FindIndex(contribution => string.Equals(contribution.Id, module.Id, StringComparison.OrdinalIgnoreCase));
            var entry = (module.Id, create);
            if (existing < 0)
                Additional.Add(entry);
            else
                Additional[existing] = entry;
            snapshot = [.. Additional];
        }
    }

    internal static ReadOnlySpan<(string Id, Func<IDawnModuleContribution> Create)> Snapshot() => snapshot;

    internal static void ResetForTests()
    {
        lock (Gate)
        {
            Additional.Clear();
            snapshot = [];
        }
    }
}
