using Hex.Core;
using Hex.Core.Modules;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// AI edits (docs/ai-edit-plan.md, 2): select code, right-click, AI, Edit…, say what to change, and a model that follows
// instructions rewrites it. What the person sees goes Idle → Asking → Working → Reviewing:
//   Asking     a box under the target's first line, over the code: one text field (Enter runs, Esc closes, Up and Down walk
//              the recent instructions), chips for the quick actions, the model's name. The target is selected so it's
//              clear what will change.
//   Working    the same box as one progress line (loading, thinking with its seconds, writing with its lines) and a ✕.
//              The model's answer is streamed and read as it comes; nothing in the document changes.
//   Reviewing  the answer shown as the editor's prediction diff, a bar above the target with Accept, Reject, Retry and
//              Refine. Accept makes it one undo step.
//   Failed     what went wrong in words, and the way out (Retry, Set Up a Model…).
// Edit predictions pause for all of it (see PredictionGateOf). The request runs off the editor's thread and comes back
// through PostLink; a run that was cancelled or replaced is told apart by its number.
internal sealed partial class DawnScene
{
    private enum AiEditState
    {
        Idle,
        Asking,
        Working,
        Reviewing,
        Failed,
    }

    /// <summary>What the request's thread tells the editor's as the answer streams in, read by the tick.</summary>
    private sealed class AiEditLive
    {
        public volatile int Thinking, Answer, Lines, Index, Total = 1;
        public volatile bool WaitingForServer;
    }

    // The gap the box sits in is kept open under this owner, with a little room round the box
    private const string AI_EDIT_BLOCK = "ai-edit";
    private const float AI_EDIT_GAP_PAD = 3.0f;
    private AiEditState aiEditGapFor;

    private const float AI_EDIT_MIN_WIDTH = 300, AI_EDIT_MAX_WIDTH = 780, AI_EDIT_TEMPERATURE = 0.2f, AI_EDIT_RETRY_TEMPERATURE = 0.6f;

    private AiEditState aiEditState;

    // What the edit is about: the document and its editor, its lines and text as they were asked about, the target as
    // offsets into that text, the version the text was at, and the selection the person had before the target took its place
    private HexDocument? aiEditDocument;
    private CodeEditor? aiEditEditor;
    private string[] aiEditLines = [];
    private string aiEditText = string.Empty, aiEditPath = string.Empty;
    private int aiEditStart, aiEditEnd, aiEditVersion;
    private UITextPosition aiEditWasFrom, aiEditWasTo;
    private List<UITextSelection> aiEditWasExtras = [];

    // Every target of the edit (one for each caret or selection, in the order of the text) and which one holds the primary
    // selection: aiEditStart and aiEditEnd are always that one's. The requests and their answers go with the targets
    private List<(int Start, int End)> aiEditTargets = [];
    private int aiEditPrimary;
    private List<InstructRequest> aiEditRequests = [];
    private List<InstructParsed?> aiEditParts = [];

    // What the person added with @: the files by their name in the workspace, and the language server's problems of the whole file
    private List<string> aiEditFiles = [];
    private bool aiEditDiagnostics;

    // The instruction and the conversation so far, the recent instructions of this session, and the walk through them
    private string aiEditInstruction = string.Empty, aiEditDraft = string.Empty;
    private List<ChatTurn> aiEditEarlier = [];
    private List<string> aiEditRecent = [];
    private int aiEditWalk = -1;

    // The request in flight or answered: what was sent, the model, the answer and what it came to
    private InstructRequest? aiEditRequest;
    private AiEditModel? aiEditModel;
    private ChatTurn? aiEditAsked;
    private string aiEditAnswer = string.Empty;
    private InstructParsed? aiEditResult;
    private CancellationTokenSource? aiEditCts;
    private int aiEditRun;
    private AiEditLive? aiEditLive;
    private long aiEditStarted;

    // What went wrong, said, and whether the way out is to set a model up
    private string aiEditProblem = string.Empty;
    private bool aiEditSetUp;

    // Reviewing: the editor's handler for a prediction ending before ours took its place, and whether we ended it ourselves
    private Action<bool>? aiEditHandler;
    private bool aiEditEnding, aiEditReshow;

