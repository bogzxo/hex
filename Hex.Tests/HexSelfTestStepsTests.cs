using Hex.Shell;

namespace Hex.Tests;

public sealed class HexSelfTestStepsTests
{
    [Fact]
    public void Each_step_stays_current_until_the_scene_completes_it()
    {
        List<string> output = [];
        var script = new HexSelfTestSteps<int>("Face self-test", output.Add);
        script.Enqueue(1);
        script.Enqueue(2);

        Assert.True(script.TryCurrent(out int first, out bool starting));
        Assert.Equal(1, first);
        Assert.True(starting);
        Assert.True(script.TryCurrent(out int stillFirst, out starting));
        Assert.Equal(first, stillFirst);
        Assert.False(starting);

        script.Complete();
        Assert.True(script.TryCurrent(out int second, out starting));
        Assert.Equal(2, second);
        Assert.True(starting);
        script.Complete();

        Assert.False(script.TryCurrent(out _, out _));
        Assert.False(script.TryCurrent(out _, out _));
        Assert.True(script.IsFinished);
        Assert.Equal(["[Face self-test] 0 of 0 checks passed."], output);
    }

    [Fact]
    public void Assertion_exceptions_count_as_failures_and_later_checks_still_run()
    {
        List<string> output = [];
        var script = new HexSelfTestSteps<int>("Photos selftest", output.Add, "passed");
        var exception = new InvalidOperationException("check failed");
        Exception? seen = null;

        script.Check("throws", () => throw exception, failure => seen = failure);
        script.Check("continues", () => true);
        Assert.False(script.TryCurrent(out _, out _));

        Assert.Same(exception, seen);
        Assert.Equal(1, script.Passed);
        Assert.Equal(1, script.Failed);
        Assert.Equal(["[Photos selftest] FAIL: throws", "[Photos selftest] pass: continues",
            "[Photos selftest] 1 of 2 passed"], output);
    }
}
