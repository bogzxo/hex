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
        Assert.Equal(HexLooks.Solstice.Name, HexLooks.Current(settings, HexSettings.USUAL_TERMINAL_THEME)?.Name);
        Assert.Equal(HexSettings.USUAL_THEME, settings.EditorTheme);
        Assert.False(settings.EffectGlass);
        Assert.False(settings.EffectMotion);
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
            Assert.True(restored.EffectGlass && restored.EffectMotion);
            Assert.Equal(1.5f, restored.UiAnimation);
            Assert.Equal(0.08f, restored.CaretGlide);
            Assert.Equal(HexLooks.FLUID, restored.Look);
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
}
