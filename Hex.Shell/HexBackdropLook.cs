using System.Numerics;

using Hex.Core;

namespace Hex.Shell;

/// <summary>A look's optional native tint and the window clear layered over it.</summary>
internal readonly record struct HexBackdropLook(Vector4 SystemTint, Vector4 ActiveTint, Vector4 InactiveTint, bool KeepWhenInactive)
{
    internal static HexBackdropLook? For(string family, HexSettings settings)
    {
        if (family != HexAeroColors.Theme)
            return null;

        Vector3 color = HexAeroColors.Find(settings.AeroColor).Color;
        float alpha = settings.AeroIntensity * 0.0092f;
        Vector3 frost = Vector3.Lerp(color, new Vector3(0.84f, 0.89f, 0.93f), 0.60f);
        return new(new(0.90f, 0.94f, 0.98f, 0.09f), new(color, alpha), new(frost, alpha * 0.55f),
            KeepWhenInactive: true);
    }

    internal Vector4 Clear(float inactive)
    {
        Vector4 tint = Vector4.Lerp(ActiveTint, InactiveTint, inactive);
        return new(tint.X * tint.W, tint.Y * tint.W, tint.Z * tint.W, tint.W);
    }
}
