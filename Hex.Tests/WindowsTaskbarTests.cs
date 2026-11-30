using Hex.Dawn;

using Horizon.Platform;

namespace Hex.Tests;

public class WindowsTaskbarTests
{
    [Theory]
    [InlineData(false, null, 0, false, AttentionProgress.None, 0)]
    [InlineData(true, null, 0, false, AttentionProgress.Indeterminate, 0)]
    [InlineData(true, 0.35, 0, false, AttentionProgress.Normal, 0.35)]
    [InlineData(true, 1.5, 0, false, AttentionProgress.Normal, 1)]
    [InlineData(true, 0.35, 1, false, AttentionProgress.Paused, 1)]
    [InlineData(true, 0.35, 1, true, AttentionProgress.Error, 1)]
    public void Taskbar_state_prioritizes_failures_and_approvals(
        bool running, double? fraction, int approvals, bool failure, AttentionProgress expected, double expectedFraction)
    {
        Assert.Equal((expected, expectedFraction), WindowsTaskbar.Progress(running, fraction, approvals, failure));
    }

    [Fact]
    public void Jump_list_contains_current_workspace_recent_workspaces_and_tasks()
    {
        string current = Path.Combine("work", "my workspace.hex-workspace");
        string previous = Path.Combine("work", "previous");
        string[] recent = [previous, current.ToUpperInvariant(), Path.Combine("work", "missing")];
        var items = WindowsTaskbar.LaunchItems(current, recent, "Workspaces", "New Window", "New Scratchpad", "Open Dusk",
            path => !path.EndsWith("missing", StringComparison.Ordinal));
        Assert.Collection(items,
            item => Assert.Equal(new PlatformLaunchItem("my workspace", $"\"{current}\"", "Workspaces"), item),
            item => Assert.Equal(new PlatformLaunchItem("previous", $"\"{previous}\"", "Workspaces"), item),
            item => Assert.Equal(new PlatformLaunchItem("New Window", "--window --fresh"), item),
            item => Assert.Equal(new PlatformLaunchItem("New Scratchpad", "--window --fresh --new-scratchpad"), item),
            item => Assert.Equal(new PlatformLaunchItem("Open Dusk", "--dusk"), item));
    }

    [Fact]
    public void Jump_list_quotes_the_trailing_backslash_on_a_drive_root()
    {
        var items = WindowsTaskbar.LaunchItems(@"C:\", [], "Workspaces", "New Window", "New Scratchpad", "Open Dusk", _ => true);
        Assert.Equal("\"C:\\\\\"", items[0].Arguments);
    }

    [Fact]
    public void Workspace_history_moves_a_visit_to_the_top_and_limits_size()
    {
        List<string> history = ["one", "two", "three", "four", "five", "six"];
        Assert.True(WindowsTaskbar.Remember(history, "THREE"));
        Assert.Equal(new[] { "THREE", "one", "two", "four", "five", "six" }, history);
        Assert.False(WindowsTaskbar.Remember(history, "three"));
        Assert.True(WindowsTaskbar.Remember(history, "new"));
        Assert.Equal(new[] { "new", "THREE", "one", "two", "four", "five" }, history);
    }

    [Theory]
    [InlineData(true, false, true, true)]
    [InlineData(true, true, true, false)]
    [InlineData(false, false, true, false)]
    [InlineData(true, false, false, false)]
    public void Completion_notification_requires_a_provider_an_inactive_window_and_the_setting(
        bool supported, bool focused, bool enabled, bool expected)
    {
        Assert.Equal(expected, FinishedNotifications.ShouldPost(supported, focused, enabled));
    }

    [Fact]
    public void Completion_notification_groups_by_workspace()
    {
        Assert.Equal("hex", FinishedNotifications.Group(null));
        Assert.Equal("workspace:repo", FinishedNotifications.Group("repo"));
        Assert.NotEqual(FinishedNotifications.Group("repo"), FinishedNotifications.Group("other"));
    }
}
