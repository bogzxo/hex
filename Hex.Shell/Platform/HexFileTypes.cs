using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using Microsoft.Win32;

namespace Hex.Shell;

/// <summary>Adds Hex as a per-user Open with candidate without assigning any default.</summary>
[SupportedOSPlatform("windows")]
internal static partial class HexFileTypes
{
    private const string Classes = @"Software\Classes\";
    private const string Registered = @"Software\RegisteredApplications";
    private const string Applications = Classes + "Applications";
    private const string Application = Applications + @"\Hex.exe";
    private const string Owner = "HexExecutable";
    private const string OwnApplications = "HexCreatedApplications";
    private const string OpenWithKeys = @"\HexOpenWithKeys";
    private const int CreatedExtension = 1;
    private const int CreatedOpenWith = 2;
    private const string Open = @"\shell\open";
    private const string Capabilities = @"\Capabilities";
    private const string FileAssociations = Capabilities + @"\FileAssociations";
    private const string OpenWith = @"\OpenWithProgids";

    internal static string ProgId(bool dev) => "bogzxo.Hex.File" + (dev ? ".Dev" : "");
    internal static string Name(bool dev) => dev ? "Hex Dev" : "Hex";

    internal static bool Installed(RegistryKey user, string exe, string progId, string name)
    {
        using RegistryKey? registered = user.OpenSubKey(Registered);
        return registered?.GetValue(name) is string capability &&
            capability.Equals(Classes + progId + Capabilities, StringComparison.OrdinalIgnoreCase) &&
            HexExplorerMenu.OwnsCommand(user, Classes + progId + Open, HexExplorerMenu.Command(exe));
    }

    internal static void Set(RegistryKey user, string exe, string progId, string name, bool applicationEntry,
        bool enabled, IEnumerable<string>? extensions = null)
    {
        string path = Classes + progId;
        string commandLine = HexExplorerMenu.Command(exe);
        bool owned = HexExplorerMenu.OwnsCommand(user, path + Open, commandLine);
        using (RegistryKey? existing = user.OpenSubKey(path))
        {
            if (existing is not null && !owned)
            {
                if (enabled)
                    throw new IOException("Another Hex installation owns this file type registration.");
                return;
            }
        }

        using (RegistryKey? registered = user.OpenSubKey(Registered))
        {
            if (enabled && registered?.GetValue(name) is string existing &&
                !existing.Equals(path + Capabilities, StringComparison.OrdinalIgnoreCase))
                throw new IOException("Another application owns this Default apps registration.");
        }

        using RegistryKey? appRegistration = applicationEntry ? user.OpenSubKey(Application) : null;
        bool ownApplication = appRegistration?.GetValue(Owner) is string owner &&
            owner.Equals(exe, StringComparison.OrdinalIgnoreCase);
        applicationEntry &= appRegistration is null || ownApplication;

        var wanted = enabled
            ? new HashSet<string>((extensions ?? []).Where(IsExtension), StringComparer.OrdinalIgnoreCase)
            : new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        if (enabled)
        {
            using RegistryKey command = user.CreateSubKey(path + Open + @"\command");
            command.SetValue("", commandLine);
        }

        // Look up the old extensions from the registered capability map, which also lets older installers clean up
        // after languages are removed. Scan extension keys when removing the integration to clear stale entries too.
        using (RegistryKey? associations = user.OpenSubKey(path + FileAssociations))
        {
            string[] previous = associations?.GetValueNames() ?? [];
            if (!enabled && owned)
            {
                using RegistryKey? classes = user.OpenSubKey(Classes.TrimEnd('\\'));
                previous = classes?.GetSubKeyNames().Where(IsExtension).ToArray() ?? [];
            }
            using RegistryKey? created = user.OpenSubKey(path + OpenWithKeys, writable: enabled);
            foreach (string extension in previous)
            {
                if (wanted.Contains(extension))
                    continue;

                int ownedKeys = created?.GetValue(extension) is int flags ? flags : 0;
                RemoveOpenWith(user, extension, progId, ownedKeys);
                if (enabled)
                    created?.DeleteValue(extension, throwOnMissingValue: false);
            }
        }

        if (!enabled)
        {
            using RegistryKey? registered = user.OpenSubKey(Registered, writable: true);
            if (registered?.GetValue(name) is string capability &&
                capability.Equals(path + Capabilities, StringComparison.OrdinalIgnoreCase))
                registered.DeleteValue(name, throwOnMissingValue: false);
            if (owned)
                user.DeleteSubKeyTree(path, throwOnMissingSubKey: false);
            if (ownApplication)
            {
                bool removeParent = appRegistration!.GetValue(OwnApplications) is 1;
                user.DeleteSubKeyTree(Application, throwOnMissingSubKey: false);
                if (removeParent)
                    RemoveEmptyKey(user, Applications);
            }
            return;
        }

        using RegistryKey prog = user.CreateSubKey(path);
        prog.SetValue("", name + " document");
        using RegistryKey icon = prog.CreateSubKey("DefaultIcon");
        icon.SetValue("", $"\"{exe}\",0");
        using RegistryKey details = prog.CreateSubKey(Capabilities.TrimStart('\\'));
        details.SetValue("ApplicationName", name);
        details.SetValue("ApplicationDescription", name + " code editor");
        using RegistryKey associationsKey = details.CreateSubKey("FileAssociations");
        foreach (string previous in associationsKey.GetValueNames())
            if (!wanted.Contains(previous))
                associationsKey.DeleteValue(previous, throwOnMissingValue: false);

        using RegistryKey createdKeys = prog.CreateSubKey(OpenWithKeys.TrimStart('\\'));
        foreach (string extension in wanted)
        {
            string extensionPath = Classes + extension;
            string openWithPath = extensionPath + OpenWith;
            if (createdKeys.GetValue(extension) is null)
            {
                using RegistryKey? existingExtension = user.OpenSubKey(extensionPath);
                using RegistryKey? existingOpenWith = user.OpenSubKey(openWithPath);
                int flags = (existingExtension is null ? CreatedExtension : 0) |
                    (existingOpenWith is null ? CreatedOpenWith : 0);
                createdKeys.SetValue(extension, flags);
            }
            using RegistryKey openWith = user.CreateSubKey(openWithPath);
            openWith.SetValue(progId, Array.Empty<byte>(), RegistryValueKind.None);
            associationsKey.SetValue(extension, progId);
        }

        if (applicationEntry)
        {
            using RegistryKey? applications = user.OpenSubKey(Applications);
            using RegistryKey app = user.CreateSubKey(Application);
            app.SetValue(Owner, exe);
            if (applications is null)
                app.SetValue(OwnApplications, 1);
            app.SetValue("FriendlyAppName", name);
            using RegistryKey appCommand = app.CreateSubKey(@"shell\open\command");
            appCommand.SetValue("", commandLine);
            using RegistryKey types = app.CreateSubKey("SupportedTypes");
            foreach (string previous in types.GetValueNames())
                if (!wanted.Contains(previous))
                    types.DeleteValue(previous, throwOnMissingValue: false);
            foreach (string extension in wanted)
                types.SetValue(extension, "");
        }

        using RegistryKey registeredApps = user.CreateSubKey(Registered);
        registeredApps.SetValue(name, path + Capabilities);
    }

