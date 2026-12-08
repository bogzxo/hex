using System.Numerics;

using Hex.Shell;

using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Safari-style Tab Overview Exposé grid showing live floating Liquid Glass cards for every open document,
// complete with 10-line transparent syntax-highlighted previews, Finder Color Tag dots, live filtering,
// keyboard navigation, delete-to-close, and Alt+Space Quick Look integration.
internal sealed partial class DawnScene
{
    private const int TAB_OVERVIEW_Z = 48;
    private const int TAB_OVERVIEW_SNIPPET_LINES = 10;
    private const int TAB_OVERVIEW_SNIPPET_MAX_CHARS = 1200;
    private const float TAB_OVERVIEW_BAR_WIDTH = 560.0f;
    private const float TAB_OVERVIEW_BAR_HEIGHT = 44.0f;
    private const float TAB_OVERVIEW_BAR_MIN_TOP = 54.0f;
    private const float TAB_OVERVIEW_CARD_RADIUS = 14.0f;
    private const float TAB_OVERVIEW_CARD_GAP = 18.0f;
    private const float TAB_OVERVIEW_GRID_MARGIN = 28.0f;

    private bool tabOverviewOpen;
    private bool tabOverviewClosing;
    private UIComponent? tabOverviewFocusBefore;
    private string tabOverviewQuery = string.Empty;
    private int tabOverviewSelected;
    private int tabOverviewColumns = 2;
    private Vector2 tabOverviewLastFrameSize;
    private float tabOverviewLastTopHeight;

    private readonly List<HexDocument> tabOverviewUnique = [];
    private readonly List<HexDocument> tabOverviewFiltered = [];
    private readonly List<TabOverviewCardPanel> tabOverviewCards = [];
    private readonly List<TabOverviewImagePreview> tabOverviewPreviews = [];

    private UISpring tabOverviewScaleSpring = new(0.93f);
    private UISpring tabOverviewOpacitySpring = new(0.0f);

    private TabOverviewOverlay? tabOverviewOverlay;
    private Panel? tabOverviewTopBar;
    private TextBox? tabOverviewSearch;
    private Panel? tabOverviewCountBadge;
    private Label? tabOverviewCountLabel;
    private Button? tabOverviewNewButton;
    private ScrollPanel? tabOverviewScroll;
    private StackPanel? tabOverviewRows;

    /// <summary>Whether the Safari-style Tab Overview Exposé grid is currently open.</summary>
    internal bool IsTabOverviewOpen => tabOverviewOpen;

    /// <summary>Whether the Tab Overview overlay is currently playing its spring exit animation.</summary>
    internal bool IsTabOverviewClosing => tabOverviewClosing;

    /// <summary>Number of open document cards currently shown in Tab Overview, or 0 when closed.</summary>
    internal int TabOverviewCardCount => tabOverviewOpen ? tabOverviewFiltered.Count : 0;

    /// <summary>Current column count of the responsive Tab Overview grid.</summary>
    internal int TabOverviewColumns => tabOverviewColumns;

    /// <summary>Registers the Tab Overview command and Shift+Alt+O shortcut.</summary>
    private void BuildTabOverview()
    {
        MenuItem overview = commands.Add("View/editor", Said(HexWhatsChanged.TabOverviewCommand), ToggleTabOverview, "Shift+Alt+O", "editor-layout", UIKeyUse.BoundWhileTyping);
        releaseCommands.Add(HexWhatsChanged.TabOverviewCommand, overview);
        overview.PaletteOnly = true;
        overview.IsChecked = () => IsTabOverviewOpen;
    }

    /// <summary>Returns whether a tab matches the live Tab Overview filter query across its title and relative path.</summary>
    internal static bool MatchesTabOverviewFilter(string title, string? path, string query)
    {
        if (string.IsNullOrWhiteSpace(query))
            return true;

        ReadOnlySpan<char> trimmed = query.AsSpan().Trim();
        if (trimmed.Length == 0)
            return true;

        // Match every space-separated term against either title or path.
        int start = 0;
        while (start < trimmed.Length)
        {
            while (start < trimmed.Length && char.IsWhiteSpace(trimmed[start]))
                start++;
            if (start >= trimmed.Length)
                break;

            int end = start;
            while (end < trimmed.Length && !char.IsWhiteSpace(trimmed[end]))
                end++;

            ReadOnlySpan<char> token = trimmed[start..end];
            bool inTitle = title.AsSpan().Contains(token, StringComparison.OrdinalIgnoreCase);
            bool inPath = path is { Length: > 0 } && path.AsSpan().Contains(token, StringComparison.OrdinalIgnoreCase);
            if (!inTitle && !inPath)
                return false;

            start = end;
        }

        return true;
    }

