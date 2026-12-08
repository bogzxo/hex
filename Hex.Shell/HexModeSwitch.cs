using System.Numerics;
using System.Runtime.CompilerServices;

using Horizon.Engine;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>The same mode selector in both windows. Only the destination creates or switches a scene.</summary>
internal static class HexModeSwitch
{
    // How big the faces' names are written, the title bar's menus' size. They grow with the interface size like every word
    private const float LABEL_TEXT = 0.14f;

    private static readonly ConditionalWeakTable<StackPanel, ModeSwitchPill> states = new();

    private static ModeSwitchPill StateFor(StackPanel row)
    {
        if (states.TryGetValue(row, out ModeSwitchPill? existing))
            return existing;

        var created = new ModeSwitchPill(row);
        states.Add(row, created);
        return created;
    }

    /// <summary>
    /// Zero-footprint sibling painter inserted before the mode-switch row once dressed or given a Handoff badge,
    /// keeping the row itself a plain <see cref="StackPanel"/> with only face buttons until Handoff is active.
    /// </summary>
    private sealed class ModeSwitchPill(StackPanel row) : UIComponent
    {
        private readonly StackPanel row = row;
        private UISpring pillX;
        private UISpring pillWidth;
        private bool pillInitialized;
        private HexFace? pendingFromFace;
        private bool useAccentPill;
        private bool useGlassPill;

        private Button? handoffButton;
        private string? handoffLabel;
        private string? handoffIcon;
        private Vector4? handoffColor;
        private Action? handoffPressed;

        public Button? HandoffButton => handoffButton;

        internal bool IsInitialized => pillInitialized;
        internal float PillX => pillX.Value;
        internal float PillWidth => pillWidth.Value;
        internal float PillTargetX => pillX.Target;
        internal float PillTargetWidth => pillWidth.Target;

        public bool UseAccentPill
        {
            get => useAccentPill;
            set => useAccentPill = value;
        }

        public bool UseGlassPill
        {
            get => useGlassPill;
            set => useGlassPill = value;
        }

        protected override bool HitTestVisible => false;

        protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

        public void EnsureAttached()
        {
            if (Parent is not null || row.Parent is not { } bar)
                return;

            Anchor = row.Anchor;
            Pivot = row.Pivot;
            Size = Vector2.Zero;

            IReadOnlyList<UIComponent> siblings = bar.Children;
            int index = -1;
            for (int i = 0; i < siblings.Count; i++)
            {
                if (ReferenceEquals(siblings[i], row))
                {
                    index = i;
                    break;
                }
            }

            if (index >= 0)
                bar.Insert(index, this);
            else
                bar.Add(this);
        }

        public void SetHandoff(string? label, string? icon, Vector4? color, Action? onPressed)
        {
            if (string.IsNullOrEmpty(label))
            {
                if (handoffButton is { Visible: true })
                {
                    handoffButton.Visible = false;
                    handoffButton.OnPressed = null;
                }

                handoffLabel = null;
                handoffIcon = null;
                handoffColor = null;
                handoffPressed = null;
                return;
            }

            string iconText = icon ?? string.Empty;
            if (handoffButton is { Visible: true }
                && string.Equals(handoffLabel, label, StringComparison.Ordinal)
                && string.Equals(handoffIcon, iconText, StringComparison.Ordinal)
                && handoffColor == color
                && ReferenceEquals(handoffPressed, onPressed))
                return;

            EnsureAttached();

            if (handoffButton is null)
            {
                handoffButton = new Button(label)
                {
                    Icon = iconText,
                    IconColor = color,
                    Style = "button_flat",
                    Animated = false,
                    LabelScale = LABEL_TEXT,
                    OnPressed = onPressed,
                    Visible = true
                };
                row.Insert(0, handoffButton);
            }
            else
            {
                handoffButton.Label = label;
                handoffButton.Icon = iconText;
                handoffButton.IconColor = color;
                handoffButton.OnPressed = onPressed;
                handoffButton.Visible = true;
            }

            handoffLabel = label;
            handoffIcon = iconText;
            handoffColor = color;
            handoffPressed = onPressed;
        }

        private Button? ActiveModeButton()
        {
            IReadOnlyList<UIComponent> children = row.Children;
            for (int i = 0; i < children.Count; i++)
            {
                if (children[i] is Button { Visible: true, Selected: true } button && !ReferenceEquals(button, handoffButton))
                    return button;
            }

            return null;
        }

        private Button? ButtonForFace(HexFace face)
        {
            IReadOnlyList<UIComponent> children = row.Children;
            for (int i = 0; i < children.Count; i++)
            {
                if (children[i] is Button { Visible: true } button
                    && !ReferenceEquals(button, handoffButton)
                    && TryFaceFromLabel(button.Label, out HexFace candidate)
                    && candidate == face)
                    return button;
            }

            return null;
        }

