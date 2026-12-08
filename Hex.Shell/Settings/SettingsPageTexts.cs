using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;

using Hex.Core;

using Horizon.Core;
using Horizon.Platform;
using Horizon.HIDL.Runtime;
using Horizon.Input;
using Horizon.Logging;
using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>
/// What the settings window says of its own in Hex's words, out of the settings_page section of the texts. Both modes
/// give it to their window, the engine's page only knows English.
/// </summary>
public static class SettingsPageTexts
{
    private const string MAC_ACCESSIBILITY = "x-apple.systempreferences:com.apple.Accessibility-Settings.extension";
    private const string MAC_DISPLAY = MAC_ACCESSIBILITY + "?Seeing_Display";

    internal static string Appearance(string key, params (string Name, string Value)[] replacements) =>
        HexText.Get("settings_appearance." + key, replacements);

    internal static HexAppearanceEnvironment AppearanceEnvironment(string terminalTheme, bool focused) =>
        HexAppearanceEnvironment.Current(PlatformAppearance.IsSupported ? PlatformAppearance.IsDark : null,
            PlatformAppearance.ReduceTransparency, PlatformAppearance.IncreaseContrast, PlatformAppearance.ReduceMotion,
            WindowManager.DisplayColor, focused, WindowManager.DisplayTiming.RefreshHz, terminalTheme);

    internal static void ConfigureAppearance(SettingsPage page, Func<HexSettings> settings, Func<HexAppearanceEnvironment> environment)
    {
        page.HiddenOf = key => HiddenAppearanceRow(key, settings, environment);
        page.SearchHomePartOf = AppearanceSearchPart;
        page.StatusOf = key =>
        {
            if (!IsAppearanceStatus(key))
                return null;

            HexAppearanceEnvironment facts = environment();
            return AppearanceStatus(key, HexAppearanceState.Resolve(settings(), facts), facts);
        };
        page.StatusActionOf = key =>
        {
            HexAppearanceEnvironment facts = environment();
            HexAppearanceState state = HexAppearanceState.Resolve(settings(), facts);
            if (key == "hdr" && state.HdrReason == AppearanceReason.Battery)
                return (Appearance("open_hex_power"), () => page.Reveal("reduce_on_battery"));

            return SystemSettingsLink(key, state, facts, OperatingSystem.IsMacOS(), OperatingSystem.IsMacOSVersionAtLeast(26)) is { } link
                ? (Appearance(link.Label), () => OpenSystemSettings(link.Uri)) : null;
        };
        page.DisabledReasonOf = key => key switch
        {
            "ui_animation" when HexAppearanceState.Resolve(settings(), environment()).ReducedMotion => Appearance("animation_disabled"),
            "hdr_headroom_cap" when !HexAppearanceState.Resolve(settings(), environment()).Hdr => Appearance("hdr_highlights_disabled"),
            _ => null
        };
        page.ChoiceDisabledReasonOf = (_, choice) => choice == "acrylic" && !CanUseAcrylic(environment())
            ? Appearance("acrylic_unsupported") : null;
        page.CardPreviewOf = (key, choice, list, bounds) =>
        {
            HexSettings saved = settings();
            HexAppearanceEnvironment facts = environment();
            if (key == "theme")
                ThemeCards.Paint(choice, WantsLight(saved, facts), list, bounds);
            if (key == "material")
                MaterialCards.Paint(choice, saved, choice == "acrylic" && !CanUseAcrylic(facts), list, bounds);
            if (key == HexAeroColors.ColorKey)
            {
                list.RoundRect(bounds, 2.0f, new System.Numerics.Vector4(HexAeroColors.Find(choice).Color, 1.0f));
                list.RoundOutline(bounds, 2.0f, 1.0f, list.Skin.BorderColor);
            }
        };
    }

    internal static string? AppearanceSearchPart(IReadOnlyList<string> words) =>
        string.Join(' ', words).ToLowerInvariant() is "acrylic" or "glass" or "dark mode" or "hdr" or "blur" or "look" or "fps" or "haptic"
            ? "Appearance" : null;

