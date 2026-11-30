using System.Runtime.Versioning;
using Microsoft.Win32;

namespace Hex.Shell;

/// <summary>Per-user classic Explorer verbs for files, directories and directory backgrounds.</summary>
[SupportedOSPlatform("windows")]
internal static class HexExplorerMenu
{
    private static readonly (string Shell, string Argument)[] Places =
    [
        (@"Software\Classes\*\shell", "%1"),
        (@"Software\Classes\Directory\shell", "%1"),
        (@"Software\Classes\Directory\Background\shell", "%V")
    ];

    internal static string Verb(bool dev) => dev ? "HexDev" : "Hex";

    internal static bool Installed(RegistryKey user, string exe, string verb) =>
        Places.All(place => OwnsCommand(user, $@"{place.Shell}\{verb}", Command(exe, place.Argument)));

    internal static void Set(RegistryKey user, string exe, string verb, string title, bool enabled)
    {
        foreach ((string shell, string argument) in Places)
        {
            string path = $@"{shell}\{verb}";
            string command = Command(exe, argument);
            if (!enabled)
            {
                if (OwnsCommand(user, path, command))
                    user.DeleteSubKeyTree(path, throwOnMissingSubKey: false);
                continue;
            }

            using RegistryKey? existing = user.OpenSubKey(path);
            if (existing is not null && !OwnsCommand(user, path, command))
                throw new IOException("Another Hex installation owns the Explorer menu entry.");
        }

        if (!enabled)
            return;

        foreach ((string shell, string argument) in Places)
        {
            using RegistryKey entry = user.CreateSubKey($@"{shell}\{verb}");
            entry.SetValue("", title);
            entry.SetValue("Icon", $"\"{exe}\",0");
            using RegistryKey command = entry.CreateSubKey("command");
            command.SetValue("", Command(exe, argument));
        }
    }

    internal static string Command(string exe, string argument = "%1") => $"\"{exe}\" \"{argument}\"";

    internal static bool OwnsCommand(RegistryKey user, string key, string command)
    {
        using RegistryKey? registered = user.OpenSubKey($@"{key}\command");
        return registered?.GetValue("") is string value && value.Equals(command, StringComparison.OrdinalIgnoreCase);
    }
}
