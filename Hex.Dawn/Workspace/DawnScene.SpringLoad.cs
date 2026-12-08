using System.Numerics;

using Horizon.Core;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

/// <summary>Kind of UI target eligible for Finder-style spring-loading during a drag operation.</summary>
internal enum SpringTargetKind
{
    None,
    Folder,
    Tab,
    Activity,
    Panel
}

/// <summary>Value-type identifier for a hovered spring-load target (zero heap allocations per tick).</summary>
internal readonly record struct SpringTarget(SpringTargetKind Kind, int Index, string? Path)
{
    public static SpringTarget None => default;
    public bool IsNone => Kind == SpringTargetKind.None;
}

/// <summary>
/// Pure, zero-allocation state machine for Finder-style spring-loading: hover delay with pointer drift
/// tolerance, instant Space-bar trigger, double-pulse confirmation flash, and auto-collapse tracking for
/// folders opened during a drag.
/// </summary>
internal sealed class SpringLoadTracker
{
    /// <summary>Default hover dwell time before a collapsed folder, tab, or panel springs open.</summary>
    public const float DefaultDelaySeconds = 0.45f;

    /// <summary>Maximum pointer drift in layout units that still counts as resting on the target.</summary>
    public const float MaxDriftUnits = 6.0f;

    /// <summary>Total duration of the double-pulse confirmation flash.</summary>
    public const float FlashDurationSeconds = 0.24f;

    private readonly List<string> openedFolders = [];
    private SpringTarget currentTarget;
    private Vector2 hoverAnchor;
    private float hoverElapsed;
    private bool hoverTriggered;
    private float flashRemaining;
    private SpringTarget flashTarget;

    public float DelaySeconds { get; set; } = DefaultDelaySeconds;
    public float DriftLimit { get; set; } = MaxDriftUnits;
    public float FlashDuration { get; set; } = FlashDurationSeconds;

    public SpringTarget CurrentTarget => currentTarget;
    public float Elapsed => hoverElapsed;
    public bool IsFlashing => flashRemaining > 0.0f;
    public SpringTarget FlashTarget => flashRemaining > 0.0f ? flashTarget : SpringTarget.None;
    public IReadOnlyList<string> OpenedFolders => openedFolders;

    /// <summary>True during the two bright beats of the double-pulse confirmation flash.</summary>
    public bool IsFlashLit
    {
        get
        {
            if (flashRemaining <= 0.0f || FlashDuration <= 0.0f)
                return false;

            float progress = 1.0f - (flashRemaining / FlashDuration);
            return (progress >= 0.0f && progress < 0.25f) || (progress >= 0.50f && progress < 0.75f);
        }
    }

    /// <summary>
    /// Advances hover dwell state for <paramref name="target"/> at <paramref name="position"/>.
    /// Returns true on the single tick that the target springs open (either after <see cref="DelaySeconds"/>
    /// or immediately when <paramref name="instantTrigger"/> is true).
    /// </summary>
    public bool UpdateHover(SpringTarget target, Vector2 position, float dt, bool instantTrigger = false)
    {
        if (target.IsNone)
        {
            currentTarget = SpringTarget.None;
            hoverElapsed = 0.0f;
            hoverTriggered = false;
            return false;
        }

        if (target != currentTarget)
        {
            currentTarget = target;
            hoverAnchor = position;
            hoverElapsed = 0.0f;
            hoverTriggered = false;
            if (!instantTrigger)
                return false;
        }

        if (hoverTriggered)
            return false;

        if (!instantTrigger && Vector2.Distance(position, hoverAnchor) > DriftLimit)
        {
            hoverAnchor = position;
            hoverElapsed = 0.0f;
            return false;
        }

        if (dt > 0.0f)
            hoverElapsed += dt;

        if (instantTrigger || hoverElapsed >= DelaySeconds)
        {
            hoverTriggered = true;
            flashTarget = target;
            flashRemaining = FlashDuration;
            return true;
        }

        return false;
    }

    /// <summary>Records a folder that was expanded automatically by spring-loading during the current drag.</summary>
    public void RecordOpenedFolder(string folderPath)
    {
        if (string.IsNullOrEmpty(folderPath))
            return;

        for (int i = 0; i < openedFolders.Count; i++)
        {
            if (PlatformPaths.Same(openedFolders[i], folderPath))
                return;
        }

        openedFolders.Add(folderPath);
    }

