using Hex.Core;
using Hex.Core.Modules;

using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>
/// The editor settings that are a plain value of its section, described once for both modes. Dawn applies them as they
/// change, and Dusk applies the ones that are its too (the effects, the backdrop) and writes the rest for Dawn to
/// reload. Dawn adds its theme, its size and the designer's skin, which only it knows the choices of. Their default
/// values are what Dawn's HexSettings starts with.
/// <para>
/// They're in the order the settings window shows them, by what they're about rather than which mode has them. The
/// editor first, since it's what a developer opens the settings for (its text, tabs and indentation at the very top,
/// then its code, files, git, running and debugging and its designer), then the program's own (its modules, how it
/// starts, Windows and Discord), then the terminal's own, then how Hex looks (the
/// profiles, the themes, the glass, the effects, the picture behind the code and the terminals), then the extensions.
/// </para>
/// </summary>
public static class EditorSettingsCatalog
{
    /// <summary>
    /// The sections, the part of the window before the dot and the section after it. Git and running a file have sections
    /// of their own under the editor, they were rows at the end of its code and the zoom and the debugger sat together.
    /// </summary>
    public const string LOOKS = "Appearance · Presets", THEME = "Appearance · Theme", MATERIAL = "Appearance · Material",
        MOTION = "Appearance · Motion and effects", DISPLAY = "Appearance · Display", TEXT_SIZE = "Appearance · Text and size",
        SCROLLING = "Appearance · Scrolling and haptics", WINDOW = "Appearance · Window",
        BACKDROP = "Appearance · Background picture", RENDERING = "Performance · Rendering", POWER = "Performance · Power",
        INTERFACE = WINDOW, GLASS = MATERIAL, EFFECTS = MOTION, BACKDROP_CODE = BACKDROP, BACKDROP_TERMINALS = BACKDROP,
        TEXT = "Editor · Text", CARET = "Editor · Caret", CODE = "Editor · Code", SAVE = "Editor · Save and format", FILES = "Editor · Files",
        GIT = "Editor · Git", RUN = "Editor · Run and debug", KEYS = "Editor · Keys", DESIGNER = "Editor · Designer";

    /// <summary>
    /// The Hex part, what's about the program itself rather than the text being edited: which of its modules are on, how
    /// it starts and stays, how it sits in Windows (<see cref="WindowsSource.GROUP"/>) and what Discord is told. Startup,
    /// Modules and Discord were sections of the editor's part, their rows are still found by "editor" (<see cref="formerly"/>).
    /// </summary>
    public const string STARTUP = "Hex · Startup";

    /// <summary>
    /// The AI part: the agents (the MCP server, the switch that turns every AI off, what finished chats do) and Local AI,
    /// the models on this machine, edit prediction and AI Edit. Local AI's own rows are kept here (the file, MCP's
    /// hex_settings_get and set and Dusk go by them) but the settings window shows only <see cref="LocalAiWindowRow"/> for
    /// them, the Local AI window has them all.
    /// </summary>
    public const string AGENTS = "AI · Agents", AI = "AI · Local AI";

    /// <summary>The row of the settings window that sends to the Local AI window, which keeps nothing of its own.</summary>
    public const string LOCAL_AI_WINDOW = "local_ai_window";

    /// <summary>
    /// Whether a setting is the Local AI window's, a row the settings window leaves out (it's still in the file and
    /// MCP's settings): the local models, the llama.cpp server, edit prediction and AI Edit.
    /// </summary>
    public static bool IsLocalAiWindows(string key) => key != LOCAL_AI_WINDOW && (key == "edit_predictions" || key.StartsWith("edit_predictions_", StringComparison.Ordinal) || key.StartsWith("llamacpp_", StringComparison.Ordinal)
        || key.StartsWith("local_ai_", StringComparison.Ordinal) || key.StartsWith("ai_edit_", StringComparison.Ordinal));

    /// <summary>The one row of AI, Local AI the settings window shows, a button to the Local AI window found by every word of what it has.</summary>
    public static readonly UISetting LocalAiWindowRow = new(LOCAL_AI_WINDOW, HexText.Get("settings_catalog.local_ai_window_title"), UIFormKind.Text,
        HexText.Get("settings_catalog.local_ai_window_help"), AI, Buttons: [HexText.Get("settings_catalog.local_ai_window_button")], ButtonsOnly: true,
        Keywords: HexText.Strings.GetValueOrDefault($"settings_keywords.{LOCAL_AI_WINDOW}", string.Empty));

    /// <summary>
    /// The Performance part, what trades the machine's work for how Hex feels: how soon the screen shows what a hand
    /// did (<c>low_latency</c>, the engine's WindowManager.LowLatency).
    /// </summary>
    public const string LATENCY = "Performance · Latency";

    /// <summary>The row of the Performance part that says what its switches cost a battery, which keeps nothing of its own.</summary>
    public const string PERFORMANCE_NOTE = "performance_battery_note";

    /// <summary>The Discord section of Hex: what Rich Presence shows of what is being edited (docs/discord.md).</summary>
    public const string DISCORD = "Hex · Discord";

    /// <summary>The Modules section of Hex: optional feature modules that can be switched on or off.</summary>
    public const string MODULES = "Hex · Modules";

    /// <summary>The Photos section of Hex, the Photos module's own rows (Hex Photos, the picture viewer), hidden while the module is off.</summary>
    public const string PHOTOS = "Hex · Photos";

    /// <summary>The Horizon section of Hex, the Horizon engine preview and hot-reload settings, hidden while the module is off.</summary>
    public const string HORIZON = HorizonModule.Section;

    /// <summary>
    /// The Link part. Connection is this machine's own side (on or off, its name, port and whether it's found), Sync what
    /// travels between the machines and what doesn't, Agents what a linked device's agents may do here (the slot of the
    /// per-device grants) and Publish the gate on the changes a linked agent keeps private. A section with no row isn't shown.
    /// </summary>
    public const string LINK = "Link · Connection", LINK_SYNC = "Link · Sync", LINK_AGENTS = "Link · Agents", LINK_PUBLISH = "Link · Publish";

    /// <summary>The key of the folders Link's synced files leave out the operating system's own files for.</summary>
    public const string LINK_SYSTEM_FILE_FOLDERS = "link_system_file_folders";

    /// <summary>
    /// The row that says whether the system lets Hex post notifications (PlatformNotifications.Permission), with a button
    /// to the system's own settings for them. It keeps nothing of its own.
    /// </summary>
    public const string NOTIFY_PERMISSION = "notify_permission";

    public const string GIT_ENABLED = "git_enabled";

    public static bool RequiresGit(string key) => key != GIT_ENABLED && key.StartsWith("git_", StringComparison.Ordinal);

    /// <summary>
    /// The sections in the order they're shown inside their parts, the editor's text first, Hex's modules first of the
    /// program's own and the looks first of how Hex looks, they're the whole of the rest of it in one go.
    /// </summary>
    public static string[] Sections => ModuleCatalog.Sections;

    private static readonly string[] BuiltInSections = [TEXT, CARET, CODE, SAVE, FILES, GIT, RUN, KEYS, DESIGNER,
        MODULES, PHOTOS, HORIZON, STARTUP, WindowsSource.GROUP, DISCORD,
        LOOKS, THEME, MATERIAL, MOTION, DISPLAY, TEXT_SIZE, SCROLLING, WINDOW, BACKDROP,
        LATENCY, RENDERING, POWER,
        AGENTS, AI, LINK, LINK_SYNC, LINK_AGENTS, LINK_PUBLISH];

    /// <summary>
    /// The parts of the settings window in the order they're shown, whichever mode a setting is (Dusk's theme is the
    /// terminal's and goes with Dawn's under how Hex looks). The editor comes first, the window opens on it, and Hex, the
    /// program's own, right after it.
    /// </summary>
    public static string[] Parts => ModuleCatalog.Parts;

    private static readonly string[] BuiltInParts = ["Editor", HEX_PART, "Terminal", "Appearance", "Performance", "AI", "Link", "Extensions"];

    /// <summary>The part of the program itself, its modules, startup, Windows and Discord.</summary>
    public const string HEX_PART = "Hex";

    /// <summary>
    /// The section words a row was found by before the sections were drawn again, by its key, added to the words it's
    /// searched by so "motion" and "run and debug" still find the rows that moved out of them.
    /// </summary>
    private static readonly Dictionary<string, string> formerly = new(StringComparer.Ordinal)
    {
        ["caret_glide"] = "motion", ["ui_animation"] = "motion", ["scroll_speed"] = "motion", ["middle_scroll_speed"] = "motion",
        ["mcp_server"] = "run and debug", ["no_ai"] = "run and debug", ["agents_resume_after_limit"] = "run and debug", ["agents_auto_settle_seconds"] = "run and debug",
        ["link"] = "run and debug", ["link_port"] = "run and debug", ["link_name"] = "run and debug", ["link_discoverable"] = "run and debug", ["link_talk_open_on_message"] = "run and debug",
        ["format_on_type"] = "text", ["format_on_save"] = "files", ["trim_whitespace"] = "files", ["final_newline"] = "files", ["auto_save"] = "files", ["auto_save_delay"] = "files",
        ["reopen_last"] = "files editor", ["whats_changed_on_update"] = "startup release notes", ["persistent_process"] = "files editor", ["persistent_at_login"] = "files editor",
        ["module_link"] = "editor", ["module_local_ai"] = "editor", ["module_agentic"] = "editor", ["module_notebooks"] = "editor", ["module_designer"] = "editor",
        ["discord_presence"] = "editor", ["discord_show_file"] = "editor", ["discord_show_workspace"] = "editor", ["discord_show_language_icon"] = "editor",
        ["discord_idle_minutes"] = "editor", ["discord_hide_globs"] = "editor",
        ["files_exclude"] = "search", ["search_exclude"] = "search", ["search_use_ignore_files"] = "search",
        ["visual_studio_keys"] = "code", ["code_zoom"] = "code", ["code_font"] = "code", ["wrap_code"] = "code", ["minimap"] = "code",
        ["cursor_style"] = "text", ["caret_fast_after"] = "text", ["caret_fast_rate"] = "text",
        ["interface_size"] = "panels", ["panels"] = "panels",
        ["backdrop_scale"] = "backdrop picture", ["backdrop_across"] = "backdrop picture", ["backdrop_up"] = "backdrop picture", ["backdrop_stretch"] = "backdrop picture"
    };

