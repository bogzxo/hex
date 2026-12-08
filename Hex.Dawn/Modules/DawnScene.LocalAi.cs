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

    private void InitLocalAi() => localAi = DawnModuleRegistry.CreateLocalAi(this);

    /// <summary>Where the Predictions item is in the status bar, null while it isn't shown: what a menu or the picker hangs from.</summary>
    internal UIRect? PredictionItemAnchor() => statusBar.ItemBounds(predictionItem) is { IsEmpty: false } bounds ? bounds : null;

    internal void OpenLocalAiWindow() => localAi?.OpenWindow(null);
    internal void OpenLocalAiWindow(string? page) => localAi?.OpenWindow(page);
    internal void OpenLocalAiSetup() => localAi?.OpenSetup();
    internal void OpenLlamaSetup() => localAi?.OpenSetup();
    internal void StartLlamaServer(bool byHand = true) => localAi?.StartLlamaServer(byHand);
    internal void StopLlamaServer() => localAi?.StopLlamaServer();
    private void ShutDownLlamaServer() => localAi?.ShutDownLlamaServer();
    private void UpdateLlamaServer() => localAi?.UpdateLlamaServer();
    private void AddPickerCommands() => localAi?.AddPickerCommands();
    internal void PickModelFor(LocalAiRole role, UIRect? anchor = null, Action? back = null) => localAi?.PickModelFor(role, anchor, back);
    private string RoleModelName(LocalAiRole role) => localAi?.RoleModelName(role) ?? Said("local_ai_picker.none");
    private bool LocalAiKeyPressed() => localAi?.KeyPressed() ?? false;
    private static ILocalAiModuleService? LocalAiServiceOf(DawnScene? scene) => scene?.localAi;
}
