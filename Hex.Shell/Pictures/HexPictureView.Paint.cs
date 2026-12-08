using System.Globalization;
using System.Numerics;

using Horizon.Graphics;
using Horizon.UI;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

internal sealed partial class HexPictureView
{
    private const string LABEL_HDR_INSPECT = "HDR Inspect";
    private const string LABEL_MINUS = "−";
    private const string LABEL_PLUS = "+";
    private const string LABEL_FALSE_COLOR = "False Color";
    private const string LABEL_ZEBRAS = "Zebras";
    private const string LABEL_SPLIT = "SDR | HDR";
    private const string LABEL_SDR_FULL = "SDR 1.0×";
    private const string LABEL_SDR_COMPACT = "SDR";
    private const string LABEL_EDR_COMPACT = "EDR";

    // Cached interactive rects computed during Paint for crisp hit testing without extra child widgets.
    private UIRect togglePillRect;
    private UIRect evMinusRect;
    private UIRect evResetRect;
    private UIRect evPlusRect;
    private UIRect falseColorRect;
    private UIRect zebrasRect;
    private UIRect splitToggleRect;
    private UIRect lastImageRect;

    // Cached static/dynamic font measurements and formatted strings to keep Paint allocation-free on steady frames.
    private UIFont? cachedFont;
    private Vector2 minusMeasure;
    private Vector2 plusMeasure;
    private Vector2 falseColorMeasure;
    private Vector2 zebrasMeasure;
    private Vector2 splitMeasure;
    private Vector2 sdrFullMeasure;
    private Vector2 sdrCompactMeasure;
    private Vector2 edrCompactMeasure;

    private string? cachedToggleLabel;
    private Vector2 cachedToggleMeasure;

    private float cachedEvValue = float.NaN;
    private string cachedEvLabel = string.Empty;
    private Vector2 cachedEvMeasure;

    private int cachedBadgeWidth = -1;
    private int cachedBadgeHeight = -1;
    private float cachedBadgePeak = float.NaN;
    private HdrGamutClass cachedBadgeGamut;
    private string cachedBadgeText = string.Empty;
    private Vector2 cachedBadgeMeasure;

    private string? cachedRightLabelProp;
    private float cachedRightHeadroom = float.NaN;
    private string cachedRightFull = string.Empty;
    private Vector2 cachedRightFullMeasure;
    private string cachedRightCompact = string.Empty;
    private Vector2 cachedRightCompactMeasure;

    private bool cachedProbeHasSource;
    private int cachedProbeX = int.MinValue;
    private int cachedProbeY = int.MinValue;
    private int cachedProbeRevision = int.MinValue;
    private string cachedProbeText = string.Empty;
    private Vector2 cachedProbeMeasure;

    private void EnsurePaintCacheFont(UIFont font)
    {
        if (ReferenceEquals(cachedFont, font))
            return;

        cachedFont = font;
        minusMeasure = font.Measure(LABEL_MINUS, PILL_TEXT_SCALE, markup: false);
        plusMeasure = font.Measure(LABEL_PLUS, PILL_TEXT_SCALE, markup: false);
        falseColorMeasure = font.Measure(LABEL_FALSE_COLOR, PILL_TEXT_SCALE, markup: false);
        zebrasMeasure = font.Measure(LABEL_ZEBRAS, PILL_TEXT_SCALE, markup: false);
        splitMeasure = font.Measure(LABEL_SPLIT, PILL_TEXT_SCALE, markup: false);
        sdrFullMeasure = font.Measure(LABEL_SDR_FULL, PILL_TEXT_SCALE, markup: false);
        sdrCompactMeasure = font.Measure(LABEL_SDR_COMPACT, PILL_TEXT_SCALE, markup: false);
        edrCompactMeasure = font.Measure(LABEL_EDR_COMPACT, PILL_TEXT_SCALE, markup: false);

        cachedToggleLabel = null;
        cachedEvValue = float.NaN;
        cachedBadgeWidth = -1;
        cachedRightHeadroom = float.NaN;
        cachedProbeRevision = int.MinValue;
    }

