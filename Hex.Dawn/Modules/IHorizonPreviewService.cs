using System.Numerics;
using System.Text.Json.Nodes;

using Horizon.Graphics;
using Horizon.Input;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>Host interface allowing <c>Hex.Module.Horizon</c> dock panes to drag into and dock inside Dawn's shell panels.</summary>
internal interface IDawnExternalDockHost
{
    const string LEFT_ZONE_ID = "dawn.left";
    const string RIGHT_ZONE_ID = "dawn.right";
    const string BOTTOM_ZONE_ID = "dawn.bottom";

    UIComponent OverlayRoot { get; }
    IReadOnlyList<DockZoneHost> Zones { get; }
    bool HasDockedPanes(string zoneId);
}

/// <summary>Host dependencies passed from <see cref="DawnScene"/> into <c>Hex.Module.Horizon</c>.</summary>
internal sealed record HorizonHostContext(
    DawnContext Context,
    StackPanel CenterContainer,
    int InsertIndex,
    HexDebugging Debugger,
    Func<IReadOnlyList<string>> WorkspaceProjects,
    Action RequestExclusive,
    Action ApplyView,
    Action? OnShowGizmosChanged,
    Func<UIModule, UIRect, Vector4> McpBox,
    Func<Task<ImagePixels>> CaptureWindowPixels,
    IDawnExternalDockHost? ExternalDockHost = null);

/// <summary>Engine preview controller abstraction implemented by <c>HorizonPreviewController</c> in <c>Hex.Module.Horizon</c>.</summary>
internal interface IHorizonPreviewService : IDisposable
{
    UIComponent ViewportComponent { get; }
    bool IsTabOpen { get; }
    bool IsPreviewShown { get; }
    bool IsSessionActive { get; }
    bool HasWorkspaceHorizonProject { get; }
    bool IsPaused { get; }
    bool IsMuted { get; }
    int GameProcessId { get; }
    bool LayoutOutlines { get; }
    bool PhysicsOutlines { get; }
    int PerformanceOverlayDetail { get; }
    bool HierarchyVisible { get; }
    bool InspectorVisible { get; }
    bool ToolsVisible { get; }
    bool CanExternalHotReload { get; }
    bool IsSurfaceFocused { get; }
    int GizmoModeIndex { get; }
    string? ActiveProjectDisplayName { get; }

    bool IsHorizonGameProject(string projectPath);
    void OpenPreviewTab(bool activate = true);
    void ClosePreviewTab();
    void TriggerExternalHotReload();
    void ShowPreview(bool show);
    void PlayInPreview(bool debug = false, string? projectPath = null);
    void StopPreview();
    void TogglePause();
    void StepFrame();
    void AttachDebugger();
    void ToggleMute();
    void PopOutStandalone();
    void HotReloadAssets();
    void HotReloadCSharp();
    void ToggleDebugOverlay(string overlayName);
    void ToggleHierarchy();
    void ToggleInspector();
    void ToggleTools();
    void ResetDockLayout();
    void SaveScene();
    void SyncShowGizmosSetting();
    void SetGizmoMode(int mode);
    bool OwnsHotReloadSourceFile(string path);
    void OnRenderExclusive();
    void ForwardRawInput(in InputEvent ev);
    void Update(float dt);
    void OnDocumentSaved(HexDocument document);
    void OnFolderChanged();
    void OnSkinChanged();
    bool TryHandleMcpTool(string toolName, JsonObject arguments, out IEnumerable<McpToolResult?> result);
}
