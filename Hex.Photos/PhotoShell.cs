using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Hex.Photos;

/// <summary>
/// What Windows does with a picture that Hex Photos asks it to: Open with (the system's chooser), Print (the picture's own
/// print verb, Windows' Print Pictures), the desktop's background (IDesktopWallpaper, every monitor), and Explorer with
/// the file selected. Each says why it couldn't, null when it could.
/// </summary>
[SupportedOSPlatform("windows")]
internal static unsafe partial class PhotoShell
{
    private const uint SEE_MASK_INVOKEIDLIST = 0x0000000C, SEE_MASK_FLAG_NO_UI = 0x00000400;
    private const int SW_SHOWNORMAL = 1;

    private static readonly Guid WallpaperClass = new("c2cf3110-460e-4fc1-b9d0-8a1c0c9cc4bd");
    private static readonly Guid WallpaperInterface = new("b92b56a9-8b55-4e14-9a89-0199bbb6f93b");

    /// <summary>
    /// One of these on a thread of its own, single-threaded COM as the shell wants it and away from the simulation thread
    /// (Open with's chooser waits for the person), <paramref name="done"/> told what came of it there.
    /// </summary>
    public static void Run(Func<string?> action, Action<string?> done)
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
        { IsBackground = true, Name = "Hex Photos shell" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
    }

    /// <summary>The system's Open with chooser for the picture.</summary>
    public static string? OpenWith(string path) => Verb("openas", path);

    /// <summary>The picture's own print verb, Windows' Print Pictures for a JPEG or a PNG.</summary>
    public static string? Print(string path) => Verb("print", path);

    /// <summary>Explorer opened on the picture's folder with it selected.</summary>
    public static string? Reveal(string path)
    {
        try
        {
            Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{path}\"") { UseShellExecute = true })?.Dispose();
            return null;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return e.Message;
        }
    }

    /// <summary>The picture as the desktop's background on every monitor.</summary>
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

    private static string? Verb(string verb, string path)
    {
        fixed (char* verbText = verb)
        fixed (char* file = path)
        {
            var info = new ExecuteInfo
            {
                cbSize = (uint)sizeof(ExecuteInfo),
                fMask = SEE_MASK_INVOKEIDLIST,
                hwnd = WindowOf(),
                lpVerb = verbText,
                lpFile = file,
                nShow = SW_SHOWNORMAL
            };
            return ShellExecuteExW(&info) ? null : $"Windows couldn't ({Marshal.GetLastPInvokeError()})";
        }
    }

    // The viewer's own window, for what Windows shows over it
    private static nint WindowOf()
    {
        using var process = Process.GetCurrentProcess();
        return process.MainWindowHandle;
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
