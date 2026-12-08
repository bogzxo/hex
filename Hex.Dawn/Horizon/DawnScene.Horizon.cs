using Hex.Core;
using Hex.Core.Modules;

using Horizon.Input;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Docked Horizon engine preview host & menu/tick wiring inside DawnScene, strictly gated on HexModuleId.Horizon.
internal sealed partial class DawnScene
{
    private IHorizonPreviewService? horizonPreview;
    private Action<float>? horizonExclusive;
    private Action<InputEvent>? horizonInputHook;

    private void BuildHorizonPreview()
    {
        if (!HexModules.IsEnabled(HexModuleId.Horizon))
            return;

        BuildExternalDockHost();

        int imageIdx = -1;
        for (int i = 0; i < center.Children.Count; i++)
        {
            if (ReferenceEquals(center.Children[i], imageView))
            {
                imageIdx = i;
                break;
            }
        }
        int insertIndex = imageIdx >= 0 ? imageIdx + 1 : center.Children.Count - 1;

        horizonPreview = DawnModuleRegistry.CreateHorizon(new HorizonHostContext(
            Context,
            center,
            insertIndex,
            debugger,
            () => document.Path is { } p && Hex.Core.Projects.DotnetProjects.ProjectOf(p) is { } proj ? [proj] : [],
            () => Engine.WindowManager.RequestExclusive(),
            ApplyView,
            () =>
            {
                SaveSettings();
                SettingsPage?.Refresh(HorizonModule.ShowGizmos.Key);
            },
            McpBox,
            () => Engine.CapturePixels(),
            externalDockHost));
        if (horizonPreview is null)
            return;

        tasks.IsHorizonProject = path => horizonPreview is not null && horizonPreview.IsHorizonGameProject(path);
        explorer.FoldersChanged += () =>
        {
            horizonPreview?.OnFolderChanged();
            ShowViewButtons();
            ApplyView();
        };

        Engine.WindowManager.Exclusive += horizonExclusive = _ => horizonPreview?.OnRenderExclusive();
        horizonInputHook = ev =>
        {
            if (horizonPreview is null)
                return;
            if (IsRawKeyboardOrTextEvent(in ev) && !CanForwardRawKeyboardToHorizon())
                return;
            horizonPreview.ForwardRawInput(in ev);
        };
        Engine.Input.EventReceived += horizonInputHook;

        debugger.CanExternalHotReload = () => horizonPreview is { CanExternalHotReload: true };
        debugger.TriggerExternalHotReload = () => horizonPreview?.TriggerExternalHotReload();

        AddHorizonCommands();
    }