    /// <summary>
    /// Collects any spring-opened folders whose subtree the pointer has left (deepest first) into
    /// <paramref name="toCollapse"/> and removes them from the tracked list.
    /// </summary>
    public void CollectLeftSubtrees(string? hoveredFolderPath, List<string> toCollapse)
    {
        toCollapse.Clear();
        for (int i = openedFolders.Count - 1; i >= 0; i--)
        {
            string opened = openedFolders[i];
            if (hoveredFolderPath is null || (!PlatformPaths.Same(hoveredFolderPath, opened) && !PlatformPaths.IsUnder(hoveredFolderPath, opened)))
            {
                toCollapse.Add(opened);
                openedFolders.RemoveAt(i);
            }
        }
    }

    /// <summary>
    /// Ends the drag operation. When <paramref name="droppedInFolderPath"/> is null (cancelled or dropped
    /// outside any folder), all spring-opened folders are collected for collapse; otherwise only folders
    /// outside the drop destination's ancestor chain are collapsed.
    /// </summary>
    public void EndDrag(string? droppedInFolderPath, List<string> toCollapse)
    {
        toCollapse.Clear();
        for (int i = openedFolders.Count - 1; i >= 0; i--)
        {
            string opened = openedFolders[i];
            bool keep = droppedInFolderPath is not null
                && (PlatformPaths.Same(droppedInFolderPath, opened) || PlatformPaths.IsUnder(droppedInFolderPath, opened));
            if (!keep)
                toCollapse.Add(opened);
        }

        openedFolders.Clear();
        currentTarget = SpringTarget.None;
        hoverElapsed = 0.0f;
        hoverTriggered = false;
    }

    /// <summary>Advances the double-pulse flash timer and returns true while still active.</summary>
    public bool StepFlash(float dt)
    {
        if (flashRemaining <= 0.0f)
            return false;

        if (dt > 0.0f)
            flashRemaining = MathF.Max(0.0f, flashRemaining - dt);
        if (flashRemaining <= 0.0f)
            flashTarget = SpringTarget.None;

        return flashRemaining > 0.0f;
    }

    /// <summary>Clears all hover, flash, and auto-opened folder state.</summary>
    public void Reset()
    {
        openedFolders.Clear();
        currentTarget = SpringTarget.None;
        hoverElapsed = 0.0f;
        hoverTriggered = false;
        flashRemaining = 0.0f;
        flashTarget = SpringTarget.None;
    }
}

// Finder-style spring-loading for Explorer folders, editor tabs, Activity Bar views, and the collapsed bottom panel
// during OS file drags, internal Explorer drags, and TitleBar document proxy drags.
internal sealed partial class DawnScene
{
    private readonly SpringLoadTracker springTracker = new();
    private readonly List<string> springOpenedFolders = [];
    private readonly List<string> springCollapseScratch = [];
    private UITreeItem? springFlashRow;
    private UIRect springFlashBounds;
    private SpringFlashOverlay? springFlashOverlay;
    private (Button Button, HexSide Side)[]? springActivityButtons;
    private bool springDragWasActive;
    private string? springLastDropFolder;

    private bool IsSpringDragActive
    {
        get
        {
            if (Engine.WindowManager.FileDrag is { Paths.Count: > 0 })
                return true;

            if (sideTree.Dragging)
                return true;

            if (top is TitleBar { IsPressed: true, ProxyPath.Length: > 0 } bar && compositor.Pointer.Down)
            {
                Vector2 local = chrome.ToLocal(compositor.Pointer.Position);
                if (!bar.Bounds.Contains(local))
                    return true;
            }

            return false;
        }
    }

    /// <summary>
    /// Updates Finder-style spring-loading while a file, tree row, or proxy drag is active.
    /// Exits immediately with zero allocations when idle.
    /// </summary>
    private void UpdateSpringLoad(float dt)
    {
        bool active = IsSpringDragActive;
        if (!active && !springDragWasActive && springOpenedFolders.Count == 0 && springFlashRow is null && !springTracker.IsFlashing)
            return;

        if (!active)
        {
            if (springDragWasActive || springOpenedFolders.Count > 0)
            {
                springDragWasActive = false;
                springTracker.EndDrag(springLastDropFolder, springCollapseScratch);
                springLastDropFolder = null;
                CollapseSpringFolders(springCollapseScratch);
                springOpenedFolders.Clear();
            }

            StepSpringFlash(dt);
            return;
        }

        if (!springDragWasActive)
        {
            springDragWasActive = true;
            springLastDropFolder = null;
        }

        Vector2 local = SpringDragPointerLocal();
        bool spacePressed = Engine.Input.Keyboard.WasPressed(Key.Space);

        // Track Explorer subtree departure so folders opened during browsing auto-collapse when left.
        string? hoveredFolder = HoveredExplorerFolderPath(local);
        if (springOpenedFolders.Count > 0)
        {
            springTracker.CollectLeftSubtrees(hoveredFolder, springCollapseScratch);
            if (springCollapseScratch.Count > 0)
                CollapseSpringFolders(springCollapseScratch);
        }

        SpringTarget target = ResolveSpringTarget(local, out UITreeItem? folderRow, out UIRect targetBounds);
        if (springTracker.UpdateHover(target, local, dt, spacePressed))
        {
            ExecuteSpringTarget(target, folderRow, targetBounds);
        }

        StepSpringFlash(dt);
    }

