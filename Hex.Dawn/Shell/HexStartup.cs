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
/// first start: Hex.exe --background on Windows (user Run registry key), or a bundled <c>SMAppService</c> LaunchAgent
/// on macOS 13+.
/// </summary>
internal static unsafe partial class HexStartup
{
    /// <summary>The flag a start with the system has, see DawnProgram.</summary>
    public const string ARGUMENT = "--background";

    private const string RUN_KEY = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string NAME = "Hex";
    private const string LEGACY_MAC_AGENT = "com.bogzxo.hex.resident.plist";

    private const string OBJC = "/usr/lib/libobjc.A.dylib";
    private const string SERVICE_MANAGEMENT = "/System/Library/Frameworks/ServiceManagement.framework/ServiceManagement";
    private static readonly Lazy<bool> ServiceManagementAvailable = new(() => NativeLibrary.TryLoad(SERVICE_MANAGEMENT, out _));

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

    /// <summary>Queries the bundled resident LaunchAgent's registration status on macOS 13+.</summary>
    public static MacLoginItemStatus QueryMacStatus()
    {
        if (!OperatingSystem.IsMacOS() || !OperatingSystem.IsMacOSVersionAtLeast(13) || !HexBundle.Inside)
            return MacLoginItemStatus.NotSupported;

        return QueryMacStatusNative();
    }

    /// <summary>Moves an existing registration to this bundle's resident agent.</summary>
    [SupportedOSPlatform("macos")]
    internal static void MigrateMacResident() => ApplyMac(on: true, migrateOnly: true);

    internal static string MacResidentPlist(string bundleIdentifier) => bundleIdentifier + ".resident.plist";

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
    private static void ApplyMac(bool on, bool migrateOnly = false)
    {
        // SMAppService requires macOS 13+ and a proper .app bundle.
        if (!OperatingSystem.IsMacOSVersionAtLeast(13) || !HexBundle.Inside)
            return;

        try
        {
            nint pool = objc_autoreleasePoolPush();
            try
            {
                nint service = GetResidentService(out nint serviceClass, out string? plist);
                if (service == 0)
                    return;

                // The stable bundle already uses its derived label. Other bundles carry the old plist so
                // Service Management can unregister that bundle's previous agent by name.
                nint legacyAgent = plist == LEGACY_MAC_AGENT ? 0 : GetMacAgentService(serviceClass, LEGACY_MAC_AGENT);
                if (migrateOnly && !IsMacRegistered(legacyAgent))
                    return;

                bool removedAgent = UnregisterMac(legacyAgent);
                bool removedMainApp = UnregisterMac(Send(serviceClass, sel_registerName("mainAppService")));

                if (on)
                {
                    if (!removedAgent || !removedMainApp || IsMacRegistered(service))
                        return;

                    nint error = 0;
                    if (SendBoolErr(service, sel_registerName("registerAndReturnError:"), (nint)(&error)) == 0)
                        LogMacError("set", error);
                }
                else
                    UnregisterMac(service);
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
                nint service = GetResidentService(out _, out _);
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
    private static nint GetResidentService(out nint serviceClass, out string? plist)
    {
        serviceClass = ServiceManagementAvailable.Value ? objc_getClass("SMAppService") : 0;
        plist = null;
        if (serviceClass == 0)
            return 0;

        nint bundle = Send(objc_getClass("NSBundle"), sel_registerName("mainBundle"));
        nint identifier = Send(bundle, sel_registerName("bundleIdentifier"));
        nint utf8 = Send(identifier, sel_registerName("UTF8String"));
        if (utf8 == 0 || Marshal.PtrToStringUTF8(utf8) is not { Length: > 0 } bundleId)
            return 0;

        plist = MacResidentPlist(bundleId);
        return GetMacAgentService(serviceClass, plist);
    }

    private static nint GetMacAgentService(nint serviceClass, string plist) =>
        SendString(serviceClass, sel_registerName("agentServiceWithPlistName:"),
            SendUtf8(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), plist));

    private static bool IsMacRegistered(nint service) => service != 0 &&
        SendInt(service, sel_registerName("status")) is (nint)MacLoginItemStatus.Enabled or (nint)MacLoginItemStatus.RequiresApproval;

    [SupportedOSPlatform("macos")]
    private static bool UnregisterMac(nint service)
    {
        if (!IsMacRegistered(service))
            return true;
        nint error = 0;
        if (SendBoolErr(service, sel_registerName("unregisterAndReturnError:"), (nint)(&error)) != 0)
            return true;
        LogMacError("taken off", error);
        return false;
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
    private static extern nint SendString(nint receiver, nint selector, nint argument);

    [LibraryImport(OBJC, EntryPoint = "objc_msgSend", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint SendUtf8(nint receiver, nint selector, string argument);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendInt(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendBoolErr(nint receiver, nint selector, nint errorOut);
}