    private void AddHorizonCommands()
    {
        if (horizonPreview is null)
            return;

        MenuItem playPreview = commands.Add("Run/debug", Said("menus.horizon_play_preview"), () => horizonPreview.PlayInPreview(debug: false), icon: "play");
        playPreview.IsVisible = () => HexModules.IsEnabled(HexModuleId.Horizon);
        playPreview.Tone = UITone.Success;

        MenuItem debugPreview = commands.Add("Run/debug", Said("menus.horizon_debug_preview"), () => horizonPreview.PlayInPreview(debug: true), icon: "debug-alt");
        debugPreview.IsVisible = () => HexModules.IsEnabled(HexModuleId.Horizon);
        debugPreview.Tone = UITone.Success;

        MenuItem stopPreview = commands.Add("Run/debug", Said("menus.horizon_stop_preview"), () => horizonPreview.StopPreview(), icon: "debug-stop");
        stopPreview.IsVisible = () => horizonPreview.IsSessionActive;
        stopPreview.Tone = UITone.Danger;

        MenuItem showPreview = commands.Add("View/panels", Said("menus.horizon_show_preview"), () => horizonPreview.OpenPreviewTab(activate: true), icon: "device-camera-video");
        showPreview.IsChecked = () => horizonPreview.IsTabOpen && horizonPreview.IsPreviewShown;

        MenuItem pauseResume = commands.Add("Run/debug", Said("menus.horizon_pause_resume"), () => horizonPreview.TogglePause(), "F8", "debug-pause", UIKeyUse.BoundWhileTyping);
        pauseResume.IsVisible = () => InDawnHorizonPreview && horizonPreview.IsSessionActive;
        pauseResume.Tone = UITone.Warning;

        MenuItem stepFrame = commands.Add("Run/step", Said("menus.horizon_step_frame"), () => horizonPreview.StepFrame(), icon: "debug-step-over");
        stepFrame.IsVisible = () => horizonPreview.IsPaused;
        stepFrame.Tone = UITone.Info;

        MenuItem attach = commands.Add("Run/debug", Said("menus.horizon_attach_debugger"), () => horizonPreview.AttachDebugger(), icon: "plug");
        attach.IsVisible = () => horizonPreview.IsSessionActive && horizonPreview.GameProcessId > 0 && !debugger.Debugging;
        attach.Tone = UITone.Info;

        MenuItem mute = commands.Add("Run/debug", Said("menus.horizon_mute_audio"), () => horizonPreview.ToggleMute(), icon: "mute");
        mute.IsVisible = () => horizonPreview.IsSessionActive;
        mute.IsChecked = () => horizonPreview.IsMuted;

        commands.Add("Run/debug", Said("menus.horizon_pop_out"), () => horizonPreview.PopOutStandalone(), icon: "link-external")
            .IsVisible = () => HexModules.IsEnabled(HexModuleId.Horizon);

        MenuItem reloadAssets = commands.Add("Run/debug", Said("menus.horizon_hot_reload"), () => horizonPreview.HotReloadAssets(), "Ctrl+Alt+R", "refresh", UIKeyUse.BoundWhileTyping);
        reloadAssets.IsVisible = () => HexModules.IsEnabled(HexModuleId.Horizon);
        reloadAssets.Tone = UITone.Warning;

        MenuItem layoutOutlines = commands.Add("Run/debug", Said("menus.horizon_layout_outlines"), () => horizonPreview.ToggleDebugOverlay("layout_outlines"), icon: "layout");
        layoutOutlines.IsVisible = () => horizonPreview.IsSessionActive;
        layoutOutlines.IsChecked = () => horizonPreview.LayoutOutlines;
        layoutOutlines.Tone = UITone.Accent;

        MenuItem physicsOutlines = commands.Add("Run/debug", Said("menus.horizon_physics_outlines"), () => horizonPreview.ToggleDebugOverlay("physics_outlines"), icon: "layers");
        physicsOutlines.IsVisible = () => horizonPreview.IsSessionActive;
        physicsOutlines.IsChecked = () => horizonPreview.PhysicsOutlines;
        physicsOutlines.Tone = UITone.Info;

        MenuItem perfOverlay = commands.Add("Run/debug", Said("menus.horizon_perf_overlay"), () => horizonPreview.ToggleDebugOverlay("performance_overlay"), icon: "dashboard");
        perfOverlay.IsVisible = () => horizonPreview.IsSessionActive;
        perfOverlay.IsChecked = () => horizonPreview.PerformanceOverlayDetail > 0;
        perfOverlay.Tone = UITone.Success;

        MenuItem hierarchyMenu = commands.Add("View/panels", Said("menus.horizon_toggle_hierarchy"), () => horizonPreview.ToggleHierarchy(), icon: "list-tree");
        hierarchyMenu.IsChecked = () => horizonPreview.HierarchyVisible;
        hierarchyMenu.Tone = UITone.Accent;

        MenuItem inspectorMenu = commands.Add("View/panels", Said("menus.horizon_toggle_inspector"), () => horizonPreview.ToggleInspector(), icon: "settings");
        inspectorMenu.IsChecked = () => horizonPreview.InspectorVisible;
        inspectorMenu.Tone = UITone.Accent;

        MenuItem toolsMenu = commands.Add("View/panels", Said("menus.horizon_toggle_tools"), () => horizonPreview.ToggleTools(), icon: "debug-console");
        toolsMenu.IsChecked = () => horizonPreview.ToolsVisible;
        toolsMenu.Tone = UITone.Accent;

        MenuItem resetLayoutMenu = commands.Add("View/panels", Said("menus.horizon_reset_layout"), () => horizonPreview.ResetDockLayout(), icon: "layout");
        resetLayoutMenu.IsVisible = () => HexModules.IsEnabled(HexModuleId.Horizon);

        MenuItem saveScene = commands.Add("File/save", Said("menus.horizon_save_scene"), () => horizonPreview.SaveScene(), icon: "save");
        saveScene.IsVisible = () => horizonPreview.IsSessionActive;
        saveScene.Tone = UITone.Info;

        // When preview viewport has focus, F9 steps one frame cleanly.
        commands.Bind(Horizon.Input.Key.F9, () =>
        {
            if (horizonPreview is { IsPreviewShown: true, IsPaused: true, IsSurfaceFocused: true })
                horizonPreview.StepFrame();
        }, whileTyping: true);

        // Q/W/E/R switch gizmo/play mode when preview is open and NOT capturing gameplay input or text typing.
        commands.Bind(Horizon.Input.Key.Q, () => SetPreviewGizmoIfReady(0), whileTyping: false);
        commands.Bind(Horizon.Input.Key.W, () => SetPreviewGizmoIfReady(1), whileTyping: false);
        commands.Bind(Horizon.Input.Key.E, () => SetPreviewGizmoIfReady(2), whileTyping: false);
        commands.Bind(Horizon.Input.Key.R, () => SetPreviewGizmoIfReady(3), whileTyping: false);
    }

