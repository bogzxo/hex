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
            if (start >= 0 && end > start && end <= line.Length)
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
        if (Engine.Input?.Mouse.ForceClicked == true && LookUpUnderPointer())
            return;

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
        if (at.Line < 0 || at.Line >= editor.Document.LineCount)
            return false;

        var (start, end) = editor.Document.WordAt(at);
        if (!options.SelfTest && start >= 0 && end > start && (editor == commitMessage || editor.IsProseAt(
            new UITextPosition(at.Line, Math.Clamp(at.Column, start, end - 1)))))
        {
            string wordLine = editor.Document.LineAt(at.Line);
            if (end <= wordLine.Length)
            {
                string word = wordLine[start..end];
                Vector2 anchor = editor.PlaceOf(new UITextPosition(at.Line, start));
                if (Engine.WindowManager.Host.Input.ShowTextDefinition(word, editor.TextInputWindowPoint(anchor)))
                    return true;
            }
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
}
