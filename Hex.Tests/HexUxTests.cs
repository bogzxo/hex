using System.Numerics;
using Hex.Core;
using Hex.Shell;
using Horizon.Engine;
using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Tests;

public class HexUxTests
{
    [Fact]
    public void Shared_motion_off_and_terminal_motion_off_both_disable_pane_animation_without_changing_preferences()
    {
        using var panel = new TerminalPanel();
        var terminal = new TerminalSettings(null) { Animations = true, AnimationTime = 0.16f, CursorGlide = 0.06f };
        HexMotion.Apply(panel, terminal, 0);
        Assert.False(panel.Animated);
        Assert.Equal(0, panel.CursorGlide);
        Assert.True(terminal.Animations);
        Assert.Equal(0.16f, terminal.AnimationTime);
        HexMotion.Apply(panel, terminal, 2);
        Assert.True(panel.Animated);
        Assert.Equal(0.08f, panel.AnimationTime);
        Assert.Equal(0.06f, panel.CursorGlide);
        terminal.Animations = false;
        HexMotion.Apply(panel, terminal, 1);
        Assert.False(panel.Animated);
        Assert.Equal(0, panel.CursorGlide);
    }

    [Fact]
    public void New_settings_are_the_solstice_look_and_reset_values()
    {
        var settings = new HexSettings(null);
        Assert.Equal(HexSettings.USUAL_LOOK, HexLooks.Solstice.Name);
        Assert.Equal(HexLooks.Solstice.Name, HexLooks.Current(settings, AppearanceMigration.Match)?.Name);
        Assert.Equal(HexSettings.USUAL_THEME, settings.EditorTheme);
        Assert.Equal("solid", settings.Material);
        Assert.Equal(1, settings.UiAnimation);
        Assert.Equal(0, settings.CaretGlide);
        foreach (string key in HexLooks.Flat.Values.Keys)
            Assert.True(SettingValues.Same(HexLooks.Get(settings, key, ""), EditorSettingsCatalog.Usual.GetValueOrDefault(key)), key);
    }

    [Fact]
    public void Flat_clears_effects_and_caret_glide_after_an_animated_look()
    {
        var settings = new HexSettings(null);
        HexLooks.Apply(HexLooks.Fluid, settings);
        settings.EffectSparks = settings.EffectTrail = settings.EffectRipples = true;
        HexLooks.Apply(HexLooks.Flat, settings);
        Assert.Equal(HexLooks.FLAT, HexLooks.Current(settings, "")?.Name);
        Assert.False(settings.EffectSparks || settings.EffectTrail || settings.EffectRipples || settings.EffectCaretGlow);
        Assert.Equal(1, settings.UiAnimation);
        Assert.Equal(0, settings.CaretGlide);
    }

