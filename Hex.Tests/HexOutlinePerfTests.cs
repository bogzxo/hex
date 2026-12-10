using System.Text;
using Hex.Core;

namespace Hex.Tests;

/// <summary>
/// Correctness and allocation tests for <see cref="HexOutline.Fresh"/> across supported non-HIDL languages,
/// ensuring non-declaration lines pass span pre-guards without allocating per-line strings.
/// </summary>
[Trait("Category", "Perf")]
public sealed class HexOutlinePerfTests
{
    [Fact]
    public void Fresh_extracts_exact_symbols_for_cs_d_slang_and_py()
    {
        const string cs = """
            public partial class Widget
            {
                public record struct Point(int X, int Y);
                internal interface IRunner
                {
                    void Step();
                }
                private enum Mode { Fast, Slow }
                public async Task<int> ComputeAsync(int x)
                {
                    if (x > 0)
                        return x;
                    new Point(1, 2);
                    return 0;
                }
                public int Count => 1;
                private readonly int count = 0;
            }
            """;

        List<OutlineEntry> csEntries = HexOutline.Fresh(cs, "Widget.cs");
        Assert.Equal(
        [
            new OutlineEntry("Widget", 0, 21, 0, "symbol-class"),
            new OutlineEntry("Point", 2, 25, 1, "symbol-struct"),
            new OutlineEntry("IRunner", 3, 23, 1, "symbol-interface"),
            new OutlineEntry("Mode", 7, 17, 1, "symbol-enum"),
            new OutlineEntry("ComputeAsync", 8, 27, 1, "symbol-method"),
            new OutlineEntry("Count", 15, 15, 1, "symbol-property"),
            new OutlineEntry("count", 16, 25, 1, "symbol-field"),
        ], csEntries);

        const string d = """
            class Engine
            {
                int speed, power = 1;
                void tick()
                {
                    if (speed > 0)
                        return;
                }
            }
            void standalone() { }
            """;

        List<OutlineEntry> dEntries = HexOutline.Fresh(d, "engine.d");
        Assert.Equal(
        [
            new OutlineEntry("Engine", 0, 6, 0, "symbol-class"),
            new OutlineEntry("speed", 2, 8, 1, "symbol-field"),
            new OutlineEntry("power", 2, 15, 1, "symbol-field"),
            new OutlineEntry("tick", 3, 9, 1, "symbol-method"),
            new OutlineEntry("standalone", 9, 5, 0, "symbol-method"),
        ], dEntries);

        const string slang = """
            struct VertexInput
            {
                float3 pos;
            };
            float4 main(VertexInput input)
            {
                float x = 1.0;
                return float4(x, x, x, 1.0);
            }
            """;

        List<OutlineEntry> slangEntries = HexOutline.Fresh(slang, "shader.slang");
        Assert.Equal(
        [
            new OutlineEntry("VertexInput", 0, 7, 0, "symbol-struct"),
            new OutlineEntry("main", 4, 7, 0, "symbol-method"),
        ], slangEntries);

        const string py = """
            class Loader:
                async def fetch(self):
                    if True:
                        return 1
            def helper():
                pass
            """;

        List<OutlineEntry> pyEntries = HexOutline.Fresh(py, "tool.py");
        Assert.Equal(
        [
            new OutlineEntry("Loader", 0, 6, 0, "symbol-class"),
            new OutlineEntry("fetch", 1, 14, 1, "symbol-method"),
            new OutlineEntry("helper", 4, 4, 0, "symbol-method"),
        ], pyEntries);
    }

