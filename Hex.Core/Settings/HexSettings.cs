using Horizon.UI.Drawing;

namespace Hex.Core;

/// <summary>
/// What the editor is set to and keeps from one run to the next, the look of itself, how its panels were dragged
/// and how it helps with lining things up. Kept as the editor section of the user settings, settings.hor in the settings
/// folder next to the executable (hex_settings.hor next to the exe is the legacy file, read when that has none). The
/// Settings window (File, Settings) is where they are changed, the panels save their own sizes as they are let go of.
/// A missing or invalid file means every setting has its default value. Only values that differ from their default are
/// written, so the file shows what somebody changed. Workspace settings of the open folder override these, see
/// HexSettings.Workspace.
/// </summary>
internal sealed partial class HexSettings
{
    public const string FILE = "hex_settings.hor";

    /// <summary>The grids there are to snap to, 0 being none.</summary>
    public static readonly float[] Grids = [0.0f, 2.0f, 4.0f, 8.0f, 16.0f];

    /// <summary>
    /// What Hex comes in: the flat skin in Solstice for the editor and Solstice's own theme of Dusk for the terminal,
    /// which is the Solstice look (HexLooks). The one place they're said, the settings window's reset and whether a row
    /// reads as changed go by these too.
    /// </summary>
    public const string USUAL_SKIN = "flat", USUAL_THEME = "solstice", USUAL_TERMINAL_THEME = "solstice_dusk", USUAL_LOOK = "Solstice";

    /// <summary>How wide the lists on the left and the properties on the right were dragged, 0 for as their layout has them.</summary>
    public float LeftWidth, RightWidth;

    /// <summary>How wide Agentic's fleet and its Details were dragged, 0 for the widths Agentic has by itself.</summary>
    public float NoonFleetWidth, NoonContextWidth;

    /// <summary>How tall the list of layers and the panel under the editor were dragged, 0 for what the editor works out by itself.</summary>
    public float LayersHeight, PanelHeight;

    /// <summary>Whether the side bar, the panel under the editor and the properties were put away.</summary>
    public bool SideBarHidden, PanelHidden, PropertiesHidden;

    /// <summary>Whether the panel under the editor was folded down to its tabs by its chevron.</summary>
    public bool PanelCollapsed = true;

    /// <summary>What positions and sizes land on a multiple of when something is dragged in the canvas, 0 for anywhere.</summary>
    public float Snap;

    /// <summary>
    /// How big the whole of the editor is drawn, its bars, menus, panels and every word in them, 1 for 100%. On top of the
    /// scale the system has for the screen (150% on a laptop Windows scales by that), so 100% is the size every other
    /// program on that screen is. The code's zoom and the terminal's font come on top of this again.
    /// </summary>
    public float InterfaceSize = 1.0f;

    /// <summary>The least and the most <see cref="InterfaceSize"/> goes to.</summary>
    public const float LEAST_INTERFACE_SIZE = 0.75f, MOST_INTERFACE_SIZE = 2.0f;

    /// <summary>How big the code is drawn against the rest of the editor, 1 for the size it comes at.</summary>
    public float CodeZoom = 1.0f;

    /// <summary>Shared mouse-wheel scrolling distance throughout Dawn and Dusk, relative to the default.</summary>
    public float ScrollSpeed = 1.0f;

    /// <summary>Middle-mouse scrolling speed throughout Dawn and Dusk, relative to the default.</summary>
    public float MiddleScrollSpeed = 1.0f;

    /// <summary>Whether what is selected in the canvas can be dragged bigger by its edges.</summary>
    public bool CanvasHandles = true;

    /// <summary>Whether the editor starts with the layout that was worked on last.</summary>
    public bool ReopenLast;

    /// <summary>Whether Dawn shows the release summary after an update.</summary>
    public bool WhatsChangedOnUpdate = true;

    /// <summary>
    /// Persistent Process: closing the window puts the editor away and leaves Hex asleep with its graphics device and its
    /// window hidden, so starting it again makes the editor in a moment. File, Exit quits for real.
    /// </summary>
    public bool PersistentProcess;

    /// <summary>Whether the persistent process starts asleep with the system, so Hex is ready from the first start.</summary>
    public bool PersistentAtLogin;

    /// <summary>
    /// On a Mac, whether the menus are in the system's menu bar along the top of the screen and not in the window's title bar.
    /// Nothing anywhere else has a menu bar of the system's, so it is not looked at there.
    /// </summary>
    public bool MacNativeMenu = true;