        public void AnimateFrom(HexFace from)
        {
            if (!UIDrawList.Motion || (Module is not null && MotionSpeed <= 0.0f))
                return;

            pendingFromFace = from;
            if (!row.Bounds.IsEmpty && ButtonForFace(from) is { Bounds.IsEmpty: false } fromButton)
            {
                pillX.Snap(fromButton.Bounds.Min.X - row.Bounds.Min.X);
                pillWidth.Snap(fromButton.Bounds.Width);
                pillInitialized = true;
                pendingFromFace = null;
            }
        }

        protected override void Update(float dt)
        {
            base.Update(dt);

            Button? active = ActiveModeButton();
            if (active is null || active.Bounds.IsEmpty || row.Bounds.IsEmpty)
                return;

            float targetX = active.Bounds.Min.X - row.Bounds.Min.X;
            float targetWidth = active.Bounds.Width;
            float speed = MotionSpeed;
            bool animate = speed > 0.0f && UIDrawList.Motion;

            if (pendingFromFace is { } fromFace)
            {
                pendingFromFace = null;
                if (animate && ButtonForFace(fromFace) is { Bounds.IsEmpty: false } fromButton && !ReferenceEquals(fromButton, active))
                {
                    pillX.Snap(fromButton.Bounds.Min.X - row.Bounds.Min.X);
                    pillWidth.Snap(fromButton.Bounds.Width);
                    pillInitialized = true;
                }
            }

            if (!pillInitialized || !animate)
            {
                pillX.Snap(targetX);
                pillWidth.Snap(targetWidth);
                pillInitialized = true;
                return;
            }

            pillX.SetTarget(targetX);
            pillWidth.SetTarget(targetWidth);

            bool movingX = pillX.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            bool movingW = pillWidth.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            if (movingX || movingW)
                GameEngine.Instance?.WindowManager?.RequestSmooth();
        }

