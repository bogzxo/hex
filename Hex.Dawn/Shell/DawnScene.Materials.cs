using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

// What the editor's frame is made of. The window is one surface, the title bar, the activity bar, the status bar and
// the gaps all the one tone, and on it float three cards with round corners, the side bar, the middle and the right
// side. With the glass on (the Fluid and Frosted looks) the window is a field of soft light in the theme's own colours
// under a veil, and the sides are glass over it, the middle solid so what's read there reads. With it off (Flat) the
// window is a plain dark and the cards are solid. Every look has the same shapes. Strips of three different darks with
// square corners against round ones was what made it look put together out of parts. A square theme (Visual Studio's) is
// the one other shape, every card flush and square on a window of the cards' own tone.
internal sealed partial class DawnScene
{
    // What Dawn's window has in common with Dusk's: the field of light under everything, the lights and sparks over
    // everything, the bars dressed for the skin, the line under the title bar (Hex.Shell's HexFrame)
    private HexFrame frame = null!;

    // The field of light, the frame's
    private GlowField glow => frame.Glow;

    // How far in from its column a card is drawn (twice that is the gap between two), and how round it is
    internal const float CARD_INSET = 5.0f, CARD_RADIUS = 14.0f;

    // How round the dark well the layouts are shown in is, and the panes of the terminal, inside the middle card
    private const float WELL_RADIUS = 8.0f, TERMINAL_RADIUS = 8.0f;

    // How far the shadow under something popped up over the editor reaches
    private const float POPUP_LIFT = 18.0f;

    /// <summary>
    /// Whether a skin is square, a theme with no round to its corners (Visual Studio's). Its frame is drawn the way that
    /// editor's is, the cards flush against each other with no gaps and no round, and the window their own tone, the
    /// hairlines round them all that tells them apart.
    /// </summary>
    internal static bool Square(Horizon.UI.Skinning.UISkin skin) => skin.Tokens.IsSquare;

    /// <summary>The field of light, a module of the editor's compositor under the editor's own, with a hole where the canvas is.</summary>
    private void BuildGlow() => frame = new HexFrame(compositor, CanvasHole);

    /// <summary>
    /// Where the canvas is in a module of the editor's compositor, the layouts being designed are seen through there and
    /// nothing of the editor's is painted over them. Null while it's away (the code is up).
    /// </summary>
    private UIRect? CanvasHole(UIModule into)
    {
        if (!body.Visible || !canvas.Visible || canvas.Bounds.IsEmpty)
            return null;

        Vector2 offset = body.VisualOffset;
        Vector2 min = into.ToLocal(chrome.ToWorld(canvas.Bounds.Min + offset)), max = into.ToLocal(chrome.ToWorld(canvas.Bounds.Max + offset));
        return new UIRect(Vector2.Min(min, max), Vector2.Max(min, max));
    }

