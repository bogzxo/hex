using System.Runtime.InteropServices;
using System.Text;

using Hex.Shell;

namespace Hex.Tests;

/// <summary>
/// What Hex Photos asks Windows to do with a picture. Open with and Print show the system's own dialogs, so only what's
/// asked is checked (the request, the struct Windows reads, that the verb is there for the kind). Reveal and the desktop
/// background are done for real when HEX_TEST_SHELL=1: Explorer's window is closed again and the background put back as
/// it was on every monitor.
/// </summary>
[Trait("Category", "Integration")]
public sealed unsafe partial class PhotoShellVerbTests
{
    [Fact]
    public void OpenWithAndPrintAskTheShellMenusVerbOnTheWholePath()
    {
        if (!OperatingSystem.IsWindows())
            return;
        var request = HexShellActions.RequestFor("openas", @"pictures\cat.jpg", 42);
        Assert.Equal("openas", request.Verb);
        Assert.Equal(Path.GetFullPath(@"pictures\cat.jpg"), request.File);
        Assert.Equal(42, request.Owner);
        Assert.Equal(0x0Cu, request.Mask);
        Assert.Equal(1, request.Show);
        Assert.Equal("print", HexShellActions.RequestFor("print", "cat.jpg", 0).Verb);
        // SHELLEXECUTEINFOW as Windows lays it out
        Assert.Equal(IntPtr.Size == 8 ? 112 : 60, HexShellActions.ExecuteInfoSize);
    }

    [Fact]
    public void AVerbIsOfferedOnlyWhereWindowsHasOne()
    {
        if (!OperatingSystem.IsWindows())
            return;
        // A kind every Windows has a command line for
        Assert.True(HexShellActions.HasVerb(".bat", "open"));
        Assert.False(HexShellActions.HasVerb(".hex-no-such-kind", "print"));
        Console.WriteLine($"print on .jpg here: {HexShellActions.HasVerb(".jpg", "print")}, .png: {HexShellActions.HasVerb(".png", "print")}");
    }

    private static bool Live => OperatingSystem.IsWindows() && Environment.GetEnvironmentVariable("HEX_TEST_SHELL") == "1";

    [Fact]
    public void RevealOpensExplorerOnTheFileAndItsWindowIsClosedAgain()
    {
        if (!Live)
            return;
        string folder = Path.Combine(Path.GetTempPath(), "hex-reveal-" + Guid.NewGuid().ToString("N")[..8]);
        Directory.CreateDirectory(folder);
        string file = Path.Combine(folder, "shown.png");
        File.WriteAllBytes(file, [1]);
        HashSet<nint> before = [.. ExplorerWindows().Select(window => window.Handle)];
        try
        {
            Assert.Null(HexShellActions.Reveal(file));
            nint opened = 0;
            for (int i = 0; i < 100 && opened == 0; i++)
            {
                Thread.Sleep(50);
                opened = ExplorerWindows().FirstOrDefault(window => !before.Contains(window.Handle) && window.Title.Contains(Path.GetFileName(folder), StringComparison.OrdinalIgnoreCase)).Handle;
            }
            Assert.NotEqual(0, opened);
            // Only the window this opened
            PostMessageW(opened, 0x0010 /* WM_CLOSE */, 0, 0);
        }
        finally
        {
            Thread.Sleep(300);
            Directory.Delete(folder, recursive: true);
        }
    }

