using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Hex.Core;
using Hex.Shell;
using Horizon.Engine;
using Horizon.Logging;
using Horizon.Platform;

namespace Hex.Dawn;

/// <summary>
/// Hex staying running between uses (the stay_running setting). The window's x puts the editor away whole, everything it
/// had going stopped and its scene thrown away, and leaves the engine with its device and the window, hidden, under an
/// empty scene that does nothing at all: no ticks, no frames, the memory given back. Starting Hex again (or a file or a
/// folder sent to it) makes a new editor in the same process, the device and the window already there and every bit of
/// code already loaded, and shows the window again. The pipe other starts talk down is the process's, see DawnScene.Remote.
/// </summary>
internal static unsafe partial class DawnResident
{
    private const string LoginAgentArgument = "--login-agent";
    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    private const string AppKit = "/System/Library/Frameworks/AppKit.framework/AppKit";
    private static TaskCompletionSource<string?>? loginCompletion;
    private static Dictionary<nint, nint>? priorReopenByClass;
    private static volatile bool asleep;

    // How the program makes the editor and hosts it with Dusk, and what the editor of a new start is made with
    private static Func<HexOptions, DawnScene>? make;
    private static HexOptions? options;

    // What other starts asked for while asleep, taken by the empty scene on its next tick
    private static readonly ConcurrentQueue<string> asked = new();

    /// <summary>What a start with the system says to find out whether a Hex is running, which nobody acts on.</summary>
    public const string PING = "ping";

    /// <summary>Whether Hex is asleep, its window hidden and no editor in it.</summary>
    public static bool Asleep { get => asleep; private set => asleep = value; }

    [SupportedOSPlatform("macos")]
    internal static bool TryForwardMacLogin(string[] args, out int exitCode)
    {
        exitCode = 0;
        if (!args.Contains(LoginAgentArgument))
            return false;

        string result;
        try
        {
            if (HexInstance.Tell(DawnScene.RemotePipe, PING))
                result = "Hex is already running.";
            else if (HexBundle.Root is { } bundle && NativeLibrary.TryLoad(AppKit, out _))
            {
                string? error = ForwardLaunch(bundle);
                exitCode = error is null ? 0 : 1;
                result = error ?? "Resident launch requested.";
            }
            else
            {
                exitCode = 1;
                result = "A Hex app bundle and AppKit are required.";
            }
        }
        catch (Exception error)
        {
            exitCode = 1;
            result = error.Message;
        }

        string line = $"{DateTimeOffset.Now:O} Hex login agent: {result}";
        try
        {
            Directory.CreateDirectory(HexBundle.LogFolder);
            File.AppendAllText(Path.Combine(HexBundle.LogFolder, "login-agent.log"), line + Environment.NewLine);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine(line);
        }
        return true;
    }

