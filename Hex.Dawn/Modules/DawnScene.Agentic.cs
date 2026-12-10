using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Git;
using Hex.Core.Modules;
using Hex.Shell;

using Horizon.Engine;
using Horizon.Graphics;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

internal sealed partial class DawnScene : IAgenticHost, IAgents
{
    private IAgenticModuleService? agentic;
    private IAgenticTestSurface? agenticTests => agentic?.Tests;

    internal static bool AgenticEnabled => HexModules.IsEnabled(HexModuleId.Agentic);
    private UISkin? Skin => compositor.Skin;
    internal static int? CallerOf(JsonObject args) => args.Integer(HexMcpCaller.CALLER);

    private IAgenticModuleService EnsureAgenticService() =>
        agentic ??= DawnModuleRegistry.CreateAgentic(this)
            ?? throw new InvalidOperationException("Hex.Module.Agentic is not registered.");

    private void InitAgentic()
    {
        if (!AgenticEnabled)
            return;

        HexModules.RegisterHost(HexModuleId.Agentic, () => new DawnLazyModuleHost(
            HexModuleId.Agentic,
            onActivate: () => agentic ??= DawnModuleRegistry.CreateAgentic(this)));
    }

    private IAgenticModuleService? EnsureAgentic()
    {
        if (!AgenticEnabled)
            return null;
        if (agentic is null)
            HexModules.ActivateHost(HexModuleId.Agentic);
        return agentic;
    }

    // ---- IAgents (exposed through DawnContext.Agents) ----

    private Action? agentsChanged;

    IReadOnlyList<HexAgentSession> IAgents.Sessions => agentic?.Sessions ?? [];

    event Action IAgents.Changed
    {
        add => agentsChanged += value;
        remove => agentsChanged -= value;
    }

    void IAgents.Show(int session) => agentic?.OpenSession(session);

    // ---- IAgenticHost properties ----

    DawnContext IAgenticHost.Context => Context;
    GameEngine IAgenticHost.Engine => Engine;
    UICompositor IAgenticHost.Stage => stage;
    StatusBar IAgenticHost.StatusBar => statusBar;
    HexFrame IAgenticHost.Frame => frame;
    UIGlass? IAgenticHost.AcrylicPopup => frame.AcrylicPopup;
    UISkin? IAgenticHost.Skin => Skin;
    bool IAgenticHost.Glassy => Glassy;
    bool IAgenticHost.AgenticEnabled => AgenticEnabled;
    HexFace IAgenticHost.Face => Face;
    HexSide IAgenticHost.Side { get => Side; set => Side = value; }
    bool IAgenticHost.BodyVisible => body.Visible;
    bool IAgenticHost.TabsDirty
    {
        get => tabsDirty;
        set => tabsDirty = value;
    }
    bool IAgenticHost.TreeDirty { get => treeDirty; set => treeDirty = value; }
    Label IAgenticHost.TreeTitle => treeTitle;
    MenuBar IAgenticHost.Menu => menu;
    bool IAgenticHost.Split => Split;
    bool IAgenticHost.LayoutTools => LayoutTools;
    HexDocument IAgenticHost.CurrentDocument => document;
    List<HexDocument> IAgenticHost.Documents => documents;
    CodeEditor IAgenticHost.CodeEditor => code;
    HexLanguages IAgenticHost.Languages => languages;
    HexExtensions IAgenticHost.Extensions => extensions;
    HexCodeIndex IAgenticHost.Harness => Harness;
    HexExplorer IAgenticHost.Explorer => explorer;
    HexGit IAgenticHost.Git => git;
    HexRunning IAgenticHost.Running => running;
    HexTasks IAgenticHost.Tasks => tasks;
    HexDebugging IAgenticHost.Debugger => debugger;
    string IAgenticHost.BrowseDirectory => browseDirectory;
    string IAgenticHost.TestFolder => testFolder;
    List<float>? IAgenticHost.PerfFrames { get => perfFrames; set => perfFrames = value; }
    int IAgenticHost.AgentKeysPressing => agentKeysPressing;
    bool IAgenticHost.AnySideResizing => SideIsResizing(leftGrips) || SideIsResizing(rightGrips);
    bool IAgenticHost.SavingQuietly { get => savingQuietly; set => savingQuietly = value; }
    Vector4 IAgenticHost.ErrorColor => ErrorColor;
    Vector4 IAgenticHost.DimColor => DimColor;
    UIDialogHost IAgenticHost.DialogHost => DialogHost;
    bool IAgenticHost.McpHostRunning => mcpHost is not null;
    Panel? IAgenticHost.LinkBanner => LinkBanner;
    SettingsPage? IAgenticHost.ActiveSettingsPage => SettingsPage;
    Panel? IAgenticHost.WelcomePanel => welcome;
    bool IAgenticHost.WelcomeWanted { get => welcomeWanted; set => welcomeWanted = value; }
    IReadOnlyList<WelcomeSizing> IAgenticHost.WelcomeSizes => welcomeSizes;
    Panel? IAgenticHost.PlainPage => plainPage;
    (HexSplitter? Left, HexSplitter? Right) IAgenticHost.Splitters => Splitters;
    UIDialog? IAgenticHost.TextDialog => textDialog;
    Notifications IAgenticHost.Toasts => toasts;
    HexTicks IAgenticHost.WorkTicks => workTicks;
    HexTicks IAgenticHost.LateTicks => lateTicks;
    HexTicks IAgenticHost.PanelTicks => panelTicks;
    long[] IAgenticHost.WeighedStretches => weighedStretches;
    int IAgenticHost.HorizonAgentsWorking => horizonAgentsWorking;
    long IAgenticHost.HorizonAgentFailedUntil { get => horizonAgentFailedUntil; set => horizonAgentFailedUntil = value; }
    HexHorizon? IAgenticHost.HorizonLine => HorizonLine;
    float IAgenticHost.UsualLeft => usualLeft;
    HexAgentPointer IAgenticHost.AgentPointer => agentPointer;
    HexMcpTools IAgenticHost.McpTools => McpTools;
    Func<UIModule, UIRect, Vector4>? IAgenticHost.McpHighlight => (module, bounds) => McpBox(module, bounds);

