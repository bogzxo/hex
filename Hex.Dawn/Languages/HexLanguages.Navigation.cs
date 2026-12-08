using Horizon.UI.Scripting;

namespace Hex.Dawn;

// Going about the code of another language through its server, VS Code's way. What a name is as the pointer rests on it,
// what a call takes as it's typed, F12 to where a name is declared, Shift+F12 everywhere it's used, F2 to rename it
// everywhere, Shift+Alt+F to format the file and Ctrl+. for the fixes the server has. Each asks the server off the
// editor's thread and does what it says when the answer is in (a hover and a signature are asked for again by the
// editor once they're there). A file whose server can't do one of these is left to what Hex does by itself.
internal sealed partial class HexLanguages
{
    // Answers on their way, each with what to do once it's in, done on the editor's thread
    private readonly List<(Task Task, Action Then)> answers = [];

    /// <summary>Something to do with a server's answer once it's in, on the editor's thread. Nothing for one that failed.</summary>
    private void When<T>(Task<T> asked, Action<T> then)
    {
        asked.ContinueWith(_ => context.Wake(), TaskScheduler.Default);
        answers.Add((asked, () =>
        {
            if (asked.IsCompletedSuccessfully)
                then(asked.Result);
        }
        ));
    }

    /// <summary>
    /// Something to do with a server's answer once it's in, on the editor's thread, with <paramref name="fallback"/> for
    /// one that failed or was cancelled. What fourteen asks wrote as a ContinueWith of their own, a task more each.
    /// </summary>
    private void When<T>(Task<T> asked, T fallback, Action<T> then)
    {
        asked.ContinueWith(_ => context.Wake(), TaskScheduler.Default);
        answers.Add((asked, () => then(asked.IsCompletedSuccessfully ? asked.Result : fallback)));
    }

    /// <summary>A list from a server, empty when the server failed or said nothing, so whoever waits on it is never left waiting.</summary>
    private void WhenList<T>(Task<IReadOnlyList<T>?> asked, Action<IReadOnlyList<T>> then)
    {
        asked.ContinueWith(_ => context.Wake(), TaskScheduler.Default);
        answers.Add((asked, () => then(asked.IsCompletedSuccessfully ? asked.Result ?? [] : [])));
    }

    /// <summary>Every tick, the answers that are in done, and the edits a server asked for made.</summary>
    private void UpdateAnswers()
    {
        for (int i = 0; i < answers.Count; i++)
        {
            if (!answers[i].Task.IsCompleted)
                continue;

            Action then = answers[i].Then;
            answers.RemoveAt(i--);
            try
            {
                then();
            }
            catch (Exception e)
            {
                Console.WriteLine($"[Hex] A language server's answer couldn't be used, {e.Message}");
            }
        }

        // By index, a foreach over the list as an IReadOnlyList made an enumerator every tick
        IReadOnlyList<LanguageServer> running = LanguageServers.Running;
        for (int i = 0; i < running.Count; i++)
        {
            while (running[i].TryTakeEdits(out var request))
                ApplyRequested(running[i], request);
        }
    }

    /// <summary>The server of a document when it does something, with the document's path, its latest text sent to it first.</summary>
    private bool Serves(HexDocument of, string provider, out LanguageServer server, out string path)
    {
        server = null!;
        path = string.Empty;
        if (!CanServe(of, provider) || LanguagePathOf(of) is not { } at || RequestServerOf(of) is not { } found)
            return false;

        SynchronizeRequest(of, found, at);
        (server, path) = (found, at);
        return true;
    }

    // What a server is called where it's said, the program (serve-d, csharp-ls) rather than its entry's name (d, csharp)
    private string ShownName(LanguageServer server) =>
        ServerEntry(server.Name) is { } entry ? Path.GetFileNameWithoutExtension(CommandOf(entry)) : server.Name;

    /// <summary>Whether a document's server does something, for a command that's only there when it does.</summary>
    internal bool CanServe(HexDocument of, string provider) =>
        CanRequest(of, provider) && LanguagePathOf(of) is not null
        && RequestServerOf(of) is { Failure: null } server && server.Offers(provider);

