using Hex.Core.Modules;
using Hex.Shell;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private readonly ModuleSettingsUi moduleSettings = new();

    private bool ApplyModuleSettings(HexSettings target, IReadOnlyList<HexModuleChange> changes)
    {
        target.ApplyModuleChoices(changes);
        HexModules.ApplyModuleChoices(changes);
        horizonPreview?.SyncShowGizmosSetting();
        SaveSettings();
        RefreshModuleRestartUi();
        return true;
    }
}