    StackPanel IAgenticHost.Root => root;
    Panel IAgenticHost.Top => top;
    Panel IAgenticHost.Left => left;
    TabPanel IAgenticHost.Bottom => bottom;
    Panel IAgenticHost.Body => body;
    UIComponent? IAgenticHost.ModeToggle => modeToggle;
    TreeView IAgenticHost.SideTree => sideTree;
    ScrollPanel IAgenticHost.TreeScroll => treeScroll;

    bool IAgenticHost.MarkdownShown => MarkdownShown;
    void IAgenticHost.WarmMarkdownGrammarOnce() => WarmMarkdownGrammarOnce();
    void IAgenticHost.WriteMarkdown(StackPanel into, string markdown, string language, List<NotebookPicture>? pictures, JsonObject? attachments, bool tools, bool append)
        => WriteMarkdown(into, markdown, language, pictures, attachments, tools, append);
    void IAgenticHost.FitWritten(StackPanel written, float width, float zoom, bool keepWidth)
        => FitWritten(written, width, zoom, keepWidth);
    NotebookPicture? IAgenticHost.RenderedPicture(JsonNode data, Func<float, GraphicPixels> render, List<NotebookPicture> pictures, bool zoomed, string? fallback, bool mathInk, bool keepDense, bool deferUntilVisible)
        => RenderedPicture(data, render, pictures, zoomed, fallback, mathInk, keepDense, deferUntilVisible);
    void IAgenticHost.SetPictureDensity(NotebookPicture picture, JsonNode data, Func<float, GraphicPixels> render, float density)
        => SetPictureDensity(picture, data, render, density);
    void IAgenticHost.FreeOutputPicture(Texture picture) => FreeOutputPicture(picture);
    void IAgenticHost.ReleaseNotebookPictures(List<NotebookPicture> pictures) => ReleaseNotebookPictures(pictures);
    float IAgenticHost.PictureDensity(bool zoomed) => PictureDensity(zoomed);
    bool IAgenticHost.IsAgentPictureUsedExternally(Texture texture) => false;

