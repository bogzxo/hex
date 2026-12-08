namespace Hex.Core;

internal enum LocalAiRole { Predict, Chat }

[Flags]
internal enum LocalModelCaps { None = 0, Predict = 1, Fim = 2, EditModel = 4, Chat = 8, Tools = 16, Thinking = 32, Vision = 64 }

internal enum LocalModelSource { File, Ollama, LmStudio, Catalog, Linked }

internal enum LocalModelFit { Unknown, Fits, Tight, TooBig }

internal enum LlamaCppServerState { Stopped, Starting, Ready, Failed }

internal enum LlamaCppFit { Gpu, Experts, Split, Cpu, TooBig }

internal sealed record GgufInfo(
    string Path, long Bytes,
    string? Architecture,
    string? Name,
    string? SizeLabel,
    long? Parameters,
    int? FileType,
    string? Quant,
    int? ContextLength,
    int? Layers,
    int? EmbeddingLength,
    int? HeadCountKv,
    int? ExpertCount,
    string? ChatTemplate,
    bool HasFimTokens,
    bool IsZeta,
    bool TemplateTools = false,
    bool TemplateThinking = false,
    bool HasVision = false,
    bool LlamaCppIncompatible = false);

internal sealed record LocalModel(
    string Id,
    string Name,
    LocalModelSource Source,
    string? Path,
    long Bytes,
    LocalModelCaps Caps,
    int? ContextMax,
    string? SizeLabel, string? Quant,
    string? CatalogId,
    LocalModelFit Fit,
    GgufInfo? Gguf,
    string? Architecture = null,
    int? Layers = null,
    int? KvHeads = null,
    string? Device = null,
    string? MmprojPath = null)
{
    public bool IsDownloaded => Source != LocalModelSource.Catalog;
}

internal sealed record LocalAiRoleModels(LocalModel? Predict, LocalModel? Chat, bool TwoModels, bool ChatAutomatic = false);

internal sealed record LocalModelPreset(
    int Context, double Temperature, double TopP, int TopK, double MinP, double RepeatPenalty,
    string Thinking, string Offload, string Extra);

internal sealed record LlamaCppModel(
    bool Chats,
    string Id,
    string Title,
    string Repository,
    string File,
    long Size,
    string Sha256,
    double BillionParameters,
    double BillionActive,
    string PromptFormat,
    string About,
    LocalModelCaps Caps = LocalModelCaps.None,
    string Architecture = "",
    int Context = 0,
    string Quant = "",
    int Layers = 0,
    int KvHeads = 0,
    string SizeLabel = "",
    string MmprojFile = "",
    long MmprojSize = 0,
    string MmprojSha256 = "",
    string MmprojLocalFile = "",
    string MmprojRepository = "",
    string OllamaName = "")
{
    public bool MixtureOfExperts => BillionActive < BillionParameters;
    public string Url => $"https://huggingface.co/{Repository}/resolve/main/{File}";
    public bool HasMmproj => MmprojFile.Length > 0;
    public string MmprojLocalName => MmprojLocalFile.Length > 0 ? MmprojLocalFile : MmprojFile;
    public string MmprojUrl => $"https://huggingface.co/{(MmprojRepository.Length > 0 ? MmprojRepository : Repository)}/resolve/main/{MmprojFile}";
}

