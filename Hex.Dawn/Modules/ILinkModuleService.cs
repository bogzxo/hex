using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Git;
using Hex.Core.Merge;
using Hex.Shell;

using Horizon.Engine;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

/// <summary>Snapshot of an open document tab taken around Link file-write checks and reloads.</summary>
internal readonly record struct HexLinkTabStamp(HexDocument? Document, string? DiskText, bool Dirty);

/// <summary>Host callbacks provided by <see cref="DawnScene"/> into <c>Hex.Module.Link</c>.</summary>
internal interface ILinkHost
{
    DawnContext Context { get; }
    GameEngine Engine { get; }
    UICompositor Stage { get; }
    StatusBar StatusBar { get; }
    HexFrame Frame { get; }
    UIGlass? AcrylicPopup { get; }
    UISkin? Skin { get; }
    bool Glassy { get; }
    HexFace Face { get; }
    HexSide Side { get; set; }
    bool BodyVisible { get; }
    bool Split { get; }
    bool Unloaded { get; }
    bool PlainShown { get; }
    bool ExplorerShowing { get; }
    bool TabsDirty { get; set; }
    bool TreeDirty { get; set; }
    string[] HarnessRoots { get; }
    MenuBar Menu { get; }
    Panel Root { get; }
    Panel Top { get; }
    Panel Left { get; }
    Panel Right { get; }
    Panel Body { get; }
    Panel Center { get; }
    UIComponent RightHead { get; }
    StackPanel Problems { get; }
    StackPanel Output { get; }
    TreeView SideTree { get; }
    ScrollPanel TreeScroll { get; }
    HexDocument CurrentDocument { get; }
    List<HexDocument> Documents { get; }
    CodeEditor CodeEditor { get; }
    HexLanguages Languages { get; }
    HexExtensions Extensions { get; }
    HexCodeIndex Harness { get; }
    HexExplorer Explorer { get; }
    HexGit Git { get; }
    HexRunning Running { get; }
    HexTasks Tasks { get; }
    HexDebugging Debugger { get; }
    TerminalPanel TerminalPanel { get; }
    string BrowseDirectory { get; }
    string TestFolder { get; }
    float SettingsPageZoom { get; }
    SettingsPage? ActiveSettingsPage { get; }
    Vector4 ErrorColor { get; }
    Vector4 WarningColor { get; }
    Vector4 DimColor { get; }
    UIDialogHost DialogHost { get; }
    UIDialog? TextDialog { get; }
    Notifications Toasts { get; }
    StatusItem MessageItem { get; }
    long SaidAt { get; }
    bool SaidError { get; set; }
    long SaidTotal { get; }
    IReadOnlyList<(string Text, bool Error)> SaidList { get; }
    TabStrip DocTabs { get; }
    Breadcrumbs Crumbs { get; }
    HexDiskWatch Disk { get; }
    bool PredictionItemWritten { get; set; }
    PredictionEngine? Predictions { get; }
    bool McpWanted { get; }
    bool McpHostRunning { get; }
    bool AgenticEnabled { get; }
    bool HasAgentHub { get; }
    ILocalAiModuleService? LocalAi { get; }
    Func<UIModule, UIRect, Vector4>? McpHighlight { get; }

