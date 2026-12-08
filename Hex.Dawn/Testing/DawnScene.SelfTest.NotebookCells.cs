using Horizon.Graphics;
using Horizon.UI.Components;

namespace Hex.Dawn;

// The notebook's cells as somebody running them sees them, on the review notebook notebooklooks opens: a heading over its
// text written as a heading, the tools on the picked cell only while cells are picked, an error's line over its traceback
// with the way to the line it failed on, a long log said to be longer with all of it a press away, output hidden and shown
// by O and by its rail, and with a kernel here, a running cell's seconds going up, its button stopping it and a run's
// progress on the bar.
internal sealed partial class DawnScene
{
    private void TestNotebookCellLooks(HexPointerScript test)
    {
        INotebookTestSurface nb = notebooksTests!;
        test.Check("notebook cells: a heading with its text on the next line is written as its own heading", () =>
            nb.CellViews[0].Written!.Children.OfType<Label>().FirstOrDefault() is { } heading && heading.Text == "# Beam deflection study");
        test.Check("notebook cells: a table in a markdown cell has no CSV strip, a DataFrame's has", () =>
            Descendants(nb.CellViews[0].Written!).OfType<INotebookTablePanel>().Where(t => t.HasCsvTools).All(table => !table.StripComponent.Visible)
            && Descendants(nb.CellViews[2].Outputs).OfType<INotebookTablePanel>().Any(table => table.HasCsvTools && table.StripComponent.Visible));

        // The tools are over the picked cell's corner while cells are picked, and gone while one's typed into
        test.Run(() => nb.PickCell(2, edit: false));
        test.Wait();
        test.Check("notebook cells: the picked cell has the tools over its corner", () => nb.CellTools!.Parent == nb.CellViews[2].Card && nb.ToolsOnIndex == 2);
        test.Check("notebook cells: the picked cell's rails are in the accent", () =>
            nb.CellViews[2].InputRail!.Color is { W: > 0 } && nb.CellViews[1].InputRail!.Color is not { W: > 0 });
        test.Check("notebook cells: the bar says which cell is picked", () => nb.NotebookMode!.Text == Said("notebook.mode_command", ("n", "3"), ("count", "9")));
        test.Run(() => nb.EditCell(2));
        test.Wait();
        test.Check("notebook cells: typed into, the tools go and the bar says it's being edited", () =>
            nb.CellTools!.Parent is null && nb.NotebookMode!.Text == Said("notebook.mode_edit", ("n", "3"), ("count", "9")));
        test.Run(() => nb.StopEditing());

        // An error's line over its traceback, its button to the line of the cell that failed
        test.Check("notebook cells: an error says what it was over its traceback, in the error colour", () =>
            nb.HasOutputStripSayingError(5, "NameError: name 'I_section' is not defined", compositor.Skin!.ErrorColor)
            && nb.CellViews[5].Outputs.Children.OfType<CodeEditor>().Single().Text.Contains("Traceback"));
        test.Check("notebook cells: the outputs of a cell that failed keep an error coloured rail", () =>
            nb.CellViews[5].OutputRail.Color == compositor.Skin!.ErrorColor || !nb.CellViews[5].IsFailed);
        test.Run(() =>
        {
            Button go = nb.CellViews[5].Outputs.Children.OfType<INotebookOutputStrip>().Cast<UIComponent>().First().Children.OfType<Button>().Single();
            go.OnPressed!();
        });
        test.Wait();
        test.Check("notebook cells: Go to line puts the caret on the line the traceback names", () =>
            nb.IsEditing && nb.SelectedCell == 5 && nb.CellViews[5].Editor.Document.Caret.Line == 3);
        test.Run(() => nb.StopEditing());
        test.Check("notebook cells: the line an error failed on is read from IPython's traceback", () =>
            nb.FailingLine("Cell In[5], line 4\n----> 4 k = f()\nCell In[5], line 2, in f\n", 5) == 2 && nb.FailingLine("<ipython-input-3-x> in <module>\n----> 7 x()", null) == 7
            && nb.FailingLine("nothing here", 1) is null);

        // A long log said to be longer, all of it a press away
        test.Check("notebook cells: a long log says how much of it there is", () =>
            nb.CellViews[4].Outputs.Children.OfType<INotebookOutputStrip>().SingleOrDefault() is { } footer
            && footer.Said.Text == Said("notebook.lines_some", ("shown", "30"), ("count", "120")));
        test.Run(() =>
        {
            nb.PickCell(4, edit: false);
            nb.CellViews[4].Outputs.Children.OfType<INotebookOutputStrip>().Cast<UIComponent>().Single().Children.OfType<Button>().First().OnPressed!();
        });
        test.Wait();
        test.Check("notebook cells: Show all shows the whole log", () =>
            nb.CellViews[4].Outputs.Children.OfType<CodeEditor>().Single().FitRows > 120
            && nb.CellViews[4].Outputs.Children.OfType<INotebookOutputStrip>().Single().Said.Text == Said("notebook.lines_all", ("count", "120")));
        test.Run(() => Shot("notebook-stream-whole"));
        test.Run(() => nb.CellViews[4].Outputs.Children.OfType<INotebookOutputStrip>().Cast<UIComponent>().Single().Children.OfType<Button>().First().OnPressed!());
        test.Wait();

        // O hides the picked cell's output, written into its metadata as Jupyter does, its rail shows it again
        test.Run(() => nb.PickCell(3, edit: false));
        PressKeys(test, "O");
        test.Wait();
        test.Check("notebook cells: O hides the output behind a line that says so", () =>
            !nb.CellViews[3].OutputRow.Visible && nb.CellViews[3].OutputHidden.Visible
            && nb.IsCellJupyterHidden(3, "outputs_hidden"));
        test.Run(() => Shot("notebook-output-hidden"));
        test.Run(() => nb.CellViews[3].OutputHidden.OnPressed!());
        test.Wait();
        test.Check("notebook cells: pressed, the output's back and the metadata as it was", () =>
            nb.CellViews[3].OutputRow.Visible && !nb.CellViews[3].OutputHidden.Visible && !nb.HasCellMetadata(3, "jupyter")
            && !nb.HasCellMetadata(3, "collapsed"));
        test.Run(() => nb.PressInputRail(1));
        test.Wait();
        test.Check("notebook cells: the code's rail hides the code", () => !nb.CellViews[1].InputRail!.Visible && nb.CellViews[1].InputHidden!.Visible);
        test.Run(() => nb.CellViews[1].InputHidden!.OnPressed!());
        test.Wait();
        test.Check("notebook cells: and the line in its place shows it again", () => nb.CellViews[1].InputRail!.Visible && !nb.CellViews[1].InputHidden!.Visible);

        // With a kernel here, a cell running says its seconds and its button stops it, and a run says how far it's got
        if (nb.CountKernels("python") == 0)
            return;

        test.Run(() => nb.SetCellSource(nb.CellViews.Count - 1, "import time\ntime.sleep(2.6)\nprint('slept')", remake: true));
        test.Wait();
        test.Run(() => nb.RunCellsRange([1, nb.CellViews.Count - 1]));
        test.WaitFor(() => nb.CellViews[^1].IsRunning, 90);
        test.Settle(1.3f);
        test.Check("notebook cells: a running cell's seconds go up under its count and its button is a spinner that stops it", () =>
            nb.CellViews[^1] is { } running && running.Count.Text == "[*]" && running.Took.Text is "1 s" or "2 s"
            && running.RunButton.Icon == "loading~spin" && running.RunButton.Tooltip == Said("notebook.stop_cell_tip")
            && running.Took.Color == nb.AccentColorNow);
        test.Check("notebook cells: the bar says how far the run's got", () => nb.RunProgressVisible && nb.RunProgressText == Said("notebook.running_of", ("n", "2"), ("count", "2")));
        test.Check("notebook cells: the kernel's dot is busy", () => nb.KernelButton!.Icon == "loading~spin" && nb.InterruptButtonEnabled);
        test.Run(() => nb.PickCell(nb.CellViews.Count - 1, edit: false));
        test.Wait();
        test.Run(() => Shot("notebook-running"));
        test.WaitFor(() => nb.QueuedCount == 0, 20);
        test.Wait();
        test.Check("notebook cells: done, it says how long it took", () =>
            nb.CellViews[^1].Took.Text.EndsWith(" s", StringComparison.Ordinal) && nb.CellViews[^1].Took.Text.StartsWith('2') && nb.CellViews[^1].RunButton.Icon == "play");
        test.Check("notebook cells: done, the bar's progress goes", () => !nb.RunProgressVisible);
        test.Check("notebook cells: the kernel's dot is idle, in the success colour", () =>
            nb.KernelButton!.Icon == "circle-filled" && nb.KernelButton.IconColor == compositor.Skin!.SuccessColor && !nb.InterruptButtonEnabled);
        test.Run(() => Shot("notebook-ran"));
        TestNotebookThrobbers(test, animated: true);
        TestNotebookThrobbers(test, animated: false);
        test.Run(() => nb.StopKernel());
    }

