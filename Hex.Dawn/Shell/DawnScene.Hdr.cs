using System.Globalization;
using System.Numerics;

using Hex.Core;

using Horizon.Core;
using Horizon.Platform;
using Horizon.Rendering.PostProcessing;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Hex HDR / EDR headroom controller and SDR vs. HDR split-wipe comparison overlay.
// Smoothly tracks display EDR headroom via a critically damped spring, compresses back to 1.0x SDR
// on battery/Low Power Mode or when disabled, and paints a crisp frosted split-comparison overlay on demand.
internal sealed partial class DawnScene
{
    private static readonly string? EnvHorizonHdr = Environment.GetEnvironmentVariable("HORIZON_HDR");

    private UISpring effectiveHdrHeadroomSpring = new(1.0f);
    private float hdrSplitPreviewRatio = 0.5f;
    private bool hdrSplitPreviewOpen;
    private bool hdrDisplayIsHdr;
    private float hdrDisplayHeadroom = 1.0f;
    private float hdrSdrWhiteNits = HexHdrInspector.DEFAULT_SDR_WHITE_NITS;
    private bool hdrBatteryLimited;
    private bool hdrHeadroomSettled = true;
    private bool? hdrLastPreferred;
    private MacEdrTelemetry? macEdrReport;
    private StatusItem? macEdrItem;
    private string? macEdrHeadroomLabel;
    private string? macEdrDetails;
    private HdrSplitOverlayComponent? hdrSplitOverlay;
    private string? macHdrStatusText;

    // Cached telemetry string so repeated Paint/status queries allocate zero strings while values stay steady.
    private string? cachedHdrTelemetry;
    private float cachedTelemetryHeadroom = float.NaN;
    private float cachedTelemetryNits = float.NaN;
    private bool cachedTelemetryHdr;
    private bool cachedTelemetryBattery;

    /// <summary>Current smoothly animated effective EDR headroom multiplier (1.0x for SDR, up to HdrHeadroomCap).</summary>
    public float EffectiveHdrHeadroom => effectiveHdrHeadroomSpring.Value;

    /// <summary>Whether the live SDR vs. HDR split-wipe comparison overlay is currently visible.</summary>
    public bool HdrSplitPreviewOpen => hdrSplitPreviewOpen;

    /// <summary>Normalized horizontal position of the split-wipe divider (0.0 to 1.0).</summary>
    public float HdrSplitPreviewRatio => hdrSplitPreviewRatio;

    /// <summary>Registers HDR/EDR commands in the View > Appearance palette group.</summary>
    internal void BuildHdrCommands()
    {
        commands.Add("View/appearance", "Toggle HDR / EDR Mode", ToggleHdrMode, icon: "sparkle")
            .IsChecked = () => !string.Equals(settings.HdrMode, "off", StringComparison.OrdinalIgnoreCase);

        commands.Add("View/appearance", "Toggle SDR / HDR Split Preview", ToggleHdrSplitPreview, icon: "split-horizontal")
            .IsChecked = () => HdrSplitPreviewOpen;
    }

    /// <summary>
    /// Computes the target EDR headroom multiplier from settings, display capabilities, battery state, and
    /// optional <c>HORIZON_HDR</c> environment override.
    /// </summary>
    internal static float ComputeTargetHdrHeadroom(
        string? hdrMode,
        float hdrHeadroomCap,
        bool hdrBatterySdr,
        bool displayIsHdr,
        float displayHeadroom,
        bool savesEnergy,
        string? envOverride = null)
    {
        if (IsEnvHdrDisabled(envOverride))
            return 1.0f;

        if (string.Equals(hdrMode, "off", StringComparison.OrdinalIgnoreCase))
            return 1.0f;

        if (hdrBatterySdr && savesEnergy)
            return 1.0f;

        float cap = float.IsFinite(hdrHeadroomCap)
            ? Math.Clamp(hdrHeadroomCap, HexSettings.LEAST_HDR_HEADROOM_CAP, HexSettings.MOST_HDR_HEADROOM_CAP)
            : 2.5f;
        float hardware = float.IsFinite(displayHeadroom) ? MathF.Max(1.0f, displayHeadroom) : 1.0f;

        if (string.Equals(hdrMode, "on", StringComparison.OrdinalIgnoreCase))
            return displayIsHdr && hardware > 1.0f ? Math.Clamp(hardware, 1.0f, cap) : cap;

        // "auto" (default): use EDR headroom only when hardware reports HDR support.
        return displayIsHdr ? Math.Clamp(hardware, 1.0f, cap) : 1.0f;
    }

