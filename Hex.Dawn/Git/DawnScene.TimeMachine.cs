using System.Globalization;
using System.Numerics;

using Hex.Core.Git;

using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

// Visual Time Machine history scrubber over local history snapshots and live layout states.
// Displays receding glass cards stacked behind the active snapshot alongside a right-edge Dock-magnifying rail.
internal sealed partial class DawnScene
{
    private const int TIME_MACHINE_STACK_DEPTH = 4;
    private const int TIME_MACHINE_MAX_SNAPSHOT_BYTES = 512 * 1024;
    private const int TIME_MACHINE_BACK_SNIPPET_LINES = 8;
    private const float TIME_MACHINE_RAIL_WIDTH = 164.0f;
    private const float TIME_MACHINE_STEP_SCALE = 0.055f;
    private const float TIME_MACHINE_STEP_Y = 26.0f;
    private const float TIME_MACHINE_HEADER_HEIGHT = 48.0f;
    private const float TIME_MACHINE_FOOTER_HEIGHT = 46.0f;
    private const float TIME_MACHINE_CARD_PADDING = 14.0f;

    private sealed record TimeMachineSnapshot(
        string Title,
        string ShortStamp,
        DateTime When,
        long Bytes,
        string Text,
        string Snippet,
        bool IsCurrent);

    private bool timeMachineOpen;
    private bool timeMachineClosing;
    private HexDocument? timeMachineTarget;
    private UIComponent? timeMachineFocusBefore;
    private readonly List<TimeMachineSnapshot> timeMachineSnapshots = [];
    private int timeMachineSelected;
    private UISpring timeMachineScrubSpring = new(0.0f);
    private UISpring timeMachineScaleSpring = new(0.93f);
    private UISpring timeMachineOpacitySpring = new(0.0f);

    private TimeMachineOverlay? timeMachineOverlay;
    private Panel? timeMachineStage;
    private readonly Panel[] timeMachineBackCards = new Panel[TIME_MACHINE_STACK_DEPTH - 1];
    private readonly Label[] timeMachineBackLabels = new Label[TIME_MACHINE_STACK_DEPTH - 1];
    private readonly Label[] timeMachineBackSnippets = new Label[TIME_MACHINE_STACK_DEPTH - 1];
    private readonly int[] timeMachineBackAppliedIndex = [-1, -1, -1];
    private Panel? timeMachineFrontCard;
    private Panel? timeMachineFrontHeader;
    private Label? timeMachineFrontTitle;
    private Label? timeMachineFrontMeta;
    private Label? timeMachineFrontDelta;
    private Panel? timeMachineFrontBody;
    private CodeEditor? timeMachineCode;
    private Button? timeMachineRestoreButton;
    private Button? timeMachineDiffButton;
    private TimelineRail? timeMachineRail;

    /// <summary>Whether the Time Machine visual history scrubber is currently open.</summary>
    internal bool IsTimeMachineOpen => timeMachineOpen;

    /// <summary>Whether the Time Machine overlay is currently playing its spring exit animation.</summary>
    internal bool IsTimeMachineClosing => timeMachineClosing;

    /// <summary>Total number of snapshots available in the active Time Machine session, or 0 when closed.</summary>
    internal int TimeMachineSnapshotCount => timeMachineOpen ? timeMachineSnapshots.Count : 0;

    /// <summary>Selected snapshot index in the active Time Machine session, or -1 when closed.</summary>
    internal int TimeMachineSelectedIndex => timeMachineOpen ? timeMachineSelected : -1;

    private void BuildTimeMachine()
    {
        commands.Add("File/path", "Time Machine History", ShowTimeMachine, "Ctrl+Alt+H", "history", UIKeyUse.BoundWhileTyping).PaletteOnly = true;
    }

