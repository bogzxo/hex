using System.Runtime.InteropServices;

using Hex.Dawn;
using Hex.Dusk;
using Hex.Shell;

namespace Hex;

/// <summary>
/// Hex, one program and two of them. Started plainly it is Dawn, the editor (see DawnProgram for what it takes), started
/// with <c>--dusk</c> or as an exe called dusk it is Dusk, the terminal (see DuskProgram). Each says to Windows which it
/// is before its window is made, so the taskbar has a button and a pin for each.
/// <para>
/// A path on its own is what was dropped on Hex.exe (or typed after it), a file opened in Dawn and a folder opened as its
/// workspace, or for Dusk the folder its first terminal starts in. <c>--help</c> says all of that.
/// </para>
/// </summary>
internal static partial class Program
{
    [STAThread]
    public static int Main(string[] args)
    {
        if (OperatingSystem.IsMacOS() && DawnResident.TryForwardMacLogin(args, out int loginExitCode))
            return loginExitCode;

        // The roles with no window (HexRoles) touch no AppKit and no SDL video on the way, which is what keeps them off a Mac's
        // Dock: a bare executable that registers with the window server is an app with an icon that comes up and goes again.
        // Not even [NSApp setActivationPolicy:] is called for them, [NSApplication sharedApplication] registers the process itself
#if DEBUG
        // The guard over a Hex restarting into a build of itself, no window, see DevGuard
        if (args.Length > 0 && args[0] == DevGuard.ARGUMENT)
            return DevGuard.Run(args);
#endif

        // Said and left, what Hex asks of itself for the Agents panel (the local model runs this very program) and a person types
        if (args.Contains(Hex.Core.HexRoles.VERSION))
        {
            Console.WriteLine($"Hex {HexVersion.Label}");
            return 0;
        }

        // Everything Hex keeps (settings, backups, compiled shaders, the driver's pipeline cache) goes next to the exe,
        // before anything asks where. A copy carried about on a stick has it all with it
        // (not a Hex in a macOS .app, whose signature breaks if anything inside it is written: its files are in the user's Library)
        Horizon.Core.Platform.PlatformPaths.BesideProgram = !Hex.Core.HexBundle.Inside;

        // The guard an agent system runs before each of its own tools, which keeps the agent on Hex's harness. First of
        // all, since it's started for every shell command an agent runs and has to answer at once
        if (args.Contains("--harness-hook"))
            return Hex.Core.HexHarnessGuard.Run(args);

        // A heavy stdio server shared through the Hex an agent runs in (McpProxy), before --help or the bridge, which the
        // server's own command line after -- may look like
        if (Hex.Core.McpProxy.IsProxyMode(args))
            return Hex.Core.McpProxy.Run(args);

        // A terminal nobody picked a theme for is Solstice's own of Dusk, before any settings are read
        Horizon.UI.Components.TerminalSettings.UsualTheme = Hex.Core.HexSettings.USUAL_TERMINAL_THEME;

        // The local model as an agent of the Agents panel, JSON lines on stdin and stdout, no window: before the desktop's
        // platform (windows, keys, clipboard) and the clean-up of old files are set up, which it has no use for
        if (LocalAgentProgram.IsLocalAgentMode(args))
            return LocalAgentProgram.Run(args);

        // Hex is a desktop program, its windows, keys and clipboard are the desktop's
        Horizon.Platform.Desktop.DesktopPlatform.Install();

        // The old exe and dlls a build of Hex over itself moved aside go, see HexSelfBuild
        Hex.Core.Projects.HexSelfBuild.CleanUpSoon();

        if (args.Any(arg => arg is "--help" or "-h" or "-?" or "/?" or "/h"))
        {
            if (OperatingSystem.IsWindows())
                ToTheParentConsole();
            Console.WriteLine();
            Console.WriteLine(HELP);
            Console.Out.Flush();
            return 0;
        }

        // HIDL's language server on stdin and stdout, for an editor to start (VS Code, or Hex's own settings), no window
        if (args.Contains("--lsp"))
            return Hex.Core.HidlServer.Serve();

        // An explicit stdio entry point, regardless of the handles a host provides during discovery or startup.
        // A GUI with its server on is --window --mcp; --mcp-connect never starts a GUI.
        if (Hex.Core.McpBridge.IsBridgeMode(args))
            return Hex.Core.McpBridge.Run(args, Environment.ProcessPath ?? Path.Combine(AppContext.BaseDirectory, "Hex.exe"));

        // A picture opened from Explorer (--photo, or nothing but pictures while the Photos module is on) is Hex Photos,
        // a viewer of its own with a log of its own, nothing of the editor's loaded or started
        if (Hex.Photos.PhotoProgram.TryRun(args))
            return Environment.ExitCode;

        HexLog.Initialize(Hex.Core.HexBundle.Inside ? Hex.Core.HexBundle.LogFolder : AppContext.BaseDirectory);
        // Trace only after selecting Hex's logger. Tracing earlier creates the default logger,
        // which holds debug.log open and prevents Hex's single-file logger from writing it.
        Horizon.Core.Diagnostics.StartupTrace.Mark("main");

#if DEBUG
        // A debug console is opt-in, ordinary launches only open the editor or terminal window
        if (OperatingSystem.IsWindows() && Environment.GetEnvironmentVariable("HEX_CONSOLE") == "on")
            ConsoleForTheLog(args);
#endif

        // Started from the Dock or a desktop's launcher, the PATH a terminal would have, off this thread
        Horizon.Core.Processes.ProcessEnvironment.ImportLoginShell();

        // The terminal's components known to layouts before the first module is made, both modes have them
        Horizon.UI.Components.TerminalKinds.Register();
        if (OperatingSystem.IsMacOS()) Horizon.Platform.Desktop.DesktopWindow.MacSystemMomentum = Hex.Core.HexSettings.PrepareMacSystemMomentum();

        // No AI for this run, said before either mode is made so Dusk's selector has no Agentic on it either
        if (args.Contains(Hex.Core.HexAi.ARGUMENT, StringComparer.OrdinalIgnoreCase))
            Hex.Core.HexAi.Force();

        // Optional modules forced off for this run (--no-module link,notebooks) before either mode starts
        Hex.Core.Modules.HexModules.ApplyArguments(args);

        HexMode mode = HexIdentity.ModeOf(args, Environment.ProcessPath);
        HexIdentity.Claim(mode);

        string[] rest = [.. args.Where(arg => !arg.Equals("--dusk", StringComparison.OrdinalIgnoreCase))];
        rest = Dropped(rest, mode);

        // Either mode can swap to the other in its own window (Ctrl+Alt+Shift+D), each made the first time it's wanted
        DawnProgram.Other = DuskProgram.Scene;

        // The native self test posts keys to the desktop's own window, which only Hex.exe knows the platform of
        DawnProgram.NativeWindow = engine => engine.WindowManager.Host is Horizon.Platform.Desktop.DesktopHost desktop ? desktop.Window.Win32Handle : 0;
        DuskProgram.Other = DawnProgram.Scene;

        if (mode == HexMode.Dusk)
        {
            DuskProgram.Run(rest);
        }
        else
        {
            DawnProgram.Run(rest);
        }

        return Environment.ExitCode;
    }

