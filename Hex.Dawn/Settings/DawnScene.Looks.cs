using Hex.Core;
using Hex.Shell;

using Horizon.Core;
using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene : IHexLookOwner
{
    private HexLookPicker? lookPicker;
    private Menu? lookMenu;

    HexSettings IHexLookOwner.ReadSettings() => settings;
    string IHexLookOwner.TerminalTheme => terminals.Settings.ThemeChoice;
    HexAppearanceEnvironment IHexLookOwner.AppearanceEnvironment => ReadAppearanceEnvironment();

    private HexAppearanceEnvironment ReadAppearanceEnvironment() => HexAppearanceEnvironment.Current(
        ThemeAppearance?.IsDark, OsReduceTransparency, OsIncreaseContrast, OsReduceMotion, WindowManager.DisplayColor,
        Engine.WindowManager.IsFocused, WindowManager.DisplayTiming.RefreshHz, terminals.Settings.ThemeChoice);

    void IHexLookOwner.Keep(HexSettings kept, string? terminalTheme, bool apply)
    {
        if (apply)
        {
            if (terminalTheme is not null && terminalTheme != terminals.Settings.ThemeChoice)
                new TerminalSettingsSource(terminals).Set("theme", new StringValue(terminalTheme));

            codeEditing.ApplyCodeFont();
            languages.ApplyCSharpColors();
            ApplyKeyLayer();
            compositor.ScrollSpeed = settings.ScrollSpeed;
            compositor.MiddleScrollSpeed = settings.MiddleScrollSpeed;
            hdrHeadroomSettled = false;
            AppearanceSettingChanged();
            Engine.WindowManager?.RequestSmooth();
        }

        SaveSettings();
        RefreshAppearanceSettings();
        FillPresets();
    }

    void IHexLookOwner.PresetApplied(string name, Action undo) =>
        Notify(Said("settings_appearance.preset_applied", ("name", name)), actions: (Said("settings_appearance.undo"), undo));

    private void AddAppearanceCommands()
    {
        const string appearance = "View/appearance/look:screen";
        lookMenu = commands.AddMenu(appearance, Said("settings_appearance.appearance_presets_title"), "color-mode");
        FillPresets();

        Menu modes = commands.AddMenu(appearance, Said("settings_appearance.theme_mode_title"));
        foreach (string mode in EditorSettingsCatalog.ThemeModes)
            modes.Add(Said("settings_appearance.theme_mode_" + mode), () => SetAppearanceChoice("theme_mode", mode))
                .IsChecked = () => settings.ThemeMode == mode;

        Menu materials = commands.AddMenu(appearance, Said("settings_appearance.material_title"));
        foreach (string material in MaterialCards.Choices(OperatingSystem.IsWindows()))
        {
            MenuItem item = materials.Add(Said("settings_appearance.material_" + material), () => SetAppearanceChoice("material", material));
            item.IsChecked = () => settings.Material == material;
            item.IsEnabled = () => material != "acrylic" || SettingsPageTexts.CanUseAcrylic(ReadAppearanceEnvironment());
        }

        commands.Add(appearance, Said("settings_appearance.open"), () => OpenSettings(EditorSettingsCatalog.LOOKS), icon: "settings-gear");
        commands.Add("View/appearance", Said("settings_appearance.command_preset"), ChoosePreset, icon: "color-mode").PaletteOnly = true;
        commands.Add("View/appearance", Said("settings_appearance.command_mode"), () =>
            SetAppearanceChoice("theme_mode", SettingsPageTexts.WantsLight(settings, ReadAppearanceEnvironment()) ? "dark" : "light")).PaletteOnly = true;
        commands.Add("View/appearance", Said("settings_appearance.command_material"), ChooseMaterial).PaletteOnly = true;
    }

    private void SetAppearanceChoice(string key, string choice)
    {
        new EditorSource(this).Set(key, new StringValue(choice));
        lookPicker?.Refresh();
    }

    private void FillPresets()
    {
        if (lookMenu is not { } menu)
            return;

        menu.Clear();
        foreach (HexLook preset in HexLookPicker.Available(this))
        {
            MenuItem item = menu.Add(preset.Name, () => PickLook(preset));
            item.IsChecked = () => HexPresets.Current(settings, terminals.Settings.ThemeChoice, OperatingSystem.IsWindows())?.Name == preset.Name;
            item.IsEnabled = () => !HexLookPicker.IsUnavailable(preset, this);
        }
    }

    private void ChoosePreset()
    {
        var choices = HexLookPicker.Available(this).Where(preset => !HexLookPicker.IsUnavailable(preset, this))
            .Select(preset => UIChoice.Of(preset.Name, () => PickLook(preset))).ToList();
        ChooseFrom(Said("settings_appearance.command_preset"), Said("settings_appearance.preset_hint"), choices);
    }

    private void ChooseMaterial()
    {
        var choices = MaterialCards.Choices(OperatingSystem.IsWindows())
            .Where(material => material != "acrylic" || SettingsPageTexts.CanUseAcrylic(ReadAppearanceEnvironment()))
            .Select(material => UIChoice.Of(Said("settings_appearance.material_" + material), () => SetAppearanceChoice("material", material))).ToList();
        ChooseFrom(Said("settings_appearance.command_material"), Said("settings_appearance.material_help"), choices);
    }

    private void PickLook(HexLook look)
    {
        // The legacy look fixtures still exercise the underlying theme variants.
        HexLook preset = HexLookPicker.Available(this).FirstOrDefault(item => item.Name == look.Name) ?? HexLookPicker.FromLegacy(look);
        HexLookPicker.Pick(this, preset, lookPicker);
    }

    private void AddLookPicker(SettingsWindow view) => lookPicker = HexLookPicker.AddTo(view, this);
}
