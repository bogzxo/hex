using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO.Pipes;
using System.Net.Sockets;
using System.Reflection.Metadata;
using System.Reflection.PortableExecutable;
using System.Text;
using System.Text.Json.Nodes;
using System.Xml.Linq;

using Horizon.Engine.Bridge;

namespace Hex.Core.Projects;

/// <summary>Compiler error diagnostic produced by <c>Horizon.HotReload.Reloader</c> on a file edit.</summary>
public sealed record DotnetHotReloadDiagnostic(
    string Id,
    string Message,
    string File,
    int Line,
    int Column);

public enum DotnetHotReloadOutcomeKind
{
    Applied,
    CompileError,
    RudeEdit,
    Unavailable
}

/// <summary>Outcome of a single C# Hot Reload edit attempt (<see cref="DotnetHotReloadSession.ApplyFileEditAsync"/>).</summary>
public sealed record DotnetHotReloadOutcome(
    DotnetHotReloadOutcomeKind Kind,
    IReadOnlyList<string> UpdatedTypes,
    IReadOnlyList<DotnetHotReloadDiagnostic> Diagnostics,
    double EmitMs,
    double ApplyMs,
    long Generation,
    string? Reason,
    string? File,
    int Line)
{
    public double TotalMs => EmitMs + ApplyMs;

    public static DotnetHotReloadOutcome Applied(IReadOnlyList<string> updatedTypes, double emitMs, double applyMs, long generation) =>
        new(DotnetHotReloadOutcomeKind.Applied, updatedTypes, [], emitMs, applyMs, generation, null, null, 0);

    public static DotnetHotReloadOutcome CompileError(IReadOnlyList<DotnetHotReloadDiagnostic> diagnostics) =>
        new(DotnetHotReloadOutcomeKind.CompileError, [], diagnostics, 0.0, 0.0, 0,
            diagnostics.Count > 0 ? diagnostics[0].Message : "Compilation failed.",
            diagnostics.Count > 0 ? diagnostics[0].File : null,
            diagnostics.Count > 0 ? diagnostics[0].Line : 0);

    public static DotnetHotReloadOutcome RudeEdit(string reason, string? file, int line) =>
        new(DotnetHotReloadOutcomeKind.RudeEdit, [], [], 0.0, 0.0, 0, reason, file, line);

    public static DotnetHotReloadOutcome Unavailable(string reason) =>
        new(DotnetHotReloadOutcomeKind.Unavailable, [], [], 0.0, 0.0, 0, reason, null, 0);
}

/// <summary>Project evaluation inputs passed to <c>load_project</c> on the warm Roslyn EnC sidecar.</summary>
public sealed record DotnetHotReloadProjectInputs(
    string AssemblyPath,
    IReadOnlyList<string> SourceFiles,
    IReadOnlyList<string> References,
    IReadOnlyList<string> PreprocessorSymbols,
    string LangVersion = "preview",
    bool AllowUnsafe = true,
    IReadOnlyDictionary<string, string>? BaselineSources = null);

/// <summary>Locates hot-reload artifacts and builds startup-hook environment variables cleanly.</summary>
public static class DotnetHotReloadPaths
{
    public const string HOOK_DLL_NAME = "Horizon.HotReload.Hook.dll";
    public const string RELOADER_DLL_NAME = "Horizon.HotReload.Reloader.dll";
    public const string PIPE_ENVIRONMENT_VARIABLE = "HEX_HOT_RELOAD_PIPE";
    public const string WAIT_FOR_DEBUGGER_ENV = "HEX_WAIT_FOR_DEBUGGER";
    public const string MODIFIABLE_ASSEMBLIES_ENV = "DOTNET_MODIFIABLE_ASSEMBLIES";
    public const string STARTUP_HOOKS_ENV = "DOTNET_STARTUP_HOOKS";

    public static bool TryLocateArtifacts(out string hookDllPath, out string reloaderDllPath)
    {
        hookDllPath = LocateArtifact(HOOK_DLL_NAME, "Horizon.HotReload.Hook", "HEX_HOT_RELOAD_HOOK_PATH") ?? string.Empty;
        reloaderDllPath = LocateArtifact(RELOADER_DLL_NAME, "Horizon.HotReload.Reloader", "HEX_HOT_RELOAD_RELOADER_PATH") ?? string.Empty;
        return hookDllPath.Length > 0 && reloaderDllPath.Length > 0;
    }

    /// <summary>
    /// Merges hot-reload env vars (<c>DOTNET_MODIFIABLE_ASSEMBLIES=debug</c>, <c>DOTNET_STARTUP_HOOKS</c>,
    /// and <c>HEX_HOT_RELOAD_PIPE</c>) into <paramref name="existing"/> without clobbering existing startup hooks.
    /// </summary>
    public static Dictionary<string, string> MergeEnvironment(
        IReadOnlyDictionary<string, string>? existing,
        string hookDllPath,
        string pipeEndpoint)
    {
        StringComparer comparer = OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;
        var merged = existing is not null
            ? new Dictionary<string, string>(existing, comparer)
            : new Dictionary<string, string>(comparer);

        merged[MODIFIABLE_ASSEMBLIES_ENV] = "debug";
        merged[PIPE_ENVIRONMENT_VARIABLE] = pipeEndpoint;

        string fullHook = Path.GetFullPath(hookDllPath);
        if (merged.TryGetValue(STARTUP_HOOKS_ENV, out string? currentHooks) && !string.IsNullOrWhiteSpace(currentHooks))
        {
            string[] parts = currentHooks.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            bool alreadyPresent = false;
            for (int i = 0; i < parts.Length; i++)
            {
                if (PlatformPaths.Same(parts[i], fullHook))
                {
                    alreadyPresent = true;
                    break;
                }
            }
            if (!alreadyPresent)
                merged[STARTUP_HOOKS_ENV] = $"{currentHooks}{Path.PathSeparator}{fullHook}";
        }
        else
        {
            merged[STARTUP_HOOKS_ENV] = fullHook;
        }

        return merged;
    }

