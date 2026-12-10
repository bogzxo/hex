using System.Buffers.Binary;
using System.Buffers.Text;
using System.Net;

using Hex.Core;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexLinkInviteTests : IDisposable
{
    private readonly HexLinkTestMachine host = new("Host");
    private readonly HexLinkTestMachine joiner = new("Joiner");

    [Fact]
    public void Tokens_preserve_the_pin_port_and_private_routes()
    {
        HexLinkInvite invite = HexLinkInvite.Create(host.Device.Id, 47833, DateTimeOffset.UtcNow.AddMinutes(5),
            [IPAddress.Parse("100.101.2.3"), IPAddress.Parse("192.168.1.5"), IPAddress.Parse("8.8.8.8"), IPAddress.Parse("fe80::1%1")])!;
        Assert.StartsWith("hex-link:v1.", invite.Encode());
        Assert.True(HexLinkInvite.TryParse(invite.Encode(), out HexLinkInvite? read));
        Assert.NotNull(read);
        Assert.Null(read.PublicRoute);
        Assert.Equal(invite.Encode(), read.Encode());
        Assert.Equal(host.Device.Id, read.Pin);
        Assert.Equal(47833, read.Port);
        Assert.Equal(["192.168.1.5", "100.101.2.3"], read.Addresses.Select(address => address.ToString()));
        Assert.False(HexLinkInvite.TryParse(invite.Encode()[..^4], out _));
    }

    [Theory]
    [InlineData("office-fixture.duckdns.org", "office-fixture.duckdns.org:443")]
    [InlineData("203.0.113.8", "203.0.113.8:443")]
    [InlineData("2001:db8::8", "[2001:db8::8]:443")]
    public void Public_tokens_round_trip_the_external_route_alongside_private_addresses(string hostName, string shown)
    {
        Assert.True(HexLinkInviteRoute.TryCreate(hostName, 443, out var route));
        HexLinkInvite token = HexLinkInvite.Create(host.Device.Id, 47833, DateTimeOffset.UtcNow.AddMinutes(5),
            [IPAddress.Parse("192.168.1.5")], route)!;

        Assert.StartsWith("hex-link:v2.", token.Encode());
        Assert.True(HexLinkInvite.TryParse(token.Encode(), out var read));
        Assert.NotNull(read);
        Assert.Equal(host.Device.Id, read.Pin);
        Assert.Equal(47833, read.Port);
        Assert.Equal("192.168.1.5", Assert.Single(read.Addresses).ToString());
        Assert.Equal(shown, read.PublicRoute?.ToString());
        Assert.Equal(token.Encode(), read.Encode());
    }

    [Theory]
    [InlineData("https://office-fixture.duckdns.org", 443)]
    [InlineData("office-fixture.duckdns.org/location", 443)]
    [InlineData("office-fixture.duckdns.org@elsewhere", 443)]
    [InlineData("office fixture.duckdns.org", 443)]
    [InlineData("double..dot.example", 443)]
    [InlineData("fe80::1%3", 443)]
    [InlineData("office-fixture.duckdns.org", 0)]
    [InlineData("office-fixture.duckdns.org", 65536)]
    public void A_route_requires_a_host_and_valid_port(string hostName, int port) =>
        Assert.False(HexLinkInviteRoute.TryCreate(hostName, port, out _));

    [Fact]
    public void A_public_token_bounds_its_route_and_rejects_invalid_payloads()
    {
        string maxHost = string.Join('.', new string('a', 63), new string('b', 63), new string('c', 63), new string('d', 61));
        Assert.False(HexLinkInviteRoute.TryCreate(maxHost + "x", 443, out _));
        Assert.True(HexLinkInviteRoute.TryCreate(maxHost, 443, out var route));
        IPAddress[] lan = [.. Enumerable.Range(1, 8).Select(i => IPAddress.Parse($"fd00::{i}"))];
        HexLinkInvite token = HexLinkInvite.Create(host.Device.Id, 47833, DateTimeOffset.UtcNow.AddMinutes(5), lan, route)!;
        string encoded = token.Encode();
        Assert.Equal(HexLinkInvite.MaxTokenLength, encoded.Length);
        Assert.True(HexLinkInvite.TryParse(encoded, out _));
        Assert.False(HexLinkInvite.TryParse(encoded[..^4], out _));
        Assert.False(HexLinkInvite.TryParse(encoded + "AAAA", out _));

        byte[] payload = Base64Url.DecodeFromChars(encoded.AsSpan("hex-link:v2.".Length));
        payload[^1] = (byte)'/';
        Assert.False(HexLinkInvite.TryParse("hex-link:v2." + Base64Url.EncodeToString(payload), out _));
    }

    [Fact]
    public async Task A_receiver_with_public_disabled_uses_only_the_private_token_routes()
    {
        int port = host.Listen();
        Assert.True(HexLinkInviteRoute.TryCreate("localhost", port, out var route));
        Assert.False(host.Transport.OpenInvite([], HexLinkTestMachine.WAIT, _ => Task.FromResult<HexLinkRights?>(null), publicRoute: route));
        host.Transport.AllowPublic = true;
        Assert.True(host.Transport.OpenInvite([], HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View), publicRoute: route));
        var publicOnly = host.Transport.ActiveInvite!;
        Assert.Equal("public_disabled", (await Pair(publicOnly)).Reason);
        Assert.Same(publicOnly, host.Transport.ActiveInvite);
        Assert.Empty(joiner.Trust.Known);

        Assert.True(HexLinkInviteRoute.TryCreate("203.0.113.8", 443, out var publicOverride));
        Assert.Equal("public_disabled", (await Pair(publicOnly, overrideRoute: publicOverride)).Reason);
        Assert.True(HexLinkInviteRoute.TryCreate("office-fixture.invalid", 443, out var unused));
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View), publicRoute: unused));
        HexLinkPairResult paired = await Pair(host.Transport.ActiveInvite!, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.Predict));
        Assert.True(paired.Paired, paired.Reason);
        Assert.Equal(port, joiner.Trust.Find(host.Device.Id)?.Port);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task An_explicit_route_uses_the_invite_pin_proof_and_grants_and_remembers_the_dial_address(bool tokenOverride)
    {
        int port = host.Listen();
        Assert.True(HexLinkInviteRoute.TryCreate("localhost", port, out var route));
        host.Transport.AllowPublic = true;
        joiner.Transport.AllowPublic = !tokenOverride;
        Assert.True(host.Transport.OpenInvite(tokenOverride ? [IPAddress.Loopback] : [], HexLinkTestMachine.WAIT, shown =>
        {
            Assert.True(shown.Invited);
            Assert.Empty(shown.Code);
            return Task.FromResult<HexLinkRights?>(HexLinkRights.View);
        }, publicRoute: tokenOverride ? null : route));
        HexLinkInvite actual = host.Transport.ActiveInvite!;

        if (tokenOverride)
        {
            HexLinkInvite wrongPin = HexLinkInvite.Create(joiner.Device.Id, port, actual.Until, [IPAddress.Loopback])!;
            Assert.Equal("pin", (await Pair(wrongPin, overrideRoute: route)).Reason);
            HexLinkInvite wrongSecret = HexLinkInvite.Create(host.Device.Id, port, actual.Until, [IPAddress.Loopback])!;
            Assert.Equal("invite_invalid", (await Pair(wrongSecret, overrideRoute: route)).Reason);
            Assert.Empty(host.Trust.Known);
        }

        string encoded = actual.Encode();
        int prefixLength = "hex-link:v1.".Length;
        byte[] payload = Base64Url.DecodeFromChars(encoded.AsSpan(prefixLength));
        int otherPort = port == 65535 ? port - 1 : port + 1;
        BinaryPrimitives.WriteUInt16BigEndian(payload, (ushort)otherPort);
        Assert.True(HexLinkInvite.TryParse(encoded[..prefixLength] + Base64Url.EncodeToString(payload), out var read));
        Assert.NotNull(read);
        Assert.Equal(otherPort, read.Port);
        HexLinkPairResult paired = await Pair(read, shown =>
        {
            Assert.True(shown.Invited);
            Assert.Equal(host.Device.Id, shown.Other.Id);
            return Task.FromResult<HexLinkRights?>(HexLinkRights.Predict);
        }, tokenOverride ? route : null);
        Assert.True(paired.Paired, paired.Reason);
        Assert.NotNull(paired.Connection);
        Assert.Equal(IPAddress.Loopback.ToString(), paired.Connection.Address);
        Assert.Equal("localhost", joiner.Trust.Find(host.Device.Id)?.Address);
        Assert.Equal(port, joiner.Trust.Find(host.Device.Id)?.Port);
        Assert.Equal(HexLinkRights.Predict, joiner.Trust.Find(host.Device.Id)?.Rights);
        Assert.Equal(HexLinkRights.View, host.Trust.Find(joiner.Device.Id)?.Rights);
        Assert.Null(host.Transport.ActiveInvite);
    }

    [Fact]
    public async Task An_override_does_not_fall_back_to_a_working_invitation_route()
    {
        int port = host.Listen();
        int notTheInvite = joiner.Listen();
        Assert.True(HexLinkInviteRoute.TryCreate("127.0.0.1", notTheInvite, out var route));
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View)));
        var token = host.Transport.ActiveInvite!;
        Assert.Equal(port, token.Port);
        Assert.Equal("pin", (await Pair(token, overrideRoute: route)).Reason);
        Assert.Same(token, host.Transport.ActiveInvite);
    }

    [Fact]
    public void A_pasted_invitation_survives_whitespace_and_says_specifically_what_is_wrong_with_it()
    {
        HexLinkInvite invite = HexLinkInvite.Create(host.Device.Id, 47833, DateTimeOffset.UtcNow.AddMinutes(5), [IPAddress.Parse("192.168.1.5")])!;
        string token = invite.Encode();
        Assert.True(HexLinkInvite.TryParse(token + "\r\n", out HexLinkInvite? read));
        Assert.Equal(invite.Port, read!.Port);
        Assert.True(HexLinkInvite.TryParse("  " + token[..40] + "\n" + token[40..] + "\n\n", out _));
        Assert.Null(HexLinkInvite.Problem(token + "\n"));
        Assert.Equal("cut_off", HexLinkInvite.Problem(token[..30]));
        Assert.Equal("invalid", HexLinkInvite.Problem(token[..^4]));
        Assert.Equal("version", HexLinkInvite.Problem("hex-link:v9." + token["hex-link:v1.".Length..]));
        HexLinkInvite stale = HexLinkInvite.Create(host.Device.Id, 47833, DateTimeOffset.UtcNow.AddMinutes(-1), [IPAddress.Parse("192.168.1.5")])!;
        Assert.Equal("expired", HexLinkInvite.Problem(stale.Encode()));
    }

    [Fact]
    public async Task An_invitation_naming_many_addresses_still_joins_and_leaves_no_handshakes_behind()
    {
        int port = host.Listen();
        // A machine with several adapters names them all; each one answers
        IPAddress[] addresses = [.. Enumerable.Range(1, 8).Select(i => IPAddress.Parse($"127.0.0.{i}"))];
        Assert.True(host.Transport.OpenInvite(addresses, HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View)));
        HexLinkPairResult paired = await Pair(host.Transport.ActiveInvite!, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View));
        Assert.True(paired.Paired, paired.Reason);
        Assert.Equal(port, joiner.Trust.Find(host.Device.Id)?.Port);

        // The host counts a joiner's attempts per address and gives the slots back, so a second join works at once too
        Assert.True(host.Transport.OpenInvite(addresses, HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View)));
        Assert.True(HexLinkTestKit.Eventually(() => host.Transport.HandshakesHeld == 0));
    }

    [Fact]
    public async Task Idle_connections_neither_lock_out_a_join_nor_hold_their_slots_for_long()
    {
        int port = host.Listen();
        var idle = new List<System.Net.Sockets.TcpClient>();
        try
        {
            for (int i = 0; i < 4; i++)
            {
                var client = new System.Net.Sockets.TcpClient();
                await client.ConnectAsync(IPAddress.Loopback, port);
                idle.Add(client);
            }

            // Four sockets that say nothing don't stop a device getting in
            Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT,
                _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View)));
            HexLinkPairResult paired = await Pair(host.Transport.ActiveInvite!, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View));
            Assert.True(paired.Paired, paired.Reason);

            // and they're let go within a few seconds, the slots free again
            Assert.True(HexLinkTestKit.Eventually(() => host.Transport.HandshakesHeld == 0, 10_000));
        }
        finally
        {
            foreach (var client in idle)
                client.Dispose();
        }
    }

    [Fact]
    public async Task A_vpn_winner_gives_pending_lan_routes_a_chance_to_finish()
    {
        var lan = new TaskCompletionSource<string>();
        var grace = new TaskCompletionSource();
        Task<string> unreachable = Task.FromCanceled<string>(new CancellationToken(true));

        Task<Task<string>?> choice = HexLinkTransport.FindInviteLan([unreachable, lan.Task], grace.Task);
        Assert.False(choice.IsCompleted);
        lan.SetResult("LAN");

        Assert.Same(lan.Task, await choice);
    }

    [Fact]
    public async Task A_vpn_winner_can_proceed_when_lan_routes_fail_or_grace_expires()
    {
        var lan = new TaskCompletionSource<string>();
        var grace = new TaskCompletionSource();
        Task<string> unreachable = Task.FromCanceled<string>(new CancellationToken(true));

        Assert.Null(await HexLinkTransport.FindInviteLan([unreachable], grace.Task));
        Task<Task<string>?> choice = HexLinkTransport.FindInviteLan([lan.Task], grace.Task);
        grace.SetResult();

        Assert.Null(await choice);
    }

    [Fact]
    public async Task An_invitation_races_routes_and_can_only_be_confirmed_once()
    {
        host.Listen();
        Assert.True(host.Transport.OpenInvite([IPAddress.Parse("127.0.0.2"), IPAddress.Loopback], HexLinkTestMachine.WAIT, shown =>
        {
            Assert.True(shown.Invited);
            Assert.Empty(shown.Code);
            return Task.FromResult<HexLinkRights?>(HexLinkRights.View);
        }));
        Assert.True(HexLinkInvite.TryParse(host.Transport.ActiveInvite!.Encode(), out HexLinkInvite? read));
        HexLinkPairResult paired = await Pair(read!, shown =>
        {
            Assert.True(shown.Invited);
            Assert.Equal(host.Device.Id, shown.Other.Id);
            return Task.FromResult<HexLinkRights?>(HexLinkRights.Predict);
        });
        Assert.True(paired.Paired, paired.Reason);
        Assert.Equal(HexLinkRights.Predict, joiner.Trust.Find(host.Device.Id)!.Rights);
        Assert.Equal(HexLinkRights.View, host.Trust.Find(joiner.Device.Id)!.Rights);
        Assert.NotNull(paired.Connection);
        Assert.Equal(HexLinkBulkSupport.Zstandard, paired.Connection.Bulk);
        Assert.Equal(HexLinkBulkSupport.Zstandard, (await host.Accepted.Task.WaitAsync(HexLinkTestMachine.WAIT)).Bulk);
        Assert.Null(host.Transport.ActiveInvite);
        Assert.Equal("invite_expired", (await Pair(read!)).Reason);
    }

    [Fact]
    public async Task Five_bad_proofs_invalidate_the_invitation_without_asking()
    {
        int port = host.Listen();
        int asked = 0;
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, _ =>
        {
            Interlocked.Increment(ref asked);
            return Task.FromResult<HexLinkRights?>(HexLinkRights.View);
        }));
        HexLinkInvite stale = host.Transport.ActiveInvite!;
        HexLinkInvite wrong = HexLinkInvite.Create(host.Device.Id, port, stale.Until, [IPAddress.Loopback])!;
        for (int attempt = 0; attempt < 5; attempt++)
            Assert.Equal("invite_invalid", (await Pair(wrong)).Reason);
        Assert.Equal("invite_expired", (await Pair(stale)).Reason);
        Assert.Equal(0, asked);
        Assert.Empty(host.Trust.Known);
        Assert.Empty(joiner.Trust.Known);
    }

    [Fact]
    public async Task Expired_and_wrong_pin_tokens_never_reach_approval()
    {
        int port = host.Listen();
        HexLinkInvite expired = HexLinkInvite.Create(host.Device.Id, port, DateTimeOffset.UtcNow.AddSeconds(-1), [IPAddress.Loopback])!;
        Assert.Equal("invite_expired", (await Pair(expired)).Reason);
        HexLinkInvite wrongPin = HexLinkInvite.Create(joiner.Device.Id, port, DateTimeOffset.UtcNow.AddMinutes(5), [IPAddress.Loopback])!;
        Assert.Equal("pin", (await Pair(wrongPin)).Reason);
        Assert.Empty(joiner.Trust.Known);
    }

    [Fact]
    public async Task Overasking_terms_are_masked_and_never_grant_rights_before_approval()
    {
        Assert.True(HexLinkInvite.TryTerms("terms 255 255 255", out HexLinkPairingTerms? decoded));
        Assert.NotNull(decoded);
        HexLinkRights supported = HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Edit;
        Assert.Equal(new HexLinkPairingTerms(HexLinkPreset.Custom, supported, supported), decoded);
        Assert.False(HexLinkInvite.TryTerms("terms 0 1 " + new string('0', 40), out _));
        Assert.False(HexLinkInvite.TryTerms("terms 0 seven 2", out _));

        host.Listen();
        var proposals = new HexLinkPairingTerms((HexLinkPreset)255, (HexLinkRights)255, (HexLinkRights)255);
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View), () => proposals));
        var shown = new TaskCompletionSource<HexLinkPairing>(TaskCreationOptions.RunContinuationsAsynchronously);
        var decision = new TaskCompletionSource<HexLinkRights?>(TaskCreationOptions.RunContinuationsAsynchronously);
        Task<HexLinkPairResult> pairing = Pair(host.Transport.ActiveInvite!, asking =>
        {
            shown.TrySetResult(asking);
            return decision.Task;
        });

        HexLinkPairing offer = await shown.Task.WaitAsync(HexLinkTestMachine.WAIT);
        Assert.Equal(decoded, offer.Terms);
        Assert.Empty(joiner.Trust.Known);
        Assert.Empty(host.Trust.Known);
        decision.SetResult(HexLinkRights.View);
        HexLinkPairResult result = await pairing;
        Assert.True(result.Paired, result.Reason);
        Assert.Equal(HexLinkRights.View, result.Granted);
        Assert.Equal(HexLinkRights.View, joiner.Trust.Find(host.Device.Id)!.Rights);
    }

    [Fact]
    public async Task A_viewer_can_confirm_without_granting_the_host_rights()
    {
        host.Listen();
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View),
            () => new HexLinkPairingTerms(HexLinkPreset.Viewer, HexLinkRights.View, HexLinkRights.None)));
        HexLinkPairResult result = await Pair(host.Transport.ActiveInvite!, asking =>
        {
            Assert.Equal(HexLinkPreset.Viewer, asking.Terms?.Preset);
            Assert.Equal(HexLinkRights.None, asking.Terms?.HostRequests);
            return Task.FromResult<HexLinkRights?>(HexLinkRights.None);
        });
        Assert.True(result.Paired, result.Reason);
        Assert.Equal(HexLinkRights.None, joiner.Trust.Find(host.Device.Id)!.Rights);
        Assert.Equal(HexLinkRights.View, host.Trust.Find(joiner.Device.Id)!.Rights);
    }

    // What a person does who opens Invite on one machine and picks it under Nearby on the other, never touching the token
    [Fact]
    public async Task A_device_picked_nearby_pairs_by_the_code_while_an_invitation_is_open()
    {
        int port = host.Listen();
        HexLinkPairing? hostSaw = null;
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, shown =>
        {
            hostSaw = shown;
            return Task.FromResult<HexLinkRights?>(HexLinkRights.View);
        }, () => new HexLinkPairingTerms(HexLinkPreset.Viewer, HexLinkRights.View, HexLinkRights.None)));

        HexLinkPairing? joinerSaw = null;
        HexLinkPairResult result = await ByAddress(port, shown =>
        {
            joinerSaw = shown;
            return Task.FromResult<HexLinkRights?>(HexLinkRights.None);
        });

        Assert.True(result.Paired, result.Reason);
        Assert.NotNull(hostSaw);
        Assert.NotNull(joinerSaw);
        Assert.False(hostSaw.Invited);
        Assert.False(joinerSaw.Invited);
        Assert.NotEmpty(hostSaw.Code);
        Assert.Equal(hostSaw.Code, joinerSaw.Code);
        Assert.Equal(HexLinkPreset.Viewer, hostSaw.Terms?.Preset);
        Assert.Equal(HexLinkRights.View, host.Trust.Find(joiner.Device.Id)!.Rights);
        Assert.Equal(HexLinkRights.None, joiner.Trust.Find(host.Device.Id)!.Rights);

        // It was the invitation's one device, so the token is used up with it
        Assert.Null(host.Transport.ActiveInvite);
        Assert.False(host.Transport.PairingOpen);
    }

    [Fact]
    public async Task A_pairing_by_the_code_that_is_declined_leaves_the_invitation_for_its_token()
    {
        int port = host.Listen();
        bool decline = true;
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT,
            _ => Task.FromResult<HexLinkRights?>(decline ? null : HexLinkRights.View)));
        HexLinkInvite invite = host.Transport.ActiveInvite!;

        HexLinkPairResult declined = await ByAddress(port);
        Assert.False(declined.Paired);
        Assert.Same(invite, host.Transport.ActiveInvite);
        Assert.Empty(host.Trust.Known);
        Assert.Empty(joiner.Trust.Known);

        decline = false;
        HexLinkPairResult paired = await Pair(invite, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.None));
        Assert.True(paired.Paired, paired.Reason);
        Assert.Null(host.Transport.ActiveInvite);
    }

    [Fact]
    public async Task Only_a_few_devices_may_come_to_an_invitation_without_its_token()
    {
        int port = host.Listen();
        int asked = 0;
        bool decline = true;
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, _ =>
        {
            Interlocked.Increment(ref asked);
            return Task.FromResult<HexLinkRights?>(decline ? null : HexLinkRights.View);
        }));
        HexLinkInvite invite = host.Transport.ActiveInvite!;

        for (int i = 0; i < 3; i++)
            Assert.False((await ByAddress(port)).Paired);
        HexLinkPairResult fourth = await ByAddress(port);
        Assert.Equal("closed", fourth.Reason);
        Assert.Equal(3, asked);

        // The token is still good: whoever holds it was never the one being turned away
        Assert.Same(invite, host.Transport.ActiveInvite);
        decline = false;
        HexLinkPairResult paired = await Pair(invite, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.None));
        Assert.True(paired.Paired, paired.Reason);
    }

    [Fact]
    public async Task One_device_at_a_time_is_asked_about_by_the_code()
    {
        int port = host.Listen();
        var asking = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var decision = new TaskCompletionSource<HexLinkRights?>(TaskCreationOptions.RunContinuationsAsynchronously);
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, _ =>
        {
            asking.TrySetResult();
            return decision.Task;
        }));

        Task<HexLinkPairResult> first = ByAddress(port);
        await asking.Task.WaitAsync(HexLinkTestMachine.WAIT);
        using var other = new HexLinkTestMachine("Other");
        using var cancel = new CancellationTokenSource(HexLinkTestMachine.WAIT);
        HexLinkPairResult second = await other.Transport.Pair("127.0.0.1", port,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.None), cancel.Token);
        Assert.Equal("closed", second.Reason);

        decision.SetResult(HexLinkRights.View);
        Assert.True((await first).Paired);
        Assert.Null(host.Trust.Find(other.Device.Id));
    }

    // One invitation, one device: a token proved while somebody is being asked about by the code takes the invitation,
    // and the yes that comes after for the other counts for nothing
    [Fact]
    public async Task A_token_and_a_code_pairing_that_overlap_let_only_one_device_in()
    {
        int port = host.Listen();
        var byCode = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var codeDecision = new TaskCompletionSource<HexLinkRights?>(TaskCreationOptions.RunContinuationsAsynchronously);
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, shown =>
        {
            if (shown.Invited)
                return Task.FromResult<HexLinkRights?>(HexLinkRights.View);
            byCode.TrySetResult();
            return codeDecision.Task;
        }));
        HexLinkInvite invite = host.Transport.ActiveInvite!;

        Task<HexLinkPairResult> code = ByAddress(port);
        await byCode.Task.WaitAsync(HexLinkTestMachine.WAIT);

        using var other = new HexLinkTestMachine("Other");
        using var cancel = new CancellationTokenSource(HexLinkTestMachine.WAIT);
        HexLinkPairResult token = await other.Transport.Pair(string.Empty, invite.Port,
            _ => Task.FromResult<HexLinkRights?>(HexLinkRights.None), cancel.Token, invite);
        Assert.True(token.Paired, token.Reason);

        codeDecision.SetResult(HexLinkRights.View);
        HexLinkPairResult late = await code;
        Assert.False(late.Paired);
        Assert.NotNull(host.Trust.Find(other.Device.Id));
        Assert.Null(host.Trust.Find(joiner.Device.Id));
        Assert.Empty(joiner.Trust.Known);
        Assert.Single(host.Trust.Known);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task A_yes_by_the_code_counts_for_nothing_once_the_invitation_was_cancelled_or_replaced(bool replaced)
    {
        int port = host.Listen();
        var asking = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var decision = new TaskCompletionSource<HexLinkRights?>(TaskCreationOptions.RunContinuationsAsynchronously);
        Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, _ =>
        {
            asking.TrySetResult();
            return decision.Task;
        }));

        Task<HexLinkPairResult> code = ByAddress(port);
        await asking.Task.WaitAsync(HexLinkTestMachine.WAIT);
        if (replaced)
            Assert.True(host.Transport.OpenInvite([IPAddress.Loopback], HexLinkTestMachine.WAIT, _ => Task.FromResult<HexLinkRights?>(HexLinkRights.View)));
        else
            host.Transport.ClosePairing();
        HexLinkInvite? after = host.Transport.ActiveInvite;

        decision.SetResult(HexLinkRights.View);
        HexLinkPairResult result = await code;
        Assert.False(result.Paired);
        Assert.Empty(host.Trust.Known);
        Assert.Empty(joiner.Trust.Known);

        // The new invitation is untouched by the old one's late answer
        Assert.Equal(replaced, after is not null);
        Assert.Same(after, host.Transport.ActiveInvite);
    }

    private async Task<HexLinkPairResult> ByAddress(int port, Func<HexLinkPairing, Task<HexLinkRights?>>? ask = null)
    {
        using var cancel = new CancellationTokenSource(HexLinkTestMachine.WAIT);
        return await joiner.Transport.Pair("127.0.0.1", port, ask ?? (_ => Task.FromResult<HexLinkRights?>(HexLinkRights.None)), cancel.Token);
    }

    private async Task<HexLinkPairResult> Pair(HexLinkInvite invite, Func<HexLinkPairing, Task<HexLinkRights?>>? ask = null,
        HexLinkInviteRoute? overrideRoute = null)
    {
        using var cancel = new CancellationTokenSource(HexLinkTestMachine.WAIT);
        return await joiner.Transport.Pair(string.Empty, invite.Port, ask ?? (_ => Task.FromResult<HexLinkRights?>(null)),
            cancel.Token, invite, overrideRoute);
    }

    public void Dispose()
    {
        joiner.Dispose();
        host.Dispose();
    }
}
