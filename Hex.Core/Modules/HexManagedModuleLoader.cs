using System.Collections.Concurrent;
using System.Diagnostics;
using System.Diagnostics.CodeAnalysis;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.Loader;

using Horizon.Logging;

namespace Hex.Core.Modules;

/// <summary>Result of loading a single module during startup or on-demand activation.</summary>
public sealed record HexModuleLoadResult(
    string Id,
    bool Loaded,
    bool FromDisk,
    string? Version,
    double ElapsedMs,
    string? Error = null);

/// <summary>
/// Dynamically loads enabled managed <c>Hex.Module.*</c> libraries from <c>modules/&lt;id&gt;/</c> (or user-writable
/// <c>&lt;DataDir&gt;/modules/&lt;id&gt;/&lt;version&gt;/</c>) using an isolated <see cref="AssemblyLoadContext"/> and
/// <see cref="AssemblyDependencyResolver"/> per module. Disabled modules never touch disk or load any assembly.
/// Falls back cleanly to static registration in NativeAOT or static-linked builds while still respecting
/// <see cref="HexModules.IsEnabled"/>.
/// </summary>
public static class HexManagedModuleLoader
{
    private static readonly ConcurrentDictionary<string, ModuleLoadContext> Contexts = new(StringComparer.OrdinalIgnoreCase);
    private static readonly ConcurrentDictionary<string, HexModuleLoadResult> Results = new(StringComparer.OrdinalIgnoreCase);
    private static readonly Lock LoadGate = new();

    /// <summary>
    /// Whether this process can dynamically load managed module assemblies from disk.
    /// <c>PublishAot=true</c> sets <see cref="RuntimeFeature.IsDynamicCodeSupported"/> to <c>false</c> in
    /// <c>Hex.runtimeconfig.json</c> even for JIT builds; checking <c>typeof(object).Assembly.Location</c>
    /// accurately distinguishes a JIT host from a true NativeAOT binary (where assembly locations are empty).
    /// </summary>
    [UnconditionalSuppressMessage("SingleFile", "IL3000",
        Justification = "Intentionally checks whether Assembly.Location is empty to distinguish NativeAOT/single-file from JIT.")]
    private static bool CanLoadManagedModules =>
        RuntimeFeature.IsDynamicCodeSupported || !string.IsNullOrEmpty(typeof(object).Assembly.Location);

    /// <summary>Snapshot of all module load outcomes recorded in this process.</summary>
    public static IReadOnlyDictionary<string, HexModuleLoadResult> LoadedResults => Results;

    /// <summary>Whether the named module has been loaded and registered in this process.</summary>
    public static bool IsLoaded(string id) =>
        Results.TryGetValue(id, out HexModuleLoadResult? result) && result.Loaded;

    /// <summary>
    /// Discovers installed modules from <paramref name="appDir"/> and <paramref name="dataDir"/>, then loads and
    /// registers only enabled modules in topological dependency order. If a module has no on-disk managed package
    /// (or the runtime does not support dynamic assembly loading, such as NativeAOT), invokes
    /// <paramref name="staticFallback"/> if provided.
    /// </summary>
    public static IReadOnlyList<HexModuleLoadResult> LoadEnabledModules(
        string appDir,
        string? dataDir = null,
        Func<string, bool>? staticFallback = null,
        IEnumerable<string>? onlyIds = null)
    {
        var totalWatch = Stopwatch.StartNew();
        IReadOnlyList<HexDiscoveredModule> discovered = HexModuleDiscovery.Discover(appDir, dataDir);
        var byId = new Dictionary<string, HexDiscoveredModule>(StringComparer.OrdinalIgnoreCase);
        foreach (HexDiscoveredModule item in discovered)
            byId[item.Id] = item;

        HashSet<string>? filter = onlyIds is null ? null : new HashSet<string>(onlyIds, StringComparer.OrdinalIgnoreCase);

        // Determine candidate module IDs in topological order (built-ins first, then any extra discovered manifests).
        var orderedIds = new List<string>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (HexModuleDescriptor desc in HexModuleCatalog.Graph.TopologicalOrder)
        {
            if (filter is not null && !filter.Contains(desc.Id))
                continue;
            if (seen.Add(desc.Id))
                orderedIds.Add(desc.Id);
        }
        foreach (HexDiscoveredModule extra in discovered)
        {
            if (filter is not null && !filter.Contains(extra.Id))
                continue;
            if (seen.Add(extra.Id))
                orderedIds.Add(extra.Id);
        }

        int loadedCount = 0;
        var outcomes = new List<HexModuleLoadResult>(orderedIds.Count);

        foreach (string id in orderedIds)
        {
            if (!HexModules.IsEnabled(id))
                continue;

            if (IsLoaded(id))
            {
                loadedCount++;
                outcomes.Add(Results[id]);
                continue;
            }

            HexModuleLoadResult outcome;
            if (CanLoadManagedModules
                && byId.TryGetValue(id, out HexDiscoveredModule? package)
                && package.Manifest.Kind == HexModuleKind.Managed
                && package.EntryAssemblyPath is { Length: > 0 } asmPath
                && File.Exists(asmPath))
            {
                outcome = LoadFromManifest(package);
                if (!outcome.Loaded && staticFallback is not null)
                    outcome = TryStaticFallback(id, package.Version, staticFallback, outcome.Error);
            }
            else if (staticFallback is not null)
            {
                string? ver = byId.TryGetValue(id, out HexDiscoveredModule? pkg) ? pkg.Version : null;
                outcome = TryStaticFallback(id, ver, staticFallback, null);
            }
            else
            {
                continue;
            }

            Results[id] = outcome;
            outcomes.Add(outcome);
            if (outcome.Loaded)
                loadedCount++;
        }

        totalWatch.Stop();
        Log.Info($"[Modules] loaded {loadedCount}/{orderedIds.Count} in {totalWatch.Elapsed.TotalMilliseconds:F1} ms");
        return outcomes;
    }