    [Fact]
    public void TheDesktopBackgroundIsSetAndPutBackExactly()
    {
        if (!Live)
            return;
        nint desktop = DesktopWallpaper();
        try
        {
            uint count;
            Assert.True(Call(desktop, 6, &count) >= 0); // GetMonitorDevicePathCount
            var originals = new List<(string Monitor, string Wallpaper)>();
            for (uint i = 0; i < count; i++)
            {
                char* monitor;
                if (((delegate* unmanaged[Stdcall]<nint, uint, char**, int>)Slot(desktop, 5))(desktop, i, &monitor) < 0) // GetMonitorDevicePathAt
                    continue;
                string id = Marshal.PtrToStringUni((nint)monitor)!;
                Marshal.FreeCoTaskMem((nint)monitor);
                char* wallpaper;
                fixed (char* idText = id)
                    Assert.True(((delegate* unmanaged[Stdcall]<nint, char*, char**, int>)Slot(desktop, 4))(desktop, idText, &wallpaper) >= 0); // GetWallpaper
                originals.Add((id, Marshal.PtrToStringUni((nint)wallpaper) ?? string.Empty));
                Marshal.FreeCoTaskMem((nint)wallpaper);
            }

            // A solid colour or a slideshow isn't a path to put back, nothing is touched then
            if (originals.Count == 0 || originals.Any(original => original.Wallpaper.Length == 0 || !File.Exists(original.Wallpaper)))
            {
                Console.WriteLine("No picture backgrounds to put back, the desktop is left alone.");
                return;
            }

            // What Control Panel says the background is, a picture's own path, which a per-monitor set turns into its copy
            string saidBefore = CurrentWallpaper();
            string fixture = Path.Combine(Path.GetTempPath(), "hex-wallpaper-" + Guid.NewGuid().ToString("N")[..8] + ".png");
            byte[] pixels = new byte[64 * 48 * 4];
            for (int p = 0; p < pixels.Length; p += 4)
                (pixels[p], pixels[p + 1], pixels[p + 2], pixels[p + 3]) = (20, 120, 200, 255);
            Horizon.Graphics.ImageFile.SavePng(fixture, pixels, 64, 48);
            try
            {
                Assert.Null(HexShellActions.Wallpaper(fixture));
                // Windows takes it in a moment later (it makes its own copy of the picture first)
                string now = string.Empty, first = string.Empty;
                for (int i = 0; i < 60 && !(now.Equals(fixture, StringComparison.OrdinalIgnoreCase) && first.Equals(fixture, StringComparison.OrdinalIgnoreCase)); i++)
                {
                    Thread.Sleep(50);
                    now = CurrentWallpaper();
                    first = WallpaperOf(desktop, originals[0].Monitor);
                }
                Console.WriteLine($"set: SystemParametersInfo says {now}, the first monitor {first}");
                Assert.Equal(fixture, first, StringComparer.OrdinalIgnoreCase);
                Assert.Equal(fixture, now, StringComparer.OrdinalIgnoreCase);
            }
            finally
            {
                // One picture on every monitor is put back the way Control Panel says it (its own path, not Windows' copy),
                // different ones a monitor at a time
                bool one = originals.All(original => original.Wallpaper.Equals(saidBefore, StringComparison.OrdinalIgnoreCase));
                if (one)
                {
                    fixed (char* before = saidBefore)
                        SystemParametersInfoW(0x0014 /* SPI_SETDESKWALLPAPER */, 0, before, 3 /* SPIF_UPDATEINIFILE | SPIF_SENDCHANGE */);
                }
                else
                {
                    foreach (var (monitor, wallpaper) in originals)
                        fixed (char* id = monitor)
                        fixed (char* file = wallpaper)
                            ((delegate* unmanaged[Stdcall]<nint, char*, char*, int>)Slot(desktop, 3))(desktop, id, file); // SetWallpaper
                }
                if (one)
                {
                    for (int i = 0; i < 60 && !CurrentWallpaper().Equals(saidBefore, StringComparison.OrdinalIgnoreCase); i++)
                        Thread.Sleep(50);
                    Assert.Equal(saidBefore, CurrentWallpaper(), StringComparer.OrdinalIgnoreCase);
                }
                foreach (var (monitor, wallpaper) in originals)
                {
                    char* now;
                    fixed (char* id = monitor)
                        ((delegate* unmanaged[Stdcall]<nint, char*, char**, int>)Slot(desktop, 4))(desktop, id, &now);
                    Assert.Equal(wallpaper, Marshal.PtrToStringUni((nint)now), StringComparer.OrdinalIgnoreCase);
                    Marshal.FreeCoTaskMem((nint)now);
                }
                File.Delete(fixture);
            }
        }
        finally
        {
            ((delegate* unmanaged[Stdcall]<nint, uint>)Slot(desktop, 2))(desktop);
        }
    }

    private static string WallpaperOf(nint desktop, string monitor)
    {
        char* now;
        fixed (char* id = monitor)
            if (((delegate* unmanaged[Stdcall]<nint, char*, char**, int>)Slot(desktop, 4))(desktop, id, &now) < 0)
                return string.Empty;
        string path = Marshal.PtrToStringUni((nint)now) ?? string.Empty;
        Marshal.FreeCoTaskMem((nint)now);
        return path;
    }

    private static string CurrentWallpaper()
    {
        char* buffer = stackalloc char[1024];
        Assert.True(SystemParametersInfoW(0x0073 /* SPI_GETDESKWALLPAPER */, 1024, buffer, 0));
        return new string(buffer);
    }

    private static nint DesktopWallpaper()
    {
        _ = CoInitializeEx(0, 2);
        Guid classId = new("c2cf3110-460e-4fc1-b9d0-8a1c0c9cc4bd"), interfaceId = new("b92b56a9-8b55-4e14-9a89-0199bbb6f93b");
        nint made;
        Assert.True(CoCreateInstance(&classId, 0, 5, &interfaceId, &made) >= 0);
        return made;
    }

    private static void* Slot(nint instance, int slot) => (*(void***)instance)[slot];

    private static int Call(nint instance, int slot, uint* count) =>
        ((delegate* unmanaged[Stdcall]<nint, uint*, int>)Slot(instance, slot))(instance, count);

    private static List<(nint Handle, string Title)> ExplorerWindows()
    {
        List<(nint, string)> found = [];
        var handle = GCHandle.Alloc(found);
        try
        {
            EnumWindows(&Each, GCHandle.ToIntPtr(handle));
        }
        finally
        {
            handle.Free();
        }
        return found;
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(System.Runtime.CompilerServices.CallConvStdcall)])]
    private static int Each(nint window, nint list)
    {
        char* name = stackalloc char[64];
        if (GetClassNameW(window, name, 64) > 0 && new string(name) == "CabinetWClass")
        {
            char* title = stackalloc char[512];
            int length = GetWindowTextW(window, title, 512);
            ((List<(nint, string)>)GCHandle.FromIntPtr(list).Target!).Add((window, new string(title, 0, length)));
        }
        return 1;
    }

    [LibraryImport("user32.dll")]
    private static partial int EnumWindows(delegate* unmanaged[Stdcall]<nint, nint, int> each, nint state);

    [LibraryImport("user32.dll")]
    private static partial int GetClassNameW(nint window, char* name, int length);

    [LibraryImport("user32.dll")]
    private static partial int GetWindowTextW(nint window, char* title, int length);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PostMessageW(nint window, uint message, nint w, nint l);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SystemParametersInfoW(uint action, uint size, char* value, uint flags);

    [LibraryImport("ole32.dll")]
    private static partial int CoInitializeEx(nint reserved, uint model);

    [LibraryImport("ole32.dll")]
    private static partial int CoCreateInstance(Guid* classId, nint outer, uint context, Guid* interfaceId, nint* made);
}