    internal static Action? WatchAppearance(Action refresh)
    {
        if (SynchronizationContext.Current is not { } context)
            return null;

        bool watching = true;
        void Changed() => context.Post(_ =>
        {
            if (watching)
                refresh();
        }, null);
        void ColorChanged(DisplayColorInfo _) => Changed();
        void TimingChanged(DisplayTimingInfo _) => Changed();

        PlatformAppearance.Changed += Changed;
        PlatformPower.Changed += Changed;
        WindowsBackdrop.Changed += Changed;
        WindowManager.DisplayColorChanged += ColorChanged;
        WindowManager.DisplayTimingChanged += TimingChanged;
        return () =>
        {
            watching = false;
            PlatformAppearance.Changed -= Changed;
            PlatformPower.Changed -= Changed;
            WindowsBackdrop.Changed -= Changed;
            WindowManager.DisplayColorChanged -= ColorChanged;
            WindowManager.DisplayTimingChanged -= TimingChanged;
        };
    }

    internal static bool WantsLight(HexSettings settings, HexAppearanceEnvironment environment) =>
        settings.ThemeMode == "light" || settings.ThemeMode == "system" && environment.SystemDark == false;

    internal static bool CanUseAcrylic(HexAppearanceEnvironment environment) => environment.Windows && environment.WindowsBuild >= 22621;

    private static bool HiddenAppearanceRow(string key, Func<HexSettings> settings, Func<HexAppearanceEnvironment> environment) => key switch
    {
        HexAeroColors.ColorKey or HexAeroColors.IntensityKey or HexAeroColors.TransparencyKey => settings().EditorTheme != HexAeroColors.Theme,
        "macos_native_menu" or "macos_system_momentum" or "haptics" => !OperatingSystem.IsMacOS(),
        "taskbar_progress" => !OperatingSystem.IsWindows(),
        "reduce_on_battery" => !DeviceHasBattery.Value && !environment().OnBattery,
        "glass_style" or "glass_blur" or "glass_clarity" or "glass_bend" => settings().Material != "glass",
        _ when EditorSettingsCatalog.HideWithModule(key) is { } module => !settings().ModuleEnabled(module),
        _ => false
    };

    private static bool IsAppearanceStatus(string key) =>
        key is "theme" or "theme_mode" or "material" or "motion" or "decorative_effects" or "hdr" or "frame_rate" or "text_smoothing";

    internal static string? AppearanceStatus(string key, HexAppearanceState state, HexAppearanceEnvironment environment)
    {
        string material = Appearance("material_" + state.ChosenMaterial);
        return key switch
        {
            "theme" when environment.Contrast => ContrastText(environment.Windows),
            "theme_mode" when state.ThemeReason == AppearanceReason.SingleMode =>
                Appearance("single_mode", ("theme", ThemeCards.Title(HexSettings.FamilyOf(state.Skin, state.Family)))),
            "theme_mode" when state.FollowsSystem => Appearance(environment.Windows ? "mode_windows" : "mode_mac",
                ("mode", Appearance("theme_mode_" + state.Mode).ToLowerInvariant())),
            "material" when state.SystemColors => ContrastText(environment.Windows),
            "material" => state.MaterialReason switch
            {
                AppearanceReason.Unsupported when state.ChosenMaterial == "acrylic" && !environment.Windows => Appearance("acrylic_unavailable"),
                AppearanceReason.Unsupported when state.ChosenMaterial == "acrylic" && !CanUseAcrylic(environment) => Appearance("acrylic_unsupported"),
                AppearanceReason.Unsupported => Appearance("material_unsupported"),
                AppearanceReason.Contrast => ContrastText(environment.Windows),
                AppearanceReason.ReduceTransparency => Appearance(environment.Windows ? "transparency_windows" : "transparency_mac"),
                AppearanceReason.UserTransparency => Appearance("aero_transparency_paused"),
                AppearanceReason.Battery => Appearance("aero_battery_paused"),
                AppearanceReason.EnergySaver or AppearanceReason.LowPower =>
                    Appearance(environment.Windows ? "material_energy_saver" : "material_low_power", ("material", material)),
                AppearanceReason.ThermalCritical or AppearanceReason.ThermalSerious =>
                    Appearance(environment.Windows ? "material_hot_windows" : "material_hot_mac", ("material", material)),
                AppearanceReason.Inactive => Appearance("material_inactive"),
                AppearanceReason.EnvironmentOverride => Appearance("material_override"),
                _ when environment.Windows && !CanUseAcrylic(environment) => Appearance("acrylic_unsupported"),
                _ => null
            },
            "motion" when state.MotionReason == AppearanceReason.ReduceMotion =>
                Appearance(environment.Windows ? "motion_windows" : "motion_mac"),
            "decorative_effects" when state.EffectsReason == AppearanceReason.Contrast => ContrastText(environment.Windows),
            "decorative_effects" when state.EffectsReason != AppearanceReason.None => Appearance("effects_paused"),
            "hdr" => state.HdrReason switch
            {
                AppearanceReason.SdrDisplay => Appearance("hdr_sdr"),
                AppearanceReason.Material => Appearance("hdr_material", ("material", Appearance(state.Material == "mica" ? "material_mica" : "material_acrylic"))),
                AppearanceReason.Battery => Appearance("hdr_battery"),
                AppearanceReason.EnergySaver or AppearanceReason.LowPower =>
                    Appearance(environment.Windows ? "hdr_energy_saver" : "hdr_low_power"),
                AppearanceReason.ThermalCritical or AppearanceReason.ThermalSerious => Appearance("hdr_hot"),
                _ => null
            },
            "frame_rate" => Appearance(state.FrameReason switch
            {
                AppearanceReason.EnergySaver or AppearanceReason.LowPower =>
                    environment.Windows ? "frames_energy_saver" : "frames_low_power",
                AppearanceReason.ThermalCritical or AppearanceReason.ThermalSerious => "frames_hot",
                _ => "frames_now"
            }, ("rate", state.FrameCeiling.ToString("0.##", CultureInfo.CurrentCulture))),
            "text_smoothing" when state.TextSmoothingReason == AppearanceReason.Material => Appearance("text_backdrop"),
            _ => null
        };
    }