    /// <summary>
    /// The paths on their own made into what Dusk takes, a folder <c>--cwd</c>. A path is what comes before the first
    /// option, so never an option's value (<c>--size 1600x900</c>). Dawn reads its own paths, anywhere in the line and
    /// with a line and column after them (see HexLaunch), so for it the arguments are left as they are.
    /// </summary>
    private static string[] Dropped(string[] args, HexMode mode)
    {
        if (mode == HexMode.Dawn)
            return args;

        int first = Array.FindIndex(args, arg => arg.StartsWith('-'));
        if (first < 0)
            first = args.Length;

        string? folder = null;
        foreach (string path in args[..first])
        {
            string full;
            try
            {
                full = Path.GetFullPath(path.Trim('"'));
            }
            catch (Exception)
            {
                continue;
            }

            if (Directory.Exists(full))
                folder ??= full;
        }

        string[] kept = args[first..];
        return folder is not null && !kept.Contains("--cwd") ? [.. kept, "--cwd", folder] : kept;
    }

    /// <summary>
    /// A Release Hex is a window with no console of its own, so the help goes to the one it was typed into. It has no
    /// standard out at all then, which .NET calls redirected (asking Console.IsOutputRedirected was why --help printed
    /// nothing), so it's the handle itself that's looked at. One that's there is a pipe or a file and is left be.
    /// </summary>
    private static void ToTheParentConsole()
    {
        nint output = GetStdHandle(STD_OUTPUT_HANDLE);
        if (output != 0 && output != -1)
            return;
        if (!AttachConsole(ATTACH_PARENT_PROCESS))
            return;

        // The console it's on now, written to straight, the std handles a GUI exe starts with stay empty after attaching
        var handle = new Microsoft.Win32.SafeHandles.SafeFileHandle(CreateFileW("CONOUT$", GENERIC_WRITE, FILE_SHARE_WRITE, 0, OPEN_EXISTING, 0, 0), true);
        if (handle.IsInvalid)
            return;
        Console.SetOut(new StreamWriter(new FileStream(handle, FileAccess.Write)) { AutoFlush = true });
    }

