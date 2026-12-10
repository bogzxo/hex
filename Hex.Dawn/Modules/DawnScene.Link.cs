using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core.Git;
using Hex.Core.Merge;
using Hex.Core.Modules;
using Hex.Shell;

using Horizon.Engine;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

/// <summary>
/// Thin adapter in <c>Hex.Dawn</c> wiring <see cref="ILinkModuleService"/> implemented by <c>Hex.Module.Link</c>
/// with zero compile-time dependency on <c>Hex.Module.Link</c> or <c>Hex.Link.Transport</c>.
/// </summary>
internal sealed partial class DawnScene : ILinkHost
{
    private ILinkModuleService? linkModule;
    private ILinkTestSurface? linkTests => linkModule?.Tests;

    private void InitLink()
    {
        if (!HexModules.IsEnabled(HexModuleId.Link))
            return;

        HexModules.RegisterHost(HexModuleId.Link, () => new DawnLazyModuleHost(
            HexModuleId.Link,
            onActivate: () => linkModule ??= DawnModuleRegistry.CreateLink(this),
            onDeactivate: () => linkModule?.StopLink()));
    }

    private ILinkModuleService? EnsureLink()
    {
        if (!HexModules.IsEnabled(HexModuleId.Link))
            return null;
        if (linkModule is null)
            HexModules.ActivateHost(HexModuleId.Link);
        return linkModule;
    }

    // ---- ILinkHost ----

    DawnContext ILinkHost.Context => Context;
    GameEngine ILinkHost.Engine => Engine;
    UICompositor ILinkHost.Stage => stage;
    StatusBar ILinkHost.StatusBar => statusBar;
    HexFrame ILinkHost.Frame => frame;
    UIGlass? ILinkHost.AcrylicPopup => frame.AcrylicPopup;
    UISkin? ILinkHost.Skin => Skin;
    bool ILinkHost.Glassy => Glassy;
    HexFace ILinkHost.Face => Face;
    HexSide ILinkHost.Side { get => Side; set => Side = value; }
    bool ILinkHost.BodyVisible => body.Visible;
    bool ILinkHost.Split => Split;
    bool ILinkHost.Unloaded => unloaded;
    bool ILinkHost.PlainShown => plainShown;
    bool ILinkHost.ExplorerShowing => ExplorerShowing;
    bool ILinkHost.TabsDirty { get => tabsDirty; set => tabsDirty = value; }
    bool ILinkHost.TreeDirty { get => treeDirty; set => treeDirty = value; }
    string[] ILinkHost.HarnessRoots => harnessRoots;
    MenuBar ILinkHost.Menu => menu;
    Panel ILinkHost.Root => root;
    Panel ILinkHost.Top => top;
    Panel ILinkHost.Left => left;
    Panel ILinkHost.Right => right;
    Panel ILinkHost.Body => body;
    Panel ILinkHost.Center => center;
    UIComponent ILinkHost.RightHead => rightHead;
    StackPanel ILinkHost.Problems => problems;
    StackPanel ILinkHost.Output => output;
    TreeView ILinkHost.SideTree => sideTree;
    ScrollPanel ILinkHost.TreeScroll => treeScroll;
    HexDocument ILinkHost.CurrentDocument => document;
    List<HexDocument> ILinkHost.Documents => documents;
    CodeEditor ILinkHost.CodeEditor => code;
    HexLanguages ILinkHost.Languages => languages;
    HexExtensions ILinkHost.Extensions => extensions;
    HexCodeIndex ILinkHost.Harness => Harness;
    HexExplorer ILinkHost.Explorer => explorer;
    HexGit ILinkHost.Git => git;
    HexRunning ILinkHost.Running => running;
    HexTasks ILinkHost.Tasks => tasks;
    HexDebugging ILinkHost.Debugger => debugger;
    TerminalPanel ILinkHost.TerminalPanel => terminalPanel;
    string ILinkHost.BrowseDirectory => browseDirectory;
    string ILinkHost.TestFolder => testFolder;
    float ILinkHost.SettingsPageZoom => settingsView?.Page.Zoom ?? 1.0f;
    SettingsPage? ILinkHost.ActiveSettingsPage => SettingsPage;
    Vector4 ILinkHost.ErrorColor => ErrorColor;
    Vector4 ILinkHost.WarningColor => WarningColor;
    Vector4 ILinkHost.DimColor => DimColor;
    UIDialogHost ILinkHost.DialogHost => DialogHost;
    UIDialog? ILinkHost.TextDialog => textDialog;
    Notifications ILinkHost.Toasts => toasts;
    StatusItem ILinkHost.MessageItem => messageItem;
    long ILinkHost.SaidAt => saidAt;
    bool ILinkHost.SaidError { get => saidError; set => saidError = value; }
    long ILinkHost.SaidTotal => saidTotal;
    IReadOnlyList<(string Text, bool Error)> ILinkHost.SaidList => said;
    TabStrip ILinkHost.DocTabs => docTabs;
    Breadcrumbs ILinkHost.Crumbs => crumbs;
    HexDiskWatch ILinkHost.Disk => disk;
    bool ILinkHost.PredictionItemWritten { get => predictionItemWritten; set => predictionItemWritten = value; }
    PredictionEngine? ILinkHost.Predictions => predictionSession?.Engine;
    bool ILinkHost.McpWanted => McpWanted;
    bool ILinkHost.McpHostRunning => mcpHost is not null;
    bool ILinkHost.AgenticEnabled => AgenticEnabled;
    bool ILinkHost.HasAgentHub => HasAgentHub;
    ILocalAiModuleService? ILinkHost.LocalAi => localAi;
    Func<UIModule, UIRect, Vector4>? ILinkHost.McpHighlight => (module, bounds) => McpBox(module, bounds);

