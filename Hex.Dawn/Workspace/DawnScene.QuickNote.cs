using System.Globalization;
using System.Numerics;

using Hex.Shell;

using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

/// <summary>Parsed clickable code reference token inside Quick Note, such as <c>[PlayerController.cs:24]</c>.</summary>
internal readonly record struct QuickNoteLink(string FileName, int Line, string Display);

// macOS Quick Note scratchpad & safe bottom-right Hot Corner.
// Dwelling 0.16s inside the bottom-right 14x14 corner reveals a translucent Liquid Glass peek chip;
// clicking it or pressing Ctrl+K N toggles a floating scratchpad persisted to quick_note.md (in-memory
// during self-tests) with clickable [FileName:Line] jump-back chips positioned cleanly above active toasts.
internal sealed partial class DawnScene
{
    private const int QUICK_NOTE_Z = 46;
    private const float QUICK_NOTE_CORNER_SIZE = 14.0f;
    private const float QUICK_NOTE_DWELL_SECONDS = 0.16f;
    private const float QUICK_NOTE_CARD_WIDTH = 368.0f;
    private const float QUICK_NOTE_CARD_HEIGHT = 262.0f;
    private const float QUICK_NOTE_PEEK_WIDTH = 124.0f;
    private const float QUICK_NOTE_PEEK_HEIGHT = 30.0f;
    private const float QUICK_NOTE_RIGHT_MARGIN = UIScrollBar.WIDTH + 14.0f;
    private const float QUICK_NOTE_SAVE_DEBOUNCE = 0.45f;

    private string? quickNotePath;
    private bool quickNoteLoaded;
    private bool quickNoteOpen;
    private bool quickNoteClosing;
    private bool quickNotePeekVisible;
    private bool quickNotePeekClosing;
    private float quickNoteCornerDwell;
    private bool quickNoteSaveDirty;
    private float quickNoteSaveTimer;
    private int quickNoteLastVersion = -1;
    private float quickNoteLastBottomY = -1.0f;

    private readonly List<QuickNoteLink> quickNoteLinks = [];

    private UISpring quickNoteScaleSpring = new(0.88f);
    private UISpring quickNoteOpacitySpring = new(0.0f);
    private UISpring2D quickNoteOffsetSpring = new(Vector2.Zero);
    private UISpring quickNotePeekSpring = new(0.0f);
    private UIComponent? quickNoteFocusBefore;

    private QuickNoteCardPanel? quickNoteCard;
    private Panel? quickNoteHeader;
    private Panel? quickNoteBody;
    private CodeEditor? quickNoteEditor;
    private ScrollPanel? quickNoteChipScroll;
    private StackPanel? quickNoteChipRow;
    private Panel? quickNotePeekChip;

    /// <summary>Whether the Quick Note floating scratchpad card is currently open.</summary>
    internal bool IsQuickNoteOpen => quickNoteOpen;

    /// <summary>Whether the Quick Note card is currently playing its diagonal spring exit toward the hot corner.</summary>
    internal bool IsQuickNoteClosing => quickNoteClosing;

    /// <summary>Number of unique clickable code link chips parsed from the current Quick Note text.</summary>
    internal int QuickNoteLinkCount => quickNoteLinks.Count;

    /// <summary>Registers the Quick Note command (Ctrl+K N) and configures persistence.</summary>
    private void BuildQuickNote()
    {
        quickNotePath = options.SelfTest ? null : HexFiles.Kept("quick_note.md");

        // Ctrl+K N is verified conflict-free across Hex.Dawn and SelfTest suites (Ctrl+K Q is tested as unbound
        // in DawnScene.SelfTest.KeysTable.cs, and this avoids macOS system Cmd+Option+Q).
        MenuItem noteCommand = commands.Add("View/panels", "Quick Note", ToggleQuickNote, "Ctrl+K N", "note", UIKeyUse.BoundWhileTyping);
        noteCommand.PaletteOnly = true;
        noteCommand.IsChecked = () => IsQuickNoteOpen;
    }

