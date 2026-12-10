using Hex.Core.Modules;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene : ILocalAiHost
{
    private ILocalAiModuleService? localAi;

    DawnContext ILocalAiHost.Context => Context;
    Horizon.UI.Drawing.UIGlass? ILocalAiHost.AcrylicPopup => frame.AcrylicPopup;
    float ILocalAiHost.SettingsPageZoom => settingsView?.Page.Zoom ?? 1.0f;
    UIRect? ILocalAiHost.PredictionItemAnchor => PredictionItemAnchor();
    Horizon.UI.Drawing.UIFont? ILocalAiHost.LogCodeFont => terminalFontSet ? terminalPanel.Font : code.Font;

    void ILocalAiHost.PostLink(Action action) => PostLink(action);

    void ILocalAiHost.ChooseAt(string title, string message, List<UIChoice> choices, UIRect? anchor, Action? back, string typed, string chosen)
        => ChooseAt(title, message, choices, anchor, back, typed, chosen);

    void ILocalAiHost.InvalidatePredictionEngineLinkSource() => predictionSession?.Engine.LinkSourceChanged();
    void ILocalAiHost.InvalidatePredictionItemWritten() => predictionItemWritten = false;
    bool ILocalAiHost.ModelChats(HexSettings from) => ModelChats(from);

    string? ILocalAiHost.FindLinkedPeerName(string fingerprint) => FindLinkedPeerName(fingerprint);

    void ILocalAiHost.OpenAiEdit() => OpenAiEdit();
    void ILocalAiHost.ShowAgentsPanel() => ShowAgentsPanel();

    private void InitLocalAi()
    {
        if (!HexModules.IsEnabled(HexModuleId.LocalAi))
            return;

        HexModules.RegisterHost(HexModuleId.LocalAi, () => new DawnLazyModuleHost(
            HexModuleId.LocalAi,
            onActivate: () => localAi ??= DawnModuleRegistry.CreateLocalAi(this),
            onDeactivate: () => localAi?.ShutDownLlamaServer()));
    }

    private ILocalAiModuleService? EnsureLocalAi()
    {
        if (!HexModules.IsEnabled(HexModuleId.LocalAi))
            return null;
        if (localAi is null)
            HexModules.ActivateHost(HexModuleId.LocalAi);
        return localAi;
    }

    /// <summary>Where the Predictions item is in the status bar, null while it isn't shown: what a menu or the picker hangs from.</summary>
    internal UIRect? PredictionItemAnchor() => statusBar.ItemBounds(predictionItem) is { IsEmpty: false } bounds ? bounds : null;

    internal void OpenLocalAiWindow() => EnsureLocalAi()?.OpenWindow(null);
    internal void OpenLocalAiWindow(string? page) => EnsureLocalAi()?.OpenWindow(page);
    internal void OpenLocalAiSetup() => EnsureLocalAi()?.OpenSetup();
    internal void OpenLlamaSetup() => EnsureLocalAi()?.OpenSetup();
    internal void StartLlamaServer(bool byHand = true) => EnsureLocalAi()?.StartLlamaServer(byHand);
    internal void StopLlamaServer() => localAi?.StopLlamaServer();
    private void ShutDownLlamaServer() => localAi?.ShutDownLlamaServer();
    private void UpdateLlamaServer() => EnsureLocalAi()?.UpdateLlamaServer();
    private void AddPickerCommands() => EnsureLocalAi()?.AddPickerCommands();
    internal void PickModelFor(LocalAiRole role, UIRect? anchor = null, Action? back = null) => EnsureLocalAi()?.PickModelFor(role, anchor, back);
    private string RoleModelName(LocalAiRole role) => EnsureLocalAi()?.RoleModelName(role) ?? Said("local_ai_picker.none");
    private bool LocalAiKeyPressed() => localAi?.KeyPressed() ?? false;
    private static ILocalAiModuleService? LocalAiServiceOf(DawnScene? scene) => scene?.EnsureLocalAi();
}