    /// <summary>
    /// How the code is typed and drawn, tabs, indentation, line numbers and guides, and whether a project's .editorconfig
    /// has the last word, the rulers, the whitespace drawn, the caret's look and sticky scroll, and formatting on save (a
    /// row of Editor, Files). Dawn's TextSettingsSource has them and applies them to every open file, they're not in
    /// <see cref="Settings"/> since those are the editor's own source's.
    /// </summary>
    public static readonly UISetting[] Text = Linked(
    [
        new("tab_size", HexText.Get("settings_text.tab_size_title"), UIFormKind.Whole, HexText.Get("settings_text.tab_size_help"), TEXT, Least: 1.0f, Most: 16.0f),
        new("insert_spaces", HexText.Get("settings_text.insert_spaces_title"), UIFormKind.Flag, HexText.Get("settings_text.insert_spaces_help"), TEXT),
        new("detect_indentation", HexText.Get("settings_text.detect_indentation_title"), UIFormKind.Flag, HexText.Get("settings_text.detect_indentation_help"), TEXT),
        new("line_numbers", HexText.Get("settings_text.line_numbers_title"), UIFormKind.Flag, HexText.Get("settings_text.line_numbers_help"), TEXT),
        new("indent_guides", HexText.Get("settings_text.indent_guides_title"), UIFormKind.Flag, HexText.Get("settings_text.indent_guides_help"), TEXT),
        new("editorconfig", HexText.Get("settings_text.editorconfig_title"), UIFormKind.Flag, HexText.Get("settings_text.editorconfig_help"), TEXT),
        new("rulers", HexText.Get("settings_text.rulers_title"), UIFormKind.Text, HexText.Get("settings_text.rulers_help"), TEXT, Placeholder: HexText.Get("settings_text.rulers_placeholder")),
        TextChoice("render_whitespace", ["none", "selection", "boundary", "all"]),
        TextChoice("cursor_style", ["line", "block", "underline"]),
        new("caret_fast_after", HexText.Get("settings_text.caret_fast_after_title"), UIFormKind.Number, HexText.Get("settings_text.caret_fast_after_help"), CARET, Least: 0.0f, Most: 3.0f, Step: 0.1f, Slider: true, Unit: "s"),
        new("caret_fast_rate", HexText.Get("settings_text.caret_fast_rate_title"), UIFormKind.Number, HexText.Get("settings_text.caret_fast_rate_help"), CARET, Least: 30.0f, Most: 200.0f, Step: 5.0f, Slider: true, Unit: "/s"),
        new("sticky_scroll", HexText.Get("settings_text.sticky_scroll_title"), UIFormKind.Flag, HexText.Get("settings_text.sticky_scroll_help"), TEXT),
        new("format_on_save", HexText.Get("settings_text.format_on_save_title"), UIFormKind.Flag, HexText.Get("settings_text.format_on_save_help"), SAVE),
        new("format_on_type", HexText.Get("settings_text.format_on_type_title"), UIFormKind.Flag, HexText.Get("settings_text.format_on_type_help"), SAVE),
        Patterns("files_exclude"),
        Patterns("search_exclude"),
        new("search_use_ignore_files", HexText.Get("settings_text.search_use_ignore_files_title"), UIFormKind.Flag, HexText.Get("settings_text.search_use_ignore_files_help"), FILES),
        new("explorer_auto_reveal", HexText.Get("settings_text.explorer_auto_reveal_title"), UIFormKind.Flag, HexText.Get("settings_text.explorer_auto_reveal_help"), FILES)
    ]);

    /// <summary>
    /// A row of globs of Editor, Search, a line a pattern with its own pencil and bin. Its words are in settings_text,
    /// files_exclude_title, its sentence files_exclude_help and what a new one looks like files_exclude_placeholder. The
    /// button under them says Add Pattern (a list row's <see cref="UISetting.ValuePlaceholder"/>, it has no values).
    /// </summary>
    private static UISetting Patterns(string key) =>
        new(key, HexText.Get($"settings_text.{key}_title"), UIFormKind.List, HexText.Get($"settings_text.{key}_help"), FILES,
            KeyPlaceholder: HexText.Get($"settings_text.{key}_placeholder"), ValuePlaceholder: HexText.Get("settings_text.add_pattern"));

    /// <summary>
    /// A row of Editor, AI that is a list, a line an item with its own pencil and bin, its words in settings_catalog by its
    /// key (_title, _help, and what a new one looks like in _placeholder), the button under them _add.
    /// </summary>
    private static UISetting AiList(string key) =>
        new(key, HexText.Get($"settings_catalog.{key}_title"), UIFormKind.List, HexText.Get($"settings_catalog.{key}_help"), AI,
            KeyPlaceholder: HexText.Get($"settings_catalog.{key}_placeholder"), ValuePlaceholder: HexText.Get($"settings_catalog.{key}_add"));

    /// <summary>The row of llama.cpp's buttons, Set Up llama.cpp, Start and Stop, which keeps nothing of its own.</summary>
    public const string LLAMACPP_SETUP = "llamacpp_setup";

    /// <summary>The buttons of llama.cpp's row, which one is which.</summary>
    public const int LLAMACPP_SET_UP = 0, LLAMACPP_START = 1, LLAMACPP_STOP = 2;

    /// <summary>A text row of llama.cpp's, its words in settings_catalog by its key (_title, _help, _placeholder).</summary>
    private static UISetting LlamaText(string key) =>
        new(key, HexText.Get($"settings_catalog.{key}_title"), UIFormKind.Text, HexText.Get($"settings_catalog.{key}_help"), AI,
            Placeholder: HexText.Get($"settings_catalog.{key}_placeholder"));

    /// <summary>The buttons of a model row, which one is which.</summary>
    public const int MODEL_CHANGE = 0;

    /// <summary>A role's model row: its name to read, and Change... to open the picker. Its words are in settings_catalog by its key.</summary>
    private static UISetting ModelRow(string key) =>
        new(key, HexText.Get($"settings_catalog.{key}_title"), UIFormKind.Text, HexText.Get($"settings_catalog.{key}_help"), AI,
            Placeholder: HexText.Get($"settings_catalog.{key}_placeholder"), Buttons: [HexText.Get("settings_catalog.local_ai_change_button")], ReadOnly: true);

    /// <summary>The key of edit prediction's API key, a secret: listed and handed to agents as set or not, never as it is.</summary>
    public const string PREDICTION_KEY = "edit_predictions_api_key";

    /// <summary>
    /// Whether a setting is a secret, whose value is never shown where settings are listed (MCP's hex_settings_get) but as
    /// whether it's set. The settings window's own box for it draws stars.
    /// </summary>
    public static bool IsSecret(string key) => key == PREDICTION_KEY;

    /// <summary>What a secret is listed as: "set" when it has a value, empty when it hasn't.</summary>
    public static IRuntimeValue? Masked(string key, IRuntimeValue? value) =>
        !IsSecret(key) ? value : new StringValue(value is StringValue { Value.Length: > 0 } ? "set" : string.Empty);

    /// <summary>
    /// The row that says what the render scale came to, the scale, the pixels the frame is drawn with and the window's,
    /// and what blows it up. Read only and Dawn's alone, it asks the running engine (Dusk keeps the same file and
    /// hasn't one to ask).
    /// </summary>
    public static readonly UISetting RenderNow = new("render_scale_now", HexText.Get("settings_catalog.render_scale_now_title"), UIFormKind.Text,
        HexText.Get("settings_catalog.render_scale_now_help"), RENDERING, ReadOnly: true);

    /// <summary>The buttons of the picture's row, which one is which.</summary>
    public const int CHOOSE_PICTURE = 0, USUAL_PICTURE = 1;

    /// <summary>
    /// The row with the button that lays the picture out by hand, in Dawn behind the code and in Dusk behind the terminals,
    /// whichever window the settings are in (an ArrangeOverlay over the editor or the terminals). It keeps nothing of its own.
    /// </summary>
    public const string ARRANGE_BACKDROP = "backdrop_arrange";

    /// <summary>How long the caret takes to glide about two thirds of the way to where it went, as it comes.</summary>
    public const float CARET_GLIDE = 0.045f;

    internal static string[] ThemeModes => OperatingSystem.IsWindows() || OperatingSystem.IsMacOS()
        ? ["system", "light", "dark"] : ["light", "dark"];

    internal static readonly UISetting InterfaceSize = AppearanceRow("interface_size", TEXT_SIZE, UIFormKind.Choice) with
    {
        Choices = [.. HexFrame.Scales.Select(scale => $"{scale * 100:0}%")]
    };