    /// <summary>Returns whether <paramref name="pointerLocal"/> lies inside the bottom-right 14x14 Hot Corner of <paramref name="frame"/>.</summary>
    internal static bool IsInQuickNoteHotCorner(UIRect frame, Vector2 pointerLocal) =>
        !frame.IsEmpty
        && pointerLocal.X >= frame.Max.X - QUICK_NOTE_CORNER_SIZE
        && pointerLocal.X <= frame.Max.X
        && pointerLocal.Y >= frame.Min.Y
        && pointerLocal.Y <= frame.Min.Y + QUICK_NOTE_CORNER_SIZE;

    /// <summary>Computes the vertical offset from the bottom of the window so Quick Note clears the status bar and any active toast cards.</summary>
    internal static float ComputeQuickNoteBottomY(UIRect frame, float statusBarHeight, UIRect? toastsBounds, int activeToastCount)
    {
        float baseY = MathF.Max(36.0f, statusBarHeight + 12.0f);
        if (activeToastCount > 0 && toastsBounds is { IsEmpty: false } tb && !frame.IsEmpty)
            baseY = MathF.Max(baseY, tb.Max.Y - frame.Min.Y + 14.0f);
        return baseY;
    }

    /// <summary>Extracts deduplicated clickable <c>[FileName:Line]</c> code references from Quick Note text.</summary>
    internal static List<QuickNoteLink> ParseQuickNoteLinks(string? text)
    {
        var results = new List<QuickNoteLink>();
        if (string.IsNullOrEmpty(text))
            return results;

        var seen = new HashSet<(string File, int Line)>(QuickNoteLinkComparer.Instance);
        ReadOnlySpan<char> span = text.AsSpan();
        int i = 0;

        while (i < span.Length)
        {
            int open = span[i..].IndexOf('[');
            if (open < 0)
                break;
            open += i;

            int close = span[(open + 1)..].IndexOf(']');
            if (close < 0)
                break;
            close += open + 1;

            ReadOnlySpan<char> inside = span[(open + 1)..close];
            if (inside.IndexOfAny("\n\r[]".AsSpan()) >= 0)
            {
                i = open + 1;
                continue;
            }

            int colon = inside.LastIndexOf(':');
            if (colon > 0 && colon < inside.Length - 1)
            {
                ReadOnlySpan<char> fileSpan = inside[..colon].Trim();
                ReadOnlySpan<char> lineSpan = inside[(colon + 1)..].Trim();

                if (fileSpan.Length > 0
                    && fileSpan.IndexOfAny("<>\"|?*".AsSpan()) < 0
                    && int.TryParse(lineSpan, NumberStyles.None, CultureInfo.InvariantCulture, out int line)
                    && line >= 1)
                {
                    string file = fileSpan.ToString();
                    if (seen.Add((file, line)))
                    {
                        string shortName = Path.GetFileName(file);
                        if (string.IsNullOrEmpty(shortName))
                            shortName = file;
                        results.Add(new QuickNoteLink(file, line, $"{shortName}:{line}"));
                    }
                }
            }

            i = close + 1;
        }

        return results;
    }

    /// <summary>Toggles the floating Quick Note scratchpad open or closed.</summary>
    internal void ToggleQuickNote()
    {
        if (quickNoteOpen)
            CloseQuickNote();
        else
            ShowQuickNote();
    }

    /// <summary>Opens the floating translucent Quick Note card above active toasts.</summary>
    internal void ShowQuickNote()
    {
        if (quickNoteOpen)
        {
            quickNoteEditor?.Focus();
            return;
        }

        HideQuickNotePeek(instant: true);
        EnsureQuickNoteCard();
        EnsureQuickNoteLoaded();
        DressQuickNote();

        quickNoteFocusBefore = compositor.Focus;
        quickNoteOpen = true;
        quickNoteClosing = false;
        quickNoteCornerDwell = 0.0f;

        if (quickNoteCard is not null)
        {
            quickNoteCard.Closing = false;
            quickNoteCard.Enabled = true;
            if (quickNoteCard.Parent != chrome.Root)
                chrome.Root.Add(quickNoteCard);
            quickNoteCard.Visible = true;
        }

        PositionQuickNoteCard(force: true);
        RefreshQuickNoteChips();

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            quickNoteScaleSpring.Snap(1.0f);
            quickNoteOpacitySpring.Snap(1.0f);
            quickNoteOffsetSpring.Snap(Vector2.Zero);
        }
        else
        {
            quickNoteScaleSpring.Snap(0.88f);
            quickNoteScaleSpring.SetTarget(1.0f);
            quickNoteOpacitySpring.Snap(0.0f);
            quickNoteOpacitySpring.SetTarget(1.0f);
            quickNoteOffsetSpring.Snap(new Vector2(24.0f, -24.0f));
            quickNoteOffsetSpring.SetTarget(Vector2.Zero);
        }

