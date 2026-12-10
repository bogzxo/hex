using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Dawn;
using Hex.Module.Link;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexLinkAuditFixesTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-link-audit-fixes-" + Guid.NewGuid().ToString("N"));

    public HexLinkAuditFixesTests() => Directory.CreateDirectory(folder);

    public void Dispose()
    {
        try { Directory.Delete(folder, recursive: true); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    [Theory]
    [InlineData("203.0.113.42", 47833, "203.0.113.42")]
    [InlineData("2001:db8::1", 47833, "2001:db8::1")]
    [InlineData("::ffff:203.0.113.42", 47833, "203.0.113.42")]
    [InlineData("Build.Example.COM.", 47833, "build.example.com")]
    [InlineData("my-server.internal", 47900, "my-server.internal")]
    [InlineData("192.168.1.20", 47833, "192.168.1.20")]
    [InlineData("100.80.1.2", 47833, "100.80.1.2")]
    public void Endpoint_accepts_public_ips_dns_hostnames_and_private_ips(string host, int port, string expectedHost)
    {
        HexLinkEndpoint? endpoint = HexLinkRedial.Endpoint(host, port);
        Assert.Equal(new HexLinkEndpoint(expectedHost, port), endpoint);
    }

    [Theory]
    [InlineData(null, 47833)]
    [InlineData("", 47833)]
    [InlineData("   ", 47833)]
    [InlineData("0.0.0.0", 47833)]
    [InlineData("::", 47833)]
    [InlineData("224.0.0.1", 47833)]
    [InlineData("255.255.255.255", 47833)]
    [InlineData("ff02::1", 47833)]
    [InlineData("localhost", 47833)]
    [InlineData("api.localhost", 47833)]
    [InlineData("999.999.999.999", 47833)]
    [InlineData("12345", 47833)]
    [InlineData("bad host", 47833)]
    [InlineData("-bad.example.com", 47833)]
    [InlineData("[::1]", 47833)]
    [InlineData("fe80::1%12", 47833)]
    [InlineData("203.0.113.42", 0)]
    [InlineData("203.0.113.42", 70000)]
    public void Endpoint_rejects_unspecified_multicast_localhost_and_malformed_hosts(string? host, int port)
    {
        Assert.Null(HexLinkRedial.Endpoint(host, port));
    }

    [Fact]
    public void Public_ip_and_dns_routes_preserve_lan_vpn_preference_order_and_survive_reloads()
    {
        string trustFolder = Path.Combine(folder, "trust");
        Directory.CreateDirectory(trustFolder);
        var trust = new HexLinkTrust(trustFolder);
        var dnsRoute = new HexLinkEndpoint("Remote.Example.com", 47833);
        HexLinkEndpoint normalizedDns = HexLinkRedial.Endpoint(dnsRoute.Host, dnsRoute.Port)!.Value;
        var publicIp = new HexLinkEndpoint("203.0.113.42", 47833);
        var lan = new HexLinkEndpoint("192.168.1.30", 47833);
        var vpn = new HexLinkEndpoint("100.80.122.37", 47833);

        HexLinkDevice peer = HexLinkTestKit.DeviceB;
        HexLinkKnown known = trust.Add(peer, HexLinkRights.View, normalizedDns.Host, normalizedDns.Port);
        Assert.True(trust.SetRoute(peer.Id, normalizedDns));

        var reloadedTrust = new HexLinkTrust(trustFolder);
        HexLinkKnown? reloadedKnown = reloadedTrust.Find(peer.Id);
        Assert.NotNull(reloadedKnown);
        Assert.Equal(normalizedDns, reloadedKnown.PreferredRoute);

        // Automatic routing preserves LAN first, then VPN, then public IP / DNS.
        HexLinkKnown autoKnown = known with { PreferredRoute = null };
        Assert.Equal(
            [lan, vpn, normalizedDns, publicIp],
            LinkController.LinkDialRoutes(autoKnown, [], [publicIp, vpn, lan]));

        // Last linked endpoint leads, followed by LAN, VPN, then public/DNS.
        Assert.Equal(
            [publicIp, lan, vpn, normalizedDns],
            LinkController.LinkDialRoutes(autoKnown, [], [publicIp, vpn, lan], publicIp));

        // Redial persistence retains public IP and DNS endpoints across Open/Save.
        string redialFolder = Path.Combine(folder, "redial");
        Directory.CreateDirectory(redialFolder);
        var redial = new HexLinkRedial();
        redial.Open(redialFolder, [peer.Id]);
        redial.Remember(peer.Id, [publicIp, normalizedDns]);
        redial.Linked(peer.Id, normalizedDns);
        redial.Clear();
        redial.Open(redialFolder, [peer.Id]);
        Assert.Equal([normalizedDns, publicIp], redial.Addresses(peer.Id));
        Assert.Equal(normalizedDns, redial.LastLinked(peer.Id));

        // AdvertisedBy handles public IP and DNS observed addresses without throwing, while still filtering public/loopback advertised claims.
        JsonObject advertisement = HexLinkRedial.Advertisement(47900, ["192.168.1.50", "8.8.8.8", "127.0.0.1"]);
        HexLinkEndpoint[] advertisedFromPublic = HexLinkRedial.AdvertisedBy(advertisement, "203.0.113.42");
        Assert.Equal([new HexLinkEndpoint("203.0.113.42", 47900), new HexLinkEndpoint("192.168.1.50", 47900)], advertisedFromPublic);

        HexLinkEndpoint[] advertisedFromDns = HexLinkRedial.AdvertisedBy(advertisement, "remote.example.com");
        Assert.Equal([new HexLinkEndpoint("remote.example.com", 47900), new HexLinkEndpoint("192.168.1.50", 47900)], advertisedFromDns);
    }

    [Fact]
    public void Manage_right_toggles_and_presets_preserve_or_clear_cleanly()
    {
        Assert.Equal(
            HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Manage,
            LinkController.LinkRightsToggled(HexLinkRights.View, HexLinkRights.Manage, true));

        Assert.Equal(
            HexLinkRights.View | HexLinkRights.Steer,
            LinkController.LinkRightsToggled(HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Manage, HexLinkRights.Manage, false));

        Assert.Equal(
            HexLinkRights.View,
            LinkController.LinkRightsToggled(HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Manage, HexLinkRights.Steer, false));

        HexLinkRights withManage = HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Edit | HexLinkRights.Manage;
        Assert.Equal(
            withManage,
            LinkController.LinkPresetApply(HexLinkPreset.Custom, withManage, inviting: true, agentsTick: false));
        Assert.Equal(
            withManage,
            LinkController.LinkPresetApply(HexLinkPreset.Worker, withManage, inviting: false, agentsTick: false));
        Assert.Equal(
            withManage,
            LinkController.LinkPresetApply(HexLinkPreset.Collaborator, withManage, inviting: true, agentsTick: true));
        Assert.Equal(
            HexLinkRights.View,
            LinkController.LinkPresetApply(HexLinkPreset.Viewer, withManage, inviting: true, agentsTick: false));

        Assert.Equal("Manage agents", HexLinkData.Readable("manage"));
        Assert.Equal(
            HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Manage,
            LinkController.LinkPairRights(view: true, steer: true, edit: false, predict: false, ports: false, ai: false, manage: true));
    }

    [Fact]
    public void IsKnownSource_normalizes_ipv4_mapped_ipv6_addresses_on_both_sides()
    {
        string machineFolder = Path.Combine(folder, "known-source");
        HexLinkIdentity identity = HexLinkIdentity.LoadOrCreate(machineFolder, "Host", fileOnly: true);
        var trust = new HexLinkTrust(machineFolder);
        trust.Add(HexLinkTestKit.DeviceB, HexLinkRights.View, "192.168.1.30", 47833);
        trust.Add(HexLinkTestKit.DeviceC, HexLinkRights.View, "::ffff:10.0.0.44", 47833);
        using var transport = new HexLinkTransport(identity, trust);

        Assert.True(transport.IsKnownSource(IPAddress.Parse("192.168.1.30")));
        Assert.True(transport.IsKnownSource(IPAddress.Parse("::ffff:192.168.1.30")));
        Assert.True(transport.IsKnownSource(IPAddress.Parse("10.0.0.44")));
        Assert.True(transport.IsKnownSource(IPAddress.Parse("::ffff:10.0.0.44")));
        Assert.False(transport.IsKnownSource(IPAddress.Parse("::ffff:192.168.1.99")));
    }

    [Fact]
    public void LinkPlainRights_displays_standalone_predict_ai_and_manage_accurately()
    {
        string predict = LinkController.LinkPlainRights(HexLinkRights.Predict, yours: true);
        Assert.NotEqual(string.Empty, predict);
        Assert.Equal(
            DawnScene.Said("link.plain_predict", ("owner", DawnScene.Said("link.plain_owner_yours"))),
            predict);

        string ai = LinkController.LinkPlainRights(HexLinkRights.Ai, yours: false);
        Assert.NotEqual(string.Empty, ai);
        Assert.Equal(
            DawnScene.Said("link.plain_ai", ("owner", DawnScene.Said("link.plain_owner_theirs"))),
            ai);

        string managed = LinkController.LinkPlainRights(HexLinkRights.View | HexLinkRights.Steer | HexLinkRights.Manage, yours: true);
        Assert.Contains("manage ", managed, StringComparison.Ordinal);

        Assert.Equal(string.Empty, LinkController.LinkPlainRights(HexLinkRights.None, yours: true));
        Assert.Equal(string.Empty, LinkController.LinkPlainRights(HexLinkRights.Manage, yours: true));
    }

    [Fact]
    public void Discovery_caps_and_prunes_hosts_cache_and_refreshes_socket_cleanly()
    {
        using var discovery = new HexLinkDiscovery();
        for (int i = 0; i < HexLinkDiscovery.MOST_HOSTS + 100; i++)
        {
            var spam = new HexLinkDnsMessage(0, true, [],
                [new HexLinkDnsRecord($"spam-{i}.local", HexLinkDns.A, 120) { Address = IPAddress.Parse($"192.168.{(i >> 8) & 0xFF}.{i & 0xFF}") }],
                []);
            discovery.Hear(spam, IPAddress.Parse("192.168.1.1"));
        }
        Assert.Equal(HexLinkDiscovery.MOST_HOSTS, discovery.HostCount);

        HexLinkAnnouncement peer = HexLinkAnnouncement.Of("RealPeer", "ABCD1234" + new string('0', 56), 47833, [IPAddress.Parse("192.168.1.55")]);
        HexLinkDnsMessage answer = HexLinkDiscovery.AnswerTo(
            new HexLinkDnsMessage(0, false, [new HexLinkDnsQuestion(HexLinkDiscovery.SERVICE, HexLinkDns.PTR)], [], []), peer)!;
        discovery.Hear(answer, IPAddress.Parse("192.168.1.55"));
        Assert.Equal(HexLinkDiscovery.MOST_HOSTS, discovery.HostCount);
        HexLinkNearby found = Assert.Single(discovery.Found);
        Assert.Equal([IPAddress.Parse("192.168.1.55")], found.Addresses);

        int socketsCreated = 0;
        using var refreshable = new HexLinkDiscovery
        {
            BindPort = 0,
            SocketFactory = () =>
            {
                Interlocked.Increment(ref socketsCreated);
                return new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            }
        };
        Assert.True(refreshable.Browse());
        Assert.Equal(1, Volatile.Read(ref socketsCreated));
        refreshable.Refresh();
        Assert.Equal(2, Volatile.Read(ref socketsCreated));
        Assert.Null(refreshable.Off);
    }

    [Fact]
    public void Ports_allow_lan_accepts_private_ranges_and_rejects_public_or_dns_hosts()
    {
        using var ports = new HexLinkPorts();
        Assert.False(ports.Share("rfc1918-10", 8080, "10.0.0.5", allowLan: true).IsLoopback);
        Assert.False(ports.Share("rfc1918-172", 8081, "172.16.0.5", allowLan: true).IsLoopback);
        Assert.False(ports.Share("rfc1918-192", 8082, "192.168.1.5", allowLan: true).IsLoopback);
        Assert.False(ports.Share("link-local-4", 8083, "169.254.10.20", allowLan: true).IsLoopback);
        Assert.False(ports.Share("ula-6", 8084, "fd00::1", allowLan: true).IsLoopback);
        Assert.False(ports.Share("link-local-6", 8085, "fe80::1", allowLan: true).IsLoopback);

        Assert.Throws<ArgumentException>(() => ports.Share("pub-8", 80, "8.8.8.8", allowLan: true));
        Assert.Throws<ArgumentException>(() => ports.Share("pub-test", 80, "203.0.113.10", allowLan: true));
        Assert.Throws<ArgumentException>(() => ports.Share("pub-6", 80, "2001:4860:4860::8888", allowLan: true));
        Assert.Throws<ArgumentException>(() => ports.Share("dns", 80, "example.com", allowLan: true));
        Assert.Throws<ArgumentException>(() => ports.Share("unspec", 80, "0.0.0.0", allowLan: true));
    }

    [Fact]
    public async Task Ports_close_tears_down_active_tunnels_and_counts_connections_per_share()
    {
        using LinkedPair pair = await LinkedPair.Up(HexLinkRights.View | HexLinkRights.Ports);
        using var echoA = new LoopbackEcho();
        using var echoB = new LoopbackEcho();

        HexLinkShare shareA = pair.A.Ports!.Share("alpha", echoA.Port);
        HexLinkShare shareB = pair.A.Ports!.Share("beta", echoB.Port);
        HexLinkOpenedPort openedA = await pair.B.Ports!.OpenAsync(pair.PeerA, "alpha");
        HexLinkOpenedPort openedB = await pair.B.Ports!.OpenAsync(pair.PeerA, "beta");

        using var clientA1 = new TcpClient();
        using var clientA2 = new TcpClient();
        using var clientB = new TcpClient();
        await clientA1.ConnectAsync(IPAddress.Loopback, openedA.LocalPort).WaitAsync(TimeSpan.FromSeconds(10));
        await clientA2.ConnectAsync(IPAddress.Loopback, openedA.LocalPort).WaitAsync(TimeSpan.FromSeconds(10));
        await clientB.ConnectAsync(IPAddress.Loopback, openedB.LocalPort).WaitAsync(TimeSpan.FromSeconds(10));

        await clientA1.GetStream().WriteAsync(new byte[] { 11 });
        await clientA2.GetStream().WriteAsync(new byte[] { 22 });
        await clientB.GetStream().WriteAsync(new byte[] { 33 });
        Assert.Equal(11, await ReadByteAsync(clientA1));
        Assert.Equal(22, await ReadByteAsync(clientA2));
        Assert.Equal(33, await ReadByteAsync(clientB));

        IReadOnlyList<HexLinkOpenedPort> openNow = pair.B.Ports.Open;
        Assert.Equal(2, openNow.Single(item => item.ShareId == shareA.Id).Connections);
        Assert.Equal(1, openNow.Single(item => item.ShareId == shareB.Id).Connections);

        Assert.True(pair.B.Ports.Close(pair.PeerA.Device.Id, shareA.Id));
        Assert.Equal(0, await clientA1.GetStream().ReadAsync(new byte[1]).AsTask().WaitAsync(TimeSpan.FromSeconds(10)));
        Assert.Equal(0, await clientA2.GetStream().ReadAsync(new byte[1]).AsTask().WaitAsync(TimeSpan.FromSeconds(10)));
        Assert.True(HexLinkTestKit.Eventually(() => pair.LinkB.PeerOf(HexLinkTestKit.DeviceA.Id)?.Tunnels?.UsingFor(shareA.Id) == 0));

        await clientB.GetStream().WriteAsync(new byte[] { 44 });
        Assert.Equal(44, await ReadByteAsync(clientB));
        Assert.Equal(1, pair.LinkB.PeerOf(HexLinkTestKit.DeviceA.Id)!.Tunnels!.UsingFor(shareB.Id));
    }

    [Fact]
    public void Session_tell_does_not_deadlock_under_non_reentrant_synchronization_context()
    {
        var (a, b) = HexLinkTestKit.Sessions();
        var received = new ManualResetEventSlim(false);
        b.Told = (method, _) =>
        {
            if (method == "test/ping")
                received.Set();
        };
        a.Start();
        b.Start();
        SynchronizationContext? previous = SynchronizationContext.Current;
        try
        {
            // Simulate a blocked UI SynchronizationContext where synchronous Post callbacks do not drain until Tell returns.
            SynchronizationContext.SetSynchronizationContext(new BlockedSyncContext());
            Assert.True(a.Tell("test/ping", new JsonObject()));
            Assert.True(received.Wait(TimeSpan.FromSeconds(5)));
        }
        finally
        {
            SynchronizationContext.SetSynchronizationContext(previous);
            a.Dispose();
            b.Dispose();
        }
    }

    private static async Task<int> ReadByteAsync(TcpClient client)
    {
        byte[] buffer = new byte[1];
        int read = await client.GetStream().ReadAsync(buffer).AsTask().WaitAsync(TimeSpan.FromSeconds(10));
        return read == 1 ? buffer[0] : -1;
    }

    private sealed class BlockedSyncContext : SynchronizationContext
    {
        public override void Post(SendOrPostCallback d, object? state)
        {
            // Intentionally drop/defer to verify Tell does not depend on posting back to the caller context.
        }
    }

    private sealed class LoopbackEcho : IDisposable
    {
        private readonly TcpListener listener = new(IPAddress.Loopback, 0);
        private readonly CancellationTokenSource stop = new();

        public LoopbackEcho()
        {
            listener.Start();
            _ = Task.Run(async () =>
            {
                try
                {
                    while (!stop.IsCancellationRequested)
                    {
                        TcpClient client = await listener.AcceptTcpClientAsync(stop.Token);
                        _ = Task.Run(async () =>
                        {
                            using (client)
                            {
                                try
                                {
                                    NetworkStream stream = client.GetStream();
                                    byte[] buffer = new byte[4096];
                                    int read;
                                    while ((read = await stream.ReadAsync(buffer, stop.Token)) > 0)
                                        await stream.WriteAsync(buffer.AsMemory(0, read), stop.Token);
                                }
                                catch (Exception) { }
                            }
                        });
                    }
                }
                catch (Exception) { }
            });
        }

        public int Port => ((IPEndPoint)listener.LocalEndpoint).Port;

        public void Dispose()
        {
            stop.Cancel();
            listener.Stop();
        }
    }
}
