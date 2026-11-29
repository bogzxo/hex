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

/// <summary>Hex color literal detected around the editor caret by macOS Look Up.</summary>
internal readonly record struct LookUpColorMatch(string RawHex, Vector4 Color, int StartColumn, int EndColumn);

// macOS Look Up Popover (Ctrl+K D). Pops with a UISpring right above or below the active editor caret:
// - On a hex color literal (#RGB, #RGBA, #RRGGBB, #RRGGBBAA): shows a crisp swatch, Linear Vector4,
//   rgb(...), HSL(...), and WCAG contrast ratio against the editor background.
// - On a symbol: shows cached HoverHint (without duplicate LSP RPCs) or a lightweight local declaration
//   lookup, with quick pill actions ("Go to Definition", "Find References", "Copy").
// Dismisses cleanly on Escape, outside click, editor edit, or caret movement; zero work when closed.
internal sealed partial class DawnScene
{
    private const int LOOK_UP_Z = 49;
    private const float LOOK_UP_WIDTH = 392.0f;
    private const float LOOK_UP_COLOR_HEIGHT = 198.0f;
    private const float LOOK_UP_SYMBOL_HEIGHT = 186.0f;
    private const int LOOK_UP_BUFFER_SCAN_LIMIT = 4000;

    private bool lookUpOpen;
    private bool lookUpClosing;
    private bool lookUpIsColor;
    private bool lookUpWasPointerDown;
    private HexDocument? lookUpDoc;
    private int lookUpDocVersion;
    private UITextPosition lookUpCaret;
    private string lookUpCopyText = string.Empty;
    private float lookUpCardHeight = LOOK_UP_SYMBOL_HEIGHT;

    private UISpring lookUpScaleSpring = new(0.94f);
    private UISpring lookUpOpacitySpring = new(0.0f);
    private UIComponent? lookUpFocusBefore;

    private LookUpCardPanel? lookUpCard;
    private Label? lookUpTitleLabel;
    private Panel? lookUpBadgePanel;
    private Label? lookUpBadgeLabel;
    private Panel? lookUpBodyPanel;
    private Button? lookUpDefButton;
    private Button? lookUpRefsButton;
    private Button? lookUpCopyButton;

    /// <summary>Whether the macOS Look Up popover is currently open.</summary>
    internal bool IsLookUpOpen => lookUpOpen;

    /// <summary>Whether the Look Up popover is currently playing its spring exit animation.</summary>
    internal bool IsLookUpClosing => lookUpClosing;

    /// <summary>Whether the active Look Up popover is displaying a hex color swatch breakdown.</summary>
    internal bool LookUpIsColor => lookUpOpen && lookUpIsColor;

    /// <summary>Registers the Look Up at Caret command (Ctrl+K D).</summary>
    private void BuildLookUp()
    {
        MenuItem lookUp = commands.Add("View/editor", "Look Up at Caret", ShowLookUp, "Ctrl+K D", "book", UIKeyUse.BoundWhileTyping);
        lookUp.PaletteOnly = true;
        lookUp.IsEnabled = () => !LayoutTools && document.IsText;
    }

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

