using System.Diagnostics;
using System.Text;

using Hex.Core;
using Hex.Core.Modules;

using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    // The target's text asked about again when the document was changed since, the same place when it can be found
    private bool AiEditRecapture()
    {
        if (aiEditEditor is not { } editor)
            return false;
        UITextDocument text = editor.Document;
        if (text.Version == aiEditVersion && aiEditLines.Length == text.LineCount)
            return true;
        if (AiEditRebase())
            return true;
        if (aiEditTargets.Count > 1)
            return false;

        // The target itself was changed: the block round where it was, if there's any
        var lines = new string[text.LineCount];
        for (int i = 0; i < lines.Length; i++)
            lines[i] = text.LineAt(i);
        string joined = string.Join('\n', lines);
        int at = Math.Min(aiEditStart, joined.Length);
        (int start, int end) = InstructTarget.Around(joined, at, at, at);
        if (joined.Length == 0 || end <= start)
            return false;
        aiEditTargets = [(start, end)];
        aiEditPrimary = 0;
        aiEditStart = start;
        aiEditEnd = end;
        aiEditLines = lines;
        aiEditText = joined;
        aiEditVersion = text.Version;
        return true;
    }

    // The document was typed in since the request was made: the target is found again by its own text, nearest where it
    // was, and the offsets move with it. False when the target's text changed or is gone, then the edit can't go on.
    // The request keeps the text it was sent with; its answer's edits move by the difference when they're shown
    private bool AiEditRebase()
    {
        if (aiEditEditor is not { } editor)
            return false;
        UITextDocument text = editor.Document;
        var lines = new string[text.LineCount];
        for (int i = 0; i < lines.Length; i++)
            lines[i] = text.LineAt(i);
        string joined = string.Join('\n', lines);
        if (joined != aiEditText)
        {
            var moved = new List<(int Start, int End)>();
            foreach ((int from, int to) in aiEditTargets)
            {
                if (HexAiEditGlue.Rebase(aiEditText, from, to, joined) is not { } start)
                    return false;
                moved.Add((start, to + start - from));
            }
            aiEditTargets = moved;
            (aiEditStart, aiEditEnd) = moved[aiEditPrimary];
            aiEditLines = lines;
            aiEditText = joined;
        }
        aiEditVersion = text.Version;
        return true;
    }

    /* Working */

    // Runs an instruction: the model found, the server started when it's Hex's own, the request sent off the editor's thread
    private void RunAiEdit(string instruction, float? temperature = null)
    {
        aiEditInstruction = instruction.Trim();
        if (aiEditInstruction.Length == 0 || aiEditEditor is not { } editor)
            return;
        if (aiEditDocument is not { } at || !at.IsText || at.Picture is not null || at.DiffOf is not null
            || (at.Path is { } docPath && !PredictionAllowed(docPath)))
        {
            AiEditClose(restore: false);
            Say(Said("ai_edit.cannot"), error: true);
            return;
        }
        if (!AiEditRecapture())
        {
            AiEditClose(restore: false);
            Say(Said("ai_edit.nothing"));
            return;
        }
        if (Encoding.UTF8.GetByteCount(aiEditText) > PredictionPrivacy.MOST_BYTES)
        {
            AiEditClose(restore: false);
            Say(Said("ai_edit.cannot"), error: true);
            return;
        }
        aiEditRecent = HexAiEditGlue.Remember(aiEditRecent, aiEditInstruction);

        // "Add a comment above" with only carets: above each caret's own line, not above the block it is in
        if (HexAiEditGlue.IsPlacement(aiEditInstruction) && editor.Document.Version == aiEditVersion && aiEditLines.Length == editor.Document.LineCount
            && aiEditWasFrom == aiEditWasTo && aiEditWasExtras.All(extra => extra.Caret == extra.Anchor))
        {
            var carets = new List<(int From, int To, int Caret)> { (AiEditOffset(aiEditLines, aiEditWasFrom), AiEditOffset(aiEditLines, aiEditWasTo), AiEditOffset(aiEditLines, aiEditWasFrom)) };
            foreach (UITextSelection extra in aiEditWasExtras)
                carets.Add((AiEditOffset(aiEditLines, extra.Caret), AiEditOffset(aiEditLines, extra.Caret), AiEditOffset(aiEditLines, extra.Caret)));
            (List<(int Start, int End)> narrowed, int narrowedPrimary) = HexAiEditGlue.Targets(aiEditText, carets, 0, lineOnly: true);
            if (narrowed.Count > 0)
            {
                aiEditTargets = narrowed;
                aiEditPrimary = narrowedPrimary;
                (aiEditStart, aiEditEnd) = narrowed[narrowedPrimary];
            }
        }

        string? why = null;
        AiEditModel? model = localAi?.ResolveEditModel(settings, out why);
        if (model is null)
        {
            AiEditFail(Said("ai_edit.problem_" + (why ?? "no_model")), setUp: true);
            return;
        }
        aiEditModel = model;

        // @file and @diagnostics typed in the instruction count as if they had been picked
        Dictionary<string, string>? workspaceByName = null;
        bool IsWorkspaceFile(string candidate)
        {
            if (workspaceByName is null)
            {
                workspaceByName = new Dictionary<string, string>(PlatformPaths.Comparer);
                foreach (string file in AllWorkspaceFiles())
                    workspaceByName[Relative(file)] = file;
            }
            return workspaceByName.ContainsKey(candidate)
                || workspaceByName.Keys.Any(key => key.EndsWith("/" + candidate, PlatformPaths.Comparison) || key.EndsWith("\\" + candidate, PlatformPaths.Comparison));
        }
        (string said, List<string> typedFiles, bool typedDiagnostics) = InstructMentions.Parse(aiEditInstruction, IsWorkspaceFile);
        if (said.Length > 0)
            aiEditInstruction = said;
        foreach (string file in typedFiles)
        {
            if (!aiEditFiles.Contains(file, StringComparer.OrdinalIgnoreCase))
                aiEditFiles.Add(file);
        }
        aiEditDiagnostics |= typedDiagnostics;

        string language = PredictionLanguage(new PredictionTarget(aiEditDocument!, editor));
        FlushPredictionHistory();
        IReadOnlyList<PredictionEvent> events = predictionSession?.Engine.History.Events(aiEditPath) ?? [];
        List<InstructContext> context = AiEditContextBlocks();
        // One request for each target, the same but for the target and its problems; the earlier turns of a refinement only for one target
        var requests = new List<InstructRequest>();
        foreach ((int from, int to) in aiEditTargets)
        {
            requests.Add(new InstructRequest(aiEditPath, language, aiEditText, from, to, aiEditInstruction, events, AiEditProblemsFor(from, to),
                aiEditTargets.Count == 1 ? aiEditEarlier : [], context));
        }
        InstructRequest request = requests[aiEditPrimary];
        aiEditRequests = requests;
        aiEditParts = [];
        aiEditRequest = request;

        bool thinks = model.Thinks && settings.AiEditThinking;
        PredictionTuning given = settings.TuningFor(LocalAiRole.Chat);
        PredictionTuning tuning = given with
        {
            Temperature = temperature ?? (given.Temperature > 0 ? given.Temperature : AI_EDIT_TEMPERATURE),
            Thinking = thinks ? PredictionTuning.THINK_ON : PredictionTuning.THINK_OFF,
        };
        int maxTokens = requests.Max(each => InstructEditFormat.MaxTokens(each, thinks));
        if (settings.AiEditMaxTokens > 0)
            maxTokens = Math.Max(maxTokens, settings.AiEditMaxTokens);

        // Hex's own llama-server is started if it isn't, and waited for
        bool server = model.Provider == PredictionProviders.LLAMACPP;
        string? apiKey = server || model.Provider == PredictionProviders.OLLAMA ? null : model.ApiKey;
        IChatStreamer? streamer = ChatStreams.Make(model.Provider, model.Url, model.Model, apiKey, tuning, maxTokens);
        if (streamer is null)
        {
            AiEditFail(Said("ai_edit.problem_not_set_up"), setUp: true);
            return;
        }

        if (server)
        {
            if (settings.LlamaCppConfig is null || localAi is null)
            {
                AiEditFail(Said("ai_edit.problem_not_set_up"), setUp: true);
                return;
            }
            if (localAi.ServerState is not (LlamaCppServerState.Ready or LlamaCppServerState.Starting))
                localAi.StartLlamaServer();
        }

        List<List<ChatTurn>> conversations = [.. requests.Select(each => InstructEditFormat.Build(each, settings.EditPredictionsSystemPrompt))];
        aiEditAsked = conversations[aiEditPrimary][^1];
        aiEditAnswer = string.Empty;
        aiEditResult = null;
        int primary = aiEditPrimary;

        var cancel = aiEditCts = new CancellationTokenSource();
        CancellationToken token = cancel.Token;
        var live = aiEditLive = new AiEditLive { WaitingForServer = server, Total = requests.Count };
        int run = ++aiEditRun;
        aiEditStarted = Stopwatch.GetTimestamp();
        linkAiQueuedAt = null;
        string serverFailed = Said("ai_edit.problem_server");
        ILocalAiModuleService? llamaService = server ? localAi : null;

        // Back on the editor's thread: where the editor was left selecting the target stays until the review
        AiEditSelectTargets(editor.Document);
        Enter(AiEditState.Working, aiEditInstruction);

        _ = Task.Run(async () =>
        {
            var parts = new List<InstructParsed?>();
            string? error = null, raw = string.Empty;
            try
            {
                if (llamaService is not null)
                {
                    var (ready, problem) = await llamaService.EnsureLlamaServerReadyAsync(byHand: true, token).ConfigureAwait(false);
                    if (!ready)
                        throw new InvalidOperationException(problem is { Length: > 0 } problemText ? problemText : serverFailed);
                    live.WaitingForServer = false;
                }

                // One target after the other: one card holds one model, and the server keeps the prompt's start (system, file,
                // context, recent edits) from one request to the next
                for (int index = 0; index < requests.Count; index++)
                {
                    InstructRequest each = requests[index];
                    live.Index = index;
                    live.Thinking = live.Answer = live.Lines = 0;
                    InstructParsed? result = null;
                    var answer = new StringBuilder();
                    await foreach (ChatPiece piece in streamer.Stream(conversations[index], token).ConfigureAwait(false))
                    {
                        if (piece.Thinking)
                        {
                            live.Thinking++;
                            continue;
                        }
                        live.Answer++;
                        answer.Append(piece.Text);
                        live.Lines = HexAiEditGlue.LinesWritten(answer.ToString());
                        InstructParsed parsed = InstructEditFormat.Parse(each, answer.ToString(), complete: false);
                        if (parsed.Done)
                        {
                            result = parsed;
                            break;
                        }
                    }
                    result ??= InstructEditFormat.Parse(each, answer.ToString(), complete: true);
                    parts.Add(result);
                    if (index == primary)
                        raw = answer.ToString();
                }
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch (Exception caught)
            {
                error = caught.Message;
            }
            finally
            {
                cancel.Dispose();
            }

            string primaryAnswer = raw;
            PostLink(() => AiEditAnswered(run, parts, primaryAnswer, error));
        });
    }

    // The request's thread finished: its answer, or what went wrong. Told apart from a run that was cancelled by its number
    private void AiEditAnswered(int run, List<InstructParsed?> parts, string raw, string? error)
    {
        if (run != aiEditRun || aiEditState != AiEditState.Working)
            return;
        aiEditCts = null;
        aiEditAnswer = raw;

        if (error is not null)
        {
            AiEditFail(error, setUp: false);
            return;
        }
        if (parts.Count != aiEditRequests.Count || parts.Any(part => part is null))
        {
            AiEditFail(Said("ai_edit.problem_no_code"), setUp: false);
            return;
        }

        // A target left as it was is no problem as long as another changed; any other problem ends the edit
        if (parts.FirstOrDefault(part => part!.Problem is { } p && p != InstructProblem.UNCHANGED) is { } failed)
        {
            AiEditFail(Said("ai_edit.problem_" + failed.Problem), setUp: false);
            return;
        }
        if (parts.All(part => part!.Problem is not null))
        {
            AiEditFail(Said("ai_edit.problem_" + parts[0]!.Problem), setUp: false);
            return;
        }
        aiEditParts = parts;
        aiEditResult = parts.First(part => part!.Problem is null);
        AiEditReview();
    }

    /* Reviewing */

    // The answer shown in place as the prediction diff, the bar where the box was
    private void AiEditReview()
    {
        if (aiEditEditor is not { } editor || aiEditResult is not { } result || aiEditRequest is null)
            return;
        UITextDocument text = editor.Document;
        if (text.Version != aiEditVersion && !AiEditSameText())
        {
            AiEditFail(Said("ai_edit.problem_changed"), setUp: false);
            return;
        }
        aiEditVersion = text.Version;

        // The selection gives way to the diff, the caret at the target's start
        text.MoveTo(HexPredictionGlue.Position(aiEditLines, aiEditStart));
        ClearShownPrediction();
        aiEditHandler = editor.OnPredictionEnded;
        editor.OnPredictionEnded = AiEditPredictionEnded;
        aiEditEnding = false;
        if (!AiEditShow())
        {
            editor.OnPredictionEnded = aiEditHandler;
            AiEditFail(Said("ai_edit.problem_no_fit"), setUp: false);
            return;
        }
        Enter(AiEditState.Reviewing, aiEditInstruction);
        if (AiEditEditorShown())
            editor.Focus();
    }

    // The edits given to the editor to show, false when they don't fit its text
    private bool AiEditShow()
    {
        if (aiEditEditor is not { } editor || aiEditResult is null || aiEditParts.Count != aiEditTargets.Count)
            return false;

        // The answers' edits are offsets into the text each request was sent with; the targets may have moved since. All of
        // them go to the editor as one prediction, so accepting is one undo step
        var parts = new List<IReadOnlyList<PredictionEdit>>();
        int delta = 0;
        int? after = null;
        for (int i = 0; i < aiEditParts.Count; i++)
        {
            if (aiEditParts[i] is not { Problem: null, Replacement: { } replacement } part)
                continue;
            (int start, int end) = aiEditTargets[i];
            int moved = start - aiEditRequests[i].TargetStart;
            parts.Add(moved == 0 ? part.Edits : HexAiEditGlue.Shift(part.Edits, moved));
            if (i == aiEditPrimary)
                after = start + delta + replacement.Length;
            delta += replacement.Length - (end - start);
        }
        if (HexAiEditGlue.Combine(parts) is not { } shifted)
            return false;
        UITextEdit[]? edits = HexPredictionGlue.Edits(shifted, aiEditLines);
        if (edits is null)
            return false;
        editor.SetPrediction(new UICodePrediction(edits, HexPredictionGlue.CaretAfter(shifted, aiEditLines, after)));
        return editor.HasPrediction;
    }

    // Whether the document's text is what it was when the request was made, an edit that was undone included
    private bool AiEditSameText()
    {
        if (aiEditEditor is not { } editor)
            return false;
        UITextDocument text = editor.Document;
        if (text.LineCount != aiEditLines.Length)
            return false;
        for (int i = 0; i < aiEditLines.Length; i++)
        {
            if (!string.Equals(text.LineAt(i), aiEditLines[i], StringComparison.Ordinal))
                return false;
        }
        return true;
    }

    // Retry: the same instruction again, with a little more temperature
    private void AiEditRetry()
    {
        if (aiEditState is not (AiEditState.Reviewing or AiEditState.Failed) || aiEditEditor is null)
            return;
        string instruction = aiEditInstruction;
        AiEditLetGoOfReview();
        RunAiEdit(instruction, AI_EDIT_RETRY_TEMPERATURE);
    }

    // Refine: the box again with the instruction kept, the question and the answer given to the model as the talk so far
    private void AiEditRefine()
    {
        if (aiEditState != AiEditState.Reviewing || aiEditEditor is not { } editor || aiEditAsked is not { } asked)
            return;
        // The talk so far is about one target's answer: with several, the refinement starts afresh
        var earlier = aiEditTargets.Count > 1 ? [] : new List<ChatTurn>(aiEditEarlier) { asked, new ChatTurn("assistant", aiEditAnswer) };
        string instruction = aiEditInstruction;
        AiEditLetGoOfReview();
        aiEditEarlier = earlier;
        AiEditSelectTargets(editor.Document);
        Enter(AiEditState.Asking, instruction);
    }

    /* Failing and ending */

    private void AiEditFail(string problem, bool setUp)
    {
        AiEditLetGoOfReview();
        CancelAiEdit();
        aiEditRun++;
        aiEditProblem = problem;
        aiEditSetUp = setUp;
        Enter(AiEditState.Failed, aiEditInstruction);
    }

    /* Every tick */

    /// <summary>Every tick: the commands made once, a run followed, the box kept under the target's first line.</summary>
    private void UpdateAiEdit()
    {
        EnsureAiEditCommands();
        if (aiEditState == AiEditState.Idle)
            return;

        // The document gone or another one on screen, the editor closed: nothing to hang the box from
        if (aiEditDocument is not { } at || aiEditEditor is not { } editor || !documents.Contains(at) || editor.Module is null || !HexModules.IsEnabled(HexModuleId.LocalAi))
        {
            AiEditClose(restore: false);
            return;
        }

        UITextDocument text = editor.Document;
        // Typed in elsewhere meanwhile: the target is found again by its text and everything moves with it; only a change
        // to the target itself (or its text gone) ends the edit. The editor let go of the diff when it was typed in, shown again
        if (aiEditState is AiEditState.Working or AiEditState.Reviewing && (text.Version != aiEditVersion || aiEditReshow))
        {
            bool reshow = aiEditState == AiEditState.Reviewing;
            aiEditReshow = false;
            if (!AiEditRebase() || reshow && !AiEditShow())
            {
                AiEditFail(Said("ai_edit.problem_changed"), setUp: false);
                return;
            }
        }

        if (aiEditState == AiEditState.Working && aiEditStatus is { } status && aiEditLive is { } live)
        {
            string said = AiEditProgressText(live);
            if (said != aiEditStatusShown)
            {
                aiEditStatusShown = said;
                status.Text = said;
            }
        }

        AiEditPlace(editor);
    }

    // What the progress line says: the model loading, thinking with its seconds, writing with its lines
    private string AiEditProgressText(AiEditLive live)
    {
        string model = aiEditModel?.Title ?? string.Empty;
        if (live.WaitingForServer)
            return "$(loading~spin) " + Said("ai_edit.progress_server");
        string seconds = HexAiEditGlue.Seconds(Stopwatch.GetElapsedTime(aiEditStarted).TotalSeconds);
        string of = live.Total > 1
            ? Said("ai_edit.progress_of", ("n", (live.Index + 1).ToString(System.Globalization.CultureInfo.InvariantCulture)),
                ("total", live.Total.ToString(System.Globalization.CultureInfo.InvariantCulture))) + " · "
            : string.Empty;
        // A linked device's model with this edit in line behind its other chats: its place, until the first piece comes back
        if (aiEditModel is { } linked && LinkAiDeviceOf(linked) is { } linkedDevice && linkAiQueuedAt is { Place: >= 2 } queued
            && live.Thinking + live.Answer == 0)
            return "$(loading~spin) " + of + Said("ai_edit.progress_queued", ("device", LinkTalkLiteral(linkedDevice)), ("place", Ordinal(queued.Place)), ("seconds", seconds));
        return "$(loading~spin) " + of + HexAiEditGlue.ProgressOf(aiEditModel?.Swaps == true, live.Thinking, live.Answer) switch
        {
            AiEditProgress.Loading => Said("ai_edit.progress_loading", ("model", LinkTalkLiteral(model)), ("seconds", seconds)),
            AiEditProgress.Waiting => Said("ai_edit.progress_waiting", ("seconds", seconds)),
            AiEditProgress.Thinking => Said("ai_edit.progress_thinking", ("seconds", seconds)),
            _ => Said("ai_edit.progress_writing", ("lines", live.Lines.ToString(System.Globalization.CultureInfo.InvariantCulture))),
        };
    }
}