    internal static string ContrastText(bool windows, bool banner = false)
    {
        if (!windows)
            return Appearance("contrast_mac");
        return Appearance(banner ? "contrast_banner" : "contrast");
    }

    internal static (string Label, string Uri)? ContrastLink(bool windows, bool mac)
    {
        if (windows)
            return ("open_contrast_windows", "ms-settings:easeofaccess-highcontrast");
        if (mac)
            return ("open_accessibility_mac", MAC_DISPLAY);
        return null;
    }

    internal static (string Label, string Uri)? SystemSettingsLink(string key, HexAppearanceState state,
        HexAppearanceEnvironment environment, bool mac, bool separateMacMotionPane = false)
    {
        bool windows = environment.Windows;
        if (key == "theme_mode" && state.FollowsSystem && state.ThemeReason != AppearanceReason.SingleMode)
        {
            if (windows)
                return ("open_colours_windows", "ms-settings:colors");
            if (mac)
                return ("open_appearance_mac", "x-apple.systempreferences:com.apple.Appearance-Settings.extension");
        }

        if (key == "theme" && environment.Contrast ||
            key == "material" && (state.SystemColors || state.MaterialReason == AppearanceReason.Contrast) ||
            key == "decorative_effects" && state.EffectsReason == AppearanceReason.Contrast)
            return ContrastLink(windows, mac);

        if (key == "material" && state.MaterialReason == AppearanceReason.ReduceTransparency)
        {
            if (windows)
                return ("open_colours_windows", "ms-settings:colors");
            if (mac)
                return ("open_accessibility_mac", MAC_DISPLAY);
        }

        if (key == "motion" && state.MotionReason == AppearanceReason.ReduceMotion)
        {
            if (windows)
                return ("open_accessibility_windows", "ms-settings:easeofaccess-visualeffects");
            if (mac)
                return separateMacMotionPane ? ("open_motion_mac", MAC_ACCESSIBILITY + "?Motion") : ("open_accessibility_mac", MAC_DISPLAY);
        }

        AppearanceReason reason = key switch
        {
            "material" => state.MaterialReason,
            "hdr" => state.HdrReason,
            "frame_rate" => state.FrameReason,
            _ => AppearanceReason.None
        };
        if (reason is AppearanceReason.LowPower or AppearanceReason.EnergySaver)
        {
            if (windows)
                return ("open_power_windows", "ms-settings:powersleep");
            if (mac)
                return ("open_battery_mac", "x-apple.systempreferences:com.apple.Battery-Settings.extension");
        }

        return null;
    }