    /* What the pointer rests on, and what a call takes */

    private sealed record HoverRequest(HexDocument Of, LanguageServer Server, string? Path, int Version,
        UITextPosition Position, int Workspace);
    private (HoverRequest? Request, string? Said) hovered;
    private HoverRequest? hovering;
    private long hoverRequestNumber;

    private string? ServerHover(HexDocument of, CodeEditor editor, UITextPosition at)
    {
        if (!Serves(of, "hoverProvider", out LanguageServer server, out string path))
            return RequestServerOf(of) is { Failure: null } ? string.Empty : null;

        var request = new HoverRequest(of, server, of.Path, editor.Document.Version, at, editWorkspaceGeneration);
        return RequestHover(request, () => server.Hover(path, at.Line, at.Column));
    }

    private string RequestHover(HoverRequest request, Func<Task<string?>> ask)
    {
        if (hovered.Request == request)
            return hovered.Said ?? string.Empty;
        if (hovering != request)
        {
            hovering = request;
            long number = ++hoverRequestNumber;
            When(ask(), null, said =>
            {
                if (number != hoverRequestNumber) return;
                hovering = null;
                if (request.Workspace != editWorkspaceGeneration || request.Of.Path != request.Path
                    || request.Of.Editor.Document.Version != request.Version || context.Documents.Current != request.Of
                    || RequestServerOf(request.Of) != request.Server || request.Server.Failure is not null) return;
                hovered = (request, said is null ? null : Printable(said));
                request.Of.Editor.AskAgain();
            });
        }
        return string.Empty;
    }

    /// <summary>
    /// Ctrl+Shift+I, what the name at the caret is, the hover the pointer would get, in a little window of its own. The
    /// hover was the mouse's alone, and nobody at the keyboard could read it.
    /// </summary>
    private void ShowHover()
    {
        HexDocument of = context.Documents.Current;
        string word = WordAtCaret(of);
        if (word.Length == 0)
        {
            context.Notices.Say(context.Strings.Said("code_hints.caret_not_on_name"), error: true);
            return;
        }

        if (!Serves(of, "hoverProvider", out LanguageServer server, out string path))
        {
            context.Notices.Say(context.Strings.Said("code_server.no_hover", ("word", word)));
            return;
        }

        UITextPosition caret = of.Editor.Document.Caret;
        WhenNavigating(CaptureNavigation(of, server), server.Hover(path, caret.Line, caret.Column), said =>
        {
            if (said is null)
                context.Notices.Say(context.Strings.Said("code_server.no_hover", ("word", word)));
            else if (context.Documents.Current == of && of.Editor.Document.Caret == caret)
            {
                // Blank lines run together, serve-d's hover of a struct came with a dozen and the window was mostly empty.
                // An answer for a caret that's moved on since isn't shown, it came up over the file F12 had opened
                // In the hover's own box under the caret, the one the pointer gets, not a window over the line it's about
                of.Editor.ShowHoverAtCaret(Printable(BlankLines.Replace(said.Trim(), "\n\n")));
            }
        });
    }

    /// <summary>
    /// A server's markdown with the characters the UI font doesn't have put as ones it does, dashes and arrows and the
    /// like. phobos's docs said "Throws ? In case of" for an em dash.
    /// </summary>
    internal static string Printable(string markdown)
    {
        if (!markdown.AsSpan().ContainsAnyExceptInRange('\0', '~'))
            return markdown;

        var printable = new System.Text.StringBuilder(markdown.Length);
        foreach (char c in markdown)
        {
            switch (c)
            {
                case '–' or '—' or '−':
                    printable.Append('-');
                    break;
                case '‘' or '’':
                    printable.Append('\'');
                    break;
                case '“' or '”':
                    printable.Append('"');
                    break;
                case '…':
                    printable.Append("...");
                    break;
                case '→':
                    printable.Append("->");
                    break;
                case '←':
                    printable.Append("<-");
                    break;
                case ' ':
                    printable.Append(' ');
                    break;
                default:
                    printable.Append(c);
                    break;
            }
        }

        return printable.ToString();
    }

