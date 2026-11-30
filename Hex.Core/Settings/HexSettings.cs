using System.Globalization;

using Horizon.HIDL;
using Horizon.HIDL.Runtime;
using Horizon.Logging;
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

    /// <summary>Which skin the editor itself is drawn in (the flat one unless somebody fancies otherwise) and in which of its themes.</summary>
    public string EditorSkin = USUAL_SKIN, EditorTheme = USUAL_THEME;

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
    /// Whether the editor follows the system's light or dark appearance (a Mac's, Windows 11's) and its accent colour, see
    /// HexAppearance. On by default where <see cref="FollowsSystemByDefault"/> and off elsewhere, and a settings file that
    /// was there before the key existed has it written as off once (<see cref="PinFollowSystem"/>), so what a person
    /// already has is never changed under them. An explicit look or theme pick turns this off so the chosen theme takes effect.
    /// </summary>
    public bool ThemeFollowSystem = ThemeFollowSystemDefault(FollowsSystemByDefault);

    /// <summary>Whether this system follows its own appearance unless told otherwise: a Mac, and Windows 11 (build 22000 on).</summary>
    public static bool FollowsSystemByDefault => OperatingSystem.IsMacOS() || OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000);

    /// <summary>The default of following the system: on for a system that follows by default (<see cref="FollowsSystemByDefault"/>), off anywhere else.</summary>
    public static bool ThemeFollowSystemDefault(bool follows) => follows;

    /// <summary>
    /// Whether following the system has to be written as off into a settings file: on a system that follows by default,
    /// for a file that is there, when it was not decided before (<paramref name="decided"/>, a marker kept beside the
    /// file). A file that is not there is a new install and keeps the default, and nothing anywhere else has a default to
    /// keep off.
    /// </summary>
    public static bool ThemeFollowNeedsPin(bool follows, bool fileExists, bool decided) => follows && fileExists && !decided;

    /// <summary>
    /// Once, before the settings are read: a settings file of a system that follows by default that existed before the
    /// key did gets it written as off, so an install that was there stays as it was. Either way it is decided then, and a
    /// marker beside the file says so, since a file that keeps only what differs from the defaults can't (a fresh
    /// install's has no key either).
    /// </summary>
    public static void PinFollowSystem(string path, string? old = null)
    {
        string marker = path + ".appearance";
        try
        {
            bool follows = FollowsSystemByDefault;
            if (!follows || File.Exists(marker))
                return;

            if (ThemeFollowNeedsPin(follows, File.Exists(path) || old is not null && File.Exists(old), File.Exists(marker)))
            {
                var pinned = new HexSettings(path, old) { ThemeFollowSystem = false };
                if (pinned.Save() is not null)
                    return;
            }

            File.WriteAllText(marker, "decided\n");
        }
        catch (Exception e)
        {
            Log.Warning($"[Hex] couldn't keep the appearance as it was for {path}: {e.Message}");
        }
    }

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

    /// <summary>How quickly a word the wrap moves glides to its new line (CodeEditor.FlowRate), 0 to snap.</summary>
    public float WrapFlow = Horizon.UI.Components.CodeEditor.FLOW_RATE;

    /// <summary>
    /// The effects, none, subtle (the lights, and a burst of sparks on a save when the sparks are on) or all (sparks as it
    /// types too), see DawnScene.Effects. The glass and the caret's glide have switches of their own and don't wait on it.
    /// </summary>
    public string Effects = "none";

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

    /// <summary>
    /// High dynamic range / extended dynamic range output policy: auto uses EDR headroom when hardware supports it,
    /// on enables simulated/inspected headroom tooling, and off forces strict 1.0x SDR.
    /// </summary>
    public string HdrMode = "auto";

    /// <summary>Allowed values for <see cref="HdrMode"/>.</summary>
    public static readonly string[] HdrModes = ["auto", "on", "off"];

    /// <summary>The least and most <see cref="HdrHeadroomCap"/> goes to.</summary>
    public const float LEAST_HDR_HEADROOM_CAP = 1.0f, MOST_HDR_HEADROOM_CAP = 4.0f;

    /// <summary>Maximum specular/accent luminance headroom multiplier above SDR white (1.0x to 4.0x).</summary>
    public float HdrHeadroomCap = 2.5f;

    /// <summary>Whether EDR headroom automatically compresses back to 1.0x SDR on battery or Low Power Mode.</summary>
    public bool HdrBatterySdr = true;

    private static HexSettingRow[] HdrRows =>
    [
        Choice("hdr_mode", settings => settings.HdrMode, (settings, value) => settings.HdrMode = value, HdrModes),
        Number("hdr_headroom_cap", settings => settings.HdrHeadroomCap, (settings, value) => settings.HdrHeadroomCap = value, LEAST_HDR_HEADROOM_CAP, MOST_HDR_HEADROOM_CAP),
        Flag("hdr_battery_sdr", settings => settings.HdrBatterySdr, (settings, value) => settings.HdrBatterySdr = value)
    ];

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
        Flag("link_pair_biometrics", settings => settings.LinkPairBiometrics, (settings, value) => settings.LinkPairBiometrics = value),
        Flag(MAC_SYSTEM_MOMENTUM, settings => settings.MacSystemMomentum, (settings, value) => settings.MacSystemMomentum = value),
        Flag("spelling_system", settings => settings.SpellingSystem, (settings, value) => settings.SpellingSystem = value),
        Flag("taskbar_progress", settings => settings.TaskbarProgress, (settings, value) => settings.TaskbarProgress = value)
    ];

    /// <summary>
    /// Whether the effects that are on throw sparks, whether the caret glides, and whether the dialogs, menus, palette and
    /// side panels sit over a blur of what is behind them. New settings start in the Flat look; saved choices are read below.
    /// </summary>
    public bool EffectSparks, EffectMotion, EffectGlass;

    /// <summary>The effects of light, a glow under the caret, a spotlight under the pointer, rings off clicks, embers behind the pointer.</summary>
    public bool EffectCaretGlow, EffectSpotlight, EffectRipples, EffectTrail;

    /// <summary>The look picked last in the settings by its name (one of Hex's three or one of the user's), empty for none.</summary>
    public string Look = USUAL_LOOK;

    /// <summary>
    /// The looks the user saved, in the order they were made, each the visual settings it sets by their keys in this section
    /// (and terminal_theme for Dusk's). Hex.Shell's HexLooks is what reads and applies them.
    /// </summary>
    public readonly List<(string Name, Dictionary<string, IRuntimeValue> Values)> Looks = [];

    /// <summary>How thick the glass is, the popups' as they are and the sides' worked out of them (the engine's UIGlass.Clear to begin with, Hex.Shell's HexGlass draws it).</summary>
    public float GlassBlur = UIGlass.Clear.Blur, GlassClarity = UIGlass.Clear.Clarity, GlassBend = UIGlass.Clear.Bend;

    /// <summary>How quickly the UI moves (UICompositor.AnimationSpeed), 0 for no motion, and how long the caret glides for.</summary>
    public float UiAnimation = 1.0f, CaretGlide;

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
    /// Optional feature modules that can be switched off in Settings or omitted during installation. User-only, never
    /// workspace-scoped. See <see cref="Hex.Core.Modules.HexModules"/>.
    /// </summary>
    public bool ModuleLink = true, ModuleLocalAi = true, ModuleAgentic = true, ModuleNotebooks = true, ModuleDesigner = true;

    /// <summary>Syncs the optional module settings into <see cref="Hex.Core.Modules.HexModules"/>.</summary>
    public void ApplyModules()
    {
        Modules.HexModules.SetEnabled(Modules.HexModuleId.Link, ModuleLink);
        Modules.HexModules.SetEnabled(Modules.HexModuleId.LocalAi, ModuleLocalAi);
        Modules.HexModules.SetEnabled(Modules.HexModuleId.Agentic, ModuleAgentic);
        Modules.HexModules.SetEnabled(Modules.HexModuleId.Notebooks, ModuleNotebooks);
        Modules.HexModules.SetEnabled(Modules.HexModuleId.Designer, ModuleDesigner);
    }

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

    /// <summary>Whether F5 says what a file printed and declared in the console of the terminal page rather than the output.</summary>
    public bool RunToTerminal;

    /// <summary>Where netcoredbg is, empty to look for it (DawnScene.Debugging).</summary>
    public string DebuggerPath = string.Empty;
    public bool DebugJustMyCode = true;
    public readonly Dictionary<string, bool> ExceptionBreakpoints = new(StringComparer.Ordinal);

    /// <summary>Where each language server is, by its name in language_servers.hor, for one that isn't the file's command on the PATH.</summary>
    public readonly Dictionary<string, string> ServerPaths = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// What each language server is told beyond its catalog's settings, by its name, in the same shape (sections, then
    /// their keys), changed on its language's Settings page in the Language Servers window and laid over the catalog's
    /// as it starts.
    /// </summary>
    public readonly Dictionary<string, System.Text.Json.Nodes.JsonObject> ServerSettings = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Whether C#'s analyzersEnabled kept as true, what it was before Hex left it off, was moved to the new default once
    /// (HexLanguages.MoveOldAnalyzersDefault). Switched on after that, it stays on.
    /// </summary>
    public bool CSharpAnalyzersMoved;

    // The servers' own settings written the way the settings file has them, each server's an object of its sections
    internal HIDLObject ServerSettingsObject()
    {
        static IRuntimeValue Value(System.Text.Json.Nodes.JsonNode? node) => node switch
        {
            System.Text.Json.Nodes.JsonObject inside => Hidl(inside).ToValue(),
            System.Text.Json.Nodes.JsonArray items => new ListValue([.. items.Select(Value)]),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out bool flag) => Values.Bool(flag),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out double number) => new NumberValue((float)number),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out string? text) => new StringValue(text),
            _ => new StringValue(string.Empty)
        };

        static HIDLObject Hidl(System.Text.Json.Nodes.JsonObject json)
        {
            var made = new HIDLObject();
            foreach (var (key, node) in json.OrderBy(pair => pair.Key, StringComparer.Ordinal))
                made.Add(key, Value(node));
            return made;
        }

        var all = new HIDLObject();
        foreach (var (name, told) in ServerSettings.Where(pair => pair.Value.Count > 0).OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
            all.Add(name, Hidl(told));
        return all;
    }

    /// <summary>
    /// Which language the files of a glob are, VS Code's files.associations, "*.weird" to python. The most specific
    /// glob wins (CodeLanguages.SetAssociations), plaintext for none.
    /// </summary>
    public readonly Dictionary<string, string> FileAssociations = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// The default value of files.exclude in VS Code, the folders of other version controls and the litter of file browsers,
    /// gone from the explorer and from everything else.
    /// </summary>
    public static readonly string[] UsualFilesExclude = ["**/.git", "**/.svn", "**/.hg", "**/CVS", "**/.DS_Store", "**/Thumbs.db", "**/.vs"];

    /// <summary>
    /// The default value of search.exclude, what gets built and what package managers fetch, still in the explorer but not in
    /// quick open, Find in Files or the watcher. Old builds kept on purpose too.
    /// </summary>
    public static readonly string[] UsualSearchExclude = ["**/node_modules", "**/bin", "**/obj", "**/venv", "**/.venv", "**/__pycache__", "**/target",
        "**/dist", "**/.terraform", "**/.gradle", "**/.tox", "**/.pytest_cache", "**/Build History"];

    /// <summary>
    /// The globs of files.exclude and search.exclude (see HexExcludes). Each change is a new array and never one changed
    /// in place, a walk off the editor's thread goes by the one it started with.
    /// </summary>
    public string[] FilesExclude = UsualFilesExclude, SearchExclude = UsualSearchExclude;

    /// <summary>Whether the walk of the files leaves out what each .gitignore says as well, search.useIgnoreFiles.</summary>
    public bool SearchUseIgnoreFiles = true;

    /// <summary>Whether a file shown opens its folders in the explorer and picks its row there, explorer.autoReveal.</summary>
    public bool ExplorerAutoReveal = true;

    /// <summary>
    /// The language servers added in the settings, one a language, in the order they were added. One for a language
    /// language_servers.hor has a server for as well is used instead of that one (HexLanguages).
    /// </summary>
    public readonly List<HexAddedServer> AddedServers = [];

    /// <summary>Whether Hex looks for new versions of the language servers on GitHub, once a day as it starts.</summary>
    public bool ServerUpdates = true;

    /// <summary>When it last looked (UTC, round trip), empty for never.</summary>
    public string ServersChecked = string.Empty;

    /// <summary>The newest version of each server it found, and the versions that were said not to be offered again.</summary>
    public readonly Dictionary<string, string> ServerLatest = new(StringComparer.OrdinalIgnoreCase), ServerSkipped = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>The font the code is written in, a folder of Assets/fonts (hack), empty for the skin's (see DawnScene.CodeFont).</summary>
    public string CodeFont = "hack";
    public string BackdropImage = string.Empty;
    public float BackdropScale = 0.5f, BackdropAcross, BackdropUp, BackdropOpacity = 0.22f;

    /// <summary>The workspace file that was open last, empty for one that was never saved (kept in the settings folder instead).</summary>
    public string LastWorkspace = string.Empty;

    // The extensions that are switched off, by the name of their folder
    public readonly HashSet<string> DisabledExtensions = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Where the extensions that can be installed come from, a GitHub repository (owner/name, its main branch) or a folder
    /// on this machine laid out the same, a folder an extension.
    /// </summary>
    public string ExtensionCatalog = DEFAULT_CATALOG;

    /// <summary>The catalog Hex comes set to, the extensions of its own repository on GitHub.</summary>
    public const string DEFAULT_CATALOG = "bogzxo/hex-extensions";

    /// <summary>
    /// More places extensions are installed from beside <see cref="ExtensionCatalog"/>, each a GitHub repository
    /// (owner/name), a git repository by its URL or a folder on this machine. Listed in the order they were added, an
    /// extension that two of them have comes from the one higher up.
    /// </summary>
    public readonly List<string> ExtensionSources = [];

    /// <summary>Every place extensions come from, the catalog first and then the ones added after it.</summary>
    public IEnumerable<string> AllExtensionSources() =>
        new[] { ExtensionCatalog }.Concat(ExtensionSources).Where(source => source.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase);

    /// <summary>Whether Hex looks at the catalog for new versions of the extensions installed out of it, once a day as it starts.</summary>
    public bool ExtensionUpdates = true;

    /// <summary>When it last looked (UTC, round trip), empty for never.</summary>
    public string ExtensionsChecked = string.Empty;

    // The extensions that were installed out of the catalog, by the name of their folder, the ones offered updates
    public readonly HashSet<string> CatalogExtensions = new(StringComparer.OrdinalIgnoreCase);

    // What every extension was told on its page of the settings, by the name of its folder and then of the setting.
    // Kept for one that isn't there any more as well, it might come back
    public readonly Dictionary<string, Dictionary<string, IRuntimeValue>> ExtensionSettings = new(StringComparer.OrdinalIgnoreCase);

    private readonly string? path;

    private const string MAC_SYSTEM_MOMENTUM = "macos_system_momentum";
    private sealed record StartupRead(string Path, string? Old, DateTime Written, DateTime OldWritten,
        Dictionary<string, IRuntimeValue>? Sections, Dictionary<string, IRuntimeValue>? Values);
    private static StartupRead? startupRead;

    /// <summary>Reads the user setting before SDL starts and passes the parsed settings to the first settings load.</summary>
    public static bool PrepareMacSystemMomentum()
    {
        string path = Horizon.UI.Components.TerminalFiles.Settings();
        string old = Path.Combine(HexHost.ProgramFolder, FILE);
        try
        {
            DateTime written = File.GetLastWriteTimeUtc(path);
            DateTime oldWritten = File.GetLastWriteTimeUtc(old);
            var sections = Horizon.UI.Components.SettingsSections.Read(path);
            var values = ReadEditorSection(sections, old);
            startupRead = new StartupRead(path, old, written, oldWritten, sections, values);
            return values is null || Flag(values, MAC_SYSTEM_MOMENTUM, true);
        }
        catch (Exception e)
        {
            Log.Warning($"[Hex] Could not read the macOS momentum setting: {e.Message}");
            return true;
        }
    }

    private static Dictionary<string, IRuntimeValue>? ReadEditorSection(Dictionary<string, IRuntimeValue>? all, string? old)
    {
        if (all is not null && all.ContainsKey(Horizon.UI.Components.SettingsSections.EDITOR))
            return Horizon.UI.Components.SettingsSections.Section(all, Horizon.UI.Components.SettingsSections.EDITOR);
        return old is not null && File.Exists(old)
            ? Horizon.UI.Components.SettingsSections.ReadText(File.ReadAllText(old))
            : null;
    }

    /// <param name="path">Where it is kept, null for settings that are never read or written (the editor testing itself).</param>
    /// <param name="old">The file the editor's settings were in before they were a section of Hex's one, read when the section isn't there yet.</param>
    public HexSettings(string? path, string? old = null)
    {
        this.path = path;
        if (path is null)
            return;

        try
        {
            // The editor's section of Hex's settings file, the extensions' beside it, or the old file of its own
            Dictionary<string, IRuntimeValue>? all, values;
            if (startupRead is { } prepared && prepared.Path == path && (old is null || prepared.Old == old) &&
                ReferenceEquals(Interlocked.CompareExchange(ref startupRead, null, prepared), prepared) &&
                File.GetLastWriteTimeUtc(path) == prepared.Written &&
                (old is null || File.GetLastWriteTimeUtc(old) == prepared.OldWritten))
            {
                all = prepared.Sections;
                values = old is null && prepared.Old is not null ? ReadEditorSection(all, null) : prepared.Values;
            }
            else
            {
                all = Horizon.UI.Components.SettingsSections.Read(path);
                values = ReadEditorSection(all, old);
            }
            if (values is null)
                return;

            var byExtension = all is not null && all.ContainsKey(Horizon.UI.Components.SettingsSections.EDITOR)
                ? Horizon.UI.Components.SettingsSections.Section(all, Horizon.UI.Components.SettingsSections.EXTENSIONS)
                : null;

            userValues = new Dictionary<string, IRuntimeValue>(values, StringComparer.Ordinal);
            Apply(values);
            MigrateLocalAi();

            if (byExtension is null && values.TryGetValue("extension_settings", out var told) && told is ObjectValue inOld)
                byExtension = inOld.Properties;
            if (byExtension is not null)
            {
                foreach (var (id, its) in byExtension)
                {
                    if (its is ObjectValue settingsOf)
                        ExtensionSettings[id] = new Dictionary<string, IRuntimeValue>(settingsOf.Properties, StringComparer.OrdinalIgnoreCase);
                }
            }
        }
        catch (Exception e)
        {
            Log.Warning($"[Hex] {path} makes no sense and is left alone, the editor comes up as it is made: {e.Message}");
        }
    }

    /// <summary>
    /// Applies the editor settings from a section, the keys it has and nothing else. Once for the user settings, then
    /// again for the workspace settings over them.
    /// </summary>
    private void Apply(Dictionary<string, IRuntimeValue> values)
    {
        foreach (HexSettingRow row in Rows)
            row.Read(this, values);
    }

    internal static float ScrollSpeedOf(float value) => float.IsFinite(value) ? Math.Clamp(value, 0.25f, 5) : 1;

    private static float Number(Dictionary<string, IRuntimeValue> values, string key, float otherwise) =>
        values.TryGetValue(key, out var value) && value is NumberValue number ? number.Value : otherwise;

    private static bool Flag(Dictionary<string, IRuntimeValue> values, string key, bool otherwise) =>
        values.TryGetValue(key, out var value) && value is BooleanValue flag ? flag.Value : otherwise;

    /// <summary>The globs of a list as they're kept, trimmed, what isn't a text or is empty left out and each once.</summary>
    public static string[] Patterns(ListValue list) =>
        [.. list.Items.OfType<StringValue>().Select(item => item.Value.Trim()).Where(pattern => pattern.Length > 0).Distinct(StringComparer.Ordinal)];

    /// <summary>
    /// The columns of the rulers out of what was typed, "80, 120" being 80 and 120. Anything that isn't a whole number
    /// from 1 to 500 is dropped, so "abc, 90" is just 90, and the same column twice is once.
    /// </summary>
    public static int[] ParseRulers(string said)
    {
        var columns = new List<int>();
        foreach (string part in said.Split([',', ' ', ';'], StringSplitOptions.RemoveEmptyEntries))
        {
            if (int.TryParse(part, NumberStyles.None, CultureInfo.InvariantCulture, out int column) && column is >= 1 and <= 500 && !columns.Contains(column))
                columns.Add(column);
        }

        return [.. columns];
    }

    /// <summary>The rulers written the way the row shows them and the file keeps them, "80, 120".</summary>
    public static string RulersText(int[] columns) => string.Join(", ", columns);

    // Helper method to read an object of texts by name, what isn't text left out
    private static void Names(Dictionary<string, IRuntimeValue> values, string key, Dictionary<string, string> into)
    {
        if (!values.TryGetValue(key, out var value) || value is not ObjectValue named)
            return;

        foreach (var (name, said) in named.Properties)
        {
            if (said is StringValue { Value.Length: > 0 } text)
                into[name] = text.Value;
        }
    }

    // Helper method to read the language servers added in the settings, an object of them by their language
    private void ReadAddedServers(Dictionary<string, IRuntimeValue> values)
    {
        if (!values.TryGetValue("language_servers_added", out var value) || value is not ObjectValue added)
            return;

        static string[] Texts(ObjectValue of, string key) =>
            of.Properties.GetValueOrDefault(key) is ListValue list ? [.. list.Items.OfType<StringValue>().Select(item => item.Value)] : [];

        foreach (var (language, its) in added.Properties)
        {
            if (its is not ObjectValue server || server.Properties.GetValueOrDefault("command") is not StringValue { Value.Length: > 0 } command)
                continue;

            string name = server.Properties.GetValueOrDefault("name") is StringValue { Value.Length: > 0 } named ? named.Value : language;
            AddedServers.Add(new HexAddedServer(language, name, Texts(server, "extensions"), command.Value, Texts(server, "args")));
        }
    }

    // Helper method to write the added language servers, each its name, files, program and what it's started with
    private HIDLObject AddedServersObject()
    {
        static ListValue List(IEnumerable<string> texts) => new([.. texts.Select(text => (IRuntimeValue)new StringValue(text))]);

        var added = new HIDLObject();
        foreach (HexAddedServer server in AddedServers)
        {
            added.Add(server.Language, new HIDLObject()
                .Add("name", server.Name)
                .Add("extensions", List(server.Extensions))
                .Add("command", server.Command.Replace('\\', '/'))
                .Add("args", List(server.Arguments)));
        }

        return added;
    }

    // Helper method to write texts by name, in the order of their names
    private static HIDLObject Named(Dictionary<string, string> values, bool paths = false)
    {
        var named = new HIDLObject();
        foreach (var (name, value) in values.Where(pair => pair.Value.Length > 0).OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
            named.Add(name, paths ? value.Replace('\\', '/') : value);
        return named;
    }

    private HIDLObject ExceptionBreakpointsObject()
    {
        var filters = new HIDLObject();
        foreach (var (name, enabled) in ExceptionBreakpoints.OrderBy(pair => pair.Key, StringComparer.Ordinal)) filters.Add(name, enabled);
        return filters;
    }

    /// <summary>Writes the settings to their file. Says what went wrong if they couldn't be, null if they could.</summary>
    public string? Save()
    {
        string? text = Compose();
        return text is null ? null : Write(text);
    }

    /// <summary>Where the settings are kept, null for settings that are never written.</summary>
    public string? FilePath => path;

    private static readonly object WriteLock = new();

    /// <summary>
    /// Writes what <see cref="Compose"/> made, the part of a save that waits on the disk, safe on a thread of its own (one
    /// write at a time). Says what went wrong, null when it went well.
    /// </summary>
    public string? Write(string text)
    {
        if (path is null)
            return null;

        try
        {
            lock (WriteLock)
                DocumentFile.Write(path, text, new System.Text.UTF8Encoding(false));
            return null;
        }
        catch (Exception e)
        {
            return $"couldn't keep the settings for next time: {e.Message}";
        }
    }

    /// <summary>The text of the settings file as these settings would write it now, null for settings that are never written. Reads the settings, so on the thread that changes them.</summary>
    public string? Compose()
    {
        if (path is null)
            return null;

        var extensions = new HIDLObject();
        foreach (string id in ExtensionSettings.Where(told => told.Value.Count > 0).Select(told => told.Key).Order(StringComparer.OrdinalIgnoreCase))
        {
            var its = new HIDLObject();
            foreach (var (key, value) in ExtensionSettings[id].OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
                its.Add(key, value);
            extensions.Add(id, its);
        }

        // Only values that differ from their default. A setting the workspace overrides is written with the user value,
        // the workspace value never ends up in here
        var settings = new HIDLObject();
        foreach (var (key, value) in EditorValues())
        {
            // The languages files were set to by hand are a folder's, never the user's
            if (key == LANGUAGE_OVERRIDES)
                continue;

            IRuntimeValue? own = WorkspaceValues.ContainsKey(key) ? userValues.GetValueOrDefault(key) : value;
            if (own is not null && !IsUsual(key, own))
                settings.Add(key, own);
        }

        // What the file had that is no setting of this Hex's is written back as it was: a newer Hex's setting, or a key
        // somebody mistyped and would rather find again than have vanish. Only what the rows write was written, so one
        // save by an older Hex dropped every setting a newer one had added
        foreach (var (key, value) in userValues.OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            if (!IsKnown(key))
                settings.Add(key, value);
        }

        // the editor's and the extensions' sections of Hex's one settings file, the terminal's kept as it is
        return Horizon.UI.Components.SettingsSections.Write(path, (Horizon.UI.Components.SettingsSections.EDITOR, settings),
            (Horizon.UI.Components.SettingsSections.EXTENSIONS, extensions));
    }

    /// <summary>Every one of the editor's settings as it is now by its key, in the order the file has them.</summary>
    public Dictionary<string, IRuntimeValue> EditorValues()
    {
        var written = new HIDLObject();
        foreach (HexSettingRow row in Rows)
            row.Write(this, written);
        return written.ToValue().Properties;
    }
}
