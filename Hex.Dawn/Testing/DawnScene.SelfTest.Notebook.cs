using Horizon.UI.Components;

namespace Hex.Dawn;

// The self test of Jupyter notebooks. A notebook comes up as its cells, markdown written out and code in the language's
// colours, its JSON the Code view. Then on a machine with a Python that has ipykernel, run in a real kernel, Run All,
// what each printed, a result, a picture and an error under its cell, the counts, the JSON with all of it and saved. A
// cell typed into and run with Shift+Enter, cells put in, changed and taken out by Jupyter's keys, input() answered in
// its box, a loop interrupted, the kernel restarted and counting from 1 again, and closed with the notebook.
internal sealed partial class DawnScene
{
    private const string NOTEBOOK_PICTURE = """
        import zlib, struct
        def png(w, h):
            raw = b''.join(b'\x00' + bytes([(x * 255 // w) if c == 0 else (y * 255 // h) if c == 1 else 128 for x in range(w) for c in range(3)]) for y in range(h))
            def chunk(t, d): return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
            return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b'')
        from IPython.display import Image, display
        display(Image(data=png(64, 32)))
        """;

    private void TestNotebook(HexPointerScript test)
    {
        string file = Path.Combine(testFolder, "selftest.ipynb");
        INotebookTestSurface nb = notebooksTests!;
        string madeJson = nb.CreateNotebookJson([
            ("markdown", "# A notebook\nwith **bold** words\n\n| step | took |\n|---|--:|\n| load | 2 s |\n| fit | 9 s |", null),
            ("code", "x = 21\nprint('half is', x)\nx * 2", null),
            ("code", NOTEBOOK_PICTURE.ReplaceLineEndings("\n"), null),
            ("code", "1 / 0", null)
        ], withPythonKernelSpec: true);

        test.Run(() =>
        {
            File.WriteAllText(file, madeJson);
            Open(file);
        });
        test.Wait();
        test.Wait();
        test.Check("notebook: a .ipynb comes up as its cells, one card each", () =>
            document.View == HexView.Notebook && NotebookShown && (nb.NotebookView?.Visible ?? false) && !codeScroll.Visible && nb.CellViews.Count == 4);
        test.Check("notebook: markdown is written out and code is in its language's colours", () =>
            nb.CellViews[0].Written is { Visible: true } written && written.Children.FirstOrDefault() is Label { } words && words.Text.StartsWith("# A notebook") && !nb.CellViews[0].Editor.Visible
            && nb.CellViews[1].Editor.Highlighter is { } python && python.Name.Contains("python", StringComparison.OrdinalIgnoreCase));
        test.Check("notebook: a markdown table is drawn as a table, its header its columns", () =>
            Descendants(nb.CellViews[0].Written!).OfType<INotebookTablePanel>().SingleOrDefault(t => !t.HasCsvTools) is { RowCount: 3, CellRows: { } rows }
            && rows[2][1].Children.OfType<Label>().Single().Text == "9 s");
        test.Check("notebook: the Notebook menu is on the bar and the Notebook button picked", () =>
            layout.Get<Button>("notebook_button") is { Visible: true, Selected: true });

        // Its JSON is the Code view, typed into there the cells follow
        test.Run(() => SwitchView(HexView.Code));
        test.Wait();
        test.Check("notebook: the Code view is its JSON", () => codeScroll.Visible && !(nb.NotebookView?.Visible ?? false) && code.Text.Contains("\"cell_type\": \"markdown\""));
        test.Run(() =>
        {
            code.Document.Replace(code.Text.Replace("x = 21", "x = 20", StringComparison.Ordinal));
            SwitchView(HexView.Notebook);
        });
        test.Wait();
        test.Wait();
        test.Check("notebook: and what's typed into the JSON is in the cells", () => nb.CellViews[1].CellSource.StartsWith("x = 20"));

        // Jupyter's keys out of a cell
        test.Run(() => nb.PickCell(1, edit: false));
        test.Wait();
        PressKeys(test, "B");
        test.Check("notebook: B puts a new code cell under the one picked, picked, and types nothing into it", () =>
            nb.CellViews.Count == 5 && nb.SelectedCell == 2 && nb.CellViews[2] is { CellKindName: "code", CellSource: "" } && !nb.IsEditing);
        PressKeys(test, "Enter");
        test.Check("notebook: Enter types into it, and the Enter itself types nothing", () =>
            nb.IsEditing && nb.IsCellEditorComponent(compositor.Focus) && nb.CellViews[2].CellSource == "" && nb.CellViews[2].Editor.Text == "");
        PressKeys(test, "Enter Enter");
        for (int i = 0; i < 20; i++)
            test.Wait();
        test.Check("notebook: new lines grow the cell, its code stays where it was and not up out of the top of it", () =>
            nb.CellViews[2].Editor is { } grown && grown.Text == "\n\n"
            && grown.PlaceOf(new UITextPosition(0, 0)).Y is var first && first > grown.Bounds.Min.Y && first < grown.Bounds.Max.Y
            && grown.PlaceOf(new UITextPosition(2, 0)).Y is var last && last > grown.Bounds.Min.Y && last < grown.Bounds.Max.Y);
        PressKeys(test, "Escape");
        test.Check("notebook: Escape goes out of the cell back to picking cells", () => !nb.IsEditing && !nb.IsCellEditorComponent(compositor.Focus));
        test.Wait();
        PressKeys(test, "M");
        test.Check("notebook: M makes it markdown", () => nb.CellViews[2].CellKindName == "markdown");
        PressKeys(test, "D D");
        test.Wait();
        test.Check("notebook: D D takes it out", () => nb.CellViews.Count == 4);

        test.Run(() => Console.WriteLine("[Hex self-test] notebook: kernels found, " + nb.KernelNamesList()));
        if (nb.CountKernels("python") == 0)
        {
            test.Run(() => Console.WriteLine("[Hex self-test] notebook: no Python with ipykernel here, the kernel's parts are skipped"));
            CloseNotebookTest(test, file);
            return;
        }

        // Run All in a real kernel, up to the error, which stops what comes after it as Jupyter does
        test.Run(() => nb.RunAllCells());
        test.WaitFor(() => nb.CellViews[3].OutputsCount > 0 && nb.QueuedCount == 0, 90.0f);
        test.Settle(0.5f);
        test.Check("notebook: Run All, what the cell printed and its result under it, counted", () =>
            nb.CellViews[1] is { ExecutionCount: 1, OutputsCount: 2 }
            && nb.CellOutputText(1, 0) == "half is 20\n" && nb.CellOutputPlainData(1, 1) == "40");
        test.Check("notebook: a picture it displayed is drawn", () =>
            nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Any(picture => picture.Texture is { IsValid: true }));
        test.Check("notebook: an error is its traceback, coloured, the kernel's name for it in it", () =>
            nb.CellOutputType(3, 0) == "error"
            && nb.CellViews[3].Outputs.Children.OfType<CodeEditor>().Single() is { } traceback && traceback.Text.Contains("ZeroDivisionError") && traceback.SemanticSpans.Count > 0);
        test.Check("notebook: the bar says the kernel's idle", () => nb.KernelButton!.Label.Contains("idle"));
        test.WaitFor(() => !nb.IsChanged, 2.0f);
        test.Check("notebook: the outputs are in its JSON and it's got changes to save", () =>
            document.Modified && document.Editor.Text.Contains("\"image/png\"") && document.Editor.Text.Contains("\"execution_count\": 1"));

        // Typed into and run with Shift+Enter, the next cell picked
        test.Run(() => nb.EditCell(1));
        test.Run(() =>
        {
            nb.CellViews[1].Editor.Document.MoveToEnd(false);
            nb.CellViews[1].Editor.Document.Insert("\nx + 1");
        });
        test.Wait();
        PressKeys(test, "Shift+Enter");
        test.WaitFor(() => nb.QueuedCount == 0 && nb.CellViews[1].ExecutionCount == 4, 20.0f);
        test.Check("notebook: Shift+Enter runs the cell typed into and goes on to the next", () =>
            nb.CellOutputPlainData(1, nb.CellViews[1].OutputsCount - 1) == "21" && nb.SelectedCell == 2);

        // input() asks in a box under the cell
        test.Run(() => nb.AddCell("code", "name = input('who? ')\nprint('hi', name)"));
        test.Wait();
        test.Run(() => nb.RunCell(nb.CellViews.Count - 1));
        test.WaitFor(() => nb.CellViews.Count == 5 && nb.CellViews[4].Outputs.Children.OfType<TextBox>().Any(), 20.0f);
        test.Check("notebook: input() asks in a box under its cell", () => nb.CellViews[4].Outputs.Children.OfType<TextBox>().Single().Placeholder == "who?");
        test.Run(() => nb.CellViews[4].Outputs.Children.OfType<TextBox>().Single().OnSubmitted!("bogz"));
        test.WaitFor(() => nb.QueuedCount == 0, 20.0f);
        test.Check("notebook: and what's typed there goes to the code", () =>
            nb.CellOutputText(4, 0)?.Contains("hi bogz") == true);

        // A loop interrupted, the kernel carrying on
        test.Run(() =>
        {
            nb.SetCellSource(4, "while True:\n    pass");
            nb.RunCell(4);
        });
        test.WaitFor(() => nb.KernelButton?.Icon == "loading~spin", 10.0f);
        test.Settle(0.5f);
        test.Run(() => nb.InterruptKernel());
        test.WaitFor(() => nb.QueuedCount == 0, 20.0f);
        test.Check("notebook: a running cell is interrupted, KeyboardInterrupt under it", () =>
            Enumerable.Range(0, nb.CellViews[4].OutputsCount).Any(i => nb.CellOutputType(4, i) == "error"));

        // HTML with a table in it (what a DataFrame shows itself as, without needing pandas here) drawn as the table
        test.Run(() =>
        {
            nb.SetCellSource(4, "from IPython.display import HTML\nHTML('<table><thead><tr><th></th><th>temp</th></tr></thead><tbody><tr><th>0</th><td>21.5</td></tr></tbody></table><p>1 rows × 1 columns</p>')");
            nb.RunCell(4);
        });
        test.WaitFor(() => nb.QueuedCount == 0 && nb.CellViews[4].Outputs.Children.OfType<StackPanel>().Any(), 20.0f);
        test.Check("notebook: a DataFrame's HTML is drawn as its table with its shape under it", () =>
            nb.CellViews[4].Outputs.Children.OfType<StackPanel>().Single() is { } frame
            && Descendants(frame).OfType<INotebookTablePanel>().SingleOrDefault(t => t.HasCsvTools)?.TableComponent is { Rows.Count: 1 } table && table.Rows[0][1].Text == "21.5"
            && frame.Children.OfType<Label>().Single().Text == "1 rows × 1 columns");

        // Restarted, what it knew gone and counting from 1
        test.Run(() => nb.RestartKernel());
        test.WaitFor(() => nb.KernelButton?.Icon == "circle-filled" && !nb.IsStarting, 60.0f);
        test.Run(() =>
        {
            nb.SetCellSource(4, "'x' in globals()");
            nb.RunCell(4);
        });
        test.WaitFor(() => nb.QueuedCount == 0 && nb.CellViews[4].ExecutionCount is not null, 20.0f);
        test.Check("notebook: restarted, it knows nothing it was told and counts from 1", () =>
            nb.CellViews[4].ExecutionCount == 1 && nb.CellOutputPlainData(4, nb.CellViews[4].OutputsCount - 1) == "False");

        // Saved, the file is a notebook Jupyter would read with all of it in
        test.Run(Save);
        test.Wait();
        test.Check("notebook: saved, the file is the notebook with its outputs", () =>
            !document.Modified && nb.SavedFileMatches(file, cellCount: 5, kernelName: "python3", hasPngInCell2: true));

        HexDocument? keptDoc = null;
        test.Run(() => keptDoc = document);
        CloseNotebookTest(test, file);
        test.Check("notebook: closed, its kernel goes with it", () => keptDoc is not null && !nb.IsNotebookTracked(keptDoc));
    }

    private void CloseNotebookTest(HexPointerScript test, string file)
    {
        test.Run(() =>
        {
            if (document.Path is { } open && PlatformPaths.Same(open, file))
                CloseNow();
        });
        test.Wait();
    }
}
