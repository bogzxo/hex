using Horizon.HIDL.Runtime;

namespace Hex.Core;

/// <summary>Converts the old appearance keys before a settings file or preset is applied.</summary>
internal static class AppearanceMigration
{
    public const int Version = 2;
    public const string VersionKey = "appearance_version";
    public const string BackupSuffix = ".before-appearance-2";
    public const string Match = "match";

    private static readonly Dictionary<string, string> Renamed = new(StringComparer.Ordinal)
    {
        ["editor_skin"] = "theme",
        ["editor_theme"] = "theme",
        ["theme_follow_system"] = "theme_mode",
        ["effect_glass"] = "material",
        ["effect_motion"] = "caret_glide",
        ["effects"] = "decorative_effects and effect_typing_sparks",
        ["hdr_mode"] = "hdr and hdr_simulate",
        ["hdr_battery_sdr"] = "reduce_on_battery",
        ["look"] = "preset",
        ["looks"] = "presets"
    };

    // 2026-11-30: Remove these MCP adapters after the first release with appearance version 2.
    // The file migration must continue to recognise the same old keys.
    public const string McpFollowSystem = "theme_follow_system";
    public const string McpCaretMotion = "effect_motion";
    public const string McpBatterySdr = "hdr_battery_sdr";

    public static IRuntimeValue? McpValue(HexSettings settings, string key) => key switch
    {
        "editor_skin" => new StringValue(settings.EditorSkin),
        "editor_theme" => new StringValue(settings.EditorTheme),
        McpFollowSystem => Values.Bool(settings.ThemeMode == "system"),
        "effect_glass" => Values.Bool(settings.Material == "glass"),
        McpCaretMotion => Values.Bool(settings.CaretGlide > 0),
        "effects" => new StringValue(!settings.DecorativeEffects ? "none" : settings.EffectTypingSparks ? "all" : "subtle"),
        "hdr_mode" => new StringValue(settings.Hdr == "off" ? "off" : settings.HdrSimulate ? "on" : "auto"),
        McpBatterySdr => Values.Bool(settings.ReduceOnBattery),
        "look" => new StringValue(settings.Preset),
        "looks" => settings.ValueOf("presets"),
        _ => null
    };

    public static string? RenamedTo(string key) => Renamed.GetValueOrDefault(key);

    public static bool HasLegacyValues(Dictionary<string, IRuntimeValue> editor) =>
        editor.Keys.Any(Renamed.ContainsKey) || editor.GetValueOrDefault("ui_animation") is NumberValue { Value: 0 };

    private static readonly HashSet<string> BuiltInPresets = new(StringComparer.OrdinalIgnoreCase)
    {
        "Solstice", "Fluid Glass", "Frosted Glass", "Windows Acrylic", "Visual Studio"
    };

    public static bool Migrate(Dictionary<string, IRuntimeValue> editor, Dictionary<string, IRuntimeValue> terminal,
        bool followsByDefault, bool pinFollowSystem)
    {
        if (editor.GetValueOrDefault(VersionKey) is NumberValue { Value: >= Version })
            return false;

        string? terminalTheme = terminal.GetValueOrDefault("theme") is StringValue named ? named.Value : null;
        if (!pinFollowSystem && !HasLegacyValues(editor))
            return false;

        string skin = Text(editor, "editor_skin", HexSettings.USUAL_SKIN);
        string variant = Text(editor, "editor_theme", HexSettings.USUAL_THEME);
        if (pinFollowSystem && !editor.ContainsKey("theme") && !editor.ContainsKey("theme_mode"))
            editor.TryAdd("theme_follow_system", Values.Bool(false));

        MapValues(editor, HexSettings.USUAL_SKIN, HexSettings.USUAL_THEME, followsByDefault, overlay: false);
        if (terminalTheme is not null && MatchesTerminal(skin, variant, terminalTheme))
            terminal["theme"] = new StringValue(Match);
        editor[VersionKey] = new NumberValue(Version);
        return true;
    }

    /// <summary>Maps just the keys supplied by an older workspace, without touching the file.</summary>
    public static void MapWorkspace(Dictionary<string, IRuntimeValue> values, HexSettings user)
    {
        if (values.GetValueOrDefault(VersionKey) is not NumberValue { Value: >= Version })
            MapValues(values, user.EditorSkin, user.EditorTheme, user.ThemeMode == "system", overlay: true);
    }

    public static void MapPreset(Dictionary<string, IRuntimeValue> values, bool followsSystem = false)
    {
        string skin = Text(values, "editor_skin", HexSettings.USUAL_SKIN);
        string variant = Text(values, "editor_theme", HexSettings.USUAL_THEME);
        bool hasTheme = values.ContainsKey("editor_skin") || values.ContainsKey("editor_theme");
        // The old preset picker pinned an explicit theme, except for the Fluent palettes.
        bool follows = followsSystem && hasTheme && skin == HexSettings.USUAL_SKIN && variant is "acrylic" or "acrylic_light";
        MapValues(values, skin, variant, follows, overlay: true);
        if (values.GetValueOrDefault("ui_animation") is NumberValue)
            values.TryAdd("motion", new StringValue("system"));

        if (hasTheme && values.GetValueOrDefault("terminal_theme") is StringValue terminal && MatchesTerminal(skin, variant, terminal.Value))
            values["terminal_theme"] = new StringValue(Match);
    }