    private static readonly UISetting[] BuiltInSettings = Linked(
    [
        AppearanceRow("appearance_presets", LOOKS, UIFormKind.Text) with { ButtonsOnly = true },
        ThemeCards.Row(),
        AppearanceChoice("theme_mode", THEME, ThemeModes),
        AppearanceChoice(HexAeroColors.ColorKey, THEME, HexAeroColors.Ids, UIFormKind.Cards),
        AppearanceRow(HexAeroColors.IntensityKey, THEME, UIFormKind.Number) with
        {
            Least = HexAeroColors.LeastIntensity, Most = HexAeroColors.MostIntensity, Step = 1, Slider = true, Unit = "%"
        },
        AppearanceRow(HexAeroColors.TransparencyKey, THEME, UIFormKind.Flag),
        MaterialCards.Row(),
        AppearanceChoice("glass_style", MATERIAL, ["fluid", "frosted", "custom"]) with { Advanced = true },
        new("glass_blur", HexText.Get("settings_catalog.glass_blur_title"), UIFormKind.Number, HexText.Get("settings_catalog.glass_blur_help"), MATERIAL, Least: 0.0f, Most: 64.0f, Step: 1.0f, Advanced: true, Slider: true, Unit: "px"),
        new("glass_clarity", HexText.Get("settings_catalog.glass_clarity_title"), UIFormKind.Number, HexText.Get("settings_catalog.glass_clarity_help"), MATERIAL, Least: 0.0f, Most: 1.0f, Step: 0.01f, Advanced: true, Slider: true),
        new("glass_bend", HexText.Get("settings_catalog.glass_bend_title"), UIFormKind.Number, HexText.Get("settings_catalog.glass_bend_help"), MATERIAL, Least: 0.0f, Most: 24.0f, Step: 0.5f, Advanced: true, Slider: true, Unit: "px"),

        AppearanceChoice("motion", MOTION, ["system", "reduced"]),
        AppearanceRow("decorative_effects", MOTION, UIFormKind.Flag),
        new("effect_sparks", HexText.Get("settings_catalog.effect_sparks_title"), UIFormKind.Flag, HexText.Get("settings_catalog.effect_sparks_help"), MOTION),
        new("effect_caret_glow", HexText.Get("settings_catalog.effect_caret_glow_title"), UIFormKind.Flag, HexText.Get("settings_catalog.effect_caret_glow_help"), MOTION),
        new("effect_spotlight", HexText.Get("settings_catalog.effect_spotlight_title"), UIFormKind.Flag, HexText.Get("settings_catalog.effect_spotlight_help"), MOTION),
        new("effect_ripples", HexText.Get("settings_catalog.effect_ripples_title"), UIFormKind.Flag, HexText.Get("settings_catalog.effect_ripples_help"), MOTION),
        new("effect_trail", HexText.Get("settings_catalog.effect_trail_title"), UIFormKind.Flag, HexText.Get("settings_catalog.effect_trail_help"), MOTION),
        AppearanceRow("effect_typing_sparks", MOTION, UIFormKind.Flag),

        Choice("render_scale", RENDERING, ["auto", "native", "manual"]),
        new("render_scale_percent", HexText.Get("settings_catalog.render_scale_percent_title"), UIFormKind.Number, HexText.Get("settings_catalog.render_scale_percent_help"), RENDERING, Least: 25.0f, Most: 100.0f, Step: 5.0f, Slider: true, Unit: "%"),
        Choice("render_composition", RENDERING, ["native_ui", "whole_frame"]),
        Choice("render_upscaler", RENDERING, ["cas", "fsr1", "gsr1", "bilinear", "nearest"]),
        new("render_sharpness", HexText.Get("settings_catalog.render_sharpness_title"), UIFormKind.Number, HexText.Get("settings_catalog.render_sharpness_help"), RENDERING, Least: 0.0f, Most: 1.0f, Step: 0.05f, Slider: true),
        InterfaceSize,
        Choice("text_smoothing", TEXT_SIZE, ["auto", "subpixel", "grayscale"]),
        AppearanceChoice("hdr", DISPLAY, ["auto", "off"]),
        Choice("frame_rate", DISPLAY, Hex.Core.HexSettings.FrameRates),
        AppearanceRow("hdr_headroom_cap", DISPLAY, UIFormKind.Number) with
            { Least = Hex.Core.HexSettings.LEAST_HDR_HEADROOM_CAP, Most = Hex.Core.HexSettings.MOST_HDR_HEADROOM_CAP, Step = 0.1f, Slider = true, Unit = "?", Advanced = true },
        new("low_latency", HexText.Get("settings_catalog.low_latency_title"), UIFormKind.Flag, HexText.Get("settings_catalog.low_latency_help"), LATENCY),
        AppearanceRow("reduce_on_battery", POWER, UIFormKind.Flag),
        new(PERFORMANCE_NOTE, HexText.Get("settings_catalog.performance_battery_note_title"), UIFormKind.Text, HexText.Get("settings_catalog.performance_battery_note_help"), POWER, ButtonsOnly: true),

        new("ui_animation", HexText.Get("settings_catalog.ui_animation_title"), UIFormKind.Number, HexText.Get("settings_catalog.ui_animation_help"), MOTION, Least: 0.25f, Most: 3.0f, Step: 0.05f, Slider: true, Unit: "×", Advanced: true),
        new("scroll_speed", HexText.Get("settings_catalog.scroll_speed_title"), UIFormKind.Number, HexText.Get("settings_catalog.scroll_speed_help"), SCROLLING, Least: 0.25f, Most: 5.0f, Step: 0.25f, Slider: true, Unit: "×"),
        Choice("haptics", SCROLLING, Hex.Core.HexSettings.HapticsChoices),
        new("middle_scroll_speed", HexText.Get("settings_catalog.middle_scroll_speed_title"), UIFormKind.Number, HexText.Get("settings_catalog.middle_scroll_speed_help"), SCROLLING, Least: 0.25f, Most: 5.0f, Step: 0.25f, Slider: true, Unit: "×", Advanced: true),
        new("macos_system_momentum", HexText.Get("settings_catalog.macos_system_momentum_title"), UIFormKind.Flag, HexText.Get("settings_catalog.macos_system_momentum_help"), SCROLLING, Advanced: true),
        new("caret_glide", HexText.Get("settings_catalog.caret_glide_title"), UIFormKind.Number, HexText.Get("settings_catalog.caret_glide_help"), CARET, Least: 0.0f, Most: 0.3f, Step: 0.005f, Slider: true, Unit: "s"),
        AppearanceRow("appearance_code_text", TEXT_SIZE, UIFormKind.Text) with
            { ButtonsOnly = true, Buttons = [SettingsPageTexts.Appearance("code_font"), SettingsPageTexts.Appearance("code_zoom")] },
        new("panels", HexText.Get("settings_page.put_back"), UIFormKind.Text, HexText.Get("settings_page.panels_help"), WINDOW,
            Buttons: [HexText.Get("settings_page.put_back")], ButtonsOnly: true),

        new("backdrop", HexText.Get("settings_catalog.backdrop_title"), UIFormKind.Flag, HexText.Get("settings_catalog.backdrop_help"), BACKDROP),
        new("backdrop_terminal", HexText.Get("settings_catalog.backdrop_terminal_title"), UIFormKind.Flag, HexText.Get("settings_catalog.backdrop_terminal_help"), BACKDROP),
        new("backdrop_image", HexText.Get("settings_catalog.backdrop_image_title"), UIFormKind.Text, HexText.Get("settings_catalog.backdrop_image_help"), BACKDROP, Buttons: [HexText.Get("settings_catalog.backdrop_image_button_0"), HexText.Get("settings_catalog.backdrop_image_button_1")], Placeholder: HexText.Get("settings_catalog.backdrop_image_placeholder")),
        new(ARRANGE_BACKDROP, HexText.Get("settings_catalog.backdrop_arrange_title"), UIFormKind.Text, HexText.Get("settings_catalog.backdrop_arrange_help"), BACKDROP, Buttons: [HexText.Get("settings_catalog.backdrop_arrange_button")], ButtonsOnly: true),
        new("backdrop_opacity", HexText.Get("settings_catalog.backdrop_opacity_title"), UIFormKind.Number, HexText.Get("settings_catalog.backdrop_opacity_help"), BACKDROP, Least: 0.0f, Most: 1.0f, Step: 0.01f, Slider: true),
        new("backdrop_scale", HexText.Get("settings_catalog.backdrop_scale_title"), UIFormKind.Number, HexText.Get("settings_catalog.backdrop_scale_help"), BACKDROP_CODE, Least: 0.05f, Most: 1.5f, Step: 0.01f, Advanced: true, Slider: true),
        new("backdrop_across", HexText.Get("settings_catalog.backdrop_across_title"), UIFormKind.Number, HexText.Get("settings_catalog.backdrop_across_help"), BACKDROP_CODE, Least: -0.5f, Most: 1.0f, Step: 0.01f, Advanced: true, Slider: true),
        new("backdrop_up", HexText.Get("settings_catalog.backdrop_up_title"), UIFormKind.Number, HexText.Get("settings_catalog.backdrop_up_help"), BACKDROP_CODE, Least: -0.5f, Most: 1.0f, Step: 0.01f, Advanced: true, Slider: true),
        new("backdrop_stretch", HexText.Get("settings_catalog.backdrop_stretch_title"), UIFormKind.Number, HexText.Get("settings_catalog.backdrop_stretch_help"), BACKDROP_CODE, Least: Hex.Core.HexSettings.LEAST_STRETCH, Most: Hex.Core.HexSettings.MOST_STRETCH, Step: 0.01f, Advanced: true, Slider: true, Unit: "×"),
        new("terminal_backdrop_scale", HexText.Get("settings_catalog.terminal_backdrop_scale_title"), UIFormKind.Number, HexText.Get("settings_catalog.terminal_backdrop_scale_help"), BACKDROP_TERMINALS, Least: 0.05f, Most: 1.5f, Step: 0.01f, Advanced: true, Slider: true),
        new("terminal_backdrop_across", HexText.Get("settings_catalog.terminal_backdrop_across_title"), UIFormKind.Number, HexText.Get("settings_catalog.terminal_backdrop_across_help"), BACKDROP_TERMINALS, Least: -0.5f, Most: 1.0f, Step: 0.01f, Advanced: true, Slider: true),
        new("terminal_backdrop_up", HexText.Get("settings_catalog.terminal_backdrop_up_title"), UIFormKind.Number, HexText.Get("settings_catalog.terminal_backdrop_up_help"), BACKDROP_TERMINALS, Least: -0.5f, Most: 1.0f, Step: 0.01f, Advanced: true, Slider: true),
        new("terminal_backdrop_stretch", HexText.Get("settings_catalog.terminal_backdrop_stretch_title"), UIFormKind.Number, HexText.Get("settings_catalog.terminal_backdrop_stretch_help"), BACKDROP_TERMINALS, Least: Hex.Core.HexSettings.LEAST_STRETCH, Most: Hex.Core.HexSettings.MOST_STRETCH, Step: 0.01f, Advanced: true, Slider: true, Unit: "×"),
        new("backdrop_wrap", HexText.Get("settings_catalog.backdrop_wrap_title"), UIFormKind.Flag, HexText.Get("settings_catalog.backdrop_wrap_help"), BACKDROP, Advanced: true),
        new("backdrop_wrap_margin", HexText.Get("settings_catalog.backdrop_wrap_margin_title"), UIFormKind.Number, HexText.Get("settings_catalog.backdrop_wrap_margin_help"), BACKDROP, Least: 0.0f, Most: 80.0f, Advanced: true, Slider: true, Unit: "px"),
        new("wrap_flow", HexText.Get("settings_catalog.wrap_flow_title"), UIFormKind.Number, HexText.Get("settings_catalog.wrap_flow_help"), BACKDROP, Least: 0.0f, Most: 40.0f, Advanced: true, Slider: true, Unit: "px"),

        new("code_zoom", HexText.Get("settings_catalog.code_zoom_title"), UIFormKind.Number, HexText.Get("settings_catalog.code_zoom_help"), TEXT, Least: 0.5f, Most: 3.0f, Step: 0.05f, Slider: true, Unit: "×"),
        new("code_font", HexText.Get("settings_catalog.code_font_title"), UIFormKind.Choice, HexText.Get("settings_catalog.code_font_help"), TEXT, CodeFonts()),
        new("wrap_code", HexText.Get("settings_catalog.wrap_code_title"), UIFormKind.Flag, HexText.Get("settings_catalog.wrap_code_help"), TEXT),
        new("minimap", HexText.Get("settings_catalog.minimap_title"), UIFormKind.Flag, HexText.Get("settings_catalog.minimap_help"), TEXT),
        new("spell_check", HexText.Get("spelling.title"), UIFormKind.Flag, HexText.Get("spelling.help"), CODE),
        new("spell_check_language", HexText.Get("spelling.language"), UIFormKind.Text, HexText.Get("spelling.language_help"), CODE, Placeholder: HexText.Get("spelling.language_placeholder")),
        new("spelling_system", HexText.Get("settings_catalog.spelling_system_title"), UIFormKind.Flag, HexText.Get("settings_catalog.spelling_system_help"), CODE),
        new("inlay_hints", HexText.Get("settings_catalog.inlay_hints_title"), UIFormKind.Flag, HexText.Get("settings_catalog.inlay_hints_help"), CODE),
        new("code_lens_references", HexText.Get("settings_catalog.code_lens_references_title"), UIFormKind.Flag, HexText.Get("settings_catalog.code_lens_references_help"), CODE),
        new("semantic_highlighting", HexText.Get("settings_catalog.semantic_highlighting_title"), UIFormKind.Flag, HexText.Get("settings_catalog.semantic_highlighting_help"), CODE),
        Choice("csharp_colors", CODE, ["resharper", "visual_studio", "skin"]),
        new("visual_studio_keys", HexText.Get("settings_catalog.visual_studio_keys_title"), UIFormKind.Flag, HexText.Get("settings_catalog.visual_studio_keys_help"), KEYS),

        new("reopen_last", HexText.Get("settings_catalog.reopen_last_title"), UIFormKind.Flag, HexText.Get("settings_catalog.reopen_last_help"), STARTUP),
        new("whats_changed_on_update", HexText.Get("settings_catalog.whats_changed_on_update_title"), UIFormKind.Flag, HexText.Get("settings_catalog.whats_changed_on_update_help"), STARTUP),
        new("macos_native_menu", HexText.Get("settings_catalog.macos_native_menu_title"), UIFormKind.Flag, HexText.Get("settings_catalog.macos_native_menu_help"), WINDOW),
        new("persistent_process", HexText.Get("settings_catalog.persistent_process_title"), UIFormKind.Flag, HexText.Get("settings_catalog.persistent_process_help"), STARTUP),
        new("persistent_at_login", HexText.Get("settings_catalog.persistent_at_login_title"), UIFormKind.Flag, HexText.Get("settings_catalog.persistent_at_login_help"), STARTUP),
        new("trim_whitespace", HexText.Get("settings_catalog.trim_whitespace_title"), UIFormKind.Flag, HexText.Get("settings_catalog.trim_whitespace_help"), SAVE),
        new("final_newline", HexText.Get("settings_catalog.final_newline_title"), UIFormKind.Flag, HexText.Get("settings_catalog.final_newline_help"), SAVE),
        new("auto_save", HexText.Get("settings_catalog.auto_save_title"), UIFormKind.Flag, HexText.Get("settings_catalog.auto_save_help"), SAVE),
        new("auto_save_delay", HexText.Get("settings_catalog.auto_save_delay_title"), UIFormKind.Number, HexText.Get("settings_catalog.auto_save_delay_help"), SAVE, Least: 0.5f, Most: 10.0f, Step: 0.5f, Slider: true, Unit: "s"),
        new("files_associations", HexText.Get("settings_catalog.files_associations_title"), UIFormKind.Pairs, HexText.Get("settings_catalog.files_associations_help"), FILES,
            KeyPlaceholder: HexText.Get("settings_catalog.files_associations_key_placeholder"), ValuePlaceholder: HexText.Get("settings_catalog.files_associations_value_placeholder")),

        new("edit_predictions", HexText.Get("settings_catalog.edit_predictions_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_help"), AI),
        Choice("edit_predictions_invocation", AI, ["after_typing", "shortcut"]),
        Choice("edit_predictions_mode", AI, ["eager", "subtle"]),
        Choice("edit_predictions_provider", AI, ["ollama", "openai", Hex.Core.HexSettings.LLAMACPP, "link"]),
        new("edit_predictions_api_url", HexText.Get("settings_catalog.edit_predictions_api_url_title"), UIFormKind.Text, HexText.Get("settings_catalog.edit_predictions_api_url_help"), AI,
            Placeholder: HexText.Get("settings_catalog.edit_predictions_api_url_placeholder")),
        new("edit_predictions_model", HexText.Get("settings_catalog.edit_predictions_model_title"), UIFormKind.Text, HexText.Get("settings_catalog.edit_predictions_model_help"), AI,
            Placeholder: HexText.Get("settings_catalog.edit_predictions_model_placeholder")),
        new(PREDICTION_KEY, HexText.Get("settings_catalog.edit_predictions_api_key_title"),
            UIFormKind.Secret,
            HexText.Get("settings_catalog.edit_predictions_api_key_help"), AI, Placeholder: HexText.Get("settings_catalog.edit_predictions_api_key_placeholder")),
        Choice("edit_predictions_prompt_format", AI, ["infer", "zeta21", "zeta2", "qwen", "code_llama", "star_coder", "deepseek_coder", "code_gemma", "codestral"]),
        Choice("edit_predictions_kind", AI, ["auto", "edit_model", "fim", "instruct", "fim_instruct"]),
        new("edit_predictions_max_tokens", HexText.Get("settings_catalog.edit_predictions_max_tokens_title"), UIFormKind.Whole, HexText.Get("settings_catalog.edit_predictions_max_tokens_help"), AI, Least: 16.0f, Most: 2048.0f),
        new("edit_predictions_debounce", HexText.Get("settings_catalog.edit_predictions_debounce_title"), UIFormKind.Whole, HexText.Get("settings_catalog.edit_predictions_debounce_help"), AI, Least: 0.0f, Most: 2000.0f, Unit: "ms"),
        AiList("edit_predictions_disabled_languages"),
        AiList(Hex.Core.HexSettings.EDIT_PREDICTIONS_EXCLUDE),
        new("edit_predictions_workspace", HexText.Get("settings_catalog.edit_predictions_workspace_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_workspace_help"), AI),
        new("edit_predictions_share", HexText.Get("settings_catalog.edit_predictions_share_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_share_help"), AI),
        new("edit_predictions_terminal", HexText.Get("settings_catalog.edit_predictions_terminal_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_terminal_help"), AI),
        new("edit_predictions_renames", HexText.Get("settings_catalog.edit_predictions_renames_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_renames_help"), AI),
        new("edit_predictions_far", HexText.Get("settings_catalog.edit_predictions_far_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_far_help"), AI),
        new("edit_predictions_system_prompt", HexText.Get("settings_catalog.edit_predictions_system_prompt_title"), UIFormKind.Text, HexText.Get("settings_catalog.edit_predictions_system_prompt_help"), AI,
            Placeholder: HexText.Get("settings_catalog.edit_predictions_system_prompt_placeholder")),
        Choice("edit_predictions_thinking", AI, Hex.Core.PredictionTuning.Thinkings),
        new("edit_predictions_temperature", HexText.Get("settings_catalog.edit_predictions_temperature_title"), UIFormKind.Number, HexText.Get("settings_catalog.edit_predictions_temperature_help"), AI, Least: 0.0f, Most: 2.0f, Step: 0.05f, Slider: true),
        new("edit_predictions_top_p", HexText.Get("settings_catalog.edit_predictions_top_p_title"), UIFormKind.Number, HexText.Get("settings_catalog.edit_predictions_top_p_help"), AI, Least: 0.0f, Most: 1.0f, Step: 0.01f, Slider: true),
        new("edit_predictions_top_k", HexText.Get("settings_catalog.edit_predictions_top_k_title"), UIFormKind.Whole, HexText.Get("settings_catalog.edit_predictions_top_k_help"), AI, Least: 0.0f, Most: 200.0f),
        new("edit_predictions_repeat_penalty", HexText.Get("settings_catalog.edit_predictions_repeat_penalty_title"), UIFormKind.Number, HexText.Get("settings_catalog.edit_predictions_repeat_penalty_help"), AI, Least: 0.0f, Most: 2.0f, Step: 0.05f, Slider: true),
        new("edit_predictions_context", HexText.Get("settings_catalog.edit_predictions_context_title"), UIFormKind.Whole, HexText.Get("settings_catalog.edit_predictions_context_help"), AI, Least: 0.0f, Most: 262144.0f, Unit: "tokens"),
        new("edit_predictions_link_chat", HexText.Get("settings_catalog.edit_predictions_link_chat_title"), UIFormKind.Flag, HexText.Get("settings_catalog.edit_predictions_link_chat_help"), AI),

        new(LLAMACPP_SETUP, HexText.Get("settings_catalog.llamacpp_setup_title"), UIFormKind.Text, HexText.Get("settings_catalog.llamacpp_setup_help"), AI,
            Buttons: [HexText.Get("settings_catalog.llamacpp_setup_button"), HexText.Get("settings_catalog.llamacpp_start_button"), HexText.Get("settings_catalog.llamacpp_stop_button")], ButtonsOnly: true),
        LlamaText("llamacpp_server"),
        // The model rows of the local AI (llamacpp_model and ai_edit_model stay readable and are kept in step, but are not shown)
        ModelRow("local_ai_predict_model"),
        ModelRow("local_ai_chat_model"),
        Choice("local_ai_engine", AI, Hex.Core.HexSettings.LocalAiEngines),
        LlamaText("local_ai_model_folders"),
        LlamaText("local_ai_presets"),
        LlamaText("local_ai_favourites"),
        Choice("local_ai_ui_mode", AI, Hex.Core.HexSettings.LocalAiUiModes),
        LlamaText("local_ai_setup"),
        LlamaText("llamacpp_alias"),
        new("llamacpp_port", HexText.Get("settings_catalog.llamacpp_port_title"), UIFormKind.Whole, HexText.Get("settings_catalog.llamacpp_port_help"), AI, Least: 1024.0f, Most: 65535.0f),
        new("llamacpp_context", HexText.Get("settings_catalog.llamacpp_context_title"), UIFormKind.Whole, HexText.Get("settings_catalog.llamacpp_context_help"), AI, Least: 2048.0f, Most: 262144.0f, Unit: "tokens"),
        Choice("llamacpp_offload", AI, Hex.Core.LlamaCppDefaults.Offloads),
        LlamaText("llamacpp_extra_args"),
        new("llamacpp_autostart", HexText.Get("settings_catalog.llamacpp_autostart_title"), UIFormKind.Flag, HexText.Get("settings_catalog.llamacpp_autostart_help"), AI),
        LlamaText("llamacpp_folder"),
        LlamaText("llamacpp_models"),

        new("ai_edit_thinking", HexText.Get("settings_catalog.ai_edit_thinking_title"), UIFormKind.Flag, HexText.Get("settings_catalog.ai_edit_thinking_help"), AI),
        new("ai_edit_max_tokens", HexText.Get("settings_catalog.ai_edit_max_tokens_title"), UIFormKind.Whole, HexText.Get("settings_catalog.ai_edit_max_tokens_help"), AI, Least: 512.0f, Most: 16384.0f, Unit: "tokens"),

        new(Hex.Core.HexSettings.DISCORD_PRESENCE, HexText.Get("settings_catalog.discord_presence_title"), UIFormKind.Flag,
            HexText.Get(Hex.Core.HexDiscord.Configured ? "settings_catalog.discord_presence_help" : "settings_catalog.discord_presence_help_unconfigured"), DISCORD),
        new("discord_show_file", HexText.Get("settings_catalog.discord_show_file_title"), UIFormKind.Flag, HexText.Get("settings_catalog.discord_show_file_help"), DISCORD),
        new("discord_show_workspace", HexText.Get("settings_catalog.discord_show_workspace_title"), UIFormKind.Flag, HexText.Get("settings_catalog.discord_show_workspace_help"), DISCORD),
        new("discord_show_language_icon", HexText.Get("settings_catalog.discord_show_language_icon_title"), UIFormKind.Flag, HexText.Get("settings_catalog.discord_show_language_icon_help"), DISCORD),
        new("discord_idle_minutes", HexText.Get("settings_catalog.discord_idle_minutes_title"), UIFormKind.Whole, HexText.Get("settings_catalog.discord_idle_minutes_help"), DISCORD, Least: 0.0f, Most: 240.0f, Unit: "min"),
        new("discord_hide_globs", HexText.Get("settings_catalog.discord_hide_globs_title"), UIFormKind.List, HexText.Get("settings_catalog.discord_hide_globs_help"), DISCORD,
            KeyPlaceholder: HexText.Get("settings_catalog.discord_hide_globs_placeholder"), ValuePlaceholder: HexText.Get("settings_catalog.discord_hide_globs_add")),

        new(GIT_ENABLED, HexText.Get("settings_catalog.git_enabled_title"), UIFormKind.Flag, HexText.Get("settings_catalog.git_enabled_help"), GIT),
        new("git_blame", HexText.Get("settings_catalog.git_blame_title"), UIFormKind.Flag, HexText.Get("settings_catalog.git_blame_help"), GIT),
        new("git_autofetch", HexText.Get("settings_catalog.git_autofetch_title"), UIFormKind.Flag, HexText.Get("settings_catalog.git_autofetch_help"), GIT),
        new("git_autofetch_interval", HexText.Get("settings_catalog.git_autofetch_interval_title"), UIFormKind.Number, HexText.Get("settings_catalog.git_autofetch_interval_help"), GIT, Least: 1.0f, Most: 60.0f, Step: 1.0f, Slider: true, Unit: "min"),
        Choice("git_pull_mode", GIT, ["default", "merge", "rebase", "ff_only"]),
        new("git_account", HexText.Get("settings_catalog.git_account_title"), UIFormKind.Text, HexText.Get("settings_catalog.git_account_help"), GIT, Placeholder: HexText.Get("settings_catalog.git_account_placeholder")),
        new("git_confirm_sync", HexText.Get("settings_catalog.git_confirm_sync_title"), UIFormKind.Flag, HexText.Get("settings_catalog.git_confirm_sync_help"), GIT),
        Choice("git_smart_commit", GIT, ["ask", "always", "never"]),
        new("git_subject_length", HexText.Get("settings_catalog.git_subject_length_title"), UIFormKind.Whole, HexText.Get("settings_catalog.git_subject_length_help"), GIT, Least: 20.0f, Most: 100.0f),
        new("git_line_length", HexText.Get("settings_catalog.git_line_length_title"), UIFormKind.Whole, HexText.Get("settings_catalog.git_line_length_help"), GIT, Least: 40.0f, Most: 120.0f),

        new("debugger_path", HexText.Get("settings_catalog.debugger_path_title"), UIFormKind.Text, HexText.Get("settings_catalog.debugger_path_help"), RUN, Placeholder: HexText.Get("settings_catalog.debugger_path_placeholder")),
        new("debug_just_my_code", HexText.Get("settings_catalog.debug_just_my_code_title"), UIFormKind.Flag, HexText.Get("settings_catalog.debug_just_my_code_help"), RUN),
        new("run_to_terminal", HexText.Get("settings_catalog.run_to_terminal_title"), UIFormKind.Flag, HexText.Get("settings_catalog.run_to_terminal_help"), RUN),
        new("taskbar_progress", HexText.Get("settings_catalog.taskbar_progress_title"), UIFormKind.Flag, HexText.Get("settings_catalog.taskbar_progress_help"), RUN),
        new("notify_task_finished", HexText.Get("settings_catalog.notify_task_finished_title"), UIFormKind.Flag, HexText.Get("settings_catalog.notify_task_finished_help"), RUN),
        new(NOTIFY_PERMISSION, HexText.Get("settings_catalog.notify_permission_title"), UIFormKind.Text, HexText.Get("settings_catalog.notify_permission_help"), RUN,
            Buttons: [HexText.Get("settings_catalog.notify_permission_button")], ButtonsOnly: true),
        new("mcp_server", HexText.Get("settings_catalog.mcp_server_title"), UIFormKind.Flag, HexText.Get("settings_catalog.mcp_server_help"), AGENTS),
        new("no_ai", HexText.Get("settings_catalog.no_ai_title"), UIFormKind.Flag, HexText.Get("settings_catalog.no_ai_help"), AGENTS),
        new("agents_resume_after_limit", HexText.Get("settings_catalog.agents_resume_after_limit_title"), UIFormKind.Flag, HexText.Get("settings_catalog.agents_resume_after_limit_help"), AGENTS),
        new("agents_auto_settle_seconds", HexText.Get("settings_catalog.agents_auto_settle_seconds_title"), UIFormKind.Whole, HexText.Get("settings_catalog.agents_auto_settle_seconds_help"), AGENTS, Least: 0.0f, Most: 3600.0f),
        new("notify_agent_finished", HexText.Get("settings_catalog.notify_agent_finished_title"), UIFormKind.Flag, HexText.Get("settings_catalog.notify_agent_finished_help"), AGENTS),
        new("agents_reveal_terminal", HexText.Get("settings_catalog.agents_reveal_terminal_title"), UIFormKind.Flag, HexText.Get("settings_catalog.agents_reveal_terminal_help"), AGENTS),
        new("agent_data_folder", HexText.Get("settings_catalog.agent_data_folder_title"), UIFormKind.Text, HexText.Get("settings_catalog.agent_data_folder_help"), AGENTS, Placeholder: HexText.Get("settings_catalog.agent_data_folder_placeholder")),
        new("link", HexText.Get("settings_catalog.link_title"), UIFormKind.Flag, HexText.Get("settings_catalog.link_help"), LINK),
        new("link_port", HexText.Get("settings_catalog.link_port_title"), UIFormKind.Whole, HexText.Get("settings_catalog.link_port_help"), LINK, Least: 1024.0f, Most: 65535.0f),
        new("link_name", HexText.Get("settings_catalog.link_name_title"), UIFormKind.Text, HexText.Get("settings_catalog.link_name_help"), LINK, Placeholder: HexText.Get("settings_catalog.link_name_placeholder")),
        new("link_discoverable", HexText.Get("settings_catalog.link_discoverable_title"), UIFormKind.Flag, HexText.Get("settings_catalog.link_discoverable_help"), LINK),
        new("link_talk_open_on_message", HexText.Get("settings_catalog.link_talk_open_on_message_title"), UIFormKind.Flag, HexText.Get("settings_catalog.link_talk_open_on_message_help"), LINK),
        new("link_pair_biometrics", HexText.Get("settings_catalog.link_pair_biometrics_title"), UIFormKind.Flag, HexText.Get("settings_catalog.link_pair_biometrics_help"), LINK),
        Choice("link_invite_rights", LINK, ["work_together", "use_agents"]),

        new(LINK_SYSTEM_FILE_FOLDERS, HexText.Get("settings_catalog.link_system_file_folders_title"), UIFormKind.List, HexText.Get("settings_catalog.link_system_file_folders_help"), LINK_SYNC,
            KeyPlaceholder: HexText.Get("settings_catalog.link_system_file_folders_placeholder"), ValuePlaceholder: HexText.Get("settings_catalog.link_system_file_folders_add")),

        new("snap", HexText.Get("settings_catalog.snap_title"), UIFormKind.Whole, HexText.Get("settings_catalog.snap_help"), DESIGNER, Least: 0.0f, Most: 16.0f),
        new("canvas_handles", HexText.Get("settings_catalog.canvas_handles_title"), UIFormKind.Flag, HexText.Get("settings_catalog.canvas_handles_help"), DESIGNER),

        .. HexModuleCatalog.BuiltIns.Select(ModuleToggleRow),

        .. HexModuleCatalog.BuiltIns.SelectMany(ModuleContentRows)
    ]);