    /// <summary>Computes a responsive 2-to-4 column count for the Tab Overview card grid.</summary>
    internal static int ComputeTabOverviewColumns(float availableWidth, int cardCount)
    {
        int maxCols = availableWidth >= 1220.0f ? 4 : availableWidth >= 820.0f ? 3 : 2;
        if (cardCount <= 2)
            return 2;
        return Math.Clamp(Math.Min(maxCols, cardCount), 2, 4);
    }

    /// <summary>Computes the top inset for the Tab Overview filter bar so it always clears the custom title bar.</summary>
    internal static float ComputeTabOverviewTopMargin(float titleBarHeight) =>
        MathF.Max(TAB_OVERVIEW_BAR_MIN_TOP, titleBarHeight + 16.0f);

    /// <summary>Normalizes a document path for case-aware deduplication across open tabs.</summary>
    internal static string NormalizeTabOverviewPath(string path)
    {
        try
        {
            return Path.GetFullPath(path);
        }
        catch (Exception)
        {
            return path;
        }
    }

    /// <summary>
    /// Returns deduplicated indices for a list of document paths, keeping one entry per unique normalized path
    /// (preferring <paramref name="preferredIndex"/> on duplicate paths) while preserving every unsaved document.
    /// </summary>
    internal static List<int> DeduplicateTabOverviewIndices(IReadOnlyList<string?> paths, int preferredIndex = -1)
    {
        var kept = new List<int>(paths.Count);
        var seenByPath = new Dictionary<string, int>(PlatformPaths.Comparer);

        for (int i = 0; i < paths.Count; i++)
        {
            string? path = paths[i];
            if (string.IsNullOrWhiteSpace(path))
            {
                kept.Add(i);
                continue;
            }

            string normalized = NormalizeTabOverviewPath(path);
            if (seenByPath.TryGetValue(normalized, out int existingSlot))
            {
                if (i == preferredIndex)
                    kept[existingSlot] = i;
                continue;
            }

            seenByPath[normalized] = kept.Count;
            kept.Add(i);
        }

        return kept;
    }

    /// <summary>Opens or closes the Tab Overview Exposé grid.</summary>
    internal void ToggleTabOverview()
    {
        if (tabOverviewOpen)
            CloseTabOverview();
        else
            ShowTabOverview();
    }

    /// <summary>Opens the Safari-style Tab Overview grid over the window.</summary>
    internal void ShowTabOverview()
    {
        if (tabOverviewOpen)
            return;

        if (quickLookOpen)
            CloseQuickLook();
        if (timeMachineOpen)
            CloseTimeMachine();
        if (textDialog is { IsOpen: true })
            textDialog.Close();

        tabOverviewFocusBefore = compositor.Focus;
        tabOverviewOpen = true;
        tabOverviewClosing = false;
        tabOverviewQuery = string.Empty;

        EnsureTabOverviewOverlay();
        DressTabOverview();

        if (tabOverviewSearch is not null)
            tabOverviewSearch.Text = string.Empty;

        tabOverviewSelected = 0;
        RebuildTabOverviewGrid();
        int activeFiltered = tabOverviewFiltered.IndexOf(document);
        if (activeFiltered >= 0)
        {
            tabOverviewSelected = activeFiltered;
            DressTabOverview();
        }

        if (tabOverviewOverlay is not null)
        {
            tabOverviewOverlay.Closing = false;
            tabOverviewOverlay.Enabled = true;
            if (tabOverviewOverlay.Parent != chrome.Root)
                chrome.Root.Add(tabOverviewOverlay);
            tabOverviewOverlay.Visible = true;
        }

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            tabOverviewScaleSpring.Snap(1.0f);
            tabOverviewOpacitySpring.Snap(1.0f);
        }
        else
        {
            tabOverviewScaleSpring.Snap(0.93f);
            tabOverviewScaleSpring.SetTarget(1.0f);
            tabOverviewOpacitySpring.Snap(0.0f);
            tabOverviewOpacitySpring.SetTarget(1.0f);
        }

