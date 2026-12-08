using Horizon.HIDL;
using Horizon.HIDL.Runtime;

namespace Hex.Core;

// Edit prediction's settings (docs/edit-prediction-plan.md, 6 and 7): a model asked what is typed next, its provider, URL,
// key and model. All of them are user settings but edit_predictions_workspace, which a folder sets to switch predictions
// off there, and edit_predictions_exclude, which a folder adds patterns to and can't take any away from. A folder's file
// can't switch predictions on, point them at another server or change the key, see WorkspaceKeys.
internal sealed partial class HexSettings
{
    /// <summary>The key of the patterns of files never sent, the one key of these whose folder value adds to the user's.</summary>
    public const string EDIT_PREDICTIONS_EXCLUDE = "edit_predictions_exclude";

    /// <summary>Where Ollama listens as it comes, the server's own address, which is also the URL these settings come with.</summary>
    public const string OLLAMA_URL = "http://localhost:11434";

    /// <summary>The same server's OpenAI shaped completions, what the URL becomes when the provider is switched to openai.</summary>
    public const string OLLAMA_OPENAI_URL = "http://localhost:11434/v1/completions";

    /// <summary>
    /// The files never sent to a model as they come: environment files, keys and certificates, files named for secrets or
    /// credentials, and the files package managers keep their tokens in. The user can add to them and a folder can too.
    /// </summary>
    public static readonly string[] UsualEditPredictionsExclude = ["**/.env", "**/.env.*", "**/*.pem", "**/*.key", "**/*.pfx", "**/*.p12",
        "**/id_rsa*", "**/id_ed25519*", "**/*secret*", "**/*credential*", "**/.npmrc", "**/.pypirc", "**/.netrc", "**/*.kdbx"];

    /// <summary>The languages nothing is predicted in as they come, by their ids: plain text and Markdown, prose more than code.</summary>
    public static readonly string[] UsualEditPredictionsDisabledLanguages = ["plaintext", "markdown"];

    /// <summary>Whether a model is asked what comes next as the code is typed. Off until the user switches it on, and only the user can.</summary>
    public bool EditPredictions;

    public string EditPredictionsInvocation = "after_typing";
    public bool PredictionShortcutOnly => EditPredictionsInvocation == "shortcut";

    /// <summary>How a prediction is shown, Zed's edit_predictions_mode: eager draws it inline, subtle marks it at the caret and shows it while Alt is held.</summary>
    public string EditPredictionsMode = "eager";
    public bool PredictionSubtle => EditPredictionsMode == "subtle";

    /// <summary>What kind of server is asked: ollama for Ollama's own API, openai for any server with OpenAI's completions, link for the device Hex Link is attached to.</summary>
    public string EditPredictionsProvider = "ollama";

    /// <summary>The server's URL, Ollama's on this machine as it comes.</summary>
    public string EditPredictionsApiUrl = OLLAMA_URL;

    /// <summary>The model's name as the server knows it, empty until the user says.</summary>
    public string EditPredictionsModel = string.Empty;

    /// <summary>How the prompt is written for the model: infer works it out from the model's name, the rest name a family.</summary>
    public string EditPredictionsPromptFormat = "infer";

    /// <summary>What kind of model it is: auto works it out from its name and what the server says of it, or edit_model, fim, instruct, fim_instruct.</summary>
    public string EditPredictionsKind = "auto";

    /// <summary>The most tokens a model writes for one prediction.</summary>
    public int EditPredictionsMaxTokens = 256;

    /// <summary>How many milliseconds typing has to pause for before a model is asked.</summary>
    public int EditPredictionsDebounce = 100;

    /// <summary>The languages nothing is predicted in, by their ids. Each change is a new array.</summary>
    public string[] EditPredictionsDisabledLanguages = UsualEditPredictionsDisabledLanguages;

    /// <summary>
    /// The globs of files never sent, as the rows read them: the user's, or while a folder sets the key the folder's own.
    /// What is in force is <see cref="EditPredictionsExcludeInForce"/>, both of them together. Each change is a new array.
    /// </summary>
    public string[] EditPredictionsExclude = UsualEditPredictionsExclude;

    /// <summary>Whether predictions are on in this folder, set to false in a folder's .hex/settings.hor to switch them off there.</summary>
    public bool EditPredictionsWorkspace = true;

    /// <summary>Whether this Hex offers its predictions to the devices paired with it over Hex Link.</summary>
    public bool EditPredictionsShare;

    /// <summary>Whether the terminal's command line gets ghost text predictions too (never at a prompt for a password). Off until the user switches it on; needs edit_predictions on.</summary>
    public bool EditPredictionsTerminal;

    /// <summary>The system prompt the model is given, empty for none: Link Chat's answers always, predictions only where the prompt goes through the model's template.</summary>
    public string EditPredictionsSystemPrompt = string.Empty;

    /// <summary>The model's temperature, 0 to 2. 0 as it comes, so a prediction is the same each time.</summary>
    public float EditPredictionsTemperature;

