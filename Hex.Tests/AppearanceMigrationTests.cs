using System.Runtime.CompilerServices;

using Hex.Core;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Tests;

public class AppearanceMigrationTests
{
    private static readonly HexAppearanceEnvironment Windows = new(SystemDark: true, Windows: true, WindowsBuild: 22621,
        HdrDisplay: false, DisplayHz: 60);
    private static string Fixtures([CallerFilePath] string source = "") => Path.Combine(Path.GetDirectoryName(source)!, "Goldens");

    [Theory]
    [InlineData("default")]
    [InlineData("fluid")]
    [InlineData("frosted")]
    [InlineData("acrylic_light")]
    [InlineData("graphite")]
    [InlineData("reduced")]
    [InlineData("effects")]
    [InlineData("hdr")]
    [InlineData("saved")]
    public void Fixture_matches_its_expected_state_and_migrates_once(string name)
    {
        string fixture = Path.Combine(Fixtures(), $"appearance_v1_{name}");
        string temp = Directory.CreateTempSubdirectory("hex-appearance-").FullName;
        try
        {
            string path = Path.Combine(temp, "settings.hor");
            byte[] original = File.ReadAllBytes(fixture + ".hor");
            File.WriteAllBytes(path, original);

            var settings = new HexSettings(path);
            var state = HexAppearanceState.Resolve(settings, Windows);
            Assert.Equal(File.ReadAllText(fixture + ".expected").TrimEnd(), state.Describe());

            byte[] migrated = File.ReadAllBytes(path);
            string backup = path + AppearanceMigration.BackupSuffix;
            Assert.Equal(original, File.ReadAllBytes(backup));
            var all = SettingsSections.Read(path)!;
            var editor = SettingsSections.Section(all, SettingsSections.EDITOR);
            Assert.Equal(new NumberValue(AppearanceMigration.Version), editor[AppearanceMigration.VersionKey]);
            Assert.DoesNotContain(editor.Keys, key => AppearanceMigration.RenamedTo(key) is not null);
            if (name is "graphite" or "acrylic_light")
                Assert.Equal(new StringValue(AppearanceMigration.Match), SettingsSections.Section(all, SettingsSections.TERMINAL)["theme"]);

            _ = new HexSettings(path);
            Assert.Equal(migrated, File.ReadAllBytes(path));
            Assert.Equal(original, File.ReadAllBytes(backup));
        }
        finally
        {
            Directory.Delete(temp, recursive: true);
        }
    }

    [Theory]
    [InlineData(true, false, 60, ".expected")]
    [InlineData(false, false, 60, ".expected")]
    [InlineData(true, true, 120, ".hdr-120.expected")]
    [InlineData(false, true, 120, ".hdr-120.expected")]
    public void Legacy_hdr_uses_the_display_capabilities_on_either_platform(bool windows, bool hdr, double refreshHz, string expectation)
    {
        string fixture = Path.Combine(Fixtures(), "appearance_v1_hdr");
        string temp = Directory.CreateTempSubdirectory("hex-appearance-hdr-").FullName;
        try
        {
            string path = Path.Combine(temp, "settings.hor");
            File.Copy(fixture + ".hor", path);
            var settings = new HexSettings(path);
            var facts = new HexAppearanceEnvironment(SystemDark: true, Windows: windows, WindowsBuild: 22621,
                HdrDisplay: hdr, DisplayHz: refreshHz);

            Assert.True(settings.HdrSimulate);
            Assert.Equal(File.ReadAllText(fixture + expectation).TrimEnd(), HexAppearanceState.Resolve(settings, facts).Describe());
        }
        finally
        {
            Directory.Delete(temp, recursive: true);
        }
    }

    [Fact]
    public void Opening_migrated_settings_does_not_report_the_version_as_an_unknown_key()
    {
        string temp = Directory.CreateTempSubdirectory("hex-appearance-diagnostics-").FullName;
        try
        {
            string path = Path.Combine(temp, "settings.hor");
            File.Copy(Path.Combine(Fixtures(), "appearance_v1_default.hor"), path);
            _ = new HexSettings(path);
            Assert.Empty(Hex.Dawn.DawnScene.SettingsProblemsIn(path, File.ReadAllText(path), folder: false));
        }
        finally
        {
            Directory.Delete(temp, recursive: true);
        }
    }

    [Fact]
    public void Pinning_keeps_the_existing_palette_without_overwriting_an_explicit_follow_choice()
    {
        var editor = new Dictionary<string, IRuntimeValue> { ["editor_theme"] = new StringValue("solstice_day") };
        Assert.True(AppearanceMigration.Migrate(editor, [], followsByDefault: true, pinFollowSystem: true));
        Assert.Equal(new StringValue("light"), editor["theme_mode"]);
        Assert.False(AppearanceMigration.Migrate(editor, [], followsByDefault: true, pinFollowSystem: true));

        editor = new() { ["theme_follow_system"] = Values.Bool(true) };
        Assert.True(AppearanceMigration.Migrate(editor, [], followsByDefault: true, pinFollowSystem: true));
        Assert.Equal(new StringValue("system"), editor["theme_mode"]);
    }