    private static bool IsExtension(string extension) =>
        extension.Length is > 1 and <= 255 && extension[0] == '.' &&
        extension.AsSpan(1).IndexOfAny('\\', '/', '\0') < 0;

    private static void RemoveOpenWith(RegistryKey user, string extension, string progId, int ownedKeys)
    {
        string extensionPath = Classes + extension;
        string path = extensionPath + OpenWith;
        using (RegistryKey? openWith = user.OpenSubKey(path, writable: true))
            openWith?.DeleteValue(progId, throwOnMissingValue: false);
        if ((ownedKeys & CreatedOpenWith) != 0)
            RemoveEmptyKey(user, path);
        if ((ownedKeys & CreatedExtension) != 0)
            RemoveEmptyKey(user, extensionPath);
    }

    private static void RemoveEmptyKey(RegistryKey user, string path)
    {
        using (RegistryKey? key = user.OpenSubKey(path))
            if (key is null || key.ValueCount != 0 || key.SubKeyCount != 0)
                return;
        user.DeleteSubKey(path, throwOnMissingSubKey: false);
    }

    internal static void SetProtocol(RegistryKey user, string exe, bool enabled)
    {
        const string path = Classes + "hex";
        string commandLine = HexExplorerMenu.Command(exe);
        if (!enabled)
        {
            if (HexExplorerMenu.OwnsCommand(user, path + Open, commandLine))
                user.DeleteSubKeyTree(path, throwOnMissingSubKey: false);
            return;
        }

        using RegistryKey? existing = user.OpenSubKey(path);
        if (existing is not null && !HexExplorerMenu.OwnsCommand(user, path + Open, commandLine))
            return;
        using RegistryKey protocol = user.CreateSubKey(path);
        protocol.SetValue("", "URL:Hex");
        protocol.SetValue("URL Protocol", "");
        using RegistryKey command = protocol.CreateSubKey(@"shell\open\command");
        command.SetValue("", commandLine);
    }

    internal static void NotifyShell() => SHChangeNotify(0x08000000, 0, 0, 0);

    [LibraryImport("shell32.dll")]
    private static partial void SHChangeNotify(int eventId, uint flags, nint first, nint second);
}
