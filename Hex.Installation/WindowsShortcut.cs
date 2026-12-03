using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Hex.Installation;

/// <summary>Creates Unicode shell links and stamps their taskbar identity before saving them.</summary>
[SupportedOSPlatform("windows")]
internal static unsafe partial class WindowsShortcut
{
    private static readonly Guid ShellLink = new("00021401-0000-0000-C000-000000000046");
    private static readonly Guid ShellLinkW = new("000214F9-0000-0000-C000-000000000046");
    private static readonly Guid PropertyStore = new("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99");
    private static readonly Guid PersistFile = new("0000010B-0000-0000-C000-000000000046");
    private static readonly PropertyKey AppUserModelId = new(new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), 5);

    internal static void Create(string path, string target, string arguments, string directory, string icon, string? appId)
    {
        using var apartment = new Apartment();
        using var link = new Link();
        SetString(link.Handle, 20, target); // IShellLinkW::SetPath
        SetString(link.Handle, 11, arguments);
        SetString(link.Handle, 9, directory);
        fixed (char* value = icon)
            Check(((delegate* unmanaged[Stdcall]<nint, char*, int, int>)Slot(link.Handle, 17))(link.Handle, value, 0));

        if (appId is not null)
        {
            using var store = new Link(link.Handle, PropertyStore);
            PropertyKey key = AppUserModelId;
            fixed (char* value = appId)
            {
                // VT_LPWSTR borrows the pinned string for the duration of SetValue.
                var variant = new PropVariant { Type = 31, String = (nint)value };
                Check(((delegate* unmanaged[Stdcall]<nint, PropertyKey*, PropVariant*, int>)Slot(store.Handle, 6))(
                    store.Handle, &key, &variant));
            }
            Check(((delegate* unmanaged[Stdcall]<nint, int>)Slot(store.Handle, 7))(store.Handle));
        }

        using var file = new Link(link.Handle, PersistFile);
        fixed (char* value = path)
            Check(((delegate* unmanaged[Stdcall]<nint, char*, int, int>)Slot(file.Handle, 6))(file.Handle, value, 1));
    }

    internal static string ReadTarget(string path)
    {
        using var apartment = new Apartment();
        using var link = new Link();
        using var file = new Link(link.Handle, PersistFile);
        fixed (char* value = path)
            Check(((delegate* unmanaged[Stdcall]<nint, char*, uint, int>)Slot(file.Handle, 5))(file.Handle, value, 0));

        const int MaxPath = 32768;
        char* target = stackalloc char[MaxPath];
        target[0] = '\0';
        Check(((delegate* unmanaged[Stdcall]<nint, char*, int, nint, uint, int>)Slot(link.Handle, 3))(
            link.Handle, target, MaxPath, 0, 4)); // SLGP_RAWPATH
        return new string(MemoryMarshal.CreateReadOnlySpanFromNullTerminated(target));
    }

    private static void SetString(nint instance, int slot, string text)
    {
        fixed (char* value = text)
            Check(((delegate* unmanaged[Stdcall]<nint, char*, int>)Slot(instance, slot))(instance, value));
    }

    private static void* Slot(nint instance, int index) => (*(void***)instance)[index];

    private static void Check(int hr)
    {
        if (hr < 0)
            throw new IOException($"Windows shortcut operation failed (0x{hr:X8}).");
    }

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct PropertyKey(Guid Format, uint Id);

    // PROPVARIANT's union starts at byte 8 and has room for a counted array on x64 and ARM64.
    [StructLayout(LayoutKind.Explicit, Size = 24)]
    private struct PropVariant
    {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(8)] public nint String;
    }

    private readonly struct Apartment : IDisposable
    {
        private readonly bool initialized;

        public Apartment()
        {
            int hr = CoInitializeEx(0, 2); // COINIT_APARTMENTTHREADED
            if (hr != unchecked((int)0x80010106)) // Already initialized with another apartment model.
                Check(hr);
            initialized = hr >= 0;
        }

        public void Dispose()
        {
            if (initialized)
                CoUninitialize();
        }
    }

    private readonly struct Link : IDisposable
    {
        internal readonly nint Handle;

        public Link()
        {
            Guid clsid = ShellLink;
            Guid iid = ShellLinkW;
            nint made = 0;
            Check(CoCreateInstance(&clsid, 0, 1, &iid, &made));
            Handle = made;
        }

        public Link(nint source, Guid iid)
        {
            nint made = 0;
            Check(((delegate* unmanaged[Stdcall]<nint, Guid*, nint*, int>)Slot(source, 0))(source, &iid, &made));
            Handle = made;
        }

        public void Dispose() => ((delegate* unmanaged[Stdcall]<nint, uint>)Slot(Handle, 2))(Handle);
    }

    [LibraryImport("ole32.dll")]
    private static partial int CoInitializeEx(nint reserved, uint apartment);

    [LibraryImport("ole32.dll")]
    private static partial void CoUninitialize();

    [LibraryImport("ole32.dll")]
    private static partial int CoCreateInstance(Guid* clsid, nint outer, uint context, Guid* iid, nint* instance);
}
