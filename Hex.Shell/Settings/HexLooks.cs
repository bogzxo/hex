using Hex.Core;

using Horizon.HIDL.Runtime;
using Horizon.UI.Drawing;

namespace Hex.Shell;

/// <summary>
/// A look of Hex's, a name and the visual settings it sets by their keys in the editor's section of settings.hor (the
/// glass, the effects and the motion), and the themes as well for one the user saved. Picking one sets every value it
/// has and leaves the rest alone, so the glass ones Hex comes with never touch the colours somebody chose. Visual Studio
/// does, it's the whole of that editor's look in one go, its theme, its font and its colours of C# as well.
/// </summary>
internal sealed record HexLook(string Name, IReadOnlyDictionary<string, IRuntimeValue> Values, bool BuiltIn = false);

/// <summary>
/// Hex's looks, the profiles of how it's drawn. They include Acrylic (system materials over a quiet palette), Graphite (neutral surfaces and restrained motion),
/// Solstice and Solstice Day (Hex's own, flush, an accent a mode),
/// Fluid Glass (clear glass that bends what is behind
/// it at its rim), Frosted Glass (thicker, blurrier, quieter behind a lot of text), Flat (solid
/// panels, nothing glows or glides) and Visual Studio (that editor's dark theme, square and flat, see
/// HexLooks.VisualStudio), and the user saves their own from whatever the settings are at. The user's are kept in the
/// editor's section as presets and the one picked last as preset, so Dawn and Dusk pick
/// from the same list and a look saved in either is there in the other.
/// <para>
/// A look is matched against the settings as they are, so picking one and then dragging a slider leaves no look picked,
/// the settings say Custom, until it's saved as one of the user's or another is picked.
/// </para>
/// </summary>
internal static partial class HexLooks
{
    /// <summary>The ones that come with Hex, by the names they're shown and kept under.</summary>
    public const string FLUID = "Fluid Glass", FROSTED = "Frosted Glass", FLAT = "Flat", VISUAL_STUDIO = "Visual Studio";

    /// <summary>The terminal section's theme, shared by both modes.</summary>
    public const string TERMINAL_THEME = "terminal_theme";

    // How near two numbers have to be to be the same setting, a slider lands on whatever the pointer made of it
    private const float NEAR = 0.002f;