    void IAgenticHost.ShowFace(HexFace face) => ShowFace(face);
    void IAgenticHost.SwitchFace(HexFace face) => SwitchFace(face);
    void IAgenticHost.UseFaceTheme() => UseFaceTheme();
    void IAgenticHost.ShowSide(HexSide side) => ShowSide(side);
    void IAgenticHost.ApplyView() => ApplyView();
    void IAgenticHost.Save() => Save();
    void IAgenticHost.CloseNow() => CloseNow();
    bool IAgenticHost.Open(string path) => Open(path);
    void IAgenticHost.OpenAt(string path, int line, int column) => OpenAt(path, line, column);
    void IAgenticHost.Undo() => Undo();
    void IAgenticHost.ShowSettings(string? page) => OpenSettings(page);
    void IAgenticHost.ShowDocument(HexDocument doc) => Show(doc);
    void IAgenticHost.PickLook(HexLook look) => PickLook(look);
    string IAgenticHost.Relative(string path) => Relative(path);
    string IAgenticHost.McpPath(string path) => McpPath(path);
    void IAgenticHost.QueueMcp(HexMcpCall call) => QueueMcp(call);
    bool IAgenticHost.McpWanted => McpWanted;
    bool IAgenticHost.StartMcp() => StartMcp();
    void IAgenticHost.PostLink(Action action) => PostLink(action);
    void IAgenticHost.AskText(string title, string message, string start, string go, Action<string> answered, (int From, int To)? selected)
        => AskText(title, message, start, go, answered, selected: selected);
    void IAgenticHost.Ask(Task<string?> asked, Action<string> picked) => Ask(asked, picked);
    void IAgenticHost.InvokeFitProbe() => fitProbe?.Invoke();
    void IAgenticHost.SaveSettings() => SaveSettings();
    void IAgenticHost.DressChrome() => DressChrome();
    void IAgenticHost.WarmFaces() => WarmFaces();
    void IAgenticHost.RevealSetting(string key) => settingsView?.Reveal(key);
    void IAgenticHost.CloseDocument(HexDocument doc) => CloseDocument(doc);
    void IAgenticHost.OpenDiff(string path, string kind, string title, GitDiffText diff, int line) => OpenDiff(path, kind, title, diff, line);
    void IAgenticHost.RevealInExplorer(string path) => RevealInExplorer(path);
    void IAgenticHost.DeclareTicks() => DeclareTicks();
    void IAgenticHost.ShowLeftPanel(bool show) => ShowLeftPanel(show);
    void IAgenticHost.RebuildTree() => RebuildTree();
    void IAgenticHost.ReleaseTextureLater(Texture texture)
    {
        lock (picturesToFree)
            picturesToFree.Add((texture, FREE_AFTER_FRAMES));
        Engine.WindowManager.RequestExclusive();
    }
    void IAgenticHost.OpenInBrowser(string url) => OpenInBrowser(url);
    void IAgenticHost.PrepareEditor(HexDocument doc) => PrepareEditor(doc);
    void IAgenticHost.SetCode(HexDocument into, string text, bool fresh) => SetCode(into, text, fresh);
    void IAgenticHost.ApplyPanelSizes(bool instantly) => ApplyPanelSizes(instantly);
    void IAgenticHost.CloseAll(HexDocument? except, bool onlySaved, bool keepPinned) => CloseAll(except, onlySaved, keepPinned);
    void IAgenticHost.CloseSettings() => CloseSettings();
    HexDocument? IAgenticHost.OpenDocument(string path) => OpenDocument(path);
    HexDocument IAgenticHost.NewDocument() => NewDocument();
    void IAgenticHost.PressKeys(HexPointerScript test, string keys) => PressKeys(test, keys);
    McpServer IAgenticHost.MakeMcpServer(string? tag) => MakeMcpServer(tag);
    void IAgenticHost.StopMcp() => StopMcp();
    void IAgenticHost.SetInterfaceSize(float size, bool remember) => SetInterfaceSize(size, remember);
    void IAgenticHost.UseEditorSkin(string name, string? theme, bool save, bool followSystem) => UseEditorSkin(name, theme, save, followSystem);
    void IAgenticHost.Shot(string name) => Shot(name);
    void IAgenticHost.SemanticShot(HexPointerScript test, string name) => SemanticShot(test, name);
    void IAgenticHost.NotifyAgentsChanged() => agentsChanged?.Invoke();
    void IAgenticHost.CountHorizonAgents() => CountHorizonAgents();
    string? IAgenticHost.GitRepositoryBaseline(string path) => git.RepositoryFor(path) is { } repo ? repo.AtCommit(path, "HEAD") : null;
    float IAgenticHost.MotionFor(float seconds) => MotionFor(seconds);
    string? IAgenticHost.NoonThemeOf(UISkinChoice? skin, string theme) => NoonThemeOf(skin, theme);
    string IAgenticHost.OneLine(string text, int most) => OneLine(text, most);
    string IAgenticHost.FitText(string text, float scale, float width, bool bold) => FitText(text, scale, width, bold);
    HexAgentChat? IAgenticHost.CreateMirrorStandIn(int id, string agent) => null;
    bool IAgenticHost.StartLocalMcpServer() => StartMcp();
    bool IAgenticHost.LinkPreparePrivateAgent(HexAgentChat chat, string? folder, string family, string[] repositories, Guid? inherited, Action launch)
        => ResolveLinkPreparePrivateAgent(linkModule, chat, folder, family, repositories, inherited, launch);

    internal static bool ResolveLinkPreparePrivateAgent(ILinkModuleService? linkModule, HexAgentChat chat, string? folder, string family, string[] repositories, Guid? inherited, Action launch)
    {
        if (linkModule is not null)
        {
            linkModule.LinkPrepareAgent(chat, new HexLinkPrivateAgentStart(folder, inherited, family, repositories), launch);
            return true;
        }
        launch();
        return true;
    }

