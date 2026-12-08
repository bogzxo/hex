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

internal sealed partial class DawnScene
{
    /// <summary>
    /// Scans <paramref name="line"/> around <paramref name="column"/> for a hex color literal
    /// (<c>#RGB</c>, <c>#RGBA</c>, <c>#RRGGBB</c>, or <c>#RRGGBBAA</c>).
    /// </summary>
    internal static bool TryExtractHexColorAtColumn(string? line, int column, out LookUpColorMatch match)
    {
        match = default;
        if (string.IsNullOrEmpty(line))
            return false;

        int clampedCol = Math.Clamp(column, 0, line.Length);
        ReadOnlySpan<char> span = line.AsSpan();
        int search = 0;

        while (search < span.Length)
        {
            int hash = span[search..].IndexOf('#');
            if (hash < 0)
                break;
            hash += search;

            int end = hash + 1;
            while (end < span.Length && char.IsAsciiHexDigit(span[end]))
                end++;

            int digitCount = end - (hash + 1);
            bool cleanBoundary = end >= span.Length || !(char.IsAsciiLetterOrDigit(span[end]) || span[end] == '_');
            if (cleanBoundary && digitCount is 3 or 4 or 6 or 8 && clampedCol >= hash && clampedCol <= end)
            {
                ReadOnlySpan<char> token = span[hash..end];
                if (TryParseLookUpHexColor(token, out Vector4 color))
                {
                    match = new LookUpColorMatch(token.ToString(), color, hash, end);
                    return true;
                }
            }

            search = Math.Max(hash + 1, end);
        }

        return false;
    }

    /// <summary>Computes the WCAG 2.1 contrast ratio between <paramref name="foreground"/> (composited over <paramref name="background"/>) and <paramref name="background"/>.</summary>
    internal static float ComputeContrastRatio(Vector4 foreground, Vector4 background)
    {
        float alpha = Math.Clamp(foreground.W, 0.0f, 1.0f);
        Vector3 bg = new(Math.Clamp(background.X, 0.0f, 1.0f), Math.Clamp(background.Y, 0.0f, 1.0f), Math.Clamp(background.Z, 0.0f, 1.0f));
        Vector3 fg = new(Math.Clamp(foreground.X, 0.0f, 1.0f), Math.Clamp(foreground.Y, 0.0f, 1.0f), Math.Clamp(foreground.Z, 0.0f, 1.0f));
        Vector3 composited = fg * alpha + bg * (1.0f - alpha);

        float l1 = RelativeLuminance(composited);
        float l2 = RelativeLuminance(bg);
        float lighter = MathF.Max(l1, l2);
        float darker = MathF.Min(l1, l2);
        return (lighter + 0.05f) / (darker + 0.05f);
    }

    private void PopulateLookUpColor(LookUpColorMatch match)
    {
        if (lookUpCard is null || lookUpTitleLabel is null || lookUpBadgeLabel is null || lookUpBodyPanel is null)
            return;

        lookUpCardHeight = LOOK_UP_COLOR_HEIGHT;
        lookUpCard.Size = new Vector2(LOOK_UP_WIDTH, lookUpCardHeight);
        lookUpBodyPanel.Size = new Vector2(0.0f, 110.0f);

        Vector4 srgb = match.Color;
        int r = (int)MathF.Round(srgb.X * 255.0f);
        int g = (int)MathF.Round(srgb.Y * 255.0f);
        int b = (int)MathF.Round(srgb.Z * 255.0f);
        bool hasAlpha = match.RawHex.Length is 5 or 9 || srgb.W < 0.999f;

        string rgbText = hasAlpha
            ? $"rgba({r}, {g}, {b}, {srgb.W.ToString("0.###", CultureInfo.InvariantCulture)})"
            : $"rgb({r}, {g}, {b})";

        var (h, s, l) = RgbToHsl(srgb.X, srgb.Y, srgb.Z);
        string hslText = $"HSL({MathF.Round(h).ToString(CultureInfo.InvariantCulture)}°, {MathF.Round(s * 100.0f).ToString(CultureInfo.InvariantCulture)}%, {MathF.Round(l * 100.0f).ToString(CultureInfo.InvariantCulture)}%)";

        float linR = SrgbToLinear(srgb.X);
        float linG = SrgbToLinear(srgb.Y);
        float linB = SrgbToLinear(srgb.Z);
        string linearVec = string.Format(
            CultureInfo.InvariantCulture,
            "Linear Vector4({0:0.000}f, {1:0.000}f, {2:0.000}f, {3:0.000}f)",
            linR, linG, linB, srgb.W);

        Vector4 editorBg = compositor.Skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 1.0f);
        float contrast = ComputeContrastRatio(srgb, editorBg);
        string wcag = contrast >= 7.0f ? "AAA" : contrast >= 4.5f ? "AA" : contrast >= 3.0f ? "AA Large" : "Low";
        string contrastText = string.Format(
            CultureInfo.InvariantCulture,
            "Contrast {0:0.00}:1 vs editor ({1})",
            contrast, wcag);