    // Shell / editor operations
    void SwitchFace(HexFace face);
    void ShowFace(HexFace face);
    void ShowSide(HexSide side);
    void ShowRightPanel(bool show);
    void DressWindow(WindowPanel window);
    void SaveSettings();
    void Save();
    bool Open(string path);
    void OpenAt(string path, int line, int column);
    HexDocument? OpenDocument(string path);
    void ShowDocument(HexDocument document);
    void CloseDocument(HexDocument document);
    void Unsplit();
    void ShowSettings(string? page = null);
    void RevealSetting(string key);
    void CloseSettings();
    void RebuildTree();
    void RebuildTabs();
    void ApplyView();
    void SetCode(HexDocument into, string text, bool fresh);
    void PrepareEditor(HexDocument document);
    bool HasChanges(HexDocument document);
    string Relative(string path);
    string McpPath(string path);
    IReadOnlyList<string> McpWorkspaceFolders();
    int? CallerOf(JsonObject arguments);
    void QueueMcp(HexMcpCall call);
    bool StartMcp();
    void StopMcp();
    McpServer MakeMcpServer(string? tag);
    HexMcpTools McpTools { get; }
    void AskText(string title, string message, string start, string go, Action<string> answered, Action<TextBox>? extra = null, (int From, int To)? selected = null);
    void Ask(Task<string?> asked, Action<string> picked);
    void OpenInBrowser(string url);
    string OneLine(string text, int most);
    string FitText(string text, float scale, float width, bool bold = false);
    float MotionFor(float seconds);
    Panel StripedCard(Vector4 stripe, float pad = 10.0f);
    string JoinAgentCardDetails(params string?[] parts);
    string FitLinkChatText(string text, float scale, float width);
    void DiskChangedText(HexDocument open, string text);
    MergeEditor OpenMergeEditor(MergeSession session);
    bool ModelChats(HexSettings from);
    void InvalidatePredictionEngineLinkSource();
    void ClearPredictionShownIn();
    void PredictNow();
    void Say(string message, bool error = false, string? details = null);
    void Note(string text, bool error = false);
    void Rewrite(HexDocument of, string text);
    void ChooseFrom(string title, string message, List<(string Text, Action Picked)> choices, bool shortestFirst = false,
        Func<char, List<UIChoice>?>? prefixed = null, UIRecentList? recent = null, string typed = "", bool inlineCalc = false);
    void ChooseFrom(string title, string message, List<UIChoice> choices, bool shortestFirst = false,
        Func<char, List<UIChoice>?>? prefixed = null, UIRecentList? recent = null, string typed = "", Func<char, UIChoiceSearch?>? searched = null,
        Action? escaped = null, string chosen = "", bool inlineCalc = false);
    bool SaveTo(string path, string? targetName = null);
    void UseEditorTheme(string theme, bool save);
    void UseEditorSkin(string name, string? theme, bool save, bool followSystem = true);
    void DecorateRows();
    bool OpenText(string path, string source, bool show = true);
    bool TakeFromDisk(HexDocument open, string text);
    void ToggleProperties();
    void CompleteMergeEditor(HexDocument tab, MergeSide? side = null);
    string? ReadNow(string path);
    void OpenDiff(string path, string kind, string title, GitDiffText diff, int line);
    IReadOnlyList<Vector4>? ExplorerStatusDots(string path);
    void SwitchView(HexView view);
    void ShowLeftPanel(bool show, bool instantly = false, bool feedback = true);
    void FocusSideList();
    IEnumerable<McpToolResult?> McpThenCheck(JsonObject args, string path, string done);
    void RefreshMcpTools();
    void TerminalAskText(string title, string message, string initial, Action<string> answered);
    void ChooseFolder(Action<string> picked);

    // Agentic integration bridge (Phase 3A <-> 3B)
    IAgentChatList AgentChats { get; }
    HexAgentChat? AgentChat { get; set; }
    IReadOnlyList<HexAgentSession> AgentSessions { get; }
    HexHubSnapshot AgentHubSnapshot { get; }
    Panel? AgentsView { get; }
    Panel? NoonView { get; }
    CodeEditor? AgentsInput { get; }
    Panel? AgentsCompose { get; }
    float AgentsComposeTall { get; }
    StackPanel? AgentsOptions { get; }
    Button? AgentsSend { get; }
    Button? AgentsStop { get; }
    Label? AgentsPlaceholder { get; }
    ScrollPanel? AgentsScroll { get; }
    Panel? AgentsList { get; }
    StackPanel? AgentsListRows { get; }
    ScrollPanel? AgentsListScroll { get; }
    ScrollPanel? NoonFleetScroll { get; }
    StackPanel? NoonFleetRows { get; }
    int AgentChatsMade { get; set; }
    string? AgentPicked { get; set; }
    float AgentsWait { get; set; }
    float NoonWait { get; set; }
    string AgentsOptionsDrawn { get; set; }
    long AgentsListDrawn { get; set; }
    long NoonFleetDrawn { get; set; }
    bool AgentsListOpen { get; set; }
    bool NoonNarrow { get; }
    Panel? NoonFleet { get; }
    Button? NoonFleetBack { get; }
    HexAgentChat? AgentChatById(int id);
    void OpenAgentChat(HexAgentChat chat);
    void ShowDraftOf(HexAgentChat? chat);
    void NewAgentChat();
    void ShowAgentsPanel();
    void PlaceAgentsList();
    void InvalidateAgentsList();
    void InvalidateNoonFleet();
    void InvalidateAgentOptions();
    void DrawAgentsList();
    void DrawAgentOptions();
    bool IsAgentChatStarting(HexAgentChat chat);
    void AddStartingAgentChat(HexAgentChat chat);
    void RemoveStartingAgentChat(HexAgentChat chat);
    void CloseAgentChat(HexAgentChat chat);
    bool AnyActiveAgentRunMatching(Func<string, bool> agentPredicate);
    void DeliverAgentMail(HexAgentChat target, HexAgentChat? from, string kind, string text, bool directive = false, string? fromName = null, bool allowStopped = true);
    HexAgentCardView AgentCardOf(HexAgentChat chat, int step, bool closable, bool quiet = false, bool rail = false, HexLinkRemoteCard? remote = null, HexAgentApprovalStatus? approval = null, bool waiting = false);
    void PublishAgentStatuses();
    void FleetPicked();
    void RememberAsked(string asked);
    bool IsAgentRunBusy(HexAgentChat chat);
    string ChatStateWord(HexAgentChat chat);
    Panel? AgentsWaitStrip { get; }
    Panel? AgentsTyping { get; }
    void ShowTyping(HexAgentChat chat, bool still = false);