        ApplyQuickNoteMotion();
        quickNoteEditor?.Focus();
        PlatformHaptics.Perform(HapticPattern.Generic);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Closes the Quick Note card synchronously and flushes any pending edits to disk (except in self-tests).</summary>
    internal void CloseQuickNote()
    {
        FlushQuickNoteToDisk();
        HideQuickNotePeek(instant: true);

        if (!quickNoteOpen && !quickNoteClosing)
            return;

        quickNoteOpen = false;
        quickNoteCornerDwell = 0.0f;
        quickNoteEditor?.CloseCompletion();

        UIComponent? restoreFocus = quickNoteFocusBefore;
        quickNoteFocusBefore = null;
        if (restoreFocus is { Module: not null, VisibleInHierarchy: true } && !ReferenceEquals(restoreFocus, quickNoteEditor))
            restoreFocus.Focus();

        if (quickNoteCard is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            DetachQuickNoteCard();
            quickNoteClosing = false;
            return;
        }

        quickNoteClosing = true;
        quickNoteCard.Closing = true;
        quickNoteCard.Enabled = false;
        quickNoteScaleSpring.SetTarget(0.88f);
        quickNoteOffsetSpring.SetTarget(new Vector2(24.0f, -24.0f));
        quickNoteOpacitySpring.SetTarget(0.0f);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Replaces the Quick Note buffer contents and refreshes link chips immediately.</summary>
    internal void SetQuickNoteText(string text)
    {
        EnsureQuickNoteCard();
        quickNoteLoaded = true;
        if (quickNoteEditor is null)
            return;

        quickNoteEditor.Text = text ?? string.Empty;
        quickNoteLastVersion = quickNoteEditor.Document.Version;
        RefreshQuickNoteChips();
    }

    /// <summary>Appends a clickable <c>[FileName:Line]</c> token for the currently active editor file and caret line.</summary>
    internal void AppendActiveCodeLinkToQuickNote()
    {
        EnsureQuickNoteCard();
        EnsureQuickNoteLoaded();
        if (quickNoteEditor is null)
            return;

        string fileName = document.Path is { Length: > 0 } path ? Path.GetFileName(path) : document.Name;
        int lineNumber = document.IsText ? document.Editor.Document.Caret.Line + 1 : 1;
        string token = $"[{fileName}:{lineNumber}]";

        string existing = quickNoteEditor.Text;
        string updated;
        if (string.IsNullOrEmpty(existing))
            updated = token + " ";
        else if (existing.EndsWith('\n') || existing.EndsWith(' '))
            updated = existing + token + " ";
        else
            updated = existing + "\n" + token + " ";

        quickNoteEditor.Text = updated;
        quickNoteLastVersion = quickNoteEditor.Document.Version;
        int lastLine = Math.Max(0, quickNoteEditor.Document.LineCount - 1);
        quickNoteEditor.GoTo(lastLine, quickNoteEditor.Document.LineAt(lastLine).Length);

        RefreshQuickNoteChips();
        ScheduleQuickNoteSave();
        PlatformHaptics.Perform(HapticPattern.Alignment);
    }

    /// <summary>Every tick: watches the bottom-right hot corner with zero idle allocations and steps Quick Note springs.</summary>
    private void UpdateQuickNote(float dt)
    {
        // Zero-allocation fast path when card and peek chip are both closed.
        if (!quickNoteOpen && !quickNoteClosing && !quickNotePeekVisible && !quickNotePeekClosing)
        {
            if (chrome.Dialog is not null || tabOverviewOpen || timeMachineOpen)
            {
                quickNoteCornerDwell = 0.0f;
                return;
            }

            Vector2 pointerLocal = chrome.ToLocal(compositor.Pointer.Position);
            if (!IsInQuickNoteHotCorner(chrome.Frame, pointerLocal))
            {
                quickNoteCornerDwell = 0.0f;
                return;
            }

            quickNoteCornerDwell += dt;
            if (quickNoteCornerDwell >= QUICK_NOTE_DWELL_SECONDS)
                ShowQuickNotePeek();
            return;
        }

        // Handle peek chip hover retention and retraction.
        if (quickNotePeekVisible || quickNotePeekClosing)
            UpdateQuickNotePeek(dt);

        if (!quickNoteOpen && !quickNoteClosing)
            return;

        if (quickNoteOpen)
        {
            if (Engine.Input?.Keyboard is { } keyboard && keyboard.WasPressed(Key.Escape))
            {
                if (quickNoteEditor is { CompletionOpen: true })
                    quickNoteEditor.CloseCompletion();
                else
                    CloseQuickNote();
                return;
            }

            PositionQuickNoteCard(force: false);

            if (quickNoteEditor is not null && quickNoteEditor.Document.Version != quickNoteLastVersion)
            {
                quickNoteLastVersion = quickNoteEditor.Document.Version;
                RefreshQuickNoteChips();
                ScheduleQuickNoteSave();
            }

            if (quickNoteSaveDirty)
            {
                quickNoteSaveTimer -= dt;
                if (quickNoteSaveTimer <= 0.0f)
                    FlushQuickNoteToDisk();
            }
        }

        if (quickNoteCard is null)
        {
            quickNoteClosing = false;
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (!animate)
        {
            quickNoteScaleSpring.Snap(quickNoteOpen ? 1.0f : 0.88f);
            quickNoteOffsetSpring.Snap(quickNoteOpen ? Vector2.Zero : new Vector2(24.0f, -24.0f));
            quickNoteOpacitySpring.Snap(quickNoteOpen ? 1.0f : 0.0f);
        }
        else
        {
            moving |= quickNoteScaleSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
            moving |= quickNoteOffsetSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            moving |= quickNoteOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
        }

        ApplyQuickNoteMotion();

        if (quickNoteClosing && !moving)
        {
            DetachQuickNoteCard();
            quickNoteClosing = false;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    private void ShowQuickNotePeek()
    {
        EnsureQuickNotePeekChip();
        DressQuickNote();

        quickNotePeekVisible = true;
        quickNotePeekClosing = false;

        if (quickNotePeekChip is not null && quickNotePeekChip.Parent != chrome.Root)
            chrome.Root.Add(quickNotePeekChip);
        if (quickNotePeekChip is not null)
            quickNotePeekChip.Visible = true;

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
            quickNotePeekSpring.Snap(1.0f);
        else
            quickNotePeekSpring.SetTarget(1.0f);

        ApplyQuickNotePeekMotion();
        Engine.WindowManager?.RequestSmooth();
    }

    private void HideQuickNotePeek(bool instant)
    {
        if (!quickNotePeekVisible && !quickNotePeekClosing)
            return;

        quickNotePeekVisible = false;
        quickNoteCornerDwell = 0.0f;

        if (instant || quickNotePeekChip is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            quickNotePeekSpring.Snap(0.0f);
            DetachQuickNotePeekChip();
            quickNotePeekClosing = false;
            return;
        }

        quickNotePeekClosing = true;
        quickNotePeekSpring.SetTarget(0.0f);
        Engine.WindowManager?.RequestSmooth();
    }

    private void UpdateQuickNotePeek(float dt)
    {
        if (quickNotePeekVisible)
        {
            Vector2 pointerLocal = chrome.ToLocal(compositor.Pointer.Position);
            bool inCorner = IsInQuickNoteHotCorner(chrome.Frame, pointerLocal);
            bool nearChip = quickNotePeekChip is { Visible: true } chip
                && !chip.Bounds.IsEmpty
                && new UIRect(chip.Bounds.Min - new Vector2(12.0f), chip.Bounds.Max + new Vector2(12.0f)).Contains(pointerLocal);
            if (!inCorner && !nearChip)
                HideQuickNotePeek(instant: false);
        }

        if (quickNotePeekChip is null)
        {
            quickNotePeekClosing = false;
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (!animate)
            quickNotePeekSpring.Snap(quickNotePeekVisible ? 1.0f : 0.0f);
        else
            moving = quickNotePeekSpring.Step(dt, response: 0.16f, dampingRatio: 0.86f, speedScale: speed);

        ApplyQuickNotePeekMotion();

        if (quickNotePeekClosing && !moving)
        {
            DetachQuickNotePeekChip();
            quickNotePeekClosing = false;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    private void EnsureQuickNotePeekChip()
    {
        if (quickNotePeekChip is not null)
            return;

        quickNotePeekChip = new Panel
        {
            Anchor = Origin.BottomRight,
            Pivot = Origin.BottomRight,
            ZOffset = QUICK_NOTE_Z,
            Size = new Vector2(QUICK_NOTE_PEEK_WIDTH, QUICK_NOTE_PEEK_HEIGHT),
            Padding = new UIEdges(6.0f, 2.0f),
            Lift = 14.0f,
            Clip = true
        };

        quickNotePeekChip.Add(new Button("$(note) Quick Note")
        {
            Fill = UIFill.Both,
            Style = "button_flat",
            LabelScale = 0.125f,
            Animated = false,
            Tooltip = "Open Quick Note",
            OnPressed = ShowQuickNote
        });
    }

    private void EnsureQuickNoteCard()
    {
        if (quickNoteCard is not null)
            return;

        quickNoteCard = new QuickNoteCardPanel
        {
            Anchor = Origin.BottomRight,
            Pivot = Origin.BottomRight,
            ZOffset = QUICK_NOTE_Z,
            Size = new Vector2(QUICK_NOTE_CARD_WIDTH, QUICK_NOTE_CARD_HEIGHT),
            Padding = new UIEdges(12.0f, 10.0f, 12.0f, 10.0f),
            Lift = 22.0f,
            Clip = false
        };

        var stack = quickNoteCard.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Both,
            Stretch = true,
            Spacing = 6.0f
        });

        quickNoteHeader = stack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 28.0f),
            Color = Vector4.Zero
        });

        quickNoteHeader.Add(new Label("$(note) Quick Note")
        {
            Bold = true,
            TextScale = 0.145f,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Align = Origin.Left
        });

        var actions = quickNoteHeader.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Right,
            Pivot = Origin.Right,
            Spacing = 6.0f
        });

        actions.Add(new Button("+ Link Code")
        {
            Style = "button_flat",
            LabelScale = 0.12f,
            Size = new Vector2(88.0f, 26.0f),
            Animated = false,
            Tooltip = "Insert [File:Line] reference for active editor",
            OnPressed = AppendActiveCodeLinkToQuickNote
        });

        actions.Add(new Button
        {
            Icon = "close",
            Style = "button_flat",
            Size = new Vector2(24.0f, 24.0f),
            Animated = false,
            Tooltip = "Close Quick Note",
            OnPressed = CloseQuickNote
        });

        quickNoteBody = stack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 178.0f),
            Padding = new UIEdges(8.0f, 6.0f, 8.0f, 6.0f),
            Clip = true
        });

        quickNoteEditor = quickNoteBody.Add(new CodeEditor
        {
            Fill = UIFill.Both,
            Color = Vector4.Zero,
            WordWrap = true,
            LineNumbers = false,
            Minimap = false,
            StickyScroll = false,
            CheckSyntax = false,
            TextScale = 0.13f,
            Font = codeEditing.codeFont,
            Highlighter = CodeLanguages.ForFile("quick_note.md"),
            CompletionSource = QuickNoteCompletions,
            CompletionTrigger = static ch => ch == '['
        });

        quickNoteChipScroll = stack.Add(new ScrollPanel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 24.0f),
            Color = Vector4.Zero,
            Clip = true
        });

        quickNoteChipRow = quickNoteChipScroll.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Spacing = 6.0f,
            Padding = new UIEdges(0.0f, 0.0f)
        });
    }

    private void DressQuickNote()
    {
        UISkin? skin = compositor.Skin;
        bool square = skin is not null && Square(skin);
        bool glassy = Glassy;
        float radius = square ? 0.0f : 14.0f;
        Vector4 border = skin?.BorderColor ?? new Vector4(1.0f, 1.0f, 1.0f, 0.14f);
        Vector4 crystalEdge = skin is not null && glassy && !square
            ? (skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.24f) : new Vector4(1.0f, 1.0f, 1.0f, 0.72f))
            : border;
        Vector4 panelBg = skin?.PanelColor ?? new Vector4(0.11f, 0.12f, 0.16f, 0.96f);
        Vector4 raisedBg = skin?.Palette.Raised ?? panelBg;
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.90f);

        if (quickNoteCard is not null)
        {
            quickNoteCard.Glass = glassy ? PopupGlass : null;
            quickNoteCard.Color = glassy ? panelBg with { W = 0.86f } : raisedBg with { W = 1.0f };
            quickNoteCard.Radius = radius;
            quickNoteCard.Outline = crystalEdge;
            quickNoteCard.Lift = 22.0f;
        }

        if (quickNoteBody is not null)
        {
            quickNoteBody.Color = glassy ? fieldBg with { W = 0.34f } : fieldBg with { W = 1.0f };
            quickNoteBody.Radius = square ? 0.0f : UICorners.Concentric(radius, 8.0f);
            quickNoteBody.Outline = border with { W = border.W * 0.6f };
        }

        if (quickNotePeekChip is not null)
        {
            quickNotePeekChip.Glass = glassy ? PopupGlass : null;
            quickNotePeekChip.Color = glassy ? panelBg with { W = 0.88f } : raisedBg with { W = 1.0f };
            quickNotePeekChip.Radius = square ? 0.0f : 12.0f;
            quickNotePeekChip.Outline = crystalEdge;
            quickNotePeekChip.Lift = 14.0f;
        }
    }

    private void PositionQuickNoteCard(bool force)
    {
        if (quickNoteCard is null)
            return;

        UIRect frame = chrome.Frame;
        float statusHeight = statusBar.Visible ? statusBar.Bounds.Height : 0.0f;
        float bottomY = ComputeQuickNoteBottomY(frame, statusHeight, toasts.Bounds, toasts.Cards.Count);

        if (!frame.IsEmpty)
        {
            float topBarHeight = top.Visible ? top.Bounds.Height : 0.0f;
            float maxBottomY = MathF.Max(36.0f, frame.Height - topBarHeight - QUICK_NOTE_CARD_HEIGHT - 16.0f);
            bottomY = MathF.Min(bottomY, maxBottomY);
        }

        if (!force && MathF.Abs(bottomY - quickNoteLastBottomY) < 0.5f)
            return;

        quickNoteLastBottomY = bottomY;
        quickNoteCard.Position = new Vector2(-QUICK_NOTE_RIGHT_MARGIN, bottomY);
    }

    private void ApplyQuickNoteMotion()
    {
        if (quickNoteCard is null)
            return;

        float opacity = Math.Clamp(quickNoteOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(quickNoteScaleSpring.Value, 0.85f, 1.04f);
        quickNoteCard.Opacity = opacity;
        quickNoteCard.VisualScale = new Vector2(scale, scale);
        quickNoteCard.VisualOffset = quickNoteOffsetSpring.Value;
    }

    private void ApplyQuickNotePeekMotion()
    {
        if (quickNotePeekChip is null)
            return;

        float progress = Math.Clamp(quickNotePeekSpring.Value, 0.0f, 1.0f);
        float statusHeight = statusBar.Visible ? statusBar.Bounds.Height : 0.0f;
        float bottomY = MathF.Max(32.0f, statusHeight + 8.0f);
        float slideX = -QUICK_NOTE_RIGHT_MARGIN + (1.0f - progress) * (QUICK_NOTE_PEEK_WIDTH + 24.0f);
        quickNotePeekChip.Position = new Vector2(slideX, bottomY);
        quickNotePeekChip.Opacity = progress;
    }

    private void RefreshQuickNoteChips()
    {
        if (quickNoteChipRow is null || quickNoteEditor is null)
            return;

        quickNoteLinks.Clear();
        quickNoteLinks.AddRange(ParseQuickNoteLinks(quickNoteEditor.Text));

        for (int i = quickNoteChipRow.Children.Count - 1; i >= 0; i--)
            quickNoteChipRow.Remove(quickNoteChipRow.Children[i]);

        if (quickNoteLinks.Count == 0)
        {
            quickNoteChipRow.Add(new Label("Write [FileName:Line] or click + Link Code")
            {
                Dim = true,
                TextScale = 0.115f,
                Size = new Vector2(0.0f, 24.0f),
                Anchor = Origin.Left,
                Pivot = Origin.Left,
                Align = Origin.Left
            });
            return;
        }

        for (int i = 0; i < quickNoteLinks.Count; i++)
        {
            QuickNoteLink link = quickNoteLinks[i];
            float chipWidth = Math.Clamp(link.Display.Length * 7.2f + 30.0f, 84.0f, 220.0f);
            quickNoteChipRow.Add(new Button($"$(link) {link.Display}")
            {
                Style = "button_flat",
                LabelScale = 0.115f,
                Size = new Vector2(chipWidth, 24.0f),
                Animated = false,
                Tooltip = $"Jump to {link.FileName} line {link.Line}",
                OnPressed = () => JumpToQuickNoteLink(link)
            });
        }
    }

    private void JumpToQuickNoteLink(QuickNoteLink link)
    {
        string? resolved = ResolveQuickNoteFilePath(link.FileName);
        if (resolved is null)
        {
            Say($"Could not find {link.FileName}.", error: true);
            return;
        }

        if (OpenDocument(resolved) is { } open)
            Show(open);
        else if (!Open(resolved))
            return;

        int targetLine = Math.Max(0, link.Line - 1);
        if (document.IsText)
        {
            int clamped = Math.Clamp(targetLine, 0, Math.Max(0, document.Editor.Document.LineCount - 1));
            document.Editor.GoTo(clamped, 0);
            document.Editor.Focus();
        }

        PlatformHaptics.Perform(HapticPattern.Alignment);
    }

    private string? ResolveQuickNoteFilePath(string token)
    {
        if (Path.IsPathRooted(token) && File.Exists(token))
            return token;

        // 1. Check already-open documents first (exact path, relative suffix, or file name).
        for (int i = 0; i < documents.Count; i++)
        {
            string? path = documents[i].Path;
            if (string.IsNullOrWhiteSpace(path))
                continue;

            if (Path.GetFileName(path).Equals(token, PlatformPaths.Comparison)
                || path.EndsWith(token, PlatformPaths.Comparison))
                return path;
        }

        // 2. Check workspace roots directly and one-level / recursive fallback.
        List<string> roots = WorkspaceRoots();
        for (int i = 0; i < roots.Count; i++)
        {
            string direct = Path.Combine(roots[i], token);
            if (File.Exists(direct))
                return direct;
        }

        string fileName = Path.GetFileName(token);
        if (string.IsNullOrEmpty(fileName))
            return null;

        for (int i = 0; i < roots.Count; i++)
        {
            if (!Directory.Exists(roots[i]))
                continue;

            try
            {
                foreach (string candidate in Directory.EnumerateFiles(roots[i], fileName, SearchOption.AllDirectories))
                {
                    if (candidate.EndsWith(token, PlatformPaths.Comparison) || Path.GetFileName(candidate).Equals(fileName, PlatformPaths.Comparison))
                        return candidate;
                }
            }
            catch (Exception)
            { }
        }

        return null;
    }

    private void EnsureQuickNoteLoaded()
    {
        if (quickNoteLoaded || quickNoteEditor is null)
            return;

        quickNoteLoaded = true;
        if (quickNotePath is null || options.SelfTest || !File.Exists(quickNotePath))
        {
            quickNoteLastVersion = quickNoteEditor.Document.Version;
            return;
        }

        try
        {
            quickNoteEditor.Text = File.ReadAllText(quickNotePath);
            quickNoteLastVersion = quickNoteEditor.Document.Version;
        }
        catch (IOException)
        { }
    }

    private void ScheduleQuickNoteSave()
    {
        if (quickNotePath is null || options.SelfTest)
            return;

        quickNoteSaveDirty = true;
        quickNoteSaveTimer = QUICK_NOTE_SAVE_DEBOUNCE;
    }

    private void FlushQuickNoteToDisk()
    {
        if (!quickNoteSaveDirty || quickNotePath is null || options.SelfTest || quickNoteEditor is null)
        {
            quickNoteSaveDirty = false;
            return;
        }

        quickNoteSaveDirty = false;
        try
        {
            if (Path.GetDirectoryName(quickNotePath) is { Length: > 0 } dir)
                Directory.CreateDirectory(dir);
            File.WriteAllText(quickNotePath, quickNoteEditor.Text);
        }
        catch (IOException)
        { }
    }

    /// <summary>
    /// Offers concise <c>[FileName:Line]</c> completions only when typing inside an open bracket link token,
    /// suppressing generic HIDL keyword popups during regular Markdown note-taking.
    /// </summary>
    private UICompletionRequest? QuickNoteCompletions(CodeEditor editor)
    {
        UITextDocument doc = editor.Document;
        UITextPosition caret = doc.Caret;
        string line = doc.LineAt(caret.Line);
        int col = Math.Clamp(caret.Column, 0, line.Length);
        if (col <= 0 || line.Length == 0)
            return null;

        int openBracket = line.LastIndexOf('[', col - 1);
        if (openBracket < 0)
            return null;

        ReadOnlySpan<char> inside = line.AsSpan(openBracket + 1, col - openBracket - 1);
        if (inside.IndexOfAny("]\r\n".AsSpan()) >= 0)
            return null;

        var items = new List<UICompletion>();
        var seen = new HashSet<string>(PlatformPaths.Comparer);

        // Offer active document first with its live caret line, then other open documents
        if (document is not null)
        {
            string activeName = document.Path is { Length: > 0 } p ? Path.GetFileName(p) : document.Name;
            int activeLine = document.IsText ? document.Editor.Document.Caret.Line + 1 : 1;
            if (activeName.Length > 0 && seen.Add(activeName))
                items.Add(new UICompletion($"{activeName}:{activeLine}]", "active", Kind: "file"));
        }

        for (int i = 0; i < documents.Count && items.Count < 32; i++)
        {
            HexDocument open = documents[i];
            string name = open.Path is { Length: > 0 } p ? Path.GetFileName(p) : open.Name;
            if (name.Length == 0 || !seen.Add(name))
                continue;
            int lineNum = open.IsText ? open.Editor.Document.Caret.Line + 1 : 1;
            items.Add(new UICompletion($"{name}:{lineNum}]", string.Empty, Kind: "file"));
        }

        return items.Count > 0 ? new UICompletionRequest(openBracket + 1, items) : null;
    }

    private void DetachQuickNoteCard()
    {
        quickNoteEditor?.CloseCompletion();
        if (quickNoteCard is not null)
        {
            quickNoteCard.Closing = false;
            quickNoteCard.Enabled = true;
            quickNoteCard.Visible = false;
            quickNoteCard.Opacity = 1.0f;
            quickNoteCard.VisualScale = Vector2.One;
            quickNoteCard.VisualOffset = Vector2.Zero;
            quickNoteCard.Parent?.Remove(quickNoteCard);
        }
    }

    private sealed class QuickNoteCardPanel : Panel
    {
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing && base.HitTestVisible;
    }

    private void DetachQuickNotePeekChip()
    {
        if (quickNotePeekChip is not null)
        {
            quickNotePeekChip.Visible = false;
            quickNotePeekChip.Parent?.Remove(quickNotePeekChip);
        }
    }

    private sealed class QuickNoteLinkComparer : IEqualityComparer<(string File, int Line)>
    {
        public static readonly QuickNoteLinkComparer Instance = new();

        public bool Equals((string File, int Line) x, (string File, int Line) y) =>
            x.Line == y.Line && string.Equals(x.File, y.File, StringComparison.OrdinalIgnoreCase);

        public int GetHashCode((string File, int Line) obj) =>
            HashCode.Combine(StringComparer.OrdinalIgnoreCase.GetHashCode(obj.File), obj.Line);
    }
}
