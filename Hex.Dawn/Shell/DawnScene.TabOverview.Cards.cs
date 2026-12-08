using System.Globalization;
using System.Numerics;
using System.Text;

using Horizon.Engine;
using Horizon.Graphics;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// Tab Overview grid card construction, live snippet rendering, and overlay/card/preview components.
internal sealed partial class DawnScene
{
    private void RebuildTabOverviewGrid()
    {
        if (tabOverviewOverlay is null || tabOverviewScroll is null || tabOverviewRows is null || tabOverviewCountLabel is null)
            return;

        tabOverviewUnique.Clear();
        var docPaths = new string?[documents.Count];
        int activeDocIndex = -1;
        for (int i = 0; i < documents.Count; i++)
        {
            docPaths[i] = documents[i].Path;
            if (ReferenceEquals(documents[i], document))
                activeDocIndex = i;
        }
        List<int> uniqueIndices = DeduplicateTabOverviewIndices(docPaths, activeDocIndex);
        for (int i = 0; i < uniqueIndices.Count; i++)
            tabOverviewUnique.Add(documents[uniqueIndices[i]]);

        tabOverviewFiltered.Clear();
        for (int i = 0; i < tabOverviewUnique.Count; i++)
        {
            HexDocument doc = tabOverviewUnique[i];
            string title = TabOverviewTitleOf(doc);
            string? rel = doc.Path is { Length: > 0 } p ? Relative(p) : null;
            if (MatchesTabOverviewFilter(title, rel, tabOverviewQuery))
                tabOverviewFiltered.Add(doc);
        }

        if (tabOverviewFiltered.Count == 0)
            tabOverviewSelected = -1;
        else
            tabOverviewSelected = Math.Clamp(tabOverviewSelected, 0, tabOverviewFiltered.Count - 1);

        int total = tabOverviewUnique.Count;
        int shown = tabOverviewFiltered.Count;
        tabOverviewCountLabel.Text = tabOverviewQuery.Trim().Length > 0
            ? $"{shown} / {total}"
            : total == 1 ? "1 tab" : $"{total} tabs";

        // Detach previous rows, cards, and HDR preview textures cleanly.
        ReleaseTabOverviewPreviews();
        for (int i = tabOverviewRows.Children.Count - 1; i >= 0; i--)
            tabOverviewRows.Remove(tabOverviewRows.Children[i]);
        tabOverviewCards.Clear();

        UIRect frame = chrome.Frame;
        float frameW = frame.Width > 0.0f ? frame.Width : 1280.0f;
        float frameH = frame.Height > 0.0f ? frame.Height : 720.0f;
        tabOverviewLastFrameSize = frame.Size;
        tabOverviewLastTopHeight = top.Bounds.Height;

        float topMargin = ComputeTabOverviewTopMargin(top.Bounds.Height);
        if (tabOverviewTopBar is not null)
            tabOverviewTopBar.Position = new Vector2(0.0f, -topMargin);

        float topBarY = topMargin + TAB_OVERVIEW_BAR_HEIGHT + 16.0f;
        float scrollWidth = MathF.Max(420.0f, frameW - 32.0f);
        float scrollHeight = MathF.Max(220.0f, frameH - topBarY - 20.0f);
        tabOverviewScroll.Size = new Vector2(scrollWidth, scrollHeight);
        tabOverviewScroll.Position = new Vector2(0.0f, -topBarY);

        if (tabOverviewFiltered.Count == 0)
        {
            tabOverviewRows.Add(new Label(tabOverviewQuery.Trim().Length > 0
                ? $"No open tabs match \"{tabOverviewQuery.Trim()}\""
                : "No open tabs")
            {
                Dim = true,
                TextScale = 0.16f,
                Align = Origin.Center,
                Size = new Vector2(scrollWidth - TAB_OVERVIEW_GRID_MARGIN * 2.0f, 120.0f)
            });
            return;
        }

        float usableWidth = MathF.Max(360.0f, scrollWidth - TAB_OVERVIEW_GRID_MARGIN * 2.0f);
        tabOverviewColumns = ComputeTabOverviewColumns(usableWidth, tabOverviewFiltered.Count);
        float cardWidth = MathF.Floor((usableWidth - TAB_OVERVIEW_CARD_GAP * (tabOverviewColumns - 1)) / tabOverviewColumns);
        cardWidth = Math.Clamp(cardWidth, 240.0f, 480.0f);
        float cardHeight = Math.Clamp(MathF.Floor(cardWidth * 0.64f), 210.0f, 300.0f);
        float gridWidth = tabOverviewColumns * cardWidth + (tabOverviewColumns - 1) * TAB_OVERVIEW_CARD_GAP;
        float sideMargin = MathF.Max(TAB_OVERVIEW_GRID_MARGIN, MathF.Floor((scrollWidth - gridWidth) * 0.5f));
        tabOverviewRows.Padding = new UIEdges(sideMargin, 12.0f, sideMargin, 28.0f);

        UISkin? skin = compositor.Skin;
        bool square = skin is not null && Square(skin);
        bool glassy = Glassy;
        float radius = square ? 0.0f : TAB_OVERVIEW_CARD_RADIUS;
        Vector4 border = skin?.BorderColor ?? new Vector4(1.0f, 1.0f, 1.0f, 0.14f);
        Vector4 crystalEdge = skin is not null && glassy && !square
            ? (skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.24f) : new Vector4(1.0f, 1.0f, 1.0f, 0.72f))
            : border;
        Vector4 panelBg = skin?.PanelColor ?? new Vector4(0.11f, 0.12f, 0.16f, 0.96f);
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.90f);
        Vector4 accent = skin?.AccentColor ?? new Vector4(0.38f, 0.62f, 1.0f, 1.0f);

        StackPanel? currentRow = null;
        for (int i = 0; i < tabOverviewFiltered.Count; i++)
        {
            if (i % tabOverviewColumns == 0)
            {
                currentRow = tabOverviewRows.Add(new StackPanel
                {
                    Direction = UIDirection.Horizontal,
                    Spacing = TAB_OVERVIEW_CARD_GAP
                });
            }

            HexDocument doc = tabOverviewFiltered[i];
            int cardIndex = i;
            bool isSelected = i == tabOverviewSelected;
            bool isActiveDoc = ReferenceEquals(doc, document);
            string title = TabOverviewTitleOf(doc);
            string relPath = doc.Path is { Length: > 0 } p ? Relative(p) : "Unsaved";
            string icon = IconOfDocument(doc);
            HexFinderTag tags = doc.Path is { Length: > 0 } tp ? GetFinderTags(tp) : HexFinderTag.None;
            bool modified = doc.Modified || doc.CodeEdited;

            var card = currentRow!.Add(new TabOverviewCardPanel
            {
                Size = new Vector2(cardWidth, cardHeight),
                Padding = new UIEdges(10.0f),
                Clip = true,
                Document = doc,
                IsActiveDocument = isActiveDoc,
                OnActivateCard = () => ActivateTabOverviewDocument(doc)
            });

            DressTabOverviewCard(card, isSelected, glassy, square, radius, panelBg, crystalEdge, accent);

            var cardStack = card.Add(new StackPanel
            {
                Direction = UIDirection.Vertical,
                Fill = UIFill.Both,
                Stretch = true,
                Spacing = 8.0f
            });

            // The header and the body are the card's own surface, a click or the pointer on them is on the card
            var header = cardStack.Add(new Panel
            {
                Fill = UIFill.Horizontal,
                Size = new Vector2(0.0f, 38.0f),
                Padding = new UIEdges(6.0f, 2.0f),
                Color = fieldBg with { W = glassy ? 0.24f : 0.50f },
                Radius = square ? 0.0f : UICorners.Concentric(radius, 10.0f),
                IsHitTestVisible = false
            });

            var titleStack = header.Add(new StackPanel
            {
                Direction = UIDirection.Vertical,
                Anchor = Origin.Left,
                Spacing = 1.0f
            });

            titleStack.Add(new Label
            {
                Text = $"$({icon}) {UIRichText.Literal(title)}",
                Bold = true,
                TextScale = 0.145f,
                Anchor = Origin.Left,
                Align = Origin.Left
            });

            titleStack.Add(new Label
            {
                Text = UIRichText.Literal(relPath),
                Dim = true,
                TextScale = 0.115f,
                Anchor = Origin.Left,
                Align = Origin.Left
            });

            var rightMeta = header.Add(new StackPanel
            {
                Direction = UIDirection.Horizontal,
                Anchor = Origin.Right,
                Spacing = 6.0f
            });

            if (tags != HexFinderTag.None || modified)
            {
                rightMeta.Add(new TabCardDotsView
                {
                    Tags = tags,
                    Modified = modified,
                    ModifiedColor = skin?.WarningColor ?? new Vector4(1.0f, 0.78f, 0.3f, 1.0f),
                    Anchor = Origin.Center,
                    Pivot = Origin.Center
                });
            }

            HexDocument docToClose = doc;
            rightMeta.Add(new Button
            {
                Icon = "close",
                Style = "button_flat",
                Size = new Vector2(24.0f, 24.0f),
                Animated = false,
                Tooltip = $"Close {title}",
                OnPressed = () => CloseTabFromOverview(docToClose, cardIndex)
            });

            float snippetHeight = MathF.Max(90.0f, cardHeight - 38.0f - 28.0f);
            var bodyPanel = cardStack.Add(new Panel
            {
                Fill = UIFill.Horizontal,
                Size = new Vector2(0.0f, snippetHeight),
                Padding = new UIEdges(8.0f, 6.0f, 10.0f, 6.0f),
                Color = fieldBg with { W = glassy ? 0.22f : 0.78f },
                Radius = square ? 0.0f : UICorners.Concentric(radius, 10.0f),
                Outline = border with { W = border.W * 0.55f },
                Clip = true,
                IsHitTestVisible = false
            });

            if (doc.HdrImage is { } hdrImage)
            {
                var preview = bodyPanel.Add(new TabOverviewImagePreview(hdrImage, MathF.Max(1.0f, EffectiveHdrHeadroom), hdrSdrWhiteNits)
                {
                    Fill = UIFill.Both
                });
                tabOverviewPreviews.Add(preview);
            }
            else if (doc.Picture is { IsValid: true } picture)
            {
                var preview = bodyPanel.Add(new TabOverviewImagePreview(picture)
                {
                    Fill = UIFill.Both
                });
                tabOverviewPreviews.Add(preview);
            }
            else
            {
                string snippetText = ExtractDocumentSnippet(doc, TAB_OVERVIEW_SNIPPET_LINES);
                var snippet = new CodeEditor
                {
                    Fill = UIFill.Both,
                    ReadOnly = true,
                    CheckSyntax = false,
                    LineNumbers = false,
                    Minimap = false,
                    StickyScroll = false,
                    WordWrap = true,
                    TabMovesFocus = true,
                    TextScale = 0.115f,
                    Font = codeEditing.codeFont,
                    Highlighter = doc.Path is { Length: > 0 } hp ? CodeLanguages.ForFile(hp) : doc.Editor.Highlighter,
                    Color = Vector4.Zero,
                    IsHitTestVisible = false
                };
                snippet.Text = snippetText;
                bodyPanel.Add(snippet);
            }

            tabOverviewCards.Add(card);
        }
    }

    private static string TabOverviewTitleOf(HexDocument doc) =>
        doc.Path is { Length: > 0 } path ? Path.GetFileName(path) : doc.Name;

    private static string ExtractDocumentSnippet(HexDocument doc, int maxLines)
    {
        string source = doc.HdrImage is { } hdr
            ? string.Create(CultureInfo.InvariantCulture, $"{hdr.FormatLabel} · {hdr.Width} × {hdr.Height} px · Peak {hdr.PeakFactor:0.0}× · {HexHdrInspector.GamutLabel(hdr.Gamut)}")
            : doc.Picture is not null
                ? $"Image preview ({doc.Name})"
                : doc.IsText ? doc.Editor.Text : doc.GenerateCode();
        if (string.IsNullOrEmpty(source))
            return string.Empty;

        int limit = Math.Min(source.Length, TAB_OVERVIEW_SNIPPET_MAX_CHARS);
        var sb = new StringBuilder(Math.Min(limit, 512));
        int lines = 1;
        for (int i = 0; i < limit; i++)
        {
            char c = source[i];
            if (c == '\r')
                continue;
            if (c == '\n')
            {
                if (lines >= maxLines)
                    break;
                lines++;
            }
            sb.Append(c);
        }
        return sb.ToString();
    }

    /// <summary>Full-window Exposé backdrop supporting click-outside dismissal and arrow/Enter/Delete/Alt+Space keys.</summary>
    private sealed class TabOverviewOverlay : Panel
    {
        public Action? OnClose { get; set; }
        public Action<int, int>? OnMove { get; set; }
        public Action? OnActivateTab { get; set; }
        public Action? OnDelete { get; set; }
        public Action? OnQuickLook { get; set; }
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing;
        protected override bool Focusable => !Closing;
        protected override bool HoldsTab => !Closing;
        protected override bool TakesRawKeys => !Closing;

        protected override void OnPointerDown(Vector2 point) => OnClose?.Invoke();

        protected override bool OnEscape()
        {
            OnClose?.Invoke();
            return true;
        }

        protected override void OnKeyDown(in UIKeyPress press)
        {
            switch (press.Key)
            {
                case Key.Escape:
                    OnClose?.Invoke();
                    break;
                case Key.Left:
                    OnMove?.Invoke(-1, 0);
                    break;
                case Key.Right:
                    OnMove?.Invoke(1, 0);
                    break;
                case Key.Up:
                    OnMove?.Invoke(0, -1);
                    break;
                case Key.Down:
                    OnMove?.Invoke(0, 1);
                    break;
                case Key.Enter:
                    OnActivateTab?.Invoke();
                    break;
                case Key.Delete:
                    OnDelete?.Invoke();
                    break;
                case Key.Space when Engine.Input.Keyboard.Alt:
                    OnQuickLook?.Invoke();
                    break;
            }
        }
    }

    /// <summary>Floating Liquid Glass card representing a single open document in Tab Overview.</summary>
    private sealed class TabOverviewCardPanel : Panel
    {
        public HexDocument? Document { get; set; }
        public bool Selected { get; set; }
        public bool IsActiveDocument { get; set; }
        public Vector4 AccentColor { get; set; }
        public Action? OnActivateCard { get; set; }

        protected override bool HitTestVisible => true;

        protected override void OnClick() => OnActivateCard?.Invoke();

        protected override void Paint(UIDrawList list)
        {
            base.Paint(list);

            if (Bounds.IsEmpty)
                return;

            float radius = list.Skin.CornerRadius <= 0.0f ? 0.0f : Radius;
            if (Selected || IsHovered)
            {
                float alpha = Selected ? 0.90f : 0.48f;
                list.RoundOutline(Bounds, radius, Selected ? 2.0f : 1.5f, AccentColor with { W = alpha });
            }
            else if (IsActiveDocument)
            {
                list.RoundOutline(Bounds, radius, 1.5f, AccentColor with { W = 0.42f });
            }
        }
    }

    /// <summary>
    /// Non-interactive thumbnail preview for standard picture and HDR/EXR tabs inside Tab Overview cards.
    /// Uploads HDR preview textures strictly on the render thread and retires them safely on detach.
    /// </summary>
    private sealed class TabOverviewImagePreview : UIComponent
    {
        private readonly Texture? staticPicture;
        private readonly HdrImageBuffer? hdrBuffer;
        private readonly string badgeText;
        private readonly string fallbackDetail;

        private byte[]? previewPixels;
        private Texture? previewTexture;
        private readonly List<(Texture Texture, int Frames)> retiredTextures = [];
        private Action<float>? gpuHook;
        private bool uploadPending;
        private bool detached;

        public TabOverviewImagePreview(Texture picture)
        {
            staticPicture = picture;
            badgeText = string.Create(CultureInfo.InvariantCulture, $"{picture.Width} × {picture.Height}");
            fallbackDetail = badgeText;
        }

        public TabOverviewImagePreview(in HdrImageBuffer hdr, float displayHeadroom, float sdrWhiteNits)
        {
            hdrBuffer = hdr;
            badgeText = string.Create(CultureInfo.InvariantCulture, $"HDR · {hdr.Width}×{hdr.Height} · {hdr.PeakFactor:0.0}×");
            fallbackDetail = string.Create(CultureInfo.InvariantCulture, $"{hdr.FormatLabel} · {HexHdrInspector.GamutLabel(hdr.Gamut)}");

            var inspector = new HexHdrInspector
            {
                DisplayHeadroom = MathF.Max(1.0f, displayHeadroom),
                SdrWhiteNits = sdrWhiteNits > 0.0f ? sdrWhiteNits : HexHdrInspector.DEFAULT_SDR_WHITE_NITS
            };
            previewPixels = inspector.RenderPreviewRgba8(hdr);
        }

        protected override bool HitTestVisible => false;

        protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

        protected override void OnParentChanged()
        {
            if (Parent is null)
            {
                Release();
                return;
            }

            detached = false;
            var window = GameEngine.Instance?.WindowManager;
            if (hdrBuffer is { Width: > 0, Height: > 0 } && previewTexture is null && previewPixels is { Length: > 0 } && window?.Graphics is not null)
            {
                if (gpuHook is null)
                {
                    gpuHook = _ => ProcessGpuQueue();
                    window.Exclusive += gpuHook;
                }
                uploadPending = true;
                window.RequestExclusive();
            }
        }

        /// <summary>Retires any uploaded HDR thumbnail texture on the render thread and unsubscribes its GPU hook.</summary>
        public void Release()
        {
            detached = true;
            uploadPending = false;
            var window = GameEngine.Instance?.WindowManager;
            if (previewTexture is { IsValid: true } current)
            {
                retiredTextures.Add((current, 4));
                previewTexture = null;
                window?.RequestExclusive();
            }
            else if (retiredTextures.Count == 0 && gpuHook is not null && window is not null)
            {
                window.Exclusive -= gpuHook;
                gpuHook = null;
            }
        }

        // Runs on the render thread so GPU texture creation and retirement follow Horizon threading invariants.
        private void ProcessGpuQueue()
        {
            if (uploadPending && !detached && hdrBuffer is { Width: > 0, Height: > 0 } hdr && previewPixels is { Length: > 0 } pixels)
            {
                uploadPending = false;
                bool smooth = hdr.Width > 512 || hdr.Height > 512;
                TextureDefinition def = smooth ? TextureDefinition.RgbaUnsignedByte : TextureDefinition.RgbaUnsignedByteNearest;
                Texture next = Texture.FromPixels((uint)hdr.Width, (uint)hdr.Height, pixels, def);
                if (next.IsValid)
                {
                    if (previewTexture is { IsValid: true } old)
                        retiredTextures.Add((old, 4));
                    previewTexture = next;
                }
            }

            for (int i = retiredTextures.Count - 1; i >= 0; i--)
            {
                var (tex, frames) = retiredTextures[i];
                if (frames > 0)
                {
                    retiredTextures[i] = (tex, frames - 1);
                    continue;
                }

                tex.Dispose();
                retiredTextures.RemoveAt(i);
            }

            var window = GameEngine.Instance?.WindowManager;
            if (retiredTextures.Count > 0)
            {
                window?.RequestExclusive();
            }
            else if (detached && gpuHook is not null && window is not null)
            {
                window.Exclusive -= gpuHook;
                gpuHook = null;
            }
        }

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty)
                return;

            UISkin skin = list.Skin;
            Texture? texture = previewTexture is { IsValid: true } hdrTex ? hdrTex : staticPicture;
            list.PushClip(Bounds);

            if (texture is { IsValid: true, Width: > 0, Height: > 0 })
            {
                float scale = MathF.Min(Bounds.Width / texture.Width, Bounds.Height / texture.Height);
                var drawSize = new Vector2(texture.Width * scale, texture.Height * scale);
                UIRect imageRect = UIRect.FromCenter(Bounds.Center, drawSize);
                list.Image(texture, imageRect, Vector4.One);
            }
            else
            {
                // Immediate styled HDR/image badge card before the first GPU frame or in headless tests.
                Vector2 titleSize = skin.Font.Measure(badgeText, 0.135f, markup: false);
                Vector2 subSize = skin.Font.Measure(fallbackDetail, 0.115f, markup: false);
                float cy = Bounds.Center.Y;
                list.Text(badgeText, new Vector2(Bounds.Center.X - titleSize.X * 0.5f, cy + titleSize.Y + 2.0f), 0.135f, skin.TextColor, markup: false);
                list.Text(fallbackDetail, new Vector2(Bounds.Center.X - subSize.X * 0.5f, cy - 4.0f), 0.115f, skin.DimTextColor, markup: false);
                list.PopClip();
                return;
            }

            // Compact corner badge showing format/dimensions/HDR peak over the thumbnail.
            const float pillScale = 0.105f;
            const float pillHeight = 19.0f;
            const float inset = 6.0f;
            Vector2 labelSize = skin.Font.Measure(badgeText, pillScale, markup: false);
            float pillW = labelSize.X + 12.0f;
            if (pillW + inset * 2.0f <= Bounds.Width && pillHeight + inset * 2.0f <= Bounds.Height)
            {
                var pill = new UIRect(
                    new Vector2(Bounds.Max.X - inset - pillW, Bounds.Min.Y + inset),
                    new Vector2(Bounds.Max.X - inset, Bounds.Min.Y + inset + pillHeight));
                float radius = skin.CornerRadius <= 0.0f ? 0.0f : pillHeight * 0.5f;
                list.RoundRect(pill, radius, new Vector4(0.06f, 0.07f, 0.10f, 0.78f));
                list.RoundOutline(pill, radius, 1.0f, new Vector4(1.0f, 1.0f, 1.0f, 0.24f));
                list.Text(badgeText, new Vector2(pill.Center.X - labelSize.X * 0.5f, pill.Center.Y + labelSize.Y * 0.5f), pillScale, Vector4.One, markup: false);
            }

            list.PopClip();
        }
    }

    /// <summary>Zero-allocation Finder Color Tag & modified indicator dots rendered inside Tab Overview and Quick Look headers.</summary>
    private sealed class TabCardDotsView : UIComponent
    {
        private const float DOT_SIZE = 7.0f;
        private const float DOT_GAP = 4.0f;

        public HexFinderTag Tags { get; set; }
        public bool Modified { get; set; }
        public Vector4 ModifiedColor { get; set; } = new(1.0f, 0.78f, 0.3f, 1.0f);

        protected override Vector2 Measure(UISkin skin)
        {
            Vector4[] colors = HexFinderTags.ColorsOf(Tags);
            int count = colors.Length + (Modified ? 1 : 0);
            if (count == 0)
                return Vector2.Zero;

            return new Vector2(count * DOT_SIZE + (count - 1) * DOT_GAP, DOT_SIZE + 4.0f);
        }

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty)
                return;

            Vector4[] colors = HexFinderTags.ColorsOf(Tags);
            int count = colors.Length + (Modified ? 1 : 0);
            if (count == 0)
                return;

            float x = Bounds.Min.X;
            float cy = Bounds.Center.Y;
            float r = DOT_SIZE * 0.5f;

            for (int i = 0; i < colors.Length; i++)
            {
                list.RoundRect(new UIRect(new Vector2(x, cy - r), new Vector2(x + DOT_SIZE, cy + r)), r, colors[i]);
                x += DOT_SIZE + DOT_GAP;
            }

            if (Modified)
                list.RoundRect(new UIRect(new Vector2(x, cy - r), new Vector2(x + DOT_SIZE, cy + r)), r, ModifiedColor);
        }
    }
}
