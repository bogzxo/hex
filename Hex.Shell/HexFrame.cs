using System.Diagnostics;
using System.Numerics;

using Hex.Core;
using Horizon.Core;
using Horizon.Engine;
using Horizon.Rendering.PostProcessing;
using Horizon.Rendering.Text;
using Horizon.Logging;
using Horizon.Platform;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>What a window of Hex's is shaped like in a skin, worked out once for both modes (<see cref="HexFrame.Dress"/>).</summary>
/// <param name="Square">A theme with no round to its corners (Visual Studio's): flush, and the window is the panes' own tone.</param>
/// <param name="Flush">The panes against each other with no gaps and no round, a square theme or one of the Solstice ones.</param>
/// <param name="Window">The tone of the window itself, the title bar, the status bar and what shows between the panes.</param>
/// <param name="Card">The tone of a pane.</param>
internal readonly record struct HexFrameShape(bool Square, bool Flush, Vector4 Window, Vector4 Card);

/// <summary>
/// What a window of Hex's is made of round its own middle, the same in Dawn and in Dusk: the field of light under
/// everything, the lights and sparks over everything, the glass the popups are on, how the bars along the edges are
/// dressed for a skin, the line under the title bar, and the sizes the window can be drawn at. Each scene had all of it
/// written out for itself, the two copies a little different wherever one had been changed and the other hadn't. A scene
/// has one of these and keeps only what is its own: Dawn its cards and its code, Dusk its panes.
/// <para>
/// Made in two steps, because of where its layers sit among the scene's: the field of light as the scene starts, under
/// the scene's own module, and the effects (<see cref="BuildEffects"/>) once the scene has made everything of its own,
/// over all of it.
/// </para>
/// </summary>
internal sealed class HexFrame
{
    /// <summary>How big a window can draw itself. Text is at its sharpest at the whole ones.</summary>
    public static readonly float[] Scales = [0.75f, 1.0f, 1.25f, 1.5f, 1.75f, 2.0f];

    /// <summary>The picture behind the code and the terminals when nobody chose another.</summary>
    public const string USUAL_BACKDROP = "Assets/hex/images/background_icon.png";

    // How much of a button's bump under the pointer and its squeeze when pressed Hex keeps. The engine's own are for a
    // game's few big buttons, on a window of hundreds of small ones every pass of the pointer set a row of them bobbing
    private const float BUTTON_GIVE = 0.15f;

    private readonly UICompositor compositor;
    private readonly HexLightEffects lightEffects = new();
    private HexHorizon? horizon;
    private (HexSettings Settings, AppearanceChoices Choices, AppearanceFacts Facts)? appearanceInputs;
    private static HexFrame? currentFrame;
    private static double frameCeiling;
    private bool appliedLowLatency;
    private static readonly Func<double> FrameRateLimit = () => Volatile.Read(ref frameCeiling);
    private bool backdropActive;
    private bool? preferHdr;
    private readonly HexGlassFade glassFade = new();
    private HexFrameDecoration? frameDecoration;
    private TitleBar? decoratedTitle;
    private StackPanel? decorationRoot;
    private Panel? commandStrip;
    private MenuBar? commandMenu;
    private int menuIndex;
    private UIEdges undecoratedPadding;
    private static readonly UITitleBarLook GlassCaption = new(HexFrameDecoration.Rail, new(27, 26, 46), 20.0f, 0.0f,
        "caption_button", "caption_close", new(0.063f, 0.094f, 0.125f, 1.0f), 8.0f);
    private static readonly UITitleBarLook SolidCaption = GlassCaption with { Halo = 0.0f };

    private readonly record struct AppearanceChoices(string Theme, string Mode, string Material, string Motion,
        float Speed, float CaretGlide, bool Effects, bool Glow, bool Spotlight, bool Ripples, bool Trail, bool SaveSparks,
        bool TypingSparks, string Hdr, bool Simulate, bool ReduceOnBattery, string FrameRate, string Smoothing,
        string AeroColor, float AeroIntensity, bool AeroTransparency);