    /// <summary>Nucleus sampling, 0 to 1, 0 for the model's own.</summary>
    public float EditPredictionsTopP;

    /// <summary>How many of the likeliest tokens are picked from, 0 for the model's own.</summary>
    public int EditPredictionsTopK;

    /// <summary>The context window in tokens, Ollama's num_ctx, 0 for the server's own.</summary>
    public int EditPredictionsContext;

    /// <summary>How much repeating is held back, 0 for the model's own.</summary>
    public float EditPredictionsRepeatPenalty;

    /// <summary>Whether the model thinks before Link Chat's answers: model (its own), off, on, low, medium or high. Predictions never think.</summary>
    public string EditPredictionsThinking = PredictionTuning.THINK_MODEL;

    /// <summary>
    /// Whether this Hex's model answers the questions put to it in Hex Link's chat (@ai ...), for everyone in the session.
    /// Always the model picked for code, one model in the card's memory. Off until the user switches it on.
    /// </summary>
    public bool EditPredictionsLinkChat;

    /// <summary>Whether a rename typed is followed: the other occurrences of the old name are offered as jumps (docs/next-edit-plan.md). On as it comes.</summary>
    public bool EditPredictionsRenames = true;

    /// <summary>Whether the model is asked for edits away from the caret (jumps). On as it comes.</summary>
    public bool EditPredictionsFar = true;

    /// <summary>The tuning the settings make, held to its ends.</summary>
    public PredictionTuning EditPredictionsTuning => new PredictionTuning(EditPredictionsTemperature, EditPredictionsTopP, EditPredictionsTopK,
        EditPredictionsContext, EditPredictionsRepeatPenalty, EditPredictionsThinking).Clamped();

    /// <summary>Whether the notice of what is sent and where was given, the first time predictions were switched on. Given once.</summary>
    public bool EditPredictionsNoticeDone;

    private sealed record ExcludeCache(IRuntimeValue? UserPatterns, string[] FolderPatterns, string[] Combined);
    private ExcludeCache? excludeCache;

    /// <summary>
    /// The patterns of files never sent that are in force: the user's and, while the folder has some of its own, the
    /// folder's added to them. A folder can add patterns, never take one of the user's away.
    /// </summary>
    public string[] EditPredictionsExcludeInForce
    {
        get
        {
            if (!IsOverridden(EDIT_PREDICTIONS_EXCLUDE) || UserValue(EDIT_PREDICTIONS_EXCLUDE) is not ListValue users)
                return EditPredictionsExclude;

            string[] folder = EditPredictionsExclude;
            if (excludeCache is { } cached && ReferenceEquals(cached.UserPatterns, users) && ReferenceEquals(cached.FolderPatterns, folder))
                return cached.Combined;

            string[] combined = [.. Patterns(users).Concat(folder).Distinct(StringComparer.Ordinal)];
            excludeCache = new ExcludeCache(users, folder, combined);
            return combined;
        }
    }

    /// <summary>
    /// The API key, plain, in memory only. On disk it's protected by the system (PredictionKey), written the first time it's
    /// saved after it changed. Empty for none, when the environment's HEX_EDIT_PREDICTION_API_KEY is used instead.
    /// </summary>
    public string EditPredictionsApiKey
    {
        get => savedApiKey?.Value.Key ?? plainApiKey;
        set
        {
            if (savedApiKey is null && plainApiKey == value)
                return;
            plainApiKey = value;
            savedApiKey = null;
            apiKeyOnDisk = null;
        }
    }

    public bool EditPredictionsApiKeyUnreadable => savedApiKey?.Value.Unreadable == true;

    private string plainApiKey = string.Empty;
    private string? apiKeyOnDisk;
    private Lazy<(string Key, bool Unreadable)>? savedApiKey;

    // Saving other settings keeps an existing protected key without opening the system credential store.
    private string ApiKeyOnDisk() =>
        apiKeyOnDisk ??= plainApiKey.Length > 0 ? PredictionKey.Wrap(plainApiKey) : string.Empty;

    private void ReadApiKey(Dictionary<string, IRuntimeValue> values)
    {
        if (values.GetValueOrDefault("edit_predictions_api_key") is not StringValue text)
            return;

        string stored = text.Value.Trim();
        if (!PredictionKey.IsProtected(stored))
        {
            EditPredictionsApiKey = stored;
            return;
        }

        plainApiKey = string.Empty;
        apiKeyOnDisk = stored;
        savedApiKey = new(() =>
        {
            try
            {
                string key = PredictionKey.Unwrap(stored, out bool failed);
                return (key, failed);
            }
            catch (HexLinkSecretsUnavailableException)
            {
                return (string.Empty, false);
            }
        });
    }

