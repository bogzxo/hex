using System.Runtime.Versioning;
using System.Security;

using Horizon.Logging;

using Microsoft.Win32;

namespace Hex.Shell;

/// <summary>Registers the display identity Windows uses for unpackaged Hex notifications.</summary>
[SupportedOSPlatform("windows")]
internal static class HexAppRegistration
{
    internal static void Register(string appId, string displayName, string iconPath)
    {
        try
        {
            using RegistryKey key = Registry.CurrentUser.CreateSubKey(@"Software\Classes\AppUserModelId\" + appId);
            if (!Equals(key.GetValue("DisplayName"), displayName))
                key.SetValue("DisplayName", displayName, RegistryValueKind.String);
            if (!Equals(key.GetValue("IconUri"), iconPath))
                key.SetValue("IconUri", iconPath, RegistryValueKind.String);
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or IOException or SecurityException)
        {
            Log.Warning($"[Windows] Could not register the Hex notification identity. {ex.Message}");
        }
    }
}