internal sealed record LlamaCppServerConfig(
    string Server,
    string Model,
    string Alias,
    int Port,
    int Context,
    string Offload,
    string Extra,
    string? EditModel = null,
    string? EditAlias = null,
    IReadOnlyList<(string Alias, string Path)>? Others = null,
    IReadOnlyDictionary<string, LocalModelPreset>? ModelPresets = null,
    IReadOnlyDictionary<string, string>? ModelMmprojs = null)
{
    public LocalModelPreset? PresetOf(string alias) =>
        ModelPresets is not null && ModelPresets.TryGetValue(alias, out LocalModelPreset? preset) ? preset : null;

    public string? MmprojOf(string alias) =>
        ModelMmprojs is not null && ModelMmprojs.TryGetValue(alias, out string? path) && !string.IsNullOrEmpty(path) ? path : null;

    public IReadOnlyList<(string Alias, string Path)> Extras
    {
        get
        {
            var found = new List<(string Alias, string Path)>();
            var files = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { Path.GetFullPath(Model) };
            var names = new HashSet<string>(StringComparer.Ordinal) { Alias };
            void Add(string? alias, string? file)
            {
                if (string.IsNullOrEmpty(alias) || string.IsNullOrEmpty(file) || !files.Add(Path.GetFullPath(file)) || !names.Add(alias))
                    return;
                found.Add((alias, file));
            }
            Add(EditAlias, EditModel);
            if (Others is not null)
                foreach ((string alias, string file) in Others)
                    Add(alias, file);
            return found;
        }
    }

    public IReadOnlyList<string> RoleAliases =>
        Router && Extras.Any(extra => extra.Alias == EditAlias) ? [Alias, EditAlias!] : [Alias];

    public bool Routed => Extras.Count > 0;

    public bool Router => !string.IsNullOrEmpty(EditModel) && !string.IsNullOrEmpty(EditAlias)
        && !string.Equals(Path.GetFullPath(EditModel), Path.GetFullPath(Model), StringComparison.OrdinalIgnoreCase);

    public string EditName => Router ? EditAlias! : Alias;

    private string? cachedKey;
    private string? cachedServerKey;
    private LlamaCppServerConfig? cachedFor;

    private string Key
    {
        get
        {
            if (!ReferenceEquals(Volatile.Read(ref cachedFor), this))
                RebuildKeys();
            return cachedKey!;
        }
    }

    private string ServerKey
    {
        get
        {
            if (!ReferenceEquals(Volatile.Read(ref cachedFor), this))
                RebuildKeys();
            return cachedServerKey!;
        }
    }

    private void RebuildKeys()
    {
        string others = Others is null ? "" : string.Join('\n', Others.Select(other => other.Alias + "=" + other.Path));
        string mmprojs = ModelMmprojs is null ? "" : string.Join('\n', ModelMmprojs.OrderBy(pair => pair.Key, StringComparer.Ordinal).Select(pair => pair.Key + "=" + pair.Value));
        string key = string.Join('\n', Server, Model, Alias, Port, Context, Offload, Extra, EditModel, EditAlias, others, mmprojs,
            ModelPresets is null ? "" : string.Join('\n', ModelPresets.OrderBy(pair => pair.Key, StringComparer.Ordinal).Select(pair => pair.Key + "=" + pair.Value)));
        string serverKey = string.Join('\n', Server, Model, Alias, Port, Context, Offload, Extra, EditModel, EditAlias, others, mmprojs,
            ModelPresets is null ? "" : string.Join('\n', ModelPresets.Where(pair => pair.Key == Alias || pair.Key == EditAlias)
                .OrderBy(pair => pair.Key, StringComparer.Ordinal).Select(pair => pair.Key + "=" + pair.Value.Context + "|" + pair.Value.Offload + "|" + pair.Value.Extra.Trim())));
        cachedKey = key;
        cachedServerKey = serverKey;
        Volatile.Write(ref cachedFor, this);
    }

    public bool SameServer(LlamaCppServerConfig? other) =>
        ReferenceEquals(this, other) || (other is not null && ServerKey == other.ServerKey);

    public bool Equals(LlamaCppServerConfig? other) =>
        ReferenceEquals(this, other) || (other is not null && Key == other.Key);

    public override int GetHashCode() => Key.GetHashCode(StringComparison.Ordinal);
}

internal static class LlamaCppDefaults
{
    public const string AUTO = "auto", GPU = "gpu", EXPERTS = "experts", CPU = "cpu";
    public static readonly string[] Offloads = [AUTO, GPU, EXPERTS, CPU];
    public const int USUAL_PORT = 8080;
    public const int USUAL_CONTEXT = 32768;
    public static string Root(int port) => $"http://127.0.0.1:{port.ToString(System.Globalization.CultureInfo.InvariantCulture)}";
    public static string CompletionsUrl(int port) => Root(port) + "/v1/completions";
}

internal static class LocalModelIdHelper
{
    public static string FileId(string path) => "file:" + Path.GetFullPath(path).ToLowerInvariant();
    public static string? PathOfId(string id) => id.StartsWith("file:", StringComparison.OrdinalIgnoreCase) ? id[5..] : null;
}

/// <summary>Core-level runtime bridge registered by <c>Hex.Module.LocalAi</c> for <see cref="HexSettings"/> queries.</summary>
internal interface ILocalAiCoreRuntime
{
    void MigrateLocalAi(HexSettings settings);
    string IdOfName(HexSettings settings, string name);
    string? LocalAiFileOf(HexSettings settings, string id);
    void MirrorLocalAi(HexSettings settings);
    PredictionTuning TuningFor(HexSettings settings, LocalAiRole role);
    bool CodeModelChats(HexSettings settings);
    string? LlamaCppEditFile(HexSettings settings);
    string LlamaCppEditFileNamed(HexSettings settings, string name);
    string LlamaCppEditAlias(HexSettings settings, string file);
    IReadOnlyList<(string Alias, string Path)> LlamaCppOthers(HexSettings settings);
    LlamaCppServerConfig? BuildLlamaCppConfig(HexSettings settings);
    int IncrementDiskCheckCount(HexSettings settings);
}

internal static class HexLocalAiRuntime
{
    private static ILocalAiCoreRuntime? current;
    public static ILocalAiCoreRuntime? Current => current;
    public static void Register(ILocalAiCoreRuntime runtime) => current = runtime;
}
