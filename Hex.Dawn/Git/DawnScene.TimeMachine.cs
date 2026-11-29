using System.Globalization;
using System.Numerics;

using Hex.Core.Git;

using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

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

    private void EnsureTimeMachineOverlay()
    {
        if (timeMachineOverlay is not null)
            return;

        timeMachineOverlay = new TimeMachineOverlay
        {
            Fill = UIFill.Both,
            ZOffset = 60,
            Color = UIScrim.Shade,
            OnClose = CloseTimeMachine,
            OnStep = step => SelectTimeMachineSnapshot(timeMachineSelected + step),
            OnJump = index => SelectTimeMachineSnapshot(index < 0 ? timeMachineSnapshots.Count - 1 : index)
        };

        timeMachineStage = timeMachineOverlay.Add(new Panel
        {
            Fill = UIFill.Both
        });

        // Build receding background cards back-to-front (k = 3, 2, 1) behind the active front card (k = 0).
        for (int i = timeMachineBackCards.Length - 1; i >= 0; i--)
        {
            var backCard = timeMachineStage.Add(new Panel
            {
                Anchor = Origin.Center,
                Padding = new UIEdges(TIME_MACHINE_CARD_PADDING, 10.0f),
                Clip = true,
                Lift = 16.0f
            });
            var backStack = backCard.Add(new StackPanel
            {
                Direction = UIDirection.Vertical,
                Fill = UIFill.Both,
                Spacing = 8.0f
            });
            var backLabel = backStack.Add(new Label
            {
                Anchor = Origin.TopLeft,
                Align = Origin.TopLeft,
                Bold = true,
                Dim = true,
                TextScale = 0.135f
            });
            var backSnippet = backStack.Add(new Label
            {
                Anchor = Origin.TopLeft,
                Align = Origin.TopLeft,
                Dim = true,
                TextScale = 0.12f,
                Fill = UIFill.Both
            });

            timeMachineBackCards[i] = backCard;
            timeMachineBackLabels[i] = backLabel;
            timeMachineBackSnippets[i] = backSnippet;
        }

        timeMachineFrontCard = timeMachineStage.Add(new Panel
        {
            Anchor = Origin.Center,
            Padding = new UIEdges(TIME_MACHINE_CARD_PADDING),
            Clip = true,
            Lift = 36.0f
        });

        var frontStack = timeMachineFrontCard.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Both,
            Stretch = true,
            Spacing = 10.0f
        });

        timeMachineFrontHeader = frontStack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, TIME_MACHINE_HEADER_HEIGHT),
            Padding = new UIEdges(12.0f, 6.0f)
        });

        var headerLeft = timeMachineFrontHeader.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Anchor = Origin.Left,
            Spacing = 2.0f
        });

        timeMachineFrontTitle = headerLeft.Add(new Label
        {
            Bold = true,
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.17f
        });

        timeMachineFrontMeta = headerLeft.Add(new Label
        {
            Dim = true,
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.135f
        });

        timeMachineFrontDelta = timeMachineFrontHeader.Add(new Label
        {
            Bold = true,
            Anchor = Origin.Right,
            Align = Origin.Right,
            TextScale = 0.145f
        });

        timeMachineFrontBody = frontStack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 400.0f),
            Clip = true
        });

        timeMachineCode = timeMachineFrontBody.Add(new CodeEditor
        {
            Fill = UIFill.Both,
            ReadOnly = true,
            CheckSyntax = false,
            LineNumbers = true,
            Minimap = false,
            StickyScroll = false,
            WordWrap = false,
            TabMovesFocus = true,
            TextScale = CODE_TEXT,
            Font = codeEditing.codeFont
        });

        var footer = frontStack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, TIME_MACHINE_FOOTER_HEIGHT)
        });

        var navHint = footer.Add(new Label("Up/Down or drag timeline to scrub · Esc to close")
        {
            Dim = true,
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.135f
        });
        _ = navHint;

        var actions = footer.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Right,
            Spacing = 10.0f
        });

        actions.Add(new Button("Cancel")
        {
            LabelScale = 0.145f,
            Padding = new UIEdges(14.0f, 6.0f),
            OnPressed = CloseTimeMachine
        });

        timeMachineDiffButton = actions.Add(new Button("Open Diff")
        {
            Icon = "diff",
            LabelScale = 0.145f,
            Padding = new UIEdges(14.0f, 6.0f),
            OnPressed = OpenTimeMachineDiff
        });

        timeMachineRestoreButton = actions.Add(new Button("Restore This Version")
        {
            Icon = "history",
            Primary = true,
            LabelScale = 0.145f,
            Padding = new UIEdges(16.0f, 6.0f),
            OnPressed = RestoreTimeMachineSnapshot
        });

        timeMachineRail = timeMachineOverlay.Add(new TimelineRail
        {
            Size = new Vector2(TIME_MACHINE_RAIL_WIDTH, 0.0f),
            Fill = UIFill.Vertical,
            Anchor = Origin.Right,
            OnSelect = SelectTimeMachineSnapshot,
            OnStep = step => SelectTimeMachineSnapshot(timeMachineSelected + step)
        });
    }

    private void DressTimeMachineOverlay()
    {
        if (timeMachineOverlay is null || timeMachineFrontCard is null || timeMachineFrontHeader is null
            || timeMachineFrontBody is null || timeMachineCode is null)
            return;

        UISkin? skin = compositor.Skin;
        bool square = skin is not null && Square(skin);
        float outerRadius = skin?.PopupRadius ?? 10.0f;
        float innerRadius = UICorners.Concentric(outerRadius, TIME_MACHINE_CARD_PADDING);
        Vector4 border = skin?.BorderColor ?? new Vector4(1.0f, 1.0f, 1.0f, 0.12f);
        Vector4 cardOutline = skin is not null && Glassy && !square
            ? (skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.22f) : new Vector4(1.0f, 1.0f, 1.0f, 0.68f))
            : border;
        Vector4 panelBg = skin?.PanelColor ?? new Vector4(0.11f, 0.12f, 0.16f, 0.96f);
        Vector4 raisedBg = skin?.Palette.Raised ?? panelBg;
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.92f);

        timeMachineOverlay.Color = UIScrim.Shade;

        bool glassy = Glassy;
        foreach (Panel backCard in timeMachineBackCards)
        {
            backCard.Glass = glassy ? PopupGlass : null;
            backCard.Color = glassy ? panelBg with { W = 0.72f } : raisedBg with { W = 1.0f };
            backCard.Outline = cardOutline;
            backCard.Radius = outerRadius;
        }

        timeMachineFrontCard.Glass = glassy ? PopupGlass : null;
        timeMachineFrontCard.Color = glassy ? panelBg with { W = 0.90f } : raisedBg with { W = 1.0f };
        timeMachineFrontCard.Outline = cardOutline;
        timeMachineFrontCard.Radius = outerRadius;

        timeMachineFrontHeader.Color = glassy ? fieldBg with { W = 0.28f } : fieldBg with { W = 1.0f };
        timeMachineFrontHeader.Outline = border with { W = border.W * 0.7f };
        timeMachineFrontHeader.Radius = innerRadius;

        timeMachineFrontBody.Color = glassy ? fieldBg with { W = 0.34f } : fieldBg with { W = 1.0f };
        timeMachineFrontBody.Outline = border with { W = border.W * 0.7f };
        timeMachineFrontBody.Radius = innerRadius;

        timeMachineCode.Font = codeEditing.codeFont;
        timeMachineCode.Color = glassy ? Vector4.Zero : fieldBg with { W = 1.0f };
        if (timeMachineFrontDelta is not null)
        {
            timeMachineFrontDelta.Color = timeMachineDeltaIsAccent
                ? skin?.AccentColor ?? new Vector4(0.38f, 0.62f, 1.0f, 1.0f)
                : DimColor;
        }
    }

    // Whether the front card's delta badge uses the accent colour (non-zero diff) or dim text colour
    private bool timeMachineDeltaIsAccent;

    private void RefreshTimeMachineFrontCard()
    {
        if (timeMachineTarget is null || timeMachineSnapshots.Count == 0
            || timeMachineFrontTitle is null || timeMachineFrontMeta is null
            || timeMachineFrontDelta is null || timeMachineCode is null
            || timeMachineRestoreButton is null || timeMachineDiffButton is null)
            return;

        TimeMachineSnapshot selected = timeMachineSnapshots[timeMachineSelected];
        TimeMachineSnapshot current = timeMachineSnapshots[0];
        string fileName = timeMachineTarget.Path is { Length: > 0 } filePath ? Path.GetFileName(filePath) : timeMachineTarget.Name;

        timeMachineFrontTitle.Text = $"{fileName} — {selected.Title}";
        timeMachineFrontMeta.Text = $"{selected.When:yyyy-MM-dd HH:mm:ss} · {FormatByteSize(selected.Bytes)} · Snapshot {timeMachineSelected + 1} of {timeMachineSnapshots.Count}";

        timeMachineCode.Highlighter = timeMachineTarget.Path is { Length: > 0 } p ? CodeLanguages.ForFile(p) : null;

        if (selected.IsCurrent)
        {
            timeMachineFrontDelta.Text = "Current version";
            timeMachineDeltaIsAccent = false;
            timeMachineFrontDelta.Color = DimColor;
            timeMachineCode.DiffLineNumbers = null;
            timeMachineCode.LineHighlights = [];
            timeMachineCode.LineChanges = [];
            timeMachineCode.RangeHighlights = [];
            timeMachineCode.Text = selected.Text;
        }
        else
        {
            GitDiffText diff = GitDiffText.Of(selected.Text, current.Text);
            int added = 0, removed = 0;
            foreach (GitDiffRun run in diff.Runs)
            {
                if (run.Added) added += run.Count;
                else removed += run.Count;
            }

            bool identical = added == 0 && removed == 0;
            timeMachineFrontDelta.Text = identical
                ? "Identical to Now"
                : $"+{added} / -{removed} lines";
            timeMachineDeltaIsAccent = !identical;
            timeMachineFrontDelta.Color = identical
                ? DimColor
                : compositor.Skin?.AccentColor ?? new Vector4(0.38f, 0.62f, 1.0f, 1.0f);

            timeMachineCode.Text = diff.Text;
            timeMachineCode.DiffLineNumbers = diff.Numbers();

            Vector4 gone = ErrorColor with { W = 0.18f };
            Vector4 came = (compositor.Skin?.Palette.Success ?? new Vector4(0.36f, 0.85f, 0.45f, 1.0f)) with { W = 0.16f };
            timeMachineCode.LineHighlights = [.. diff.Runs.Select(run => new UICodeLineHighlight(run.Line, run.Count, run.Added ? came : gone))];
            timeMachineCode.LineChanges = [.. diff.Runs.Select(run => new UICodeLineChange(run.Line, run.Count, run.Added ? UILineChangeKind.Added : UILineChangeKind.Removed))];

            Vector4 goneWord = gone with { W = 0.36f };
            Vector4 cameWord = came with { W = 0.32f };
            timeMachineCode.RangeHighlights = [.. diff.Words.Select(word => new UICodeRangeHighlight(word.Line, word.Column, word.Length, word.Added ? cameWord : goneWord))];

            if (diff.Changes.Count > 0)
                timeMachineCode.GoTo(diff.Changes[0], 0);
        }

        timeMachineRestoreButton.Enabled = !selected.IsCurrent;
        timeMachineDiffButton.Enabled = !selected.IsCurrent && timeMachineTarget.Path is { Length: > 0 };
    }

    private void LayoutTimeMachineCards()
    {
        if (timeMachineFrontCard is null || timeMachineFrontBody is null)
            return;

        UIRect frame = chrome.Frame;
        float availableWidth = MathF.Max(420.0f, frame.Width - TIME_MACHINE_RAIL_WIDTH - 96.0f);
        float availableHeight = MathF.Max(320.0f, frame.Height - 170.0f);
        float cardWidth = Math.Clamp(availableWidth, 420.0f, 920.0f);
        float cardHeight = Math.Clamp(availableHeight, 320.0f, 640.0f);
        float centerShiftX = -TIME_MACHINE_RAIL_WIDTH * 0.42f;
        float baseY = -28.0f;

        float scrubDelta = timeMachineScrubSpring.Value - timeMachineSelected;

        // Active front card (k = 0).
        timeMachineFrontCard.Size = new Vector2(cardWidth, cardHeight);
        timeMachineFrontCard.Position = new Vector2(centerShiftX, baseY - scrubDelta * TIME_MACHINE_STEP_Y * 0.45f);
        float frontScale = Math.Clamp(1.0f - MathF.Abs(scrubDelta) * 0.02f, 0.94f, 1.0f);
        timeMachineFrontCard.VisualScale = new Vector2(frontScale, frontScale);
        timeMachineFrontCard.Opacity = 1.0f;

        float bodyHeight = MathF.Max(140.0f,
            cardHeight - TIME_MACHINE_HEADER_HEIGHT - TIME_MACHINE_FOOTER_HEIGHT - TIME_MACHINE_CARD_PADDING * 2.0f - 20.0f);
        timeMachineFrontBody.Size = new Vector2(0.0f, bodyHeight);

        // Receding perspective cards behind active snapshot (k = 1..3).
        for (int i = 0; i < timeMachineBackCards.Length; i++)
        {
            int k = i + 1;
            int snapshotIndex = timeMachineSelected + k;
            Panel card = timeMachineBackCards[i];
            Label label = timeMachineBackLabels[i];

            if (snapshotIndex >= timeMachineSnapshots.Count)
            {
                card.Visible = false;
                continue;
            }

            card.Visible = true;
            float depth = Math.Clamp(k - scrubDelta, 0.0f, TIME_MACHINE_STACK_DEPTH);
            float scale = Math.Clamp(1.0f - depth * TIME_MACHINE_STEP_SCALE, 0.72f, 1.0f);
            float yOffset = baseY + depth * TIME_MACHINE_STEP_Y;
            float opacity = Math.Clamp(1.0f - depth * (0.65f / (TIME_MACHINE_STACK_DEPTH - 1)), 0.35f, 1.0f);

            // Step upward above active card's top edge so stacked paper edges peek visibly above.
            float heightDelta = cardHeight * (1.0f - scale) * 0.5f;
            card.Size = new Vector2(cardWidth, cardHeight);
            card.Position = new Vector2(centerShiftX, yOffset + heightDelta);
            card.VisualScale = new Vector2(scale, scale);
            card.Opacity = opacity;

            if (timeMachineBackAppliedIndex[i] != snapshotIndex)
            {
                timeMachineBackAppliedIndex[i] = snapshotIndex;
                TimeMachineSnapshot snap = timeMachineSnapshots[snapshotIndex];
                label.Text = $"{snap.Title} · {snap.When:HH:mm:ss}";
                timeMachineBackSnippets[i].Text = snap.Snippet;
            }
        }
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

    /// <summary>Full-module Time Machine cosmic backdrop holding Tab focus, Escape dismissal, and arrow/wheel scrubbing.</summary>
    private sealed class TimeMachineOverlay : Panel
    {
        private static readonly Vector4 CosmicBackdrop = new(0.02f, 0.025f, 0.055f, 0.90f);
        private static readonly Vector4 VioletNebula = new(0.45f, 0.22f, 0.85f, 0.24f);
        private static readonly Vector4 CyanNebula = new(0.10f, 0.68f, 0.88f, 0.20f);
        private static readonly (float X, float Y, float Size, float Alpha)[] CosmicStars = BuildCosmicStars();

        private static (float X, float Y, float Size, float Alpha)[] BuildCosmicStars()
        {
            var stars = new (float X, float Y, float Size, float Alpha)[28];
            uint state = 0x5A17_C05Eu;
            for (int i = 0; i < stars.Length; i++)
            {
                state = state * 1664525u + 1013904223u;
                float x = 0.04f + ((state >> 8) & 0xFFFF) / 65535.0f * 0.86f;
                state = state * 1664525u + 1013904223u;
                float y = 0.06f + ((state >> 8) & 0xFFFF) / 65535.0f * 0.88f;
                state = state * 1664525u + 1013904223u;
                float size = 1.6f + ((state >> 16) & 0xFF) / 255.0f * 1.9f;
                float alpha = 0.28f + ((state >> 24) & 0xFF) / 255.0f * 0.56f;
                stars[i] = (x, y, size, alpha);
            }
            return stars;
        }

        public Action? OnClose { get; set; }
        public Action<int>? OnStep { get; set; }
        public Action<int>? OnJump { get; set; }
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing;
        protected override bool Focusable => !Closing;
        protected override bool HoldsTab => !Closing;
        protected override bool TakesRawKeys => !Closing;

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty)
                return;

            list.PushClip(Bounds);

            // Deep cosmic indigo backdrop.
            list.Rect(Bounds, CosmicBackdrop);

            // Three soft radial nebula blooms (violet, cyan, and the active skin's accent).
            float w = Bounds.Width;
            float h = Bounds.Height;
            float r1 = MathF.Min(w, h) * 0.24f;
            float r2 = MathF.Min(w, h) * 0.20f;
            float r3 = MathF.Min(w, h) * 0.18f;

            var violetCenter = new Vector2(Bounds.Min.X + w * 0.24f, Bounds.Min.Y + h * 0.72f);
            var cyanCenter = new Vector2(Bounds.Min.X + w * 0.72f, Bounds.Min.Y + h * 0.28f);
            var accentCenter = new Vector2(Bounds.Min.X + w * 0.48f, Bounds.Min.Y + h * 0.82f);

            list.Shadow(UIRect.FromCenter(violetCenter, new Vector2(r1 * 2.0f)), r1, 140.0f, VioletNebula);
            list.Shadow(UIRect.FromCenter(cyanCenter, new Vector2(r2 * 2.0f)), r2, 140.0f, CyanNebula);
            list.Shadow(UIRect.FromCenter(accentCenter, new Vector2(r3 * 2.0f)), r3, 130.0f, list.Skin.AccentColor with { W = 0.20f });

            // 28 deterministic crisp starlight dots (zero per-frame allocations).
            for (int i = 0; i < CosmicStars.Length; i++)
            {
                var (nx, ny, size, starAlpha) = CosmicStars[i];
                float sx = Bounds.Min.X + nx * w;
                float sy = Bounds.Min.Y + ny * h;
                float half = size * 0.5f;
                list.RoundRect(
                    new UIRect(new Vector2(sx - half, sy - half), new Vector2(sx + half, sy + half)),
                    half,
                    new Vector4(0.92f, 0.95f, 1.0f, starAlpha));
            }

            list.PopClip();
        }

        protected override bool OnEscape()
        {
            OnClose?.Invoke();
            return true;
        }

        protected override void OnKeyDown(in UIKeyPress press)
        {
            switch (press.Key)
            {
                case Key.Escape:
                    OnClose?.Invoke();
                    break;
                case Key.Up:
                    OnStep?.Invoke(-1);
                    break;
                case Key.Down:
                    OnStep?.Invoke(1);
                    break;
                case Key.PageUp:
                    OnStep?.Invoke(-5);
                    break;
                case Key.PageDown:
                    OnStep?.Invoke(5);
                    break;
                case Key.Home:
                    OnJump?.Invoke(0);
                    break;
                case Key.End:
                    OnJump?.Invoke(-1);
                    break;
            }
        }

        protected override bool OnScroll(float delta)
        {
            if (MathF.Abs(delta) < 0.01f)
                return true;

            OnStep?.Invoke(delta > 0.0f ? -1 : 1);
            return true;
        }
    }

    /// <summary>Right-edge Dock-magnifying vertical timeline rail for scrubbing Time Machine snapshots.</summary>
    private sealed class TimelineRail : UIComponent
    {
        private const float TOP_MARGIN = 48.0f;
        private const float BOTTOM_MARGIN = 48.0f;
        private const float RIGHT_INSET = 14.0f;
        private const float BASE_TICK_WIDTH = 14.0f;
        private const float BASE_TICK_HEIGHT = 2.5f;

        // Explicit high-contrast light ink painted over the dark cosmic starfield so ticks and labels stay legible in light looks.
        private static readonly Vector4 CosmicPrimaryInk = new(0.93f, 0.95f, 0.99f, 1.0f);
        private static readonly Vector4 CosmicSecondaryInk = new(0.86f, 0.90f, 0.97f, 0.72f);
        private static readonly Vector4 CosmicSpineInk = new(0.86f, 0.90f, 0.97f, 0.26f);

        private readonly List<(string Stamp, string Title)> entries = [];
        private bool dragging;

        public int SelectedIndex { get; set; }
        public Action<int>? OnSelect { get; set; }
        public Action<int>? OnStep { get; set; }

        public void SetSnapshots(IReadOnlyList<TimeMachineSnapshot> snapshots)
        {
            entries.Clear();
            foreach (TimeMachineSnapshot snapshot in snapshots)
                entries.Add((snapshot.ShortStamp, snapshot.Title));
        }

        protected override bool HitTestVisible => true;

        protected override Vector2 Measure(UISkin skin) => new(TIME_MACHINE_RAIL_WIDTH, 320.0f);

        protected override void OnPointerDown(Vector2 point)
        {
            dragging = true;
            SelectAtY(point.Y);
        }

        protected override void OnPointerDrag(Vector2 point)
        {
            if (dragging)
                SelectAtY(point.Y);
        }

        protected override void OnPointerUp(Vector2 point) => dragging = false;

        protected override bool OnScroll(float delta)
        {
            if (MathF.Abs(delta) < 0.01f)
                return true;

            OnStep?.Invoke(delta > 0.0f ? -1 : 1);
            return true;
        }

        private void SelectAtY(float y)
        {
            if (entries.Count == 0 || Bounds.IsEmpty)
                return;
            if (entries.Count == 1)
            {
                OnSelect?.Invoke(0);
                return;
            }

            float top = Bounds.Max.Y - TOP_MARGIN;
            float bottom = Bounds.Min.Y + BOTTOM_MARGIN;
            float span = MathF.Max(1.0f, top - bottom);
            float t = Math.Clamp((top - y) / span, 0.0f, 1.0f);
            int index = Math.Clamp((int)MathF.Round(t * (entries.Count - 1)), 0, entries.Count - 1);
            OnSelect?.Invoke(index);
        }

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty || entries.Count == 0)
                return;

            UISkin skin = list.Skin;
            float top = Bounds.Max.Y - TOP_MARGIN;
            float bottom = Bounds.Min.Y + BOTTOM_MARGIN;
            float span = MathF.Max(1.0f, top - bottom);

            bool pointerActive = IsHovered || dragging;
            float pointerY = 0.0f;
            if (pointerActive && Module is { } module)
                pointerY = module.ToLocal(module.Compositor.Pointer.Position).Y;

            // Subtle vertical spine behind the ticks.
            float spineX = Bounds.Max.X - RIGHT_INSET;
            list.Rect(new UIRect(new Vector2(spineX - 1.0f, bottom), new Vector2(spineX, top)), CosmicSpineInk);

            int count = entries.Count;
            int labelStride = Math.Max(1, count / 10);
            float rightEdge = Bounds.Max.X - RIGHT_INSET;

            for (int i = 0; i < count; i++)
            {
                float t = count == 1 ? 0.0f : (float)i / (count - 1);
                float y = top - t * span;
                bool selected = i == SelectedIndex;

                float scale = pointerActive
                    ? TimeMachineTickScale(pointerY - y)
                    : selected ? 1.55f : 1.0f;

                float tickWidth = BASE_TICK_WIDTH * scale;
                float tickHeight = BASE_TICK_HEIGHT * MathF.Sqrt(scale);
                var tickRect = new UIRect(
                    new Vector2(rightEdge - tickWidth, y - tickHeight * 0.5f),
                    new Vector2(rightEdge, y + tickHeight * 0.5f));

                Vector4 tickColor = selected
                    ? skin.AccentColor
                    : scale > 1.25f
                        ? CosmicPrimaryInk with { W = 0.88f }
                        : CosmicSecondaryInk;
                list.RoundRect(tickRect, tickHeight * 0.5f, tickColor);

                bool showLabel = selected || (pointerActive && scale > 1.18f) || i == 0 || i == count - 1 || i % labelStride == 0;
                if (!showLabel)
                    continue;

                string text = selected || scale > 1.5f ? entries[i].Title : entries[i].Stamp;
                float textScale = 0.115f * MathF.Min(1.38f, 0.82f + scale * 0.24f);
                Vector2 textSize = skin.Font.Measure(text, textScale, markup: false);
                float labelX = rightEdge - tickWidth - 8.0f - textSize.X;
                float labelY = y + textSize.Y * 0.5f;

                Vector4 labelColor = selected
                    ? CosmicPrimaryInk
                    : pointerActive && scale > 1.25f
                        ? CosmicPrimaryInk with { W = 0.92f }
                        : CosmicSecondaryInk;
                list.Text(text, new Vector2(MathF.Max(Bounds.Min.X + 4.0f, labelX), labelY), textScale, labelColor, markup: false);
            }
        }
    }
}
