using Hex.Core;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.Platform;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Tests;

public class AppearanceCatalogTests
{
    private static readonly HexAppearanceEnvironment Windows = new(
        SystemDark: true, Windows: true, WindowsBuild: 22621, HdrDisplay: true, DisplayHz: 165);

    [Fact]
    public void Theme_card_reads_preview_colours_without_loading_the_render_skin()
    {
        UISkinChoice source = Assert.IsType<UISkinChoice>(UISkins.Find(HexSettings.USUAL_SKIN));
        var fallback = new UIPalette();
        UIPalette preview = ThemeCards.Palette("solstice", light: true, fallback);

        Assert.NotSame(fallback, preview);
        Assert.Equal(UISkin.PaletteOf(source.Directory, source.File, "solstice_day").Panel, preview.Panel);
        Assert.Null(UISkin.Known(source.Directory, source.File, "solstice_day"));
    }

    [Fact]
    public void Appearance_sections_follow_the_design_and_have_localised_rows()
    {
        string[] expected = ["Presets", "Theme", "Material", "Motion and effects", "Display", "Text and size",
            "Scrolling and haptics", "Window", "Background picture"];
        Assert.Equal(expected, EditorSettingsCatalog.Sections.Where(section => section.StartsWith("Appearance · ", StringComparison.Ordinal))
            .Select(section => section["Appearance · ".Length..]));

        foreach (UISetting row in EditorSettingsCatalog.Shown.Where(row => row.Group.StartsWith("Appearance · ", StringComparison.Ordinal)))
        {
            Assert.False(row.Title.StartsWith('@'));
            Assert.False(row.Help.StartsWith('@'));
            Assert.False(string.IsNullOrWhiteSpace(row.Help));
            foreach (string label in row.ChoiceLabels ?? [])
                Assert.False(label.StartsWith('@'));
        }

        Assert.Equal(EditorSettingsCatalog.DISPLAY, Row("frame_rate").Group);
        Assert.Equal(EditorSettingsCatalog.DISPLAY, Row("hdr").Group);
        Assert.Equal(EditorSettingsCatalog.DISPLAY, Row("hdr_headroom_cap").Group);
        Assert.DoesNotContain(EditorSettingsCatalog.Settings, row => row.Key is "hdr_mode" or "hdr_battery_sdr");
        Assert.Equal(EditorSettingsCatalog.RUN, Row("taskbar_progress").Group);
        Assert.Equal(EditorSettingsCatalog.RENDERING, Row("render_scale").Group);
        Assert.Equal(EditorSettingsCatalog.POWER, Row("reduce_on_battery").Group);
        Assert.All(new[] { "glass_style", "glass_blur", "ui_animation", "hdr_headroom_cap", "macos_system_momentum", "backdrop_scale" },
            key => Assert.True(Row(key).Advanced));
        Assert.Equal(6, EditorSettingsCatalog.Shown.Count(row => row.DependsOn == "decorative_effects"));
    }

    [Theory]
    [InlineData("acrylic", "material")]
    [InlineData("glass", "material")]
    [InlineData("dark mode", "theme_mode")]
    [InlineData("hdr", "hdr")]
    [InlineData("blur", "material")]
    [InlineData("look", "appearance_presets")]
    [InlineData("fps", "frame_rate")]
    [InlineData("haptic", "haptics")]
    public void Search_finds_the_primary_control_with_advanced_glass_rows_hidden(string query, string key)
    {
        foreach (string home in new[] { "Editor", "Terminal" })
        {
            var page = new SettingsPage
            {
                Settings =
                [
                    .. EditorSettingsCatalog.Shown,
                    new("terminal_theme", "Terminal theme", UIFormKind.Choice, "Terminal palette",
                        EditorSettingsCatalog.THEME, Choices: ["acrylic"], Advanced: true),
                    new("layout_skin", "Layouts are shown in", UIFormKind.Choice, "Design surface palette",
                        EditorSettingsCatalog.DESIGNER, Choices: ["acrylic", "dark"])
                ],
                HomePart = home,
                SearchHomePartOf = SettingsPageTexts.AppearanceSearchPart,
                HiddenOf = row => row.StartsWith("glass_", StringComparison.Ordinal)
            };
            page.UpdateTree(1 / 60f);
            page.Find(query);
            Assert.Equal(key, page.KeysShown.FirstOrDefault());
        }
    }

    [Fact]
    public void Material_cards_hide_acrylic_off_windows_and_disable_it_on_old_windows()
    {
        Assert.Equal(["solid", "glass"], MaterialCards.Row(windows: false).Choices ?? []);
        UISetting windows = MaterialCards.Row(windows: true);
        Assert.Equal(["solid", "glass", "acrylic"], windows.Choices ?? []);
        Assert.Equal(UIFormKind.Cards, windows.Kind);
        Assert.Equal("Opaque panels. Fastest, and the easiest to read.", windows.HelpOf("solid"));
        Assert.True(SettingsPageTexts.CanUseAcrylic(Windows));
        Assert.False(SettingsPageTexts.CanUseAcrylic(Windows with { WindowsBuild = 22000 }));
    }

