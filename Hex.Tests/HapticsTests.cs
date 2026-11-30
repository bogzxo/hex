using System.Numerics;

using Hex.Shell;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Tests;

[CollectionDefinition("Haptic feedback", DisableParallelization = true)]
public sealed class HapticFeedbackCollection;

[Collection("Haptic feedback")]
public sealed class HapticsTests
{
    [Fact]
    public async Task Feedback_pulses_on_entry_to_a_drop_target_slider_detent_or_grip_limit()
    {
        var provider = new RecordingHaptics();
        var previousProvider = PlatformHaptics.Current;
        var previousPolicy = PlatformHaptics.Policy;
        var previousGesture = PlatformHaptics.GestureActive;
        bool dragging = true;
        try
        {
            PlatformHaptics.Current = provider;
            PlatformHaptics.Policy = HapticPolicy.All;
            PlatformHaptics.GestureActive = () => dragging;

            var overlay = new HexDropOverlay();
            var row = new UIRect(Vector2.Zero, new Vector2(100, 20));
            overlay.Show("Open files", "files", null, sessionId: 1);
            Assert.Empty(provider.Patterns);
            overlay.Show("Copy into src", "copy", row, "src", sessionId: 1);
            long generic = PlatformHaptics.PerformedCount(HapticPattern.Generic);
            await Task.Delay(60);
            overlay.Show("Copy into src", "copy", new UIRect(new Vector2(0, 20), new Vector2(100, 40)), "src", sessionId: 1);
            Assert.Equal(generic, PlatformHaptics.PerformedCount(HapticPattern.Generic));
            overlay.Show("Copy into src", "copy", row, "lib/src", sessionId: 1);
            await Task.Delay(60);
            overlay.Show("Open files", "files", null, sessionId: 1);
            overlay.Hide();
            overlay.Show("Copy into src", "copy", row, "src", sessionId: 1);
            Assert.Equal(2, provider.Patterns.Count);
            overlay.Hide(dropped: true);
            Assert.Equal(2, provider.Patterns.Count);
            overlay.Show("Copy into src", "copy", row, "src", sessionId: 2);
            Assert.Equal(3, provider.Patterns.Count);
            Assert.Equal(generic + 2, PlatformHaptics.PerformedCount(HapticPattern.Generic));

            PlatformHaptics.Policy = HapticPolicy.Snaps;
            overlay.Show("Open files", "files", null, "files");
            var slider = new Slider { Min = 0, Max = 2, Step = 1, Value = 0 };
            slider.OnScroll(1);
            await Task.Delay(60);
            slider.OnScroll(1);
            await Task.Delay(60);
            slider.OnScroll(1);
            Assert.Equal(2, slider.Value);
            Assert.Equal(new[] { HapticPattern.Generic, HapticPattern.Generic, HapticPattern.Generic,
                HapticPattern.LevelChange, HapticPattern.LevelChange }, provider.Patterns);

            var panel = new Panel { Size = new Vector2(140, 100), MinSize = new Vector2(100, 0) };
            panel.ArrangeTree(new UIRect(Vector2.Zero, panel.Size));
            var grip = new HexSplitter();
            grip.Place(panel, UIResize.Right, Vector2.Zero, 8, 100, Vector4.One);
            UIComponent handle = grip;
            handle.OnPointerDown(Vector2.Zero);
            handle.OnPointerDrag(new Vector2(-80, 0));
            Assert.Equal(HapticPattern.Alignment, provider.Patterns.Last());
            await Task.Delay(60);
            handle.OnPointerDrag(new Vector2(-100, 0));
            Assert.Equal(6, provider.Patterns.Count);
            handle.OnPointerDrag(Vector2.Zero);
            handle.OnPointerDrag(new Vector2(-80, 0));
            handle.OnPointerUp(new Vector2(-80, 0));
            Assert.Equal(7, provider.Patterns.Count);
            Assert.Equal(HapticPattern.Alignment, provider.Patterns.Last());

            dragging = false;
            slider.OnScroll(-1);
            Assert.Equal(7, provider.Patterns.Count);

            dragging = true;
            PlatformHaptics.Policy = HapticPolicy.Off;
            slider.OnScroll(-1);
            Assert.Equal(7, provider.Patterns.Count);
        }
        finally
        {
            PlatformHaptics.Current = previousProvider;
            PlatformHaptics.Policy = previousPolicy;
            PlatformHaptics.GestureActive = previousGesture;
        }
    }

    private sealed class RecordingHaptics : IPlatformHaptics
    {
        public List<HapticPattern> Patterns { get; } = [];
        public void Perform(HapticPattern pattern) => Patterns.Add(pattern);
    }
}
