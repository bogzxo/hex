using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Hex.Dawn;

/// <summary>
/// The files, folders, <c>hex://</c> URLs, Spotlight selections, and Handoff <c>NSUserActivity</c> continuations
/// macOS asks Hex to open via Apple Events / AppKit delegate callbacks. Cocoa hands them to the application delegate's
/// <c>application:openFiles:</c>, <c>application:openURLs:</c>, and <c>application:continueUserActivity:restorationHandler:</c>;
/// the delegate is SDL's, so these methods are added to SDL's delegate class here. File opens flow to the pipe handler
/// ("open|path", "folder|path"), while structured <c>hex://</c> URLs, Spotlight items, and Handoff activities enqueue
/// into a thread-safe queue drained by <see cref="DawnScene.UpdateMacNative"/>.
/// </summary>
internal static unsafe class MacOpenDocuments
{
    private const string OBJC = "/usr/lib/libobjc.A.dylib";
    private const string SPOTLIGHT_ACTIVITY_TYPE = "com.apple.corespotlightitem";
    private const string SPOTLIGHT_ITEM_ID_KEY = "kCSSearchableItemActivityIdentifier";

    private static readonly ConcurrentQueue<HexUrlTarget> pendingTargets = new();
    private static Action<string>? said;
    private static Action? targetWakeup;
    private static int methodsInstalled;

    /// <summary>
    /// Registers the pipe handler for file/folder Apple Events and hooks <c>application:openFiles:</c>,
    /// <c>application:openURLs:</c>, and <c>application:continueUserActivity:restorationHandler:</c>
    /// on SDL's <c>NSApplication</c> delegate. Safe no-op anywhere except macOS.
    /// </summary>
    public static void Install(Action<string> hear)
    {
        said = hear;
        if (!OperatingSystem.IsMacOS())
            return;

        if (Interlocked.Exchange(ref methodsInstalled, 1) != 0)
            return;

        InstallMacDelegateMethods();
    }

    /// <summary>Sets the callback invoked after a <c>hex://</c>, Spotlight, or Handoff target is queued.</summary>
    public static void SetTargetWakeup(Action? wake) => targetWakeup = wake;

    /// <summary>Enqueues a parsed target onto the thread-safe queue and wakes the editor window.</summary>
    internal static void EnqueueTarget(HexUrlTarget target)
    {
        pendingTargets.Enqueue(target);
        targetWakeup?.Invoke();
    }

    /// <summary>Dequeues the next pending <c>hex://</c>, Spotlight, or Handoff target for the simulation thread.</summary>
    public static bool TryDequeueTarget(out HexUrlTarget target) => pendingTargets.TryDequeue(out target);

    /// <summary>Clears any queued targets (used during shutdown or unit tests).</summary>
    internal static void ClearPendingTargets()
    {
        while (pendingTargets.TryDequeue(out _)) { }
    }