    /// <summary>
    /// The first row of Hex · Photos, which keeps nothing of its own: Hex Photos stays ready for the next picture while the
    /// persistent process is on, and its button goes to that row of Hex · Startup.
    /// </summary>
    public const string PHOTOS_PERSISTENT = PhotosModule.PersistentKey;

    /// <summary>
    /// The second row of Hex · Photos, on Windows only, which keeps nothing of its own: whether Hex Photos is registered
    /// with Windows as a picture viewer (HexPhotoTypes), and the buttons that register it, open Default apps on it or take
    /// it back. What it says and its buttons follow the registry, see <see cref="PhotosDefaultRow"/> and PhotosDefaultApp.
    /// </summary>
    public const string PHOTOS_DEFAULT = "photos_default_app";

    /// <summary>The buttons of <see cref="PHOTOS_DEFAULT"/>: Make Hex the photo viewer while it isn't registered, Default apps and Remove while it is.</summary>
    public const int PHOTOS_MAKE_DEFAULT = 0, PHOTOS_DEFAULT_APPS = 0, PHOTOS_UNREGISTER = 1;

    /// <summary>The default photo viewer's row as it is while Hex Photos is registered with Windows or isn't.</summary>
    public static UISetting PhotosDefaultRow(bool registered) =>
        new(PHOTOS_DEFAULT, HexText.Get("settings_catalog.photos_default_app_title"), UIFormKind.Text,
            HexText.Get(registered ? "settings_catalog.photos_default_app_help_registered" : "settings_catalog.photos_default_app_help"), PHOTOS,
            Buttons: registered
                ? [HexText.Get("settings_catalog.photos_default_app_apps"), HexText.Get("settings_catalog.photos_default_app_remove")]
                : [HexText.Get("settings_catalog.photos_default_app_make")],
            ButtonsOnly: true, Keywords: KeywordsOf(PHOTOS_DEFAULT));

