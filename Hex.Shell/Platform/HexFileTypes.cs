using System.Runtime.Versioning;

using Hex.Platform;

using Microsoft.Win32;

namespace Hex.Shell;

/// <summary>Adds Hex as a per-user Open with candidate without assigning any default.</summary>
[SupportedOSPlatform("windows")]
internal static class HexFileTypes
{
    internal static string ProgId(bool dev) => HexAssociationSpecs.EditorProgId(dev);
    internal static string Name(bool dev) => HexAssociationSpecs.EditorName(dev);

    internal static bool Installed(RegistryKey user, string exe, string progId, string name) =>
        HexShellRegistration.Installed(user, HexAssociationSpecs.Editor(exe, progId, name, applicationEntry: false));

    internal static void Set(RegistryKey user, string exe, string progId, string name, bool applicationEntry,
        bool enabled, IEnumerable<string>? extensions = null) =>
        HexShellRegistration.Set(user, HexAssociationSpecs.Editor(exe, progId, name, applicationEntry), enabled, extensions);

    internal static void NotifyShell() => HexShellRegistration.NotifyShell();
}