    // The box
    private Panel? aiEditPanel;
    private StackPanel? aiEditContent;
    private TextBox? aiEditField;
    private Label? aiEditStatus;
    private UISkin? aiEditSkin;
    private float aiEditWidth;
    private string aiEditStatusShown = string.Empty;

    private bool aiEditCommandsAdded;
    private MenuItem? aiEditAcceptCommand;

    /// <summary>Whether an AI edit is being asked for, worked on or reviewed. Edit predictions wait for it.</summary>
    private bool AiEditBusy => aiEditState != AiEditState.Idle;

    /* Getting to it */

    // Whether the file on screen can be edited this way: a code file of its own that can be changed and sent
    private bool CanAiEdit() =>
        HexModules.IsEnabled(HexModuleId.LocalAi) && !LayoutTools && !NotebookShown && document.IsText && document.Picture is null && document.DiffOf is null
        && !document.Editor.ReadOnly && !code.ReadOnly
        && (document.Path is not { } path || PredictionAllowed(path));

    /// <summary>The AI rows of the code's right-click menu: Edit…, the quick actions, the recent instructions and the model.</summary>
    private void AddAiEditMenu(Menu menu)
    {
        Menu ai = menu.AddMenu(Said("ai_edit.menu"), "sparkle");
        ai.Add(Said("ai_edit.edit"), () => OpenAiEdit(), "Ctrl+I", "edit").IsEnabled = CanAiEdit;

        // Fix is only there with problems on the lines, the others always
        bool problems = CanAiEdit() && AiEditProblemsAt(document.Editor.Document).Count > 0;
        ai.AddSeparator();
        foreach (string action in HexAiEditGlue.QuickActions)
        {
            MenuItem item = ai.Add(Said("ai_edit.action_" + action), () => OpenAiEdit(action), icon: action == "fix" ? "lightbulb" : "sparkle");
            item.IsEnabled = CanAiEdit;
            if (action == "fix")
                item.IsVisible = () => problems;
        }

        if (aiEditRecent.Count > 0)
        {
            ai.AddSeparator();
            foreach (string text in aiEditRecent.Take(HexAiEditGlue.MENU_RECENT))
            {
                string instruction = text;
                ai.Add(OneLine(instruction, 48), () => OpenAiEdit(null, instruction), icon: "history").IsEnabled = CanAiEdit;
            }
        }

        // The model that will do it, dim; with none, why not and the way to get one
        ai.AddSeparator();
        string? why = null;
        if (localAi?.ResolveEditModel(settings, out why) is { } model)
            ai.Add(AiEditModelText(model), () => { }, icon: "chip").IsEnabled = () => false;
        else
        {
            ai.Add(Said("ai_edit.problem_" + (why ?? "no_model")), () => { }).IsEnabled = () => false;
            ai.Add(Said("ai_edit.set_up"), AiEditSetUpModel, icon: "settings-gear");
        }
        ai.Add(Said("local_ai.command_open"), () => OpenLocalAiWindow(), icon: "settings-gear");
        menu.AddSeparator();
    }

    /// <summary>Ctrl+I: the box when nothing's going on, Refine when an answer is being reviewed, else the box's field.</summary>
    private void AiEditKey() => OpenAiEdit();

