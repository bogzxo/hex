namespace Hex.Core.Modules;

/// <summary>The optional modules in settings and installer display order.</summary>
public static class HexModuleCatalog
{
    private static readonly Lock Gate = new();
    private static readonly HexModule[] FirstParty =
    [
        LinkModule.Definition,
        LocalAiModule.Definition,
        AgenticModule.Definition,
        NotebooksModule.Definition,
        DesignerModule.Definition,
        PhotosModule.Definition,
        HorizonModule.Definition,
        GraphicsModule.Definition
    ];
    /// <summary>The definitions shipped with Hex, in persisted settings order.</summary>
    public static IReadOnlyList<HexModule> BuiltIns { get; } = Array.AsReadOnly(FirstParty);

    private static readonly List<HexModuleDescriptor> Registered = [.. FirstParty];
    private static volatile CatalogSnapshot snapshot = new([.. Registered]);

    /// <summary>All registered modules, including legacy runtime descriptors.</summary>
    public static IReadOnlyList<HexModuleDescriptor> All => snapshot.All;

    /// <summary>Dependencies and their validation results for the current catalog.</summary>
    public static HexModuleGraph Graph => snapshot.Graph;

    /// <summary>Definitions that provide settings, built-in modules followed by runtime additions.</summary>
    public static IReadOnlyList<HexModule> Definitions => snapshot.Definitions;

    public static HexModuleDescriptor? Find(string id)
    {
        foreach (HexModuleDescriptor descriptor in snapshot.Entries)
            if (string.Equals(descriptor.Id, id, StringComparison.OrdinalIgnoreCase))
                return descriptor;

        return null;
    }

    /// <summary>Finds a persisted module toggle by its key.</summary>
    public static HexModule? FindSettingKey(string key)
    {
        IReadOnlyList<HexModule> definitions = Definitions;
        for (int i = 0; i < definitions.Count; i++)
            if (string.Equals(definitions[i].SettingKey, key, StringComparison.OrdinalIgnoreCase))
                return definitions[i];

        return null;
    }

    /// <summary>Finds a declared row and the module that owns it.</summary>
    public static (HexModule? Module, ModuleSetting? Setting) FindSetting(string key)
    {
        IReadOnlyList<HexModule> definitions = Definitions;
        for (int i = 0; i < definitions.Count; i++)
        {
            HexModule module = definitions[i];
            for (int row = 0; row < module.Settings.Count; row++)
                if (module.Settings[row].Key == key)
                    return (module, module.Settings[row]);
        }
        return default;
    }

    /// <summary>The configured default, independent of a runtime-only descriptor replacement.</summary>
    public static bool ConfiguredDefault(string id)
    {
        foreach (HexModule module in FirstParty)
            if (string.Equals(module.Id, id, StringComparison.OrdinalIgnoreCase))
                return module.DefaultEnabled;

        return Find(id)?.DefaultEnabled ?? true;
    }

    /// <summary>Registers a module. Replacing an ID keeps its existing position in the catalog.</summary>
    public static void Register(HexModuleDescriptor descriptor)
    {
        ArgumentNullException.ThrowIfNull(descriptor);
        lock (Gate)
        {
            int index = Registered.FindIndex(existing => string.Equals(existing.Id, descriptor.Id, StringComparison.OrdinalIgnoreCase));
            if (index < 0)
                Registered.Add(descriptor);
            else
                Registered[index] = descriptor;

            snapshot = new([.. Registered]);
        }
    }

    internal static void RemoveRuntimeDefinitionForTests(string id)
    {
        lock (Gate)
        {
            int index = Registered.FindIndex(FirstParty.Length, module => string.Equals(module.Id, id, StringComparison.OrdinalIgnoreCase));
            if (index >= 0)
            {
                Registered.RemoveAt(index);
                snapshot = new([.. Registered]);
            }
        }
    }

    private sealed class CatalogSnapshot(HexModuleDescriptor[] entries)
    {
        public HexModuleGraph Graph { get; } = new(entries);
        public HexModuleDescriptor[] Entries { get; } = entries;
        public IReadOnlyList<HexModuleDescriptor> All { get; } = Array.AsReadOnly(entries);
        public IReadOnlyList<HexModule> Definitions { get; } = SettingsDefinitions(entries);

        private static IReadOnlyList<HexModule> SettingsDefinitions(HexModuleDescriptor[] entries) =>
            entries.Length == FirstParty.Length ? BuiltIns : Array.AsReadOnly<HexModule>(
                [.. FirstParty, .. entries.Skip(FirstParty.Length).OfType<HexModule>()]);
    }
}