    [Fact]
    public void Override_lines_follow_the_resolver_and_keep_the_chosen_value()
    {
        var settings = new HexSettings(null) { Theme = "graphite", ThemeMode = "light", Material = "acrylic" };
        Assert.Equal("Graphite has no light variant.", Status("theme_mode", settings, Windows));
        Assert.Equal("Acrylic paused: Energy Saver is on. Hex is drawn solid until it is off.",
            Status("material", settings, Windows with { EnergySaver = true }));
        Assert.Equal("Acrylic needs Windows 11 22H2 or later.", Status("material", settings, Windows with { WindowsBuild = 19045 }));
        Assert.Equal("HDR paused: Acrylic needs a standard-range surface.", Status("hdr", settings, Windows));
        Assert.Equal("HDR paused on battery. Change this in Performance, Power.",
            Status("hdr", settings, Windows with { OnBattery = true, Focused = true, WindowsBuild = 19045 }));
        Assert.Equal("Limited to 60 while Low Power Mode is on.", Status("frame_rate", settings, new(DisplayHz: 165, LowPower: true)));
        Assert.Equal("Limited to 30 while this device is running hot.", Status("frame_rate", settings, Windows with { Thermal = ThermalLevel.Critical }));
        Assert.Equal("acrylic", settings.Material);

        settings.Material = "glass";
        var mac = new HexAppearanceEnvironment(SystemDark: false, ReduceMotion: true, ReduceTransparency: true);
        Assert.Equal("Drawn solid: Reduce Transparency is on in System Settings, Accessibility, Display.", Status("material", settings, mac));
        Assert.Equal("Reduced: Reduce Motion is on in System Settings.", Status("motion", settings, mac));
        Assert.Equal("Glass paused: this Mac is running hot.", Status("material", settings, mac with { ReduceTransparency = false, Thermal = ThermalLevel.Serious }));
        Assert.Equal("Glass paused: Low Power Mode is on.", Status("material", settings, mac with { ReduceTransparency = false, LowPower = true }));
        Assert.Equal("glass", settings.Material);
    }

