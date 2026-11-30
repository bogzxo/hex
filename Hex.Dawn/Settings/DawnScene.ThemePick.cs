using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Dawn;

// The additional theme families and game skins, applied on selection.
internal sealed partial class DawnScene
{
    private void ChooseColorTheme()
    {
        var choices = ThemeCards.MoreThemes().Select(choice => UIChoice.Of(choice.Title,
            () => new EditorSource(this).Set("theme", new StringValue(choice.Key))) with { Icon = "symbol-color" }).ToList();
        ChooseFrom(Said("settings_appearance.theme_more"), Said("settings_appearance.theme_more_hint"), choices);
    }

    private void RefreshAppearanceSettings()
    {
        if (settingsView is not { } view)
            return;

        SettingsPage page = view.Page;
        if (page.Settings.FirstOrDefault(row => row.Key == "theme") is { } theme &&
            theme.Choices?.Contains(settings.Theme) != true)
        {
            page.Settings = [.. page.Settings.Select(row => row.Key == "theme" ? ThemeCards.Row(settings.Theme) : row)];
        }
        page.Refresh();
    }

    // The first of a kind of component anywhere inside another, the chooser's list and its box
    private static T? Inside<T>(UIComponent of) where T : UIComponent
    {
        foreach (UIComponent child in of.Children)
        {
            if (child is T found)
                return found;
            if (Inside<T>(child) is { } deeper)
                return deeper;
        }

        return null;
    }
}
