using System.Numerics;

using Hex.Core;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

internal static class ThemeCards
{
    internal const string More = "more";

    internal static string Title(string theme)
    {
        if (HexAppearance.Families.FirstOrDefault(family => family.Key == theme).Title is { } title)
            return title;

        var (skin, family) = HexSettings.SkinAndFamily(theme);
        if (skin != HexSettings.USUAL_SKIN && UISkins.Find(skin) is { } choice)
            return family.Length == 0 ? choice.Title : $"{choice.Title}, {family.Replace('_', ' ')}";

        return theme;
    }

    internal static UISetting Row(string? selected = null)
    {
        string[] choices = ["solstice", "graphite", "fluent", "classic"];
        if (selected is { Length: > 0 } && !choices.Contains(selected))
            choices = [.. choices, selected];
        choices = [.. choices, More];
        return EditorSettingsCatalog.AppearanceRow("theme", EditorSettingsCatalog.THEME, UIFormKind.Cards) with
        {
            Choices = choices,
            ChoiceLabels = [.. choices.Select(choice => choice == More ? SettingsPageTexts.Appearance("theme_more") : Title(choice))],
            Keywords = HexText.Strings.GetValueOrDefault("settings_keywords.theme", string.Empty)
        };
    }

    internal static List<(string Key, string Title)> MoreThemes()
    {
        var choices = HexAppearance.Families.Skip(4).Select(family => (family.Key, family.Title)).ToList();
        foreach (UISkinChoice skin in UISkins.Available.Where(skin => skin.Name != HexSettings.USUAL_SKIN))
        {
            if (skin.Themes.Count == 0)
                choices.Add((HexSettings.FamilyOf(skin.Name, ""), skin.Title));
            else
                foreach (string theme in skin.Themes)
                    choices.Add((HexSettings.FamilyOf(skin.Name, theme), $"{skin.Title}, {theme.Replace('_', ' ')}"));
        }
        return choices;
    }

    internal static UIPalette Palette(string choice, bool light, UISkin fallback)
    {
        var (skin, family) = HexSettings.SkinAndFamily(choice);
        string? variant = skin == HexSettings.USUAL_SKIN ? HexSettings.VariantOf(family, light) ?? family : family;
        return UISkins.Find(skin) is { } source
            ? UISkin.Shared(source.Directory, source.File, variant)?.Palette ?? fallback.Palette
            : fallback.Palette;
    }

    internal static void Paint(string choice, bool light, UIDrawList list, UIRect area)
    {
        if (choice == More)
            return;

        UIPalette palette = Palette(choice, light, list.Skin);
        list.Rect(area, palette.Panel with { W = 1 });
        Fill(0, 0, 1, 0.18f, palette.Raised);
        Fill(0.08f, 0.06f, 0.29f, 0.06f, palette.Text);
        Fill(0.14f, 0.30f, 0.37f, 0.07f, palette.Accent);
        Fill(0.22f, 0.45f, 0.58f, 0.07f, palette.Text);
        Fill(0.14f, 0.60f, 0.25f, 0.07f, palette.Accent);
        Fill(0, 0.76f, 1, 0.24f, palette.Raised);
        Fill(0.08f, 0.85f, 0.43f, 0.07f, palette.Text);

        void Fill(float x, float y, float width, float height, Vector4 colour) =>
            list.Rect(new UIRect(area.Min + new Vector2(x * area.Width, y * area.Height),
                area.Min + new Vector2((x + width) * area.Width, (y + height) * area.Height)), colour);
    }
}