    void ILinkHost.SwitchFace(HexFace face) => SwitchFace(face);
    void ILinkHost.ShowFace(HexFace face) => ShowFace(face);
    void ILinkHost.ShowSide(HexSide side) => ShowSide(side);
    void ILinkHost.ShowRightPanel(bool show) => ShowRightPanel(show);
    void ILinkHost.DressWindow(WindowPanel window) => DressWindow(window);
    void ILinkHost.SaveSettings() => SaveSettings();
    void ILinkHost.Save() => Save();
    bool ILinkHost.Open(string path) => Open(path);
    void ILinkHost.OpenAt(string path, int line, int column) => OpenAt(path, line, column);
    HexDocument? ILinkHost.OpenDocument(string path) => OpenDocument(path);
    void ILinkHost.ShowDocument(HexDocument doc) => Show(doc);
    void ILinkHost.CloseDocument(HexDocument doc) => CloseDocument(doc);
    void ILinkHost.Unsplit() => Unsplit();
    void ILinkHost.ShowSettings(string? page) => OpenSettings(page);
    void ILinkHost.RevealSetting(string key) => settingsView?.Reveal(key);
    void ILinkHost.CloseSettings() => CloseSettings();
    void ILinkHost.RebuildTree() => RebuildTree();
    void ILinkHost.RebuildTabs() => RebuildTabs();
    void ILinkHost.ApplyView() => ApplyView();
    void ILinkHost.SetCode(HexDocument into, string text, bool fresh) => SetCode(into, text, fresh);
    void ILinkHost.PrepareEditor(HexDocument doc) => PrepareEditor(doc);
    bool ILinkHost.HasChanges(HexDocument doc) => HasChanges(doc);
    string ILinkHost.Relative(string path) => Relative(path);
    string ILinkHost.McpPath(string path) => McpPath(path);
    IReadOnlyList<string> ILinkHost.McpWorkspaceFolders() => McpFolders();
    int? ILinkHost.CallerOf(JsonObject arguments) => CallerOf(arguments);
    void ILinkHost.QueueMcp(HexMcpCall call) => QueueMcp(call);
    bool ILinkHost.StartMcp() => StartMcp();
    void ILinkHost.StopMcp() => StopMcp();
    McpServer ILinkHost.MakeMcpServer(string? tag) => MakeMcpServer(tag);
    HexMcpTools ILinkHost.McpTools => McpTools;
    void ILinkHost.AskText(string title, string message, string start, string go, Action<string> answered, Action<TextBox>? extra, (int From, int To)? selected)
        => AskText(title, message, start, go, answered, extra, selected);
    void ILinkHost.Ask(Task<string?> asked, Action<string> picked) => Ask(asked, picked);
    void ILinkHost.OpenInBrowser(string url) => OpenInBrowser(url);
    string ILinkHost.OneLine(string text, int most) => OneLine(text, most);
    string ILinkHost.FitText(string text, float scale, float width, bool bold) => FitText(text, scale, width, bold);
    float ILinkHost.MotionFor(float seconds) => MotionFor(seconds);
    Panel ILinkHost.StripedCard(Vector4 stripe, float pad) => StripedCard(stripe, pad);
    string ILinkHost.JoinAgentCardDetails(params string?[] parts) => JoinAgentCardDetails(parts);
    string ILinkHost.FitLinkChatText(string text, float scale, float width) => FitLinkChatText(text, scale, width);
    void ILinkHost.DiskChangedText(HexDocument open, string text) => DiskChangedText(open, text);
    MergeEditor ILinkHost.OpenMergeEditor(MergeSession session) => OpenMergeEditor(session);
    bool ILinkHost.ModelChats(HexSettings from) => ModelChats(from);
    void ILinkHost.InvalidatePredictionEngineLinkSource() => predictionSession?.Engine.LinkSourceChanged();
    void ILinkHost.ClearPredictionShownIn()
    {
        if (predictionShownIn is { } shown)
        {
            predictionShownIn = null;
            shown.Editor.ClearPrediction();
        }
    }
    void ILinkHost.PredictNow() => PredictNow();
    void ILinkHost.Say(string message, bool error, string? details) => Say(message, error, details);
    void ILinkHost.Note(string text, bool error) => Note(text, error);
    void ILinkHost.Rewrite(HexDocument of, string text) => Rewrite(of, text);
    void ILinkHost.ChooseFrom(string title, string message, List<(string Text, Action Picked)> choices, bool shortestFirst,
        Func<char, List<UIChoice>?>? prefixed, UIRecentList? recent, string typed, bool inlineCalc)
        => ChooseFrom(title, message, choices, shortestFirst, prefixed, recent, typed, inlineCalc);
    void ILinkHost.ChooseFrom(string title, string message, List<UIChoice> choices, bool shortestFirst,
        Func<char, List<UIChoice>?>? prefixed, UIRecentList? recent, string typed, Func<char, UIChoiceSearch?>? searched,
        Action? escaped, string chosen, bool inlineCalc)
        => ChooseFrom(title, message, choices, shortestFirst, prefixed, recent, typed, searched, escaped, chosen, inlineCalc);
    bool ILinkHost.SaveTo(string path, string? targetName) => SaveTo(path, targetName);
    void ILinkHost.UseEditorTheme(string theme, bool save) => UseEditorTheme(theme, save);
    void ILinkHost.UseEditorSkin(string name, string? theme, bool save, bool followSystem) => UseEditorSkin(name, theme, save, followSystem);
    void ILinkHost.DecorateRows() => DecorateRows();
    bool ILinkHost.OpenText(string path, string source, bool show) => OpenText(path, source, show);
    bool ILinkHost.TakeFromDisk(HexDocument open, string text) => TakeFromDisk(open, text);
    void ILinkHost.ToggleProperties() => ToggleProperties();
    void ILinkHost.CompleteMergeEditor(HexDocument tab, MergeSide? side) => CompleteMergeEditor(tab, side);
    string? ILinkHost.ReadNow(string path) => ReadNow(path);
    void ILinkHost.OpenDiff(string path, string kind, string title, GitDiffText diff, int line) => OpenDiff(path, kind, title, diff, line);
    IReadOnlyList<Vector4>? ILinkHost.ExplorerStatusDots(string path) => ExplorerStatusDots(path);
    void ILinkHost.SwitchView(HexView view) => SwitchView(view);
    void ILinkHost.ShowLeftPanel(bool show, bool instantly, bool feedback) => ShowLeftPanel(show, instantly, feedback);
    void ILinkHost.FocusSideList() => FocusSideList();
    IEnumerable<McpToolResult?> ILinkHost.McpThenCheck(JsonObject args, string path, string done) => McpThenCheck(args, path, done);
    void ILinkHost.RefreshMcpTools() => mcpTools?.Refresh();
    void ILinkHost.TerminalAskText(string title, string message, string initial, Action<string> answered)
        => ((ITerminalHostUi)this).AskText(title, message, initial, answered);
    void ILinkHost.ChooseFolder(Action<string> picked) => ((IWindows)this).ChooseFolder(picked);

