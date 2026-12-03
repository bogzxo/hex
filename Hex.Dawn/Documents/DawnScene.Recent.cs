using System.Numerics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Text;

using Horizon.Engine;
using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// The layouts that were worked on last, kept in a file in the settings folder next to the editor between runs.
internal sealed partial class DawnScene
{
    // Where it keeps the layouts that were worked on last (one path a line, the latest first), and how many of them
    private const string RECENT_FILE = "hex_recent.txt";
    private const int MAX_RECENT = 8;

    /* The layouts that were worked on last */

    private static string RecentPath => HexFiles.Kept(RECENT_FILE);

    // The editor testing itself or checking layouts starts out the same every time, and leaves nothing behind
    private bool testRecent;

    private bool KeepsRecent => !options.SelfTest && options.Check.Length == 0;

    private List<string> ReadRecent()
    {
        if (!KeepsRecent || !File.Exists(RecentPath))
            return [];

        try
        {
            // Only the ones that are still there
            return [.. File.ReadAllLines(RecentPath).Where(line => line.Length > 0 && File.Exists(line)).Distinct().Take(MAX_RECENT)];
        }
        catch (Exception)
        {
            // Not knowing what was open last time is no reason not to start
            return [];
        }
    }

    /// <summary>Helper to note a layout as the one that was worked on last, which puts it at the top of the list.</summary>
    private void Remember(string path)
    {
        // Quick open's lead keeps every file, testing itself too, only in memory then
        RememberOpened(path);

        if ((!KeepsRecent && !(options.SelfTest && testRecent)) || SameDirectory(path, EDITOR_LAYOUT))
            return;

        string full = Path.GetFullPath(path);
        recent.RemoveAll(known => string.Equals(known, full, PlatformPaths.Comparison));
        recent.Insert(0, full);

        if (recent.Count > MAX_RECENT)
            recent.RemoveRange(MAX_RECENT, recent.Count - MAX_RECENT);

        WriteRecent();

        if (!options.SelfTest && OperatingSystem.IsMacOS())
        {
            NotifyMacRecentDocument(full);
            IndexMacSpotlightRecentFile(full);
        }
    }

    private const string RECENT_OBJC = "/usr/lib/libobjc.A.dylib";
    private const string RECENT_LIBSYSTEM = "/usr/lib/libSystem.B.dylib";

    private static nint recentMainQueue;
    private static int recentMainQueueInit;

