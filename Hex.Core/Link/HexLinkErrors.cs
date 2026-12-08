using System.Text.Json.Nodes;

namespace Hex.Core;

/// <summary>
/// What a link answers with when a request went wrong, JSON-RPC's own codes and the link's. A handler throws a
/// <see cref="HexLinkException"/> with one of these and the asker gets the same one thrown back out of its Ask.
/// </summary>
internal static class HexLinkErrors
{
    // JSON-RPC's own
    public const int PARSE_ERROR = McpProtocol.PARSE_ERROR, INVALID_REQUEST = McpProtocol.INVALID_REQUEST, METHOD_NOT_FOUND = McpProtocol.METHOD_NOT_FOUND,
        INVALID_PARAMS = McpProtocol.INVALID_PARAMS, INTERNAL_ERROR = McpProtocol.INTERNAL_ERROR;

    // The link's: a right the device hasn't got (data.needs says which), a file that moved on since it was read
    // (data.hash says what it is now), something that isn't there, something too big to send, and a link asking faster
    // than it may, which is told to wait rather than cut off
    public const int NOT_ALLOWED = -32001, CONFLICT = -32002, NOT_FOUND = -32003, TOO_BIG = -32004, BUSY = -32005;

    // A prediction this machine's model couldn't make, or doesn't share (data.status says how, in a word)
    public const int PREDICTION_FAILED = -32006;

    // A chat completion this machine's model couldn't make, or doesn't serve (data.status says how, in a word)
    public const int AI_FAILED = -32008;

    // The authority paused shared editing for a file it holds. Peers can still edit their local file.
    public const int DOCUMENT_HELD = -32007;

    // What a link's own end says when the link went before an answer came, never on the wire
    public const int CLOSED = -32099, TIMED_OUT = -32098;
}

/// <summary>
/// A request over a link that went wrong, thrown by a handler to answer with it and thrown out of
/// <see cref="HexLinkSession.Ask"/> on the other side with what was said. <see cref="Detail"/> is the error's data,
/// what right it needed or the hash a file has now.
/// </summary>
internal sealed class HexLinkException(int code, string message, JsonNode? detail = null) : Exception(message)
{
    public int Code { get; } = code;

    public JsonNode? Detail { get; } = detail;

    /// <summary>A right the asker hasn't got, which its data names so the other side can say what's missing.</summary>
    public static HexLinkException NotAllowed(string needs, string? why = null) =>
        new(HexLinkErrors.NOT_ALLOWED, why ?? $"This device may not do that here, it needs \"{HexLinkData.Readable(needs)}\".", new JsonObject { ["needs"] = needs });

    public static HexLinkException Invalid(string why) => new(HexLinkErrors.INVALID_PARAMS, why);

    public static HexLinkException NotFound(string why) => new(HexLinkErrors.NOT_FOUND, why);
}