    private static bool IsEnvHdrDisabled(string? value) =>
        string.Equals(value, "off", StringComparison.OrdinalIgnoreCase)
        || string.Equals(value, "0", StringComparison.OrdinalIgnoreCase)
        || string.Equals(value, "false", StringComparison.OrdinalIgnoreCase);

    /// <summary>Every tick: syncs hardware DisplayColorInfo into the HDR headroom spring and updates swapchain/target HDR preference on change.</summary>
    private void UpdateHdr(float dt)
    {
        DisplayColorInfo display = WindowManager.DisplayColor;
        UpdateHdrHeadroom(dt, display.IsHdrActive, display.EffectiveHeadroom, display.SdrWhiteNits);
        SyncHdrPipelinePreferences();
        if (OperatingSystem.IsMacOS())
            ReportMacEdr(display);
        SyncHdrSplitOverlayHost();
    }

    internal readonly record struct MacEdrTelemetry(
        string Mode, float Potential, float Current, float Used, bool Enabled, bool BatteryLimited)
    {
        public string Headroom => FormattableString.Invariant($"{(Used > 1.02f ? "EDR" : "SDR")} {Used:F2}×");
        public string Details => FormattableString.Invariant(
            $"{Mode}: potential={Potential:F2}x, current={Current:F2}x, tone mapping={Used:F2}x, requested={Enabled}, battery limited={BatteryLimited}.");
    }

    private void ReportMacEdr(DisplayColorInfo display)
    {
        var next = new MacEdrTelemetry(settings.HdrMode, display.MaxPotentialHeadroom, display.CurrentHeadroom,
            effectiveHdrHeadroomSpring.Target, hdrLastPreferred == true, hdrBatteryLimited);
        if (macEdrReport == next)
            return;

        macEdrReport = next;
        macEdrHeadroomLabel = next.Headroom;
        macEdrDetails = next.Details;
        if (macEdrItem is { } item)
        {
            item.Text = macEdrHeadroomLabel;
            item.Tooltip = macEdrDetails;
        }
        imagePicture.DisplayHeadroomLabel = macEdrHeadroomLabel;
        RefreshMacHdrStatus();
        Horizon.Logging.Log.Info($"[EDR] {macEdrDetails}");
    }

    private void SyncHdrSplitOverlayHost()
    {
        if (!hdrSplitPreviewOpen || hdrSplitOverlay is null)
            return;

        UIComponent? host = imageView is not null ? imageView : center;
        if (host is not null && hdrSplitOverlay.Parent != host)
            host.Add(hdrSplitOverlay);

        bool shouldShow = imageView is null || imageView.Visible;
        if (hdrSplitOverlay.Visible != shouldShow)
            hdrSplitOverlay.Visible = shouldShow;
    }

    /// <summary>
    /// Computes whether the active HDR setting and effective headroom should request an HDR swapchain and FP16 targets.
    /// Respects <c>HORIZON_HDR=off</c> and stays disabled during headless self-tests to avoid swapchain churn.
    /// </summary>
    internal static bool ResolvePreferHdrPipeline(string? hdrMode, float effectiveHeadroom, bool selfTest, string? envOverride = null)
    {
        if (selfTest || IsEnvHdrDisabled(envOverride))
            return false;

        if (string.Equals(hdrMode, "off", StringComparison.OrdinalIgnoreCase))
            return false;

        return string.Equals(hdrMode, "on", StringComparison.OrdinalIgnoreCase) || effectiveHeadroom > 1.02f;
    }

    private void SyncHdrPipelinePreferences()
    {
        if (options.SelfTest)
            return;

        // A Mac can report a current headroom of 1 until the app starts presenting EDR content.
        // Use the screen's potential to opt in, and use its live headroom to tone map.
        float pipelineHeadroom = OperatingSystem.IsMacOS() && string.Equals(settings.HdrMode, "auto", StringComparison.OrdinalIgnoreCase)
            ? hdrBatteryLimited ? 1.0f : WindowManager.DisplayColor.MaxPotentialHeadroom
            : EffectiveHdrHeadroom;
        bool wantHdr = ResolvePreferHdrPipeline(settings.HdrMode, pipelineHeadroom, options.SelfTest, EnvHorizonHdr);
        if (hdrLastPreferred == wantHdr)
            return;

        hdrLastPreferred = wantHdr;
        PostTarget.PreferHdrTargets = wantHdr;
        WindowManager.PreferHdr = wantHdr;
    }

