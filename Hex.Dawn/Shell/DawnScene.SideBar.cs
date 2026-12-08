using System.Numerics;

using Hex.Core.Modules;

using Horizon.Engine;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

/// <summary>Which view the side bar shows, picked on the activity bar.</summary>
internal enum HexSide
{
    // The folders of the workspace, or the folder files are opened from without one
    Explorer,

    // Finding in every file, its boxes over what it (or every use of a name) came to
    Search,

    // What a file of code declares, and the keys of its objects
    Outline,

    // The designer's toolbox, the components of the layout and its layers
    Design,

    // Debugging, the stack where it stopped, the variables and the breakpoints
    Debug,

    // The tests of the workspace, Visual Studio's Test Explorer (HexTestExplorer)
    Tests,

    // Git, what's changed in the repositories of the workspace, staged or not, and committing it
    SourceControl,

    // Agents run from Hex and talked to like a chat (DawnScene.AgentsPanel)
    Agents
}

// The activity bar down the left and the side bar next to it, VS Code's. A file of code has the explorer, search and
// its outline, the designer of a layout has its toolbox, components and layers instead of the outline, and the explorer
// and search as well. The explorer, search, debugging and source control stay put going from one to the other, and the
// outline and the toolbox swap for each other.
internal sealed partial class DawnScene
{
    private HexSide codeSide = HexSide.Explorer, designSide = HexSide.Design;

    // What the side bar was last set up for, so it is only done again when that changes
    private (HexSide Side, bool Tools)? sideShown;

    // Zero-footprint matched-geometry active dock pill tracking the selected act_* button vertically.
    private ActivityDockPill? activityDockPill;

    /// <summary>The matched-geometry active pill painter attached alongside the activity dock.</summary>
    internal ActivityDockPill? DockPill => activityDockPill;

    /// <summary>The view the side bar shows, for what is on screen.</summary>
    private HexSide Side
    {
        get => LayoutTools ? designSide : codeSide;
        set
        {
            // There's no Agents view with Agentic or No AI off, a side bar left on it (or asked for it) is on the explorer instead
            if (value == HexSide.Agents && !HexModules.IsEnabled(HexModuleId.Agentic))
                value = HexSide.Explorer;
            if (value == HexSide.Design && !HexModules.IsEnabled(HexModuleId.Designer))
                value = HexSide.Outline;

            // The outline and the toolbox belong to their kind of file, the rest are the same whatever's open. Source
            // Control turned into the outline the moment a code tab was clicked after a layout's, and back again
            if (value is HexSide.Outline or HexSide.Design)
            {
                if (LayoutTools) designSide = value;
                else codeSide = value;
            }
            else
            {
                codeSide = designSide = value;
            }

            treeDirty = true;
        }
    }

    /// <summary>The view of the side bar that is what is on screen unless asked otherwise, the components or the outline.</summary>
    private HexSide HomeSide => LayoutTools ? HexSide.Design : HexSide.Outline;

    /// <summary>
    /// Whether the side bar is showing files. Setting it true is the explorer for code from now on (a folder was
    /// opened), the designer keeps its toolbox unless somebody asks for the explorer there. Setting it false goes back
    /// to the components or the outline.
    /// </summary>
    private bool browsing
    {
        get => Side == HexSide.Explorer;
        set
        {
            if (value)
                codeSide = HexSide.Explorer;
            else
                Side = HomeSide;

            treeDirty = true;
        }
    }

