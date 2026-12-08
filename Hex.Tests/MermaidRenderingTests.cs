using System.Xml.Linq;
using Hex.Core.Notebooks;
using Hex.Dawn;
using Horizon.Graphics;

namespace Hex.Tests;

public class MermaidRenderingTests
{
    private const string MasterPlanDiagram = """
        flowchart LR
            subgraph Engine["Pillar A: Horizon 2D Engine"]
                P1["Pass 1: Scene Graph, Sorting, Animation, Gameplay, Prefabs"]
                P2["Pass 2: Production 2D Physics (Kinematic, Raycast, SAT Poly/Capsule, Events, Joints, CCD)"]
            end
            subgraph GameEditor["Pillar B: Hex.Module.Horizon"]
                P3["Pass 3: Scene Authoring, Edit/Play Snapshots, Undo/Redo, Hierarchy & Stacked Inspector"]
                P4["Pass 4: 2D Scene Camera, Gizmos/Grid/Snap, Asset Browser & Drag-Drop, Visual Profiler"]
            end
            subgraph UIDesigner["Pillar C: Hex.Module.Designer"]
                P5["Pass 5: Canvas HUD, Split Design+Code, Zoom-Invariant 8-Handles, Smart Guides, Live Preview"]
                P6["Pass 6: Collapsible DnD Outliner, Searchable Palette, Rich Visual Inspector & Token Pickers"]
            end
            P1 --> P2 --> P3 --> P4 --> P5 --> P6
        """;