    /// <summary>
    /// Dock-magnification cosine bell multiplier in the range <c>1.0..2.2</c> for a timeline tick
    /// located <paramref name="distancePx"/> away from the pointer along the rail.
    /// </summary>
    internal static float TimeMachineTickScale(float distancePx, float radiusPx = 56.0f)
    {
        if (radiusPx <= 0.0f)
            return distancePx == 0.0f ? 2.2f : 1.0f;

        float distance = MathF.Abs(distancePx);
        if (distance >= radiusPx)
            return 1.0f;

        float bell = 0.5f * (1.0f + MathF.Cos(MathF.PI * (distance / radiusPx)));
        return 1.0f + 1.2f * bell;
    }

    /// <summary>Opens the Time Machine visual history scrubber for the current document.</summary>
    internal void ShowTimeMachine()
    {
        if (document is null || document.DiffOf is not null || document.Picture is not null)
            return;

        if (quickLookOpen)
            CloseQuickLook();
        if (textDialog is { IsOpen: true })
            textDialog.Close();

        timeMachineTarget = document;
        timeMachineFocusBefore = compositor.Focus;
        BuildTimeMachineSnapshots(document);

        timeMachineSelected = 0;
        timeMachineScrubSpring.Snap(0.0f);
        timeMachineOpen = true;
        timeMachineClosing = false;

        EnsureTimeMachineOverlay();
        DressTimeMachineOverlay();

        if (timeMachineOverlay is not null)
        {
            timeMachineOverlay.Closing = false;
            timeMachineOverlay.Enabled = true;
            if (timeMachineOverlay.Parent != chrome.Root)
                chrome.Root.Add(timeMachineOverlay);
            timeMachineOverlay.Visible = true;
        }

        if (timeMachineRail is not null)
        {
            timeMachineRail.SetSnapshots(timeMachineSnapshots);
            timeMachineRail.SelectedIndex = 0;
        }

        RefreshTimeMachineFrontCard();
        LayoutTimeMachineCards();

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            timeMachineScaleSpring.Snap(1.0f);
            timeMachineOpacitySpring.Snap(1.0f);
        }
        else
        {
            timeMachineScaleSpring.Snap(0.93f);
            timeMachineScaleSpring.SetTarget(1.0f);
            timeMachineOpacitySpring.Snap(0.0f);
            timeMachineOpacitySpring.SetTarget(1.0f);
        }

        ApplyTimeMachineMotion();
        timeMachineOverlay?.Focus();
        PlatformHaptics.Perform(HapticPattern.Generic);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Closes the Time Machine overlay synchronously and plays a graceful spring exit when motion is enabled.</summary>
    internal void CloseTimeMachine()
    {
        if (!timeMachineOpen && !timeMachineClosing)
            return;

        timeMachineOpen = false;
        timeMachineSelected = 0;
        timeMachineTarget = null;

        UIComponent? restoreFocus = timeMachineFocusBefore;
        timeMachineFocusBefore = null;
        if (restoreFocus is { Module: not null, VisibleInHierarchy: true })
            restoreFocus.Focus();

        if (timeMachineOverlay is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            DetachTimeMachineOverlay();
            timeMachineClosing = false;
            return;
        }

        timeMachineClosing = true;
        timeMachineOverlay.Closing = true;
        timeMachineOverlay.Enabled = false;
        timeMachineScaleSpring.SetTarget(0.94f);
        timeMachineOpacitySpring.SetTarget(0.0f);
        Engine.WindowManager?.RequestSmooth();
    }

    private void DetachTimeMachineOverlay()
    {
        timeMachineSnapshots.Clear();

        if (timeMachineCode is not null)
        {
            timeMachineCode.Text = string.Empty;
            timeMachineCode.LineHighlights = [];
            timeMachineCode.LineChanges = [];
            timeMachineCode.RangeHighlights = [];
            timeMachineCode.DiffLineNumbers = null;
        }

        if (timeMachineOverlay is not null)
        {
            timeMachineOverlay.Closing = false;
            timeMachineOverlay.Enabled = true;
            timeMachineOverlay.Visible = false;
            timeMachineOverlay.Opacity = 1.0f;
            timeMachineOverlay.Parent?.Remove(timeMachineOverlay);
        }

        if (timeMachineStage is not null)
            timeMachineStage.VisualScale = Vector2.One;

        timeMachineScaleSpring.Snap(0.93f);
        timeMachineOpacitySpring.Snap(0.0f);
    }