    [Fact]
    public void Saved_looks_keep_names_unknown_values_and_the_choices_they_apply()
    {
        string temp = Directory.CreateTempSubdirectory("hex-appearance-looks-").FullName;
        try
        {
            string path = Path.Combine(temp, "settings.hor");
            File.Copy(Path.Combine(Fixtures(), "appearance_v1_saved.hor"), path);
            var settings = new HexSettings(path);
            Assert.Equal("Quiet", settings.Preset);
            Assert.Equal(["Quiet", "Lift"], settings.Presets.Select(preset => preset.Name));
            Assert.Equal(new StringValue("keep"), settings.Presets[0].Values["mystery_option"]);
            Assert.DoesNotContain(settings.Presets.SelectMany(preset => preset.Values.Keys), key => AppearanceMigration.RenamedTo(key) is not null);

            var presets = HexPresets.All(settings, windows: true);
            Assert.Equal(AppearanceMigration.Match, HexPresets.Apply(presets[^1], settings));
            var lift = HexAppearanceState.Resolve(settings, Windows);
            Assert.Equal("solstice_day", lift.EditorTheme);
            Assert.Equal("glass", lift.Material);
            Assert.Equal(12, settings.GlassBlur);

            Assert.Null(HexPresets.Apply(presets[^2], settings));
            Assert.Equal("solid", HexAppearanceState.Resolve(settings, Windows).Material);
            Assert.Null(settings.Save());
            var editor = SettingsSections.Section(SettingsSections.Read(path)!, SettingsSections.EDITOR);
            Assert.Equal(new NumberValue(27), editor["future_setting"]);
        }
        finally
        {
            Directory.Delete(temp, recursive: true);
        }
    }

    [Fact]
    public void Workspace_overlays_legacy_keys_and_only_writes_when_changed()
    {
        string temp = Directory.CreateTempSubdirectory("hex-appearance-workspace-").FullName;
        try
        {
            var settings = new HexSettings(null) { Theme = "classic", ThemeMode = "dark", Material = "solid" };
            string path = HexSettings.WorkspacePathOf(temp);
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            const string old = "let settings = { editor: { editor_theme: \"solstice_day\", theme_follow_system: false, effect_glass: true } };";
            File.WriteAllText(path, old);
            Assert.Null(settings.LoadWorkspace(temp));
            Assert.Equal("solstice", settings.Theme);
            Assert.Equal("light", settings.ThemeMode);
            Assert.Equal("glass", settings.Material);
            Assert.Equal(old, File.ReadAllText(path));

            Assert.Null(settings.SetWorkspace("material", new StringValue("solid")));
            var editor = SettingsSections.Section(SettingsSections.Read(path)!, SettingsSections.EDITOR);
            Assert.Equal(new StringValue("solid"), editor["material"]);
            Assert.DoesNotContain(editor.Keys, key => AppearanceMigration.RenamedTo(key) is not null);
            Assert.Null(settings.LoadWorkspace(null));
            Assert.Equal("classic", settings.Theme);
            Assert.Equal("dark", settings.ThemeMode);
            Assert.Equal("solid", settings.Material);
        }
        finally
        {
            Directory.Delete(temp, recursive: true);
        }
    }

    [Fact]
    public void A_non_flat_skin_keeps_an_explicit_terminal_theme()
    {
        var editor = new Dictionary<string, IRuntimeValue>
        {
            ["editor_skin"] = new StringValue("kenney"),
            ["editor_theme"] = new StringValue("blue"),
            ["effect_glass"] = Values.Bool(true)
        };
        var terminal = new Dictionary<string, IRuntimeValue> { ["theme"] = new StringValue("midnight") };
        Assert.True(AppearanceMigration.Migrate(editor, terminal, followsByDefault: false, pinFollowSystem: false));
        Assert.Equal(new StringValue("kenney:blue"), editor["theme"]);
        Assert.Equal(new StringValue("midnight"), terminal["theme"]);
    }

    [Fact]
    public void A_version_two_file_is_never_migrated_again()
    {
        var editor = new Dictionary<string, IRuntimeValue>
        {
            [AppearanceMigration.VersionKey] = new NumberValue(2),
            ["effect_glass"] = Values.Bool(true)
        };
        Assert.False(AppearanceMigration.Migrate(editor, [], followsByDefault: false, pinFollowSystem: true));
        Assert.Equal(2, editor.Count);
    }

    [Fact]
    public void An_animation_speed_of_zero_is_migrated_without_another_retired_key()
    {
        var editor = new Dictionary<string, IRuntimeValue> { ["ui_animation"] = new NumberValue(0) };
        Assert.True(AppearanceMigration.Migrate(editor, [], followsByDefault: false, pinFollowSystem: false));
        Assert.Equal(new NumberValue(1), editor["ui_animation"]);
        Assert.Equal(new StringValue("reduced"), editor["motion"]);
    }