    /// <summary>
    /// A console for a Debug Hex's log when it was started with none to inherit and nowhere else for its output to go,
    /// from Explorer or a shortcut, the way it always had one. The manifest says detached so a console isn't made for
    /// every start, the bridge of an MCP client and the default terminal's -Embedding start among them, both of which
    /// handed their console to Dusk and left a stray one about.
    /// </summary>
    private static void ConsoleForTheLog(string[] args)
    {
        if (args.Any(arg => arg is "--mcp" or "--lsp" or "-Embedding" or "/Embedding") || GetConsoleWindow() != 0)
            return;

        nint output = GetStdHandle(STD_OUTPUT_HANDLE);
        if (output == 0 || output == -1)
            AllocConsole();
    }

    [LibraryImport("kernel32.dll")]
    private static partial nint GetConsoleWindow();

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AllocConsole();

    private const int ATTACH_PARENT_PROCESS = -1, STD_OUTPUT_HANDLE = -11;
    private const uint GENERIC_WRITE = 0x40000000, FILE_SHARE_WRITE = 0x2, OPEN_EXISTING = 3;

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AttachConsole(int processId);

    [LibraryImport("kernel32.dll")]
    private static partial nint GetStdHandle(int which);

    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CreateFileW(string name, uint access, uint share, nint security, uint disposition, uint flags, nint template);

    private const string HELP = """
        Hex, Dawn the editor and Dusk the terminal, one program.

          Hex [file...] [folder] [options]       Dawn, the files opened and the folder as its workspace
          Hex --dusk [folder] [options]          Dusk, its first terminal started in the folder

        Dropping files or a folder on Hex.exe is the same as naming them. A file goes to the Dawn that's running
        already when there is one, unless --window says to open a window of its own.

        Dawn
          --open <file>            a file to open (what a path on its own is)
          --line <n>               the line to put the caret on in it
          --folder <folder>        a folder to open as the workspace (what a folder on its own is)
          --window                 a window of its own rather than the Dawn that's running
          --mcp-connect            MCP stdio bridge to an existing editor only; never opens a window
          --harness-hook           Claude Code's PreToolUse hook, turns a shell search of the workspace back to Hex's tools
          --mcp                    MCP stdio bridge, starts one editor if needed; --window --mcp opens the editor with its server
          --view <design|code|table>  which view a file comes up in
          --face <dawn|noon>       start in the editor or in Agentic, the agents' face (the one the workspace was left in otherwise)
          --no-ai                  this run without any of the agents, No AI whatever the settings say
          --no-module <id[,...]>   disable optional modules for this run (link, local_ai, agentic, notebooks, designer)
          --link                   Hex Link on for this run whatever the settings say, this Hex linked to the ones it paired with
          --link-port <n>          the port Link listens on for this run, the link_port setting's otherwise
          --workspace <folder>     where layouts go when nobody says otherwise
          --scale <n>              how big the UI is drawn, 1 as it comes
          --size <w>x<h>           the window's size, maximised otherwise
          --check <file...>        check that layouts load and come back out the same, say so, and leave
          --selftest [part...]     click through the editor and say what works, --exit to leave after

        Hex Photos
          --photo <picture>        the picture in Hex Photos, the picture viewer (what a picture on its own is while
                                   its module is on); a Hex Photos that's running shows it
          --window                 a window of its own rather than the Hex Photos that's running

        Dusk
          --dusk                   Dusk rather than Dawn (an exe called dusk.exe is Dusk too)
          --cwd <folder>           the folder the first terminal starts in (what a folder on its own is)
          --profile <id>           which shell the first terminal is
          --window                 a window of its own rather than a tab of the Dusk that's running
          --scale <n>              how big the UI is drawn
          --size <w>x<h>           the window's size
          --selftest [part...]     go through the terminal and say what works, --exit to leave after

        HIDL
          --lsp                    HIDL's language server on stdin and stdout, for an editor to start, no window

        Agents (MCP)
          --mcp                    started by an MCP client, the way in to the Hex that has the folder open (one is
                                   started when none has), stdin and stdout the client's. Typed at a prompt or with
                                   --window, Dawn with its MCP server on whatever the settings say
          --folder <folder>        with --mcp, the folder it's for, where it was started otherwise

        Both keep their settings in the settings folder next to Hex.exe. Inside either, Ctrl+Shift+P is everything
        there is to do, and in Dusk, tui typed at a prompt lists the programs with a screen of their own.
        """;
}