    private void WireActivityBar()
    {
        void BindActivity(string name, Action action, bool opensSidebar = true)
        {
            Button button = layout.Get<Button>(name);
            if (opensSidebar)
                sidebarActivityButtons.Add(button);
            button.OnPressed = () =>
            {
                PulseDockButton(button);
                action();
            };
        }

        BindActivity("act_explorer", () => ShowSide(HexSide.Explorer));
        BindActivity("act_search", () => ShowSide(HexSide.Search));
        BindActivity("act_outline", () => ShowSide(HexSide.Outline));
        BindActivity("act_design", () => ShowSide(HexSide.Design));
        BindActivity("act_debug", () => ShowSide(HexSide.Debug));
        BindActivity("act_tests", ToggleTestExplorer);
        BindActivity("act_git", () => ShowSide(HexSide.SourceControl));
        BindActivity("act_agents", () => ShowSide(HexSide.Agents));

        // No robot on the activity bar with Agentic or No AI off, there's no Agents view for it to bring up
        layout.Get<Button>("act_agents").Visible = HexModules.IsEnabled(HexModuleId.Agentic);
        BindActivity("act_settings", OpenSettings, opensSidebar: false);
        BindActivity("act_extensions", ShowExtensions, opensSidebar: false);

        // VS Code's keys for its Extensions view, which is the settings' Extensions here
        commands.Add("View/sides", Said("activity.extensions_command"), ShowExtensions, "Ctrl+Shift+X", "extensions", UIKeyUse.BoundWhileTyping);

        // The Language Servers window, at its Overview, and the workspace set up from it in one go
        commands.Add("View/sides", Said("server_window.command"), () => OpenLanguageServers(), icon: "server-process");
        commands.Add("View/sides", Said("server_window.command_set_up"), () =>
        {
            OpenLanguageServers();
            languages.SetupEverything(languages.WorkspaceEntries());
        }, icon: "play");
        languages.OpenSetup = language => OpenLanguageServers(language);

        // Tab from a button of the activity bar goes on to the side it shows, the next stop after the bar, VS Code's order
        foreach (string act in (string[])["act_explorer", "act_search", "act_outline", "act_design", "act_debug", "act_tests", "act_git", "act_agents", "act_settings", "act_extensions"])
            layout.Get<Button>(act).TabTo = by => by > 0 && left.Shown && sideTree.Visible ? sideTree : null;

        activityDockPill ??= new ActivityDockPill(activity, sidebarActivityButtons);
        activityDockPill.EnsureAttached();
    }

    // The activity button toggles; the Test menu's Show command always reveals the view.
    // Keep this path identical in self-tests so repeated clicks exercise the real behavior.
    private void ToggleTestExplorer()
    {
        if (Side == HexSide.Tests && left.Shown && !extensionsUp)
            ToggleSideBar();
        else
        {
            extensionsUp = false;
            sideShown = null;
            testExplorer.Show();
        }
    }

    // Whether the settings are up on Extensions because the activity bar's button asked for them, which is lit while they are
    private bool extensionsUp;

    /// <summary>The extensions, the Extensions window, the button lit for as long as that's up.</summary>
    private void ShowExtensions()
    {
        OpenExtensionsWindow();
        extensionsUp = extensionsWindow is not null;
        sideShown = null;
        ApplySide();
    }

    /// <summary>Every tick, the Extensions window kept up to date, and the button let go of once the window has closed.</summary>
    private void FollowExtensions()
    {
        FollowExtensionsWindow();
        FollowLanguageServersWindow();
        if (!extensionsUp || extensionsWindow is not null)
            return;

        extensionsUp = false;
        sideShown = null;
        ApplySide();
    }

    /// <summary>Shows a view of the side bar, bringing the side bar back if it was put away. The view that is showing again puts it away, the way VS Code does.</summary>
    private void ShowSide(HexSide side)
    {
        if (side == HexSide.Outline && LayoutTools) side = HexSide.Design;
        if (side == HexSide.Design && !LayoutTools) side = HexSide.Outline;

        // A view of the side asked for takes the light back from Extensions, whose window can stay up, and the view that
        // was under it is lit again rather than put away
        bool fromExtensions = extensionsUp;
        if (fromExtensions)
        {
            extensionsUp = false;
            sideShown = null;
            treeDirty = true;
        }

        if (Side == side && left.Shown && !options.SelfTest && !fromExtensions)
        {
            ToggleSideBar();
            return;
        }

        ShowLeftPanel(true);
        Side = side;
        FocusSideList();
        SaveDawnDockLayout();
    }

