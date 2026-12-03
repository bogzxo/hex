namespace Hex.Dawn;

/// <summary>
/// How a side column being dragged is laid out beside the other. The other side keeps the width it had as the drag began
/// and stays against its edge of the window, the middle alone gives or takes the room, and the dragged one stops where
/// the middle would go under its least. Both of Dawn's sides and both of Agentic's columns had the room shared out
/// between the two afresh every tick from the dragged one's new width, so the side that wasn't dragged changed width and
/// slid about under the drag.
/// </summary>
internal static class HexSideColumns
{
    /// <summary>
    /// The width a side being dragged is laid at: what the drag says, between its least and its most, no wider than
    /// leaves the middle its least out of <paramref name="room"/> (what there is for this side and the middle, the other
    /// side as it was taken off), on whole device pixels.
    /// </summary>
    public static float Dragged(float drag, float least, float most, float room, float middleLeast, float pixelsPerUnit)
    {
        float widest = MathF.Max(least, MathF.Min(most, room - middleLeast));
        return Math.Clamp(Snap(Math.Clamp(drag, least, widest), pixelsPerUnit), least, widest);
    }

    /// <summary>A width on whole device pixels at this many pixels a unit (1.5 at 150%), down rather than up.</summary>
    public static float Snap(float width, float pixelsPerUnit) =>
        pixelsPerUnit > 0.0f && float.IsFinite(pixelsPerUnit)
            ? MathF.Floor(width * pixelsPerUnit + 0.001f) / pixelsPerUnit
            : MathF.Floor(width);
}