    /// <summary>
    /// Advances the effective HDR headroom spring toward the hardware/policy target.
    /// Allocates zero memory and returns immediately when settled with unchanged target.
    /// </summary>
    internal void UpdateHdrHeadroom(float dt, bool displayIsHdr, float displayHeadroom, float sdrWhiteNits)
    {
        hdrDisplayIsHdr = displayIsHdr;
        hdrDisplayHeadroom = float.IsFinite(displayHeadroom) ? MathF.Max(1.0f, displayHeadroom) : 1.0f;
        hdrSdrWhiteNits = float.IsFinite(sdrWhiteNits) && sdrWhiteNits > 0.0f ? sdrWhiteNits : HexHdrInspector.DEFAULT_SDR_WHITE_NITS;

        bool savesEnergy = PlatformPower.SavesEnergy;
        bool batteryLimited = settings.HdrBatterySdr && savesEnergy
            && !string.Equals(settings.HdrMode, "off", StringComparison.OrdinalIgnoreCase)
            && !IsEnvHdrDisabled(EnvHorizonHdr);
        hdrBatteryLimited = batteryLimited;

        float target = ComputeTargetHdrHeadroom(
            settings.HdrMode,
            settings.HdrHeadroomCap,
            settings.HdrBatterySdr,
            hdrDisplayIsHdr,
            hdrDisplayHeadroom,
            savesEnergy,
            EnvHorizonHdr);

        if (hdrHeadroomSettled && MathF.Abs(effectiveHdrHeadroomSpring.Target - target) <= 1e-4f)
            return;

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        if (!animate)
        {
            effectiveHdrHeadroomSpring.Snap(target);
            hdrHeadroomSettled = true;
            return;
        }

        effectiveHdrHeadroomSpring.SetTarget(target);
        bool moving = effectiveHdrHeadroomSpring.Step(dt, response: 0.34f, dampingRatio: 1.0f, speedScale: speed);
        hdrHeadroomSettled = !moving;

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Cycles HDR/EDR mode between auto, on, and off and persists the setting.</summary>
    internal void ToggleHdrMode()
    {
        settings.HdrMode = settings.HdrMode switch
        {
            "auto" => "on",
            "on" => "off",
            _ => "auto"
        };

        hdrHeadroomSettled = false;
        SaveSettings();
        if (OperatingSystem.IsMacOS())
        {
            UpdateHdr(0.0f);
            Say(HdrStatusMessage(macEdrHeadroomLabel!), details: macEdrDetails);
            macHdrStatusText = messageItem.Text;
        }
        else
        {
            Say(HdrStatusMessage(FormatHdrTelemetry()));
        }
        Engine.WindowManager?.RequestSmooth();
    }

    private string HdrStatusMessage(string telemetry) => $"HDR / EDR mode: {settings.HdrMode} ({telemetry}).";

    private void RefreshMacHdrStatus()
    {
        if (macHdrStatusText is null)
            return;

        if (messageItem.Text != macHdrStatusText)
        {
            macHdrStatusText = null;
            return;
        }

        macHdrStatusText = UIRichText.Plain(HdrStatusMessage(macEdrHeadroomLabel!));
        messageItem.Text = macHdrStatusText;
        messageItem.Tooltip = macEdrDetails!;
    }

    /// <summary>Toggles the live SDR 1.0x vs. HDR/EDR vertical split-wipe comparison overlay.</summary>
    internal void ToggleHdrSplitPreview()
    {
        SetHdrSplitPreview(!hdrSplitPreviewOpen);
        Say(hdrSplitPreviewOpen ? "SDR / HDR split preview enabled." : "SDR / HDR split preview off.");
    }

    /// <summary>Explicitly shows or hides the live SDR vs. HDR split-wipe comparison overlay.</summary>
    internal void SetHdrSplitPreview(bool open)
    {
        if (hdrSplitPreviewOpen == open)
            return;

        hdrSplitPreviewOpen = open;
        if (open)
        {
            hdrSplitOverlay ??= new HdrSplitOverlayComponent(this);
            UIComponent host = imageView is not null ? imageView : center;
            if (hdrSplitOverlay.Parent != host)
                host.Add(hdrSplitOverlay);
            else if (host.Children.Count > 0 && host.Children[^1] != hdrSplitOverlay)
                host.MoveChild(hdrSplitOverlay, host.Children.Count - 1);
            hdrSplitOverlay.Visible = imageView is null || imageView.Visible;
        }
        else if (hdrSplitOverlay is not null)
        {
            hdrSplitOverlay.Visible = false;
            hdrSplitOverlay.Parent?.Remove(hdrSplitOverlay);
        }

        Engine.WindowManager?.NoteChange();
    }

    /// <summary>Sets the horizontal position (0.0 to 1.0) of the SDR vs. HDR split divider.</summary>
    internal void SetHdrSplitRatio(float ratio)
    {
        float clamped = float.IsFinite(ratio) ? Math.Clamp(ratio, 0.0f, 1.0f) : 0.5f;
        if (MathF.Abs(clamped - hdrSplitPreviewRatio) <= 1e-4f)
            return;

        hdrSplitPreviewRatio = clamped;
        Engine.WindowManager?.NoteChange();
    }

    /// <summary>Formats concise HDR/EDR status telemetry for status bars and split-wipe badges.</summary>
    internal string FormatHdrTelemetry()
    {
        if (macEdrHeadroomLabel is { } macLabel)
            return macLabel;

        float headroom = EffectiveHdrHeadroom;
        if (cachedHdrTelemetry is not null
            && MathF.Abs(headroom - cachedTelemetryHeadroom) < 0.02f
            && MathF.Abs(hdrSdrWhiteNits - cachedTelemetryNits) < 0.5f
            && hdrDisplayIsHdr == cachedTelemetryHdr
            && hdrBatteryLimited == cachedTelemetryBattery)
        {
            return cachedHdrTelemetry;
        }

        cachedTelemetryHeadroom = headroom;
        cachedTelemetryNits = hdrSdrWhiteNits;
        cachedTelemetryHdr = hdrDisplayIsHdr;
        cachedTelemetryBattery = hdrBatteryLimited;
        cachedHdrTelemetry = FormatHdrTelemetry(headroom, hdrSdrWhiteNits, hdrDisplayIsHdr, hdrBatteryLimited);
        return cachedHdrTelemetry;
    }

    /// <summary>Pure formatter for HDR/EDR status telemetry.</summary>
    internal static string FormatHdrTelemetry(float effectiveHeadroom, float sdrWhiteNits, bool displayIsHdr, bool batteryLimited, string gamutLabel = "P3")
    {
        if (batteryLimited)
            return "SDR 1.0× (Battery)";

        float nits = float.IsFinite(sdrWhiteNits) && sdrWhiteNits > 0.0f ? sdrWhiteNits : HexHdrInspector.DEFAULT_SDR_WHITE_NITS;
        if (effectiveHeadroom > 1.02f)
            return string.Create(CultureInfo.InvariantCulture, $"EDR {effectiveHeadroom:0.0}× · {MathF.Round(nits):0} nits · {gamutLabel}");

        string gamut = displayIsHdr ? gamutLabel : "sRGB";
        return string.Create(CultureInfo.InvariantCulture, $"SDR 1.0× · {MathF.Round(nits):0} nits · {gamut}");
    }

    /// <summary>
    /// Resolves the active picture viewport and rendered image rectangle for the SDR vs. HDR split overlay
    /// so the hairline, drag handle, and telemetry badges stay strictly inside the displayed image area.
    /// </summary>
    private (UIRect Viewport, UIRect Image) ResolveHdrSplitRects(UIRect fallback)
    {
        if (imageView is null || !imageView.Visible || imagePicture is null || imagePicture.Bounds.IsEmpty)
            return (fallback, fallback);

        UIRect viewport = imagePicture.Bounds.Intersect(imageView.Bounds);
        if (viewport.IsEmpty)
            return (fallback, fallback);

        int width = 0, height = 0;
        if (imagePicture.Inspector.Source is { Width: > 0, Height: > 0 } src)
        {
            width = src.Width;
            height = src.Height;
        }
        else if (imagePicture.Picture is { IsValid: true, Width: > 0, Height: > 0 } tex)
        {
            width = (int)tex.Width;
            height = (int)tex.Height;
        }

        float shown = imagePicture.Shown;
        if (width <= 0 || height <= 0 || shown <= 0.0f || !float.IsFinite(shown))
            return (viewport, viewport);

        UIRect rendered = UIRect.FromCenter(viewport.Center, new Vector2(width * shown, height * shown));
        UIRect clipped = rendered.Intersect(viewport);
        return (viewport, clipped.IsEmpty ? viewport : clipped);
    }

    /// <summary>
    /// Paints the vertical SDR 1.0x vs. HDR/EDR split-comparison hairline, center frosted drag handle,
    /// and top glass telemetry badges when <see cref="HdrSplitPreviewOpen"/> is active.
    /// </summary>
    internal void PaintHdrSplitOverlay(UIDrawList list, UIRect bounds) =>
        PaintHdrSplitOverlay(list, bounds, bounds);

    /// <summary>
    /// Resolves the concise or full label and clamped rectangle for one side of the SDR/EDR split overlay
    /// so telemetry pills never hang past the clipped picture bounds.
    /// </summary>
    internal static bool TryFitHdrSplitBadge(
        UIRect clippedImage,
        float splitX,
        bool rightSide,
        float dividerGap,
        float edgeInset,
        string fullLabel,
        float fullWidth,
        string compactLabel,
        float compactWidth,
        float bottom,
        float top,
        out string label,
        out UIRect rect)
    {
        float minX = clippedImage.Min.X + edgeInset;
        float maxX = clippedImage.Max.X - edgeInset;
        float available = rightSide
            ? maxX - (splitX + dividerGap)
            : (splitX - dividerGap) - minX;

        if (available <= 0.0f)
        {
            label = string.Empty;
            rect = default;
            return false;
        }

        float width;
        if (fullWidth <= available)
        {
            label = fullLabel;
            width = fullWidth;
        }
        else if (compactWidth <= available)
        {
            label = compactLabel;
            width = compactWidth;
        }
        else
        {
            label = string.Empty;
            rect = default;
            return false;
        }

        if (rightSide)
        {
            float x0 = splitX + dividerGap;
            float x1 = MathF.Min(x0 + width, maxX);
            rect = new UIRect(new Vector2(x0, bottom), new Vector2(x1, top));
        }
        else
        {
            float x1 = splitX - dividerGap;
            float x0 = MathF.Max(x1 - width, minX);
            rect = new UIRect(new Vector2(x0, bottom), new Vector2(x1, top));
        }

        return rect.Width > 0.0f;
    }

    private void PaintHdrSplitOverlay(UIDrawList list, UIRect viewport, UIRect imageRect)
    {
        if (!hdrSplitPreviewOpen || viewport.IsEmpty || imageRect.IsEmpty)
            return;

        UIRect clippedImage = imageRect.Intersect(viewport);
        if (clippedImage.IsEmpty)
            return;

        list.PushClip(viewport);

        float splitX = clippedImage.Min.X + clippedImage.Width * hdrSplitPreviewRatio;

        // Vertical hairline divider with subtle dark contrast halo scoped strictly to the image height
        list.Rect(new UIRect(new Vector2(splitX - 2.0f, clippedImage.Min.Y), new Vector2(splitX + 2.0f, clippedImage.Max.Y)), new Vector4(0.0f, 0.0f, 0.0f, 0.32f));
        list.Rect(new UIRect(new Vector2(splitX - 0.75f, clippedImage.Min.Y), new Vector2(splitX + 0.75f, clippedImage.Max.Y)), new Vector4(1.0f, 1.0f, 1.0f, 0.88f));

        // Center frosted drag handle pill sized gently when the displayed image is compact
        float handleHeight = Math.Clamp(clippedImage.Height * 0.45f, 22.0f, 40.0f);
        var handle = UIRect.FromCenter(new Vector2(splitX, clippedImage.Center.Y), new Vector2(20.0f, handleHeight));
        float handleRadius = handle.Width * 0.5f;
        list.Glass(handle, handleRadius, blur: 16.0f, bend: 5.0f);
        list.RoundRect(handle, handleRadius, new Vector4(0.10f, 0.11f, 0.15f, 0.74f));
        list.RoundOutline(handle, handleRadius, 1.0f, new Vector4(1.0f, 1.0f, 1.0f, 0.42f));
        float gripHalf = MathF.Min(7.0f, handleHeight * 0.25f);
        list.Rect(new UIRect(new Vector2(splitX - 2.5f, handle.Center.Y - gripHalf), new Vector2(splitX - 1.0f, handle.Center.Y + gripHalf)), new Vector4(1.0f, 1.0f, 1.0f, 0.80f));
        list.Rect(new UIRect(new Vector2(splitX + 1.0f, handle.Center.Y - gripHalf), new Vector2(splitX + 2.5f, handle.Center.Y + gripHalf)), new Vector4(1.0f, 1.0f, 1.0f, 0.80f));

        // Top glass labels: "SDR 1.0×" on left, "EDR" + telemetry on right, kept strictly inside the clipped picture
        // bounds (dropping the telemetry suffix to "SDR"/"EDR" on compact images) and clear of the HDR toolbar.
        UISkin skin = list.Skin;
        const float textScale = 0.125f;
        const float pillHeight = 24.0f;
        const float topInset = 10.0f;
        const float toolbarClearance = 46.0f;
        const float dividerGap = 10.0f;
        const float edgeInset = 6.0f;

        float maxPillTop = viewport.Max.Y - toolbarClearance;
        float preferredTop = clippedImage.Height >= pillHeight + handleHeight + 28.0f
            ? MathF.Min(clippedImage.Max.Y - topInset, maxPillTop)
            : MathF.Min(clippedImage.Max.Y + topInset + pillHeight, maxPillTop);
        float bottom = preferredTop - pillHeight;
        if (bottom > viewport.Min.Y + 8.0f && preferredTop <= viewport.Max.Y - 8.0f)
        {
            const string leftFull = "SDR 1.0×";
            const string leftCompact = "SDR";
            string telemetry = FormatHdrTelemetry();
            string rightFull = macEdrHeadroomLabel ?? (telemetry.StartsWith("EDR", StringComparison.Ordinal) ? telemetry : $"EDR · {telemetry}");
            string rightCompact = macEdrHeadroomLabel ?? (telemetry.StartsWith("EDR", StringComparison.Ordinal) ? "EDR" : "SDR");

            Vector2 leftFullMeasure = skin.Font.Measure(leftFull, textScale, markup: false);
            Vector2 leftCompactMeasure = skin.Font.Measure(leftCompact, textScale, markup: false);
            Vector2 rightFullMeasure = skin.Font.Measure(rightFull, textScale, markup: false);
            Vector2 rightCompactMeasure = skin.Font.Measure(rightCompact, textScale, markup: false);

            Vector4 pillFill = skin.Palette.Raised with { W = 0.82f };
            Vector4 pillOutline = new Vector4(1.0f, 1.0f, 1.0f, skin.Palette.IsDark ? 0.24f : 0.55f);

            if (TryFitHdrSplitBadge(clippedImage, splitX, rightSide: false, dividerGap, edgeInset,
                    leftFull, leftFullMeasure.X + 18.0f, leftCompact, leftCompactMeasure.X + 14.0f, bottom, preferredTop,
                    out string leftLabel, out UIRect leftRect))
            {
                Vector2 measure = ReferenceEquals(leftLabel, leftFull) ? leftFullMeasure : leftCompactMeasure;
                float radius = pillHeight * 0.5f;
                list.Glass(leftRect, radius, blur: 14.0f, bend: 4.0f);
                list.RoundRect(leftRect, radius, pillFill);
                list.RoundOutline(leftRect, radius, 1.0f, pillOutline);
                list.Text(leftLabel, new Vector2(leftRect.Center.X - measure.X * 0.5f, leftRect.Center.Y + measure.Y * 0.5f), textScale, skin.TextColor, markup: false);
            }

            if (TryFitHdrSplitBadge(clippedImage, splitX, rightSide: true, dividerGap, edgeInset,
                    rightFull, rightFullMeasure.X + 18.0f, rightCompact, rightCompactMeasure.X + 14.0f, bottom, preferredTop,
                    out string rightLabel, out UIRect rightRect))
            {
                Vector2 measure = ReferenceEquals(rightLabel, rightFull) ? rightFullMeasure : rightCompactMeasure;
                float radius = pillHeight * 0.5f;
                list.Glass(rightRect, radius, blur: 14.0f, bend: 4.0f);
                list.RoundRect(rightRect, radius, pillFill);
                list.RoundOutline(rightRect, radius, 1.0f, pillOutline);
                list.Text(rightLabel, new Vector2(rightRect.Center.X - measure.X * 0.5f, rightRect.Center.Y + measure.Y * 0.5f), textScale, skin.TextColor, markup: false);
            }
        }

        list.PopClip();
    }

    private sealed class HdrSplitOverlayComponent : UIComponent
    {
        private readonly DawnScene owner;

        public HdrSplitOverlayComponent(DawnScene owner)
        {
            this.owner = owner;
            Fill = UIFill.Both;
            ZOffset = 0;
            Visible = false;
        }

        protected override bool HitTestVisible => false;

        protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

        protected override void Paint(UIDrawList list)
        {
            var (viewport, imageRect) = owner.ResolveHdrSplitRects(Bounds);
            owner.PaintHdrSplitOverlay(list, viewport, imageRect);
        }
    }
}
