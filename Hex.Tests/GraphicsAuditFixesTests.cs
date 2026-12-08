using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

using Hex.Core.Modules;
using Hex.Dawn;
using Hex.Module.Notebooks;

using Horizon.Graphics;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class GraphicsModuleFallbackTests
{
    [Fact]
    public void Markdown_with_math_falls_back_to_raw_markdown_labels_when_graphics_is_disabled()
    {
        bool wasEnabled = HexModules.IsEnabled(HexModuleId.Graphics);
        HexModules.SetEnabled(HexModuleId.Graphics, false);
        try
        {
            var controller = new NotebookController(new GraphicsAuditFixesTests.FakeNotebookHost());
            var panel = new StackPanel { Direction = UIDirection.Vertical };
            var pictures = new List<NotebookPicture>();
            const string markdown = "Beam deflection $E=mc^2$ is linear.\n\n$$a^2 + b^2 = c^2$$";

            controller.WriteMarkdown(panel, markdown, "markdown", pictures);

            Assert.Empty(pictures);
            Assert.NotEmpty(panel.Children);
            Assert.All(panel.Children, child => Assert.IsType<Label>(child));
            string renderedText = string.Concat(panel.Children.OfType<Label>().Select(label => label.Text));
            Assert.Contains("$E=mc^2$", renderedText, StringComparison.Ordinal);
            Assert.Contains("$$a^2 + b^2 = c^2$$", renderedText, StringComparison.Ordinal);
            Assert.DoesNotContain("Cannot render output", renderedText, StringComparison.OrdinalIgnoreCase);
            Assert.DoesNotContain("Graphics module is off", renderedText, StringComparison.OrdinalIgnoreCase);
        }
        finally
        {
            HexModules.SetEnabled(HexModuleId.Graphics, wasEnabled);
        }
    }
}

public sealed class GraphicsAuditFixesTests : IDisposable
{
    private const float Density = 2.0f;
    private readonly string tempFolder = Path.Combine(Path.GetTempPath(), "hex-gfx-audit-" + Guid.NewGuid().ToString("N")[..8]);

    public GraphicsAuditFixesTests() => Directory.CreateDirectory(tempFolder);

    public void Dispose()
    {
        try { Directory.Delete(tempFolder, recursive: true); } catch (Exception) { }
    }

    [Fact]
    public void Svg_sanitizer_blocks_css_comment_and_whitespace_url_bypasses_and_forbidden_constructs()
    {
        ImagePixels bypassedCss = GraphicsRender.Svg("""
            <svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">
              <style>@/*c*/import url ( 'http://127.0.0.1:1/never.css' ); .bad { fill: u/*x*/rl(http://127.0.0.1:1/never.svg#g); }</style>
              <g xml:base="http://127.0.0.1:1/base/">
                <iframe src="http://127.0.0.1:1/frame.html"/>
                <animate attributeName="href" to="http://127.0.0.1:1/anim.png"/>
                <set attributeName="href" to="http://127.0.0.1:1/set.png"/>
                <animateTransform attributeName="transform" type="rotate" from="0" to="360"/>
              </g>
              <rect width="20" height="20" fill="none" style="fill: url ( http://127.0.0.1:1/style.svg#g )"/>
              <image href="http://127.0.0.1:1/never.png" width="20" height="20"/>
            </svg>
            """, Density).Pixels;

        Assert.All(bypassedCss.Pixels.Where((_, index) => index % 4 == 3), alpha => Assert.Equal((byte)0, alpha));

        ImagePixels safeStyle = GraphicsRender.Svg("""
            <svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">
              <style>/* benign comment */ .ok { fill: red; }</style>
              <rect class="ok" width="20" height="20"/>
            </svg>
            """, Density).Pixels;

        int center = ((safeStyle.Height / 2) * safeStyle.Width + (safeStyle.Width / 2)) * 4;
        Assert.True(safeStyle.Pixels[center] > 200);
        Assert.True(safeStyle.Pixels[center + 3] > 200);
    }

    [Fact]
    public void Svg_sanitizer_injects_default_namespace_on_bare_svg_and_allows_webp_data_uri()
    {
        ImagePixels bare = GraphicsRender.Svg("<svg width=\"20\" height=\"20\"><rect width=\"20\" height=\"20\" fill=\"red\"/></svg>", Density).Pixels;
        int center = ((bare.Height / 2) * bare.Width + (bare.Width / 2)) * 4;
        Assert.True(bare.Pixels[center] > 200);
        Assert.True(bare.Pixels[center + 3] > 200);

        string webpBase64 = Convert.ToBase64String(PhotoWebPTests.Still(8, 8, 255, 0, 0));
        ImagePixels webp = GraphicsRender.Svg(
            $"<svg width=\"16\" height=\"16\"><image href=\"data:image/webp;base64,{webpBase64}\" width=\"16\" height=\"16\"/></svg>",
            Density).Pixels;
        int webpCenter = ((webp.Height / 2) * webp.Width + (webp.Width / 2)) * 4;
        Assert.True(webp.Pixels[webpCenter] > 200);
        Assert.True(webp.Pixels[webpCenter + 3] > 200);
    }

