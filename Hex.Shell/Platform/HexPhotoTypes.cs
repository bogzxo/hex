using System.Runtime.Versioning;

using Hex.Platform;

using Microsoft.Win32;

namespace Hex.Shell;

/// <summary>Registers Hex Photos as a per-user picture viewer in Open with and Default apps.</summary>
[SupportedOSPlatform("windows")]
internal static partial class HexPhotoTypes
{
    internal static string Name(bool dev) => HexAssociationSpecs.PhotosName(dev);

    internal static bool Installed(RegistryKey user, string exe, bool dev) =>
        HexShellRegistration.Installed(user, HexAssociationSpecs.Photos(exe, dev));

    internal static void Set(RegistryKey user, string exe, bool dev, bool enabled, IEnumerable<string>? extensions = null) =>
        HexShellRegistration.Set(user, HexAssociationSpecs.Photos(exe, dev), enabled, extensions);
}