    // The palette's commands and their keys, made once on the first tick with AI on. Under the predictions' own menu
    private void EnsureAiEditCommands()
    {
        if (aiEditCommandsAdded || !HexModules.IsEnabled(HexModuleId.LocalAi))
            return;
        aiEditCommandsAdded = true;

        MenuItem edit = commands.Add(PREDICTION_MENU, Said("ai_edit.command_edit"), AiEditKey, "Ctrl+I", "edit", UIKeyUse.BoundWhileTyping);
        edit.IsEnabled = () => CanAiEdit() || AiEditBusy;
        foreach (string action in HexAiEditGlue.QuickActions)
        {
            string chosen = action;
            commands.Add(PREDICTION_MENU, Said("ai_edit.command_" + chosen), () => OpenAiEdit(chosen), icon: "sparkle").IsEnabled = CanAiEdit;
        }

        aiEditAcceptCommand = commands.Add(PREDICTION_MENU, Said("ai_edit.command_accept"), AiEditAccept, "Ctrl+Enter", "check", UIKeyUse.BoundWhileTyping);
        aiEditAcceptCommand.IsEnabled = () => aiEditState == AiEditState.Reviewing;
        MenuItem retry = commands.Add(PREDICTION_MENU, Said("ai_edit.command_retry"), AiEditRetry, "Ctrl+R", "refresh", UIKeyUse.BoundWhileTyping);
        retry.IsEnabled = () => aiEditState is AiEditState.Reviewing or AiEditState.Failed;
        commands.Add(PREDICTION_MENU, Said("ai_edit.command_reject"), () => AiEditClose(restore: true), icon: "close").IsEnabled = () => AiEditBusy;

        BindShared("Ctrl+I", whileTyping: true, edit);
        BindShared("Ctrl+Enter", whileTyping: true, aiEditAcceptCommand);
        BindShared("Ctrl+R", whileTyping: true, retry);
        ApplyKeyLayer(force: true);
    }

    // Set Up a Model…: the Local AI window, at its Engine page for Ollama or another OpenAI server
    private void AiEditSetUpModel()
    {
        if (settings.EditPredictionsProvider is PredictionProviders.OLLAMA or PredictionProviders.OPENAI)
            OpenLocalAiWindow("engine");
        else
            OpenLlamaSetup();
    }

    /* Asking */

    /// <summary>
    /// The box for what's selected (or the block round the caret), or with a quick action's key or an instruction given,
    /// that run at once. Refine while an answer is being reviewed.
    /// </summary>
    private void OpenAiEdit(string? action = null, string? instruction = null)
    {
        if (!HexModules.IsEnabled(HexModuleId.LocalAi))
            return;
        if (AiEditBusy)
        {
            if (action is null && instruction is null)
            {
                if (aiEditState == AiEditState.Reviewing)
                    AiEditRefine();
                else
                    aiEditField?.Focus();
                return;
            }
            AiEditClose(restore: true);
        }

        if (!CanAiEdit())
        {
            Say(Said("ai_edit.cannot"), error: true);
            return;
        }

        HexDocument at = document;
        CodeEditor editor = at.Editor;
        UITextDocument text = editor.Document;
        var lines = new string[text.LineCount];
        for (int i = 0; i < lines.Length; i++)
            lines[i] = text.LineAt(i);
        string joined = string.Join('\n', lines);
        if (System.Text.Encoding.UTF8.GetByteCount(joined) > PredictionPrivacy.MOST_BYTES)
        {
            Say(Said("ai_edit.cannot"), error: true);
            return;
        }

        UITextPosition from = text.HasSelection ? text.SelectionStart : text.Caret, to = text.HasSelection ? text.SelectionEnd : text.Caret;
        // One target for each caret or selection; the primary one (put down last) is where the box hangs
        var selections = new List<(int From, int To, int Caret)> { (AiEditOffset(lines, from), AiEditOffset(lines, to), AiEditOffset(lines, text.Caret)) };
        foreach (UITextSelection extra in text.ExtraCarets)
        {
            UITextPosition low = extra.Caret < extra.Anchor ? extra.Caret : extra.Anchor, high = extra.Caret < extra.Anchor ? extra.Anchor : extra.Caret;
            selections.Add((AiEditOffset(lines, low), AiEditOffset(lines, high), AiEditOffset(lines, extra.Caret)));
        }
        (List<(int Start, int End)> targets, int primary) = HexAiEditGlue.Targets(joined, selections, 0);
        if (joined.Length == 0 || targets.Count == 0)
        {
            Say(Said("ai_edit.nothing"));
            return;
        }
        (int start, int end) = targets[primary];
        aiEditTargets = targets;
        aiEditPrimary = primary;
        aiEditFiles = [];
        aiEditDiagnostics = false;

        aiEditDocument = at;
        aiEditEditor = editor;
        aiEditLines = lines;
        aiEditText = joined;
        aiEditPath = HexPredictionGlue.Sent(WorkspaceRoots(), at.Path ?? at.Name);
        aiEditStart = start;
        aiEditEnd = end;
        aiEditVersion = text.Version;
        aiEditWasFrom = from;
        aiEditWasTo = to;
        aiEditWasExtras = [.. text.ExtraCarets];
        aiEditEarlier = [];
        aiEditResult = null;
        aiEditWalk = -1;
        aiEditDraft = string.Empty;

        // Every target selected, the primary one's caret at its start: the box hangs from there
        AiEditSelectTargets(text);

        if (action is not null)
        {
            string asked = HexAiEditGlue.Instruction(action);
            if (action == "fix" && !AiEditAnyProblems())
            {
                AiEditRestoreSelection(text);
                Say(Said("ai_edit.no_problems"));
                return;
            }
            RunAiEdit(asked);
            return;
        }
        if (instruction is not null)
        {
            RunAiEdit(instruction);
            return;
        }

        Enter(AiEditState.Asking, string.Empty);
    }