    [Theory]
    [InlineData("solstice", "solstice", "dark", "solid", false, false)]
    [InlineData("solstice_day", "solstice", "light", "solid", false, false)]
    [InlineData("graphite", "graphite", "dark", "solid", false, false)]
    [InlineData("acrylic", "fluent", "dark", "acrylic", false, false)]
    [InlineData("acrylic_light", "fluent", "light", "acrylic", false, false)]
    [InlineData("visual_studio", "visual_studio", "dark", "solid", false, false)]
    [InlineData(null, "solstice", "dark", "glass", true, true)]
    [InlineData(null, "solstice", "dark", "glass", true, false)]
    [InlineData(null, "solstice", "dark", "solid", false, false)]
    public void Legacy_builtin_appearance_maps_to_canonical_choices(string? legacyTheme, string family, string mode,
        string material, bool glass, bool fluid)
    {
        var values = new Dictionary<string, IRuntimeValue>
        {
            ["effect_glass"] = Values.Bool(glass),
            ["effects"] = new StringValue("none"),
            ["effect_motion"] = Values.Bool(glass),
            ["caret_glide"] = new NumberValue(glass ? 0.075f : 0),
            ["ui_animation"] = new NumberValue(1),
            ["glass_blur"] = new NumberValue(fluid ? 10 : 40)
        };
        if (legacyTheme is not null)
            values["editor_theme"] = new StringValue(legacyTheme);

        AppearanceMigration.MapPreset(values);
        var settings = new HexSettings(null) { ThemeMode = "dark" };
        HexPresets.Apply(new HexLook("Migrated", values), settings);

        Assert.Equal(family, settings.Theme);
        Assert.Equal(mode, settings.ThemeMode);
        Assert.Equal(material, settings.Material);
        Assert.False(settings.DecorativeEffects);
        Assert.Equal(glass ? 0.075f : 0, settings.CaretGlide);
        Assert.Equal(fluid ? 10 : 40, settings.GlassBlur);
        Assert.DoesNotContain(values.Keys, key => AppearanceMigration.RenamedTo(key) is not null);
    }

    [Fact]
    public void Legacy_grid_resolves_the_same_picture_except_for_graphite_and_native_material_priority()
    {
        foreach (string theme in new[] { "solstice", "solstice_day", "dark", "light", "graphite", "acrylic", "acrylic_light" })
        foreach (bool follow in new[] { false, true })
        foreach (bool dark in new[] { false, true })
        foreach (bool glass in new[] { false, true })
        foreach (string effects in new[] { "none", "subtle", "all" })
        foreach (bool caret in new[] { false, true })
        foreach (float speed in new[] { 0.0f, 0.75f })
        foreach (string hdr in new[] { "auto", "off", "on" })
        {
            var values = new Dictionary<string, IRuntimeValue>
            {
                ["editor_theme"] = new StringValue(theme),
                ["theme_follow_system"] = Values.Bool(follow),
                ["effect_glass"] = Values.Bool(glass),
                ["effect_sparks"] = Values.Bool(true),
                ["effects"] = new StringValue(effects),
                ["effect_motion"] = Values.Bool(caret),
                ["caret_glide"] = new NumberValue(0.07f),
                ["ui_animation"] = new NumberValue(speed),
                ["hdr_mode"] = new StringValue(hdr),
                ["hdr_battery_sdr"] = Values.Bool(false)
            };
            Assert.True(AppearanceMigration.Migrate(values, [], followsByDefault: true, pinFollowSystem: false));
            var settings = new HexSettings(null);
            foreach (var (key, value) in values)
                if (key != AppearanceMigration.VersionKey)
                    Assert.True(settings.TryApply(key, value), key);
            var state = HexAppearanceState.Resolve(settings, Windows with { SystemDark = dark, HdrDisplay = true });
            bool acrylic = HexAppearance.IsAcrylicTheme(theme);

            if (theme == "graphite" && follow && !dark)
            {
                Assert.Equal("solstice_day", HexAppearance.ThemeFor(follow, dark, "flat", theme));
                Assert.Equal("graphite", state.EditorTheme);
                Assert.Equal(AppearanceReason.SingleMode, state.ThemeReason);
            }
            else
                Assert.Equal(HexAppearance.ThemeFor(follow, dark, "flat", theme), state.EditorTheme);

            Assert.Equal(acrylic ? "acrylic" : glass ? "glass" : "solid", state.Material);
            Assert.Equal(speed == 0, state.ReducedMotion);
            Assert.Equal(caret && speed > 0 ? 0.07f : 0.0f, state.CaretGlide);
            Assert.Equal(effects != "none", state.SaveSparks);
            Assert.Equal(effects == "all", state.TypingSparks);
            Assert.Equal(!acrylic && hdr != "off", state.Hdr);
            Assert.Equal(acrylic && hdr != "off" ? AppearanceReason.Material : AppearanceReason.None, state.HdrReason);
            Assert.False(settings.ReduceOnBattery);
        }
    }
}
