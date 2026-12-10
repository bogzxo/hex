using System.Text.Json;
using System.Text.Json.Nodes;

namespace Hex.Core.Modules;

/// <summary>Execution model of an independently packaged Hex module.</summary>
public enum HexModuleKind
{
    Managed,
    Native,
    Process
}

/// <summary>
/// AOT-safe manifest contract (<c>module.json</c>) for an independently packaged, versioned, and updatable Hex module.
/// Parsed and serialized exclusively via <see cref="JsonNode"/> so trimming and NativeAOT never require reflection.
/// </summary>
public sealed record HexModuleManifest(
    string Id,
    string Version,
    string HostAbi,
    HexModuleKind Kind,
    string? EntryAssembly = null,
    string? EntryType = null,
    string? NativeLibrary = null,
    string? Sha256 = null,
    IReadOnlyList<string>? Requires = null,
    IReadOnlyList<string>? Files = null)
{
    public const string FILE_NAME = "module.json";
    public const string ACTIVE_POINTER_FILE = "active.txt";
    public const string CURRENT_HOST_ABI = "hex-module-v1";

    public IReadOnlyList<string> Requires { get; init; } = Requires is null ? [] : Array.AsReadOnly(Requires.ToArray());
    public IReadOnlyList<string> Files { get; init; } = Files is null ? [] : Array.AsReadOnly(Files.ToArray());

    public bool IsHostAbiCompatible(string expectedAbi = CURRENT_HOST_ABI) =>
        string.IsNullOrWhiteSpace(HostAbi) || string.Equals(HostAbi, expectedAbi, StringComparison.OrdinalIgnoreCase);

    /// <summary>Serializes the manifest to JSON using AOT-safe <see cref="JsonObject"/>.</summary>
    public string ToJsonString(bool indented = true)
    {
        var obj = new JsonObject
        {
            ["id"] = Id,
            ["version"] = Version,
            ["hostAbi"] = HostAbi,
            ["kind"] = KindToString(Kind)
        };

        if (!string.IsNullOrWhiteSpace(EntryAssembly))
            obj["entryAssembly"] = EntryAssembly;
        if (!string.IsNullOrWhiteSpace(EntryType))
            obj["entryType"] = EntryType;
        if (!string.IsNullOrWhiteSpace(NativeLibrary))
            obj["nativeLibrary"] = NativeLibrary;
        if (!string.IsNullOrWhiteSpace(Sha256))
            obj["sha256"] = Sha256;

        var reqArray = new JsonArray();
        foreach (string req in Requires)
            reqArray.Add((JsonNode?)JsonValue.Create(req));
        obj["requires"] = reqArray;

        var filesArray = new JsonArray();
        foreach (string file in Files)
            filesArray.Add((JsonNode?)JsonValue.Create(file));
        obj["files"] = filesArray;

        return obj.ToJsonString(new JsonSerializerOptions { WriteIndented = indented });
    }

    /// <summary>Parses a <c>module.json</c> payload without reflection.</summary>
    public static bool TryParse(string json, out HexModuleManifest? manifest, out string? error)
    {
        manifest = null;
        error = null;
        if (string.IsNullOrWhiteSpace(json))
        {
            error = "Manifest JSON is empty.";
            return false;
        }

        JsonNode? root;
        try
        {
            root = JsonNode.Parse(json);
        }
        catch (JsonException ex)
        {
            error = $"Invalid manifest JSON: {ex.Message}";
            return false;
        }

        if (root is not JsonObject obj)
        {
            error = "Manifest root must be a JSON object.";
            return false;
        }

        string? id = ReadString(obj, "id");
        if (string.IsNullOrWhiteSpace(id))
        {
            error = "Manifest is missing required field 'id'.";
            return false;
        }

        string version = ReadString(obj, "version") ?? "0.0.0";
        string hostAbi = ReadString(obj, "hostAbi") ?? CURRENT_HOST_ABI;
        string kindRaw = ReadString(obj, "kind") ?? "managed";
        if (!TryParseKind(kindRaw, out HexModuleKind kind))
        {
            error = $"Manifest '{id}' has unknown kind '{kindRaw}'.";
            return false;
        }

        string? entryAssembly = ReadString(obj, "entryAssembly");
        string? entryType = ReadString(obj, "entryType");
        string? nativeLibrary = ReadString(obj, "nativeLibrary");
        string? sha256 = ReadString(obj, "sha256");
        string[] requires = ReadStringArray(obj, "requires");
        string[] files = ReadStringArray(obj, "files");

        manifest = new HexModuleManifest(
            id.Trim(),
            version.Trim(),
            hostAbi.Trim(),
            kind,
            string.IsNullOrWhiteSpace(entryAssembly) ? null : entryAssembly.Trim(),
            string.IsNullOrWhiteSpace(entryType) ? null : entryType.Trim(),
            string.IsNullOrWhiteSpace(nativeLibrary) ? null : nativeLibrary.Trim(),
            string.IsNullOrWhiteSpace(sha256) ? null : sha256.Trim(),
            requires,
            files);
        return true;
    }

    /// <summary>Reads and parses a <c>module.json</c> file from disk.</summary>
    public static bool TryReadFile(string manifestPath, out HexModuleManifest? manifest, out string? error)
    {
        manifest = null;
        error = null;
        try
        {
            if (!File.Exists(manifestPath))
            {
                error = $"Manifest file not found: '{manifestPath}'.";
                return false;
            }
            string json = File.ReadAllText(manifestPath);
            return TryParse(json, out manifest, out error);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            error = $"Could not read manifest '{manifestPath}': {ex.Message}";
            return false;
        }
    }

    public static string KindToString(HexModuleKind kind) => kind switch
    {
        HexModuleKind.Managed => "managed",
        HexModuleKind.Native => "native",
        HexModuleKind.Process => "process",
        _ => "managed"
    };

    public static bool TryParseKind(string value, out HexModuleKind kind)
    {
        if (string.Equals(value, "managed", StringComparison.OrdinalIgnoreCase)) { kind = HexModuleKind.Managed; return true; }
        if (string.Equals(value, "native", StringComparison.OrdinalIgnoreCase)) { kind = HexModuleKind.Native; return true; }
        if (string.Equals(value, "process", StringComparison.OrdinalIgnoreCase)) { kind = HexModuleKind.Process; return true; }
        kind = default;
        return false;
    }

    private static string? ReadString(JsonObject obj, string key) =>
        obj.TryGetPropertyValue(key, out JsonNode? node) && node is JsonValue value && value.TryGetValue(out string? s)
            ? s
            : null;

    private static string[] ReadStringArray(JsonObject obj, string key)
    {
        if (!obj.TryGetPropertyValue(key, out JsonNode? node) || node is not JsonArray arr)
            return [];

        var list = new List<string>(arr.Count);
        foreach (JsonNode? item in arr)
        {
            if (item is JsonValue val && val.TryGetValue(out string? s) && !string.IsNullOrWhiteSpace(s))
                list.Add(s.Trim());
        }
        return [.. list];
    }
}

