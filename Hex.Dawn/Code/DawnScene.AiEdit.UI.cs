using System.Numerics;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    // The box put under the target's first line (above it while reviewing, so the diff stays in sight), inside the code's area
    private void AiEditPlace(CodeEditor editor)
    {
        if (editor.Module is not { } from)
            return;
        // Only over the editor it runs in: another tab, layout or face, the editor collapsed or covered, and the box and its
        // gap are gone until it's back (the request goes on)
        if (!HexAiEditGlue.CardVisible(aiEditDocument == document, editor.VisibleInHierarchy, (0, 0, 1, 1), (0, 0, 1, 1)))
        {
            AiEditHideCard(editor);
            return;
        }
        // The panel is made by AiEditBuild, which only runs from here: made on the first placing
        if (aiEditPanel is null)
            AiEditBuild(Math.Clamp(editor.CodeBounds.Max.X - editor.CodeBounds.Min.X - 12.0f, AI_EDIT_MIN_WIDTH, AI_EDIT_MAX_WIDTH));
        if (aiEditPanel is not { } panel)
            return;
        if (editor.CaretLineHeight <= 0.0f)
        {
            // Not laid out yet: tried again next tick rather than left unseen
            panel.Visible = false;
            return;
        }

        UIRect area = editor.CodeBounds;
        Vector2 a = chrome.ToLocal(from.ToWorld(area.Min)), b = chrome.ToLocal(from.ToWorld(area.Max));
        Vector2 low = Vector2.Min(a, b), high = Vector2.Max(a, b);
        UIRect visibleArea = chrome.Root.Bounds;
        if (!HexAiEditGlue.CardVisible(true, true, (low.X, low.Y, high.X, high.Y),
                (Math.Min(visibleArea.Min.X, visibleArea.Max.X), Math.Min(visibleArea.Min.Y, visibleArea.Max.Y), Math.Max(visibleArea.Min.X, visibleArea.Max.X), Math.Max(visibleArea.Min.Y, visibleArea.Max.Y))))
        {
            AiEditHideCard(editor);
            return;
        }

        float width = Math.Clamp(high.X - low.X - 12.0f, AI_EDIT_MIN_WIDTH, AI_EDIT_MAX_WIDTH);
        if (aiEditContent is null || MathF.Abs(width - aiEditWidth) > 1.0f || Skin != aiEditSkin)
            AiEditBuild(width);

        // A gap kept open in the code for the box, the lines under it pushed down so nothing is covered: over the target's
        // first line while asking and working (it works at line 1 too), under the last line of the diff while reviewing
        // (or of the target, with no diff yet), at the end of the file too. The box sits in it exactly and follows the scroll
        float height = panel.Size.Y;
        bool review = aiEditState == AiEditState.Reviewing;
        int first = HexPredictionGlue.Position(aiEditLines, aiEditStart).Line;
        int last = HexPredictionGlue.Position(aiEditLines, Math.Max(aiEditStart, aiEditEnd - 1)).Line;
        // With several targets the gap is the primary target's, not the end of the whole prediction
        int diffLast = aiEditTargets.Count > 1 ? AiEditPrimaryDiffLine(last) : editor.PredictionLastLine;
        editor.SetBlockSpace(AI_EDIT_BLOCK, review ? Math.Max(last, diffLast) : first, above: !review, height + AI_EDIT_GAP_PAD * 2.0f);
        if (aiEditGapFor != aiEditState)
        {
            aiEditGapFor = aiEditState;
            editor.RevealBlockSpace(AI_EDIT_BLOCK);
        }

        // Not laid out yet, or the gap not wholly in sight (scrolled off an edge): the box waits rather than float over the tabs
        if (!editor.BlockSpaceBounds(AI_EDIT_BLOCK, out UIRect gap))
        {
            panel.Visible = false;
            return;
        }
        Vector2 g1 = chrome.ToLocal(from.ToWorld(gap.Min)), g2 = chrome.ToLocal(from.ToWorld(gap.Max));
        Vector2 gapLow = Vector2.Min(g1, g2), gapHigh = Vector2.Max(g1, g2);
        float top = gapHigh.Y - AI_EDIT_GAP_PAD;
        if (top > high.Y + 0.5f || top - height < low.Y - 0.5f)
        {
            panel.Visible = false;
            return;
        }

        if (panel.Parent != chrome.Root)
        {
            panel.Parent?.Remove(panel);
            panel.Anchor = Origin.TopLeft;
            panel.Pivot = Origin.TopLeft;
            chrome.Root.Add(panel);
        }
        panel.Visible = true;
        panel.Position = new Vector2(low.X + 6.0f - chrome.Root.Bounds.Min.X, top - chrome.Root.Bounds.Max.Y);
    }

    // The box taken off the screen and its gap given back, the edit itself going on; both come back when the editor is shown
    private void AiEditHideCard(CodeEditor editor)
    {
        if (aiEditPanel is { } panel)
            panel.Visible = false;
        editor.ClearBlockSpace(AI_EDIT_BLOCK);
        aiEditGapFor = AiEditState.Idle;
    }

    // The last line of the document the primary target's own edits reach, at least the given line
    private int AiEditPrimaryDiffLine(int atLeast)
    {
        if (aiEditPrimary >= aiEditParts.Count || aiEditPrimary >= aiEditTargets.Count || aiEditParts[aiEditPrimary] is not { } part)
            return atLeast;
        int moved = aiEditTargets[aiEditPrimary].Start - aiEditRequests[aiEditPrimary].TargetStart;
        int line = atLeast;
        foreach (PredictionEdit edit in part.Edits)
            line = Math.Max(line, HexPredictionGlue.Position(aiEditLines, Math.Clamp(edit.End + moved, 0, aiEditText.Length)).Line);
        return line;
    }

    /* The box */

    // Moves to a state, the box made again for it. The field keeps the keyboard in every state but reviewing
    private void Enter(AiEditState state, string instruction)
    {
        aiEditState = state;
        aiEditWalk = -1;
        aiEditStatusShown = string.Empty;
        aiEditField ??= MakeAiEditField();
        aiEditField.Text = instruction;
        aiEditField.ReadOnly = state != AiEditState.Asking;
        // The last state's rows taken down with it, else they stay under the new ones (the chips behind the progress line)
        if (aiEditContent is { } old)
            aiEditPanel?.Remove(old);
        aiEditContent = null;
        if (aiEditEditor is { Module: not null } editor)
            AiEditPlace(editor);
        if (state != AiEditState.Reviewing && AiEditEditorShown())
            aiEditField.Focus();
    }

    // Whether the editor the edit runs in is the one on screen and visible, where its keyboard and card belong
    private bool AiEditEditorShown() => aiEditEditor is { } editor && aiEditDocument == document && editor.VisibleInHierarchy;

    // The box made again for what it holds now (a chip added or taken out), as a change of state does
    private void AiEditRebuildBox()
    {
        if (aiEditContent is { } old)
            aiEditPanel?.Remove(old);
        aiEditContent = null;
        if (aiEditEditor is { Module: not null } editor)
            AiEditPlace(editor);
        aiEditField?.Focus();
    }

    // @ typed in the field: a list of the workspace's files (quick open's) and @diagnostics to pick the context from
    private void AiEditPickContext()
    {
        var choices = new List<UIChoice>
        {
            new("@diagnostics", () => AiEditAddContext(null))
            {
                Detail = Said("ai_edit.mention_diagnostics_detail"), Icon = "lightbulb", Id = "@diagnostics"
            },
        };
        foreach (string file in AllWorkspaceFiles())
        {
            if (IsPicture(file) || !UIFileKinds.IsText(file) || !PredictionAllowed(file))
                continue;
            try
            {
                if (new FileInfo(file).Length > PredictionPrivacy.MOST_BYTES)
                    continue;
            }
            catch (IOException)
            {
                continue;
            }
            catch (UnauthorizedAccessException)
            {
                continue;
            }
            string shown = Relative(file);
            string folder = Path.GetDirectoryName(shown)?.Replace('\\', '/') ?? string.Empty;
            choices.Add(new UIChoice(Path.GetFileName(shown), () => AiEditAddContext(shown))
            {
                Detail = folder, Icon = HexExplorer.FileIcon(file), IconColor = explorer.FileIconColor(file), Id = shown
            });
        }
        ChooseAt(Said("ai_edit.mention_title"), Said("ai_edit.mention_prompt"), choices, aiEditField is { } field ? AnchorOf(field) : null,
            escaped: () => aiEditField?.Focus());
    }

    // A file (or, with null, the diagnostics) added to the context, the @ that asked for it taken out of the field
    private void AiEditAddContext(string? file)
    {
        if (aiEditState != AiEditState.Asking)
            return;
        if (file is null)
            aiEditDiagnostics = true;
        else if (!aiEditFiles.Contains(file, StringComparer.OrdinalIgnoreCase))
            aiEditFiles.Add(file);
        if (aiEditField is { } field)
            field.Text = InstructMentions.WithoutTyping(field.Text);
        AiEditRebuildBox();
    }

    // The files added to the edit as the prompt carries them, each capped to its tokens and cut round the target's names when long
    private List<InstructContext> AiEditContextBlocks()
    {
        var blocks = new List<InstructContext>();
        if (aiEditFiles.Count == 0)
            return blocks;

        var byName = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (string file in AllWorkspaceFiles())
            byName[Relative(file)] = file;
        List<string> terms = InstructMentions.Terms(string.Join('\n', aiEditTargets.Select(target => aiEditText[target.Start..target.End])));
        foreach (string name in aiEditFiles)
        {
            string? path = byName.TryGetValue(name, out string? found) ? found
                : byName.FirstOrDefault(pair => pair.Key.EndsWith("/" + name, StringComparison.OrdinalIgnoreCase) || pair.Key.EndsWith("\\" + name, StringComparison.OrdinalIgnoreCase)).Value;
            if (path is null || IsPicture(path) || !UIFileKinds.IsText(path))
                continue;
            try
            {
                long length = new FileInfo(path).Length;
                if (length > PredictionPrivacy.MOST_BYTES || !PredictionAllowed(path, length) || SniffLooksBinary(path))
                    continue;
                string content = File.ReadAllText(path);
                if (content.Contains('\0'))
                    continue;
                blocks.Add(new InstructContext(name, InstructMentions.Cap(content, terms)));
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
        }
        return blocks;
    }

    private TextBox MakeAiEditField()
    {
        var field = new TextBox
        {
            Placeholder = Said("ai_edit.placeholder"), TextScale = 0.14f, MaxLength = 600, Anchor = Origin.Left,
            Tooltip = Said("ai_edit.field_tip")
        };
        field.OnSubmitted = text =>
        {
            if (aiEditState == AiEditState.Asking)
                RunAiEdit(text);
            else if (aiEditState == AiEditState.Failed)
                AiEditRetry();
        };
        field.OnChanged = text =>
        {
            if (aiEditWalk >= 0 && (aiEditWalk >= aiEditRecent.Count || aiEditRecent[aiEditWalk] != text))
                aiEditWalk = -1;
            // An @ that starts a word opens the list of what to add
            if (aiEditState == AiEditState.Asking && InstructMentions.Typing(text) is { Length: 0 })
                AiEditPickContext();
        };
        field.TakeKey = key =>
        {
            switch (key)
            {
                case UIKeyboard.ESCAPE:
                    AiEditClose(restore: true);
                    return true;
                case UIKeyboard.UP or UIKeyboard.DOWN when aiEditState == AiEditState.Asking && aiEditRecent.Count > 0:
                    if (aiEditWalk < 0)
                        aiEditDraft = field.Text;
                    aiEditWalk = HexAiEditGlue.Walk(aiEditWalk, key == UIKeyboard.UP ? -1 : 1, aiEditRecent.Count);
                    field.Text = aiEditWalk >= 0 ? aiEditRecent[aiEditWalk] : aiEditDraft;
                    return true;
                default:
                    return false;
            }
        };
        return field;
    }

    // The width a text takes as a button's label
    private float AiEditWide(string text, float scale = 0.13f) =>
        Skin is { } skin ? MathF.Ceiling(skin.Font.MeasureLine(text, scale, Horizon.UI.Drawing.UITextStyle.None, default) + skin.ButtonPadding.Total.X + 12.0f) : 96.0f;

    private Button AiEditButton(string label, Action pressed, string tip = "", bool primary = false, bool flat = false)
    {
        var button = new Button
        {
            Label = label, LabelScale = 0.13f, Size = new Vector2(AiEditWide(label), 24), Anchor = Origin.Left, Tooltip = tip,
            Primary = primary, OnPressed = pressed
        };
        if (flat)
        {
            button.Style = "button_flat";
            button.Animated = false;
        }
        return button;
    }

    // The panel and what's in it for the state, made again when the state, the width or the skin changes
    private void AiEditBuild(float width)
    {
        aiEditWidth = width;
        aiEditSkin = Skin;
        Panel panel = aiEditPanel ??= new Panel { Anchor = Origin.TopLeft, Pivot = Origin.TopLeft, Radius = 6, Visible = false, Clip = true };
        if (Skin is { } skin)
        {
            panel.Color = skin.Palette.Panel with { W = 1 };
            panel.Outline = skin.BorderColor;
        }
        if (aiEditContent is { } old)
            panel.Remove(old);
        aiEditField?.Parent?.Remove(aiEditField);

        float inner = width - 16.0f;
        var content = new StackPanel { Direction = UIDirection.Vertical, Spacing = 4, Padding = new UIEdges(8, 6, 8, 6) };
        StackPanel Row(float height) => new() { Direction = UIDirection.Horizontal, Spacing = 6, Size = new Vector2(inner, height) };
        Label Note(string text, float wide, float height = 18) => new()
        {
            Text = text, Align = Origin.Left, Anchor = Origin.Left, TextScale = 0.125f, Size = new Vector2(wide, height), Dim = true
        };

        TextBox field = aiEditField ??= MakeAiEditField();
        float close = 26.0f, icon = 20.0f;
        Button Close() => AiEditButton("$(close)", () => AiEditClose(restore: true), Said(aiEditState == AiEditState.Working ? "ai_edit.cancel_tip" : "ai_edit.close_tip"), flat: true);
        float height;

        switch (aiEditState)
        {
            case AiEditState.Asking:
            {
                StackPanel top = Row(28);
                top.Add(Note("$(sparkle)", icon, 28));
                field.Size = new Vector2(inner - icon - close - 12.0f, 26);
                top.Add(field);
                Button x = Close();
                x.Size = new Vector2(close, 24);
                top.Add(x);
                content.Add(top);

                // What was added with @, each a chip that takes itself out when pressed
                bool added = aiEditFiles.Count > 0 || aiEditDiagnostics;
                if (added)
                {
                    StackPanel context = Row(24);
                    float room = inner;
                    if (aiEditDiagnostics)
                    {
                        Button chip = AiEditButton("@diagnostics $(close)", () => { aiEditDiagnostics = false; AiEditRebuildBox(); },
                            Said("ai_edit.chip_remove", ("name", "diagnostics")), flat: true);
                        room -= chip.Size.X + 6.0f;
                        context.Add(chip);
                    }
                    foreach (string file in aiEditFiles)
                    {
                        string chosen = file;
                        Button chip = AiEditButton("@" + Path.GetFileName(chosen) + " $(close)", () => { aiEditFiles.Remove(chosen); AiEditRebuildBox(); },
                            Said("ai_edit.chip_remove", ("name", LinkTalkLiteral(chosen))), flat: true);
                        if (chip.Size.X > room)
                            break;
                        room -= chip.Size.X + 6.0f;
                        context.Add(chip);
                    }
                    content.Add(context);
                }

                StackPanel chips = Row(24);
                bool problems = AiEditAnyProblems();
                foreach (string action in HexAiEditGlue.QuickActions)
                {
                    if (action == "fix" && !problems)
                        continue;
                    string chosen = action;
                    chips.Add(AiEditButton(Said("ai_edit.action_" + chosen), () => RunAiEdit(HexAiEditGlue.Instruction(chosen)),
                        Said("ai_edit.action_tip", ("what", HexAiEditGlue.Instruction(chosen))), flat: true));
                }
                content.Add(chips);

                StackPanel foot = Row(20);
                string? why = null;
                if (localAi?.ResolveEditModel(settings, out why) is { } model)
                    // The model as a chip: pressed it opens the picker for the chat role
                {
                    Button chip = null!;
                    chip = AiEditButton(AiEditModelText(model),
                        () => PickModelFor(LocalAiRole.Chat, AnchorOf(chip), () => aiEditField?.Focus()), Said("local_ai_picker.title_chat"), flat: true);
                    foot.Add(chip);
                    if (aiEditTargets.Count > 1 && inner - chip.Size.X - 6.0f > 60.0f)
                        foot.Add(Note(Said("ai_edit.selections", ("count", aiEditTargets.Count.ToString(System.Globalization.CultureInfo.InvariantCulture))), inner - chip.Size.X - 6.0f));
                }
                else
                {
                    string said = Said("ai_edit.problem_" + (why ?? "no_model"));
                    float wide = AiEditWide(Said("ai_edit.set_up"));
                    foot.Add(Note(LinkTalkLiteral(said), inner - wide - 6.0f));
                    foot.Add(AiEditButton(Said("ai_edit.set_up"), AiEditSetUpModel, flat: true));
                }
                content.Add(foot);
                height = 6 + 28 + 4 + 24 + 4 + 20 + 6 + (added ? 28 : 0);
                break;
            }
            case AiEditState.Working:
            {
                StackPanel row = Row(28);
                float status = MathF.Min(260.0f, inner * 0.5f);
                aiEditStatus = Note(string.Empty, status, 28);
                aiEditStatus.TextScale = 0.13f;
                aiEditStatus.Dim = false;
                row.Add(aiEditStatus);
                field.Size = new Vector2(inner - status - close - 12.0f, 26);
                row.Add(field);
                Button x = Close();
                x.Size = new Vector2(close, 24);
                row.Add(x);
                content.Add(row);
                height = 6 + 28 + 6;
                break;
            }
            case AiEditState.Reviewing:
            {
                StackPanel row = Row(28);
                int added = 0, removed = 0;
                for (int i = 0; i < aiEditParts.Count && i < aiEditRequests.Count; i++)
                {
                    if (aiEditParts[i]?.Replacement is { } replacement)
                    {
                        (int more, int fewer) = HexAiEditGlue.Lines(aiEditRequests[i].Target, replacement);
                        added += more;
                        removed += fewer;
                    }
                }
                string counted = Said("ai_edit.lines_changed", ("added", added.ToString(System.Globalization.CultureInfo.InvariantCulture)),
                    ("removed", removed.ToString(System.Globalization.CultureInfo.InvariantCulture)));
                row.Add(Note(LinkTalkLiteral(counted), AiEditWide(counted, 0.125f), 28));
                row.Add(AiEditButton(Said("ai_edit.accept"), AiEditAccept, Said("ai_edit.accept_tip"), primary: true));
                row.Add(AiEditButton(Said("ai_edit.reject"), () => AiEditClose(restore: true), Said("ai_edit.reject_tip")));
                row.Add(AiEditButton(Said("ai_edit.retry"), AiEditRetry, Said("ai_edit.retry_tip")));
                row.Add(AiEditButton(Said("ai_edit.refine"), AiEditRefine, Said("ai_edit.refine_tip")));
                content.Add(row);
                height = 6 + 28 + 6;
                break;
            }
            default:
            {
                StackPanel top = Row(28);
                top.Add(Note("$(warning)", icon, 28));
                field.Size = new Vector2(inner - icon - close - 12.0f, 26);
                top.Add(field);
                Button x = Close();
                x.Size = new Vector2(close, 24);
                top.Add(x);
                content.Add(top);

                content.Add(new Label
                {
                    Text = LinkTalkLiteral(aiEditProblem), Align = Origin.TopLeft, Wrap = true, TextScale = 0.13f, Size = new Vector2(inner, 34)
                });

                StackPanel buttons = Row(24);
                buttons.Add(AiEditButton(Said("ai_edit.retry"), AiEditRetry, Said("ai_edit.retry_tip"), primary: !aiEditSetUp));
                if (aiEditSetUp)
                    buttons.Add(AiEditButton(Said("ai_edit.set_up"), AiEditSetUpModel, primary: true));
                content.Add(buttons);
                height = 6 + 28 + 4 + 34 + 4 + 24 + 6;
                break;
            }
        }

        content.Size = new Vector2(width, height);
        panel.Size = new Vector2(width, height);
        panel.Add(content);
        aiEditContent = content;
    }
}
