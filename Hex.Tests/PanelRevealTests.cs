using Hex.Core;
using Hex.Dawn;

namespace Hex.Tests;

public sealed class PanelRevealTests
{
    [Theory]
    [InlineData(false, false, false, true)]
    [InlineData(false, true, false, true)]
    [InlineData(true, false, false, false)]
    [InlineData(true, true, false, false)]
    [InlineData(true, false, true, false)]
    [InlineData(true, true, true, true)]
    public void Only_the_person_brings_the_panel_up_and_an_agent_the_terminal_only_when_the_setting_says(
        bool agent, bool console, bool agentsRevealTerminal, bool reveals)
    {
        Assert.Equal(reveals, HexPanelReveal.Reveals(agent ? PanelAsker.Agent : PanelAsker.Person, console, agentsRevealTerminal));
    }

    [Theory]
    [InlineData("hex_click", true)]
    [InlineData("hex_key", true)]
    [InlineData("hex_type", true)]
    [InlineData("hex_terminal_run", false)]
    [InlineData("hex_terminal_send", false)]
    [InlineData("hex_terminal", false)]
    [InlineData("hex_run_task", false)]
    [InlineData("hex_run_command", false)]
    [InlineData("hex_debug_start", false)]
    public void Tools_that_drive_the_screen_are_the_persons_and_the_rest_the_agents(string tool, bool drives)
    {
        Assert.Equal(drives, HexPanelReveal.DrivesScreen(tool));
    }

    [Fact]
    public void The_asker_is_the_person_unless_an_agent_s_call_is_going_and_a_show_command_inside_one_is_the_person_s()
    {
        Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);
        using (HexPanelReveal.AsAgent())
        {
            Assert.Equal(PanelAsker.Agent, HexPanelReveal.Current);
            Assert.True(HexPanelReveal.Quiet);
            using (HexPanelReveal.AsPerson())
                Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);
            Assert.Equal(PanelAsker.Agent, HexPanelReveal.Current);
        }

        Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);

        // A default scope (a screen tool's step) ends nothing
        using (default(HexPanelReveal.Scope))
            Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);
        Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);
    }

    [Fact]
    public void What_an_agent_left_to_finish_later_is_still_the_agent_s_and_the_person_s_still_the_person_s()
    {
        PanelAsker? seen = null;
        Action<int, string>? agents;
        using (HexPanelReveal.AsAgent())
            agents = HexPanelReveal.Keep<int, string>((_, _) => seen = HexPanelReveal.Current);

        // Later, on a tick with nobody's call going
        Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);
        agents!(1, "failed");
        Assert.Equal(PanelAsker.Agent, seen);
        Assert.Equal(PanelAsker.Person, HexPanelReveal.Current);

        Action<int, string> persons = (_, _) => seen = HexPanelReveal.Current;
        Assert.Same(persons, HexPanelReveal.Keep(persons));
        persons(1, "failed");
        Assert.Equal(PanelAsker.Person, seen);
        Assert.Null(HexPanelReveal.Keep((Action?)null));
    }

    [Theory]
    [InlineData(null, false)]
    [InlineData(false, false)]
    [InlineData(true, true)]
    public void The_panel_opens_as_the_workspace_left_it_and_shut_for_one_that_never_said(bool? kept, bool open)
    {
        Assert.Equal(open, HexPanelReveal.OpenAtStart(kept));
    }

    [Fact]
    public void A_workspace_keeps_whether_its_panel_was_left_open()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-panel-" + Guid.NewGuid().ToString("N")[..8]);
        foreach (bool? panel in new bool?[] { true, false, null })
        {
            var workspace = new HexWorkspace { Panel = panel };
            workspace.Folders.Add(folder);
            var read = new HexWorkspace();
            read.Read(workspace.Write(folder), folder);
            Assert.Equal(panel, read.Panel);
        }
    }

    [Fact]
    public void A_fresh_install_has_the_panel_shut_and_agents_running_out_of_sight()
    {
        var settings = new HexSettings(null);
        Assert.True(settings.PanelCollapsed);
        Assert.False(settings.AgentsRevealTerminal);
    }
}
