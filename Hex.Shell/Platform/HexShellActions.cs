using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Hex.Core;

using Horizon.Platform;

namespace Hex.Shell;

/// <summary>Actions that ask the desktop shell to do something with a file.</summary>
internal static unsafe partial class HexShellActions
{
    private const uint SEE_MASK_INVOKEIDLIST = 0x0000000C;
    private const int SW_SHOWNORMAL = 1;

    private static readonly Guid WallpaperClass = new("c2cf3110-460e-4fc1-b9d0-8a1c0c9cc4bd");
    private static readonly Guid WallpaperInterface = new("b92b56a9-8b55-4e14-9a89-0199bbb6f93b");

    /// <summary>
    /// One of these on a thread of its own, single-threaded COM as the shell wants it and away from the simulation thread
    /// (Open with's chooser waits for the person), <paramref name="done"/> told what came of it there.
    /// </summary>
    [SupportedOSPlatform("windows")]
    public static void RunWindows(Func<string?> action, Action<string?> done)
    {
        var thread = new Thread(() =>
        {
            string? problem;
            try
            {
                problem = action();
            }
            catch (Exception e)
            {
                problem = e.Message;
            }
            done(problem);
        })
        { IsBackground = true, Name = "Hex shell action" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
    }

    /// <summary>The system's Open with chooser for the picture.</summary>
    [SupportedOSPlatform("windows")]
    public static string? OpenWith(string path, nint owner) => Verb("openas", path, owner);

    /// <summary>The picture's own print verb, Windows' Print Pictures for a JPEG or a PNG.</summary>
    [SupportedOSPlatform("windows")]
    public static string? Print(string path, nint owner) => Verb("print", path, owner);

    public static void Recycle(string path) => HexTrash.Discard(path);

    public static string? OpenDefault(string path) =>
        TryOpen(() => new ProcessStartInfo(Path.GetFullPath(path)) { UseShellExecute = true });

    /// <summary>Reveals a file in the desktop file manager, opening its folder if selection is unavailable.</summary>
    public static string? Reveal(string path, IReadOnlyList<string>? selection = null, bool selectOnLinux = true)
    {
        if (OperatingSystem.IsWindows())
            return TryOpen(() => new ProcessStartInfo("explorer.exe", $"/select,\"{Path.GetFullPath(path)}\"") { UseShellExecute = true });

        if (OperatingSystem.IsMacOS())
            return PlatformMacServices.RevealInFinder(selection is { Count: > 0 } ? selection : [path])
                ? null : "Finder is unavailable.";

        if (selectOnLinux && SelectInFileManager(path))
            return null;

        return TryOpen(() => new ProcessStartInfo(Directory.Exists(path) ? path : Path.GetDirectoryName(path) ?? path)
            { UseShellExecute = true });
    }

    private static string? TryOpen(Func<ProcessStartInfo> start)
    {
        try
        {
            Process.Start(start())?.Dispose();
            return null;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return e.Message;
        }
    }

    private static bool SelectInFileManager(string path)
    {
        try
        {
            using var asked = Process.Start(new ProcessStartInfo("dbus-send")
            {
                ArgumentList =
                {
                    "--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "--type=method_call",
                    "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems",
                    $"array:string:{new Uri(Path.GetFullPath(path)).AbsoluteUri}", "string:"
                },
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            });
            return asked is not null && asked.WaitForExit(3000) && asked.ExitCode == 0;
        }
        catch (Exception)
        {
            return false;
        }
    }

    /// <summary>The picture as the desktop's background on every monitor.</summary>
    [SupportedOSPlatform("windows")]
    public static string? Wallpaper(string path)
    {
        Guid classId = WallpaperClass, interfaceId = WallpaperInterface;
        nint wallpaper;
        int result = CoCreateInstance(&classId, 0, 4 /* CLSCTX_LOCAL_SERVER */ | 1, &interfaceId, &wallpaper);
        if (result < 0 || wallpaper == 0)
            return $"Windows has no desktop background to set (0x{result:X8})";
        try
        {
            fixed (char* file = path)
                // IDesktopWallpaper::SetWallpaper(monitor, file), the first after IUnknown, null for every monitor
                result = ((delegate* unmanaged[Stdcall]<nint, char*, char*, int>)(*(void***)wallpaper)[3])(wallpaper, null, file);
            return result < 0 ? $"Windows wouldn't set it (0x{result:X8})" : null;
        }
        finally
        {
            ((delegate* unmanaged[Stdcall]<nint, uint>)(*(void***)wallpaper)[2])(wallpaper);
        }
    }

    private static string? Verb(string verb, string path, nint owner)
    {
        fixed (char* verbText = verb)
        fixed (char* file = path)
        {
            var info = new ExecuteInfo
            {
                cbSize = (uint)sizeof(ExecuteInfo),
                fMask = SEE_MASK_INVOKEIDLIST,
                hwnd = owner,
                lpVerb = verbText,
                lpFile = file,
                nShow = SW_SHOWNORMAL
            };
            return ShellExecuteExW(&info) ? null : $"Windows couldn't ({Marshal.GetLastPInvokeError()})";
        }
    }

    /// <summary>SHELLEXECUTEINFOW, field for field.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct ExecuteInfo
    {
        public uint cbSize;
        public uint fMask;
        public nint hwnd;
        public char* lpVerb;
        public char* lpFile;
        public char* lpParameters;
        public char* lpDirectory;
        public int nShow;
        public nint hInstApp;
        public nint lpIDList;
        public char* lpClass;
        public nint hkeyClass;
        public uint dwHotKey;
        public nint hIconOrMonitor;
        public nint hProcess;
    }

    [LibraryImport("shell32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ShellExecuteExW(ExecuteInfo* info);

    [LibraryImport("ole32.dll")]
    private static partial int CoCreateInstance(Guid* classId, nint outer, uint context, Guid* interfaceId, nint* made);
}

