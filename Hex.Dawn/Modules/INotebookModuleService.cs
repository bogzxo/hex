using System.Numerics;
using System.Text.Json.Nodes;

using Horizon.Graphics;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

/// <summary>Host callbacks provided by <see cref="DawnScene"/> into <c>Hex.Module.Notebooks</c>.</summary>
internal interface INotebookHost
{
    DawnContext Context { get; }
    HexLanguages Languages { get; }
    UIFont? CodeFont { get; }
    float CodeTextScale { get; }
    float CaretGlide { get; }
    bool Unloaded { get; }
    Texture? BackdropPicture { get; }
    UIWrapShape? BackdropShape { get; }
    string StatusBarMessage { get; }

    bool IsAgentPictureInUse(Texture texture);
    void WarmMarkdownGrammarOnce();
    void ReleaseTextureLater(Texture texture);
    void ZoomCode(float factor, bool smooth = false);
    float CodeZoomFactor(float steps);
    void PinchZoomOn(UIComponent target, float factor);
    void SmartZoomOn(UIComponent target);
    void Undo();
    void SetContextMenu(ContextMenu menu);
    void ShowExplorerAt(string target);
    string McpPath(string path);
    void OnDocumentTabsDirty();

    bool PredictionSessionActive { get; }
    void PreparePredictionCell(HexDocument document, CodeEditor editor, object notebook, object cell);
    void PredictionEditedCell(HexDocument document, CodeEditor editor, object notebook, object cell);
    void ForgetPredictionCell(HexDocument document, CodeEditor editor, object notebook, object cell);
    void OnNotebookPredictionPathsClosed(IEnumerable<string> paths);
}

/// <summary>Notebooks and Markdown preview service implemented in <c>Hex.Module.Notebooks</c>.</summary>
internal interface INotebookModuleService : IDisposable
{
    bool NotebookShown { get; }
    bool MarkdownShown { get; }
    UIComponent? NotebookViewComponent { get; }
    UIComponent? MarkdownPreviewComponent { get; }

    void BuildNotebookView(Panel notebookView, Button notebookButton);
    void BuildMarkdownPreview(Panel markdownPreview, Button markdownButton);
    IDawnModuleContribution CreateModuleContribution();
    void ApplyNotebookView(bool shown);
    void HideViews();
    void ApplyMarkdownPreview();
    void FlushNotebook(HexDocument document);
    void UpdateNotebooks(float dt);
    void UpdateMarkdownPreview(float dt);
    void StopAllKernels();
    void ResizeNotebookView(Vector2 size);
    void ResizeMarkdownPreview(Vector2 size);
    void SyncBackdrop(Texture? picture, float scale, Vector2 offset, float stretch, float opacity);
    void PreserveNotebookScrollCentre();
    void SyncCellEditorsZoom(float textScale);
    void EnsurePicturesHook();
    void ApplyOutputPictureResults();
    void WriteMarkdown(StackPanel into, string markdown, string language, List<NotebookPicture>? pictures = null, JsonObject? attachments = null, bool tools = true, bool append = false);
    void FitWritten(StackPanel written, float width, float zoom = 1.0f, bool keepWidth = false);
    NotebookPicture? RenderedPicture(JsonNode data, Func<float, GraphicPixels> render, List<NotebookPicture> pictures, bool zoomed, string? fallback = null, bool mathInk = false, bool keepDense = true, bool deferUntilVisible = false);
    void SetPictureDensity(NotebookPicture picture, JsonNode data, Func<float, GraphicPixels> render, float density);
    float PictureDensity(bool zoomed);
    void FreeOutputPicture(Texture picture);
    void ReleaseNotebookPictures(List<NotebookPicture> pictures);

    // Edit prediction helpers for notebook cells
    (HexDocument Document, CodeEditor Editor, object Notebook, object Cell)? GetSelectedPredictionCell(HexDocument document);
    bool IsPredictionTargetValid(HexDocument document, object? notebook, object? cell);
    string? GetPredictionCellKind(object? cell);
    string? GetPredictionCellLanguage(object? notebook, object? cell);
    string GetPredictionCellSentPath(string baseSent, object notebook, object cell);
    void RecordPredictionPath(object notebook, string sentPath);
    PredictionNotebookContext? CapturePredictionContext(object notebook, object cell);
    void ForEachCellEditor(Action<CodeEditor, HexDocument, object, object> action);

    // MCP integration
    bool TryHandleMcpTool(string toolName, JsonObject arguments, out IEnumerable<McpToolResult?> result);

    // Self-test bridge
    INotebookTestSurface Tests { get; }
}

/// <summary>Read-only view wrapper of one notebook cell card for self-tests.</summary>
internal interface INotebookCellTestView
{
    UIComponent Card { get; }
    CodeEditor Editor { get; }
    StackPanel? Written { get; }
    StackPanel OutputRow { get; }
    StackPanel Outputs { get; }
    Panel? InputRail { get; }
    Panel OutputRail { get; }
    Button RunButton { get; }
    Label Count { get; }
    Label Took { get; }
    Button OutputHidden { get; }
    Button? InputHidden { get; }
    string CellKindName { get; }
    string CellSource { get; }
    int? ExecutionCount { get; }
    int OutputsCount { get; }
    bool IsRunning { get; }
    bool IsFailed { get; }
}