    // ---- ILinkHost Agentic bridge ----

    IAgentChatList ILinkHost.AgentChats => agentChats;
    HexAgentChat? ILinkHost.AgentChat { get => agentChat; set => agentChat = value; }
    IReadOnlyList<HexAgentSession> ILinkHost.AgentSessions => agentic?.Sessions ?? [];
    HexHubSnapshot ILinkHost.AgentHubSnapshot => agentic?.HubSnapshot ?? HexHubSnapshot.Empty;
    Panel? ILinkHost.AgentsView => agentsView;
    Panel? ILinkHost.NoonView => noonView;
    CodeEditor? ILinkHost.AgentsInput => agentsInput;
    Panel? ILinkHost.AgentsCompose => agentic?.AgentsComposePanel;
    float ILinkHost.AgentsComposeTall => agentsComposeTall;
    StackPanel? ILinkHost.AgentsOptions => agentic?.AgentsOptionsRow;
    Button? ILinkHost.AgentsSend => agenticTests?.AgentsSend;
    Button? ILinkHost.AgentsStop => agentic?.AgentsStopButton;
    Label? ILinkHost.AgentsPlaceholder => agentic?.AgentsPlaceholderLabel;
    ScrollPanel? ILinkHost.AgentsScroll => agentic?.AgentsScrollPanel;
    Panel? ILinkHost.AgentsList => agentic?.AgentsListPanel;
    StackPanel? ILinkHost.AgentsListRows => agentic?.AgentsListRowsPanel;
    ScrollPanel? ILinkHost.AgentsListScroll => agentic?.AgentsListScrollPanel;
    ScrollPanel? ILinkHost.NoonFleetScroll => agentic?.NoonFleetScrollPanel;
    StackPanel? ILinkHost.NoonFleetRows => agentic?.NoonFleetRowsPanel;
    int ILinkHost.AgentChatsMade { get => agentChatsMade; set => agentChatsMade = value; }
    string? ILinkHost.AgentPicked { get => agentPicked; set => agentPicked = value; }
    float ILinkHost.AgentsWait { get => agentsWait; set => agentsWait = value; }
    float ILinkHost.NoonWait { get => noonWait; set => noonWait = value; }
    string ILinkHost.AgentsOptionsDrawn { get => agentsOptionsDrawn; set => agentsOptionsDrawn = value; }
    long ILinkHost.AgentsListDrawn { get => agentsListDrawn; set => agentsListDrawn = value; }
    long ILinkHost.NoonFleetDrawn { get => noonFleetDrawn; set => noonFleetDrawn = value; }
    bool ILinkHost.AgentsListOpen { get => agentsListOpen; set => agentsListOpen = value; }
    bool ILinkHost.NoonNarrow => agenticTests?.NoonNarrow ?? false;
    Panel? ILinkHost.NoonFleet => agenticTests?.NoonFleet;
    Button? ILinkHost.NoonFleetBack => agenticTests?.NoonFleetBack;
    HexAgentChat? ILinkHost.AgentChatById(int id) => ChatById(id);
    void ILinkHost.OpenAgentChat(HexAgentChat chat) => OpenAgentChat(chat);
    void ILinkHost.ShowDraftOf(HexAgentChat? chat) => ShowDraftOf(chat);
    void ILinkHost.NewAgentChat() => NewAgentChat();
    void ILinkHost.ShowAgentsPanel() => ShowAgentsPanel();
    void ILinkHost.PlaceAgentsList() => PlaceAgentsList();
    void ILinkHost.InvalidateAgentsList() => agentic?.InvalidateAgentsList();
    void ILinkHost.InvalidateNoonFleet() => agentic?.InvalidateNoonFleet();
    void ILinkHost.InvalidateAgentOptions() => agentic?.InvalidateAgentOptions();
    void ILinkHost.DrawAgentsList() => DrawAgentsList();
    void ILinkHost.DrawAgentOptions() => DrawAgentOptions();
    bool ILinkHost.IsAgentChatStarting(HexAgentChat chat) => agentic?.IsChatStarting(chat) ?? false;
    void ILinkHost.AddStartingAgentChat(HexAgentChat chat) => agenticTests?.AddStartingChat(chat);
    void ILinkHost.RemoveStartingAgentChat(HexAgentChat chat) => agenticTests?.RemoveStartingChat(chat);
    void ILinkHost.CloseAgentChat(HexAgentChat chat) => CloseAgentChat(chat);
    bool ILinkHost.AnyActiveAgentRunMatching(Func<string, bool> agentPredicate) => agenticTests?.AnyActiveRunMatching(agentPredicate) ?? false;
    void ILinkHost.DeliverAgentMail(HexAgentChat target, HexAgentChat? from, string kind, string text, bool directive, string? fromName, bool allowStopped)
        => Deliver(target, from, kind, text, directive, fromName, allowStopped);
    HexAgentCardView ILinkHost.AgentCardOf(HexAgentChat chat, int step, bool closable, bool quiet, bool rail, HexLinkRemoteCard? remote, HexAgentApprovalStatus? approval, bool waiting)
        => agentic!.AgentCardOf(chat, step, closable, quiet, rail, remote, approval, waiting);
    void ILinkHost.PublishAgentStatuses() => PublishAgentStatuses();
    void ILinkHost.FleetPicked() => FleetPicked();
    void ILinkHost.RememberAsked(string asked) => RememberAsked(asked);
    bool ILinkHost.IsAgentRunBusy(HexAgentChat chat) => AgentRunBusy(chat);
    string ILinkHost.ChatStateWord(HexAgentChat chat) => agenticTests?.ChatStateWord(chat) ?? string.Empty;
    Panel? ILinkHost.AgentsWaitStrip => agentsWaitStrip;
    Panel? ILinkHost.AgentsTyping => agentsTyping;
    void ILinkHost.ShowTyping(HexAgentChat chat, bool still) => ShowTyping(chat, still);

