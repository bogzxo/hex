namespace Hex.Core.Modules;

public static class LocalAiModule
{
    public const string Id = "local_ai";

    public static HexModule Definition { get; } = new(Id);
}