    private readonly record struct AppearanceFacts(bool? Dark, bool ReduceTransparency, bool Contrast, bool ReduceMotion,
        DisplayColorInfo Display, bool Focused, double DisplayHz, string TerminalTheme, bool Battery, bool LowPower,
        ThermalLevel Thermal);
    private static WindowsBackdrop.Status reportedBackdrop;

    /// <summary>The module under the scene's own that the field of light is in, and the field.</summary>
    public UIModule GlowModule { get; }

    public GlowField Glow { get; }

    /// <summary>The module over everything that the lights and the sparks are in, the pointer goes through it. Null until <see cref="BuildEffects"/>.</summary>
    public UIModule EffectsModule { get; private set; } = null!;

    public Lights Lights { get; private set; } = null!;

    public Sparks Sparks { get; private set; } = null!;

    /// <summary>The line under the title bar, null until it's first set (<see cref="UpdateHorizon"/>).</summary>
    public HexHorizon? Horizon => horizon;

    /// <summary>The field of light, in a module of its own made now, so under whatever the scene makes after.</summary>
    /// <param name="hole">Where the field is left open for something of the scene's to show through (Dawn's canvas), in the module it's handed, null for nowhere.</param>
    public HexFrame(UICompositor compositor, Func<UIModule, UIRect?>? hole = null)
    {
        this.compositor = compositor;
        compositor.ButtonGive = BUTTON_GIVE;
        GlowModule = compositor.CreateModule();
        GlowModule.ShowInLayoutDebugger = false;
        GlowModule.Interactive = false;
        Glow = GlowModule.Root.Add(new GlowField { Fill = UIFill.Both });
        if (hole is not null)
            Glow.Hole = () => hole(GlowModule);
    }

    /// <summary>The size nearest one asked for that a window is drawn at.</summary>
    public static float NearestScale(float scale) => Scales.MinBy(known => MathF.Abs(known - scale));

    /// <summary>The glass of the popups as the sliders of the settings make it.</summary>
    public static UIGlass PopupGlass(HexSettings settings) => HexGlass.Popup(settings.GlassBlur, settings.GlassClarity, settings.GlassBend);

    /// <summary>The quieter glass of the sides out of the same sliders.</summary>
    public static UIGlass SideGlass(HexSettings settings) => HexGlass.Side(settings.GlassBlur, settings.GlassClarity, settings.GlassBend);

    public HexAppearanceState Appearance { get; private set; } = null!;
    public bool IsCurrent => ReferenceEquals(currentFrame, this);
    public bool LowLatencyChanged(HexSettings settings) => appliedLowLatency != settings.LowLatency;
    public bool Glassy => Appearance?.Material == "glass";
    public bool AcrylicLook => Appearance?.Material == "acrylic" || Appearance?.BackdropTint == true;
    public bool HasWindowsBackdrop => backdropActive;
    public bool DecoratedFrame => Appearance?.BackdropLook.HasValue == true;

    /// <summary>Registers the client root so the frame can reserve its restored border inside the native window.</summary>
    public void SetDecorationRoot(StackPanel root, MenuBar? menu = null)
    {
        if (ReferenceEquals(decorationRoot, root))
            return;

        decorationRoot = root;
        commandMenu = menu;
        undecoratedPadding = root.Padding;
    }

    /// <summary>The room the separate command strip takes above the workspace.</summary>
    public float CommandStripHeight => commandStrip is { Visible: true } strip ? strip.Bounds.Height : 0.0f;

    private static int ChildIndex(UIComponent parent, UIComponent child)
    {
        for (int i = 0; i < parent.Children.Count; i++)
            if (ReferenceEquals(parent.Children[i], child))
                return i;

        return parent.Children.Count;
    }

