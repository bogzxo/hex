using System.Numerics;

using Horizon.Core;
using Horizon.Engine;
using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>
/// Compact title-bar capsule reporting background activity, language server startup, running tasks, and agent
/// status. Hides completely when idle so <see cref="TitleBar"/> centers the window title normally, expands with
/// spring-driven motion while active, and briefly holds completion feedback before closing.
/// </summary>
public sealed class HexActivityPill : UIComponent
{
    private const float PILL_HEIGHT = 22.0f;
    private const float IDLE_MIN_WIDTH = 84.0f;
    private const float MIN_WIDTH = 190.0f;
    private const float MAX_WIDTH = 280.0f;
    private const float HOVER_EXPAND = 44.0f;
    private const float MAX_HOVER_WIDTH = 320.0f;
    private const float PERCENT_RESERVE = 38.0f;
    private const float HOLD_SECONDS = 2.2f;
    private const float TEXT_SCALE_FACTOR = 0.88f;
    private const float LEFT_RESERVE = 26.0f;
    private const float RIGHT_RESERVE = 14.0f;

    // Pre-allocated percentage labels (0%..100%) so hovering the pill while active allocates 0 bytes per frame.
    private static readonly string[] PercentLabels = BuildPercentLabels();

    private static string[] BuildPercentLabels()
    {
        var labels = new string[101];
        for (int i = 0; i <= 100; i++)
            labels[i] = $"{i}%";
        return labels;
    }

    private const string LABEL_DONE = "Done";
    private const string LABEL_FAILED = "Failed";
    private const string LABEL_ACTIVITY = "Activity";

    private bool active;
    private bool failed;
    private bool attention;
    private bool hasGlass;
    private float progress = -1.0f;
    private string label = string.Empty;
    private string detail = string.Empty;
    private Vector4 accent;
    private UIGlass? glass;

    private bool holdSucceeded;
    private bool holdFailed;
    private float holdRemaining;

    private string shownLabel = string.Empty;
    private string shownDetail = string.Empty;

    private const float PRESS_SCALE = 0.965f;

    private UISpring widthSpring = new(0.0f);
    private UISpring opacitySpring = new(0.0f);
    private UISpring pressScaleSpring = new(1.0f);
    private float phase;
    private float targetWidth = IDLE_MIN_WIDTH;
    private bool wasHovered;

    // Cached text measurement and truncation so steady ticks allocate 0 bytes.
    private string? measuredLabel;
    private UIFont? measuredFont;
    private float measuredScale;
    private float measuredWidth;

    private string? fittedLabel;
    private UIFont? fittedFont;
    private float fittedScale;
    private float fittedRoom;
    private string fittedText = string.Empty;

    /// <summary>Called when the user clicks the pill.</summary>
    public Action? OnPressed { get; set; }

    /// <summary>Whether the activity overview popover is currently expanded, keeping the pill visible.</summary>
    public bool Expanded { get; set; }

    /// <summary>Whether background activity is currently running.</summary>
    public bool IsActive => active;

    /// <summary>Whether the pill is currently holding a completion ("Done" / "Failed") banner.</summary>
    public bool IsHoldingCompletion => holdRemaining > 0.0f;

    /// <summary>The label currently presented inside the pill.</summary>
    public string CurrentLabel => shownLabel;

    /// <summary>The detail string associated with the current state.</summary>
    public string CurrentDetail => shownDetail;

    /// <summary>Current progress fraction in [0, 1], or negative when indeterminate.</summary>
    public float Progress => progress;

    /// <summary>Computes the target pill width: compact content-sized when idle, expanding when active and +44px on active hover.</summary>
    internal static float ComputeTargetWidth(float measuredLabelWidth, bool isActive, bool isHovered)
    {
        float minWidth = isActive ? MIN_WIDTH : IDLE_MIN_WIDTH;
        float baseWidth = Math.Clamp(LEFT_RESERVE + measuredLabelWidth + RIGHT_RESERVE, minWidth, MAX_WIDTH);
        return isActive && isHovered
            ? MathF.Min(MAX_HOVER_WIDTH, baseWidth + HOVER_EXPAND)
            : baseWidth;
    }