    private static void MapValues(Dictionary<string, IRuntimeValue> values, string defaultSkin, string defaultVariant, bool follows, bool overlay)
    {
        bool hasSkin = values.GetValueOrDefault("editor_skin") is StringValue;
        bool hasTheme = values.GetValueOrDefault("editor_theme") is StringValue;
        bool hasFollow = values.GetValueOrDefault("theme_follow_system") is BooleanValue;
        string skin = Text(values, "editor_skin", defaultSkin);
        string variant = Text(values, "editor_theme", defaultVariant);

        if (hasSkin || hasTheme)
            values.TryAdd("theme", new StringValue(HexSettings.FamilyOf(skin, variant)));
        if (hasFollow || hasTheme || !overlay)
        {
            bool follow = Flag(values, "theme_follow_system", follows);
            values.TryAdd("theme_mode", new StringValue(follow ? "system" : HexSettings.ModeOf(skin, variant)));
        }

        if ((hasSkin || hasTheme) && skin == HexSettings.USUAL_SKIN && variant is "acrylic" or "acrylic_light")
            values.TryAdd("material", new StringValue("acrylic"));
        else if (values.GetValueOrDefault("effect_glass") is BooleanValue glass)
            values.TryAdd("material", new StringValue(glass.Value ? "glass" : "solid"));

        if (values.GetValueOrDefault("ui_animation") is NumberValue speed)
        {
            if (!overlay || speed.Value == 0)
                values.TryAdd("motion", new StringValue(speed.Value == 0 ? "reduced" : "system"));
            if (speed.Value == 0)
                values["ui_animation"] = new NumberValue(1.0f);
        }

        if (values.GetValueOrDefault("effect_motion") is BooleanValue { Value: false } ||
            (!overlay && values.ContainsKey("caret_glide") && !Flag(values, "effect_motion", false)))
            values["caret_glide"] = new NumberValue(0.0f);

        if (values.GetValueOrDefault("effects") is StringValue { Value: "none" or "subtle" or "all" } effects)
        {
            values.TryAdd("decorative_effects", Values.Bool(effects.Value != "none"));
            values.TryAdd("effect_typing_sparks", Values.Bool(effects.Value == "all" && Flag(values, "effect_sparks", false)));
        }

        if (values.GetValueOrDefault("hdr_mode") is StringValue { Value: "auto" or "off" or "on" } hdr)
        {
            values.TryAdd("hdr", new StringValue(hdr.Value == "off" ? "off" : "auto"));
            values.TryAdd("hdr_simulate", Values.Bool(hdr.Value == "on"));
        }

        if (values.GetValueOrDefault("hdr_battery_sdr") is BooleanValue battery)
            values.TryAdd("reduce_on_battery", battery);

        if (values.GetValueOrDefault("looks") is ObjectValue looks)
        {
            var presets = new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal);
            foreach (var (name, look) in looks.Properties)
            {
                if (look is not ObjectValue saved)
                    continue;

                var preset = new Dictionary<string, IRuntimeValue>(saved.Properties, StringComparer.Ordinal);
                MapPreset(preset, Flag(values, "theme_follow_system", follows));
                presets.Add(name, new ObjectValue(preset));
            }

            values.TryAdd("presets", new ObjectValue(presets));
        }

        if (values.GetValueOrDefault("look") is StringValue picked)
        {
            if (picked.Value == "Visual Studio")
                values.TryAdd("visual_studio_keys", Values.Bool(true));
            bool exists = BuiltInPresets.Contains(picked.Value) ||
                values.GetValueOrDefault("presets") is ObjectValue presets &&
                presets.Properties.Keys.Contains(picked.Value, StringComparer.OrdinalIgnoreCase);
            values.TryAdd("preset", exists ? picked : new StringValue(string.Empty));
        }

        foreach (string key in Renamed.Keys)
            values.Remove(key);
    }

    private static bool MatchesTerminal(string skin, string variant, string terminal) =>
        terminal == HexSettings.MatchingTerminalTheme(skin, variant) ||
        skin == HexSettings.USUAL_SKIN && HexSettings.FamilyOf(skin, variant) == HexSettings.FamilyOf(skin, terminal);

    private static string Text(Dictionary<string, IRuntimeValue> values, string key, string otherwise) =>
        values.GetValueOrDefault(key) is StringValue text ? text.Value : otherwise;

    private static bool Flag(Dictionary<string, IRuntimeValue> values, string key, bool otherwise) =>
        values.GetValueOrDefault(key) is BooleanValue flag ? flag.Value : otherwise;
}