    // SelfTest host helpers
    void ApplyPanelSizes(bool instantly = false);
    void CloseAll(HexDocument? except = null, bool onlySaved = false, bool keepPinned = false);
    void PressKeys(HexPointerScript test, string keys);
    void Shot(string name);
    bool ShotWritten(string name);
    void SemanticShot(HexPointerScript test, string name);
    float PreferredSide(float saved, float usual);
    float UsualLeft { get; }
    HexAgentPointer AgentPointer { get; }
    void SetInterfaceSize(float size, bool remember);
    Func<Vector2> FileRow(string name);
    UITreeItem FileRow(string file, int depth);
    (float Left, float Center, float Right) ColumnWidths(float width);
    List<float>? PerfFrames { get; set; }
}

/// <summary>Self-test entry point exposed by <see cref="ILinkModuleService"/> for <c>Hex.Dawn/Testing</c>.</summary>
internal interface ILinkTestSurface
{
    void RunSelfTest(string suiteName, HexPointerScript test);
    void TidyLinkTest();
}

/// <summary>Link service implemented in <c>Hex.Module.Link</c>.</summary>
internal interface ILinkModuleService : IDisposable
{
    bool LinkOn { get; }
    bool HasLinkItemOrServices { get; }
    bool HasLinkEditorNotices { get; }
    int LinkEditorNoticesCount { get; }
    bool HasLinkTalkPanel { get; }
    bool LinkTalkOpen { get; }
    int LinkPeersCount { get; }
    int LinkVersion { get; }
    string LinkData { get; }
    string LinkNameWanted { get; }
    HexLinkDevice? LinkDevice { get; }
    bool LinkBadgesShown { get; }
    bool LinkFleetShown { get; }
    float LinkBannerTall { get; }
    Panel? LinkBanner { get; }
    HexLinkRemoteCard? LinkRemoteOpen { get; set; }
    (string Device, int Place)? LinkAiQueuedAt { get; set; }

    void BuildLink();
    void ApplyLink(bool restart = false);
    void UpdateLink(float dt);
    void StopLink();
    void PostLink(Action action);
    void CloseLinkWindow();
    void FitLinkEditorNotices(float centerWidth);
    void MarkLinkEditorNotices();
    float FitLinkTalk(float room, float height);
    void AddLinkTalkMenu(Menu menu);
    void AddLinkMenu(Menu menu, string? path, bool includeClaims = true, bool includeHold = true);
    IReadOnlyList<Vector4>? LinkExplorerPresenceColors(string path);
    UINotification NotifyError(string message);
    UINotification NotifyDone(string message, params (string Label, Action Pressed)[] actions);
    string AiEditModelText(AiEditModel model);
    bool IsUnderLinkPrivateDraft(string path);
    bool TryGetPeerHandoff(string? activeDocumentPath, int caretLine, out string label, out Vector4? colour, out Action? follow);
    string? FindLinkedPeerName(string fingerprint);

    bool IsLinkLiveSaveInFlight(HexDocument open);
    bool TryLinkLiveApplyObservedDiskChange(HexDocument open, string path, string text);
    bool LinkLiveTrySave(HexDocument document, string path);
    bool HasLinkLiveDoc(HexDocument? open);
    IEnumerable<McpToolResult?> LinkLiveAgentWrite(JsonObject args, HexDocument open, string rawText, string newText, string done);