    /// <summary>Formats a normalized progress fraction as a zero-allocation percentage string (e.g. "65%"), or empty if indeterminate.</summary>
    internal static string FormatPercent(float value)
    {
        if (value < 0.0f || !float.IsFinite(value))
            return string.Empty;

        int pct = (int)MathF.Round(Math.Clamp(value, 0.0f, 1.0f) * 100.0f);
        return PercentLabels[pct];
    }

    public HexActivityPill()
    {
        Anchor = Origin.Center;
        Pivot = Origin.Center;
        Visible = false;
    }

    protected override bool HitTestVisible => Visible && opacitySpring.Value > 0.05f;

    /// <summary>
    /// Updates the pill state. Short-circuits without allocating when idle or unchanged.
    /// </summary>
    public void SetState(
        bool active,
        bool succeeded,
        bool failed,
        bool attention,
        float progress,
        string label,
        string detail,
        Vector4 accent,
        bool hasGlass,
        UIGlass? glass)
    {
        label ??= string.Empty;
        detail ??= string.Empty;
        float normalizedProgress = progress >= 0.0f && float.IsFinite(progress) ? Math.Clamp(progress, 0.0f, 1.0f) : -1.0f;

        bool wasActive = this.active;
        bool transitioningToDone = wasActive && !active;

        // Zero-allocation fast path when completely idle and staying idle.
        if (!wasActive && !active && !attention && !this.attention && holdRemaining <= 0.0f && !Expanded && !Visible)
        {
            this.failed = failed;
            this.progress = normalizedProgress;
            this.hasGlass = hasGlass;
            this.glass = glass;
            this.accent = accent;
            this.label = label;
            this.detail = detail;
            return;
        }

        if (transitioningToDone && (succeeded || failed))
        {
            bool ok = succeeded && !failed;
            HexAcoustics.Play(ok ? HexAcousticKind.Success : HexAcousticKind.Error);

            if (MotionSpeed > 0.0f && UIDrawList.Motion)
            {
                holdRemaining = HOLD_SECONDS;
                holdSucceeded = ok;
                holdFailed = !ok;
            }
            else
            {
                holdRemaining = 0.0f;
                holdSucceeded = false;
                holdFailed = false;
            }
        }
        else if (active)
        {
            holdRemaining = 0.0f;
            holdSucceeded = false;
            holdFailed = false;
        }

        bool changed =
            this.active != active
            || this.failed != failed
            || this.attention != attention
            || this.hasGlass != hasGlass
            || this.progress != normalizedProgress
            || this.accent != accent
            || this.glass != glass
            || !string.Equals(this.label, label, StringComparison.Ordinal)
            || !string.Equals(this.detail, detail, StringComparison.Ordinal);

        this.active = active;
        this.failed = failed;
        this.attention = attention;
        this.hasGlass = hasGlass;
        this.progress = normalizedProgress;
        this.accent = accent;
        this.glass = glass;
        this.label = label;
        this.detail = detail;

        SyncPresentation(changed || transitioningToDone);
    }

