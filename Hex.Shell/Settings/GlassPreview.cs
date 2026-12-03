using System.Numerics;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Drawing;

namespace Hex.Shell;

/// <summary>The fixed pattern behind the material samples.</summary>
internal static class GlassPreview
{
    private static readonly Vector4[] Bands =
    [
        new(0.93f, 0.33f, 0.31f, 1.0f), new(0.98f, 0.69f, 0.23f, 1.0f), new(0.36f, 0.78f, 0.45f, 1.0f),
        new(0.25f, 0.62f, 0.95f, 1.0f), new(0.62f, 0.42f, 0.93f, 1.0f), new(0.95f, 0.45f, 0.72f, 1.0f)
    ];

    internal static void PaintPattern(UIDrawList list, UIRect area, float strength)
    {
        float width = area.Width / Bands.Length;
        for (int i = 0; i < Bands.Length; i++)
        {
            Vector4 colour = Vector4.Lerp(list.Skin.PanelColor with { W = 1 }, Bands[i], strength);
            var start = area.Min + new Vector2(i * width, 0);
            list.Rect(new UIRect(start, start + new Vector2(width, area.Height)), colour);
        }

        var stripe = new UIRect(area.Min + new Vector2(0, area.Height * 0.46f),
            area.Max - new Vector2(0, area.Height * 0.46f));
        list.Rect(stripe, new Vector4(1, 1, 1, 0.75f * strength));
    }
}
