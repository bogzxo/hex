using Hex.Core.Modules;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>
/// The model an edit by instruction or local agent asks: provider (<c>"ollama"</c>, <c>"openai"</c>, or <c>"linkai"</c>),
/// endpoint URL, model name/ID, API key, UI title, whether it swaps in over the code model, and whether it thinks.
/// </summary>
internal sealed record AiEditModel(string Provider, string Url, string Model, string? ApiKey, string Title, bool Swaps, bool Thinks, string? Device = null);

/// <summary>Host callbacks provided by <see cref="DawnScene"/> into <c>Hex.Module.LocalAi</c>.</summary>
internal interface ILocalAiHost
{
    DawnContext Context { get; }
    Horizon.UI.Drawing.UIGlass? AcrylicPopup { get; }
    float SettingsPageZoom { get; }
    UIRect? PredictionItemAnchor { get; }
    Horizon.UI.Drawing.UIFont? LogCodeFont { get; }

    void PostLink(Action action);
    void ChooseAt(string title, string message, List<UIChoice> choices, UIRect? anchor, Action? back, string typed, string chosen);
    void InvalidatePredictionEngineLinkSource();
    void InvalidatePredictionItemWritten();
    bool ModelChats(HexSettings settings);
    string? FindLinkedPeerName(string fingerprint);
    void OpenAiEdit();
    void ShowAgentsPanel();
}

/// <summary>Stateless Local AI queries callable without a <see cref="DawnScene"/> instance.</summary>
internal interface ILocalAiStaticOps
{
    AiEditModel? ResolveEditModel(HexSettings settings, out string? problem);
    AiEditModel? LinkedFallback(HexSettings settings);
    LocalAiRoleModels ResolveRoles(HexSettings settings);
    bool? KnownLlamaCppModelChats(HexSettings settings);
}

/// <summary>Local AI &amp; llama.cpp service implemented in <c>Hex.Module.LocalAi</c>.</summary>
internal interface ILocalAiModuleService : IDisposable
{
    LlamaCppServerState ServerState { get; }
    string? ServerProblem { get; }
    string ServerStateText { get; }
    bool IsWindowOpenAndVisible { get; }

    void StartLlamaServer(bool byHand = true);
    void StopLlamaServer();
    void ShutDownLlamaServer();
    void UpdateLlamaServer();
    Task<(bool Ready, string? Problem)> EnsureLlamaServerReadyAsync(bool byHand, CancellationToken cancel);

    bool KeyPressed();
    void MarkWindowDirty();
    void OpenWindow(string? page = null);
    void OpenSetup();
    void PickModelFor(LocalAiRole role, UIRect? anchor = null, Action? back = null);
    void AddPickerCommands();
    string ModelRowText(string id);
    string RoleModelName(LocalAiRole role);
    void SetRole(LocalAiRole role, string modelId);
    void RefreshLibrary();

    void SetLinkedModels(IReadOnlyList<(string Id, string Name, int Caps, int? Context, string? Detail, string Device)> models);
    IReadOnlyList<(string Id, string Device, string Name)> GetLinkedLoopbackModels();
    IReadOnlyList<(string Alias, string Title, int Caps, int? Context, string Detail)> GetLinkServerModels(HexSettings settings);

    AiEditModel? ResolveEditModel(HexSettings settings, out string? problem);
    IReadOnlyList<AiEditModel> LocalAgentModels(HexSettings settings);
    AiEditModel? LinkedFallback(HexSettings settings);
    bool? KnownLlamaCppModelChats(HexSettings settings);
    LocalAiRoleModels ResolveRoles(HexSettings settings);
}
