using Horizon.HIDL;
using Horizon.HIDL.Runtime;
using Horizon.Logging;
using Horizon.UI.Components;

namespace Hex.Core;

internal sealed partial class HexSettings
{
    internal static event Action<HexSettings, bool>? AppearanceLoaded;
    internal static event Action<HexSettings>? ThemeChanged;

    private string theme = USUAL_THEME;
    private string themeMode = FollowsSystemByDefault ? "system" : "dark";

    public string Theme
    {
        get => theme;
        set
        {
            if (theme == value)
                return;

            theme = value;
            ThemeChanged?.Invoke(this);
        }
    }

    public string ThemeMode
    {
        get => themeMode;
        set
        {
            if (themeMode == value)
                return;

            themeMode = value;
            ThemeChanged?.Invoke(this);
        }
    }
    public string Material = "solid";
    public string Motion = "system";
    public bool DecorativeEffects, EffectTypingSparks;
    public string Hdr = "auto";
    public bool HdrSimulate;
    public bool ReduceOnBattery = true;
    public string Preset = USUAL_LOOK;
    public readonly List<(string Name, Dictionary<string, IRuntimeValue> Values)> Presets = [];

    internal int AppearanceVersion = AppearanceMigration.Version;
    private string? appearanceBackupSource;
    private string? legacyThemeVariant;
    private bool? legacyCaretSwitch;
    private float lastCaretGlide;
    public float AnimationSpeed = 1.0f;

    // The old page and drawing code keep using these until the appearance controls are replaced.
    public string EditorSkin
    {
        get => SkinAndFamily(Theme).Skin;
        set => Theme = FamilyOf(value, EditorTheme);
    }

    public string EditorTheme
    {
        get
        {
            var (skin, family) = SkinAndFamily(Theme);
            if (skin == USUAL_SKIN && ThemeMode == "system" && legacyThemeVariant is { } legacy && FamilyOf(skin, legacy) == family)
                return legacy;

            return skin == USUAL_SKIN ? VariantOf(family, ThemeMode == "light") ?? family : family;
        }
        set
        {
            if (value == EditorTheme)
                return;

            string skin = EditorSkin;
            Theme = FamilyOf(skin, value);
            legacyThemeVariant = value;
            if (ThemeMode != "system")
                ThemeMode = ModeOf(skin, value);
        }
    }

    public bool ThemeFollowSystem
    {
        get => ThemeMode == "system";
        set => ThemeMode = value ? "system" : ModeOf(EditorSkin, EditorTheme);
    }

    public bool EffectGlass
    {
        get => Material == "glass";
        set
        {
            if (value || Material == "glass")
                Material = value ? "glass" : "solid";
        }
    }

    public string Effects
    {
        get => !DecorativeEffects ? "none" : EffectTypingSparks ? "all" : "subtle";
        set
        {
            DecorativeEffects = value != "none";
            EffectTypingSparks = value == "all";
        }
    }

    public bool EffectMotion
    {
        get => legacyCaretSwitch ?? CaretGlide > 0;
        set
        {
            legacyCaretSwitch = value;
            if (!value)
            {
                lastCaretGlide = CaretGlide;
                CaretGlide = 0;
            }
            else if (CaretGlide == 0)
                CaretGlide = lastCaretGlide;
        }
    }

    public float UiAnimation
    {
        get => Motion == "reduced" ? 0.0f : AnimationSpeed;
        set
        {
            Motion = value == 0 ? "reduced" : "system";
            AnimationSpeed = value == 0 ? 1.0f : Math.Clamp(value, 0.25f, 3.0f);
        }
    }

    public string HdrMode
    {
        get => Hdr == "off" ? "off" : HdrSimulate ? "on" : "auto";
        set
        {
            Hdr = value == "off" ? "off" : "auto";
            HdrSimulate = value == "on";
        }
    }

    public bool HdrBatterySdr
    {
        get => ReduceOnBattery;
        set => ReduceOnBattery = value;
    }

    public string Look
    {
        get => Preset;
        set => Preset = value;
    }

    public List<(string Name, Dictionary<string, IRuntimeValue> Values)> Looks => Presets;

    public static (string Skin, string Family) SkinAndFamily(string theme)
    {
        int colon = theme.IndexOf(':');
        return colon < 0 ? (USUAL_SKIN, theme) : (theme[..colon], theme[(colon + 1)..]);
    }

    public static string FamilyOf(string skin, string theme) => skin != USUAL_SKIN ? $"{skin}:{theme}" : theme switch
    {
        "solstice_day" or "solstice_dusk" or "solstice_noon" or "solstice_day_dusk" or "solstice_day_noon" => "solstice",
        "acrylic" or "acrylic_light" => "fluent",
        "dark" or "light" => "classic",
        _ => theme
    };

    public static string ModeOf(string skin, string theme) =>
        skin == USUAL_SKIN && theme is "light" or "solstice_day" or "solstice_day_dusk" or "solstice_day_noon" or "acrylic_light" ? "light" : "dark";

    // A null variant means a single-mode family keeps its own palette.
    public static string? VariantOf(string family, bool light) => (family, light) switch
    {
        ("solstice", false) => "solstice",
        ("solstice", true) => "solstice_day",
        ("fluent", false) => "acrylic",
        ("fluent", true) => "acrylic_light",
        ("classic", false) => "dark",
        ("classic", true) => "light",
        _ => null
    };

    public static string MatchingTerminalTheme(string skin, string variant) => skin != USUAL_SKIN ? USUAL_TERMINAL_THEME : variant switch
    {
        "solstice" => "solstice_dusk",
        "solstice_day" => "solstice_day_dusk",
        "" => USUAL_TERMINAL_THEME,
        _ => variant
    };

