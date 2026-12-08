using System.Xml.Linq;

using Hex.Core;
using Hex.Core.Projects;
using Hex.Dawn;

using Horizon.HIDL.Runtime;

namespace Hex.Tests;

/// <summary>
/// Unit and allocation tests for zero-allocation <see cref="HexHubChats"/> struct enumeration,
/// <see cref="HexTestExplorer"/> case formatting and temp result cleanup, and <see cref="HexEvaluation"/>
/// cancellation-token disposal and result stamp isolation.
/// </summary>
public sealed class ExplorerTasksValuesAgentsTests
{
    [Fact]
    public void HexHubChats_GetEnumerator_iterates_with_zero_allocations_and_supports_linq()
    {
        var hub = new HexAgentHub();
        hub.Chats.Add(new HexAgentChat(1, "claude_code"));
        hub.Chats.Add(new HexAgentChat(2, "codex"));
        hub.Chats.Add(new HexAgentChat(3, "claude_code"));

        int sumIds = 0;
        for (int warm = 0; warm < 32; warm++)
        {
            foreach (HexAgentChat chat in hub.Chats)
                sumIds += chat.Id;
        }

        long before = GC.GetAllocatedBytesForCurrentThread();
        for (int i = 0; i < 500; i++)
        {
            foreach (HexAgentChat chat in hub.Chats)
                sumIds += chat.Id;
        }
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        Assert.Equal(0, allocated);
        Assert.True(sumIds > 0);

        // Explicit IEnumerable<HexAgentChat> implementation preserves LINQ support.
        Assert.Equal([1, 2, 3], hub.Chats.Select(chat => chat.Id).ToArray());

        // Growing the hub while iterating visits the newly added chat too.
        var visited = new List<int>();
        foreach (HexAgentChat chat in hub.Chats)
        {
            visited.Add(chat.Id);
            if (chat.Id == 1)
                hub.Chats.Add(new HexAgentChat(4, "codex"));
        }
        Assert.Equal([1, 2, 3, 4], visited);
    }

    [Fact]
    public void HexTestExplorer_CaseDisplayName_handles_missing_parenthesis_without_throwing()
    {
        Assert.Equal("TheoryMethod(x: 42)", HexTestExplorer.CaseDisplayName("TheoryMethod", "Namespace.Fixture.TheoryMethod(x: 42)"));
        Assert.Equal("TheoryMethod", HexTestExplorer.CaseDisplayName("TheoryMethod", "Namespace.Fixture.TheoryMethod"));
        Assert.Equal("TheoryMethod", HexTestExplorer.CaseDisplayName("TheoryMethod", string.Empty));
    }

    [Fact]
    public void HexTestExplorer_Read_deletes_temporary_trx_and_runsettings_files()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-tests");
        Directory.CreateDirectory(folder);
        string trx = Path.Combine(folder, $"unit-{Guid.NewGuid():N}.trx");
        string settings = Path.ChangeExtension(trx, ".runsettings");
        try
        {
            XNamespace ns = "http://microsoft.com/schemas/VisualStudio/TeamTest/2010";
            var doc = new XElement(ns + "TestRun",
                new XElement(ns + "Results",
                    new XElement(ns + "UnitTestResult",
                        new XAttribute("testName", "Tests.Sample.Case(value: 1)"),
                        new XAttribute("outcome", "Passed"))));
            File.WriteAllText(trx, doc.ToString());
            File.WriteAllText(settings, "<RunSettings />");

            List<DotnetTestResult> read = HexTestExplorer.Read(trx);

            DotnetTestResult single = Assert.Single(read);
            Assert.Equal("Tests.Sample.Case(value: 1)", single.FullName);
            Assert.Equal(DotnetTestOutcome.Passed, single.Outcome);
            Assert.False(File.Exists(trx));
            Assert.False(File.Exists(settings));
        }
        finally
        {
            try { if (File.Exists(trx)) File.Delete(trx); } catch (IOException) { }
            try { if (File.Exists(settings)) File.Delete(settings); } catch (IOException) { }
        }
    }

    [Fact]
    public void HexEvaluation_rapid_re_evaluation_isolates_stamps_and_disposes_cancellation()
    {
        var evaluation = new HexEvaluation();
        var emptyOpen = new Dictionary<string, string>();

        evaluation.Run("let a = 0; while (true) { a = a + 1; }", null, null, emptyOpen, "docA");
        evaluation.Run("let b = 0; while (true) { b = b + 1; }", null, null, emptyOpen, "docB");
        evaluation.Run("let answer = 42;", null, null, emptyOpen, "docC");

        HexValues? result = null;
        object? stamp = null;
        Assert.True(SpinWait.SpinUntil(() =>
        {
            result = evaluation.TakeFinished(out stamp);
            return result is not null;
        }, 5_000), "Expected final evaluation result");

        Assert.Equal("docC", stamp);
        Assert.Null(result!.Error);
        Assert.Equal(42f, Assert.IsType<NumberValue>(Assert.Single(result.Declared, pair => pair.Name == "answer").Value).Value);

        // Superseded runs never leak back into finished after completion.
        Thread.Sleep(50);
        Assert.Null(evaluation.TakeFinished());

        // Cancel stops an in-flight evaluation and leaves no finished result.
        evaluation.Run("while (true) { }", null, null, emptyOpen, "docCancelled");
        evaluation.Cancel();
        Thread.Sleep(50);
        Assert.Null(evaluation.TakeFinished());

        // Console Ask completes cleanly and disposes its CancellationTokenSource.
        Assert.True(evaluation.Ask(result.Runtime, [], "answer + 8", _ => { }));
        string? consoleAnswer = null;
        Assert.True(SpinWait.SpinUntil(() =>
        {
            consoleAnswer = evaluation.TakeAnswer();
            return consoleAnswer is not null;
        }, 5_000), "Expected console answer");
        Assert.False(evaluation.Answering);
        Assert.Equal("50", consoleAnswer);
    }
}