    private void DressCommandStrip(TitleBar title, bool decorated)
    {
        if (commandMenu is not { } menu || decorationRoot is not { } root)
            return;

        if (!decorated)
        {
            if (commandStrip is not null && ReferenceEquals(menu.Parent, commandStrip))
            {
                commandStrip.Remove(menu);
                menu.Fill = UIFill.None;
                menu.Room = 0.0f;
                title.Insert(menuIndex, menu);
                commandStrip.Visible = false;
            }
            return;
        }

        if (commandStrip is null)
        {
            commandStrip = root.Insert(ChildIndex(root, title) + 1, new Panel
            {
                Fill = UIFill.Horizontal,
                SurfaceStyle = "command_strip",
                Size = new Vector2(0.0f, 26.0f),
                Padding = new UIEdges(4.0f, 0.0f, 4.0f, 0.0f)
            });
        }
        if (ReferenceEquals(menu.Parent, title))
        {
            menuIndex = ChildIndex(title, menu);
            title.Remove(menu);
            menu.Room = 0.0f;
            menu.Fill = UIFill.Horizontal;
            commandStrip.Add(menu);
        }
        commandStrip.Visible = menu.Visible;
    }

    private void DressFrameDecoration()
    {
        if (Appearance?.BackdropLook is not { } look)
        {
            if (frameDecoration is null || !frameDecoration.Visible)
                return;

            frameDecoration.Visible = false;
            if (decoratedTitle is { } previous)
            {
                previous.CaptionLook = null;
                DressCommandStrip(previous, decorated: false);
            }
            if (decorationRoot is { } plain)
                plain.Padding = undecoratedPadding;
            return;
        }

        frameDecoration ??= GlowModule.Root.Add(new HexFrameDecoration { Fill = UIFill.Both });
        bool maximized = GameEngine.Instance?.WindowManager.IsMaximized == true;
        frameDecoration.Visible = true;
        frameDecoration.Maximized = maximized;
        frameDecoration.NativeGlass = HasWindowsBackdrop && AcrylicLook;
        frameDecoration.InAppGlass = Glassy;
        frameDecoration.Inactive = Fallback;
        frameDecoration.Look = look;
        if (decoratedTitle is { } title)
        {
            title.CaptionLook = frameDecoration.NativeGlass || frameDecoration.InAppGlass ? GlassCaption : SolidCaption;
            title.CaptionInactive = Fallback >= 0.5f;
            title.Color = Vector4.Zero;
            DressCommandStrip(title, decorated: true);
        }
        if (decorationRoot is { } root)
            root.Padding = maximized ? undecoratedPadding : new UIEdges(undecoratedPadding.Left + HexFrameDecoration.Reveal,
                undecoratedPadding.Top, undecoratedPadding.Right + HexFrameDecoration.Reveal, undecoratedPadding.Bottom + HexFrameDecoration.Reveal);
    }

    /// <summary>The shape the window was last dressed in (<see cref="Dress"/>), null before it was.</summary>
    public HexFrameShape? Shape { get; private set; }

    /// <summary>
    /// How opaque the surfaces over the window's live Acrylic are while focus comes and goes, 0 their own see-through
    /// tints, 1 the look the window has unfocused, see <see cref="HexGlassFade"/>. Only means anything with the backdrop on.
    /// </summary>
    public float Fallback => glassFade.Fallback;

    /// <summary>
    /// Every tick, before the appearance is resolved: the fade of the glass as the window's focus comes and goes, kept
    /// drawing while it runs. True when <see cref="Fallback"/> moved, for the scene to dress its see-through surfaces again
    /// (a change of whether the glass is on comes as a changed appearance).
    /// </summary>
    public bool UpdateGlassFade(WindowManager window, bool selfTest)
    {
        bool live = backdropActive && Appearance?.Material == "acrylic";
        bool animate = !selfTest && Appearance is { ReducedMotion: false, AnimationSpeed: > 0.0f } &&
            !window.IsMinimized && !window.Dormant;
        float was = glassFade.Fallback;
        glassFade.Update(Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency, window.IsFocused, live, animate,
            keepGlassWhenInactive: Appearance?.BackdropLook?.KeepWhenInactive == true);
        if (frameDecoration is not null)
            DressFrameDecoration();
        if (glassFade.Running)
            window.RequestSmooth();
        return glassFade.Fallback != was;
    }

