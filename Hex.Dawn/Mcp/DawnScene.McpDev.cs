using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;

namespace Hex.Dawn;

// Hex working on itself, for a debug build run out of its own source. An agent in the Agents panel changes Hex's code,
// builds it into the folder this Hex runs from, tests it and restarts into what it built, carrying on in the new Hex
// with every chat as it was, so the next change is made with the last one already working. No harness outside Hex is
// needed for any of it. A Hex that's running can't have its files written over, but Windows lets them be renamed, so
// the build renames whatever is locked out of the way first and puts it back when the build fails. Only in a debug
// build, a release one has none of it.
internal sealed partial class DawnScene
{
#if DEBUG
    // What a file renamed out of the build's way ends with, and the variable the new Hex finds the chats it's handed in
    internal const string DEV_ASIDE = ".hexold", DEV_RESUME = "HEX_DEV_RESUME";

    // How long the old Hex waits after saying it's restarting, so the agent has its answer written down before it goes
    private const float DEV_RESTART_DELAY = 2.0f;

    // The restart waiting to happen and when, set off the editor's thread by the tool
    private volatile string? devRestartWith;
    private float devRestartIn = -1.0f;
    private bool devResumed;

    // Whether a build has gone through since this Hex started, what there is to restart into. Its files can be older than
    // this Hex when nothing changed, the build copies them back as they were
    private static volatile bool devBuilt;

    // Whether the build that's running has been kept as the good one yet, once a run, before its first build
    private static volatile bool devKept;

    // How long the Hex that came up from a restart runs before it says it's whole, and where it says so
    private const float DEV_HEALTHY_AFTER = 5.0f;
    private string? devHealthy;
    private float devHealthyIn = -1.0f;
    private string? devResumeFile;

    // The log of a build that crashed coming up, for the agent that made it, when this Hex is the one put back
    private string? devCrash;

    private IEnumerable<HexMcpTool> DevTools()
    {
        if (HexSourceRoot() is null)
            return [];

        return
        [
            new(new McpTool("hex_dev_build", "Rebuild Hex itself (Hex development only)",
                "Rebuild Hex itself (Hex development only), NOT a build of your project or game: use the shell or hex_run_task for that. It builds Hex from the source this Hex was built from, into the folder it runs from, so hex_dev_restart starts the new build. Debug builds of Hex only. Locked build files, including those held by MCP bridges, proxies and the dev guard, are moved aside first and put back if the build fails, so a failed build leaves this Hex and its next start as they were. Says the errors and compiler warnings, file:line, when there are any.",
                McpSchema.Object([
                    ("project", McpSchema.String("Optional .csproj path (relative to Hex source root or absolute). Defaults to Hex/Hex.csproj.")),
                    ("configuration", McpSchema.OneOf("Build configuration, Debug by default.", "Debug", "Release")),
                    ("no_restore", McpSchema.Flag("Pass --no-restore for faster incremental builds when packages have not changed."))])),
                null, RunAway: (args, cancel) => DevBuild(args.String("project"), args.String("configuration"), args.Flag("no_restore"), cancel)),
            new(new McpTool("hex_dev_test", "Test Hex",
                "Run Hex's unit tests (Hex.Tests by default, or another test project), all of them or those a filter picks, and say how many passed and which failed with why. hex_selftest runs the in-editor self tests in a Hex of its own, the newest build once hex_dev_build has made one.",
                McpSchema.Object([
                    ("filter", McpSchema.String("A dotnet test filter, \"FullyQualifiedName~Agent\" for the agent tests, all of them when left out.")),
                    ("project", McpSchema.String("Optional test .csproj path (relative to Hex source root or absolute). Defaults to Hex.Tests/Hex.Tests.csproj.")),
                    ("no_build", McpSchema.Flag("Pass --no-build --no-restore to run against the already-built test binary.")),
                    ("format", McpSchema.OneOf("Output format, text by default or json for structuredContent.", "text", "json"))])),
                null, RunAway: (args, cancel) => DevTest(args.String("filter"), args.String("project"), args.Flag("no_build"), string.Equals(args.String("format"), "json", StringComparison.OrdinalIgnoreCase), cancel)),
            new(new McpTool("hex_dev_restart", "Restart into the new build",
                "Restart Hex into the build hex_dev_build made. Every chat of the Agents panel goes over to the new Hex as it was, and yours goes on there in the same session with the note as its next message, so write down in it what you were doing and what's next. Refuses if other agent chats are still running unless force is true. Your turn ends here, call nothing after it.",
                McpSchema.Object([
                    ("note", McpSchema.String("What to carry on with in the new build, complete in itself.")),
                    ("force", McpSchema.Flag("Stop any other running agent chats and restart anyway. False by default."))])),
                // Hex restarting into its own build carries on the chat that asked, so it has to know which that was
                DevRestart, TakesCaller: true)
        ];
    }

