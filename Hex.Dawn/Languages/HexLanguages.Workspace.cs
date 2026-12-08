using System.Text.Json.Nodes;

using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexLanguages
{
    /// <summary>C#'s analyzers switch by its dotted path in csharp-ls's settings.</summary>
    internal const string CSHARP_ANALYZERS = "csharp.analyzersEnabled";

    /// <summary>
    /// Once, C#'s analyzersEnabled kept as true put back to the catalog's, which is off now: true was the catalog's own
    /// until then, kept only by switching it off and on again. A false the user chose stays, and so does a true chosen
    /// after this. True when the settings changed and want saving.
    /// </summary>
    internal static bool MoveOldAnalyzersDefault(HexSettings settings)
    {
        if (settings.CSharpAnalyzersMoved)
            return false;

        settings.CSharpAnalyzersMoved = true;
        if (settings.ServerSettings.GetValueOrDefault("csharp") is { } told && told["csharp"] is JsonObject section
            && section["analyzersEnabled"] is JsonValue kept && kept.TryGetValue(out bool on) && on)
        {
            section.Remove("analyzersEnabled");
            if (section.Count == 0)
                told.Remove("csharp");
            if (told.Count == 0)
                settings.ServerSettings.Remove("csharp");
        }
        return true;
    }

    /// <summary>A folder going in the trash, the servers started in it stopped first, their files let go of.</summary>
    private void StopServersUnder(string folder)
    {
        List<HexDocument>? affected = null;
        foreach (var (document, server) in linters)
        {
            if (PlatformPaths.IsUnder(server.RootDirectory, folder))
                (affected ??= []).Add(document);
        }
        if (affected is not null)
        {
            for (int i = 0; i < affected.Count; i++)
                StopLinting(affected[i]);
        }
        LanguageServers.StopUnder(folder).Wait(TimeSpan.FromSeconds(6));
    }

    /// <summary>
    /// The folder a file's server runs in, which is where it looks for projects: the workspace's folder the file is in,
    /// otherwise the nearest folder over it with a project of its server's (a .csproj, a .sln, what its reload names),
    /// otherwise the file's own folder. A file outside the workspace got the workspace's server, which knew nothing of it.
    /// </summary>
    private string ServerRootFor(string path)
    {
        string full = Path.GetFullPath(path);
        string? inWorkspace = null;
        foreach (string workspaceFolder in context.Workspace.Folders)
        {
            if (PlatformPaths.IsUnder(full, workspaceFolder) && (inWorkspace is null || workspaceFolder.Length > inWorkspace.Length))
                inWorkspace = workspaceFolder;
        }
        if (inWorkspace is not null)
            return inWorkspace;

        string folder = Path.GetDirectoryName(full) ?? System.Environment.CurrentDirectory;

        // The file's own extension worked out once, not again for every extension of every server
        string own = Path.GetExtension(CodeLanguages.WithoutBackupSuffix(full));
        if (serverEntries.Find(entry => entry.Extensions.Any(extension => extension.Equals(own, StringComparison.OrdinalIgnoreCase))) is { Reload.Length: > 0 } server)
        {
            for (string? above = folder; above is not null; above = Path.GetDirectoryName(above))
            {
                try
                {
                    if (Directory.EnumerateFiles(above).Any(server.ReloadsFor))
                        return above;
                }
                catch (Exception)
                {
                    // A folder that can't be read has no project as far as this goes
                }
            }
        }

        return folder;
    }

    internal void WorkspaceChanged()
    {
        EditWorkspaceChanged();

        // Each file's folder worked out once, it walks up the disk looking for a project
        List<(HexDocument Document, LanguageServer Server)>? moved = null;
        foreach (var (document, server) in linters)
        {
            if (document.Path is not { } path)
                continue;
            string root = ServerRootFor(path);
            if (!PlatformPaths.Same(server.RootDirectory, root)
                || !PlatformPaths.Comparer.Equals(lintSolutions.GetValueOrDefault(document), SolutionFor(document, root)))
                (moved ??= []).Add((document, server));
        }
        if (moved is null)
            return;

        for (int i = 0; i < moved.Count; i++)
        {
            HexDocument document = moved[i].Document;
            StopLinting(document);
            context.Documents.DiagnosticsChanged(document);
        }
        for (int i = 0; i < moved.Count; i++)
            StartLinting(moved[i].Document); // Sends the current unsaved buffer, never a disk reload.

        var stopped = new HashSet<LanguageServer>();
        for (int i = 0; i < moved.Count; i++)
        {
            LanguageServer old = moved[i].Server;
            if (stopped.Add(old) && !linters.ContainsValue(old))
                _ = LanguageServers.Stop(old);
        }
        context.Workspace.Rewatch();
    }

    private string? SolutionFor(HexDocument document, string root)
    {
        if (document.Path is not { } path || LanguageServers.RegistrationFor(ServerPathFor(document, path)) is not { } entry
            || !entry.Arguments.Any(argument => argument.Contains("{solution}", StringComparison.Ordinal)))
            return null;
        return SolutionFor(root);
    }

    private string? SolutionFor(string root)
    {
        string? selected = context.Workspace.Solution;
        return selected is not null && PlatformPaths.Same(Path.GetDirectoryName(selected)!, root)
            ? selected : LanguageServers.SolutionIn(root);
    }

    /// <summary>The servers language_servers.hor names, in its order.</summary>
    internal IReadOnlyList<HexServerEntry> ServerEntries
    {
        get
        {
            if (!serversRead)
                ReadLanguageServers();
            return serverEntries;
        }
    }

    /// <summary>
    /// Helper method to read which servers there are, once, from the file next to the editor, with the ones added in the
    /// settings among them (HexLanguages.Added).
    /// </summary>
    private void ReadLanguageServers()
    {
        serversRead = true;
        if (File.Exists(LANGUAGE_SERVERS))
        {
            try
            {
                fileEntries = HexServerCatalog.Read(File.ReadAllText(LANGUAGE_SERVERS));
            }
            catch (Exception e)
            {
                Console.WriteLine($"[Hex] {LANGUAGE_SERVERS} wasn't read, {e.Message}");
            }
        }

        serverEntries = Merged();
        foreach (HexServerEntry entry in serverEntries)
            RegisterServer(entry);
    }

    /// <summary>What a server is started with, where the settings say it is, or the file's command. One added in the settings is where it was added.</summary>
    private string CommandOf(HexServerEntry entry) =>
        !IsAdded(entry) && settings.ServerPaths.TryGetValue(entry.Name, out string? at) && at.Length > 0 ? at : entry.Command;

    // Helper method to say which files a server is for and how it is started, which stops the one that was running (done
    // when the task is, off the editor's thread)
    private Task RegisterServer(HexServerEntry entry) =>
        // Its settings with the user's own laid over them (HexLanguages.Setup)
        LanguageServers.Register(entry.Name, CommandOf(entry), entry.Arguments, entry.LanguageId, entry.Extensions, SettingsOf(entry), entry.InitializationOptions, entry.LanguageIds, entry.PullDiagnostics);

    /// <summary>
    /// Stops a server, its files let go of. It starts again with the next file of its that is opened, or with
    /// <see cref="RestartServer"/>. Before it is updated, a program that is running can't be written over.
    /// </summary>
    private Task StopServer(HexServerEntry entry)
    {
        List<HexDocument>? affected = null;
        foreach (var (document, server) in linters)
        {
            if (server.Name == entry.Name)
                (affected ??= []).Add(document);
        }
        if (affected is not null)
        {
            for (int i = 0; i < affected.Count; i++)
                StopLinting(affected[i]);
        }

        return RegisterServer(entry);
    }

    /// <summary>
    /// A server started again with where it is now, after that changed or it was installed or updated, and every open
    /// file of its opened in it, the ones there was no server for before as well.
    /// </summary>
    private void RestartServer(HexServerEntry entry)
    {
        // What the server said goes with it, the errors of a server that hadn't its packages stayed under the code until
        // the new one said something of the same file
        List<HexDocument>? said = null;
        foreach (var (document, server) in linters)
        {
            if (server.Name == entry.Name && lintFound.ContainsKey(document))
                (said ??= []).Add(document);
        }
        StopServer(entry);
        if (said is not null)
        {
            for (int i = 0; i < said.Count; i++)
                context.Documents.DiagnosticsChanged(said[i]);
        }

        foreach (HexDocument of in context.Documents.All.ToList())
        {
            if (of.Path is { } path && !linters.ContainsKey(of)
                && entry.Extensions.Any(extension => extension.Equals(Path.GetExtension(ServerPathFor(of, path)), StringComparison.OrdinalIgnoreCase)))
                StartLinting(of);
        }
    }

    /// <summary>What changed on the disk where the servers run, said to every server, which goes by it for what isn't open in it.</summary>
    private void ServerFilesChanged(IReadOnlyList<(string Path, LanguageServerFileChange Change)> changes)
    {
        IReadOnlyList<LanguageServer> servers = LanguageServers.Running;
        for (int i = 0; i < servers.Count; i++)
        {
            LanguageServer server = servers[i];
            if (server.Failure is null && ServerFiles(server, changes) is { Count: > 0 } its)
            {
                server.FilesChanged(its);
                if (HasProjectFile(its))
                    WarmAgainAfter(server);
            }
        }

        // A project of a server's that reads them only as it starts, the server started again a moment after. And one that
        // stopped for want of a project (csharp-ls on a lone .cs) started once a project's made where it ran: it had gone,
        // so nothing of its was "running" to start again and it stayed stopped until Hex did
        for (int i = 0; i < serverEntries.Count; i++)
        {
            HexServerEntry entry = serverEntries[i];
            if (ShouldReload(entry, changes, servers))
                reloadIn[entry] = RELOAD_DELAY;
        }
    }

    private static bool HasProjectFile(List<(string Path, LanguageServerFileChange Change)> changes)
    {
        for (int i = 0; i < changes.Count; i++)
        {
            if (IsProjectFile(changes[i].Path))
                return true;
        }
        return false;
    }

    private static bool ShouldReload(HexServerEntry entry, IReadOnlyList<(string Path, LanguageServerFileChange Change)> changes, IReadOnlyList<LanguageServer> servers)
    {
        for (int i = 0; i < changes.Count; i++)
        {
            var (path, change) = changes[i];
            bool reloads = entry.ReloadsFor(path);
            bool needs = change != LanguageServerFileChange.Deleted && entry.NeedsFor(path);
            if (!reloads && !needs)
                continue;

            for (int j = 0; j < servers.Count; j++)
            {
                LanguageServer server = servers[j];
                if (server.Name != entry.Name)
                    continue;
                bool matchesState = (reloads && server.Failure is null) || (needs && server.Failure is not null);
                if (matchesState && ReloadsServer(server, path))
                    return true;
            }
        }
        return false;
    }

    /// <summary>
    /// The changes a server is told of, none in a hidden folder (.git, .hexbase's copies of the repositories) nor for C#
    /// in a build's output, and of the rest those it asked to watch (LanguageServer.Watches). Outside its folder too, a
    /// solution of Hex's has the engine's projects beside it. csharp-ls adds a .cs made anywhere under a project's folder
    /// to that project, so the agents' scratch files in Hex's data folder (hex/Hex/bin/...) became part of Hex.csproj.
    /// Nor anything in another repository's working copy, a git worktree beside the clones (hexwt-*, horizonwt-*) that
    /// isn't a dot folder: csharp-ls loads the whole solution again for any project file it's told of, and an agent
    /// building in its worktree had the editor's solution loaded again every restore.
    /// </summary>
    internal static List<(string Path, LanguageServerFileChange Change)> ServerFiles(LanguageServer server, IReadOnlyList<(string Path, LanguageServerFileChange Change)> changes)
    {
        string root = Path.GetFullPath(server.RootDirectory).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        bool dotnet = server.LanguageId == "csharp";
        var its = new List<(string Path, LanguageServerFileChange Change)>();
        Dictionary<string, bool>? copies = null;
        for (int i = 0; i < changes.Count; i++)
        {
            var change = changes[i];
            string full = Path.GetFullPath(change.Path);
            if (!InSkippedFolder(Path.GetRelativePath(root, full), dotnet) && server.Watches(full, change.Change)
                && !InRepositoryCopy(root, full, copies ??= new Dictionary<string, bool>(PlatformPaths.Comparer)))
                its.Add(change);
        }
        return its;
    }

    /// <summary>A project file, which has csharp-ls load its solution again, a solution or what every project imports.</summary>
    internal static bool IsProjectFile(string path) =>
        Path.GetExtension(path).ToLowerInvariant() is ".csproj" or ".fsproj" or ".vbproj" or ".sln" or ".slnx" or ".props" or ".targets";

    /// <summary>
    /// Whether a file is in the working copy of another repository than the server's, a worktree or a dot folder with a
    /// .git of its own (HexSearch.IsRepositoryCopy), going up its folders to the first that's a repository or holds the
    /// server's folder. A repository of its own beside it (the engine cloned next to Hex) and a submodule are the
    /// server's to hear of, its solution has their projects in it. What each folder was is kept in <paramref name="seen"/>
    /// for the rest of the changes said together, a build writes hundreds in a few folders.
    /// </summary>
    internal static bool InRepositoryCopy(string root, string full, Dictionary<string, bool> seen)
    {
        var walked = new List<string>();
        bool copy = false;
        for (string? folder = Path.GetDirectoryName(full); folder is not null && Path.GetDirectoryName(folder) is not null; folder = Path.GetDirectoryName(folder))
        {
            if (seen.TryGetValue(folder, out bool known))
            {
                copy = known;
                break;
            }
            walked.Add(folder);

            // The server's own folder or one above it, the copy isn't another's
            if (PlatformPaths.IsUnder(root, folder))
                break;

            string git = Path.Combine(folder, ".git");
            bool gitFolder = Directory.Exists(git), gitFile = !gitFolder && File.Exists(git);
            if (gitFolder || gitFile)
            {
                copy = Hex.Core.HexSearch.IsRepositoryCopy(folder);
                break;
            }
        }

        foreach (string folder in walked)
            seen[folder] = copy;
        return copy;
    }

    // Helper method to say whether a path from a server's folder goes through a hidden folder, or bin or obj for .NET
    private static bool InSkippedFolder(ReadOnlySpan<char> relative, bool buildOutput)
    {
        while (true)
        {
            int sep = relative.IndexOfAny(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
            if (sep < 0)
                return false;

            ReadOnlySpan<char> part = relative[..sep];
            if ((part.Length > 1 && part[0] == '.' && !part.Equals("..", StringComparison.Ordinal))
                || (buildOutput && (part.Equals("bin", StringComparison.OrdinalIgnoreCase) || part.Equals("obj", StringComparison.OrdinalIgnoreCase))))
                return true;

            relative = relative[(sep + 1)..];
        }
    }

    /// <summary>
    /// Whether a project file that changed is one of a server's, in the folder it runs in and not in a build's output or
    /// a hidden folder. Any restore anywhere in the workspace (a copy of the repositories in .hexbase building its self
    /// tests) started csharp-ls again, and the engine's solution takes it half a minute to load, completing nothing meanwhile.
    /// </summary>
    internal static bool ReloadsServer(LanguageServer server, string changed)
    {
        string root = Path.GetFullPath(server.RootDirectory).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        string full = Path.GetFullPath(changed);
        if (!PlatformPaths.IsUnder(full, root) || InRepositoryCopy(root, full, new Dictionary<string, bool>(PlatformPaths.Comparer)))
            return false;

        // The folders it's in, the file's own name (.editorconfig) left out. A build's or a restore's own folders aren't a
        // project changing: csharp-ls 0.29 restores a project itself as it loads it, the restore wrote obj's assets and
        // props, Hex started it again for them a moment later, and the completion it was working on never came back
        return !InSkippedFolder(Path.GetRelativePath(root, full), buildOutput: true);
    }
}