    // ---- Link host forwarding ----

    bool IAgenticHost.LinkOn => LinkOn;
    int IAgenticHost.LinkVersion => LinkVersion;
    string IAgenticHost.LinkData => linkData;
    string IAgenticHost.LinkNameWanted => LinkNameWanted;
    HexLinkDevice? IAgenticHost.LinkDevice => LinkDevice;
    HexLinkRemoteCard? IAgenticHost.LinkRemoteOf(HexAgentChat? chat) => linkModule?.LinkRemoteOf(chat);
    bool IAgenticHost.LinkBadgesShown => LinkBadgesShown;
    bool IAgenticHost.LinkFleetShown => LinkFleetShown;
    long IAgenticHost.LinkFleetKey() => linkModule?.LinkFleetKey() ?? 0;
    long IAgenticHost.LinkRunsOnKey() => linkModule?.LinkRunsOnKey() ?? 0;
    float IAgenticHost.LinkBannerTall => LinkBannerTall;
    bool IAgenticHost.LinkChatOnline(string deviceId) => linkModule?.LinkChatOnline(deviceId) ?? false;
    string IAgenticHost.LinkChatOfflineReason(string deviceName) => linkModule?.LinkChatOfflineReason(deviceName) ?? string.Empty;
    bool IAgenticHost.LinkMaySteer(HexAgentChat? chat) => ResolveLinkMaySteer(linkModule, chat);
    internal static bool ResolveLinkMaySteer(ILinkModuleService? linkModule, HexAgentChat? chat) => linkModule?.LinkMaySteer(chat) ?? true;
    bool? IAgenticHost.LinkCanCompose() => linkModule?.LinkCanCompose();
    bool IAgenticHost.LinkSendFromBox(string asked) => linkModule?.LinkSendFromBox(asked) ?? false;
    bool IAgenticHost.LinkStopRemote(HexAgentChat? chat) => linkModule?.LinkStopRemote(chat) ?? false;
    void IAgenticHost.LinkRemoteTick() => linkModule?.LinkRemoteTick();
    void IAgenticHost.DrawLinkBanner() => linkModule?.DrawLinkBanner();
    void IAgenticHost.LinkSayGrantsMoved() => linkModule?.LinkSayGrantsMoved();
    bool IAgenticHost.DrawLinkRunsOn() => linkModule?.DrawLinkRunsOn() ?? false;
    float IAgenticHost.LinkFleetSections(StackPanel rows, List<Action<float>> refreshes, float inset)
        => linkModule?.LinkFleetSections(rows, refreshes, inset) ?? 0.0f;
    float IAgenticHost.LinkCardBadge(UIComponent root, HexLinkRemoteCard? remote, float y, out Badge? badge)
    {
        if (linkModule is not null)
            return linkModule.LinkCardBadge(root, remote, y, out badge);
        badge = null;
        return 0.0f;
    }
    string IAgenticHost.LinkStarterOf(HexLinkRemoteCard remote, string system, string startedHere)
        => linkModule?.LinkStarterOf(remote, system, startedHere) ?? startedHere;
    string IAgenticHost.LinkStarterTip(HexLinkRemoteCard remote, HexAgentChat chat)
        => linkModule?.LinkStarterTip(remote, chat) ?? string.Empty;
    void IAgenticHost.OpenRemoteChat(HexLinkRemoteCard remote)
        => linkModule?.OpenRemoteChat(remote);
    Menu IAgenticHost.LinkRemoteMenu(HexLinkRemoteCard remote)
        => linkModule?.LinkRemoteMenu(remote) ?? new Menu(string.Empty);
    bool IAgenticHost.LinkStartedHereContains(string deviceId, int chatId) => linkModule?.LinkStartedHereContains(deviceId, chatId) ?? false;
    bool IAgenticHost.HasLinkRunsOnPeer => linkModule?.HasLinkRunsOnPeer ?? false;
    IReadOnlyList<HexLinkDevice> IAgenticHost.LinkRunsOnDevices() => linkModule?.LinkRunsOnDevices() ?? [];
    string IAgenticHost.LinkNameOf(string id, string fallback) => linkModule?.LinkNameOf(id, fallback) ?? fallback;
    string? IAgenticHost.LinkAgentFolder(HexAgentChat chat) => ResolveLinkAgentFolder(linkModule, chat, explorer.workspace.Folders);
    internal static string? ResolveLinkAgentFolder(ILinkModuleService? linkModule, HexAgentChat chat, IReadOnlyList<string> workspaceFolders) =>
        chat.LocalWorktreePath is { Length: > 0 } localWorktree && Directory.Exists(localWorktree)
            ? localWorktree
            : linkModule is not null
                ? linkModule.LinkAgentFolder(chat)
                : workspaceFolders.FirstOrDefault() ?? Directory.GetCurrentDirectory();
    string? IAgenticHost.LinkPrivateAgentRequest(JsonObject args, out string? folder, out Guid? inherited, out string family, out string[] repositories)
    {
        HexLinkPrivateAgentStart? prep = null;
        string? err = linkModule?.LinkPrivateAgentRequest(args, out prep);
        if (prep is not null)
        {
            folder = prep.Folder;
            inherited = prep.Inherited;
            family = prep.Family;
            repositories = prep.Repositories;
        }
        else
        {
            folder = null;
            inherited = null;
            family = string.Empty;
            repositories = [];
        }
        return err;
    }
    void IAgenticHost.LinkStopAgentPreparation(HexAgentChat chat) => linkModule?.LinkStopAgentPreparation(chat);
    void IAgenticHost.LinkHubMoved() => linkModule?.LinkHubMoved();
    IEnumerable<McpToolResult?> IAgenticHost.LinkClaimAgentMessage(JsonObject args) => linkModule?.LinkClaimAgentMessage(args) ?? [];
    IReadOnlyList<string> IAgenticHost.McpWorkspaceFolders() => McpFolders();
    Vector4? IAgenticHost.LinkBadgeColor(UIBadgeTone tone) => linkModule?.LinkBadgeColour(tone);
    HexLinkRemoteCard? IAgenticHost.LinkRemoteOpen
    {
        get => linkRemoteOpen;
        set => linkRemoteOpen = value;
    }
    void IAgenticHost.ShowLinkWindow() => linkModule?.ShowLinkWindow();
    void IAgenticHost.DressWindow(WindowPanel window) => DressWindow(window);
    void IAgenticHost.ShowSpellingMenu(CodeEditor editor, Vector2 point) => ShowSpellingMenu(editor, point);
    void IAgenticHost.RunNoonSideDragTest(HexPointerScript test) => TestNoonSideDrag(test);
    void IAgenticHost.LinkPickRunsOn(string? deviceId) => linkModule?.LinkPickRunsOn(deviceId);
    Vector4? IAgenticHost.LinkChatDimInk() => linkModule?.LinkChatDimInk();
    Vector4 IAgenticHost.LinkChatReadableInk(Vector4 ink, bool chip) => linkModule?.LinkChatReadableInk(ink, chip) ?? ink;
    float IAgenticHost.LinkChatChipWidth(Badge chip) => linkModule?.LinkChatChipWidth(chip) ?? 0.0f;
    Panel IAgenticHost.ListSectionHead(string key, string title, int count, string flagText, UIBadgeTone flagTone, bool open, Action<bool> toggle, Func<Menu>? menu, float inset)
        => linkModule is not null
            ? linkModule.ListSectionHead(key, title, count, flagText, flagTone, open, toggle, menu, inset)
            : LocalListSectionHead(key, title, count, flagText, flagTone, open, toggle, menu, inset);

