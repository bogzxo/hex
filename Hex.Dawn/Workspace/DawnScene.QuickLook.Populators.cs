using System.Buffers.Binary;
using System.Globalization;
using System.Numerics;
using System.Text;
using System.Text.RegularExpressions;

using Horizon.Audio;
using Horizon.Graphics;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Quick Look preview body populators and bounded file/audio/font/binary readers.
internal sealed partial class DawnScene
{
    private static readonly Regex LayoutDesignRegex = new(
        @"design\s*[:=]\s*vec\s*\(\s*([0-9]+(?:\.[0-9]+)?)\s*,\s*([0-9]+(?:\.[0-9]+)?)\s*\)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private static readonly Regex LayoutComponentRegex = new(
        @"\bcompositor\s*\.\s*([a-z_][a-z0-9_]*)\s*\(",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private Vector2 PopulateQuickLookInspector(string path, QuickLookKind kind)
    {
        if (quickLookBody is null || quickLookTitle is null || quickLookSubtitle is null
            || quickLookBadge is null || quickLookOpenButton is null)
            return new Vector2(640.0f, 440.0f);

        ClearQuickLookBody();

        string fileName = Path.GetFileName(path.TrimEnd('/', '\\'));
        if (fileName.Length == 0)
            fileName = path;
        string icon = kind == QuickLookKind.Folder ? "folder" : HexExplorer.FileIcon(path);
        quickLookIconRaw = icon;
        quickLookFileNameRaw = fileName;
        quickLookSubtitleRaw = string.Empty;
        quickLookBadgeRaw = string.Empty;
        quickLookTitle.Text = $"$({icon}) {UIRichText.Literal(fileName)}";
        quickLookBadge.Visible = false;
        quickLookBadge.Text = string.Empty;

        quickLookOpenButton.Visible = kind != QuickLookKind.Folder;
        quickLookOpenButton.Label = kind == QuickLookKind.Layout
            ? QuickLookText("quick_look.open_in_designer", string.Empty, "Open in Designer")
            : QuickLookText("quick_look.open", "explorer_files.open", "Open");

        if (quickLookMarkdownToggle is not null)
            quickLookMarkdownToggle.Visible = kind == QuickLookKind.Markdown;

        if (quickLookSplitButton is not null)
            quickLookSplitButton.Visible = kind is QuickLookKind.Text or QuickLookKind.Markdown or QuickLookKind.Layout;

        if (quickLookTagDots is not null)
        {
            HexFinderTag tags = GetFinderTags(path);
            quickLookTagDots.Tags = tags;
            quickLookTagDots.Modified = false;
            quickLookTagDots.Visible = tags != HexFinderTag.None;
        }

        Vector2 desiredSize = kind switch
        {
            QuickLookKind.Text => PopulateTextQuickLook(path),
            QuickLookKind.Markdown => PopulateMarkdownQuickLook(path),
            QuickLookKind.Layout => PopulateLayoutQuickLook(path),
            QuickLookKind.Image => PopulateImageQuickLook(path),
            QuickLookKind.Audio => PopulateAudioQuickLook(path),
            QuickLookKind.Font => PopulateFontQuickLook(path),
            QuickLookKind.Folder => PopulateFolderQuickLook(path),
            _ => PopulateBinaryQuickLook(path)
        };

        quickLookHeaderFittedWidth = -1.0f;
        FitQuickLookHeader(desiredSize.X);
        return desiredSize;
    }

    private Vector2 PopulateTextQuickLook(string path)
    {
        var (text, lines, fileBytes, truncated) = ReadBoundedText(path, QUICK_LOOK_MAX_BYTES, QUICK_LOOK_MAX_LINES);
        string lineNote = truncated ? $"{lines}+ lines (truncated)" : $"{lines} {(lines == 1 ? "line" : "lines")}";
        quickLookSubtitleRaw = $"Text · {FormatByteSize(fileBytes)} · {lineNote}";

        quickLookCode = quickLookBody!.Add(MakeQuickLookCodeEditor(path, text));
        return ClampQuickLookSize(new Vector2(680.0f, 460.0f));
    }

    private Vector2 PopulateMarkdownQuickLook(string path)
    {
        var (text, lines, fileBytes, truncated) = ReadBoundedText(path, QUICK_LOOK_MAX_BYTES, QUICK_LOOK_MAX_LINES);
        string lineNote = truncated ? $"{lines}+ lines (truncated)" : $"{lines} {(lines == 1 ? "line" : "lines")}";
        quickLookSubtitleRaw = $"Markdown · {FormatByteSize(fileBytes)} · {lineNote}";

        quickLookMarkdownText = text;
        quickLookMarkdownSource = false;
        WarmMarkdownGrammarOnce();
        RenderMarkdownQuickLookBody(path);
        return ClampQuickLookSize(new Vector2(700.0f, 480.0f));
    }

    private void RenderMarkdownQuickLookBody(string path)
    {
        if (quickLookBody is null)
            return;

        ClearQuickLookBody();
        quickLookHeaderFittedWidth = -1.0f;

        if (quickLookMarkdownToggle is not null)
        {
            quickLookMarkdownToggle.Label = quickLookMarkdownSource
                ? QuickLookText("quick_look.rendered", string.Empty, "Rendered")
                : QuickLookText("quick_look.source", "keys_table.source", "Source");
            quickLookMarkdownToggle.Icon = quickLookMarkdownSource ? "open-preview" : "code";
        }

        if (quickLookMarkdownSource)
        {
            quickLookCode = quickLookBody.Add(MakeQuickLookCodeEditor(path, quickLookMarkdownText));
            return;
        }

        quickLookMarkdownScroll = quickLookBody.Add(new ScrollPanel
        {
            Fill = UIFill.Both,
            Color = Vector4.Zero,
            Padding = new UIEdges(16.0f, 12.0f)
        });

        quickLookMarkdownContent = quickLookMarkdownScroll.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Anchor = Origin.TopLeft,
            Pivot = Origin.TopLeft,
            Spacing = 6.0f
        });