    private Vector2 SpringDragPointerLocal()
    {
        if (Engine.WindowManager.FileDrag is { Paths.Count: > 0, HasPosition: true } held)
            return chrome.ToLocal(camera.ScreenToWorld(held.Position));

        return chrome.ToLocal(compositor.Pointer.Position);
    }

    private string? HoveredExplorerFolderPath(Vector2 local)
    {
        if (Side != HexSide.Explorer || explorer.workspace.IsEmpty || !sideTree.Visible || !sideTree.Bounds.Contains(local))
            return null;

        for (UITreeItem? row = sideTree.RowAt(local); row is not null; row = row.Parent)
        {
            var rows = explorer.explorerRows;
            for (int i = 0; i < rows.Count; i++)
            {
                var entry = rows[i];
                if (entry.Row == row && entry.IsFolder && Directory.Exists(entry.Path))
                    return entry.Path;
            }
        }

        return null;
    }

    private SpringTarget ResolveSpringTarget(Vector2 local, out UITreeItem? folderRow, out UIRect bounds)
    {
        folderRow = null;
        bounds = default;

        // 1. Collapsed Explorer folder in sideTree
        if (Side == HexSide.Explorer && !explorer.workspace.IsEmpty && sideTree.Visible && sideTree.Bounds.Contains(local))
        {
            if (sideTree.RowAt(local) is { Expandable: true, Expanded: false } row)
            {
                var rows = explorer.explorerRows;
                for (int i = 0; i < rows.Count; i++)
                {
                    var entry = rows[i];
                    if (entry.Row == row && entry.IsFolder && Directory.Exists(entry.Path))
                    {
                        folderRow = row;
                        bounds = sideTree.RowBounds(row) ?? default;
                        return new SpringTarget(SpringTargetKind.Folder, -1, entry.Path);
                    }
                }
            }
        }

        // 2. Inactive tab in docTabs
        if (docTabs.Visible && docTabs.Bounds.Contains(local))
        {
            int index = docTabs.TabAt(local);
            if (index >= 0 && index < docTabs.Tabs.Count && index != docTabs.Selected)
            {
                bounds = docTabs.TabBounds(index);
                return new SpringTarget(SpringTargetKind.Tab, index, null);
            }
        }

        // 3. Activity Bar view buttons
        if (activity.Visible && activity.Bounds.Contains(local))
        {
            var buttons = EnsureSpringActivityButtons();
            for (int i = 0; i < buttons.Length; i++)
            {
                var (button, side) = buttons[i];
                if (button.Visible && button.Bounds.Contains(local) && (Side != side || !left.Shown))
                {
                    bounds = button.Bounds;
                    return new SpringTarget(SpringTargetKind.Activity, i, null);
                }
            }
        }

        // 4. Collapsed bottom panel (Terminal)
        if (bottom.Visible && !PanelOpen && bottom.Bounds.Contains(local))
        {
            bounds = bottom.Bounds;
            return new SpringTarget(SpringTargetKind.Panel, CONSOLE_PAGE, null);
        }

        return SpringTarget.None;
    }

    private (Button Button, HexSide Side)[] EnsureSpringActivityButtons() =>
        springActivityButtons ??=
        [
            (layout.Get<Button>("act_explorer"), HexSide.Explorer),
            (layout.Get<Button>("act_search"), HexSide.Search),
            (layout.Get<Button>("act_outline"), HexSide.Outline),
            (layout.Get<Button>("act_design"), HexSide.Design),
            (layout.Get<Button>("act_debug"), HexSide.Debug),
            (layout.Get<Button>("act_tests"), HexSide.Tests),
            (layout.Get<Button>("act_git"), HexSide.SourceControl),
            (layout.Get<Button>("act_agents"), HexSide.Agents)
        ];

