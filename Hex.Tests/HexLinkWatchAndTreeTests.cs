using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using Hex.Core;
using Hex.Core.Git;
using static Hex.Tests.HexLinkTestKit;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexLinkWatchAndTreeTests : IDisposable
{
    private readonly string root = Path.Combine(Path.GetTempPath(), "hexlink-watch-tree", Guid.NewGuid().ToString("N"));

    public HexLinkWatchAndTreeTests() => Directory.CreateDirectory(root);

    public void Dispose()
    {
        try { Directory.Delete(root, true); } catch (Exception) { }
    }

    [Fact]
    public async Task HexLinkWatch_stays_idle_when_empty_and_stops_polling_after_last_remove()
    {
        string file = Path.Combine(root, "a.txt");
        File.WriteAllText(file, "v1");
        int polls = 0;
        using var watch = new HexLinkWatch((_, _) => { }, TimeSpan.FromMilliseconds(20), (_, _) =>
        {
            Interlocked.Increment(ref polls);
            return (false, null);
        });

        await Task.Delay(120);
        Assert.Equal(0, watch.Count);
        Assert.Equal(0, Volatile.Read(ref polls));

        Assert.True(watch.Add("work/a.txt", file, out _));
        Assert.Equal(1, watch.Count);
        Assert.True(Eventually(() => Volatile.Read(ref polls) >= 2));

        watch.Remove("work/a.txt");
        Assert.Equal(0, watch.Count);
        int afterRemove = Volatile.Read(ref polls);
        await Task.Delay(120);
        Assert.True(Volatile.Read(ref polls) <= afterRemove + 1);
    }

    [Fact]
    public async Task HexLinkWatch_never_invokes_callback_after_dispose()
    {
        string file = Path.Combine(root, "watched.txt");
        File.WriteAllText(file, "one");
        using var inPoll = new ManualResetEventSlim(false);
        using var releasePoll = new ManualResetEventSlim(false);
        int callbacksAfterDispose = 0;
        int disposedFlag = 0;

        var watch = new HexLinkWatch((_, _) =>
        {
            if (Volatile.Read(ref disposedFlag) != 0)
                Interlocked.Increment(ref callbacksAfterDispose);
        }, TimeSpan.FromMilliseconds(15), (_, _) =>
        {
            inPoll.Set();
            releasePoll.Wait(TimeSpan.FromSeconds(5));
            return (true, "new-hash");
        });

        // First call during Add: allow immediately, then block the timer poll.
        releasePoll.Set();
        Assert.True(watch.Add("work/watched.txt", file, out _));
        releasePoll.Reset();
        inPoll.Reset();

        Assert.True(inPoll.Wait(TimeSpan.FromSeconds(5)));
        Task disposing = Task.Run(() =>
        {
            Volatile.Write(ref disposedFlag, 1);
            watch.Dispose();
        });
        await Task.Delay(30);
        releasePoll.Set();
        await disposing.WaitAsync(TimeSpan.FromSeconds(5));

        Assert.Equal(0, Volatile.Read(ref callbacksAfterDispose));
        Assert.False(watch.Add("work/other.txt", file, out _));
        watch.Remove("work/watched.txt");
    }

    [Fact]
    public async Task HexLinkTreeWatch_handles_concurrent_unsee_and_look_and_safe_dispose()
    {
        string work = Path.Combine(root, "work");
        Directory.CreateDirectory(work);
        string file = Path.Combine(work, "item.txt");
        File.WriteAllText(file, "initial");

        var tree = new HexLinkTree(new HexLinkFolder("work", work));
        var seen = new ConcurrentQueue<HexLinkTreeChange>();
        int callbackAfterDispose = 0;
        int disposedFlag = 0;
        var watch = new HexLinkTreeWatch(tree, batch =>
        {
            if (Volatile.Read(ref disposedFlag) != 0)
                Interlocked.Increment(ref callbackAfterDispose);
            foreach (HexLinkTreeChange change in batch)
                seen.Enqueue(change);
        }, TimeSpan.FromMilliseconds(15), TimeSpan.FromSeconds(30));

        watch.Seed(tree.Manifest());

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        Task unseeing = Task.Run(() =>
        {
            for (int i = 0; i < 100 && !cts.IsCancellationRequested; i++)
            {
                watch.Unsee("work/item.txt");
                Thread.SpinWait(50);
            }
        }, cts.Token);

        for (int i = 0; i < 15; i++)
        {
            File.WriteAllText(file, $"step-{i}");
            await watch.Flush(cts.Token);
        }
        await unseeing;

        // Dispose while a flush is blocked behind an exclusive publication fence.
        await using (await HexLinkPublicationFence.ForRoot(tree.Root).EnterExclusive(HexLinkFenceKind.Publication, cts.Token))
        {
            File.WriteAllText(file, "blocked-write");
            Task blockedFlush = watch.Flush(cts.Token);
            await Task.Delay(30);
            Volatile.Write(ref disposedFlag, 1);
            watch.Dispose();
            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => blockedFlush.WaitAsync(TimeSpan.FromSeconds(5)));
        }

        Assert.Equal(0, Volatile.Read(ref callbackAfterDispose));
        Assert.NotEmpty(seen);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => watch.Flush(CancellationToken.None));
    }

    [Fact]
    public async Task HexLinkProvision_missing_local_checkout_file_reports_conflict_skip_instead_of_crashing()
    {
        if (HexLinkGit.Why() is not null)
            return;

        using var pair = await LinkedPair.Up(HexLinkRights.View);
        string host = pair.A.Work;
        Git(host, "init", "-q", "-b", "development");
        Git(host, "config", "core.autocrlf", "false");
        Git(host, "config", "user.email", "test@example.com");
        Git(host, "config", "user.name", "Test");
        File.WriteAllText(Path.Combine(host, "keep.txt"), "kept\n");
        File.WriteAllText(Path.Combine(host, "tracked.txt"), "committed\n");
        Git(host, "add", ".");
        Git(host, "commit", "-qm", "Initial");
        File.WriteAllText(Path.Combine(host, "tracked.txt"), "host dirty\n");

        string destination = Path.Combine(pair.B.Root, "missing-checkout-file");
        string journal = Path.Combine(pair.B.Root, "journal.json");
        int deleted = 0;
        HexLinkProvisionResult result = await HexLinkProvision.Get(pair.PeerA, destination, journal,
            new InlineProgress(progress =>
            {
                if (progress is { Phase: HexLinkProvisionPhase.Files, FilesDone: 0 } && Interlocked.Exchange(ref deleted, 1) == 0)
                    File.Delete(Path.Combine(destination, "tracked.txt"));
            }), CancellationToken.None);

        Assert.Equal(1, deleted);
        HexLinkProvisionSkip skip = Assert.Single(result.Skipped, entry => entry.Path == "tracked.txt");
        Assert.True(skip.File);
        Assert.Contains("changed since it was read", skip.Reason, StringComparison.OrdinalIgnoreCase);
        Assert.Equal("kept\n", File.ReadAllText(Path.Combine(destination, "keep.txt")).Replace("\r\n", "\n"));

        static void Git(string folder, params string[] args)
        {
            GitResult git = GitProcess.Run(folder, args, patience: TimeSpan.FromMinutes(2));
            Assert.True(git.Ok, git.Error);
        }
    }

    [Fact]
    public async Task HexLinkPeer_send_handles_null_content_items_and_falls_back_when_from_person_rejected()
    {
        var (a, b) = HexLinkTestKit.Sessions();
        var calls = new List<JsonObject>();
        b.Requested = (method, parameters, _) =>
        {
            if (method == "link/hello")
            {
                return Task.FromResult<JsonNode?>(new JsonObject
                {
                    ["protocol"] = HexLinkHost.PROTOCOL,
                    ["device"] = HexLinkData.DeviceJson(HexLinkTestKit.DeviceB),
                    ["granted"] = (int)(HexLinkRights.View | HexLinkRights.Steer),
                    ["workspace"] = new JsonObject { ["name"] = "Test", ["folders"] = new JsonArray(), ["repositories"] = new JsonArray() }
                });
            }

            if (method == "tools/call")
            {
                JsonObject args = parameters["arguments"]!.AsObject();
                calls.Add((JsonObject)args.DeepClone());
                if (args.ContainsKey("from_person"))
                {
                    return Task.FromResult<JsonNode?>(new JsonObject
                    {
                        ["isError"] = true,
                        ["content"] = new JsonArray(null, new JsonObject { ["type"] = "text", ["text"] = "unknown field from_person" })
                    });
                }

                return Task.FromResult<JsonNode?>(new JsonObject
                {
                    ["isError"] = false,
                    ["content"] = new JsonArray(null, new JsonObject { ["type"] = "text", ["text"] = "ok" })
                });
            }

            return Task.FromResult<JsonNode?>(new JsonObject());
        };

        a.Start();
        b.Start();
        using var peer = new HexLinkPeer(a, HexLinkTestKit.DeviceA);
        await peer.Hello();

        McpToolResult result = await peer.Send(7, "hello", person: true);
        Assert.False(result.IsError);
        Assert.Equal("ok", result.AllText());
        Assert.Equal(2, calls.Count);
        Assert.True(calls[0]["from_person"]?.GetValue<bool>());
        Assert.False(calls[1].ContainsKey("from_person"));

        // Disposal prevents new coalesce timers from starting and cancels workspace refresh cleanly.
        peer.Dispose();
        peer.QueueSyncReport(static () => []);
        peer.Told("workspace/changed", new JsonObject());
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => peer.RefreshWorkspace());
    }

    private sealed class InlineProgress(Action<HexLinkProvisionProgress> report) : IProgress<HexLinkProvisionProgress>
    {
        public void Report(HexLinkProvisionProgress value) => report(value);
    }
}