    /// <summary>
    /// Clear glass with a bright rim and a strong lens, the light caught at the edges, the caret gliding, and none of the
    /// effects, a glow following the caret about was the first thing anybody asked to turn off.
    /// </summary>
    public static readonly HexLook Fluid = new(FLUID, new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal)
    {
        ["material"] = new StringValue("glass"),
        ["glass_blur"] = new NumberValue(UIGlass.Clear.Blur),
        ["glass_clarity"] = new NumberValue(UIGlass.Clear.Clarity),
        ["glass_bend"] = new NumberValue(UIGlass.Clear.Bend),
        ["decorative_effects"] = Values.Bool(false),
        ["effect_typing_sparks"] = Values.Bool(false),
        ["effect_sparks"] = Values.Bool(false),
        ["effect_caret_glow"] = Values.Bool(true),
        ["effect_spotlight"] = Values.Bool(false),
        ["effect_ripples"] = Values.Bool(false),
        ["effect_trail"] = Values.Bool(false),
        ["motion"] = new StringValue("system"),
        ["ui_animation"] = new NumberValue(1.0f),
        ["caret_glide"] = new NumberValue(EditorSettingsCatalog.CARET_GLIDE)
    }, BuiltIn: true);

    /// <summary>
    /// Thick frosted glass, a long blur and little of it coming through, with no bend, which is the glass's
    /// frosted kind. Easier behind a wall of text. Fluid's bend is what makes its glass liquid, see glass.slang.
    /// </summary>
    public static readonly HexLook Frosted = new(FROSTED, new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal)
    {
        ["material"] = new StringValue("glass"),
        ["glass_blur"] = new NumberValue(HexGlass.FROSTED_BLUR),
        ["glass_clarity"] = new NumberValue(HexGlass.FROSTED_CLARITY),
        ["glass_bend"] = new NumberValue(HexGlass.FROSTED_BEND),
        ["decorative_effects"] = Values.Bool(false),
        ["effect_typing_sparks"] = Values.Bool(false),
        ["effect_sparks"] = Values.Bool(false),
        ["effect_caret_glow"] = Values.Bool(true),
        ["effect_spotlight"] = Values.Bool(false),
        ["effect_ripples"] = Values.Bool(false),
        ["effect_trail"] = Values.Bool(false),
        ["motion"] = new StringValue("system"),
        ["ui_animation"] = new NumberValue(1.0f),
        ["caret_glide"] = new NumberValue(EditorSettingsCatalog.CARET_GLIDE)
    }, BuiltIn: true);

    /// <summary>
    /// Solid panels, no lights and no sparks, the caret jumping. The glass's sliders are left where they are, with the glass
    /// off they make nothing and they're there for when it goes back on.
    /// </summary>
    public static readonly HexLook Flat = new(FLAT, new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal)
    {
        ["material"] = new StringValue("solid"),
        ["decorative_effects"] = Values.Bool(false),
        ["effect_typing_sparks"] = Values.Bool(false),
        ["effect_sparks"] = Values.Bool(false),
        ["effect_caret_glow"] = Values.Bool(false),
        ["effect_spotlight"] = Values.Bool(false),
        ["effect_ripples"] = Values.Bool(false),
        ["effect_trail"] = Values.Bool(false),
        ["motion"] = new StringValue("system"),
        ["ui_animation"] = new NumberValue(1.0f),
        ["caret_glide"] = new NumberValue(0.0f)
    }, BuiltIn: true);

    private static readonly HexLook AeroAcrylic = MakeAero("acrylic");
    private static readonly HexLook AeroGlass = MakeAero("glass");

    /// <summary>Windows Aero colours and glass, with the material the platform can use.</summary>
    public static HexLook WindowsAero => AeroFor(OperatingSystem.IsWindows());

    internal static HexLook AeroFor(bool windows) => windows ? AeroAcrylic : AeroGlass;

    private static HexLook MakeAero(string material) => new(HexAeroColors.Name, new Dictionary<string, IRuntimeValue>(Flat.Values, StringComparer.Ordinal)
    {
        ["theme"] = new StringValue(HexAeroColors.Theme),
        ["theme_mode"] = new StringValue("light"),
        ["material"] = new StringValue(material),
        [TERMINAL_THEME] = new StringValue(AppearanceMigration.Match)
    }, BuiltIn: true);

    /// <summary>Visual Studio dark, see HexLooks.VisualStudio.</summary>
    public static readonly HexLook VisualStudio = MakeVisualStudio();

    /// <summary>The quiet neutral workspace, with shared colours in Dawn and Dusk.</summary>
    public static readonly HexLook Graphite = new("Graphite", new Dictionary<string, IRuntimeValue>(Flat.Values, StringComparer.Ordinal)
    {
        ["theme"] = new StringValue("graphite"),
        ["theme_mode"] = new StringValue("dark"),
        [TERMINAL_THEME] = new StringValue("graphite"),
        ["ui_animation"] = new NumberValue(1.0f)
    }, BuiltIn: true);

    /// <summary>
    /// Hex's own look and the one it comes in, a plum slate drawn flush with an accent a mode, Dawn's orange in the editor
    /// and Dusk's violet in the terminal (the themes solstice and solstice_dusk). Flat's stillness with those themes and
    /// C# in ReSharper's colours, so settings nobody touched are this look exactly (HexSettings.USUAL_LOOK).
    /// </summary>
    public static readonly HexLook Solstice = new("Solstice", new Dictionary<string, IRuntimeValue>(Flat.Values, StringComparer.Ordinal)
    {
        ["theme"] = new StringValue("solstice"),
        ["theme_mode"] = new StringValue(HexSettings.FollowsSystemByDefault ? "system" : "dark"),
        [TERMINAL_THEME] = new StringValue(AppearanceMigration.Match),
        [CSHARP_COLORS] = new StringValue("resharper")
    }, BuiltIn: true);

    /// <summary>Solstice on paper, for a bright room.</summary>
    public static readonly HexLook SolsticeDay = new("Solstice Day", new Dictionary<string, IRuntimeValue>(Flat.Values, StringComparer.Ordinal)
    {
        ["theme"] = new StringValue("solstice"),
        ["theme_mode"] = new StringValue("light"),
        [TERMINAL_THEME] = new StringValue(AppearanceMigration.Match),
        [CSHARP_COLORS] = new StringValue("resharper")
    }, BuiltIn: true);

    /// <summary>The Windows material and its solid-palette fallback, shared by the editor and terminal.</summary>
    public static readonly HexLook Acrylic = MakeAcrylic("Acrylic Dark", "acrylic");

    /// <summary>The light palette of the Acrylic look.</summary>
    public static readonly HexLook AcrylicLight = MakeAcrylic("Acrylic Light", "acrylic_light");

    private static HexLook MakeAcrylic(string name, string theme) => new(name, new Dictionary<string, IRuntimeValue>(Flat.Values, StringComparer.Ordinal)
    {
        ["theme"] = new StringValue("fluent"),
        ["theme_mode"] = new StringValue(theme == "acrylic_light" ? "light" : "dark"),
        ["material"] = new StringValue("acrylic"),
        [TERMINAL_THEME] = new StringValue(theme),
        ["ui_animation"] = new NumberValue(0.75f)
    }, BuiltIn: true);

    /// <summary>The ones that come with Hex, in the order they're shown.</summary>
    public static readonly HexLook[] BuiltIn = [Solstice, SolsticeDay, Graphite, Acrylic, AcrylicLight, Fluid, Frosted, Flat, VisualStudio, WindowsAero];

    /// <summary>
    /// Whether a skin's window is drawn flush, its panes against each other with no gaps between them and no round to
    /// their corners. A square theme is (Visual Studio's), and so are the Solstice ones, which keep the round of their
    /// controls and their popups: what's docked is square and what floats is round.
    /// </summary>
    public static bool Flush(Horizon.UI.Skinning.UISkin skin) =>
        skin.CornerRadius <= 0.0f || (skin.Theme is { } theme && theme.StartsWith("solstice", StringComparison.Ordinal));

    /// <summary>
    /// Whether a skin's window is drawn flush given whether glass is active. Liquid and frosted glass always float as
    /// rounded islands even on Solstice colour themes, while square themes remain flush.
    /// </summary>
    public static bool Flush(Horizon.UI.Skinning.UISkin skin, bool glassy) =>
        skin.CornerRadius <= 0.0f || (!glassy && Flush(skin));

    /// <summary>The selected preset, or the first preset that matches the current settings.</summary>
    public static HexLook? Current(HexSettings settings, string terminalTheme)
    {
        if (terminalTheme == HexSettings.MatchingTerminalTheme(settings.EditorSkin, settings.EditorTheme))
            terminalTheme = AppearanceMigration.Match;
        return HexPresets.Current(settings, terminalTheme, OperatingSystem.IsWindows())
            ?? BuiltIn.FirstOrDefault(look => look.Values.All(pair => Same(Get(settings, pair.Key, terminalTheme), pair.Value)));
    }

    /// <summary>Applies a preset's editor values.</summary>
    public static void Apply(HexLook look, HexSettings settings) => HexPresets.Apply(look, settings);

    /// <summary>The terminal theme a preset carries, or null to keep the current choice.</summary>
    public static string? TerminalTheme(HexLook look) => GetTheme(look, TERMINAL_THEME);

    private static string? GetTheme(HexLook look, string key) =>
        look.Values.GetValueOrDefault(key) is StringValue { Value.Length: > 0 } named ? named.Value : null;

    /// <summary>Captures the current appearance and terminal theme.</summary>
    public static Dictionary<string, IRuntimeValue> Capture(HexSettings settings, string terminalTheme) =>
        HexPresets.Capture(settings, terminalTheme);

    /// <summary>Deletes a saved preset by name.</summary>
    public static bool Delete(HexSettings settings, string name)
    {
        int index = settings.Presets.FindIndex(saved => saved.Name.Equals(name, StringComparison.OrdinalIgnoreCase));
        if (index < 0)
            return false;

        settings.Presets.RemoveAt(index);
        if (settings.Preset.Equals(name, StringComparison.OrdinalIgnoreCase))
            settings.Preset = string.Empty;
        return true;
    }

    /// <summary>The glass a look makes for the popups, as its values say and the settings fill in, null for a look with the glass off.</summary>
    public static UIGlass? GlassOf(HexLook look, HexSettings settings)
    {
        float Number(string key, float otherwise) => look.Values.TryGetValue(key, out IRuntimeValue? value) && value is NumberValue number ? number.Value : otherwise;

        bool on = (GetTheme(look, "material") ?? settings.Material) == "glass";
        if (!on)
            return null;

        return HexGlass.Popup(Number("glass_blur", settings.GlassBlur), Number("glass_clarity", settings.GlassClarity),
            Number("glass_bend", settings.GlassBend));
    }

    /// <summary>What a key of a look is in the settings now, Dusk's theme from what the mode says it is.</summary>
    public static IRuntimeValue? Get(HexSettings settings, string key, string terminalTheme) =>
        key == TERMINAL_THEME ? new StringValue(terminalTheme) : settings.ValueOf(key);

    // Whether two values of a setting are the same one, numbers as near as a slider lands
    internal static bool Same(IRuntimeValue? a, IRuntimeValue? b) => (a, b) switch
    {
        (NumberValue x, NumberValue y) => MathF.Abs(x.Value - y.Value) <= NEAR,
        (StringValue x, StringValue y) => x.Value == y.Value,
        (BooleanValue x, BooleanValue y) => x.Value == y.Value,
        _ => false
    };
}