    public static IRuntimeValue? LegacyAppearanceValue(HexSettings settings, string key) => key switch
    {
        "editor_skin" => new StringValue(settings.EditorSkin),
        "editor_theme" => new StringValue(settings.EditorTheme),
        "theme_follow_system" => Values.Bool(settings.ThemeFollowSystem),
        "effect_glass" => Values.Bool(settings.EffectGlass),
        "effect_motion" => Values.Bool(settings.EffectMotion),
        "effects" => new StringValue(settings.Effects),
        "hdr_mode" => new StringValue(settings.HdrMode),
        "hdr_battery_sdr" => Values.Bool(settings.HdrBatterySdr),
        "look" => new StringValue(settings.Look),
        "looks" => PresetObject(settings.Presets).ToValue(),
        _ => null
    };

    private static HIDLObject PresetObject(IEnumerable<(string Name, Dictionary<string, IRuntimeValue> Values)> saved)
    {
        var presets = new HIDLObject();
        foreach (var (name, values) in saved)
        {
            var preset = new HIDLObject();
            foreach (var (key, value) in values)
                preset.Add(key, value);
            presets.Add(name, preset);
        }

        return presets;
    }

    private static HexSettingRow[] AppearanceRows =>
    [
        Text("theme", settings => settings.Theme, (settings, value) => settings.Theme = value),
        Choice("theme_mode", settings => settings.ThemeMode, (settings, value) => settings.ThemeMode = value, "system", "light", "dark"),
        Choice("material", settings => settings.Material, (settings, value) => settings.Material = value, "solid", "glass", "acrylic"),
        Choice("motion", settings => settings.Motion, (settings, value) => settings.Motion = value, "system", "reduced"),
        Flag("decorative_effects", settings => settings.DecorativeEffects, (settings, value) => settings.DecorativeEffects = value),
        Flag("effect_typing_sparks", settings => settings.EffectTypingSparks, (settings, value) => settings.EffectTypingSparks = value),
        Choice("hdr", settings => settings.Hdr, (settings, value) => settings.Hdr = value, "auto", "off"),
        Flag("hdr_simulate", settings => settings.HdrSimulate, (settings, value) => settings.HdrSimulate = value),
        Flag("reduce_on_battery", settings => settings.ReduceOnBattery, (settings, value) => settings.ReduceOnBattery = value),
        Text("preset", settings => settings.Preset, (settings, value) => settings.Preset = value),
        Special("presets",
            (settings, values) =>
            {
                if (values.GetValueOrDefault("presets") is not ObjectValue saved)
                    return;

                settings.Presets.Clear();
                foreach (var (name, its) in saved.Properties)
                    if (its is ObjectValue preset)
                        settings.Presets.Add((name, new Dictionary<string, IRuntimeValue>(preset.Properties, StringComparer.Ordinal)));
            },
            (settings, written) => written.Add("presets", PresetObject(settings.Presets))),
        Special(AppearanceMigration.VersionKey,
            (settings, values) =>
            {
                if (values.GetValueOrDefault(AppearanceMigration.VersionKey) is NumberValue { Value: >= 0 and < int.MaxValue } version)
                    settings.AppearanceVersion = (int)version.Value;
            },
            (settings, written) => written.Add(AppearanceMigration.VersionKey, (float)settings.AppearanceVersion))
    ];
    private void UpgradeAppearance(string path, string? old, Dictionary<string, IRuntimeValue>? all,
        Dictionary<string, IRuntimeValue> editor)
    {
        Dictionary<string, IRuntimeValue> terminal = all is null ? [] : SettingsSections.Section(all, SettingsSections.TERMINAL);
        bool modernExists = File.Exists(path);
        string? original = modernExists ? path : old is not null && File.Exists(old) ? old : null;
        bool pin = ThemeFollowNeedsPin(FollowsSystemByDefault, original is not null, File.Exists(path + ".appearance"));
        var terminalBefore = terminal.GetValueOrDefault("theme");
        if (!AppearanceMigration.Migrate(editor, terminal, FollowsSystemByDefault, pin) || original is null ||
            modernExists && all is null)
            return;

        appearanceBackupSource = original;
        try
        {
            lock (WriteLock)
            {
                BackupAppearance(path, original);
                var editorSection = new HIDLObject();
                foreach (var (key, value) in editor)
                    editorSection.Add(key, value);
                var sections = new List<(string Name, HIDLObject Section)> { (SettingsSections.EDITOR, editorSection) };
                if (!Equals(terminalBefore, terminal.GetValueOrDefault("theme")))
                {
                    var terminalSection = new HIDLObject();
                    foreach (var (key, value) in terminal)
                        terminalSection.Add(key, value, SettingsSections.Help.GetValueOrDefault(SettingsSections.TERMINAL)?.Invoke(key));
                    sections.Add((SettingsSections.TERMINAL, terminalSection));
                }

                string text = SettingsSections.Write(path, [.. sections]);
                DocumentFile.Write(path, text, new System.Text.UTF8Encoding(false));
                appearanceBackupSource = null;
            }

            if (pin)
                WriteAppearanceMarker(path);
        }
        catch (Exception e)
        {
            Log.Warning($"[Hex] couldn't migrate the appearance for {path}: {e.Message}");
        }
    }

    private void PublishAppearance(string? old) =>
        AppearanceLoaded?.Invoke(this, old is not null && Horizon.Core.Platform.PlatformPaths.Same(old, Path.Combine(HexHost.ProgramFolder, FILE)));

    private static void BackupAppearance(string path, string original)
    {
        string backup = path + AppearanceMigration.BackupSuffix;
        if (!File.Exists(backup))
            File.Copy(original, backup, overwrite: false);
    }
}
