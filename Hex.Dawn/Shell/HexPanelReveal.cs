namespace Hex.Dawn;

/// <summary>Who asked for the panel under the editor (its terminal, its problems, its output) to come up.</summary>
internal enum PanelAsker
{
    /// <summary>The person at it: a key, a click, a command of theirs, or what one of theirs went on to do.</summary>
    Person,

    /// <summary>An agent, through a tool of the MCP server, or what one of its calls went on to do (a task it ran ending).</summary>
    Agent
}

/// <summary>
/// Whether the panel under the editor comes up for what asked for it. It came up whenever anything ran a command: an
/// agent's hex_terminal_run, a task an agent ran ending in errors, and with it the panel was left open for the next time
/// Hex started. Now only the person brings it up. What an agent runs runs in a terminal behind the scenes, the panel left
/// shut or on the page it's on, the keyboard where it was; the robot of the status bar breathing while its call goes is
/// how it's seen that something is. A tool that drives the screen as a person would (a click, keys) is the person's.
/// <para>
/// Who is asking is said around a call's steps on the editor's thread (<see cref="AsAgent"/>), and carried on to what the
/// call left to finish later (<see cref="Keep(Action?)"/>), so nothing that shows the panel needs telling who called it.
/// </para>
/// </summary>
internal static class HexPanelReveal
{
    // How many agents' scopes the editor's thread is in, and how many of the person's inside those (an agent's click)
    [ThreadStatic] private static int agent;
    [ThreadStatic] private static int person;

    /// <summary>Who is asking now, on this thread.</summary>
    public static PanelAsker Current => agent > 0 && person == 0 ? PanelAsker.Agent : PanelAsker.Person;

    /// <summary>Whether what's asking now is an agent.</summary>
    public static bool Quiet => Current == PanelAsker.Agent;

    /// <summary>What an agent's call does for as long as the scope lasts is the agent's.</summary>
    public static Scope AsAgent()
    {
        agent++;
        return new Scope(Scope.AGENT);
    }

    /// <summary>What's done for as long as the scope lasts is the person's, inside an agent's call too (a show command it ran).</summary>
    public static Scope AsPerson()
    {
        person++;
        return new Scope(Scope.PERSON);
    }

    /// <summary>A scope of <see cref="AsAgent"/> or <see cref="AsPerson"/>, ended by its using. A default one ends nothing.</summary>
    public readonly struct Scope(int kind) : IDisposable
    {
        internal const int AGENT = 1, PERSON = 2;

        public void Dispose()
        {
            if (kind == AGENT)
                agent--;
            else if (kind == PERSON)
                person--;
        }
    }

    /// <summary>
    /// Whether the panel comes up for a page asked for. Always for the person; for an agent only the terminal, and only
    /// with agents_reveal_terminal on.
    /// </summary>
    public static bool Reveals(PanelAsker asker, bool console, bool agentsRevealTerminal) =>
        asker == PanelAsker.Person || (console && agentsRevealTerminal);

    /// <summary>The tools that drive the screen the way a person does, whatever they make happen is as if the person had.</summary>
    public static bool DrivesScreen(string tool) => tool is "hex_click" or "hex_key" or "hex_type" or "hex_drag" or "hex_scroll";

    /// <summary>
    /// Whether the panel is open at the start for a workspace: as it was left in it, shut when it never said. A panel
    /// left open by an agent's command was open in every workspace after.
    /// </summary>
    public static bool OpenAtStart(bool? kept) => kept ?? false;

    /// <summary>Something left to be done later (a task's end, work's) done as whoever asked for it now: an agent's stays quiet.</summary>
    public static Action? Keep(Action? action)
    {
        if (action is null || !Quiet)
            return action;
        return () =>
        {
            using Scope quiet = AsAgent();
            action();
        };
    }

    /// <inheritdoc cref="Keep(Action?)"/>
    public static Action<T>? Keep<T>(Action<T>? action)
    {
        if (action is null || !Quiet)
            return action;
        return value =>
        {
            using Scope quiet = AsAgent();
            action(value);
        };
    }

    /// <inheritdoc cref="Keep(Action?)"/>
    public static Action<T1, T2>? Keep<T1, T2>(Action<T1, T2>? action)
    {
        if (action is null || !Quiet)
            return action;
        return (first, second) =>
        {
            using Scope quiet = AsAgent();
            action(first, second);
        };
    }
}