    /// <summary>
    /// The picture behind the code (see DawnScene.Backdrop), whether it's there, which (empty for the girl that comes with
    /// Hex), how big against its pixels, how far from the bottom right corner it is, along and up, and how much of it shows.
    /// </summary>
    public bool BackdropOn;

    /// <summary>Whether wrapped code runs round what is drawn in the picture instead of over it (see CodeEditor.BackdropShape).</summary>
    public bool BackdropWrap = true;

    /// <summary>Whether the picture is behind Dusk's terminals as well, see Dusk's Backdrop.</summary>
    public bool BackdropTerminal;

    /// <summary>Where the picture is behind Dusk's terminals and how big, its own place and size and not the code's.</summary>
    public float TerminalBackdropScale = 0.5f, TerminalBackdropAcross, TerminalBackdropUp;

    /// <summary>How wide the picture is behind the code and behind the terminals against its own shape, 1 for the shape it has.</summary>
    public float BackdropStretch = 1.0f, TerminalBackdropStretch = 1.0f;

    /// <summary>How narrow and how wide the picture can be stretched against its own shape.</summary>
    public const float LEAST_STRETCH = 0.25f, MOST_STRETCH = 4.0f;

    /// <summary>How far the wrapped code keeps off what is drawn in the picture, in the editor's pixels, round every edge.</summary>
    public float BackdropWrapMargin = 8.0f;

    /// <summary>The font the code is written in, a folder of Assets/fonts (hack), empty for the skin's (see DawnScene.CodeFont).</summary>
    public string CodeFont = "hack";
    public string BackdropImage = string.Empty;
    public float BackdropScale = 0.5f, BackdropAcross, BackdropUp, BackdropOpacity = 0.22f;

    /// <summary>How quickly a word the wrap moves glides to its new line (CodeEditor.FlowRate), 0 to snap.</summary>
    public float WrapFlow = Horizon.UI.Components.CodeEditor.FLOW_RATE;

    /// <summary>
    /// How many pixels Hex is drawn with, the engine's render scale (WindowManager.Scaling). auto lets the screen decide
    /// (a dense tablet draws fewer), native is a pixel for every pixel, manual is <see cref="RenderScalePercent"/> of
    /// them. The UI stays at the window's own pixels unless <see cref="RenderComposition"/> says whole_frame, and as Hex
    /// is nearly all UI that's the one that saves the GPU anything, at the price of softer text.
    /// </summary>
    public string RenderScale = "auto", RenderUpscaler = "cas", RenderComposition = "native_ui";

    /// <summary>
    /// How the edges of letters are smoothed: auto (ClearType's subpixels where Windows draws them on a screen under
    /// 150%, grey elsewhere and on Retina), subpixel always, or grayscale always (the same in every screenshot).
    /// </summary>
    public string TextSmoothing = "auto";

    /// <summary>The share of each side drawn with a manual render scale, 25 to 100, and how hard CAS sharpens, 0 to 1.</summary>
    public float RenderScalePercent = 75.0f, RenderSharpness = 0.0f;

    /// <summary>The least and most <see cref="HdrHeadroomCap"/> goes to.</summary>
    public const float LEAST_HDR_HEADROOM_CAP = 1.0f, MOST_HDR_HEADROOM_CAP = 4.0f;

    /// <summary>Maximum specular/accent luminance headroom multiplier above SDR white (1.0x to 4.0x).</summary>
    public float HdrHeadroomCap = 2.5f;

    /// <summary>
    /// Which haptic pulses a trackpad gives: none, the snaps and detents (a split grip reaching its centre, a guide lining up),
    /// or every one. The engine's PlatformHaptics.Policy follows it.
    /// </summary>
    public string Haptics = "snaps";

    /// <summary>Allowed values for <see cref="Haptics"/>.</summary>
    public static readonly string[] HapticsChoices = ["off", "snaps", "all"];

    /// <summary>The engine's haptic policy for a <see cref="Haptics"/> value, the snaps for anything it doesn't know.</summary>
    public static Horizon.Platform.HapticPolicy HapticPolicyOf(string value) => value switch
    {
        "off" => Horizon.Platform.HapticPolicy.Off,
        "all" => Horizon.Platform.HapticPolicy.All,
        _ => Horizon.Platform.HapticPolicy.Snaps
    };

    /// <summary>The most frames a second Hex draws: as many as the display shows, or held to 60 or 30.</summary>
    public string FrameRate = "display";

