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
}