    /// <summary>The folder Hex's source is in when this Hex was built from it, the one with Hex/Hex.csproj, null otherwise.</summary>
    private static string? HexSourceRoot()
    {
        for (DirectoryInfo? at = new(Hex.Core.HexHost.ProgramFolder); at is not null; at = at.Parent)
        {
            if (File.Exists(Path.Combine(at.FullName, "Hex", "Hex.csproj")) && File.Exists(Path.Combine(at.FullName, "Hex.Tests", "Hex.Tests.csproj")))
                return at.FullName;
        }

        return null;
    }

    private static async Task<McpToolResult> DevBuild(string? projectArg, string? configArg, bool noRestore, CancellationToken cancel)
    {
        string root = HexSourceRoot()!;
        string defaultProject = Path.Combine(root, "Hex", "Hex.csproj");
        string projectPath = string.IsNullOrWhiteSpace(projectArg)
            ? defaultProject
            : Path.IsPathRooted(projectArg) ? projectArg : Path.GetFullPath(Path.Combine(root, projectArg));
        if (!File.Exists(projectPath))
            return McpToolResult.Error($"Project file not found: {projectPath}");

        string config = string.Equals(configArg, "Release", StringComparison.OrdinalIgnoreCase) ? "Release" : "Debug";
        bool isHexDebug = PlatformPaths.Same(projectPath, defaultProject) && config == "Debug";

        // The build that's running works, it's kept beside it before anything is built over it, for the guard to put back
        // if what's built doesn't come up
        if (isHexDebug && !devKept)
        {
            Hex.Core.HexDevBuilds.Mirror(Hex.Core.HexHost.ProgramFolder, Hex.Core.HexDevBuilds.GoodFolder(Hex.Core.HexHost.ProgramFolder));
            devKept = true;
        }

        List<(string From, string Aside)> moved = isHexDebug ? MoveLockedAside(Hex.Core.HexHost.ProgramFolder) : [];
        var watch = Stopwatch.StartNew();
        McpServer.Current.Value?.SendProgress(1, 3, $"Building {ShortPath(projectPath, root)} ({config})...");
        List<string> buildArgs = ["build", projectPath, "-c", config, "-nologo", "-v", "q", "-clp:NoSummary"];
        if (noRestore)
            buildArgs.Add("--no-restore");
        (int code, string output) = await DevRun("dotnet", buildArgs, root, cancel);
        McpServer.Current.Value?.SendProgress(2, 3, "Build finished, checking diagnostics...");
        string[] allLines = output.Split('\n');
        string[] errors = [.. allLines.Select(line => line.Trim()).Where(line => line.Contains(": error ", StringComparison.Ordinal)).Distinct()];
        string[] warningLines = [.. allLines.Select(line => line.Trim()).Where(line => line.Contains(": warning ", StringComparison.Ordinal)).Distinct()];

        if (code != 0 || errors.Length > 0)
        {
            if (moved.Count > 0)
                PutBack(moved);
            var said = new StringBuilder($"The build failed in {watch.Elapsed.TotalSeconds:0}s{(isHexDebug ? ", this Hex and its files are as they were" : string.Empty)}.\n");
            foreach (string error in errors.Take(40))
                said.Append(ShortPath(error, root)).Append('\n');
            if (errors.Length == 0)
                said.Append(output.Length > 4000 ? output[^4000..] : output);
            return McpToolResult.Error(said.ToString().TrimEnd());
        }

        int synced = 0;
        if (isHexDebug)
        {
            // The extensions this Hex has installed brought up to their source, so a change to Claude Code's or Codex's comes
            // with the build as Hex's own code does
            string installed = Path.Combine(Hex.Core.HexHost.ProgramFolder, "extensions");
            if (Directory.Exists(installed))
            {
                foreach (string extension in Directory.EnumerateDirectories(installed))
                {
                    string from = Path.Combine(root, "hex-extensions", Path.GetFileName(extension));
                    if (!Directory.Exists(from))
                        continue;
                    foreach (string file in Directory.EnumerateFiles(from, "*", SearchOption.AllDirectories))
                    {
                        string to = Path.Combine(extension, Path.GetRelativePath(from, file));
                        if (File.Exists(to) && File.ReadAllBytes(to).AsSpan().SequenceEqual(File.ReadAllBytes(file)))
                            continue;
                        Directory.CreateDirectory(Path.GetDirectoryName(to)!);
                        File.Copy(file, to, overwrite: true);
                        synced++;
                    }
                }
            }

            devBuilt = true;
        }

        var summary = new StringBuilder();
        if (isHexDebug)
            summary.Append($"Built in {watch.Elapsed.TotalSeconds:0}s, {warningLines.Length} warnings, {moved.Count} files of the running Hex moved aside, {synced} extension files brought up to their source. hex_dev_test and hex_selftest test it, hex_dev_restart starts it.");
        else
            summary.Append($"Built {ShortPath(projectPath, root)} ({config}) in {watch.Elapsed.TotalSeconds:0}s, {warningLines.Length} warnings.");

        if (warningLines.Length > 0)
        {
            summary.Append('\n');
            foreach (string warning in warningLines.Take(30))
                summary.Append(ShortPath(warning, root)).Append('\n');
            if (warningLines.Length > 30)
                summary.Append($"... and {warningLines.Length - 30} more warnings.");
        }
        McpServer.Current.Value?.SendProgress(3, 3, $"Built in {watch.Elapsed.TotalSeconds:0}s ({warningLines.Length} warnings)");
        return McpToolResult.Text(summary.ToString().TrimEnd());
    }

