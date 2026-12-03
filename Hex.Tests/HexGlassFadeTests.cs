using Hex.Shell;

namespace Hex.Tests;

public sealed class HexGlassFadeTests
{
    private const double Tick = 1.0 / 60.0;

    // Ticks the fade from one time to another with the window's state held, how many times it said the glass went off
    private static int Run(HexGlassFade fade, ref double now, double until, bool focused, bool glassLive, bool animate = true)
    {
        int offs = 0;
        while (now < until - 1e-9)
        {
            now += Tick;
            bool held = fade.HoldsFocus;
            fade.Update(now, focused, glassLive && fade.HoldsFocus, animate);
            if (held && !fade.HoldsFocus)
                offs++;
        }
        return offs;
    }

    [Fact]
    public void Losing_focus_fades_the_surfaces_opaque_over_the_live_glass_then_switches_it_off_once()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Run(fade, ref now, 0.1, focused: true, glassLive: true);
        Assert.Equal(0.0f, fade.Fallback);

        // Halfway through, the glass is still held on and the surfaces are part way, more than half for an ease out
        fade.Update(now += Tick, focused: false, glassLive: true, animate: true);
        Assert.True(fade.Running);
        Assert.True(fade.HoldsFocus);
        Run(fade, ref now, now + HexGlassFade.OUT_SECONDS / 2, focused: false, glassLive: true);
        Assert.True(fade.HoldsFocus);
        Assert.InRange(fade.Fallback, 0.5f, 0.99f);

        int offs = Run(fade, ref now, now + HexGlassFade.OUT_SECONDS, focused: false, glassLive: true);
        Assert.Equal(1, offs);
        Assert.Equal(1.0f, fade.Fallback);
        Assert.False(fade.HoldsFocus);
        Assert.False(fade.Running);

        // Unfocused from then on, nothing moves and nothing is switched again
        Assert.Equal(0, Run(fade, ref now, now + 1.0, focused: false, glassLive: false));
        Assert.False(fade.Update(now += Tick, focused: false, glassLive: false, animate: true));
    }

    [Fact]
    public void Focus_back_halfway_turns_the_fade_round_from_where_it_got_to()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Run(fade, ref now, now + HexGlassFade.OUT_SECONDS / 2, focused: false, glassLive: true);
        float reached = fade.Fallback;
        Assert.InRange(reached, 0.3f, 0.99f);

        // The first tick back has not jumped: it goes down from where it was, not from 1 or from 0
        fade.Update(now += Tick, focused: true, glassLive: true, animate: true);
        Assert.True(fade.HoldsFocus);
        Assert.True(fade.Running);
        Assert.InRange(fade.Fallback, reached - 0.3f, reached);

        // Back to the glass in no more than the part of the way it had left, and the glass was never switched off
        int offs = Run(fade, ref now, now + HexGlassFade.IN_SECONDS * reached + Tick, focused: true, glassLive: true);
        Assert.Equal(0, offs);
        Assert.Equal(0.0f, fade.Fallback);
        Assert.False(fade.Running);
    }

    [Fact]
    public void Focus_coming_back_puts_the_glass_on_at_once_and_fades_the_surfaces_once_it_is_live()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Run(fade, ref now, 1.0, focused: false, glassLive: true);
        Assert.False(fade.HoldsFocus);

        // The glass is asked for at once, the surfaces stay opaque until it's live under them
        Assert.True(fade.Update(now += Tick, focused: true, glassLive: false, animate: true));
        Assert.True(fade.HoldsFocus);
        Assert.Equal(1.0f, fade.Fallback);
        fade.Update(now += Tick, focused: true, glassLive: false, animate: true);
        Assert.Equal(1.0f, fade.Fallback);

        fade.Update(now += Tick, focused: true, glassLive: true, animate: true);
        Assert.True(fade.Running);
        Run(fade, ref now, now + HexGlassFade.IN_SECONDS + Tick, focused: true, glassLive: true);
        Assert.Equal(0.0f, fade.Fallback);
        Assert.False(fade.Running);
    }

    [Fact]
    public void Glass_that_never_comes_back_is_not_faded_in_later()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Run(fade, ref now, 1.0, focused: false, glassLive: true);
        Run(fade, ref now, now + HexGlassFade.WAIT_SECONDS + 0.1, focused: true, glassLive: false);
        Assert.Equal(0.0f, fade.Fallback);

        // Now it comes on for some other reason: no fade, it's simply on
        fade.Update(now += Tick, focused: true, glassLive: true, animate: true);
        Assert.False(fade.Running);
        Assert.Equal(0.0f, fade.Fallback);
    }

    [Fact]
    public void Without_motion_focus_cuts_the_glass_the_way_it_always_did()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Assert.True(fade.Update(now += Tick, focused: false, glassLive: true, animate: false));
        Assert.False(fade.HoldsFocus);
        Assert.False(fade.Running);
        Assert.Equal(0.0f, fade.Fallback);

        Assert.True(fade.Update(now += Tick, focused: true, glassLive: false, animate: false));
        Assert.True(fade.HoldsFocus);
        Assert.Equal(0.0f, fade.Fallback);
    }

    [Fact]
    public void Motion_going_off_in_the_middle_cuts_and_switches_the_glass_off_once()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Run(fade, ref now, now + HexGlassFade.OUT_SECONDS / 2, focused: false, glassLive: true);
        Assert.True(fade.HoldsFocus);

        // Minimised halfway: the caller says nothing animates, the glass goes at once
        int offs = Run(fade, ref now, now + 1.0, focused: false, glassLive: true, animate: false);
        Assert.Equal(1, offs);
        Assert.Equal(0.0f, fade.Fallback);
        Assert.False(fade.Running);
    }

    [Fact]
    public void Glass_already_off_for_another_reason_has_nothing_to_fade()
    {
        var fade = new HexGlassFade();
        double now = 0;
        Assert.True(fade.Update(now += Tick, focused: false, glassLive: false, animate: true));
        Assert.False(fade.HoldsFocus);
        Assert.False(fade.Running);
        Assert.Equal(0.0f, fade.Fallback);

        // And back with focus, nothing to fade in either
        fade.Update(now += Tick, focused: true, glassLive: false, animate: true);
        Assert.True(fade.HoldsFocus);
        Assert.Equal(0.0f, fade.Fallback);
    }

    [Theory]
    [InlineData(0.4f, 0.0f, 0.4f)]
    [InlineData(0.4f, 1.0f, 1.0f)]
    [InlineData(0.4f, 0.5f, 0.7f)]
    public void Solid_takes_an_alpha_from_its_own_to_opaque(float alpha, float fallback, float expected)
    {
        Assert.Equal(expected, HexGlassFade.Solid(alpha, fallback), 5);
    }

    [Fact]
    public void Surfaces_over_acrylic_are_fully_opaque_at_the_end_of_the_fade()
    {
        var window = new System.Numerics.Vector4(0.1f, 0.2f, 0.3f, 1.0f);
        Assert.Equal(window, HexFrame.BackdropClear(window, acrylicLook: true, fallback: 1.0f));
        Assert.Equal(1.0f, HexFrame.BackdropTint(window, dark: true, acrylicLook: true, sidebar: true, fallback: 1.0f).W);
        Assert.Equal(HexFrame.BackdropTint(window, dark: true, acrylicLook: true),
            HexFrame.BackdropTint(window, dark: true, acrylicLook: true, fallback: 0.0f));
        // Mica's tint is not the focus fade's
        Assert.Equal(0.72f, HexFrame.BackdropTint(window, dark: true, acrylicLook: false, fallback: 1.0f).W);
    }
}
