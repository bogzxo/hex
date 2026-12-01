namespace Hex.Core.Modules;

public static class DesignerModule
{
    public const string Id = "designer";

    public static HexModule Definition { get; } = new(Id);
}