    private static async Task<McpToolResult> DevTest(string? filter, string? projectArg, bool noBuild, bool jsonFormat, CancellationToken cancel)
    {
        string root = HexSourceRoot()!;
        string projectPath = string.IsNullOrWhiteSpace(projectArg)
            ? Path.Combine(root, "Hex.Tests", "Hex.Tests.csproj")
            : Path.IsPathRooted(projectArg) ? projectArg : Path.GetFullPath(Path.Combine(root, projectArg));
        if (!File.Exists(projectPath))
            return McpToolResult.Error($"Test project not found: {projectPath}");

        McpServer.Current.Value?.SendProgress(0, 2, $"Running tests in {ShortPath(projectPath, root)}...");
        List<string> arguments = ["test", projectPath, "-nologo", "-v", "q"];
        if (noBuild)
            arguments.AddRange(["--no-build", "--no-restore"]);
        if (!string.IsNullOrWhiteSpace(filter))
            arguments.AddRange(["--filter", filter]);

        (int code, string output) = await DevRun("dotnet", arguments, root, cancel);
        McpServer.Current.Value?.SendProgress(2, 2, code == 0 ? "Tests passed" : "Tests finished with failures");
        return FormatDevTestOutput(code, output, root, jsonFormat);
    }

    internal static McpToolResult FormatDevTestOutput(int code, string output, string root, bool jsonFormat = false)
    {
        string[] lines = output.Split('\n');
        string? total = lines.LastOrDefault(line => line.Contains("Passed!", StringComparison.Ordinal) || line.Contains("Failed!", StringComparison.Ordinal))?.Trim();
        var said = new StringBuilder(total ?? (code == 0 ? "The tests passed." : "The tests didn't run."));
        said.Append('\n');
        var failures = new JsonArray();

        // Each failing test (both VSTest "Failed ..." and xUnit "[FAIL]" lines) and the assertion lines under it
        int reported = 0;
        for (int i = 0; i < lines.Length && reported < 40; i++)
        {
            string trimmed = lines[i].Trim();
            if (trimmed.StartsWith("Failed ", StringComparison.Ordinal) || trimmed.EndsWith("[FAIL]", StringComparison.Ordinal))
            {
                said.Append(trimmed).Append('\n');
                reported++;
                var details = new List<string>();
                for (int j = i + 1; j < Math.Min(lines.Length, i + 7); j++)
                {
                    string next = lines[j].Trim();
                    if (next.Contains("Error Message", StringComparison.Ordinal)
                        || next.Contains("Assert", StringComparison.Ordinal)
                        || next.Contains("Expected:", StringComparison.Ordinal)
                        || next.Contains("Actual:", StringComparison.Ordinal)
                        || next.Contains("Exception", StringComparison.Ordinal))
                    {
                        said.Append("  ").Append(next).Append('\n');
                        details.Add(next);
                    }
                }
                failures.Add((JsonNode)new JsonObject
                {
                    ["test"] = trimmed,
                    ["details"] = string.Join('\n', details)
                });
            }
            else if (trimmed.Contains(": error ", StringComparison.Ordinal))
            {
                string errLine = ShortPath(trimmed, root);
                said.Append(errLine).Append('\n');
                failures.Add((JsonNode)new JsonObject { ["compile_error"] = errLine });
                reported++;
            }
        }

        string text = said.ToString().TrimEnd();
        if (jsonFormat)
        {
            var structured = new JsonObject
            {
                ["passed"] = code == 0,
                ["exit_code"] = code,
                ["summary"] = total ?? string.Empty,
                ["failures"] = failures
            };
            return code == 0
                ? McpToolResult.Text(structured.ToJsonString(), structured)
                : McpToolResult.Error(structured.ToJsonString(), structured);
        }
        return code == 0 ? McpToolResult.Text(text) : McpToolResult.Error(text);
    }

