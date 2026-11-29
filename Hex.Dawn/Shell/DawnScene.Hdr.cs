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
    private HdrSplitOverlayComponent? hdrSplitOverlay;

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

        bool wantHdr = ResolvePreferHdrPipeline(settings.HdrMode, EffectiveHdrHeadroom, options.SelfTest, EnvHorizonHdr);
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
        Say($"HDR / EDR mode: {settings.HdrMode} ({FormatHdrTelemetry()}).");
        Engine.WindowManager?.RequestSmooth();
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
            if (hdrSplitOverlay.Parent != chrome.Root)
                chrome.Root.Add(hdrSplitOverlay);
            hdrSplitOverlay.Visible = true;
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
    /// Paints the vertical SDR 1.0x vs. HDR/EDR split-comparison hairline, center frosted drag handle,
    /// and top glass telemetry badges when <see cref="HdrSplitPreviewOpen"/> is active.
    /// </summary>
    internal void PaintHdrSplitOverlay(UIDrawList list, UIRect bounds)
    {
        if (!hdrSplitPreviewOpen || bounds.IsEmpty)
            return;

        float splitX = bounds.Min.X + bounds.Width * hdrSplitPreviewRatio;

        // Vertical hairline divider with subtle dark contrast halo
        list.Rect(new UIRect(new Vector2(splitX - 2.0f, bounds.Min.Y), new Vector2(splitX + 2.0f, bounds.Max.Y)), new Vector4(0.0f, 0.0f, 0.0f, 0.32f));
        list.Rect(new UIRect(new Vector2(splitX - 0.75f, bounds.Min.Y), new Vector2(splitX + 0.75f, bounds.Max.Y)), new Vector4(1.0f, 1.0f, 1.0f, 0.88f));

        // Center frosted drag handle pill
        var handle = UIRect.FromCenter(new Vector2(splitX, bounds.Center.Y), new Vector2(20.0f, 40.0f));
        float handleRadius = handle.Width * 0.5f;
        list.Glass(handle, handleRadius, blur: 16.0f, bend: 5.0f);
        list.RoundRect(handle, handleRadius, new Vector4(0.10f, 0.11f, 0.15f, 0.74f));
        list.RoundOutline(handle, handleRadius, 1.0f, new Vector4(1.0f, 1.0f, 1.0f, 0.42f));
        list.Rect(new UIRect(new Vector2(splitX - 2.5f, handle.Center.Y - 7.0f), new Vector2(splitX - 1.0f, handle.Center.Y + 7.0f)), new Vector4(1.0f, 1.0f, 1.0f, 0.80f));
        list.Rect(new UIRect(new Vector2(splitX + 1.0f, handle.Center.Y - 7.0f), new Vector2(splitX + 2.5f, handle.Center.Y + 7.0f)), new Vector4(1.0f, 1.0f, 1.0f, 0.80f));

        // Top glass labels: "SDR 1.0×" on left, "EDR" + telemetry on right
        UISkin skin = list.Skin;
        const float textScale = 0.125f;
        const float pillHeight = 24.0f;
        const float topInset = 12.0f;
        const float dividerGap = 10.0f;
        float top = bounds.Max.Y - topInset;
        float bottom = top - pillHeight;
        if (bottom <= bounds.Min.Y + 24.0f)
            return;

        const string leftLabel = "SDR 1.0×";
        string telemetry = FormatHdrTelemetry();
        string rightLabel = telemetry.StartsWith("EDR", StringComparison.Ordinal) ? telemetry : $"EDR · {telemetry}";

        Vector2 leftMeasure = skin.Font.Measure(leftLabel, textScale, markup: false);
        Vector2 rightMeasure = skin.Font.Measure(rightLabel, textScale, markup: false);
        float leftWidth = leftMeasure.X + 18.0f;
        float rightWidth = rightMeasure.X + 18.0f;

        Vector4 pillFill = skin.Palette.Raised with { W = 0.78f };
        Vector4 pillOutline = new Vector4(1.0f, 1.0f, 1.0f, skin.Palette.IsDark ? 0.24f : 0.55f);

        if (splitX - dividerGap - leftWidth >= bounds.Min.X + 8.0f)
        {
            var leftRect = new UIRect(new Vector2(splitX - dividerGap - leftWidth, bottom), new Vector2(splitX - dividerGap, top));
            float radius = pillHeight * 0.5f;
            list.Glass(leftRect, radius, blur: 14.0f, bend: 4.0f);
            list.RoundRect(leftRect, radius, pillFill);
            list.RoundOutline(leftRect, radius, 1.0f, pillOutline);
            list.Text(leftLabel, new Vector2(leftRect.Center.X - leftMeasure.X * 0.5f, leftRect.Center.Y + leftMeasure.Y * 0.5f), textScale, skin.TextColor, markup: false);
        }

        if (splitX + dividerGap + rightWidth <= bounds.Max.X - 8.0f)
        {
            var rightRect = new UIRect(new Vector2(splitX + dividerGap, bottom), new Vector2(splitX + dividerGap + rightWidth, top));
            float radius = pillHeight * 0.5f;
            list.Glass(rightRect, radius, blur: 14.0f, bend: 4.0f);
            list.RoundRect(rightRect, radius, pillFill);
            list.RoundOutline(rightRect, radius, 1.0f, pillOutline);
            list.Text(rightLabel, new Vector2(rightRect.Center.X - rightMeasure.X * 0.5f, rightRect.Center.Y + rightMeasure.Y * 0.5f), textScale, skin.TextColor, markup: false);
        }
    }

    private sealed class HdrSplitOverlayComponent : UIComponent
    {
        private readonly DawnScene owner;

        public HdrSplitOverlayComponent(DawnScene owner)
        {
            this.owner = owner;
            Fill = UIFill.Both;
            ZOffset = 44;
            Visible = false;
        }

        protected override bool HitTestVisible => false;

        protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

        protected override void Paint(UIDrawList list) => owner.PaintHdrSplitOverlay(list, Bounds);
    }
}
