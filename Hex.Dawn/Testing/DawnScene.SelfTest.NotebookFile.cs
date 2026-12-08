using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestNotebookFile(HexPointerScript test)
    {
        INotebookTestSurface nb = notebooksTests!;
        string source = Environment.GetEnvironmentVariable("HEX_NOTEBOOK_TEST_FILE") ?? string.Empty;

        // A real notebook of somebody's, only when one's named, the way the D and C# parts go without their compilers
        if (!File.Exists(source))
        {
            test.Run(() => Console.WriteLine("[Hex self-test] HEX_NOTEBOOK_TEST_FILE isn't a notebook on this machine, the real notebook part is left out"));
            return;
        }

        string file = Path.Combine(testFolder, "real-notebook.ipynb");
        test.Run(() => { File.Copy(source, file, true); Open(file); });
        test.Wait();
        test.Wait();
        test.WaitFor(() => nb.PendingRenderCount == 0, 60);
        test.Run(() =>
        {
            foreach (var picture in nb.AllCellAndMarkdownPictures.Where(picture => picture.Texture is null))
                Console.WriteLine("[Hex self-test] render error: " + picture.RenderStatus?.Text);
        });
        test.Check("real notebook: every source cell opens", () => nb.CurrentNotebook is not null && nb.CellViews.Count == nb.ReadNotebookCellCount(File.ReadAllText(source)));
        test.Check("real notebook: saved rich output and formulas have valid textures", () =>
            nb.AllCellAndMarkdownPictures.All(picture => picture.Texture is { IsValid: true }));
        test.Check("real notebook: Markdown assumptions wrap and retain formatting", () =>
            Descendants(nb.CellViews[0].Written!).OfType<INotebookTablePanel>().Any(table => !table.HasCsvTools && table.RowCount > 4
                && table.CellRows![1][1].Bounds.Height > table.CellRows[0][1].Bounds.Height
                && table.CellRows[1][1].Children.OfType<Label>().Any(label => label.Markdown && label.Text.Contains("**"))));
        test.Run(() => Shot("real-notebook-top"));
        test.Settle(0.2f);
        foreach (int index in new[] { 4, 9, 16, 19, 23 })
        {
            test.Run(() => nb.NotebookScroll!.ScrollToTop(nb.CellViews[Math.Min(index, nb.CellViews.Count - 1)].Card));
            test.Settle(0.2f);
            test.Run(() => Shot("real-notebook-cell-" + index));
            test.Settle(0.2f);
        }
        float originalZoom = settings.CodeZoom;
        float originalText = 0, originalFormula = 0;
        NotebookPicture? originalPicture = null;
        test.Run(() =>
        {
            originalText = nb.CellViews[1].Editor.TextScale;
            var formula = nb.MarkdownPictures.First(picture => picture.Reflow is null && picture.MathInk);
            originalFormula = formula.Size.Y;
            originalPicture = formula;
            ZoomCode(1.4f);
        });
        test.Wait();
        test.WaitFor(() => nb.PendingRenderCount == 0, 30);
        test.Check("real notebook: zoom updates existing source, tables and math with valid dense textures", () =>
            nb.CellViews[1].Editor.TextScale > originalText
            && nb.MarkdownPictures.Any(picture => ReferenceEquals(picture, originalPicture) && picture.Texture is { IsValid: true } && picture.Size.Y > originalFormula)
            && Descendants(nb.CellViews[0].Written!).OfType<Label>().Where(label => label.Markdown).Any(label => label.TextScale > 0.16f));
        test.Run(() => nb.NotebookScroll!.ScrollToTop(nb.CellViews[0].Card));
        test.Settle(0.2f);
        test.Run(() => Shot("real-notebook-zoomed"));
        test.Settle(0.2f);
        test.Run(() => { ZoomCode(0); nb.ScrollZoom(1); });
        test.WaitFor(() => nb.PendingRenderCount == 0, 30);
        long idleBytes = 0;
        test.Run(() =>
        {
            for (int i = 0; i < 30; i++) { nb.UpdateCellViews(); nb.FitNotebook(); }
            long before = GC.GetAllocatedBytesForCurrentThread();
            for (int i = 0; i < 100; i++) { nb.UpdateCellViews(); nb.FitNotebook(); }
            idleBytes = (GC.GetAllocatedBytesForCurrentThread() - before) / 100;
            Console.WriteLine($"[Hex self-test] real notebook: idle cell update/layout {idleBytes} bytes per tick");
        });
        test.Check("real notebook: cached cell updates and fitting avoid idle garbage", () => idleBytes == 0);
        test.Check("real notebook: notebook wheel uses the shared zoom command", () => settings.CodeZoom > 1 && nb.CellViews[1].Editor.OnZoom is not null);
        test.Run(() => ZoomCode(originalZoom / settings.CodeZoom));
        test.WaitFor(() => nb.PendingRenderCount == 0, 30);
        if (Environment.GetEnvironmentVariable("HEX_NOTEBOOK_TEST_EXECUTE") == "1")
        {
            test.Run(() => nb.RunAllCells());
            test.WaitFor(() => nb.CellViews[^1].ExecutionCount is not null && nb.QueuedCount == 0 && !nb.IsStarting, 600);
            test.Settle(0.5f);
            test.WaitFor(() => nb.PendingRenderCount == 0, 60);
            test.Check("real notebook: Run All finishes without Python errors", () => nb.CellViews[^1].ExecutionCount is not null
                && !nb.AnyCellHasErrorOutput());
            test.Check("real notebook: executed graphics all upload", () => nb.AllCellAndMarkdownPictures.All(picture => picture.Texture is { IsValid: true }));
            test.Check("real notebook: CAD files stay in the isolated working directory", () =>
                File.Exists(Path.Combine(testFolder, "cad_output", "beam_side_profile.dxf")) && File.Exists(Path.Combine(testFolder, "cad_output", "beam_parameters.json")));
        }
        CloseNotebookTest(test, file);
    }
}
