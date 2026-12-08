namespace Hex.Core;

// llama.cpp's settings: where its builds and models go, the llama-server Hex runs and the model it runs, and how.
internal sealed partial class HexSettings
{
    public const string LLAMACPP = "llamacpp";

    public string LlamaCppFolder = string.Empty;
    public string LlamaCppModels = string.Empty;
    public string LlamaCppServer = string.Empty;
    public string LlamaCppModel = string.Empty;
    public string LlamaCppAlias = "local";
    public int LlamaCppPort = LlamaCppDefaults.USUAL_PORT;
    public int LlamaCppContext = LlamaCppDefaults.USUAL_CONTEXT;
    public string LlamaCppOffload = LlamaCppDefaults.AUTO;
    public string LlamaCppExtraArgs = string.Empty;
    public bool LlamaCppAutostart = true;

    public string LlamaCppFolderInForce => LlamaCppFolder.Length > 0 ? LlamaCppFolder : Path.Combine(HexData.Root, "llama.cpp");
    public string LlamaCppModelsInForce => LlamaCppModels.Length > 0 ? LlamaCppModels : Path.Combine(LlamaCppFolderInForce, "models");

    public LlamaCppServerConfig? LlamaCppConfig
    {
        get
        {
            LlamaCppConfigKey key = new(LlamaCppServer, LlamaCppModel, LlamaCppAlias, LlamaCppPort, LlamaCppContext, LlamaCppOffload, LlamaCppExtraArgs,
                LlamaCppFolder, LlamaCppModels, AiEditModel, EditPredictionsProvider, EditPredictionsPromptFormat, EditPredictionsModel, LocalAiPresets, LocalAiPredictModel, LocalAiChatModel);
            long now = LlamaCppClock();
            LlamaCppConfigCache? cache = llamaCppConfigCache;
            if (cache is not null && cache.Key.Equals(key) && now - cache.At < LLAMACPP_DISK_RECHECK_MS)
                return cache.Config;
            LlamaCppServerConfig? config = BuildLlamaCppConfig();
            llamaCppConfigCache = new LlamaCppConfigCache(key, now, config);
            return config;
        }
    }

    internal const long LLAMACPP_DISK_RECHECK_MS = 30000;

    internal void ForgetLlamaCppDisk() => llamaCppConfigCache = null;

    internal Func<long> LlamaCppClock = static () => Environment.TickCount64;

    private int llamaCppDiskChecks;

    internal int LlamaCppDiskChecks
    {
        get => Volatile.Read(ref llamaCppDiskChecks);
        set => Volatile.Write(ref llamaCppDiskChecks, value);
    }

    internal int IncrementLlamaCppDiskChecks() => Interlocked.Increment(ref llamaCppDiskChecks);

    private readonly record struct LlamaCppConfigKey(string Server, string Model, string Alias, int Port, int Context, string Offload, string ExtraArgs,
        string Folder, string Models, string AiEditModel, string Provider, string PromptFormat, string PredictionsModel, string Presets, string PredictModel, string ChatModel);

    private sealed record LlamaCppConfigCache(LlamaCppConfigKey Key, long At, LlamaCppServerConfig? Config);

    private volatile LlamaCppConfigCache? llamaCppConfigCache;

    private LlamaCppServerConfig? BuildLlamaCppConfig()
    {
        if (HexLocalAiRuntime.Current is { } rt)
            return rt.BuildLlamaCppConfig(this);
        if (LlamaCppServer.Length == 0 || LlamaCppModel.Length == 0)
            return null;
        string alias = LlamaCppAlias.Length > 0 ? LlamaCppAlias : "local";
        return new LlamaCppServerConfig(LlamaCppServer, LlamaCppModel, alias, LlamaCppPort, LlamaCppContext, LlamaCppOffload, LlamaCppExtraArgs);
    }

    public IReadOnlyList<(string Alias, string Path)> LlamaCppOthers =>
        HexLocalAiRuntime.Current?.LlamaCppOthers(this) ?? [];

    private static HexSettingRow[] LlamaCppRows =>
    [
        OnDisk("llamacpp_folder", settings => settings.LlamaCppFolder, (settings, value) => settings.LlamaCppFolder = value.Trim()),
        OnDisk("llamacpp_models", settings => settings.LlamaCppModels, (settings, value) => settings.LlamaCppModels = value.Trim()),
        OnDisk("llamacpp_server", settings => settings.LlamaCppServer, (settings, value) => settings.LlamaCppServer = value.Trim()),
        OnDisk("llamacpp_model", settings => settings.LlamaCppModel, (settings, value) =>
        {
            settings.LlamaCppModel = value.Trim();
            if (settings.LlamaCppModel.Length > 0 && settings.EditPredictionsProvider == LLAMACPP)
                settings.LocalAiPredictModel = LocalModelIdHelper.FileId(settings.LlamaCppModel);
        }),
        Text("llamacpp_alias", settings => settings.LlamaCppAlias, (settings, value) => settings.LlamaCppAlias = value.Trim()),
        Whole("llamacpp_port", settings => settings.LlamaCppPort, (settings, value) => settings.LlamaCppPort = value, 1024.0f, 65535.0f),
        Whole("llamacpp_context", settings => settings.LlamaCppContext, (settings, value) => settings.LlamaCppContext = value, 2048.0f, 262144.0f),
        Choice("llamacpp_offload", settings => settings.LlamaCppOffload, (settings, value) => settings.LlamaCppOffload = value, LlamaCppDefaults.Offloads),
        Text("llamacpp_extra_args", settings => settings.LlamaCppExtraArgs, (settings, value) => settings.LlamaCppExtraArgs = value.Trim()),
        Flag("llamacpp_autostart", settings => settings.LlamaCppAutostart, (settings, value) => settings.LlamaCppAutostart = value),
    ];
}