    /// <summary>Resolves a new snapshot only when a choice or an environment fact changes.</summary>
    public bool ResolveAppearance(HexSettings settings, WindowManager window, bool selfTest, bool? dark,
        bool reduceTransparency, bool contrast, bool reduceMotion, string terminalTheme)
    {
        var choices = new AppearanceChoices(settings.Theme, settings.ThemeMode, settings.Material, settings.Motion,
            settings.AnimationSpeed, settings.CaretGlide, settings.DecorativeEffects, settings.EffectCaretGlow,
            settings.EffectSpotlight, settings.EffectRipples, settings.EffectTrail, settings.EffectSparks,
            settings.EffectTypingSparks, settings.Hdr, settings.HdrSimulate, settings.ReduceOnBattery, settings.FrameRate,
            settings.TextSmoothing, settings.AeroColor, settings.AeroIntensity, settings.AeroTransparency);

        // A change of the look under a fade ends it where it was going, the look resolved again from there (Settle)
        if (appearanceInputs is { } was && (was.Choices != choices || was.Facts.Dark != dark || was.Facts.Contrast != contrast
            || was.Facts.ReduceTransparency != reduceTransparency))
            glassFade.Settle();

        // Focus as the glass's fade has it, which keeps the glass on until the surfaces over it are opaque
        var facts = new AppearanceFacts(dark, reduceTransparency, contrast, reduceMotion, WindowManager.DisplayColor,
            glassFade.HoldsFocus, WindowManager.DisplayTiming.RefreshHz, terminalTheme, !selfTest && PlatformPower.IsOnBattery,
            !selfTest && PlatformPower.IsLowPowerMode, selfTest ? ThermalLevel.Nominal : PlatformPower.Thermal);
        var inputs = (settings, choices, facts);
        if (appearanceInputs == inputs)
            return false;

        appearanceInputs = inputs;
        var environment = selfTest
            ? new HexAppearanceEnvironment(TerminalTheme: terminalTheme)
            : HexAppearanceEnvironment.Current(dark, reduceTransparency, contrast, reduceMotion, facts.Display,
                facts.Focused, facts.DisplayHz, terminalTheme);
        HexAppearanceState next = HexAppearanceState.Resolve(settings, environment);
        if (next == Appearance)
            return false;

        Appearance = next;
        return true;
    }

    internal static (WindowsBackdrop.Kind Kind, WindowsBackdrop.Status Pause) BackdropRequest(HexAppearanceState state)
    {
        bool native = state.ChosenMaterial == "acrylic" || state.Material is "acrylic" or "mica" || state.BackdropTint;
        if (!native && !WindowsBackdrop.ProbeEnabled)
            return (WindowsBackdrop.Kind.None, WindowsBackdrop.Status.Off);

        var kind = state.Material == "mica" ? WindowsBackdrop.Kind.Mica
            : native ? WindowsBackdrop.Kind.Acrylic : WindowsBackdrop.Kind.None;
        var pause = state.MaterialReason switch
        {
            AppearanceReason.Unsupported => WindowsBackdrop.Status.UnsupportedSystem,
            AppearanceReason.Contrast => WindowsBackdrop.Status.HighContrast,
            AppearanceReason.ReduceTransparency or AppearanceReason.UserTransparency => WindowsBackdrop.Status.TransparencyDisabled,
            AppearanceReason.EnergySaver or AppearanceReason.LowPower or AppearanceReason.Battery => WindowsBackdrop.Status.EnergySaver,
            AppearanceReason.ThermalCritical or AppearanceReason.ThermalSerious => WindowsBackdrop.Status.Thermal,
            // Hex says when an unfocused window's Acrylic goes off, once its fade has made the window opaque (FocusFromApplication)
            AppearanceReason.Inactive => WindowsBackdrop.Status.Inactive,
            _ => WindowsBackdrop.Status.Off
        };
        return (kind, pause);
    }