    private static string? LocateArtifact(string fileName, string projectFolderName, string envOverride)
    {
        string? fromEnv = Environment.GetEnvironmentVariable(envOverride);
        if (!string.IsNullOrWhiteSpace(fromEnv) && File.Exists(fromEnv))
            return Path.GetFullPath(fromEnv);

        string baseDir = AppContext.BaseDirectory;
        string[] directCandidates =
        [
            Path.Combine(baseDir, "hotreload", fileName),
            Path.Combine(baseDir, fileName)
        ];
        for (int i = 0; i < directCandidates.Length; i++)
        {
            if (File.Exists(directCandidates[i]))
                return Path.GetFullPath(directCandidates[i]);
        }

        if (Environment.GetEnvironmentVariable("HORIZON_ROOT") is { Length: > 0 } horizonRoot)
        {
            if (ProbeBuildOutputs(horizonRoot, projectFolderName, fileName) is { } found)
                return found;
        }

        DirectoryInfo? dir = new DirectoryInfo(baseDir);
        for (int depth = 0; depth < 8 && dir is not null; depth++, dir = dir.Parent)
        {
            if (ProbeBuildOutputs(dir.FullName, projectFolderName, fileName) is { } direct)
                return direct;

            string subHorizon = Path.Combine(dir.FullName, "horizon");
            if (Directory.Exists(subHorizon) && ProbeBuildOutputs(subHorizon, projectFolderName, fileName) is { } nested)
                return nested;
        }

        return null;
    }

    private static string? ProbeBuildOutputs(string root, string projectFolderName, string fileName)
    {
        string[] configs = ["Debug", "Release"];
        for (int i = 0; i < configs.Length; i++)
        {
            string candidate = Path.Combine(root, projectFolderName, "bin", configs[i], "net11.0", fileName);
            if (File.Exists(candidate))
                return Path.GetFullPath(candidate);
        }
        return null;
    }
}

/// <summary>
/// Supervises the universal .NET 11 hot-reload session for one launched target process:
/// hosts the <c>HEX_HOT_RELOAD_PIPE</c> server connected to <c>Horizon.HotReload.Hook.dll</c>
/// and supervises the warm Roslyn EnC sidecar process <c>Horizon.HotReload.Reloader.dll</c>
/// using <see cref="ChildProcesses.Adopt"/>. NativeAOT-strict (<see cref="JsonNode"/> DOM only).
/// </summary>
public sealed class DotnetHotReloadSession : IDisposable
{
    private sealed class ReloaderSlot
    {
        public string CsprojPath { get; init; } = string.Empty;
        public string ProjectDirectory { get; init; } = string.Empty;
        public SemaphoreSlim SidecarLock { get; } = new(1, 1);
        public TaskCompletionSource<bool> LoadedTcs { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public HashSet<string> SourceFiles { get; } = new(PlatformPaths.Comparer);
        public Process? ReloaderProcess;
        public string ModuleId = string.Empty;
    }

    private readonly CancellationTokenSource cts = new();
    private readonly SemaphoreSlim pipeWriteLock = new(1, 1);
    private readonly SemaphoreSlim editLock = new(1, 1);
    private readonly Lock slotsLock = new();
    private readonly List<ReloaderSlot> slots = [];
    private readonly List<string> projectDirectories = [];
    private readonly ConcurrentDictionary<string, string> baselineSourcesByPath = new(PlatformPaths.Comparer);
    private readonly ConcurrentDictionary<string, bool> firstEditCompletedPaths = new(PlatformPaths.Comparer);
    private readonly ConcurrentDictionary<long, TaskCompletionSource<JsonObject>> pendingPipeReplies = new();
    private readonly TaskCompletionSource hookConnectedTcs = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource<bool> projectLoadedTcs = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly bool ownsUnixSocketFile;

    private string? projectDirectory;
    private Stream? pipeStream;
    private Task? pipeServerTask;
    private long nextRequestId;
    private long applyCount;
    private double lastApplyMs;
    private int targetProcessId;
    private string moduleId = string.Empty;
    private int started;
    private int disposed;

    public string HookDllPath { get; }
    public string ReloaderDllPath { get; }
    public string PipeEndpoint { get; }
    public bool IsReady => projectLoadedTcs.Task is { IsCompletedSuccessfully: true, Result: true } && Volatile.Read(ref disposed) == 0;
    public bool IsHookConnected => pipeStream is not null && Volatile.Read(ref disposed) == 0;
    public int TargetProcessId => Volatile.Read(ref targetProcessId);
    public string ModuleId => moduleId;
    public long ApplyCount => Volatile.Read(ref applyCount);
    public double LastApplyMs => Volatile.Read(ref lastApplyMs);
    public string? ProjectDirectory => projectDirectory;
    public IReadOnlyList<string> ProjectDirectories
    {
        get
        {
            lock (slotsLock)
                return projectDirectories.Count > 0 ? [.. projectDirectories] : (projectDirectory is { Length: > 0 } ? [projectDirectory] : []);
        }
    }
    public IReadOnlyDictionary<string, string> BaselineSources => baselineSourcesByPath;
    public Task HookConnectedTask => hookConnectedTcs.Task;
    public Task<bool> ProjectLoadedTask => projectLoadedTcs.Task;

    /// <summary>Optional wrapper invoked only around live <c>apply_delta</c> transmission (after Roslyn emit succeeds).</summary>
    public Func<Func<Task<JsonObject>>, Task<JsonObject>>? AroundApplyDeltaAsync { get; set; }

    /// <summary>Raised whenever a hot-reload edit finishes or fails.</summary>
    public event Action<DotnetHotReloadOutcome>? OutcomeReported;

    public DotnetHotReloadSession(string hookDllPath, string reloaderDllPath, string? pipeEndpoint = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(hookDllPath);
        ArgumentException.ThrowIfNullOrWhiteSpace(reloaderDllPath);

        HookDllPath = Path.GetFullPath(hookDllPath);
        ReloaderDllPath = Path.GetFullPath(reloaderDllPath);

        if (!string.IsNullOrWhiteSpace(pipeEndpoint))
        {
            PipeEndpoint = pipeEndpoint;
            ownsUnixSocketFile = false;
        }
        else if (OperatingSystem.IsWindows())
        {
            PipeEndpoint = $"hex-hr-{Environment.ProcessId}-{Guid.NewGuid():N}";
            ownsUnixSocketFile = false;
        }
        else
        {
            // Short on purpose, a socket's path is at most 103 bytes on a Mac and its temp folder is 49 of them
            PipeEndpoint = Path.Combine(Path.GetTempPath(), $"hex-hr-{Environment.ProcessId}-{Guid.NewGuid().ToString("N")[..8]}.sock");
            ownsUnixSocketFile = true;
        }
    }

    public static DotnetHotReloadSession? TryCreateDefault() =>
        DotnetHotReloadPaths.TryLocateArtifacts(out string hook, out string reloader)
            ? new DotnetHotReloadSession(hook, reloader)
            : null;