    [SupportedOSPlatform("macos")]
    private static string? ForwardLaunch(string bundle)
    {
        nint pool = objc_autoreleasePoolPush();
        try
        {
            nint workspace = Send(objc_getClass("NSWorkspace"), sel_registerName("sharedWorkspace"));
            nint configuration = Send(objc_getClass("NSWorkspaceOpenConfiguration"), sel_registerName("configuration"));
            nint url = Send(objc_getClass("NSURL"), sel_registerName("fileURLWithPath:"), NativeString(bundle));
            nint completion = MacCompletionBlock.Create((nint)(delegate* unmanaged[Cdecl]<nint, nint, nint, void>)&LaunchCompleted);
            if (workspace == 0 || configuration == 0 || url == 0 || completion == 0)
                return "Launch Services is unavailable.";

            SendBool(configuration, sel_registerName("setActivates:"), 0);
            SendBool(configuration, sel_registerName("setHides:"), 1);
            SendBool(configuration, sel_registerName("setCreatesNewApplicationInstance:"), 0);
            nint arguments = Send(objc_getClass("NSArray"), sel_registerName("arrayWithObject:"), NativeString(HexStartup.ARGUMENT));
            SendVoid(configuration, sel_registerName("setArguments:"), arguments);

            var pending = new TaskCompletionSource<string?>(TaskCreationOptions.RunContinuationsAsynchronously);
            Volatile.Write(ref loginCompletion, pending);
            OpenApplication(workspace, sel_registerName("openApplicationAtURL:configuration:completionHandler:"), url, configuration, completion);
            return pending.Task.Wait(TimeSpan.FromSeconds(5)) ? pending.Task.Result : "Launch Services timed out.";
        }
        finally
        {
            Volatile.Write(ref loginCompletion, null);
            objc_autoreleasePoolPop(pool);
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void LaunchCompleted(nint block, nint application, nint error)
    {
        try
        {
            string? message = error == 0 ? null : ReadString(Send(error, sel_registerName("localizedDescription")));
            Volatile.Read(ref loginCompletion)?.TrySetResult(message ?? (application == 0 ? "Launch Services did not open Hex." : null));
        }
        catch (Exception)
        {
            Volatile.Read(ref loginCompletion)?.TrySetResult("Launch Services returned an unreadable result.");
        }
    }

    /// <summary>The scene of a start with the system, asleep from the first, the pipe heard by it.</summary>
    public static Scene StartAsleep()
    {
        Asleep = true;
        DawnScene.Remote.Hear(Heard);
        return new DormantScene();
    }

    /// <summary>Set as the editor of a wake up is made, so it shows the window once it has something to show in it.</summary>
    public static bool Waking { get; set; }

    /// <summary>Set when Hex is explicitly restarting so closing the window exits the process instead of sleeping.</summary>
    public static bool ExitRequested { get; set; }

    /// <summary>Whether this run can go to sleep, the program having said how to make another editor.</summary>
    public static bool Possible => make is not null && !ExitRequested;

    /// <summary>Called once by the program, how a new editor is made (and hosted with Dusk), and with what.</summary>
    public static void Prepare(Func<HexOptions, DawnScene> makeEditor, HexOptions startedWith)
    {
        make = makeEditor;
        // A new editor starts on the workspace of last time, nothing of this start's command line
        options = startedWith with { Open = null, Files = null, Line = 0, Folder = null, WorkspaceFile = null, ResumeUpdate = false, Fresh = false, Browse = false, View = null, Console = null, Face = null };
    }

    /// <summary>
    /// Puts the editor away and Hex to sleep. Called by the editor on its own thread once it has stopped what it had going
    /// (see DawnScene.Unload). The window is hidden first, the swap to the empty scene throws the editor away.
    /// </summary>
    public static void Sleep(GameEngine engine)
    {
        Asleep = true;
        engine.WindowManager.Hide();
        DawnScene.Remote.Hear(Heard);

        // Dusk in the window goes as well, and with nothing hosting the two the editor isn't kept when it's left
        Hex.Shell.HexModes.Shutdown();
        engine.SceneManager.CollectAfterChange = false;
        engine.SetScene(new DormantScene(), null);
    }

    // A line from another start while asleep, from the pipe's thread
    private static void Heard(string line)
    {
        if (line == PING)
            return;
        asked.Enqueue(line);
        GameEngine.Instance?.WindowManager.Wake();
    }

    /// <summary>The empty scene's tick: whatever was asked wakes Hex with a new editor.</summary>
    internal static void Update(GameEngine engine)
    {
        if (Hex.Platform.HexUpdateShutdown.TakeRequest())
        {
            engine.WindowManager.Resume();
            engine.WindowManager.Close();
            return;
        }

        if (!asked.TryDequeue(out string? first) || make is null || options is null)
            return;

        HexOptions wake = options;
        List<HexLaunchFile> files = [];
        for (string? line = first; line is not null; line = asked.TryDequeue(out string? next) ? next : null)
        {
            string[] parts = line.Split('|');
            if (parts is ["folder", var folder, ..] && Directory.Exists(folder))
                wake = wake with { Folder = Path.GetFullPath(folder) };
            else if (parts is ["open", var path, ..] && path.Length > 0)
                files.Add(new HexLaunchFile(path, parts.Length > 2 && int.TryParse(parts[2], out int at) ? at : 0, parts.Length > 3 && int.TryParse(parts[3], out int across) ? across : 0));
        }

        if (files.Count > 0)
            wake = wake with { Open = files[^1].Path, Line = files[^1].Line, Files = [.. files] };

        Asleep = false;
        Waking = true;
        engine.WindowManager.Resume();
        engine.SceneManager.CollectAfterChange = false;
        engine.SetScene(make(wake), null);
    }

    /// <summary>
    /// The empty scene is in, the editor gone: the engine's application sleep from now on (WindowManager.Sleep), nothing
    /// ticking or drawing, the surface let go of and what memory can be given back. It hides the window again, which a
    /// start with the system never showed at all.
    /// </summary>
    internal static void Settled(GameEngine engine)
    {
        PlatformMacServices.InvokeOnMain(() =>
        {
            if (OperatingSystem.IsMacOS())
            {
                MacOpenDocuments.Install(Heard);
                MacOpenDocuments.SetTargetWakeup(() => Heard("show"));
                InstallMacReopen();
            }
            return true;
        });
        engine.WindowManager.Sleep();
    }

    [SupportedOSPlatform("macos")]
    private static void InstallMacReopen()
    {
        nint application = Send(objc_getClass("NSApplication"), sel_registerName("sharedApplication"));
        nint target = Send(application, sel_registerName("delegate"));
        if (target == 0)
            return;

        nint type = object_getClass(target);
        nint selector = sel_registerName("applicationShouldHandleReopen:hasVisibleWindows:");
        nint method = class_getInstanceMethod(type, selector);
        nint prior = method == 0 ? 0 : method_getImplementation(method);
        nint handler = (nint)(delegate* unmanaged[Cdecl]<nint, nint, nint, byte, byte>)&MacReopen;
        if (prior == handler)
            return;

        (priorReopenByClass ??= [])[type] = prior;
        string encoding = RuntimeInformation.ProcessArchitecture == Architecture.Arm64 ? "B@:@B" : "c@:@c";
        class_replaceMethod(type, selector, handler, encoding);

        // AppKit caches optional delegate selectors when the delegate is assigned. Refresh the cache while preserving
        // the same object and its SDL and Dock menu callbacks.
        nint setDelegate = sel_registerName("setDelegate:");
        Send(target, sel_registerName("retain"));
        try
        {
            SendVoid(application, setDelegate, 0);
            SendVoid(application, setDelegate, target);
        }
        finally
        {
            SendVoidNoArgs(target, sel_registerName("release"));
        }
        Log.Info("[Hex] Installed the macOS resident reopen handler on the app delegate.");
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static byte MacReopen(nint target, nint selector, nint application, byte visible)
    {
        try
        {
            if (Asleep)
            {
                Heard("show");
                Log.Info("[Hex] macOS reopen requested a window for resident Hex.");
                return 0;
            }

            for (nint type = object_getClass(target); type != 0; type = class_getSuperclass(type))
                if (priorReopenByClass?.TryGetValue(type, out nint prior) == true)
                    return prior == 0 ? (byte)1
                        : ((delegate* unmanaged[Cdecl]<nint, nint, nint, byte, byte>)prior)(target, selector, application, visible);
            return 1;
        }
        catch (Exception)
        {
            return 1;
        }
    }

    private static nint NativeString(string text) => StringWithUtf8(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), text);
    private static string? ReadString(nint text) => Marshal.PtrToStringUTF8(Send(text, sel_registerName("UTF8String")));

    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint objc_getClass(string name);

    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint sel_registerName(string name);
    [DllImport(ObjC)] private static extern nint objc_autoreleasePoolPush();
    [DllImport(ObjC)] private static extern void objc_autoreleasePoolPop(nint pool);
    [DllImport(ObjC)] private static extern nint object_getClass(nint instance);
    [DllImport(ObjC)] private static extern nint class_getSuperclass(nint type);
    [DllImport(ObjC)] private static extern nint class_getInstanceMethod(nint type, nint selector);
    [DllImport(ObjC)] private static extern nint method_getImplementation(nint method);
    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint class_replaceMethod(nint type, nint selector, nint implementation, string encoding);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint Send(nint receiver, nint selector);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint Send(nint receiver, nint selector, nint argument);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern void SendVoid(nint receiver, nint selector, nint argument);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern void SendVoidNoArgs(nint receiver, nint selector);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern void SendBool(nint receiver, nint selector, byte value);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint StringWithUtf8(nint receiver, nint selector, string text);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern void OpenApplication(nint receiver, nint selector, nint url, nint configuration, nint completion);
}

/// <summary>What's on screen while Hex sleeps, nothing, see DawnResident.</summary>
internal sealed class DormantScene : Scene
{
    private bool settled;

    public override void UpdateState(float dt)
    {
        base.UpdateState(dt);
        if (!settled)
        {
            settled = true;
            DawnResident.Settled(Engine);
        }

        DawnResident.Update(Engine);
    }
}
