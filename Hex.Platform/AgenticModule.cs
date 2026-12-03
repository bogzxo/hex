namespace Hex.Core.Modules;

public static class AgenticModule
{
    public const string Id = "agentic";

    public static HexModule Definition { get; } = new(Id);
}
