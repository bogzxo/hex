using System.Diagnostics;
using System.Runtime.Versioning;

using Microsoft.Win32;

namespace Hex.Shell;

/// <summary>
/// Hex Photos put to Windows as a picture viewer of its own, per user and never as anybody's default (Windows 11 lets
/// only the person choose that, in Settings, Default apps, which <see cref="OpenDefaultApps"/> opens on it). A ProgID
/// (bogzxo.Hex.Photo) whose open command is <c>Hex.exe --photo "%1"</c>, an OpenWithProgids value under every picture kind
/// so Open with lists it, a Capabilities key and a RegisteredApplications value ("Hex Photos") so Default apps has it.
/// It never touches Applications\Hex.exe or anything of the editor's file types (<see cref="HexFileTypes"/>), and taking
/// it away takes exactly what it wrote: its own values, and the keys it made that are empty after.
/// </summary>
[SupportedOSPlatform("windows")]
internal static partial class HexPhotoTypes
{
    private const string Classes = @"Software\Classes\";
    private const string Registered = @"Software\RegisteredApplications";
    private const string Open = @"\shell\open\command";
    private const string OpenWith = @"\OpenWithProgids";
    // Under the ProgID, the extensions and which of their keys were made by Hex Photos, for taking them away again
    private const string Made = @"\HexPhotoKeys";
    private const int MADE_EXTENSION = 1, MADE_OPEN_WITH = 2;

    /// <summary>The ProgID, a nightly's of its own beside the stable one.</summary>
    internal static string ProgId(bool dev) => "bogzxo.Hex.Photo" + (dev ? ".Dev" : "");

    /// <summary>What Windows calls it in Default apps and Open with.</summary>
    internal static string Name(bool dev) => dev ? "Hex Photos Dev" : "Hex Photos";

    /// <summary>Where its capabilities are, under the user's own software key.</summary>
    internal static string CapabilitiesPath(bool dev) => @"Software\bogzxo\" + Name(dev) + @"\Capabilities";

    /// <summary>What a picture is opened with.</summary>
    internal static string Command(string exe) => $"\"{exe}\" --photo \"%1\"";

    /// <summary>Whether this Hex.exe has Hex Photos registered.</summary>
    internal static bool Installed(RegistryKey user, string exe, bool dev)
    {
        using RegistryKey? registered = user.OpenSubKey(Registered);
        if (registered?.GetValue(Name(dev)) is not string capabilities || !capabilities.Equals(CapabilitiesPath(dev), StringComparison.OrdinalIgnoreCase))
            return false;
        return Owns(user, exe, dev);
    }

