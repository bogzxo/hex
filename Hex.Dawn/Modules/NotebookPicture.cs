using System.Numerics;
using System.Text.Json.Nodes;

using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>A picture rendered for notebook output, markdown preview, or agent chat.</summary>
internal sealed class NotebookPicture(Vector2 natural) : Image
{
    protected override bool ClipsChildren => true;
    public Vector2 Natural { get; set; } = natural;
    public Label? RenderStatus { get; set; }
    public string? RenderFallback { get; set; }
    public bool MathInk { get; set; }
    public Action<float, float>? Reflow { get; set; }
    public JsonNode? RenderKey { get; set; }
    public bool FullWidth { get; init; }
    public Action? Rendered { get; set; }
    public float Density { get; set; }
    public Action? KeepDense { get; set; }
    public bool RenderWhenVisible { get; init; }
    public long RenderBy { get; set; }

    protected override void Update(float dt)
    {
        base.Update(dt);
        if (RenderWhenVisible && Visible)
            KeepDense?.Invoke();
    }

    protected override void Paint(Horizon.UI.Drawing.UIDrawList list)
    {
        if (MathInk) Tint = list.Skin.TextColor;
        base.Paint(list);
    }
}

/// <summary>Host interface for rendered markdown/CSV table panels usable without referencing <c>Hex.Module.Notebooks</c>.</summary>
internal interface INotebookTablePanel
{
    StackPanel StripComponent { get; }
    int RowCount { get; }
    bool HasCsvTools { get; }
    Table? TableComponent { get; }
    IReadOnlyList<StackPanel[]>? CellRows { get; }
    Button? CopyCsvButton { get; }
    Button? ExportCsvButton { get; }
    string CsvText { get; }
    void CopyCsv();
    void ExportCsvTo(string path);
}

/// <summary>Host interface for a notebook output footer/error header strip.</summary>
internal interface INotebookOutputStrip
{
    Label Said { get; }
    bool Error { get; }
}
