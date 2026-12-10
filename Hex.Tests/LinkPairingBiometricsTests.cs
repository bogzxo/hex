using System.Numerics;
using System.Threading.Channels;

using Hex.Core;
using Hex.Dawn;
using Hex.Module.Link;

using Horizon.Engine;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class LinkPairingBiometricsTests
{
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task Authentication_controls_whether_the_pairing_is_answered(bool allowed)
    {
        var fixture = new Pairing();
        fixture.PressPair();
        Assert.True(fixture.Dialog.IsOpen);
        Assert.False(fixture.Ask.IsDecided);
        Assert.All(fixture.Dialog.Buttons, button => Assert.False(button.Enabled));
        fixture.Dialog.Cancel();
        Assert.True(fixture.Dialog.IsOpen);
        Assert.False(fixture.Ask.IsDecided);

        fixture.Biometrics.Reply.SetResult(allowed ? BiometricAuthenticationResult.Succeeded : BiometricAuthenticationResult.Failed);
        Action apply = await fixture.NextUpdate();
        Assert.False(fixture.Ask.IsDecided);
        apply();

        if (allowed)
        {
            Assert.Equal(fixture.Rights, await fixture.Ask.Answer);
            Assert.Equal(fixture.Rights, fixture.Granted);
            Assert.True(fixture.Dialog.IsOpen);
            Assert.True(fixture.Waiting.Visible);
        }
        else
        {
            Assert.True(fixture.Dialog.IsOpen);
            Assert.False(fixture.Ask.IsDecided);
            Assert.All(fixture.Dialog.Buttons, button => Assert.True(button.Enabled));
            fixture.Dialog.Cancel();
            Assert.Null(await fixture.Ask.Answer);
        }
    }

    [Fact]
    public async Task Pairing_can_end_while_the_provider_never_answers()
    {
        using var ended = new CancellationTokenSource();
        var fixture = new Pairing(ended.Token);
        fixture.PressPair();
        fixture.PressPair();
        fixture.Dialog.Cancel();
        Assert.Equal(1, fixture.Biometrics.Calls);
        Assert.True(fixture.Dialog.IsOpen);
        Assert.False(fixture.Ask.IsDecided);
        Assert.All(fixture.Dialog.Buttons, button => Assert.False(button.Enabled));

        ended.Cancel();
        fixture.Dialog.Close();

        Assert.Null(await fixture.Ask.Answer);
        Assert.False(fixture.Biometrics.Reply.Task.IsCompleted);
        Assert.True(fixture.Biometrics.Cancellation.IsCancellationRequested);
        Assert.Null(fixture.Granted);
    }

    [Fact]
    public async Task Already_queued_success_cannot_approve_a_dialog_that_closed()
    {
        var fixture = new Pairing();
        fixture.PressPair();
        fixture.Biometrics.Reply.SetResult(BiometricAuthenticationResult.Succeeded);
        Action apply = await fixture.NextUpdate();
        fixture.Dialog.Close();
        apply();

        Assert.Null(await fixture.Ask.Answer);
        Assert.Null(fixture.Granted);
    }

    [Theory]
    [InlineData(false, true, true)]
    [InlineData(true, false, true)]
    [InlineData(true, true, false)]
    public async Task View_only_disabled_settings_and_unavailable_providers_skip_the_prompt(
        bool expanded, bool enabled, bool available)
    {
        var fixture = new Pairing(expanded: expanded, enabled: enabled, available: available);
        fixture.PressPair();

        Assert.Equal(fixture.Rights, await fixture.Ask.Answer);
        Assert.Equal(0, fixture.Biometrics.Calls);
        Assert.False(fixture.Dialog.IsOpen);
    }

    [Fact]
    public async Task Native_cancel_keeps_the_dialog_and_connection_for_delayed_authentication_retry()
    {
        using var host = new HexLinkTestMachine("Host");
        using var peer = new HexLinkTestMachine("Peer");
        using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(50));
        var hostAsk = new TaskCompletionSource<LinkPairingAsk>(TaskCreationOptions.RunContinuationsAsynchronously);
        var hostResult = new TaskCompletionSource<HexLinkPairResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        var peerSawPairing = new TaskCompletionSource<HexLinkPairing>(TaskCreationOptions.RunContinuationsAsynchronously);
        var peerDecision = new TaskCompletionSource<HexLinkRights?>(TaskCreationOptions.RunContinuationsAsynchronously);
        host.Transport.Paired = result => hostResult.TrySetResult(result);
        int port = host.Listen();
        host.Transport.OpenPairing(TimeSpan.FromMinutes(1), pairing =>
        {
            var ask = new LinkPairingAsk(pairing.Other, pairing.Code, pairing.Address, host: true, pairing.Ended);
            hostAsk.TrySetResult(ask);
            return ask.Answer;
        });
        Task<HexLinkPairResult> joining = peer.Transport.Pair("127.0.0.1", port, pairing =>
        {
            peerSawPairing.TrySetResult(pairing);
            return peerDecision.Task;
        }, limit.Token);

        try
        {
            var fixture = new Pairing(ask: await hostAsk.Task.WaitAsync(limit.Token));
            HexLinkPairing peerAsk = await peerSawPairing.Task.WaitAsync(limit.Token);
            Assert.Equal(peerAsk.Code, fixture.Ask.Code);
            fixture.PressPair();
            fixture.Biometrics.Reply.SetResult(BiometricAuthenticationResult.Cancelled);
            (await fixture.NextUpdate())();

            Assert.True(fixture.Dialog.IsOpen);
            Assert.True(fixture.Dialog.Body.Enabled);
            Assert.All(fixture.Dialog.Buttons, button => Assert.True(button.Enabled));
            Assert.False(fixture.Ask.IsDecided);
            Assert.False(fixture.Ask.Ended.IsCancellationRequested);
            Assert.False(joining.IsCompleted);
            Assert.Null(host.Trust.Find(peer.Device.Id));

            fixture.PressPair();
            await Task.Delay(TimeSpan.FromSeconds(20), limit.Token);
            Assert.True(fixture.Dialog.IsOpen);
            Assert.All(fixture.Dialog.Buttons, button => Assert.False(button.Enabled));
            Assert.False(fixture.Ask.IsDecided);
            Assert.False(joining.IsCompleted);
            fixture.Biometrics.Reply.SetResult(BiometricAuthenticationResult.Succeeded);
            (await fixture.NextUpdate())();

            Assert.Equal(fixture.Rights, await fixture.Ask.Answer);
            Assert.True(fixture.Dialog.IsOpen);
            Assert.True(fixture.Waiting.Visible);
            Assert.Equal("Authentication accepted. Waiting for the other device's decision.", fixture.Waiting.Text);
            Assert.False(joining.IsCompleted);
            peerDecision.SetResult(HexLinkRights.View);

            HexLinkPairResult joined = await joining.WaitAsync(limit.Token);
            HexLinkPairResult hosted = await hostResult.Task.WaitAsync(limit.Token);
            Assert.True(joined.Paired, joined.Reason);
            Assert.True(hosted.Paired, hosted.Reason);
            Assert.Equal(peerAsk.Ended, joined.DecisionToken);
            Assert.Equal(fixture.Ask.Ended, hosted.DecisionToken);
            Assert.True(LinkController.CloseLinkPairingAfterPeerDecision(fixture.Dialog, fixture.Ask, hosted));
            Assert.False(fixture.Dialog.IsOpen);
            Assert.StartsWith("Paired with Peer", LinkController.LinkPairResultNotice(hosted, "Peer"));

            using HexLinkConnection connection = Assert.IsType<HexLinkConnection>(joined.Connection);
            HexLinkConnection accepted = await host.Accepted.Task.WaitAsync(limit.Token);
            await HexLinkTestMachine.WriteLine(connection.Stream, "after authentication");
            Assert.Equal("after authentication", await HexLinkTestMachine.ReadLine(accepted.Stream));
        }
        finally
        {
            limit.Cancel();
        }
    }

    [Theory]
    [InlineData("declined-there", "it was declined on the other machine")]
    [InlineData("failed", "the connection broke")]
    [InlineData("timeout", "the other device didn't answer the pairing request in time")]
    public async Task Terminal_peer_result_closes_only_its_waiting_dialog_and_reports_the_outcome(string reason, string message)
    {
        using var ended = new CancellationTokenSource();
        using var previous = new CancellationTokenSource();
        var fixture = new Pairing(ended.Token);
        fixture.PressPair();
        fixture.Biometrics.Reply.SetResult(BiometricAuthenticationResult.Succeeded);
        (await fixture.NextUpdate())();
        Assert.True(fixture.Waiting.Visible);

        var result = HexLinkPairResult.Failed(reason, fixture.Ask.Other, fixture.Ask.Code);
        previous.Cancel();
        Assert.False(LinkController.CloseLinkPairingAfterPeerDecision(fixture.Dialog, fixture.Ask,
            result with { DecisionToken = previous.Token }));
        Assert.True(fixture.Dialog.IsOpen);

        ended.Cancel();
        Assert.True(LinkController.CloseLinkPairingAfterPeerDecision(fixture.Dialog, fixture.Ask,
            result with { DecisionToken = ended.Token }));
        Assert.False(fixture.Dialog.IsOpen);
        Assert.Contains(message, LinkController.LinkPairResultNotice(result, "Peer"));
    }

    private sealed class Pairing
    {
        public Pairing(CancellationToken ended = default, bool expanded = true, bool enabled = true, bool available = true, LinkPairingAsk? ask = null)
        {
            Rights = expanded ? HexLinkRights.View | HexLinkRights.Steer : HexLinkRights.View;
            Biometrics = new FakeBiometrics { IsAvailable = available };
            Ask = ask ?? new LinkPairingAsk(HexLinkTestKit.DeviceB, "123456", "loopback", host: true, ended);
            var compositor = new UICompositor(new Camera2D(new Vector2(800, 600)));
            Dialog = UIDialog.Show(compositor.CreateModule(), "Pair", "", new DialogChoice("Pair"), new DialogChoice("Cancel"));
            Waiting = Dialog.Body.Add(new Label { Visible = false });
            LinkController.WireLinkPairingApproval(Dialog, Waiting, Ask, () => Rights, () => enabled, Biometrics,
                action => posted.Writer.TryWrite(action), (granted, _) => Granted = granted);
        }

        public HexLinkRights Rights { get; }
        public HexLinkRights? Granted { get; private set; }
        public FakeBiometrics Biometrics { get; }
        public LinkPairingAsk Ask { get; }
        public UIDialog Dialog { get; }
        public Label Waiting { get; }
        private readonly Channel<Action> posted = Channel.CreateUnbounded<Action>();
        public Task<Action> NextUpdate() => posted.Reader.ReadAsync().AsTask().WaitAsync(TimeSpan.FromSeconds(5));
        public void PressPair() => Dialog.Buttons[0].OnPressed!();
    }

    private sealed class FakeBiometrics : IPlatformBiometrics
    {
        public bool IsAvailable { get; init; }
        public int Calls { get; private set; }
        public CancellationToken Cancellation { get; private set; }
        public TaskCompletionSource<BiometricAuthenticationResult> Reply { get; private set; } = null!;

        public async Task<bool> AuthenticateAsync(string reason) =>
            await AuthenticateWithResultAsync(reason, CancellationToken.None) == BiometricAuthenticationResult.Succeeded;

        public Task<BiometricAuthenticationResult> AuthenticateWithResultAsync(string reason, CancellationToken cancellation)
        {
            Calls++;
            Cancellation = cancellation;
            Reply = new(TaskCreationOptions.RunContinuationsAsynchronously);
            return Reply.Task;
        }
    }
}