    /// <summary>Opens the macOS Look Up popover anchored near the active editor caret.</summary>
    internal void ShowLookUp()
    {
        if (LayoutTools || !document.IsText)
            return;

        CodeEditor editor = document.Editor;
        UITextDocument textDoc = editor.Document;
        UITextPosition caret = textDoc.Caret;
        if (caret.Line < 0 || caret.Line >= textDoc.LineCount)
            return;

        string line = textDoc.LineAt(caret.Line);
        bool foundColor = TryExtractHexColorAtColumn(line, caret.Column, out LookUpColorMatch colorMatch);
        string word = string.Empty;
        if (!foundColor)
        {
            var (start, end) = textDoc.WordAt(caret);
            if (end > start && end <= line.Length)
                word = line[start..end];
        }

        if (!foundColor && string.IsNullOrWhiteSpace(word))
        {
            Say("Nothing to look up at caret.");
            return;
        }

        EnsureLookUpCard();
        lookUpFocusBefore = compositor.Focus;
        lookUpOpen = true;
        lookUpClosing = false;
        lookUpIsColor = foundColor;
        lookUpDoc = document;
        lookUpDocVersion = textDoc.Version;
        lookUpCaret = caret;
        lookUpWasPointerDown = compositor.Pointer.Down;

        if (foundColor)
            PopulateLookUpColor(colorMatch);
        else
            PopulateLookUpSymbol(editor, textDoc, caret, word);

        DressLookUp();
        PositionLookUpCard(editor);

        if (lookUpCard is not null)
        {
            lookUpCard.Closing = false;
            lookUpCard.Enabled = true;
            if (lookUpCard.Parent != chrome.Root)
                chrome.Root.Add(lookUpCard);
            lookUpCard.Visible = true;
        }

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            lookUpScaleSpring.Snap(1.0f);
            lookUpOpacitySpring.Snap(1.0f);
        }
        else
        {
            lookUpScaleSpring.Snap(0.94f);
            lookUpScaleSpring.SetTarget(1.0f);
            lookUpOpacitySpring.Snap(0.0f);
            lookUpOpacitySpring.SetTarget(1.0f);
        }

        ApplyLookUpMotion();
        PlatformHaptics.Perform(HapticPattern.Generic);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Closes the Look Up popover synchronously and plays a crisp spring exit when motion is enabled.</summary>
    internal void CloseLookUp()
    {
        if (!lookUpOpen && !lookUpClosing)
            return;

        lookUpOpen = false;
        lookUpDoc = null;

        UIComponent? restoreFocus = lookUpFocusBefore;
        lookUpFocusBefore = null;
        if (restoreFocus is { Module: not null, VisibleInHierarchy: true } && compositor.Focus != restoreFocus)
            restoreFocus.Focus();

        if (lookUpCard is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            DetachLookUpCard();
            lookUpClosing = false;
            return;
        }

        lookUpClosing = true;
        lookUpCard.Closing = true;
        lookUpCard.Enabled = false;
        lookUpScaleSpring.SetTarget(0.94f);
        lookUpOpacitySpring.SetTarget(0.0f);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Every tick: handles Force Click trigger over the active CodeEditor, dismissal, and UISpring motion; zero work when closed.</summary>
    private void UpdateLookUp(float dt)
    {
        if (!options.SelfTest
            && Engine.Input?.Mouse.ForceClicked == true
            && !LayoutTools
            && document.IsText
            && codeScroll.Visible
            && chrome.Dialog is null
            && chrome.Popup is null
            && !tabOverviewOpen
            && !timeMachineOpen
            && document.Editor.Module is { } editorModule
            && document.Editor.Bounds.Contains(editorModule.ToLocal(compositor.Pointer.Position)))
        {
            ShowLookUp();
            return;
        }

        if (!lookUpOpen && !lookUpClosing)
            return;

        if (lookUpOpen)
        {
            if (Engine.Input?.Keyboard is { } keyboard && keyboard.WasPressed(Key.Escape))
            {
                CloseLookUp();
                return;
            }

            // Dismiss if the document switched, text was edited, or the caret moved away.
            if (!ReferenceEquals(document, lookUpDoc)
                || !document.IsText
                || document.Editor.Document.Version != lookUpDocVersion
                || document.Editor.Document.Caret != lookUpCaret)
            {
                CloseLookUp();
                return;
            }

            // Dismiss on pointer down outside the Look Up card.
            bool pointerDown = compositor.Pointer.Down;
            if (pointerDown && !lookUpWasPointerDown && lookUpCard is { Visible: true } card)
            {
                Vector2 pointerLocal = chrome.ToLocal(compositor.Pointer.Position);
                if (!card.Bounds.Contains(pointerLocal))
                {
                    lookUpWasPointerDown = true;
                    CloseLookUp();
                    return;
                }
            }
            lookUpWasPointerDown = pointerDown;
        }

        if (lookUpCard is null)
        {
            lookUpClosing = false;
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (!animate)
        {
            lookUpScaleSpring.Snap(lookUpOpen ? 1.0f : 0.94f);
            lookUpOpacitySpring.Snap(lookUpOpen ? 1.0f : 0.0f);
        }
        else
        {
            moving |= lookUpScaleSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
            moving |= lookUpOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
        }

        ApplyLookUpMotion();

        if (lookUpClosing && !moving)
        {
            DetachLookUpCard();
            lookUpClosing = false;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    private void EnsureLookUpCard()
    {
        if (lookUpCard is not null)
            return;

        lookUpCard = new LookUpCardPanel
        {
            Anchor = Origin.BottomLeft,
            Pivot = Origin.BottomLeft,
            ZOffset = LOOK_UP_Z,
            Size = new Vector2(LOOK_UP_WIDTH, LOOK_UP_SYMBOL_HEIGHT),
            Padding = new UIEdges(12.0f, 10.0f, 12.0f, 10.0f),
            Lift = 22.0f,
            Clip = true
        };

        var stack = lookUpCard.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Both,
            Stretch = true,
            Spacing = 8.0f
        });

        var header = stack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 28.0f),
            Color = Vector4.Zero
        });