    private void SyncPresentation(bool stateChanged)
    {
        bool holding = !active && holdRemaining > 0.0f;
        bool wantShown = active || attention || holding || Expanded;

        string nextLabel = holding
            ? (holdFailed ? LABEL_FAILED : LABEL_DONE)
            : label.Length > 0 ? label : (Expanded ? LABEL_ACTIVITY : string.Empty);
        string nextDetail = holding ? string.Empty : detail;

        bool textChanged = !string.Equals(shownLabel, nextLabel, StringComparison.Ordinal)
            || !string.Equals(shownDetail, nextDetail, StringComparison.Ordinal);
        shownLabel = nextLabel;
        shownDetail = nextDetail;

        if (Module?.Compositor.Skin is { } skin)
        {
            float scale = skin.TextScale * TEXT_SCALE_FACTOR;
            if (!ReferenceEquals(measuredLabel, shownLabel) || !ReferenceEquals(measuredFont, skin.Font) || measuredScale != scale)
            {
                measuredLabel = shownLabel;
                measuredFont = skin.Font;
                measuredScale = scale;
                measuredWidth = shownLabel.Length > 0 ? skin.Font.Measure(shownLabel, scale, markup: false).X : 0.0f;
            }
            targetWidth = ComputeTargetWidth(measuredWidth, active, IsHovered);
        }
        else if (!active)
        {
            targetWidth = ComputeTargetWidth(measuredWidth, isActive: false, isHovered: false);
        }

        float speed = MotionSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;

        if (wantShown)
        {
            if (!Visible)
            {
                Visible = true;
                if (!animate)
                {
                    widthSpring.Snap(targetWidth);
                    opacitySpring.Snap(1.0f);
                }
                else
                {
                    widthSpring.Snap(targetWidth * 0.72f);
                    opacitySpring.Snap(0.0f);
                }
            }

            if (!animate)
            {
                widthSpring.Snap(targetWidth);
                opacitySpring.Snap(1.0f);
            }
            else
            {
                widthSpring.SetTarget(targetWidth);
                opacitySpring.SetTarget(1.0f);
            }

            if (stateChanged || textChanged)
                Tooltip = shownDetail.Length > 0 ? shownDetail : shownLabel;
        }
        else
        {
            if (!animate)
            {
                widthSpring.Snap(0.0f);
                opacitySpring.Snap(0.0f);
                Visible = false;
            }
            else if (Visible)
            {
                widthSpring.SetTarget(targetWidth * 0.72f);
                opacitySpring.SetTarget(0.0f);
            }
        }
    }

    protected override void Update(float dt)
    {
        if (!Visible && !Expanded && !active && !attention && holdRemaining <= 0.0f)
            return;

        float speed = MotionSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;

        if (holdRemaining > 0.0f && !active)
        {
            if (!animate)
            {
                holdRemaining = 0.0f;
                holdSucceeded = false;
                holdFailed = false;
            }
            else
            {
                float elapsed = WindowManager.LegacyFramePacing ? Math.Clamp(dt, 0.0f, 0.05f) : MathF.Max(dt, 0.0f);
                holdRemaining = MathF.Max(0.0f, holdRemaining - elapsed);
                if (holdRemaining <= 0.0f)
                {
                    holdSucceeded = false;
                    holdFailed = false;
                }
            }
        }

        SyncPresentation(stateChanged: false);

        if (!Visible)
            return;

        bool hoveredNow = IsHovered;
        if (hoveredNow != wasHovered)
        {
            wasHovered = hoveredNow;
            targetWidth = ComputeTargetWidth(measuredWidth, active, hoveredNow);
            if (!animate)
                widthSpring.Snap(targetWidth);
            else
                widthSpring.SetTarget(targetWidth);
        }

        bool moving = false;
        if (!animate)
        {
            bool wantShown = active || attention || holdRemaining > 0.0f || Expanded;
            if (!wantShown)
            {
                widthSpring.Snap(0.0f);
                opacitySpring.Snap(0.0f);
                pressScaleSpring.Snap(1.0f);
                VisualScale = Vector2.One;
                Visible = false;
                return;
            }

            widthSpring.Snap(targetWidth);
            opacitySpring.Snap(1.0f);
            pressScaleSpring.Snap(1.0f);
            VisualScale = Vector2.One;
        }
        else
        {
            bool movingW = widthSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            bool movingO = opacitySpring.Step(dt, UISpringPreset.Smooth, speedScale: speed);
            bool pressed = IsPressed && IsHovered && EnabledInHierarchy;
            pressScaleSpring.SetTarget(pressed ? PRESS_SCALE : 1.0f);
            bool movingP = pressScaleSpring.Step(dt, UISpringPreset.Interactive, speedScale: speed, positionEpsilon: 0.001f);
            moving = movingW || movingO || movingP;

            float pressScale = Math.Clamp(pressScaleSpring.Value, 0.92f, 1.02f);
            VisualScale = (!pressScaleSpring.IsSettled || MathF.Abs(pressScale - 1.0f) > 0.0005f)
                ? new Vector2(pressScale)
                : Vector2.One;

            bool wantShown = active || attention || holdRemaining > 0.0f || Expanded;
            if (!wantShown && opacitySpring.Value <= 0.01f && opacitySpring.IsSettled)
            {
                widthSpring.Snap(0.0f);
                opacitySpring.Snap(0.0f);
                pressScaleSpring.Snap(1.0f);
                VisualScale = Vector2.One;
                Visible = false;
                return;
            }
        }

        WindowManager? window = GameEngine.Instance?.WindowManager;
        bool spinning = active && animate && (WindowManager.LegacyFramePacing || window is not { IsFocused: false });
        if (spinning)
        {
            float pace = PlatformPower.SavesEnergy ? 1.8f : 3.6f;
            phase = (phase + Math.Clamp(dt, 0.0f, 0.05f) * pace * speed) % MathF.Tau;
        }

        if (moving || WindowManager.LegacyFramePacing && (spinning || holdRemaining > 0.0f))
            window?.RequestSmooth();
        else if (spinning)
            window?.RequestFrames(0.1);
        else if (holdRemaining > 0.0f)
            window?.RequestTickIn(holdRemaining);
    }

