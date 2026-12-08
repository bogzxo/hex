using System.Numerics;

using Horizon.Audio;
using Horizon.Graphics;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

/// <summary>Category of file or folder inspected by Finder-style Spacebar Quick Look.</summary>
internal enum QuickLookKind
{
    Text,
    Markdown,
    Layout,
    Image,
    Audio,
    Font,
    Binary,
    Folder
}

// Finder-style Spacebar Quick Look floating preview card for the explorer and command palette.
// Non-focus-stealing when opened from the explorer so Up/Down continue walking the tree and morph the card smoothly.
internal sealed partial class DawnScene
{
    private const int QUICK_LOOK_MAX_BYTES = 64 * 1024;
    private const int QUICK_LOOK_MAX_LINES = 300;
    private const int QUICK_LOOK_MAX_AUDIO_BYTES = 4 * 1024 * 1024;
    private const int QUICK_LOOK_WAVEFORM_BARS = 64;
    private const int QUICK_LOOK_HEX_ROWS = 8;
    private const int QUICK_LOOK_FOLDER_SAMPLE = 18;
    private const float QUICK_LOOK_CARD_PADDING = 12.0f;
    private const float QUICK_LOOK_HEADER_HEIGHT = 44.0f;

    private static readonly HashSet<string> QuickLookImageExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".png", ".jpg", ".jpeg", ".bmp", ".tga", ".gif", ".webp", ".hdr", ".exr", ".pic"
    };

    private static readonly HashSet<string> QuickLookAudioExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".wav", ".ogg"
    };

    private static readonly HashSet<string> QuickLookFontExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".ttf", ".ttc", ".otf"
    };

    private static readonly HashSet<string> QuickLookBinaryExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".exe", ".dll", ".pdb", ".obj", ".lib", ".so", ".dylib", ".a", ".o", ".bin", ".dat",
        ".zip", ".tar", ".gz", ".7z", ".rar", ".pdf", ".mp3", ".mp4", ".mov", ".avi",
        ".ico", ".icns", ".woff", ".woff2", ".class", ".jar", ".pyc", ".nupkg", ".wasm", ".spv"
    };

    private static readonly HashSet<string> QuickLookTextExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".cs", ".d", ".di", ".c", ".h", ".cpp", ".cc", ".cxx", ".hpp", ".hh", ".rs", ".go",
        ".py", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".json", ".xml", ".csproj",
        ".sln", ".slnx", ".props", ".targets", ".md", ".txt", ".yaml", ".yml", ".toml",
        ".ini", ".cfg", ".conf", ".sh", ".bash", ".zsh", ".ps1", ".bat", ".cmd", ".css",
        ".scss", ".html", ".htm", ".svg", ".sql", ".slang", ".hlsl", ".glsl", ".vert",
        ".frag", ".comp", ".jab", ".hex-workspace", ".gitignore", ".gitattributes",
        ".editorconfig", ".env", ".log", ".csv", ".tsv", ".cmake", ".ipynb", ".lua",
        ".rb", ".java", ".kt", ".swift", ".zig", ".nim", ".fnt", ".shader", ".proto"
    };

    private bool quickLookOpen;
    private bool quickLookClosing;
    private bool quickLookFromExplorer;
    private bool quickLookFromPalette;
    private bool quickLookWasPointerDown;
    private string? quickLookPath;
    private string? quickLookLastTreeTooltip;
    private UIRect? quickLookOriginRect;

    private QuickLookCardPanel? quickLookCard;
    private StackPanel? quickLookStack;
    private StackPanel? quickLookHeader;
    private Panel? quickLookHeaderTop;
    private StackPanel? quickLookTitleColumn;
    private StackPanel? quickLookMetaRow;
    private StackPanel? quickLookActionsRow;
    private Panel? quickLookBody;
    private Label? quickLookTitle;
    private Label? quickLookSubtitle;
    private Label? quickLookBadge;
    private TabCardDotsView? quickLookTagDots;
    private Button? quickLookMarkdownToggle;
    private Button? quickLookShareButton;
    private Button? quickLookSplitButton;
    private Button? quickLookOpenButton;
    private Button? quickLookCloseButton;
    private UIComponent? quickLookFocusBefore;
    private string quickLookIconRaw = string.Empty;
    private string quickLookFileNameRaw = string.Empty;
    private string quickLookSubtitleRaw = string.Empty;
    private string quickLookBadgeRaw = string.Empty;
    private float quickLookHeaderHeight = QUICK_LOOK_HEADER_HEIGHT;
    private float quickLookHeaderFittedWidth = -1.0f;

    private CodeEditor? quickLookCode;
    private ScrollPanel? quickLookMarkdownScroll;
    private StackPanel? quickLookMarkdownContent;
    private float quickLookMarkdownFittedWidth = -1.0f;
    private string quickLookMarkdownText = string.Empty;
    private bool quickLookMarkdownSource;
    private HexPictureView? quickLookPictureView;
    private WaveformStrip? quickLookWaveform;
    private Button? quickLookPlayButton;
    private Label? quickLookAudioStatus;
    private FontSpecimenView? quickLookFontView;
    private Label? quickLookFallbackLabel;

    private Texture? quickLookTexture;
    private UIFont? quickLookFont;
    private Sound? quickLookSound;
    private SoundHandle quickLookAudioHandle;
    private float quickLookAudioDuration;
    private float quickLookAudioElapsed;
    private bool quickLookAudioPlaying;

    private UISpring2D quickLookPosSpring = new(Vector2.Zero);
    private UISpring2D quickLookSizeSpring = new(new Vector2(640.0f, 440.0f));
    private UISpring quickLookOpacitySpring = new(0.0f);
    private UISpring quickLookScaleSpring = new(0.94f);
    private Vector2 quickLookTargetSize = new(640.0f, 440.0f);
    private Vector2 quickLookTargetPos = Vector2.Zero;

    /// <summary>Whether the Quick Look preview card is currently open.</summary>
    internal bool IsQuickLookOpen => quickLookOpen;

    /// <summary>Whether the Quick Look preview card is currently playing its spring exit animation.</summary>
    internal bool IsQuickLookClosing => quickLookClosing;

    /// <summary>Whether Markdown Quick Look is currently showing raw source instead of rendered Markdown.</summary>
    internal bool QuickLookMarkdownSource => quickLookMarkdownSource;

    /// <summary>Toggles between rendered Markdown and syntax-highlighted source inside Quick Look.</summary>
    internal void ToggleQuickLookMarkdownMode()
    {
        if (!quickLookOpen || quickLookPath is not { Length: > 0 } path || !IsMarkdownFile(path))
            return;

        quickLookMarkdownSource = !quickLookMarkdownSource;
        RenderMarkdownQuickLookBody(path);
        ApplyQuickLookMotion();
        Engine.WindowManager?.RequestSmooth();
    }

    private void BuildQuickLook()
    {
        commands.Add("View/editor", "Quick Look", () => ToggleQuickLook(), "Alt+Space", "eye", UIKeyUse.BoundWhileTyping).PaletteOnly = true;
        UIChooser.OnQuickLook = HandleChooserQuickLook;
    }

    /// <summary>Classifies a file or folder path into the inspector mode used by Quick Look.</summary>
    internal static QuickLookKind ClassifyQuickLook(string path)
    {
        if (string.IsNullOrWhiteSpace(path))
            return QuickLookKind.Binary;

        if (Directory.Exists(path) || path.EndsWith('/') || path.EndsWith('\\'))
            return QuickLookKind.Folder;

        string extension = Path.GetExtension(path);
        if (extension.Equals(".hor", StringComparison.OrdinalIgnoreCase))
            return QuickLookKind.Layout;
        if (IsMarkdownFile(path))
            return QuickLookKind.Markdown;
        if (QuickLookImageExtensions.Contains(extension))
            return QuickLookKind.Image;
        if (QuickLookAudioExtensions.Contains(extension))
            return QuickLookKind.Audio;
        if (QuickLookFontExtensions.Contains(extension))
            return QuickLookKind.Font;
        if (QuickLookBinaryExtensions.Contains(extension))
            return QuickLookKind.Binary;
        if (QuickLookTextExtensions.Contains(extension) || CodeLanguages.ForFile(path) is not null)
            return QuickLookKind.Text;

        if (File.Exists(path))
            return SniffLooksBinary(path) ? QuickLookKind.Binary : QuickLookKind.Text;

        if (extension.Length == 0)
            return QuickLookKind.Text;

        return QuickLookKind.Binary;
    }

    /// <summary>Opens, switches, or toggles off Quick Look for the given path or active selection.</summary>
    internal void ToggleQuickLook(string? explicitPath = null, UIRect? originRect = null)
    {
        string? target = explicitPath;
        bool fromExplorer = false;

        if (string.IsNullOrWhiteSpace(target))
        {
            if (Side == HexSide.Explorer && sideTree.Selected is { } selected && !solutionHeads.ContainsKey(selected)
                && selected.Tooltip is { Length: > 0 } treePath)
            {
                target = treePath;
                fromExplorer = true;
            }
            else if (document?.Path is { Length: > 0 } docPath)
            {
                target = docPath;
            }
        }
        else if (originRect is null && Side == HexSide.Explorer && sideTree.Selected is { } selected
            && !solutionHeads.ContainsKey(selected) && selected.Tooltip is { Length: > 0 } treePath
            && PlatformPaths.Same(treePath, target))
        {
            fromExplorer = true;
        }

        if (string.IsNullOrWhiteSpace(target) || (!File.Exists(target) && !Directory.Exists(target)))
        {
            if (quickLookOpen)
                CloseQuickLook();
            return;
        }

        if (OperatingSystem.IsMacOS() && !options.SelfTest && UsesSystemQuickLook(ClassifyQuickLook(target)) &&
            Horizon.Platform.PlatformMacServices.ToggleQuickLook(target))
        {
            CloseQuickLook();
            return;
        }

        if (quickLookOpen && quickLookPath is not null && PlatformPaths.Same(quickLookPath, target))
        {
            CloseQuickLook();
            return;
        }

        ShowQuickLook(target, originRect, fromExplorer, fromPalette: originRect is not null && textDialog is { IsOpen: true });
    }

    internal static bool UsesSystemQuickLook(QuickLookKind kind) => kind == QuickLookKind.Binary;

    /// <summary>Closes the Quick Look preview card and disposes temporary GPU and audio resources.</summary>
    internal void CloseQuickLook()
    {
        if (!quickLookOpen && !quickLookClosing)
            return;

        StopQuickLookAudio();
        ReleaseQuickLookResources();

        quickLookOpen = false;
        quickLookPath = null;
        quickLookLastTreeTooltip = null;
        quickLookFromExplorer = false;
        quickLookFromPalette = false;
        quickLookOriginRect = null;

        if (quickLookCard is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            DetachQuickLookCard();
            quickLookClosing = false;
            RestoreQuickLookFocus();
            return;
        }

        quickLookClosing = true;
        quickLookCard.Closing = true;
        quickLookCard.Enabled = false;
        RestoreQuickLookFocus();
        quickLookOpacitySpring.SetTarget(0.0f);
        quickLookScaleSpring.SetTarget(0.95f);
        Engine.WindowManager?.RequestSmooth();
    }

    private void RestoreQuickLookFocus()
    {
        UIComponent? restoreFocus = quickLookFocusBefore;
        quickLookFocusBefore = null;
        if (restoreFocus is { Module: not null, VisibleInHierarchy: true } && compositor.Focus != restoreFocus)
            restoreFocus.Focus();
    }

    private void UpdateQuickLook(float dt)
    {
        if (!quickLookOpen && !quickLookClosing)
            return;

        if (quickLookOpen)
        {
            // Let the Explorer consume Escape in its input pass so it keeps keyboard focus.
            bool explorerHandlesEscape = Side == HexSide.Explorer && compositor.Focus == sideTree && sideTree.Selected is not null;
            if (quickLookFromPalette && textDialog is not { IsOpen: true })
            {
                CloseQuickLook();
            }
            else if (!quickLookFromPalette && !explorerHandlesEscape
                && Engine.Input?.Keyboard is { } keyboard && keyboard.WasPressed(Key.Escape))
            {
                CloseQuickLook();
            }
        }

        if (quickLookOpen && quickLookFromExplorer && Side == HexSide.Explorer && sideTree.Edited is null)
        {
            UITreeItem? selected = sideTree.Selected;
            string? tooltip = selected is not null && !solutionHeads.ContainsKey(selected) ? selected.Tooltip : null;
            if (!ReferenceEquals(tooltip, quickLookLastTreeTooltip))
            {
                quickLookLastTreeTooltip = tooltip;
                if (tooltip is { Length: > 0 } && quickLookPath is not null
                    && !PlatformPaths.Same(tooltip, quickLookPath)
                    && (File.Exists(tooltip) || Directory.Exists(tooltip)))
                {
                    ShowQuickLook(tooltip, originRect: null, fromExplorer: true, fromPalette: false);
                }
            }
        }

        // Click outside dismisses Quick Look (while allowing explorer row clicks and active palette clicks).
        bool pointerDown = compositor.Pointer.Down;
        if (quickLookOpen && pointerDown && !quickLookWasPointerDown && quickLookCard is { Visible: true } card)
        {
            Vector2 pointerLocal = chrome.ToLocal(compositor.Pointer.Position);
            bool insideCard = card.Bounds.Contains(pointerLocal);
            bool insideExplorer = quickLookFromExplorer && sideTree.VisibleInHierarchy && sideTree.Bounds.Contains(pointerLocal);
            bool insidePalette = quickLookFromPalette && quickLookOriginRect is { IsEmpty: false } paletteBounds && paletteBounds.Contains(pointerLocal);
            if (!insideCard && !insideExplorer && !insidePalette)
                CloseQuickLook();
        }
        quickLookWasPointerDown = pointerDown;

        // Track audio preview progress while playing.
        bool audioMoving = false;
        if (quickLookOpen && quickLookAudioPlaying)
        {
            bool stillPlaying = !quickLookAudioHandle.IsNone && Engine.Audio is { } audio && audio.Mixer.IsPlaying(quickLookAudioHandle);
            if (stillPlaying)
            {
                quickLookAudioElapsed += dt;
                if (quickLookWaveform is not null && quickLookAudioDuration > 0.0f)
                    quickLookWaveform.Progress = Math.Clamp(quickLookAudioElapsed / quickLookAudioDuration, 0.0f, 1.0f);
                audioMoving = true;
            }
            else
            {
                quickLookAudioPlaying = false;
                quickLookAudioHandle = default;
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
        }

        if (quickLookCard is null)
        {
            quickLookClosing = false;
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (!animate)
        {
            quickLookPosSpring.Snap(quickLookTargetPos);
            quickLookSizeSpring.Snap(quickLookTargetSize);
            quickLookOpacitySpring.Snap(quickLookOpen ? 1.0f : 0.0f);
            quickLookScaleSpring.Snap(quickLookOpen ? 1.0f : 0.95f);
        }
        else
        {
            moving = quickLookPosSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            moving |= quickLookSizeSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            moving |= quickLookOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
            moving |= quickLookScaleSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
        }

        ApplyQuickLookMotion();

        if (quickLookClosing && !moving)
        {
            DetachQuickLookCard();
            quickLookClosing = false;
            return;
        }

        if (moving || audioMoving)
            Engine.WindowManager?.RequestSmooth();
    }

    private void HandleChooserQuickLook(UIChoice choice, UIRect cardBounds)
    {
        if (ResolveChoiceFilePath(choice) is { } resolved)
        {
            ToggleQuickLook(resolved, cardBounds);
            return;
        }

        if (quickLookOpen)
            CloseQuickLook();
    }

    private string? ResolveChoiceFilePath(UIChoice choice)
    {
        if (choice.Header)
            return null;

        if (choice.Id is { Length: > 0 } id && (File.Exists(id) || Directory.Exists(id)))
            return id;

        List<string> roots = WorkspaceRoots();
        if (choice.Id is { Length: > 0 })
        {
            foreach (string root in roots)
            {
                string direct = Path.Combine(root, choice.Id);
                if (File.Exists(direct) || Directory.Exists(direct))
                    return direct;

                string rootName = Path.GetFileName(root.TrimEnd('/', '\\'));
                if (rootName.Length > 0 && choice.Id.Length > rootName.Length + 1
                    && choice.Id.StartsWith(rootName, PlatformPaths.Comparison)
                    && choice.Id[rootName.Length] is '/' or '\\')
                {
                    string stripped = Path.Combine(root, choice.Id[(rootName.Length + 1)..]);
                    if (File.Exists(stripped) || Directory.Exists(stripped))
                        return stripped;
                }
            }
        }

        if (choice.Text.Length > 0)
        {
            string combined = choice.Detail.Length > 0 ? Path.Combine(choice.Detail, choice.Text) : choice.Text;
            if (File.Exists(combined) || Directory.Exists(combined))
                return combined;

            foreach (string root in roots)
            {
                string candidate = Path.Combine(root, combined);
                if (File.Exists(candidate) || Directory.Exists(candidate))
                    return candidate;
            }
        }

        return null;
    }

    private void ShowQuickLook(string path, UIRect? originRect, bool fromExplorer, bool fromPalette)
    {
        bool wasOpen = quickLookOpen;
        StopQuickLookAudio();
        ReleaseQuickLookResources();

        quickLookPath = path;
        quickLookOpen = true;
        quickLookClosing = false;
        quickLookFromExplorer = fromExplorer;
        quickLookFromPalette = fromPalette;
        quickLookOriginRect = originRect;
        quickLookLastTreeTooltip = fromExplorer ? sideTree.Selected?.Tooltip : null;
        quickLookWasPointerDown = compositor.Pointer.Down;

        EnsureQuickLookCard();
        DressQuickLookCard();

        QuickLookKind kind = ClassifyQuickLook(path);
        Vector2 desiredSize = PopulateQuickLookInspector(path, kind);
        Vector2 targetPos = ComputeQuickLookPosition(desiredSize, originRect, fromExplorer);

        quickLookTargetSize = desiredSize;
        quickLookTargetPos = targetPos;

        bool animate = compositor.AnimationSpeed > 0.0f && UIDrawList.Motion;
        if (!wasOpen)
            quickLookFocusBefore = compositor.Focus;

        if (!animate)
        {
            quickLookPosSpring.Snap(targetPos);
            quickLookSizeSpring.Snap(desiredSize);
            quickLookOpacitySpring.Snap(1.0f);
            quickLookScaleSpring.Snap(1.0f);
        }
        else if (!wasOpen)
        {
            Vector2 startPos = originRect is { IsEmpty: false } from
                ? from.Center - chrome.Frame.Center
                : targetPos + new Vector2(0.0f, -12.0f);
            quickLookPosSpring.Snap(startPos);
            quickLookPosSpring.SetTarget(targetPos);
            quickLookSizeSpring.Snap(desiredSize);
            quickLookOpacitySpring.Snap(0.0f);
            quickLookOpacitySpring.SetTarget(1.0f);
            quickLookScaleSpring.Snap(0.94f);
            quickLookScaleSpring.SetTarget(1.0f);
        }
        else
        {
            quickLookPosSpring.SetTarget(targetPos);
            quickLookSizeSpring.SetTarget(desiredSize);
            quickLookOpacitySpring.SetTarget(1.0f);
            quickLookScaleSpring.SetTarget(1.0f);
        }

        if (quickLookCard is not null)
        {
            quickLookCard.Closing = false;
            quickLookCard.Enabled = true;
            if (quickLookCard.Parent != chrome.Root)
                chrome.Root.Add(quickLookCard);
            quickLookCard.Visible = true;
        }

        ApplyQuickLookMotion();
        PlatformHaptics.Perform(HapticPattern.Generic);
        Engine.WindowManager?.RequestSmooth();
    }

    private void DetachQuickLookCard()
    {
        ClearQuickLookBody();
        if (quickLookCard is not null)
        {
            quickLookCard.Closing = false;
            quickLookCard.Enabled = true;
            quickLookCard.Visible = false;
            quickLookCard.Opacity = 1.0f;
            quickLookCard.VisualScale = Vector2.One;
            quickLookCard.Parent?.Remove(quickLookCard);
        }
    }

    private Vector2 ClampQuickLookSize(Vector2 desired)
    {
        float maxW = MathF.Max(340.0f, chrome.Frame.Width - 80.0f);
        float maxH = MathF.Max(220.0f, chrome.Frame.Height - 96.0f);
        return new Vector2(Math.Clamp(desired.X, 340.0f, MathF.Min(760.0f, maxW)),
            Math.Clamp(desired.Y, 200.0f, MathF.Min(580.0f, maxH)));
    }

    private Vector2 ComputeQuickLookPosition(Vector2 size, UIRect? originRect, bool fromExplorer)
    {
        UIRect frame = chrome.Frame;
        Vector2 center = frame.Center;
        float margin = 20.0f;
        float minX = frame.Min.X + margin + size.X * 0.5f;
        float maxX = frame.Max.X - margin - size.X * 0.5f;
        float minY = frame.Min.Y + margin + size.Y * 0.5f;
        float maxY = frame.Max.Y - margin - size.Y * 0.5f;

        Vector2 worldCenter = center;
        if (originRect is { IsEmpty: false } rect)
        {
            // Place beside the chooser card if space permits, otherwise neatly below it.
            float rightX = rect.Max.X + 16.0f + size.X * 0.5f;
            if (rightX <= maxX)
                worldCenter = new Vector2(rightX, Math.Clamp(rect.Max.Y - size.Y * 0.5f, minY, maxY));
            else
                worldCenter = new Vector2(center.X, Math.Clamp(rect.Min.Y - 14.0f - size.Y * 0.5f, minY, maxY));
        }
        else if (fromExplorer && left.VisibleInHierarchy && !left.Bounds.IsEmpty)
        {
            float besideLeft = left.Bounds.Max.X + 20.0f + size.X * 0.5f;
            worldCenter = new Vector2(Math.Clamp(besideLeft, minX, maxX), center.Y);
        }

        if (minX <= maxX)
            worldCenter.X = Math.Clamp(worldCenter.X, minX, maxX);
        if (minY <= maxY)
            worldCenter.Y = Math.Clamp(worldCenter.Y, minY, maxY);

        return worldCenter - center;
    }

    private void ApplyQuickLookMotion()
    {
        if (quickLookCard is null || quickLookHeader is null || quickLookBody is null)
            return;

        Vector2 size = quickLookSizeSpring.Value;
        quickLookCard.Size = size;
        quickLookCard.Position = quickLookPosSpring.Value;
        quickLookCard.Opacity = Math.Clamp(quickLookOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(quickLookScaleSpring.Value, 0.85f, 1.08f);
        quickLookCard.VisualScale = new Vector2(scale, scale);

        if (MathF.Abs(size.X - quickLookHeaderFittedWidth) > 0.5f)
            FitQuickLookHeader(size.X);

        quickLookHeader.Size = new Vector2(0.0f, quickLookHeaderHeight);
        float bodyHeight = MathF.Max(100.0f, size.Y - quickLookHeaderHeight - QUICK_LOOK_CARD_PADDING * 2.0f - 10.0f);
        quickLookBody.Size = new Vector2(0.0f, bodyHeight);

        if (quickLookMarkdownContent is not null)
        {
            float mdWidth = MathF.Max(200.0f, size.X - QUICK_LOOK_CARD_PADDING * 2.0f - 32.0f);
            if (MathF.Abs(mdWidth - quickLookMarkdownFittedWidth) > 0.5f)
            {
                quickLookMarkdownFittedWidth = mdWidth;
                FitWritten(quickLookMarkdownContent, mdWidth, zoom: 0.90f);
            }
        }
    }
}