    private void ApplyTimeMachineMotion()
    {
        if (timeMachineOverlay is null)
            return;

        float opacity = Math.Clamp(timeMachineOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(timeMachineScaleSpring.Value, 0.88f, 1.04f);
        timeMachineOverlay.Opacity = opacity;
        if (timeMachineStage is not null)
            timeMachineStage.VisualScale = new Vector2(scale, scale);
    }

    /// <summary>Selects a snapshot by index, updates the front preview card, and triggers subtle alignment haptics.</summary>
    internal void SelectTimeMachineSnapshot(int index)
    {
        if (!timeMachineOpen || timeMachineSnapshots.Count == 0)
            return;

        int clamped = Math.Clamp(index, 0, timeMachineSnapshots.Count - 1);
        if (clamped == timeMachineSelected)
            return;

        timeMachineSelected = clamped;
        timeMachineScrubSpring.SetTarget(clamped);
        if (timeMachineRail is not null)
            timeMachineRail.SelectedIndex = clamped;

        RefreshTimeMachineFrontCard();
        LayoutTimeMachineCards();
        PlatformHaptics.Perform(HapticPattern.Alignment);
        Engine.WindowManager?.RequestSmooth();
    }

    private void UpdateTimeMachine(float dt)
    {
        if (!timeMachineOpen && !timeMachineClosing)
            return;

        if (timeMachineOverlay is null)
        {
            timeMachineClosing = false;
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (timeMachineOpen)
        {
            if (!animate)
                timeMachineScrubSpring.Snap(timeMachineSelected);
            else
                moving |= timeMachineScrubSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);

            LayoutTimeMachineCards();
        }

        if (!animate)
        {
            timeMachineScaleSpring.Snap(timeMachineOpen ? 1.0f : 0.94f);
            timeMachineOpacitySpring.Snap(timeMachineOpen ? 1.0f : 0.0f);
        }
        else
        {
            moving |= timeMachineScaleSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
            moving |= timeMachineOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
        }

        ApplyTimeMachineMotion();

        if (timeMachineClosing && !moving)
        {
            DetachTimeMachineOverlay();
            timeMachineClosing = false;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    private void BuildTimeMachineSnapshots(HexDocument target)
    {
        timeMachineSnapshots.Clear();
        Array.Fill(timeMachineBackAppliedIndex, -1);

        string currentText = !target.IsText ? target.GenerateCode() : target.Editor.Text;
        DateTime now = DateTime.Now;
        timeMachineSnapshots.Add(new TimeMachineSnapshot(
            Title: "Now (Current)",
            ShortStamp: "Now",
            When: now,
            Bytes: System.Text.Encoding.UTF8.GetByteCount(currentText),
            Text: currentText,
            Snippet: ExtractTimeMachineSnippet(currentText, TIME_MACHINE_BACK_SNIPPET_LINES),
            IsCurrent: true));

        // Include live layout undo/settled steps when inspecting a .hor document in Design view.
        if (target.InDesigner)
        {
            if (target.Recorded is { Length: > 0 } recorded && recorded != currentText)
            {
                timeMachineSnapshots.Add(new TimeMachineSnapshot(
                    Title: "Last Settled Layout",
                    ShortStamp: "Settled",
                    When: now.AddSeconds(-1),
                    Bytes: System.Text.Encoding.UTF8.GetByteCount(recorded),
                    Text: recorded,
                    Snippet: ExtractTimeMachineSnippet(recorded, TIME_MACHINE_BACK_SNIPPET_LINES),
                    IsCurrent: false));
            }

            if (target.SavedCode is { Length: > 0 } savedLayout && savedLayout != currentText
                && timeMachineSnapshots.All(snap => snap.Text != savedLayout))
            {
                DateTime savedWhen = target.Path is { } lp && File.Exists(lp) ? File.GetLastWriteTime(lp) : now.AddSeconds(-2);
                timeMachineSnapshots.Add(new TimeMachineSnapshot(
                    Title: "Last Saved Layout",
                    ShortStamp: "Saved",
                    When: savedWhen,
                    Bytes: System.Text.Encoding.UTF8.GetByteCount(savedLayout),
                    Text: savedLayout,
                    Snippet: ExtractTimeMachineSnippet(savedLayout, TIME_MACHINE_BACK_SNIPPET_LINES),
                    IsCurrent: false));
            }
        }

        if (target.Path is not { Length: > 0 } path)
            return;

        List<HexKeptVersion> kept = HexLocalHistory.Versions(LocalHistoryRoot, path);
        foreach (HexKeptVersion version in kept)
        {
            if (version.Bytes > TIME_MACHINE_MAX_SNAPSHOT_BYTES || !File.Exists(version.Copy))
                continue;

            string text;
            try
            {
                text = File.ReadAllText(version.Copy);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                continue;
            }

            string ago = HexGit.Ago(version.When);
            timeMachineSnapshots.Add(new TimeMachineSnapshot(
                Title: ago,
                ShortStamp: version.When.Date == now.Date
                    ? version.When.ToString("HH:mm:ss", CultureInfo.InvariantCulture)
                    : version.When.ToString("MM-dd HH:mm", CultureInfo.InvariantCulture),
                When: version.When,
                Bytes: version.Bytes,
                Text: text,
                Snippet: ExtractTimeMachineSnippet(text, TIME_MACHINE_BACK_SNIPPET_LINES),
                IsCurrent: false));
        }
    }

    private static string ExtractTimeMachineSnippet(string text, int maxLines)
    {
        if (string.IsNullOrEmpty(text))
            return string.Empty;

        int limit = Math.Min(text.Length, 960);
        var sb = new System.Text.StringBuilder(Math.Min(limit, 384));
        int lines = 1;
        for (int i = 0; i < limit; i++)
        {
            char c = text[i];
            if (c == '\r')
                continue;
            if (c == '\n')
            {
                if (lines >= maxLines)
                    break;
                lines++;
            }
            sb.Append(c);
        }

        return UIRichText.Literal(sb.ToString());
    }

    private void RestoreTimeMachineSnapshot()
    {
        if (!timeMachineOpen || timeMachineTarget is not { } target || !documents.Contains(target)
            || timeMachineSelected <= 0 || timeMachineSelected >= timeMachineSnapshots.Count)
            return;

        TimeMachineSnapshot snapshot = timeMachineSnapshots[timeMachineSelected];
        CloseTimeMachine();

        Show(target);
        if (!target.IsText && target.View == HexView.Design)
        {
            target.Record();
            target.Load(snapshot.Text, target.Path, keepHistory: true);
            Rewrite(target, snapshot.Text);
            target.Modified = target.GenerateCode() != target.SavedCode;
            tabsDirty = treeDirty = inspectorDirty = codeDirty = true;
        }
        else
        {
            Rewrite(target, snapshot.Text);
        }

        Say(Said("history.restored", ("when", snapshot.Title)));
    }

    private void OpenTimeMachineDiff()
    {
        if (!timeMachineOpen || timeMachineTarget is not { Path: { Length: > 0 } path } target
            || !documents.Contains(target)
            || timeMachineSelected <= 0 || timeMachineSelected >= timeMachineSnapshots.Count)
            return;

        TimeMachineSnapshot snapshot = timeMachineSnapshots[timeMachineSelected];
        string currentText = !target.IsText ? target.GenerateCode() : target.Editor.Text;
        int caretLine = target.Editor.Document.Caret.Line;
        CloseTimeMachine();

        Show(target);
        OpenDiff(path, "history",
            Said("history.diff_title", ("name", Path.GetFileName(path)), ("when", snapshot.Title)),
            GitDiffText.Of(snapshot.Text, currentText),
            caretLine);
    }
}
