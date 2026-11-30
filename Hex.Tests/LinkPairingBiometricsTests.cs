using System.Numerics;

using Hex.Core;
using Hex.Dawn;

using Horizon.Engine;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Tests;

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

        fixture.Biometrics.Reply.SetResult(allowed);
        Action apply = await fixture.Posted.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.False(fixture.Ask.IsDecided);
        apply();

        if (allowed)
        {
            Assert.Equal(fixture.Rights, await fixture.Ask.Answer);
            Assert.Equal(fixture.Rights, fixture.Granted);
            Assert.False(fixture.Dialog.IsOpen);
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
        fixture.Biometrics.Reply.SetResult(true);
        Action apply = await fixture.Posted.Task.WaitAsync(TimeSpan.FromSeconds(5));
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

    private sealed class Pairing
    {
        public Pairing(CancellationToken ended = default, bool expanded = true, bool enabled = true, bool available = true)
        {
            Rights = expanded ? HexLinkRights.View | HexLinkRights.Steer : HexLinkRights.View;
            Biometrics = new FakeBiometrics { IsAvailable = available };
            Ask = new LinkPairingAsk(HexLinkTestKit.DeviceB, "123456", "loopback", host: true, ended);
            var compositor = new UICompositor(new Camera2D(new Vector2(800, 600)));
            Dialog = UIDialog.Show(compositor.CreateModule(), "Pair", "", new DialogChoice("Pair"), new DialogChoice("Cancel"));
            DawnScene.WireLinkPairingApproval(Dialog, Ask, () => Rights, () => enabled, Biometrics,
                action => Posted.TrySetResult(action), granted => Granted = granted);
        }

        public HexLinkRights Rights { get; }
        public HexLinkRights? Granted { get; private set; }
        public FakeBiometrics Biometrics { get; }
        public LinkPairingAsk Ask { get; }
        public UIDialog Dialog { get; }
        public TaskCompletionSource<Action> Posted { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public void PressPair() => Dialog.Buttons[0].OnPressed!();
    }

    private sealed class FakeBiometrics : IPlatformBiometrics
    {
        public bool IsAvailable { get; init; }
        public int Calls { get; private set; }
        public CancellationToken Cancellation { get; private set; }
        public TaskCompletionSource<bool> Reply { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public Task<bool> AuthenticateAsync(string reason) => AuthenticateAsync(reason, CancellationToken.None);

        public Task<bool> AuthenticateAsync(string reason, CancellationToken cancellation)
        {
            Calls++;
            Cancellation = cancellation;
            return Reply.Task;
        }
    }
}
