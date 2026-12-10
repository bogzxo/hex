using Hex.Core.Modules;

namespace Hex.Core;

internal sealed partial class HexSettings
{
    private Dictionary<string, bool>? moduleFlags;

    public bool ModuleLink { get => ModuleEnabled(LinkModule.Definition); set => SetModuleEnabled(LinkModule.Definition, value); }
    public bool ModuleLocalAi { get => ModuleEnabled(LocalAiModule.Definition); set => SetModuleEnabled(LocalAiModule.Definition, value); }
    public bool ModuleAgentic { get => ModuleEnabled(AgenticModule.Definition); set => SetModuleEnabled(AgenticModule.Definition, value); }
    public bool ModuleNotebooks { get => ModuleEnabled(NotebooksModule.Definition); set => SetModuleEnabled(NotebooksModule.Definition, value); }
    public bool ModuleDesigner { get => ModuleEnabled(DesignerModule.Definition); set => SetModuleEnabled(DesignerModule.Definition, value); }
    public bool ModulePhotos { get => ModuleEnabled(PhotosModule.Definition); set => SetModuleEnabled(PhotosModule.Definition, value); }
    public bool ModuleHorizon { get => ModuleEnabled(HorizonModule.Definition); set => SetModuleEnabled(HorizonModule.Definition, value); }

    /// <summary>The user's configured choice, before command-line overrides or restart policy.</summary>
    public bool ModuleEnabled(string id) =>
        moduleFlags is not null && moduleFlags.TryGetValue(id, out bool enabled) ? enabled : HexModuleCatalog.ConfiguredDefault(id);

    /// <summary>Changes the user-only preference. The runtime applies it according to restart policy.</summary>
    public void SetModuleEnabled(string id, bool enabled) => SetModuleEnabled(id, enabled, HexModuleCatalog.ConfiguredDefault(id));

    internal void ApplyModuleChoices(IReadOnlyList<HexModuleChange> changes)
    {
        foreach (var (module, enabled) in changes)
            SetModuleEnabled(module.Id, enabled);
    }

    private bool ModuleEnabled(HexModuleDescriptor module) =>
        moduleFlags?.GetValueOrDefault(module.Id, module.DefaultEnabled) ?? module.DefaultEnabled;

    private void SetModuleEnabled(HexModuleDescriptor module, bool enabled) => SetModuleEnabled(module.Id, enabled, module.DefaultEnabled);

    private void SetModuleEnabled(string id, bool enabled, bool defaultEnabled)
    {
        if (enabled == defaultEnabled)
            moduleFlags?.Remove(id);
        else
            (moduleFlags ??= new(StringComparer.OrdinalIgnoreCase))[id] = enabled;
    }

    private static HexSettingRow ModuleFlagRow(HexModuleDescriptor module) => Flag(
        module.SettingKey, settings => settings.ModuleEnabled(module), (settings, value) => settings.SetModuleEnabled(module, value));

    private Dictionary<string, object>? moduleValues;

    /// <summary>The effective value of a declared setting.</summary>
    public T Get<T>(ModuleSetting<T> setting) =>
        moduleValues?.GetValueOrDefault(setting.Key) is T value ? value : setting.Default;

    /// <summary>Sets a typed value. File and settings-page inputs use the row codec to validate their values.</summary>
    public void Set<T>(ModuleSetting<T> setting, T value) where T : notnull
    {
        if (EqualityComparer<T>.Default.Equals(value, setting.Default))
            moduleValues?.Remove(setting.Key);
        else
            (moduleValues ??= new(StringComparer.Ordinal))[setting.Key] = value;
    }

    internal bool DeclaredModuleValuesDiffer(HexSettings other)
    {
        if ((moduleValues?.Count ?? 0) != (other.moduleValues?.Count ?? 0))
            return true;
        return moduleValues is not null && moduleValues.Any(value =>
            !Equals(value.Value, other.moduleValues?.GetValueOrDefault(value.Key)));
    }

    public static bool IsDeclaredModuleKey(string key) =>
        HexModuleCatalog.FindSetting(key).Setting is { } setting && setting is not ModuleSettingLink;

    private static IEnumerable<HexSettingRow> ModuleValueRows(HexModule module)
    {
        foreach (ModuleSetting setting in module.Settings)
        {
            switch (setting)
            {
                case ModuleFlag flag:
                    yield return Flag(flag.Key, settings => settings.Get(flag), (settings, value) => settings.Set(flag, value));
                    break;
                case ModuleChoice choice:
                    yield return Choice(choice.Key, settings => settings.Get(choice), (settings, value) => settings.Set(choice, value), [.. choice.Choices]);
                    break;
                case ModuleNumber number:
                    yield return Number(number.Key, settings => settings.Get(number), (settings, value) => settings.Set(number, value), number.Least, number.Most);
                    break;
                case ModuleText text:
                    yield return Text(text.Key, settings => settings.Get(text), (settings, value) => settings.Set(text, value));
                    break;
            }
        }
    }

    private static IEnumerable<HexSettingRow> AllModuleRows(HexModule module) => ModuleValueRows(module).Prepend(ModuleFlagRow(module));

    /// <summary>Applies the configured module flags at startup.</summary>
    public void ApplyModules() => HexModules.InitializeSettings(this);

    /// <summary>
    /// Reads <c>settings.hor</c> (reusing or populating the startup read cache) and seeds <see cref="HexModules"/>
    /// and <see cref="HexAi"/> before any module library is loaded or registered.
    /// </summary>
    public static void PrepareModulesFromSettings()
    {
        string path = Horizon.UI.Components.TerminalFiles.Settings();
        string old = Path.Combine(HexHost.ProgramFolder, FILE);
        try
        {
            Dictionary<string, Horizon.HIDL.Runtime.IRuntimeValue>? values;
            if (startupRead is { } prepared && prepared.Path == path && prepared.Old == old)
            {
                values = prepared.Values;
            }
            else
            {
                DateTime written = File.GetLastWriteTimeUtc(path);
                DateTime oldWritten = File.GetLastWriteTimeUtc(old);
                var sections = Horizon.UI.Components.SettingsSections.Read(path);
                values = ReadEditorSection(sections, old);
                startupRead = new StartupRead(path, old, written, oldWritten, sections, values);
            }

            if (values is not null)
            {
                if (Flag(values, "no_ai", false))
                    HexAi.Decide(true);

                foreach (HexModule module in HexModuleCatalog.Definitions)
                {
                    bool enabled = Flag(values, module.SettingKey, module.DefaultEnabled);
                    HexModules.SetEnabled(module.Id, enabled);
                }
            }
        }
        catch (Exception ex) when (ex is not OutOfMemoryException)
        {
            Horizon.Logging.Log.Warning($"[Hex] Could not pre-read module settings: {ex.Message}");
        }
    }
}