    /// <summary>
    /// Helper method to give the keyboard to the list of a side that was just shown, the explorer, Source Control or
    /// what a search found, so Up, Down and Enter go down it at once the way VS Code focuses the view. Ctrl+Shift+G left
    /// the keyboard in the code and a change could only be opened with a click. The list is made there and then rather
    /// than at the end of the update, it has to be on screen to be given the keyboard.
    /// </summary>
    private void FocusSideList()
    {
        // The designer's own rows aren't the tree, the keyboard stays where it was for them. The outline and Debug are the
        // tree as well, a click on their icon left the keyboard on nothing
        if (Side == HexSide.Design)
            return;

        // The agents' box has the keys, there's no list to go down
        if (Side == HexSide.Agents)
        {
            WarmMarkdownGrammarOnce();
            RebuildTree();
            treeDirty = false;
            agentsInput?.Focus();
            return;
        }

        RebuildTree();
        treeDirty = false;
        if (!sideTree.Visible)
            return;

        // Search gives its box the keys, the way VS Code's view does, Down from there isn't how a search starts
        if (Side == HexSide.Search && searchView is { Visible: true })
        {
            FocusSearchBox();
            return;
        }

        // With nothing picked yet the first open row with rows under it is, Changes, a workspace folder or a file found
        // in, so the first Down lands on the first thing in it. Down from nothing picked was Source Control's Commit all,
        // and Enter after it committed every change
        sideTree.Selected ??= sideTree.Items.Find(item => item.HasChildren && item.Expanded);
        sideTree.Focus();
    }

    /// <summary>The activity bar's button of a view of the side bar, where Shift+Tab from the side goes back to.</summary>
    private Button? ActivityButton(HexSide side) => layout.Get<Button>(side switch
    {
        HexSide.Explorer => "act_explorer",
        HexSide.Search => "act_search",
        HexSide.Design => "act_design",
        HexSide.Debug => "act_debug",
        HexSide.Tests => "act_tests",
        HexSide.SourceControl => "act_git",
        HexSide.Agents => "act_agents",
        _ => "act_outline"
    }) is { Visible: true } button ? button : null;

    private void ToggleSideBar()
    {
        ShowLeftPanel(!left.Shown);
        settings.SideBarHidden = !left.Shown;
        settings.Save();
        SaveDawnDockLayout();
    }

    /// <summary>
    /// Helper method to put on screen what the side bar's view wants, the parts only the designer has and the
    /// activity bar's buttons lit for it. Whenever the view changes, or the document goes between designer and code.
    /// </summary>
    private void ApplySide()
    {
        HexSide side = Side;
        bool tools = LayoutTools;
        if (sideShown == (side, tools))
            return;

        // A view picked over another settles in, the first one the side bar is set up with is simply there
        bool switched = sideShown is { } before && before.Side != side;
        sideShown = (side, tools);
        bool design = tools && side == HexSide.Design;

        foreach (string part in LayoutOnlyParts)
            layout.Get<UIComponent>(part).Visible = design;

        // One button lit at a time, Extensions while its window is up from it and the side's own otherwise
        bool sides = !extensionsUp;
        layout.Get<Button>("act_explorer").Selected = sides && side == HexSide.Explorer;
        layout.Get<Button>("act_search").Selected = sides && side == HexSide.Search;
        layout.Get<Button>("act_outline").Selected = sides && side == HexSide.Outline;
        layout.Get<Button>("act_design").Selected = sides && side == HexSide.Design;
        layout.Get<Button>("act_debug").Selected = sides && side == HexSide.Debug;
        layout.Get<Button>("act_tests").Selected = sides && side == HexSide.Tests;
        layout.Get<Button>("act_git").Selected = sides && side == HexSide.SourceControl;
        layout.Get<Button>("act_agents").Selected = sides && side == HexSide.Agents;
        layout.Get<Button>("act_extensions").Selected = extensionsUp;
        layout.Get<Button>("act_outline").Visible = !tools;
        layout.Get<Button>("act_design").Visible = tools;
        if (refreshButton is not null)
            refreshButton.Visible = side == HexSide.Explorer;
        treeScroll.Offset = 0;
        if (switched && left.Shown && !left.Sliding && !leftLandingPending)
        {
            ArriveSide();
            PlayPanelFeedback();
        }
    }
}

