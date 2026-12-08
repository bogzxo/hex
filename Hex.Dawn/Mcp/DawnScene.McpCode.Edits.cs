using System.Text;
using System.Text.Json.Nodes;

using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private IEnumerable<McpToolResult?> McpRename(JsonObject args)
    {
        string renamed = (args.String("new_name") ?? string.Empty).Trim();
        if (renamed.Length == 0)
        {
            yield return McpToolResult.Error("Say new_name.");
            yield break;
        }

        var box = new McpStepBox();
        foreach (var step in McpSteps(McpLocate(args), box)) yield return step;
        if (box.Value is McpToolResult located) { yield return located; yield break; }
        var all = (List<McpCodeAt>)box.Value!;
        int budget = HexAgentProfiles.BudgetFor(McpServer.CallingClient.Value, args.Integer("max_chars"));

        // The first declaration the server will rename, one in a copy it hasn't loaded gives no edits
        Func<string, bool>? allowed = HexLinkAllowed.EditorFileRule(args);
        if (allowed is not null && all.Any(at => !allowed(at.Path)))
        {
            yield return McpToolResult.Error("The rename reaches files outside the shared workspace.");
            yield break;
        }
        LanguageServer? server = null;
        McpToolResult? failure = null;
        List<McpCodeAt> tried = [];
        foreach (McpCodeAt at in all)
        {
            foreach (var step in McpSteps(McpServerFor(at.Path, "renameProvider", "a rename"), box)) yield return step;
            if (box.Value is McpToolResult noServer)
            {
                failure ??= noServer;
                continue;
            }
            server = (LanguageServer)box.Value!;
            tried.Add(at);

            foreach (var step in McpSteps(McpAwait(server.Rename(at.Path, at.Line, at.Column, renamed), "the rename"), box)) yield return step;
            if (box.Value is McpToolResult failed)
            {
                failure ??= failed;
                continue;
            }
            if (box.Value is not IReadOnlyDictionary<string, IReadOnlyList<LanguageServerEdit>> { Count: > 0 } edits || edits.Values.All(list => list.Count == 0))
                continue;

            if (allowed is not null && edits.Any(change => change.Value.Count > 0 && !allowed(change.Key)))
            {
                yield return McpToolResult.Error("The rename reaches files outside the shared workspace.");
                yield break;
            }
            Func<string, string> relative = McpRelative();
            string moved = at != all[0] ? $" ({all[0].Place(relative)} gave nothing to rename, {at.Place(relative)} did)" : string.Empty;
            if (!args.Flag("dry_run") && LinkClaimGuard(args, edits.Where(edit => edit.Value.Count > 0).Select(edit => edit.Key)) is { } blocked) { yield return blocked; yield break; }
            string said = McpApplyEdits(edits, args.Flag("dry_run"), $"{(args.Flag("dry_run") ? "Would rename" : "Renamed")} {at.Name} to {renamed}{moved}", budget);
            yield return said.StartsWith('!') ? McpToolResult.Error(said[1..]) : McpToolResult.Text(said);
            yield break;
        }

        yield return server is null && failure is not null ? failure
            : McpToolResult.Error(McpTriedAll($"{server?.Name ?? "The"}'s server wouldn't rename it", all[0].Name, tried.Count > 0 ? tried : [all[0]]) + " It's not something it can rename, or the project isn't loaded yet.");
    }

    /// <summary>
    /// A server's edits made, every file worked out before any is written and the ones written put back when one can't
    /// be, so it's all or nothing. A file open with unsaved changes is changed in the editor (one step to undo), any other
    /// on the disk with its line endings and byte order mark kept. What changed, a line a place, or ! and why not.
    /// </summary>
    private string McpApplyEdits(IReadOnlyDictionary<string, IReadOnlyList<LanguageServerEdit>> edits, bool dryRun, string title, int budget)
    {
        var made = new List<(string Path, HexDocument? Open, string Was, string Now, bool Bom)>();
        foreach (var (file, changes) in edits)
        {
            if (changes.Count == 0)
                continue;
            if (Context.Documents.Find(file) is { Modified: true } open)
            {
                string text = open.Editor.Text;
                made.Add((file, open, text, LanguageServer.Apply(text, changes), false));
                continue;
            }

            if (!File.Exists(file))
                return $"!{file} isn't there to change, nothing was changed.";
            try
            {
                var (raw, bom) = ReadKept(file);
                bool crlf = raw.Contains("\r\n", StringComparison.Ordinal);
                IReadOnlyList<LanguageServerEdit> fitted = crlf ? [.. changes.Select(edit => edit with { Text = edit.Text.Replace("\r\n", "\n").Replace("\n", "\r\n") })] : changes;
                made.Add((file, null, raw, LanguageServer.Apply(raw, fitted), bom));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                return $"!{file} couldn't be read, {e.Message}, nothing was changed.";
            }
        }

        Func<string, string> relative = McpRelative();
        int places = edits.Values.Sum(list => list.Count);
        var said = new HexBudget(budget);
        said.Line($"{title}, {Places(places)} in {(made.Count == 1 ? "one file" : $"{made.Count} files")}{(dryRun ? ", nothing changed yet" : string.Empty)}.");
        foreach (var (file, changes) in edits)
        {
            foreach (int line in changes.Select(edit => edit.Line).Distinct().Order())
                said.Line($"{relative(file)}:{line + 1}");
        }

        if (dryRun)
            return said.Finish("ask with a bigger max_chars");

        // Every file it's about to change, as it is, for the agent's changes to be reviewed against
        ObserveEditBaselines(made.Select(each => (each.Path, each.Was)));

        var written = new List<(string Path, string Was, bool Bom)>();
        foreach (var (file, open, was, now, bom) in made)
        {
            if (open is not null)
                continue;
            try
            {
                WriteKept(file, now, bom);
                written.Add((file, was, bom));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                foreach (var (back, text, hadBom) in written)
                {
                    try { WriteKept(back, text, hadBom); } catch (Exception again) when (again is IOException or UnauthorizedAccessException) { }
                }
                return $"!{file} couldn't be written, {e.Message}, the {written.Count} files written before it were put back.";
            }
        }

        foreach (var (file, open, _, now, _) in made)
        {
            if (open is not null)
                Context.Documents.Rewrite(open, now.Replace("\r\n", "\n"));
            else
                languages.AgentFileWritten(file);
        }

        if (made.Any(each => each.Open is not null))
            said.Line($"{made.Count(each => each.Open is not null)} of them were open with unsaved changes and were changed in the editor, not on the disk.");
        return said.Finish("ask with a bigger max_chars");
    }

    private IEnumerable<McpToolResult?> McpFix(JsonObject args)
    {
        string path = McpPath(args.String("path") ?? string.Empty);
        int line = Math.Max(1, args.Integer("line") ?? 1) - 1, endLine = Math.Max(line, (args.Integer("end_line") ?? line + 1) - 1);
        string? apply = args.String("apply");
        int budget = HexAgentProfiles.BudgetFor(McpServer.CallingClient.Value, args.Integer("max_chars"));

        var box = new McpStepBox();
        int heard = languages.AgentDiagnostics(path).Count;
        foreach (var step in McpSteps(McpServerFor(path, "codeActionProvider", "fixes"), box)) yield return step;
        if (box.Value is McpToolResult noServer) { yield return noServer; yield break; }
        var server = (LanguageServer)box.Value!;

        // Its fixes go by what it said is wrong, which a file just opened in it hasn't been told yet
        if (heard == 0)
        {
            long giveUp = System.Environment.TickCount64 + 8_000;
            while (languages.AgentDiagnostics(path).Count == 0 && System.Environment.TickCount64 < giveUp)
                yield return null;
        }

        string lastText = LineAt(path, endLine);
        foreach (var step in McpSteps(McpAwait(server.Actions(path, line, 0, endLine, lastText.Length), "its fixes"), box)) yield return step;
        if (box.Value is McpToolResult failed) { yield return failed; yield break; }
        List<LanguageServerAction> actions = [.. ((IReadOnlyList<LanguageServerAction>)box.Value!).OrderBy(action => action.Fixes ? 0 : 1)];

        IReadOnlyList<UICodeDiagnostic> wrong = languages.AgentDiagnostics(path).Found ?? [];
        Func<string, string> relative = McpRelative();
        if (apply is not { Length: > 0 })
        {
            var said = new HexBudget(budget);
            foreach (UICodeDiagnostic diagnostic in wrong.Where(each => each.Line >= line && each.Line <= endLine))
                said.Line($"{relative(path)}:{diagnostic.Line + 1}:{diagnostic.Column + 1} {(diagnostic.Hint ? "hint" : diagnostic.Warning ? "warning" : "error")} {diagnostic.Message}");
            said.Line(actions.Count == 0 ? $"{server.Name}'s server has no fixes for line {line + 1}{(endLine > line ? $" to {endLine + 1}" : string.Empty)}." : $"{actions.Count} fixes, apply one by its number or title.");
            for (int i = 0; i < actions.Count; i++)
                said.Line($"{i + 1}. {(actions[i].Fixes ? "fix" : "refactor")}: {actions[i].Title}{(actions[i].Edits.Count > 1 ? $" ({actions[i].Edits.Count} files)" : string.Empty)}");
            yield return McpToolResult.Text(said.Finish("ask with a bigger max_chars"));
            yield break;
        }

        LanguageServerAction? chosen = int.TryParse(apply, out int number) && number >= 1 && number <= actions.Count ? actions[number - 1]
            : actions.Find(action => action.Title.Equals(apply, StringComparison.OrdinalIgnoreCase)) ?? actions.Find(action => action.Title.StartsWith(apply, StringComparison.OrdinalIgnoreCase));
        if (chosen is null)
        {
            yield return McpToolResult.Error($"There's no fix {apply} for line {line + 1}, there are {actions.Count}: {string.Join("; ", actions.Take(8).Select((action, i) => $"{i + 1}. {action.Title}"))}.");
            yield break;
        }

        if (chosen.Resolve is { } resolve)
        {
            foreach (var step in McpSteps(McpAwait(resolve(), "what the fix does"), box)) yield return step;
            if (box.Value is not LanguageServerAction resolved) { yield return box.Value as McpToolResult ?? McpToolResult.Error("The fix couldn't be worked out."); yield break; }
            chosen = resolved;
        }

        string result = chosen.Edits.Count > 0 ? McpApplyEdits(chosen.Edits, false, $"Applied {chosen.Title}", budget) : $"{chosen.Title} is a command of the server's.";
        if (result.StartsWith('!'))
        {
            yield return McpToolResult.Error(result[1..]);
            yield break;
        }

        if (chosen.Command is { } command)
        {
            // What the command asks for comes back as edits the editor makes in the files it opens for them, unsaved
            Task running = server.Execute(command);
            long giveUp = System.Environment.TickCount64 + 20_000;
            while (!running.IsCompleted && System.Environment.TickCount64 < giveUp)
                yield return null;
            result += running.IsCompletedSuccessfully ? " Its command ran, any edits it made are in the editor, unsaved." : " Its command didn't finish.";
        }

        yield return McpToolResult.Text(result);
    }

    private IEnumerable<McpToolResult?> McpDiagnostics(JsonObject args)
    {
        List<string> paths = [.. (args.String("paths") ?? string.Empty).Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).Take(10).Select(McpPath)];
        if (paths.Count == 0)
        {
            yield return McpToolResult.Error("Say paths, the files to look at.");
            yield break;
        }

        bool errorsOnly = args.Flag("errors_only");
        int budget = HexAgentProfiles.BudgetFor(McpServer.CallingClient.Value, args.Integer("max_chars"));
        int waitSeconds = Math.Clamp(args.Integer("wait") ?? 60, 0, 120);
        long asked = System.Environment.TickCount64;

        var notes = new Dictionary<string, string>(PlatformPaths.Comparer);
        var before = new Dictionary<string, int>(PlatformPaths.Comparer);
        foreach (string path in paths)
        {
            before[path] = languages.AgentDiagnostics(path).Count;
            if (languages.AgentServer(path, start: true, out string? why) is not { } server)
                notes[path] = why ?? "no language server reads it";
            // A file whose text was just sent is asked about at once, where its server can be asked
            else if (server.IsReady && languages.AgentSentSince(path, asked))
                languages.AgentAskDiagnostics(path, server);
        }

        // Each file waited on until its server's said something of it, a file it already has said of no longer. A server
        // still starting is waited on first, up to the time a server's given to start, and wait counts from when it's up:
        // then a file it took while starting is sent it again at once (one may not look at it until it changes), and any
        // still unsaid of after a long while once more. Not oftener: each sending is a new version, and what the server
        // was about to say of the one before is thrown away as stale when it comes (csharp-ls takes longer than a few
        // seconds loading a solution, sent the file every 4 s it never answered at all)
        bool Waiting(string path) => !notes.ContainsKey(path) && languages.AgentDiagnostics(path).Count == 0;
        var startedCold = new HashSet<string>(paths.Where(path => !notes.ContainsKey(path) && languages.AgentServer(path, start: false, out _) is { IsReady: false }), PlatformPaths.Comparer);
        var readySince = new Dictionary<string, long>(PlatformPaths.Comparer);
        var nudged = new Dictionary<string, int>(PlatformPaths.Comparer);
        bool Due(string path, long now) => readySince.TryGetValue(path, out long since) ? now - since < waitSeconds * 1000L : now - asked < MCP_SERVER_START_MS;
        while (paths.Any(path => Waiting(path) && Due(path, System.Environment.TickCount64)))
        {
            foreach (string path in paths.Where(Waiting))
            {
                if (languages.AgentServer(path, start: false, out _) is not { IsReady: true })
                    continue;
                long now = System.Environment.TickCount64;
                if (!readySince.TryGetValue(path, out long since))
                    readySince[path] = since = now;
                int times = nudged.GetValueOrDefault(path);
                if (times == 0 && startedCold.Contains(path) || times <= (startedCold.Contains(path) ? 1 : 0) && now - since > MCP_DIAGNOSTICS_LATE_NUDGE_MS)
                {
                    nudged[path] = times + 1;
                    languages.AgentNudge(path);
                }
            }
            yield return null;
        }

        // One said of before whose text was sent again just now (it changed on the disk) is given a moment for what's said
        // of the latest text. One that hasn't changed isn't waited on: every call sat out the whole 1.5 s for a word that
        // was never coming, the file not having been sent
        long settle = System.Environment.TickCount64 + 1500;
        while (paths.Any(path => !notes.ContainsKey(path) && before[path] > 0 && languages.AgentSentSince(path, asked) && !languages.AgentSaidSince(path, asked))
            && System.Environment.TickCount64 < settle)
            yield return null;

        Func<string, string> relative = McpRelative();
        var said = new HexBudget(budget);
        int errors = 0, warnings = 0, notReady = 0;
        var lines = new List<string>();
        foreach (string path in paths)
        {
            var (count, found, server) = languages.AgentDiagnostics(path);
            if (notes.TryGetValue(path, out string? note))
            {
                lines.Add($"{relative(path)}: {note}");
                continue;
            }
            if (count == 0 || found is null)
            {
                notReady++;
                long waited = (System.Environment.TickCount64 - asked) / 1000;
                lines.Add(readySince.ContainsKey(path) || languages.AgentServer(path, start: false, out _) is { IsReady: true }
                    ? $"{relative(path)}: not ready, its server is up but said nothing of it in {waitSeconds} s (it may still be loading the project), ask again in a moment or with a bigger wait."
                    : $"{relative(path)}: not ready, its server is still starting ({waited} s), ask again in a moment.");
                continue;
            }

            List<UICodeDiagnostic> shown = [.. found.Where(each => !each.Hint && (!errorsOnly || !each.Warning)).OrderBy(each => each.Warning).ThenBy(each => each.Line)];
            errors += found.Count(each => !each.Warning);
            warnings += found.Count(each => each.Warning && !each.Hint);
            if (shown.Count == 0)
                lines.Add($"{relative(path)}: nothing wrong ({server}).");
            foreach (UICodeDiagnostic each in shown)
                lines.Add($"{relative(path)}:{each.Line + 1}:{each.Column + 1} {(each.Warning ? "warning" : "error")} {each.Message}");
        }

        said.Line(DiagnosticsTitle(errors, warnings, paths.Count, notReady, notes.Count));
        foreach (string line in lines)
            said.Line(line);
        yield return McpToolResult.Text(said.Finish("errors_only, or a bigger max_chars"));
    }

    /// <summary>
    /// hex_diagnostics's first line, the files whose server said nothing in time and those no server reads counted, so
    /// "0 errors" isn't read as all clear when one of them wasn't looked at.
    /// </summary>
    internal static string DiagnosticsTitle(int errors, int warnings, int files, int notReady, int unread)
    {
        string looked = notReady + unread == 0 ? string.Empty
            : $" ({string.Join(", ", new[] { notReady > 0 ? $"{notReady} {(notReady == 1 ? "file" : "files")} not ready" : null, unread > 0 ? $"{unread} no server reads" : null }.OfType<string>())}, not counted)";
        return $"{errors} errors and {warnings} warnings in {files} files{looked}, by their language servers.";
    }

    /// <summary>
    /// What a file's server says is wrong after it was changed, waited on a moment (a server that isn't running for it
    /// isn't started for this), the errors as lines to add to the answer of the change. Nulls while waiting, the text
    /// last, empty when there's nothing to say.
    /// </summary>
    private IEnumerable<string?> McpCheckAfter(string path, long edited)
    {
        // A server that isn't up yet is started for the next check rather than waited on now, the change has been made
        if (languages.AgentServer(path, start: true, out _) is not { } server || server.Failure is not null)
        {
            yield return string.Empty;
            yield break;
        }
        if (!server.IsReady)
        {
            yield return $"\nNo check yet, {server.Name}'s server is still starting (hex_diagnostics waits for it).";
            yield break;
        }

        // The first check a server's asked for waits longer, a server just up is still loading the project. What's waited
        // for is something it says after the edit was sent, not what it was saying of the text before
        float seconds = mcpChecked.Add(server) ? MCP_FIRST_CHECK_SECONDS : MCP_CHECK_SECONDS;
        long giveUp = System.Environment.TickCount64 + (long)(seconds * 1000);

        // A server that can be asked is, at once, rather than waited on until it publishes by itself (csharp-ls offers
        // it, whichever comes first is the answer)
        languages.AgentAskDiagnostics(path, server);
        while (!languages.AgentSaidSince(path, edited) && System.Environment.TickCount64 < giveUp)
            yield return null;

        // A server often says a file twice, at once as it's opened or changed (pyright with nothing) and again once it's
        // looked at it, the last of what comes in a moment is the one
        for (int heard = languages.AgentDiagnostics(path).Count; languages.AgentSaidSince(path, edited);)
        {
            long settle = System.Environment.TickCount64 + MCP_CHECK_SETTLE_MS;
            while (languages.AgentDiagnostics(path).Count == heard && System.Environment.TickCount64 < Math.Min(settle, giveUp + MCP_CHECK_SETTLE_MS))
                yield return null;
            if (languages.AgentDiagnostics(path).Count == heard)
                break;
            heard = languages.AgentDiagnostics(path).Count;
        }

        var (_, found, _) = languages.AgentDiagnostics(path);
        if (!languages.AgentSaidSince(path, edited) || found is null)
        {
            int before = found?.Count(each => !each.Warning) ?? -1;
            yield return $"\n{server.Name}: not checked yet, its server hadn't answered of the edit after {seconds:0} s (not the same as no errors{(before >= 0 ? $", before it there {(before == 1 ? "was 1 error" : $"were {before} errors")}" : string.Empty)}), hex_diagnostics asks again.";
            yield break;
        }

        List<UICodeDiagnostic> errors = [.. found.Where(each => !each.Warning).OrderBy(each => each.Line)];
        int warnings = found.Count(each => each.Warning && !each.Hint);
        if (errors.Count == 0)
        {
            yield return $"\n{server.Name}: clean, no errors after the edit{(warnings > 0 ? $", {warnings} warnings" : string.Empty)}.";
            yield break;
        }

        string relative = McpRelative()(path);
        var said = new StringBuilder($"\n{server.Name}: {(errors.Count == 1 ? "1 error" : $"{errors.Count} errors")}{(warnings > 0 ? $", {warnings} warnings" : string.Empty)} in it now.");
        foreach (UICodeDiagnostic each in errors.Take(10))
            said.Append($"\n{relative}:{each.Line + 1}:{each.Column + 1} {HexBudget.Cut(each.Message.ReplaceLineEndings(" "), width: 200)}");
        if (errors.Count > 10)
            said.Append($"\n... {errors.Count - 10} more, hex_diagnostics lists them.");
        yield return said.ToString();
    }

    /// <summary>
    /// Lines first to last taken out of a file, the blank lines either side of them made one run as long as the longer
    /// of the two was, so the spacing between the neighbours stays as it was (two blank lines between Python's functions,
    /// not four).
    /// </summary>
    internal static string[] WithoutLines(string[] lines, int first, int last)
    {
        static bool Blank(string line) => line.Trim().Length == 0;
        int above = 0, below = 0;
        while (first - above - 1 >= 0 && Blank(lines[first - above - 1]))
            above++;
        while (last + below + 1 < lines.Length && Blank(lines[last + below + 1]))
            below++;

        // At the end of the file the blank lines before it go too (the file still ends with its line break), at the top
        // the ones after it
        if (last + below + 1 >= lines.Length)
            return [.. lines.Take(first - above), .. lines.Length > 0 && lines[^1].Length == 0 && first - above > 0 ? [string.Empty] : Array.Empty<string>()];
        int skip = first - above == 0 ? below : Math.Min(above, below);
        return [.. lines.Take(first), .. lines.Skip(last + 1 + skip)];
    }

    private IEnumerable<McpToolResult?> McpEditSymbol(JsonObject args)
    {
        string symbol = args.String("symbol") ?? string.Empty;
        string replacement = (args.String("new_text") ?? string.Empty).Replace("\r\n", "\n");
        bool withComments = args.Flag("with_comments");

        var box = new McpStepBox();
        HexCodeIndex index = Harness;
        string? wrong = null;
        string? asked = args.String("path");
        Task<HexLocated?> finding = Task.Run(() => index.Locate(symbol, asked, out wrong));
        while (!finding.IsCompleted)
            yield return null;
        if (finding.IsFaulted || finding.Result is not { } found)
        {
            yield return McpToolResult.Error(wrong ?? $"{symbol} couldn't be found, {finding.Exception?.InnerException?.Message}");
            yield break;
        }

        string path = found.File.Path;
        if (HexLinkAllowed.EditorFileRule(args) is { } allowed && !allowed(path))
        {
            yield return McpToolResult.Error("The declaration is outside the shared workspace.");
            yield break;
        }
        if (LinkClaimGuard(args, [path]) is { } blocked) { yield return blocked; yield break; }
        HexDocument? candidate = Context.Documents.Find(path);
        bool hasLive = HasLinkLiveDoc(candidate);
        HexDocument? open = candidate is { Modified: true } || hasLive ? candidate : null;
        string raw;
        bool bom = false;
        if (open is not null)
            raw = open.Editor.Text;
        else
        {
            try
            {
                (raw, bom) = ReadKept(path);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                raw = string.Empty;
                wrong = e.Message;
            }
            if (wrong is not null)
            {
                yield return McpToolResult.Error($"{path} couldn't be read, {wrong}");
                yield break;
            }
        }

        // Found again in the text as it is this moment, the editor's for a file with unsaved changes
        bool crlf = raw.Contains("\r\n", StringComparison.Ordinal);
        string[] lines = raw.Replace("\r\n", "\n").Split('\n');
        HexLocated here = HexCodeIndex.LocateIn(new HexIndexedFile(path, found.File.Relative, raw.Length, 0, lines), found.Symbol, found.Others);
        int first = withComments ? here.First : here.Line, last = here.Last;
        if (last < first || last >= lines.Length)
        {
            yield return McpToolResult.Error($"Where {symbol} ends in {found.File.Relative} couldn't be told, hex_edit it instead.");
            yield break;
        }

        string[] put = replacement.Length == 0 ? [] : replacement.TrimEnd('\n').Split('\n');
        string[] changed = put.Length == 0 ? WithoutLines(lines, first, last) : [.. lines.Take(first), .. put, .. lines.Skip(last + 1)];
        string text = string.Join('\n', changed);
        string done = $"{(put.Length == 0 ? "Deleted" : "Replaced")} {here.Symbol.Kind} {here.Symbol.Full}, {found.File.Relative}:{first + 1}-{last + 1} ({last - first + 1} lines, now {put.Length}).{(here.AlsoSaid.Length > 0 ? $" {here.AlsoSaid}" : string.Empty)}";
        if (hasLive)
        {
            foreach (var step in LinkLiveAgentWrite(args, candidate!, raw, text, done))
                yield return step;
            yield break;
        }
        if (open is not null)
        {
            Context.Documents.Rewrite(open, text);
            done += " It had unsaved changes, so it was changed in the editor, not on the disk.";
        }
        else
        {
            try
            {
                WriteKept(path, crlf ? text.Replace("\n", "\r\n") : text, bom);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                wrong = e.Message;
            }
            if (wrong is not null)
            {
                yield return McpToolResult.Error($"{path} couldn't be written, {wrong}");
                yield break;
            }
            languages.AgentFileWritten(path);
        }

        foreach (McpToolResult? step in McpThenCheck(args, path, done))
            yield return step;
    }
}
