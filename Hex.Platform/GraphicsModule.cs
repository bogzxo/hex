namespace Hex.Core.Modules;

public static class GraphicsModule
{
    public const string Id = "graphics";

    public static HexModule Definition { get; } = new(Id, nativeLibrary: "Hex.Notebooks.Render", ownedFilePatterns:
        ["Hex.Notebooks.Render", "libSkiaSharp", "SkiaSharp", "Svg.Skia", "Svg.Custom", "Svg.SceneGraph", "CSharpMath", "ExCSS"]);
}
