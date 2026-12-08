using Hex.Core.Modules;

using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private enum ModuleCommandSlot
    {
        FileOpen,
        Notebooks
    }

    private static readonly (ModuleCommandSlot Slot, HexModule Module, Func<DawnScene, IDawnModuleContribution?> Create)[] BuiltInContributions =
    [
        (ModuleCommandSlot.FileOpen, PhotosModule.Definition, static _ => new PhotosModuleContribution()),
        (ModuleCommandSlot.Notebooks, NotebooksModule.Definition, static scene => scene.notebooks?.CreateModuleContribution())
    ];

    private readonly List<DawnModuleUi> moduleContributions = [];

    private void AddModuleContributions(ModuleCommandSlot slot)
    {
        foreach (var (at, module, create) in BuiltInContributions)
            if (at == slot)
                AddModuleContribution(module, create);
    }

    private void AddAdditionalModuleContributions()
    {
        foreach (var (id, create) in DawnModuleContributions.Snapshot())
            if (HexModuleCatalog.Find(id) is { } module)
                AddModuleContribution(module, _ => create());
    }

    private void AddModuleContribution(HexModuleDescriptor module, Func<DawnScene, IDawnModuleContribution?> create)
    {
        if (module.RestartRequired && !HexModules.IsEnabled(module.Id))
            return;
        if (create(this) is not { } contribution)
            return;

        var ui = new DawnModuleUi(module, commands, () => document.Path, message => Say(message, error: true), options.SelfTest);
        moduleContributions.Add(ui);
        contribution.Register(ui);
    }

    private void AddModuleExplorerItems(Menu menu, ExplorerEntry entry)
    {
        var target = new DawnModuleExplorerTarget(entry.Path, entry.IsFolder, entry.IsRoot);
        foreach (DawnModuleUi contribution in moduleContributions)
            contribution.AddExplorerItems(menu, target);
    }

    private void AddModuleDocumentItems(Menu menu, HexDocument tab)
    {
        foreach (DawnModuleUi contribution in moduleContributions)
            contribution.AddDocumentItems(menu, tab.Path);
    }

    private void DisposeModuleContributions()
    {
        foreach (DawnModuleUi contribution in moduleContributions)
            contribution.DisposeHooks();
        moduleContributions.Clear();
    }
}
