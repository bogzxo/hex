using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Live visual self-test and screenshot showcase for Apple-isms interactions in the Fluid Glass look:
// 01_handoff, 02_quick_look_glass, 03_time_machine_scrubber, 04_macos_sheet,
// 05_split_proxy_and_swipe_peek, 06_safari_tab_overview, 07_spotlight_inline_calc,
// 08_quick_note_hot_corner, 09_lookup_popover, and 10_hdr_edr_inspector_and_split.
// Leaves the editor cleanly restored to its starting look, workspace, tags, and open document
// so subsequent suites (garbage, texts, dialogs, accessibility) see a pristine state.
internal sealed partial class DawnScene
{
    private static byte[] BuildSyntheticAuroraHdr(int width, int height)
    {
        var rgba = new float[width * height * 4];
        for (int y = 0; y < height; y++)
        {
            float ny = (float)y / Math.Max(1, height - 1);
            for (int x = 0; x < width; x++)
            {
                float nx = (float)x / Math.Max(1, width - 1);
                int idx = (y * width + x) * 4;

                // Deep twilight sky gradient
                float r = 0.03f + 0.05f * (1.0f - ny);
                float g = 0.05f + 0.08f * (1.0f - ny);
                float b = 0.14f + 0.16f * (1.0f - ny);

                // Saturated P3-like emerald aurora ribbon
                float wave1 = 0.42f + 0.14f * MathF.Sin(nx * MathF.Tau * 1.3f);
                float band1 = MathF.Exp(-MathF.Pow((ny - wave1) / 0.11f, 2.0f));
                r += -0.08f * band1 + 0.12f * band1;
                g += 1.45f * band1;
                b += 0.58f * band1;

                // Vibrant magenta/violet aurora curtain
                float wave2 = 0.62f + 0.12f * MathF.Cos(nx * MathF.Tau * 1.1f + 0.8f);
                float band2 = MathF.Exp(-MathF.Pow((ny - wave2) / 0.10f, 2.0f));
                r += 1.65f * band2;
                g += 0.12f * band2;
                b += 1.30f * band2;

                // Bright solar/aurora HDR core reaching 3.8x linear luminance
                float dx = (nx - 0.52f) * 1.4f;
                float dy = ny - 0.45f;
                float core = MathF.Exp(-(dx * dx + dy * dy) / 0.032f);
                r += 3.80f * core;
                g += 3.25f * core;
                b += 2.60f * core;

                rgba[idx] = MathF.Max(0.0f, r);
                rgba[idx + 1] = MathF.Max(0.0f, g);
                rgba[idx + 2] = MathF.Max(0.0f, b);
                rgba[idx + 3] = 1.0f;
            }
        }

        return HexHdrInspector.EncodeRadianceHdrRgbe(width, height, rgba, useRle: true);
    }