    // Each target selected (the primary one as the main selection, its caret at the start), so every one of them is lit
    private void AiEditSelectTargets(UITextDocument text)
    {
        var extras = new List<UITextSelection>();
        for (int i = 0; i < aiEditTargets.Count; i++)
        {
            if (i != aiEditPrimary)
                extras.Add(new UITextSelection(HexPredictionGlue.Position(aiEditLines, aiEditTargets[i].Start), HexPredictionGlue.Position(aiEditLines, aiEditTargets[i].End)));
        }
        text.Select(HexPredictionGlue.Position(aiEditLines, aiEditEnd), HexPredictionGlue.Position(aiEditLines, aiEditStart));
        text.SetExtraCarets(extras);
    }

    // The selections the person had before the edit, all of them
    private void AiEditRestoreSelection(UITextDocument text)
    {
        if (aiEditWasFrom == aiEditWasTo)
            text.MoveTo(aiEditWasFrom);
        else
            text.Select(aiEditWasFrom, aiEditWasTo);
        text.SetExtraCarets(aiEditWasExtras);
    }

    // The offset of a place into the lines joined with '\n'
    private static int AiEditOffset(string[] lines, UITextPosition at)
    {
        int offset = 0;
        for (int i = 0; i < at.Line && i < lines.Length; i++)
            offset += lines[i].Length + 1;
        return offset + (at.Line < lines.Length ? Math.Clamp(at.Column, 0, lines[at.Line].Length) : 0);
    }

    // What the language server says is wrong on the lines of what's selected or the caret's line, as the prompt lists it
    private List<string> AiEditProblemsAt(UITextDocument text)
    {
        int first = text.HasSelection ? text.SelectionStart.Line : text.Caret.Line, last = text.HasSelection ? text.SelectionEnd.Line : text.Caret.Line;
        return AiEditProblemsBetween(first, last);
    }

    // The same for the lines of the target
    private List<string> AiEditProblemsOf() => AiEditProblemsFor(aiEditStart, aiEditEnd);

    // Whether any target has a problem on its lines
    private bool AiEditAnyProblems() => aiEditTargets.Any(target => AiEditProblemsFor(target.Start, target.End).Count > 0);

    // The problems on the lines of the target at those offsets, and with @diagnostics the rest of the file's after them
    private List<string> AiEditProblemsFor(int start, int end)
    {
        List<string> found = AiEditProblemsBetween(HexPredictionGlue.Position(aiEditLines, start).Line, HexPredictionGlue.Position(aiEditLines, Math.Max(start, end - 1)).Line);
        if (aiEditDiagnostics)
        {
            foreach (string more in AiEditProblemsBetween(0, int.MaxValue))
            {
                if (!found.Contains(more))
                    found.Add(more);
            }
        }
        return found;
    }

    private List<string> AiEditProblemsBetween(int first, int last)
    {
        var found = new List<string>();
        if (languages?.ServerDiagnosticsOf(AiEditBusy && aiEditDocument is { } busy ? busy : document) is not { } all)
            return found;
        foreach (UICodeDiagnostic each in all.Where(d => !d.Hint && d.Line >= first && d.Line <= last).OrderBy(d => d.Warning).ThenBy(d => d.Line).Take(10))
            found.Add(HexAiEditGlue.ProblemLine(each.Line, each.Message));
        return found;
    }