    [Fact]
    public void Master_plan_flowchart_parses_layouts_wraps_and_rasterizes_cleanly()
    {
        Assert.True(NotebookMermaid.TryParseFlowchart(MasterPlanDiagram, out FlowchartGraph? graph, out string? parseError), parseError);
        Assert.NotNull(graph);
        Assert.Equal(FlowchartDirection.LR, graph!.Direction);
        Assert.Equal(3, graph.Subgraphs.Count);
        Assert.Equal(6, graph.Nodes.Count);
        Assert.Equal(5, graph.Edges.Count);

        Assert.Equal("Pillar A: Horizon 2D Engine", graph.SubgraphById["Engine"].Label);
        Assert.Equal("Pillar B: Hex.Module.Horizon", graph.SubgraphById["GameEditor"].Label);
        Assert.Equal("Pillar C: Hex.Module.Designer", graph.SubgraphById["UIDesigner"].Label);
        Assert.Equal("Engine", graph.NodeById["P1"].SubgraphId);
        Assert.Equal("Engine", graph.NodeById["P2"].SubgraphId);
        Assert.Equal("GameEditor", graph.NodeById["P3"].SubgraphId);
        Assert.Equal("GameEditor", graph.NodeById["P4"].SubgraphId);
        Assert.Equal("UIDesigner", graph.NodeById["P5"].SubgraphId);
        Assert.Equal("UIDesigner", graph.NodeById["P6"].SubgraphId);

        Assert.Equal(
            [("P1", "P2"), ("P2", "P3"), ("P3", "P4"), ("P4", "P5"), ("P5", "P6")],
            graph.Edges.Select(e => (e.From, e.To)).ToArray());

        FlowchartLayoutResult layout = NotebookMermaid.LayoutFlowchart(graph);
        Assert.True(layout.Width > 600 && layout.Height > 120);

        // Strict left-to-right ordering along P1 -> P6
        string[] order = ["P1", "P2", "P3", "P4", "P5", "P6"];
        for (int i = 0; i < order.Length - 1; i++)
        {
            FlowchartNode left = graph.NodeById[order[i]];
            FlowchartNode right = graph.NodeById[order[i + 1]];
            Assert.True(left.Right < right.X, $"Expected {left.Id}.Right ({left.Right}) < {right.Id}.X ({right.X})");
        }

        // Zero overlapping nodes
        for (int i = 0; i < graph.Nodes.Count; i++)
        {
            for (int j = i + 1; j < graph.Nodes.Count; j++)
                Assert.False(Overlaps(graph.Nodes[i], graph.Nodes[j]), $"Nodes {graph.Nodes[i].Id} and {graph.Nodes[j].Id} overlap.");
        }

        // Zero overlapping subgraphs and strict left-to-right pillar separation
        FlowchartSubgraph sgA = graph.SubgraphById["Engine"];
        FlowchartSubgraph sgB = graph.SubgraphById["GameEditor"];
        FlowchartSubgraph sgC = graph.SubgraphById["UIDesigner"];
        Assert.True(sgA.Right < sgB.X, $"Expected Engine.Right ({sgA.Right}) < GameEditor.X ({sgB.X})");
        Assert.True(sgB.Right < sgC.X, $"Expected GameEditor.Right ({sgB.Right}) < UIDesigner.X ({sgC.X})");

        // Every node sits inside its owning subgraph and every wrapped line fits within its node box
        foreach (FlowchartNode node in graph.Nodes)
        {
            FlowchartSubgraph owner = graph.SubgraphById[node.SubgraphId!];
            Assert.True(node.X >= owner.X && node.Right <= owner.Right, $"Node {node.Id} horizontally exceeds subgraph {owner.Id}");
            Assert.True(node.Y >= owner.Y && node.Bottom <= owner.Bottom, $"Node {node.Id} vertically exceeds subgraph {owner.Id}");
            Assert.True(node.Lines.Count >= 2, $"Expected long label on {node.Id} to wrap into multiple lines.");
            foreach (string line in node.Lines)
            {
                float measured = NotebookMermaid.MeasureTextWidth(line, 12.5f);
                Assert.True(measured <= node.Width - 12.0f, $"Wrapped line '{line}' ({measured:F1}px) clips inside {node.Id} ({node.Width:F1}px).");
            }
        }

        // Long Pass 2 label wraps cleanly into >= 3 lines
        Assert.True(graph.NodeById["P2"].Lines.Count >= 3);

        // Render both Dark and Light SVGs, validate XML, and verify end-to-end Skia SVG rasterization
        Assert.True(NotebookMermaid.TryRenderSvg(MasterPlanDiagram, MermaidTheme.Dark, out MermaidSvg darkSvg, out string? darkErr), darkErr);
        Assert.True(NotebookMermaid.TryRenderSvg(MasterPlanDiagram, MermaidTheme.Light, out MermaidSvg lightSvg, out string? lightErr), lightErr);
        Assert.Equal(MermaidDiagramKind.Flowchart, darkSvg.Kind);
        Assert.NotEqual(darkSvg.Svg, lightSvg.Svg);
        Assert.Contains(MermaidTheme.Dark.CanvasFill, darkSvg.Svg, StringComparison.OrdinalIgnoreCase);
        Assert.Contains(MermaidTheme.Light.CanvasFill, lightSvg.Svg, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("Pillar A: Horizon 2D Engine", darkSvg.Svg, StringComparison.Ordinal);
        Assert.Contains("Pass 2: Production", darkSvg.Svg, StringComparison.Ordinal);
        Assert.Contains("2D Physics", darkSvg.Svg, StringComparison.Ordinal);

        XDocument darkDoc = XDocument.Parse(darkSvg.Svg);
        XDocument lightDoc = XDocument.Parse(lightSvg.Svg);
        Assert.Equal("svg", darkDoc.Root?.Name.LocalName);
        Assert.Equal("svg", lightDoc.Root?.Name.LocalName);

        // End-to-end rasterization through GraphicsRender.Svg
        ImagePixels darkPixels = GraphicsRender.Svg(darkSvg.Svg, 1.5f).Pixels;
        ImagePixels lightPixels = GraphicsRender.Svg(lightSvg.Svg, 1.5f).Pixels;
        Assert.True(darkPixels.Width > 500 && darkPixels.Height > 100);
        Assert.True(lightPixels.Width > 500 && lightPixels.Height > 100);

        // Dark background pixel luminance should be darker than Light background pixel luminance
        int sample = (12 * darkPixels.Width + 12) * 4;
        int darkLuma = darkPixels.Pixels[sample] + darkPixels.Pixels[sample + 1] + darkPixels.Pixels[sample + 2];
        int lightLuma = lightPixels.Pixels[sample] + lightPixels.Pixels[sample + 1] + lightPixels.Pixels[sample + 2];
        Assert.True(darkLuma < 180, $"Expected dark canvas background, got RGB sum {darkLuma}");
        Assert.True(lightLuma > 650, $"Expected light canvas background, got RGB sum {lightLuma}");
    }

    [Fact]
    public void Markdown_splitter_extracts_closed_mermaid_fences_and_respects_outer_fences()
    {
        const string markdown = """
            # Overview

            ```mermaid
            flowchart LR
                A -->|yes| B
            ```

            Some prose between diagrams.

            ````markdown
            ```mermaid
            flowchart TD
                Example --> StayLiteral
            ```
            ````

            ~~~mermaid
            sequenceDiagram
                Alice->>Bob: Hello
            ~~~

            ```mermaid
            flowchart TD
                Unclosed --> StaysAsCode
            """;

        Assert.True(NotebookMermaid.MayHave(markdown));
        List<NotebookMermaid.Piece> pieces = NotebookMermaid.Split(markdown);

        List<NotebookMermaid.Piece> diagrams = pieces.Where(p => p.Mermaid).ToList();
        Assert.Equal(2, diagrams.Count);
        Assert.Contains("A -->|yes| B", diagrams[0].Text);
        Assert.Contains("Alice->>Bob: Hello", diagrams[1].Text);

        string prose = string.Concat(pieces.Where(p => !p.Mermaid).Select(p => p.Text));
        Assert.Contains("Example --> StayLiteral", prose);
        Assert.Contains("Unclosed --> StaysAsCode", prose);
        Assert.Contains("Some prose between diagrams.", prose);
    }

    [Theory]
    [InlineData("LR")]
    [InlineData("RL")]
    [InlineData("TD")]
    [InlineData("TB")]
    [InlineData("BT")]
    public void Flowchart_directions_position_nodes_in_expected_order(string dir)
    {
        string src = $"""
            flowchart {dir}
                A[Start] --> B[Middle] --> C[End]
            """;

        Assert.True(NotebookMermaid.TryParseFlowchart(src, out FlowchartGraph? graph, out string? error), error);
        FlowchartLayoutResult layout = NotebookMermaid.LayoutFlowchart(graph!);

        FlowchartNode a = graph!.NodeById["A"];
        FlowchartNode b = graph.NodeById["B"];
        FlowchartNode c = graph.NodeById["C"];

        switch (dir)
        {
            case "LR":
                Assert.True(a.CenterX < b.CenterX && b.CenterX < c.CenterX);
                break;
            case "RL":
                Assert.True(a.CenterX > b.CenterX && b.CenterX > c.CenterX);
                break;
            case "TD":
            case "TB":
                Assert.True(a.CenterY < b.CenterY && b.CenterY < c.CenterY);
                break;
            case "BT":
                Assert.True(a.CenterY > b.CenterY && b.CenterY > c.CenterY);
                break;
        }

        Assert.True(NotebookMermaid.TryRenderSvg(src, MermaidTheme.Dark, out MermaidSvg svg, out _));
        Assert.Equal("svg", XDocument.Parse(svg.Svg).Root?.Name.LocalName);
    }

    [Fact]
    public void Flowchart_shapes_labeled_edges_cycles_and_nested_subgraphs_render()
    {
        const string src = """
            %% Architecture with shapes, edge styles, cycle, self-loop, and ampersands
            graph TD
                Start(["Start App"]) --> Auth{"Authenticated?"}
                Auth -->|Yes| Main(Main Loop)
                Auth -.->|No| Login[Login Screen]
                Login ==> Auth
                Main -- tick --> Main
                subgraph Core["Core Systems"]
                    DB[(Database)]
                    Sub[[Worker Pool]]
                    Hex{{Router}}
                    Circ((Hub))
                end
                Main & Login --> DB & Sub
                Sub <--> Hex
                Hex --- Circ
            """;

        Assert.True(NotebookMermaid.TryParseFlowchart(src, out FlowchartGraph? graph, out string? err), err);
        Assert.NotNull(graph);
        Assert.Equal(FlowchartNodeShape.Stadium, graph!.NodeById["Start"].Shape);
        Assert.Equal(FlowchartNodeShape.Diamond, graph.NodeById["Auth"].Shape);
        Assert.Equal(FlowchartNodeShape.Rounded, graph.NodeById["Main"].Shape);
        Assert.Equal(FlowchartNodeShape.Rectangle, graph.NodeById["Login"].Shape);
        Assert.Equal(FlowchartNodeShape.Cylinder, graph.NodeById["DB"].Shape);
        Assert.Equal(FlowchartNodeShape.Subroutine, graph.NodeById["Sub"].Shape);
        Assert.Equal(FlowchartNodeShape.Hexagon, graph.NodeById["Hex"].Shape);
        Assert.Equal(FlowchartNodeShape.Circle, graph.NodeById["Circ"].Shape);

        Assert.Contains(graph.Edges, e => e.From == "Auth" && e.To == "Main" && e.Label == "Yes");
        Assert.Contains(graph.Edges, e => e.From == "Auth" && e.To == "Login" && e.Style == FlowchartEdgeStyle.Dotted && e.Label == "No");
        Assert.Contains(graph.Edges, e => e.From == "Login" && e.To == "Auth" && e.Style == FlowchartEdgeStyle.Thick);
        Assert.Contains(graph.Edges, e => e.From == "Main" && e.To == "Main" && e.Label == "tick");
        Assert.Contains(graph.Edges, e => e.From == "Sub" && e.To == "Hex" && e.ArrowStart && e.ArrowEnd);

        Assert.True(NotebookMermaid.TryRenderSvg(src, MermaidTheme.Dark, out MermaidSvg svg, out string? renderErr), renderErr);
        XDocument doc = XDocument.Parse(svg.Svg);
        Assert.Equal("svg", doc.Root?.Name.LocalName);
        Assert.Contains("<polygon", svg.Svg, StringComparison.Ordinal);
        Assert.Contains("<circle", svg.Svg, StringComparison.Ordinal);
        Assert.Contains("<ellipse", svg.Svg, StringComparison.Ordinal);
        Assert.Contains("stroke-dasharray=\"5,4\"", svg.Svg, StringComparison.Ordinal);

        ImagePixels pixels = GraphicsRender.Svg(svg.Svg, 1.5f).Pixels;
        Assert.True(pixels.Width > 100 && pixels.Height > 100);
    }

    [Fact]
    public void Subgraphs_with_wide_titles_and_short_nodes_never_overlap()
    {
        const string src = """
            flowchart LR
                subgraph S1["Extremely Wide Architecture Pillar Title One"]
                    A[X]
                end
                subgraph S2["Extremely Wide Architecture Pillar Title Two"]
                    B[Y]
                end
                A --> B
            """;

        Assert.True(NotebookMermaid.TryParseFlowchart(src, out FlowchartGraph? graph, out _));
        NotebookMermaid.LayoutFlowchart(graph!);
        FlowchartSubgraph s1 = graph!.SubgraphById["S1"];
        FlowchartSubgraph s2 = graph.SubgraphById["S2"];
        Assert.True(s1.Right + 10.0f <= s2.X, $"Expected S1.Right ({s1.Right}) + gap <= S2.X ({s2.X})");
    }

    [Fact]
    public void Sequence_diagram_parses_and_renders_valid_svg_and_pixels()
    {
        const string src = """
            sequenceDiagram
                autonumber
                actor U as Developer
                participant Editor as Hex Editor
                participant Engine as Horizon Engine
                U->>+Editor: Open Markdown preview
                Editor->>+Engine: Render Mermaid SVG
                Note over Editor,Engine: Theme tokens from UISkin
                alt Cache hit
                    Engine-->>Editor: Reuse GPU texture
                else Cache miss
                    Engine->>Engine: Rasterize via Svg.Skia
                    Engine-->>-Editor: Upload RGBA pixels
                end
                Editor-->>-U: Display crisp diagram
            """;

        Assert.True(NotebookMermaid.TryParseSequence(src, out SequenceModel? model, out string? err), err);
        Assert.NotNull(model);
        Assert.Equal(3, model!.Participants.Count);
        Assert.True(model.Participants[0].IsActor);
        Assert.Equal("Developer", model.Participants[0].Label);
        Assert.True(model.Activations.Count >= 2);
        Assert.Single(model.Blocks);
        Assert.Single(model.Blocks[0].Dividers);

        Assert.True(NotebookMermaid.TryRenderSvg(src, MermaidTheme.Dark, out MermaidSvg svg, out string? renderErr), renderErr);
        Assert.Equal(MermaidDiagramKind.Sequence, svg.Kind);
        Assert.Equal("svg", XDocument.Parse(svg.Svg).Root?.Name.LocalName);
        Assert.Contains("Theme tokens from UISkin", svg.Svg, StringComparison.Ordinal);

        ImagePixels pixels = GraphicsRender.Svg(svg.Svg, 1.5f).Pixels;
        Assert.True(pixels.Width > 300 && pixels.Height > 200);
    }

    [Fact]
    public void State_diagram_v2_with_start_end_and_composite_states_renders()
    {
        const string src = """
            stateDiagram-v2
                direction LR
                [*] --> EditMode
                state "Active Session" as Active {
                    PlayMode --> Paused : Pause
                    Paused --> PlayMode : Resume
                }
                EditMode --> PlayMode : Press Play
                PlayMode --> EditMode : Press Stop
                EditMode --> [*] : Close Scene
            """;

        Assert.True(NotebookMermaid.TryParseStateDiagram(src, out FlowchartGraph? graph, out string? err), err);
        Assert.NotNull(graph);
        Assert.Equal(MermaidDiagramKind.State, graph!.Kind);
        Assert.Equal(FlowchartDirection.LR, graph.Direction);
        Assert.Contains(graph.Nodes, n => n.Shape == FlowchartNodeShape.StartDot);
        Assert.Contains(graph.Nodes, n => n.Shape == FlowchartNodeShape.EndBullseye);
        Assert.Single(graph.Subgraphs);
        Assert.Equal("Active Session", graph.Subgraphs[0].Label);

        Assert.True(NotebookMermaid.TryRenderSvg(src, MermaidTheme.Light, out MermaidSvg svg, out string? renderErr), renderErr);
        Assert.Equal(MermaidDiagramKind.State, svg.Kind);
        Assert.Equal("svg", XDocument.Parse(svg.Svg).Root?.Name.LocalName);

        ImagePixels pixels = GraphicsRender.Svg(svg.Svg, 1.5f).Pixels;
        Assert.True(pixels.Width > 200 && pixels.Height > 100);
    }

    [Theory]
    [InlineData("")]
    [InlineData("   \n%% only a comment\n")]
    [InlineData("gantt\n    title Unsupported\n    Task A :a1, 2026-01-01, 3d")]
    [InlineData("flowchart LR\n    %% no nodes at all")]
    [InlineData("flowchart INVALID\n    A --> B")]
    [InlineData("not a mermaid diagram at all")]
    public void Unsupported_or_invalid_mermaid_fails_gracefully_for_code_block_fallback(string source)
    {
        bool ok = NotebookMermaid.TryRenderSvg(source, MermaidTheme.Dark, out _, out string? error);
        Assert.False(ok);
        Assert.False(string.IsNullOrWhiteSpace(error));
    }

    private static bool Overlaps(FlowchartNode a, FlowchartNode b) =>
        a.X < b.Right && b.X < a.Right && a.Y < b.Bottom && b.Y < a.Bottom;
}