    /// <summary>Allowed values for <see cref="FrameRate"/>.</summary>
    public static readonly string[] FrameRates = ["display", "60", "30"];

    /// <summary>Whether a task or build finishing while Hex isn't the app in front posts a system notification.</summary>
    public bool NotifyTaskFinished = true;

    /// <summary>Whether an agent finishing or failing while Hex isn't the app in front posts a system notification.</summary>
    public bool NotifyAgentFinished = true;

    /// <summary>Whether the terminal under the editor comes up when an agent runs a command in it. Off, agents' commands run out of sight.</summary>
    public bool AgentsRevealTerminal;

    /// <summary>Whether approving a Link pairing that grants more than viewing asks for Touch ID or Windows Hello first, where there is one.</summary>
    public bool LinkPairBiometrics = true;

    /// <summary>On a Mac, whether a trackpad's flick keeps scrolling by the system's own momentum rather than Hex's glide.</summary>
    public bool MacSystemMomentum = true;

    /// <summary>Whether spelling is checked by the system's own spell checker where there is one, rather than Hex's word list.</summary>
    public bool SpellingSystem = true;

    /// <summary>On Windows, whether the taskbar button shows the progress of a running task or build.</summary>
    public bool TaskbarProgress = true;

    /// <summary>
    /// Whether a key is one of the native work's settings above, which the settings window and MCP read and set through
    /// their rows (<see cref="ValueOf"/>, <see cref="TryApply"/>) rather than a case of their own each.
    /// </summary>
    public static bool IsNativeKey(string key) => Array.IndexOf(NativeKeys, key) >= 0;

    private static readonly string[] NativeKeys = [.. NativeRows.Select(row => row.Key)];

    // The settings of the native work on a Mac and on Windows, declared here up front so the packages that read them
    // share one file of settings (docs/macos-native-plan-2.md, docs/windows-native-plan.md)
    private static HexSettingRow[] NativeRows =>
    [
        Choice("haptics", settings => settings.Haptics, (settings, value) => settings.Haptics = value, HapticsChoices),
        Choice("frame_rate", settings => settings.FrameRate, (settings, value) => settings.FrameRate = value, FrameRates),
        Flag("notify_task_finished", settings => settings.NotifyTaskFinished, (settings, value) => settings.NotifyTaskFinished = value),
        Flag("notify_agent_finished", settings => settings.NotifyAgentFinished, (settings, value) => settings.NotifyAgentFinished = value),
        Flag("agents_reveal_terminal", settings => settings.AgentsRevealTerminal, (settings, value) => settings.AgentsRevealTerminal = value),
        Flag("link_pair_biometrics", settings => settings.LinkPairBiometrics, (settings, value) => settings.LinkPairBiometrics = value),
        Flag(MAC_SYSTEM_MOMENTUM, settings => settings.MacSystemMomentum, (settings, value) => settings.MacSystemMomentum = value),
        Flag("spelling_system", settings => settings.SpellingSystem, (settings, value) => settings.SpellingSystem = value),
        Flag("taskbar_progress", settings => settings.TaskbarProgress, (settings, value) => settings.TaskbarProgress = value)
    ];

    /// <summary>Whether saving throws a shower of sparks when decorative effects are on.</summary>
    public bool EffectSparks;

    /// <summary>The effects of light, a glow under the caret, a spotlight under the pointer, rings off clicks, embers behind the pointer.</summary>
    public bool EffectCaretGlow, EffectSpotlight, EffectRipples, EffectTrail;

    /// <summary>How thick the glass is, the popups' as they are and the sides' worked out of them (the engine's UIGlass.Clear to begin with, Hex.Shell's HexGlass draws it).</summary>
    public float GlassBlur = UIGlass.Clear.Blur, GlassClarity = UIGlass.Clear.Clarity, GlassBend = UIGlass.Clear.Bend;

    /// <summary>How long the caret glides, in seconds. Zero makes it jump immediately.</summary>
    public float CaretGlide;

    /// <summary>
    /// Whether what a hand does gets to the screen as soon as it can (the engine's WindowManager.LowLatency): the newest
    /// tick shown as it is, and frames many times a second while something is typed, clicked or dragged. Off as it comes,
    /// it costs the GPU frames nobody sees.
    /// </summary>
    public bool LowLatency;

    /// <summary>How many columns wide a tab is and a level of indentation, 1 to 16.</summary>
    public int TabSize = 4;

