using System.Numerics;

using Hex.Core.Git;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Time Machine card stack construction, styling, front diff rendering, perspective layout, and timeline rail.
internal sealed partial class DawnScene
{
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
            Tone = UITone.Info,
            LabelScale = 0.145f,
            Padding = new UIEdges(14.0f, 6.0f),
            OnPressed = OpenTimeMachineDiff
        });

        timeMachineRestoreButton = actions.Add(new Button("Restore This Version")
        {
            Icon = "history",
            Primary = true,
            Tone = UITone.Warning,
            Tinted = true,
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
            backCard.Glass = CardGlass(glassy);
            backCard.Color = glassy ? panelBg with { W = 0.72f } : raisedBg with { W = 1.0f };
            backCard.Outline = cardOutline;
            backCard.Radius = outerRadius;
        }

        timeMachineFrontCard.Glass = CardGlass(glassy);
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