    [Fact]
    public void Svg_sanitizer_enforces_element_count_depth_and_use_expansion_dos_bounds()
    {
        string tooManyElements = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">"
            + string.Concat(Enumerable.Repeat("<g/>", 50_005))
            + "</svg>";
        Assert.Throws<ArgumentException>(() => GraphicsRender.Svg(tooManyElements, 1.0f));

        string tooDeep = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">"
            + string.Concat(Enumerable.Repeat("<g>", 135))
            + string.Concat(Enumerable.Repeat("</g>", 135))
            + "</svg>";
        Assert.Throws<ArgumentException>(() => GraphicsRender.Svg(tooDeep, 1.0f));

        var billionLaughs = new System.Text.StringBuilder();
        billionLaughs.Append("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs>");
        billionLaughs.Append("<g id=\"a0\"><rect width=\"1\" height=\"1\"/></g>");
        for (int i = 1; i <= 20; i++)
            billionLaughs.Append($"<g id=\"a{i}\"><use href=\"#a{i - 1}\"/><use href=\"#a{i - 1}\"/></g>");
        billionLaughs.Append("</defs><use href=\"#a20\"/></svg>");
        Assert.Throws<ArgumentException>(() => GraphicsRender.Svg(billionLaughs.ToString(), 1.0f));

        const string cyclicUse = """
            <svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
              <defs><g id="loop"><use href="#loop"/></g></defs>
              <use href="#loop"/>
            </svg>
            """;
        Assert.Throws<ArgumentException>(() => GraphicsRender.Svg(cyclicUse, 1.0f));
    }

    [Theory]
    [InlineData(float.NaN)]
    [InlineData(float.PositiveInfinity)]
    [InlineData(float.NegativeInfinity)]
    [InlineData(0.0f)]
    [InlineData(-1.5f)]
    public void Non_finite_or_non_positive_density_and_zoom_are_rejected(float bad)
    {
        const string svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><rect width=\"20\" height=\"20\"/></svg>";
        Assert.Throws<ArgumentException>(() => GraphicsRender.Svg(svg, bad));
        Assert.Throws<ArgumentException>(() => GraphicsRender.Math("E=mc^2", bad));
        Assert.Throws<ArgumentException>(() => GraphicsRender.Math("E=mc^2", 1.0f, zoom: bad));
        Assert.Throws<ArgumentException>(() => GraphicsRender.MarkdownMath("$E=mc^2$", bad));
        Assert.Throws<ArgumentException>(() => GraphicsRender.MarkdownMath("$E=mc^2$", 1.0f, zoom: bad));
    }