    protected override void Paint(UIDrawList list)
    {
        if (Module is not null)
            wasAttached = true;

        Texture? picture = ActiveTexture;
        lastImageRect = default;
        togglePillRect = default;
        evMinusRect = evResetRect = evPlusRect = falseColorRect = zebrasRect = splitToggleRect = default;

        if (picture is not { IsValid: true })
            return;

        EnsurePaintCacheFont(list.Skin.Font);

        float shown = Shown * PictureScale;
        Vector2 size = new Vector2(picture.Width, picture.Height) * (shown / PixelsPerUnit);
        UIRect imageRect = UIRect.FromCenter(Bounds.Center + offset, size);
        float angle = ImageAngle;
        if (shown == 1.0f)
        {
            // At actual size, center on the pixel grid even when the room and image have different parity.
            var (sin, cos) = MathF.SinCos(angle);
            Vector2 orientedSize = new(
                MathF.Abs(cos) * size.X + MathF.Abs(sin) * size.Y,
                MathF.Abs(sin) * size.X + MathF.Abs(cos) * size.Y);
            Vector2 corner = imageRect.Center - orientedSize * 0.5f;
            Vector2 shift = list.OnScreenPixel(corner) - corner;
            imageRect = new UIRect(imageRect.Min + shift, imageRect.Max + shift);
        }
        lastImageRect = imageRect;

        list.PushClip(Bounds);

        if (HdrInspectorOpen && Inspector.SplitCompare && angle == 0.0f && TryGetSplitTextures(out Texture? sdrTex, out Texture? hdrTex))
        {
            float splitX = imageRect.Min.X + imageRect.Width * Inspector.SplitRatio;
            list.PushClip(new UIRect(Bounds.Min, new Vector2(splitX, Bounds.Max.Y)));
            list.Image(sdrTex, imageRect, Vector4.One);
            list.PopClip();

            list.PushClip(new UIRect(new Vector2(splitX, Bounds.Min.Y), Bounds.Max));
            list.Image(hdrTex, imageRect, Vector4.One);
            list.PopClip();
        }
        else
        {
            list.RotatedImage(picture, imageRect, angle, Vector4.One);
        }

        if (Bounds.Width >= 180.0f && Bounds.Height >= 100.0f && HdrControlsShown)
        {
            if (HdrInspectorOpen && Inspector.SplitCompare)
                PaintSplitWipeHandle(list, imageRect);

            PaintInspectorTogglePill(list);

            if (HdrInspectorOpen)
            {
                PaintInspectorToolbar(list);
                PaintHoverProbePill(list, imageRect, (int)picture.Width, (int)picture.Height);
            }
        }

        list.PopClip();
    }

    private void PaintInspectorTogglePill(UIDrawList list)
    {
        UISkin skin = list.Skin;
        string label = DisplayHeadroomLabel ?? LABEL_HDR_INSPECT;
        if (!string.Equals(cachedToggleLabel, label, StringComparison.Ordinal))
        {
            cachedToggleLabel = label;
            cachedToggleMeasure = skin.Font.Measure(label, PILL_TEXT_SCALE, markup: false);
        }

        float width = cachedToggleMeasure.X + 20.0f;
        float right = Bounds.Max.X - PILL_MARGIN;
        float top = Bounds.Max.Y - PILL_MARGIN;
        togglePillRect = new UIRect(new Vector2(right - width, top - PILL_HEIGHT), new Vector2(right, top));

        bool active = HdrInspectorOpen;
        Vector4 fill = active
            ? skin.AccentColor with { W = 0.88f }
            : skin.Palette.Raised with { W = 0.72f };
        Vector4 outline = active
            ? new Vector4(1.0f, 1.0f, 1.0f, 0.35f)
            : skin.BorderColor;
        Vector4 textColor = active
            ? new Vector4(1.0f, 1.0f, 1.0f, 1.0f)
            : skin.TextColor with { W = 0.88f };

        PaintGlassPill(list, togglePillRect, fill, outline);
        DrawCenteredText(list, togglePillRect, label, PILL_TEXT_SCALE, textColor, cachedToggleMeasure);
    }

