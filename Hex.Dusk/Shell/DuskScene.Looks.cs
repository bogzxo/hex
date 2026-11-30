using Hex.Core;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Dusk;

internal sealed partial class DuskScene : IHexLookOwner
{
    private HexLookPicker? lookPicker;
    private Action? refreshDuskAppearance;

    HexSettings IHexLookOwner.ReadSettings() => new(host.Settings.Path);
    string IHexLookOwner.TerminalTheme => settings.ThemeChoice;
    HexAppearanceEnvironment IHexLookOwner.AppearanceEnvironment => ReadDuskAppearanceEnvironment();

    private HexAppearanceEnvironment ReadDuskAppearanceEnvironment() =>
        SettingsPageTexts.AppearanceEnvironment(settings.ThemeChoice, Engine.WindowManager.IsFocused);

    void IHexLookOwner.Keep(HexSettings kept, string? terminalTheme, bool apply)
    {
        kept.Save();
        if (apply)
        {
            if (terminalTheme is not null && terminalTheme != settings.ThemeChoice)
                new TerminalSettingsSource(host).Set("theme", new StringValue(terminalTheme));
            ReadEffects();
            ReadBackdrop();
        }

        refreshDuskAppearance?.Invoke();
    }

    void IHexLookOwner.PresetApplied(string name, Action undo) =>
        toasts.Show(SettingsPageTexts.Appearance("preset_applied", ("name", name)), actions: (SettingsPageTexts.Appearance("undo"), undo));

    private void RefreshDuskAppearance(HexSettings saved)
    {
        if (settingsView is not { } view)
            return;

        SettingsPage page = view.Page;
        if (page.Settings.FirstOrDefault(row => row.Key == "theme") is { } theme &&
            theme.Choices?.Contains(saved.Theme) != true)
        {
            page.Settings = [.. page.Settings.Select(row => row.Key == "theme" ? ThemeCards.Row(saved.Theme) : row)];
        }
        page.Refresh();
    }

    private void SetDuskAppearance(string key, string choice)
    {
        HexSettings saved = new(host.Settings.Path);
        if (saved.TryApply(key, new StringValue(choice)))
            ((IHexLookOwner)this).Keep(saved, null, apply: true);
        lookPicker?.Refresh();
    }

    private void ChooseDuskTheme()
    {
        var choices = ThemeCards.MoreThemes().Select(theme => UIChoice.Of(theme.Title, () => SetDuskAppearance("theme", theme.Key))).ToList();
        ChooseFrom(SettingsPageTexts.Appearance("theme_more"), SettingsPageTexts.Appearance("theme_more_hint"), choices);
    }

    private IEnumerable<UIChoice> AppearancePaletteChoices()
    {
        yield return UIChoice.Of(SettingsPageTexts.Appearance("command_preset"), ChooseDuskPreset) with { Icon = "color-mode" };
        yield return UIChoice.Of(SettingsPageTexts.Appearance("command_mode"), ToggleDuskMode) with { Icon = "color-mode" };
        yield return UIChoice.Of(SettingsPageTexts.Appearance("command_material"), ChooseDuskMaterial) with { Icon = "color-mode" };
        yield return UIChoice.Of(SettingsPageTexts.Appearance("command_hdr"), ToggleDuskHdr);
        yield return UIChoice.Of(SettingsPageTexts.Appearance("open"), () =>
        {
            ShowSettings();
            SettingsPage?.GoTo(EditorSettingsCatalog.LOOKS);
        }) with { Icon = "settings-gear" };
    }

    private void ChooseDuskPreset()
    {
        var choices = HexLookPicker.Available(this).Where(preset => !HexLookPicker.IsUnavailable(preset, this))
            .Select(preset => UIChoice.Of(preset.Name, () => PickLook(preset))).ToList();
        ChooseFrom(SettingsPageTexts.Appearance("command_preset"), SettingsPageTexts.Appearance("preset_hint"), choices);
    }

    private void ToggleDuskMode()
    {
        HexSettings saved = new(host.Settings.Path);
        SetDuskAppearance("theme_mode", SettingsPageTexts.WantsLight(saved, ReadDuskAppearanceEnvironment()) ? "dark" : "light");
    }

    private void ChooseDuskMaterial()
    {
        var choices = MaterialCards.Choices(OperatingSystem.IsWindows())
            .Where(material => material != "acrylic" || SettingsPageTexts.CanUseAcrylic(ReadDuskAppearanceEnvironment()))
            .Select(material => UIChoice.Of(SettingsPageTexts.Appearance("material_" + material), () => SetDuskAppearance("material", material))).ToList();
        ChooseFrom(SettingsPageTexts.Appearance("command_material"), SettingsPageTexts.Appearance("material_help"), choices);
    }

    private void ToggleDuskHdr()
    {
        HexSettings saved = new(host.Settings.Path);
        SetDuskAppearance("hdr", saved.Hdr == "auto" ? "off" : "auto");
    }

    private void PickLook(HexLook look)
    {
        HexLook preset = HexLookPicker.Available(this).FirstOrDefault(item => item.Name == look.Name) ?? HexLookPicker.FromLegacy(look);
        HexLookPicker.Pick(this, preset, lookPicker);
    }

    private void AddLookPicker(SettingsWindow view) => lookPicker = HexLookPicker.AddTo(view, this);
}