        EnsureNotebookPicturesHook();
        WriteMarkdown(quickLookMarkdownContent, quickLookMarkdownText, "markdown", pictures: null, tools: false);
        quickLookMarkdownFittedWidth = -1.0f;
    }

    private Vector2 PopulateLayoutQuickLook(string path)
    {
        var (text, lines, fileBytes, truncated) = ReadBoundedText(path, QUICK_LOOK_MAX_BYTES, QUICK_LOOK_MAX_LINES);
        string summary = SummarizeLayoutSource(text);
        string lineNote = truncated ? $"{lines}+ lines" : $"{lines} {(lines == 1 ? "line" : "lines")}";
        quickLookSubtitleRaw = $"HIDL Layout · {FormatByteSize(fileBytes)} · {lineNote}";

        if (summary.Length > 0)
            quickLookBadgeRaw = summary;

        quickLookCode = quickLookBody!.Add(MakeQuickLookCodeEditor(path, text));
        return ClampQuickLookSize(new Vector2(700.0f, 480.0f));
    }

    private Vector2 PopulateImageQuickLook(string path)
    {
        long bytes = SafeFileLength(path);

        if (HexHdrInspector.IsHdrExtension(path))
        {
            if (HexHdrInspector.TryLoadFile(path, out HdrImageBuffer hdr, out string? error))
            {
                quickLookSubtitleRaw = $"{hdr.FormatLabel} · {hdr.Width} × {hdr.Height} px · {FormatByteSize(bytes)}";
                quickLookBadgeRaw = $"HDR · Peak {hdr.PeakFactor:0.0}× · {HexHdrInspector.GamutLabel(hdr.Gamut)}";

                quickLookPictureView = quickLookBody!.Add(new HexPictureView
                {
                    Fill = UIFill.Both,
                    Padding = new UIEdges(16.0f),
                    OnClose = CloseQuickLook
                });
                quickLookPictureView.Inspector.DisplayHeadroom = MathF.Max(1.0f, EffectiveHdrHeadroom);
                quickLookPictureView.Inspector.SdrWhiteNits = hdrSdrWhiteNits;
                quickLookPictureView.LoadHdrBuffer(hdr);
                quickLookPictureView.Fit();

                float aspect = hdr.Height > 0 ? (float)hdr.Width / hdr.Height : 1.0f;
                float bodyHeight = Math.Clamp(360.0f / MathF.Sqrt(Math.Clamp(aspect, 0.35f, 2.8f)), 240.0f, 440.0f);
                float bodyWidth = Math.Clamp(bodyHeight * aspect, 360.0f, 680.0f);
                return ClampQuickLookSize(new Vector2(bodyWidth + QUICK_LOOK_CARD_PADDING * 2.0f + 24.0f,
                    bodyHeight + QUICK_LOOK_HEADER_HEIGHT + QUICK_LOOK_CARD_PADDING * 2.0f + 26.0f));
            }

            quickLookSubtitleRaw = $"HDR Image · {FormatByteSize(bytes)}";
            quickLookFallbackLabel = quickLookBody!.Add(new Label
            {
                Text = $"HDR preview unavailable ({error ?? "decode error"}).",
                Dim = true,
                Align = Origin.Center,
                Fill = UIFill.Both,
                TextScale = 0.15f
            });
            return ClampQuickLookSize(new Vector2(460.0f, 240.0f));
        }

        if (Engine.WindowManager?.Graphics is not null)
        {
            Texture loaded = Texture.Load(path, smooth: false);
            if (loaded.IsValid)
            {
                if (loaded.Width > SMOOTH_FROM || loaded.Height > SMOOTH_FROM)
                {
                    Texture smooth = Texture.Load(path, smooth: true);
                    if (smooth.IsValid)
                    {
                        QueueQuickLookTextureDispose(loaded);
                        loaded = smooth;
                    }
                }

                quickLookTexture = loaded;
                quickLookSubtitleRaw = $"Image · {loaded.Width} × {loaded.Height} px · {FormatByteSize(bytes)}";

                quickLookPictureView = quickLookBody!.Add(new HexPictureView
                {
                    Fill = UIFill.Both,
                    Padding = new UIEdges(16.0f),
                    Picture = loaded,
                    OnClose = CloseQuickLook
                });
                quickLookPictureView.Fit();

                float aspect = loaded.Height > 0 ? (float)loaded.Width / loaded.Height : 1.0f;
                float bodyHeight = Math.Clamp(360.0f / MathF.Sqrt(Math.Clamp(aspect, 0.35f, 2.8f)), 240.0f, 440.0f);
                float bodyWidth = Math.Clamp(bodyHeight * aspect, 360.0f, 680.0f);
                return ClampQuickLookSize(new Vector2(bodyWidth + QUICK_LOOK_CARD_PADDING * 2.0f + 24.0f,
                    bodyHeight + QUICK_LOOK_HEADER_HEIGHT + QUICK_LOOK_CARD_PADDING * 2.0f + 26.0f));
            }
        }

        quickLookSubtitleRaw = $"Image · {FormatByteSize(bytes)}";
        quickLookFallbackLabel = quickLookBody!.Add(new Label
        {
            Text = $"Preview unavailable for {Path.GetExtension(path).ToUpperInvariant()} ({FormatByteSize(bytes)}).",
            Dim = true,
            Align = Origin.Center,
            Fill = UIFill.Both,
            TextScale = 0.15f
        });
        return ClampQuickLookSize(new Vector2(460.0f, 240.0f));
    }

    private Vector2 PopulateAudioQuickLook(string path)
    {
        long bytes = SafeFileLength(path);
        var (peaks, sampleRate, channels, duration, sound, error) = ReadAudioPreview(path);
        quickLookSound = sound;
        quickLookAudioDuration = duration;
        quickLookAudioElapsed = 0.0f;

        string durationText = duration > 0.0f ? $"{duration:0.00}s" : "unknown length";
        string formatInfo = sampleRate > 0 ? $"{sampleRate} Hz · {(channels == 1 ? "Mono" : $"{channels} ch")}" : Path.GetExtension(path).ToUpperInvariant();
        quickLookSubtitleRaw = $"Audio · {formatInfo} · {durationText} · {FormatByteSize(bytes)}";

        var stack = quickLookBody!.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Fill = UIFill.Both,
            Stretch = true,
            Padding = new UIEdges(16.0f),
            Spacing = 12.0f
        });

        quickLookWaveform = stack.Add(new WaveformStrip(peaks)
        {
            Fill = UIFill.Horizontal,
            Size = new Vector2(0.0f, 130.0f)
        });

        var controls = stack.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Anchor = Origin.Left,
            Spacing = 12.0f
        });

        bool canPlay = Engine.Audio is { IsOpen: true } && error is null && (sound is not null || path.EndsWith(".ogg", StringComparison.OrdinalIgnoreCase));
        quickLookPlayButton = controls.Add(new Button("Play")
        {
            Icon = "play",
            Primary = canPlay,
            Tone = UITone.Success,
            Tinted = canPlay,
            Enabled = canPlay,
            LabelScale = 0.145f,
            Padding = new UIEdges(14.0f, 6.0f),
            OnPressed = ToggleQuickLookAudioPlayback
        });

        string statusText = error is not null
            ? $"Metadata only ({error})"
            : Engine.Audio is not { IsOpen: true }
                ? "Audio output unavailable — showing waveform and metadata"
                : $"{formatInfo} · {durationText}";

        quickLookAudioStatus = controls.Add(new Label(statusText)
        {
            Dim = true,
            Anchor = Origin.Left,
            Align = Origin.Left,
            TextScale = 0.135f
        });

        return ClampQuickLookSize(new Vector2(560.0f, 290.0f));
    }

    private Vector2 PopulateFontQuickLook(string path)
    {
        long bytes = SafeFileLength(path);
        quickLookSubtitleRaw = $"Font · {Path.GetExtension(path).TrimStart('.').ToUpperInvariant()} · {FormatByteSize(bytes)}";

        UIFont? loaded = null;
        if (Engine.WindowManager?.Graphics is not null)
        {
            try
            {
                string dir = Path.GetDirectoryName(path) ?? string.Empty;
                string name = Path.GetFileName(path);
                var candidate = new UIFont(dir, name, emSize: 72);
                if (candidate.IsLoaded)
                    loaded = candidate;
                else
                    QueueQuickLookTextureDispose(candidate.Field.Texture);
            }
            catch
            {
                loaded = null;
            }
        }

        quickLookFont = loaded;
        if (loaded is not null)
        {
            quickLookFontView = quickLookBody!.Add(new FontSpecimenView
            {
                Fill = UIFill.Both,
                Padding = new UIEdges(18.0f, 14.0f),
                Font = loaded
            });
            return ClampQuickLookSize(new Vector2(640.0f, 340.0f));
        }

        quickLookFallbackLabel = quickLookBody!.Add(new Label
        {
            Text = $"The quick brown fox jumps over 0123456789\n\nFont rasterization unavailable ({FormatByteSize(bytes)}).",
            Dim = true,
            Wrap = true,
            Align = Origin.Center,
            Fill = UIFill.Both,
            TextScale = 0.15f
        });
        return ClampQuickLookSize(new Vector2(540.0f, 250.0f));
    }

    private Vector2 PopulateFolderQuickLook(string path)
    {
        var sb = new StringBuilder();
        int folders = 0, files = 0, shown = 0;
        bool capped = false;

        try
        {
            foreach (string entry in Directory.EnumerateFileSystemEntries(path))
            {
                bool isDir = Directory.Exists(entry);
                if (isDir) folders++;
                else files++;

                if (shown < QUICK_LOOK_FOLDER_SAMPLE)
                {
                    string name = Path.GetFileName(entry);
                    if (isDir)
                        sb.Append("[dir]  ").Append(name).AppendLine("/");
                    else
                        sb.Append("       ").Append(name).Append("  (").Append(FormatByteSize(SafeFileLength(entry))).AppendLine(")");
                    shown++;
                }

                if (folders + files >= 1000)
                {
                    capped = true;
                    break;
                }
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            sb.Append("Cannot read folder: ").Append(e.Message);
        }

        int total = folders + files;
        string countText = capped ? "1000+ items" : $"{total} {(total == 1 ? "item" : "items")}";
        quickLookSubtitleRaw = $"Folder · {countText} ({folders} folders, {files} files)";

        if (total == 0 && sb.Length == 0)
            sb.Append("(empty folder)");
        else if (total > shown)
            sb.Append($"... and {total - shown}{(capped ? "+" : "")} more");

        quickLookCode = quickLookBody!.Add(MakeQuickLookCodeEditor(path, sb.ToString(), lineNumbers: false, highlight: false));
        return ClampQuickLookSize(new Vector2(560.0f, 360.0f));
    }

    private Vector2 PopulateBinaryQuickLook(string path)
    {
        long bytes = SafeFileLength(path);
        string dump = ReadHexDump(path, QUICK_LOOK_HEX_ROWS);
        quickLookSubtitleRaw = $"Binary · {FormatByteSize(bytes)} · First {Math.Min(bytes, QUICK_LOOK_HEX_ROWS * 16)} bytes";

        quickLookCode = quickLookBody!.Add(MakeQuickLookCodeEditor(path, dump, lineNumbers: false, highlight: false));
        return ClampQuickLookSize(new Vector2(640.0f, 290.0f));
    }

    private CodeEditor MakeQuickLookCodeEditor(string path, string text, bool lineNumbers = true, bool highlight = true)
    {
        UISkin? skin = compositor.Skin;
        var editor = new CodeEditor
        {
            Fill = UIFill.Both,
            ReadOnly = true,
            CheckSyntax = false,
            LineNumbers = lineNumbers,
            Minimap = false,
            StickyScroll = false,
            WordWrap = false,
            TabMovesFocus = true,
            TextScale = CODE_TEXT,
            Font = codeEditing.codeFont,
            Highlighter = highlight ? CodeLanguages.ForFile(path) : null,
            Color = Glassy ? Vector4.Zero : (skin?.FieldColor ?? new Vector4(0.08f, 0.09f, 0.12f, 1.0f)) with { W = 1.0f }
        };
        editor.Text = text;
        return editor;
    }

    private void ClearQuickLookBody()
    {
        if (quickLookBody is null)
            return;

        for (int i = quickLookBody.Children.Count - 1; i >= 0; i--)
            quickLookBody.Remove(quickLookBody.Children[i]);

        quickLookCode = null;
        quickLookMarkdownScroll = null;
        quickLookMarkdownContent = null;
        quickLookMarkdownFittedWidth = -1.0f;
        quickLookPictureView = null;
        quickLookWaveform = null;
        quickLookPlayButton = null;
        quickLookAudioStatus = null;
        quickLookFontView = null;
        quickLookFallbackLabel = null;
    }

    private static bool SniffLooksBinary(string path)
    {
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            Span<byte> buffer = stackalloc byte[512];
            int read = stream.Read(buffer);
            return buffer[..read].Contains((byte)0);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return true;
        }
    }

    private static (string Text, int Lines, long FileBytes, bool Truncated) ReadBoundedText(string path, int maxBytes, int maxLines)
    {
        long fileBytes = SafeFileLength(path);
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            int toRead = (int)Math.Min(fileBytes, maxBytes);
            byte[] raw = new byte[toRead];
            int read = stream.ReadAtLeast(raw, toRead, throwOnEndOfStream: false);
            bool truncated = fileBytes > read;

            string decoded = Encoding.UTF8.GetString(raw, 0, read).Replace("\r\n", "\n");
            var sb = new StringBuilder(decoded.Length);
            int lineCount = 0;
            int start = 0;
            while (start <= decoded.Length)
            {
                int nl = decoded.IndexOf('\n', start);
                int end = nl < 0 ? decoded.Length : nl;
                if (lineCount > 0)
                    sb.Append('\n');
                sb.Append(decoded, start, end - start);
                lineCount++;

                if (nl < 0)
                    break;
                if (lineCount >= maxLines)
                {
                    truncated = true;
                    break;
                }
                start = nl + 1;
            }

            return (sb.ToString(), lineCount, fileBytes, truncated);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return ($"Unable to read file: {e.Message}", 1, fileBytes, false);
        }
    }

    private static string SummarizeLayoutSource(string source)
    {
        var parts = new List<string>(2);
        Match design = LayoutDesignRegex.Match(source);
        if (design.Success)
            parts.Add($"Design {design.Groups[1].Value}×{design.Groups[2].Value}");

        var counts = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        int total = 0;
        foreach (Match match in LayoutComponentRegex.Matches(source))
        {
            string kind = match.Groups[1].Value;
            if (kind.Equals("design", StringComparison.OrdinalIgnoreCase)
                || kind.Equals("fit", StringComparison.OrdinalIgnoreCase)
                || kind.Equals("hidden_layers", StringComparison.OrdinalIgnoreCase))
                continue;

            counts[kind] = counts.GetValueOrDefault(kind) + 1;
            total++;
        }

        if (total > 0)
        {
            var top = counts.OrderByDescending(pair => pair.Value).Take(3).Select(pair => $"{pair.Key}×{pair.Value}");
            parts.Add($"{total} components ({string.Join(", ", top)})");
        }

        return string.Join(" · ", parts);
    }

    private static (float[] Peaks, int SampleRate, int Channels, float Duration, Sound? Sound, string? Error) ReadAudioPreview(string path)
    {
        var peaks = new float[QUICK_LOOK_WAVEFORM_BARS];
        long length = SafeFileLength(path);

        try
        {
            if (path.EndsWith(".wav", StringComparison.OrdinalIgnoreCase))
            {
                if (length <= QUICK_LOOK_MAX_AUDIO_BYTES)
                {
                    byte[] bytes = File.ReadAllBytes(path);
                    Sound sound = WaveFile.Read(bytes, path);
                    ExtractPeaksFromSound(sound, peaks);
                    return (peaks, sound.SampleRate, 2, sound.Duration, sound, null);
                }

                // Bounded header + peak scan for large WAV files (> 4 MB).
                using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                var (rate, channels, bits, dataOffset, dataLength) = ReadWavHeader(stream);
                float duration = rate > 0 && channels > 0 && bits > 0
                    ? (float)dataLength / (rate * channels * (bits / 8))
                    : 0.0f;
                ScanWavPeaks(stream, dataOffset, dataLength, bits, peaks);
                return (peaks, rate, channels, duration, null, "file > 4 MB");
            }

            if (path.EndsWith(".ogg", StringComparison.OrdinalIgnoreCase))
            {
                using var ogg = new OggStream(path);
                int rate = ogg.SampleRate;
                float[] chunk = new float[4096 * 2];
                var bucketPeaks = new List<float>(256);
                long totalFrames = 0;
                const long maxScanFrames = 48000L * 120L;

                int got;
                while (totalFrames < maxScanFrames && (got = ogg.Read(chunk)) > 0)
                {
                    float maxAmp = 0.0f;
                    int samples = got * 2;
                    for (int i = 0; i < samples; i++)
                    {
                        float a = MathF.Abs(chunk[i]);
                        if (a > maxAmp) maxAmp = a;
                    }
                    bucketPeaks.Add(Math.Clamp(maxAmp, 0.0f, 1.0f));
                    totalFrames += got;
                }

                ResamplePeaks(bucketPeaks, peaks);
                float duration = rate > 0 ? (float)totalFrames / rate : 0.0f;
                Sound? sound = length <= QUICK_LOOK_MAX_AUDIO_BYTES ? Sound.Load(path) : null;
                return (peaks, rate, 2, duration, sound, null);
            }
        }
        catch (Exception e)
        {
            return (peaks, 0, 0, 0.0f, null, e.Message);
        }

        return (peaks, 0, 0, 0.0f, null, "unsupported format");
    }

    private static void ExtractPeaksFromSound(Sound sound, float[] peaks)
    {
        short[] samples = sound.Samples;
        if (samples.Length == 0)
            return;

        int bars = peaks.Length;
        int totalFrames = sound.Frames;
        for (int b = 0; b < bars; b++)
        {
            int from = (int)((long)b * totalFrames / bars);
            int to = Math.Max(from + 1, (int)((long)(b + 1) * totalFrames / bars));
            int stride = Math.Max(1, (to - from) / 256);
            int maxSample = 0;
            for (int f = from; f < to && f < totalFrames; f += stride)
            {
                int l = Math.Abs((int)samples[f * 2]);
                int r = Math.Abs((int)samples[f * 2 + 1]);
                int m = l > r ? l : r;
                if (m > maxSample) maxSample = m;
            }
            peaks[b] = Math.Clamp(maxSample * Sound.SCALE, 0.04f, 1.0f);
        }
    }

    private static (int Rate, int Channels, int Bits, long DataOffset, long DataLength) ReadWavHeader(FileStream stream)
    {
        Span<byte> head = stackalloc byte[12];
        if (stream.Read(head) < 12)
            return (0, 0, 0, 0, 0);

        int rate = 0, channels = 0, bits = 0;
        long dataOffset = 0, dataLength = 0;
        Span<byte> chunkHead = stackalloc byte[8];
        Span<byte> fmt = stackalloc byte[16];

        while (stream.Position + 8 <= stream.Length)
        {
            if (stream.Read(chunkHead) < 8)
                break;

            uint size = BinaryPrimitives.ReadUInt32LittleEndian(chunkHead[4..]);
            long chunkStart = stream.Position;
            if (chunkHead[0] == 'f' && chunkHead[1] == 'm' && chunkHead[2] == 't' && chunkHead[3] == ' ' && size >= 16)
            {
                if (stream.Read(fmt) == 16)
                {
                    channels = BinaryPrimitives.ReadUInt16LittleEndian(fmt[2..]);
                    rate = BinaryPrimitives.ReadInt32LittleEndian(fmt[4..]);
                    bits = BinaryPrimitives.ReadUInt16LittleEndian(fmt[14..]);
                }
            }
            else if (chunkHead[0] == 'd' && chunkHead[1] == 'a' && chunkHead[2] == 't' && chunkHead[3] == 'a')
            {
                dataOffset = chunkStart;
                dataLength = Math.Min(size, stream.Length - chunkStart);
                break;
            }

            long next = chunkStart + size + (size & 1);
            if (next <= stream.Position || next > stream.Length)
                break;
            stream.Position = next;
        }

        return (rate, channels, bits, dataOffset, dataLength);
    }

    private static void ScanWavPeaks(FileStream stream, long dataOffset, long dataLength, int bits, float[] peaks)
    {
        if (dataOffset <= 0 || dataLength <= 0 || bits is not (8 or 16))
            return;

        Span<byte> probe = stackalloc byte[512];
        int bars = peaks.Length;
        for (int b = 0; b < bars; b++)
        {
            long pos = dataOffset + (long)((double)b / bars * dataLength);
            stream.Position = Math.Clamp(pos, dataOffset, dataOffset + dataLength - 1);
            int read = stream.Read(probe);
            float maxAmp = 0.04f;
            if (bits == 16)
            {
                for (int i = 0; i + 1 < read; i += 2)
                {
                    short s = BinaryPrimitives.ReadInt16LittleEndian(probe[i..]);
                    float a = MathF.Abs(s == short.MinValue ? 1.0f : s * Sound.SCALE);
                    if (a > maxAmp) maxAmp = a;
                }
            }
            else
            {
                for (int i = 0; i < read; i++)
                {
                    float a = MathF.Abs((probe[i] - 128) / 128.0f);
                    if (a > maxAmp) maxAmp = a;
                }
            }
            peaks[b] = Math.Clamp(maxAmp, 0.04f, 1.0f);
        }
    }

    private static void ResamplePeaks(List<float> source, float[] destination)
    {
        if (source.Count == 0)
            return;

        int bars = destination.Length;
        for (int b = 0; b < bars; b++)
        {
            int from = (int)((long)b * source.Count / bars);
            int to = Math.Max(from + 1, (int)((long)(b + 1) * source.Count / bars));
            float peak = 0.04f;
            for (int i = from; i < to && i < source.Count; i++)
            {
                if (source[i] > peak)
                    peak = source[i];
            }
            destination[b] = Math.Clamp(peak, 0.04f, 1.0f);
        }
    }

    private static string ReadHexDump(string path, int rows)
    {
        int maxBytes = rows * 16;
        Span<byte> buffer = stackalloc byte[maxBytes];
        int read;
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            read = stream.Read(buffer);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return $"Unable to read file: {e.Message}";
        }

        if (read == 0)
            return "(empty binary file)";

        var sb = new StringBuilder(rows * 78);
        for (int row = 0; row < rows && row * 16 < read; row++)
        {
            if (row > 0)
                sb.Append('\n');
            int offset = row * 16;
            sb.Append(offset.ToString("X8", CultureInfo.InvariantCulture)).Append(": ");

            for (int col = 0; col < 16; col++)
            {
                if (col == 8)
                    sb.Append(' ');
                if (offset + col < read)
                    sb.Append(buffer[offset + col].ToString("X2", CultureInfo.InvariantCulture)).Append(' ');
                else
                    sb.Append("   ");
            }

            sb.Append(" |");
            for (int col = 0; col < 16 && offset + col < read; col++)
            {
                byte value = buffer[offset + col];
                sb.Append(value is >= 32 and <= 126 ? (char)value : '.');
            }
            sb.Append('|');
        }

        return sb.ToString();
    }

    private static long SafeFileLength(string path)
    {
        try
        {
            return new FileInfo(path).Length;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return 0;
        }
    }

    private static string FormatByteSize(long bytes)
    {
        if (bytes < 1024)
            return $"{bytes} B";
        if (bytes < 1024 * 1024)
            return $"{bytes / 1024.0:0.0} KB";
        return $"{bytes / (1024.0 * 1024.0):0.00} MB";
    }
}