/// <summary>An installed module discovered on disk from either the bundled app directory or the user data directory.</summary>
public sealed record HexDiscoveredModule(
    HexModuleManifest Manifest,
    string ModuleDirectory,
    string ManifestPath,
    bool IsUserInstalled)
{
    public string Id => Manifest.Id;
    public string Version => Manifest.Version;

    public string? EntryAssemblyPath =>
        Manifest.EntryAssembly is { Length: > 0 } asm ? Path.Combine(ModuleDirectory, asm) : null;
}

/// <summary>
/// Discovers installed module manifests from <c>&lt;AppDir&gt;/modules/&lt;id&gt;/module.json</c> and
/// user-writable <c>&lt;DataDir&gt;/modules/&lt;id&gt;/&lt;version&gt;/module.json</c>.
/// User-installed versioned modules take precedence over bundled app modules so signed macOS bundles stay
/// immutable and Windows updates never collide with locked files.
/// </summary>
public static class HexModuleDiscovery
{
    public const string MODULES_FOLDER = "modules";

    /// <summary>
    /// Discovers all installed modules. User-writable <paramref name="dataDir"/> entries override bundled
    /// <paramref name="appDir"/> entries with the same module ID.
    /// </summary>
    public static IReadOnlyList<HexDiscoveredModule> Discover(string appDir, string? dataDir = null)
    {
        var byId = new Dictionary<string, HexDiscoveredModule>(StringComparer.OrdinalIgnoreCase);

        if (!string.IsNullOrWhiteSpace(appDir))
            ScanRoot(Path.Combine(appDir, MODULES_FOLDER), isUserInstalled: false, byId);

        if (!string.IsNullOrWhiteSpace(dataDir)
            && !string.Equals(Path.GetFullPath(dataDir), Path.GetFullPath(appDir), OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal))
        {
            ScanRoot(Path.Combine(dataDir, MODULES_FOLDER), isUserInstalled: true, byId);
        }

        return [.. byId.Values.OrderBy(m => m.Id, StringComparer.OrdinalIgnoreCase)];
    }

