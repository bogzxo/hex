using Hex.Core;
using Horizon.UI.Components;

namespace Hex.Tests;

public sealed class HexAgentTests
{
    [Theory]
    // Explicit attach runs a client. --mcp alone may start a window. Server launches stay in the application.
    [InlineData("--mcp", true)]
    [InlineData("--mcp-connect", true)]
    [InlineData("--mcp-connect --window", true)]
    [InlineData("--mcp-connect --background --mcp", true)]
    [InlineData("--mcp --window", false)]
    [InlineData("--mcp --selftest", false)]
    [InlineData("--background", false)]
    [InlineData("--background --mcp", false)]
    [InlineData("--mcp --background", false)]
    public void Bridge_mode_is_explicit_and_does_not_depend_on_stdin(string command, bool expected) =>
        Assert.Equal(expected, McpBridge.IsBridgeMode(command.Split(' ')));

    [Fact]
    public void Agent_hints_are_independent_dismissible_and_invalidated_by_typing()
    {
        var editor = new CodeEditor { Text = "one\ntwo" };
        editor.InlayHints = [new(0, 0, "parameter:")];
        editor.InlineHints = [new(0, "value = 1")];
        editor.AgentHints = [new("a", 0, 1, "An explanation"), new("b", 1, 2, "Another")];
        string? dismissed = null;
        editor.OnAgentHintDismissed = id => dismissed = id;
        Assert.True(editor.DismissAgentHint("a"));
        Assert.Equal("a", dismissed);
        Assert.Equal("b", Assert.Single(editor.AgentHints).Id);
        Assert.Single(editor.InlayHints);
        Assert.Single(editor.InlineHints);
        editor.Document.Insert("changed");
        Assert.Empty(editor.AgentHints);
        Assert.False(editor.DismissAgentHint("b"));
    }

    [Fact]
    public void Workspace_selection_uses_nearest_match_and_only_unambiguous_implicit_fallback()
    {
        string root = Path.GetFullPath("agent-workspace"), other = Path.GetFullPath("other-workspace");
        var parent = new McpListing(1, "pipe", "token", [root]);
        var child = new McpListing(2, "pipe", "token", [Path.Combine(root, "child")]);
        Assert.Equal(child, McpBridge.Select(Path.Combine(root, "child", "nested"), [parent, child], true));
        Assert.Null(McpBridge.Select(other, [parent], true));
        Assert.Equal(parent, McpBridge.Select(other, [parent], false));
        Assert.Null(McpBridge.Select(other, [parent, child], false));
    }

    [Fact]
    public void Empty_working_directory_and_empty_folder_argument_are_implicit()
    {
        Assert.Equal((null, false), McpBridge.FolderOf(["--mcp"], ""));
        Assert.Equal((null, false), McpBridge.FolderOf(["--mcp", "--folder", ""], ""));
        Assert.Equal((null, false), McpBridge.FolderOf(["--mcp", "--folder"], null));
        string missing = Path.Combine(Path.GetTempPath(), Guid.NewGuid().ToString("N"));
        Assert.Equal((null, false), McpBridge.FolderOf(["--mcp", "--folder", missing], missing));
        string temp = Path.TrimEndingDirectorySeparator(Path.GetTempPath());
        Assert.Equal((temp, false), McpBridge.FolderOf(["--mcp", "--folder", ""], temp));
        Assert.Equal((temp, true), McpBridge.FolderOf(["--mcp", "--folder", temp], null));

        var editor = new McpListing(1, "pipe", "token", [""]);
        Assert.Same(editor, McpBridge.Select(null, [editor], explicitFolder: false));
    }

    [Theory]
    [InlineData("/", false)]
    [InlineData(@"C:\", true)]
    [InlineData(@"\\server\share\", true)]
    public void Discovery_keeps_filesystem_roots(string root, bool windows)
    {
        if (OperatingSystem.IsWindows() != windows)
            return;

        var editor = new McpListing(1, "pipe", "token", [root]);
        Assert.Equal(root, McpDiscovery.NormalizeFolder(root));
        Assert.Same(editor, McpDiscovery.For(root, [editor]));
        Assert.Same(editor, McpDiscovery.For(Path.Combine(root, "workspace"), [editor]));
    }

    [Fact]
    public void Discovery_skips_invalid_paths_and_accepts_a_trailing_separator()
    {
        string folder = Path.GetFullPath("agent-workspace");
        string withSeparator = folder + Path.DirectorySeparatorChar;
        var editor = new McpListing(1, "pipe", "token", ["", "\0", withSeparator]);

        Assert.Null(McpDiscovery.NormalizeFolder(""));
        Assert.Equal(folder, McpDiscovery.NormalizeFolder(withSeparator));
        Assert.Null(McpDiscovery.For("", [editor]));
        Assert.Same(editor, McpDiscovery.For(Path.Combine(folder, "src"), [editor]));
    }

    [Fact]
    public async Task Concurrent_bridges_start_only_one_editor_and_recheck_after_lock()
    {
        string scope = Guid.NewGuid().ToString();
        int starts = 0;
        McpListing? published = null;
        using var ready = new ManualResetEventSlim();
        var calls = Enumerable.Range(0, 6).Select(_ => Task.Run(() =>
        {
            ready.Wait();
            return McpBridge.UnderLaunchLock(scope, () => published, () =>
            {
                Interlocked.Increment(ref starts);
                Thread.Sleep(50);
                return published = new McpListing(42, "pipe", "token", []);
            });
        })).ToArray();
        ready.Set();
        var results = await Task.WhenAll(calls);
        Assert.Equal(1, starts);
        Assert.All(results, listing => Assert.Equal(42, listing?.Pid));
    }
}