    protected override Vector2 Measure(UISkin skin)
    {
        if (!Visible)
            return Vector2.Zero;

        float scale = skin.TextScale * TEXT_SCALE_FACTOR;
        if (!ReferenceEquals(measuredLabel, shownLabel) || !ReferenceEquals(measuredFont, skin.Font) || measuredScale != scale)
        {
            measuredLabel = shownLabel;
            measuredFont = skin.Font;
            measuredScale = scale;
            measuredWidth = shownLabel.Length > 0 ? skin.Font.Measure(shownLabel, scale, markup: false).X : 0.0f;
        }

        targetWidth = ComputeTargetWidth(measuredWidth, active, IsHovered);
        if ((active || attention || holdRemaining > 0.0f || Expanded) && MathF.Abs(widthSpring.Target - targetWidth) > 0.5f)
            widthSpring.SetTarget(targetWidth);

        float floorWidth = IDLE_MIN_WIDTH * 0.65f;
        float width = widthSpring.Value > 1.0f ? Math.Clamp(widthSpring.Value, floorWidth, MAX_HOVER_WIDTH) : targetWidth;
        return new Vector2(MathF.Round(width), PILL_HEIGHT);
    }

    protected override void Paint(UIDrawList list)
    {
        if (!Visible || Bounds.IsEmpty)
            return;

        float alpha = Math.Clamp(opacitySpring.Value, 0.0f, 1.0f);
        if (alpha <= 0.005f)
            return;

        UISkin skin = list.Skin;
        UIRect area = Bounds;
        bool square = skin.CornerRadius <= 0.0f;
        float radius = square ? 0.0f : area.Height * 0.5f;

        Vector4 statusColor = holdFailed || (failed && !active && !holdSucceeded)
            ? skin.ErrorColor
            : holdSucceeded
                ? skin.Palette.Success
                : attention
                    ? skin.WarningColor
                    : accent.W > 0.0f ? accent : skin.AccentColor;

        // Capsule backdrop (liquid glass when active, solid raised pill otherwise).
        Vector4 baseFill = IsHovered ? Vector4.Lerp(skin.Palette.Raised, skin.TextColor, 0.07f) : skin.Palette.Raised;
        if (hasGlass && glass is { } frosted)
        {
            list.Glass(area, radius, frosted, baseFill with { W = alpha });
            Vector4 over = frosted.Over(baseFill);
            list.RoundRect(area, radius, over with { W = over.W * alpha });
        }
        else
        {
            list.RoundRect(area, radius, baseFill with { W = 0.94f * alpha });
        }

        Vector4 glassRim = skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.24f) : new Vector4(1.0f, 1.0f, 1.0f, 0.68f);
        Vector4 restRim = hasGlass && !square
            ? glassRim with { W = glassRim.W * alpha }
            : skin.BorderColor with { W = skin.BorderColor.W * alpha };
        Vector4 rim = (IsHovered || Expanded || holdSucceeded || holdFailed || attention)
            ? statusColor with { W = (Expanded ? 0.65f : 0.48f) * alpha }
            : restRim;
        list.RoundOutline(area, radius, 1.0f, rim);