    // Two blank lines or more, with whatever spaces are on them
    [System.Text.RegularExpressions.GeneratedRegex(@"\n(?:[ \t]*\n){2,}")]
    private static partial System.Text.RegularExpressions.Regex BlankLines { get; }

    private sealed record SignatureRequest(HexDocument Of, LanguageServer Server, int Version, UITextPosition Caret, string Name, int Argument);
    private (SignatureRequest? Request, UISignature? Said) signed;
    private SignatureRequest? signing;
    private long signatureRequestNumber;

    /// <summary>
    /// Signature help belongs to the exact document, server and caret that requested it.
    /// A slow answer must not block a newer request or replace its parameter highlight.
    /// </summary>
    private UISignature? ServerSignature(HexDocument of, string name, int argument)
    {
        if (!Serves(of, "signatureHelpProvider", out LanguageServer server, out string path))
            return null;

        UITextPosition caret = of.Editor.Document.Caret;
        var request = new SignatureRequest(of, server, of.Editor.Document.Version, caret, name, argument);
        return RequestSignature(request, () => server.Signature(path, caret.Line, caret.Column, argument));
    }

    private UISignature? RequestSignature(SignatureRequest request, Func<Task<UISignature?>> ask)
    {
        if (signed.Request == request)
            return signed.Said;

        if (signing != request)
        {
            signing = request;
            long number = ++signatureRequestNumber;
            When(ask(), null, said =>
            {
                if (number != signatureRequestNumber) return;
                signing = null;
                if (request.Of.Editor.Document.Version != request.Version || request.Of.Editor.Document.Caret != request.Caret
                    || context.Documents.Current != request.Of || RequestServerOf(request.Of) != request.Server
                    || request.Server.Failure is not null) return;
                signed = (request, said);
                request.Of.Editor.AskAgain();
            });
        }
        return null;
    }

    /* Going to where something is */

    /// <summary>F12 in a file of a server's, where the name at the caret is declared. False when its server can't say, for Hex's own way.</summary>
    internal bool GoToDefinition(HexDocument of)
    {
        if (!Serves(of, "definitionProvider", out LanguageServer server, out string path))
            return false;

        UITextPosition caret = of.Editor.Document.Caret;
        string word = WordAtCaret(of);
        var request = CaptureNavigation(of, server);
        WhenNavigating(request, server.Definition(path, caret.Line, caret.Column), places =>
        {
            if (places.Count == 0)
            {
                context.Notices.Say(context.Strings.Said("code_server.no_definition", ("word", word), ("server", ShownName(server))));
                return;
            }

            if (places.Count > 1)
            {
                ShowDefinitionPlaces(context.Strings.Said("code_server.definitions_title", ("word", word), ("count", places.Count.ToString())),
                    server, places, word, request.Workspace, mergeRequest: mergeResults.ContainsKey(of) ? request : null);
                return;
            }

            LanguageServerPlace place = places[0];
            Console.WriteLine($"[Hex] {server.Name} says {word} is declared in {place.Path} on line {place.Line + 1}.");
            if (!place.OnDisk)
            {
                OpenSource(server, place, word, request);
                return;
            }

            if (GoToMergeLocation(of, place))
                return;

            context.Documents.OpenAt(place.Path, place.Line, NameColumn(place, word));
            context.Notices.Say(context.Strings.Said("code_server.declared_at", ("word", word), ("file", Path.GetFileName(place.Path)), ("line", (place.Line + 1).ToString())));
        });
        return true;
    }

    /// <summary>The folder a name of the framework's decompiled source is put in to be read, never linted.</summary>
    internal static string DecompiledFolder => Path.Combine(Path.GetTempPath(), "hex-decompiled");

