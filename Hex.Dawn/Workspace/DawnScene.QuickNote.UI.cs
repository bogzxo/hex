using System.Globalization;
using System.Numerics;

using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    /// <summary>Extracts deduplicated clickable <c>[FileName:Line]</c> code references from Quick Note text.</summary>
    internal static List<QuickNoteLink> ParseQuickNoteLinks(string? text)
    {
        var results = new List<QuickNoteLink>();
        if (string.IsNullOrEmpty(text))
            return results;

        var seen = new HashSet<(string File, int Line)>(QuickNoteLinkComparer.Instance);
        ReadOnlySpan<char> span = text.AsSpan();
        int i = 0;

        while (i < span.Length)
        {
            int open = span[i..].IndexOf('[');
            if (open < 0)
                break;
            open += i;

            int close = span[(open + 1)..].IndexOf(']');
            if (close < 0)
                break;
            close += open + 1;

            ReadOnlySpan<char> inside = span[(open + 1)..close];
            if (inside.IndexOfAny("\n\r[]".AsSpan()) >= 0)
            {
                i = open + 1;
                continue;
            }

            int colon = inside.LastIndexOf(':');
            if (colon > 0 && colon < inside.Length - 1)
            {
                ReadOnlySpan<char> fileSpan = inside[..colon].Trim();
                ReadOnlySpan<char> lineSpan = inside[(colon + 1)..].Trim();

                if (fileSpan.Length > 0
                    && fileSpan.IndexOfAny("<>\"|?*".AsSpan()) < 0
                    && int.TryParse(lineSpan, NumberStyles.None, CultureInfo.InvariantCulture, out int line)
                    && line >= 1)
                {
                    string file = fileSpan.ToString();
                    if (seen.Add((file, line)))
                    {
                        string shortName = Path.GetFileName(file);
                        if (string.IsNullOrEmpty(shortName))
                            shortName = file;
                        results.Add(new QuickNoteLink(file, line, $"{shortName}:{line}"));
                    }
                }
            }

            i = close + 1;
        }

        return results;
    }

    private void EnsureQuickNotePeekChip()
    {
        if (quickNotePeekChip is not null)
            return;

        quickNotePeekChip = new Panel
        {
            Anchor = Origin.BottomRight,
            Pivot = Origin.BottomRight,
            ZOffset = QUICK_NOTE_Z,
            Size = new Vector2(QUICK_NOTE_PEEK_WIDTH, QUICK_NOTE_PEEK_HEIGHT),
            Padding = new UIEdges(6.0f, 2.0f),
            Lift = 14.0f,
            Clip = true
        };

        quickNotePeekChip.Add(new Button("$(note) Quick Note")
        {
            Fill = UIFill.Both,
            Style = "button_flat",
            LabelScale = 0.125f,
            Animated = false,
            Tooltip = "Open Quick Note",
            OnPressed = ShowQuickNote
        });
    }

    private void EnsureQuickNoteCard()
    {
        if (quickNoteCard is not null)
            return;

        quickNoteCard = new QuickNoteCardPanel
        {
            Anchor = Origin.BottomRight,
            Pivot = Origin.BottomRight,
            ZOffset = QUICK_NOTE_Z,
            Size = new Vector2(QUICK_NOTE_CARD_WIDTH, QUICK_NOTE_CARD_HEIGHT),
            Padding = new UIEdges(12.0f, 10.0f, 12.0f, 10.0f),
            Lift = 22.0f,
            Clip = false
        };

        var stack = quickNoteCard.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Both,
            Stretch = true,
            Spacing = 6.0f
        });

        quickNoteHeader = stack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 28.0f),
            Color = Vector4.Zero
        });

        quickNoteHeader.Add(new Label("$(note) Quick Note")
        {
            Bold = true,
            TextScale = 0.145f,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Align = Origin.Left
        });

        var actions = quickNoteHeader.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Right,
            Pivot = Origin.Right,
            Spacing = 6.0f
        });

        actions.Add(new Button("+ Link Code")
        {
            Style = "button_flat",
            LabelScale = 0.12f,
            Size = new Vector2(88.0f, 26.0f),
            Animated = false,
            Tooltip = "Insert [File:Line] reference for active editor",
            OnPressed = AppendActiveCodeLinkToQuickNote
        });

        actions.Add(new Button
        {
            Icon = "close",
            Style = "button_flat",
            Size = new Vector2(24.0f, 24.0f),
            Animated = false,
            Tooltip = "Close Quick Note",
            OnPressed = CloseQuickNote
        });

        quickNoteBody = stack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 178.0f),
            Padding = new UIEdges(8.0f, 6.0f, 8.0f, 6.0f),
            Clip = true
        });

        quickNoteEditor = quickNoteBody.Add(new CodeEditor
        {
            Fill = UIFill.Both,
            Color = Vector4.Zero,
            WordWrap = true,
            LineNumbers = false,
            Minimap = false,
            StickyScroll = false,
            CheckSyntax = false,
            TextScale = 0.13f,
            Font = codeEditing.codeFont,
            Highlighter = CodeLanguages.ForFile("quick_note.md"),
            CompletionSource = QuickNoteCompletions,
            CompletionTrigger = static ch => ch == '['
        });

        quickNoteChipScroll = stack.Add(new ScrollPanel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 24.0f),
            Color = Vector4.Zero,
            Clip = true
        });

        quickNoteChipRow = quickNoteChipScroll.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Spacing = 6.0f,
            Padding = new UIEdges(0.0f, 0.0f)
        });
    }

    private void DressQuickNote()
    {
        UISkin? skin = compositor.Skin;
        bool square = skin is not null && Square(skin);
        bool glassy = Glassy;
        float radius = square ? 0.0f : 14.0f;
        Vector4 border = skin?.BorderColor ?? new Vector4(1.0f, 1.0f, 1.0f, 0.14f);
        Vector4 crystalEdge = skin is not null && glassy && !square
            ? (skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.24f) : new Vector4(1.0f, 1.0f, 1.0f, 0.72f))
            : border;
        Vector4 panelBg = skin?.PanelColor ?? new Vector4(0.11f, 0.12f, 0.16f, 0.96f);
        Vector4 raisedBg = skin?.Palette.Raised ?? panelBg;
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.90f);

        if (quickNoteCard is not null)
        {
            quickNoteCard.Glass = CardGlass(glassy);
            quickNoteCard.Color = glassy ? panelBg with { W = 0.86f } : raisedBg with { W = 1.0f };
            quickNoteCard.Radius = radius;
            quickNoteCard.Outline = crystalEdge;
            quickNoteCard.Lift = 22.0f;
        }

        if (quickNoteBody is not null)
        {
            quickNoteBody.Color = glassy ? fieldBg with { W = 0.34f } : fieldBg with { W = 1.0f };
            quickNoteBody.Radius = square ? 0.0f : UICorners.Concentric(radius, 8.0f);
            quickNoteBody.Outline = border with { W = border.W * 0.6f };
        }

        if (quickNotePeekChip is not null)
        {
            quickNotePeekChip.Glass = CardGlass(glassy);
            quickNotePeekChip.Color = glassy ? panelBg with { W = 0.88f } : raisedBg with { W = 1.0f };
            quickNotePeekChip.Radius = square ? 0.0f : 12.0f;
            quickNotePeekChip.Outline = crystalEdge;
            quickNotePeekChip.Lift = 14.0f;
        }
    }

    private void PositionQuickNoteCard(bool force)
    {
        if (quickNoteCard is null)
            return;

        UIRect frame = chrome.Frame;
        float statusHeight = statusBar.Visible ? statusBar.Bounds.Height : 0.0f;
        float bottomY = ComputeQuickNoteBottomY(frame, statusHeight, toasts.Bounds, toasts.Cards.Count);

        if (!frame.IsEmpty)
        {
            float topBarHeight = top.Visible ? top.Bounds.Height : 0.0f;
            float maxBottomY = MathF.Max(36.0f, frame.Height - topBarHeight - QUICK_NOTE_CARD_HEIGHT - 16.0f);
            bottomY = MathF.Min(bottomY, maxBottomY);
        }

        if (!force && MathF.Abs(bottomY - quickNoteLastBottomY) < 0.5f)
            return;

        quickNoteLastBottomY = bottomY;
        quickNoteCard.Position = new Vector2(-QUICK_NOTE_RIGHT_MARGIN, bottomY);
    }

    private void ApplyQuickNoteMotion()
    {
        if (quickNoteCard is null)
            return;

        float opacity = Math.Clamp(quickNoteOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(quickNoteScaleSpring.Value, 0.85f, 1.04f);
        quickNoteCard.Opacity = opacity;
        quickNoteCard.VisualScale = new Vector2(scale, scale);
        quickNoteCard.VisualOffset = quickNoteOffsetSpring.Value;
    }

    private void ApplyQuickNotePeekMotion()
    {
        if (quickNotePeekChip is null)
            return;

        float progress = Math.Clamp(quickNotePeekSpring.Value, 0.0f, 1.0f);
        float statusHeight = statusBar.Visible ? statusBar.Bounds.Height : 0.0f;
        float bottomY = MathF.Max(32.0f, statusHeight + 8.0f);
        float slideX = -QUICK_NOTE_RIGHT_MARGIN + (1.0f - progress) * (QUICK_NOTE_PEEK_WIDTH + 24.0f);
        quickNotePeekChip.Position = new Vector2(slideX, bottomY);
        quickNotePeekChip.Opacity = progress;
    }

    private void RefreshQuickNoteChips()
    {
        if (quickNoteChipRow is null || quickNoteEditor is null)
            return;

        quickNoteLinks.Clear();
        quickNoteLinks.AddRange(ParseQuickNoteLinks(quickNoteEditor.Text));

        for (int i = quickNoteChipRow.Children.Count - 1; i >= 0; i--)
            quickNoteChipRow.Remove(quickNoteChipRow.Children[i]);

        if (quickNoteLinks.Count == 0)
        {
            quickNoteChipRow.Add(new Label("Write [FileName:Line] or click + Link Code")
            {
                Dim = true,
                TextScale = 0.115f,
                Size = new Vector2(0.0f, 24.0f),
                Anchor = Origin.Left,
                Pivot = Origin.Left,
                Align = Origin.Left
            });
            return;
        }

        for (int i = 0; i < quickNoteLinks.Count; i++)
        {
            QuickNoteLink link = quickNoteLinks[i];
            float chipWidth = Math.Clamp(link.Display.Length * 7.2f + 30.0f, 84.0f, 220.0f);
            quickNoteChipRow.Add(new Button($"$(link) {link.Display}")
            {
                Style = "button_flat",
                LabelScale = 0.115f,
                Size = new Vector2(chipWidth, 24.0f),
                Animated = false,
                Tooltip = $"Jump to {link.FileName} line {link.Line}",
                OnPressed = () => JumpToQuickNoteLink(link)
            });
        }
    }

    private void JumpToQuickNoteLink(QuickNoteLink link)
    {
        string? resolved = ResolveQuickNoteFilePath(link.FileName);
        if (resolved is null)
        {
            Say($"Could not find {link.FileName}.", error: true);
            return;
        }

        if (OpenDocument(resolved) is { } open)
            Show(open);
        else if (!Open(resolved))
            return;

        int targetLine = Math.Max(0, link.Line - 1);
        if (document.IsText)
        {
            int clamped = Math.Clamp(targetLine, 0, Math.Max(0, document.Editor.Document.LineCount - 1));
            document.Editor.GoTo(clamped, 0);
            document.Editor.Focus();
        }

        PlatformHaptics.Perform(HapticPattern.Alignment);
    }

    private string? ResolveQuickNoteFilePath(string token)
    {
        if (Path.IsPathRooted(token) && File.Exists(token))
            return token;

        // 1. Check already-open documents first (exact path, relative suffix, or file name).
        for (int i = 0; i < documents.Count; i++)
        {
            string? path = documents[i].Path;
            if (string.IsNullOrWhiteSpace(path))
                continue;

            if (Path.GetFileName(path).Equals(token, PlatformPaths.Comparison)
                || path.EndsWith(token, PlatformPaths.Comparison))
                return path;
        }

        // 2. Check workspace roots directly and one-level / recursive fallback.
        List<string> roots = WorkspaceRoots();
        for (int i = 0; i < roots.Count; i++)
        {
            string direct = Path.Combine(roots[i], token);
            if (File.Exists(direct))
                return direct;
        }

        string fileName = Path.GetFileName(token);
        if (string.IsNullOrEmpty(fileName))
            return null;

        for (int i = 0; i < roots.Count; i++)
        {
            if (!Directory.Exists(roots[i]))
                continue;

            try
            {
                foreach (string candidate in Directory.EnumerateFiles(roots[i], fileName, SearchOption.AllDirectories))
                {
                    if (candidate.EndsWith(token, PlatformPaths.Comparison) || Path.GetFileName(candidate).Equals(fileName, PlatformPaths.Comparison))
                        return candidate;
                }
            }
            catch (Exception)
            { }
        }

        return null;
    }

    /// <summary>
    /// Offers concise <c>[FileName:Line]</c> completions only when typing inside an open bracket link token,
    /// suppressing generic HIDL keyword popups during regular Markdown note-taking.
    /// </summary>
    private UICompletionRequest? QuickNoteCompletions(CodeEditor editor)
    {
        UITextDocument doc = editor.Document;
        UITextPosition caret = doc.Caret;
        string line = doc.LineAt(caret.Line);
        int col = Math.Clamp(caret.Column, 0, line.Length);
        if (col <= 0 || line.Length == 0)
            return null;

        int openBracket = line.LastIndexOf('[', col - 1);
        if (openBracket < 0)
            return null;

        ReadOnlySpan<char> inside = line.AsSpan(openBracket + 1, col - openBracket - 1);
        if (inside.IndexOfAny("]\r\n".AsSpan()) >= 0)
            return null;

        var items = new List<UICompletion>();
        var seen = new HashSet<string>(PlatformPaths.Comparer);

        // Offer active document first with its live caret line, then other open documents
        if (document is not null)
        {
            string activeName = document.Path is { Length: > 0 } p ? Path.GetFileName(p) : document.Name;
            int activeLine = document.IsText ? document.Editor.Document.Caret.Line + 1 : 1;
            if (activeName.Length > 0 && seen.Add(activeName))
                items.Add(new UICompletion($"{activeName}:{activeLine}]", "active", Kind: "file"));
        }

        for (int i = 0; i < documents.Count && items.Count < 32; i++)
        {
            HexDocument open = documents[i];
            string name = open.Path is { Length: > 0 } p ? Path.GetFileName(p) : open.Name;
            if (name.Length == 0 || !seen.Add(name))
                continue;
            int lineNum = open.IsText ? open.Editor.Document.Caret.Line + 1 : 1;
            items.Add(new UICompletion($"{name}:{lineNum}]", string.Empty, Kind: "file"));
        }

        return items.Count > 0 ? new UICompletionRequest(openBracket + 1, items) : null;
    }

    private void DetachQuickNoteCard()
    {
        quickNoteEditor?.CloseCompletion();
        if (quickNoteCard is not null)
        {
            quickNoteCard.Closing = false;
            quickNoteCard.Enabled = true;
            quickNoteCard.Visible = false;
            quickNoteCard.Opacity = 1.0f;
            quickNoteCard.VisualScale = Vector2.One;
            quickNoteCard.VisualOffset = Vector2.Zero;
            quickNoteCard.Parent?.Remove(quickNoteCard);
        }
    }

    private sealed class QuickNoteCardPanel : Panel
    {
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing && base.HitTestVisible;
    }

    private void DetachQuickNotePeekChip()
    {
        if (quickNotePeekChip is not null)
        {
            quickNotePeekChip.Visible = false;
            quickNotePeekChip.Parent?.Remove(quickNotePeekChip);
        }
    }

    private sealed class QuickNoteLinkComparer : IEqualityComparer<(string File, int Line)>
    {
        public static readonly QuickNoteLinkComparer Instance = new();

        public bool Equals((string File, int Line) x, (string File, int Line) y) =>
            x.Line == y.Line && string.Equals(x.File, y.File, StringComparison.OrdinalIgnoreCase);

        public int GetHashCode((string File, int Line) obj) =>
            HashCode.Combine(StringComparer.OrdinalIgnoreCase.GetHashCode(obj.File), obj.Line);
    }
}