/// <summary>
/// Zero-footprint matched-geometry active pill painter for the vertical Activity Dock (matching
/// <c>HexModeSwitch.ModeSwitchPill</c>). Inserted safely beside <c>activity</c> in its zero-spacing parent so
/// <c>activity.Children</c> and <c>FitActivityGap</c> stay untouched, snaps on initial layout so it never flies in
/// from zero, drops into newly selected <c>act_*</c> tabs via a crisp short-approach haptic spring, paints a
/// crystal-clear hollow rim without a milky veil over icon glyphs, and composes cleanly with press detent pulses.
/// </summary>
internal sealed class ActivityDockPill(StackPanel activity, IReadOnlySet<Button>? sidebarButtons = null) : UIComponent
{
    private const float INDICATOR_WIDTH = 3.0f;
    private const float HAPTIC_DROP_APPROACH = 8.0f;
    private const float PILL_SPRING_RESPONSE = 0.14f;
    private const float PILL_SPRING_DAMPING = 0.84f;

    private readonly StackPanel activity = activity;
    private UISpring pillY;
    private UISpring pillHeight;
    private Button? lastActiveButton;
    private bool pillInitialized;
    private bool useGlassPill;

    /// <summary>Whether glass rim/tint styling is enabled for the pill.</summary>
    public bool UseGlassPill
    {
        get => useGlassPill;
        set => useGlassPill = value;
    }

    /// <summary>Whether the pill has completed its initial snap to the first laid-out active button.</summary>
    internal bool IsInitialized => pillInitialized;

    /// <summary>Current vertical offset relative to <c>activity.Bounds.Min.Y</c>.</summary>
    internal float CurrentY => pillY.Value;

    /// <summary>Current pill height in UI units.</summary>
    internal float CurrentHeight => pillHeight.Value;

    /// <summary>Target vertical offset relative to <c>activity.Bounds.Min.Y</c>.</summary>
    internal float TargetY => pillY.Target;

    /// <summary>Whether both vertical position and height springs are settled.</summary>
    internal bool IsSettled => pillInitialized && pillY.IsSettled && pillHeight.IsSettled;

    protected override bool HitTestVisible => false;

    protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

    /// <summary>Inserts this zero-footprint painter immediately after <c>activity</c> in its parent container.</summary>
    public void EnsureAttached()
    {
        if (Parent is not null || activity.Parent is not { } host)
            return;

        Anchor = activity.Anchor;
        Pivot = activity.Pivot;
        Size = Vector2.Zero;

        IReadOnlyList<UIComponent> siblings = host.Children;
        int index = -1;
        for (int i = 0; i < siblings.Count; i++)
        {
            if (ReferenceEquals(siblings[i], activity))
            {
                index = i;
                break;
            }
        }

        if (index >= 0)
            host.Insert(index + 1, this);
        else
            host.Add(this);
    }

    private Button? ActiveActivityButton()
    {
        IReadOnlyList<UIComponent> children = activity.Children;
        for (int i = 0; i < children.Count; i++)
        {
            if (children[i] is Button { Visible: true, Selected: true } button)
                return button;
        }
        return null;
    }

