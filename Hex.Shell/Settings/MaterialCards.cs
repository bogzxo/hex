using System.Numerics;

using Hex.Core;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Shell;

internal static class MaterialCards
{
    internal static string[] Choices(bool windows) => windows ? ["solid", "glass", "acrylic"] : ["solid", "glass"];

    internal static UISetting Row(bool? windows = null)
    {
        string[] choices = Choices(windows ?? OperatingSystem.IsWindows());
        return EditorSettingsCatalog.AppearanceChoice("material", EditorSettingsCatalog.MATERIAL, choices, UIFormKind.Cards) with
        {
            ChoiceHelp = [.. choices.Select(choice => SettingsPageTexts.Appearance("material_" + choice + "_help"))]
        };
    }

    internal static string GlassStyle(HexSettings settings) =>
        HexGlass.Style(settings.GlassBlur, settings.GlassClarity, settings.GlassBend);

    internal static void SetGlassStyle(HexSettings settings, string style)
    {
        if (style is not ("fluid" or "frosted"))
            return;

        bool frost = style == "frosted";
        settings.GlassBlur = frost ? HexGlass.FROSTED_BLUR : HexGlass.BLUR;
        settings.GlassClarity = frost ? HexGlass.FROSTED_CLARITY : HexGlass.CLARITY;
        settings.GlassBend = frost ? HexGlass.FROSTED_BEND : HexGlass.BEND;
    }

    internal static void Paint(string choice, HexSettings settings, bool unavailable, UIDrawList list, UIRect area)
    {
        GlassPreview.PaintPattern(list, area, unavailable ? 0.35f : 1.0f);
        Vector4 panel = list.Skin.PanelColor with { W = 1 };
        var surface = new UIRect(area.Min + new Vector2(area.Width * 0.18f, area.Height * 0.14f),
            area.Max - new Vector2(area.Width * 0.10f, area.Height * 0.12f));
        if (choice == "glass" && !unavailable)
        {
            UIGlass glass = HexGlass.Popup(settings.GlassBlur, settings.GlassClarity, settings.GlassBend);
            list.Glass(surface, 4, glass, panel);
            panel = glass.Over(panel);
        }
        else if (choice == "acrylic")
        {
            UIGlass acrylic = UIGlass.Lens(14, 0.35f, 0);
            if (!unavailable)
                list.Glass(surface, 4, acrylic, panel);
            panel = acrylic.Over(panel);
        }

        list.RoundRect(surface, 4, panel);
        list.RoundOutline(surface, 4, 1, list.Skin.BorderColor);
    }
}
