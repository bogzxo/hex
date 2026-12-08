using System.Numerics;

using Hex.Core.Notebooks;

using Horizon.Graphics;

namespace Hex.Dawn;

/// <summary>A picture rendered, and how big it is in the layout's units, which is its pixels over the density it was rendered at.</summary>
internal readonly record struct GraphicPixels(ImagePixels Pixels, Vector2 Natural);

/// <summary>CPU vector &amp; math rendering service implemented by <c>Hex.Module.Graphics</c>.</summary>
internal interface IGraphicsService
{
    GraphicPixels Svg(string source, float density);
    GraphicPixels Math(string source, float density, bool prose = false, bool transparent = false, float width = 600, float zoom = 1);
    GraphicPixels MarkdownMath(string source, float density, float width = 600, float zoom = 1);
    NotebookHtmlMath? MathSvg(string tex, bool display);
}