        ApplyTabOverviewMotion();
        tabOverviewOverlay?.Focus();
        PlatformHaptics.Perform(HapticPattern.Generic);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Closes the Tab Overview grid and restores the previous keyboard focus.</summary>
    internal void CloseTabOverview()
    {
        if (!tabOverviewOpen && !tabOverviewClosing)
            return;

        tabOverviewOpen = false;
        tabOverviewFiltered.Clear();

        if (quickLookOpen)
            CloseQuickLook();

        UIComponent? restoreFocus = tabOverviewFocusBefore;
        tabOverviewFocusBefore = null;

        if (tabOverviewOverlay is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            DetachTabOverviewOverlay();
            tabOverviewClosing = false;
            if (restoreFocus is { Module: not null, VisibleInHierarchy: true })
                restoreFocus.Focus();
            return;
        }

        tabOverviewClosing = true;
        tabOverviewOverlay.Closing = true;
        tabOverviewOverlay.Enabled = false;
        tabOverviewScaleSpring.SetTarget(0.93f);
        tabOverviewOpacitySpring.SetTarget(0.0f);
        if (restoreFocus is { Module: not null, VisibleInHierarchy: true })
            restoreFocus.Focus();
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Every tick: drives entrance/exit springs and keyboard shortcuts only while Tab Overview is open or closing.</summary>
    private void UpdateTabOverview(float dt)
    {
        if (!tabOverviewOpen && !tabOverviewClosing)
            return;

        if (tabOverviewOpen)
        {
            Vector2 frameSize = chrome.Frame.Size;
            float topHeight = top.Bounds.Height;
            if ((frameSize != tabOverviewLastFrameSize || MathF.Abs(topHeight - tabOverviewLastTopHeight) > 0.5f)
                && frameSize.X > 0.0f && frameSize.Y > 0.0f)
            {
                tabOverviewLastFrameSize = frameSize;
                tabOverviewLastTopHeight = topHeight;
                RebuildTabOverviewGrid();
            }

            if (Engine.Input?.Keyboard is { } keyboard)
            {
                if (keyboard.WasPressed(Horizon.Input.Key.Escape))
                {
                    if (quickLookOpen)
                        CloseQuickLook();
                    else
                        CloseTabOverview();
                    return;
                }

                if (keyboard.Alt && keyboard.WasPressed(Horizon.Input.Key.Space))
                    QuickLookTabOverviewTarget();
            }
        }

        if (tabOverviewOverlay is null)
        {
            tabOverviewClosing = false;
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (!animate)
        {
            float targetScale = tabOverviewOpen ? 1.0f : 0.93f;
            float targetOpacity = tabOverviewOpen ? 1.0f : 0.0f;
            tabOverviewScaleSpring.Snap(targetScale);
            tabOverviewOpacitySpring.Snap(targetOpacity);
        }
        else
        {
            moving |= tabOverviewScaleSpring.Step(dt, response: 0.20f, dampingRatio: 0.86f, speedScale: speed);
            moving |= tabOverviewOpacitySpring.Step(dt, response: 0.16f, dampingRatio: 0.92f, speedScale: speed);
        }

        ApplyTabOverviewMotion();

        if (tabOverviewClosing && !moving)
        {
            DetachTabOverviewOverlay();
            tabOverviewClosing = false;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    private static Vector4 TabOverviewScrim => UIScrim.Shade with { W = MathF.Max(UIScrim.Shade.W, 0.48f) };

    private void EnsureTabOverviewOverlay()
    {
        if (tabOverviewOverlay is not null)
            return;

        tabOverviewOverlay = new TabOverviewOverlay
        {
            Fill = UIFill.Both,
            ZOffset = TAB_OVERVIEW_Z,
            Color = TabOverviewScrim,
            OnClose = CloseTabOverview,
            OnMove = MoveTabOverviewSelection,
            OnActivateTab = ActivateTabOverviewSelected,
            OnDelete = CloseTabOverviewSelected,
            OnQuickLook = QuickLookTabOverviewTarget
        };

        float initialTopMargin = ComputeTabOverviewTopMargin(top.Bounds.Height);
        tabOverviewTopBar = tabOverviewOverlay.Add(new Panel
        {
            Anchor = Origin.Top,
            Pivot = Origin.Top,
            Position = new Vector2(0.0f, -initialTopMargin),
            Size = new Vector2(TAB_OVERVIEW_BAR_WIDTH, TAB_OVERVIEW_BAR_HEIGHT),
            Padding = new UIEdges(12.0f, 6.0f),
            Lift = 20.0f,
            Clip = true
        });

        var barRow = tabOverviewTopBar.Add(new StackPanel
        {
            Direction = UIDirection.Horizontal,
            Fill = UIFill.Both,
            Spacing = 10.0f
        });

        tabOverviewSearch = barRow.Add(new TextBox
        {
            Placeholder = "Filter open tabs...",
            LeadIcon = "search",
            Bare = true,
            Size = new Vector2(336.0f, 30.0f),
            TextScale = 0.15f,
            MaxLength = 160,
            OnChanged = OnTabOverviewFilterChanged,
            OnSubmitted = _ => ActivateTabOverviewSelected()
        });

        tabOverviewCountBadge = barRow.Add(new Panel
        {
            Size = new Vector2(96.0f, 26.0f),
            Padding = new UIEdges(10.0f, 3.0f),
            Anchor = Origin.Center,
            Pivot = Origin.Center
        });

        tabOverviewCountLabel = tabOverviewCountBadge.Add(new Label
        {
            Text = "0 tabs",
            Dim = true,
            TextScale = 0.13f,
            Align = Origin.Center,
            Fill = UIFill.Both
        });

        tabOverviewNewButton = barRow.Add(new Button("+ New")
        {
            Style = "button_flat",
            LabelScale = 0.135f,
            Size = new Vector2(76.0f, 28.0f),
            Tooltip = "New document",
            Animated = false,
            OnPressed = CreateTabFromOverview
        });

        tabOverviewScroll = tabOverviewOverlay.Add(new ScrollPanel
        {
            Anchor = Origin.Top,
            Pivot = Origin.Top,
            Color = Vector4.Zero,
            Clip = true
        });

        tabOverviewRows = tabOverviewScroll.Add(new StackPanel
        {
            Direction = UIDirection.Vertical,
            Spacing = TAB_OVERVIEW_CARD_GAP,
            Padding = new UIEdges(TAB_OVERVIEW_GRID_MARGIN, 12.0f, TAB_OVERVIEW_GRID_MARGIN, 28.0f)
        });
    }

    private void DressTabOverview()
    {
        if (tabOverviewOverlay is null || tabOverviewTopBar is null || tabOverviewCountBadge is null)
            return;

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

        tabOverviewOverlay.Color = TabOverviewScrim;

        tabOverviewTopBar.Glass = CardGlass(glassy);
        tabOverviewTopBar.Color = panelBg with { W = glassy ? 0.86f : 0.96f };
        tabOverviewTopBar.Radius = radius;
        tabOverviewTopBar.Outline = crystalEdge;
        tabOverviewTopBar.Lift = 20.0f;

        tabOverviewCountBadge.Color = fieldBg with { W = glassy ? 0.44f : 0.72f };
        tabOverviewCountBadge.Radius = square ? 0.0f : 13.0f;
        tabOverviewCountBadge.Outline = border with { W = border.W * 0.7f };

        for (int i = 0; i < tabOverviewCards.Count; i++)
            DressTabOverviewCard(tabOverviewCards[i], i == tabOverviewSelected, glassy, square, radius, panelBg, crystalEdge, accent);
    }

    private void DressTabOverviewCard(
        TabOverviewCardPanel card,
        bool isSelected,
        bool glassy,
        bool square,
        float radius,
        Vector4 panelBg,
        Vector4 crystalEdge,
        Vector4 accent)
    {
        card.Selected = isSelected;
        card.AccentColor = accent;
        card.Glass = CardGlass(glassy);
        card.Color = panelBg with { W = glassy ? 0.84f : 0.96f };
        card.Radius = radius;
        card.Outline = isSelected ? accent with { W = 0.95f } : crystalEdge;
        card.Lift = isSelected ? 26.0f : 18.0f;
    }

    private void OnTabOverviewFilterChanged(string query)
    {
        tabOverviewQuery = query ?? string.Empty;
        tabOverviewSelected = 0;
        RebuildTabOverviewGrid();
    }

    private void MoveTabOverviewSelection(int deltaCol, int deltaRow)
    {
        if (!tabOverviewOpen || tabOverviewFiltered.Count == 0)
            return;

        // Keep horizontal arrows working inside the filter text box while typing text.
        if (compositor.Focus == tabOverviewSearch && deltaRow == 0 && tabOverviewQuery.Length > 0)
            return;

        int next = tabOverviewSelected < 0 ? 0 : tabOverviewSelected + deltaCol + deltaRow * Math.Max(1, tabOverviewColumns);
        next = Math.Clamp(next, 0, tabOverviewFiltered.Count - 1);
        if (next == tabOverviewSelected)
            return;

        tabOverviewSelected = next;
        DressTabOverview();
        if (tabOverviewScroll is not null && next < tabOverviewCards.Count)
            tabOverviewScroll.ScrollIntoView(tabOverviewCards[next]);
        PlatformHaptics.Perform(HapticPattern.Alignment);
        Engine.WindowManager?.RequestSmooth();
    }

    private void ActivateTabOverviewSelected()
    {
        if (!tabOverviewOpen || tabOverviewSelected < 0 || tabOverviewSelected >= tabOverviewFiltered.Count)
            return;

        ActivateTabOverviewDocument(tabOverviewFiltered[tabOverviewSelected]);
    }

    private void ActivateTabOverviewDocument(HexDocument target)
    {
        CloseTabOverview();
        if (documents.Contains(target))
        {
            Show(target);
            PlatformHaptics.Perform(HapticPattern.Generic);
        }
    }

    private void CloseTabOverviewSelected()
    {
        if (!tabOverviewOpen || compositor.Focus == tabOverviewSearch
            || tabOverviewSelected < 0 || tabOverviewSelected >= tabOverviewFiltered.Count)
            return;

        CloseTabFromOverview(tabOverviewFiltered[tabOverviewSelected], tabOverviewSelected);
    }

    private void CloseTabFromOverview(HexDocument target, int index)
    {
        if (!documents.Contains(target))
            return;

        CloseDocument(target);
        if (documents.Count == 0)
        {
            CloseTabOverview();
            return;
        }

        tabOverviewSelected = Math.Clamp(index, 0, Math.Max(0, documents.Count - 1));
        RebuildTabOverviewGrid();
    }

    private void CreateTabFromOverview()
    {
        CloseTabOverview();
        Show(NewDocument());
    }

    private void QuickLookTabOverviewTarget()
    {
        if (!tabOverviewOpen)
            return;

        TabOverviewCardPanel? targetCard = null;
        for (int i = 0; i < tabOverviewCards.Count; i++)
        {
            if (tabOverviewCards[i].IsHovered)
            {
                targetCard = tabOverviewCards[i];
                break;
            }
        }

        if (targetCard is null && tabOverviewSelected >= 0 && tabOverviewSelected < tabOverviewCards.Count)
            targetCard = tabOverviewCards[tabOverviewSelected];

        if (targetCard?.Document is { Path: { Length: > 0 } path } && File.Exists(path))
            ToggleQuickLook(path, targetCard.Bounds);
    }

    private void ApplyTabOverviewMotion()
    {
        if (tabOverviewOverlay is null)
            return;

        float opacity = Math.Clamp(tabOverviewOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(tabOverviewScaleSpring.Value, 0.88f, 1.04f);
        tabOverviewOverlay.Opacity = opacity;
        if (tabOverviewScroll is not null)
            tabOverviewScroll.VisualScale = new Vector2(scale, scale);
    }

    private void ReleaseTabOverviewPreviews()
    {
        for (int i = 0; i < tabOverviewPreviews.Count; i++)
            tabOverviewPreviews[i].Release();
        tabOverviewPreviews.Clear();
    }

    private void DetachTabOverviewOverlay()
    {
        ReleaseTabOverviewPreviews();
        if (tabOverviewRows is not null)
        {
            for (int i = tabOverviewRows.Children.Count - 1; i >= 0; i--)
                tabOverviewRows.Remove(tabOverviewRows.Children[i]);
        }
        tabOverviewCards.Clear();

        if (tabOverviewOverlay is not null)
        {
            tabOverviewOverlay.Closing = false;
            tabOverviewOverlay.Enabled = true;
            tabOverviewOverlay.Visible = false;
            tabOverviewOverlay.Opacity = 1.0f;
            tabOverviewOverlay.Parent?.Remove(tabOverviewOverlay);
        }
    }
}