    private Panel LocalListSectionHead(string key, string title, int count, string flagText, UIBadgeTone flagTone, bool open,
        Action<bool> toggle, Func<Menu>? menu, float inset) =>
        BuildLocalSectionHead(
            Said(key == "local/finished"
                ? open ? "agents_panel.finished_fold" : "agents_panel.finished_open"
                : open ? "link.chats_fold" : "link.chats_open"),
            title, count, flagText, flagTone, open, toggle,
            menu is null ? null : at => ContextMenu.Show(chrome, at, menu()),
            Skin, inset);

    internal static Panel BuildLocalSectionHead(string tooltip, string title, int count, string flagText, UIBadgeTone flagTone, bool open,
        Action<bool> toggle, Action<Vector2>? onContextMenu, UISkin? skin, float inset)
    {
        var row = new Panel { Fill = UIFill.Horizontal, Size = new Vector2(0, 24.0f), Color = Vector4.Zero };
        var head = row.Add(new Button
        {
            Style = "button_flat",
            Fill = UIFill.Both,
            Animated = false,
            Tooltip = tooltip,
            OnPressed = () => toggle(!open)
        });
        if (onContextMenu is not null)
            head.OnContextMenu = onContextMenu;
        row.Add(new Label
        {
            Text = $"$({(open ? "chevron-down" : "chevron-right")}) {title}",
            TextScale = 0.125f,
            Dim = true,
            Bold = true,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Position = new Vector2(inset, 0),
            Align = Origin.Left
        });
        string many = count.ToString(System.Globalization.CultureInfo.InvariantCulture);
        row.Add(new Badge
        {
            Text = many,
            Tone = UIBadgeTone.Neutral,
            TextScale = 0.11f,
            Anchor = Origin.Right,
            Pivot = Origin.Right,
            Position = new Vector2(-8, 0)
        });
        if (flagText.Length > 0)
        {
            float countWidth = (skin?.Font.Measure(many, 0.11f, markup: false).X ?? 8.0f) + 14.0f;
            row.Add(new Badge
            {
                Text = flagText,
                Tone = flagTone,
                Dot = true,
                TextScale = 0.11f,
                Anchor = Origin.Right,
                Pivot = Origin.Right,
                Position = new Vector2(-8 - countWidth - 6, 0)
            });
        }
        return row;
    }
    string IAgenticHost.LinkAgentClaimFiles(JsonObject args) => linkModule?.LinkAgentClaimFiles(args) ?? string.Empty;
    HexLinkPreApproval IAgenticHost.LinkRemotePreApproval(string deviceId)
        => linkModule?.LinkRemotePreApproval(deviceId) ?? HexLinkPreApproval.Nothing;
    IEnumerable<string> IAgenticHost.LinkPlanOverlaps(HexAgentChat chat, HexAgentPlan plan) => linkModule?.LinkPlanOverlaps(chat, plan) ?? [];
    void IAgenticHost.RemovePrivateAgentRoot(int chatId)
    {
        if (agentic?.ChatById(chatId) is { LocalWorktreePath.Length: > 0 } chat)
            localWorktreeIndices.TryRemove(chat.LocalWorktreePath, out _);
        linkModule?.RemovePrivateAgentRoot(chatId);
    }
    void IAgenticHost.MoveChatListFocus(Button from, int step, bool headOnly) => linkModule?.MoveChatListFocus(from, step, headOnly);

