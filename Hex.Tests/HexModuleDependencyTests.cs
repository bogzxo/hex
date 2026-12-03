using Hex.Core;
using Hex.Core.Modules;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class HexModuleDependencyTests : IDisposable
{
    public HexModuleDependencyTests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    [Fact]
    public void Catalog_validates_cycles_and_missing_requirements_without_throwing()
    {
        var graph = new HexModuleGraph([
            new HexModule("consumer", requires: ["missing"]),
            new HexModule("left", requires: ["right"]),
            new HexModule("right", requires: ["LEFT"]),
            new HexModule("indirect", requires: ["consumer"]),
            new HexModule("healthy")
        ]);

        Assert.Empty(HexModuleCatalog.Graph.Issues);
        Assert.Contains(new HexModuleDependencyIssue("consumer", "missing", Cycle: false), graph.Issues);
        Assert.Equal(2, graph.Issues.Count(issue => issue.Cycle));
        Assert.False(graph.IsActive("consumer", _ => true));
        Assert.False(graph.IsActive("left", _ => true));
        Assert.False(graph.IsActive("indirect", _ => true));
        Assert.True(graph.IsActive("healthy", _ => true));
        Assert.Null(graph.Plan("indirect", true, _ => false));
    }

    [Theory]
    [InlineData(false, false, false, false)]
    [InlineData(false, true, false, false)]
    [InlineData(true, false, false, false)]
    [InlineData(true, true, false, true)]
    [InlineData(true, true, true, false)]
    public void Effective_state_requires_both_switches_and_respects_cli(bool graphics, bool notebooks, bool forced, bool expected)
    {
        var settings = new HexSettings(null);
        settings.SetModuleEnabled(HexModuleId.Graphics, graphics);
        settings.SetModuleEnabled(HexModuleId.Notebooks, notebooks);
        settings.ApplyModules();

        if (forced)
            HexModules.ApplyArguments(["--disable-module=graphics"]);

        Assert.Equal(notebooks, HexModules.IsConfigured(HexModuleId.Notebooks));
        Assert.Equal(graphics, HexModules.IsConfigured(HexModuleId.Graphics));
        Assert.Equal(graphics && !forced, HexModules.IsEnabled(HexModuleId.Graphics));
        Assert.Equal(expected, HexModules.IsEnabled(HexModuleId.Notebooks));
        Assert.Equal(graphics && !forced ? null : HexModuleId.Graphics, HexModules.BlockingRequirement(HexModuleId.Notebooks));
    }

    [Fact]
    public void Saved_choices_cascade_both_ways_and_pending_restart_is_effective()
    {
        var settings = new HexSettings(null);
        settings.ApplyModules();
        HexModuleGraph graph = HexModuleCatalog.Graph;
        var disable = graph.Plan(HexModuleId.Graphics, false, settings.ModuleEnabled)!;
        Assert.Equal([HexModuleId.Notebooks, HexModuleId.Graphics], disable.Select(change => change.Module.Id));
        settings.ApplyModuleChoices(disable);
        HexModules.ApplyModuleChoices(disable);
        Assert.False(HexModules.IsConfigured(HexModuleId.Notebooks));
        Assert.True(HexModules.IsEnabled(HexModuleId.Notebooks));
        Assert.Equal(2, HexModules.PendingModuleRestartCount(settings));

        var enable = graph.Plan(HexModuleId.Notebooks, true, settings.ModuleEnabled)!;
        Assert.Equal([HexModuleId.Graphics, HexModuleId.Notebooks], enable.Select(change => change.Module.Id));
        settings.ApplyModuleChoices(enable);
        HexModules.ApplyModuleChoices(enable);
        Assert.True(settings.ModuleEnabled(HexModuleId.Graphics));
        Assert.True(settings.ModuleEnabled(HexModuleId.Notebooks));
        Assert.Equal(0, HexModules.PendingModuleRestartCount(settings));

        settings.SetModuleEnabled(HexModuleId.Graphics, false);
        Assert.True(HexModules.NeedsRestart(HexModuleId.Notebooks, settings.ModuleEnabled));
        HexModules.ForceOff(HexModuleId.Graphics);
        Assert.Equal(0, HexModules.PendingModuleRestartCount(settings));
    }

    [Fact]
    public void Runtime_hooks_run_once_in_dependency_order()
    {
        var first = new HexModule("test_prerequisite", defaultEnabled: false, restartRequired: false);
        var second = new HexModule("test_dependent", defaultEnabled: false, restartRequired: false, requires: [first.Id]);
        HexModuleCatalog.Register(second);
        try
        {
            Assert.NotNull(HexModuleCatalog.Graph.IssueOf(second.Id));
            Assert.False(HexModules.IsEnabled(second.Id));
            HexModuleCatalog.Register(first);
            Assert.Null(HexModuleCatalog.Graph.IssueOf(second.Id));

            var settings = new HexSettings(null);
            settings.ApplyModules();
            var transitions = new List<string>();
            using var firstOn = HexModules.OnEnabled(first.Id, () => transitions.Add("first on"));
            using var firstOff = HexModules.OnDisabled(first.Id, () => transitions.Add("first off"));
            using var secondOn = HexModules.OnEnabled(second.Id, () => transitions.Add("second on"));
            using var secondOff = HexModules.OnDisabled(second.Id, () => transitions.Add("second off"));
            var enable = HexModuleCatalog.Graph.Plan(second.Id, true, settings.ModuleEnabled)!;
            settings.ApplyModuleChoices(enable);
            HexModules.ApplyModuleChoices(enable);
            HexModules.ApplyModuleChoices(enable);
            HexModules.ForceOff(first.Id);

            Assert.Equal(["first on", "second on", "second off", "first off"], transitions);
            Assert.True(HexModules.IsConfigured(second.Id));
            Assert.False(HexModules.IsEnabled(second.Id));
        }
        finally
        {
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(second.Id);
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(first.Id);
        }
    }
}