    [Theory]
    [InlineData(true, "material", "transparency", "ms-settings:colors")]
    [InlineData(false, "material", "transparency", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Seeing_Display")]
    [InlineData(true, "motion", "motion", "ms-settings:easeofaccess-visualeffects")]
    [InlineData(false, "motion", "motion", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Seeing_Display")]
    [InlineData(true, "theme", "contrast", "ms-settings:easeofaccess-highcontrast")]
    [InlineData(true, "frame_rate", "power", "ms-settings:powersleep")]
    [InlineData(false, "hdr", "power", "x-apple.systempreferences:com.apple.Battery-Settings.extension")]
    [InlineData(false, "material", "", null)]
    [InlineData(true, "hdr", "battery", null)]
    public void Appearance_status_actions_target_the_setting_that_controls_the_override(
        bool windows, string setting, string condition, string? expected)
    {
        var environment = new HexAppearanceEnvironment(Windows: windows, WindowsBuild: 22621, HdrDisplay: true, DisplayHz: 165,
            ReduceTransparency: condition == "transparency", ReduceMotion: condition == "motion",
            Contrast: condition == "contrast", LowPower: condition == "power", OnBattery: condition == "battery");
        var settings = new HexSettings(null) { Material = "glass" };
        HexAppearanceState state = HexAppearanceState.Resolve(settings, environment);
        var target = SettingsPageTexts.SystemSettingsLink(setting, state, environment, mac: !windows);
        Assert.Equal(expected, target?.Uri);
        if (target is { } link)
            Assert.False(SettingsPageTexts.Appearance(link.Label).StartsWith('@'));
    }

    [Theory]
    [InlineData(true, "A Windows contrast theme is on.", "open_contrast_windows", "ms-settings:easeofaccess-highcontrast")]
    [InlineData(false, "Increase contrast is on", "open_accessibility_mac", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Seeing_Display")]
    public void Contrast_status_and_presets_offer_the_platform_settings(bool windows, string text, string label, string uri)
    {
        var facts = new HexAppearanceEnvironment(Windows: windows, WindowsBuild: 22621, Contrast: true);
        var settings = new HexSettings(null) { Material = "glass", DecorativeEffects = true };
        var state = HexAppearanceState.Resolve(settings, facts);

        Assert.Equal(windows, state.SystemColors);
        Assert.Equal("solid", state.Material);
        Assert.False(state.DecorativeEffects);
        Assert.StartsWith(text, SettingsPageTexts.ContrastText(windows, banner: true));
        Assert.Equal((label, uri), SettingsPageTexts.ContrastLink(windows, mac: !windows));
        foreach (string key in new[] { "theme", "material", "decorative_effects" })
        {
            Assert.StartsWith(text, SettingsPageTexts.AppearanceStatus(key, state, facts));
            Assert.Equal((label, uri), SettingsPageTexts.SystemSettingsLink(key, state, facts, mac: !windows));
        }
    }

    [Fact]
    public void Mac_motion_uses_its_own_accessibility_pane_when_available()
    {
        var facts = new HexAppearanceEnvironment(ReduceMotion: true);
        var state = HexAppearanceState.Resolve(new HexSettings(null), facts);
        Assert.Equal(("open_motion_mac", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Motion"),
            SettingsPageTexts.SystemSettingsLink("motion", state, facts, mac: true, separateMacMotionPane: true));
    }

    [Fact]
    public void A_saved_windows_material_on_mac_explains_the_platform_limit()
    {
        Assert.Equal("Drawn solid: Acrylic is unavailable on this platform.",
            Status("material", new HexSettings(null) { Material = "acrylic" }, new HexAppearanceEnvironment()));
    }

    [Fact]
    public void Preset_undo_restores_appearance_and_the_visual_studio_changes()
    {
        var owner = new Owner();
        HexLook fluid = HexPresets.All(owner.Saved, windows: true).Single(preset => preset.Name == HexLooks.FLUID);
        string before = HexAppearanceState.Resolve(owner.Saved, Windows).Describe();
        HexLookPicker.Pick(owner, fluid, null);
        Assert.Equal("glass", owner.Saved.Material);
        owner.Undo!();
        Assert.Equal(before, HexAppearanceState.Resolve(owner.Saved, Windows).Describe());

        HexLook visualStudio = HexPresets.All(owner.Saved, windows: true).Single(preset => preset.Name == HexLooks.VISUAL_STUDIO);
        string font = owner.Saved.CodeFont, colours = owner.Saved.CSharpColors, terminal = owner.TerminalTheme;
        HexLookPicker.Pick(owner, visualStudio, null);
        Assert.True(owner.Saved.VisualStudioKeys);
        Assert.Equal("cascadia_mono", owner.Saved.CodeFont);
        Assert.Equal("skin", owner.Saved.CSharpColors);
        owner.Undo!();
        Assert.False(owner.Saved.VisualStudioKeys);
        Assert.Equal((font, colours, terminal), (owner.Saved.CodeFont, owner.Saved.CSharpColors, owner.TerminalTheme));
        Assert.Equal(before, HexAppearanceState.Resolve(owner.Saved, Windows).Describe());
    }

    [Fact]
    public void Applying_and_undoing_a_preset_keeps_workspace_overrides_effective()
    {
        var owner = new Owner();
        string folder = Directory.CreateTempSubdirectory("hex-appearance-preset-").FullName;
        try
        {
            string file = HexSettings.WorkspacePathOf(folder);
            Directory.CreateDirectory(Path.GetDirectoryName(file)!);
            File.WriteAllText(file, """let settings = { editor: { material: "solid" } };""");
            Assert.Null(owner.Saved.LoadWorkspace(folder));

            HexLook fluid = HexPresets.All(owner.Saved, windows: true).Single(preset => preset.Name == HexLooks.FLUID);
            HexLookPicker.Pick(owner, fluid, null);
            Assert.Equal("solid", owner.Saved.Material);
            Assert.Equal("glass", Assert.IsType<StringValue>(owner.Saved.UserValue("material")).Value);

            owner.Undo!();
            Assert.Equal("solid", owner.Saved.Material);
            Assert.Equal("solid", Assert.IsType<StringValue>(owner.Saved.UserValue("material")).Value);
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    private static UISetting Row(string key) => EditorSettingsCatalog.Shown.Single(row => row.Key == key);

    private static string? Status(string key, HexSettings settings, HexAppearanceEnvironment environment) =>
        SettingsPageTexts.AppearanceStatus(key, HexAppearanceState.Resolve(settings, environment), environment);

    private sealed class Owner : IHexLookOwner
    {
        public HexSettings Saved { get; } = new(null);
        public string TerminalTheme { get; private set; } = "match";
        public HexAppearanceEnvironment AppearanceEnvironment => Windows;
        public Action? Undo { get; private set; }
        public HexSettings ReadSettings() => Saved;
        public void Keep(HexSettings settings, string? terminalTheme, bool apply)
        {
            if (terminalTheme is not null)
                TerminalTheme = terminalTheme;
        }
        public void PresetApplied(string name, Action undo) => Undo = undo;
    }
}
