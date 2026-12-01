namespace Hex.Core.Modules;

public static class LinkModule
{
    public const string Id = "link";

    public static HexModule Definition { get; } = new(Id);
}
