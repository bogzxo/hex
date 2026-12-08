using System.Numerics;

using Horizon.Engine;
using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// How big the editor draws itself and how it shares the window out between its parts.
internal sealed partial class DawnScene
{
    // Where the editor kept its interface size before it was a setting, next to its executable, see TakeOldInterfaceSize
    private const string OLD_SIZE_FILE = "hex_ui_scale_on_screen.txt";

    /* How big the editor draws itself, its interface size */

    private static string DescribeSize(float size) => $"{size * 100:0}%";

    // How big the menus in the title bar are written
    private const float MENU_TEXT = 0.14f;

    /* The code's zoom, on top of the interface size */

    private const float CODE_ZOOM_STEP = 1.1f;
    private const float MIN_CODE_ZOOM = 0.5f, MAX_CODE_ZOOM = 3.0f;

    /// <summary>The size a smart zoom (two finger double tap) goes to from the usual one.</summary>
    private const float SMART_CODE_ZOOM = 1.6f;

    /// <summary>
    /// The factor of a Ctrl+wheel turn of <paramref name="steps"/> steps of a wheel (a notch is one, the fraction of one a
    /// trackpad's pixels are), the zoom of a trackpad going smoothly.
    /// </summary>
    private static float CodeZoomFactor(float steps) => Horizon.Input.PreciseScroll.ZoomFactor(steps, CODE_ZOOM_STEP);

    /// <summary>A smart zoom, the code at the usual size goes to a bigger one and from any other back to the usual.</summary>
    private void SmartZoomCode() => ZoomCode(Horizon.Input.PreciseScroll.SmartZoomTarget(settings.CodeZoom, 1.0f, SMART_CODE_ZOOM) / settings.CodeZoom);

    // Where a trackpad's zoom really is, before it's drawn to a quarter, null when the last zoom wasn't one
    private float? smoothCodeZoom;

    // Last quarter-zoom detent haptic triggered during smooth zoom, NaN while between detents.
    private float lastZoomDetent = float.NaN;

    // How near a quarter a smooth zoom is held on it, a share of the zoom
    private const float CODE_ZOOM_HOLD = 0.025f;

    /// <summary>A smooth zoom near a quarter (100%, 125%, 150%...) is that quarter, a gentle catch as it passes.</summary>
    private float CodeZoomHeld(float zoom, bool haptic = false)
    {
        float quarter = MathF.Round(zoom * 4.0f) / 4.0f;
        bool caught = MathF.Abs(zoom - quarter) < CODE_ZOOM_HOLD * zoom;
        float snapped = caught ? quarter : zoom;

        if (haptic)
        {
            if (caught)
            {
                if (lastZoomDetent != snapped)
                {
                    lastZoomDetent = snapped;
                    Horizon.Platform.PlatformHaptics.Perform(Horizon.Platform.HapticPattern.LevelChange);
                }
            }
            else
            {
                lastZoomDetent = float.NaN;
            }
        }

        return snapped;
    }

    /// <summary>Makes the code bigger or smaller by a factor, in every file that is open, 0 for the size it comes at.</summary>
    private void ZoomCode(float factor, bool smooth = false, bool quiet = false)
    {
        // A trackpad's smooth zoom goes on from where the fingers have it, not from where it was held: it's drawn to every
        // quarter (100%, 125%...) as it passes, and from the held one each small step would never get away again
        if (!smooth || smoothCodeZoom is not { } from || CodeZoomHeld(from) != settings.CodeZoom)
            from = settings.CodeZoom;

        float zoom = factor <= 0.0f ? 1.0f : Math.Clamp(from * factor, MIN_CODE_ZOOM, MAX_CODE_ZOOM);
        smoothCodeZoom = smooth && factor > 0.0f ? zoom : null;
        if (smooth)
            zoom = CodeZoomHeld(zoom, haptic: true);
        else
            lastZoomDetent = float.NaN;

        // Close enough to the size it comes at is that size, a few steps in and out land back on it. Not for a trackpad's
        // smooth zoom, whose steps are smaller than that and would never leave it
        if (!smooth && MathF.Abs(zoom - 1.0f) < 0.02f) zoom = 1.0f;

        if (settings.CodeZoom == zoom) return;
        notebooks?.PreserveNotebookScrollCentre();

        settings.CodeZoom = zoom;
        foreach (HexDocument open in documents)
            open.Editor.TextScale = CODE_TEXT * zoom;
        notebooks?.SyncCellEditorsZoom(CODE_TEXT * zoom);

        QueueZoomSettings();
        if (!quiet)
            Say(Said("chrome.code_zoom", ("percent", (zoom * 100.0f).ToString("0"))));
    }