    /// <summary>Merges hook &amp; pipe variables cleanly into an optional target environment dictionary.</summary>
    public Dictionary<string, string> BuildEnvironment(IReadOnlyDictionary<string, string>? existing = null) =>
        DotnetHotReloadPaths.MergeEnvironment(existing, HookDllPath, PipeEndpoint);

    /// <summary>Starts the pipe server immediately so the target process can connect cleanly at startup.</summary>
    public void StartPipeServer()
    {
        ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed) != 0, this);
        if (Interlocked.Exchange(ref started, 1) != 0)
            return;

        pipeServerTask = Task.Run(() => RunPipeServerAsync(cts.Token));
    }

    /// <summary>Notifies a target waiting on <c>HEX_WAIT_FOR_DEBUGGER=1</c> to proceed into managed startup.</summary>
    public async Task SendContinueStartupAsync(CancellationToken ct = default)
    {
        if (Volatile.Read(ref disposed) != 0)
            return;

        bool connected = await WaitForHookConnectedAsync(ct).ConfigureAwait(false);
        if (!connected || pipeStream is not { } stream)
            return;

        var msg = new JsonObject { ["type"] = "continue_startup" };
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(ct, cts.Token);
        await pipeWriteLock.WaitAsync(linked.Token).ConfigureAwait(false);
        try
        {
            await HorizonBridgeProtocol.WriteFrameAsync(stream, msg, linked.Token).ConfigureAwait(false);
        }
        finally
        {
            pipeWriteLock.Release();
        }
    }

    /// <summary>Records the project directory early so <see cref="OwnsSourceFile"/> works before Roslyn baseline load completes.</summary>
    public void SetProjectDirectory(string directory)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(directory);
        string full = Path.GetFullPath(directory);
        projectDirectory = full;
        lock (slotsLock)
        {
            if (!projectDirectories.Contains(full, PlatformPaths.Comparer))
                projectDirectories.Add(full);
        }
    }

    /// <summary>
    /// Registers entry and referenced user project directories plus pre-launch <paramref name="baselineSources"/>
    /// before launching the target process, preventing early-edit baseline races.
    /// </summary>
    public void SetProjectDirectories(IEnumerable<string> directories, IReadOnlyDictionary<string, string>? baselineSources = null)
    {
        lock (slotsLock)
        {
            foreach (string rawDir in directories)
            {
                if (string.IsNullOrWhiteSpace(rawDir))
                    continue;
                string full = Path.GetFullPath(rawDir);
                projectDirectory ??= full;
                if (!projectDirectories.Contains(full, PlatformPaths.Comparer))
                    projectDirectories.Add(full);
            }
        }

        if (baselineSources is not null)
        {
            foreach (KeyValuePair<string, string> pair in baselineSources)
            {
                if (!string.IsNullOrWhiteSpace(pair.Key))
                    baselineSourcesByPath[Path.GetFullPath(pair.Key)] = pair.Value;
            }
        }
    }

    /// <summary>
    /// Synchronously discovers user <c>&lt;ProjectReference&gt;</c> sibling directories (excluding <c>Horizon*</c> engine projects)
    /// and snapshots all <c>.cs</c> files before the game process starts.
    /// </summary>
    public IReadOnlyList<string> PrepareBaselineFromCsproj(string csprojPath)
    {
        IReadOnlyList<string> projectPaths = DiscoverUserProjectPaths(csprojPath);
        var dirs = new List<string>(projectPaths.Count);
        for (int i = 0; i < projectPaths.Count; i++)
        {
            if (Path.GetDirectoryName(projectPaths[i]) is { Length: > 0 } dir)
                dirs.Add(dir);
        }
        Dictionary<string, string> snapshot = SnapshotProjectSources(dirs);
        SetProjectDirectories(dirs, snapshot);
        return projectPaths;
    }

    /// <summary>Discovers <paramref name="entryCsprojPath"/> and all transitive user <c>&lt;ProjectReference&gt;</c> projects, excluding <c>Horizon*</c>.</summary>
    public static IReadOnlyList<string> DiscoverUserProjectPaths(string entryCsprojPath)
    {
        var result = new List<string>();
        if (string.IsNullOrWhiteSpace(entryCsprojPath))
            return result;

        string entryFull = Path.GetFullPath(entryCsprojPath);
        var seen = new HashSet<string>(PlatformPaths.Comparer) { entryFull };
        var queue = new Queue<string>();
        result.Add(entryFull);
        queue.Enqueue(entryFull);

        while (queue.Count > 0)
        {
            string current = queue.Dequeue();
            if (!File.Exists(current))
                continue;

            string dir = Path.GetDirectoryName(current) ?? string.Empty;
            try
            {
                XDocument doc = XDocument.Load(current, LoadOptions.None);
                foreach (XElement item in doc.Descendants())
                {
                    if (!string.Equals(item.Name.LocalName, "ProjectReference", StringComparison.OrdinalIgnoreCase))
                        continue;
                    string? include = item.Attribute("Include")?.Value;
                    if (string.IsNullOrWhiteSpace(include))
                        continue;

                    string normalizedInclude = include.Replace('\\', Path.DirectorySeparatorChar).Replace('/', Path.DirectorySeparatorChar);
                    string candidate = Path.GetFullPath(Path.Combine(dir, normalizedInclude));
                    if (!File.Exists(candidate))
                        continue;

                    string fileName = Path.GetFileNameWithoutExtension(candidate);
                    if (fileName.Equals("Horizon", StringComparison.OrdinalIgnoreCase)
                        || fileName.StartsWith("Horizon.", StringComparison.OrdinalIgnoreCase))
                    {
                        continue;
                    }

                    if (seen.Add(candidate))
                    {
                        result.Add(candidate);
                        queue.Enqueue(candidate);
                    }
                }
            }
            catch
            {
            }
        }

        return result;
    }

    /// <summary>Reads all non-<c>bin</c>/<c>obj</c> <c>.cs</c> files across <paramref name="projectDirectories"/> into an in-memory map.</summary>
    public static Dictionary<string, string> SnapshotProjectSources(IEnumerable<string> projectDirectories)
    {
        var snapshot = new Dictionary<string, string>(PlatformPaths.Comparer);
        foreach (string rawDir in projectDirectories)
        {
            if (string.IsNullOrWhiteSpace(rawDir) || !Directory.Exists(rawDir))
                continue;

            string dir = Path.GetFullPath(rawDir);
            var files = new List<string>();
            try
            {
                CollectSourceFilesFallback(dir, files);
                for (int i = 0; i < files.Count; i++)
                {
                    string file = files[i];
                    if (!snapshot.ContainsKey(file) && File.Exists(file))
                        snapshot[file] = File.ReadAllText(file, Encoding.UTF8);
                }
            }
            catch
            {
            }
        }
        return snapshot;
    }

    private static string? ResolveReferencedAssemblyPath(string csprojPath, string? entryOutputDirectory)
    {
        if (string.IsNullOrEmpty(entryOutputDirectory) || !Directory.Exists(entryOutputDirectory))
            return null;

        string asmName = Path.GetFileNameWithoutExtension(csprojPath);
        try
        {
            if (File.Exists(csprojPath))
            {
                XDocument doc = XDocument.Load(csprojPath, LoadOptions.None);
                foreach (XElement elem in doc.Descendants())
                {
                    if (string.Equals(elem.Name.LocalName, "AssemblyName", StringComparison.OrdinalIgnoreCase)
                        && !string.IsNullOrWhiteSpace(elem.Value))
                    {
                        asmName = elem.Value.Trim();
                        break;
                    }
                }
            }
        }
        catch
        {
        }

        string candidate = Path.Combine(entryOutputDirectory, asmName + ".dll");
        return File.Exists(candidate) ? Path.GetFullPath(candidate) : null;
    }

    /// <summary>Evaluates <paramref name="csprojPath"/> (and user <c>&lt;ProjectReference&gt;</c> siblings) and initializes warm Roslyn sidecars asynchronously.</summary>
    public Task<bool> LoadProjectFromCsprojAsync(
        string csprojPath,
        string assemblyPath,
        string configuration = "Debug",
        string? targetFramework = null,
        CancellationToken ct = default)
    {
        StartPipeServer();
        IReadOnlyList<string> discovered = PrepareBaselineFromCsproj(csprojPath);
        return LoadMultiProjectAsync(csprojPath, assemblyPath, discovered, configuration, targetFramework, ct);
    }

    /// <summary>Loads explicit project compilation inputs into the warm Roslyn EnC sidecar.</summary>
    public Task<bool> LoadProjectAsync(DotnetHotReloadProjectInputs inputs, CancellationToken ct = default)
    {
        StartPipeServer();
        if (inputs.BaselineSources is not null)
            SetProjectDirectories(
                inputs.SourceFiles.Count > 0 && Path.GetDirectoryName(Path.GetFullPath(inputs.SourceFiles[0])) is { } dir ? [dir] : [],
                inputs.BaselineSources);
        else if (inputs.SourceFiles.Count > 0 && Path.GetDirectoryName(Path.GetFullPath(inputs.SourceFiles[0])) is { } dir)
            SetProjectDirectory(dir);

        var primary = new ReloaderSlot
        {
            ProjectDirectory = projectDirectory ?? string.Empty
        };
        lock (slotsLock)
        {
            slots.Clear();
            slots.Add(primary);
        }
        return LoadSlotInternalAsync(primary, null, inputs.AssemblyPath, "Debug", null, inputs, isPrimary: true, ct);
    }

    /// <summary>Checks whether <paramref name="filePath"/> is a C# file belonging to this hot-reload project or its referenced user projects.</summary>
    public bool OwnsSourceFile(string? filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath) || !filePath.EndsWith(".cs", StringComparison.OrdinalIgnoreCase))
            return false;

        try
        {
            string full = Path.GetFullPath(filePath);
            lock (slotsLock)
            {
                for (int i = 0; i < slots.Count; i++)
                {
                    if (slots[i].SourceFiles.Contains(full))
                        return true;
                }

                for (int i = 0; i < projectDirectories.Count; i++)
                {
                    string dir = projectDirectories[i];
                    if (IsCsFileInProjectDirectory(full, dir))
                        return true;
                }
            }

            return !string.IsNullOrEmpty(projectDirectory) && IsCsFileInProjectDirectory(full, projectDirectory);
        }
        catch
        {
            return false;
        }
    }

    private static bool IsCsFileInProjectDirectory(string fullPath, string dir)
    {
        if (!PlatformPaths.IsUnder(fullPath, dir))
            return false;
        string rel = Path.GetRelativePath(dir, fullPath);
        return !rel.StartsWith($"obj{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
            && !rel.StartsWith($"bin{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
            && !rel.Contains($"{Path.DirectorySeparatorChar}obj{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
            && !rel.Contains($"{Path.DirectorySeparatorChar}bin{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>Compiles an EnC delta for <paramref name="filePath"/> and applies it to the running target process.</summary>
    public async Task<DotnetHotReloadOutcome> ApplyFileEditAsync(
        string filePath,
        string? newText = null,
        CancellationToken ct = default)
    {
        if (Volatile.Read(ref disposed) != 0)
            return DotnetHotReloadOutcome.Unavailable("Hot reload session is disposed.");

        await editLock.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (Volatile.Read(ref disposed) != 0)
                return DotnetHotReloadOutcome.Unavailable("Hot reload session is disposed.");

            string fullPath = Path.GetFullPath(filePath);
            ReloaderSlot? targetSlot = ResolveSlotForFile(fullPath);
            if (targetSlot is null)
                return DotnetHotReloadOutcome.Unavailable("Hot reload compiler baseline is not loaded yet.");

            bool loaded = await WaitForSlotLoadedAsync(targetSlot, ct).ConfigureAwait(false);
            if (!loaded)
                return DotnetHotReloadOutcome.Unavailable("Hot reload compiler baseline is not loaded yet.");

            if (targetSlot.ReloaderProcess is null || targetSlot.ReloaderProcess.HasExited)
                return DotnetHotReloadOutcome.Unavailable("Hot reload compiler process is not running.");

            long reqId = Interlocked.Increment(ref nextRequestId);
            var req = new JsonObject
            {
                ["type"] = "apply_file_edit",
                ["requestId"] = reqId,
                ["filePath"] = fullPath
            };
            if (newText is not null)
                req["newText"] = newText;
            if (!firstEditCompletedPaths.ContainsKey(fullPath) && baselineSourcesByPath.TryGetValue(fullPath, out string? baseTxt))
                req["baselineText"] = baseTxt;

            JsonObject reply = await SendSidecarRequestAsync(targetSlot, req, ct).ConfigureAwait(false);
            string replyType = HorizonBridgeProtocol.TryGetString(reply, "type") ?? string.Empty;

            if (string.Equals(replyType, "compile_error", StringComparison.Ordinal))
            {
                DotnetHotReloadOutcome compileOutcome = DotnetHotReloadOutcome.CompileError(ParseDiagnostics(reply));
                OutcomeReported?.Invoke(compileOutcome);
                return compileOutcome;
            }

            if (string.Equals(replyType, "rude_edit", StringComparison.Ordinal))
            {
                string reason = HorizonBridgeProtocol.TryGetString(reply, "reason") ?? "Structural edit requires restart.";
                string? file = HorizonBridgeProtocol.TryGetString(reply, "file");
                int line = HorizonBridgeProtocol.TryGetInt32(reply, "line") ?? 0;
                DotnetHotReloadOutcome rudeOutcome = DotnetHotReloadOutcome.RudeEdit(reason, file, line);
                OutcomeReported?.Invoke(rudeOutcome);
                return rudeOutcome;
            }

            if (!string.Equals(replyType, "delta", StringComparison.Ordinal))
            {
                string err = HorizonBridgeProtocol.TryGetString(reply, "error") ?? $"Unexpected reloader reply '{replyType}'.";
                DotnetHotReloadOutcome errOutcome = DotnetHotReloadOutcome.Unavailable(err);
                OutcomeReported?.Invoke(errOutcome);
                return errOutcome;
            }

            firstEditCompletedPaths[fullPath] = true;

            double emitMs = HorizonBridgeProtocol.TryGetDouble(reply, "elapsedMs") ?? 0.0;
            string mdB64 = HorizonBridgeProtocol.TryGetString(reply, "metadataDeltaBase64") ?? string.Empty;
            string ilB64 = HorizonBridgeProtocol.TryGetString(reply, "ilDeltaBase64") ?? string.Empty;
            string pdbB64 = HorizonBridgeProtocol.TryGetString(reply, "pdbDeltaBase64") ?? string.Empty;
            string[] updatedTypes = HorizonBridgeProtocol.ReadStringArray(reply, "updatedTypes");
            string modId = HorizonBridgeProtocol.TryGetString(reply, "moduleId") ?? (targetSlot.ModuleId.Length > 0 ? targetSlot.ModuleId : moduleId);

            if (mdB64.Length == 0 && ilB64.Length == 0)
            {
                // Formatting/comment-only edit: compiler advanced AST cleanly with no runtime patch required.
                DotnetHotReloadOutcome noopOutcome = DotnetHotReloadOutcome.Applied(updatedTypes, emitMs, 0.0, applyCount);
                OutcomeReported?.Invoke(noopOutcome);
                return noopOutcome;
            }

            bool connected = await WaitForHookConnectedAsync(ct).ConfigureAwait(false);
            if (!connected)
            {
                DotnetHotReloadOutcome noHook = DotnetHotReloadOutcome.Unavailable("Target process startup hook is not connected.");
                OutcomeReported?.Invoke(noHook);
                return noHook;
            }

            long applyReqId = Interlocked.Increment(ref nextRequestId);
            var typesArr = new JsonArray();
            for (int i = 0; i < updatedTypes.Length; i++)
                typesArr.Add((JsonNode)JsonValue.Create(updatedTypes[i])!);

            var applyMsg = new JsonObject
            {
                ["type"] = "apply_delta",
                ["requestId"] = applyReqId,
                ["moduleId"] = modId,
                ["metadataDeltaBase64"] = mdB64,
                ["ilDeltaBase64"] = ilB64,
                ["pdbDeltaBase64"] = pdbB64,
                ["updatedTypes"] = typesArr
            };

            JsonObject deltaReply = AroundApplyDeltaAsync is { } around
                ? await around(() => SendPipeRequestAsync(applyReqId, applyMsg, ct)).ConfigureAwait(false)
                : await SendPipeRequestAsync(applyReqId, applyMsg, ct).ConfigureAwait(false);
            bool ok = HorizonBridgeProtocol.TryGetBool(deltaReply, "ok", false);
            double applyMs = HorizonBridgeProtocol.TryGetDouble(deltaReply, "elapsedMs") ?? 0.0;
            long gen = HorizonBridgeProtocol.TryGetInt64(deltaReply, "generation") ?? 0;
            if (!ok)
            {
                string error = HorizonBridgeProtocol.TryGetString(deltaReply, "error") ?? "Runtime failed to apply hot reload delta.";
                DotnetHotReloadOutcome applyErr = DotnetHotReloadOutcome.Unavailable(error);
                OutcomeReported?.Invoke(applyErr);
                return applyErr;
            }

            Interlocked.Increment(ref applyCount);
            Volatile.Write(ref lastApplyMs, emitMs + applyMs);
            DotnetHotReloadOutcome appliedOutcome = DotnetHotReloadOutcome.Applied(updatedTypes, emitMs, applyMs, gen);
            OutcomeReported?.Invoke(appliedOutcome);
            return appliedOutcome;
        }
        finally
        {
            editLock.Release();
        }
    }

    private ReloaderSlot? ResolveSlotForFile(string fullPath)
    {
        lock (slotsLock)
        {
            for (int i = 0; i < slots.Count; i++)
            {
                if (slots[i].SourceFiles.Contains(fullPath))
                    return slots[i];
            }

            ReloaderSlot? best = null;
            int bestLen = -1;
            for (int i = 0; i < slots.Count; i++)
            {
                string dir = slots[i].ProjectDirectory;
                if (dir.Length > bestLen && IsCsFileInProjectDirectory(fullPath, dir))
                {
                    best = slots[i];
                    bestLen = dir.Length;
                }
            }
            return best ?? (slots.Count > 0 ? slots[0] : null);
        }
    }

    private async Task<bool> LoadMultiProjectAsync(
        string entryCsprojPath,
        string entryAssemblyPath,
        IReadOnlyList<string> discoveredProjects,
        string configuration,
        string? targetFramework,
        CancellationToken ct)
    {
        string entryFull = Path.GetFullPath(entryCsprojPath);
        string entryDir = Path.GetDirectoryName(entryFull) ?? string.Empty;
        string? entryOutDir = Path.GetDirectoryName(Path.GetFullPath(entryAssemblyPath));

        var primarySlot = new ReloaderSlot
        {
            CsprojPath = entryFull,
            ProjectDirectory = entryDir
        };

        var siblingWork = new List<(ReloaderSlot Slot, string Csproj, string Assembly)>();
        lock (slotsLock)
        {
            slots.Clear();
            slots.Add(primarySlot);

            for (int i = 0; i < discoveredProjects.Count; i++)
            {
                string proj = discoveredProjects[i];
                if (PlatformPaths.Same(proj, entryFull))
                    continue;

                if (ResolveReferencedAssemblyPath(proj, entryOutDir) is not { } siblingAsm)
                    continue;

                string siblingDir = Path.GetDirectoryName(proj) ?? string.Empty;
                var siblingSlot = new ReloaderSlot
                {
                    CsprojPath = proj,
                    ProjectDirectory = siblingDir
                };
                slots.Add(siblingSlot);
                siblingWork.Add((siblingSlot, proj, siblingAsm));
            }
        }

        Task<bool> primaryTask = LoadSlotInternalAsync(
            primarySlot, entryFull, entryAssemblyPath, configuration, targetFramework, prebuiltInputs: null, isPrimary: true, ct);

        if (siblingWork.Count > 0)
        {
            var siblingTasks = new Task[siblingWork.Count];
            for (int i = 0; i < siblingWork.Count; i++)
            {
                var (slot, proj, asm) = siblingWork[i];
                siblingTasks[i] = LoadSlotInternalAsync(slot, proj, asm, configuration, targetFramework: null, prebuiltInputs: null, isPrimary: false, ct);
            }
            await Task.WhenAll(siblingTasks).ConfigureAwait(false);
        }

        return await primaryTask.ConfigureAwait(false);
    }

    private async Task<bool> LoadSlotInternalAsync(
        ReloaderSlot slot,
        string? csprojPath,
        string assemblyPath,
        string configuration,
        string? targetFramework,
        DotnetHotReloadProjectInputs? prebuiltInputs,
        bool isPrimary,
        CancellationToken ct)
    {
        try
        {
            DotnetHotReloadProjectInputs inputs = prebuiltInputs
                ?? await EvaluateProjectInputsAsync(csprojPath!, assemblyPath, configuration, targetFramework, ct).ConfigureAwait(false);

            await EnsureReloaderStartedAsync(slot, ct).ConfigureAwait(false);
            if (slot.ReloaderProcess is null || slot.ReloaderProcess.HasExited)
            {
                slot.LoadedTcs.TrySetResult(false);
                if (isPrimary) projectLoadedTcs.TrySetResult(false);
                return false;
            }

            long reqId = Interlocked.Increment(ref nextRequestId);
            var sourceArr = new JsonArray();
            var baselineObj = new JsonObject();
            lock (slotsLock)
            {
                for (int i = 0; i < inputs.SourceFiles.Count; i++)
                {
                    string srcPath = Path.GetFullPath(inputs.SourceFiles[i]);
                    slot.SourceFiles.Add(srcPath);
                    sourceArr.Add((JsonNode)JsonValue.Create(srcPath)!);

                    if (inputs.BaselineSources is not null && inputs.BaselineSources.TryGetValue(srcPath, out string? supplied))
                    {
                        baselineObj[srcPath] = supplied;
                        baselineSourcesByPath[srcPath] = supplied;
                    }
                    else if (baselineSourcesByPath.TryGetValue(srcPath, out string? snap))
                    {
                        baselineObj[srcPath] = snap;
                    }
                }
            }

            var refArr = new JsonArray();
            for (int i = 0; i < inputs.References.Count; i++)
                refArr.Add((JsonNode)JsonValue.Create(inputs.References[i])!);

            var symArr = new JsonArray();
            for (int i = 0; i < inputs.PreprocessorSymbols.Count; i++)
                symArr.Add((JsonNode)JsonValue.Create(inputs.PreprocessorSymbols[i])!);

            var request = new JsonObject
            {
                ["type"] = "load_project",
                ["requestId"] = reqId,
                ["assemblyPath"] = Path.GetFullPath(inputs.AssemblyPath),
                ["sourceFiles"] = sourceArr,
                ["references"] = refArr,
                ["preprocessorSymbols"] = symArr,
                ["langVersion"] = inputs.LangVersion,
                ["allowUnsafe"] = inputs.AllowUnsafe
            };
            if (baselineObj.Count > 0)
            {
                request["sourceTexts"] = baselineObj;
                request["baselineSources"] = baselineObj.DeepClone();
            }

            JsonObject reply = await SendSidecarRequestAsync(slot, request, ct).ConfigureAwait(false);
            bool ok = HorizonBridgeProtocol.TryGetBool(reply, "ok", false);
            if (ok)
            {
                string mod = HorizonBridgeProtocol.TryGetString(reply, "moduleId") ?? string.Empty;
                slot.ModuleId = mod;
                if (isPrimary)
                    moduleId = mod;
            }

            slot.LoadedTcs.TrySetResult(ok);
            if (isPrimary)
                projectLoadedTcs.TrySetResult(ok);
            return ok;
        }
        catch
        {
            slot.LoadedTcs.TrySetResult(false);
            if (isPrimary)
                projectLoadedTcs.TrySetResult(false);
            return false;
        }
    }

    private static async Task<DotnetHotReloadProjectInputs> EvaluateProjectInputsAsync(
        string csprojPath,
        string assemblyPath,
        string configuration,
        string? targetFramework,
        CancellationToken ct)
    {
        string folder = Path.GetDirectoryName(Path.GetFullPath(csprojPath)) ?? Environment.CurrentDirectory;
        var args = new List<string>
        {
            "msbuild",
            csprojPath,
            "-nologo",
            "-t:ResolveAssemblyReferences",
            "-getProperty:DefineConstants,LangVersion,AllowUnsafeBlocks",
            "-getItem:Compile,ReferencePathWithRefAssemblies",
            "-p:Configuration=" + configuration
        };
        if (!string.IsNullOrWhiteSpace(targetFramework))
            args.Add("-p:TargetFramework=" + targetFramework);

        var sources = new List<string>();
        var references = new List<string>();
        var symbols = new List<string>();
        string langVersion = "preview";
        bool allowUnsafe = true;

        try
        {
            var (exit, output) = await DotnetCli.Run(folder, args, TimeSpan.FromSeconds(45), ct).ConfigureAwait(false);
            if (exit == 0)
            {
                DotnetEvaluation eval = DotnetEvaluation.Parse(csprojPath, output);
                for (int i = 0; i < eval.Items.Count; i++)
                {
                    DotnetItem item = eval.Items[i];
                    if (item.Type.Equals("Compile", StringComparison.OrdinalIgnoreCase) && File.Exists(item.FullPath))
                        sources.Add(item.FullPath);
                    else if (item.Type.Equals("ReferencePathWithRefAssemblies", StringComparison.OrdinalIgnoreCase) && File.Exists(item.FullPath))
                        references.Add(item.FullPath);
                }

                string constants = eval.Properties.GetValueOrDefault("DefineConstants") ?? string.Empty;
                foreach (string sym in constants.Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                    symbols.Add(sym);

                if (eval.Properties.GetValueOrDefault("LangVersion") is { Length: > 0 } lv)
                    langVersion = lv.Trim();

                if (eval.Properties.GetValueOrDefault("AllowUnsafeBlocks") is { Length: > 0 } au)
                    allowUnsafe = au.Equals("true", StringComparison.OrdinalIgnoreCase);
            }
        }
        catch
        {
        }

        // Guarantee sources & output/framework managed references even when MSBuild targets omit ref-assembly items.
        if (sources.Count == 0 && Directory.Exists(folder))
            CollectSourceFilesFallback(folder, sources);

        string fullAsm = Path.GetFullPath(assemblyPath);
        string? outDir = Path.GetDirectoryName(fullAsm);
        var refSet = new HashSet<string>(references, PlatformPaths.Comparer);
        if (!string.IsNullOrEmpty(outDir) && Directory.Exists(outDir))
            AddManagedDllsFromDirectory(outDir, fullAsm, refSet, references);

        string runtimeDir = System.Runtime.InteropServices.RuntimeEnvironment.GetRuntimeDirectory();
        if (!string.IsNullOrEmpty(runtimeDir) && Directory.Exists(runtimeDir))
            AddManagedDllsFromDirectory(runtimeDir, fullAsm, refSet, references);

        if (symbols.Count == 0 && configuration.Equals("Debug", StringComparison.OrdinalIgnoreCase))
            symbols.Add("DEBUG");

        return new DotnetHotReloadProjectInputs(fullAsm, sources, references, symbols, langVersion, allowUnsafe);
    }

    private static void AddManagedDllsFromDirectory(
        string directory,
        string excludeAssemblyPath,
        HashSet<string> seen,
        List<string> dst)
    {
        try
        {
            foreach (string dll in Directory.EnumerateFiles(directory, "*.dll", SearchOption.TopDirectoryOnly))
            {
                string full = Path.GetFullPath(dll);
                if (PlatformPaths.Same(full, excludeAssemblyPath) || !seen.Add(full))
                    continue;
                if (IsManagedAssembly(full))
                    dst.Add(full);
            }
        }
        catch
        {
        }
    }

    private static bool IsManagedAssembly(string dllPath)
    {
        try
        {
            using FileStream fs = File.OpenRead(dllPath);
            using var pe = new PEReader(fs);
            return pe.HasMetadata;
        }
        catch
        {
            return false;
        }
    }

    private static void CollectSourceFilesFallback(string folder, List<string> dst)
    {
        foreach (string file in Directory.EnumerateFiles(folder, "*.cs", SearchOption.AllDirectories))
        {
            string rel = Path.GetRelativePath(folder, file);
            if (rel.StartsWith($"obj{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
                || rel.StartsWith($"bin{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
                || rel.Contains($"{Path.DirectorySeparatorChar}obj{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
                || rel.Contains($"{Path.DirectorySeparatorChar}bin{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase))
                continue;
            dst.Add(Path.GetFullPath(file));
        }
    }

    private async Task EnsureReloaderStartedAsync(ReloaderSlot slot, CancellationToken ct)
    {
        await slot.SidecarLock.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (slot.ReloaderProcess is { HasExited: false })
                return;

            string hostExe = Path.ChangeExtension(ReloaderDllPath, OperatingSystem.IsWindows() ? ".exe" : null);
            ProcessStartInfo psi;
            if (File.Exists(hostExe))
            {
                psi = new ProcessStartInfo(hostExe);
            }
            else
            {
                psi = new ProcessStartInfo("dotnet");
                psi.ArgumentList.Add(ReloaderDllPath);
            }

            psi.UseShellExecute = false;
            psi.RedirectStandardInput = true;
            psi.RedirectStandardOutput = true;
            psi.RedirectStandardError = true;
            psi.CreateNoWindow = true;
            psi.StandardInputEncoding = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
            psi.StandardOutputEncoding = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);

            var proc = Process.Start(psi)
                ?? throw new InvalidOperationException($"Could not start '{ReloaderDllPath}'.");
            ChildProcesses.Adopt(proc);
            slot.ReloaderProcess = proc;
        }
        finally
        {
            slot.SidecarLock.Release();
        }
    }

    private async Task<JsonObject> SendSidecarRequestAsync(ReloaderSlot slot, JsonObject request, CancellationToken ct)
    {
        await slot.SidecarLock.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            Process proc = slot.ReloaderProcess ?? throw new InvalidOperationException("Reloader sidecar is not running.");
            string jsonLine = request.ToJsonString();
            await proc.StandardInput.WriteLineAsync(jsonLine.AsMemory(), ct).ConfigureAwait(false);
            await proc.StandardInput.FlushAsync(ct).ConfigureAwait(false);

            string? line = await proc.StandardOutput.ReadLineAsync(ct).ConfigureAwait(false);
            if (line is null)
                throw new EndOfStreamException("Hot reload sidecar terminated unexpectedly.");

            return JsonNode.Parse(line.TrimStart('\uFEFF')) as JsonObject
                ?? throw new InvalidDataException("Hot reload sidecar response was not a JSON object.");
        }
        finally
        {
            slot.SidecarLock.Release();
        }
    }

    private async Task<bool> WaitForSlotLoadedAsync(ReloaderSlot slot, CancellationToken ct)
    {
        if (slot.LoadedTcs.Task.IsCompleted)
            return slot.LoadedTcs.Task.IsCompletedSuccessfully && slot.LoadedTcs.Task.Result;

        using var waitCts = CancellationTokenSource.CreateLinkedTokenSource(ct, cts.Token);
        waitCts.CancelAfter(TimeSpan.FromSeconds(15));
        try
        {
            return await slot.LoadedTcs.Task.WaitAsync(waitCts.Token).ConfigureAwait(false);
        }
        catch
        {
            return false;
        }
    }

    private async Task<bool> WaitForHookConnectedAsync(CancellationToken ct)
    {
        if (hookConnectedTcs.Task.IsCompletedSuccessfully)
            return pipeStream is not null;

        using var waitCts = CancellationTokenSource.CreateLinkedTokenSource(ct, cts.Token);
        waitCts.CancelAfter(TimeSpan.FromSeconds(5));
        try
        {
            await hookConnectedTcs.Task.WaitAsync(waitCts.Token).ConfigureAwait(false);
            return pipeStream is not null;
        }
        catch
        {
            return false;
        }
    }

    private async Task RunPipeServerAsync(CancellationToken ct)
    {
        Stream? active = null;
        Socket? listenSocket = null;
        try
        {
            if (PipeEndpointHelper.IsUnixSocketEndpoint(PipeEndpoint, out string socketPath))
            {
                try { if (File.Exists(socketPath)) File.Delete(socketPath); } catch { }
                listenSocket = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
                listenSocket.Bind(new UnixDomainSocketEndPoint(socketPath));
                listenSocket.Listen(1);
                Socket accepted = await listenSocket.AcceptAsync(ct).ConfigureAwait(false);
                active = new NetworkStream(accepted, ownsSocket: true);
            }
            else
            {
                string pipeName = PipeEndpointHelper.NormalizePipeName(PipeEndpoint);
                var pipe = new NamedPipeServerStream(pipeName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous);
                active = pipe;
                await pipe.WaitForConnectionAsync(ct).ConfigureAwait(false);
            }

            pipeStream = active;
            hookConnectedTcs.TrySetResult();

            while (!ct.IsCancellationRequested)
            {
                JsonObject? reply = await HorizonBridgeProtocol.ReadFrameAsync(active, ct).ConfigureAwait(false);
                if (reply is null)
                    break;

                string? replyType = HorizonBridgeProtocol.TryGetString(reply, "type");
                if (string.Equals(replyType, "hook_hello", StringComparison.OrdinalIgnoreCase))
                {
                    if (HorizonBridgeProtocol.TryGetInt32(reply, "pid") is { } pid and > 0)
                        Volatile.Write(ref targetProcessId, pid);
                    continue;
                }

                long? reqId = HorizonBridgeProtocol.TryGetInt64(reply, "requestId");
                if (reqId is { } rid && pendingPipeReplies.TryRemove(rid, out TaskCompletionSource<JsonObject>? waiter))
                    waiter.TrySetResult(reply);
            }
        }
        catch (OperationCanceledException)
        {
            hookConnectedTcs.TrySetCanceled(ct);
        }
        catch
        {
            hookConnectedTcs.TrySetResult();
        }
        finally
        {
            pipeStream = null;
            CancelPendingPipeReplies();
            if (active is not null)
                try { await active.DisposeAsync().ConfigureAwait(false); } catch { }
            if (listenSocket is not null)
                try { listenSocket.Dispose(); } catch { }
            if (ownsUnixSocketFile && PipeEndpointHelper.IsUnixSocketEndpoint(PipeEndpoint, out string cleanup))
                try { if (File.Exists(cleanup)) File.Delete(cleanup); } catch { }
        }
    }

    private async Task<JsonObject> SendPipeRequestAsync(long reqId, JsonObject message, CancellationToken ct)
    {
        Stream stream = pipeStream ?? throw new InvalidOperationException("Hot reload pipe is not connected.");
        var tcs = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        pendingPipeReplies[reqId] = tcs;

        using var linked = CancellationTokenSource.CreateLinkedTokenSource(ct, cts.Token);
        linked.CancelAfter(TimeSpan.FromSeconds(10));
        await using CancellationTokenRegistration reg = linked.Token.Register(() =>
        {
            if (pendingPipeReplies.TryRemove(reqId, out TaskCompletionSource<JsonObject>? w))
                w.TrySetCanceled(linked.Token);
        });

        await pipeWriteLock.WaitAsync(linked.Token).ConfigureAwait(false);
        try
        {
            await HorizonBridgeProtocol.WriteFrameAsync(stream, message, linked.Token).ConfigureAwait(false);
        }
        catch
        {
            pendingPipeReplies.TryRemove(reqId, out _);
            throw;
        }
        finally
        {
            pipeWriteLock.Release();
        }

        return await tcs.Task.ConfigureAwait(false);
    }

    private void CancelPendingPipeReplies()
    {
        foreach (KeyValuePair<long, TaskCompletionSource<JsonObject>> pair in pendingPipeReplies)
        {
            if (pendingPipeReplies.TryRemove(pair.Key, out TaskCompletionSource<JsonObject>? waiter))
                waiter.TrySetCanceled();
        }
    }

    private static List<DotnetHotReloadDiagnostic> ParseDiagnostics(JsonObject reply)
    {
        var list = new List<DotnetHotReloadDiagnostic>();
        if (reply["diagnostics"] is not JsonArray arr)
            return list;

        for (int i = 0; i < arr.Count; i++)
        {
            if (arr[i] is not JsonObject d)
                continue;
            list.Add(new DotnetHotReloadDiagnostic(
                HorizonBridgeProtocol.TryGetString(d, "id") ?? string.Empty,
                HorizonBridgeProtocol.TryGetString(d, "message") ?? string.Empty,
                HorizonBridgeProtocol.TryGetString(d, "file") ?? string.Empty,
                HorizonBridgeProtocol.TryGetInt32(d, "line") ?? 1,
                HorizonBridgeProtocol.TryGetInt32(d, "column") ?? 1));
        }
        return list;
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0)
            return;

        CancelPendingPipeReplies();
        projectLoadedTcs.TrySetResult(false);
        List<ReloaderSlot> snapshotSlots;
        lock (slotsLock)
        {
            snapshotSlots = [.. slots];
            for (int i = 0; i < snapshotSlots.Count; i++)
                snapshotSlots[i].LoadedTcs.TrySetResult(false);
        }

        try { cts.Cancel(); } catch { }

        for (int i = 0; i < snapshotSlots.Count; i++)
        {
            Process? proc = ReloadShutdown(snapshotSlots[i]);
            if (proc is not null)
            {
                try
                {
                    if (!proc.HasExited && !proc.WaitForExit(350))
                        proc.Kill(entireProcessTree: true);
                }
                catch
                {
                }
                finally
                {
                    try { proc.Dispose(); } catch { }
                }
            }
            snapshotSlots[i].SidecarLock.Dispose();
        }

        try { pipeServerTask?.Wait(350); } catch { }
        pipeWriteLock.Dispose();
        editLock.Dispose();
        cts.Dispose();
    }

    private static Process? ReloadShutdown(ReloaderSlot slot)
    {
        Process? proc = slot.ReloaderProcess;
        slot.ReloaderProcess = null;
        if (proc is not null)
        {
            try
            {
                if (!proc.HasExited)
                {
                    proc.StandardInput.WriteLine("""{"type":"shutdown","requestId":0}""");
                    proc.StandardInput.Flush();
                }
            }
            catch
            {
            }
        }
        return proc;
    }
}