    // ---- DawnScene convenience forwarders used by Shell / Chrome / Mcp / Link / Extensions ----

    private bool HasAgentHub => agentic?.HasAgentHub ?? false;
    private IAgentChatList agentChats => agenticTests?.MutableChats ?? EmptyAgentChatList.Instance;
    private int agentChatsMade { get => agenticTests!.AgentChatsMade; set => agenticTests!.AgentChatsMade = value; }
    private string? agentPicked { get => agenticTests!.AgentPicked; set => agenticTests!.AgentPicked = value; }
    private float agentsWait { get => agenticTests!.AgentsWait; set => agenticTests!.AgentsWait = value; }
    private float noonWait { get => agenticTests!.NoonWait; set => agenticTests!.NoonWait = value; }
    private string agentsOptionsDrawn { get => agenticTests!.AgentsOptionsDrawn; set => agenticTests!.AgentsOptionsDrawn = value; }
    private long agentsListDrawn { get => agenticTests!.AgentsListDrawn; set => agenticTests!.AgentsListDrawn = value; }
    private long noonFleetDrawn { get => agenticTests!.NoonFleetDrawn; set => agenticTests!.NoonFleetDrawn = value; }
    private bool agentsListOpen { get => agenticTests!.AgentsListOpen; set => agenticTests!.AgentsListOpen = value; }
    private Panel? agentsWaitStrip => agenticTests?.AgentsWaitStrip;
    private Panel? pictureFull => agenticTests?.PictureFull;
    private Panel? agentsTyping => agenticTests?.AgentsTyping;
    private HexAgentChat? agentChat
    {
        get => agentic?.CurrentChat;
        set { if (agentic is not null) agentic.CurrentChat = value; }
    }
    private HexAgentChat? ChatById(int id) => agentic?.ChatById(id);

    private Panel? agentsView => agentic?.AgentsViewComponent as Panel;
    private Panel? noonView => agentic?.NoonViewComponent as Panel;
    private CodeEditor? agentsInput => agentic?.AgentsInputEditor;
    private Panel agentsCompose => agentic!.AgentsComposePanel!;
    private float agentsComposeTall => agentic?.AgentsComposeTall ?? 0.0f;
    private StackPanel agentsOptions => agentic!.AgentsOptionsRow!;
    private Button agentsSend => agenticTests!.AgentsSend;
    private Button agentsStop => agentic!.AgentsStopButton!;
    private Label agentsPlaceholder => agentic!.AgentsPlaceholderLabel!;
    private ScrollPanel agentsScroll => agentic!.AgentsScrollPanel!;
    private Panel agentsList => agentic!.AgentsListPanel!;
    private StackPanel agentsListRows => agentic!.AgentsListRowsPanel!;
    private ScrollPanel agentsListScroll => agentic!.AgentsListScrollPanel!;
    private ScrollPanel noonFleetScroll => agentic!.NoonFleetScrollPanel!;
    private StackPanel noonFleetRows => agentic!.NoonFleetRowsPanel!;
    private void DrawAgentsList() => agenticTests?.DrawAgentsList();
    private void DrawAgentOptions() => agenticTests?.DrawAgentOptions();
    private void CloseAgentChat(HexAgentChat chat) => agenticTests?.CloseAgentChat(chat);
    private void ShowPictureFull(string path) => agenticTests?.ShowPictureFull(path);
    private UIComponent? GraphicStrip(string output) => agenticTests?.GraphicStrip(output);
    private void ReleaseChatSvgPictures(UIComponent? row = null) => agenticTests?.ReleaseChatSvgPictures(row);
    private void ShowTyping(HexAgentChat chat, bool still = false) => agenticTests?.ShowTyping(chat, still);
    private bool AgentRunBusy(HexAgentChat chat) => agenticTests?.IsAgentRunBusy(chat) ?? false;
    private const long NOT_DRAWN = long.MinValue;