    void ILinkHost.ApplyPanelSizes(bool instantly) => ApplyPanelSizes(instantly);
    void ILinkHost.CloseAll(HexDocument? except, bool onlySaved, bool keepPinned) => CloseAll(except, onlySaved, keepPinned);
    void ILinkHost.PressKeys(HexPointerScript test, string keys) => PressKeys(test, keys);
    void ILinkHost.Shot(string name) => Shot(name);
    bool ILinkHost.ShotWritten(string name) => ShotWritten(name);
    void ILinkHost.SemanticShot(HexPointerScript test, string name) => SemanticShot(test, name);
    float ILinkHost.PreferredSide(float saved, float usual) => PreferredSide(saved, usual);
    float ILinkHost.UsualLeft => usualLeft;
    HexAgentPointer ILinkHost.AgentPointer => agentPointer;
    void ILinkHost.SetInterfaceSize(float size, bool remember) => SetInterfaceSize(size, remember);
    Func<Vector2> ILinkHost.FileRow(string name) => FileRow(name);
    UITreeItem ILinkHost.FileRow(string file, int depth) => FileRow(file, depth);
    (float Left, float Center, float Right) ILinkHost.ColumnWidths(float width) => ColumnWidths(width);
    List<float>? ILinkHost.PerfFrames { get => perfFrames; set => perfFrames = value; }