    [Fact]
    public void Fresh_extracts_exact_symbols_for_ts_json_yaml_and_md()
    {
        const string ts = """
            export interface Config {
                name: string;
            }
            export async function start() {
                const value = 42;
                if (value) return;
            }
            const run = (x: number) => x
            enum Kind { A }
            """;

        List<OutlineEntry> tsEntries = HexOutline.Fresh(ts, "app.ts");
        Assert.Equal(
        [
            new OutlineEntry("Config", 0, 17, 0, "symbol-interface"),
            new OutlineEntry("start", 3, 22, 0, "symbol-method"),
            new OutlineEntry("run", 7, 6, 0, "symbol-method"),
            new OutlineEntry("Kind", 8, 5, 0, "symbol-enum"),
        ], tsEntries);

        const string json = """
            {
              "name": "hex",
              "nested": {
                "a:b": [
                  "ignored: value",
                  {
                    "tooDeep": 1
                  }
                ]
              }
            }
            """;

        List<OutlineEntry> jsonEntries = HexOutline.Fresh(json, "config.json");
        Assert.Equal(
        [
            new OutlineEntry("name", 1, 3, 0, "symbol-key"),
            new OutlineEntry("nested", 2, 3, 0, "symbol-key"),
            new OutlineEntry("a:b", 3, 5, 1, "symbol-key"),
        ], jsonEntries);

        const string yaml = """
            # commented: key
            service:
              'my.key': 1
              # indented: comment
              nested:
                deep:
                    tooDeep: 2
            """;

        List<OutlineEntry> yamlEntries = HexOutline.Fresh(yaml, "config.yaml");
        Assert.Equal(
        [
            new OutlineEntry("service", 1, 0, 0, "symbol-key"),
            new OutlineEntry("my.key", 2, 2, 1, "symbol-key"),
            new OutlineEntry("nested", 4, 2, 1, "symbol-key"),
            new OutlineEntry("deep", 5, 4, 2, "symbol-key"),
        ], yamlEntries);

        const string md = """
            # Title
            #notag
            ## Section
            ```csharp
            # NotAHeading
            ```
            ## AfterFence
            """;

        List<OutlineEntry> mdEntries = HexOutline.Fresh(md, "notes.md");
        Assert.Equal(
        [
            new OutlineEntry("Title", 0, 2, 0, "symbol-string"),
            new OutlineEntry("Section", 2, 3, 1, "symbol-string"),
            new OutlineEntry("AfterFence", 6, 3, 1, "symbol-string"),
        ], mdEntries);
    }

    [Fact]
    public void Fresh_cs_2000_non_declaration_lines_stays_under_tight_allocation_budget()
    {
        var sb = new StringBuilder();
        sb.AppendLine("public class LargeService");
        sb.AppendLine("{");
        sb.AppendLine("    public void Run()");
        sb.AppendLine("    {");
        for (int i = 0; i < 2000; i++)
        {
            sb.AppendLine((i % 4) switch
            {
                0 => "        var value = 1 + 1;",
                1 => "        if (value > 10) return;",
                2 => "        new Helper(value);",
                _ => "        Log(value);"
            });
        }
        sb.AppendLine("    }");
        sb.AppendLine("}");
        string text = sb.ToString();

        // Warm up static FrozenSet and generated regex state before measuring.
        List<OutlineEntry> warmup = HexOutline.Fresh(text, "LargeService.cs");
        Assert.Equal(2, warmup.Count);

        long before = GC.GetAllocatedBytesForCurrentThread();
        List<OutlineEntry> entries = HexOutline.Fresh(text, "LargeService.cs");
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;

        Assert.Equal(2, entries.Count);
        Assert.True(allocated < 2000 * 4, $"Expected < 8000 B for 2000 non-declaration C# lines, got {allocated} B");
    }

    [Fact]
    public void Fresh_json_2000_non_matching_lines_stays_under_tight_allocation_budget()
    {
        var sb = new StringBuilder();
        sb.AppendLine("{");
        sb.AppendLine("  \"items\": [");
        for (int i = 0; i < 2000; i++)
        {
            sb.AppendLine((i % 4) switch
            {
                0 => "    \"value:ignored\",",
                1 => "    12345,",
                2 => "        \"tooDeep\": true,",
                _ => "    { }"
            });
        }
        sb.AppendLine("  ],");
        sb.AppendLine("  \"tail\": true");
        sb.AppendLine("}");
        string text = sb.ToString();

        List<OutlineEntry> warmup = HexOutline.Fresh(text, "large.json");
        Assert.Equal(2, warmup.Count);

        long before = GC.GetAllocatedBytesForCurrentThread();
        List<OutlineEntry> entries = HexOutline.Fresh(text, "large.json");
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;

        Assert.Equal(2, entries.Count);
        Assert.True(allocated < 2000 * 4, $"Expected < 8000 B for 2000 non-matching JSON lines, got {allocated} B");
    }
}