    private void RegisterAgenticCommands() => EnsureAgentic()?.RegisterCommands();
    private void BuildAgent() => EnsureAgentic()?.BuildAgent();
    private void BuildAgentsItem() => EnsureAgentic()?.BuildAgentsItem();
    private void EnsureAgentsPanel() => EnsureAgentic()?.EnsureAgentsPanel();
    private void ApplyAgenticModule() => agentic?.ApplyAgenticModule();
    private void UpdateAgent() => agentic?.UpdateAgent();
    private void UpdateAgentsPanel(float dt) => agentic?.UpdateAgentsPanel(dt);
    private void UpdateNoon(float dt) => agentic?.UpdateNoon(dt);
    private void UpdateChatsKept(float dt) => agentic?.UpdateChatsKept(dt);
    private void UpdateAgentData(float dt) => agentic?.UpdateAgentData(dt);
    private void KeepChats() => agentic?.KeepChats();
    private void FlushChatsKept() => agentic?.FlushChatsKept();
    internal void ShowAgentsPanel() => EnsureAgentic()?.ShowAgentsPanel();
    private void EnsureNoon() => EnsureAgentic()?.EnsureNoon();
    private void ShowNoon() => EnsureAgentic()?.ShowNoon();
    private void HideNoon() => agentic?.HideNoon();
    private void DressNoon(UISkin skin, Vector4 card, float inset, float radius, bool glassy) => agentic?.DressNoon(skin, card, inset, radius, glassy);
    private void DressNoonAcrylic(Vector4 card, Vector4 navigation, bool acrylic) => agentic?.DressNoonAcrylic(card, navigation, acrylic);
    private void DressNoonBackdrop(Vector4 side, Vector4 card, float fallback) => agentic?.DressNoonBackdrop(side, card, fallback);
    private void BringBackChats() => EnsureAgentic()?.BringBackChats();
    private void FitNoon() => agentic?.FitNoon();
    private void NextNeedingMe() => agentic?.NextNeedingMe();
    private int AgentsWanting() => agentic?.AgentsWanting() ?? 0;
    internal void OpenAgentChat(HexAgentChat chat) => agentic?.OpenAgentChat(chat);
    internal void NewAgentChat() => agentic?.NewAgentChat();
    private void ShowDraftOf(HexAgentChat? chat) => agentic?.ShowDraftOf(chat);
    private void Deliver(HexAgentChat target, HexAgentChat? from, string kind, string text, bool directive = false, string? fromName = null, bool allowStopped = true)
        => agentic?.DeliverMail(target, from, kind, text, directive, fromName, allowStopped);
    private void PublishAgentStatuses() => agentic?.PublishAgentStatuses();
    private void RememberAsked(string asked) => agentic?.RememberAsked(asked);
    private void PlaceAgentsList() => agentic?.PlaceAgentsList();
    private void PlaceAgentsView(bool shown) => agentic?.PlaceAgentsView(shown);
    private void PlaceNoonGrips(UIRect window, Vector4 accent, bool skinned, Vector4? restSeam = null) => agentic?.PlaceNoonGrips(window, accent, skinned, restSeam);
    private void FleetPicked() => agentic?.OnFleetPicked();
    private string ChatName(int id) => ChatById(id) is { } chat ? $"#{id} {chat.Shown}" : $"#{id}";
    private string FitLinkChatText(string text, float scale, float width)
    {
        if (width <= 0)
            return string.Empty;
        string fitted = FitText(text, scale, width);
        return Skin?.Font.Measure(fitted, scale, markup: false).X > width ? string.Empty : fitted;
    }
    internal static int IndexIn(UIComponent parent, UIComponent child)
    {
        for (int i = 0; i < parent.Children.Count; i++)
        {
            if (parent.Children[i] == child)
                return i;
        }
        return parent.Children.Count;
    }
    internal static void ClearRows(UIComponent rows)
    {
        for (int i = rows.Children.Count - 1; i >= 0; i--)
            rows.Remove(rows.Children[i]);
    }
    internal static Panel StripedCard(UISkin? skin, Vector4 stripe, float pad = 10.0f)
    {
        Vector4 field = skin?.Palette.Field ?? new Vector4(0, 0, 0, 0.3f);
        var card = new Panel
        {
            Fill = UIFill.Horizontal, Radius = 8.0f, Padding = new UIEdges(pad + 6, pad - 2, pad, pad),
            Color = field with { W = MathF.Max(field.W, 0.45f) }, Outline = skin?.BorderColor ?? Vector4.Zero
        };
        card.Add(new Panel { Anchor = Origin.Left, Pivot = Origin.Left, Fill = UIFill.Vertical, Size = new Vector2(3, 0), Position = new Vector2(-pad - 3, 0), Radius = 1.5f, Color = stripe });
        return card;
    }
    private Panel StripedCard(Vector4 stripe, float pad = 10.0f) => StripedCard(Skin, stripe, pad);
    internal static Button Picker(string label, string icon, bool selected, string tooltip, Action pressed) => new()
    {
        Label = label,
        Icon = icon,
        Style = "button_flat",
        LabelScale = 0.135f,
        Size = new Vector2(0, 32),
        Selected = selected,
        Animated = false,
        Tooltip = tooltip,
        OnPressed = pressed
    };
    private static string JoinAgentCardDetails(params string?[] parts) => string.Join(" · ", parts.Where(p => !string.IsNullOrEmpty(p)));
    internal void ReviewObserve(int caller, string name, JsonObject arguments) => agentic?.OnMcpToolStarted(caller, name, arguments);
    private void ObserveEditBaselines(IEnumerable<(string Path, string Was)> baselines) => agentic?.ObserveEditBaselines(baselines);
    private void RecordSystemLimit(string system, HexAgentLimit limit) => agentic?.RecordSystemLimit(system, limit);
    private bool RenameAgentCardByKey() => agentic?.RenameAgentCardByKey() ?? false;
    private void AddAgentMenu(Menu menu) => agentic?.AddAgentMenu(menu);
    private void ForgetAgentHint(HexDocument doc) => agentic?.ForgetAgentHint(doc);
    private bool AnyRequestWaiting() => agentic?.AnyRequestWaiting() ?? false;