        var headerLeft = header.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Spacing = 8.0f
        });

        lookUpTitleLabel = headerLeft.Add(new Label
        {
            Bold = true,
            TextScale = 0.15f,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Align = Origin.Left
        });

        lookUpBadgePanel = headerLeft.Add(new Panel
        {
            Size = new Vector2(72.0f, 22.0f),
            Padding = new UIEdges(8.0f, 2.0f),
            Anchor = Origin.Center,
            Pivot = Origin.Center
        });

        lookUpBadgeLabel = lookUpBadgePanel.Add(new Label
        {
            Dim = true,
            TextScale = 0.115f,
            Align = Origin.Center,
            Fill = UIFill.Both
        });

        header.Add(new Button
        {
            Icon = "close",
            Style = "button_flat",
            Size = new Vector2(24.0f, 24.0f),
            Anchor = Origin.Right,
            Pivot = Origin.Right,
            Animated = false,
            Tooltip = "Close Look Up",
            OnPressed = CloseLookUp
        });

        lookUpBodyPanel = stack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 102.0f),
            Padding = new UIEdges(10.0f, 8.0f),
            Clip = true
        });

        var footer = stack.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Fill = UIFill.Horizontal,
            Spacing = 6.0f
        });

        lookUpDefButton = footer.Add(new Button("Go to Definition")
        {
            Style = "button_flat",
            LabelScale = 0.12f,
            Size = new Vector2(124.0f, 26.0f),
            Animated = false,
            OnPressed = () =>
            {
                CloseLookUp();
                codeEditing.GoToDefinition();
            }
        });

        lookUpRefsButton = footer.Add(new Button("Find References")
        {
            Style = "button_flat",
            LabelScale = 0.12f,
            Size = new Vector2(124.0f, 26.0f),
            Animated = false,
            OnPressed = () =>
            {
                CloseLookUp();
                codeEditing.FindReferences();
            }
        });

        lookUpCopyButton = footer.Add(new Button("Copy")
        {
            Style = "button_flat",
            LabelScale = 0.12f,
            Size = new Vector2(76.0f, 26.0f),
            Animated = false,
            OnPressed = () =>
            {
                if (lookUpCopyText.Length > 0)
                {
                    UIClipboard.Copy(lookUpCopyText);
                    Say($"Copied {lookUpCopyText}");
                    PlatformHaptics.Perform(HapticPattern.Alignment);
                }
                CloseLookUp();
            }
        });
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
        if (lookUpCopyButton is not null) lookUpCopyButton.Label = "Copy";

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
        lookUpBodyPanel.Size = new Vector2(0.0f, 98.0f);

        // Ask cached hover once per Look Up invocation (HexLanguages.RequestHover deduplicates by doc/version/caret).
        string? hover = codeEditing.HoverHint(editor, caret);
        string kind = "Symbol";
        string bodyText;

        if (!string.IsNullOrWhiteSpace(hover))
        {
            kind = "Hover";
            bodyText = CleanHoverSummary(hover);
        }
        else if (FindBufferDeclaration(textDoc, word) is { } decl)
        {
            kind = "Declared";
            bodyText = $"Line {decl.Line + 1}\n{decl.Signature}";
        }
        else
        {
            bodyText = $"Symbol \"{word}\" in {document.Name} (line {caret.Line + 1})";
        }

        lookUpTitleLabel.Text = UIRichText.Literal(word);
        lookUpBadgeLabel.Text = kind;
        lookUpCopyText = word;

        if (lookUpDefButton is not null) lookUpDefButton.Enabled = true;
        if (lookUpRefsButton is not null) lookUpRefsButton.Enabled = true;
        if (lookUpCopyButton is not null) lookUpCopyButton.Label = "Copy";

        ClearLookUpBody();

        lookUpBodyPanel.Add(new Label(UIRichText.Literal(bodyText))
        {
            Fill = UIFill.Both,
            Wrap = true,
            TextScale = 0.125f,
            Align = Origin.TopLeft
        });
    }

    private void ClearLookUpBody()
    {
        if (lookUpBodyPanel is null)
            return;

        for (int i = lookUpBodyPanel.Children.Count - 1; i >= 0; i--)
            lookUpBodyPanel.Remove(lookUpBodyPanel.Children[i]);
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
            anchorPoint = chrome.ToLocal(from.ToWorld(editor.CaretPoint));
        else
            anchorPoint = frame.Center;

        float x = anchorPoint.X - LOOK_UP_WIDTH * 0.25f;
        float minX = frame.Min.X + 12.0f;
        float maxX = MathF.Max(minX, frame.Max.X - LOOK_UP_WIDTH - 12.0f);
        x = Math.Clamp(x, minX, maxX);

        float aboveY = anchorPoint.Y + lineHeight * 0.5f + 10.0f;
        float belowY = anchorPoint.Y - lineHeight * 0.5f - 10.0f - lookUpCardHeight;
        float maxY = frame.Max.Y - topClearance - lookUpCardHeight;
        float minY = frame.Min.Y + bottomClearance;

        float y = aboveY <= maxY
            ? MathF.Max(minY, aboveY)
            : Math.Clamp(belowY, minY, MathF.Max(minY, maxY));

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
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.90f);

        lookUpCard.Glass = glassy ? PopupGlass : null;
        lookUpCard.Color = panelBg with { W = glassy ? 0.88f : 0.97f };
        lookUpCard.Radius = radius;
        lookUpCard.Outline = crystalEdge;
        lookUpCard.Lift = 22.0f;

        if (lookUpBadgePanel is not null)
        {
            lookUpBadgePanel.Color = fieldBg with { W = glassy ? 0.45f : 0.78f };
            lookUpBadgePanel.Radius = square ? 0.0f : 10.0f;
            lookUpBadgePanel.Outline = border with { W = border.W * 0.7f };
        }

        if (lookUpBodyPanel is not null)
        {
            lookUpBodyPanel.Color = fieldBg with { W = glassy ? 0.34f : 0.82f };
            lookUpBodyPanel.Radius = square ? 0.0f : UICorners.Concentric(radius, 8.0f);
            lookUpBodyPanel.Outline = border with { W = border.W * 0.55f };
        }
    }

    private void ApplyLookUpMotion()
    {
        if (lookUpCard is null)
            return;

        float opacity = Math.Clamp(lookUpOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(lookUpScaleSpring.Value, 0.88f, 1.04f);
        lookUpCard.Opacity = opacity;
        lookUpCard.VisualScale = new Vector2(scale, scale);
    }

    private void DetachLookUpCard()
    {
        if (lookUpCard is not null)
        {
            lookUpCard.Closing = false;
            lookUpCard.Enabled = true;
            lookUpCard.Visible = false;
            lookUpCard.Opacity = 1.0f;
            lookUpCard.VisualScale = Vector2.One;
            lookUpCard.Parent?.Remove(lookUpCard);
        }
    }

    private sealed class LookUpCardPanel : Panel
    {
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing && base.HitTestVisible;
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

            string trimmed = line.Trim();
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
                return (i, trimmed.Length > 120 ? trimmed[..117] + "..." : trimmed);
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
}