        // Dual crystal inner rim highlight on glass or hovered active states.
        if (!square && (hasGlass || (IsHovered && active)) && area.Width > 6.0f && area.Height > 4.0f)
        {
            UIRect innerArea = area.Shrink(new UIEdges(1.0f));
            float innerRadius = MathF.Max(0.0f, radius - 1.0f);
            float specular = skin.Palette.IsDark
                ? (IsHovered && active ? 0.28f : 0.14f)
                : (IsHovered && active ? 0.62f : 0.36f);
            list.RoundOutline(innerArea, innerRadius, 1.0f, new Vector4(1.0f, 1.0f, 1.0f, specular * alpha));
        }

        // Left status indicator.
        float iconSide = 12.0f;
        Vector2 indicatorCenter = new(area.Min.X + 13.0f, area.Center.Y);
        var indicatorRect = UIRect.FromCenter(indicatorCenter, new Vector2(iconSide));

        if (holdSucceeded)
        {
            list.Symbol("check", indicatorRect, skin.Palette.Success with { W = alpha });
        }
        else if (holdFailed || (failed && !active))
        {
            list.Symbol("error", indicatorRect, skin.ErrorColor with { W = alpha });
        }
        else if (active)
        {
            PaintOrbitIndicator(list, indicatorCenter, statusColor, alpha);
        }
        else if (attention)
        {
            list.Symbol("warning", indicatorRect, skin.WarningColor with { W = alpha });
        }
        else
        {
            list.Symbol("pulse", indicatorRect, skin.DimTextColor with { W = alpha });
        }

        // Concise label clipped cleanly to the available width, with inline hover percentage at trailing end.
        string hoverPct = IsHovered && active ? FormatPercent(progress) : string.Empty;
        float textLeft = area.Min.X + LEFT_RESERVE;
        float textRight = area.Max.X - RIGHT_RESERVE - (hoverPct.Length > 0 ? PERCENT_RESERVE : 0.0f);
        float textRoom = MathF.Max(0.0f, textRight - textLeft);
        float scale = skin.TextScale * TEXT_SCALE_FACTOR;
        if (shownLabel.Length > 0 && textRoom > 8.0f)
        {
            string text = FitLabel(shownLabel, skin.Font, scale, textRoom);
            if (text.Length > 0)
            {
                Vector4 textColor = (holdSucceeded || holdFailed)
                    ? Vector4.Lerp(skin.TextColor, statusColor, 0.25f) with { W = alpha }
                    : skin.TextColor with { W = alpha };
                list.Text(text, new UIRect(new Vector2(textLeft, area.Min.Y), new Vector2(textRight, area.Max.Y)), Origin.Left, scale, textColor, markup: false);
            }
        }

