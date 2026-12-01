using System.Diagnostics;
using System.Runtime.Versioning;

using Microsoft.Win32;

namespace Hex.Shell;

// Hex Photos' registration for this Hex.exe and the user's own registry: the settings row's and the module switch's way in.
// Apart from HexPhotoTypes.cs, which the installer compiles in too and which knows nothing of the running Hex.
internal static partial class HexPhotoTypes
{
    /* For the settings row and the module switch, this Hex.exe and the user's own registry */

    /// <summary>Whether this Hex is registered as a picture viewer.</summary>
    public static bool IsRegistered
    {
        get
        {
            try
            {
                return Environment.ProcessPath is { } exe && Installed(Registry.CurrentUser, exe, HexVersion.Dev);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
            {
                return false;
            }
        }
    }

    /// <summary>Registers this Hex as a picture viewer for every picture kind, null when it could, why not otherwise.</summary>
    public static string? Register() => Write(enabled: true);

    /// <summary>Takes the registration back, null when it could, why not otherwise.</summary>
    public static string? Unregister() => Write(enabled: false);

    private static string? Write(bool enabled)
    {
        if (Environment.ProcessPath is not { } exe)
            return "Hex doesn't know where its exe is";
        try
        {
            Set(Registry.CurrentUser, exe, HexVersion.Dev, enabled, enabled ? Hex.Core.Photos.PhotoKinds.Registered : null);
            HexFileTypes.NotifyShell();
            return null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return e.Message;
        }
    }

    /// <summary>The settings page where the person makes Hex Photos the one pictures open in, on Hex Photos.</summary>
    public static string DefaultAppsUri => "ms-settings:defaultapps?registeredAppUser=" + Uri.EscapeDataString(Name(HexVersion.Dev));

    /// <summary>Opens Settings, Default apps, on Hex Photos. Null when it could, why not otherwise.</summary>
    public static string? OpenDefaultApps()
    {
        try
        {
            Process.Start(new ProcessStartInfo(DefaultAppsUri) { UseShellExecute = true })?.Dispose();
            return null;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return e.Message;
        }
    }
}
