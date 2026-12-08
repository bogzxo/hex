using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestNotebookEngineering(HexPointerScript test)
    {
        INotebookTestSurface nb = notebooksTests!;
        string file = Path.Combine(testFolder, "engineering.ipynb");
        test.Run(() =>
        {
            File.Copy(Path.Combine(Hex.Core.HexHost.ProgramFolder, "Assets", "hex", "notebooks", "engineering.ipynb"), file, true);
            Open(file);
        });
        test.Wait();
        test.Wait();
        test.Check("engineering: inline and display Markdown math have picture components", () =>
            nb.CellViews[0].Written!.Children.OfType<NotebookPicture>().Count() >= 3);
        test.Check("engineering: a # line in a fenced block of a cell with math is code, not a heading", () =>
            nb.CellViews[0].Written!.Children.OfType<Label>().ToList() is var labels
            && labels.Count(label => label.Text.TrimStart().StartsWith('#')) == 1
            && labels.Any(label => label.Text.StartsWith("```python\n# Dollar signs in code stay literal", StringComparison.Ordinal) && label.Text.EndsWith("```", StringComparison.Ordinal)));
        test.Check("engineering: the fence wins over headings, lists and blank lines in it, ``` and ~~~", () =>
            nb.FencedParagraphs("Text\n```\n# not a heading\n\n- not a list\n```\n# Heading\n~~~~py\n## code\n~~~\n~~~~\nafter") is var parts
            && parts.Count == 5
            && parts[0] == ("Text", false)
            && parts[1] == ("```\n# not a heading\n\n- not a list\n```", true)
            && parts[2] == ("# Heading", false)
            && parts[3] == ("~~~~py\n## code\n~~~\n~~~~", true)
            && parts[4] == ("after", false));
        test.Run(() => nb.RunAllCells());
        test.WaitFor(() => nb.CellViews[^1].OutputsCount > 0 && nb.QueuedCount == 0 && !nb.IsStarting, 120);
        test.Settle(0.5f);
        test.WaitFor(() => nb.PendingRenderCount == 0, 30);
        test.Check("engineering: all numerical checks passed without kernel errors", () =>
            nb.AllCellOutputsContain("ENGINEERING_SUITE_PASS") && !nb.AnyCellHasErrorOutput());
        test.Check("engineering: LaTeX overrides plain repr and uploads a valid texture", () =>
            nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Any(picture => picture.Texture is { IsValid: true }));
        test.Check("engineering: Matplotlib SVG and PNG upload valid textures", () =>
            nb.CellViews[7].Outputs.Children.OfType<NotebookPicture>().Count(picture => picture.Texture is { IsValid: true }) == 2);
        test.Check("engineering: summary table remains native", () =>
            nb.CellViews[^1].Outputs.Children.OfType<StackPanel>().Any(panel =>
                Descendants(panel).OfType<INotebookTablePanel>().Any(t => t.TableComponent is { Rows.Count: 7 })));
        test.Run(() => { nb.PickCell(2, false); Shot("engineering-equation"); });
        test.Wait();
        Horizon.Graphics.Texture? mathTexture = null;
        string theme = settings.EditorTheme;
        float scale = compositor.UIScale;
        float zoom = settings.CodeZoom;
        test.Run(() => { mathTexture = nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Single().Texture; UseEditorTheme("light", save: false); });
        test.WaitFor(() => compositor.Skin?.Theme == "light", 3);
        test.Wait();
        test.Check("engineering: math follows light-theme ink without rerasterizing", () =>
            nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Single() is { MathInk: true } math
            && math.Tint == compositor.Skin!.TextColor && ReferenceEquals(math.Texture, mathTexture));
        test.Run(() => nb.RedrawOutputs(2));
        test.Check("engineering: cached math has a texture without a placeholder status", () =>
            nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Single() is { RenderStatus: null } math
            && ReferenceEquals(math.Texture, mathTexture));
        test.Run(() => { UseEditorTheme(theme, save: false); SetInterfaceSize(scale == 2 ? 1 : 2, remember: false); ZoomCode(1.25f); });
        test.WaitFor(() => nb.PendingRenderCount == 0
            && nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Single() is { Texture: { IsValid: true }, RenderStatus: null } math
            && !ReferenceEquals(math.Texture, mathTexture), 30);
        test.Check("engineering: cached math rerenders at a new scale without a placeholder status", () =>
            nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Single() is { Texture: { IsValid: true }, RenderStatus: null } math
            && !ReferenceEquals(math.Texture, mathTexture));
        for (int i = 0; i < 4; i++)
        {
            float factor = i % 2 == 0 ? 1 / 1.25f : 1.25f;
            test.Run(() => ZoomCode(factor));
            test.WaitFor(() => nb.PendingRenderCount == 0, 30);
            test.Check("engineering: repeated zoom keeps cached LaTeX valid", () =>
                nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().Single() is { Texture: { IsValid: true }, RenderStatus: null } math
                && math.Density == nb.PictureDensity(zoomed: true));
        }
        test.Settle(0.2f);
        test.Check("engineering: narrow equations remain inside cell width", () =>
            nb.CellViews[2].Outputs.Children.OfType<NotebookPicture>().All(picture => picture.Size.X <= nb.CellViews[2].Editor.Size.X + 40));
        test.Run(() => { SetInterfaceSize(scale, remember: false); ZoomCode(zoom / settings.CodeZoom); });
        test.Run(() => { nb.PickCell(7, false); Shot("engineering-plot"); });
        test.Wait();
        test.WaitFor(() => !nb.IsChanged, 3);
        test.Run(Save);
        test.Wait();
        test.Check("engineering: saved notebook retains vector and math MIME bundles", () =>
            !document.Modified && nb.SavedFileMatches(file, hasSvgAny: true));

        INotebookTablePanel? tools = null;
        string csvFile = Path.Combine(testFolder, "engineering-table.csv");
        test.Run(() =>
        {
            tools = Descendants(nb.CellViews[^1].Outputs).OfType<INotebookTablePanel>().Single(t => t.HasCsvTools);
            nb.PickCell(nb.CellViews.Count - 1, false);
        });
        test.Settle(0.2f);
        test.Check("engineering: compact CSV strip sits above the table", () => tools is not null
            && tools.CopyCsvButton?.OnPressed is not null && tools.ExportCsvButton?.OnPressed is not null
            && tools.CopyCsvButton.Bounds.Min.Y >= tools.TableComponent!.Bounds.Max.Y);
        test.Click(() => tools!.TableComponent!.Module!.ToWorld(new System.Numerics.Vector2(
            tools.TableComponent.Bounds.Min.X + tools.TableComponent.Columns[0].Width + 30, tools.TableComponent.Bounds.Max.Y - 12)));
        test.Wait();
        test.Check("engineering: numeric header sorts rows for CSV", () =>
            tools!.TableComponent!.RowOrder.Select(row => double.Parse(tools.TableComponent.Rows[row][1].Text, System.Globalization.CultureInfo.InvariantCulture))
                .SequenceEqual(tools.TableComponent.Rows.Select(row => double.Parse(row[1].Text, System.Globalization.CultureInfo.InvariantCulture)).Order()));
        test.Run(() => tools!.ExportCsvTo(csvFile));
        test.Check("engineering: exported UTF-8 CSV matches copied text and includes every row", () =>
            File.ReadAllText(csvFile) == tools!.CsvText && tools.CsvText.Split("\r\n", StringSplitOptions.RemoveEmptyEntries).Length == 8
            && tools.CsvText.StartsWith("Calculation,Value,Unit\r\n", StringComparison.Ordinal));
        test.Hover(() => tools!.TableComponent!.Module!.ToWorld(tools.TableComponent.CellBounds(tools.TableComponent.RowOrder[1], 1)!.Value.Center));
        test.Run(() => Shot("engineering-table-hover"));
        bool compactTools = false;
        test.Run(() =>
        {
            FitWritten(nb.CellViews[^1].Outputs, 120);
            compactTools = tools!.CopyCsvButton!.Label.Length == 0 && tools.ExportCsvButton!.Label.Length == 0
                && tools.CopyCsvButton.Size.X + tools.ExportCsvButton.Size.X + 4 <= 120 && !tools.TableComponent!.FreezeFirst;
        });
        test.Check("engineering: narrow CSV controls stay compact", () => compactTools);

        test.Run(() => nb.AddEngineeringAttachmentAndBrokenCells());
        test.Wait();
        test.WaitFor(() => nb.PendingRenderCount == 0, 20);
        test.Check("engineering: embedded SVG attachments upload a texture", () =>
            Descendants(nb.CellViews[^2].Written!).OfType<NotebookPicture>().Any(picture => picture.Texture is { IsValid: true }));
        test.Check("engineering: malformed vector output shows its plain fallback", () =>
            nb.CellViews[^1].Outputs.Children.OfType<NotebookPicture>().Single().RenderStatus?.Text == "Readable fallback");

        var started = new ManualResetEventSlim();
        var release = new ManualResetEventSlim();
        NotebookPicture? canceled = null;
        test.Run(() => canceled = nb.AddCanceledSvgRender(nb.CellViews.Count - 1, started, release));
        test.WaitFor(() => started.IsSet, 5);
        test.Check("engineering: a blocked CPU renderer leaves UI steps responsive", () => canceled is { Texture: null } && started.IsSet);
        CloseNotebookTest(test, file);
        test.Run(() => release.Set());
        test.Settle(0.2f);
        test.Check("engineering: closing releases cell picture ownership", () => nb.TotalPictureCollectionsCount == 0 && nb.PendingRenderCount == 0);
        test.Check("engineering: canceled work never uploads a stale texture", () => canceled!.Texture is null);
    }
}