    /// <summary>Applies the resolver's native request. The backend reports when translucent drawing is ready.</summary>
    public bool UpdateBackdrop(bool selfTest)
    {
        if (selfTest || !OperatingSystem.IsWindows())
            return false;

        var (kind, pause) = BackdropRequest(Appearance);
        WindowsBackdrop.PreferSdr = true;
        WindowsBackdrop.FocusFromApplication = true;
        WindowsBackdrop.CleanAcrylic = kind == WindowsBackdrop.Kind.Acrylic && DecoratedFrame;
        WindowsBackdrop.Request(kind, pause);
        WindowsBackdrop.Status state = WindowsBackdrop.State;
        if (state != reportedBackdrop && state is not (WindowsBackdrop.Status.WaitingForSurface or WindowsBackdrop.Status.WaitingForFrame))
        {
            reportedBackdrop = state;
            Log.Info($"[Hex] Windows backdrop: {state}.");
        }

        bool active = (Appearance.Material is "acrylic" or "mica") && state == WindowsBackdrop.Status.Active;
        if (active == backdropActive)
            return false;

        backdropActive = active;
        return true;
    }

    /// <summary>In-app blur is available while Acrylic is active.</summary>
    public UIGlass? AcrylicPopup => !DecoratedFrame && AcrylicLook && HasWindowsBackdrop ? UIGlass.Acrylic : null;

    public static void ApplyTextSmoothing(string smoothing) =>
        GlyphSmoothing.Mode = smoothing switch
        {
            "subpixel" => TextSmoothing.Subpixel,
            "grayscale" => TextSmoothing.Grayscale,
            _ => TextSmoothing.Auto
        };

    public void ApplyHdr(bool selfTest)
    {
        bool hdr = Appearance.Hdr && !selfTest;
        if (IsCurrent && preferHdr == hdr && PostTarget.PreferHdrTargets == hdr)
            return;

        preferHdr = hdr;
        PostTarget.PreferHdrTargets = hdr;
        WindowManager.PreferHdr = hdr;
    }

    /// <summary>A light premultiplied tint across the window, including the gaps between panels.</summary>
    /// <param name="fallback">How opaque the focus fade has made the surfaces over Acrylic (<see cref="Fallback"/>), the window solid at 1.</param>
    public static Vector4 BackdropClear(Vector4 window, bool acrylicLook, float fallback = 0.0f)
    {
        float opacity = HexGlassFade.Solid(HexAcrylicLook.CLEAR, fallback);
        return acrylicLook ? (window * opacity) with { W = opacity } : Vector4.Zero;
    }

    /// <summary>The premultiplied clear for the live material under this window.</summary>
    public Vector4 WindowClear(Vector4 window) => AcrylicLook && Appearance?.BackdropLook is { } look
        ? look.Clear(Fallback) : BackdropClear(window, AcrylicLook, Fallback);

    // The window's tone and the text of the look last dressed, what a surface over Acrylic is made opaque enough for
    // (HexAcrylicLook.SurfaceOpacity). Both faces dress the one window
    private static Vector4 glassWindow = new(0.1f, 0.1f, 0.1f, 1.0f), glassText = Vector4.One;

    /// <summary>The accent-neutral tint over the native material for a navigation or command surface.</summary>
    /// <param name="fallback">How opaque the focus fade has made the surfaces over Acrylic (<see cref="Fallback"/>), solid at 1.</param>
    public static Vector4 BackdropTint(Vector4 surface, bool dark, bool acrylicLook, bool sidebar = false, float fallback = 0.0f)
    {
        // The navigation tint separates labels from windows moving underneath, even with a bright backdrop, and over
        // Acrylic it's never so clear its text goes under 4.5:1 on a white or a black desktop
        float opacity = acrylicLook
            ? dark ? (sidebar ? 0.70f : 0.66f) : (sidebar ? 0.63f : 0.55f)
            : sidebar ? 0.82f : dark ? 0.72f : 0.76f;
        if (acrylicLook)
            opacity = HexAcrylicLook.SurfaceOpacity(opacity, glassWindow, surface, glassText, dark);
        return surface with { W = acrylicLook ? HexGlassFade.Solid(opacity, fallback) : opacity };
    }