    private void PaintInspectorToolbar(UIDrawList list)
    {
        UISkin skin = list.Skin;
        float top = Bounds.Max.Y - PILL_MARGIN;
        float bottom = top - PILL_HEIGHT;
        float x = Bounds.Min.X + PILL_MARGIN;
        float maxRight = togglePillRect.Min.X - 8.0f;

        if (maxRight - x < 180.0f)
            return;

        if (cachedEvValue != Inspector.ExposureEv)
        {
            cachedEvValue = Inspector.ExposureEv;
            cachedEvLabel = string.Create(CultureInfo.InvariantCulture, $"{(cachedEvValue >= 0.0f ? "+" : string.Empty)}{cachedEvValue:0.00} EV");
            cachedEvMeasure = skin.Font.Measure(cachedEvLabel, PILL_TEXT_SCALE, markup: false);
        }

        float evTextW = MathF.Max(66.0f, cachedEvMeasure.X + 12.0f);

        evMinusRect = new UIRect(new Vector2(x, bottom), new Vector2(x + 24.0f, top));
        x = evMinusRect.Max.X + 2.0f;
        evResetRect = new UIRect(new Vector2(x, bottom), new Vector2(x + evTextW, top));
        x = evResetRect.Max.X + 2.0f;
        evPlusRect = new UIRect(new Vector2(x, bottom), new Vector2(x + 24.0f, top));
        x = evPlusRect.Max.X + 8.0f;

        float fcW = falseColorMeasure.X + 16.0f;
        if (x + fcW <= maxRight)
        {
            falseColorRect = new UIRect(new Vector2(x, bottom), new Vector2(x + fcW, top));
            x = falseColorRect.Max.X + 6.0f;
        }

        float zbW = zebrasMeasure.X + 16.0f;
        if (x + zbW <= maxRight)
        {
            zebrasRect = new UIRect(new Vector2(x, bottom), new Vector2(x + zbW, top));
            x = zebrasRect.Max.X + 6.0f;
        }

        float spW = splitMeasure.X + 16.0f;
        if (x + spW <= maxRight)
        {
            splitToggleRect = new UIRect(new Vector2(x, bottom), new Vector2(x + spW, top));
            x = splitToggleRect.Max.X + 8.0f;
        }

        Vector4 pillFill = skin.Palette.Raised with { W = 0.78f };
        Vector4 activeFill = skin.AccentColor with { W = 0.85f };
        Vector4 outline = skin.BorderColor;
        Vector4 textColor = skin.TextColor;
        Vector4 activeText = Vector4.One;

        PaintGlassPill(list, evMinusRect, pillFill, outline);
        DrawCenteredText(list, evMinusRect, LABEL_MINUS, PILL_TEXT_SCALE, textColor, minusMeasure);

        PaintGlassPill(list, evResetRect, pillFill, outline);
        DrawCenteredText(list, evResetRect, cachedEvLabel, PILL_TEXT_SCALE, textColor, cachedEvMeasure);

        PaintGlassPill(list, evPlusRect, pillFill, outline);
        DrawCenteredText(list, evPlusRect, LABEL_PLUS, PILL_TEXT_SCALE, textColor, plusMeasure);

        if (!falseColorRect.IsEmpty)
        {
            PaintGlassPill(list, falseColorRect, Inspector.FalseColor ? activeFill : pillFill, outline);
            DrawCenteredText(list, falseColorRect, LABEL_FALSE_COLOR, PILL_TEXT_SCALE, Inspector.FalseColor ? activeText : textColor, falseColorMeasure);
        }

        if (!zebrasRect.IsEmpty)
        {
            PaintGlassPill(list, zebrasRect, Inspector.OutOfGamutZebras ? activeFill : pillFill, outline);
            DrawCenteredText(list, zebrasRect, LABEL_ZEBRAS, PILL_TEXT_SCALE, Inspector.OutOfGamutZebras ? activeText : textColor, zebrasMeasure);
        }

        if (!splitToggleRect.IsEmpty)
        {
            PaintGlassPill(list, splitToggleRect, Inspector.SplitCompare ? activeFill : pillFill, outline);
            DrawCenteredText(list, splitToggleRect, LABEL_SPLIT, PILL_TEXT_SCALE, Inspector.SplitCompare ? activeText : textColor, splitMeasure);
        }

        if (Inspector.Source is { Width: > 0 } src)
        {
            if (cachedBadgeWidth != src.Width || cachedBadgeHeight != src.Height || cachedBadgePeak != src.PeakFactor || cachedBadgeGamut != src.Gamut)
            {
                cachedBadgeWidth = src.Width;
                cachedBadgeHeight = src.Height;
                cachedBadgePeak = src.PeakFactor;
                cachedBadgeGamut = src.Gamut;
                cachedBadgeText = string.Create(
                    CultureInfo.InvariantCulture,
                    $"Peak {src.PeakFactor:0.0}× ({(src.PeakStops >= 0.0f ? "+" : string.Empty)}{src.PeakStops:0.0} EV) · {HexHdrInspector.GamutLabel(src.Gamut)}");
                cachedBadgeMeasure = skin.Font.Measure(cachedBadgeText, PILL_TEXT_SCALE, markup: false);
            }

            float badgeW = cachedBadgeMeasure.X + 16.0f;
            if (x + badgeW <= maxRight)
            {
                var badgeRect = new UIRect(new Vector2(x, bottom), new Vector2(x + badgeW, top));
                PaintGlassPill(list, badgeRect, skin.Palette.Raised with { W = 0.62f }, outline);
                DrawCenteredText(list, badgeRect, cachedBadgeText, PILL_TEXT_SCALE, skin.DimTextColor, cachedBadgeMeasure);
            }
        }
    }

