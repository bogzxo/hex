namespace Hex.Core;

/// <summary>How close an agent is to a limit, all clear, close to it (the system warned), or over it and refused.</summary>
internal enum HexAgentLimitState { Ok, Warning, Hit }

/// <summary>
/// Where an agent stands against one of its system's limits, as its extension said it. <paramref name="Kind"/> is the
/// limit in the system's own words (five_hour, seven_day, usage, rate), <paramref name="Used"/> how much of it is gone
/// as a share from 0 to 1 (negative when it wasn't said), <paramref name="Resets"/> when it starts again, and
/// <paramref name="Message"/> what the system said about it, if anything.
/// </summary>
internal sealed record HexAgentLimit(string Kind, HexAgentLimitState State, double Used, DateTimeOffset? Resets, string? Message)
{
    private static long said;

    /// <summary>
    /// How much of it is gone as the bars show it: all of it once the system refused, whatever share it said (Claude Code
    /// leaves the share out of a refusal, or says the last it had, and the bar sat short of full with nothing left).
    /// </summary>
    public double Used { get; init; } = State == HexAgentLimitState.Hit ? Math.Max(Used, 1.0) : Used;

    /// <summary>The order it was said in, across every chat, so the account's latest word on a limit is the one shown.</summary>
    public long Said { get; } = Interlocked.Increment(ref said);

    /// <summary>The state from the words the systems use for it, allowed, allowed_warning, warning, rejected, hit.</summary>
    public static HexAgentLimitState StateOf(string? said) => said?.ToLowerInvariant() switch
    {
        "rejected" or "hit" or "exceeded" or "blocked" => HexAgentLimitState.Hit,
        "allowed_warning" or "warning" or "near" => HexAgentLimitState.Warning,
        _ => HexAgentLimitState.Ok
    };
}