    /// <summary>Whether Tab and indenting put in spaces rather than a tab.</summary>
    public bool InsertSpaces = true;

    /// <summary>Whether a file that is opened is indented the way it already is, tabs or so many spaces, rather than as set here.</summary>
    public bool DetectIndentation = true;

    /// <summary>Whether the code has its lines numbered down the left and guides down its indentation.</summary>
    public bool LineNumbers = true, IndentGuides = true;

    /// <summary>Whether a project's .editorconfig files have the last word on how its files are indented.</summary>
    public bool UseEditorConfig = true;

    /// <summary>The columns a faint line is drawn down the code at, VS Code's rulers, none to begin with.</summary>
    public int[] Rulers = [];

    /// <summary>Where the spaces and tabs are drawn, none, selection, boundary (leading and trailing) or all.</summary>
    public string RenderWhitespace = "selection";

    /// <summary>How the caret is drawn, line, block or underline.</summary>
    public string CursorStyle = "line";

    /// <summary>How long an arrow key is held before the caret goes quicker, in seconds, 0 for never, and how many times a second it moves then.</summary>
    public float CaretFastAfter = 1.0f, CaretFastRate = 80.0f;

    /// <summary>Whether the lines the top of the code is inside of stay held at the top as it scrolls.</summary>
    public bool StickyScroll = true;

    /// <summary>Whether Ctrl+S has the file's language server format it before it's written, when the server can.</summary>
    public bool FormatOnSave;

    /// <summary>Whether native language servers format statement endings and new lines as they are typed.</summary>
    public bool FormatOnType = true;

    /// <summary>Whether a file of code loses the spaces at the ends of its lines and gets a newline at its end when saved.</summary>
    public bool TrimWhitespace = true, FinalNewline;

    /// <summary>Whether a file of code saves itself once typing in it stops for this many seconds.</summary>
    public bool AutoSave;
    public float AutoSaveDelay = 1.0f;

    /// <summary>Whether long lines of code are wrapped at the edge of the editor (Alt+Z).</summary>
    public bool WrapCode;

    /// <summary>Whether the line the caret is on says faintly at its end who last changed it and when, git blame.</summary>
    public bool GitBlame = true;

    /// <summary>Whether Hex uses its Git integration and background repository checks.</summary>
    public bool GitEnabled = true;

    /// <summary>Whether the code is drawn small down the right of the editor, a slider over what's in sight.</summary>
    public bool Minimap = true;

    /// <summary>Whether the names of parameters and the like are written faintly in among the code, inlay hints.</summary>
    public bool SpellCheck;
    public string SpellCheckLanguage = string.Empty;
    public bool InlayHints = true;

    /// <summary>Whether a declaration has how many places use it written small over it, Visual Studio's code lens.</summary>
    public bool CodeLensReferences = true;

    /// <summary>Whether names are coloured by what they are (a class, a field, a parameter), from the language servers and from HIDL itself.</summary>
    public bool SemanticHighlighting = true;

    /// <summary>Whether the keys are Visual Studio's where they differ from VS Code's (Ctrl+- back, Ctrl+K Ctrl+D formats), the Visual Studio look turns it on.</summary>
    public bool VisualStudioKeys;

    /// <summary>
    /// Whether Visual Studio's keys were ever turned on or off, or kept as they were when a folder with a solution
    /// offered them. Until then such a folder offers them once.
    /// </summary>
    public bool VisualStudioKeysChosen;

    /// <summary>The steps of the welcome's Getting started seen to from it, by name and a comma between.</summary>
    public string WelcomeDone = string.Empty;

    /// <summary>Whether Getting started was folded to its one line with Hide.</summary>
    public bool WelcomeChecklistHidden;

    /// <summary>
    /// The groups and sections of the chat lists the person folded or opened, a linked device's group and its Running and
    /// Finished sections, as HexChatListFolds keeps them ("key=0;key=1"). Kept for the machine, not the workspace, a
    /// device being the same whichever workspace is open.
    /// </summary>
    public string AgentsListFolds = string.Empty;

    /// <summary>The colours C# is shown in, resharper, visual_studio, or skin for whatever the skin has.</summary>
    public string CSharpColors = "resharper";

    /// <summary>
    /// Whether agents can drive Hex over MCP, its server up on a pipe only this user on this machine can open. On as it
    /// comes, so an agent started anywhere on the machine finds the harness without a trip to the settings, and only the
    /// user's own settings switch it, never a folder's (see WorkspaceKeys), so a repository somebody cloned can't change it.
    /// </summary>
    public bool McpServer = true;