    private void PaintSplitWipeHandle(UIDrawList list, UIRect imageRect)
    {
        float splitX = imageRect.Min.X + imageRect.Width * Inspector.SplitRatio;
        UIRect clamped = imageRect.Intersect(Bounds);
        if (clamped.IsEmpty)
            return;

        // Vertical hairline divider with subtle dark halo for legibility on bright HDR highlights
        list.Rect(new UIRect(new Vector2(splitX - 2.0f, clamped.Min.Y), new Vector2(splitX + 2.0f, clamped.Max.Y)), new Vector4(0.0f, 0.0f, 0.0f, 0.35f));
        list.Rect(new UIRect(new Vector2(splitX - 0.75f, clamped.Min.Y), new Vector2(splitX + 0.75f, clamped.Max.Y)), new Vector4(1.0f, 1.0f, 1.0f, 0.88f));

        // Center draggable frosted handle pill
        var handle = UIRect.FromCenter(new Vector2(splitX, clamped.Center.Y), new Vector2(18.0f, 36.0f));
        PaintGlassPill(list, handle, new Vector4(0.12f, 0.13f, 0.16f, 0.72f), new Vector4(1.0f, 1.0f, 1.0f, 0.45f));
        list.Rect(new UIRect(new Vector2(splitX - 2.5f, handle.Center.Y - 6.0f), new Vector2(splitX - 1.0f, handle.Center.Y + 6.0f)), new Vector4(1.0f, 1.0f, 1.0f, 0.75f));
        list.Rect(new UIRect(new Vector2(splitX + 1.0f, handle.Center.Y - 6.0f), new Vector2(splitX + 2.5f, handle.Center.Y + 6.0f)), new Vector4(1.0f, 1.0f, 1.0f, 0.75f));

        float labelTop = MathF.Min(clamped.Max.Y - 10.0f, Bounds.Max.Y - PILL_MARGIN - PILL_HEIGHT - 10.0f);
        float labelBottom = labelTop - 22.0f;
        if (labelBottom <= clamped.Min.Y + 24.0f)
            return;

        if (!string.Equals(cachedRightLabelProp, DisplayHeadroomLabel, StringComparison.Ordinal) || cachedRightHeadroom != Inspector.DisplayHeadroom)
        {
            cachedRightLabelProp = DisplayHeadroomLabel;
            cachedRightHeadroom = Inspector.DisplayHeadroom;
            if (DisplayHeadroomLabel is { } custom)
            {
                cachedRightFull = custom;
                cachedRightCompact = custom;
                cachedRightFullMeasure = list.Skin.Font.Measure(custom, PILL_TEXT_SCALE, markup: false);
                cachedRightCompactMeasure = cachedRightFullMeasure;
            }
            else
            {
                cachedRightFull = string.Create(CultureInfo.InvariantCulture, $"EDR {cachedRightHeadroom:0.0}×");
                cachedRightCompact = LABEL_EDR_COMPACT;
                cachedRightFullMeasure = list.Skin.Font.Measure(cachedRightFull, PILL_TEXT_SCALE, markup: false);
                cachedRightCompactMeasure = edrCompactMeasure;
            }
        }

        if (TryFitHdrSplitBadge(clamped, splitX, rightSide: false, dividerGap: 8.0f, edgeInset: 4.0f,
                LABEL_SDR_FULL, sdrFullMeasure.X + 14.0f, LABEL_SDR_COMPACT, sdrCompactMeasure.X + 12.0f, labelBottom, labelTop,
                out string leftLabel, out UIRect leftRect))
        {
            PaintGlassPill(list, leftRect, new Vector4(0.08f, 0.09f, 0.12f, 0.72f), new Vector4(1.0f, 1.0f, 1.0f, 0.24f));
            DrawCenteredText(list, leftRect, leftLabel, PILL_TEXT_SCALE, Vector4.One,
                ReferenceEquals(leftLabel, LABEL_SDR_FULL) ? sdrFullMeasure : sdrCompactMeasure);
        }

        if (TryFitHdrSplitBadge(clamped, splitX, rightSide: true, dividerGap: 8.0f, edgeInset: 4.0f,
                cachedRightFull, cachedRightFullMeasure.X + 14.0f, cachedRightCompact, cachedRightCompactMeasure.X + 12.0f, labelBottom, labelTop,
                out string rightLabel, out UIRect rightRect))
        {
            PaintGlassPill(list, rightRect, new Vector4(0.08f, 0.09f, 0.12f, 0.72f), new Vector4(1.0f, 1.0f, 1.0f, 0.24f));
            DrawCenteredText(list, rightRect, rightLabel, PILL_TEXT_SCALE, Vector4.One,
                ReferenceEquals(rightLabel, cachedRightFull) ? cachedRightFullMeasure : cachedRightCompactMeasure);
        }
    }