    /// <summary>
    /// The interface size kept next to the executable by Hex before it was a setting, taken into the settings once and
    /// the file deleted, null when there's none. It was the same thing, a factor on top of the screen's own scale.
    /// </summary>
    private float? TakeOldInterfaceSize()
    {
        // The editor testing itself starts out the same every time
        string path = HexFiles.Kept(OLD_SIZE_FILE);
        if (options.SelfTest || !File.Exists(path))
            return null;

        try
        {
            bool read = float.TryParse(File.ReadAllText(path), System.Globalization.CultureInfo.InvariantCulture, out float saved);
            File.Delete(path);
            return read ? Math.Clamp(saved, HexSettings.LEAST_INTERFACE_SIZE, HexSettings.MOST_INTERFACE_SIZE) : null;
        }
        catch (IOException)
        {
            return null;
        }
        catch (UnauthorizedAccessException)
        {
            return null;
        }
    }

    /// <summary>
    /// The interface size the editor starts at: what <c>--scale</c> says for this run, else what the other mode has while
    /// they share the window, else the setting (taken over from the file it was kept in before, the first time).
    /// </summary>
    private float StartingInterfaceSize()
    {
        if (TakeOldInterfaceSize() is { } old)
        {
            settings.InterfaceSize = old;
            SaveSettings();
        }

        return options.Scale ?? HexModes.InterfaceSize ?? settings.InterfaceSize;
    }

    /// <summary>
    /// Sets how big the whole editor is drawn, its title bar, its menus and every word as much as the panels, on top of the
    /// screen's own scale (see <see cref="HexSettings.InterfaceSize"/>). The editor makes room by itself. The lists, the
    /// canvas and the code get whatever the window has left at that size, see <see cref="FitChrome"/>.
    /// </summary>
    /// <param name="remember">Whether this is what the editor starts with from now on, the setting changed and saved.</param>
    private void SetInterfaceSize(float size, bool remember)
    {
        size = HexFrame.NearestScale(size);

        // The two are one screen as far as anybody looking at it is concerned
        compositor.Scale = stage.Scale = size;
        if (HexModes.Together)
            HexModes.InterfaceSize = size;

        // The title bar is the editor's and grows with the rest. It was kept at the system's size, so a bigger interface
        // had every word bigger but the menus' and the title's
        ((TitleBar)top).PixelSized = false;
        menu.TextScale = MENU_TEXT;

        if (!remember || settings.InterfaceSize == size)
            return;

        settings.InterfaceSize = size;
        SaveSettings();
    }

    /// <summary>
    /// Gives the parts of the editor that have no size of their own the room the window has left. The list on
    /// the left and the inspector the height their columns have to spare, the canvas and the code the width
    /// between the two and the height between them. Everything else keeps the size its layout gives it.
    /// </summary>
    // How much narrower than its list a row of it is, the room the scroll bar, the gap next to it and the
    // padding take
    private const float ROW_MARGIN = 24.0f;

    // How wide the lists and the properties were the last time what is in them was fitted to that
    private float fittedLeft, fittedRight;
    private int fittedPaletteCount;

    /// <summary>
    /// Helper method to have what is in the panels on either side be as wide as the panels, which can be dragged
    /// wider and narrower. The rows of the lists and the buttons over them are simply given the width, the
    /// properties are put together again, every kind of editor in them shares its row out its own way.
    /// </summary>
    private void FitRows(float leftWidth, float rightWidth)
    {
        if (rightWidth != fittedRight)
        {
            fittedRight = rightWidth;
            inspectorDirty = true;
        }

        // The rows are made anew at the width their template has whenever the list changes, so they are looked
        // at every time. Counted through by number, a foreach would make something to go through them with
        float row = MathF.Max(MIN_FLEXIBLE, leftWidth - ROW_MARGIN);
        Widen(tree.Children, row);
        Widen(layers.Children, row);

        int paletteCount = designer?.PaletteButtons.Count ?? 0;
        if (leftWidth == fittedLeft && paletteCount == fittedPaletteCount)
            return;

        fittedLeft = leftWidth;
        fittedPaletteCount = paletteCount;

        // Two to a line, with the gap of their grid between them and room down the right for the toolbox's scroll bar, which
        // sat over the right hand column
        if (designer is null || paletteCount == 0)
            return;
        float button = MathF.Max(60.0f, MathF.Floor((leftWidth - 4.0f - PALETTE_BAR) * 0.5f));
        for (int i = 0; i < paletteCount; i++)
            designer.PaletteButtons[i].Size = designer.PaletteButtons[i].Size with { X = button };
    }

