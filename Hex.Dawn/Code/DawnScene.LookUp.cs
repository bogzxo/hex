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
    private const float LOOK_UP_WIDTH = 420.0f;
    private const float LOOK_UP_COLOR_HEIGHT = 198.0f;
    private const float LOOK_UP_SYMBOL_HEIGHT = 192.0f;
    private const int LOOK_UP_BUFFER_SCAN_LIMIT = 4000;

    private bool lookUpOpen;
    private bool lookUpClosing;
    private bool lookUpIsColor;
    private bool lookUpWasPointerDown;
    private HexDocument? lookUpDoc;
    private int lookUpDocVersion;
    private UITextPosition lookUpCaret;
    private UITextPosition? lookUpAnchor;
    private Vector2 lookUpLastCaretPoint;
    private float lookUpLastScrollY;
    private UIRect lookUpLastEditorBounds;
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
    private LookUpSignatureView? lookUpSignatureView;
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

        var diagnose = commands.Add("Help/developer/developer", "Inspect Native Text Input",
            () => Engine.WindowManager.Host.Input.DescribeTextInput(Console.WriteLine));
        diagnose.PaletteOnly = true;
        diagnose.IsEnabled = OperatingSystem.IsMacOS;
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
    internal void ShowLookUp() => ShowLookUpAt(null);

    private bool ShowLookUpAt(UITextPosition? pointerAt)
    {
        if (LayoutTools || !document.IsText)
            return false;

        CodeEditor editor = document.Editor;
        UITextDocument textDoc = editor.Document;
        UITextPosition caret = pointerAt ?? textDoc.Caret;
        if (caret.Line < 0 || caret.Line >= textDoc.LineCount)
            return false;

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
            if (pointerAt is null)
                Say("Nothing to look up at caret.");
            return false;
        }

        if (pointerAt is not null && caret != textDoc.Caret)
            textDoc.Select(caret, caret);

        EnsureLookUpCard();
        lookUpFocusBefore = compositor.Focus;
        lookUpOpen = true;
        lookUpClosing = false;
        lookUpIsColor = foundColor;
        lookUpDoc = document;
        lookUpDocVersion = textDoc.Version;
        lookUpCaret = textDoc.Caret;
        lookUpAnchor = pointerAt;
        lookUpWasPointerDown = compositor.Pointer.Down;

        if (foundColor)
            PopulateLookUpColor(colorMatch);
        else
            PopulateLookUpSymbol(editor, textDoc, caret, word);

        DressLookUp();
        PositionLookUpCard(editor);
        lookUpLastCaretPoint = editor.CaretPoint;
        lookUpLastScrollY = editor.ScrollPixels;
        lookUpLastEditorBounds = editor.Bounds;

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
        return true;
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
        if (Engine.Input.Mouse.ForceClicked && CodeSurfaceInteractive() && code.Module is { } module)
        {
            Vector2 point = module.ToLocal(compositor.Pointer.Position);
            if (code.CodeBounds.Contains(point) && ShowLookUpAt(code.PositionAt(point)))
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

            // Re-anchor smoothly after layout or while the editor's reveal scroll / caret glide settles.
            CodeEditor activeEditor = document.Editor;
            if (activeEditor.CaretPoint != lookUpLastCaretPoint
                || MathF.Abs(activeEditor.ScrollPixels - lookUpLastScrollY) > 0.25f
                || activeEditor.Bounds != lookUpLastEditorBounds)
            {
                PositionLookUpCard(activeEditor);
                lookUpLastCaretPoint = activeEditor.CaretPoint;
                lookUpLastScrollY = activeEditor.ScrollPixels;
                lookUpLastEditorBounds = activeEditor.Bounds;
            }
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

    private bool LookUpUnderPointer()
    {
        CodeEditor? editor = CodeSurfaceInteractive() ? code : null;
        if (editor is null && commitMessage is { } commit && DocumentGestureSurfaceVisible(commit))
        {
            for (UIComponent? hit = compositor.HoveredComponent; hit is not null; hit = hit.Parent)
            {
                if (hit != commit)
                    continue;
                editor = commit;
                break;
            }
        }

        if (editor?.Module is not { } module)
            return false;

        Vector2 point = module.ToLocal(compositor.Pointer.Position);
        if (editor == code && !code.CodeBounds.Contains(point))
            return false;

        UITextPosition at = editor.PositionAt(point);
        var (start, end) = editor.Document.WordAt(at);
        if (!options.SelfTest && end > start && (editor == commitMessage || editor.IsProseAt(
            new UITextPosition(at.Line, Math.Clamp(at.Column, start, end - 1)))))
        {
            string word = editor.Document.LineAt(at.Line)[start..end];
            Vector2 anchor = editor.PlaceOf(new UITextPosition(at.Line, start));
            if (Engine.WindowManager.Host.Input.ShowTextDefinition(word, editor.TextInputWindowPoint(anchor)))
                return true;
        }

        return editor == code && ShowLookUpAt(at);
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

        // Three uniform Palette.Control buttons (128 * 3 + 6 * 2 = 396pt) filling the 420pt card cleanly.
        lookUpDefButton = footer.Add(new Button(LookUpText("look_up.go_to_definition", "code.go_to_definition", "Go to Definition"))
        {
            LabelScale = 0.12f,
            Size = new Vector2(128.0f, 26.0f),
            Animated = false,
            OnPressed = () =>
            {
                CloseLookUp();
                codeEditing.GoToDefinition();
            }
        });

        lookUpRefsButton = footer.Add(new Button(LookUpText("look_up.find_references", string.Empty, "Find References"))
        {
            LabelScale = 0.12f,
            Size = new Vector2(128.0f, 26.0f),
            Animated = false,
            OnPressed = () =>
            {
                CloseLookUp();
                codeEditing.FindReferences();
            }
        });

        lookUpCopyButton = footer.Add(new Button(LookUpText("look_up.copy", "code_hints.copy", "Copy"))
        {
            LabelScale = 0.12f,
            Size = new Vector2(128.0f, 26.0f),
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
        Vector4 raisedBg = skin?.Palette.Raised ?? panelBg;
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.90f);

        lookUpCard.Glass = glassy ? PopupGlass : null;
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

    private static string LookUpText(string key, string fallbackKey, string fallback)
    {
        string resolved = HexText.Get(key);
        if (resolved.Length > 0 && resolved[0] != '@')
            return resolved;
        if (fallbackKey.Length > 0)
        {
            string shared = HexText.Get(fallbackKey);
            if (shared.Length > 0 && shared[0] != '@')
                return shared;
        }
        return fallback;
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