    // ---- DawnScene convenience forwarders used by Shell / Chrome / Mcp / Agentic / LocalAi / MergeEditor ----

    internal static string LinkTalkLiteral(string text) => UIRichText.Literal(text).Replace("$(", "$\u200b(", StringComparison.Ordinal);
    internal static string Ordinal(int place) => place + (place % 100 is 11 or 12 or 13 ? "th" : (place % 10) switch { 1 => "st", 2 => "nd", 3 => "rd", _ => "th" });
    internal static (string Name, JsonObject Schema) ClaimOverride() =>
        ("override_claim", McpSchema.Flag("Proceed after coordinating with the claim holder. The override is audited."));
    private string AiEditModelText(AiEditModel model) => linkModule?.AiEditModelText(model) ?? model.Title;
    internal static string? LinkAiDeviceOf(AiEditModel model) => model.Provider == PredictionProviders.LINKAI ? model.Device : null;
    internal static bool ModelChats(HexSettings from)
    {
        if (from.EditPredictionsProvider == PredictionProviders.LLAMACPP && DawnModuleRegistry.LocalAiOps?.KnownLlamaCppModelChats(from) is { } known)
            return known;
        string format = from.EditPredictionsPromptFormat == PredictionFormats.INFER
            ? PredictionFormats.Infer(PredictionSettings.Model(from)).Name
            : from.EditPredictionsPromptFormat;
        return format is not (PredictionFormats.ZETA2 or PredictionFormats.ZETA21);
    }

