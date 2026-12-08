namespace Hex.Core;

// AI edits (right-click, AI, Edit): which model does them and how.
internal sealed partial class HexSettings
{
    public const int USUAL_AI_EDIT_MAX_TOKENS = 4096;

    public string AiEditModel = string.Empty;
    public bool AiEditThinking = true;
    public int AiEditMaxTokens = USUAL_AI_EDIT_MAX_TOKENS;

    public bool CodeModelChats
    {
        get
        {
            if (HexLocalAiRuntime.Current is { } rt)
                return rt.CodeModelChats(this);
            string format = EditPredictionsPromptFormat.Trim().ToLowerInvariant();
            if (format is "" or "infer")
                format = (EditPredictionsProvider == LLAMACPP ? Path.GetFileName(LlamaCppModel) : EditPredictionsModel).ToLowerInvariant().Replace("-", "").Replace("_", "").Replace(".", "").Contains("zeta2", StringComparison.Ordinal) ? "zeta2" : "other";
            return format is not ("zeta2" or "zeta21");
        }
    }

    public string? LlamaCppEditFile =>
        HexLocalAiRuntime.Current?.LlamaCppEditFile(this);

    public string LlamaCppEditFileNamed(string name) =>
        HexLocalAiRuntime.Current?.LlamaCppEditFileNamed(this, name) ?? name;

    private static HexSettingRow[] AiEditRows =>
    [
        Text("ai_edit_model", settings => settings.AiEditModel, (settings, value) =>
        {
            settings.AiEditModel = value.Trim();
            if (settings.AiEditModel.Length > 0 && settings.IdOfName(settings.AiEditModel) is { Length: > 0 } id)
                settings.LocalAiChatModel = id;
        }),
        Flag("ai_edit_thinking", settings => settings.AiEditThinking, (settings, value) => settings.AiEditThinking = value),
        Whole("ai_edit_max_tokens", settings => settings.AiEditMaxTokens, (settings, value) => settings.AiEditMaxTokens = value, 512.0f, 16384.0f),
    ];
}