    // The editor's prediction ended while one was being reviewed: taken, or let go of by the person, or its focus went
    // to one of the bar's buttons (a click anywhere takes the keyboard away from the editor, and with it the diff), when
    // it's shown again, the button's press does the rest
    private void AiEditPredictionEnded(bool taken)
    {
        if (aiEditState != AiEditState.Reviewing || aiEditEditor is not { } editor)
            return;
        if (taken)
        {
            editor.OnPredictionEnded = aiEditHandler;
            AiEditAccepted(editor);
            return;
        }
        if (aiEditEnding)
            return;

        // The document was typed in: the tick finds the target again and shows the diff again
        if (editor.Document.Version != aiEditVersion)
        {
            aiEditReshow = true;
            return;
        }
        if (!editor.IsFocused && AiEditShow())
            return;
        AiEditClose(restore: false);
    }

    // Accept: the whole answer made as one undo step, and into the history as an accepted prediction
    private void AiEditAccept()
    {
        if (aiEditState != AiEditState.Reviewing || aiEditEditor is not { } editor)
            return;
        if (!editor.AcceptPrediction())
        {
            AiEditFail(Said("ai_edit.problem_changed"), setUp: false);
            return;
        }
        // AcceptPrediction told AiEditPredictionEnded, which finished it
    }

    private void AiEditAccepted(CodeEditor editor)
    {
        UITextDocument text = editor.Document;
        string before = string.Join('\n', aiEditLines);
        var lines = new string[text.LineCount];
        for (int i = 0; i < lines.Length; i++)
            lines[i] = text.LineAt(i);
        string after = string.Join('\n', lines), path = aiEditPath;
        if (predictionSession?.Engine.History is { } history)
            _ = Task.Run(() => history.Accepted(path, before, after));

        AiEditEnd();
        editor.Focus();
        Say(Said("ai_edit.accepted"));
    }

    // The prediction taken off the editor without anything ending the edit
    private void AiEditLetGoOfReview()
    {
        if (aiEditState != AiEditState.Reviewing || aiEditEditor is not { } editor)
            return;
        aiEditEnding = true;
        editor.ClearPrediction();
        editor.OnPredictionEnded = aiEditHandler;
        aiEditEnding = false;
    }

    /// <summary>Everything let go of: the request dropped, the diff cleared, the box gone, the selection the person had given back.</summary>
    private void AiEditClose(bool restore)
    {
        if (!AiEditBusy)
            return;
        CodeEditor? editor = aiEditEditor;
        bool same = editor is not null && editor.Document.Version == aiEditVersion;
        AiEditLetGoOfReview();
        AiEditEnd();
        if (restore && same && editor is not null)
            AiEditRestoreSelection(editor.Document);

        // The keyboard goes back to the editor that owns the edit, whatever had it (a terminal, the box's field)
        if (editor is not null && aiEditDocument is { } owner && documents.Contains(owner) && owner == document && editor.VisibleInHierarchy)
            editor.Focus();
    }

    // Cancels the request on the editor's thread without disposing the CTS; the background task owns disposal
    private void CancelAiEdit()
    {
        if (aiEditCts is not { } cts)
            return;
        aiEditCts = null;
        try { cts.Cancel(); }
        catch (ObjectDisposedException) { }
    }

    // The state back to idle and the box taken down, the request dropped
    private void AiEditEnd()
    {
        CancelAiEdit();
        aiEditRun++;
        aiEditState = AiEditState.Idle;
        aiEditResult = null;
        aiEditRequest = null;
        aiEditRequests = [];
        aiEditParts = [];
        aiEditLive = null;
        aiEditGapFor = AiEditState.Idle;
        aiEditEditor?.ClearBlockSpace(AI_EDIT_BLOCK);
        if (aiEditPanel is { } panel)
        {
            panel.Visible = false;
            panel.Parent?.Remove(panel);
        }
        aiEditField = null;
        aiEditContent = null;
        aiEditStatus = null;
        aiEditPanel = null;
        aiEditStatusShown = string.Empty;
    }
}