    /// <summary>
    /// Whether Hex Link is on: this Hex listening for the devices it has paired with, dialling them, and found on the
    /// LAN when <see cref="LinkDiscoverable"/> says so (docs/hex-link-plan.md). Off as it comes, nothing listens until the
    /// person turns it on, and like <see cref="McpServer"/> it's the user's own settings alone that switch it, never a
    /// folder's, so a repository somebody cloned can't open the door.
    /// </summary>
    public bool Link;

    /// <summary>The TCP port Link listens on, 47833 unless somebody changes it.</summary>
    public int LinkPort = DefaultLinkPort;
    public const int DefaultLinkPort = 47833;

    /// <summary>What this device is called to the others, empty for the machine's own name.</summary>
    public string LinkName = string.Empty;

    /// <summary>Whether, while Link is on, this Hex says it's here on the LAN (mDNS) so others can find it to pair.</summary>
    public bool LinkDiscoverable = true;

    /// <summary>Allow public addresses for Link connections and pairing.</summary>
    public bool LinkAllowPublic;

    /// <summary>Whether the user approved requesting a router mapping for the public listener.</summary>
    public bool LinkMapPublicPort;

    /// <summary>Whether Link Chat opens by itself when a message arrives while its panel is closed.</summary>
    public bool LinkTalkOpenOnMessage = true;

    /// <summary>What an invite grants unless changed: work_together (see and change files) or use_agents (also use this device's AI agents). The last choice in an invite is kept.</summary>
    public string LinkInviteRights = "work_together";

    /// <summary>The colour this device picked for itself on Link, #rrggbb, empty for the one its id gives it. Only it sets it.</summary>
    public string LinkColour = string.Empty;

    /// <summary>Absolute local workspace roots that opt out of Link's default operating system file exclusions.</summary>
    public string[] LinkSystemFileFolders = [];

    /// <summary>
    /// Whether Hex is without its agents, No AI. Agentic, the Agents panel, the chats and the extensions that are agent
    /// systems never made, and the MCP server's tools about agents left out of it (see HexAi). Read as the editor
    /// starts, so a change takes a restart.
    /// </summary>
    public bool NoAi;

    /// <summary>
    /// Whether a chat a usage or session limit stopped is started again by itself once the limit has reset, told to carry
    /// on, so agentic work left running goes on without anybody there. On unless turned off.
    /// </summary>
    public bool AgentsResumeAfterLimit = true;

    /// <summary>
    /// How many seconds after a chat finished (done, nothing unread, nothing waiting on the person) it settles by itself
    /// into the lists' Finished group, 0 for never (only when the person settles it).
    /// </summary>
    public int AgentsAutoSettleSeconds = 30;

    /// <summary>
    /// Where the agents' data is kept (chats, pictures, temporary and scratch files), empty for the data folder's agents
    /// folder. The user's own setting only, a folder's settings and agents can't change it. See <see cref="HexData.UseAgentFolder"/>.
    /// </summary>
    public string AgentDataFolder = string.Empty;

    /// <summary>
    /// Whether Don't show again was pressed on the card Agentic puts up while the server is off, saying what switching
    /// it on saves.
    /// </summary>
    public bool McpHintQuiet;

    /// <summary>Whether the workspace's repositories are fetched from their remotes every few minutes, for behind to be known.</summary>
    public bool GitAutoFetch = true;

    /// <summary>How many minutes go between those fetches.</summary>
    public float GitAutoFetchInterval = 3.0f;

    /// <summary>
    /// How a pull brings the branch up to date, default for however git config has it, merge, rebase, or ff_only for only
    /// when it can just move along.
    /// </summary>
    public string GitPullMode = "default";

    /// <summary>
    /// The GitHub account git signs in as, for a machine with more than one where the credential helper would otherwise ask
    /// which every time it is used. Empty leaves it to git.
    /// </summary>
    public string GitAccount = string.Empty;

    /// <summary>Whether a sync asks before it pulls and pushes, VS Code's git.confirmSync.</summary>
    public bool GitConfirmSync = true;

    /// <summary>What a commit with nothing staged does, ask whether to stage everything first, always just do it, or never.</summary>
    public string GitSmartCommit = "ask";

    /// <summary>How long a commit's summary is best kept to, and past how many characters a line is too long to show whole.</summary>
    public int GitSubjectLength = 50, GitLineLength = 72;
}