    /// <summary>The lights and the sparks, in a module of their own made now, so over whatever the scene has made.</summary>
    public void BuildEffects()
    {
        EffectsModule = compositor.CreateModule();
        EffectsModule.ShowInLayoutDebugger = false;
        EffectsModule.Interactive = false;

        // the light under, the sparks over it
        Lights = EffectsModule.Root.Add(new Lights());
        Sparks = EffectsModule.Root.Add(new Sparks());

        // What is behind the scene's UI only changes when the UI does, so the picture of it under its glass is kept
        compositor.GlassKeepsPicture = true;
    }

    /// <summary>
    /// What the two modes share of the effects put in force from the editor's settings: the popups' glass, how quickly the
    /// UI moves and scrolls, which of the lights are on, and nothing left flying or lit that is switched off.
    /// </summary>
    /// <param name="animationSpeed">How quickly the scene's UI moves, the settings' unless the scene has a say of its own (Dusk's terminal animations off is nothing moving).</param>
    public void ApplyEffects(HexSettings settings, float animationSpeed, bool selfTest)
    {
        currentFrame = this;
        compositor.PopupGlass = Glassy && !DecoratedFrame ? PopupGlass(settings) : AcrylicPopup;
        compositor.AnimationSpeed = animationSpeed;
        UIDrawList.Motion = animationSpeed > 0.0f;
        ApplyTextSmoothing(Appearance.TextSmoothing);
        ApplyHdr(selfTest);
        compositor.ScrollSpeed = settings.ScrollSpeed;
        compositor.MiddleScrollSpeed = settings.MiddleScrollSpeed;

        // How soon the screen shows what a hand did is the window's, both modes are drawn in the one
        if (GameEngine.Instance?.WindowManager is { } window)
        {
            if (!selfTest)
            {
                Volatile.Write(ref frameCeiling, Appearance.FrameCeiling);
                window.ApplicationFrameRateLimit = FrameRateLimit;
            }
            appliedLowLatency = settings.LowLatency;
            window.LowLatency = LowLatencyAllowed(settings.LowLatency, WindowManager.LegacyFramePacing);
        }

        lightEffects.CaretGlow = Appearance.CaretGlow;
        lightEffects.Spotlight = Appearance.Spotlight;
        lightEffects.Ripples = Appearance.Ripples;
        lightEffects.Trail = Appearance.Trail;

        if (Sparks is null)
            return;

        if (!Appearance.SaveSparks && !Appearance.TypingSparks)
            Sparks.Clear();
        if (!Appearance.DecorativeEffects)
            Lights.Clear();
    }

    // Legacy urgent frames can bypass the frame ceiling. Display-paced frames retain the ceiling and show the latest tick.
    internal static bool LowLatencyAllowed(bool selected, bool legacyPacing) => selected && !legacyPacing;

    /// <summary>Every tick with the effects on, the glow under the caret (or the cursor) and whatever follows the pointer.</summary>
    /// <param name="caret">Where the caret is in the effects' module, null while nothing is being typed into.</param>
    public void UpdateLights(Vector2? caret) =>
        lightEffects.Update(Lights, Sparks, EffectsModule.ToLocal(compositor.Pointer.Position), compositor.Pointer.Down, caret,
            compositor.Skin?.AccentColor ?? Vector4.One, compositor.Skin?.TextColor ?? Vector4.One);