    /// <summary>Whether a default photo viewer's row is the one for Hex Photos registered, by its buttons.</summary>
    public static bool ShowsRegistered(UISetting row) => row.Buttons is { Length: 2 };

    /// <summary>
    /// The rows with the default photo viewer's swapped for the one <paramref name="registered"/> says, in its place.
    /// Null when there's nothing to swap: no such row, or it says so already.
    /// </summary>
    public static UISetting[]? PhotosDefaultSwapped(IReadOnlyList<UISetting> rows, bool registered)
    {
        int at = -1;
        for (int i = 0; i < rows.Count; i++)
        {
            if (rows[i].Key == PHOTOS_DEFAULT)
            {
                at = i;
                break;
            }
        }
        if (at < 0 || ShowsRegistered(rows[at]) == registered)
            return null;

        UISetting[] swapped = [.. rows];
        swapped[at] = PhotosDefaultRow(registered);
        return swapped;
    }

    /// <summary>Whether a setting is one of Hex Photos' rows, which the window shows only while module_photos is on.</summary>
    public static bool IsPhotosRow(string key) => key == PHOTOS_DEFAULT || HexModuleCatalog.FindSetting(key).Module?.Id == HexModuleId.Photos;

    internal static string? HideWithModule(string key)
    {
        if (key == PHOTOS_DEFAULT)
            return HexModuleId.Photos;

        var (module, setting) = HexModuleCatalog.FindSetting(key);
        return setting is { HideWithModule: true } ? module?.Id : null;
    }

