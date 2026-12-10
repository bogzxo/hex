using Hex.Core;
using Hex.Dawn;

using Horizon.UI.Components;

namespace Hex.Tests;

[Trait("Category", "Integration")]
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

    [Fact]
    public void A_shell_that_reports_integration_keeps_the_interactive_task_path()
    {
        var screen = new TerminalScreen(80, 24);
        Assert.Equal(TaskTerminalLaunch.Route.Wait, TaskTerminalLaunch.Choose(screen, deadlineReached: false));
        Assert.Equal(TaskTerminalLaunch.Route.Process, TaskTerminalLaunch.Choose(screen, deadlineReached: true));

        screen.Feed("\u001b]133;A\u0007$ \u001b]133;B\u0007");
        Assert.Equal(TaskTerminalLaunch.Route.Interactive, TaskTerminalLaunch.Choose(screen, deadlineReached: false));
        Assert.Equal(TaskTerminalLaunch.Route.Interactive, TaskTerminalLaunch.Choose(screen, deadlineReached: true));
    }

    [Theory]
    [InlineData(0)]
    [InlineData(7)]
    public async Task A_one_shot_task_reports_its_exit_and_releases_the_hold_with_its_tab_open(int exitCode)
    {
        bool windows = OperatingSystem.IsWindows();
        var profile = windows ? new TerminalProfile("cmd", "cmd.exe") : new TerminalProfile("sh", "/bin/sh");
        string command = windows
            ? $"echo %HEX_TASK_FIXTURE% & ping -n 2 127.0.0.1 > nul & exit /b {exitCode}"
            : $"printf '%s\\n' \"$HEX_TASK_FIXTURE\"; sleep 1; exit {exitCode}";
        var clock = new ManualClock();
        int taken = 0, released = 0;
        var activity = new WorkActivity(clock, _ =>
        {
            taken++;
            return new Lease(() => released++);
        });
        using var source = activity.Track();
        using var view = new TerminalView();
        view.StartTaskProcess(TaskTerminalLaunch.Command(profile, command), Path.GetTempPath(),
            new Dictionary<string, string> { ["HEX_TASK_FIXTURE"] = "p6-task-output" });
        var process = view.Process!;
        var ended = new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
        process.Exited += code => ended.TrySetResult(code);

        Assert.True(source.SamplingDue());
        source.Update(task: TaskTerminalLaunch.IsRunning(view, TaskTerminalLaunch.ProcessExit));
        Assert.Equal(1, taken);
        Assert.Equal(exitCode, await ended.Task.WaitAsync(TimeSpan.FromSeconds(10)));
        Assert.Equal(exitCode, process.ExitCode);
        Assert.False(TaskTerminalLaunch.IsRunning(view, TaskTerminalLaunch.ProcessExit));

        // Exercise the same once-a-second sampler with the view still attached.
        clock.Advance(1000);
        Assert.True(source.SamplingDue());
        source.Update(task: TaskTerminalLaunch.IsRunning(view, TaskTerminalLaunch.ProcessExit));
        Assert.Equal(0, released);
        clock.Advance(1000);
        Assert.True(source.SamplingDue());
        source.Update(task: TaskTerminalLaunch.IsRunning(view, TaskTerminalLaunch.ProcessExit));
        Assert.Equal(1, released);
        Assert.Same(process, view.Process);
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