    // Whether the ProgID's command is this exe's
    private static bool Owns(RegistryKey user, string exe, bool dev)
    {
        using RegistryKey? command = user.OpenSubKey(Classes + ProgId(dev) + Open);
        return command?.GetValue("") is string line && line.Equals(Command(exe), StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>
    /// Registers Hex Photos for <paramref name="extensions"/> (the picture kinds, <see cref="Hex.Core.Photos.PhotoKinds.Registered"/>)
    /// or, <paramref name="enabled"/> false, takes back exactly what it registered. Throws <see cref="IOException"/> when
    /// another Hex.exe owns the registration.
    /// </summary>
    internal static void Set(RegistryKey user, string exe, bool dev, bool enabled, IEnumerable<string>? extensions = null)
    {
        string progId = ProgId(dev), path = Classes + progId;
        bool exists;
        using (RegistryKey? existing = user.OpenSubKey(path))
            exists = existing is not null;
        bool owned = exists && Owns(user, exe, dev);
        if (exists && !owned)
        {
            if (enabled)
                throw new IOException("Another Hex installation owns the Hex Photos registration.");
            return;
        }

        var wanted = enabled
            ? new HashSet<string>((extensions ?? []).Where(IsExtension), StringComparer.OrdinalIgnoreCase)
            : new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        // What it registered before and isn't wanted now, taken back
        using (RegistryKey? made = user.OpenSubKey(path + Made, writable: true))
        {
            foreach (string extension in made?.GetValueNames() ?? [])
            {
                if (wanted.Contains(extension))
                    continue;
                Take(user, extension, progId, made!.GetValue(extension) is int flags ? flags : 0);
                made!.DeleteValue(extension, throwOnMissingValue: false);
            }
        }

        if (!enabled)
        {
            using (RegistryKey? registered = user.OpenSubKey(Registered, writable: true))
                if (registered?.GetValue(Name(dev)) is string capabilities && capabilities.Equals(CapabilitiesPath(dev), StringComparison.OrdinalIgnoreCase))
                    registered.DeleteValue(Name(dev), throwOnMissingValue: false);
            if (owned)
            {
                user.DeleteSubKeyTree(path, throwOnMissingSubKey: false);
                user.DeleteSubKeyTree(@"Software\bogzxo\" + Name(dev), throwOnMissingSubKey: false);
                RemoveEmpty(user, @"Software\bogzxo");
            }
            return;
        }

        string name = Name(dev);
        using (RegistryKey prog = user.CreateSubKey(path))
        {
            prog.SetValue("", name + " picture");
            prog.SetValue("FriendlyTypeName", name + " picture");
            using (RegistryKey icon = prog.CreateSubKey("DefaultIcon"))
                icon.SetValue("", $"\"{exe}\",0");
            using (RegistryKey command = prog.CreateSubKey(Open.TrimStart('\\')))
                command.SetValue("", Command(exe));
        }

        using RegistryKey capabilitiesKey = user.CreateSubKey(CapabilitiesPath(dev));
        capabilitiesKey.SetValue("ApplicationName", name);
        capabilitiesKey.SetValue("ApplicationDescription", "Hex Photos, the picture viewer of Hex");
        capabilitiesKey.SetValue("ApplicationIcon", $"\"{exe}\",0");
        using RegistryKey associations = capabilitiesKey.CreateSubKey("FileAssociations");
        foreach (string previous in associations.GetValueNames())
            if (!wanted.Contains(previous))
                associations.DeleteValue(previous, throwOnMissingValue: false);

        using RegistryKey madeKeys = user.CreateSubKey(path + Made);
        foreach (string extension in wanted)
        {
            string extensionPath = Classes + extension;
            if (madeKeys.GetValue(extension) is null)
            {
                int flags;
                using (RegistryKey? hadExtension = user.OpenSubKey(extensionPath))
                using (RegistryKey? hadOpenWith = user.OpenSubKey(extensionPath + OpenWith))
                    flags = (hadExtension is null ? MADE_EXTENSION : 0) | (hadOpenWith is null ? MADE_OPEN_WITH : 0);
                madeKeys.SetValue(extension, flags);
            }
            using (RegistryKey openWith = user.CreateSubKey(extensionPath + OpenWith))
                openWith.SetValue(progId, Array.Empty<byte>(), RegistryValueKind.None);
            associations.SetValue(extension, progId);
        }

        using RegistryKey registeredApps = user.CreateSubKey(Registered);
        registeredApps.SetValue(name, CapabilitiesPath(dev));
    }

    // Its value out of an extension's OpenWithProgids, and the keys it made there if nothing else is in them now
    private static void Take(RegistryKey user, string extension, string progId, int flags)
    {
        string extensionPath = Classes + extension, openWithPath = extensionPath + OpenWith;
        using (RegistryKey? openWith = user.OpenSubKey(openWithPath, writable: true))
            openWith?.DeleteValue(progId, throwOnMissingValue: false);
        if ((flags & MADE_OPEN_WITH) != 0)
            RemoveEmpty(user, openWithPath);
        if ((flags & MADE_EXTENSION) != 0)
            RemoveEmpty(user, extensionPath);
    }

    private static void RemoveEmpty(RegistryKey user, string path)
    {
        using (RegistryKey? key = user.OpenSubKey(path))
            if (key is null || key.ValueCount != 0 || key.SubKeyCount != 0)
                return;
        user.DeleteSubKey(path, throwOnMissingSubKey: false);
    }

    private static bool IsExtension(string extension) =>
        extension.Length is > 1 and <= 255 && extension[0] == '.' && extension.AsSpan(1).IndexOfAny('\\', '/', '\0') < 0;
}
