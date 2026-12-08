using System.Diagnostics;

namespace Hex.Dawn;

internal enum HexDebugProcessKind
{
    Other,
    DotNet,
    Horizon
}

// Start time prevents a process picker entry from silently attaching to a reused PID.
internal sealed record HexDebugProcess(int Id, string Name, DateTime Started, HexDebugProcessKind Kind = HexDebugProcessKind.Other, bool InWorkspace = false)
{
    public string Label
    {
        get
        {
            List<string>? tags = null;
            if (Kind == HexDebugProcessKind.Horizon) (tags ??= []).Add("Horizon");
            else if (Kind == HexDebugProcessKind.DotNet) (tags ??= []).Add(".NET");
            if (InWorkspace) (tags ??= []).Add("Workspace");
            return tags is null ? $"{Name} ({Id})" : $"{Name} ({Id}) [{string.Join(", ", tags)}]";
        }
    }

    public static HexDebugProcess? Find(int id, IReadOnlyList<string>? workspaceRoots = null)
    {
        if (id <= 0 || id == Environment.ProcessId) return null;
        try
        {
            using var process = Process.GetProcessById(id);
            return FromProcess(process, workspaceRoots);
        }
        catch (Exception) { return null; } // Exited, inaccessible, or protected by the OS.
    }

    public bool IsCurrent() => Find(Id) is {} current && current.Started == Started;

    public static IReadOnlyList<HexDebugProcess> List(IReadOnlyList<string>? workspaceRoots = null)
    {
        var found = new List<HexDebugProcess>();
        foreach (var process in Process.GetProcesses())
        {
            using (process)
            {
                try
                {
                    if (process.Id != Environment.ProcessId && FromProcess(process, workspaceRoots) is { } entry)
                        found.Add(entry);
                }
                catch (Exception) { } // One inaccessible process must not hide the rest.
            }
        }
        return found
            .OrderByDescending(process => process.InWorkspace && process.Kind != HexDebugProcessKind.Other)
            .ThenByDescending(process => process.Kind == HexDebugProcessKind.Horizon)
            .ThenByDescending(process => process.Kind == HexDebugProcessKind.DotNet)
            .ThenByDescending(process => process.InWorkspace)
            .ThenBy(process => process.Name, StringComparer.OrdinalIgnoreCase)
            .ThenBy(process => process.Id)
            .ToArray();
    }

    private static HexDebugProcess? FromProcess(Process process, IReadOnlyList<string>? workspaceRoots)
    {
        if (process.HasExited) return null;
        string name = process.ProcessName;
        DateTime started = process.StartTime.ToUniversalTime();
        var (kind, inWorkspace) = Classify(process, name, workspaceRoots);
        return new(process.Id, name, started, kind, inWorkspace);
    }

    private static (HexDebugProcessKind Kind, bool InWorkspace) Classify(Process process, string name, IReadOnlyList<string>? workspaceRoots)
    {
        string? mainModulePath = null;
        try { mainModulePath = process.MainModule?.FileName; }
        catch (Exception) { }

        bool inWorkspace = mainModulePath is not null && workspaceRoots is not null
            && workspaceRoots.Any(root => PlatformPaths.IsUnder(mainModulePath, root));
        bool isHorizon = name.Contains("Horizon", StringComparison.OrdinalIgnoreCase);
        bool isDotNet = string.Equals(name, "dotnet", StringComparison.OrdinalIgnoreCase);

        if (mainModulePath is not null)
        {
            string? folder = Path.GetDirectoryName(mainModulePath);
            if (!isHorizon && folder is not null && File.Exists(Path.Combine(folder, "Horizon.dll")))
                isHorizon = true;
            if (!isDotNet && !isHorizon)
            {
                isDotNet = File.Exists(Path.ChangeExtension(mainModulePath, ".runtimeconfig.json"))
                    || File.Exists(Path.ChangeExtension(mainModulePath, ".deps.json"));
            }
        }

        HexDebugProcessKind kind = isHorizon ? HexDebugProcessKind.Horizon : isDotNet ? HexDebugProcessKind.DotNet : HexDebugProcessKind.Other;
        return (kind, inWorkspace);
    }
}
