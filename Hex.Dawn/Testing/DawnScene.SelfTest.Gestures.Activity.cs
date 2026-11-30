#nullable enable

using System.Numerics;

using Horizon.Platform;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestActivityHaptics(HexPointerScript test)
    {
        var provider = new GestureTestHaptics();
        IPlatformHaptics? previousProvider = null;
        HapticPolicy previousPolicy = default;
        long baseline = 0;
        long genericBefore = 0;

        Vector2 SettingsGear()
        {
            Button gear = layout.Get<Button>("act_settings");
            return chrome.ToWorld(gear.Bounds.Center);
        }

        test.Run(() =>
        {
            CloseSettings();
            previousProvider = PlatformHaptics.Current;
            previousPolicy = PlatformHaptics.Policy;
            PlatformHaptics.Current = provider;
            PlatformHaptics.Policy = HapticPolicy.Snaps;
            baseline = PlatformHaptics.PerformedTotal;
        });
        test.Click(SettingsGear);
        test.Check("gestures: an activity-bar click is quiet under the snaps policy", () =>
            SettingsPage is not null && PlatformHaptics.PerformedTotal == baseline);
        test.Run(CloseSettings);
        test.Settle(0.15f);

        test.Run(() =>
        {
            PlatformHaptics.Policy = HapticPolicy.All;
            genericBefore = PlatformHaptics.PerformedCount(HapticPattern.Generic);
            baseline = PlatformHaptics.PerformedTotal;
        });
        test.Click(SettingsGear);
        test.Check("gestures: an activity-bar click under all gives one generic pulse", () =>
            SettingsPage is not null && PlatformHaptics.PerformedTotal == baseline + 1
            && PlatformHaptics.PerformedCount(HapticPattern.Generic) == genericBefore + 1);
        test.Run(() =>
        {
            PlatformHaptics.Current = previousProvider;
            PlatformHaptics.Policy = previousPolicy;
            CloseSettings();
        });
        test.Wait();
    }
}