    private void SetPreviewGizmoIfReady(int mode)
    {
        if (horizonPreview is { IsPreviewShown: true, IsSessionActive: true }
            && (!horizonPreview.IsSurfaceFocused || horizonPreview.GizmoModeIndex != 0)
            && !compositor.KeysToPopup
            && chrome.Dialog is null
            && !IsHorizonTextEditingControl(compositor.Focus)
            && IsHorizonInputContext(compositor.Focus))
        {
            horizonPreview.SetGizmoMode(mode);
        }
    }

    private static bool IsRawKeyboardOrTextEvent(in InputEvent ev) =>
        ev.Kind is InputEventKind.KeyDown or InputEventKind.KeyUp or InputEventKind.Text or InputEventKind.Composition;

    private static bool IsHorizonTextEditingControl(UIComponent? component) =>
        component is TextBox or CodeEditor || component?.TextContext is not null;

    private bool IsHorizonInputContext(UIComponent? focused)
    {
        if (horizonPreview is not { IsPreviewShown: true })
            return false;

        if (focused is not null)
        {
            for (UIComponent? at = focused; at is not null; at = at.Parent)
            {
                if (ReferenceEquals(at, horizonPreview.ViewportComponent)
                    || ReferenceEquals(at, leftExternalDock)
                    || ReferenceEquals(at, rightExternalDock)
                    || ReferenceEquals(at, bottomExternalDock))
                {
                    return true;
                }
            }
            return false;
        }

        // When focus is null (e.g. gizmo mode with non-focusable viewport surface), require pointer over Horizon.
        System.Numerics.Vector2 ptr = compositor.Pointer.Position;
        if (horizonPreview.ViewportComponent is { IsShownInHierarchy: true } vp
            && vp.Module is { } vpMod
            && vp.Bounds.Contains(vpMod.ToLocal(ptr)))
        {
            return true;
        }
        if (leftExternalDock is { Visible: true } ld && ld.Module is { } ldMod && ld.Bounds.Contains(ldMod.ToLocal(ptr)))
            return true;
        if (rightExternalDock is { Visible: true } rd && rd.Module is { } rdMod && rd.Bounds.Contains(rdMod.ToLocal(ptr)))
            return true;
        if (bottomExternalDock is { Visible: true } bd && bd.Module is { } bdMod && bd.Bounds.Contains(bdMod.ToLocal(ptr)))
            return true;

        return false;
    }

    private bool CanForwardRawKeyboardToHorizon()
    {
        if (horizonPreview is not { IsPreviewShown: true })
            return false;
        if (compositor.KeysToPopup || chrome.Dialog is not null)
            return false;

        UIComponent? focused = compositor.Focus;
        if (IsHorizonTextEditingControl(focused))
            return false;

        if (horizonPreview.IsSurfaceFocused)
            return true;

        return IsHorizonInputContext(focused);
    }

    private void UpdateHorizonPreview(float dt)
    {
        horizonPreview?.Update(dt);
        bool activePreview = horizonPreview is { IsPreviewShown: true, IsSessionActive: true };
        if (compositor.Retained == activePreview)
            compositor.Retained = !activePreview;
    }

    private void StopHorizonPreview()
    {
        compositor.Retained = true;
        if (debugger is not null)
        {
            debugger.CanExternalHotReload = null;
            debugger.TriggerExternalHotReload = null;
        }
        if (horizonInputHook is not null)
        {
            Engine.Input.EventReceived -= horizonInputHook;
            horizonInputHook = null;
        }
        if (horizonExclusive is not null)
        {
            Engine.WindowManager.Exclusive -= horizonExclusive;
            horizonExclusive = null;
        }
        horizonPreview?.Dispose();
        horizonPreview = null;
    }
}
