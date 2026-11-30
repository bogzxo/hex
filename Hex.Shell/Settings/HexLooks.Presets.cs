using Hex.Core;

using Horizon.HIDL.Runtime;

namespace Hex.Shell;

/// <summary>Named snapshots of appearance choices shared by Dawn and Dusk.</summary>
internal static class HexPresets
{
    public const string WindowsAcrylic = "Windows Acrylic";

    private static readonly HexLook[] BuiltIn =
    [
        FromLook(HexLooks.Solstice, mode: HexSettings.FollowsSystemByDefault ? "system" : "dark"),
        FromLook(HexLooks.Fluid),
        FromLook(HexLooks.Frosted),
        FromLook(HexLooks.Acrylic, WindowsAcrylic, "system"),
        FromLook(HexLooks.VisualStudio)
    ];

    private static readonly string[] Keys =
    [
        "theme", "theme_mode", "material", "glass_blur", "glass_clarity", "glass_bend",
        "motion", "ui_animation", "caret_glide", "decorative_effects", "effect_sparks", "effect_typing_sparks",
        "effect_caret_glow", "effect_spotlight", "effect_ripples", "effect_trail",
        "hdr", "hdr_headroom_cap", "frame_rate", "haptics", "scroll_speed", "middle_scroll_speed", "macos_system_momentum"
    ];

    private static HexLook FromLook(HexLook look, string? name = null, string? mode = null)
    {
        var values = new Dictionary<string, IRuntimeValue>(look.Values, StringComparer.Ordinal);
        AppearanceMigration.MapPreset(values);
        if (mode is not null)
            values["theme_mode"] = new StringValue(mode);
        if (values.ContainsKey("ui_animation"))
            values.TryAdd("motion", new StringValue("system"));
        return new(name ?? look.Name, values, BuiltIn: true);
    }

    public static List<HexLook> All(HexSettings settings, bool windows) =>
        [.. BuiltIn.Where(preset => windows || preset.Name != WindowsAcrylic),
            .. settings.Presets.Select(saved => new HexLook(saved.Name, saved.Values))];

    public static HexLook? Current(HexSettings settings, string terminalTheme, bool windows)
    {
        List<HexLook> all = All(settings, windows);
        return all.FirstOrDefault(preset => preset.Name.Equals(settings.Preset, StringComparison.OrdinalIgnoreCase) && Matches(preset))
            ?? all.Find(Matches);

        bool Matches(HexLook preset) => preset.Values.Where(pair => Allows(pair.Key) || pair.Key == HexLooks.TERMINAL_THEME).All(pair =>
            HexLooks.Same(pair.Key == HexLooks.TERMINAL_THEME ? new StringValue(terminalTheme) : settings.ValueOf(pair.Key), pair.Value));
    }

    internal static bool Allows(string key) =>
        Keys.Contains(key) || key is HexLooks.CODE_FONT or HexLooks.CSHARP_COLORS or HexLooks.VISUAL_STUDIO_KEYS;

    /// <summary>Applies the editor values and returns the terminal choice for the caller to apply.</summary>
    public static string? Apply(HexLook preset, HexSettings settings)
    {
        foreach (var (key, value) in preset.Values)
        {
            if (Allows(key))
                settings.TryApply(key, value);
        }

        settings.Preset = preset.Name;
        return HexLooks.TerminalTheme(preset);
    }

    public static Dictionary<string, IRuntimeValue> Capture(HexSettings settings, string terminalTheme)
    {
        var captured = new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal);
        foreach (string key in Keys)
            if (settings.ValueOf(key) is { } value)
                captured.Add(key, value);
        captured[HexLooks.TERMINAL_THEME] = new StringValue(terminalTheme);
        return captured;
    }

    public static bool Save(HexSettings settings, string name, string terminalTheme)
    {
        name = name.Trim();
        if (name.Length == 0 || BuiltIn.Any(preset => preset.Name.Equals(name, StringComparison.OrdinalIgnoreCase)))
            return false;

        var values = Capture(settings, terminalTheme);
        int existing = settings.Presets.FindIndex(preset => preset.Name.Equals(name, StringComparison.OrdinalIgnoreCase));
        if (existing >= 0)
        {
            name = settings.Presets[existing].Name;
            settings.Presets[existing] = (name, values);
        }
        else
            settings.Presets.Add((name, values));

        settings.Preset = name;
        return true;
    }
}
