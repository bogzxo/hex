using System.Text;

using Hex.Core;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexLinkPairingDecisionTests
{
    [Theory]
    [InlineData("deny", true)]
    [InlineData("confirm", false)]
    [InlineData("", false)]
    public async Task Only_a_read_decline_can_replace_a_failed_confirm(string reply, bool declined)
    {
        using var cancel = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        using var link = new DecisionStream(reply);
        var shown = new HexLinkPairing(HexLinkTestKit.DeviceB, "123456", "loopback", cancel.Token);
        Task<(string Verdict, HexLinkRights Granted)> result =
            HexLinkTransport.Decide(link, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View), shown, cancel);

        if (declined)
            Assert.Equal(("declined-there", HexLinkRights.None), await result);
        else
            await Assert.ThrowsAsync<IOException>(() => result);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task A_peer_that_closes_without_a_decision_is_disconnected(bool afterLocalConfirmation)
    {
        using var cancel = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var (local, peer) = HexLinkTestKit.Pair();
        using (local)
        using (peer)
        {
            var shown = new HexLinkPairing(HexLinkTestKit.DeviceB, "123456", "loopback", cancel.Token);
            var localAnswer = new TaskCompletionSource<HexLinkRights?>(TaskCreationOptions.RunContinuationsAsynchronously);
            Task<(string Verdict, HexLinkRights Granted)> deciding =
                HexLinkTransport.Decide(local, _ => localAnswer.Task, shown, cancel);

            if (afterLocalConfirmation)
            {
                localAnswer.SetResult(HexLinkRights.View);
                Assert.Equal("confirm", await HexLinkTestMachine.ReadLine(peer));
            }

            peer.Dispose();
            Assert.Equal(("failed", HexLinkRights.None), await deciding);
        }
    }

    private sealed class DecisionStream(string reply) : MemoryStream(Encoding.UTF8.GetBytes(reply.Length == 0 ? "" : reply + "\n"))
    {
        private readonly TaskCompletionSource sending = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancel = default)
        {
            await sending.Task.WaitAsync(cancel);
            return await base.ReadAsync(buffer, cancel);
        }

        public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancel = default)
        {
            sending.TrySetResult();
            return ValueTask.FromException(new IOException("The socket closed during confirm."));
        }
    }
}
