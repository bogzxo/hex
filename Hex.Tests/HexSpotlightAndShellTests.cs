using System.Diagnostics;
using System.IO.Pipes;
using System.Text;

using Hex.Shell;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexSpotlightAndShellTests
{
    [Fact]
    public void SpotlightCalcRejectsOverflowAndOverlongUnderscoredNumbers()
    {
        Assert.False(HexSpotlightCalc.TryEvaluate("1e309", out _));
        Assert.False(HexSpotlightCalc.TryEvaluate("-1e309", out _));
        Assert.False(HexSpotlightCalc.TryEvaluate("1e309 * 0", out _));
        Assert.False(HexSpotlightCalc.TryEvaluate("1 / 1e309", out _));

        string overlongUnderscored = "1_" + new string('2', 128);
        Assert.False(HexSpotlightCalc.TryEvaluate(overlongUnderscored, out _));

        Assert.True(HexSpotlightCalc.TryEvaluate("1_000 + 2_000", out SpotlightCalcResult valid));
        Assert.Equal("3000", valid.Answer);
    }

    [Theory]
    [InlineData("rgb(1, 2, 3,)")]
    [InlineData("rgb(1, 2, 3, )")]
    [InlineData("rgba(1, 2, 3, 0.5,)")]
    [InlineData("rgb(1, 2, 3, 4)")]
    [InlineData("rgb()")]
    [InlineData("rgba()")]
    [InlineData("rgba(10, 20, 30, 1.5)")]
    [InlineData("rgba(10, 20, 30, 1.99)")]
    public void SpotlightCalcRejectsTrailingCommasAndInvalidRgbArgs(string query)
    {
        Assert.False(HexSpotlightCalc.TryEvaluate(query, out _));
    }

    [Fact]
    public void SpotlightCalcAcceptsValidRgbaAlphaForms()
    {
        Assert.True(HexSpotlightCalc.TryEvaluate("rgba(10, 20, 30, 0.5)", out SpotlightCalcResult half));
        Assert.True(half.SwatchColor.HasValue);
        Assert.InRange(half.SwatchColor!.Value.W, 0.49f, 0.51f);

        Assert.True(HexSpotlightCalc.TryEvaluate("rgba(10, 20, 30, 128)", out SpotlightCalcResult byteAlpha));
        Assert.True(byteAlpha.SwatchColor.HasValue);
        Assert.InRange(byteAlpha.SwatchColor!.Value.W, 0.49f, 0.51f);

        Assert.True(HexSpotlightCalc.TryEvaluate("rgba(10, 20, 30)", out SpotlightCalcResult threeArgs));
        Assert.Equal("#0A141EFF", threeArgs.Answer);
    }

    [Fact]
    public void HexTextGetOverloadsAndTitleCaseBehaveExpectedly()
    {
        Assert.Equal("The Hex Link module is off.", HexText.Get("modules.off", ("name", "Hex Link")));
        Assert.Equal("Design for 1280 × 720", HexText.Get("designer_canvas.design_for", ("width", "1280"), ("height", "720")));

        Assert.Equal("@missing.one.arg", HexText.Get("missing.one.arg", ("a", "1")));
        Assert.Equal("@missing.two.args", HexText.Get("missing.two.args", ("a", "1"), ("b", "2")));

        Assert.Equal(string.Empty, HexText.TitleCase(string.Empty));
        const string alreadyTitled = "Save";
        Assert.Same(alreadyTitled, HexText.TitleCase(alreadyTitled));
        Assert.Equal("Save", HexText.TitleCase("save"));
        Assert.Equal("Select Last Output", HexText.TitleCase("Select last output"));
    }

    [Fact]
    public async Task HexInstanceStartsAndDisposesCleanlyWithoutHanging()
    {
        string pipe = $"hex-dispose-test-{Guid.NewGuid():N}";
        var timer = Stopwatch.StartNew();
        using (var instance = new HexInstance(pipe))
        {
            await Task.Delay(30);
        }
        Assert.True(timer.Elapsed < TimeSpan.FromSeconds(5), $"Dispose took too long on idle pipe: {timer.Elapsed}");

        string busyPipe = $"hex-dispose-busy-test-{Guid.NewGuid():N}";
        var busyInstance = new HexInstance(busyPipe);
        using var client = new NamedPipeClientStream(".", busyPipe, PipeDirection.Out);
        using var connectCts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        await client.ConnectAsync(connectCts.Token);

        // Send a partial line with no newline so the server sits in ReadLineAsync while Dispose cancels it.
        byte[] partial = Encoding.UTF8.GetBytes("partial");
        await client.WriteAsync(partial, connectCts.Token);
        await client.FlushAsync(connectCts.Token);

        timer.Restart();
        busyInstance.Dispose();
        Assert.True(timer.Elapsed < TimeSpan.FromSeconds(5), $"Dispose hung while client held stream open: {timer.Elapsed}");
    }
}