    internal bool LinkOn => linkModule?.LinkOn ?? false;
    private bool HasLinkItemOrServices => linkModule?.HasLinkItemOrServices ?? false;
    private bool HasLinkEditorNotices => linkModule?.HasLinkEditorNotices ?? false;
    private int LinkEditorNoticesCount => linkModule?.LinkEditorNoticesCount ?? -1;
    private bool HasLinkTalkPanel => linkModule?.HasLinkTalkPanel ?? false;
    private bool LinkTalkOpen => linkModule?.LinkTalkOpen ?? false;
    private int LinkPeersCount => linkModule?.LinkPeersCount ?? 0;
    private int LinkVersion => linkModule?.LinkVersion ?? 0;
    private string linkData => linkModule?.LinkData ?? string.Empty;
    private string LinkNameWanted => linkModule?.LinkNameWanted ?? string.Empty;
    private HexLinkDevice? LinkDevice => linkModule?.LinkDevice;
    private bool LinkBadgesShown => linkModule?.LinkBadgesShown ?? false;
    private bool LinkFleetShown => linkModule?.LinkFleetShown ?? false;
    private float LinkBannerTall => linkModule?.LinkBannerTall ?? 0.0f;
    private Panel? LinkBanner => linkModule?.LinkBanner;
    private HexLinkRemoteCard? linkRemoteOpen
    {
        get => linkModule?.LinkRemoteOpen;
        set { if (linkModule is not null) linkModule.LinkRemoteOpen = value; }
    }
    private (string Device, int Place)? linkAiQueuedAt
    {
        get => linkModule?.LinkAiQueuedAt;
        set { if (linkModule is not null) linkModule.LinkAiQueuedAt = value; }
    }

    private void BuildLink() => EnsureLink()?.BuildLink();
    internal void ApplyLink(bool restart = false) => EnsureLink()?.ApplyLink(restart);
    private void UpdateLink(float dt) => linkModule?.UpdateLink(dt);
    internal void StopLink() => linkModule?.StopLink();
    internal void PostLink(Action action) => linkModule?.PostLink(action);
    private void CloseLinkWindow() => linkModule?.CloseLinkWindow();
    private void FitLinkEditorNotices(float centerWidth) => linkModule?.FitLinkEditorNotices(centerWidth);
    private void MarkLinkEditorNotices() => linkModule?.MarkLinkEditorNotices();
    private float FitLinkTalk(float room, float height) => linkModule?.FitLinkTalk(room, height) ?? 0.0f;
    private void AddLinkTalkMenu(Menu menu) => linkModule?.AddLinkTalkMenu(menu);
    private void AddLinkMenu(Menu menu, string? path, bool includeClaims = true, bool includeHold = true) => linkModule?.AddLinkMenu(menu, path, includeClaims, includeHold);
    private IReadOnlyList<Vector4>? LinkExplorerPresenceColors(string path) => linkModule?.LinkExplorerPresenceColors(path);
    private void NotifyError(string message) { if (linkModule is not null) linkModule.NotifyError(message); else Context.Notices.Notify(message, error: true); }
    private void NotifyDone(string message, params (string Label, Action Pressed)[] actions) { if (linkModule is not null) linkModule.NotifyDone(message, actions); else Context.Notices.Notify(message, error: false, actions); }
    private bool IsUnderLinkPrivateDraft(string path) => linkModule?.IsUnderLinkPrivateDraft(path) ?? false;
    private bool TryGetPeerHandoff(string? activeDocumentPath, int caretLine, out string label, out Vector4? colour, out Action? follow)
    {
        if (linkModule is not null)
            return linkModule.TryGetPeerHandoff(activeDocumentPath, caretLine, out label, out colour, out follow);
        label = string.Empty;
        colour = null;
        follow = null;
        return false;
    }
    private string? FindLinkedPeerName(string fingerprint) => linkModule?.FindLinkedPeerName(fingerprint);
    private bool IsLinkLiveSaveInFlight(HexDocument open) => linkModule?.IsLinkLiveSaveInFlight(open) ?? false;
    private bool TryLinkLiveApplyObservedDiskChange(HexDocument open, string path, string text) => linkModule?.TryLinkLiveApplyObservedDiskChange(open, path, text) ?? false;
    private bool LinkLiveTrySave(HexDocument document, string path) => linkModule?.LinkLiveTrySave(document, path) ?? false;
    private bool HasLinkLiveDoc(HexDocument? open) => linkModule?.HasLinkLiveDoc(open) ?? false;
    private IEnumerable<McpToolResult?> LinkLiveAgentWrite(JsonObject args, HexDocument open, string rawText, string newText, string done)
        => linkModule?.LinkLiveAgentWrite(args, open, rawText, newText, done) ?? [];
    private void LinkClaimExplorerRow(UITreeItem row, string path) => linkModule?.LinkClaimExplorerRow(row, path);
    private void LinkConflictCopyMark(UITreeItem row, string path) => linkModule?.LinkConflictCopyMark(row, path);
    private void LinkHoldExplorerMark(UITreeItem row, string path) => linkModule?.LinkHoldExplorerMark(row, path);
    internal string? LinkScopePrivateAgentCall(int caller, string name, JsonObject arguments) => linkModule?.LinkScopePrivateAgentCall(caller, name, arguments);
    internal Task<string?>? LinkPreparePrivateAgentPath(int caller, string name, JsonObject arguments, CancellationToken cancel) => linkModule?.LinkPreparePrivateAgentPath(caller, name, arguments, cancel);
    private McpToolResult? LinkClaimGuard(JsonObject args, IEnumerable<string> paths) => linkModule?.LinkClaimGuard(args, paths);
    private string LinkEditNotes(string path) => linkModule?.LinkEditNotes(path) ?? string.Empty;
    private readonly System.Collections.Concurrent.ConcurrentDictionary<string, HexCodeIndex> localWorktreeIndices = new(PlatformPaths.Comparer);