    /// <summary>
    /// Helper method to keep the side bar the one width it was dragged to whatever view is up. What fills its width is
    /// given that width, so nothing in it asks for more. The search view's box asked for a text box's width and its
    /// padding, the side bar came out half as wide again and the editor ran off the right of the window.
    /// </summary>
    private void HoldSideWidth(float width)
    {
        var children = left.Children;
        for (int i = 0; i < children.Count; i++)
        {
            UIComponent child = children[i];
            if ((child.Fill & UIFill.Horizontal) != 0 && child.Size.X != width)
                child.Size = child.Size with { X = width };
        }

        if (searchView is not null && searchMessage.Size.X != width)
            searchMessage.Size = searchMessage.Size with { X = width };
    }

    /// <summary>
    /// Helper method for how wide a row is with what's showing in it now, each part as wide as it was last laid out. The
    /// tabs took what the toolbar left as it was last laid out, a tick behind, so a button put up beside them (Code and
    /// Table as a mistake was put right) had the row too wide for a tick and the code jumped sideways and back.
    /// </summary>
    private float WidthShowing(UIComponent part)
    {
        if (part is not StackPanel { Direction: UIDirection.Horizontal } row)
            return part.Bounds.Width > 0.0f ? part.Bounds.Width : part.DesiredSize.X;

        float width = row.Padding.Total.X, gap = row.Spacing >= 0.0f ? row.Spacing : compositor.Skin?.Spacing ?? 0.0f;
        int shown = 0;
        // By index, a foreach over the list as its interface makes an enumerator every tick
        for (int i = 0; i < row.Children.Count; i++)
        {
            UIComponent child = row.Children[i];
            if (!child.Visible)
                continue;
            width += WidthShowing(child);
            shown++;
        }

        return width + gap * Math.Max(0, shown - 1);
    }

    private static void Widen(IReadOnlyList<UIComponent> rows, float width)
    {
        for (int i = 0; i < rows.Count; i++)
        {
            if (rows[i].Size.X != width)
                rows[i].Size = rows[i].Size with { X = width };
        }
    }

    /// <summary>Helper method to make the gap in the activity bar take what its buttons leave, so Settings is at the bottom.</summary>
    private void FitActivityGap(float height)
    {
        var gap = activityGap;
        float taken = activity.Padding.Total.Y;
        int shown = 0;
        var children = activity.Children;
        for (int i = 0; i < children.Count; i++)
        {
            if (!children[i].Visible || children[i] == gap)
                continue;

            taken += children[i].Bounds.Height;
            shown++;
        }

        // A gap either side of the gap
        taken += activity.Spacing * shown;
        float wanted = MathF.Max(0.0f, MathF.Floor(height - taken));
        if (gap.Size.Y != wanted)
            gap.Size = gap.Size with { Y = wanted };
    }

    // The most of the side bar's height the toolbox takes before it scrolls
    private const float PALETTE_SHARE = 0.42f;

    // How much of the toolbox's width is left for its scroll bar
    private const float PALETTE_BAR = 10.0f;

    // Below this center width, contextual toolbar controls wrap onto a second row beneath the file tabs
    private const float TAB_STACK_WIDTH = 560.0f;

