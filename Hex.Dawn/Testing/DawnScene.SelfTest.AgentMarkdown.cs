using System.Numerics;

using Hex.Shell;

using Horizon.Rendering;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestAgentMarkdown(HexPointerScript test)
    {
        float width = 0, motion = 0;
        string file = Path.Combine(testFolder, "agent-markdown-target.txt");
        HexAgentEntry? reply = null;
        const string markdown = """
            ## Results

            A **bold** answer with *emphasis* and `inline_code`.

            - First item
            - Second item

            | Feature | Result | Count |
            | :--- | :---: | ---: |
            | **Markdown** | A longer result that must wrap without hiding any of the text | 123 |
            | `a|b` | [Details](https://example.com) | 7 |

            ```cs
            string text = "**literal** | not a table";
            ```
            """;
        test.Run(() =>
        {
            width = settings.LeftWidth;
            motion = settings.UiAnimation;
            settings.UiAnimation = 0;
            settings.LeftWidth = 560;
            ApplyPanelSizes();
            File.WriteAllText(file, "A link target.\n");
            Open(file);
            ShowAgentsPanel();
            agentChat = new HexAgentChat(++agentChatsMade, "markdown-fixture");
            agentChats.Add(agentChat);
            agentChat.Ask("Show formatted Markdown and a table.");
            reply = agentChat.Say(markdown);
            agentChat.Done();
        });
        test.Settle(0.5f);
        test.Check("agents markdown: a reply uses document formatting and a code font", () =>
            Descendants(agentRowsShown[^1].Row).OfType<Label>().All(label => label.Document && label.CodeFont is not null));
        test.Check("agents markdown: pipe tables have formatted cells and no notebook toolbar", () =>
            Descendants(agentRowsShown[^1].Row).OfType<NotebookMarkdownTable>().SingleOrDefault() is { Cells.Count: 3 } grid
            && grid.Cells.All(row => row.Length == 3)
            && Descendants(grid.Cells[2][0]).OfType<Label>().Any(label => label.Text == "`a|b`")
            && Descendants(grid.Cells[1][1]).OfType<Label>().All(label => label.Align == Horizon.Rendering.Origin.Top)
            && Descendants(grid.Cells[1][2]).OfType<Label>().All(label => label.Align == Horizon.Rendering.Origin.TopRight)
            && Descendants(agentRowsShown[^1].Row).OfType<NotebookTablePanel>().All(table => !table.Strip.Visible));
        test.Check("agents markdown: existing Markdown links are preserved", () =>
            WithPlaces($"[the target]({file}:1)") == $"[the target]({file}:1)");
        test.Check("agents markdown: file references remain clickable without changing code expressions", () =>
            WithPlaces($"See `{file}:1`.") == $"See [{file}:1]({file}:1)."
            && WithPlaces($"`print('{file}:1')`") == $"`print('{file}:1')`");
        test.Check("agents markdown: code fences keep literal paths, pipes and nested shorter fences", () =>
            new[] { $"```cs\n{file}:1\n```", $"~~~\n{file}:1\n~~~", $"````md\n```\n{file}:1\n```\n````" }
                .All(source => WithPlaces(source) == source));
        SemanticShot(test, "agents-markdown-wide.png");
        test.Run(() => { settings.LeftWidth = MIN_SIDE; ApplyPanelSizes(); });
        test.Settle(0.5f);
        test.Check("agents markdown: table cells wrap inside a narrow sidebar", () =>
        {
            foreach (var label in Descendants(agentRowsShown[^1].Row).OfType<NotebookMarkdownTable>().SelectMany(grid => Descendants(grid).OfType<Label>()))
                if (label.RichText.Width > label.Bounds.Width + 0.5f)
                    Console.WriteLine($"[Hex self-test] overwide cell '{label.Text}': {label.RichText.Width} in {label.Bounds.Width}");
            return Descendants(agentRowsShown[^1].Row).OfType<NotebookMarkdownTable>().SingleOrDefault() is { } grid
            && grid.Bounds.Min.X >= agentsView.Bounds.Min.X && grid.Bounds.Max.X <= agentsView.Bounds.Max.X
            && Descendants(grid).OfType<Label>().All(label => label.RichText.Width <= label.Bounds.Width + 0.5f)
            && Descendants(grid.Cells[1][1]).OfType<Label>().Any(label => label.LineCount > 1);
        });
        test.Run(() => { reply!.Text += "\n\nA streamed continuation."; agentChat!.Touch(reply); });
        test.Settle(0.3f);
        test.Check("agents markdown: streamed updates retain tables and add the new text", () =>
            Descendants(agentRowsShown[^1].Row).OfType<NotebookMarkdownTable>().Count() == 1
            && Descendants(agentRowsShown[^1].Row).OfType<Label>().Any(label => label.Text.Contains("A streamed continuation.")));
        SemanticShot(test, "agents-markdown-narrow.png");

        string spaced = Path.Combine(testFolder, "agent link (target).txt");
        string fileLink = (OperatingSystem.IsWindows() ? "/" : "") + spaced.Replace('\\', '/') + ":2:3";
        const string webLink = "https://example.com/docs_(Hex)";
        string? clickedWeb = null;
        test.Run(() =>
        {
            File.WriteAllText(spaced, "first\nsecond\n");
            ShowFace(HexFace.Noon);
            reply!.Text = $"[Web docs]({webLink})\n\n[Open file](<{fileLink}>)";
            agentChat!.Touch(reply);
        });
        test.Settle(0.4f);

        Vector2 LinkPoint(string target)
        {
            foreach (Label label in Descendants(agentRowsShown[^1].Row).OfType<Label>())
            {
                if (!label.RichText.HasLinks)
                    continue;

                for (float y = label.Bounds.Max.Y - 2; y > label.Bounds.Min.Y; y -= 3)
                {
                    for (float x = label.Bounds.Min.X + 2; x < label.Bounds.Max.X; x += 3)
                    {
                        Vector2 point = new(x, y);
                        if (label.RichText.LinkAt(point, label.Bounds, Origin.TopLeft).SequenceEqual(target))
                            return label.Module!.ToWorld(point);
                    }
                }
            }

            return Vector2.Zero;
        }

        test.Run(() =>
        {
            foreach (Label label in Descendants(agentRowsShown[^1].Row).OfType<Label>())
            {
                Action<string>? open = label.OnLink;
                label.OnLink = target =>
                {
                    if (target.StartsWith("https:", StringComparison.Ordinal))
                        clickedWeb = target;
                    else
                        open?.Invoke(target);
                };
            }
        });
        test.Click(() => LinkPoint(webLink));
        test.Check("agents markdown: the whole web link reaches the click handler, including parentheses", () => clickedWeb == webLink);
        test.Click(() => LinkPoint(fileLink));
        test.Check("agents markdown: a file link from Noon shows Dawn at the specified line and column", () =>
            Face == HexFace.Dawn && document?.Path is { } opened && PlatformPaths.Same(opened, spaced)
            && code.Document.Caret == new UITextPosition(1, 2));
        test.Run(() => OpenAgentLink(new Uri(file).AbsoluteUri + "#L1"));
        test.Check("agents markdown: file URIs also open in the editor", () =>
            document?.Path is { } opened && PlatformPaths.Same(opened, file)
            && code.Document.Caret == new UITextPosition(0, 0));

        // A long reply said while the chat is working is drawn as the last row of a running chat, its settled paragraphs
        // and then its tail written into one panel. The tail used to empty the panel first, so a long explanation said
        // between tool calls showed only what came after its last blank line, and the row was never made again
        HexAgentEntry? between = null, last = null, told = null;
        const string betweenText = "**What the study found, plain:**\n\nEvery component is updated, visible or not.\n\n| Step | Cost |\n| --- | --- |\n| Layout | small |\n\nNothing is being built from this yet.";
        const string lastText = "Yes, a display bug.\n\n## What the study found\n\n- **Idle is cheap.**\n\n## Where the other work stands\n- Running: #6, #7.";
        bool Shows(HexAgentEntry? entry, params string[] parts)
        {
            foreach (var shown in agentRowsShown)
            {
                if (!ReferenceEquals(shown.Entry, entry))
                    continue;
                string all = string.Join("\n", Descendants(shown.Row).OfType<Label>().Select(label => label.Text));
                return parts.All(part => all.Contains(part, StringComparison.Ordinal));
            }
            return false;
        }
        test.Run(() =>
        {
            ShowFace(HexFace.Dawn);
            ShowAgentsPanel();
            // Wide enough for a call's line to say its chat, kind and first line uncut
            settings.LeftWidth = 900;
            ApplyPanelSizes();
            agentChat!.Ask("Explain the study.");
            between = agentChat.Say(betweenText);
        });
        test.Settle(0.4f);
        test.Check("agents markdown: a long reply streamed as the last row of a running chat keeps its first paragraphs", () =>
            Shows(between, "What the study found, plain:", "Every component is updated", "Nothing is being built")
            && Descendants(agentRowsShown.First(shown => ReferenceEquals(shown.Entry, between)).Row).OfType<NotebookMarkdownTable>().Count() == 1);
        test.Run(() =>
        {
            agentChat!.Tool("w1", "mcp__hex__hex_agent_wait", "{\"mode\":\"any\"}");
            agentChat.SayAsPerson("please explain to me what the study found");
            agentChat.ToolDone("w1", true, "[instruction from the person watching] please explain to me what the study found");
            last = agentChat.Say(lastText);
        });
        test.Settle(0.4f);
        test.Check("agents markdown: a reply before a tool call and a message from the person stays whole above them", () =>
            Shows(between, "What the study found, plain:", "Nothing is being built")
            && Shows(last, "Yes, a display bug.", "What the study found", "Where the other work stands"));
        test.Run(() =>
        {
            agentChat!.Done();
            agentChat.Ask("[finding from #7] the screenshots passed");
            told = agentChat.Tool("m1", "mcp__hex__hex_agent_message", $"{{\"to\":{agentChat.Id},\"kind\":\"instruction\",\"text\":\"Carry on with stage two.\\nDetails.\"}}");
            agentChat.ToolDone("m1", true, "delivered");
        });
        test.Settle(0.4f);
        test.Check("agents markdown: a turn's last reply stays whole when another turn starts at once", () =>
            Shows(last, "Yes, a display bug.", "What the study found", "Where the other work stands")
            && Shows(between, "What the study found, plain:"));
        test.Check("agents markdown: a message to another agent says its chat, kind and first line, with a button to go to it", () =>
        {
            foreach (var shown in agentRowsShown)
            {
                if (!ReferenceEquals(shown.Entry, told))
                    continue;
                var buttons = Descendants(shown.Row).OfType<Button>().ToList();
                string id = "#" + agentChat!.Id.ToString(System.Globalization.CultureInfo.InvariantCulture);
                // Its line cut to the room there is, its tooltip the whole of it
                return buttons.Any(button => button.Label.Contains("→ " + id, StringComparison.Ordinal)
                        && button.Tooltip is { } tip && tip.Contains("· instruction · Carry on with stage two.", StringComparison.Ordinal))
                    && buttons.Any(button => button.Icon == "go-to-file");
            }
            return false;
        });

        test.Run(() =>
        {
            ClearAgentChat();
            settings.LeftWidth = width;
            settings.UiAnimation = motion;
            ApplyPanelSizes();
            ShowSide(HexSide.Explorer);
            if (OpenDocument(spaced) is { } linkTarget)
                CloseDocument(linkTarget);
            CloseNow();
        });
    }
}
