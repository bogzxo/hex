using System.Diagnostics;

using Hex.Core;
using Hex.Core.Modules;

namespace Hex.Tests;

public sealed class HexSettingsFollowerTests
{
    [Fact]
    public void Reload_reports_only_changed_effective_values_and_keeps_the_previous_snapshot()
    {
        var initial = new HexSettings(null);
        var saved = new HexSettings(null);
        using var follower = new HexSettingsFollower("unused.hor", initial, _ => saved,
            [SettingProbe.For(PhotosModule.Fit), SettingProbe.For(PhotosModule.Smooth)]);
        var changes = new List<SettingsChange>();
        follower.Changed += changes.Add;

        saved.Set(PhotosModule.Fit, "fill");
        Assert.True(follower.Reload());
        SettingsChange change = Assert.Single(changes);
        Assert.Equal([PhotosModule.Fit.Key], change.Keys);
        Assert.Equal("fit", change.Previous.Get(PhotosModule.Fit));
        Assert.Equal("fill", change.Current.Get(PhotosModule.Fit));
        Assert.False(follower.Reload());

        saved.Set(PhotosModule.Smooth, false);
        Assert.True(follower.Reload());
        Assert.Equal([PhotosModule.Smooth.Key], changes[1].Keys);
        Assert.True(changes[1].Previous.Get(PhotosModule.Smooth));
    }

    [Fact]
    public async Task A_file_burst_is_applied_once_from_tick_after_it_settles()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-settings-follower-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string path = Path.Combine(folder, "settings.hor");
            File.WriteAllText(path, "fit");
            HexSettings Load(string file)
            {
                var settings = new HexSettings(null);
                settings.Set(PhotosModule.Fit, File.ReadAllText(file));
                return settings;
            }

            using var follower = new HexSettingsFollower(path, Load(path), Load, [SettingProbe.For(PhotosModule.Fit)]);
            var changes = new List<SettingsChange>();
            int caller = 0;
            follower.Changed += change =>
            {
                Assert.Equal(caller, Environment.CurrentManagedThreadId);
                changes.Add(change);
            };
            Assert.Null(follower.Start());

            File.WriteAllText(path, "fill");
            File.WriteAllText(path, "actual");
            long start = Stopwatch.GetTimestamp();
            while (changes.Count == 0 && Stopwatch.GetElapsedTime(start) < TimeSpan.FromSeconds(4))
            {
                await Task.Delay(25);
                caller = Environment.CurrentManagedThreadId;
                follower.Tick();
            }

            SettingsChange applied = Assert.Single(changes);
            Assert.Equal("actual", applied.Current.Get(PhotosModule.Fit));
            Assert.True(Stopwatch.GetElapsedTime(start) >= TimeSpan.FromMilliseconds(180));
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }
}
