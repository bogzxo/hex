using System.Numerics;

using Hex.Core;
using Hex.Shell;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Tests;

public sealed class AcrylicLookTests
{
    [Theory]
    [InlineData(true, "acrylic")]
    [InlineData(false, "acrylic_light")]
    public void Acrylic_follows_the_system_mode_without_changing_its_saved_choice(bool dark, string expected)
    {
        var settings = new HexSettings(null) { ThemeMode = "system" };
        HexPresets.Apply(HexPresets.All(settings, windows: true).Single(preset => preset.Name == HexPresets.WindowsAcrylic), settings);
        Assert.Equal("system", settings.ThemeMode);
        Assert.Equal("acrylic", settings.EditorTheme);
        Assert.Equal(expected, HexAppearanceState.Resolve(settings, new HexAppearanceEnvironment(Windows: true, WindowsBuild: 22621, SystemDark: dark)).EditorTheme);
        Assert.Equal("acrylic", HexLooks.TerminalTheme(HexLooks.Acrylic));
        Assert.Equal("acrylic_light", HexLooks.TerminalTheme(HexLooks.AcrylicLight));
        Assert.Equal("acrylic", settings.Material);
    }

    [Theory]
    [InlineData("acrylic")]
    [InlineData("acrylic_light")]
    public void Acrylic_keeps_menu_editor_terminal_and_code_highlight_text_readable(string theme)
    {
        string directory = Path.Combine(AppContext.BaseDirectory, "Assets", "uix", "flat");
        UIPalette palette = UISkin.PaletteOf(directory, UISkins.FILE, theme);

        Check(palette.Text, palette.Panel, "Text");
        Check(palette.DimText, palette.Panel, "Secondary text");
        Check(palette.ControlText, palette.Control, "Button text");
        Check(palette.Text, Over(palette.Selection, palette.Field), "Selected text");

        Check(palette.Error, palette.Field, "Error");
        Check(palette.Warning, palette.Field, "Warning");
        Check(palette.Success, palette.Field, "Success");

        // Diff view uses the theme's success and error colours as a tint behind existing text.
        Check(palette.Syntax.Name, Over(palette.Success with { W = 0.34f }, palette.Field), "Added word");
        Check(palette.Syntax.Name, Over(palette.Error with { W = 0.38f }, palette.Field), "Removed word");
        Check(palette.Syntax.Comment, palette.Field, "Comments");

        TerminalPalette terminal = TerminalPalette.FromPalette(palette);
        Check(terminal.Foreground, terminal.Background, "Terminal text");
    }

    private static Vector4 Over(Vector4 tint, Vector4 backing) =>
        Vector4.Lerp(backing, tint with { W = 1f }, tint.W);

    private static void Check(Vector4 ink, Vector4 background, string part)
    {
        float ratio = UIPalette.Contrast(ink, background);
        Assert.True(ratio >= 4.5f, $"{part} contrast was {ratio:F2}:1.");
    }
}
