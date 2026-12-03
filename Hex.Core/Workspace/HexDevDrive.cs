using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using Microsoft.Win32.SafeHandles;

namespace Hex.Core;

internal enum DevDriveKind { Unknown, Ntfs, ReFs, DevDrive, Other }

internal static unsafe partial class HexDevDrive
{
    // winioctl.h: FSCTL_QUERY_PERSISTENT_VOLUME_STATE and PERSISTENT_VOLUME_STATE_DEV_VOLUME.
    private const uint QueryPersistentVolumeState = 0x0009023c;
    private const uint DevVolume = 0x00002000;
    private const uint ShareAll = 7;
    private const uint OpenExisting = 3;
    private const uint ReadAttributes = 0x80;
    private const uint BackupSemantics = 0x02000000;

    internal static DevDriveKind Classify(string? fileSystem, uint? flags) => fileSystem?.ToUpperInvariant() switch
    {
        "NTFS" => DevDriveKind.Ntfs,
        "REFS" when flags is null => DevDriveKind.Unknown,
        "REFS" when (flags & DevVolume) != 0 => DevDriveKind.DevDrive,
        "REFS" => DevDriveKind.ReFs,
        null or "" => DevDriveKind.Unknown,
        _ => DevDriveKind.Other
    };

    internal static DevDriveKind Detect(string path) =>
        OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22621) && Path.IsPathFullyQualified(path) &&
        !path.StartsWith(@"\\", StringComparison.Ordinal) && !path.StartsWith("//", StringComparison.Ordinal)
            ? DetectWindows(path)
            : DevDriveKind.Unknown;

    [SupportedOSPlatform("windows")]
    private static DevDriveKind DetectWindows(string path)
    {
        string? root = Path.GetPathRoot(path);
        if (string.IsNullOrEmpty(root) || GetDriveTypeW(root) != 3) // DRIVE_FIXED
            return DevDriveKind.Unknown;

        using SafeFileHandle directory = CreateFileW(path, 0, ShareAll, 0, OpenExisting, BackupSemantics, 0);
        if (directory.IsInvalid)
            return DevDriveKind.Unknown;
        const int FileSystemCapacity = 32;
        char* fileSystemBuffer = stackalloc char[FileSystemCapacity];
        if (!GetVolumeInformationByHandleW(directory, null, 0, null, null, null, fileSystemBuffer, FileSystemCapacity))
            return DevDriveKind.Unknown;

        string fileSystem = new(MemoryMarshal.CreateReadOnlySpanFromNullTerminated(fileSystemBuffer));
        return Classify(fileSystem, fileSystem.Equals("ReFS", StringComparison.OrdinalIgnoreCase) ? QueryFlags(path) : null);
    }

    [SupportedOSPlatform("windows")]
    private static uint? QueryFlags(string path)
    {
        const int PathCapacity = 32768;
        char* mount = stackalloc char[PathCapacity];
        if (!GetVolumePathNameW(path, mount, PathCapacity))
            return null;

        // A filesystem handle to the mount root can query the state without opening the raw volume.
        string mountPath = new(MemoryMarshal.CreateReadOnlySpanFromNullTerminated(mount));
        if (GetDriveTypeW(mountPath) != 3)
            return null;
        using SafeFileHandle volume = CreateFileW(mountPath, ReadAttributes, ShareAll, 0, OpenExisting, BackupSemantics, 0);
        if (volume.IsInvalid)
            return null;

        var query = new PersistentVolumeInformation { Version = 1, Mask = DevVolume };
        PersistentVolumeInformation result = default;
        return DeviceIoControl(volume, QueryPersistentVolumeState, &query, (uint)sizeof(PersistentVolumeInformation),
            &result, (uint)sizeof(PersistentVolumeInformation), out uint bytes, 0) && bytes >= sizeof(PersistentVolumeInformation)
            ? result.Flags : null;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PersistentVolumeInformation
    {
        public uint Flags, Mask, Version, Reserved;
    }

    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial SafeFileHandle CreateFileW(string name, uint access, uint share, nint security, uint creation, uint flags, nint template);

    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint GetDriveTypeW(string root);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetVolumeInformationByHandleW(SafeFileHandle file, char* volumeName, uint volumeNameCapacity,
        uint* serial, uint* maxComponentLength, uint* flags, char* fileSystem, uint fileSystemCapacity);

    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetVolumePathNameW(string path, char* mountPath, uint capacity);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeviceIoControl(SafeFileHandle volume, uint control, void* input, uint inputSize,
        void* output, uint outputSize, out uint bytes, nint overlapped);
}