    private void TestNotebookThrobbers(HexPointerScript test, bool animated)
    {
        INotebookTestSurface nb = notebooksTests!;
        string how = animated ? "with the UI's motion on" : "with the UI's motion at 0";
        float animation = 1.0f;
        string source = string.Empty;
        Task<ImagePixels>? capture = null;
        var running = new List<byte[]>();
        var queued = new List<byte[]>();
        var seconds = new List<string>();
        var icons = new List<string>();
        bool inside = true;
        void Picture()
        {
            test.Run(() => { Engine.WindowManager.RequestFrames(); capture = Engine.CapturePixels(); });
            test.WaitFor(() => capture!.IsCompleted, 10);
            test.Run(() =>
            {
                ImagePixels frame = capture!.Result;
                foreach (var (index, pictures) in ((int, List<byte[]>)[])[(1, running), (2, queued)])
                {
                    Button button = nb.CellViews[index].RunButton;
                    System.Numerics.Vector4 box = McpBox(button.Module!, button.Bounds);
                    inside &= box.X >= 0 && box.Y >= 0 && box.X + box.Z <= frame.Width && box.Y + box.W <= frame.Height;
                    pictures.Add(PixelsOf(frame, box));
                }

                seconds.Add(nb.CellViews[1].Took.Text);
                icons.Add(nb.CellViews[1].RunButton.Icon + " " + nb.CellViews[2].RunButton.Icon);
            });
        }

        bool Turned(List<byte[]> pictures) => pictures.Count == 3 && pictures[0].Length > 0
            && !pictures[0].AsSpan().SequenceEqual(pictures[1]) && !pictures[1].AsSpan().SequenceEqual(pictures[2]);
        bool Still(List<byte[]> pictures) => pictures.Count == 3 && pictures[1].Length > 0 && pictures[1].AsSpan().SequenceEqual(pictures[2]);

        test.Run(() =>
        {
            animation = settings.UiAnimation;
            settings.UiAnimation = animated ? 1.0f : 0.0f;
            ApplyEffects();
            source = nb.CellViews[1].CellSource;
            nb.SetCellSource(1, source + "\nimport time\ntime.sleep(3)", remake: true);
        });
        test.Wait();
        test.Run(() =>
        {
            nb.PickCell(1, edit: false);
            nb.RunCellsRange([1, 2]);
        });
        test.WaitFor(() => nb.CellViews[1].IsRunning, 30);
        test.Settle(0.2f);
        Picture();
        test.Settle(0.3f);
        Picture();
        test.Settle(1.0f);
        Picture();
        test.Check($"notebook cells: {how}, the running cell and the one waiting behind it have spinners in their gutters", () =>
            inside && icons.Count == 3 && icons.All(icon => icon == "loading~spin loading~spin"));
        if (animated)
        {
            test.Check("notebook cells: the running cell's spinner turns", () => Turned(running));
            test.Check("notebook cells: the waiting cell's spinner turns", () => Turned(queued));
        }
        else
            test.Check("notebook cells: with the UI's motion at 0, both spinners stand still", () => Still(running) && Still(queued));

        test.Check($"notebook cells: {how}, the running cell's seconds go up", () =>
            seconds.Count == 3 && seconds[0] == "0 s" && seconds[2] is "1 s" or "2 s");
        if (animated)
        {
            test.Hover(() => nb.CellViews[1].RunButton.Module!.ToWorld(nb.CellViews[1].RunButton.Bounds.Center));
            test.Wait();
            test.Check("notebook cells: pointed at, the running cell's spinner is stop", () =>
                nb.CellViews[1].IsRunning && nb.CellViews[1].RunButton.Icon == "debug-stop");
            test.Hover(() => nb.CellViews[1].Count.Module!.ToWorld(nb.CellViews[1].Count.Bounds.Center));
            test.Wait();
            test.Check("notebook cells: and a spinner again once the pointer's off it", () =>
                !nb.CellViews[1].IsRunning || nb.CellViews[1].RunButton.Icon == "loading~spin");
        }

        test.WaitFor(() => nb.QueuedCount == 0 && !nb.CellViews[1].IsRunning && !nb.CellViews[2].IsRunning, 20);
        test.Wait();
        test.Check($"notebook cells: {how}, done, both buttons are play again", () =>
            nb.CellViews[1].RunButton.Icon == "play" && nb.CellViews[2].RunButton.Icon == "play");
        test.Run(() =>
        {
            nb.SetCellSource(1, source, remake: true);
            settings.UiAnimation = animation;
            ApplyEffects();
        });
        test.Wait();
    }

    private static byte[] PixelsOf(ImagePixels frame, System.Numerics.Vector4 box)
    {
        int x = Math.Clamp((int)box.X, 0, frame.Width), y = Math.Clamp((int)box.Y, 0, frame.Height);
        int width = Math.Clamp((int)MathF.Ceiling(box.Z), 0, frame.Width - x), height = Math.Clamp((int)MathF.Ceiling(box.W), 0, frame.Height - y);
        byte[] cut = new byte[width * height * 4];
        for (int row = 0; row < height; row++)
            Array.Copy(frame.Pixels, ((y + row) * frame.Width + x) * 4, cut, row * width * 4, width * 4);
        return cut;
    }
}
