using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexLanguages
{
    /* Changing it */

    /// <summary>
    /// F2 renames only references resolved by the language server. An empty response is a rejected or unavailable
    /// rename, never permission to replace unrelated words. False when no server offers rename.
    /// </summary>
    internal bool Rename(HexDocument of)
    {
        if (of.Editor.ReadOnly) return true;
        if (!Serves(of, "renameProvider", out LanguageServer server, out string path))
            return false;

        string word = WordAtCaret(of);
        UITextPosition caret = of.Editor.Document.Caret;
        EditSnapshot promptSnapshot = CaptureEdits();
        NavigationRequest request = CaptureNavigation(of, server);
        if (server.PreparesRename)
        {
            FlushEditsToServer(server);
            WhenNavigating(request, server.PrepareRename(path, caret.Line, caret.Column).ContinueWith(task =>
                (Prepared: task.IsCompletedSuccessfully ? task.Result : null, Error: task.Exception?.GetBaseException().Message), TaskScheduler.Default), result =>
            {
                if (context.Documents.Current != of || of.Editor.Document.Caret != caret || !EditsCurrent(promptSnapshot, [path])) return;
                if (result.Prepared is null)
                {
                    string message = context.Strings.Said("code_server.not_renamed", ("server", ShownName(server)), ("name", word));
                    context.Notices.Say(result.Error is null ? message : message + "\n" + result.Error, error: true);
                    return;
                }
                string? suggested = result.Prepared.Placeholder;
                if (suggested is null && result.Prepared.Range is { } range)
                {
                    var text = of.Editor.Document;
                    if (range.Line >= text.LineCount || range.EndLine >= text.LineCount
                        || range.Character > text.LineAt(range.Line).Length || range.EndCharacter > text.LineAt(range.EndLine).Length) return;
                    suggested = text.TextBetween(new(range.Line, range.Character), new(range.EndLine, range.EndCharacter));
                }
                PromptRename(of, suggested ?? word, caret, promptSnapshot, request);
            });
        }
        else PromptRename(of, word, caret, promptSnapshot, request);
        return true;
    }

    private void PromptRename(HexDocument of, string word, UITextPosition caret, EditSnapshot promptSnapshot, NavigationRequest request)
    {
        if (word.Length == 0)
        {
            context.Notices.Say(context.Strings.Said("code_hints.caret_not_on_name"), error: true);
            return;
        }

        string originalPath = of.Path!;
        context.Windows.Prompt(context.Strings.Said("code_hints.rename"), context.Strings.Said("code_server.rename_prompt", ("name", word)), word, context.Strings.Said("code_hints.rename"), string.Empty, renamed =>
        {
            if (renamed.Length == 0 || renamed == word || !NavigationCurrent(request) || !EditsCurrent(promptSnapshot, [originalPath])
                || !Serves(of, "renameProvider", out LanguageServer server, out string path))
                return;

            FlushEditsToServer(server);
            EditSnapshot snapshot = CaptureEdits();
            When(server.Rename(path, caret.Line, caret.Column, renamed), edits =>
            {
                if (!EditsCurrent(snapshot, edits is null ? [path] : edits.Keys.Append(path)))
                    return;
                if (edits is null || edits.Count == 0)
                {
                    context.Notices.Say(context.Strings.Said("code_server.not_renamed", ("server", ShownName(server)), ("name", word)), error: true);
                    return;
                }

                var (places, files) = ApplyEdits(edits);
                if (files == 0)
                    return;
                ShowRenamed(word, renamed, edits);
                context.Notices.Say(context.Strings.Said("code_server.renamed", ("name", word), ("renamed", renamed), ("places", HexText.Count("place", places)), ("files", HexText.Count("file", files))));
            });
        });
    }

    /// <summary>
    /// Every place a rename changed, listed on the left to look over, VS's rename preview after the fact. Nothing is
    /// saved yet, so a place that's wrong is a click away and Ctrl+Z in it takes it back. The places are where the edits
    /// were, moved along a line by the names before them on it that grew or shrank.
    /// </summary>
    private void ShowRenamed(string word, string renamed, IReadOnlyDictionary<string, IReadOnlyList<LanguageServerEdit>> edits)
    {
        var places = new List<LanguageServerPlace>();
        var ordered = new List<(LanguageServerEdit Edit, int Index)>();
        foreach (var (file, changes) in edits)
        {
            if (changes.Count == 0)
                continue;

            ordered.Clear();
            for (int i = 0; i < changes.Count; i++)
                ordered.Add((changes[i], i));
            ordered.Sort(static (a, b) =>
            {
                int byLine = a.Edit.Line.CompareTo(b.Edit.Line);
                if (byLine != 0) return byLine;
                int byChar = a.Edit.Character.CompareTo(b.Edit.Character);
                return byChar != 0 ? byChar : a.Index.CompareTo(b.Index);
            });

            int currentLine = 0;
            int shift = 0;
            for (int i = 0; i < ordered.Count; i++)
            {
                LanguageServerEdit edit = ordered[i].Edit;
                if (i == 0 || edit.Line != currentLine)
                {
                    currentLine = edit.Line;
                    shift = 0;
                }
                int at = edit.Character + shift;
                places.Add(new LanguageServerPlace(file, edit.Line, at, edit.Line, at + edit.Text.Length));
                shift += edit.Text.Length - (edit.EndLine == edit.Line ? edit.EndCharacter - edit.Character : 0);
            }
        }

        if (places.Count > 0)
            ShowPlaces(context.Strings.Said("code_server.renamed_title", ("name", word), ("renamed", renamed), ("count", places.Count.ToString())), places);
    }

    /// <summary>Shift+Alt+F, the file on screen formatted by its server.</summary>
    private void FormatDocument() => FormatCode(selection: false);

    internal void FormatSelection() => FormatCode(selection: true);

    private void FormatCode(bool selection)
    {
        HexDocument of = context.Documents.Current;
        UITextDocument text = of.Editor.Document;
        if (selection && !text.HasSelection) return;
        if (!Serves(of, selection ? "documentRangeFormattingProvider" : "documentFormattingProvider", out LanguageServer server, out string path))
        {
            context.Notices.Say(context.Strings.Said("code_server.cannot_format"), error: true);
            return;
        }

        EditSnapshot snapshot = CaptureEdits();
        // The file's own indentation, its tab size and spaces or tabs, as the settings and its .editorconfig made it
        var request = selection
            ? server.FormatRange(path, text.SelectionStart.Line, text.SelectionStart.Column, text.SelectionEnd.Line, text.SelectionEnd.Column,
                of.Editor.TabSize, insertSpaces: !text.Indent.StartsWith('\t'))
            : server.Format(path, of.Editor.TabSize, insertSpaces: !text.Indent.StartsWith('\t'));
        When(request, edits =>
        {
            if (!EditsCurrent(snapshot, [path]))
                return;

            if (edits is null || edits.Count == 0)
            {
                context.Notices.Say(context.Strings.Said("code_server.formatted_already"));
                return;
            }

            if (!Rewrite(of, edits)) return;
            context.Notices.Say(context.Strings.Said("code_server.formatted", ("server", ShownName(server))));
        });
    }

    /// <summary>
    /// Ctrl+., the fixes the compiler's own words make plain and the fixes and refactorings the server has for the caret's
    /// line (or what's selected), picked from a list.
    /// </summary>
    internal void QuickFix()
    {
        HexDocument of = context.Documents.Current;
        if (of.Editor.ReadOnly) return;
        UITextDocument text = of.Editor.Document;
        UITextPosition from = text.HasSelection ? text.SelectionStart : new UITextPosition(text.Caret.Line, 0);
        UITextPosition to = text.HasSelection ? text.SelectionEnd : new UITextPosition(text.Caret.Line, text.LineAt(text.Caret.Line).Length);
        List<LanguageServerAction> own = CompilerFixes(of, from.Line, to.Line);
        EditSnapshot snapshot = CaptureEdits();

        if (!Serves(of, "codeActionProvider", out LanguageServer server, out string path))
        {
            OfferFixes(of, own, null, snapshot, from, to);
            return;
        }

        // A server that failed to answer still has the compiler's fixes offered, or it's said there are none. Nothing
        // came up at all and Ctrl+. looked like it had been swallowed
        FlushEditsToServer(server);
        Task<IReadOnlyList<LanguageServerAction>> asked = server.Actions(path, from.Line, from.Column, to.Line, to.Column)
            .ContinueWith(task => task.IsCompletedSuccessfully ? task.Result : (IReadOnlyList<LanguageServerAction>)[], TaskScheduler.Default);
        When(asked, actions => OfferFixes(of, [.. own, .. actions], server, snapshot, from, to));
    }

    /// <summary>
    /// The rows Ctrl+.'s menu has besides the server's and the editor's, for the caret's lines or what's selected (the
    /// agents', set by the scene), after them. Null or empty for none.
    /// </summary>
    internal Func<HexDocument, UITextPosition, UITextPosition, IReadOnlyList<UIChoice>>? MoreActions { get; set; }

    // Where a server's action goes in the menu: what fixes something first, then refactorings, then what tidies the file
    private static int ActionGroup(LanguageServerAction action) =>
        action.Fixes ? 0 : action.Kind.StartsWith("refactor", StringComparison.Ordinal) ? 1 : action.Kind.StartsWith("source", StringComparison.Ordinal) ? 2 : 1;

    // The actions there are, picked from a menu by the caret, or said there are none
    private void OfferFixes(HexDocument of, IReadOnlyList<LanguageServerAction> actions, LanguageServer? server, EditSnapshot snapshot, UITextPosition from, UITextPosition to)
    {
        if (of.Path is not { } path || !EditsCurrent(snapshot, [path]))
            return;

        // What fixes the line first, the one the server would pick at the very top so Enter takes it, then the
        // refactorings, then what tidies the file. csharp-ls put Extract local function over the fix for a misspelt name,
        // and Enter took it. Each says its group in front and shows what it would change under the list while it's the
        // one highlighted, Visual Studio's lightbulb by the caret rather than up at the top of the window
        string text = of.Editor.Text;
        string[] groups = [context.Strings.Said("code_server.actions_fix"), context.Strings.Said("code_server.actions_refactor"), context.Strings.Said("code_server.actions_source")];
        string[] icons = ["lightbulb", "wrench", "tools"];
        var choices = new List<UIChoice>(actions.Count);
        for (int group = 0; group <= 2; group++)
        {
            for (int preferred = 1; preferred >= 0; preferred--)
            {
                bool wantPreferred = preferred == 1;
                for (int i = 0; i < actions.Count; i++)
                {
                    LanguageServerAction action = actions[i];
                    if (ActionGroup(action) == group && action.Preferred == wantPreferred)
                    {
                        choices.Add(new UIChoice(action.Title, () => TakeAction(server, action, snapshot, path))
                        {
                            Quiet = groups[group], Icon = action.Preferred ? "sparkle" : icons[group], Preview = FixPreview(of.Path, text, action)
                        });
                    }
                }
            }
        }
        choices.AddRange(EditorActions(of));
        if (MoreActions?.Invoke(of, from, to) is { Count: > 0 } more)
            choices.AddRange(more);

        if (choices.Count == 0)
        {
            context.Notices.Say(context.Strings.Said("code_server.no_fixes_here"));
            return;
        }

        of.Editor.HideSignature();
        string by = server is null ? context.Strings.Said("code_server.actions_by_compiler") : ShownName(server);
        context.Windows.ChooseAtCaret(context.Strings.Said("code_server.actions_title"),
            context.Strings.Said("code_server.actions_prompt", ("server", by)), choices, of.Editor);
    }

    // What the editor itself can do to the caret's name or what's selected through the file's server, under the fixes
    private List<UIChoice> EditorActions(HexDocument of)
    {
        var rows = new List<UIChoice>();
        if (of.Editor.ReadOnly)
            return rows;

        string group = context.Strings.Said("code_server.actions_editor");
        if (CanServe(of, "renameProvider") && !of.Editor.Document.HasSelection)
            rows.Add(new UIChoice(context.Strings.Said("code_hints.rename"), () => Rename(of)) { Quiet = group, Icon = "edit", Keys = "F2" });
        if (of.Editor.Document.HasSelection && CanServe(of, "documentRangeFormattingProvider"))
            rows.Add(new UIChoice(context.Strings.Said("code_server.format_selection"), FormatSelection) { Quiet = group, Icon = "list-flat", Keys = "Ctrl+K Ctrl+F" });
        if (CanOrganizeImports())
            rows.Add(new UIChoice(context.Strings.Said("code_server.organize_imports"), OrganizeImports) { Quiet = group, Icon = "list-flat" });
        return rows;
    }

    // A fix picked, its edits made and its command run (which may ask for more edits, taken as they come)
    private void TakeAction(LanguageServer? server, LanguageServerAction action, EditSnapshot snapshot, string origin)
    {
        if (!EditsCurrent(snapshot, action.Edits.Keys.Append(origin))) return;
        if (action.Resolve is { } resolve)
        {
            When(resolve(), null, resolved =>
            {
                if (resolved is null) context.Notices.Say(context.Strings.Said("code_server.resolve_failed"), error: true);
                else TakeAction(server, resolved, snapshot, origin);
            });
            return;
        }
        if (server is not null && action.Command is not null && commandsPending.ContainsKey(server))
        {
            context.Notices.Say(context.Strings.Said("code_server.command_pending"), error: true);
            return;
        }
        if (action.Edits.Count > 0 && ApplyEdits(action.Edits).Files == 0)
            return;
        if (server is not null && action.Command is { } command)
        {
            var pending = new PendingEditCommand(CaptureEdits());
            commandsPending[server] = pending;
            When(server.Execute(command).ContinueWith(task => task.IsCompletedSuccessfully, TaskScheduler.Default), succeeded =>
            {
                if (commandsPending.GetValueOrDefault(server) == pending)
                    commandsPending.Remove(server);
                if (succeeded && !pending.Failed)
                    context.Notices.Say(context.Strings.Said("code_server.applied", ("title", action.Title)));
                else if (!pending.Failed)
                    context.Notices.Say(context.Strings.Said("code_server.edit_conflict"), error: true);
            });
            return;
        }
        context.Notices.Say(context.Strings.Said("code_server.applied", ("title", action.Title)));
    }

    /// <summary>
    /// Edits a server wants made, by file, each file's as one step of its undo. A file that isn't open is opened behind
    /// the one on screen with them made and nothing saved, the way renaming in other files has always gone. How many
    /// places and files were changed.
    /// </summary>
    private (int Places, int Files) ApplyEdits(IReadOnlyDictionary<string, IReadOnlyList<LanguageServerEdit>> edits)
    {
        var prepared = new List<(HexDocument Document, IReadOnlyList<LanguageServerEdit> Changes)>();
        foreach (var (file, changes) in edits)
        {
            if (changes.Count == 0)
                continue;
            HexDocument? doc = context.Documents.Find(file) ?? (File.Exists(file) ? context.Documents.OpenBehind(file) : null);
            if (doc is not { IsText: true })
            {
                context.Notices.Say(context.Strings.Said("code_server.edit_conflict"), error: true);
                return (0, 0);
            }
            // Validate every target before changing any buffer.
            var sorted = SortUsings(doc.Editor.Text, changes);
            if (!doc.Editor.Document.CanApplyEdits(EditorEdits(sorted)))
            {
                context.Notices.Say(context.Strings.Said("code_server.edit_conflict"), error: true);
                return (0, 0);
            }
            prepared.Add((doc, sorted));
        }
        int places = 0, files = 0;
        foreach (var (open, changes) in prepared)
        {
            if (changes.Count == 0)
                continue;

            // A using a fix puts in goes where it goes in order among the others (HexLanguages.Usings)
            if (!Rewrite(open, changes)) return (0, 0);
            places += changes.Count;
            files++;
        }

        return (places, files);
    }

    /// <summary>
    /// A document's text with a server's edits made to it, one step of its undo, the caret moved down by the lines put in
    /// over it. A fix that put a using at the top left the caret where it was, on the line above the one it had been on.
    /// </summary>
    private bool Rewrite(HexDocument of, IReadOnlyList<LanguageServerEdit> edits)
    {
        bool applied = context.Documents.Rewrite(of, EditorEdits(edits));
        if (!applied) context.Notices.Say(context.Strings.Said("code_server.edit_conflict"), error: true);
        return applied;
    }

    private static UITextEdit[] EditorEdits(IReadOnlyList<LanguageServerEdit> edits)
    {
        var result = new UITextEdit[edits.Count];
        for (int i = 0; i < edits.Count; i++)
        {
            LanguageServerEdit edit = edits[i];
            result[i] = new UITextEdit(new(edit.Line, edit.Character), new(edit.EndLine, edit.EndCharacter), edit.Text);
        }
        return result;
    }

    /// <summary>The commands that go through a file's server, there when the file on screen has a server that does them.</summary>
    private void AddServerCommands()
    {
        UICommands commands = context.Commands;
        commands.Add("Go/symbols", context.Strings.Said("code_server.related_diagnostic"), GoToRelatedDiagnostic, icon: "go-to-file")
            .IsVisible = () => RelatedDiagnosticsAtCaret().Count > 0;
        commands.Add("Go/symbols", context.Strings.Said("code_server.diagnostic_documentation"), OpenDiagnosticDocumentation, icon: "info")
            .IsVisible = () => DiagnosticDocumentationAtCaret() is not null;
        commands.Add("Edit/comment", context.Strings.Said("code_server.organize_imports"), OrganizeImports, icon: "list-flat")
            .IsVisible = CanOrganizeImports;
        commands.Add("Edit/comment", context.Strings.Said("code_server.format_document"), FormatDocument, "Shift+Alt+F", "list-flat", UIKeyUse.BoundWhileTyping)
            .IsVisible = () => CanServe(context.Documents.Current, "documentFormattingProvider");
        var formatSelection = commands.Add("Edit/comment", context.Strings.Said("code_server.format_selection"), FormatSelection, "Ctrl+K Ctrl+F", "list-flat", UIKeyUse.BoundWhileTyping);
        formatSelection.IsVisible = () => CanServe(context.Documents.Current, "documentRangeFormattingProvider");
        formatSelection.IsEnabled = () => context.Documents.Current.Editor.Document.HasSelection;
        commands.Add("Edit/comment", context.Strings.Said("code_server.quick_fix"), QuickFix, "Ctrl+.", "lightbulb", UIKeyUse.BoundWhileTyping)
            .IsVisible = () => context.Documents.Current is { IsText: true, Path: not null } current
                && (CanServe(current, "codeActionProvider") || Checked(current) || MoreActions is not null);
        commands.Add("Go/symbols", context.Strings.Said("code_server.show_hover"), ShowHover, "Ctrl+Shift+I", "info", UIKeyUse.BoundWhileTyping)
            .IsVisible = () => CanServe(context.Documents.Current, "hoverProvider");
        commands.Add("Run/check", context.Strings.Said("languages.restart_server"), RestartCurrentServer, icon: "refresh")
            .IsVisible = () => context.Documents.Current is { IsText: true, Path: { } path } && LanguageServers.RegistrationFor(CodeLanguages.WithoutBackupSuffix(path)) is not null;
    }
}