    internal static string HexColour(Vector4 colour) =>
        $"#{(int)(Math.Clamp(colour.X, 0, 1) * 255):x2}{(int)(Math.Clamp(colour.Y, 0, 1) * 255):x2}{(int)(Math.Clamp(colour.Z, 0, 1) * 255):x2}";

    internal static string OneLine(string text, int most)
    {
        string line = text.AsSpan().IndexOfAny('\n', '\r', '\t') < 0 ? text.Trim()
            : string.Join(' ', text.Split(['\n', '\r', '\t'], StringSplitOptions.RemoveEmptyEntries).Select(part => part.Trim())).Trim();
        most = Math.Max(1, most);
        return line.Length <= most ? line : most <= 3 ? new string('.', most) : line[..(most - 3)] + "...";
    }

    internal string FitText(string text, float scale, float width, bool bold = false)
    {
        UITextStyle style = bold ? UITextStyle.Bold : UITextStyle.None;
        if (Skin?.Font is not { } font || font.MeasureLine(text, scale, style, default, markup: false) <= width)
            return text;
        int low = 1, high = text.Length;
        while (low < high)
        {
            int middle = (low + high + 1) / 2;
            if (font.MeasureLine(OneLine(text, middle), scale, style, default, markup: false) <= width)
                low = middle;
            else
                high = middle - 1;
        }

        return OneLine(text, Math.Max(4, low));
    }
}

/// <summary>A component with a child put in it, for building rows in one line.</summary>
internal static class UIComponentWith
{
    public static T With<T>(this T parent, UIComponent child) where T : UIComponent
    {
        parent.Add(child);
        return parent;
    }

    public static T Also<T>(this T made, Action<T> change)
    {
        change(made);
        return made;
    }
}

internal sealed class EmptyAgentChatList : IAgentChatList
{
    public static readonly EmptyAgentChatList Instance = new();
    public HexAgentChat this[int index] => throw new ArgumentOutOfRangeException(nameof(index));
    public int Count => 0;
    public void Add(HexAgentChat chat) { }
    public bool Remove(HexAgentChat chat) => false;
    public IEnumerator<HexAgentChat> GetEnumerator() => Enumerable.Empty<HexAgentChat>().GetEnumerator();
    System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => GetEnumerator();
}