    /// <summary>Loads a single enabled managed module directly from its discovered manifest.</summary>
    public static HexModuleLoadResult LoadFromManifest(HexDiscoveredModule module)
    {
        ArgumentNullException.ThrowIfNull(module);
        if (!HexModules.IsEnabled(module.Id))
            return new HexModuleLoadResult(module.Id, false, false, module.Version, 0, "Module is disabled.");

        if (!module.Manifest.IsHostAbiCompatible())
        {
            string msg = $"Module '{module.Id}' requires hostAbi '{module.Manifest.HostAbi}', incompatible with '{HexModuleManifest.CURRENT_HOST_ABI}'.";
            Log.Warning($"[Modules] {msg}");
            return new HexModuleLoadResult(module.Id, false, false, module.Version, 0, msg);
        }

        if (!CanLoadManagedModules)
            return new HexModuleLoadResult(module.Id, false, false, module.Version, 0, "Dynamic assembly loading is unavailable in NativeAOT.");

        string? entryPath = module.EntryAssemblyPath;
        if (string.IsNullOrWhiteSpace(entryPath) || !File.Exists(entryPath))
            return new HexModuleLoadResult(module.Id, false, false, module.Version, 0, $"Entry assembly missing: '{entryPath}'.");

        lock (LoadGate)
        {
            if (Results.TryGetValue(module.Id, out HexModuleLoadResult? existing) && existing.Loaded)
                return existing;

            var sw = Stopwatch.StartNew();
            try
            {
                LoadAndRegisterDynamic(module, entryPath);
                sw.Stop();
                var result = new HexModuleLoadResult(module.Id, true, true, module.Version, sw.Elapsed.TotalMilliseconds);
                Results[module.Id] = result;
                Log.Info($"[Modules] loaded '{module.Id}' v{module.Version} from '{module.ModuleDirectory}' in {result.ElapsedMs:F1} ms");
                return result;
            }
            catch (Exception ex) when (ex is not OutOfMemoryException)
            {
                sw.Stop();
                Log.Warning($"[Modules] failed to load '{module.Id}' from '{entryPath}': {ex.Message}");
                return new HexModuleLoadResult(module.Id, false, false, module.Version, sw.Elapsed.TotalMilliseconds, ex.Message);
            }
        }
    }

    private static HexModuleLoadResult TryStaticFallback(string id, string? version, Func<string, bool> staticFallback, string? priorError)
    {
        var sw = Stopwatch.StartNew();
        try
        {
            bool registered = staticFallback(id);
            sw.Stop();
            if (registered)
            {
                Log.Info($"[Modules] registered '{id}' (static) in {sw.Elapsed.TotalMilliseconds:F1} ms");
                return new HexModuleLoadResult(id, true, false, version, sw.Elapsed.TotalMilliseconds);
            }
            return new HexModuleLoadResult(id, false, false, version, sw.Elapsed.TotalMilliseconds, priorError ?? "No static fallback registered.");
        }
        catch (Exception ex) when (ex is not OutOfMemoryException)
        {
            sw.Stop();
            Log.Warning($"[Modules] static registration failed for '{id}': {ex.Message}");
            return new HexModuleLoadResult(id, false, false, version, sw.Elapsed.TotalMilliseconds, ex.Message);
        }
    }

