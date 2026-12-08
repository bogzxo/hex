using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Git;
using Hex.Shell;

using Horizon.Engine;
using Horizon.Graphics;
using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Scripting;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

/// <summary>Tabs of Noon's middle column, shared between Noon and self-tests.</summary>
internal enum HexNoonStage { Chat, Inbox, Changes, Plan }

/// <summary>Live mutable view of Agentic chats exposed across the host boundary for tests and Link orchestration.</summary>
internal interface IAgentChatList : IReadOnlyList<HexAgentChat>
{
    void Add(HexAgentChat chat);
    bool Remove(HexAgentChat chat);
}

/// <summary>Focusable agent card control shared across Agentic and Link UI/tests.</summary>
internal interface IAgentCardFocusable
{
    HexAgentChat Chat { get; }
    Button Button { get; }
    Label? Title { get; }
}

/// <summary>Rendered card root and width-fitting callback shared between Agents/Noon and Link device chat sections.</summary>
internal sealed record HexAgentCardView(UIComponent Root, Action<float> Refresh);

/// <summary>Remote chat identity on a linked device, shared between Link fleet/chat UI and Agentic cards/banner.</summary>
internal sealed record HexLinkRemoteCard(string DeviceId, string DeviceName, int Id);

/// <summary>Private worktree start parameters passed from Agentic chat/MCP launch into Link worktree preparation.</summary>
internal sealed record HexLinkPrivateAgentStart(string? Folder, Guid? Inherited, string Family, string[] Repositories);

/// <summary>Host callbacks provided by <see cref="DawnScene"/> into <c>Hex.Module.Agentic</c>.</summary>
internal interface IAgenticHost
{
    DawnContext Context { get; }
    GameEngine Engine { get; }
    UICompositor Stage { get; }
    StatusBar StatusBar { get; }
    HexFrame Frame { get; }
    UIGlass? AcrylicPopup { get; }
    UISkin? Skin { get; }
    bool Glassy { get; }
    bool AgenticEnabled { get; }
    HexFace Face { get; }
    HexSide Side { get; set; }
    bool BodyVisible { get; }
    bool TabsDirty { get; set; }
    bool TreeDirty { get; set; }
    Label TreeTitle { get; }
    MenuBar Menu { get; }
    bool Split { get; }
    bool LayoutTools { get; }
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
    string BrowseDirectory { get; }
    string TestFolder { get; }
    List<float>? PerfFrames { get; set; }
    Func<UIModule, UIRect, Vector4>? McpHighlight { get; }
    int AgentKeysPressing { get; }
    bool AnySideResizing { get; }
    bool SavingQuietly { get; set; }
    Vector4 ErrorColor { get; }
    Vector4 DimColor { get; }
    UIDialogHost DialogHost { get; }
    bool McpHostRunning { get; }
    Panel? LinkBanner { get; }
    SettingsPage? ActiveSettingsPage { get; }
    Panel? WelcomePanel { get; }
    bool WelcomeWanted { get; set; }
    IReadOnlyList<DawnScene.WelcomeSizing> WelcomeSizes { get; }
    Panel? PlainPage { get; }
    (HexSplitter? Left, HexSplitter? Right) Splitters { get; }
    UIDialog? TextDialog { get; }
    Notifications Toasts { get; }
    HexTicks WorkTicks { get; }
    HexTicks LateTicks { get; }
    HexTicks PanelTicks { get; }
    long[] WeighedStretches { get; }
    int HorizonAgentsWorking { get; }
    long HorizonAgentFailedUntil { get; set; }
    HexHorizon? HorizonLine { get; }
    float UsualLeft { get; }
    HexAgentPointer AgentPointer { get; }
    HexMcpTools McpTools { get; }

    // Panel / shell integration
    StackPanel Root { get; }
    Panel Top { get; }
    Panel Left { get; }
    TabPanel Bottom { get; }
    Panel Body { get; }
    UIComponent? ModeToggle { get; }
    TreeView SideTree { get; }
    ScrollPanel TreeScroll { get; }

    // Commands, faces, editing & dialogs
    bool MarkdownShown { get; }
    void WarmMarkdownGrammarOnce();
    void WriteMarkdown(StackPanel into, string markdown, string language, List<NotebookPicture>? pictures = null, JsonObject? attachments = null, bool tools = true, bool append = false);
    void FitWritten(StackPanel written, float width, float zoom = 1.0f, bool keepWidth = false);
    NotebookPicture? RenderedPicture(JsonNode data, Func<float, GraphicPixels> render, List<NotebookPicture> pictures, bool zoomed, string? fallback = null, bool mathInk = false, bool keepDense = true, bool deferUntilVisible = false);
    void SetPictureDensity(NotebookPicture picture, JsonNode data, Func<float, GraphicPixels> render, float density);
    void FreeOutputPicture(Texture picture);
    void ReleaseNotebookPictures(List<NotebookPicture> pictures);
    float PictureDensity(bool zoomed);
    bool IsAgentPictureUsedExternally(Texture texture);