    internal static void OpenSystemSettings(string uri)
    {
        try
        {
            using Process? opened = Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true });
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            Log.Warning($"[Hex] couldn't open System Settings: {error.Message}");
        }
    }

    private static readonly Lazy<bool> DeviceHasBattery = new(() =>
    {
        if (OperatingSystem.IsWindows())
            return GetSystemPowerStatus(out PowerStatus status) != 0 && (status.Battery & 128) == 0 && status.Battery != 255;
        if (OperatingSystem.IsMacOS())
        {
            nint sources = IOPSCopyPowerSourcesInfo();
            if (sources == 0)
                return false;
            try
            {
                nint list = IOPSCopyPowerSourcesList(sources);
                if (list == 0)
                    return false;
                try { return CFArrayGetCount(list) > 0; }
                finally { CFRelease(list); }
            }
            finally { CFRelease(sources); }
        }

        return OperatingSystem.IsLinux() && Directory.Exists("/sys/class/power_supply") &&
            Directory.EnumerateDirectories("/sys/class/power_supply", "BAT*").Any();
    });

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct PowerStatus(byte AC, byte Battery, byte Percent, byte Saver, int Life, int FullLife);

    [DllImport("kernel32.dll")]
    private static extern int GetSystemPowerStatus(out PowerStatus status);

    [DllImport("/System/Library/Frameworks/IOKit.framework/IOKit")]
    private static extern nint IOPSCopyPowerSourcesInfo();

    [DllImport("/System/Library/Frameworks/IOKit.framework/IOKit")]
    private static extern nint IOPSCopyPowerSourcesList(nint info);

    [DllImport("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")]
    private static extern nint CFArrayGetCount(nint array);

    [DllImport("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")]
    private static extern void CFRelease(nint value);

    /// <summary>Uses a distinct page key for the terminal theme while retaining its file key.</summary>
    internal sealed class AppearanceTerminalSource(TerminalHost host) : ISettingsSource
    {
        private const string ThemeKey = "terminal_theme";
        private readonly ISettingsSource inner = new TerminalSettingsSource(host, EditorSettingsCatalog.THEME);

        public string Section => inner.Section;
        public IReadOnlyList<UISetting> Settings => [.. inner.Settings.Select(row => row.Key == "theme" ? ThemeRow(row) : row)];
        public IRuntimeValue? Get(string key) => inner.Get(Key(key));
        public IRuntimeValue? Default(string key) => key == ThemeKey ? new StringValue(AppearanceMigration.Match) : inner.Default(key);
        public bool IsModified(string key) => key == ThemeKey ? host.Settings.ThemeChoice != AppearanceMigration.Match : inner.IsModified(key);
        public void Set(string key, IRuntimeValue value) => inner.Set(Key(key), value);
        public void Reset(string key)
        {
            if (key == ThemeKey)
                Set(key, new StringValue(AppearanceMigration.Match));
            else
                inner.Reset(key);
        }
        public void Press(string key, int which) => inner.Press(Key(key), which);

        private static string Key(string key) => key == ThemeKey ? "theme" : key;

        private static UISetting ThemeRow(UISetting row) => row with
        {
            Key = ThemeKey,
            Title = Appearance("terminal_theme_title"),
            Help = Appearance("terminal_theme_help"),
            Keywords = "terminal dusk theme",
            Advanced = true,
            Choices = [AppearanceMigration.Match, .. (row.Choices ?? []).Where(choice => choice != AppearanceMigration.Match)],
            ChoiceLabels = [Appearance("terminal_theme_match"), .. (row.Choices ?? [])
                .Where(choice => choice != AppearanceMigration.Match).Select(row.LabelOf)]
        };
    }

    /// <summary>
    /// Wraps a settings source so inline shortcut tokens in setting descriptions, choice help, and placeholders
    /// render with macOS modifier glyphs when <see cref="Keyboard.PrimaryIsCommand"/> is true.
    /// </summary>
    public static ISettingsSource FormatShortcuts(ISettingsSource source, bool? mac = null) =>
        (mac ?? Keyboard.PrimaryIsCommand) ? new ShortcutFormattedSettingsSource(source, true) : source;

    /// <summary>Formats shortcut tokens across every settings source passed into a settings window.</summary>
    public static IReadOnlyList<ISettingsSource> FormatShortcuts(IReadOnlyList<ISettingsSource> sources, bool? mac = null)
    {
        bool useMac = mac ?? Keyboard.PrimaryIsCommand;
        if (!useMac)
            return sources;

        var wrapped = new ISettingsSource[sources.Count];
        for (int i = 0; i < sources.Count; i++)
            wrapped[i] = new ShortcutFormattedSettingsSource(sources[i], true);
        return wrapped;
    }

    private sealed class ShortcutFormattedSettingsSource : ISettingsSource
    {
        private readonly ISettingsSource inner;

        public ShortcutFormattedSettingsSource(ISettingsSource inner, bool mac)
        {
            this.inner = inner;
            IReadOnlyList<UISetting> raw = inner.Settings;
            var formatted = new UISetting[raw.Count];
            for (int i = 0; i < raw.Count; i++)
                formatted[i] = FormatSetting(raw[i], mac);
            Settings = formatted;
        }

        public string Section => inner.Section;
        public IReadOnlyList<UISetting> Settings { get; }
        public IRuntimeValue? Get(string key) => inner.Get(key);
        public void Set(string key, IRuntimeValue value) => inner.Set(key, value);
        public void Reset(string key) => inner.Reset(key);
        public bool IsModified(string key) => inner.IsModified(key);
        public IRuntimeValue? Default(string key) => inner.Default(key);
        public void Press(string key, int which) => inner.Press(key, which);

        private static UISetting FormatSetting(UISetting setting, bool mac)
        {
            string help = HexText.FormatShortcuts(setting.Help, mac);
            string placeholder = HexText.FormatShortcuts(setting.Placeholder, mac);
            string[]? choiceHelp = FormatArray(setting.ChoiceHelp, mac, out bool choiceChanged);
            if (!choiceChanged && ReferenceEquals(help, setting.Help) && ReferenceEquals(placeholder, setting.Placeholder))
                return setting;

            return setting with { Help = help, Placeholder = placeholder, ChoiceHelp = choiceHelp };
        }

        private static string[]? FormatArray(string[]? items, bool mac, out bool changed)
        {
            changed = false;
            if (items is null || items.Length == 0)
                return items;

            string[]? copy = null;
            for (int i = 0; i < items.Length; i++)
            {
                string next = HexText.FormatShortcuts(items[i], mac);
                if (!ReferenceEquals(next, items[i]))
                {
                    copy ??= [.. items];
                    copy[i] = next;
                    changed = true;
                }
            }

            return copy ?? items;
        }
    }

    public static SettingsTexts Make() => new()
    {
        Title = Said("title"),
        SearchPlaceholder = Said("search_placeholder"),
        SearchPlaceholderCommon = Said("search_placeholder_common"),
        CommonlyUsed = Said("commonly_used"),
        FilterCommon = Said("filter_common"),
        ResetToDefault = Said("reset_to_default"),
        ResetTo = Said("reset_to"),
        On = Said("on"),
        Off = Said("off"),
        General = Said("general"),
        ResetSectionOne = Said("reset_section_one"),
        ResetSectionMany = Said("reset_section_many"),
        ResetPartOne = Said("reset_part_one"),
        ResetPartMany = Said("reset_part_many"),
        ResetAll = Said("reset_all"),
        Filter = Said("filter"),
        FilterTooltip = Said("filter_tip"),
        FilterModified = Said("filter_modified"),
        ChipModified = Said("chip_modified"),
        ChipAll = Said("chip_all"),
        FilterId = Said("filter_id"),
        FilterSection = Said("filter_section"),
        ClearTooltip = Said("clear_tip"),
        CloseTooltip = Said("close_tip"),
        NothingFound = Said("nothing_found"),
        ClearSearch = Said("clear_search"),
        FoundOne = Said("found_one"),
        FoundMany = Said("found_many"),
        ResetSetting = Said("reset_setting"),
        CopyId = Said("copy_id"),
        CopyLine = Said("copy_line"),
        Between = Said("between"),
        NothingToPick = Said("nothing_to_pick"),
        ResetAllTitle = Said("reset_all_title"),
        ResetAllTextOne = Said("reset_all_text_one"),
        ResetAllTextMany = Said("reset_all_text_many"),
        ResetAllYes = Said("reset_all_yes"),
        ResetAllNo = Said("reset_all_no"),
        AddItem = Window("add_item"),
        PairKey = Window("pair_key"),
        PairValue = Window("pair_value"),
        EditItem = Window("edit_item"),
        RemoveItem = Window("remove_item"),
        PairOk = Window("pair_ok"),
        PairCancel = Window("pair_cancel")
    };

    // One of the section's texts, its names in braces left for the page to fill in
    private static string Said(string key) => HexText.Get("settings_page." + key);

    // The words of a row of pairs, kept with the rest of the window's own
    private static string Window(string key) => HexText.Get("settings_window." + key);
}
