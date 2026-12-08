using System.Numerics;

using Horizon.Audio;
using Horizon.Graphics;
using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Quick Look card UI construction, styling, header fitting, action handlers, and custom preview controls.
internal sealed partial class DawnScene
{
    private void EnsureQuickLookCard()
    {
        if (quickLookCard is not null)
            return;

        quickLookCard = new QuickLookCardPanel
        {
            Anchor = Origin.Center,
            ZOffset = 50,
            Lift = 32.0f,
            Padding = new UIEdges(QUICK_LOOK_CARD_PADDING),
            Clip = true,
            OnClose = CloseQuickLook
        };

        quickLookStack = quickLookCard.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Both,
            Stretch = true,
            Spacing = 10.0f
        });

        quickLookHeader = quickLookStack.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Horizontal,
            Stretch = true,
            Size = new Vector2(0.0f, QUICK_LOOK_HEADER_HEIGHT),
            Padding = new UIEdges(12.0f, 5.0f),
            Spacing = 4.0f
        });

        quickLookHeaderTop = quickLookHeader.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 34.0f),
            Color = Vector4.Zero
        });

        quickLookTitleColumn = quickLookHeaderTop.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Anchor = Origin.Left,
            Spacing = 2.0f,
            Clip = true
        });

        var titleRow = quickLookTitleColumn.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Left,
            Spacing = 8.0f
        });

        quickLookTitle = titleRow.Add(new Label
        {
            Bold = true,
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.165f
        });

        quickLookTagDots = titleRow.Add(new TabCardDotsView
        {
            Anchor = Origin.Center,
            Pivot = Origin.Center,
            Visible = false
        });

        quickLookMetaRow = quickLookTitleColumn.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Left,
            Spacing = 8.0f
        });

        quickLookSubtitle = quickLookMetaRow.Add(new Label
        {
            Dim = true,
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.135f
        });

        quickLookBadge = quickLookMetaRow.Add(new Label
        {
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.13f,
            Visible = false
        });

        quickLookActionsRow = quickLookHeaderTop.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Right,
            Spacing = 6.0f
        });

        quickLookMarkdownToggle = quickLookActionsRow.Add(new Button(QuickLookText("quick_look.source", "keys_table.source", "Source"))
        {
            Icon = "code",
            Tone = UITone.Accent,
            LabelScale = 0.135f,
            Padding = new UIEdges(10.0f, 5.0f),
            Tooltip = "Toggle Rendered / Source Markdown",
            Visible = false,
            OnPressed = ToggleQuickLookMarkdownMode
        });

        quickLookShareButton = quickLookActionsRow.Add(new Button(QuickLookText("quick_look.share", "link.talk.share_button", "Share"))
        {
            Icon = "export",
            Style = "button_flat",
            Tone = UITone.Info,
            LabelScale = 0.135f,
            Padding = new UIEdges(10.0f, 5.0f),
            Tooltip = "Share file",
            OnPressed = ShareQuickLookTarget
        });

        quickLookSplitButton = quickLookActionsRow.Add(new Button(QuickLookText("quick_look.open_in_split", string.Empty, "Open in Split"))
        {
            Icon = "split-horizontal",
            Tone = UITone.Info,
            LabelScale = 0.135f,
            Padding = new UIEdges(10.0f, 5.0f),
            Tooltip = "Open beside active editor",
            Visible = false,
            OnPressed = OpenQuickLookInSplit
        });

        quickLookOpenButton = quickLookActionsRow.Add(new Button(QuickLookText("quick_look.open", "explorer_files.open", "Open"))
        {
            Primary = true,
            Tone = UITone.Accent,
            Tinted = true,
            LabelScale = 0.14f,
            Padding = new UIEdges(12.0f, 5.0f),
            OnPressed = OpenQuickLookTarget
        });

        quickLookCloseButton = quickLookActionsRow.Add(new Button
        {
            Icon = "close",
            Style = "button_flat",
            Size = new Vector2(24.0f, 24.0f),
            Animated = false,
            Tooltip = QuickLookText("quick_look.close", "tabs.close", "Close"),
            OnPressed = CloseQuickLook
        });

        quickLookBody = quickLookStack.Add(new Panel
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 360.0f),
            Clip = true
        });
    }

    private void DressQuickLookCard()
    {
        if (quickLookCard is null || quickLookHeader is null || quickLookBody is null)
            return;

        UISkin? skin = compositor.Skin;
        bool square = skin is not null && Square(skin);
        float outerRadius = skin?.PopupRadius ?? 10.0f;
        float innerRadius = UICorners.Concentric(outerRadius, QUICK_LOOK_CARD_PADDING);
        Vector4 border = skin?.BorderColor ?? new Vector4(1.0f, 1.0f, 1.0f, 0.12f);
        Vector4 cardOutline = skin is not null && Glassy && !square
            ? (skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.22f) : new Vector4(1.0f, 1.0f, 1.0f, 0.68f))
            : border;
        Vector4 panelBg = skin?.PanelColor ?? new Vector4(0.11f, 0.12f, 0.16f, 0.96f);
        Vector4 raisedBg = skin?.Palette.Raised ?? panelBg;
        Vector4 fieldBg = skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 0.92f);

        bool glassy = Glassy;
        quickLookCard.Glass = CardGlass(glassy);
        quickLookCard.Color = glassy ? panelBg with { W = 0.88f } : raisedBg with { W = 1.0f };
        quickLookCard.Outline = cardOutline;
        quickLookCard.Radius = outerRadius;
        quickLookCard.Lift = 32.0f;
        quickLookCard.ZOffset = 50;

        quickLookHeader.Color = glassy ? fieldBg with { W = 0.26f } : fieldBg with { W = 1.0f };
        quickLookHeader.Outline = border with { W = border.W * 0.7f };
        quickLookHeader.Radius = innerRadius;

        quickLookBody.Color = glassy ? fieldBg with { W = 0.32f } : fieldBg with { W = 1.0f };
        quickLookBody.Outline = border with { W = border.W * 0.7f };
        quickLookBody.Radius = innerRadius;

        if (quickLookCode is not null)
            quickLookCode.Color = glassy ? Vector4.Zero : fieldBg with { W = 1.0f };

        if (quickLookBadge is not null)
            quickLookBadge.Color = skin?.AccentColor ?? new Vector4(0.38f, 0.62f, 1.0f, 1.0f);

        quickLookHeaderFittedWidth = -1.0f;
    }

    private void ShareQuickLookTarget()
    {
        if (quickLookPath is not { Length: > 0 } target)
            return;

        if (PlatformMacServices.IsSupported)
        {
            Vector2 anchor = quickLookShareButton is { Bounds.IsEmpty: false } btn
                ? btn.Bounds.Center
                : quickLookCard is { Bounds.IsEmpty: false } card ? card.Bounds.Center : chrome.Frame.Center;
            Vector2 windowPoint = chrome.ToWorld(anchor);
            PlatformMacServices.ShowSharePicker(target, null, windowPoint.X, windowPoint.Y);
            PlatformHaptics.Perform(HapticPattern.Generic);
            return;
        }

        UIClipboard.Copy(target);
        PlatformHaptics.Perform(HapticPattern.Alignment);
        Say($"Copied path to share: {Path.GetFileName(target)}");
    }

    private void OpenQuickLookTarget()
    {
        if (quickLookPath is not { Length: > 0 } target)
            return;

        CloseQuickLook();
        if (File.Exists(target))
            Open(target);
    }

    private void OpenQuickLookInSplit()
    {
        if (quickLookPath is not { Length: > 0 } target || !File.Exists(target))
            return;

        HexDocument previous = document;
        CloseQuickLook();

        HexDocument? opened = OpenDocument(target);
        if (opened is null)
        {
            Open(target);
            opened = OpenDocument(target);
        }

        if (opened is null)
            return;

        if (opened != previous && previous.IsText && opened.IsText && documents.Contains(previous))
        {
            Show(previous);
            OpenToSide(opened);
        }
        else if (!Split && opened.IsText)
        {
            Show(opened);
            ToggleSplit();
        }
        else
        {
            Show(opened);
        }
    }

    private void ToggleQuickLookAudioPlayback()
    {
        if (Engine.Audio is not { IsOpen: true } audio || quickLookPath is null)
            return;

        if (quickLookAudioPlaying)
        {
            StopQuickLookAudio();
            return;
        }

        try
        {
            SoundHandle handle = default;
            if (quickLookSound is not null)
            {
                handle = audio.Mixer.Play(quickLookSound, AudioBus.Interface);
            }
            else if (quickLookPath.EndsWith(".ogg", StringComparison.OrdinalIgnoreCase))
            {
                var stream = new OggStream(quickLookPath);
                handle = audio.Mixer.PlayMusic(stream, fade: 0.0f, volume: 1.0f, loop: false);
            }

            if (handle.IsNone)
                return;

            quickLookAudioHandle = handle;
            quickLookAudioElapsed = 0.0f;
            quickLookAudioPlaying = true;
            if (quickLookWaveform is not null)
            {
                quickLookWaveform.Playing = true;
                quickLookWaveform.Progress = 0.0f;
            }
            if (quickLookPlayButton is not null)
            {
                quickLookPlayButton.Label = "Stop";
                quickLookPlayButton.Icon = "debug-stop";
                quickLookPlayButton.Tone = UITone.Danger;
                quickLookPlayButton.Tinted = true;
            }
            Engine.WindowManager?.RequestSmooth();
        }
        catch (Exception e)
        {
            if (quickLookAudioStatus is not null)
                quickLookAudioStatus.Text = $"Playback failed: {e.Message}";
        }
    }

    private void StopQuickLookAudio()
    {
        if (!quickLookAudioHandle.IsNone)
        {
            Engine.Audio?.Mixer.Stop(quickLookAudioHandle);
            quickLookAudioHandle = default;
        }

        quickLookAudioPlaying = false;
        quickLookAudioElapsed = 0.0f;
        if (quickLookWaveform is not null)
        {
            quickLookWaveform.Playing = false;
            quickLookWaveform.Progress = 0.0f;
        }
        if (quickLookPlayButton is not null)
        {
            quickLookPlayButton.Label = "Play";
            quickLookPlayButton.Icon = "play";
            quickLookPlayButton.Tone = UITone.Success;
            quickLookPlayButton.Tinted = true;
        }
    }

    private void ReleaseQuickLookResources()
    {
        if (quickLookPictureView is not null)
            quickLookPictureView.Picture = null;
        if (quickLookTexture is { } texture)
        {
            quickLookTexture = null;
            QueueQuickLookTextureDispose(texture);
        }

        if (quickLookFontView is not null)
            quickLookFontView.Font = null;
        if (quickLookFont is { } font)
        {
            quickLookFont = null;
            QueueQuickLookTextureDispose(font.Field.Texture);
        }

        quickLookSound = null;
    }

    private void QueueQuickLookTextureDispose(Texture texture)
    {
        if (!texture.IsValid || ReferenceEquals(texture, Texture.Invalid))
            return;

        lock (picturesToFree)
            picturesToFree.Add((texture, FREE_AFTER_FRAMES));
        Engine.WindowManager?.RequestExclusive();
    }

    private void FitQuickLookHeader(float cardWidth)
    {
        if (quickLookHeader is null || quickLookTitleColumn is null || quickLookMetaRow is null
            || quickLookTitle is null || quickLookSubtitle is null || quickLookBadge is null)
            return;

        quickLookHeaderFittedWidth = cardWidth;

        UISkin? skin = compositor.Skin;
        UIFont? font = skin?.Font;
        float headerInnerW = MathF.Max(120.0f, cardWidth - QUICK_LOOK_CARD_PADDING * 2.0f - quickLookHeader.Padding.Total.X);
        float actionsWidth = MeasureQuickLookActionsWidth(skin);
        float maxLeftWidth = MathF.Max(80.0f, headerInnerW - actionsWidth - 16.0f);
        quickLookTitleColumn.Size = new Vector2(maxLeftWidth, 0.0f);

        // Fit title cleanly inside the left column, reserving space for icon prefix and optional Finder tag dots.
        float tagDotsW = quickLookTagDots is { Visible: true }
            ? MathF.Max(quickLookTagDots.DesiredSize.X, 18.0f) + 8.0f
            : 0.0f;
        float iconW = font is not null && quickLookIconRaw.Length > 0
            ? font.Measure($"$({quickLookIconRaw}) ", 0.165f, markup: true).X
            : 20.0f;
        float maxTitleNameW = MathF.Max(32.0f, maxLeftWidth - tagDotsW - iconW);
        string fittedName = FitText(quickLookFileNameRaw, 0.165f, maxTitleNameW, bold: true);
        quickLookTitle.Text = quickLookIconRaw.Length > 0
            ? $"$({quickLookIconRaw}) {UIRichText.Literal(fittedName)}"
            : UIRichText.Literal(fittedName);
        quickLookTitle.Tooltip = fittedName != quickLookFileNameRaw ? quickLookFileNameRaw : string.Empty;

        // Place metadata badge inline when it fits cleanly beside the subtitle, or on a full-width third row when it would collide with action buttons.
        if (quickLookBadgeRaw.Length == 0)
        {
            if (quickLookBadge.Parent != quickLookMetaRow)
            {
                quickLookBadge.Parent?.Remove(quickLookBadge);
                quickLookMetaRow.Add(quickLookBadge);
            }
            quickLookBadge.Visible = false;
            quickLookBadge.Text = string.Empty;
            quickLookBadge.Tooltip = string.Empty;

            string fittedSub = FitText(quickLookSubtitleRaw, 0.135f, maxLeftWidth);
            quickLookSubtitle.Text = UIRichText.Literal(fittedSub);
            quickLookSubtitle.Tooltip = fittedSub != quickLookSubtitleRaw ? quickLookSubtitleRaw : string.Empty;
            quickLookHeaderHeight = QUICK_LOOK_HEADER_HEIGHT;
            return;
        }

        float subtitleW = font?.MeasureLine(quickLookSubtitleRaw, 0.135f, UITextStyle.None, default, markup: false)
            ?? quickLookSubtitleRaw.Length * 7.0f;
        float badgeW = font?.MeasureLine(quickLookBadgeRaw, 0.13f, UITextStyle.None, default, markup: false)
            ?? quickLookBadgeRaw.Length * 6.8f;

        if (subtitleW + 8.0f + badgeW <= maxLeftWidth)
        {
            if (quickLookBadge.Parent != quickLookMetaRow)
            {
                quickLookBadge.Parent?.Remove(quickLookBadge);
                quickLookMetaRow.Add(quickLookBadge);
            }
            quickLookSubtitle.Text = UIRichText.Literal(quickLookSubtitleRaw);
            quickLookSubtitle.Tooltip = string.Empty;
            quickLookBadge.Text = UIRichText.Literal(quickLookBadgeRaw);
            quickLookBadge.Tooltip = string.Empty;
            quickLookBadge.Visible = true;
            quickLookHeaderHeight = QUICK_LOOK_HEADER_HEIGHT;
        }
        else
        {
            if (quickLookBadge.Parent != quickLookHeader)
            {
                quickLookBadge.Parent?.Remove(quickLookBadge);
                quickLookHeader.Add(quickLookBadge);
            }
            string fittedSub = FitText(quickLookSubtitleRaw, 0.135f, maxLeftWidth);
            quickLookSubtitle.Text = UIRichText.Literal(fittedSub);
            quickLookSubtitle.Tooltip = fittedSub != quickLookSubtitleRaw ? quickLookSubtitleRaw : string.Empty;

            string fittedBadge = FitText(quickLookBadgeRaw, 0.13f, headerInnerW);
            quickLookBadge.Text = UIRichText.Literal(fittedBadge);
            quickLookBadge.Tooltip = fittedBadge != quickLookBadgeRaw ? quickLookBadgeRaw : string.Empty;
            quickLookBadge.Visible = true;
            quickLookHeaderHeight = QUICK_LOOK_HEADER_HEIGHT + 18.0f;
        }
    }

    private float MeasureQuickLookActionsWidth(UISkin? skin)
    {
        if (quickLookActionsRow is null)
            return 0.0f;

        float width = 0.0f;
        int visibleCount = 0;
        foreach (UIComponent child in quickLookActionsRow.Children)
        {
            if (!child.Visible)
                continue;

            float childW;
            if (child.Size.X > 0.0f)
            {
                childW = child.Size.X;
            }
            else if (child is Button btn && skin?.Font is { } font)
            {
                string text = btn.Icon.Length > 0
                    ? (btn.Label.Length > 0 ? $"$({btn.Icon}) {btn.Label}" : $"$({btn.Icon})")
                    : btn.Label;
                float scale = btn.LabelScale > 0.0f ? btn.LabelScale : skin.TextScale;
                float padX = MathF.Max(skin.ButtonPadding.Total.X, btn.Padding.Total.X);
                childW = MathF.Max(24.0f, font.Measure(text, scale).X + padX);
            }
            else
            {
                childW = MathF.Max(24.0f, child.DesiredSize.X);
            }

            width += childW;
            visibleCount++;
        }

        if (visibleCount > 1)
            width += quickLookActionsRow.Spacing * (visibleCount - 1);
        return width;
    }

    private static string QuickLookText(string key, string fallbackKey, string fallback)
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

    /// <summary>Floating Quick Look card panel that closes cleanly on Escape when focused and ignores hit-testing while closing.</summary>
    private sealed class QuickLookCardPanel : Panel
    {
        public Action? OnClose { get; set; }
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing && base.HitTestVisible;

        protected override bool OnEscape()
        {
            OnClose?.Invoke();
            return true;
        }
    }

    /// <summary>64-bar audio waveform strip with playback progress tinting.</summary>
    private sealed class WaveformStrip(float[] peaks) : UIComponent
    {
        private readonly float[] peaks = peaks;

        public float Progress { get; set; }
        public bool Playing { get; set; }

        protected override Vector2 Measure(UISkin skin) => new(360.0f, 120.0f);

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty || peaks.Length == 0)
                return;

            UISkin skin = list.Skin;
            float radius = UICorners.Concentric(skin.PopupRadius, 12.0f);
            list.RoundRect(Bounds, radius, skin.PanelColor with { W = 0.5f });
            list.RoundOutline(Bounds, radius, 1.0f, skin.BorderColor with { W = skin.BorderColor.W * 0.7f });

            UIRect inner = Bounds.Shrink(new UIEdges(12.0f, 10.0f));
            if (inner.IsEmpty)
                return;

            float centerY = inner.Center.Y;
            list.Rect(new UIRect(new Vector2(inner.Min.X, centerY - 0.5f), new Vector2(inner.Max.X, centerY + 0.5f)),
                skin.BorderColor with { W = skin.BorderColor.W * 0.6f });

            int count = peaks.Length;
            float slotWidth = inner.Width / count;
            float barWidth = MathF.Max(2.0f, slotWidth * 0.64f);
            float maxHalf = inner.Height * 0.46f;
            Vector4 playedColor = skin.AccentColor;
            Vector4 idleColor = skin.DimTextColor with { W = 0.75f };

            for (int i = 0; i < count; i++)
            {
                float frac = (i + 0.5f) / count;
                float half = MathF.Max(2.0f, peaks[i] * maxHalf);
                float x = inner.Min.X + i * slotWidth + (slotWidth - barWidth) * 0.5f;
                var bar = new UIRect(new Vector2(x, centerY - half), new Vector2(x + barWidth, centerY + half));
                Vector4 color = Playing && frac <= Progress ? playedColor : idleColor;
                list.RoundRect(bar, barWidth * 0.5f, color);
            }
        }
    }

    /// <summary>Multi-size pangram specimen view rendered using a temporary <see cref="UIFont"/>.</summary>
    private sealed class FontSpecimenView : UIComponent
    {
        private const string PANGRAM = "The quick brown fox jumps over 0123456789";
        private static readonly float[] Sizes = [13.0f, 20.0f, 30.0f];

        public UIFont? Font { get; set; }

        protected override Vector2 Measure(UISkin skin) => new(480.0f, 220.0f);

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty || Font is not { IsLoaded: true } previewFont)
                return;

            UISkin skin = list.Skin;
            UIRect area = Bounds.Shrink(Padding);
            if (area.IsEmpty)
                return;

            list.PushClip(area);
            float y = area.Max.Y;
            float baseHeight = MathF.Max(1.0f, previewFont.LineHeight);

            foreach (float pt in Sizes)
            {
                string caption = $"{(int)pt} pt";
                float captionScale = 0.13f;
                list.Text(caption, new Vector2(area.Min.X, y), captionScale, skin.DimTextColor, markup: false);
                y -= skin.Font.LineHeight * captionScale + 3.0f;

                float sampleScale = pt / baseHeight;
                list.PushFont(previewFont);
                list.Text(PANGRAM, new Vector2(area.Min.X, y), sampleScale, skin.TextColor, markup: false);
                list.PopFont();
                y -= pt + 14.0f;
            }

            list.PopClip();
        }
    }
}
