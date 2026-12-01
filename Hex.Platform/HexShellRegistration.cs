using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Microsoft.Win32;

namespace Hex.Platform;

/// <summary>The paths and values a Hex face contributes to per-user file associations.</summary>
public sealed record HexAssociationSpec(string Exe, string ProgId, string Name, string Command,
    string TypeName, string Description, string Capabilities, string ExtensionLedger, string OwnershipConflict)
{
    public string? OwnedCapabilitiesRoot { get; init; }
    public bool FriendlyTypeName { get; init; }
    public bool CapabilitiesIcon { get; init; }
    public bool GuardRegisteredApplication { get; init; }
    public bool ScanLegacyExtensionsOnRemove { get; init; }
    public bool RegisterApplicationExecutable { get; init; }
}

/// <summary>Writes owned Open with and Default apps entries without changing the user's default association.</summary>
[SupportedOSPlatform("windows")]
public static class HexShellRegistration
{
    private const string Classes = @"Software\Classes\";
    private const string Registered = @"Software\RegisteredApplications";
    private const string Applications = Classes + "Applications";
    private const string Application = Applications + @"\Hex.exe";
    private const string ApplicationOwner = "HexExecutable";
    private const string CreatedApplications = "HexCreatedApplications";
    private const string OpenCommand = @"shell\open\command";
    private const string OpenWith = @"\OpenWithProgids";
    private const string FileAssociations = @"\FileAssociations";
    private const int CreatedExtension = 1;
    private const int CreatedOpenWith = 2;

    public static bool Installed(RegistryKey user, HexAssociationSpec spec)
    {
        using RegistryKey? registered = user.OpenSubKey(Registered);
        return Matches(registered, spec.Name, spec.Capabilities) && OwnsProgram(user, spec, Classes + spec.ProgId);
    }

    public static void Set(RegistryKey user, HexAssociationSpec spec, bool enabled, IEnumerable<string>? extensions = null)
    {
        string program = Classes + spec.ProgId;
        bool ownsProgram = OwnsProgram(user, spec, program);
        using (RegistryKey? existing = user.OpenSubKey(program))
        {
            if (existing is not null && !ownsProgram)
            {
                if (enabled)
                    throw new IOException(spec.OwnershipConflict);
                return;
            }
        }

        if (spec.GuardRegisteredApplication && enabled)
        {
            using RegistryKey? registered = user.OpenSubKey(Registered);
            if (registered?.GetValue(spec.Name) is string existing &&
                !existing.Equals(spec.Capabilities, StringComparison.OrdinalIgnoreCase))
                throw new IOException("Another application owns this Default apps registration.");
        }

        var wanted = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (enabled && extensions is not null)
            wanted.UnionWith(extensions.Where(IsExtension));

        RemoveOutdatedExtensions(user, spec, program, enabled, ownsProgram, wanted);
        if (!enabled)
        {
            RemoveRegistration(user, spec, program, ownsProgram);
            return;
        }

        string iconValue = $"\"{spec.Exe}\",0";
        using RegistryKey prog = user.CreateSubKey(program);
        prog.SetValue("", spec.TypeName);
        if (spec.FriendlyTypeName)
            prog.SetValue("FriendlyTypeName", spec.TypeName);
        using (RegistryKey icon = prog.CreateSubKey("DefaultIcon"))
            icon.SetValue("", iconValue);
        using (RegistryKey command = prog.CreateSubKey(OpenCommand))
            command.SetValue("", spec.Command);

        using RegistryKey capabilities = user.CreateSubKey(spec.Capabilities);
        capabilities.SetValue("ApplicationName", spec.Name);
        capabilities.SetValue("ApplicationDescription", spec.Description);
        if (spec.CapabilitiesIcon)
            capabilities.SetValue("ApplicationIcon", iconValue);

        using RegistryKey associations = capabilities.CreateSubKey("FileAssociations");
        using RegistryKey ledger = prog.CreateSubKey(spec.ExtensionLedger);
        foreach (string previous in associations.GetValueNames())
            if (!wanted.Contains(previous))
                associations.DeleteValue(previous, throwOnMissingValue: false);

        foreach (string extension in wanted)
        {
            string path = Classes + extension;
            if (ledger.GetValue(extension) is null)
            {
                using RegistryKey? existing = user.OpenSubKey(path);
                using RegistryKey? existingOpenWith = user.OpenSubKey(path + OpenWith);
                int flags = (existing is null ? CreatedExtension : 0) |
                    (existingOpenWith is null ? CreatedOpenWith : 0);
                ledger.SetValue(extension, flags);
            }
            using RegistryKey openWith = user.CreateSubKey(path + OpenWith);
            openWith.SetValue(spec.ProgId, Array.Empty<byte>(), RegistryValueKind.None);
            associations.SetValue(extension, spec.ProgId);
        }

        if (spec.RegisterApplicationExecutable)
            WriteApplicationExecutable(user, spec, wanted);
        using RegistryKey registeredApps = user.CreateSubKey(Registered);
        registeredApps.SetValue(spec.Name, spec.Capabilities);
    }

