using System.Numerics;

using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Photos;

/// <summary>
/// The room its children have, the stage under the title bar the picture's on: painted in <see cref="Color"/> (the stage
/// setting's dark or black), or nothing at all for the window's own material through it.
/// </summary>
internal sealed class PhotoRoom : UIComponent
{
    /// <summary>What's under the picture, see-through for none.</summary>
    public Vector4 Color { get; set; }

    protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

    protected override void Paint(UIDrawList list)
    {
        if (Color.W > 0.0f)
            list.Rect(Bounds, Color);
    }
}
