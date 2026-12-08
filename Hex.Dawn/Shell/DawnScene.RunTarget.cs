using System.Numerics;

using Hex.Core.Projects;

namespace Hex.Dawn;

// The arrow beside the Run button, what F5 and the button run. It drops a menu of the workspace's run tasks, its .NET
// programs and the file on screen (HexTasks.RunTargets), the one picked ticked and kept with the workspace. The button
// says what it runs. A project picked is debugged with F5 where there's a debugger for it and run with Ctrl+F5, a task
// runs as tasks do (F5 debugs one that's a dotnet run of a project), and the file on screen is what F5 always did.
internal sealed partial class DawnScene
{
    private void WireRunTarget()
    {
        layout.Get<Button>("run_target_button").OnPressed = ShowRunTargets;
        WireConfiguration();
        WireLaunchProfiles();
    }

    /// <summary>The menu of what can run, under the arrow, the one that runs now ticked.</summary>
    private void ShowRunTargets()
    {
        var targets = new Menu(Said("run_target.title"));
        foreach (HexRunChoice choice in tasks.RunChoices())
        {
            HexRunChoice picked = choice;
            bool isHorizonPreview = choice.Target?.Kind == HexRunTarget.HORIZON_PREVIEW;
            string icon = isHorizonPreview ? "device-camera-video"
                : choice.Task is not null ? "tasklist"
                : choice.Project is not null ? "project"
                : "file";
            MenuItem item = targets.Add($"{choice.Label}   {choice.Detail}", () => ChooseRunTarget(picked), icon: icon);
            if (isHorizonPreview)
                item.Tone = UITone.Success;
            item.IsChecked = () => picked.Target is { } target ? target.Same(Context.Workspace.RunTarget) : Context.Workspace.RunTarget is null;
        }

        // Hung from the bottom left of the arrow, in the world MenuAt takes. It was given the module's units and the top
        // of the arrow, and came up a long way under it and off to the left
        UIComponent arrow = layout.Get<Button>("run_target_button");
        Context.Windows.MenuAt(targets, chrome.ToWorld(new Vector2(arrow.Bounds.Min.X, arrow.Bounds.Min.Y)));
    }

    /// <summary>Something picked to run, kept with the workspace and said on the button.</summary>
    internal void ChooseRunTarget(HexRunChoice choice)
    {
        Context.Workspace.RunTarget = choice.Target;
        ShowRunTarget();

        // The Solution view has the startup project in bold
        treeDirty |= Side == HexSide.Explorer;
        Say(Said("run_target.chosen", ("name", choice.Label)));
    }

    /// <summary>
    /// The Run button saying what it runs, Play for a layout, Run for the file on screen, or the name of what was picked
    /// with a line about it, and the arrow beside it while there's code rather than a layout. Something picked has the
    /// button whatever's on screen, a file that has nothing to run of its own only has it when nothing is.
    /// </summary>
    private void ShowRunTarget()
    {
        bool tools = LayoutShown;
        var play = layout.Get<Button>("play_button");
        HexRunChoice? chosen = tools ? null : tasks.ChosenRun();
        play.Label = chosen?.Label ?? Said(tools ? "toolbar.play" : "toolbar.run");
        play.Tooltip = chosen is not null
            ? Said("run_target.run_tip", ("name", chosen.Label), ("detail", chosen.Detail))
            : tools ? Said("toolbar.play_tip") : FileRunTip();
        play.Visible = chosen is not null || Runnable(document);
        // The arrow stays with code, it's how something else is picked to run when the file has nothing. The configuration
        // only beside a Run button, a file with nothing to run showed a word, Debug, that read as a button to debug with
        bool running = !tools && play.Visible;
        layout.Get<Button>("run_target_button").Visible = !tools;

        // Debug or Release beside them, what builds and runs build (DawnScene.SolutionMenus), said as the configuration
        // it is with the arrow of a menu, not the bare word
        var configuration = layout.Get<Button>("configuration_button");
        configuration.Visible = running;
        configuration.Label = Said("solution.configuration_label", ("name", explorer.workspace.Configuration)) + " $(chevron-down)";
        ShowLaunchProfile(chosen, tools);
        layout.Get<UIComponent>("tools_rule3").Visible = play.Visible || !tools;
    }

    /// <summary>
    /// What the Run button and F5 do with the file on screen, the way RunOrPlay goes. C# and D debugged, a file with a run
    /// task run in the terminal, one without asking how, a HIDL file run with what it declares listed. It said the HIDL
    /// line for every file, C# too.
    /// </summary>
    private string FileRunTip()
    {
        if (!document.IsText || document.Path is not { } path || IsHidl(path))
            return Said("toolbar.run_tip");

        string name = Path.GetFileName(path);
        if (debugger.CanDebug(path))
            return Said("toolbar.debug_tip", ("name", name));
        return tasks.RunTaskFor(path) is not null ? Said("toolbar.run_task_tip", ("name", name)) : Said("toolbar.set_up_tip", ("name", name));
    }

    /// <summary>
    /// F5 (debug) or Ctrl+F5 for what was picked beside the Run button, false when that's the file on screen and it's
    /// left to what F5 did before. A project is debugged when there's a debugger for it and F5 asked, run otherwise.
    /// </summary>
    private bool RunChosen(bool debug)
    {
        if (tasks.ChosenRun() is not { } chosen)
            return false;

        // A run task that's a dotnet run of a project is that project debugged, with its arguments and its configuration,
        // once what it depends on has built. It ran in a terminal and went straight past every breakpoint
        if (chosen.Task is { } task)
        {
            if (debug && PythonRunLine.Of(task.Command, task.WorkingFolder()) is { } python)
            {
                debugger.DebugPythonRun(python, go => tasks.RunFirstThen(task, go));
                return true;
            }
            if (debug && DotnetRunLine.Of(task.Command, task.WorkingFolder()) is { } run)
            {
                if (debugger.Netcoredbg() is null && debugger.InstallingFirst(RunOrPlay))
                    return true;
                if (debugger.Netcoredbg() is not null)
                {
                    debugger.DebugRun(run, task.WorkingFolder(), go => tasks.RunFirstThen(task, go));
                    return true;
                }
            }

            tasks.Run(task);
            return true;
        }

        if (chosen.Target?.Kind == HexRunTarget.HORIZON_PREVIEW && chosen.Project is { } previewProject)
        {
            horizonPreview?.OpenPreviewTab(activate: true);
            horizonPreview?.PlayInPreview(debug, previewProject);
            return true;
        }

        if (chosen.Project is { } project)
        {
            bool csharp = debug && project.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase);
            if (csharp && debugger.Netcoredbg() is null && debugger.InstallingFirst(RunOrPlay))
                return true;
            if (csharp && debugger.Netcoredbg() is not null)
                debugger.DebugProject(project);
            else
                tasks.RunProject(project);
            return true;
        }

        return false;
    }
}