    private void ExecuteSpringTarget(SpringTarget target, UITreeItem? folderRow, UIRect bounds)
    {
        if (target.Kind != SpringTargetKind.Folder || Engine.WindowManager.FileDrag is not { Paths.Count: > 0 })
            PlatformHaptics.Perform(HapticPattern.LevelChange);
        springFlashBounds = bounds;
        springFlashRow = folderRow;

        switch (target.Kind)
        {
            case SpringTargetKind.Folder:
                if (folderRow is not null && !folderRow.Expanded && target.Path is { Length: > 0 } path)
                {
                    sideTree.Toggle(folderRow);
                    springTracker.RecordOpenedFolder(path);
                    bool tracked = false;
                    for (int i = 0; i < springOpenedFolders.Count; i++)
                    {
                        if (PlatformPaths.Same(springOpenedFolders[i], path))
                        {
                            tracked = true;
                            break;
                        }
                    }
                    if (!tracked)
                        springOpenedFolders.Add(path);
                }
                break;

            case SpringTargetKind.Tab:
            {
                var (isPreview, docIndex) = ResolveTabTarget(target.Index, documents.Count, HorizonTabSlot);
                if (isPreview && horizonPreview is not null)
                    horizonPreview.OpenPreviewTab(activate: true);
                else if (docIndex >= 0)
                {
                    horizonPreview?.ShowPreview(false);
                    Show(documents[docIndex]);
                }
                break;
            }

            case SpringTargetKind.Activity:
                var buttons = EnsureSpringActivityButtons();
                if (target.Index >= 0 && target.Index < buttons.Length)
                    ShowSide(buttons[target.Index].Side);
                break;

            case SpringTargetKind.Panel:
                ShowPanel(CONSOLE_PAGE);
                break;
        }
    }

    private void CollapseSpringFolders(List<string> foldersToCollapse)
    {
        for (int i = 0; i < foldersToCollapse.Count; i++)
        {
            string path = foldersToCollapse[i];
            var rows = explorer.explorerRows;
            for (int r = 0; r < rows.Count; r++)
            {
                var entry = rows[r];
                if (entry.IsFolder && entry.Row.Expanded && PlatformPaths.Same(entry.Path, path))
                {
                    sideTree.Toggle(entry.Row);
                    break;
                }
            }

            for (int j = springOpenedFolders.Count - 1; j >= 0; j--)
            {
                if (PlatformPaths.Same(springOpenedFolders[j], path))
                    springOpenedFolders.RemoveAt(j);
            }
        }
    }

    private void StepSpringFlash(float dt)
    {
        if (!springTracker.IsFlashing)
        {
            springFlashRow = null;
            if (springFlashOverlay is { Visible: true })
                springFlashOverlay.Hide();
            return;
        }

        bool stillFlashing = springTracker.StepFlash(dt);
        if (!stillFlashing)
        {
            springFlashRow = null;
            springFlashOverlay?.Hide();
            return;
        }

        UIRect area = springFlashRow is not null ? sideTree.RowBounds(springFlashRow) ?? springFlashBounds : springFlashBounds;
        if (!area.IsEmpty)
        {
            springFlashOverlay ??= chrome.AddComponent(new SpringFlashOverlay());
            springFlashOverlay.Show(area, springTracker.IsFlashLit);
            Engine.WindowManager.RequestSmooth(0.12);
        }
    }

    /// <summary>Zero-allocation overlay painting the double-pulse confirmation flash during spring-loading.</summary>
    private sealed class SpringFlashOverlay : UIComponent
    {
        private UIRect highlightArea;
        private bool lit;

        public SpringFlashOverlay()
        {
            Fill = UIFill.Both;
            Visible = false;
            ZOffset = 50;
        }

        public void Show(UIRect area, bool isLit)
        {
            highlightArea = area;
            lit = isLit;
            Visible = true;
        }

        public void Hide()
        {
            Visible = false;
            lit = false;
            highlightArea = default;
        }

        protected override Vector2 Measure(UISkin skin) => Size;

        protected override void Paint(UIDrawList list)
        {
            if (!Visible || !lit || highlightArea.IsEmpty)
                return;

            UISkin skin = list.Skin;
            Vector4 accent = skin.AccentColor;
            float radius = MathF.Min(skin.CornerRadius, MathF.Min(highlightArea.Width, highlightArea.Height) * 0.5f);
            list.RoundRect(highlightArea, radius, accent with { W = accent.W * 0.24f });
            list.RoundOutline(highlightArea, radius, 1.5f, accent with { W = accent.W * 0.85f });
        }
    }
}
