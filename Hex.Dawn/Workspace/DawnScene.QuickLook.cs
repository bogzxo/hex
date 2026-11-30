using System.Buffers.Binary;
using System.Globalization;
using System.Numerics;
using System.Text;
using System.Text.RegularExpressions;

using Hex.Shell;

using Horizon.Audio;
using Horizon.Graphics;
using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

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

    private static readonly Regex LayoutDesignRegex = new(
        @"design\s*[:=]\s*vec\s*\(\s*([0-9]+(?:\.[0-9]+)?)\s*,\s*([0-9]+(?:\.[0-9]+)?)\s*\)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private static readonly Regex LayoutComponentRegex = new(
        @"\bcompositor\s*\.\s*([a-z_][a-z0-9_]*)\s*\(",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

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
            LabelScale = 0.135f,
            Padding = new UIEdges(10.0f, 5.0f),
            Tooltip = "Share file",
            OnPressed = ShareQuickLookTarget
        });

        quickLookSplitButton = quickLookActionsRow.Add(new Button(QuickLookText("quick_look.open_in_split", string.Empty, "Open in Split"))
        {
            Icon = "split-horizontal",
            LabelScale = 0.135f,
            Padding = new UIEdges(10.0f, 5.0f),
            Tooltip = "Open beside active editor",
            Visible = false,
            OnPressed = OpenQuickLookInSplit
        });

        quickLookOpenButton = quickLookActionsRow.Add(new Button(QuickLookText("quick_look.open", "explorer_files.open", "Open"))
        {
            Primary = true,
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
        quickLookCard.Glass = glassy ? PopupGlass : null;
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