    // The rows of edit prediction, one block of HexSettings.Rows
    private static HexSettingRow[] PredictionRows =>
    [
        Flag("edit_predictions", settings => settings.EditPredictions, (settings, value) => settings.EditPredictions = value),
        Choice("edit_predictions_invocation", settings => settings.EditPredictionsInvocation, (settings, value) => settings.EditPredictionsInvocation = value, "after_typing", "shortcut"),
        Choice("edit_predictions_mode", settings => settings.EditPredictionsMode, (settings, value) => settings.EditPredictionsMode = value, "eager", "subtle"),
        Choice("edit_predictions_provider", settings => settings.EditPredictionsProvider, (settings, value) => settings.EditPredictionsProvider = value, "ollama", "openai", LLAMACPP, "link"),
        Text("edit_predictions_api_url", settings => settings.EditPredictionsApiUrl, (settings, value) => settings.EditPredictionsApiUrl = value.Trim()),
        Special("edit_predictions_api_key",
            (settings, values) => settings.ReadApiKey(values),
            (settings, written) => written.Add("edit_predictions_api_key", settings.ApiKeyOnDisk())),
        Text("edit_predictions_model", settings => settings.EditPredictionsModel, (settings, value) => settings.EditPredictionsModel = value.Trim()),
        Choice("edit_predictions_prompt_format", settings => settings.EditPredictionsPromptFormat, (settings, value) => settings.EditPredictionsPromptFormat = value,
            "infer", "zeta21", "zeta2", "qwen", "code_llama", "star_coder", "deepseek_coder", "code_gemma", "codestral"),
        Choice("edit_predictions_kind", settings => settings.EditPredictionsKind, (settings, value) => settings.EditPredictionsKind = value,
            "auto", "edit_model", "fim", "instruct", "fim_instruct"),
        Whole("edit_predictions_max_tokens", settings => settings.EditPredictionsMaxTokens, (settings, value) => settings.EditPredictionsMaxTokens = value, 16.0f, 2048.0f),
        Whole("edit_predictions_debounce", settings => settings.EditPredictionsDebounce, (settings, value) => settings.EditPredictionsDebounce = value, 0.0f, 2000.0f),
        Special("edit_predictions_disabled_languages",
            (settings, values) =>
            {
                if (values.GetValueOrDefault("edit_predictions_disabled_languages") is ListValue languages) settings.EditPredictionsDisabledLanguages = Patterns(languages);
            },
            (settings, written) => written.Add("edit_predictions_disabled_languages", Horizon.HIDL.Library.Natives.List(settings.EditPredictionsDisabledLanguages))),
        Special(EDIT_PREDICTIONS_EXCLUDE,
            (settings, values) =>
            {
                if (values.GetValueOrDefault(EDIT_PREDICTIONS_EXCLUDE) is ListValue exclude) settings.EditPredictionsExclude = Patterns(exclude);
            },
            (settings, written) => written.Add(EDIT_PREDICTIONS_EXCLUDE, Horizon.HIDL.Library.Natives.List(settings.EditPredictionsExclude))),
        Flag("edit_predictions_workspace", settings => settings.EditPredictionsWorkspace, (settings, value) => settings.EditPredictionsWorkspace = value),
        Flag("edit_predictions_share", settings => settings.EditPredictionsShare, (settings, value) => settings.EditPredictionsShare = value),
        Flag("edit_predictions_terminal", settings => settings.EditPredictionsTerminal, (settings, value) => settings.EditPredictionsTerminal = value),
        Flag("edit_predictions_renames", settings => settings.EditPredictionsRenames, (settings, value) => settings.EditPredictionsRenames = value),
        Flag("edit_predictions_far", settings => settings.EditPredictionsFar, (settings, value) => settings.EditPredictionsFar = value),
        Text("edit_predictions_system_prompt", settings => settings.EditPredictionsSystemPrompt, (settings, value) => settings.EditPredictionsSystemPrompt = value.Trim()),
        Number("edit_predictions_temperature", settings => settings.EditPredictionsTemperature, (settings, value) => settings.EditPredictionsTemperature = value, 0.0f, 2.0f),
        Number("edit_predictions_top_p", settings => settings.EditPredictionsTopP, (settings, value) => settings.EditPredictionsTopP = value, 0.0f, 1.0f),
        Whole("edit_predictions_top_k", settings => settings.EditPredictionsTopK, (settings, value) => settings.EditPredictionsTopK = value, 0.0f, 200.0f),
        Whole("edit_predictions_context", settings => settings.EditPredictionsContext, (settings, value) => settings.EditPredictionsContext = value, 0.0f, 262144.0f),
        Number("edit_predictions_repeat_penalty", settings => settings.EditPredictionsRepeatPenalty, (settings, value) => settings.EditPredictionsRepeatPenalty = value, 0.0f, 2.0f),
        Choice("edit_predictions_thinking", settings => settings.EditPredictionsThinking, (settings, value) => settings.EditPredictionsThinking = value, PredictionTuning.Thinkings),
        Flag("edit_predictions_link_chat", settings => settings.EditPredictionsLinkChat, (settings, value) => settings.EditPredictionsLinkChat = value),
        Flag("edit_predictions_notice_done", settings => settings.EditPredictionsNoticeDone, (settings, value) => settings.EditPredictionsNoticeDone = value)
    ];
}