    private readonly record struct ChromeFitKey(
        Vector2 ScreenSize,
        Vector2 RootPadding,
        Vector2 BodyPadding,
        float TopHeight,
        float StatusHeight,
        float ActivityWidth,
        float LeftSlide,
        float RightSlide,
        Vector2 SidePaddingX,
        float CenterPaddingX,
        float LeftSetting,
        float RightSetting,
        bool LeftVisible,
        bool RightVisible,
        bool BottomVisible,
        bool BodyVisible,
        float PanelWanted,
        float PanelTaken,
        float CurrentPanelTakes,
        bool LayoutTools,
        HexFace Face,
        HexSide Side,
        bool LayersVisible,
        bool LayersParentVisible,
        float LayersHeight,
        float LayersOpenness,
        float PaletteDesiredY,
        float ToolboxOpenness,
        bool TreeVisible,
        bool SideTreeVisible,
        bool AgentsVisible,
        bool ValuesTreeVisible,
        bool PropertiesVisible,
        float PropertiesHeight,
        bool TableVisible,
        bool ExtensionVisible,
        bool NotebookVisible,
        bool MarkdownVisible,
        bool ImageVisible,
        bool HorizonPreviewVisible,
        bool ShownHasHeight,
        float ToolbarWidth,
        bool NameBoxVisible,
        int TabCount,
        float TabsWidth,
        float AllTabsWidth,
        float TabOverviewWidth,
        int TreeChildren,
        int LayersChildren,
        int ProblemsChildren,
        int OutputChildren,
        int NoticesChildren,
        Vector2 CodePadding,
        float CaretLineHeight,
        bool Split,
        float ProblemsScrollWidth,
        float OutputScrollWidth,
        bool SearchPresent,
        bool SearchVisible,
        bool SearchReplaceVisible,
        bool SearchScopeVisible,
        bool SearchMessageVisible,
        float LeftSpoken,
        float RightSpoken,
        float CenterSpoken,
        float LeftBoundsHeight,
        float RightBoundsHeight,
        float CenterBoundsHeight,
        bool LinkTalkPanelPresent,
        bool LinkTalkOpen,
        bool RightShown,
        bool RightHeadShown,
        int LinkPeersCount,
        object? Skin,
        string LinkColour,
        UIRect RightBounds,
        UIRect RightHeadBounds,
        bool LeftExtVisible,
        float LeftExtHeight,
        int LeftExtCount,
        bool RightExtVisible,
        float RightExtHeight,
        int RightExtCount,
        bool BottomExtVisible,
        float BottomExtHeight,
        int BottomExtCount);

    private ChromeFitKey lastChromeFit;
    private bool hasChromeFit;

    // Height taken by everything in a vertical column other than its flexible child, summed directly from visible children
    // so clamping the column itself to the body height never feeds back into the calculation.
    private static float ColumnOtherHeight(StackPanel column, UIComponent? flexible, float defaultGap)
    {
        float gap = column.Spacing >= 0.0f ? column.Spacing : defaultGap;
        float taken = column.Padding.Total.Y;
        int visible = 0;
        var children = column.Children;
        for (int i = 0; i < children.Count; i++)
        {
            UIComponent child = children[i];
            if (!child.Visible)
                continue;
            visible++;
            if (child == flexible)
                continue;
            float h = child is DockZoneHost && child.Size.Y > 0.0f
                ? child.Size.Y
                : child.Bounds.Height > 0.0f
                    ? child.Bounds.Height
                    : child.DesiredSize.Y > 0.0f ? child.DesiredSize.Y : child.Size.Y;
            taken += h;
        }

        return taken + gap * Math.Max(0, visible - 1);
    }