    /// <summary>
    /// F12 on a name of the framework (Console), its source as the server decompiles it, opened to be read with the caret
    /// on the name. It said csharp didn't know where Console was declared.
    /// </summary>
    private void OpenSource(LanguageServer server, LanguageServerPlace place, string word, NavigationRequest request, bool alignName = true)
    {
        WhenNavigating(request, server.Source(place.Path), source =>
        {
            if (source is null)
            {
                context.Notices.Say(context.Strings.Said("code_server.no_definition", ("word", word), ("server", ShownName(server))));
                return;
            }

            string file = SourceCachePath(server.RootDirectory, place.Path);
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(file)!);
                File.WriteAllText(file, source);
                if (context.Documents.Find(file) is { } existing)
                {
                    existing.Editor.Text = source;
                    existing.SavedCode = existing.Editor.Text;
                    existing.DiskText = source;
                    existing.Modified = false;
                }
            }
            catch (Exception e)
            {
                context.Notices.Say(context.Strings.Said("code_server.source_not_written", ("why", e.Message)), error: true);
                return;
            }

            var onDisk = place with { Path = file };
            context.Documents.OpenAt(file, place.Line, alignName ? NameColumn(onDisk, word) : place.Character);
            if (!mergeResults.ContainsKey(request.Document) && context.Documents.Find(file) is { } opened)
                AttachSource(opened, server, place.Path);
            context.Notices.Say(context.Strings.Said("code_server.decompiled", ("word", word), ("file", Path.GetFileName(file))));
        });
    }

    /// <summary>Shift+F12 in a file of a server's, everywhere the name at the caret is used, listed on the left. False when its server can't say.</summary>
    internal bool FindReferences(HexDocument of)
    {
        if (!Serves(of, "referencesProvider", out LanguageServer server, out string path))
            return false;

        UITextPosition caret = of.Editor.Document.Caret;
        string word = WordAtCaret(of);
        if (word.Length == 0)
        {
            context.Notices.Say(context.Strings.Said("code_hints.caret_not_on_name"), error: true);
            return true;
        }

        var request = CaptureNavigation(of, server);
        WhenNavigating(request, server.References(path, caret.Line, caret.Column), all =>
        {
            if (mergeResults.ContainsKey(of))
            {
                if (all.Count == 0)
                    context.Notices.Say(context.Strings.Said("code_server.no_references", ("word", word)));
                else
                    ShowDefinitionPlaces(context.Strings.Said("code_server.references_title", ("word", word), ("count", all.Count.ToString())),
                        server, all, word, request.Workspace, alignName: false, mergeRequest: request);
                return;
            }

            List<LanguageServerPlace> places = ProjectPlaces(server, all, word);
            if (places.Count == 0)
            {
                context.Notices.Say(context.Strings.Said("code_server.no_references", ("word", word)));
                return;
            }

            ShowPlaces(context.Strings.Said("code_server.references_title", ("word", word), ("count", places.Count.ToString())), places);
            context.Notices.Say(context.Strings.Said("code_server.references_found", ("word", word), ("places", HexText.Count("place", places.Count)),
                ("files", HexText.Count("file", places.Select(place => place.Path).Distinct(PlatformPaths.Comparer).Count()))));
        });
        return true;
    }

    /// <summary>
    /// The places a server said a name is used that are the project's own. serve-d says every name like it in the
    /// standard library as well, and nothing there can use a name of the project's. For a name of the library's
    /// (writeln) it said the library's 309 places and none of the project's, so the project's uses are looked for by the
    /// word instead. Never a text or a comment that says the name, which serve-d counted as using it.
    /// </summary>
    private List<LanguageServerPlace> ProjectPlaces(LanguageServer server, IReadOnlyList<LanguageServerPlace> all, string word)
    {
        var lines = new Dictionary<string, string[]>(PlatformPaths.Comparer);
        var places = all.Where(place => PlatformPaths.IsUnder(place.Path, server.RootDirectory) || context.Workspace.Roots.Any(root => PlatformPaths.IsUnder(place.Path, root))).ToList();
        if (places.Count == 0)
            places = WordPlaces(word);

        return [.. places.Where(place => !HexSearch.InTextOrComment(LineOf(place, lines), place.Character))];
    }

    // Places listed in the side bar's results, each with its line's text, read off the file or the editor that has it open
    private void ShowPlaces(string title, IReadOnlyList<LanguageServerPlace> places)
    {
        var ordered = new List<(LanguageServerPlace Place, int Index)>(places.Count);
        for (int i = 0; i < places.Count; i++)
            ordered.Add((places[i], i));
        ordered.Sort(static (a, b) =>
        {
            int byPath = PlatformPaths.Comparer.Compare(a.Place.Path, b.Place.Path);
            if (byPath != 0) return byPath;
            int byLine = a.Place.Line.CompareTo(b.Place.Line);
            return byLine != 0 ? byLine : a.Index.CompareTo(b.Index);
        });

        var lines = new Dictionary<string, string[]>(PlatformPaths.Comparer);
        var found = new List<HexResult>(ordered.Count);
        for (int i = 0; i < ordered.Count; i++)
        {
            LanguageServerPlace place = ordered[i].Place;
            if (!lines.TryGetValue(place.Path, out string[]? text))
                lines[place.Path] = text = context.Documents.Find(place.Path) is { } open ? open.Editor.Text.Split('\n') : HexSearch.ReadLines(place.Path);

            string said = place.Line < text.Length ? text[place.Line].TrimEnd('\r') : string.Empty;
            int lead = said.Length - said.TrimStart().Length;
            int length = place.EndLine == place.Line ? Math.Max(0, place.EndCharacter - place.Character) : 0;
            found.Add(new HexResult(place.Path, place.Line, place.Character, said.Trim(), length, Math.Max(-1, place.Character - lead)));
        }

        context.Window.ShowResults(title, found);
    }

    // The line of a place, read off the editor that has its file open or the disk, each file once for all its places
    private string LineOf(LanguageServerPlace place, Dictionary<string, string[]> lines)
    {
        if (!lines.TryGetValue(place.Path, out string[]? text))
            lines[place.Path] = text = context.Documents.Find(place.Path) is { } open ? open.Editor.Text.Split('\n') : HexSearch.ReadLines(place.Path);
        return place.Line < text.Length ? text[place.Line] : string.Empty;
    }

    // Every place in the workspace's files a word is said as a word of its own, as places a server would have said
    private List<LanguageServerPlace> WordPlaces(string word) =>
        [.. HexSearch.FindIn(context.Workspace.Roots.ToList(), word, new UIFindOptions(MatchCase: true, WholeWord: true))
            .Select(found => new LanguageServerPlace(found.Path, found.Line, found.Column, found.Line, found.Column + word.Length))];

    /// <summary>
    /// Where on a place's line its name is, from where the place starts. serve-d says a declaration from its start, int
    /// in int area(), and the caret went there and a rename after it renamed int.
    /// </summary>
    private int NameColumn(LanguageServerPlace place, string word)
    {
        if (word.Length == 0)
            return place.Character;

        string[] text = context.Documents.Find(place.Path) is { } open ? open.Editor.Text.Split('\n') : HexSearch.ReadLines(place.Path);
        if (place.Line >= text.Length)
            return place.Character;

        string line = text[place.Line];
        for (int at = line.IndexOf(word, Math.Min(place.Character, line.Length), StringComparison.Ordinal); at >= 0; at = line.IndexOf(word, at + 1, StringComparison.Ordinal))
        {
            bool before = at > 0 && (char.IsLetterOrDigit(line[at - 1]) || line[at - 1] == '_');
            bool after = at + word.Length < line.Length && (char.IsLetterOrDigit(line[at + word.Length]) || line[at + word.Length] == '_');
            if (!before && !after)
                return at;
        }

        return place.Character;
    }

    // The word the caret is on in a document, for what's said about it
    private static string WordAtCaret(HexDocument of)
    {
        UITextDocument text = of.Editor.Document;
        var (start, end) = text.WordAt(text.Caret);
        return end > start ? text.LineAt(text.Caret.Line)[start..end] : string.Empty;
    }
}