    public static string? ModuleLinkTarget(string key) => (HexModuleCatalog.FindSetting(key).Setting as ModuleSettingLink)?.TargetKey;

    private static IEnumerable<UISetting> ModuleContentRows(HexModule module)
    {
        foreach (ModuleSetting setting in module.Settings)
        {
            yield return ModuleContentRow(setting);
            if (setting == PhotosModule.Persistent && OperatingSystem.IsWindows())
                yield return PhotosDefaultRow(registered: false);
        }
    }

    private static UISetting ModuleContentRow(ModuleSetting setting)
    {
        string key = setting.Key;
        string title = HexText.Get(setting.Text?.TitleKey ?? $"settings_catalog.{key}_title");
        string help = HexText.Get(setting.Text?.HelpKey ?? $"settings_catalog.{key}_help");
        string section = setting.Section;

        return setting switch
        {
            ModuleFlag => new(key, title, UIFormKind.Flag, help, section),
            ModuleChoice choice => new(key, title, UIFormKind.Choice,
                setting.Text?.HelpKey is null ? GetModuleText($"settings_choices.{key}_row", $"settings_catalog.{key}_help") : help,
                section, Choices: [.. choice.Choices],
                ChoiceLabels: [.. choice.Choices.Select(value => HexText.Strings.GetValueOrDefault($"settings_choices.{key}_{value}", string.Empty))],
                ChoiceHelp: [.. choice.Choices.Select(value => HexText.Strings.GetValueOrDefault($"settings_choices.{key}_{value}_help", string.Empty))]),
            ModuleNumber number => new(key, title, UIFormKind.Number, help, section, Least: number.Least, Most: number.Most,
                Step: number.Step, Slider: number.Slider, Unit: number.Unit),
            ModuleText => new(key, title, UIFormKind.Text, help, section),
            ModuleSettingLink link => new(key, title, UIFormKind.Text, help, section,
                Buttons: [HexText.Get(link.ButtonTextKey)], ButtonsOnly: true),
            _ => throw new ArgumentException($"Unsupported module setting kind for '{key}'.", nameof(setting))
        };
    }

    private static UISetting ModuleToggleRow(HexModule module)
    {
        string key = $"settings_catalog.{module.SettingKey}";
        return new(module.SettingKey, GetModuleText($"{key}_title", module.TitleKey), UIFormKind.Flag,
            ModuleHelp(module, $"{key}_help"), MODULES);
    }

    private static string GetModuleText(string key, string fallback) =>
        HexText.Strings.TryGetValue(key, out string? text) ? text : HexText.Get(fallback);

    private static string ModuleHelp(HexModule module, string helpKey)
    {
        string help = GetModuleText(helpKey, module.HelpKey);
        if (HexModuleCatalog.Graph.IsActive(module.Id, static _ => true) && !HexModules.IsInstalled(module.Id))
            help = $"{help} {HexText.Get("settings_catalog.module_not_installed_hint")}";
        return help;
    }

    /// <summary>
    /// The rows of <see cref="Settings"/> the settings window shows, in both modes: all but the Local AI window's, which
    /// are the one row that opens it, where the first of them was.
    /// </summary>
    public static UISetting[] Shown => ModuleCatalog.Shown;

    public static UISetting[] Settings => ModuleCatalog.Settings;

    private static readonly UISetting[] BuiltInShown = ShownOf(BuiltInSettings);

    private static readonly string[] BuiltInModuleSections =
        [.. BuiltInSections.Union(HexModuleCatalog.BuiltIns.SelectMany(module => module.Settings.Select(setting => setting.Section)))];
    private static volatile ModuleCatalogRows? cachedModuleCatalog;

    private static ModuleCatalogRows ModuleCatalog
    {
        get
        {
            IReadOnlyList<HexModule> definitions = HexModuleCatalog.Definitions;
            if (cachedModuleCatalog is { } cached && ReferenceEquals(cached.Definitions, definitions))
                return cached;

            HexModule[] additions = [.. definitions.Skip(HexModuleCatalog.BuiltIns.Count)];
            if (additions.Length == 0)
                return cachedModuleCatalog = new(definitions, BuiltInSettings, BuiltInShown, BuiltInUsual,
                    BuiltInModuleSections, [.. BuiltInParts.Union(BuiltInModuleSections.Select(SettingsPage.PartOf))]);

            UISetting[] added = Linked([.. additions.SelectMany(module => ModuleContentRows(module).Prepend(ModuleToggleRow(module)))]);
            UISetting[] rows = [.. BuiltInSettings, .. added];
            var usual = new Dictionary<string, IRuntimeValue>(BuiltInUsual, StringComparer.Ordinal);
            foreach (HexModule module in additions)
                AddModuleDefaults(usual, module);

            string[] sections = [.. BuiltInModuleSections.Union(added.Select(row => row.Group))];
            string[] parts = [.. BuiltInParts.Union(sections.Select(SettingsPage.PartOf))];
            return cachedModuleCatalog = new(definitions, rows, ShownOf(rows), usual, sections, parts);
        }
    }