    // One side's SDR/EDR badge, the full label or the short one, kept inside the clipped picture
    private static bool TryFitHdrSplitBadge(UIRect clippedImage, float splitX, bool rightSide, float dividerGap, float edgeInset,
        string fullLabel, float fullWidth, string compactLabel, float compactWidth, float bottom, float top, out string label, out UIRect rect)
    {
        float minX = clippedImage.Min.X + edgeInset;
        float maxX = clippedImage.Max.X - edgeInset;
        float available = rightSide ? maxX - (splitX + dividerGap) : (splitX - dividerGap) - minX;
        label = string.Empty;
        rect = default;
        if (available <= 0.0f)
            return false;

        float width;
        if (fullWidth <= available)
            (label, width) = (fullLabel, fullWidth);
        else if (compactWidth <= available)
            (label, width) = (compactLabel, compactWidth);
        else
            return false;

        if (rightSide)
        {
            float x0 = splitX + dividerGap;
            rect = new UIRect(new Vector2(x0, bottom), new Vector2(MathF.Min(x0 + width, maxX), top));
        }
        else
        {
            float x1 = splitX - dividerGap;
            rect = new UIRect(new Vector2(MathF.Max(x1 - width, minX), bottom), new Vector2(x1, top));
        }
        return rect.Width > 0.0f;
    }