    /// <summary>
    /// The frame dressed for the skin and the glass as they are now, after either changed. The window's tone, the cards on
    /// it, glass or solid, and what's inside them left to the cards.
    /// </summary>
    private void DressChrome()
    {
        if (compositor.Skin is not { } skin || frame is null || statusBar is null)
            return;

        // The window and the bars along its edges, the same as Dusk's: its tone, the field of light under a veil of it on
        // glass, the title bar, the activity bar and the status bar the one surface. And what shape the skin makes it
        bool decorated = frame.DecoratedFrame;
        bool glassy = Glassy && !decorated;
        frame.SetDecorationRoot(root, menu);
        HexFrameShape shape = frame.Dress(skin, Glassy, settings.GlassClarity, statusBar, modeToggle, top, activity);
        bool nativeBackdrop = HasWindowsBackdrop;
        Vector4 card = shape.Card;
        bool square = shape.Square;

        // A flush look (Solstice) has the cards against each other like a square one, on the window's own darker tone;
        // what floats (Find bar, Debug bar) still keeps concentric rounded corners whenever the skin is rounded
        var tokens = skin.Tokens;
        var metrics = tokens.Metrics;
        bool flush = shape.Flush;
        float tokenInset = metrics.CardInset > 0.0f ? metrics.CardInset : CARD_INSET;
        float tokenRadius = metrics.RadiusCard > 0.0f ? metrics.RadiusCard : CARD_RADIUS;
        float inset = flush ? 0.0f : tokenInset;
        float radius = flush || square ? 0.0f : (AcrylicLook && skin.CardRadius < 0.0f ? 8.0f : tokenRadius);
        float innerRadius = flush || square ? 0.0f : UICorners.Concentric(radius, tokenInset);
        float floatingRadius = square ? 0.0f : UICorners.Concentric(skin.PopupRadius, 2.0f);
        Vector4 none = card with { W = 0.0f };

        // Outer body padding adds one card inset around carded layouts so outer window-to-card gutters match inner card-to-card gutters
        body.Padding = flush ? default : new UIEdges(tokenInset);

        if (docTabs is not null)
            docTabs.Glassy = glassy && !square;

        // The cards. The sides and activity dock on glass over the window, or solid, the middle as a translucent
        // liquid glass island when viewing code/documents (and unblurred over the designer canvas hole).
        bool highContrast = OsIncreaseContrast;
        Vector4 glassEdge = ApplyContrastOutline(tokens.GlassEdge, skin.TextColor, highContrast);
        Vector4 popupEdge = ApplyContrastOutline(tokens.PopupGlassEdge, skin.TextColor, highContrast);
        Vector4 borderEdge = ApplyContrastOutline(skin.BorderColor, skin.TextColor, highContrast);

        if (activityDockPill is not null)
            activityDockPill.UseGlassPill = glassy && !square;

        // Keep side cards' meniscus gentle so left's refraction never reaches across the 10pt gutter
        // to warp or disperse the activity rail icons in Fluid Glass.
        UIGlass sideGlass = SideGlass with { Bend = MathF.Min(SideGlass.Bend * 0.4f, 4.0f) };
        UIGlass dockGlass = SideGlass with { Bend = MathF.Min(SideGlass.Bend * 0.25f, 2.5f) };

        if (glassy && !flush)
        {
            activity.Inset = CARD_INSET;
            activity.Padding = new UIEdges(4.0f + CARD_INSET);
            activity.Radius = 11.0f;
            activity.Color = card with { W = 0.82f };
            activity.Glass = dockGlass;
            activity.Outline = glassEdge;
            activity.Lift = 8.0f;
        }
        else
        {
            activity.Inset = 0.0f;
            activity.Padding = new UIEdges(4.0f);
            activity.Radius = 0.0f;
            if (decorated)
                activity.Color = card;
            else if (!nativeBackdrop)
                activity.Color = none;
            activity.Glass = null;
            activity.Outline = !flush && highContrast ? borderEdge : null;
            activity.Lift = 0.0f;
        }

        // Flush looks separate adjacent panes with single 1pt inter-pane dividers (see CentreGrips) instead of four-sided
        // card outlines, preventing doubled seams, stacked title-bar hairlines, and stray outer window-edge strokes.
        // Non-flush cards add CARD_INSET to column padding so content keeps a full 10pt optical inset inside 14pt corners.
        UIEdges sidePadding = new(10.0f + inset);
        foreach (Panel side in (ReadOnlySpan<Panel>)[left, right])
        {
            side.SurfaceRole = flush ? Horizon.UI.Skinning.UISurfaceRole.Panel : Horizon.UI.Skinning.UISurfaceRole.Card;
            side.Inset = inset;
            side.Padding = sidePadding;
            side.Radius = AcrylicLook && !decorated ? MathF.Min(radius, 6.0f) : radius;
            side.Color = nativeBackdrop && !decorated ? HexFrame.BackdropTint(card, skin.Palette.IsDark, AcrylicLook, sidebar: true) : card;
            side.Glass = glassy ? sideGlass : null;
            side.Outline = flush || AcrylicLook ? Vector4.Zero : (glassy && !square ? glassEdge : borderEdge);
            side.Lift = glassy && !flush ? 10.0f : 0.0f;
        }

        center.SurfaceRole = flush ? Horizon.UI.Skinning.UISurfaceRole.Panel : Horizon.UI.Skinning.UISurfaceRole.Card;
        center.Inset = inset;
        center.Padding = new UIEdges(10.0f + inset, 10.0f + inset, 10.0f + inset, 8.0f + inset);
        center.Radius = radius;
        bool acrylic = nativeBackdrop && AcrylicLook && !decorated;
        center.Color = acrylic ? card with { W = 0.92f } : card;
        center.Hole = () => CanvasHole(chrome);
        center.Outline = flush ? Vector4.Zero : (glassy && !square ? ApplyContrastOutline(glassEdge with { W = glassEdge.W * 0.8f }, skin.TextColor, highContrast) : borderEdge);
        center.Lift = glassy && !flush ? 10.0f : 0.0f;
        center.Glass = glassy && !flush && !canvas.Visible
            ? HexGlass.Island(settings.GlassBlur, settings.GlassClarity, settings.GlassBend)
            : null;
        bottom.Glass = null;
        DressNoon(skin, card, inset, radius, glassy);
        if (AcrylicLook && !decorated && !OsIncreaseContrast)
        {
            Vector4 navigation = nativeBackdrop
                ? HexFrame.BackdropTint(card, skin.Palette.IsDark, acrylicLook: true, sidebar: true)
                : card;
            DressNoonAcrylic(card, navigation, acrylic);
        }

        // What's inside the cards is the card, the lists have no boxes of their own and the code sits over the glass island
        treeScroll.Color = layersScroll.Color = inspectorScroll.Color = none;
        running.ValuesTree.Color = sideTree.Color = none;
        Vector4 codeBg = square ? card : skin.FieldColor with { W = acrylic ? 0.70f : glassy && !flush ? 0.44f : 1.0f };
        codeScroll.Color = codeBg;
        Vector4 editorColor = acrylic || (glassy && !flush) ? Vector4.Zero : codeBg;
        foreach (HexDocument open in documents)
            open.Editor.Color = editorColor;
        if (welcome is not null)
            welcome.Color = acrylic ? Vector4.Zero : card;

        // A picture's view the code's ground, its size in the quiet text, and the bars floating over the code (find, the
        // debugger's) the look's raised panel with its edge. They were a fixed blue-grey, out of every look but the
        // first one Hex had
        if (imageView is not null)
        {
            imageView.Color = codeScroll.Color;
            imageInfo.Color = skin.Palette.DimText;
        }
        foreach (Panel? floating in (ReadOnlySpan<Panel?>)[codeEditing?.findBar, debugBar])
        {
            if (floating is null)
                continue;
            floating.Color = skin.Palette.Control with { W = 1.0f };
            floating.Outline = glassy && !square ? popupEdge : skin.BorderColor;
        }

        // The terminals of the panel under the editor use concentric corners inside the middle card
        if (terminalPanel is not null)
        {
            terminalPanel.PaneRadius = flush || square ? 0.0f : MathF.Min(TERMINAL_RADIUS, innerRadius);
            if (AcrylicLook || terminalPanel.Palette.Background.W is >= 0.95f and < 1.0f)
                DressTerminalBackdrop(terminalPanel, acrylic);
        }

        // What shows round the canvas's well where its corners are round is the card, and the well is the skin's field, the
        // same hue a shade under it
        Engine.Graphics.ClearColor = nativeBackdrop ? frame.WindowClear(shape.Window)
            : Appearance.BackdropTint ? shape.Window : card;
        if (backdrop.Root.Children.FirstOrDefault() is Panel well)
        {
            well.Color = skin.FieldColor with { W = 1.0f };
            well.Radius = flush || square ? 0.0f : MathF.Min(WELL_RADIUS, innerRadius);
        }

        // The find bar and the debug bar are popups over the code with concentric corners inside the card
        foreach (Panel? bar in (Panel?[])[codeEditing?.findBar, debugBar])
        {
            if (bar is null)
                continue;
            bar.Color = skin.Palette.Raised;
            bar.Radius = floatingRadius;
            bar.Outline = glassy && !square ? popupEdge : skin.BorderColor;
            bar.Glass = compositor.PopupGlass;
            bar.Lift = POPUP_LIFT;
        }

        DressQuickLookCard();
        DressTimeMachineOverlay();
        DressTabOverview();
        DressQuickNote();
        DressLookUp();
        FitCommitBox();
        RefreshAskLinesStyle();
        ApplyFocusModeChrome();
        if (!glassy || flush)
            ResetDockMagnify();

        // The windows that are up, the settings, the keys, a page of help
        foreach (WindowPanel up in chrome.Root.Children.OfType<WindowPanel>())
            DressWindow(up);

        // What is see-through over the window's own Acrylic, as opaque as the fade of focus has it now
        DressGlassFallback();

        // Only rebuild the file tree and inspector when the skin, theme or palette colours changed; dragging glass or
        // motion sliders calls DressChrome every tick without changing any tree item colour.
        int palette = HashCode.Combine(skin.TextColor, skin.DimTextColor, skin.AccentColor, skin.PanelColor, skin.FieldColor);
        if (!ReferenceEquals(skin, dressedTreeSkin) || dressedTreeTheme != skin.Theme || dressedTreePalette != palette)
        {
            dressedTreeSkin = skin;
            dressedTreeTheme = skin.Theme;
            dressedTreePalette = palette;
            treeDirty = inspectorDirty = true;
            if (keysWindow is { Visible: true })
                FillKeysTree();
        }
    }

