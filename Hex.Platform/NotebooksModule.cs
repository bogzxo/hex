namespace Hex.Core.Modules;

public static class NotebooksModule
{
    public const string Id = "notebooks";

    public static HexModule Definition { get; } = new(Id, nativeLibrary: "Hex.Notebooks.Render", ownedFilePatterns:
        ["Hex.Notebooks.Render", "libSkiaSharp", "SkiaSharp", "Svg.Skia", "Svg.Custom", "Svg.SceneGraph", "CSharpMath", "ExCSS"]);
}