    private void FitChrome()
    {
        if (chrome.Root.Bounds.IsEmpty || top.Bounds.IsEmpty)
            return;
        fitProbe?.Invoke();

        // The compositor arranges the root when it captures this tick. Fit the editor and its
        // surrounding panels to the incoming size so they reach the new bounds in that same capture.
        Vector2 screen = camera.ViewSize / (chrome.Scale * chrome.UnitScale);
        float defaultGap = compositor.Skin?.Spacing ?? 0.0f;
        UIComponent? nbView = notebooks?.NotebookViewComponent;
        UIComponent? mdPreview = notebooks?.MarkdownPreviewComponent;
        UIComponent shown = horizonPreview is { ViewportComponent.Visible: true } hv ? hv.ViewportComponent : LayoutTools ? canvas : nbView is not null ? nbView : codeScroll;
        UIComponent? leftFlexible = treeScroll.Visible ? treeScroll
            : sideTree.Visible ? sideTree
            : agentsView is { Visible: true } && Face != HexFace.Noon ? agentsView
            : null;
        UIComponent? rightFlexible = properties.Page.Visible ? properties.Page
            : running.ValuesTree.Visible ? running.ValuesTree
            : inspectorScroll.Visible ? inspectorScroll
            : null;
        bool horizonVisible = horizonPreview is { ViewportComponent.Visible: true };
        UIComponent centerFlexible = horizonVisible ? horizonPreview!.ViewportComponent
            : running.Table.Visible ? running.Table
            : extensionViews.Visible ? extensionViews
            : nbView is not null ? nbView
            : mdPreview is not null ? mdPreview
            : imageView.Visible ? imageView
            : !LayoutTools ? codeScroll
            : canvas;

        float leftSpoken = ColumnOtherHeight(left, leftFlexible, defaultGap);
        float rightSpoken = ColumnOtherHeight(right, rightFlexible, defaultGap);
        float centerSpoken = ColumnOtherHeight(center, centerFlexible, defaultGap);
        float toolboxOpenness = paletteScroll.Parent is Collapsible { Visible: true } tb ? tb.Openness : -1.0f;
        float layersOpenness = layersScroll.Parent is Collapsible { Visible: true } ly ? ly.Openness : -1.0f;
        bool searchVisible = searchView is { Visible: true };

        float currentPanelTakes = PanelTakes();
        float toolbarWidth = WidthShowing(toolbar);
        bool linkTalkActive = HasLinkTalkPanel && body.Visible && LinkPeersCount > 0 && LinkTalkOpen && right.Shown && rightHead.IsShownInHierarchy;
        var (leftExtCount, rightExtCount, bottomExtCount) = ExternalDockCounts();
        var fitKey = new ChromeFitKey(
            screen,
            root.Padding.Total,
            body.Padding.Total,
            top.Bounds.Height + frame.CommandStripHeight,
            statusBar.Bounds.Height,
            activity.Bounds.Width,
            left.SlideAmount,
            right.SlideAmount,
            new Vector2(left.Padding.Total.X, right.Padding.Total.X),
            center.Padding.Total.X,
            settings.LeftWidth,
            settings.RightWidth,
            left.Visible,
            right.Visible,
            bottom.Visible,
            body.Visible,
            panelWanted,
            panelTaken,
            currentPanelTakes,
            LayoutTools,
            Face,
            Side,
            layersScroll.Visible,
            layersScroll.Parent is { Visible: true },
            layersScroll.Size.Y,
            layersOpenness,
            palette.DesiredSize.Y,
            toolboxOpenness,
            treeScroll.Visible,
            sideTree.Visible,
            agentsView is { Visible: true },
            running.ValuesTree.Visible,
            properties.Page.Visible,
            properties.Page.Size.Y,
            running.Table.Visible,
            extensionViews.Visible,
            nbView is not null,
            mdPreview is not null,
            imageView.Visible,
            horizonVisible,
            shown.Bounds.Height > 0.0f,
            toolbarWidth,
            nameBox.Visible,
            docTabs.Tabs.Count,
            docTabs.TabsWidth,
            allTabs.Size.X,
            tabOverviewButton is { Visible: true } ? tabOverviewButton.Size.X : 0.0f,
            tree.Children.Count,
            layers.Children.Count,
            problems.Children.Count,
            output.Children.Count,
            LinkEditorNoticesCount,
            code.Padding.Total,
            code.CaretLineHeight,
            Split,
            problemsScroll.Bounds.Width,
            outputScroll.Bounds.Width,
            searchView is not null,
            searchVisible,
            searchVisible && searchReplaceRow.Visible,
            searchVisible && searchScope.Visible,
            searchVisible && searchMessage.Visible,
            leftSpoken,
            rightSpoken,
            centerSpoken,
            left.Bounds.Height,
            right.Bounds.Height,
            center.Bounds.Height,
            HasLinkTalkPanel,
            LinkTalkOpen,
            right.Shown,
            rightHead.IsShownInHierarchy,
            LinkPeersCount,
            Skin,
            settings.LinkColour,
            linkTalkActive ? right.Bounds : default,
            linkTalkActive ? rightHead.Bounds : default,
            leftExternalDock is { Visible: true },
            leftExternalDock?.Size.Y ?? 0.0f,
            leftExtCount,
            rightExternalDock is { Visible: true },
            rightExternalDock?.Size.Y ?? 0.0f,
            rightExtCount,
            bottomExternalDock is { Visible: true },
            bottomExternalDock?.Size.Y ?? 0.0f,
            bottomExtCount);

        if (hasChromeFit && fitKey == lastChromeFit && !SideIsResizing(leftGrips) && !SideIsResizing(rightGrips))
        {
            if (!LayoutTools && document.Merge is not null)
                FitMergeEditor();
            return;
        }
        hasChromeFit = true;
        lastChromeFit = fitKey;

        // Between the title bar with the menus on top and the status bar at the bottom
        float height = screen.Y - root.Padding.Total.Y - body.Padding.Total.Y - top.Bounds.Height - frame.CommandStripHeight - statusBar.Bounds.Height;
        if (height <= 0.0f)
            return;

        var (leftWidth, centerWidth, rightWidth) = ColumnWidths(screen.X);
        centerWidth -= FitLinkTalk(centerWidth, height);

        // Strictly constrain all body columns to the available body height and clip side panels so overflowing content
        // (Search rows, Designer toolbox, tall inspectors) can never push the status bar off the bottom of the window.
        left.Clip = true;
        right.Clip = true;
        left.Size = new Vector2(leftWidth + left.Padding.Total.X, height);
        center.Size = center.Size with { Y = height };
        right.Size = right.Size with { Y = height };

        // The activity bar runs the height of the window, the colour of it with it, and its gap pushes Settings to the bottom
        activity.Size = activity.Size with { Y = height };
        FitActivityGap(height);

        // The toolbox is all of its buttons when there is room, and scrolls in no more than a share of the side bar when there isn't
        float paletteTall = palette.DesiredSize.Y;
        paletteScroll.Size = new Vector2(leftWidth, MathF.Min(paletteTall, MathF.Max(MIN_FLEXIBLE, height * PALETTE_SHARE)));
        float paletteDelta = toolboxOpenness > 0.0f ? (paletteScroll.Size.Y - paletteScroll.Bounds.Height) * toolboxOpenness : 0.0f;

        // The layers under the list are as wide as the list, whichever way that was dragged, and only as tall as the side bar
        // has room for with the list over them at its least. Dragged taller than that they pushed the whole editor down and
        // the status bar off the window, now the drag stops there
        layersScroll.Size = layersScroll.Size with { X = leftWidth };
        float layersDelta = 0.0f;
        if (layersScroll.Visible && layersScroll.Parent is { Visible: true })
        {
            float spokenForLayers = ColumnOtherHeight(left, treeScroll, defaultGap) + paletteDelta;
            float spare = height - spokenForLayers - MIN_FLEXIBLE;
            float most = Math.Clamp(layersScroll.Size.Y + spare, MIN_LAYERS, MAX_LAYERS);
            layersScroll.MaxSize = new Vector2(0.0f, most);
            if (layersScroll.Size.Y > most)
                layersScroll.Size = layersScroll.Size with { Y = most };
            layersDelta = layersOpenness > 0.0f ? (layersScroll.Size.Y - layersScroll.Bounds.Height) * layersOpenness : 0.0f;
        }

        FitLeftRightExternalDocks(leftWidth, rightWidth, height, defaultGap);

        if (treeScroll.Visible)
        {
            float spokenForTree = ColumnOtherHeight(left, treeScroll, defaultGap) + paletteDelta + layersDelta;
            float treeHeight = height - spokenForTree;
            if (treeHeight < MIN_FLEXIBLE && toolboxOpenness > 0.0f && paletteScroll.Size.Y > MIN_FLEXIBLE)
            {
                float needed = (MIN_FLEXIBLE - treeHeight) / toolboxOpenness;
                float shrunk = MathF.Max(MIN_FLEXIBLE, paletteScroll.Size.Y - needed);
                float saved = (paletteScroll.Size.Y - shrunk) * toolboxOpenness;
                paletteScroll.Size = new Vector2(leftWidth, shrunk);
                treeHeight += saved;
            }
            treeScroll.Size = new Vector2(leftWidth, MathF.Max(MIN_FLEXIBLE, treeHeight));
        }
        if (sideTree.Visible)
            sideTree.Size = new Vector2(leftWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(left, sideTree, defaultGap)));
        if (agentsView is { Visible: true } && Face != HexFace.Noon)
            agentsView.Size = new Vector2(leftWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(left, agentsView, defaultGap)));
        HoldSideWidth(leftWidth);
        inspectorScroll.Size = new Vector2(rightWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(right, inspectorScroll, defaultGap)));
        rightHead.Size = new Vector2(rightWidth, 24.0f);
        if (running.ValuesTree.Visible)
            running.ValuesTree.Size = new Vector2(rightWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(right, running.ValuesTree, defaultGap)));
        properties.Fit(rightWidth, properties.Page.Visible ? MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(right, properties.Page, defaultGap)) : properties.Page.Size.Y);

        FitRows(leftWidth, rightWidth);

        // The panel under the editor is as tall as it was dragged open, as long as that leaves the editor or the canvas
        // their least. What the rest of the middle takes is what it took last time without the panel
        // Not on a tick the code or the canvas hasn't been laid out yet (F7 just swapped them), what it takes isn't known
        // then and the panel was cut to its least for good, a line of terminal in the code of a layout
        FitBottomExternalDock(centerWidth, height);
        float panelBefore = panelTaken;
        if (bottom.Visible && shown.Visible && shown.Bounds.Height > 0.0f)
        {
            float others = ColumnOtherHeight(center, shown, defaultGap) - panelBefore;
            float gap = center.Spacing >= 0.0f ? center.Spacing : defaultGap;
            // The compact find/replace panel lives in the editor's top padding.
            // Reserve that band as well as readable text below pinned scopes; an
            // 80-unit outer editor could otherwise have a negative text height.
            float editorMinimum = shown == codeScroll
                ? code.Padding.Total.Y + MathF.Max(MIN_FLEXIBLE, 7 * MathF.Max(16, code.CaretLineHeight))
                : MIN_FLEXIBLE;
            // A window too short for both (a small one at 200%) gives the panel less than its usual least, down to its
            // titles, rather than the code less than its few lines under the find bar
            float room = height - others - gap - editorMinimum;
            float least = Math.Clamp(room, PANEL_TITLES_LEAST, MIN_PANEL);
            float most = Math.Clamp(room, least, MAX_PANEL);
            bottom.MinSize = new Vector2(0.0f, least);
            bottom.MaxSize = new Vector2(0.0f, most);
            float open = Math.Min(Math.Max(panelWanted, least), most);
            if (MathF.Abs(bottom.Size.Y - open) > 0.5f)
                bottom.Size = bottom.Size with { Y = open };
        }

        // And what it'll take this tick, as it folds and slides, which is what the editor's fitted round. Fitted round what
        // it took last time the editor was a tick behind it and the two were over each other or apart for that tick
        panelTaken = PanelTakes();
        float panelLag = panelTaken - panelBefore;

        // The tabs, the breadcrumbs and the panel are the width of the middle, the panel as tall as it was dragged
        // Keep file navigation visible even when view and run controls fill the row.
        // Narrow windows put those contextual controls on a second row instead of squeezing tabs away.
        bool stacked = centerWidth < TAB_STACK_WIDTH;
        tabRow.Direction = stacked ? UIDirection.Vertical : UIDirection.Horizontal;
        if (nameBox.Visible)
        {
            float otherTools = toolbarWidth - WidthShowing(nameBox);
            nameBox.Size = nameBox.Size with { X = Math.Clamp(centerWidth - otherTools, 48.0f, 160.0f) };
        }
        float tabRoom = MathF.Max(MIN_FLEXIBLE, centerWidth - (stacked ? 0.0f : toolbarWidth));
        float overviewWidth = tabOverviewButton is { Visible: true } ? tabOverviewButton.Size.X : 0.0f;
        float tabSpace = MathF.Max(MIN_FLEXIBLE, tabRoom - overviewWidth);
        docTabs.MaxTabWidth = MathF.Max(MIN_FLEXIBLE, MathF.Min(240.0f, tabSpace - allTabs.Size.X));
        bool overflow = docTabs.Tabs.Count > 1 && docTabs.TabsWidth > tabSpace;
        allTabs.Visible = overflow;
        docTabs.Size = docTabs.Size with { X = MathF.Max(MIN_FLEXIBLE, tabSpace - (overflow ? allTabs.Size.X : 0.0f)) };
        crumbs.Size = crumbs.Size with { X = centerWidth };
        if (HasLinkEditorNotices)
            FitLinkEditorNotices(centerWidth);
        bottom.Size = bottom.Size with { X = centerWidth };
        FitRowsTo(problems, problemsScroll);
        FitRowsTo(output, outputScroll);

        // Whichever of the two is showing has the rest of the middle, the code or the canvas of the designer
        // The table's sideways bar runs along its bottom, which is where the panel's drag tab reaches up to, so it runs that
        // much higher
        running.Table.BarInset = bottom.Visible ? bottom.GripReach : 0.0f;
        if (horizonPreview is { ViewportComponent.Visible: true } activeHorizon)
            activeHorizon.ViewportComponent.Size = new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, activeHorizon.ViewportComponent, defaultGap) - panelLag));
        else if (running.Table.Visible)
            running.Table.Size = new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, running.Table, defaultGap) - panelLag));
        else if (extensionViews.Visible)
            extensionViews.Size = new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, extensionViews, defaultGap) - panelLag));
        else if (nbView is not null)
            notebooks!.ResizeNotebookView(new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, nbView, defaultGap) - panelLag)));
        else if (mdPreview is not null)
            notebooks!.ResizeMarkdownPreview(new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, mdPreview, defaultGap) - panelLag)));
        else if (imageView.Visible)
            imageView.Size = new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, imageView, defaultGap) - panelLag));
        else if (!LayoutTools)
        {
            codeScroll.Size = new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, codeScroll, defaultGap) - panelLag));
            FitSplit();
            FitMergeEditor();
        }
        else
            canvas.Size = new Vector2(centerWidth, MathF.Max(MIN_FLEXIBLE, height - ColumnOtherHeight(center, canvas, defaultGap) - panelLag));
    }

    /// <summary>The right side, what the code of a file comes to, or the properties of what's selected in a layout.</summary>
    private void RebuildInspector()
    {
        // One panel for whatever is selected, a component's rows, a file of HIDL's values or the properties of files
        bool values = !LayoutTools && running.ShowsValues;
        HexPropertiesShows shows = properties.Decide(document, LayoutTools, LayoutTools ? document.Selected : null, values);
        properties.Rebuild(document, shows, canSwap: values);
        if (shows == HexPropertiesShows.Files)
        {
            inspectorScroll.Visible = false;
            running.ValuesTree.Visible = false;
            layout.Get<Label>("inspector_title").Text = Said("properties.title");
            return;
        }

        // The code of a file (or of a layout) has no components, it has what is wrong with it and what running it came to
        if (!LayoutTools)
        {
            layout.Get<Label>("inspector_title").Text = Said("properties.file");
            running.RebuildCodeInspector();
            return;
        }

        layout.Get<Label>("inspector_title").Text = Said("properties.title");
        running.ValuesTree.Visible = false;
        designer?.RebuildInspector();
    }

    /// <summary>The dark behind the layouts exactly what the middle shows, then the layout put in the canvas.</summary>
    private void PlaceCanvas()
    {
        // A hidden canvas isn't laid out any more, so with the code up it kept the size it had, and dragging the panel up
        // had the dark show through the panel where the canvas used to be
        UIComponent? nbMiddle = notebooks?.NotebookViewComponent;
        UIComponent middle = horizonPreview is { ViewportComponent.Visible: true } hv ? hv.ViewportComponent : canvas.Visible ? canvas : extensionViews.Visible ? extensionViews : nbMiddle is not null ? nbMiddle : imageView.Visible ? imageView : running.Table.Visible ? running.Table : codeScroll;
        Vector2 visualOffset = body.VisualOffset;
        if (!middle.Bounds.IsEmpty)
        {
            backdrop.Viewport = UIRect.FromCenter(Vector2.Zero, middle.Bounds.Size);
            backdrop.Position = middle.Bounds.Center + visualOffset;
            backdrop.Scale = Vector2.One;
        }

        designer?.PlaceCanvas();
        if (visualOffset != Vector2.Zero && document.Module.Enabled)
            document.Module.Position += visualOffset;
        CentreGrips();
    }

    /// <summary>Helper method to say something where a list has nothing in it, out of hint.hor.</summary>
    private Label Hint(UIComponent into, string text)
    {
        var hint = layout.Instantiate("hint.hor", into).Get<Label>("hint");
        hint.Text = text;
        return hint;
    }
}
