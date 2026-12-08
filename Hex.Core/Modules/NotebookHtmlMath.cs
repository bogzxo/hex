namespace Hex.Core.Notebooks;

/// <summary>A formula drawn as SVG for an export, its size in CSS pixels and how far its baseline is from its bottom.</summary>
internal sealed record NotebookHtmlMath(string Svg, float Width, float Height, float Descent);
