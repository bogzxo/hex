using Hex.Core;
using Hex.Core.Modules;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>Shared dependency notes and switch confirmation for Dawn and Dusk.</summary>
internal sealed class ModuleSettingsUi
{
    private string? changedKey;
    private string? changedNote;

    internal void Configure(SettingsPage page, Func<HexSettings> read)
    {
        var status = page.StatusOf;
        var note = page.NoteOf;
        var tip = page.NoteTipOf;
        page.StatusOf = key => HexModuleCatalog.FindSettingKey(key) is { } module
            ? Status(module, read()) : status?.Invoke(key);
        page.NoteOf = key => HexModuleCatalog.FindSettingKey(key) is { } module
            ? Note(module, read()) : note?.Invoke(key);
        page.NoteTipOf = key => HexModuleCatalog.FindSettingKey(key) is { } module
            ? Note(module, read()) : tip?.Invoke(key);
    }

    internal static string Names(IEnumerable<string> ids) => string.Join(", ", ids.Select(Name));

    private static string Name(string id) => HexModuleCatalog.Graph.Find(id) is { } module
        && HexText.Strings.TryGetValue(module.TitleKey, out string? title) ? title : id;

    internal static string? CascadeNote(string id, bool enabled, IReadOnlyList<HexModuleChange> plan)
    {
        string names = Names(plan.Where(change => !change.Module.Id.Equals(id, StringComparison.OrdinalIgnoreCase))
            .Select(change => change.Module.Id));
        return names.Length == 0 ? null : HexText.Get(enabled ? "modules.also_on" : "modules.also_off", ("names", names));
    }

    private static string? Note(HexModule module, HexSettings settings) =>
        module.Requires.Count > 0 ? HexText.Get("modules.needs", ("names", Names(module.Requires)))
        : HexModules.NeedsRestart(module.Id, settings.ModuleEnabled) ? HexText.Get("settings_page.restart_required") : null;

    private string? Status(HexModule module, HexSettings settings)
    {
        HexModuleGraph graph = HexModuleCatalog.Graph;
        if (graph.IssueOf(module.Id) is { } issue)
            return HexText.Get(issue.Cycle ? "modules.dependency_cycle" : "modules.missing_requirement",
                ("names", Name(issue.Requirement)));
        if (settings.ModuleEnabled(module.Id) && graph.BlockingRequirement(module.Id, settings.ModuleEnabled) is { } missing)
            return HexText.Get("modules.inactive_requirement", ("names", Name(missing)));
        if (changedKey == module.SettingKey && changedNote is not null)
            return changedNote;

        bool restart = HexModules.NeedsRestart(module.Id, settings.ModuleEnabled);
        if (!restart && settings.ModuleEnabled(module.Id) && HexModules.BlockingRequirement(module.Id) is { } inactive)
            return HexText.Get("modules.inactive_requirement", ("names", Name(inactive)));

        string dependents = Names(graph.Dependents(module.Id).Where(other => settings.ModuleEnabled(other.Id))
            .Select(other => other.Id));
        if (dependents.Length > 0)
            return HexText.Get("modules.needed_by", ("names", dependents));
        return restart && module.Requires.Count > 0 ? HexText.Get("settings_page.restart_required") : null;
    }

    internal void Change(UIModule ui, HexModule module, bool enabled, Func<HexSettings> read,
        Func<HexSettings, IReadOnlyList<HexModuleChange>, bool> apply, Action refresh)
    {
        HexSettings settings = read();
        var plan = HexModuleCatalog.Graph.Plan(module.Id, enabled, settings.ModuleEnabled);
        if (plan is null)
        {
            changedKey = module.SettingKey;
            changedNote = HexText.Get("modules.cannot_enable");
            refresh();
            return;
        }

        string? note = CascadeNote(module.Id, enabled, plan);
        if (enabled || note is null)
        {
            Commit(settings, plan);
            return;
        }

        string names = Names(plan.Where(change => change.Module.Id != module.Id).Select(change => change.Module.Id));
        refresh();
        UIDialog.Show(ui, HexText.Get("modules.disable_dependents_title", ("names", names)),
            HexText.Get("modules.disable_dependents_help", ("module", Name(module.Id)), ("names", names)),
            new DialogChoice(HexText.Get("modules.disable_dependents_confirm"), () =>
            {
                HexSettings current = read();
                var confirmed = HexModuleCatalog.Graph.Plan(module.Id, enabled, current.ModuleEnabled);
                if (confirmed is not null && confirmed.All(change => plan.Any(asked => asked.Module.Id == change.Module.Id)))
                    Commit(current, confirmed);
                else
                    refresh();
            }, Risky: true),
            new DialogChoice(HexText.Get("modules.disable_dependents_cancel")));

        void Commit(HexSettings current, IReadOnlyList<HexModuleChange> changes)
        {
            if (changes.Count > 0 && apply(current, changes))
            {
                changedKey = module.SettingKey;
                changedNote = CascadeNote(module.Id, enabled, changes);
            }
            refresh();
        }
    }
}