/// <summary>Self-test bridge exposed by <see cref="INotebookModuleService"/> so <c>Hex.Dawn/Testing</c> tests avoid coupling to internal notebook types.</summary>
internal interface INotebookTestSurface
{
    int PendingRenderCount { get; }
    bool HtmlExportActive { get; }
    object? CurrentNotebook { get; }
    Panel? NotebookView { get; }
    ScrollPanel? NotebookScroll { get; }
    StackPanel? NotebookCells { get; }
    UIComponent? NotebookBackdrop { get; }
    StackPanel? NotebookBar { get; }
    StackPanel? NotebookStatus { get; }
    Label? NotebookHint { get; }
    Label? NotebookMode { get; }
    Button? KernelButton { get; }
    StackPanel? CellTools { get; }
    int ToolsOnIndex { get; }
    StackPanel? MarkdownWritten { get; }
    IReadOnlyList<NotebookPicture> PreviewPictures { get; }
    IReadOnlyList<INotebookCellTestView> CellViews { get; }
    IReadOnlyList<NotebookPicture> AllCellAndMarkdownPictures { get; }
    IReadOnlyList<NotebookPicture> MarkdownPictures { get; }
    int SelectedCell { get; set; }
    bool IsEditing { get; }
    bool IsChanged { get; }
    bool IsUnreadable { get; }
    bool HasKernel { get; }
    bool IsStarting { get; }
    int QueuedCount { get; }
    bool HasKernelOn(HexDocument doc);
    string? CellOutputText(int cellIndex, int outputIndex);
    string? CellOutputType(int cellIndex, int outputIndex);
    string? CellOutputPlainData(int cellIndex, int outputIndex);
    bool IsCellEditorComponent(UIComponent? component);

    void PickCell(int index, bool edit = false);
    void EditCell(int index);
    void StopEditing();
    void RunAllCells();
    void RunCell(int index);
    void RunCellsRange(int[] indices);
    void InterruptKernel();
    void RestartKernel();
    void StopKernel();
    void AddCell(string kind, string source, bool remake = true, bool notifyNow = false);
    void RemoveLastCell(bool remake = true, bool notifyNow = true);
    void SetCellSource(int index, string source, bool remake = false, bool notifyNow = false);
    void AppendCellSource(int index, string suffix, bool remake = true, bool notifyNow = true);
    void NotifyChanged(bool now = true);
    void BeginHtmlExport(string title, string target);
    void RedrawOutputs(int cellIndex);
    void UpdateCellViews();
    void FitNotebook();
    void ScrollZoom(float steps);
    int? FailingLine(string trace, int? cell);
    List<(string Text, bool Fence)> FencedParagraphs(string markdown);
    int CountKernels(string? language = null);
    string KernelNamesList();
    string CreateNotebookJson(IEnumerable<(string Kind, string Source, string? StreamStdout)> cells, bool withPythonKernelSpec = false);
    string EmptyNotebookJson();
    int ReadNotebookCellCount(string json);
    void EnsureLoaded(HexDocument doc);
    void PressInputRail(int cellIndex);
    bool IsCellJupyterHidden(int cellIndex, string key);
    bool HasCellMetadata(int cellIndex, string key);
    bool RunProgressVisible { get; }
    string RunProgressText { get; }
    bool InterruptButtonEnabled { get; }
    Vector4 AccentColorNow { get; }
    float PictureDensity(bool zoomed);
    bool AllCellOutputsContain(string needle);
    bool AnyCellHasErrorOutput();
    bool AnyCellOutputHasKey(int cellIndex, string key);
    bool IsNotebookTracked(HexDocument doc);
    bool SavedFileMatches(string path, int? cellCount = null, string? kernelName = null, bool? hasPngInCell2 = null, bool? hasSvgAny = null);
    int TotalPictureCollectionsCount { get; }
    NotebookPicture? AddCanceledSvgRender(int cellIndex, ManualResetEventSlim started, ManualResetEventSlim release);
    void AddEngineeringAttachmentAndBrokenCells();
    string? SaveFirstSvgOutput();
    bool HasOutputStripSayingError(int cellIndex, string needle, Vector4 errorColor);
    void AddAndExportCell(string source, string title, string target);
    void UpdateLastCellAndExport(string source, string title, string target);
    bool LastCellFailed();
    bool LastCellSucceededWithStdout(string expectedTrimmed);
    string PrepareSlowCellAndExport(string title, string target);
    bool IsFirstCodeCellQueued { get; }
    void MutateFirstCodeCell(string source);
    void RestoreFirstCodeCellAndExport(string originalSource, string title, string target, string suffixDuringExport);
}