    private Horizon.UI.Skinning.UISkin? dressedTreeSkin;
    private string? dressedTreeTheme;
    private int dressedTreePalette;

    /// <summary>
    /// A little window of the editor's dressed the one way they all are, the raised tone every popup is made of on the
    /// windows' glass, or solid without. The keys and the help were the card's navy and the settings were glass, three
    /// windows of three different stuffs.
    /// </summary>
    internal void DressWindow(WindowPanel window)
    {
        window.Color = compositor.Skin?.Palette.Raised;
        window.Glass = Glassy ? Hex.Shell.HexGlass.Window(PopupGlass) : compositor.PopupGlass;
    }

    private void DressTerminalBackdrop(TerminalPanel panel, bool acrylic)
    {
        // Over the glass a touch see-through, as opaque as the focus fade has it. In hundredths, so a fade hands the
        // terminals a new palette a handful of times rather than every frame
        float alpha = acrylic ? MathF.Round(HexGlassFade.Solid(0.95f, frame.Fallback), 2) : 1.0f;
        if (panel.Palette.Background.W == alpha)
            return;

        panel.Palette.Background = panel.Palette.Background with { W = alpha };
        panel.ApplyPalette();
    }

    /// <summary>
    /// The surfaces that are see-through over the window's own Acrylic, as opaque as the fade of focus has them
    /// (<see cref="HexFrame.Fallback"/>): their own tints over the live glass at 0, at 1 the opaque look the window has
    /// unfocused, which DressChrome gives it once the glass is off. DressChrome ends with it, and it alone is what a tick of
    /// the fade runs, so nothing is made as it goes.
    /// </summary>
    private void DressGlassFallback()
    {
        if (compositor.Skin is not { } skin || frame?.Shape is not { } shape || statusBar is null || !HasWindowsBackdrop || !AcrylicLook)
            return;

        if (frame.DecoratedFrame)
        {
            Engine.Graphics.ClearColor = frame.WindowClear(shape.Window);
            return;
        }

        float fallback = frame.Fallback;
        bool dark = skin.Palette.IsDark;
        Vector4 card = shape.Card;

        // The bars are the window, and the window under everything goes solid with them
        top.Color = activity.Color = statusBar.Color = HexFrame.BackdropTint(shape.Window, dark, acrylicLook: true, fallback: fallback);
        Engine.Graphics.ClearColor = frame.WindowClear(shape.Window);

        // The cards: the sides' navigation tint, the middle nearly solid already
        Vector4 side = HexFrame.BackdropTint(card, dark, acrylicLook: true, sidebar: true, fallback: fallback);
        left.Color = right.Color = side;
        center.Color = card with { W = HexGlassFade.Solid(0.92f, fallback) };
        if (!OsIncreaseContrast)
            DressNoonBackdrop(side, card, fallback);

        // The ground of the code (the editors on it are clear) and of a picture, the card's own in a square look
        if (!shape.Square)
        {
            codeScroll.Color = skin.FieldColor with { W = HexGlassFade.Solid(0.70f, fallback) };
            if (imageView is not null)
                imageView.Color = codeScroll.Color;
        }

        if (terminalPanel is not null)
            DressTerminalBackdrop(terminalPanel, acrylic: true);
    }

    /// <summary>Keeps the editor island's glass in sync when switching between Design canvas and code/document views.</summary>
    private void UpdateCenterGlass()
    {
        if (compositor.Skin is not { } skin || center is null)
            return;

        bool glassy = Glassy;
        bool flush = HexLooks.Flush(skin, glassy);
        center.Glass = glassy && !flush && !canvas.Visible
            ? HexGlass.Island(settings.GlassBlur, settings.GlassClarity, settings.GlassBend)
            : null;
    }

    /// <summary>The background fill assigned to a newly created document's code editor.</summary>
    private Vector4 EditorSurfaceColor()
    {
        if (compositor.Skin is not { } skin)
            return new Vector4(0.08f, 0.14f, 0.2f, 1.0f);

        bool glassy = Glassy;
        bool flush = HexLooks.Flush(skin, glassy);
        if (glassy && !flush)
            return Vector4.Zero;

        return Square(skin) ? skin.PanelColor with { W = 1.0f } : skin.FieldColor with { W = 1.0f };
    }
}