    [Fact]
    public void Extreme_positive_density_zoom_and_nan_width_clamp_to_finite_natural_sizes()
    {
        const string svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><rect width=\"20\" height=\"20\"/></svg>";
        GraphicPixels tinySvg = GraphicsRender.Svg(svg, 1e-30f);
        Assert.True(float.IsFinite(tinySvg.Natural.X) && tinySvg.Natural.X > 0);
        Assert.True(float.IsFinite(tinySvg.Natural.Y) && tinySvg.Natural.Y > 0);

        GraphicPixels hugeSvg = GraphicsRender.Svg(svg, 1000.0f);
        Assert.True(float.IsFinite(hugeSvg.Natural.X) && hugeSvg.Natural.X > 0);
        Assert.True(float.IsFinite(hugeSvg.Natural.Y) && hugeSvg.Natural.Y > 0);

        GraphicPixels math = GraphicsRender.Math("E=mc^2", 1e-30f, prose: false, transparent: true, width: float.NaN, zoom: 1e-30f);
        Assert.True(float.IsFinite(math.Natural.X) && math.Natural.X > 0);
        Assert.True(float.IsFinite(math.Natural.Y) && math.Natural.Y > 0);

        GraphicPixels mdMath = GraphicsRender.MarkdownMath("$E=mc^2$", 1e-30f, width: float.NaN, zoom: 1000.0f);
        Assert.True(float.IsFinite(mdMath.Natural.X) && mdMath.Natural.X > 0);
        Assert.True(float.IsFinite(mdMath.Natural.Y) && mdMath.Natural.Y > 0);
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int FakeAbi99() => 99;

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int FakeAbi1() => 1;

    [Fact]
    public unsafe void Native_load_error_missing_export_and_abi_mismatch_diagnostics_are_preserved()
    {
        string modulesDir = Path.Combine(tempFolder, "modules");
        Directory.CreateDirectory(modulesDir);
        string dummyName = "Hex.AuditDummy." + Guid.NewGuid().ToString("N")[..6];
        string fileName = HexNativeModule.CandidateFileNames(dummyName)[0];
        File.WriteAllText(Path.Combine(modulesDir, fileName), "not a valid native binary");

        HexNativeModule badBinary = HexNativeModule.TryLoad(dummyName, tempFolder);
        Assert.False(badBinary.IsLoaded);
        Assert.Null(GraphicsRenderBackend.TryLoadNativeModule(badBinary, 1, out string? loadError));
        Assert.NotNull(loadError);
        Assert.Contains("Failed to load", loadError, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("not installed", loadError, StringComparison.OrdinalIgnoreCase);

        nint abi1 = (nint)(delegate* unmanaged[Cdecl]<int>)&FakeAbi1;
        Assert.Null(GraphicsRenderBackend.ValidateNativeExports(
            isLoaded: true,
            resolvedPath: "/fake/Hex.Notebooks.Render.dll",
            loadError: null,
            getExport: symbol => symbol == "hex_nb_abi_version" ? (nint?)abi1 : null,
            expectedAbiVersion: 1,
            out string? missingExportError));
        Assert.Contains("hex_nb_free", missingExportError, StringComparison.Ordinal);

        nint abi99 = (nint)(delegate* unmanaged[Cdecl]<int>)&FakeAbi99;
        nint stub = 0x1234;
        Assert.Null(GraphicsRenderBackend.ValidateNativeExports(
            isLoaded: true,
            resolvedPath: "/fake/Hex.Notebooks.Render.dll",
            loadError: null,
            getExport: symbol => symbol == "hex_nb_abi_version" ? (nint?)abi99 : stub,
            expectedAbiVersion: 1,
            out string? abiError));
        Assert.Contains("ABI version 99, expected 1", abiError, StringComparison.Ordinal);
    }

    [Fact]
    public unsafe void BackendSlot_does_not_permanently_latch_on_failure_and_logs_error_once()
    {
        var slot = new GraphicsRenderBackend.BackendSlot();
        var logged = new List<string>();
        nint abi99 = (nint)(delegate* unmanaged[Cdecl]<int>)&FakeAbi99;
        nint abi1 = (nint)(delegate* unmanaged[Cdecl]<int>)&FakeAbi1;
        nint stub = 0x1234;

        GraphicsRenderBackend.NativeExports? TryBadNative(out string? err) =>
            GraphicsRenderBackend.ValidateNativeExports(
                true, "/fake/Hex.Notebooks.Render.dll", null,
                sym => sym == "hex_nb_abi_version" ? abi99 : stub,
                1, out err);

        GraphicsRenderBackend.NativeExports? TryGoodNative(out string? err) =>
            GraphicsRenderBackend.ValidateNativeExports(
                true, "/fake/Hex.Notebooks.Render.dll", null,
                sym => sym == "hex_nb_abi_version" ? abi1 : stub,
                1, out err);

        slot.Ensure(
            () => (TryBadNative(out string? err), err),
            static () => (null, null),
            static () => true,
            logged.Add);

        Assert.False(slot.IsInitialized);
        Assert.NotNull(slot.Error);
        Assert.Contains("ABI version 99, expected 1", slot.Error, StringComparison.Ordinal);
        Assert.Single(logged);

        // Retrying with the same failure does not latch and does not spam duplicate error logs.
        slot.Ensure(
            () => (TryBadNative(out string? err), err),
            static () => (null, null),
            static () => true,
            logged.Add);

        Assert.False(slot.IsInitialized);
        Assert.Single(logged);

        // Once the native module is available/compatible, the slot initializes cleanly.
        slot.Ensure(
            () => (TryGoodNative(out string? err), err),
            static () => (null, null),
            static () => true,
            logged.Add);

        Assert.True(slot.IsInitialized);
        Assert.Null(slot.Error);
        Assert.NotNull(slot.Native);
    }

    [Fact]
    public async Task WaitForRenderUploadAsync_cancels_immediately_without_deadlock_and_exits_when_window_missing()
    {
        var host = new FakeNotebookHost();
        var controller = new NotebookController(host);

        // Missing WindowManager must not deadlock waiting for an upload signal.
        bool uploaded = await controller.WaitForRenderUploadAsync(CancellationToken.None, requireWindowManager: true);
        Assert.False(uploaded);

        // Explicit cancellation token interrupts WaitAsync immediately even if upload is never signaled.
        using var cts = new CancellationTokenSource(TimeSpan.FromMilliseconds(30));
        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => controller.WaitForRenderUploadAsync(cts.Token, requireWindowManager: false));

        controller.CancelNotebookRenders();
        controller.Dispose();
    }

    [Fact]
    public void Lru_render_key_caches_evict_only_oldest_entries_without_full_clear_thundering_herd()
    {
        var controller = new NotebookController(new FakeNotebookHost());

        JsonNode hotDisplay = controller.GetDisplayMathKeyForTests("hot-eq");
        for (int i = 0; i < 511; i++)
            controller.GetDisplayMathKeyForTests($"eq-{i}");
        Assert.Equal(512, controller.DisplayMathCacheCountForTests);

        // Touch hotDisplay so it moves to MRU, while eq-0 stays LRU.
        Assert.Same(hotDisplay, controller.GetDisplayMathKeyForTests("hot-eq"));

        // Inserting one more key evicts eq-0, leaving hotDisplay and the other 510 entries intact.
        controller.GetDisplayMathKeyForTests("eq-overflow");
        Assert.Equal(512, controller.DisplayMathCacheCountForTests);
        Assert.Same(hotDisplay, controller.GetDisplayMathKeyForTests("hot-eq"));

        JsonNode coldOriginal = controller.GetDisplayMathKeyForTests("cold-eq");
        for (int i = 0; i < 512; i++)
            controller.GetDisplayMathKeyForTests($"flush-{i}");
        Assert.Equal(512, controller.DisplayMathCacheCountForTests);
        Assert.NotSame(coldOriginal, controller.GetDisplayMathKeyForTests("cold-eq"));

        // Verify prose math (512) and mermaid (128) caches also stay bounded and retain hot items.
        JsonNode hotProse = controller.GetProseMathKeyForTests("x", 400, 1);
        for (int i = 0; i < 520; i++)
        {
            if (i % 100 == 0)
                Assert.Same(hotProse, controller.GetProseMathKeyForTests("x", 400, 1));
            controller.GetProseMathKeyForTests($"p-{i}", 400, 1);
        }
        Assert.Equal(512, controller.ProseMathCacheCountForTests);
        Assert.Same(hotProse, controller.GetProseMathKeyForTests("x", 400, 1));

        JsonNode hotMermaid = controller.GetMermaidKeyForTests("<svg id='hot'/>");
        for (int i = 0; i < 140; i++)
        {
            if (i % 30 == 0)
                Assert.Same(hotMermaid, controller.GetMermaidKeyForTests("<svg id='hot'/>"));
            controller.GetMermaidKeyForTests($"<svg id='m-{i}'/>");
        }
        Assert.Equal(128, controller.MermaidCacheCountForTests);
        Assert.Same(hotMermaid, controller.GetMermaidKeyForTests("<svg id='hot'/>"));
    }

    internal sealed class FakeNotebookHost : INotebookHost
    {
        public DawnContext Context => null!;
        public HexLanguages Languages => null!;
        public UIFont? CodeFont => null;
        public float CodeTextScale => 0.16f;
        public float CaretGlide => 0f;
        public bool Unloaded { get; set; }
        public Texture? BackdropPicture => null;
        public UIWrapShape? BackdropShape => null;
        public string StatusBarMessage => string.Empty;

        public bool IsAgentPictureInUse(Texture texture) => false;
        public void WarmMarkdownGrammarOnce() { }
        public void ReleaseTextureLater(Texture texture) { }
        public void ZoomCode(float factor, bool smooth = false) { }
        public float CodeZoomFactor(float steps) => 1f;
        public void PinchZoomOn(UIComponent target, float factor) { }
        public void SmartZoomOn(UIComponent target) { }
        public void Undo() { }
        public void SetContextMenu(ContextMenu menu) { }
        public void ShowExplorerAt(string target) { }
        public string McpPath(string path) => path;
        public void OnDocumentTabsDirty() { }

        public bool PredictionSessionActive => false;
        public void PreparePredictionCell(HexDocument document, CodeEditor editor, object notebook, object cell) { }
        public void PredictionEditedCell(HexDocument document, CodeEditor editor, object notebook, object cell) { }
        public void ForgetPredictionCell(HexDocument document, CodeEditor editor, object notebook, object cell) { }
        public void OnNotebookPredictionPathsClosed(IEnumerable<string> paths) { }
    }
}
