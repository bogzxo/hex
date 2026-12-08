using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core.Modules;
using Horizon.UI.Components;

namespace Hex.Dawn;

// The self test of the MCP server. It's put up in this Hex, a client comes in at its pipe's door with the token from its
// file the way Hex --mcp does, and calls the tools the way an agent would, a screenshot, the list of what's on screen,
// a click on the File menu, typing into a file it opened, a command, the problems of a file that doesn't parse, waiting,
// and each time what the editor really did is checked, not only what the tool said.
internal sealed partial class DawnScene
{
    private void TestMcp(HexPointerScript test)
    {
        string mcpFile = Path.Combine(testFolder, "selftest_mcp.hor"), mcpBroken = Path.Combine(testFolder, "selftest_mcp_broken.hor");
        HexMcpTestClient? client = null;
        McpListing? listing = null;
        Task<JsonObject>? answer = null;
        string? refused = null;

        // A call made and waited for, the answer in answer for the checks after it
        void Ask(string tool, JsonObject? arguments = null, float timeout = 15.0f)
        {
            test.Run(() => answer = client?.Call(tool, arguments));
            test.WaitFor(() => answer?.IsCompleted != false, timeout);
        }

        string Answered() => HexMcpTestClient.TextOf(answer);

        test.Run(() =>
        {
            // A dialog an earlier part left up takes every click, the File menu's too, which is what it should do
            chrome.Dialog?.Close();
            File.WriteAllText(mcpFile, "let speed = 3;\nlet names = {\n    first: \"one\"\n};\n");
            File.WriteAllText(mcpBroken, "let = 3;\n");
            StartMcp();
            listing = McpDiscovery.Of(System.Environment.ProcessId);
        });
        test.Check("mcp: the server is up, its file in the settings folder says its pipe and a token", () =>
            listing is { Token.Length: 64 } && listing.Pipe == McpDiscovery.PipeOf(System.Environment.ProcessId) && File.Exists(Path.Combine(McpDiscovery.Folder, $"{listing.Pid}.json")));

        Task<JsonNode?>? batchReply = null;
        test.Run(() => batchReply = MakeMcpServer(null).HandleLine("""[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":2,"method":"tools/list"}]"""));
        test.WaitFor(() => batchReply?.IsCompleted == true, 5);
        test.Check("mcp: batch JSON serializes with reflection disabled in native builds", () =>
            !System.Text.Json.JsonSerializer.IsReflectionEnabledByDefault
            && batchReply is { IsCompletedSuccessfully: true }
            && JsonNode.Parse(batchReply.Result!.ToJsonString()) is JsonArray { Count: 2 } batch
            && batch[0]!["result"] is JsonObject { Count: 0 }
            && batch[1]!["result"]!["tools"] is JsonArray { Count: > 0 });

        // The wrong token isn't let in, the right one is, off the editor's thread as a client would be
        Task<HexMcpTestClient?>? connecting = null;
        test.Run(() => connecting = Task.Run(() =>
        {
            using (HexMcpTestClient.Connect(listing!, "not the token", out refused)) { }
            return HexMcpTestClient.Connect(listing!, listing!.Token, out _);
        }));
        test.WaitFor(() => connecting?.IsCompleted == true, 10.0f);
        test.Run(() => client = connecting!.IsCompletedSuccessfully ? connecting.Result : null);
        test.Check("mcp: a client with the wrong token is turned away and one with the right token gets in", () => refused is not null && client is not null);

        test.Run(() => answer = client?.Request("initialize", new JsonObject
        {
            ["protocolVersion"] = "2025-03-26",
            ["capabilities"] = new JsonObject(),
            ["clientInfo"] = new JsonObject { ["name"] = "selftest", ["version"] = "1" }
        }));
        test.WaitFor(() => answer?.IsCompleted != false, 10.0f);
        test.Run(() => client?.Notify("notifications/initialized"));
        test.WaitFor(() => McpClients == 1 && mcpItem.IsVisible?.Invoke() == true, 3.0f);
        test.Check("mcp: initialize settles on the older version the client asked for, and the status bar says an agent is in", () =>
            answer is { IsCompletedSuccessfully: true } && answer.Result["result"]?["protocolVersion"]?.GetValue<string>() == "2025-03-26"
            && answer.Result["result"]?["serverInfo"]?["name"]?.GetValue<string>() == "hex" && McpClients == 1 && mcpItem.IsVisible?.Invoke() == true
            && mcpItem.Text.Contains(Hex.Shell.HexText.Get("mcp.status"), StringComparison.Ordinal));
        test.Check("mcp: initialize tells agents which graphics syntax and tool are available", () =>
            answer is { IsCompletedSuccessfully: true }
            && answer.Result["result"]?["instructions"]?.GetValue<string>() is { } instructions
            && instructions.Contains("```svg", StringComparison.Ordinal)
            && instructions.Contains("benchmark results", StringComparison.Ordinal)
            && instructions.Contains("hex_show_graphic", StringComparison.Ordinal));

        test.Run(() => answer = client?.Request("tools/list"));
        test.WaitFor(() => answer?.IsCompleted != false, 10.0f);
        test.Check("mcp: tools/list has every tool, each with an object schema", () =>
            answer is { IsCompletedSuccessfully: true } && answer.Result["result"]?["tools"] is JsonArray tools && tools.Count == McpTools.Tools.Count
            && tools.All(tool => tool?["inputSchema"]?["type"]?.GetValue<string>() == "object" && tool["name"]!.GetValue<string>().StartsWith("hex_", StringComparison.Ordinal)));

        Ask("hex_screenshot", new JsonObject { ["scale"] = 0.25 });
        test.Check("mcp: a screenshot is a PNG of the window, a quarter of its size", () =>
            answer is { IsCompletedSuccessfully: true } && answer.Result["result"]?["content"] is JsonArray content
            && content.FirstOrDefault(item => item?["type"]?.GetValue<string>() == "image") is { } image
            && Convert.FromBase64String(image["data"]!.GetValue<string>()) is var png && png.Length > 1000 && png[1] == (byte)'P' && png[2] == (byte)'N' && png[3] == (byte)'G'
            && Answered().Contains($"{Engine.WindowManager.ViewportSize.X:0}x{Engine.WindowManager.ViewportSize.Y:0}", StringComparison.Ordinal));

        // With no scale said, a big window comes no bigger than a model looks at, the answer saying by how much
        Ask("hex_screenshot");
        test.Check("mcp: a screenshot with no scale said is 1600 pixels at the most on its longer side, and says its scale", () =>
            answer is { IsCompletedSuccessfully: true } && answer.Result["result"]?["content"] is JsonArray content
            && content.Any(item => item?["type"]?.GetValue<string>() == "image")
            && System.Text.RegularExpressions.Regex.Match(Answered(), @"This is the whole window, (\d+)x(\d+)") is { Success: true } shown
            && Math.Max(int.Parse(shown.Groups[1].Value), int.Parse(shown.Groups[2].Value)) <= 1600
            && (Math.Max(Engine.WindowManager.ViewportSize.X, Engine.WindowManager.ViewportSize.Y) <= 1600 || Answered().Contains("shown at", StringComparison.Ordinal)));

        Ask("hex_ui_tree", new JsonObject { ["interactive"] = true });
        test.Check("mcp: the ui tree lists the menu bar's titles and the status bar's items with ids", () =>
            Answered() is var tree && tree.Contains("MenuTitle \"File\"", StringComparison.Ordinal) && tree.Contains(" StatusItem ", StringComparison.Ordinal)
            && System.Text.RegularExpressions.Regex.IsMatch(tree, @"\bc\d+ "));

        // A click on the File title opens its menu, a real click of the agent's pointer, and Escape shuts it
        Ask("hex_click", new JsonObject { ["text"] = "File" });
        test.Run(() =>
        {
            if (menu.OpenMenu?.Title != "File")
                Console.WriteLine($"[Hex self-test]   the click said {Answered()}");
        });
        test.Check("mcp: clicking File by its text opens the File menu", () => menu.OpenMenu?.Title == "File" && !HexMcpTestClient.Failed(answer));
        Ask("hex_key", new JsonObject { ["keys"] = "Escape" });
        test.Check("mcp: Escape shuts it again", () => menu.OpenMenu is null);

        Ask("hex_open", new JsonObject { ["path"] = mcpFile, ["line"] = 4, ["column"] = 3 });
        test.Check("mcp: open puts the file up at the line asked for", () =>
            document.Path is { } open && PlatformPaths.Same(open, mcpFile) && code.Document.Caret == new UITextPosition(3, 2) && !HexMcpTestClient.Failed(answer));

        Ask("hex_type", new JsonObject { ["text"] = "\nlet typed = 7;" });
        test.Check("mcp: typing goes into the code at the caret, as if typed", () => code.Text.Contains("};\nlet typed = 7;", StringComparison.Ordinal) && document.Modified);

        Ask("hex_editor", new JsonObject { ["start_line"] = 5, ["end_line"] = 5 });
        test.Check("mcp: the editor tool reads the line back with the caret", () => Answered().Contains("let typed = 7;", StringComparison.Ordinal) && Answered().Contains("Ln 5, Col 15", StringComparison.Ordinal));

        Ask("hex_outline");
        test.Check("mcp: the outline has what the file declares, the typed line too", () => Answered().Contains("speed", StringComparison.Ordinal) && Answered().Contains("typed", StringComparison.Ordinal));

        // A shortcut through the engine's keyboard, saving the file
        Ask("hex_key", new JsonObject { ["keys"] = "Ctrl+S" });
        test.WaitFor(() => !document.Modified, 3.0f);
        test.Check("mcp: Ctrl+S pressed by the agent saves the file", () => !document.Modified && File.ReadAllText(mcpFile).Contains("let typed = 7;", StringComparison.Ordinal));

        Ask("hex_run_command", new JsonObject { ["name"] = "View: Problems" });
        test.Check("mcp: a command run by its name does what it does, the Problems panel up", () => bottom.Shown && bottom.Selected == PROBLEMS_PAGE && !HexMcpTestClient.Failed(answer));

        Ask("hex_open", new JsonObject { ["path"] = mcpBroken });
        Ask("hex_wait_for", new JsonObject { ["condition"] = "problems", ["value"] = "selftest_mcp_broken.hor", ["timeout"] = 8.0 }, 15.0f);
        test.Check("mcp: waiting for a file's problems comes back once they're there", () => !HexMcpTestClient.Failed(answer));
        Ask("hex_problems", new JsonObject { ["path"] = mcpBroken });
        test.Check("mcp: and the problems tool lists it with its line", () => Answered().Contains("selftest_mcp_broken.hor:1:", StringComparison.Ordinal) && Answered().Contains(" error ", StringComparison.Ordinal));

        Ask("hex_wait_for", new JsonObject { ["condition"] = "text", ["value"] = "selftest_mcp.hor", ["timeout"] = 3.0 });
        test.Check("mcp: waiting for text on screen comes back at once when it's there (a tab)", () => !HexMcpTestClient.Failed(answer));
        Ask("hex_wait_for", new JsonObject { ["condition"] = "text", ["value"] = "nothing says this anywhere 7f3a", ["timeout"] = 0.3 });
        test.Check("mcp: and fails after its timeout when it never comes", () => HexMcpTestClient.Failed(answer) && Answered().Contains("wasn't true", StringComparison.Ordinal));

        Ask("hex_key", new JsonObject { ["keys"] = "Ctrl+Shift+P" });
        test.Check("mcp: Ctrl+Shift+P from the agent puts the command palette up", () => chrome.Dialog is { IsOpen: true });
        Ask("hex_key", new JsonObject { ["keys"] = "Escape" });
        test.WaitFor(() => chrome.Dialog is not { IsOpen: true }, 2.0f);
        test.Check("mcp: and Escape takes it away", () => chrome.Dialog is not { IsOpen: true });

        // An agent's command runs out of sight: the panel left shut, and the keyboard left in the code (HexPanelReveal)
        Horizon.UI.Components.UIComponent? focusBefore = null;
        int tabsBefore = 0;
        test.Run(() =>
        {
            CollapsePanel(true);
            code.Focus();
            focusBefore = compositor.Focus;
            tabsBefore = terminalPanel.Tabs.Count;
        });
        Ask("hex_terminal_run", new JsonObject { ["command"] = "echo quiet-run-7c2", ["timeout"] = 20.0 }, 30.0f);
        test.Check("mcp: an agent's hex_terminal_run runs in a shell behind the scenes, the panel left shut and the keyboard where it was", () =>
        {
            bool ok = !HexMcpTestClient.Failed(answer) && Answered().Contains("quiet-run-7c2", StringComparison.Ordinal)
                && !PanelOpen && compositor.Focus == focusBefore && terminalPanel.Tabs.Count >= Math.Max(1, tabsBefore);
            if (!ok)
                Console.WriteLine($"[Hex self-test]   quiet run: failed {HexMcpTestClient.Failed(answer)} open {PanelOpen} focus {compositor.Focus?.GetType().Name ?? "none"} " +
                    $"(was {focusBefore?.GetType().Name ?? "none"}) tabs {tabsBefore} -> {terminalPanel.Tabs.Count}\n{Answered()}");
            return ok;
        });
        Ask("hex_terminal", new JsonObject { ["action"] = "new" }, 20.0f);
        test.Check("mcp: and a tab it opens is opened behind the one that's up, nothing brought up", () =>
            !HexMcpTestClient.Failed(answer) && !PanelOpen && compositor.Focus == focusBefore);
        Ask("hex_run_command", new JsonObject { ["name"] = "View: Terminal" });
        test.Check("mcp: but a command that's for showing the terminal shows it, whoever ran it", () =>
            PanelOpen && bottom.Selected == CONSOLE_PAGE && !HexMcpTestClient.Failed(answer));
        test.Run(() =>
        {
            CollapsePanel(true);
            code.Focus();
        });

        Ask("hex_click", new JsonObject { ["id"] = "c99999999" });
        test.Check("mcp: an id that isn't on screen is the tool failing, said so", () => HexMcpTestClient.Failed(answer) && Answered().Contains("isn't on screen", StringComparison.Ordinal));
        test.Run(() => answer = client?.Call("hex_open", new JsonObject { ["nonsense"] = 1 }));
        test.WaitFor(() => answer?.IsCompleted != false, 5.0f);
        test.Check("mcp: arguments a tool doesn't take come back as its failure, with what it does take", () =>
            HexMcpTestClient.Failed(answer) && Answered().Contains("'path' is required", StringComparison.Ordinal));

        // A graphic for the chat: SVG kept in Hex's own folder and linked for the call's row to draw, what isn't safe taken
        // out and said, what isn't SVG at all refused with why
        Ask("hex_show_graphic", new JsonObject { ["svg"] = "<svg width=\"40\" height=\"20\"><script>x()</script><rect width=\"40\" height=\"20\" fill=\"currentColor\"/></svg>", ["title"] = "Box", ["alt"] = "a box" });
        test.Check("mcp: hex_show_graphic keeps the SVG, links it for the chat and says what it took out", () =>
            !HexMcpTestClient.Failed(answer) && Answered().Contains("**Box**", StringComparison.Ordinal) && Answered().Contains("![a box](file:///", StringComparison.Ordinal)
            && Answered().Contains("<script>", StringComparison.Ordinal)
            && System.Text.RegularExpressions.Regex.Match(Answered(), @"\((file:///[^)]+\.svg)\)") is { Success: true } link
            && File.Exists(new Uri(link.Groups[1].Value).LocalPath)
            && !File.ReadAllText(new Uri(link.Groups[1].Value).LocalPath).Contains("<script", StringComparison.Ordinal));

        UIComponent? graphicStrip = null;
        bool graphicsEnabled = false;
        bool HasSvgTexture() => graphicStrip is { } strip && Descendants(strip).OfType<NotebookPicture>()
            .Any(picture => picture.Texture is { IsValid: true, Width: > 0, Height: > 0 });
        test.Run(() =>
        {
            EnsureAgentsPanel();
            graphicsEnabled = GraphicsRender.Enabled;
            if (GraphicStrip(Answered()) is { } strip)
                graphicStrip = chrome.Root.Add(strip);
        });
        test.WaitFor(() => !graphicsEnabled || HasSvgTexture(), 3);
        test.Check("mcp: the linked SVG makes a real texture when Graphics is on", () => !graphicsEnabled || HasSvgTexture());

        string raster = Path.Combine(testFolder, "mcp-graphic.png");
        test.Run(() =>
        {
            if (graphicStrip is { } strip)
            {
                chrome.Root.Remove(strip);
                ReleaseChatSvgPictures(strip);
            }
            HexModules.SetEnabled(HexModuleId.Graphics, false);
            File.WriteAllBytes(raster, Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="));
        });
        Ask("hex_show_graphic", new JsonObject { ["path"] = raster, ["caption"] = "A raster graphic" });
        test.Check("mcp: a raster graphic fills narrow and wide content with Graphics off", () =>
        {
            if (HexMcpTestClient.Failed(answer) || GraphicStrip(Answered()) is not StackPanel strip
                || Descendants(strip).OfType<NotebookPicture>().SingleOrDefault() is not { FullWidth: true, Texture: { IsValid: true } } picture)
                return false;

            FitWritten(strip, 220);
            Vector2 narrow = picture.Size;
            FitWritten(strip, 640);
            return narrow == new Vector2(220, 220) && picture.Size == new Vector2(640, 640);
        });
        test.Run(() => HexModules.SetEnabled(HexModuleId.Graphics, graphicsEnabled));

        Ask("hex_show_graphic", new JsonObject { ["svg"] = "<svg><rect></svg>" });
        test.Check("mcp: hex_show_graphic refuses SVG that isn't well formed and says why", () =>
            HexMcpTestClient.Failed(answer) && Answered().Contains("well formed", StringComparison.Ordinal));

        // Every tool is told which chat's agent is calling, not only the agents' own, and a client that isn't one is told none
        Task<McpToolResult>? asChat = null, asNobody = null;
        test.Run(() =>
        {
            asChat = McpTools.CallAs("hex_harness_stats", [], CancellationToken.None, 4242);
            asNobody = McpTools.Call("hex_harness_stats", [], CancellationToken.None);
        });
        test.WaitFor(() => asChat?.IsCompleted == true && asNobody?.IsCompleted == true, 5.0f);
        test.Check("mcp: a tool that isn't about agents knows the chat calling it, and none for a client that isn't one", () =>
            asChat is { IsCompletedSuccessfully: true } && asNobody is { IsCompletedSuccessfully: true }
            && asChat.Result.ToJson().ToJsonString().Contains("in chat 4242", StringComparison.Ordinal)
            && !asNobody.Result.ToJson().ToJsonString().Contains("in chat", StringComparison.Ordinal)
            && McpTools.Tools.Count > 0 && !McpToolList().First(tool => tool.Meta.Name == "hex_agent_wait").NeedsEditor
            && McpToolList().First(tool => tool.Meta.Name == "hex_click").NeedsEditor);

        // The step the editor takes while Dusk is on screen answers the calls about agents and stops at the first that
        // drives the editor, which waits for the editor to come back. Taken here by hand, the self test's Hex has no Dusk
        bool agentAnswered = false, editorWaited = false;
        Task<McpToolResult>? behindEditor = null;
        test.Run(() =>
        {
            Task<McpToolResult> agents = McpTools.CallAs("hex_agent_list", [], CancellationToken.None, null);
            behindEditor = McpTools.Call("hex_editor", [], CancellationToken.None);
            agentAnswered = SpinWait.SpinUntil(() =>
            {
                TickAgentsOffscreen(0.016f);
                return agents.IsCompleted;
            }, TimeSpan.FromSeconds(8));
            editorWaited = !behindEditor.IsCompleted && mcpCalls.Count == 1;
        });
        test.WaitFor(() => behindEditor?.IsCompleted == true, 5.0f);
        test.Check("mcp: behind Dusk a call about agents is answered and one that drives the editor waits for it to come back", () =>
            agentAnswered && editorWaited && behindEditor is { IsCompletedSuccessfully: true });

        // The same editor notices a CLI installed after it started and after the first agent listing.
        const string discoveryId = "cli_discovery_fixture";
        string cli = "hex-agent-fixture-" + Guid.NewGuid().ToString("N");
        string prefix = Path.Combine(testFolder, "agent-cli-prefix");
        string executable = OperatingSystem.IsWindows() ? Path.Combine(prefix, cli + ".exe") : Path.Combine(prefix, "bin", cli);
        string? oldPrefix = null;
        HexExtension? fixtureExtension = null;
        test.Run(() =>
        {
            oldPrefix = System.Environment.GetEnvironmentVariable("NPM_CONFIG_PREFIX");
            System.Environment.SetEnvironmentVariable("NPM_CONFIG_PREFIX", prefix);
            string fixture = Path.Combine(testFolder, discoveryId);
            Directory.CreateDirectory(fixture);
            File.WriteAllText(Path.Combine(fixture, HexExtension.FILE), $$"""
                let extension = { name: "CLI discovery fixture" };
                func on_start(hex) {
                    hex.agent({ id: "{{discoveryId}}", name: "CLI discovery fixture", run: { program: "{{cli}}" } });
                }
                """);
            fixtureExtension = new HexExtension(fixture, builtIn: true);
            extensions.Add(fixtureExtension);
            extensions.Start(fixtureExtension);
        });
        Ask("hex_agent_list");
        test.Check("mcp: a registered agent is marked missing while its executable is absent", () =>
            Answered().Contains(discoveryId + " (CLI discovery fixture, not installed)", StringComparison.Ordinal));
        test.Run(() =>
        {
            Directory.CreateDirectory(Path.GetDirectoryName(executable)!);
            File.WriteAllText(executable, string.Empty);
        });
        Ask("hex_agent_list");
        test.Check("mcp: listing agents again detects a CLI installed outside the process PATH", () =>
            Answered().Contains(discoveryId + " (CLI discovery fixture)", StringComparison.Ordinal));
        test.Run(() =>
        {
            System.Environment.SetEnvironmentVariable("NPM_CONFIG_PREFIX", oldPrefix);
            if (fixtureExtension is not null)
            {
                extensions.ForgetAgents(fixtureExtension);
                extensions.Remove(fixtureExtension);
            }
        });

        // Files written and changed through Hex, on the disk with their line endings kept, and in the editor when the file is
        // open with changes nobody saved, where it's one step to undo
        string written = Path.Combine(testFolder, "selftest_mcp_written.txt");
        Ask("hex_write", new JsonObject { ["path"] = written, ["content"] = "one\r\ntwo\r\nthree\r\n" });
        test.Check("mcp: hex_write makes a file with what it was given", () =>
            !HexMcpTestClient.Failed(answer) && File.ReadAllText(written) == "one\r\ntwo\r\nthree\r\n");
        Ask("hex_edit", new JsonObject { ["path"] = written, ["old_string"] = "two\nthree", ["new_string"] = "2\n3" });
        test.Check("mcp: hex_edit changes it on the disk, its line endings kept, and says the line", () =>
            !HexMcpTestClient.Failed(answer) && File.ReadAllText(written) == "one\r\n2\r\n3\r\n" && Answered().Contains(":2", StringComparison.Ordinal));
        Ask("hex_edit", new JsonObject { ["path"] = written, ["old_string"] = "nowhere", ["new_string"] = "x" });
        test.Check("mcp: hex_edit of text that isn't there fails and changes nothing", () =>
            HexMcpTestClient.Failed(answer) && Answered().Contains("isn't in it", StringComparison.Ordinal) && File.ReadAllText(written) == "one\r\n2\r\n3\r\n");
        test.Run(() =>
        {
            Context.Documents.Open(written);
            code.Document.MoveTo(new UITextPosition(0, 0));
            code.Document.Insert("zero\n");
        });
        Ask("hex_edit", new JsonObject { ["path"] = written, ["old_string"] = "one", ["new_string"] = "1" });
        test.Check("mcp: a file open with unsaved changes is changed in the editor, not on the disk", () =>
            !HexMcpTestClient.Failed(answer) && code.Text.StartsWith("zero\n1\n", StringComparison.Ordinal) && File.ReadAllText(written) == "one\r\n2\r\n3\r\n");
        test.Run(() =>
        {
            if (Context.Documents.Find(written) is { } open)
            {
                open.Editor.Text = File.ReadAllText(written);
                CloseDocument(open);
            }
            File.Delete(written);
        });

        agenticTests!.RunAgentMcpTest(test, Ask);

        // Hung up on, the status bar's item stays a while (a client that connects for every call doesn't have the bar
        // jumping about) and then goes, and the server goes with its file when it's switched off
        test.Run(() => client?.Dispose());
        test.WaitFor(() => McpClients == 0, 3.0f);
        test.Check("mcp: a client hanging up is counted off, its item staying a moment", () => McpClients == 0 && mcpItem.IsVisible?.Invoke() == true);
        test.Run(() => mcpLastOn -= MCP_LINGER_MS);
        test.Check("mcp: and then the status bar's item goes", () => mcpItem.IsVisible?.Invoke() == false);
        test.Run(() =>
        {
            StopMcp();
            foreach (HexDocument open in documents.Where(open => open.Path is { } path && (PlatformPaths.Same(path, mcpFile) || PlatformPaths.Same(path, mcpBroken))).ToList())
                CloseDocument(open);
        });
        test.Wait();
        test.Check("mcp: switched off, its file is gone from the settings folder", () => McpDiscovery.Of(System.Environment.ProcessId) is null);
    }
}