        lookUpTitleLabel.Text = UIRichText.Literal(match.RawHex.ToUpperInvariant());
        lookUpBadgeLabel.Text = "Color";
        lookUpCopyText = linearVec;

        if (lookUpDefButton is not null) lookUpDefButton.Enabled = false;
        if (lookUpRefsButton is not null) lookUpRefsButton.Enabled = false;
        if (lookUpCopyButton is not null) lookUpCopyButton.Label = LookUpText("look_up.copy", "code_hints.copy", "Copy");

        ClearLookUpBody();

        var row = lookUpBodyPanel.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Fill = UIFill.Both,
            Spacing = 12.0f
        });

        row.Add(new LookUpSwatchView(srgb)
        {
            Size = new Vector2(64.0f, 64.0f),
            Anchor = Origin.Center,
            Pivot = Origin.Center
        });

        var info = row.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Spacing = 4.0f,
            Anchor = Origin.Center,
            Pivot = Origin.Center
        });

        info.Add(new Label(UIRichText.Literal(linearVec)) { TextScale = 0.12f, Align = Origin.Left, Anchor = Origin.Left, Pivot = Origin.Left });
        info.Add(new Label(UIRichText.Literal(rgbText)) { TextScale = 0.125f, Align = Origin.Left, Anchor = Origin.Left, Pivot = Origin.Left });
        info.Add(new Label(UIRichText.Literal(hslText)) { Dim = true, TextScale = 0.12f, Align = Origin.Left, Anchor = Origin.Left, Pivot = Origin.Left });
        info.Add(new Label(UIRichText.Literal(contrastText)) { Dim = true, TextScale = 0.118f, Align = Origin.Left, Anchor = Origin.Left, Pivot = Origin.Left });
    }

    private void PopulateLookUpSymbol(CodeEditor editor, UITextDocument textDoc, UITextPosition caret, string word)
    {
        if (lookUpCard is null || lookUpTitleLabel is null || lookUpBadgeLabel is null || lookUpBodyPanel is null)
            return;

        lookUpCardHeight = LOOK_UP_SYMBOL_HEIGHT;
        lookUpCard.Size = new Vector2(LOOK_UP_WIDTH, lookUpCardHeight);
        lookUpBodyPanel.Size = new Vector2(0.0f, 104.0f);

        // Ask cached hover once per Look Up invocation (HexLanguages.RequestHover deduplicates by doc/version/caret).
        string? hover = codeEditing.HoverHint(editor, caret);
        string kind = "Symbol";
        string headerText = string.Empty;
        string bodyText;

        if (!string.IsNullOrWhiteSpace(hover))
        {
            kind = "Hover";
            bodyText = CleanHoverSummary(hover);
        }
        else if (FindBufferDeclaration(textDoc, word) is { } decl)
        {
            kind = "Declared";
            headerText = $"Line {decl.Line + 1}";
            bodyText = decl.Signature;
        }
        else
        {
            headerText = $"{document.Name} · Line {caret.Line + 1}";
            bodyText = word;
        }

        lookUpTitleLabel.Text = UIRichText.Literal(word);
        lookUpBadgeLabel.Text = kind;
        lookUpCopyText = word;

        if (lookUpDefButton is not null) lookUpDefButton.Enabled = true;
        if (lookUpRefsButton is not null) lookUpRefsButton.Enabled = true;
        if (lookUpCopyButton is not null) lookUpCopyButton.Label = LookUpText("look_up.copy", "code_hints.copy", "Copy");

        ClearLookUpBody();

        lookUpSignatureView = lookUpBodyPanel.Add(new LookUpSignatureView
        {
            Fill = UIFill.Both,
            CodeFont = codeEditing.codeFont,
            Header = headerText,
            Text = bodyText,
            TextScale = 0.13f
        });
    }

    private void ClearLookUpBody()
    {
        if (lookUpBodyPanel is null)
            return;

        for (int i = lookUpBodyPanel.Children.Count - 1; i >= 0; i--)
            lookUpBodyPanel.Remove(lookUpBodyPanel.Children[i]);

        lookUpSignatureView = null;
    }

    private void PositionLookUpCard(CodeEditor editor)
    {
        if (lookUpCard is null)
            return;

        UIRect frame = chrome.Frame;
        float topClearance = top.Visible ? top.Bounds.Height + 8.0f : 12.0f;
        float bottomClearance = statusBar.Visible ? statusBar.Bounds.Height + 8.0f : 12.0f;

        Vector2 anchorPoint;
        float lineHeight = MathF.Max(16.0f, editor.CaretLineHeight);
        if (editor.Module is { } from && editor.CaretLineHeight > 0.0f)
            anchorPoint = chrome.ToLocal(from.ToWorld(lookUpAnchor is { } at ? editor.PlaceOf(at) : editor.CaretPoint));
        else
            anchorPoint = frame.Center;

        float x = anchorPoint.X - LOOK_UP_WIDTH * 0.25f;
        float frameMinX = frame.Min.X + 12.0f;
        float frameMaxX = MathF.Max(frameMinX, frame.Max.X - LOOK_UP_WIDTH - 12.0f);
        float minX = frameMinX;
        float maxX = frameMaxX;

        if (editor.Module is { } editorModule && !editor.Bounds.IsEmpty)
        {
            Vector2 edMin = chrome.ToLocal(editorModule.ToWorld(editor.Bounds.Min));
            Vector2 edMax = chrome.ToLocal(editorModule.ToWorld(editor.Bounds.Max));
            float editorLeft = MathF.Min(edMin.X, edMax.X);
            float editorRight = MathF.Max(edMin.X, edMax.X);
            minX = Math.Clamp(editorLeft + 8.0f, frameMinX, frameMaxX);
            float editorMaxX = editorRight - LOOK_UP_WIDTH - 8.0f;
            if (editorMaxX >= minX)
                maxX = MathF.Min(frameMaxX, editorMaxX);
        }

        x = Math.Clamp(x, minX, maxX);

        float aboveY = anchorPoint.Y + lineHeight * 0.5f + 10.0f;
        float belowY = anchorPoint.Y - lineHeight * 0.5f - 10.0f - lookUpCardHeight;
        float maxY = frame.Max.Y - topClearance - lookUpCardHeight;
        float minY = frame.Min.Y + bottomClearance;

        float y = aboveY <= maxY
            ? MathF.Max(minY, aboveY)
            : Math.Clamp(belowY, minY, Math.Max(minY, maxY));

        lookUpCard.Position = new Vector2(x - frame.Min.X, y - frame.Min.Y);
    }

    private void DressLookUp()
    {
        if (lookUpCard is null)
            return;

        UISkin? skin = compositor.Skin;
        bool square = skin is not null && Square(skin);
        bool glassy = Glassy;
        float radius = square ? 0.0f : 14.0f;
        Vector4 border = skin?.BorderColor ?? new Vector4(1.0f, 1.0f, 1.0f, 0.14f);
        Vector4 crystalEdge = skin is not null && glassy && !square
            ? (skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.26f) : new Vector4(1.0f, 1.0f, 1.0f, 0.74f))
            : border;
        Vector4 panelBg = skin?.PanelColor ?? new Vector4(0.11f, 0.12f, 0.16f, 0.96f);
        Vector4 raisedBg = skin?.Palette.Raised ?? panelBg;
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.90f);

        lookUpCard.Glass = CardGlass(glassy);
        lookUpCard.Color = glassy ? panelBg with { W = 0.88f } : raisedBg with { W = 1.0f };
        lookUpCard.Radius = radius;
        lookUpCard.Outline = crystalEdge;
        lookUpCard.Lift = 22.0f;

        if (lookUpBadgePanel is not null)
        {
            lookUpBadgePanel.Color = glassy ? fieldBg with { W = 0.45f } : fieldBg with { W = 1.0f };
            lookUpBadgePanel.Radius = square ? 0.0f : 10.0f;
            lookUpBadgePanel.Outline = border with { W = border.W * 0.7f };
        }

        if (lookUpBodyPanel is not null)
        {
            lookUpBodyPanel.Color = glassy ? fieldBg with { W = 0.34f } : fieldBg with { W = 1.0f };
            lookUpBodyPanel.Radius = square ? 0.0f : UICorners.Concentric(radius, 8.0f);
            lookUpBodyPanel.Outline = border with { W = border.W * 0.55f };
        }

        if (lookUpSignatureView is not null)
            lookUpSignatureView.CodeFont = codeEditing.codeFont;
    }

    private static bool TryParseLookUpHexColor(ReadOnlySpan<char> token, out Vector4 color)
    {
        color = default;
        if (token.Length < 4 || token[0] != '#')
            return false;

        ReadOnlySpan<char> hex = token[1..];
        if (hex.Length == 4)
        {
            int r = LookUpHexNibble(hex[0]);
            int g = LookUpHexNibble(hex[1]);
            int b = LookUpHexNibble(hex[2]);
            int a = LookUpHexNibble(hex[3]);
            if ((r | g | b | a) < 0)
                return false;

            color = new Vector4(
                ((r << 4) | r) / 255.0f,
                ((g << 4) | g) / 255.0f,
                ((b << 4) | b) / 255.0f,
                ((a << 4) | a) / 255.0f);
            return true;
        }

        if (ColorPicker.FromHex(token) is { } parsed)
        {
            color = parsed;
            return true;
        }

        return false;
    }

    private static int LookUpHexNibble(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => -1
    };

    private static float SrgbToLinear(float c)
    {
        c = Math.Clamp(c, 0.0f, 1.0f);
        return c <= 0.04045f ? c / 12.92f : MathF.Pow((c + 0.055f) / 1.055f, 2.4f);
    }

    private static float RelativeLuminance(Vector3 srgb) =>
        0.2126f * SrgbToLinear(srgb.X) + 0.7152f * SrgbToLinear(srgb.Y) + 0.0722f * SrgbToLinear(srgb.Z);

    private static (float H, float S, float L) RgbToHsl(float r, float g, float b)
    {
        float max = MathF.Max(r, MathF.Max(g, b));
        float min = MathF.Min(r, MathF.Min(g, b));
        float l = (max + min) * 0.5f;
        float d = max - min;
        if (d < 1e-6f)
            return (0.0f, 0.0f, l);

        float s = l > 0.5f ? d / (2.0f - max - min) : d / (max + min);
        float h;
        if (MathF.Abs(max - r) < 1e-6f)
            h = (g - b) / d + (g < b ? 6.0f : 0.0f);
        else if (MathF.Abs(max - g) < 1e-6f)
            h = (b - r) / d + 2.0f;
        else
            h = (r - g) / d + 4.0f;

        return (h * 60.0f, s, l);
    }

    private static string CleanHoverSummary(string markdown)
    {
        string cleaned = markdown.Replace("```", string.Empty, StringComparison.Ordinal).Trim();
        return cleaned.Length > 260 ? cleaned[..257] + "..." : cleaned;
    }

    private static (int Line, string Signature)? FindBufferDeclaration(UITextDocument doc, string word)
    {
        int limit = Math.Min(doc.LineCount, LOOK_UP_BUFFER_SCAN_LIMIT);
        for (int i = 0; i < limit; i++)
        {
            string line = doc.LineAt(i);
            int idx = IndexOfWholeWord(line, word);
            if (idx < 0)
                continue;

            ReadOnlySpan<char> trimmed = line.AsSpan().Trim();
            if (trimmed.StartsWith("//", StringComparison.Ordinal) || trimmed.StartsWith("/*", StringComparison.Ordinal))
                continue;

            bool looksLikeDecl = trimmed.Contains("class ", StringComparison.Ordinal)
                || trimmed.Contains("struct ", StringComparison.Ordinal)
                || trimmed.Contains("interface ", StringComparison.Ordinal)
                || trimmed.Contains("enum ", StringComparison.Ordinal)
                || trimmed.Contains("record ", StringComparison.Ordinal)
                || trimmed.Contains("const ", StringComparison.Ordinal)
                || trimmed.Contains("let ", StringComparison.Ordinal)
                || trimmed.Contains("func ", StringComparison.Ordinal)
                || trimmed.Contains("def ", StringComparison.Ordinal)
                || trimmed.Contains("void ", StringComparison.Ordinal)
                || trimmed.Contains("float", StringComparison.Ordinal)
                || trimmed.Contains("public ", StringComparison.Ordinal)
                || trimmed.Contains("private ", StringComparison.Ordinal)
                || trimmed.Contains("internal ", StringComparison.Ordinal);

            if (looksLikeDecl)
                return (i, trimmed.Length > 120 ? string.Concat(trimmed[..117], "...") : trimmed.ToString());
        }

        return null;
    }

    private static int IndexOfWholeWord(string line, string word)
    {
        int start = 0;
        while (start < line.Length)
        {
            int idx = line.IndexOf(word, start, StringComparison.Ordinal);
            if (idx < 0)
                return -1;

            bool leftOk = idx == 0 || !(char.IsLetterOrDigit(line[idx - 1]) || line[idx - 1] == '_');
            int end = idx + word.Length;
            bool rightOk = end >= line.Length || !(char.IsLetterOrDigit(line[end]) || line[end] == '_');
            if (leftOk && rightOk)
                return idx;

            start = idx + 1;
        }

        return -1;
    }

    /// <summary>Rounded color swatch view with checkerboard transparency backing for Look Up color previews.</summary>
    private sealed class LookUpSwatchView(Vector4 swatchColor) : UIComponent
    {
        private const float RADIUS = 10.0f;

        protected override Vector2 Measure(UISkin skin) => new(64.0f, 64.0f);

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty)
                return;

            float radius = list.Skin.CornerRadius <= 0.0f ? 0.0f : RADIUS;
            if (swatchColor.W < 0.999f)
            {
                list.RoundRect(Bounds, radius, new Vector4(0.84f, 0.84f, 0.86f, 1.0f));
                list.Rect(new UIRect(Bounds.Min, Bounds.Center), new Vector4(0.56f, 0.56f, 0.60f, 1.0f));
                list.Rect(new UIRect(Bounds.Center, Bounds.Max), new Vector4(0.56f, 0.56f, 0.60f, 1.0f));
            }

            list.RoundRect(Bounds, radius, swatchColor);
            Vector4 edge = list.Skin.Palette.IsDark
                ? new Vector4(1.0f, 1.0f, 1.0f, 0.30f)
                : new Vector4(0.0f, 0.0f, 0.0f, 0.22f);
            list.RoundOutline(Bounds, radius, 1.5f, edge);
        }
    }

    /// <summary>Monospace symbol signature view rendered in the editor's code font with punctuation-aware line wrapping.</summary>
    private sealed class LookUpSignatureView : UIComponent
    {
        public UIFont? CodeFont { get; set; }
        public string Header { get; set; } = string.Empty;
        public string Text { get; set; } = string.Empty;
        public float TextScale { get; set; } = 0.13f;

        private readonly List<string> wrappedLines = [];
        private string? wrappedForText;
        private UIFont? wrappedForFont;
        private float wrappedForScale;
        private float wrappedForWidth = -1.0f;

        protected override Vector2 Measure(UISkin skin) => new(340.0f, 80.0f);

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty)
                return;

            UISkin skin = list.Skin;
            UIFont font = CodeFont is { IsLoaded: true } cf ? cf : skin.Font;
            float width = MathF.Max(40.0f, Bounds.Width);

            list.PushClip(Bounds);
            float y = Bounds.Max.Y;

            if (Header.Length > 0)
            {
                float headerScale = 0.118f;
                list.Text(Header, new Vector2(Bounds.Min.X, y), headerScale, skin.DimTextColor, markup: false);
                y -= skin.Font.LineHeight * headerScale + 5.0f;
            }

            if (Text.Length > 0)
            {
                if (!ReferenceEquals(wrappedForText, Text)
                    || !ReferenceEquals(wrappedForFont, font)
                    || MathF.Abs(wrappedForScale - TextScale) > 0.0001f
                    || MathF.Abs(wrappedForWidth - width) > 0.5f)
                {
                    WrapMonospaceText(Text, font, TextScale, width, wrappedLines);
                    wrappedForText = Text;
                    wrappedForFont = font;
                    wrappedForScale = TextScale;
                    wrappedForWidth = width;
                }

                float lineHeight = font.LineHeight * TextScale * 1.18f;
                list.PushFont(font);
                for (int i = 0; i < wrappedLines.Count; i++)
                {
                    if (y - lineHeight < Bounds.Min.Y - 2.0f)
                        break;
                    list.Text(wrappedLines[i], new Vector2(Bounds.Min.X, y), TextScale, skin.TextColor, markup: false);
                    y -= lineHeight;
                }
                list.PopFont();
            }

            list.PopClip();
        }

        private static void WrapMonospaceText(string text, UIFont font, float scale, float maxWidth, List<string> output)
        {
            output.Clear();
            ReadOnlySpan<char> all = text.AsSpan();
            int lineStart = 0;
            while (lineStart <= all.Length)
            {
                int nl = all[lineStart..].IndexOf('\n');
                ReadOnlySpan<char> paragraph = nl < 0 ? all[lineStart..] : all.Slice(lineStart, nl);
                if (paragraph.EndsWith('\r'))
                    paragraph = paragraph[..^1];

                WrapParagraph(paragraph, font, scale, maxWidth, output);

                if (nl < 0)
                    break;
                lineStart += nl + 1;
            }
        }

        private static void WrapParagraph(ReadOnlySpan<char> paragraph, UIFont font, float scale, float maxWidth, List<string> output)
        {
            if (paragraph.IsEmpty)
            {
                output.Add(string.Empty);
                return;
            }

            ReadOnlySpan<char> remaining = paragraph;
            while (!remaining.IsEmpty)
            {
                if (font.Measure(remaining, scale, markup: false).X <= maxWidth)
                {
                    output.Add(remaining.ToString());
                    return;
                }

                int low = 1, high = remaining.Length;
                while (low < high)
                {
                    int mid = (low + high + 1) / 2;
                    if (font.Measure(remaining[..mid], scale, markup: false).X <= maxWidth)
                        low = mid;
                    else
                        high = mid - 1;
                }

                int fit = low;
                int breakAt = -1;
                for (int i = fit; i >= 1; i--)
                {
                    char prev = remaining[i - 1];
                    if (prev is ' ' or '\t' or ',' or ';' or ':' or '(' or '<' or '>' or '.' or '[' or ')' or ']' or '/' or '|')
                    {
                        breakAt = i;
                        break;
                    }
                }

                int take = breakAt > 0 && breakAt >= fit * 35 / 100 ? breakAt : fit;
                output.Add(remaining[..take].TrimEnd().ToString());
                remaining = remaining[take..].TrimStart();
            }
        }
    }
}