    private sealed record ModuleCatalogRows(IReadOnlyList<HexModule> Definitions, UISetting[] Settings, UISetting[] Shown,
        Dictionary<string, IRuntimeValue> Usual, string[] Sections, string[] Parts);

    private static UISetting[] ShownOf(UISetting[] rows)
    {
        int first = Array.FindIndex(rows, row => IsLocalAiWindows(row.Key));
        var shown = rows.Where(row => !IsLocalAiWindows(row.Key)).ToList();
        shown.Insert(first < 0 ? shown.Count : rows.Take(first).Count(row => !IsLocalAiWindows(row.Key)), LocalAiWindowRow);
        return [.. shown];
    }

    /// <summary>
    /// Every row given the other words it's searched by, out of settings_keywords by its key (word wrap and wordwrap for
    /// wrap_code), and the switch it hangs off when it's one of the rows that only mean something while that's on.
    /// </summary>
    private static UISetting[] Linked(UISetting[] rows) =>
        [.. rows.Select(row =>
        {
            string keywords = KeywordsOf(row.Key);
            return row with { Keywords = keywords.Length > 0 ? keywords : row.Keywords, DependsOn = ParentOf(row.Key) };
        })];

    // The words a row is found by besides its own, nothing for a row with none, and the section it used to be in. HexText.Get
    // gives a missing key back with an @ in front, which the search would have found
    private static string KeywordsOf(string key)
    {
        string own = HexText.Strings.GetValueOrDefault($"settings_keywords.{key}", string.Empty);
        return formerly.TryGetValue(key, out string? old) && !own.Contains(old, StringComparison.OrdinalIgnoreCase) ? $"{own} {old}".Trim() : own;
    }

    // The switch a row hangs off, the delay off saving by itself, the picture's sizes and places off the picture being
    // on, the glass's blur and rim off the glass. Empty for a row that stands on its own. The picture's file isn't the
    // code's alone, the terminals draw it too, so it stays full strength with the code's picture off
    private static string ParentOf(string key) => key switch
    {
        "auto_save_delay" => "auto_save",
        "spelling_system" => "spell_check",
        "git_autofetch_interval" => "git_autofetch",
        "backdrop_wrap_margin" or "wrap_flow" => "backdrop_wrap",
        "discord_show_file" or "discord_show_workspace" or "discord_show_language_icon" or "discord_idle_minutes" or "discord_hide_globs" => "discord_presence",
        "backdrop_opacity" or "backdrop_scale" or "backdrop_across" or "backdrop_up" or "backdrop_stretch" or "backdrop_wrap" => "backdrop",
        _ when key.StartsWith("terminal_backdrop_", StringComparison.Ordinal) => "backdrop_terminal",
        "effect_sparks" or "effect_typing_sparks" or "effect_caret_glow" or "effect_spotlight" or "effect_ripples" or "effect_trail" => "decorative_effects",
        _ when key.StartsWith("edit_predictions_", StringComparison.Ordinal) => "edit_predictions",
        _ => string.Empty
    };

    /// <summary>
    /// A row of choices that says each of them in words with a line under it of what the one picked does, VS Code's
    /// descriptions of a setting's values. Its sentence, every choice's label and every choice's line are in
    /// settings_choices by its key, effects_row, effects_subtle and effects_subtle_help. Its name is the catalog's.
    /// </summary>
    internal static UISetting AppearanceRow(string key, string group, UIFormKind kind) =>
        new(key, SettingsPageTexts.Appearance(key + "_title"), kind, SettingsPageTexts.Appearance(key + "_help"), group);

    internal static UISetting AppearanceChoice(string key, string group, string[] choices, UIFormKind kind = UIFormKind.Choice) =>
        AppearanceRow(key, group, kind) with
        {
            Choices = choices,
            ChoiceLabels = [.. choices.Select(choice => SettingsPageTexts.Appearance(key + "_" + choice))]
        };

    private static UISetting Choice(string key, string group, string[] choices) =>
        new(key, HexText.Get($"settings_catalog.{key}_title"), UIFormKind.Choice, HexText.Get($"settings_choices.{key}_row"), group, choices,
            ChoiceLabels: [.. choices.Select(choice => HexText.Get($"settings_choices.{key}_{choice}"))],
            ChoiceHelp: [.. choices.Select(choice => HexText.Get($"settings_choices.{key}_{choice}_help"))]);

    /// <summary>
    /// The same for a row of Editor, Text, whose words are all in settings_text, render_whitespace_title, its sentence
    /// render_whitespace_help, and every choice's label and line, render_whitespace_all and render_whitespace_all_help.
    /// </summary>
    private static UISetting TextChoice(string key, string[] choices) =>
        new(key, HexText.Get($"settings_text.{key}_title"), UIFormKind.Choice, HexText.Get($"settings_text.{key}_help"), key == "cursor_style" ? CARET : TEXT, choices,
            ChoiceLabels: [.. choices.Select(choice => HexText.Get($"settings_text.{key}_{choice}"))],
            ChoiceHelp: [.. choices.Select(choice => HexText.Get($"settings_text.{key}_{choice}_help"))]);

    /// <summary>
    /// The fonts code can be written in, every folder of Assets/fonts with a .ttf of its own name in it, Hack first. The
    /// row was a line of text to type a folder's name into, and a name typed wrong was no font at all.
    /// </summary>
    private static string[] CodeFonts()
    {
        string fonts = Path.Combine(Hex.Core.HexHost.ProgramFolder, "Assets", "fonts");
        if (!Directory.Exists(fonts))
            return ["hack"];

        return [.. Directory.GetDirectories(fonts).Select(Path.GetFileName).OfType<string>()
            .Where(name => File.Exists(Path.Combine(fonts, name, name + ".ttf")))
            .OrderBy(name => name == "hack" ? 0 : 1).ThenBy(name => name, StringComparer.OrdinalIgnoreCase)];
    }

    /// <summary>A setting's default value as a number, 0 for one that isn't a number.</summary>
    public static float UsualNumber(string key) => Usual.GetValueOrDefault(key) is NumberValue number ? number.Value : 0.0f;

    /// <summary>New-install and reset values. Flat surfaces and no decorative motion, the interface moving at its usual speed.</summary>
    public static IReadOnlyDictionary<string, IRuntimeValue> Usual => ModuleCatalog.Usual;

