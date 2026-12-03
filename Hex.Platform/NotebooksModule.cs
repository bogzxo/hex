namespace Hex.Core.Modules;

public static class NotebooksModule
{
    public const string Id = "notebooks";

    public static HexModule Definition { get; } = new(Id, requires: [GraphicsModule.Id]);
}
