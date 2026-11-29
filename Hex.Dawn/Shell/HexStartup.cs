using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Hex.Core;

using Microsoft.Win32;

namespace Hex.Dawn;

/// <summary>Registration state of the macOS 13+ <c>SMAppService</c> login item.</summary>
internal enum MacLoginItemStatus
{
    NotSupported = -1,
    NotRegistered = 0,
    Enabled = 1,
    RequiresApproval = 2,
    NotFound = 3
}

/// <summary>
/// Hex started asleep as the person signs in (the persistent_at_login setting), the persistent process ready before the
/// first start: Hex.exe --background on Windows (user Run registry key), or <c>SMAppService.mainAppService</c> on macOS 13+
/// when running inside a signed <c>.app</c> bundle.
/// </summary>
internal static unsafe class HexStartup
{
    /// <summary>The flag a start with the system has, see DawnProgram.</summary>
    public const string ARGUMENT = "--background";

    private const string RUN_KEY = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string NAME = "Hex";

    private const string OBJC = "/usr/lib/libobjc.A.dylib";
    private const string SERVICE_MANAGEMENT = "/System/Library/Frameworks/ServiceManagement.framework/ServiceManagement";

    /// <summary>Has Hex start with the system or not, this executable/bundle the one that does.</summary>
    public static void Apply(bool on)
    {
        if (OperatingSystem.IsWindows())
        {
            ApplyWindows(on);
            return;
        }

        if (OperatingSystem.IsMacOS())
            ApplyMac(on);
    }

    /// <summary>Queries the macOS 13+ <c>SMAppService.mainAppService</c> login item status. Returns <see cref="MacLoginItemStatus.NotSupported"/> off macOS or when unbundled.</summary>
    public static MacLoginItemStatus QueryMacStatus()
    {
        if (!OperatingSystem.IsMacOS() || !OperatingSystem.IsMacOSVersionAtLeast(13) || !HexBundle.Inside)
            return MacLoginItemStatus.NotSupported;

        return QueryMacStatusNative();
    }

    [SupportedOSPlatform("windows")]
    private static void ApplyWindows(bool on)
    {
        if (Environment.ProcessPath is not { } exe)
            return;

        try
        {
            using RegistryKey? run = Registry.CurrentUser.OpenSubKey(RUN_KEY, writable: true);
            if (run is null)
                return;
            if (on)
                run.SetValue(NAME, $"\"{exe}\" {ARGUMENT}");
            else if (run.GetValue(NAME) is not null)
                run.DeleteValue(NAME, throwOnMissingValue: false);
        }
        catch (Exception e)
        {
            Console.WriteLine($"[Hex] starting with the system couldn't be {(on ? "set" : "taken off")}, {e.Message}");
        }
    }

    [SupportedOSPlatform("macos")]
    private static void ApplyMac(bool on)
    {
        // SMAppService requires macOS 13+ and a proper .app bundle.
        if (!OperatingSystem.IsMacOSVersionAtLeast(13) || !HexBundle.Inside)
            return;

        try
        {
            nint pool = objc_autoreleasePoolPush();
            try
            {
                nint service = GetMainAppService();
                if (service == 0)
                    return;

                nint status = SendInt(service, sel_registerName("status"));
                nint error = 0;

                if (on)
                {
                    if (status == (nint)MacLoginItemStatus.Enabled)
                        return;

                    if (SendBoolErr(service, sel_registerName("registerAndReturnError:"), (nint)(&error)) == 0)
                        LogMacError("set", error);
                }
                else
                {
                    if (status is not ((nint)MacLoginItemStatus.Enabled or (nint)MacLoginItemStatus.RequiresApproval))
                        return;

                    if (SendBoolErr(service, sel_registerName("unregisterAndReturnError:"), (nint)(&error)) == 0)
                        LogMacError("taken off", error);
                }
            }
            finally
            {
                objc_autoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            Console.WriteLine($"[Hex] macOS login item couldn't be {(on ? "set" : "taken off")}, {e.Message}");
        }
    }

    [SupportedOSPlatform("macos")]
    private static MacLoginItemStatus QueryMacStatusNative()
    {
        try
        {
            nint pool = objc_autoreleasePoolPush();
            try
            {
                nint service = GetMainAppService();
                if (service == 0)
                    return MacLoginItemStatus.NotSupported;

                nint status = SendInt(service, sel_registerName("status"));
                return status switch
                {
                    0 => MacLoginItemStatus.NotRegistered,
                    1 => MacLoginItemStatus.Enabled,
                    2 => MacLoginItemStatus.RequiresApproval,
                    3 => MacLoginItemStatus.NotFound,
                    _ => MacLoginItemStatus.NotSupported
                };
            }
            finally
            {
                objc_autoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return MacLoginItemStatus.NotSupported;
        }
    }

    [SupportedOSPlatform("macos")]
    private static nint GetMainAppService()
    {
        if (!NativeLibrary.TryLoad(SERVICE_MANAGEMENT, out _))
            return 0;

        nint cls = objc_getClass("SMAppService");
        if (cls == 0)
            return 0;

        return Send(cls, sel_registerName("mainAppService"));
    }

    [SupportedOSPlatform("macos")]
    private static void LogMacError(string verb, nint nsError)
    {
        string detail = "unknown error";
        if (nsError != 0)
        {
            nint desc = Send(nsError, sel_registerName("localizedDescription"));
            nint utf8 = desc == 0 ? 0 : Send(desc, sel_registerName("UTF8String"));
            if (utf8 != 0 && Marshal.PtrToStringUTF8(utf8) is { Length: > 0 } text)
                detail = text;
        }

        Console.WriteLine($"[Hex] macOS login item couldn't be {verb}, {detail}");
    }

    [DllImport(OBJC)]
    private static extern nint objc_getClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC)]
    private static extern nint sel_registerName([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC)]
    private static extern nint objc_autoreleasePoolPush();

    [DllImport(OBJC)]
    private static extern void objc_autoreleasePoolPop(nint pool);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendInt(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendBoolErr(nint receiver, nint selector, nint errorOut);
}