    /// <summary>
    /// The window dressed for a skin, what both modes do the same way: its tone, the field of light under a veil of that
    /// tone on glass or the tone alone without, and the bars along its edges nothing of their own on it. Says what shape
    /// the skin makes the window, for the scene to dress its own middle by.
    /// </summary>
    /// <param name="glassy">Whether the glass is on.</param>
    /// <param name="clarity">How clear the glass is, less of the window's tone is laid over the light for clearer glass.</param>
    /// <param name="modeToggle">The Dawn and Dusk selector in the title bar, the mode that's on filled in a flush look.</param>
    /// <param name="bars">The bars that are the window's own surface, the title bar and Dawn's activity bar.</param>
    public HexFrameShape Dress(UISkin skin, bool glassy, float clarity, StatusBar statusBar, Button? modeToggle, params ReadOnlySpan<StackPanel> bars)
    {
        Vector4 card = skin.PanelColor with { W = 1.0f };
        bool square = skin.CornerRadius <= 0.0f;
        bool flush = DecoratedFrame || HexLooks.Flush(skin, glassy);
        Vector4 window = square ? card : skin.FieldColor with { W = 1.0f };

        // Acrylic in the look's own tone, and the surfaces over it as opaque as their text needs (HexAcrylicLook). The
        // system's layer was one grey for every dark theme and one off-white for every light one
        glassWindow = window;
        glassText = skin.TextColor with { W = 1.0f };
        if (OperatingSystem.IsWindows())
            WindowsBackdrop.AcrylicTint = Appearance?.ChosenMaterial == "acrylic"
                ? Appearance.BackdropLook?.SystemTint ?? HexAcrylicLook.SystemTint(window, skin.Palette.IsDark) : null;

        if (OperatingSystem.IsWindows() && GameEngine.Instance?.WindowManager.Host.Window is { } platformWindow)
            platformWindow.SetFrameAppearance(HexAppearance.FrameFor(skin.Palette.IsDark, window, skin.BorderColor, Appearance?.SystemColors == true));

        bool nativeBackdrop = HasWindowsBackdrop;
        Glow.Visible = !nativeBackdrop;
        Glow.UseSkin(skin);
        Glow.Veil = glassy ? window with { W = HexGlass.Veil(clarity) } : window;
        if (glassy && Appearance is { GlowStrength: var strength } && strength != 1.0f)
        {
            for (int i = 0; i < Glow.Blooms.Count; i++)
            {
                GlowBloom bloom = Glow.Blooms[i];
                Glow.Blooms[i] = bloom with { Color = bloom.Color with { W = bloom.Color.W * strength } };
            }
        }

        if (Appearance?.BackdropTint == true)
            window = Vector4.Lerp(window, WindowsBackdrop.InactiveTint(skin.Palette.IsDark), 0.25f);

        // The bars are the window and nothing of their own, and the status bar has no line between it and what's over it
        Vector4 none = nativeBackdrop
            ? BackdropTint(window, skin.Palette.IsDark, AcrylicLook, fallback: Fallback)
            : window with { W = 0.0f };
        foreach (StackPanel bar in bars)
        {
            bar.Color = none;
            bar.Glass = null;
            if ((DecoratedFrame || frameDecoration is not null) && bar is TitleBar title)
                decoratedTitle = title;
        }

        DressFrameDecoration();
        statusBar.Color = DecoratedFrame ? card : none;
        statusBar.Glass = null;
        statusBar.Hairline = flush;

        HexModeSwitch.Dress(modeToggle, skin, glassy);
        if (modeToggle?.Parent is StackPanel modes)
            modes.SurfaceStyle = DecoratedFrame ? "caption_controls" : string.Empty;
        var shape = new HexFrameShape(square, flush, window, card);
        Shape = shape;
        return shape;
    }

    /// <summary>The line under the title bar set for the skin and what's going, see <see cref="HexHorizon"/>. Made over <paramref name="root"/> the first time.</summary>
    public void UpdateHorizon(UIComponent root, UISkin skin, float under, float across, HexHorizonState state, float? progress, bool glassy = false) =>
        (horizon ??= new HexHorizon(root)).Update(skin, under, across, state, progress, glassy);
}