    /// <summary>Notifies macOS <c>NSDocumentController.sharedDocumentController.noteNewRecentDocumentURL:</c> on the AppKit main thread.</summary>
    [SupportedOSPlatform("macos")]
    private static unsafe void NotifyMacRecentDocument(string fullPath)
    {
        if (string.IsNullOrWhiteSpace(fullPath))
            return;

        try
        {
            if (RecentSendByte(RecentGetClass("NSThread"), RecentSel("isMainThread")) != 0)
            {
                NoteRecentDocumentOnMain(fullPath);
                return;
            }

            nint queue = GetRecentMainQueue();
            if (queue == 0)
                return;

            GCHandle handle = GCHandle.Alloc(fullPath);
            RecentDispatchAsyncF(queue, GCHandle.ToIntPtr(handle), &NoteRecentDocumentCallback);
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            // AppKit / libSystem unavailable.
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void NoteRecentDocumentCallback(nint context)
    {
        if (context == 0)
            return;

        GCHandle handle = GCHandle.FromIntPtr(context);
        try
        {
            if (OperatingSystem.IsMacOS() && handle.Target is string path)
                NoteRecentDocumentOnMain(path);
        }
        catch (Exception)
        {
            // Never let exceptions escape an unmanaged GCD callback.
        }
        finally
        {
            if (handle.IsAllocated)
                handle.Free();
        }
    }

    [SupportedOSPlatform("macos")]
    private static unsafe void NoteRecentDocumentOnMain(string fullPath)
    {
        nint pool = RecentAutoreleasePoolPush();
        try
        {
            nint controllerClass = RecentGetClass("NSDocumentController");
            nint urlClass = RecentGetClass("NSURL");
            if (controllerClass == 0 || urlClass == 0)
                return;

            nint controller = RecentSend(controllerClass, RecentSel("sharedDocumentController"));
            if (controller == 0)
                return;

            nint nsPath = RecentCreateNSString(fullPath);
            if (nsPath == 0)
                return;

            nint url = RecentSendObj(urlClass, RecentSel("fileURLWithPath:"), nsPath);
            if (url != 0)
                RecentSendVoidObj(controller, RecentSel("noteNewRecentDocumentURL:"), url);
        }
        finally
        {
            RecentAutoreleasePoolPop(pool);
        }
    }

    [SupportedOSPlatform("macos")]
    private static nint GetRecentMainQueue()
    {
        if (Volatile.Read(ref recentMainQueueInit) != 0)
            return recentMainQueue;

        nint queue = 0;
        if (NativeLibrary.TryLoad(RECENT_LIBSYSTEM, out nint lib))
            NativeLibrary.TryGetExport(lib, "_dispatch_main_q", out queue);

        recentMainQueue = queue;
        Volatile.Write(ref recentMainQueueInit, 1);
        return queue;
    }

    [SupportedOSPlatform("macos")]
    private static unsafe nint RecentCreateNSString(string text)
    {
        int byteCount = Encoding.UTF8.GetByteCount(text);
        Span<byte> buffer = byteCount < 512 ? stackalloc byte[byteCount + 1] : new byte[byteCount + 1];
        Encoding.UTF8.GetBytes(text, buffer);
        buffer[byteCount] = 0;
        fixed (byte* ptr = buffer)
            return RecentSendBytes(RecentGetClass("NSString"), RecentSel("stringWithUTF8String:"), ptr);
    }

    [DllImport(RECENT_OBJC, EntryPoint = "objc_getClass")]
    private static extern nint RecentGetClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(RECENT_OBJC, EntryPoint = "sel_registerName")]
    private static extern nint RecentSel([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(RECENT_OBJC, EntryPoint = "objc_autoreleasePoolPush")]
    private static extern nint RecentAutoreleasePoolPush();

    [DllImport(RECENT_OBJC, EntryPoint = "objc_autoreleasePoolPop")]
    private static extern void RecentAutoreleasePoolPop(nint pool);

    [DllImport(RECENT_OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint RecentSend(nint receiver, nint selector);

    [DllImport(RECENT_OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint RecentSendObj(nint receiver, nint selector, nint arg);

    [DllImport(RECENT_OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte RecentSendByte(nint receiver, nint selector);

    [DllImport(RECENT_OBJC, EntryPoint = "objc_msgSend")]
    private static extern unsafe nint RecentSendBytes(nint receiver, nint selector, byte* bytes);

    [DllImport(RECENT_OBJC, EntryPoint = "objc_msgSend")]
    private static extern void RecentSendVoidObj(nint receiver, nint selector, nint arg);

    [DllImport(RECENT_LIBSYSTEM, EntryPoint = "dispatch_async_f")]
    private static extern unsafe void RecentDispatchAsyncF(nint queue, nint context, delegate* unmanaged[Cdecl]<nint, void> work);

    private void ForgetRecent()
    {
        recent.Clear();
        WriteRecent();
    }

    private void WriteRecent()
    {
        FillRecentMenu();
        foreach (WelcomeSizing sizing in welcomeSizes)
            FillWelcomeRecent(sizing);

        if (!KeepsRecent)
            return;

        try
        {
            File.WriteAllLines(RecentPath, recent);
        }
        catch (Exception e)
        {
            Say(Said("recent.keep_failed", ("message", e.Message)), error: true);
        }
    }

    // File, Open Recent, filled again whenever the files in it change
    private Menu recentMenu = null!;

    /// <summary>File, Open Recent, the files that were worked on last.</summary>
    private void FillRecentMenu()
    {
        recentMenu.Clear();
        for (int i = 0; i < recent.Count; i++)
        {
            // Numbered, two of them can well have the same name in different folders
            string path = recent[i];
            recentMenu.Add($"{i + 1}  {Path.GetFileName(path)}", () => Open(path), icon: HexExplorer.FileIcon(path));
        }

        recentMenu.AddSeparator();
        recentMenu.Add(Said("recent.clear"), ForgetRecent, icon: "clear-all", destructive: true).IsEnabled = () => recent.Count > 0;
    }
}