    /// <summary>Registers or removes Hex's own URL protocol.</summary>
    public static void SetEditorProtocol(RegistryKey user, string exe, bool enabled)
    {
        const string path = Classes + "hex";
        string command = HexAssociationSpecs.EditorCommand(exe);
        bool owned;
        using (RegistryKey? key = user.OpenSubKey(path + @"\" + OpenCommand))
            owned = Matches(key, "", command);

        if (!enabled)
        {
            if (owned)
                user.DeleteSubKeyTree(path, throwOnMissingSubKey: false);
            return;
        }

        using RegistryKey? existing = user.OpenSubKey(path);
        if (existing is not null && !owned)
            return;

        using RegistryKey protocol = user.CreateSubKey(path);
        protocol.SetValue("", "URL:Hex");
        protocol.SetValue("URL Protocol", "");
        using RegistryKey open = protocol.CreateSubKey(OpenCommand);
        open.SetValue("", command);
    }

    public static void NotifyShell() => SHChangeNotify(0x08000000, 0, 0, 0);

    [DllImport("shell32.dll")]
    private static extern void SHChangeNotify(int eventId, uint flags, nint first, nint second);

    private static bool Matches(RegistryKey? key, string name, string value) =>
        key?.GetValue(name) is string registered && registered.Equals(value, StringComparison.OrdinalIgnoreCase);

    private static bool OwnsProgram(RegistryKey user, HexAssociationSpec spec, string program)
    {
        using RegistryKey? command = user.OpenSubKey(program + @"\" + OpenCommand);
        return Matches(command, "", spec.Command);
    }

    private static void RemoveOutdatedExtensions(RegistryKey user, HexAssociationSpec spec, string program,
        bool enabled, bool ownsProgram, HashSet<string> wanted)
    {
        using RegistryKey? ledger = user.OpenSubKey(program + @"\" + spec.ExtensionLedger, writable: enabled);
        string[] previous;
        if (spec.ScanLegacyExtensionsOnRemove && !enabled && ownsProgram)
        {
            using RegistryKey? classes = user.OpenSubKey(Classes.TrimEnd('\\'));
            previous = classes?.GetSubKeyNames().Where(IsExtension).ToArray() ?? [];
        }
        else if (spec.ScanLegacyExtensionsOnRemove)
        {
            using RegistryKey? associations = user.OpenSubKey(spec.Capabilities + FileAssociations);
            previous = associations?.GetValueNames() ?? [];
        }
        else
        {
            previous = ledger?.GetValueNames() ?? [];
        }

        foreach (string extension in previous)
        {
            if (wanted.Contains(extension))
                continue;
            string path = Classes + extension;
            using (RegistryKey? openWith = user.OpenSubKey(path + OpenWith, writable: true))
                openWith?.DeleteValue(spec.ProgId, throwOnMissingValue: false);
            int flags = ledger?.GetValue(extension) is int ownedKeys ? ownedKeys : 0;
            if ((flags & CreatedOpenWith) != 0)
                RemoveEmpty(user, path + OpenWith);
            if ((flags & CreatedExtension) != 0)
                RemoveEmpty(user, path);
            if (enabled)
                ledger?.DeleteValue(extension, throwOnMissingValue: false);
        }
    }

    private static void RemoveRegistration(RegistryKey user, HexAssociationSpec spec, string program, bool ownsProgram)
    {
        using (RegistryKey? registered = user.OpenSubKey(Registered, writable: true))
            if (Matches(registered, spec.Name, spec.Capabilities))
                registered!.DeleteValue(spec.Name, throwOnMissingValue: false);

        if (ownsProgram)
        {
            user.DeleteSubKeyTree(program, throwOnMissingSubKey: false);
            if (spec.OwnedCapabilitiesRoot is { } root)
            {
                user.DeleteSubKeyTree(root, throwOnMissingSubKey: false);
                RemoveEmpty(user, root[..root.LastIndexOf('\\')]);
            }
        }
        if (spec.RegisterApplicationExecutable)
        {
            using RegistryKey? existing = user.OpenSubKey(Application);
            if (Matches(existing, ApplicationOwner, spec.Exe))
            {
                bool removeParent = existing!.GetValue(CreatedApplications) is 1;
                user.DeleteSubKeyTree(Application, throwOnMissingSubKey: false);
                if (removeParent)
                    RemoveEmpty(user, Applications);
            }
        }
    }

    private static void WriteApplicationExecutable(RegistryKey user, HexAssociationSpec spec, HashSet<string> wanted)
    {
        using RegistryKey? prior = user.OpenSubKey(Application);
        if (prior is not null && !Matches(prior, ApplicationOwner, spec.Exe))
            return;

        using RegistryKey? applications = user.OpenSubKey(Applications);
        using RegistryKey app = user.CreateSubKey(Application);
        app.SetValue(ApplicationOwner, spec.Exe);
        if (applications is null)
            app.SetValue(CreatedApplications, 1);
        app.SetValue("FriendlyAppName", spec.Name);
        using (RegistryKey command = app.CreateSubKey(OpenCommand))
            command.SetValue("", spec.Command);
        using RegistryKey types = app.CreateSubKey("SupportedTypes");
        foreach (string previous in types.GetValueNames())
            if (!wanted.Contains(previous))
                types.DeleteValue(previous, throwOnMissingValue: false);
        foreach (string extension in wanted)
            types.SetValue(extension, "");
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