    [Fact]
    public void Saved_appearance_survives_the_new_install_defaults()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-ux-settings-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string path = Path.Combine(folder, "settings.hor");
            var original = new HexSettings(path);
            HexLooks.Apply(HexLooks.Fluid, original);
            original.UiAnimation = 1.5f;
            original.CaretGlide = 0.08f;
            Assert.Null(original.Save());
            var restored = new HexSettings(path);
            Assert.Equal("glass", restored.Material);
            Assert.Equal(1.5f, restored.UiAnimation);
            Assert.Equal(0.08f, restored.CaretGlide);
            Assert.Equal(HexLooks.FLUID, restored.Preset);
        }
        finally { Directory.Delete(folder, true); }
    }

    [Theory]
    [InlineData(HexFace.Dawn)]
    [InlineData(HexFace.Noon)]
    [InlineData(HexFace.Dusk)]
    public void Face_selector_marks_current_and_the_others_take_you_there(HexFace current)
    {
        var bar = new TitleBar();
        var picked = new List<HexFace>();
        Button any = HexModeSwitch.Add(bar, current, picked.Add);
        var row = Assert.IsType<StackPanel>(Assert.Single(bar.Children));
        Assert.Same(row, any.Parent);
        Assert.Equal(Horizon.Rendering.Origin.Right, row.Anchor);
        var buttons = row.Children.Cast<Button>().ToArray();
        Assert.Equal(new[] { "Dawn", "Agentic", "Dusk" }, buttons.Select(button => button.Label));
        Button active = Assert.Single(buttons, button => button.Selected);
        Assert.Equal(current.Name(), active.Label);
        Assert.Null(active.OnPressed);
        foreach (Button other in buttons.Where(button => !button.Selected))
            other.OnPressed!();
        Assert.Equal(Enum.GetValues<HexFace>().Where(face => face != current), picked);

        // Dawn and Noon trade places on the same row
        HexFace next = current == HexFace.Noon ? HexFace.Dawn : HexFace.Noon;
        HexModeSwitch.Select(any, next, picked.Add);
        Assert.Equal(next.Name(), Assert.Single(buttons, button => button.Selected).Label);
    }

    [Fact]
    public void Returning_from_a_mode_does_not_focus_a_control_on_an_inactive_tab()
    {
        var compositor = new UICompositor(new Camera2D(new System.Numerics.Vector2(800, 600)));
        UIModule module = compositor.CreateModule();
        var tabs = module.AddComponent(new TabPanel { Tabs = ["First", "Second"] });
        TextBox first = tabs.Add(new TextBox());
        tabs.Add(new TextBox());
        tabs.Selected = 1;

        Assert.False(HexModeSwitch.RestoreFocus(compositor, first));
        Assert.Null(compositor.Focus);

        tabs.Selected = 0;
        Assert.True(HexModeSwitch.RestoreFocus(compositor, first));
        Assert.Same(first, compositor.Focus);

        compositor.RemoveModule(module);
    }

    [Fact]
    public void Active_mode_pill_ink_achieves_wcag_aa_contrast_across_solstice_and_glass_looks()
    {
        var solsticeField = new Vector4(0.094f, 0.090f, 0.122f, 1.0f);
        var solsticePanel = new Vector4(0.125f, 0.122f, 0.165f, 1.0f);
        var solsticeText = new Vector4(0.925f, 0.914f, 0.949f, 1.0f);
        var dayField = Vector4.One;
        var dayPanel = new Vector4(0.957f, 0.949f, 0.969f, 1.0f);
        var dayText = new Vector4(0.118f, 0.106f, 0.161f, 1.0f);
        var graphiteField = new Vector4(0.085f, 0.090f, 0.100f, 1.0f);
        var graphitePanel = new Vector4(0.115f, 0.120f, 0.132f, 1.0f);
        var graphiteText = new Vector4(0.910f, 0.920f, 0.940f, 1.0f);

        (string Name, Vector4 Field, Vector4 Panel, Vector4 Accent, Vector4 Text, bool Dark, bool LightField, bool Glassy)[] cases =
        [
            ("Solstice Dawn", solsticeField, solsticePanel, new(0.784f, 0.439f, 0.227f, 1.0f), solsticeText, true, false, false),
            ("Solstice Agentic", solsticeField, solsticePanel, new(0.263f, 0.485f, 0.505f, 1.0f), solsticeText, true, false, false),
            ("Solstice Dusk", solsticeField, solsticePanel, new(0.663f, 0.608f, 1.000f, 1.0f), solsticeText, true, false, false),
            ("Solstice Day Dawn", dayField, dayPanel, new(0.659f, 0.290f, 0.000f, 1.0f), dayText, false, true, false),
            ("Solstice Day Agentic", dayField, dayPanel, new(0.110f, 0.490f, 0.510f, 1.0f), dayText, false, true, false),
            ("Solstice Day Dusk", dayField, dayPanel, new(0.353f, 0.271f, 0.820f, 1.0f), dayText, false, true, false),
            ("Graphite Flat", graphiteField, graphitePanel, new(0.320f, 0.630f, 1.000f, 1.0f), graphiteText, true, false, false),
            ("Fluid/Frosted Glass (Solstice Dawn)", solsticeField, solsticePanel, new(0.784f, 0.439f, 0.227f, 1.0f), solsticeText, true, false, true),
            ("Fluid/Frosted Glass (Solstice Agentic)", solsticeField, solsticePanel, new(0.263f, 0.485f, 0.505f, 1.0f), solsticeText, true, false, true),
            ("Fluid/Frosted Glass (Solstice Day Dawn)", dayField, dayPanel, new(0.659f, 0.290f, 0.000f, 1.0f), dayText, false, true, true),
            ("Fluid/Frosted Glass (Solstice Day Agentic)", dayField, dayPanel, new(0.110f, 0.490f, 0.510f, 1.0f), dayText, false, true, true),
        ];

        foreach (var entry in cases)
        {
            Vector4 surface = HexModeSwitch.ActivePillSurface(entry.Field, entry.Panel, entry.Accent, cornerRadius: 6.0f, glassy: entry.Glassy);
            Vector4 ink = HexModeSwitch.ActivePillInk(entry.Field, entry.Panel, entry.Accent, Vector4.One, entry.Text, entry.Dark, entry.LightField, cornerRadius: 6.0f, glassy: entry.Glassy);
            float contrast = UIPalette.Contrast(ink, surface);
            Assert.True(contrast >= 4.5f, $"{entry.Name} expected >= 4.5:1 contrast, got {contrast:0.00}:1");
        }
    }

    [Fact]
    public void Mode_switch_pill_glides_both_ways_between_dawn_and_agentic_without_static_primary_overlap()
    {
        var compositor = new UICompositor(new Camera2D(new Vector2(1280, 720)));
        UIModule module = compositor.CreateModule();
        var bar = module.AddComponent(new TitleBar { Size = new Vector2(1280, 40) });
        Button any = HexModeSwitch.Add(bar, HexFace.Dawn, _ => { });
        var row = Assert.IsType<StackPanel>(any.Parent);
        var buttons = row.Children.Cast<Button>().ToArray();
        Button dawn = buttons.Single(b => b.Label == HexFace.Dawn.Name());
        Button agentic = buttons.Single(b => b.Label == HexFace.Noon.Name());

        var skin = new UISkin(new Horizon.UI.Drawing.UIFont(Path.GetTempPath(), "no-font-here.ttf"))
        {
            AccentColor = new Vector4(0.32f, 0.63f, 1.0f, 1.0f),
            CornerRadius = 6.0f
        };
        HexModeSwitch.Dress(any, skin, glassy: false);

        // ModeSwitchPill is the sole active-pill painter; no button paints a competing instant Primary or flat selected fill.
        Assert.All(buttons, b =>
        {
            Assert.False(b.Primary);
            Assert.True(b.SuppressSelectionFill);
        });

        // Give each button explicit widths so bounds are deterministic without a font file on disk
        dawn.Size = new Vector2(73.0f, 27.0f);
        agentic.Size = new Vector2(83.0f, 27.0f);
        foreach (Button b in buttons)
        {
            if (b.Size == Vector2.Zero)
                b.Size = new Vector2(68.0f, 27.0f);
        }

        // Layout and initialize pill at Dawn
        module.Layout(new UIRect(Vector2.Zero, new Vector2(1280, 720)), skin);
        Assert.True(dawn.Bounds.Width > 0 && agentic.Bounds.Width > 0);
        float dawnX = dawn.Bounds.Min.X - row.Bounds.Min.X;
        float agenticX = agentic.Bounds.Min.X - row.Bounds.Min.X;
        Assert.True(agenticX > dawnX);

        module.Update(0.016f);
        Assert.True(HexModeSwitch.TryGetPillState(any, out float x0, out float w0, out _, out _));
        Assert.InRange(x0, dawnX - 0.5f, dawnX + 0.5f);
        Assert.InRange(w0, dawn.Bounds.Width - 0.5f, dawn.Bounds.Width + 0.5f);

        // Switch Dawn -> Agentic: pill glides smoothly rightward (not snapped in 1 frame)
        HexModeSwitch.Select(any, HexFace.Noon, _ => { });
        HexModeSwitch.Dress(any, skin, glassy: false);
        Assert.All(buttons, b => Assert.False(b.Primary));

        module.Update(0.032f);
        Assert.True(HexModeSwitch.TryGetPillState(any, out float xRightMid, out _, out float targetRight, out _));
        Assert.InRange(targetRight, agenticX - 0.5f, agenticX + 0.5f);
        Assert.True(xRightMid > dawnX + 1.0f && xRightMid < agenticX - 1.0f,
            $"Expected Dawn->Agentic mid-flight X strictly between {dawnX} and {agenticX}, got {xRightMid}");

        // Settle at Agentic
        for (int i = 0; i < 60; i++)
            module.Update(0.016f);
        Assert.True(HexModeSwitch.TryGetPillState(any, out float xAtAgentic, out _, out _, out _));
        Assert.InRange(xAtAgentic, agenticX - 0.5f, agenticX + 0.5f);

        // Switch Agentic -> Dawn: pill glides smoothly leftward (symmetric with Dawn -> Agentic)
        HexModeSwitch.Select(any, HexFace.Dawn, _ => { });
        HexModeSwitch.Dress(any, skin, glassy: false);
        Assert.All(buttons, b => Assert.False(b.Primary));

        module.Update(0.032f);
        Assert.True(HexModeSwitch.TryGetPillState(any, out float xLeftMid, out _, out float targetLeft, out _));
        Assert.InRange(targetLeft, dawnX - 0.5f, dawnX + 0.5f);
        Assert.True(xLeftMid < agenticX - 1.0f && xLeftMid > dawnX + 1.0f,
            $"Expected Agentic->Dawn mid-flight X strictly between {dawnX} and {agenticX}, got {xLeftMid}");

        // Settle back at Dawn
        for (int i = 0; i < 60; i++)
            module.Update(0.016f);
        Assert.True(HexModeSwitch.TryGetPillState(any, out float xAtDawn, out _, out _, out _));
        Assert.InRange(xAtDawn, dawnX - 0.5f, dawnX + 0.5f);

        compositor.RemoveModule(module);
    }

    [Theory]
    [InlineData(HexFace.Dawn, HexFace.Dusk)]
    [InlineData(HexFace.Noon, HexFace.Dusk)]
    [InlineData(HexFace.Dusk, HexFace.Dawn)]
    [InlineData(HexFace.Dusk, HexFace.Noon)]
    public void ModeSwitchPillAnimatesAcrossSceneSwapDirections(HexFace from, HexFace to)
    {
        UISkin skin = new(new Horizon.UI.Drawing.UIFont(
            Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf"));
        using var compositor = new UICompositor(new Camera2D(new Vector2(1280, 720))) { AnimationSpeed = 1.0f };
        var module = compositor.CreateModule();
        var bar = module.Root.Add(new TitleBar { Fill = UIFill.Horizontal });

        Button any = HexModeSwitch.Add(bar, to, _ => { });
        var row = Assert.IsType<StackPanel>(any.Parent);
        HexModeSwitch.Dress(any, skin, glassy: false);

        module.Layout(new UIRect(Vector2.Zero, new Vector2(1280, 720)), skin);

        Button? fromBtn = null, toBtn = null;
        foreach (UIComponent child in row.Children)
        {
            if (child is Button b)
            {
                if (b.Label == from.Name()) fromBtn = b;
                if (b.Label == to.Name()) toBtn = b;
            }
        }
        Assert.NotNull(fromBtn);
        Assert.NotNull(toBtn);

        float fromX = fromBtn!.Bounds.Min.X - row.Bounds.Min.X;
        float toX = toBtn!.Bounds.Min.X - row.Bounds.Min.X;

        // Simulate cross-scene arrival (e.g. DawnScene -> DuskScene or DuskScene -> DawnScene)
        HexModeSwitch.AnimateFrom(any, from);
        module.Update(0.032f);

        Assert.True(HexModeSwitch.TryGetPillState(any, out float midX, out _, out float targetX, out _));
        Assert.InRange(targetX, toX - 0.5f, toX + 0.5f);
        float minX = MathF.Min(fromX, toX);
        float maxX = MathF.Max(fromX, toX);
        Assert.True(midX > minX + 1.0f && midX < maxX - 1.0f,
            $"Expected {from}->{to} mid-flight X strictly between {minX} and {maxX}, got {midX}");

        for (int i = 0; i < 60; i++)
            module.Update(0.016f);
        Assert.True(HexModeSwitch.TryGetPillState(any, out float settledX, out _, out _, out _));
        Assert.InRange(settledX, toX - 0.5f, toX + 0.5f);

        compositor.RemoveModule(module);
    }
}
