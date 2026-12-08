using System.Numerics;

using Horizon.Content;
using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>A text of a component, the property it's in, and which item of it for a list (the tabs, the options), -1 for the whole property.</summary>
internal readonly record struct DesignerTextSlot(UIComponent Component, string Property, int Item, string Text)
{
    public bool IsKey => Localisation.IsKey(Text);
    public string Key => Text[1..];
}

/// <summary>Shared layout designer constants &amp; lightweight viewport defaults usable even without <c>Hex.Module.Designer</c>.</summary>
internal static class HexDesignerDefaults
{
    public const string KIND_ID = "designer";
    public const float SETTLE_TIME = 0.3f;
    public static readonly Vector2 UsualDesign = new(1600, 900);

    public static readonly string[] Palette =
    [
        "stack", "collapsible", "grid", "panel", "scroll", "tabs", "dock_workspace", "window", "include",
        "label", "button", "toggle", "textbox", "number_box", "selector", "dropdown", "list", "slider", "color_picker",
        "progress_bar", "image", "symbol", "divider", "spacer", "readout", "meter", "graph", "segments",
        "tab_strip", "breadcrumbs", "status_bar", "menu_bar", "table", "tree_view"
    ];

    public static Vector2 DesignSize =>
        Horizon.Engine.GameEngine.Instance?.WindowManager is { ScreenSize: { X: >= 320.0f, Y: >= 240.0f } screen } ? screen : UsualDesign;

    public static UIRect DesignScreen => new(DesignSize / -2.0f, DesignSize / 2.0f);

    public static bool IsInside(UIComponent component, UIComponent container)
    {
        for (UIComponent? at = component; at is not null; at = at.Parent)
        {
            if (at == container)
                return true;
        }
        return false;
    }

    public static string DescribeDesign(Vector2 size) =>
        Hex.Shell.HexText.Get("designer_canvas.design_for", ("width", size.X.ToString("0")), ("height", size.Y.ToString("0")));
}

/// <summary>Layout overlay debugger abstraction implemented by <c>HexLayoutDebugger</c> in <c>Hex.Module.Designer</c>.</summary>
internal interface ILayoutDebuggerService
{
    UILayoutOverlayOptions Options { get; }
    bool IsOn { get; set; }
    void Toggle();
    void AddTo(UICommands commands, string where, string optionsWhere, Action? toggled = null);
}

/// <summary>Visual HIDL layout designer abstraction implemented by <c>HexDesigner</c> in <c>Hex.Module.Designer</c>.</summary>
internal interface IHexDesignerService
{
    bool CanUndoText { get; }
    bool CanRedoText { get; }
    bool RecordPending { get; set; }
    float SettleTimer { get; set; }
    float CanvasZoom { get; }
    int ComponentCount { get; }
    bool TreeReveal { get; }
    bool Dragging { get; }
    bool FakeModifier { get; set; }
    TextBox? TextEditor { get; }
    DesignerTextSlot? TextEditing { get; }
    ArtPicker? ArtPicker { get; }
    IReadOnlyList<Button> PaletteButtons { get; }
    Dictionary<UIComponent, Button> TreeRows { get; }
    Dictionary<string, Button> LayerRows { get; }
    Dictionary<string, UIComponent> Editors { get; }

    void AddDesignerCommands();
    void EnsurePalette();
    void MarkSelection();
    void OnContextRequested(UIComponent? over, Vector2 world);
    void UpdateCanvasGestures();
    void UpdateCanvasPointer();
    void UpdateRecord(float dt);
    void UpdateTextEdit();
    void RevealInTree();
    void RebuildInspector();
    void RebuildLayers();
    void RebuildComponentTree();
    void PlaceCanvas();
    void PlayIntros();
    void ZoomCanvasIn();
    void ZoomCanvasOut();
    void ZoomToFit();
    void ZoomCanvas(float factor, Vector2 around);
    void ShowScreenMenu(UIModule at, Vector2 point);
    string ScreenText();
    void Select(UIComponent? component);
    void Set(UIComponent target, string name, IRuntimeValue value, Func<IRuntimeValue, IRuntimeValue?>? forOthers = null);
    void ConvertSelected(string kind, bool across);
    void FilterRows(string text);
    void CancelTextEdit();
    void EditSelectedText();
    void GoToSelectedText();
    void WriteKeyText(string key, string text);
    bool UndoText();
    bool RedoText();
    void Restored(string what);
}