    private static readonly Dictionary<string, IRuntimeValue> BuiltInUsual = new(StringComparer.Ordinal)
    {
        ["theme"] = new StringValue(Hex.Core.HexSettings.USUAL_THEME),
        ["theme_mode"] = new StringValue(Hex.Core.HexSettings.FollowsSystemByDefault ? "system" : "dark"),
        ["material"] = new StringValue("solid"),
        [HexAeroColors.ColorKey] = new StringValue(HexAeroColors.DefaultColor),
        [HexAeroColors.IntensityKey] = new NumberValue(HexAeroColors.DefaultIntensity),
        [HexAeroColors.TransparencyKey] = Values.Bool(true),
        ["motion"] = new StringValue("system"),
        ["hdr"] = new StringValue("auto"),
        ["decorative_effects"] = Values.Bool(false),
        ["effect_typing_sparks"] = Values.Bool(false),
        ["reduce_on_battery"] = Values.Bool(true),
        ["glass_style"] = new StringValue("fluid"),
        ["render_scale"] = new StringValue("auto"),
        ["render_scale_percent"] = new NumberValue(75.0f),
        ["render_composition"] = new StringValue("native_ui"),
        ["render_upscaler"] = new StringValue("cas"),
        ["render_sharpness"] = new NumberValue(0.0f),
        ["text_smoothing"] = new StringValue("auto"),
        ["hdr_headroom_cap"] = new NumberValue(2.5f),
        ["effect_sparks"] = Values.Bool(false),
        ["effect_caret_glow"] = Values.Bool(false),
        ["effect_spotlight"] = Values.Bool(false),
        ["effect_ripples"] = Values.Bool(false),
        ["effect_trail"] = Values.Bool(false),
        ["glass_blur"] = new NumberValue(HexGlass.BLUR),
        ["glass_clarity"] = new NumberValue(HexGlass.CLARITY),
        ["glass_bend"] = new NumberValue(HexGlass.BEND),
        ["ui_animation"] = new NumberValue(1.0f),
        ["scroll_speed"] = new NumberValue(1.0f),
        ["middle_scroll_speed"] = new NumberValue(1.0f),
        ["caret_glide"] = new NumberValue(0.0f),
        ["low_latency"] = Values.Bool(false),
        ["frame_rate"] = new StringValue("display"),
        ["haptics"] = new StringValue("snaps"),
        ["macos_system_momentum"] = Values.Bool(true),
        ["backdrop"] = Values.Bool(false),
        ["backdrop_terminal"] = Values.Bool(false),
        ["backdrop_image"] = new StringValue(string.Empty),
        ["backdrop_opacity"] = new NumberValue(0.22f),
        ["backdrop_scale"] = new NumberValue(0.5f),
        ["backdrop_across"] = new NumberValue(0.0f),
        ["backdrop_up"] = new NumberValue(0.0f),
        ["backdrop_stretch"] = new NumberValue(1.0f),
        ["terminal_backdrop_scale"] = new NumberValue(0.5f),
        ["terminal_backdrop_across"] = new NumberValue(0.0f),
        ["terminal_backdrop_up"] = new NumberValue(0.0f),
        ["terminal_backdrop_stretch"] = new NumberValue(1.0f),
        ["backdrop_wrap"] = Values.Bool(true),
        ["backdrop_wrap_margin"] = new NumberValue(8.0f),
        ["wrap_flow"] = new NumberValue(16.0f),
        ["tab_size"] = new NumberValue(4.0f),
        ["insert_spaces"] = Values.Bool(true),
        ["detect_indentation"] = Values.Bool(true),
        ["line_numbers"] = Values.Bool(true),
        ["indent_guides"] = Values.Bool(true),
        ["editorconfig"] = Values.Bool(true),
        ["rulers"] = new StringValue(string.Empty),
        ["render_whitespace"] = new StringValue("selection"),
        ["cursor_style"] = new StringValue("line"),
        ["caret_fast_after"] = new NumberValue(1.0f),
        ["caret_fast_rate"] = new NumberValue(80.0f),
        ["sticky_scroll"] = Values.Bool(true),
        ["format_on_save"] = Values.Bool(false),
        ["format_on_type"] = Values.Bool(true),
        ["code_zoom"] = new NumberValue(1.0f),
        ["code_font"] = new StringValue("hack"),
        ["wrap_code"] = Values.Bool(false),
        [GIT_ENABLED] = Values.Bool(true),
        ["git_blame"] = Values.Bool(true),
        ["minimap"] = Values.Bool(true),
        ["spell_check"] = Values.Bool(false),
        ["spell_check_language"] = new StringValue(string.Empty),
        ["spelling_system"] = Values.Bool(true),
        ["inlay_hints"] = Values.Bool(true),
        ["code_lens_references"] = Values.Bool(true),
        ["semantic_highlighting"] = Values.Bool(true),
        ["csharp_colors"] = new StringValue("resharper"),
        ["visual_studio_keys"] = Values.Bool(false),
        ["git_autofetch"] = Values.Bool(true),
        ["git_autofetch_interval"] = new NumberValue(3.0f),
        ["git_pull_mode"] = new StringValue("default"),
        ["git_account"] = new StringValue(string.Empty),
        ["git_confirm_sync"] = Values.Bool(true),
        ["git_smart_commit"] = new StringValue("ask"),
        ["git_subject_length"] = new NumberValue(50.0f),
        ["git_line_length"] = new NumberValue(72.0f),
        ["debugger_path"] = new StringValue(string.Empty),
        ["run_to_terminal"] = Values.Bool(false),
        ["notify_task_finished"] = Values.Bool(true),
        ["notify_agent_finished"] = Values.Bool(true),
        ["agents_reveal_terminal"] = Values.Bool(false),
        ["mcp_server"] = Values.Bool(true),
        ["no_ai"] = Values.Bool(false),
        ["agents_resume_after_limit"] = Values.Bool(true),
        ["agents_auto_settle_seconds"] = new NumberValue(30.0f),
        ["agent_data_folder"] = new StringValue(string.Empty),
        ["link"] = Values.Bool(false),
        ["link_port"] = new NumberValue(47833.0f),
        ["link_name"] = new StringValue(string.Empty),
        ["link_discoverable"] = Values.Bool(true),
        ["link_talk_open_on_message"] = Values.Bool(true),
        ["link_pair_biometrics"] = Values.Bool(true),
        ["link_invite_rights"] = new StringValue("work_together"),
        ["reopen_last"] = Values.Bool(false),
        ["whats_changed_on_update"] = Values.Bool(true),
        ["macos_native_menu"] = Values.Bool(true),
        ["taskbar_progress"] = Values.Bool(true),
        ["persistent_process"] = Values.Bool(false),
        ["persistent_at_login"] = Values.Bool(false),
        ["trim_whitespace"] = Values.Bool(true),
        ["final_newline"] = Values.Bool(false),
        ["auto_save"] = Values.Bool(false),
        ["auto_save_delay"] = new NumberValue(1.0f),
        ["files_associations"] = new ObjectValue(),
        ["files_exclude"] = Horizon.HIDL.Library.Natives.List(Hex.Core.HexSettings.UsualFilesExclude),
        ["search_exclude"] = Horizon.HIDL.Library.Natives.List(Hex.Core.HexSettings.UsualSearchExclude),
        ["search_use_ignore_files"] = Values.Bool(true),
        ["explorer_auto_reveal"] = Values.Bool(true),
        [LINK_SYSTEM_FILE_FOLDERS] = Horizon.HIDL.Library.Natives.List(Array.Empty<string>()),

        ["edit_predictions"] = Values.Bool(false),
        ["edit_predictions_provider"] = new StringValue("ollama"),
        ["edit_predictions_api_url"] = new StringValue(Hex.Core.HexSettings.OLLAMA_URL),
        [PREDICTION_KEY] = new StringValue(string.Empty),
        ["edit_predictions_model"] = new StringValue(string.Empty),
        ["edit_predictions_prompt_format"] = new StringValue("infer"),
        ["edit_predictions_kind"] = new StringValue("auto"),
        ["edit_predictions_max_tokens"] = new NumberValue(256.0f),
        ["edit_predictions_debounce"] = new NumberValue(100.0f),
        ["edit_predictions_invocation"] = new StringValue("after_typing"),
        ["edit_predictions_mode"] = new StringValue("eager"),
        ["edit_predictions_disabled_languages"] = Horizon.HIDL.Library.Natives.List(Hex.Core.HexSettings.UsualEditPredictionsDisabledLanguages),
        [Hex.Core.HexSettings.EDIT_PREDICTIONS_EXCLUDE] = Horizon.HIDL.Library.Natives.List(Hex.Core.HexSettings.UsualEditPredictionsExclude),
        ["edit_predictions_workspace"] = Values.Bool(true),
        ["edit_predictions_share"] = Values.Bool(false),
        ["edit_predictions_terminal"] = Values.Bool(false),
        ["edit_predictions_renames"] = Values.Bool(true),
        ["edit_predictions_far"] = Values.Bool(true),
        ["edit_predictions_system_prompt"] = new StringValue(string.Empty),
        ["edit_predictions_thinking"] = new StringValue(Hex.Core.PredictionTuning.THINK_MODEL),
        ["edit_predictions_temperature"] = new NumberValue(0.0f),
        ["edit_predictions_top_p"] = new NumberValue(0.0f),
        ["edit_predictions_top_k"] = new NumberValue(0.0f),
        ["edit_predictions_repeat_penalty"] = new NumberValue(0.0f),
        ["edit_predictions_context"] = new NumberValue(0.0f),
        ["edit_predictions_link_chat"] = Values.Bool(false),
        ["llamacpp_folder"] = new StringValue(string.Empty),
        ["llamacpp_models"] = new StringValue(string.Empty),
        ["llamacpp_server"] = new StringValue(string.Empty),
        ["llamacpp_model"] = new StringValue(string.Empty),
        ["llamacpp_alias"] = new StringValue("local"),
        ["llamacpp_port"] = new NumberValue(Hex.Core.LlamaCppDefaults.USUAL_PORT),
        ["llamacpp_context"] = new NumberValue(Hex.Core.LlamaCppDefaults.USUAL_CONTEXT),
        ["llamacpp_offload"] = new StringValue(Hex.Core.LlamaCppDefaults.AUTO),
        ["llamacpp_extra_args"] = new StringValue(string.Empty),
        ["local_ai_predict_model"] = new StringValue(string.Empty),
        ["local_ai_chat_model"] = new StringValue(string.Empty),
        ["local_ai_engine"] = new StringValue(Hex.Core.HexSettings.LOCAL_AI_LLAMACPP),
        ["local_ai_model_folders"] = new StringValue(string.Empty),
        ["local_ai_presets"] = new StringValue(string.Empty),
        ["local_ai_favourites"] = new StringValue(string.Empty),
        ["local_ai_ui_mode"] = new StringValue("auto"),
        ["local_ai_setup"] = new StringValue(string.Empty),
        ["llamacpp_autostart"] = Values.Bool(true),
        ["ai_edit_model"] = new StringValue(string.Empty),
        ["ai_edit_thinking"] = Values.Bool(true),
        ["ai_edit_max_tokens"] = new NumberValue(Hex.Core.HexSettings.USUAL_AI_EDIT_MAX_TOKENS),

        [Hex.Core.HexSettings.DISCORD_PRESENCE] = Values.Bool(false),
        ["discord_show_file"] = Values.Bool(true),
        ["discord_show_workspace"] = Values.Bool(true),
        ["discord_show_language_icon"] = Values.Bool(true),
        ["discord_idle_minutes"] = new NumberValue(10.0f),
        ["discord_hide_globs"] = Horizon.HIDL.Library.Natives.List(Hex.Core.HexSettings.UsualDiscordHideGlobs),

        // Remembered once the first notice of what predictions send was given, never a row
        ["edit_predictions_notice_done"] = Values.Bool(false),

        ["snap"] = new NumberValue(0.0f),
        ["canvas_handles"] = Values.Bool(true)
    };

    static EditorSettingsCatalog()
    {
        foreach (HexModule module in HexModuleCatalog.BuiltIns)
            AddModuleDefaults(BuiltInUsual, module);
    }

    private static void AddModuleDefaults(Dictionary<string, IRuntimeValue> usual, HexModule module)
    {
        usual.Add(module.SettingKey, Values.Bool(module.DefaultEnabled));
        foreach (ModuleSetting setting in module.Settings)
        {
            IRuntimeValue? value = setting switch
            {
                ModuleSetting<bool> flag => Values.Bool(flag.Default),
                ModuleSetting<float> number => new NumberValue(number.Default),
                ModuleSetting<string> text => new StringValue(text.Default),
                _ => null
            };
            if (value is not null)
                usual.Add(setting.Key, value);
        }
    }
}
