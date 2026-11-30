using Hex.Core;
using Hex.Dawn;

using Horizon.Platform;

namespace Hex.Tests;

public sealed class MacNotifyTests
{
    [Theory]
    [InlineData(0, "Hex Task Finished", "")]
    [InlineData(2, "Hex Task Failed", "Task exited with code 2")]
    public void Inactive_workspace_posts_task_and_build_results(int code, string title, string message)
    {
        var transport = new FakeNotifications();
        for (int i = 0; i < 2; i++)
        {
            if (FinishedNotifications.ShouldPost(transport.IsSupported, focused: false, enabled: true))
                FinishedNotifications.PostTask(transport, code, "/work/project", "Project", message);
        }

        Assert.Equal(2, transport.Posted.Count);
        Assert.NotEqual(transport.Posted[0].Id, transport.Posted[1].Id);
        Assert.All(transport.Posted, request =>
        {
            Assert.Equal(title, request.Title);
            Assert.Equal("Project", request.Subtitle);
            Assert.Equal(message, request.Body);
            Assert.Equal("workspace:/work/project", request.Group);
        });
    }

    [Theory]
    [InlineData(false, false, true, false, false)]
    [InlineData(true, true, true, false, false)]
    [InlineData(true, false, false, false, false)]
    [InlineData(true, false, true, false, true)]
    [InlineData(true, false, true, true, true)]
    public void Agent_turn_is_observed_once_and_posts_only_for_an_enabled_inactive_workspace(
        bool supported, bool focused, bool enabled, bool failed, bool posted)
    {
        var transport = new FakeNotifications { IsSupported = supported };
        var observed = new Dictionary<int, long>();
        var chat = new HexAgentChat(42, "agent");
        long started = Environment.TickCount64;
        Assert.False(FinishedNotifications.RecordAgentEnd(chat, started, observed));
        chat.Ask("Do work");
        Assert.False(FinishedNotifications.RecordAgentEnd(chat, started, observed));
        if (failed)
            chat.Error("Task failed");
        chat.Done();

        for (int i = 0; i < 2; i++)
        {
            if (FinishedNotifications.RecordAgentEnd(chat, started, observed)
                && FinishedNotifications.ShouldPost(transport.IsSupported, focused, enabled))
                FinishedNotifications.PostAgent(transport, chat, "/work/project");
        }

        Assert.False(FinishedNotifications.RecordAgentEnd(chat, started, observed));
        if (posted)
        {
            PlatformNotificationRequest request = Assert.Single(transport.Posted);
            Assert.Equal(failed ? "Hex Agent Failed" : "Hex Agent Finished", request.Title);
            Assert.Equal("workspace:/work/project", request.Group);
        }
        else
        {
            Assert.Empty(transport.Posted);
        }
    }

    [Fact]
    public void Approval_action_answers_only_its_own_request_once()
    {
        var transport = new FakeNotifications();
        var approvals = new MacApprovalNotifications();
        var chat = new HexAgentChat(1, "agent");
        var answers = new List<bool>();
        HexAgentEntry first = chat.Approval("Run a command", "", answers.Add);
        HexAgentEntry second = chat.Approval("Write a file", "", answers.Add);

        approvals.Publish(transport, chat, "/work/project", mac: true);
        approvals.Publish(transport, chat, "/work/project", mac: true);

        Assert.Equal(2, transport.Posted.Count);
        PlatformNotificationRequest request = transport.Posted[0];
        Assert.Equal("Approve", request.PrimaryActionTitle);
        Assert.Equal("workspace:/work/project", request.Group);
        Assert.True(approvals.Handle(transport, new(request.Id, "primary"), out _));
        Assert.False(approvals.Handle(transport, new(request.Id, "primary"), out _));
        Assert.Equal(new[] { true }, answers);
        Assert.False(HexAgentChat.IsPending(first));
        Assert.True(HexAgentChat.IsPending(second));
        Assert.Equal(request.Id, Assert.Single(transport.Cleared));

        chat.Decide(second, false);
        approvals.ClearResolved(transport);
        Assert.Equal(transport.Posted[1].Id, transport.Cleared[1]);
        Assert.False(approvals.Handle(transport, new(transport.Posted[1].Id, "primary"), out _));
        Assert.Equal(new[] { true, false }, answers);
    }

    [Fact]
    public void Dock_remembers_folders_when_the_workspace_changes()
    {
        var dock = new MacDockState();
        string earlier = Path.GetFullPath("earlier");
        string first = Path.GetFullPath("first");
        string second = Path.GetFullPath("second");
        dock.ReadFolders([earlier, earlier, "relative"]);
        Assert.True(dock.RememberFolders([first]));
        Assert.False(dock.RememberFolders([first]));
        Assert.True(dock.RememberFolders([second]));
        Assert.False(dock.RememberFolders([]));
        Assert.Equal(new[] { second, first, earlier }, dock.RecentFolders);
        Assert.True(dock.RememberFolders([first]));
        Assert.Equal(new[] { first, second, earlier }, dock.RecentFolders);
    }

    private sealed class FakeNotifications : IPlatformNotifications
    {
        public bool IsSupported { get; init; } = true;
        public List<PlatformNotificationRequest> Posted { get; } = [];
        public List<string> Cleared { get; } = [];
        public void Post(PlatformNotificationRequest request) => Posted.Add(request);
        public void Clear(string id) => Cleared.Add(id);
        public event Action<PlatformNotificationAction>? ActionInvoked { add { } remove { } }
    }
}