    private void TestAppleIsms(HexPointerScript test)
    {
        string demoFolder = Path.Combine(testFolder, "apple_demo");
        string csPath = Path.Combine(demoFolder, "PlayerController.cs");
        string horPath = Path.Combine(demoFolder, "hud.hor");
        string mdPath = Path.Combine(demoFolder, "README.md");
        string slangPath = Path.Combine(demoFolder, "GlassOptics.slang");
        string hdrPath = Path.Combine(demoFolder, "aurora_probe.hdr");

        void OpenTextOnce(string path)
        {
            if (OpenDocument(path) is { } existing)
                Show(existing);
            else
                OpenText(path, File.ReadAllText(path));
        }

        // Snapshot initial visual and workspace state for guaranteed restoration.
        string lookBefore = settings.Preset;
        string skinBefore = settings.EditorSkin;
        string themeBefore = settings.EditorTheme;
        string materialBefore = settings.Material;
        float blurBefore = settings.GlassBlur;
        float clarityBefore = settings.GlassClarity;
        float bendBefore = settings.GlassBend;
        bool effectsBefore = settings.DecorativeEffects;
        bool typingSparksBefore = settings.EffectTypingSparks;
        bool sparksBefore = settings.EffectSparks;
        bool caretGlowBefore = settings.EffectCaretGlow;
        bool spotlightBefore = settings.EffectSpotlight;
        bool ripplesBefore = settings.EffectRipples;
        bool trailBefore = settings.EffectTrail;
        float animationBefore = settings.UiAnimation;
        float glideBefore = settings.CaretGlide;

        HexDocument? initialDoc = null;
        HexSide initialSide = HexSide.Explorer;
        bool initialLeftShown = true;
        HexWorkspace? initialWorkspace = null;

        const string csVersion1 =
"""
using System.Numerics;

namespace Demo.Gameplay;

/// <summary>Smooth inertial player controller for side-scrolling arenas.</summary>
public sealed class PlayerController
{
    private const float MaxSpeed = 320.0f;
    private const float GroundAccel = 2200.0f;
    private const float AirControl = 0.55f;

    public Vector2 Position { get; private set; }
    public Vector2 Velocity { get; private set; }
    public bool Grounded { get; private set; } = true;

    public void Step(float inputX, bool jumpPressed, float dt)
    {
        float accel = Grounded ? GroundAccel : GroundAccel * AirControl;
        float targetVx = inputX * MaxSpeed;
        float delta = Math.Clamp(targetVx - Velocity.X, -accel * dt, accel * dt);
        Velocity = new Vector2(Velocity.X + delta, Velocity.Y);

        if (jumpPressed && Grounded)
        {
            Velocity = new Vector2(Velocity.X, 460.0f);
            Grounded = false;
        }

        Position += Velocity * dt;
    }
}
""";

        const string csVersion2 =
"""
using System.Numerics;

namespace Demo.Gameplay;

/// <summary>Smooth inertial player controller with coyote-time jumps and spring landings.</summary>
public sealed class PlayerController
{
    private const float MaxSpeed = 340.0f;
    private const float GroundAccel = 2400.0f;
    private const float AirControl = 0.62f;
    private const float CoyoteSeconds = 0.11f;

    public Vector2 Position { get; private set; }
    public Vector2 Velocity { get; private set; }
    public bool Grounded { get; private set; } = true;
    private float coyoteTimer;

    public void Step(float inputX, bool jumpPressed, float dt)
    {
        coyoteTimer = Grounded ? CoyoteSeconds : MathF.Max(0.0f, coyoteTimer - dt);

        float accel = Grounded ? GroundAccel : GroundAccel * AirControl;
        float targetVx = inputX * MaxSpeed;
        float delta = Math.Clamp(targetVx - Velocity.X, -accel * dt, accel * dt);
        Velocity = new Vector2(Velocity.X + delta, Velocity.Y);

        if (jumpPressed && coyoteTimer > 0.0f)
        {
            Velocity = new Vector2(Velocity.X, 480.0f);
            Grounded = false;
            coyoteTimer = 0.0f;
        }

        Position += Velocity * dt;
    }
}
""";

        const string csVersion3 =
"""
using System.Numerics;

namespace Demo.Gameplay;

/// <summary>
/// Smooth inertial player controller with coyote-time jumps, dash impulse,
/// and spring-damped landing recovery.
/// </summary>
public sealed class PlayerController
{
    private const float MaxSpeed = 360.0f;
    private const float GroundAccel = 2600.0f;
    private const float AirControl = 0.68f;
    private const float CoyoteSeconds = 0.12f;
    private const float DashImpulse = 640.0f;

    public Vector2 Position { get; private set; }
    public Vector2 Velocity { get; private set; }
    public bool Grounded { get; private set; } = true;
    public float LandingCompression { get; private set; }
    private float coyoteTimer;
    private float dashCooldown;

    public void Step(float inputX, bool jumpPressed, bool dashPressed, float dt)
    {
        coyoteTimer = Grounded ? CoyoteSeconds : MathF.Max(0.0f, coyoteTimer - dt);
        dashCooldown = MathF.Max(0.0f, dashCooldown - dt);

        float accel = Grounded ? GroundAccel : GroundAccel * AirControl;
        float targetVx = inputX * MaxSpeed;
        float delta = Math.Clamp(targetVx - Velocity.X, -accel * dt, accel * dt);
        Velocity = new Vector2(Velocity.X + delta, Velocity.Y);

        if (dashPressed && dashCooldown <= 0.0f && MathF.Abs(inputX) > 0.1f)
        {
            Velocity = new Vector2(MathF.Sign(inputX) * DashImpulse, Velocity.Y * 0.25f);
            dashCooldown = 0.45f;
        }

        if (jumpPressed && coyoteTimer > 0.0f)
        {
            Velocity = new Vector2(Velocity.X, 500.0f);
            Grounded = false;
            coyoteTimer = 0.0f;
        }

        Position += Velocity * dt;
        LandingCompression = MathF.Max(0.0f, LandingCompression - dt * 4.0f);
    }
}
""";

        const string hudLayout =
"""
#define layout

let hud_root = compositor.stack({
    direction: "horizontal",
    padding: vec(16, 12, 16, 12),
    spacing: 12
});

let health_card = compositor.panel({
    parent: hud_root,
    size: vec(220, 56),
    radius: 12,
    color: vec(0.11, 0.13, 0.18, 0.88)
});

let health_label = compositor.label({
    parent: health_card,
    text: "Player Health  100%"
});

let combo_badge = compositor.button({
    parent: hud_root,
    size: vec(120, 40),
    label: "Combo x4"
});
""";

        const string readmeMarkdown =
"""
# Arena Demo

Fluid Glass showcase workspace for **Hex** interactions.

- Inertial `PlayerController` with coyote-time jumps and dash impulse
- Concentric HIDL HUD layout in `hud.hor`
- Finder color tags, Tab Overview Exposé, and Spotlight calculator

```csharp
var controller = new PlayerController();
controller.Step(inputX: 1.0f, jumpPressed: true, dashPressed: false, dt: 1f / 60f);
```
""";

        const string glassOpticsSlang =
"""
// Liquid Glass Fresnel refraction & specular rim shader
// Accent tint: #0A84FF (macOS system blue)
// Fallback literal: vec(0.04, 0.52, 1.0, 1.0)

struct GlassParams
{
    float4 tintColor;
    float ior;
    float rimSharpness;
    float blurRadius;
};

float3 ComputeFresnelRim(float3 viewDir, float3 normal, float3 accentTint, float sharpness)
{
    float ndotv = saturate(dot(normal, viewDir));
    float fresnel = pow(1.0 - ndotv, sharpness);
    return lerp(float3(1.0, 1.0, 1.0), accentTint, 0.35) * fresnel;
}

float4 SampleLiquidGlass(Texture2D backdrop, SamplerState linearClamp, float2 uv, float2 bendOffset, GlassParams p)
{
    float4 refracted = backdrop.Sample(linearClamp, uv + bendOffset * (p.ior - 1.0));
    float3 tinted = lerp(refracted.rgb, p.tintColor.rgb, p.tintColor.a * 0.24);
    return float4(tinted, 1.0);
}
""";

        test.Run(() =>
        {
            initialDoc = document;
            initialSide = Side;
            initialLeftShown = left.Shown;
            initialWorkspace = explorer.workspace;

            if (Directory.Exists(demoFolder))
                Directory.Delete(demoFolder, recursive: true);
            Directory.CreateDirectory(demoFolder);

            File.WriteAllText(csPath, csVersion3);
            File.WriteAllText(horPath, hudLayout);
            File.WriteAllText(mdPath, readmeMarkdown);
            File.WriteAllText(slangPath, glassOpticsSlang);
            File.WriteAllBytes(hdrPath, BuildSyntheticAuroraHdr(128, 80));

            // Seed earlier versions only (csVersion3 on disk is Now) so snapshot 1 shows rich +added / -removed word diffs.
            DateTime now = DateTime.Now;
            HexLocalHistory.Keep(LocalHistoryRoot, csPath, csVersion1, now.AddMinutes(-24));
            HexLocalHistory.Keep(LocalHistoryRoot, csPath, csVersion2, now.AddMinutes(-9));

            // Switch to Fluid Glass look to showcase liquid refraction, specular rims, and concentric islands.
            PickLook(HexLooks.Fluid);

            explorer.OpenFolder(demoFolder);
            explorer.workspace.Expanded.Add(demoFolder);
            SetFinderTags(csPath, HexFinderTag.Blue | HexFinderTag.Orange);
            SetFinderTags(horPath, HexFinderTag.Purple);
            SetFinderTags(mdPath, HexFinderTag.Green);
            SetFinderTags(slangPath, HexFinderTag.Red);
            ShowSide(HexSide.Explorer);
            Open(csPath);
            SwitchView(HexView.Code);
            Engine.WindowManager.RequestFrames();
        });
        test.WaitFor(() => compositor.GlassDrawn.Panes > 0 && Near(center.Bounds.Height, left.Bounds.Height, 2.0f) && docTabs.Tabs.Any(t => t.Title.Contains("PlayerController", StringComparison.Ordinal)), 5.0f);
        test.Settle(0.35f);

        // 1. Continuity Handoff chip
        test.Run(() => OfferHandoff("MacBook Pro · hud.hor", "radio-tower", new Vector4(0.35f, 0.72f, 0.98f, 1.0f), () => { }, 30.0f));
        test.Settle(0.35f);
        test.Run(() => Shot("01_handoff"));
        test.Run(ClearHandoff);

        // 2. Quick Look Glass Preview (C# source + .hor layout summary)
        test.Run(() =>
        {
            left.Show(true, instantly: true);
            Side = HexSide.Explorer;
            if (ExplorerRowOf(csPath, folder: false) is { } csRow)
                sideTree.Selected = csRow;
            ToggleQuickLook(csPath);
        });
        test.Settle(0.45f);
        test.Check("apple-isms: Quick Look glass preview opens for selected C# file", () => IsQuickLookOpen);
        test.Run(() => Shot("02_quick_look_glass"));
        test.Settle(0.35f);

        test.Run(() =>
        {
            CloseQuickLook();
            ToggleQuickLook(horPath);
        });
        test.Settle(0.3f);
        test.Check("apple-isms: Quick Look scrubs cleanly to .hor layout summary", () => IsQuickLookOpen);
        test.Run(() =>
        {
            CloseQuickLook();
            ToggleQuickLook(mdPath);
        });
        test.Settle(0.3f);
        test.Check("apple-isms: Markdown Quick Look opens in Rendered mode", () => IsQuickLookOpen && !QuickLookMarkdownSource);
        test.Run(ToggleQuickLookMarkdownMode);
        test.Settle(0.2f);
        test.Check("apple-isms: Markdown Quick Look toggles Rendered/Source cleanly", () => IsQuickLookOpen && QuickLookMarkdownSource);
        test.Run(ToggleQuickLookMarkdownMode);
        test.Settle(0.2f);
        test.Check("apple-isms: Markdown Quick Look toggles back to Rendered cleanly", () => IsQuickLookOpen && !QuickLookMarkdownSource);
        test.Run(CloseQuickLook);
        test.Settle(0.25f);
        test.Check("apple-isms: Quick Look closes cleanly", () => !IsQuickLookOpen);

        // 3. Time Machine Local History Scrubber
        test.Run(() =>
        {
            Open(csPath);
            ShowTimeMachine();
        });
        test.Settle(0.25f);
        test.Run(() => SelectTimeMachineSnapshot(1));
        test.Settle(0.45f);
        test.Check("apple-isms: Time Machine opens with seeded local history snapshots", () =>
            IsTimeMachineOpen && TimeMachineSnapshotCount >= 2);
        test.Run(() => Shot("03_time_machine_scrubber"));
        test.Settle(0.35f);
        bool timeMachineClosedSync = false;
        test.Run(() =>
        {
            CloseTimeMachine();
            timeMachineClosedSync = !IsTimeMachineOpen;
        });
        test.Check("apple-isms: Time Machine CloseTimeMachine sets IsTimeMachineOpen=false synchronously", () => timeMachineClosedSync);
        test.Settle(0.45f);
        test.Check("apple-isms: Time Machine exit animation detaches cleanly", () => !IsTimeMachineOpen && !IsTimeMachineClosing);

        // 4. macOS Top-Anchored Sheet & Validation Head-Shake
        UIDialog? sheet = null;
        test.Run(() =>
        {
            sheet = UIDialog.ShowSheet(
                chrome,
                "Unsaved Changes",
                "Do you want to save PlayerController.cs before closing?",
                new DialogChoice("Save"),
                new DialogChoice("Don't Save", Risky: true),
                new DialogChoice("Cancel"));
        });
        test.Settle(0.45f);
        test.Check("apple-isms: macOS sheet dialog presents anchored beneath the title bar", () =>
            sheet is { IsOpen: true, IsSheet: true });
        test.Run(() => Shot("04_macos_sheet"));
        test.Settle(0.35f);
        test.Run(() => sheet?.Shake());
        test.Settle(0.4f);
        test.Run(() => sheet?.Close());
        test.WaitFor(() => chrome.Dialog is null, 2.0f);

        // 5. Split View + TitleBar Proxy Ancestor Menu + Safari Swipe History Edge Peek
        test.Run(() =>
        {
            Open(csPath);
            HexDocument? csDoc = OpenDocument(csPath);
            OpenTextOnce(horPath);
            HexDocument? horDoc = OpenDocument(horPath);
            if (csDoc is not null && horDoc is not null)
            {
                Show(csDoc);
                OpenToSide(horDoc);
                Show(csDoc);
            }

            Remember(placesBack, new HexPlace(horPath, 8, 0));
            PreviewSwipePlace(back: true, pullUnits: 64.0f);

            if (top is TitleBar bar)
            {
                Vector2 menuPoint = !bar.ProxyBounds.IsEmpty
                    ? new Vector2(bar.ProxyBounds.Min.X, bar.ProxyBounds.Min.Y)
                    : new Vector2(bar.Bounds.Center.X, bar.Bounds.Min.Y);
                bar.OnProxyMenu?.Invoke(menuPoint);
            }
        });
        test.Settle(0.45f);
        test.Check("apple-isms: split view and Safari swipe peek card render cleanly", () =>
            Split && swipePeekOverlay is { Visible: true });
        test.Run(() => Shot("05_split_proxy_and_swipe_peek"));
        test.Settle(0.35f);

        test.Run(() =>
        {
            PreviewSwipePlace(back: true, pullUnits: 0.0f);
            (chrome.Popup as ContextMenu)?.Close();
            Unsplit();
        });
        test.Settle(0.25f);

        // Vertical Glass Dock wave magnification stability check.
        Button? dockBtn = null;
        test.Run(() => dockBtn = layout.Get<Button>("act_explorer"));
        test.Hover(() => dockBtn is { Module: { } m } ? m.ToWorld(dockBtn.Bounds.Center) : default);
        test.Settle(0.25f);
        test.Check("apple-isms: Glass Dock wave magnification elevates hovered activity button cleanly", () =>
            dockBtn is not null && dockBtn.VisualScale.X >= 1.0f && dockBtn.VisualScale.X <= 1.30f);
        test.Hover(() => chrome.ToWorld(chrome.Frame.Center));
        test.Settle(0.35f);
        test.Run(ResetDockMagnify);
        test.Check("apple-isms: Glass Dock wave magnification settles back to neutral scale", () =>
            dockBtn is not null && dockBtn.VisualScale == Vector2.One && dockBtn.VisualOffset == Vector2.Zero);

        // ActivityDockPill vertical spring movement check.
        float pillYBefore = 0.0f;
        test.Run(() =>
        {
            ShowSide(HexSide.Explorer);
            pillYBefore = DockPill?.CurrentY ?? 0.0f;
            ShowSide(HexSide.Search);
        });
        test.Settle(0.35f);
        test.Check("apple-isms: ActivityDockPill smoothly tracks active dock button vertically", () =>
            DockPill is { IsInitialized: true } && MathF.Abs(DockPill.CurrentY - pillYBefore) > 8.0f);
        test.Run(() => ShowSide(HexSide.Explorer));
        test.Settle(0.3f);

        // Stage Focus Mode toggle verification (Shift+Alt+Z; verifies center chrome spring, top/statusBar visibility, and sidebar restore).
        bool leftBeforeFocus = true;
        float insetBeforeFocus = 0.0f;
        test.Run(() =>
        {
            left.Show(true, instantly: true);
            leftBeforeFocus = left.Shown;
            insetBeforeFocus = center.Inset;
            ToggleFocusMode();
        });
        test.Settle(0.45f);
        test.Check("apple-isms: Stage Focus Mode springs center framing and keeps top/status bar visible", () =>
            IsFocusMode && !left.Shown && top.Visible && statusBar.Visible && center.Inset > insetBeforeFocus + 4.0f);
        test.Run(ToggleFocusMode);
        test.Settle(0.45f);
        test.Check("apple-isms: Stage Focus Mode exits cleanly and restores sidebar and framing", () =>
            !IsFocusMode && left.Shown == leftBeforeFocus && top.Visible && statusBar.Visible && MathF.Abs(center.Inset - insetBeforeFocus) < 1.0f);

        // CodeEditor Find Bar match navigation & bounce trigger verification.
        test.Run(() =>
        {
            Open(csPath);
            SwitchView(HexView.Code);
            codeEditing.FindInFile();
            codeEditing.findBox.Text = "Velocity";
            codeEditing.findBox.OnChanged?.Invoke("Velocity");
            codeEditing.FindStep(forward: true);
        });
        test.Settle(0.25f);
        test.Check("apple-isms: Find bar match step selects single-line match and triggers match pulse", () =>
            codeEditing.FindBarOpen && code.FoundCount >= 2 && code.Document.HasSelection && code.Document.SelectionStart.Line == code.Document.SelectionEnd.Line);
        test.Run(codeEditing.CloseFindBar);
        test.Settle(0.2f);

        // AnimationSpeed == 0 instant settle verification across overlays.
        bool instantCloseDetached = false;
        test.Run(() =>
        {
            float savedSpeed = compositor.AnimationSpeed;
            compositor.AnimationSpeed = 0.0f;
            ShowTimeMachine();
            CloseTimeMachine();
            ShowQuickNote();
            CloseQuickNote();
            instantCloseDetached = !IsTimeMachineOpen && !IsTimeMachineClosing && !IsQuickNoteOpen && !IsQuickNoteClosing;
            compositor.AnimationSpeed = savedSpeed;
        });
        test.Check("apple-isms: AnimationSpeed == 0 settles and detaches overlays immediately", () => instantCloseDetached);

        // 6. Safari Tab Overview Exposé Grid (4 distinct documents, filter bar clear of TitleBar)
        test.Run(() =>
        {
            Open(csPath);
            OpenTextOnce(horPath);
            Open(mdPath);
            Open(slangPath);
            Open(csPath);
            ShowTabOverview();
        });
        test.Settle(0.45f);
        test.Check("apple-isms: Safari Tab Overview opens with 4 distinct cards clear of the TitleBar", () =>
            IsTabOverviewOpen
            // The four opened, each once (csPath twice), among whatever tabs suites before this one left open
            && TabOverviewCardCount >= 4
            && new[] { csPath, horPath, mdPath, slangPath }.All(path =>
                tabOverviewFiltered.Count(doc => doc.Path is { } open && PlatformPaths.Same(open, path)) == 1)
            && tabOverviewTopBar is not null
            && tabOverviewTopBar.Bounds.Max.Y <= top.Bounds.Min.Y + 1.0f);
        test.Run(() => Shot("06_safari_tab_overview"));
        test.Settle(0.35f);
        test.Run(CloseTabOverview);
        test.Settle(0.3f);
        test.Check("apple-isms: Safari Tab Overview closes cleanly", () => !IsTabOverviewOpen);

        // A click on what's on a card (its title, its preview) is a click on the card, it switches to that tab. The filled
        // header and body stopped the pointer, only the card's bare edge did. The close button closes and switches nothing
        HexDocument? clickedFor = null;
        TabOverviewCardPanel? OtherCard() => tabOverviewCards.FirstOrDefault(card => card.Document is { } doc && !ReferenceEquals(doc, document));
        Label? TitleOf(TabOverviewCardPanel? card) => card is null ? null : Descendants(card).OfType<Label>().FirstOrDefault();
        UIComponent? BodyOf(TabOverviewCardPanel? card) => card is null ? null : Descendants(card).OfType<TabCardSurface>().LastOrDefault();

        test.Run(ShowTabOverview);
        test.Settle(0.45f);
        test.Run(() => clickedFor = OtherCard()?.Document);
        test.Click(At(() => TitleOf(OtherCard())));
        test.Settle(0.35f);
        test.Check("apple-isms: a click on a card's title switches to its tab", () =>
            clickedFor is not null && ReferenceEquals(document, clickedFor) && !IsTabOverviewOpen);

        test.Run(ShowTabOverview);
        test.Settle(0.45f);
        test.Run(() => clickedFor = OtherCard()?.Document);
        test.Click(At(() => BodyOf(OtherCard())));
        test.Settle(0.35f);
        test.Check("apple-isms: a click in the middle of a card's preview switches to its tab", () =>
            clickedFor is not null && ReferenceEquals(document, clickedFor) && !IsTabOverviewOpen);

        HexDocument? shownBefore = null;
        int cardsBefore = 0;
        test.Run(ShowTabOverview);
        test.Settle(0.45f);
        // A tab with nothing unsaved, closing one with changes asks first. Its card found by its document each time, the
        // grid is made again as the tab goes
        test.Run(() =>
        {
            shownBefore = document;
            clickedFor = tabOverviewCards.Select(card => card.Document).FirstOrDefault(doc =>
                doc is not null && !ReferenceEquals(doc, document) && !doc.Modified && !doc.CodeEdited);
            cardsBefore = TabOverviewCardCount;
        });
        test.Click(At(() => tabOverviewCards.FirstOrDefault(card => ReferenceEquals(card.Document, clickedFor)) is { } card
            ? Descendants(card).OfType<Button>().FirstOrDefault() : null));
        test.Settle(0.35f);
        test.Check("apple-isms: a card's close button closes its tab and switches to nothing", () =>
        {
            bool ok = ReferenceEquals(document, shownBefore) && clickedFor is not null && !documents.Contains(clickedFor)
                && IsTabOverviewOpen && TabOverviewCardCount < cardsBefore;
            if (!ok)
                Console.WriteLine($"[Hex self-test]   close: target {clickedFor?.Name ?? "none"} still open {clickedFor is not null && documents.Contains(clickedFor)}, " +
                    $"shown {document.Name} (was {shownBefore?.Name}), overview {IsTabOverviewOpen}, cards {cardsBefore} -> {TabOverviewCardCount}, dialog {chrome.Dialog is { IsOpen: true }}");
            return ok;
        });
        test.Run(CloseTabOverview);
        test.Settle(0.3f);

        // The Agents panel's full picture: its bar under the window's title bar, where the caption took the pointer, and a
        // press on its buttons acts
        string picturePath = Path.Combine(Hex.Core.HexHost.ProgramFolder, HexFrame.USUAL_BACKDROP);
        HexPictureView? FullView() => pictureFull is null ? null : Descendants(pictureFull).OfType<HexPictureView>().FirstOrDefault();
        Button? PictureTool(string icon) => pictureFull is null ? null : Descendants(pictureFull).OfType<Button>().FirstOrDefault(button => button.Icon == icon);
        float zoomBefore = 0.0f;
        test.Run(() => ShowPictureFull(picturePath));
        test.Settle(0.35f);
        test.Run(() => zoomBefore = FullView()?.Shown ?? 0.0f);
        test.Check("apple-isms: the full picture's bar is under the window's title bar", () =>
            PictureTool("zoom-in") is { Module: not null } tool && top.Module is not null
            && tool.Module.ToWorld(tool.Bounds.Max).Y <= top.Module.ToWorld(top.Bounds.Min).Y + 0.5f);
        test.Click(At(() => PictureTool("zoom-in")));
        test.Settle(0.35f);
        test.Check("apple-isms: a click on the full picture's zoom in zooms it", () => FullView() is { } view && view.Shown > zoomBefore);
        test.Click(At(() => PictureTool("close")));
        test.Settle(0.25f);
        test.Check("apple-isms: and its cross puts it away", () => pictureFull is null);
        test.Run(() => pictureFull?.Parent?.Remove(pictureFull));

        // 7. Spotlight Inline Calculator inside Command Palette
        test.Run(() =>
        {
            CommandPalette();
            if (textDialog is { IsOpen: true } palette)
            {
                TextBox? box = Descendants(palette.Body).OfType<TextBox>().FirstOrDefault();
                if (box is not null)
                {
                    box.Text = "1024 * 64";
                    box.OnChanged?.Invoke(box.Text);
                }
            }
        });
        test.Settle(0.4f);
        test.Check("apple-isms: Spotlight inline calculator row appears at row 0 of Command Palette", () =>
            textDialog is { IsOpen: true } palette
            && Descendants(palette.Body).OfType<ListBox>().FirstOrDefault() is { Items.Length: > 0 } list
            && list.Items[0].StartsWith("__spotlight:65536", StringComparison.Ordinal));
        test.Run(() => Shot("07_spotlight_inline_calc"));
        test.Settle(0.35f);
        test.Run(() => textDialog?.Close());
        test.WaitFor(() => chrome.Dialog is null, 2.0f);
        test.Check("apple-isms: Spotlight inline evaluator clears when Command Palette closes", () =>
            UIChooser.OnInlineEvaluate is null);

        // 8. macOS Quick Note Floating Scratchpad with Jump-Back Code Link Chips
        test.Run(() =>
        {
            Open(csPath);
            SwitchView(HexView.Code);
            document.Editor.GoTo(23, 0);
            ShowQuickNote();
            SetQuickNoteText("Tune dash impulse & landing compression recovery:");
            AppendActiveCodeLinkToQuickNote();
        });
        test.Settle(0.45f);
        test.Check("apple-isms: Quick Note opens with clickable [PlayerController.cs:24] link chip", () =>
            IsQuickNoteOpen && QuickNoteLinkCount >= 1);
        test.Run(() => Shot("08_quick_note_hot_corner"));
        test.Settle(0.35f);
        test.Run(CloseQuickNote);
        test.Settle(0.3f);
        test.Check("apple-isms: Quick Note closes cleanly", () => !IsQuickNoteOpen);

        // 9. macOS Look Up Popover on Hex Color Literal (#0A84FF in GlassOptics.slang)
        test.Run(() =>
        {
            Open(slangPath);
            SwitchView(HexView.Code);
            int targetLine = 1;
            int targetCol = 18;
            for (int i = 0; i < document.Editor.Document.LineCount; i++)
            {
                int found = document.Editor.Document.LineAt(i).IndexOf("#0A84FF", StringComparison.Ordinal);
                if (found >= 0)
                {
                    targetLine = i;
                    targetCol = found + 2;
                    break;
                }
            }
            document.Editor.GoTo(targetLine, targetCol);
        });
        test.Settle(0.2f);
        test.Run(ShowLookUp);
        test.Settle(0.45f);
        test.Check("apple-isms: Look Up popover opens on #0A84FF with color swatch breakdown", () =>
            IsLookUpOpen && LookUpIsColor);
        test.Run(() => Shot("09_lookup_popover"));
        test.Settle(0.35f);
        test.Run(CloseLookUp);
        test.Settle(0.35f);
        test.Check("apple-isms: Look Up popover closes cleanly", () => !IsLookUpOpen && !IsLookUpClosing);

        // 10. HDR / EDR Asset Inspector + 50% SDR | HDR Split-Wipe & Telemetry Showcase
        test.Run(() =>
        {
            Open(hdrPath);
            if (imagePicture is not null)
            {
                imagePicture.HdrInspectorOpen = true;
                imagePicture.Inspector.DisplayHeadroom = 2.5f;
                imagePicture.Inspector.SdrWhiteNits = 203.0f;
                imagePicture.Inspector.SplitCompare = true;
                imagePicture.Inspector.SplitRatio = 0.5f;
                imagePicture.Inspector.ExposureEv = 0.0f;
            }
            Engine.WindowManager.RequestFrames();
        });
        test.WaitFor(() => imageView.Visible && imagePicture.Inspector.Source is { IsHdrAsset: true, Width: 128, Height: 80 }, 4.0f);
        test.Hover(() => chrome.ToWorld(imagePicture.Bounds.Center));
        test.Settle(0.45f);
        test.Check("apple-isms: HDR/EDR inspector renders synthetic Radiance .hdr with 50% SDR | HDR split-wipe", () =>
            imageView.Visible
            && imagePicture.HdrInspectorOpen
            && imagePicture.Inspector.SplitCompare
            && MathF.Abs(imagePicture.Inspector.SplitRatio - 0.5f) < 0.01f
            && imagePicture.Inspector.Source is { PeakFactor: >= 3.5f });
        test.Run(() => Shot("10_hdr_edr_inspector_and_split"));
        test.Settle(0.35f);
        test.Run(() =>
        {
            imagePicture.Inspector.SplitCompare = false;
            imagePicture.HdrInspectorOpen = false;
            SetHdrSplitPreview(false);
            if (OpenDocument(hdrPath) is { } hdrDoc)
            {
                Show(hdrDoc);
                CloseNow();
            }
        });
        test.Settle(0.25f);

        // Full cleanup and state restoration.
        test.Run(() =>
        {
            SetHdrSplitPreview(false);
            PreviewSwipePlace(back: true, pullUnits: 0.0f);
            (chrome.Popup as ContextMenu)?.Close();
            chrome.Dialog?.Close();
            CloseQuickLook();
            CloseTimeMachine();
            CloseTabOverview();
            CloseQuickNote();
            CloseLookUp();
            ExitFocusMode();
            ResetDockMagnify();
            top.Opacity = 1.0f;
            statusBar.Opacity = 1.0f;
            UIChooser.OnInlineEvaluate = null;
            explorer.workspace.FileTags.Clear();
            ClearHandoff();
            HexModeSwitch.SetHandoff(modeToggle, null, null, null, null);
            Unsplit();

            foreach (UINotification card in toasts.Cards.ToList())
                card.Close();

            foreach (HexDocument open in documents.ToList())
            {
                if (open.Path is { } path && PlatformPaths.IsUnder(path, demoFolder))
                {
                    Show(open);
                    CloseNow();
                }
            }

            if (initialDoc is not null && documents.Contains(initialDoc))
                Show(initialDoc);

            if (initialWorkspace is not null)
                explorer.workspace = initialWorkspace;
            Side = initialSide;
            left.Show(initialLeftShown, instantly: true);
            treeDirty = true;

            settings.Preset = lookBefore;
            settings.EditorSkin = skinBefore;
            settings.EditorTheme = themeBefore;
            settings.Material = materialBefore;
            settings.GlassBlur = blurBefore;
            settings.GlassClarity = clarityBefore;
            settings.GlassBend = bendBefore;
            settings.DecorativeEffects = effectsBefore;
            settings.EffectTypingSparks = typingSparksBefore;
            settings.EffectSparks = sparksBefore;
            settings.EffectCaretGlow = caretGlowBefore;
            settings.EffectSpotlight = spotlightBefore;
            settings.EffectRipples = ripplesBefore;
            settings.EffectTrail = trailBefore;
            settings.UiAnimation = animationBefore;
            settings.CaretGlide = glideBefore;
            UseEditorSkin(skinBefore, themeBefore, save: false);
            ApplyEffects();

            try
            {
                if (Directory.Exists(demoFolder))
                    Directory.Delete(demoFolder, recursive: true);
            }
            catch (IOException)
            { }
        });
        test.Settle(0.35f);
    }
}