    void LinkClaimExplorerRow(UITreeItem row, string path);
    void LinkConflictCopyMark(UITreeItem row, string path);
    void LinkHoldExplorerMark(UITreeItem row, string path);
    string? LinkScopePrivateAgentCall(int caller, string name, JsonObject arguments);
    Task<string?>? LinkPreparePrivateAgentPath(int caller, string name, JsonObject arguments, CancellationToken cancel);
    McpToolResult? LinkClaimGuard(JsonObject args, IEnumerable<string> paths);
    string LinkEditNotes(string path);
    HexAnswer LinkSymbolLocations(HexCodeIndex index, JsonObject args);
    HexCodeIndex LinkAgentIndex(int? caller);
    string? LinkPrivateAgentRoot(int? caller);
    void LinkRememberPrivateTab(int caller, string tabTitle);
    HexMcpTool LinkHoldTool();
    IEnumerable<HexMcpTool> LinkTools();
    IEnumerable<HexMcpTool> LinkClaimTools();
    HexMcpTool LinkDeviceDiscoveryTool();
    Task<T> OnEditorForLink<T>(Func<T> run);
    HexLinkTabStamp LinkTabBeforeWrite(string full);
    bool LinkTakeIntoTab(string full, string text, HexLinkTabStamp before);
    List<(string Text, Action Picked)> LinkPaletteCommands();
    void LinkUpdateExplorerPresence(bool rowsOnly = false);
    void LinkExplorerFileMenu(ExplorerEntry entry, bool includeClaims = true);
    string? LinkRemoteTitle(HexDocument document);
    string? LinkLiveTooltip(HexDocument document);
    string? LinkRemoteTooltip(HexDocument document);
    IReadOnlyList<Vector4> LinkLiveTabColors(HexDocument document);
    void LinkClaimTab(HexDocument document, StripTab tab);
    void LinkHoldTabMark(HexDocument document, StripTab tab);

    // Agentic integration bridge
    long LinkFleetKey();
    long LinkRunsOnKey();
    bool LinkChatOnline(string deviceId);
    string LinkChatOfflineReason(string deviceName);
    bool LinkMaySteer(HexAgentChat? chat);
    bool? LinkCanCompose();
    bool LinkSendFromBox(string asked);
    bool LinkStopRemote(HexAgentChat? chat);
    void LinkRemoteTick();
    void DrawLinkBanner();
    void LinkSayGrantsMoved();
    bool DrawLinkRunsOn();
    float LinkFleetSections(StackPanel rows, List<Action<float>> refreshes, float inset = 10.0f);
    float LinkCardBadge(UIComponent root, HexLinkRemoteCard? remote, float y, out Badge? badge);
    string LinkStarterOf(HexLinkRemoteCard remote, string system, string startedHere);
    string LinkStarterTip(HexLinkRemoteCard remote, HexAgentChat chat);
    void OpenRemoteChat(HexLinkRemoteCard remote);
    Menu LinkRemoteMenu(HexLinkRemoteCard remote);
    bool LinkStartedHereContains(string deviceId, int chatId);
    bool HasLinkRunsOnPeer { get; }
    IReadOnlyList<HexLinkDevice> LinkRunsOnDevices();
    string LinkNameOf(string id, string fallback);
    string? LinkAgentFolder(HexAgentChat chat);
    void LinkPrepareAgent(HexAgentChat chat, HexLinkPrivateAgentStart request, Action launch);
    string? LinkPrivateAgentRequest(JsonObject args, out HexLinkPrivateAgentStart? prepare);
    void LinkStopAgentPreparation(HexAgentChat chat);
    void LinkHubMoved();
    void LinkPickRunsOn(string? deviceId);
    Vector4? LinkChatDimInk();
    Vector4 LinkChatReadableInk(Vector4 ink, bool chip = false);
    float LinkChatChipWidth(Badge chip);
    Panel ListSectionHead(string key, string title, int count, string flagText, UIBadgeTone flagTone, bool open, Action<bool> toggle, Func<Menu>? menu, float inset);
    string LinkAgentClaimFiles(JsonObject args);
    HexLinkPreApproval LinkRemotePreApproval(string deviceId);
    IEnumerable<string> LinkPlanOverlaps(HexAgentChat chat, HexAgentPlan plan);
    void RemovePrivateAgentRoot(int chatId);
    void MoveChatListFocus(Button from, int step, bool headOnly = false);
    IEnumerable<McpToolResult?> LinkClaimAgentMessage(JsonObject args);
    Vector4? LinkBadgeColour(UIBadgeTone tone);
    void ShowLinkWindow();
    HexLinkRemoteCard? LinkRemoteOf(HexAgentChat? chat);

    ILinkTestSurface Tests { get; }
}
