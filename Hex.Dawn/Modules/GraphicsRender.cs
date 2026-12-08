using Hex.Core.Modules;
using Hex.Core.Notebooks;

namespace Hex.Dawn;

/// <summary>
/// Thin facade over <see cref="DawnModuleRegistry.Graphics"/> so callers inside <c>Hex.Dawn</c> and tests
/// keep zero compile-time dependency on <c>Hex.Module.Graphics</c> or <c>Hex.Notebooks.Render</c>.
/// </summary>
internal static class GraphicsRender
{
    /// <summary>
    /// The fewest and the most pixels a unit of the layout is rendered at. A picture is rendered at the density it's
    /// shown at, a pixel of it to a pixel of the screen.
    /// </summary>
    public const float LeastDensity = 1, MostDensity = 4;

    public const int MaxSource = 4_000_000;

    public static bool Enabled => HexModules.IsEnabled(HexModuleId.Graphics) && DawnModuleRegistry.Graphics is not null;

    private static IGraphicsService RequireService()
    {
        if (!HexModules.IsEnabled(HexModuleId.Graphics))
            throw new InvalidOperationException("Graphics module is off.");
        return DawnModuleRegistry.Graphics ?? throw new InvalidOperationException("Graphics rendering module is not installed.");
    }

    public static GraphicPixels Svg(string source, float density) =>
        RequireService().Svg(source, density);

    public static GraphicPixels Math(string source, float density, bool prose = false, bool transparent = false, float width = 600, float zoom = 1) =>
        RequireService().Math(source, density, prose, transparent, width, zoom);

    internal static GraphicPixels MarkdownMath(string source, float density, float width = 600, float zoom = 1) =>
        RequireService().MarkdownMath(source, density, width, zoom);

    public static NotebookHtmlMath? MathSvg(string tex, bool display) =>
        Enabled ? DawnModuleRegistry.Graphics?.MathSvg(tex, display) : null;

    internal static string Undelimit(string source)
    {
        string text = source.Trim();
        foreach (var (open, close) in new[] { ("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$") })
        {
            if (text.Length >= open.Length + close.Length && text.StartsWith(open, StringComparison.Ordinal) && text.EndsWith(close, StringComparison.Ordinal))
                return text[open.Length..^close.Length].Trim();
        }
        return text;
    }
}
