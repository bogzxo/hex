namespace Hex.Core;

// The settings' Local AI part: which model predicts, which chats (AI Edit, Link Chat, the Local agent), the engine, the
// folders scanned for models, the user's preset overrides.
internal sealed partial class HexSettings
{
    public const string LOCAL_AI_LLAMACPP = "llamacpp";
    public const string LOCAL_AI_OLLAMA = "ollama";

    public static readonly string[] LocalAiEngines = [LOCAL_AI_LLAMACPP, LOCAL_AI_OLLAMA];

    public string LocalAiPredictModel = string.Empty;
    public string LocalAiChatModel = string.Empty;
    public string LocalAiEngine = LOCAL_AI_LLAMACPP;
    public string LocalAiModelFolders = string.Empty;
    public string LocalAiFavourites = string.Empty;
    public string LocalAiPresets = string.Empty;

    public static readonly string[] LocalAiUiModes = ["auto", "simple", "advanced"];
    public string LocalAiUiMode = "auto";
    public string LocalAiSetup = string.Empty;

    public string LocalAiUiModeInForce => LocalAiUiMode switch
    {
        "simple" or "advanced" => LocalAiUiMode,
        _ when LocalAiPredictModel.Length == 0 && LocalAiChatModel.Length == 0 && LocalAiSetup.Length == 0 => "simple",
        _ => (LocalAiPresets.Length > 0 && LocalAiSetup.Length == 0) || LlamaCppPort != LlamaCppDefaults.USUAL_PORT || LlamaCppContext != LlamaCppDefaults.USUAL_CONTEXT
            || LlamaCppOffload != LlamaCppDefaults.AUTO || LlamaCppExtraArgs.Length > 0 || LlamaCppFolder.Length > 0 || LlamaCppModels.Length > 0
            || LocalAiModelFolders.Length > 0 || LlamaCppAlias != "local" ? "advanced" : "simple",
    };

    internal void MigrateLocalAi()
    {
        if (HexLocalAiRuntime.Current is { } rt)
        {
            rt.MigrateLocalAi(this);
            return;
        }
        if (LocalAiPredictModel.Length == 0 && EditPredictionsProvider == LLAMACPP && LlamaCppModel.Length > 0)
            LocalAiPredictModel = LocalModelIdHelper.FileId(LlamaCppModel);
    }

    internal string IdOfName(string name) =>
        HexLocalAiRuntime.Current?.IdOfName(this, name) ?? name.Trim();

    internal string? LocalAiFileOf(string id) =>
        HexLocalAiRuntime.Current?.LocalAiFileOf(this, id)
        ?? LocalModelIdHelper.PathOfId(id);

    internal void MirrorLocalAi() => HexLocalAiRuntime.Current?.MirrorLocalAi(this);

    public PredictionTuning TuningFor(LocalAiRole role) =>
        HexLocalAiRuntime.Current is { } rt ? rt.TuningFor(this, role) : EditPredictionsTuning;

    private static HexSettingRow[] LocalAiRows =>
    [
        Text("local_ai_predict_model", settings => settings.LocalAiPredictModel, (settings, value) => settings.LocalAiPredictModel = value.Trim()),
        Text("local_ai_chat_model", settings => settings.LocalAiChatModel, (settings, value) => settings.LocalAiChatModel = value.Trim()),
        Choice("local_ai_engine", settings => settings.LocalAiEngine, (settings, value) => settings.LocalAiEngine = value, LocalAiEngines),
        Text("local_ai_model_folders", settings => settings.LocalAiModelFolders, (settings, value) => settings.LocalAiModelFolders = value.Trim()),
        Text("local_ai_presets", settings => settings.LocalAiPresets, (settings, value) => settings.LocalAiPresets = value.Trim()),
        Text("local_ai_favourites", settings => settings.LocalAiFavourites, (settings, value) => settings.LocalAiFavourites = value.Trim()),
        Choice("local_ai_ui_mode", settings => settings.LocalAiUiMode, (settings, value) => settings.LocalAiUiMode = value, LocalAiUiModes),
        Text("local_ai_setup", settings => settings.LocalAiSetup, (settings, value) => settings.LocalAiSetup = value.Trim()),
    ];
}