    void ShowFace(HexFace face);
    void SwitchFace(HexFace face);
    void UseFaceTheme();
    void ShowSide(HexSide side);
    void ApplyView();
    void Save();
    void CloseNow();
    bool Open(string path);
    void OpenAt(string path, int line, int column);
    void Undo();
    void ShowSettings(string? page = null);
    void ShowDocument(HexDocument document);
    void PickLook(HexLook look);
    string Relative(string path);
    string McpPath(string path);
    void QueueMcp(HexMcpCall call);
    bool McpWanted { get; }
    bool StartMcp();
    void PostLink(Action action);
    void AskText(string title, string message, string start, string go, Action<string> answered, (int From, int To)? selected = null);
    void Ask(Task<string?> asked, Action<string> picked);
    void InvokeFitProbe();
    void SaveSettings();
    void DressChrome();
    void WarmFaces();
    void RevealSetting(string key);
    void CloseDocument(HexDocument document);
    void OpenDiff(string path, string kind, string title, GitDiffText diff, int line);
    void RevealInExplorer(string path);
    void DeclareTicks();
    void ShowLeftPanel(bool show);
    void RebuildTree();
    void ReleaseTextureLater(Texture texture);
    void OpenInBrowser(string url);
    void PrepareEditor(HexDocument document);
    void SetCode(HexDocument into, string text, bool fresh);
    void ApplyPanelSizes(bool instantly = false);
    void CloseAll(HexDocument? except = null, bool onlySaved = false, bool keepPinned = false);
    void CloseSettings();
    HexDocument? OpenDocument(string path);
    HexDocument NewDocument();
    void PressKeys(HexPointerScript test, string keys);
    McpServer MakeMcpServer(string? tag);
    void StopMcp();
    void SetInterfaceSize(float size, bool remember);
    void UseEditorSkin(string name, string? theme, bool save, bool followSystem = true);
    void Shot(string name);
    void SemanticShot(HexPointerScript test, string name);
    void NotifyAgentsChanged();
    void CountHorizonAgents();
    string? GitRepositoryBaseline(string path);
    float MotionFor(float seconds);
    string? NoonThemeOf(UISkinChoice? skin, string theme);
    string OneLine(string text, int most);
    string FitText(string text, float scale, float width, bool bold = false);
    HexAgentChat? CreateMirrorStandIn(int id, string agent);
    bool StartLocalMcpServer();
    bool LinkPreparePrivateAgent(HexAgentChat chat, string? folder, string family, string[] repositories, Guid? inherited, Action launch);

    // Link integration bridge (Phase 3A <-> 3B)
    bool LinkOn { get; }
    int LinkVersion { get; }
    string LinkData { get; }
    string LinkNameWanted { get; }
    HexLinkDevice? LinkDevice { get; }
    HexLinkRemoteCard? LinkRemoteOf(HexAgentChat? chat);
    bool LinkBadgesShown { get; }
    bool LinkFleetShown { get; }
    long LinkFleetKey();
    long LinkRunsOnKey();
    float LinkBannerTall { get; }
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
    string? LinkPrivateAgentRequest(JsonObject args, out string? folder, out Guid? inherited, out string family, out string[] repositories);
    void LinkStopAgentPreparation(HexAgentChat chat);
    void LinkHubMoved();
    IEnumerable<McpToolResult?> LinkClaimAgentMessage(JsonObject args);
    IReadOnlyList<string> McpWorkspaceFolders();
    Vector4? LinkBadgeColor(UIBadgeTone tone);
    HexLinkRemoteCard? LinkRemoteOpen { get; set; }
    void ShowLinkWindow();
    void DressWindow(WindowPanel window);
    void ShowSpellingMenu(CodeEditor editor, Vector2 point);
    void RunNoonSideDragTest(HexPointerScript test);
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
}

/// <summary>Stateless Agentic helpers callable from <c>Hex.Dawn</c> without a controller instance.</summary>
internal interface IAgenticStaticOps
{
    HexAgentLimit ParseLimit(ObjectValue obj);
    Vector4? ToolColour(string tool, UIPalette palette);
}