        protected override void Paint(UIDrawList list)
        {
            if (!row.Visible || row.Bounds.IsEmpty)
                return;

            UISkin skin = list.Skin;
            bool square = skin.CornerRadius <= 0.0f;

            if (handoffButton is { Visible: true } handoff && !handoff.Bounds.IsEmpty)
            {
                UIRect hb = handoff.Bounds;
                float hRadius = square ? 0.0f : MathF.Min(hb.Height * 0.5f, MathF.Max(skin.CornerRadius, 6.0f));
                Vector4 tint = handoffColor ?? skin.AccentColor;
                list.RoundRect(hb, hRadius, tint with { W = useGlassPill ? 0.16f : 0.12f });
                list.RoundOutline(hb, hRadius, 1.0f, tint with { W = useGlassPill ? 0.58f : 0.42f });
            }

            if (pillInitialized && pillWidth.Value > 1.0f)
            {
                Button? active = ActiveModeButton();
                float minY = active is not null && !active.Bounds.IsEmpty ? active.Bounds.Min.Y : row.Bounds.Min.Y;
                float maxY = active is not null && !active.Bounds.IsEmpty ? active.Bounds.Max.Y : row.Bounds.Max.Y;
                var pill = new UIRect(
                    new Vector2(row.Bounds.Min.X + pillX.Value, minY),
                    new Vector2(row.Bounds.Min.X + pillX.Value + pillWidth.Value, maxY));

                float radius = square ? 0.0f : MathF.Min(pill.Height * 0.5f, MathF.Max(skin.CornerRadius, 6.0f));
                if (useAccentPill && useGlassPill)
                {
                    // High-opacity accent glass pill with crisp specular rim so active mode labels stay >= 4.5:1 across Fluid & Frosted Glass.
                    list.RoundRect(pill, radius, skin.AccentColor with { W = GLASS_ACCENT_ALPHA });
                    Vector4 outerRim = skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.34f) : new Vector4(1.0f, 1.0f, 1.0f, 0.62f);
                    list.RoundOutline(pill, radius, 1.0f, outerRim);
                    if (!square && pill.Width > 6.0f && pill.Height > 4.0f)
                    {
                        UIRect inner = pill.Shrink(new UIEdges(1.0f));
                        list.RoundOutline(inner, MathF.Max(0.0f, radius - 1.0f), 1.0f, new Vector4(1.0f, 1.0f, 1.0f, skin.Palette.IsDark ? 0.16f : 0.28f));
                    }
                }
                else if (useAccentPill)
                {
                    list.RoundRect(pill, radius, skin.AccentColor with { W = SOLID_ACCENT_ALPHA });
                }
                else if (useGlassPill)
                {
                    Vector4 fill = skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.14f) : new Vector4(1.0f, 1.0f, 1.0f, 0.58f);
                    Vector4 edge = skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.28f) : new Vector4(1.0f, 1.0f, 1.0f, 0.78f);
                    list.RoundRect(pill, radius, fill);
                    list.RoundOutline(pill, radius, 1.0f, edge);
                }
                else
                {
                    list.RoundRect(pill, radius, skin.TextColor with { W = 0.10f });
                    list.RoundOutline(pill, radius, 1.0f, skin.BorderColor with { W = skin.BorderColor.W * 0.65f });
                }
            }
        }
    }

    private const float GLASS_ACCENT_ALPHA = 0.90f;
    private const float SOLID_ACCENT_ALPHA = 0.96f;

    /// <summary>Computes the effective rendered fill colour of the active mode accent pill for contrast evaluation.</summary>
    internal static Vector4 ActivePillSurface(UISkin skin, bool glassy) =>
        ActivePillSurface(skin.Palette.Field, skin.Palette.Panel, skin.AccentColor, skin.CornerRadius, glassy);

    internal static Vector4 ActivePillSurface(Vector4 field, Vector4 panel, Vector4 accentColor, float cornerRadius, bool glassy)
    {
        bool rounded = cornerRadius > 0.0f;
        // Title bar ground matches HexFrame.Dress: Field for rounded skins, Panel for square skins.
        Vector4 titleGround = rounded ? field : panel;
        Vector4 ground = Vector4.Lerp(new Vector4(0.0f, 0.0f, 0.0f, 1.0f), titleGround with { W = 1.0f }, titleGround.W);
        Vector4 accent = accentColor with { W = 1.0f };

        float alpha = glassy ? GLASS_ACCENT_ALPHA : SOLID_ACCENT_ALPHA;
        return Vector4.Lerp(ground, accent, alpha) with { W = 1.0f };
    }

    /// <summary>Picks the highest-contrast foreground ink for text and icons sitting on the active mode accent pill.</summary>
    internal static Vector4 ActivePillInk(UISkin skin, bool glassy) =>
        ActivePillInk(
            skin.Palette.Field,
            skin.Palette.Panel,
            skin.AccentColor,
            skin.Palette.OnAccent,
            skin.Palette.Text,
            skin.Palette.IsDark,
            skin.Palette.LightField,
            skin.CornerRadius,
            glassy);

    internal static Vector4 ActivePillInk(
        Vector4 field,
        Vector4 panel,
        Vector4 accentColor,
        Vector4 paletteOnAccent,
        Vector4 paletteText,
        bool isDark,
        bool lightField,
        float cornerRadius,
        bool glassy)
    {
        Vector4 pillSurface = ActivePillSurface(field, panel, accentColor, cornerRadius, glassy);

        Vector4 darkField = lightField ? new Vector4(0.06f, 0.07f, 0.09f, 1.0f) : field with { W = 1.0f };
        Vector4 lightText = isDark ? paletteText with { W = 1.0f } : Vector4.One;
        Vector4 onAccent = paletteOnAccent with { W = 1.0f };

        Vector4 best = onAccent;
        float bestContrast = UIPalette.Contrast(onAccent, pillSurface);

        foreach (Vector4 candidate in (ReadOnlySpan<Vector4>)[darkField, lightText, Vector4.One, new Vector4(0.06f, 0.07f, 0.09f, 1.0f)])
        {
            float contrast = UIPalette.Contrast(candidate, pillSurface);
            if (contrast > bestContrast)
            {
                best = candidate;
                bestContrast = contrast;
            }
        }

        // Fall back to pure black only if a mid-luminance custom accent still falls short of WCAG AA 4.5:1.
        if (bestContrast < 4.5f)
        {
            var black = new Vector4(0.0f, 0.0f, 0.0f, 1.0f);
            if (UIPalette.Contrast(black, pillSurface) > bestContrast)
                best = black;
        }

        return best;
    }

    /// <summary>
    /// The selector dressed for a skin. Every rounded skin highlights the active mode with the mode's accent pill
    /// (solid on flat/flush looks, high-opacity luminous accent glass on glass looks); square skins keep the quiet pill.
    /// </summary>
    public static void Dress(Button? destination, UISkin skin, bool glassy = false)
    {
        if (destination?.Parent is not StackPanel row)
            return;

        bool accent = skin.CornerRadius > 0.0f;
        ModeSwitchPill state = StateFor(row);
        state.EnsureAttached();
        state.UseAccentPill = accent;
        state.UseGlassPill = glassy && skin.CornerRadius > 0.0f;

        Vector4 activeInk = ActivePillInk(skin, glassy);
        Button? handoff = state.HandoffButton;
        IReadOnlyList<UIComponent> children = row.Children;
        for (int i = 0; i < children.Count; i++)
        {
            if (children[i] is not Button button || ReferenceEquals(button, handoff))
                continue;

            // ModeSwitchPill is the sole active-pill painter so the pill glides cleanly in both directions without
            // an instant static Primary fill snapping on top of the destination button on frame 1.
            button.Primary = false;
            button.SuppressSelectionFill = true;
            // Pick ink by WCAG contrast against the rendered active pill (both flat and glass looks).
            Vector4? ink = accent && button.Selected ? activeInk : null;
            button.LabelColor = ink;
            button.IconColor = ink;
        }
    }

    public static bool RestoreFocus(UICompositor compositor, UIComponent? previous)
    {
        if (previous is null || previous.Module?.Compositor != compositor || !previous.IsShownInHierarchy || !previous.EnabledInHierarchy)
            return false;
        compositor.Focus = previous;
        return true;
    }

    /// <summary>
    /// The faces on the title bar, Dawn, Noon and Dusk, the one showing marked and the others taking you there through
    /// <paramref name="pick"/>. Hands back a button of the row, which is what the row is found by.
    /// </summary>
    public static Button Add(TitleBar bar, HexFace current, Action<HexFace> pick)
    {
        var row = bar.Add(new StackPanel { Direction = UIDirection.Horizontal, Spacing = 2.0f, Anchor = Origin.Right, Pivot = Origin.Right });
        foreach (HexFace face in (ReadOnlySpan<HexFace>)[HexFace.Dawn, HexFace.Noon, HexFace.Dusk])
        {
            // No Agentic with No AI on, the row is the editor and the terminal
            if (face == HexFace.Noon && !Hex.Core.Modules.HexModules.IsEnabled(Hex.Core.Modules.HexModuleId.Agentic))
                continue;
            row.Add(new Button(face.Name()) { Icon = face.Icon(), Style = "button_flat", Animated = false, SuppressSelectionFill = true, LabelScale = LABEL_TEXT });
        }
        Button first = (Button)row.Children[0];
        Select(first, current, pick);
        return first;
    }

    /// <summary>The face showing marked on the row, the rest made to take you to theirs. Dawn and Noon trade places without a new scene.</summary>
    public static void Select(Button? anyInRow, HexFace current, Action<HexFace> pick)
    {
        if (anyInRow?.Parent is not StackPanel row)
            return;

        Button? handoff = states.TryGetValue(row, out ModeSwitchPill? state) ? state.HandoffButton : null;
        IReadOnlyList<UIComponent> children = row.Children;
        for (int i = 0; i < children.Count; i++)
        {
            if (children[i] is not Button button || ReferenceEquals(button, handoff))
                continue;

            // Known by the name it shows, which isn't the enum's own for the agents' face
            if (!TryFaceFromLabel(button.Label, out HexFace face))
                continue;

            bool active = face == current;
            button.Selected = active;
            button.Tooltip = HexText.Get(active ? "modes.active" : "modes.switch", ("name", face.Name()));
            HexFace chosen = face;
            button.OnPressed = active ? null : () => pick(chosen);
        }
    }

    /// <summary>
    /// Starts the active mode pill at <paramref name="from"/>'s button so it glides smoothly to the currently selected
    /// face button across scene swaps (Dawn/Agentic &lt;-&gt; Dusk).
    /// </summary>
    public static void AnimateFrom(Button? anyInRow, HexFace from)
    {
        if (anyInRow?.Parent is not StackPanel row)
            return;

        ModeSwitchPill state = StateFor(row);
        state.EnsureAttached();
        state.AnimateFrom(from);
    }

    /// <summary>
    /// Shows, updates, or hides the optional Handoff pill button on the mode switch row without allocating when unchanged.
    /// </summary>
    public static void SetHandoff(Button? anyInRow, string? label, string? icon, Vector4? color, Action? onPressed)
    {
        if (anyInRow?.Parent is StackPanel row)
            StateFor(row).SetHandoff(label, icon, color, onPressed);
    }

    internal static bool TryGetPillState(Button? anyInRow, out float x, out float width, out float targetX, out float targetWidth)
    {
        if (anyInRow?.Parent is StackPanel row && states.TryGetValue(row, out ModeSwitchPill? state) && state.IsInitialized)
        {
            x = state.PillX;
            width = state.PillWidth;
            targetX = state.PillTargetX;
            targetWidth = state.PillTargetWidth;
            return true;
        }

        x = width = targetX = targetWidth = 0.0f;
        return false;
    }

    private static bool TryFaceFromLabel(string label, out HexFace face)
    {
        foreach (HexFace candidate in (ReadOnlySpan<HexFace>)[HexFace.Dawn, HexFace.Noon, HexFace.Dusk])
        {
            if (string.Equals(candidate.Name(), label, StringComparison.Ordinal))
            {
                face = candidate;
                return true;
            }
        }

        face = default;
        return false;
    }
}
