using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    /// <summary>Full-module Time Machine cosmic backdrop holding Tab focus, Escape dismissal, and arrow/wheel scrubbing.</summary>
    private sealed class TimeMachineOverlay : Panel
    {
        private static readonly Vector4 CosmicBackdrop = new(0.02f, 0.025f, 0.055f, 0.90f);
        private static readonly Vector4 VioletNebula = new(0.45f, 0.22f, 0.85f, 0.24f);
        private static readonly Vector4 CyanNebula = new(0.10f, 0.68f, 0.88f, 0.20f);
        private static readonly (float X, float Y, float Size, float Alpha)[] CosmicStars = BuildCosmicStars();

        private static (float X, float Y, float Size, float Alpha)[] BuildCosmicStars()
        {
            var stars = new (float X, float Y, float Size, float Alpha)[28];
            uint state = 0x5A17_C05Eu;
            for (int i = 0; i < stars.Length; i++)
            {
                state = state * 1664525u + 1013904223u;
                float x = 0.04f + ((state >> 8) & 0xFFFF) / 65535.0f * 0.86f;
                state = state * 1664525u + 1013904223u;
                float y = 0.06f + ((state >> 8) & 0xFFFF) / 65535.0f * 0.88f;
                state = state * 1664525u + 1013904223u;
                float size = 1.6f + ((state >> 16) & 0xFF) / 255.0f * 1.9f;
                float alpha = 0.28f + ((state >> 24) & 0xFF) / 255.0f * 0.56f;
                stars[i] = (x, y, size, alpha);
            }
            return stars;
        }

        public Action? OnClose { get; set; }
        public Action<int>? OnStep { get; set; }
        public Action<int>? OnJump { get; set; }
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing;
        protected override bool Focusable => !Closing;
        protected override bool HoldsTab => !Closing;
        protected override bool TakesRawKeys => !Closing;

        protected override void Paint(UIDrawList list)
        {
            if (Bounds.IsEmpty)
                return;

            list.PushClip(Bounds);

            // Deep cosmic indigo backdrop.
            list.Rect(Bounds, CosmicBackdrop);

            // Three soft radial nebula blooms (violet, cyan, and the active skin's accent).
            float w = Bounds.Width;
            float h = Bounds.Height;
            float r1 = MathF.Min(w, h) * 0.24f;
            float r2 = MathF.Min(w, h) * 0.20f;
            float r3 = MathF.Min(w, h) * 0.18f;

            var violetCenter = new Vector2(Bounds.Min.X + w * 0.24f, Bounds.Min.Y + h * 0.72f);
            var cyanCenter = new Vector2(Bounds.Min.X + w * 0.72f, Bounds.Min.Y + h * 0.28f);
            var accentCenter = new Vector2(Bounds.Min.X + w * 0.48f, Bounds.Min.Y + h * 0.82f);

            list.Shadow(UIRect.FromCenter(violetCenter, new Vector2(r1 * 2.0f)), r1, 140.0f, VioletNebula);
            list.Shadow(UIRect.FromCenter(cyanCenter, new Vector2(r2 * 2.0f)), r2, 140.0f, CyanNebula);
            list.Shadow(UIRect.FromCenter(accentCenter, new Vector2(r3 * 2.0f)), r3, 130.0f, list.Skin.AccentColor with { W = 0.20f });

            // 28 deterministic crisp starlight dots (zero per-frame allocations).
            for (int i = 0; i < CosmicStars.Length; i++)
            {
                var (nx, ny, size, starAlpha) = CosmicStars[i];
                float sx = Bounds.Min.X + nx * w;
                float sy = Bounds.Min.Y + ny * h;
                float half = size * 0.5f;
                list.RoundRect(
                    new UIRect(new Vector2(sx - half, sy - half), new Vector2(sx + half, sy + half)),
                    half,
                    new Vector4(0.92f, 0.95f, 1.0f, starAlpha));
            }

            list.PopClip();
        }

        protected override bool OnEscape()
        {
            OnClose?.Invoke();
            return true;
        }

        protected override void OnKeyDown(in UIKeyPress press)
        {
            switch (press.Key)
            {
                case Key.Escape:
                    OnClose?.Invoke();
                    break;
                case Key.Up:
                    OnStep?.Invoke(-1);
                    break;
                case Key.Down:
                    OnStep?.Invoke(1);
                    break;
                case Key.PageUp:
                    OnStep?.Invoke(-5);
                    break;
                case Key.PageDown:
                    OnStep?.Invoke(5);
                    break;
                case Key.Home:
                    OnJump?.Invoke(0);
                    break;
                case Key.End:
                    OnJump?.Invoke(-1);
                    break;
            }
        }

        protected override bool OnScroll(float delta)
        {
            if (MathF.Abs(delta) < 0.01f)
                return true;

            OnStep?.Invoke(delta > 0.0f ? -1 : 1);
            return true;
        }
    }
}