    private void PaintHoverProbePill(UIDrawList list, UIRect imageRect, int texWidth, int texHeight)
    {
        if (!IsHovered || Module is not { } module || texWidth <= 0 || texHeight <= 0 || imageRect.IsEmpty)
            return;

        Vector2 pointer = module.ToLocal(module.Compositor.Pointer.Position);
        if (ImageAngle != 0.0f)
            pointer = imageRect.Center + Vector2.Transform(pointer - imageRect.Center, Matrix3x2.CreateRotation(-ImageAngle));
        if (!imageRect.Contains(pointer))
            return;

        float u = (pointer.X - imageRect.Min.X) / imageRect.Width;
        float v = (imageRect.Max.Y - pointer.Y) / imageRect.Height; // UI Y points up, texture row 0 is top

        UISkin skin = list.Skin;
        bool hasSource = Inspector.Source is { Width: > 0, Height: > 0 };
        int sx, sy;
        if (hasSource)
        {
            HdrImageBuffer src = Inspector.Source!.Value;
            sx = Math.Clamp((int)MathF.Floor(u * src.Width), 0, src.Width - 1);
            sy = Math.Clamp((int)MathF.Floor(v * src.Height), 0, src.Height - 1);
            if (!cachedProbeHasSource || cachedProbeX != sx || cachedProbeY != sy || cachedProbeRevision != Inspector.Revision)
            {
                HdrPixelProbe probe = Inspector.ProbePixel(src, sx, sy);
                cachedProbeText = HexHdrInspector.FormatProbeTelemetry(probe);
                cachedProbeMeasure = skin.Font.Measure(cachedProbeText, PILL_TEXT_SCALE, markup: false);
                cachedProbeHasSource = true;
                cachedProbeX = sx;
                cachedProbeY = sy;
                cachedProbeRevision = Inspector.Revision;
            }
        }
        else
        {
            sx = Math.Clamp((int)MathF.Floor(u * texWidth), 0, texWidth - 1);
            sy = Math.Clamp((int)MathF.Floor(v * texHeight), 0, texHeight - 1);
            if (cachedProbeHasSource || cachedProbeX != sx || cachedProbeY != sy || cachedProbeRevision != Inspector.Revision)
            {
                cachedProbeText = string.Create(
                    CultureInfo.InvariantCulture,
                    $"({sx}, {sy}) | {(Inspector.ExposureEv >= 0.0f ? "+" : string.Empty)}{Inspector.ExposureEv:0.00} EV | {Inspector.SdrWhiteNits:0} nits | sRGB");
                cachedProbeMeasure = skin.Font.Measure(cachedProbeText, PILL_TEXT_SCALE, markup: false);
                cachedProbeHasSource = false;
                cachedProbeX = sx;
                cachedProbeY = sy;
                cachedProbeRevision = Inspector.Revision;
            }
        }

        float pillW = MathF.Min(Bounds.Width - PILL_MARGIN * 2.0f, cachedProbeMeasure.X + 24.0f);
        float bottom = Bounds.Min.Y + PILL_MARGIN;
        var pillRect = new UIRect(new Vector2(Bounds.Center.X - pillW * 0.5f, bottom), new Vector2(Bounds.Center.X + pillW * 0.5f, bottom + PILL_HEIGHT));

        PaintGlassPill(list, pillRect, skin.Palette.Raised with { W = 0.80f }, skin.BorderColor);
        DrawCenteredText(list, pillRect, cachedProbeText, PILL_TEXT_SCALE, skin.TextColor, cachedProbeMeasure);
    }

    private static void PaintGlassPill(UIDrawList list, UIRect rect, Vector4 fill, Vector4 outline)
    {
        float radius = rect.Height * 0.5f;
        list.Glass(rect, radius, blur: 14.0f, bend: 4.0f);
        list.RoundRect(rect, radius, fill);
        list.RoundOutline(rect, radius, 1.0f, outline);
    }

    private static void DrawCenteredText(UIDrawList list, UIRect rect, string text, float scale, Vector4 color, Vector2 measured)
    {
        var pos = new Vector2(rect.Center.X - measured.X * 0.5f, rect.Center.Y + measured.Y * 0.5f);
        list.Text(text, pos, scale, color, markup: false);
    }
}