/// <summary>Test inspection &amp; driving surface exposed by <see cref="IAgenticModuleService"/> for <c>Hex.Dawn/Testing</c>.</summary>
internal interface IAgenticTestSurface
{
    Panel NoonView { get; }
    Panel NoonFleet { get; }
    StackPanel NoonFleetRows { get; }
    ScrollPanel NoonFleetScroll { get; }
    Label NoonFleetSummary { get; }
    Panel NoonCenter { get; }
    Panel NoonContext { get; }
    ScrollPanel NoonContextScroll { get; }
    Button[] NoonTabButtons { get; }
    Badge[] NoonTabCounts { get; }
    float NoonWait { get; set; }
    bool NoonNarrow { get; }
    bool NoonFleetOpened { get; }
    int NoonStageIndex { get; set; }
    TextBox NoonFleetFilter { get; }
    Button NoonFleetBack { get; }
    (HexSplitter? Fleet, HexSplitter? Context) NoonSplitters { get; }
    Panel AgentsView { get; }
    ScrollPanel AgentsScroll { get; }
    Panel AgentsList { get; }
    StackPanel AgentsListRows { get; }
    ScrollPanel AgentsListScroll { get; }
    Panel AgentsCompose { get; }
    CodeEditor AgentsInput { get; }
    Button AgentsSend { get; }
    Button AgentsStop { get; }
    Button AgentsHistory { get; }
    Button AgentsNew { get; }
    Button AgentsHarness { get; }
    StackPanel AgentsOptions { get; }
    Label AgentsSubtitle { get; }
    IReadOnlyDictionary<int, int> HubWaiting { get; }
    long HubVersion { get; }
    int AgentChatsMade { get; set; }
    float AgentsWait { get; set; }
    string AgentsOptionsDrawn { get; set; }
    long AgentsListDrawn { get; set; }
    long NoonFleetDrawn { get; set; }
    bool AgentsListOpen { get; set; }
    Panel? AgentsWaitStrip { get; }
    Panel? PictureFull { get; }
    Panel? AgentsTyping { get; }
    IAgentChatList MutableChats { get; }
    IReadOnlySet<HexAgentChat> AgentsStarting { get; }
    object? AgentDraftContext { get; }
    void SetAgentDraftContext(string path, int version, int line, int column, int endLine, int endColumn, string source);
    string AgentDraftPrompt(string instruction);
    string? AgentDraftCaption();
    void RequestAgent(string kind);
    void ShowHarnessSaved();
    void ShowFleet(bool shown);
    string NoonTabLabel(int stageIndex);
    List<HexAgentChat> FleetShownChats();
    List<HexAgentChat> ChatsInOrderChats();
    string ChatStateWord(HexAgentChat chat);
    void DeliverMail(HexAgentChat target, HexAgentChat? from, string kind, string text, bool directive = false, string? fromName = null, bool allowStopped = true);
    void PickNoonStage(int stageIndex);
    void TriggerPlanAdd(string text);
    void SetPlanFilter(int filterIndex);
    void TogglePlanDoneShown(bool shown);
    void SelectAgentPicked(string? agentId);
    string? AgentPicked { get; set; }
    bool TryGetAgentRun(string id);
    int ExtensionAgentRunsCount { get; }
    bool AnyActiveRunMatching(Func<string, bool> agentPredicate);
    bool IsAgentRunBusy(HexAgentChat chat);
    void AddStartingChat(HexAgentChat chat);
    void RemoveStartingChat(HexAgentChat chat);
    void DrawAgentsList();
    void DrawAgentOptions();
    void InvalidateAgentsList();
    void InvalidateNoonFleet();
    void InvalidateAgentOptions();
    void CloseAgentChat(HexAgentChat chat);
    bool HasHubMail(HexAgentChat chat, string needle);
    void ShowPictureFull(string path);
    UIComponent? GraphicStrip(string output);
    void ReleaseChatSvgPictures(UIComponent? row = null);
    void ShowTyping(HexAgentChat chat, bool still = false);
    bool SayMcpHint { get; set; }
    int McpHintsSaid { get; }
    void ForgetMcpHintSaid();
    void ReviewAgentChanges();
    void SettleAgentChanges(bool accept);
    void UndoAgentReject();
    void RunSelfTest(string suiteName, HexPointerScript test);
    void RunAgentMcpTest(HexPointerScript test, Action<string, JsonObject?, float> ask);
}

