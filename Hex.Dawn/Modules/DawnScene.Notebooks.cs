using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core.Modules;
using Hex.Shell;

using Horizon.Graphics;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class DawnScene : INotebookHost
{
    private INotebookModuleService? notebooks;
    private INotebookTestSurface? notebooksTests => notebooks?.Tests;

    DawnContext INotebookHost.Context => Context;
    HexLanguages INotebookHost.Languages => languages;
    UIFont? INotebookHost.CodeFont => codeEditing.codeFont;
    float INotebookHost.CodeTextScale => CODE_TEXT;
    float INotebookHost.CaretGlide => CaretGlide;
    bool INotebookHost.Unloaded => unloaded;
    Texture? INotebookHost.BackdropPicture => backdropPicture;
    UIWrapShape? INotebookHost.BackdropShape => backdropShape;
    string INotebookHost.StatusBarMessage => Plain(messageItem.Text);

    bool INotebookHost.IsAgentPictureInUse(Texture texture) => agentic?.IsExtensionPictureInUse(texture) ?? false;

    void INotebookHost.WarmMarkdownGrammarOnce() => WarmMarkdownGrammarOnce();

    void INotebookHost.ReleaseTextureLater(Texture texture)
    {
        lock (picturesToFree)
            picturesToFree.Add((texture, FREE_AFTER_FRAMES));
        Engine.WindowManager.RequestExclusive();
    }

    void INotebookHost.ZoomCode(float factor, bool smooth) => ZoomCode(factor, smooth);
    float INotebookHost.CodeZoomFactor(float steps) => CodeZoomFactor(steps);
    void INotebookHost.PinchZoomOn(UIComponent target, float factor) => PinchZoomOn(target, factor);
    void INotebookHost.SmartZoomOn(UIComponent target) => SmartZoomOn(target);
    void INotebookHost.Undo() => Undo();
    void INotebookHost.SetContextMenu(ContextMenu menu) => contextMenu = menu;
    void INotebookHost.ShowExplorerAt(string target)
    {
        explorer.OpenUpTo(target);
        ShowLeftPanel(true);
        Side = HexSide.Explorer;
    }
    string INotebookHost.McpPath(string path) => McpPath(path);
    void INotebookHost.OnDocumentTabsDirty() => tabsDirty = true;

    bool INotebookHost.PredictionSessionActive => predictionSession is not null;

    void INotebookHost.PreparePredictionCell(HexDocument doc, CodeEditor editor, object notebook, object cell) =>
        PreparePrediction(new PredictionTarget(doc, editor, notebook, cell));

    void INotebookHost.PredictionEditedCell(HexDocument doc, CodeEditor editor, object notebook, object cell) =>
        PredictionEdited(new PredictionTarget(doc, editor, notebook, cell));

    void INotebookHost.ForgetPredictionCell(HexDocument doc, CodeEditor editor, object notebook, object cell) =>
        ForgetPrediction(new PredictionTarget(doc, editor, notebook, cell));

    void INotebookHost.OnNotebookPredictionPathsClosed(IEnumerable<string> paths)
    {
        if (predictionSession is not { } session)
            return;
        foreach (string path in paths)
            session.Engine.History.Closed(path);
    }

    private bool notebookViewBuilt;
    private bool markdownPreviewBuilt;

    private void InitNotebooks()
    {
        if (!HexModules.IsEnabled(HexModuleId.Notebooks))
            return;

        HexModules.RegisterHost(HexModuleId.Notebooks, () => new DawnLazyModuleHost(
            HexModuleId.Notebooks,
            onActivate: () =>
            {
                notebooks ??= DawnModuleRegistry.CreateNotebooks(this);
                if (notebooks is not null)
                {
                    if (!notebookViewBuilt)
                    {
                        notebookViewBuilt = true;
                        notebooks.BuildNotebookView(layout.Get<Panel>("notebook_view"), layout.Get<Button>("notebook_button"));
                    }
                    if (!markdownPreviewBuilt)
                    {
                        markdownPreviewBuilt = true;
                        notebooks.BuildMarkdownPreview(layout.Get<Panel>("markdown_preview"), layout.Get<Button>("markdown_button"));
                    }
                }
            }));
    }

    private INotebookModuleService? EnsureNotebooks()
    {
        if (!HexModules.IsEnabled(HexModuleId.Notebooks))
            return null;
        if (notebooks is null)
            HexModules.ActivateHost(HexModuleId.Notebooks);
        return notebooks;
    }

    /// <summary>Whether a file is a Jupyter notebook, by its name.</summary>
    internal static bool IsNotebookFile(string? path) => path is not null && path.EndsWith(".ipynb", StringComparison.OrdinalIgnoreCase);

    /// <summary>Whether a document is a notebook that can be shown as its cells (not a diff of one, not a picture, and Notebooks module enabled).</summary>
    private bool IsNotebook(HexDocument of) => HexModules.IsEnabled(HexModuleId.Notebooks) && of.IsText && of.Picture is null && of.DiffOf is null && IsNotebookFile(of.Path);

    /// <summary>Whether a file is a Markdown document, by its extension.</summary>
    internal static bool IsMarkdownFile(string? path) => path is not null && Path.GetExtension(path).ToLowerInvariant() is ".md" or ".markdown";

    /// <summary>Whether a document can be shown in the Markdown preview.</summary>
    private static bool IsMarkdown(HexDocument file) => file.IsText && file.Picture is null && file.DiffOf is null && IsMarkdownFile(file.Path);

    private bool NotebookShown => notebooks?.NotebookShown ?? false;
    private bool MarkdownShown => notebooks?.MarkdownShown ?? false;

    private void BuildNotebookView()
    {
        Panel view = layout.Get<Panel>("notebook_view");
        Button button = layout.Get<Button>("notebook_button");
        view.Visible = false;
        button.Visible = false;
        if (HexModules.IsEnabled(HexModuleId.Notebooks) && notebooks is not null && !notebookViewBuilt)
        {
            notebookViewBuilt = true;
            notebooks.BuildNotebookView(view, button);
        }
    }

    private void BuildMarkdownPreview()
    {
        Panel preview = layout.Get<Panel>("markdown_preview");
        Button button = layout.Get<Button>("markdown_button");
        preview.Visible = false;
        button.Visible = false;
        if (HexModules.IsEnabled(HexModuleId.Notebooks) && notebooks is not null && !markdownPreviewBuilt)
        {
            markdownPreviewBuilt = true;
            notebooks.BuildMarkdownPreview(preview, button);
        }
    }

    private void ApplyNotebookView(bool shown)
    {
        if (shown && EnsureNotebooks() is { } active)
            active.ApplyNotebookView(true);
        else if (notebooks is not null)
            notebooks.ApplyNotebookView(shown);
        else
            layout.Get<Button>("notebook_button").Visible = false;
    }

    private void ApplyMarkdownPreview()
    {
        if (IsMarkdown(document) && EnsureNotebooks() is { } active)
            active.ApplyMarkdownPreview();
        else if (notebooks is not null)
            notebooks.ApplyMarkdownPreview();
        else
            layout.Get<Button>("markdown_button").Visible = false;
    }

    private void FlushNotebook(HexDocument doc) => notebooks?.FlushNotebook(doc);
    private void UpdateNotebooks(float dt) => notebooks?.UpdateNotebooks(dt);
    private void UpdateMarkdownPreview(float dt) => notebooks?.UpdateMarkdownPreview(dt);
    private void EnsureNotebookPicturesHook() => notebooks?.EnsurePicturesHook();
    private void ApplyOutputPictureResults() => notebooks?.ApplyOutputPictureResults();

    private void WriteMarkdown(StackPanel into, string markdown, string language, List<NotebookPicture>? pictures = null, JsonObject? attachments = null, bool tools = true, bool append = false)
    {
        if (EnsureNotebooks() is { } nb)
        {
            nb.WriteMarkdown(into, markdown, language, pictures, attachments, tools, append);
            return;
        }
        if (!append)
        {
            foreach (UIComponent child in into.Children.ToList())
                into.Remove(child);
        }
        into.Add(new Label
        {
            Text = markdown, Markdown = true, Wrap = true, Align = Origin.TopLeft, Anchor = Origin.TopLeft,
            Pivot = Origin.TopLeft, TextScale = 0.16f, CodeLanguage = language, Document = true
        });
    }

    private void FitWritten(StackPanel written, float width, float zoom = 1.0f, bool keepWidth = false)
        => notebooks?.FitWritten(written, width, zoom, keepWidth);

    private NotebookPicture? RenderedPicture(JsonNode data, Func<float, GraphicPixels> render, List<NotebookPicture> pictures, bool zoomed, string? fallback = null, bool mathInk = false, bool keepDense = true, bool deferUntilVisible = false)
        => notebooks?.RenderedPicture(data, render, pictures, zoomed, fallback, mathInk, keepDense, deferUntilVisible);

    private void SetPictureDensity(NotebookPicture picture, JsonNode data, Func<float, GraphicPixels> render, float density)
        => notebooks?.SetPictureDensity(picture, data, render, density);

    private float PictureDensity(bool zoomed)
        => notebooks?.PictureDensity(zoomed) ?? 1.0f;

    private void FreeOutputPicture(Texture picture)
    {
        if (notebooks is not null)
        {
            notebooks.FreeOutputPicture(picture);
            return;
        }
        if (!((INotebookHost)this).IsAgentPictureInUse(picture))
            ((INotebookHost)this).ReleaseTextureLater(picture);
    }

    private void ReleaseNotebookPictures(List<NotebookPicture> pictures)
        => notebooks?.ReleaseNotebookPictures(pictures);

    private static string ExtensionOfLanguage(string language) => language.ToLowerInvariant() switch
    {
        "python" or "python3" => ".py",
        "julia" => ".jl",
        "r" => ".r",
        "javascript" or "js" or "node" => ".js",
        "typescript" => ".ts",
        "c#" or "csharp" => ".cs",
        "f#" or "fsharp" => ".fs",
        "rust" => ".rs",
        "go" => ".go",
        "c++" or "cpp" or "c++17" or "c++20" => ".cpp",
        "c" => ".c",
        "scala" => ".scala",
        "ruby" => ".rb",
        "kotlin" => ".kt",
        "java" => ".java",
        "bash" or "sh" or "shell" => ".sh",
        "powershell" => ".ps1",
        "sql" => ".sql",
        "haskell" => ".hs",
        "lua" => ".lua",
        "matlab" or "octave" => ".m",
        _ => "." + language.ToLowerInvariant()
    };
}
