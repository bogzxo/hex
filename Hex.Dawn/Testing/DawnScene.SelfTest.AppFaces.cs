namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private IEnumerable<(string Name, string About, Action<HexPointerScript> Run)> ModuleSelfTestSuites()
    {
        foreach (HexChildSelfTestSuite suite in DawnProgram.ModuleSelfTests?.Invoke() ?? [])
            yield return (suite.Name, suite.About, test => TestAppFace(test, suite));
    }

    private static void TestAppFace(HexPointerScript test, HexChildSelfTestSuite suite)
    {
        var run = new HexChildSelfTestRun(suite);
        test.Run(run.Start);
        test.WaitFor(() => run.Finished, (float)suite.Timeout.TotalSeconds);
        test.Check(suite.Check, run.ReportResult);
        test.Run(run.Dispose);
    }
}