    [UnconditionalSuppressMessage("Trimming", "IL2026",
        Justification = "Dynamic module loading is guarded by RuntimeFeature.IsDynamicCodeSupported and skipped in NativeAOT builds.")]
    [UnconditionalSuppressMessage("Trimming", "IL2072",
        Justification = "Dynamic module entry types are instantiated only in JIT/modular builds.")]
    [UnconditionalSuppressMessage("Trimming", "IL2075",
        Justification = "Dynamic module entry types are invoked only in JIT/modular builds.")]
    [UnconditionalSuppressMessage("AOT", "IL3050",
        Justification = "Dynamic module loading is guarded by RuntimeFeature.IsDynamicCodeSupported and skipped in NativeAOT builds.")]
    private static void LoadAndRegisterDynamic(HexDiscoveredModule module, string entryPath)
    {
        var context = Contexts.GetOrAdd(module.Id, _ => new ModuleLoadContext(module.Id, entryPath));
        Assembly assembly = context.LoadFromAssemblyPath(Path.GetFullPath(entryPath));

        Type? entryType = null;
        if (!string.IsNullOrWhiteSpace(module.Manifest.EntryType))
            entryType = assembly.GetType(module.Manifest.EntryType, throwOnError: false, ignoreCase: false);

        if (entryType is null)
        {
            foreach (Type candidate in assembly.GetExportedTypes())
            {
                if (!candidate.IsAbstract && !candidate.IsInterface && typeof(IHexModuleEntry).IsAssignableFrom(candidate))
                {
                    entryType = candidate;
                    break;
                }
            }
        }

        if (entryType is null)
            throw new InvalidOperationException($"No IHexModuleEntry implementation found in '{entryPath}'.");

        if (typeof(IHexModuleEntry).IsAssignableFrom(entryType))
        {
            var entry = (IHexModuleEntry)(Activator.CreateInstance(entryType)
                ?? throw new InvalidOperationException($"Could not instantiate '{entryType.FullName}'."));
            entry.Register();
            return;
        }

        MethodInfo? register = entryType.GetMethod("Register", BindingFlags.Public | BindingFlags.Static, Type.EmptyTypes);
        if (register is null)
            throw new InvalidOperationException($"Type '{entryType.FullName}' does not implement IHexModuleEntry or public static Register().");
        register.Invoke(null, null);
    }

    /// <summary>
    /// Isolated per-module <see cref="AssemblyLoadContext"/> backed by <see cref="AssemblyDependencyResolver"/>.
    /// Host and engine assemblies resolve through <see cref="AssemblyLoadContext.Default"/> so shared interfaces
    /// keep exact type identity while module-private dependencies stay isolated.
    /// </summary>
    private sealed class ModuleLoadContext(string moduleId, string entryAssemblyPath)
        : AssemblyLoadContext($"Hex.Module.{moduleId}", isCollectible: false)
    {
        private readonly AssemblyDependencyResolver resolver = new(Path.GetFullPath(entryAssemblyPath));

        [UnconditionalSuppressMessage("Trimming", "IL2026",
            Justification = "ModuleLoadContext is only instantiated when RuntimeFeature.IsDynamicCodeSupported is true.")]
        protected override Assembly? Load(AssemblyName assemblyName)
        {
            if (assemblyName.Name is not { Length: > 0 } name)
                return null;

            // Keep host/engine/shared contract assemblies unified in the Default ALC.
            if (IsSharedHostAssembly(name))
                return null;

            // If the Default ALC already has this assembly loaded, reuse it to preserve type identity.
            foreach (Assembly loaded in Default.Assemblies)
            {
                if (string.Equals(loaded.GetName().Name, name, StringComparison.OrdinalIgnoreCase))
                    return loaded;
            }

            string? path = resolver.ResolveAssemblyToPath(assemblyName);
            return path is not null ? LoadFromAssemblyPath(path) : null;
        }

        protected override nint LoadUnmanagedDll(string unmanagedDllName)
        {
            string? path = resolver.ResolveUnmanagedDllToPath(unmanagedDllName);
            return path is not null ? LoadUnmanagedDllFromPath(path) : nint.Zero;
        }

        private static bool IsSharedHostAssembly(string name) =>
            name.Equals("Hex", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Platform", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Core", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Shell", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Dawn", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Dusk", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Installation", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Photos", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Hex.Prediction.Runtime", StringComparison.OrdinalIgnoreCase)
            || name.Equals("Horizon", StringComparison.OrdinalIgnoreCase)
            || name.StartsWith("Horizon.", StringComparison.OrdinalIgnoreCase);
    }
}
