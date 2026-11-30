using Hex.Core;
using Hex.Dawn;

namespace Hex.Tests;

public sealed class MacSystemTests
{
    [Theory]
    [InlineData(true, false, false)]
    [InlineData(false, true, false)]
    [InlineData(false, false, true)]
    public void Keeps_one_hold_while_working_and_releases_it_within_five_seconds(bool agent, bool task, bool job)
    {
        var clock = new ManualClock();
        int taken = 0, released = 0;
        var activity = new WorkActivity(clock, reason =>
        {
            Assert.Contains("Hex", reason, StringComparison.Ordinal);
            taken++;
            return new Lease(() => released++);
        });

        using var source = activity.Track();
        Assert.True(source.SamplingDue());
        Assert.False(source.SamplingDue());
        source.Update();
        Assert.Equal(0, taken);
        clock.Advance(1000);
        Assert.True(source.SamplingDue());
        source.Update(agent, task, job);
        source.Update(true, true, true);
        Assert.Equal(1, taken);
        source.Update(foregroundJob: true);
        clock.Advance(5000);
        source.Update(foregroundJob: true);
        Assert.Equal(0, released);
        source.Update();
        clock.Advance(999);
        source.Update();
        Assert.Equal(0, released);
        clock.Advance(1);
        source.Update();
        Assert.Equal(1, released);
        source.Update();
        Assert.Equal(1, released);
    }

    [Fact]
    public void New_work_cancels_release_and_scene_disposal_ends_the_hold()
    {
        var clock = new ManualClock();
        int taken = 0, released = 0;
        var activity = new WorkActivity(clock, _ =>
        {
            taken++;
            return new Lease(() => released++);
        });

        using var source = activity.Track();
        source.Update(agent: true);
        source.Update();
        clock.Advance(500);
        source.Update(task: true);
        clock.Advance(1500);
        source.Update();
        Assert.Equal(1, taken);
        Assert.Equal(0, released);
        source.Dispose();
        source.Dispose();
        Assert.Equal(1, released);
    }

    [Fact]
    public void Dawn_and_Dusk_foreground_jobs_share_one_hold_until_both_finish()
    {
        var clock = new ManualClock();
        int taken = 0, released = 0;
        var activity = new WorkActivity(clock, _ =>
        {
            taken++;
            return new Lease(() => released++);
        });
        using var dawn = activity.Track();
        using var dusk = activity.Track();

        dawn.Update(foregroundJob: true);
        dusk.Update(foregroundJob: true);
        Assert.Equal(1, taken);
        dawn.Update();
        clock.Advance(5000);
        dusk.Update(foregroundJob: true);
        Assert.Equal(0, released);
        dusk.Update();
        clock.Advance(1000);
        dawn.Update();
        Assert.Equal(1, released);
    }

    [Theory]
    [InlineData("contract.pdf", true)]
    [InlineData("image.png", false)]
    [InlineData("notes.md", false)]
    [InlineData("layout.hor", false)]
    [InlineData("sound.wav", false)]
    [InlineData("typeface.ttf", false)]
    public void Only_files_without_an_in_app_preview_use_system_quick_look(string name, bool expected)
    {
        Assert.Equal(expected, DawnScene.UsesSystemQuickLook(DawnScene.ClassifyQuickLook(name)));
    }

    private sealed class ManualClock : TimeProvider
    {
        private long timestamp;
        public override long TimestampFrequency => 1000;
        public override long GetTimestamp() => timestamp;
        internal void Advance(long milliseconds) => timestamp += milliseconds;
    }

    private sealed class Lease(Action release) : IDisposable
    {
        public void Dispose() => release();
    }
}