    [SupportedOSPlatform("macos")]
    private static void InstallMacDelegateMethods()
    {
        try
        {
            nint application = Send(GetClass("NSApplication"), Selector("sharedApplication"));
            nint delegateObject = application == 0 ? 0 : Send(application, Selector("delegate"));
            if (delegateObject == 0)
            {
                Volatile.Write(ref methodsInstalled, 0);
                return;
            }

            nint type = GetObjectClass(delegateObject);

            // Preserve existing application:openFiles: hook (v@:@@).
            nint openFilesImpl = (nint)(delegate* unmanaged[Cdecl]<nint, nint, nint, nint, void>)&OpenFiles;
            AddMethod(type, Selector("application:openFiles:"), openFilesImpl, "v@:@@");

            // Hook application:openURLs: (v@:@@) for hex:// deep links and file:// URLs.
            nint openUrlsImpl = (nint)(delegate* unmanaged[Cdecl]<nint, nint, nint, nint, void>)&OpenURLs;
            AddMethod(type, Selector("application:openURLs:"), openUrlsImpl, "v@:@@");

            // Hook application:continueUserActivity:restorationHandler: (B@:@@@) for Handoff & CoreSpotlight.
            nint continueActivityImpl = (nint)(delegate* unmanaged[Cdecl]<nint, nint, nint, nint, nint, byte>)&ContinueUserActivity;
            AddMethod(type, Selector("application:continueUserActivity:restorationHandler:"), continueActivityImpl, "B@:@@@");
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            // No Objective-C runtime available.
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void OpenFiles(nint self, nint command, nint application, nint files)
    {
        try
        {
            nuint count = (nuint)Send(files, Selector("count"));
            for (nuint i = 0; i < count; i++)
            {
                nint text = SendIndex(files, Selector("objectAtIndex:"), i);
                string? path = ReadNSString(text);
                if (!string.IsNullOrEmpty(path))
                    said?.Invoke((Directory.Exists(path) ? "folder|" : "open|") + path);
            }
        }
        catch (Exception)
        {
            // A path that couldn't be read is a file that isn't opened, not a program that stops.
        }

        // The application waits to be told it was heard (NSApplicationDelegateReplySuccess), or it says the files weren't opened.
        SendInt(application, Selector("replyToOpenOrPrint:"), 0);
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void OpenURLs(nint self, nint command, nint application, nint urls)
    {
        try
        {
            if (urls == 0)
                return;

            nuint count = (nuint)Send(urls, Selector("count"));
            nint objectAtIndexSel = Selector("objectAtIndex:");
            nint absoluteStringSel = Selector("absoluteString");
            nint isFileUrlSel = Selector("isFileURL");
            nint pathSel = Selector("path");

            for (nuint i = 0; i < count; i++)
            {
                nint url = SendIndex(urls, objectAtIndexSel, i);
                if (url == 0)
                    continue;

                if (SendByte(url, isFileUrlSel) != 0)
                {
                    string? path = ReadNSString(Send(url, pathSel));
                    if (!string.IsNullOrEmpty(path))
                        said?.Invoke((Directory.Exists(path) ? "folder|" : "open|") + path);
                    continue;
                }

                string? rawUrl = ReadNSString(Send(url, absoluteStringSel));
                if (HexUrlRouter.TryParse(rawUrl, out HexUrlTarget target))
                    EnqueueTarget(target);
            }
        }
        catch (Exception)
        {
            // Malformed URL events never crash the host event loop.
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static byte ContinueUserActivity(nint self, nint command, nint application, nint userActivity, nint restorationHandler)
    {
        try
        {
            if (userActivity == 0)
                return 0;

            string? activityType = ReadNSString(Send(userActivity, Selector("activityType")));
            if (string.IsNullOrEmpty(activityType))
                return 0;

            nint userInfo = Send(userActivity, Selector("userInfo"));
            Dictionary<string, string>? managedInfo = ReadUserInfoStrings(userInfo);

            // CoreSpotlight launch: uniqueIdentifier is a hex://open?path=... or hex://workspace?path=... URL.
            if (string.Equals(activityType, SPOTLIGHT_ACTIVITY_TYPE, StringComparison.Ordinal))
            {
                if (managedInfo is not null
                    && managedInfo.TryGetValue(SPOTLIGHT_ITEM_ID_KEY, out string? itemId)
                    && HexUrlRouter.TryParse(itemId, out HexUrlTarget spotlightTarget))
                {
                    EnqueueTarget(spotlightTarget);
                    return 1;
                }

                return 0;
            }

            if (DawnScene.TryParseHandoffPayload(activityType, managedInfo, out HandoffActivityPayload payload))
            {
                if (!string.IsNullOrEmpty(payload.Url) && HexUrlRouter.TryParse(payload.Url, out HexUrlTarget urlTarget))
                {
                    EnqueueTarget(urlTarget);
                    return 1;
                }

                if (!string.IsNullOrEmpty(payload.FilePath))
                {
                    EnqueueTarget(new HexUrlTarget(HexUrlAction.OpenFile, Path: payload.FilePath, Line: payload.Line, Column: payload.Column));
                    return 1;
                }

                if (!string.IsNullOrEmpty(payload.Workspace))
                {
                    EnqueueTarget(new HexUrlTarget(HexUrlAction.OpenWorkspace, Path: payload.Workspace));
                    return 1;
                }
            }

            return 0;
        }
        catch (Exception)
        {
            return 0;
        }
    }

    private static Dictionary<string, string>? ReadUserInfoStrings(nint nsDict)
    {
        if (nsDict == 0)
            return null;

        nint allKeys = Send(nsDict, Selector("allKeys"));
        if (allKeys == 0)
            return null;

        nuint count = (nuint)Send(allKeys, Selector("count"));
        if (count == 0)
            return null;

        var result = new Dictionary<string, string>((int)Math.Min(count, 32), StringComparer.Ordinal);
        nint objectAtIndexSel = Selector("objectAtIndex:");
        nint objectForKeySel = Selector("objectForKey:");
        nint descriptionSel = Selector("description");
        nint isKindSel = Selector("isKindOfClass:");
        nint nsStringClass = GetClass("NSString");

        for (nuint i = 0; i < count; i++)
        {
            nint keyObj = SendIndex(allKeys, objectAtIndexSel, i);
            string? key = ReadNSString(keyObj);
            if (string.IsNullOrEmpty(key))
                continue;

            nint valueObj = SendObj(nsDict, objectForKeySel, keyObj);
            if (valueObj == 0)
                continue;

            string? value = nsStringClass != 0 && SendByteObj(valueObj, isKindSel, nsStringClass) != 0
                ? ReadNSString(valueObj)
                : ReadNSString(Send(valueObj, descriptionSel));

            if (value is not null)
                result[key] = value;
        }

        return result;
    }

    private static string? ReadNSString(nint nsString)
    {
        if (nsString == 0)
            return null;

        nint utf8 = Send(nsString, Selector("UTF8String"));
        return utf8 == 0 ? null : Marshal.PtrToStringUTF8(utf8);
    }

    private static nint Selector(string name) => RegisterName(name);

    [DllImport(OBJC, EntryPoint = "objc_getClass")]
    private static extern nint GetClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC, EntryPoint = "sel_registerName")]
    private static extern nint RegisterName([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC, EntryPoint = "object_getClass")]
    private static extern nint GetObjectClass(nint instance);

    [DllImport(OBJC, EntryPoint = "class_addMethod")]
    [return: MarshalAs(UnmanagedType.I1)]
    private static extern bool AddMethod(nint type, nint selector, nint implementation, [MarshalAs(UnmanagedType.LPUTF8Str)] string types);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint target, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendObj(nint target, nint selector, nint arg);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendIndex(nint target, nint selector, nuint index);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendByte(nint target, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendByteObj(nint target, nint selector, nint arg);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern void SendInt(nint target, nint selector, nint value);
}
