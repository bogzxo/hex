namespace Hex.Shell;

/// <summary>
/// How the window's Acrylic goes when the window loses focus and comes back when it gets it again. Hex switches the live
/// glass off while the window is unfocused, to save what it costs; it was cut in one frame. Now the see-through surfaces
/// over the glass are faded to the opaque look an unfocused window has first (<see cref="Fallback"/> going 0 to 1), and only
/// once they're opaque is the glass switched off (<see cref="HoldsFocus"/> going false, which is what the appearance is
/// resolved with). On focus the glass is on at once, and once it's live the surfaces fade back to see-through. A fade turned
/// round halfway goes on from where it got to. Without motion, minimised or hidden, it's the cut it always was.
/// <para>Nothing is made as it runs, and with no fade running an update is a few comparisons.</para>
/// </summary>
internal sealed class HexGlassFade
{
    /// <summary>How long the surfaces take to go opaque as focus goes, in seconds.</summary>
    public const double OUT_SECONDS = 0.22;

    /// <summary>How long they take to go see-through again as focus comes back, in seconds.</summary>
    public const double IN_SECONDS = 0.16;

    // The longest the fade back in waits for the glass to be live again after focus came back, past that the glass isn't
    // coming (it went off for another reason meanwhile) and a later one coming on isn't the focus's to fade
    internal const double WAIT_SECONDS = 0.5;

    private float from, to;
    private double start, length, waitingSince;
    private bool running;

    /// <summary>How opaque the surfaces over the glass are, 0 their own see-through tints, 1 the look of the unfocused window.</summary>
    public float Fallback { get; private set; }

    /// <summary>Whether the appearance is resolved as focused: the window has focus, or the surfaces are still fading out over the live glass.</summary>
    public bool HoldsFocus { get; private set; } = true;

    /// <summary>Whether a fade is going, the window has frames drawn for it while it is.</summary>
    public bool Running => running;

    /// <summary>
    /// Every tick. Says whether <see cref="Fallback"/> or <see cref="HoldsFocus"/> changed.
    /// </summary>
    /// <param name="now">The time in seconds, any clock that only goes on.</param>
    /// <param name="focused">Whether the window has focus.</param>
    /// <param name="glassLive">Whether the Acrylic is on and live under the window now.</param>
    /// <param name="animate">Whether things move (the motion isn't reduced) and the window can be seen (not minimised or hidden).</param>
    /// <param name="keepGlassWhenInactive">Use the focus clock for tints while leaving live glass under them.</param>
    public bool Update(double now, bool focused, bool glassLive, bool animate, bool keepGlassWhenInactive = false)
    {
        bool held = HoldsFocus;
        float was = Fallback;
        if (keepGlassWhenInactive)
        {
            HoldsFocus = focused;
            float target = focused ? 0.0f : 1.0f;
            if (!animate || Fallback == target)
            {
                running = false;
                Fallback = target;
            }
            else
            {
                if (!running || to != target)
                    Start(now, target, focused ? IN_SECONDS : OUT_SECONDS);
                Advance(now);
            }
            return HoldsFocus != held || Fallback != was;
        }

        if (!animate)
        {
            // The cut, as it was
            running = false;
            Fallback = 0.0f;
            HoldsFocus = focused;
        }
        else if (focused)
        {
            HoldsFocus = true;
            if (Fallback > 0.0f)
            {
                if (glassLive)
                {
                    if (!running || to != 0.0f)
                        Start(now, 0.0f, IN_SECONDS);
                }
                else if (running)
                {
                    // The glass went off for another reason in the middle of it, there's nothing left to fade over
                    running = false;
                    Fallback = 0.0f;
                }
                else if (!held)
                {
                    waitingSince = now;
                }
                else if (now - waitingSince > WAIT_SECONDS)
                {
                    Fallback = 0.0f;
                }
            }
        }
        else if (HoldsFocus)
        {
            if (glassLive)
            {
                if (!running || to != 1.0f)
                    Start(now, 1.0f, OUT_SECONDS);
            }
            else
            {
                // No glass on to fade off, it's off for another reason already
                running = false;
                Fallback = 0.0f;
                HoldsFocus = false;
            }
        }

        if (running)
            Advance(now);
        return HoldsFocus != held || Fallback != was;
    }

    // A fade from where it is now to an end, as long as the whole of one would take for the part of the way it has left
    private void Start(double now, float target, double seconds)
    {
        from = Fallback;
        to = target;
        start = now;
        length = seconds * MathF.Abs(target - Fallback);
        running = true;
    }

    private void Advance(double now)
    {
        double t = length > 0.0 ? Math.Clamp((now - start) / length, 0.0, 1.0) : 1.0;
        if (t < 1.0)
        {
            Fallback = from + (to - from) * EaseOut((float)t);
            return;
        }

        Fallback = to;
        running = false;

        // Opaque all over, now the glass under it can go, the once
        if (to == 1.0f)
            HoldsFocus = false;
    }

    /// <summary>
    /// The look changed under a fade (a theme, light or dark, the material): what it was going to is where it is now, a
    /// fade out ended with the glass off, a fade in or a wait for the glass ended with the surfaces see-through. A fade
    /// carried across a change was easing between the old look's colours, and a wait at opaque stayed opaque.
    /// </summary>
    public void Settle()
    {
        if (running)
        {
            running = false;
            Fallback = to;
            if (to == 1.0f)
                HoldsFocus = false;
            return;
        }

        // Waiting at opaque for the glass to come back with the window focused
        if (HoldsFocus && Fallback > 0.0f)
            Fallback = 0.0f;
    }

    internal static float EaseOut(float t)
    {
        float rest = 1.0f - t;
        return 1.0f - rest * rest * rest;
    }

    /// <summary>An alpha of a surface over the glass as opaque as the fallback says, its own at 0, 1 at 1.</summary>
    public static float Solid(float alpha, float fallback) => alpha * (1.0f - fallback) + fallback;
}