    private string? LocalWorktreeRoot(int? caller) =>
        caller is { } id
        && agentic?.ChatById(id) is { LocalWorktreePath.Length: > 0 } chat
        && Directory.Exists(chat.LocalWorktreePath)
            ? chat.LocalWorktreePath
            : null;

    private HexAnswer LinkSymbolLocations(HexCodeIndex index, JsonObject args) => linkModule?.LinkSymbolLocations(index, args) ?? new HexAnswer("Link is unavailable.", 0, Failed: true);
    private HexCodeIndex LinkAgentIndex(int? caller) =>
        LocalWorktreeRoot(caller) is { } localRoot
            ? localWorktreeIndices.GetOrAdd(localRoot, static root => new HexCodeIndex(() => [root], null))
            : linkModule?.LinkAgentIndex(caller) ?? Harness;
    private string? LinkPrivateAgentRoot(int? caller) => LocalWorktreeRoot(caller) ?? linkModule?.LinkPrivateAgentRoot(caller);
    private void LinkRememberPrivateTab(int caller, string tabTitle) => linkModule?.LinkRememberPrivateTab(caller, tabTitle);
    private IEnumerable<HexMcpTool> GetLinkHoldTools() => LinkOn && linkModule is not null ? [linkModule.LinkHoldTool()] : [];
    private IEnumerable<HexMcpTool> GetLinkMcpTools() => linkModule is null ? []
        : LinkOn ? linkModule.LinkTools().Concat(linkModule.LinkClaimTools()) : [linkModule.LinkDeviceDiscoveryTool()];
    private Task<T> OnEditorForLink<T>(Func<T> run) => linkModule is not null ? linkModule.OnEditorForLink(run) : Task.FromResult(run());
    private HexLinkTabStamp LinkTabBeforeWrite(string full) => linkModule is not null ? linkModule.LinkTabBeforeWrite(full) : default;
    private bool LinkTakeIntoTab(string full, string text, HexLinkTabStamp before) => linkModule?.LinkTakeIntoTab(full, text, before) ?? false;
    private List<(string Text, Action Picked)> LinkPaletteCommands() => linkModule?.LinkPaletteCommands() ?? [];
    private void LinkUpdateExplorerPresence(bool rowsOnly = false) => linkModule?.LinkUpdateExplorerPresence(rowsOnly);
    private void LinkExplorerFileMenu(ExplorerEntry entry, bool includeClaims = true) => linkModule?.LinkExplorerFileMenu(entry, includeClaims);
    private string? LinkRemoteTitle(HexDocument document) => linkModule?.LinkRemoteTitle(document);
    private string? LinkLiveTooltip(HexDocument document) => linkModule?.LinkLiveTooltip(document);
    private string? LinkRemoteTooltip(HexDocument document) => linkModule?.LinkRemoteTooltip(document);
    private IReadOnlyList<Vector4> LinkLiveTabColors(HexDocument document) => linkModule?.LinkLiveTabColors(document) ?? [];
    private void LinkClaimTab(HexDocument document, StripTab tab) => linkModule?.LinkClaimTab(document, tab);
    private void LinkHoldTabMark(HexDocument document, StripTab tab) => linkModule?.LinkHoldTabMark(document, tab);
}