/// <summary>Agentic service (Agents sidebar panel, Noon face, Hub, MCP agent tools, Pointer) implemented in <c>Hex.Module.Agentic</c>.</summary>
internal interface IAgenticModuleService : IDisposable
{
    bool HasAgentHub { get; }
    IReadOnlyList<HexAgentSession> Sessions { get; }
    IReadOnlyList<HexAgentChat> Chats { get; }
    HexAgentChat? CurrentChat { get; set; }
    HexHubSnapshot HubSnapshot { get; }
    UIComponent? AgentsViewComponent { get; }
    UIComponent? NoonViewComponent { get; }
    CodeEditor? AgentsInputEditor { get; }
    Panel? AgentsComposePanel { get; }
    float AgentsComposeTall { get; }
    StackPanel? AgentsOptionsRow { get; }
    Button? AgentsStopButton { get; }
    Label? AgentsPlaceholderLabel { get; }
    ScrollPanel? AgentsScrollPanel { get; }
    Panel? AgentsListPanel { get; }
    StackPanel? AgentsListRowsPanel { get; }
    ScrollPanel? AgentsListScrollPanel { get; }
    ScrollPanel? NoonFleetScrollPanel { get; }
    StackPanel? NoonFleetRowsPanel { get; }
    bool IsChatStarting(HexAgentChat chat);
    void AddStartingChat(HexAgentChat chat);
    void RemoveStartingChat(HexAgentChat chat);
    void InvalidateAgentOptions();
    void InvalidateAgentsList();
    void InvalidateNoonFleet();

    void BuildAgent();
    void BuildAgentsItem();
    void RegisterCommands();
    void EnsureAgentsPanel();
    void ApplyAgenticModule();
    void UpdateAgent();
    void UpdateAgentsPanel(float dt);
    void UpdateNoon(float dt);
    void UpdateChatsKept(float dt);
    void UpdateAgentData(float dt);
    void BringBackChats();
    void KeepChats();
    void FlushChatsKept();
    void StopSubsystems();
    void Unload();

    void ShowAgentsPanel();
    void EnsureNoon();
    void ShowNoon();
    void HideNoon();
    void DressNoon(UISkin skin, Vector4 card, float inset, float radius, bool glassy);
    void DressNoonAcrylic(Vector4 card, Vector4 navigation, bool acrylic);
    void DressNoonBackdrop(Vector4 side, Vector4 card, float fallback);
    void FitNoon();
    void NextNeedingMe();
    int AgentsWanting();
    void DrawAgentsItem();

    HexAgentChat? ChatById(int id);
    int? ResolveChatTag(string? tag);
    string? ScopeViolationFor(int caller, string toolName, JsonObject arguments);
    IReadOnlySet<string>? ToolsetsForChat(int caller);
    (int Id, string Name)[] RunningOtherChats(int? exceptCaller);
    void OpenAgentChat(HexAgentChat chat);
    void ShowDraftOf(HexAgentChat? chat);
    void NewAgentChat();
    void DeliverMail(HexAgentChat target, HexAgentChat? from, string kind, string text, bool directive = false, string? fromName = null, bool allowStopped = true);
    void PublishAgentStatuses();
    void RememberAsked(string asked);
    void PlaceAgentsList();
    HexAgentCardView AgentCardOf(HexAgentChat chat, int step, bool closable, bool quiet = false, bool rail = false, HexLinkRemoteCard? remote = null, HexAgentApprovalStatus? approval = null, bool waiting = false);

    IEnumerable<HexMcpTool> GetAgenticMcpTools();
    void OnMcpToolStarted(int caller, string name, JsonObject arguments);
    void RecordSystemLimit(string system, HexAgentLimit limit);
    bool IsExtensionPictureInUse(Texture texture);
    void OpenSession(int session);
    void TickOffscreen();

    bool RenameAgentCardByKey();
    void AddAgentMenu(Menu menu);
    void ForgetAgentHint(HexDocument document);
    bool AnyRequestWaiting();
    void WriteDevResumeState(JsonObject resume, int? caller);
    void StopAllRunsForRestart();
    void ReadDevResumeState(JsonObject resume, List<HexAgentChat> carryOn);
    bool TryCarryOnDevChat(HexAgentChat chat, string prompt, string note, out bool waitingForExtension);
    void PlaceAgentsView(bool shown);
    void PlaceNoonGrips(UIRect window, Vector4 accent, bool skinned, Vector4? restSeam = null);
    void OnFleetPicked();
    void OnSkinChanged(UISkin skin);
    (bool AnyReady, string[] ReadyNames, string[] AllNames) WelcomeAgentSystems();
    void ObserveEditBaselines(IEnumerable<(string Path, string Was)> baselines);

    IAgenticTestSurface Tests { get; }
}
