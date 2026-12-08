using System.Numerics;

using Hex.Shell;

using Horizon.Platform;
using Horizon.UI.Skinning;

using Xunit.Abstractions;

namespace Hex.Tests;

public sealed class AcrylicLookTests(ITestOutputHelper output)
{
    [Fact]
    public void A_change_of_look_under_a_fade_out_ends_it_with_the_glass_off_once()
    {
        var fade = new HexGlassFade();
        fade.Update(0.0, focused: false, glassLive: true, animate: true);
        fade.Update(0.1, focused: false, glassLive: true, animate: true);
        Assert.True(fade.Running);

        fade.Settle();
        Assert.False(fade.Running);
        Assert.Equal(1.0f, fade.Fallback);
        Assert.False(fade.HoldsFocus);

        // Nothing more happens to it unfocused, and focus coming back fades in from where it settled
        Assert.False(fade.Update(0.2, focused: false, glassLive: false, animate: true));
        fade.Update(0.3, focused: true, glassLive: false, animate: true);
        Assert.True(fade.HoldsFocus);
    }

    [Fact]
    public void A_change_of_look_under_a_fade_in_or_a_wait_for_the_glass_leaves_the_surfaces_see_through()
    {
        var fade = new HexGlassFade();
        fade.Update(0.0, focused: false, glassLive: true, animate: true);
        fade.Update(1.0, focused: false, glassLive: true, animate: true);
        Assert.Equal(1.0f, fade.Fallback);

        // Back with focus, waiting for the glass to be live again: a theme changed then doesn't leave it opaque
        fade.Update(1.1, focused: true, glassLive: false, animate: true);
        Assert.Equal(1.0f, fade.Fallback);
        fade.Settle();
        Assert.Equal(0.0f, fade.Fallback);
        Assert.True(fade.HoldsFocus);

        // And part way into a fade in
        fade.Update(2.0, focused: false, glassLive: true, animate: true);
        fade.Update(3.0, focused: false, glassLive: true, animate: true);
        fade.Update(3.1, focused: true, glassLive: false, animate: true);
        fade.Update(3.2, focused: true, glassLive: true, animate: true);
        fade.Update(3.25, focused: true, glassLive: true, animate: true);
        Assert.True(fade.Running);
        fade.Settle();
        Assert.False(fade.Running);
        Assert.Equal(0.0f, fade.Fallback);
    }

    [Fact]
    public void The_systems_tint_is_the_looks_own_tone_in_ABGR_and_the_old_greys_without_one()
    {
        Assert.Equal(0x3B212120u, WindowsBackdrop.AcrylicGradient(null, dark: true));
        Assert.Equal(0x48FCF7F2u, WindowsBackdrop.AcrylicGradient(null, dark: false));
        Assert.Equal(0x80FF0000u, WindowsBackdrop.AcrylicGradient(new Vector4(0.0f, 0.0f, 1.0f, 128.0f / 255.0f), dark: true));
    }

    // The old rule: the system's grey at its own opacity, the surfaces at fixed opacities
    private static float OldWorst(Vector4 window, Vector4 surface, float opacity, Vector4 text, bool dark)
    {
        Vector3 grey = dark ? new Vector3(32, 33, 33) / 255.0f : new Vector3(242, 247, 252) / 255.0f;
        float system = dark ? 0x3B / 255.0f : 0x48 / 255.0f;
        Vector3 tone = new(window.X, window.Y, window.Z), ink = new(text.X, text.Y, text.Z), fill = new(surface.X, surface.Y, surface.Z);
        float Worst(Vector3 behind)
        {
            Vector3 seen = Vector3.Lerp(Vector3.Lerp(Vector3.Lerp(behind, grey, system), tone, HexAcrylicLook.CLEAR), fill, opacity);
            return HexAcrylicLook.Contrast(ink, seen);
        }
        return MathF.Min(Worst(Vector3.One), Worst(Vector3.Zero));
    }

    [Fact]
    public void Text_on_every_looks_acrylic_bars_and_sides_is_4_5_to_1_on_a_white_or_a_black_desktop()
    {
        var failures = new List<string>();
        output.WriteLine("look | bars before | bars after | sides before | sides after | code after");
        foreach (HexAppearance.ThemeFamily family in HexAppearance.Families)
        {
            foreach (bool light in new[] { false, true })
            {
                UIPalette palette = ThemeCards.Palette(family.Key, light, new UIPalette());
                bool dark = palette.IsDark;
                Vector4 window = palette.Field with { W = 1.0f }, card = palette.Panel with { W = 1.0f }, text = palette.Text with { W = 1.0f };
                float barBase = dark ? 0.66f : 0.55f, sideBase = dark ? 0.70f : 0.63f;

                float barOpacity = HexAcrylicLook.SurfaceOpacity(barBase, window, window, text, dark);
                float sideOpacity = HexAcrylicLook.SurfaceOpacity(sideBase, window, card, text, dark);
                float bars = HexAcrylicLook.WorstContrast(window, window, barOpacity, text, dark);
                float sides = HexAcrylicLook.WorstContrast(window, card, sideOpacity, text, dark);
                float code = HexAcrylicLook.WorstContrast(window, window, 0.70f, text, dark);
                output.WriteLine($"{family.Key}{(light ? " light" : " dark")} | {OldWorst(window, window, barBase, text, dark):0.0} | {bars:0.0} " +
                    $"| {OldWorst(window, card, sideBase, text, dark):0.0} | {sides:0.0} | {code:0.0}");

                // Where the theme's own text on its own opaque tone is under 4.5, glass can't be asked for more than that
                float ownBars = HexAcrylicLook.Contrast(new Vector3(text.X, text.Y, text.Z), new Vector3(window.X, window.Y, window.Z));
                float ownSides = HexAcrylicLook.Contrast(new Vector3(text.X, text.Y, text.Z), new Vector3(card.X, card.Y, card.Z));
                if (bars < MathF.Min(HexAcrylicLook.TEXT_CONTRAST, ownBars) - 0.01f)
                    failures.Add($"{family.Key} {(light ? "light" : "dark")} bars {bars:0.00}");
                if (sides < MathF.Min(HexAcrylicLook.TEXT_CONTRAST, ownSides) - 0.01f)
                    failures.Add($"{family.Key} {(light ? "light" : "dark")} sides {sides:0.00}");
            }
        }

        Assert.Empty(failures);
    }
}