    /// <summary>Discovers a single module by ID, preferring <paramref name="dataDir"/> over <paramref name="appDir"/>.</summary>
    public static HexDiscoveredModule? Find(string id, string appDir, string? dataDir = null)
    {
        if (string.IsNullOrWhiteSpace(id))
            return null;

        if (!string.IsNullOrWhiteSpace(dataDir)
            && TryReadModuleFolder(Path.Combine(dataDir, MODULES_FOLDER, id), isUserInstalled: true) is { } userMod)
            return userMod;

        if (!string.IsNullOrWhiteSpace(appDir)
            && TryReadModuleFolder(Path.Combine(appDir, MODULES_FOLDER, id), isUserInstalled: false) is { } appMod)
            return appMod;

        return null;
    }

    private static void ScanRoot(string modulesRoot, bool isUserInstalled, Dictionary<string, HexDiscoveredModule> into)
    {
        if (!Directory.Exists(modulesRoot))
            return;

        IEnumerable<string> folders;
        try
        {
            folders = Directory.EnumerateDirectories(modulesRoot);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return;
        }

        foreach (string moduleFolder in folders)
        {
            if (TryReadModuleFolder(moduleFolder, isUserInstalled) is { } discovered)
                into[discovered.Id] = discovered;
        }
    }

    private static HexDiscoveredModule? TryReadModuleFolder(string moduleFolder, bool isUserInstalled)
    {
        if (!Directory.Exists(moduleFolder))
            return null;

        // 1. Check active.txt version pointer first (side-by-side versioned staging: modules/<id>/<version>/module.json)
        string activePointer = Path.Combine(moduleFolder, HexModuleManifest.ACTIVE_POINTER_FILE);
        if (File.Exists(activePointer))
        {
            try
            {
                string activeVersion = File.ReadAllText(activePointer).Trim();
                if (!string.IsNullOrWhiteSpace(activeVersion) && !activeVersion.Contains('/') && !activeVersion.Contains('\\') && activeVersion != "..")
                {
                    string versionedDir = Path.Combine(moduleFolder, activeVersion);
                    string versionedManifest = Path.Combine(versionedDir, HexModuleManifest.FILE_NAME);
                    if (HexModuleManifest.TryReadFile(versionedManifest, out HexModuleManifest? m, out _) && m is not null)
                        return new HexDiscoveredModule(m, versionedDir, versionedManifest, isUserInstalled);
                }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
            }
        }

        // 2. Check flat layout: modules/<id>/module.json
        string flatManifest = Path.Combine(moduleFolder, HexModuleManifest.FILE_NAME);
        if (HexModuleManifest.TryReadFile(flatManifest, out HexModuleManifest? flat, out _) && flat is not null)
            return new HexDiscoveredModule(flat, moduleFolder, flatManifest, isUserInstalled);

        // 3. Fallback: pick highest versioned subfolder containing module.json
        try
        {
            HexDiscoveredModule? best = null;
            foreach (string subDir in Directory.EnumerateDirectories(moduleFolder))
            {
                string subManifest = Path.Combine(subDir, HexModuleManifest.FILE_NAME);
                if (!HexModuleManifest.TryReadFile(subManifest, out HexModuleManifest? candidate, out _) || candidate is null)
                    continue;
                if (best is null || CompareVersions(candidate.Version, best.Version) > 0)
                    best = new HexDiscoveredModule(candidate, subDir, subManifest, isUserInstalled);
            }
            return best;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    internal static int CompareVersions(string a, string b)
    {
        string[] pa = StripPreRelease(a).Split('.');
        string[] pb = StripPreRelease(b).Split('.');
        int count = Math.Max(pa.Length, pb.Length);
        for (int i = 0; i < count; i++)
        {
            int va = i < pa.Length && int.TryParse(pa[i], out int na) ? na : 0;
            int vb = i < pb.Length && int.TryParse(pb[i], out int nb) ? nb : 0;
            if (va != vb)
                return va.CompareTo(vb);
        }
        return StringComparer.OrdinalIgnoreCase.Compare(a, b);

        static string StripPreRelease(string v)
        {
            int dash = v.IndexOfAny(['-', '+']);
            return dash >= 0 ? v[..dash] : v;
        }
    }
}