        if (hoverPct.Length > 0)
        {
            var pctRect = new UIRect(
                new Vector2(area.Max.X - RIGHT_RESERVE - PERCENT_RESERVE, area.Min.Y),
                new Vector2(area.Max.X - RIGHT_RESERVE, area.Max.Y));
            Vector4 pctColor = Vector4.Lerp(skin.TextColor, statusColor, 0.35f) with { W = alpha };
            list.Text(hoverPct, pctRect, Origin.Right, scale * 0.94f, pctColor, markup: false);
        }

        // Smooth progress bar along the bottom edge while active.
        if (active)
        {
            float insetX = square ? 2.0f : MathF.Min(10.0f, radius * 0.9f);
            float trackWidth = area.Width - insetX * 2.0f;
            if (trackWidth > 6.0f)
            {
                float barHeight = 2.0f;
                float barY = area.Min.Y + 1.0f;
                var track = new UIRect(new Vector2(area.Min.X + insetX, barY), new Vector2(area.Max.X - insetX, barY + barHeight));
                list.RoundRect(track, barHeight * 0.5f, skin.TextColor with { W = 0.12f * alpha });

                if (progress >= 0.0f)
                {
                    float fillWidth = MathF.Max(barHeight * 2.0f, trackWidth * Math.Clamp(progress, 0.0f, 1.0f));
                    var fill = new UIRect(track.Min, new Vector2(track.Min.X + fillWidth, track.Max.Y));
                    list.RoundRect(fill, barHeight * 0.5f, statusColor with { W = 0.92f * alpha });
                }
                else
                {
                    float segWidth = trackWidth * 0.30f;
                    float slide = 0.5f - 0.5f * MathF.Cos(phase * 1.35f);
                    float segStart = track.Min.X + (trackWidth - segWidth) * slide;
                    var seg = new UIRect(new Vector2(segStart, barY), new Vector2(segStart + segWidth, barY + barHeight));
                    list.RoundRect(seg, barHeight * 0.5f, statusColor with { W = 0.85f * alpha });
                }
            }
        }
    }

    // Zero-allocation rotating orbital arc indicator drawn as four graduated capsule dots.
    private void PaintOrbitIndicator(UIDrawList list, Vector2 center, Vector4 color, float alpha)
    {
        const float orbitRadius = 4.2f;
        const float dotDiameter = 2.6f;
        const float dotRadius = dotDiameter * 0.5f;

        for (int i = 0; i < 4; i++)
        {
            float angle = phase - i * (MathF.Tau * 0.18f);
            float x = center.X + MathF.Cos(angle) * orbitRadius;
            float y = center.Y + MathF.Sin(angle) * orbitRadius;
            float dotAlpha = (1.0f - i * 0.22f) * alpha;
            var dot = new UIRect(new Vector2(x - dotRadius, y - dotRadius), new Vector2(x + dotRadius, y + dotRadius));
            list.RoundRect(dot, dotRadius, color with { W = dotAlpha });
        }
    }

    private string FitLabel(string text, UIFont font, float scale, float room)
    {
        if (ReferenceEquals(fittedLabel, text)
            && ReferenceEquals(fittedFont, font)
            && fittedScale == scale
            && MathF.Abs(fittedRoom - room) < 0.5f)
            return fittedText;

        fittedLabel = text;
        fittedFont = font;
        fittedScale = scale;
        fittedRoom = room;

        if (font.Measure(text, scale, markup: false).X <= room)
            return fittedText = text;

        float dots = font.Measure("…", scale, markup: false).X;
        if (room <= dots)
            return fittedText = string.Empty;

        int length = text.Length;
        while (length > 0 && font.Measure(text.AsSpan(0, length), scale, markup: false).X > room - dots)
            length--;
        if (length > 0 && char.IsHighSurrogate(text[length - 1]))
            length--;

        return fittedText = length > 0 ? text[..length].TrimEnd() + "…" : string.Empty;
    }

    protected override void OnClick() => OnPressed?.Invoke();
}