    /// <summary>Advances the matched-geometry pill springs by <paramref name="dt"/> seconds. Returns true while moving.</summary>
    internal bool StepPill(float dt, float speedScale)
    {
        Button? active = ActiveActivityButton();
        if (active is null || active.Bounds.IsEmpty || activity.Bounds.IsEmpty)
            return false;

        float targetY = active.Bounds.Min.Y - activity.Bounds.Min.Y;
        float targetHeight = active.Bounds.Height;
        bool animate = speedScale > 0.0f && UIDrawList.Motion;

        if (!pillInitialized || !animate)
        {
            pillY.Snap(targetY);
            pillHeight.Snap(targetHeight);
            lastActiveButton = active;
            pillInitialized = true;
            return false;
        }

        if (!ReferenceEquals(active, lastActiveButton))
        {
            lastActiveButton = active;
            float distance = MathF.Abs(targetY - pillY.Value);
            float jumpThreshold = MathF.Max(1.0f, pillHeight.Value) * 1.25f;
            if (distance > jumpThreshold)
            {
                float approachSign = MathF.Sign(pillY.Value - targetY);
                pillY.Snap(targetY + approachSign * HAPTIC_DROP_APPROACH);
            }
            if (sidebarButtons?.Contains(active) != true)
                DawnScene.PlayPanelFeedback();
        }

        pillY.SetTarget(targetY);
        pillHeight.SetTarget(targetHeight);

        bool movingY = pillY.Step(dt, response: PILL_SPRING_RESPONSE, dampingRatio: PILL_SPRING_DAMPING, speedScale: speedScale);
        bool movingH = pillHeight.Step(dt, response: PILL_SPRING_RESPONSE, dampingRatio: PILL_SPRING_DAMPING, speedScale: speedScale);
        return movingY || movingH;
    }

    protected override void Update(float dt)
    {
        base.Update(dt);

        if (StepPill(dt, MotionSpeed))
            GameEngine.Instance?.WindowManager?.RequestSmooth();
    }

    protected override void Paint(UIDrawList list)
    {
        if (!activity.Visible || activity.Bounds.IsEmpty || !pillInitialized || pillHeight.Value <= 1.0f)
            return;

        Button? active = ActiveActivityButton();
        if (active is null || active.Bounds.IsEmpty)
            return;

        UISkin skin = list.Skin;
        bool square = skin.CornerRadius <= 0.0f;

        float baseMinX = active.Bounds.Min.X;
        float baseMaxX = active.Bounds.Max.X;
        float baseMinY = activity.Bounds.Min.Y + pillY.Value;
        float baseMaxY = baseMinY + pillHeight.Value;

        // Compose cleanly with active button VisualOffset and VisualScale (e.g., press detent pulse),
        // weighted by arrival proximity so switching buttons settles crisply into the active button.
        float distanceY = MathF.Abs(baseMinY - active.Bounds.Min.Y);
        float composeWeight = Math.Clamp(1.0f - distanceY / MathF.Max(1.0f, pillHeight.Value * 1.5f), 0.0f, 1.0f);
        Vector2 offset = active.VisualOffset * composeWeight;
        Vector2 scale = Vector2.Lerp(Vector2.One, active.VisualScale, composeWeight);

        var baseRect = new UIRect(new Vector2(baseMinX, baseMinY), new Vector2(baseMaxX, baseMaxY));
        Vector2 scaledSize = baseRect.Size * scale;
        UIRect pill = UIRect.FromCenter(baseRect.Center + offset, scaledSize);

        // Match the button's skin.CornerRadius and paint a crisp hollow rim without a milky veil over the icon glyph.
        float radius = square ? 0.0f : MathF.Min(pill.Height * 0.5f, skin.CornerRadius);
        if (useGlassPill && !square)
        {
            Vector4 rim = Vector4.Lerp(skin.AccentColor, Vector4.One, skin.Palette.IsDark ? 0.35f : 0.15f)
                with { W = skin.Palette.IsDark ? 0.58f : 0.68f };
            list.RoundOutline(pill, radius, 1.5f, rim);
        }
        else
        {
            list.RoundOutline(pill, radius, 1.25f, skin.AccentColor with { W = 0.55f });
        }

        // Crisp left vertical accent indicator settling with the pill.
        float barHeight = MathF.Max(8.0f, pill.Height * 0.56f);
        float barX = pill.Min.X;
        var bar = new UIRect(
            new Vector2(barX, pill.Center.Y - barHeight * 0.5f),
            new Vector2(barX + INDICATOR_WIDTH, pill.Center.Y + barHeight * 0.5f));
        float barRadius = square ? 0.0f : INDICATOR_WIDTH * 0.5f;
        list.RoundRect(bar, barRadius, skin.AccentColor with { W = 0.95f });
    }
}