    internal static string? CheckRestartSafety((int Id, string Name)[] runningOthers, bool force)
    {
        if (force || runningOthers.Length == 0)
            return null;
        string list = string.Join(", ", runningOthers.Select(each => $"#{each.Id} \"{each.Name}\""));
        return $"Refusing hex_dev_restart while {runningOthers.Length} other agent chat{(runningOthers.Length == 1 ? string.Empty : "s")} {(runningOthers.Length == 1 ? "is" : "are")} still running: {list}. Wait with hex_agent_wait first, or pass force: true to stop them and restart.";
    }

    private IEnumerable<McpToolResult?> DevRestart(JsonObject args)
    {
        string exe = Path.Combine(Hex.Core.HexHost.ProgramFolder, OperatingSystem.IsWindows() ? "Hex.exe" : "Hex");
        if (!devBuilt || !File.Exists(exe))
        {
            yield return McpToolResult.Error("There's no new build to restart into, hex_dev_build makes one.");
            yield break;
        }

        int? callerId = CallerOf(args);
        if (agentic is not null && CheckRestartSafety(agentic.RunningOtherChats(callerId), args.Flag("force")) is { } blocked)
        {
            yield return McpToolResult.Error(blocked);
            yield break;
        }

        // This call is the one thing still going in the chat that asked, it's done as far as the new Hex is concerned
        if (callerId is { } caller && ChatById(caller) is { } asking
            && asking.Entries.LastOrDefault(entry => entry.Kind == HexAgentEntryKind.Tool && entry.State == HexAgentToolState.Running && (entry.ToolName ?? string.Empty).EndsWith("hex_dev_restart", StringComparison.Ordinal)) is { ToolId: { } id })
            asking.ToolDone(id, true, "Restarted into the new build.");

        // Every chat written down for the new Hex, and the one that asked carried on there with its note
        var resume = new JsonObject
        {
            ["face"] = Face.ToString(),
            ["caller"] = callerId,
            ["note"] = args.String("note") ?? string.Empty
        };
        agentic?.WriteDevResumeState(resume, callerId);
        string file = Path.Combine(Path.GetTempPath(), $"hex-dev-resume-{System.Environment.ProcessId}.json");
        File.WriteAllText(file, resume.ToJsonString());
        devRestartWith = file;
        yield return McpToolResult.Text("Restarting into the new build. Your chat goes on there in this session with your note, end your turn now.");
    }

