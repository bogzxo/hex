using Horizon.HIDL.Runtime;
using Horizon.Input;
using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>
/// What the settings window says of its own in Hex's words, out of the settings_page section of the texts. Both modes
/// give it to their window, the engine's page only knows English.
/// </summary>
public static class SettingsPageTexts
{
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