    /// <summary>The restart once its moment comes, the new build started on the same folder with the chats, and this Hex closed.</summary>
    private void UpdateDevRestart(float dt)
    {
        if (!devResumed)
        {
            devResumed = true;
            ResumeFromDev();
            CleanAside(Hex.Core.HexHost.ProgramFolder);
        }

        // Up from a restart with its chats back and a few seconds run, the guard is told it came up whole, and the chats
        // it was handed are let go
        if (devHealthy is { } healthy && (devHealthyIn -= dt) <= 0.0f)
        {
            devHealthy = null;
            try
            {
                File.WriteAllText(healthy, System.Environment.ProcessId.ToString(System.Globalization.CultureInfo.InvariantCulture));
                if (devResumeFile is { } handed)
                    File.Delete(handed);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }

        if (devRestartWith is not { } file)
            return;

        if (devRestartIn < 0.0f)
            devRestartIn = DEV_RESTART_DELAY;
        if ((devRestartIn -= dt) > 0.0f)
            return;

        // Every run killed outright with all it started, not asked to stop: asked, an agent took its time and this Hex had
        // gone before it did, and one whose turn had ended while its process went on wasn't asked at all. Both worked on
        // beside the one the new Hex started, two agents in one worktree
        devRestartWith = null;
        agentic?.StopAllRunsForRestart();

        // The new build started by a guard running from the good one, which puts the good one back and starts it again if
        // the new one doesn't come up. Without a good one kept, the new build is started as it is
        string bin = Path.TrimEndingDirectorySeparator(Hex.Core.HexHost.ProgramFolder);
        string good = Hex.Core.HexDevBuilds.GoodFolder(bin);
        string guard = Path.Combine(good, OperatingSystem.IsWindows() ? "Hex.exe" : "Hex");
        bool guarded = File.Exists(guard);
        var start = new ProcessStartInfo(guarded ? guard : Path.Combine(bin, OperatingSystem.IsWindows() ? "Hex.exe" : "Hex"))
        {
            UseShellExecute = false,
            WorkingDirectory = guarded ? good : bin,
            CreateNoWindow = guarded
        };
        if (guarded)
        {
            foreach (string argument in (string[])["--dev-guard", "--bin", bin, "--good", good, "--resume", file])
                start.ArgumentList.Add(argument);
        }
        else
        {
            start.ArgumentList.Add("--window");
            start.Environment[DEV_RESUME] = file;
        }

        if (mcpHost is not null)
            start.ArgumentList.Add("--mcp");
        if (explorer.workspace.Folders.FirstOrDefault() is { } folder)
        {
            start.ArgumentList.Add("--folder");
            start.ArgumentList.Add(folder);
        }
        Process.Start(start);

        // Closed as asked to, nothing to confirm, what isn't saved kept as backups for the new Hex to bring back
        closeConfirmed = true;
        Engine.WindowManager.Close();
    }

    /// <summary>The chats a Hex that restarted into this build handed over, put back, and the one that asked carried on.</summary>
    private void ResumeFromDev()
    {
        if (System.Environment.GetEnvironmentVariable(DEV_RESUME) is not { Length: > 0 } file || !File.Exists(file))
            return;
        System.Environment.SetEnvironmentVariable(DEV_RESUME, null);

        // The chats are let go once this build says it's whole, the good one needs them again if it doesn't. A build put
        // back after one crashed is told so, and where the crash is written down
        devResumeFile = file;
        devCrash = System.Environment.GetEnvironmentVariable("HEX_DEV_CRASH") is { Length: > 0 } crash ? crash : null;
        if (System.Environment.GetEnvironmentVariable("HEX_DEV_HEALTHY") is { Length: > 0 } healthy)
        {
            devHealthy = healthy;
            devHealthyIn = DEV_HEALTHY_AFTER;
        }
        else if (devCrash is not null)
            devHealthy = null;

        // Taken, and gone from what this Hex hands down, or the next build and every agent started from here inherited
        // them, and a build that came up whole was told it had crashed
        System.Environment.SetEnvironmentVariable("HEX_DEV_CRASH", null);
        System.Environment.SetEnvironmentVariable("HEX_DEV_HEALTHY", null);

        JsonObject? resume;
        try
        {
            resume = JsonNode.Parse(File.ReadAllText(file)) as JsonObject;
            if (devHealthy is null)
                File.Delete(file);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Text.Json.JsonException)
        {
            Say($"the chats of the last build couldn't be read, {e.Message}", error: true);
            return;
        }

        // With Agentic off there's nowhere for the chats to go back to and no agent to carry on, the build is up and that's all
        if (resume is null || !AgenticEnabled)
            return;

        agentic?.ReadDevResumeState(resume, devCarryOn);
        if (Enum.TryParse(resume["face"]?.GetValue<string>(), out Hex.Shell.HexFace face))
            ShowFace(face);

        // The agent that restarted carries on, in the session it was in, once its extension is up
        if (resume["caller"]?.GetValue<int>() is { } caller && ChatById(caller) is { } going)
            devContinue = (going, resume["note"]?.GetValue<string>() ?? string.Empty, 30.0f);
        devCarryOnWait = 30.0f;
    }

    // The chats that were at work when the last build restarted, carried on as their agent systems come up
    private readonly List<HexAgentChat> devCarryOn = [];
    private float devCarryOnWait;

    /// <summary>Each chat that was working when Hex restarted started again in its session, told why it stopped.</summary>
    private void UpdateDevCarryOn(float dt)
    {
        if (devCarryOn.Count == 0)
            return;

        devCarryOnWait -= dt;
        for (int i = devCarryOn.Count - 1; i >= 0; i--)
        {
            HexAgentChat chat = devCarryOn[i];
            string told = $"[Hex restarted into a new build, {HexAbout.Label}, while you were working, which stopped you and everything you had running. You're in the same session: check what was left half done (builds, test runs) and carry on from where you were.]";
            bool waiting = false;
            if (agentic?.TryCarryOnDevChat(chat, told, Said("dev.carried_on"), out waiting) == true || !waiting)
            {
                devCarryOn.RemoveAt(i);
                continue;
            }

            if (devCarryOnWait <= 0.0f)
            {
                devCarryOn.RemoveAt(i);
                chat.Error(Said("dev.no_agent", ("agent", chat.Agent)));
            }
        }
    }

    // The end of what a crashed build printed, its own lines rather than the engine's chatter, and every line of a crash
    private static string DevCrashTail(string log)
    {
        try
        {
            // The guard still has it open, writing what this Hex prints after it, so it's read beside that writer
            using var stream = new FileStream(log, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            using var reader = new StreamReader(stream);
            string[] lines = [.. reader.ReadToEnd().Split('\n').Select(line => line.TrimEnd('\r')).Where(line => !line.StartsWith("[Info]", StringComparison.Ordinal))];
            return string.Join('\n', lines.TakeLast(60));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return $"(the log couldn't be read, {e.Message})";
        }
    }

    // The chat to carry on once its agent system is there, what it's told and how long it's waited for
    private (HexAgentChat Chat, string Note, float Wait)? devContinue;

    /// <summary>The agent that restarted Hex started again in the new build, as soon as its extension has said how.</summary>
    private void UpdateDevContinue(float dt)
    {
        UpdateDevCarryOn(dt);
        if (devContinue is not { } going)
            return;

        string told = devCrash is { } crash
            ? $"[The build you made crashed as Hex started it, so Hex put back the build before it and started that again, you're in it now, in the same session. Everything the new build printed is in {crash}, its end is below. Find why it crashed and fix it, then hex_dev_build and hex_dev_restart again.]\n\n```\n{DevCrashTail(crash)}\n```"
            : $"[Hex restarted into the build you made, {HexAbout.Label}. You're in the same session, carry on.]";
        told += going.Note.Length > 0 ? $"\n\n{(devCrash is null ? string.Empty : "What you meant to carry on with in it\n")}{going.Note}" : string.Empty;
        if (agentic?.TryCarryOnDevChat(going.Chat, told, Said("dev.continued"), out _) == true)
        {
            devContinue = null;
            return;
        }

        devContinue = (going.Chat, going.Note, going.Wait - dt);
        if (devContinue.Value.Wait <= 0.0f)
        {
            devContinue = null;
            going.Chat.Error(Said("dev.no_agent", ("agent", going.Chat.Agent)));
        }
    }

    /// <summary>
    /// Every file of the build in a folder that's in use moved aside out of a build's way, a running program's own files
    /// can't be written over but can be renamed. Hex's state (data, settings and the like) is left alone: other builds
    /// run from agents' scratch in data, and their files aren't this build's to move. Says what was moved where, to be put back.
    /// </summary>
    internal static List<(string From, string Aside)> MoveLockedAside(string folder, bool? everyImage = null)
    {
        var moved = new List<(string, string)>();
        // Previous builds can still be mapped by Hex or its helpers, even across multiple builds in the same process.
        string suffix = "." + Guid.NewGuid().ToString("N") + DEV_ASIDE;
        // Off Windows nothing says a file is in use, and writing over a mapped image kills the process, so every image is renamed
        bool images = everyImage ?? !OperatingSystem.IsWindows();
        foreach (string file in Hex.Core.HexDevBuilds.BuildFiles(folder))
        {
            if (file.EndsWith(DEV_ASIDE, StringComparison.OrdinalIgnoreCase) || (images ? !Hex.Core.HexDevBuilds.IsImage(file) : !IsLocked(file)))
                continue;

            string aside = file + suffix;
            try
            {
                File.Move(file, aside);
                moved.Add((file, aside));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }

        return moved;
    }

    /// <summary>What was moved aside put back, whatever a failed build wrote in its place taken away.</summary>
    internal static void PutBack(List<(string From, string Aside)> moved)
    {
        foreach (var (from, aside) in moved)
        {
            try
            {
                File.Move(aside, from, overwrite: true);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
    }

    /// <summary>The files of the build an earlier Hex moved aside, gone once nothing has them open.</summary>
    internal static void CleanAside(string folder)
    {
        try
        {
            foreach (string file in Hex.Core.HexDevBuilds.BuildFiles(folder, "*" + DEV_ASIDE))
            {
                try
                {
                    File.Delete(file);
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    private static bool IsLocked(string file)
    {
        try
        {
            using var stream = new FileStream(file, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
            return false;
        }
        catch (IOException)
        {
            return true;
        }
        catch (UnauthorizedAccessException)
        {
            // An image another process has mapped, an agent's MCP bridge started from this folder, says access denied
            // rather than in use. It can't be written over either, so it's moved aside the same way
            return true;
        }
    }

    // A program run to its end off the editor's thread, what it printed and its exit code
    private static async Task<(int Code, string Output)> DevRun(string program, IEnumerable<string> arguments, string folder, CancellationToken cancel)
    {
        var start = new ProcessStartInfo(program) { WorkingDirectory = folder, RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true };
        foreach (string argument in arguments)
            start.ArgumentList.Add(argument);

        using Process process = Process.Start(start)!;
        Task<string> output = process.StandardOutput.ReadToEndAsync(cancel);
        Task<string> error = process.StandardError.ReadToEndAsync(cancel);
        try
        {
            await process.WaitForExitAsync(cancel);
        }
        catch (OperationCanceledException)
        {
            process.Kill(entireProcessTree: true);
            throw;
        }

        return (process.ExitCode, (await output) + (await error));
    }

    // A compiler's line with the source folder taken off its paths
    private static string ShortPath(string line, string root) =>
        line.Replace(root + Path.DirectorySeparatorChar, string.Empty, StringComparison.OrdinalIgnoreCase);
#else
    // A release build has none of it
    private static IEnumerable<HexMcpTool> DevTools() => [];

    private static void UpdateDevRestart(float dt) { }

    private static void UpdateDevContinue(float dt) { }
#endif
}
