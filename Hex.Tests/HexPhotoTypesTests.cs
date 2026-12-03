using Hex.Shell;
using Microsoft.Win32;

namespace Hex.Tests;

/// <summary>Hex Photos registered with Windows as a picture viewer, per user, and taken back to exactly what was there.</summary>
public sealed class HexPhotoTypesTests
{
    private const string Exe = @"C:\Hex Photos test\Hex.exe";

    [Fact]
    public void RegisteringWritesTheProgIdOpenWithAndCapabilities()
    {
        if (!OperatingSystem.IsWindows())
            return;

        string key = @"Software\bogzxo\HexTests\" + Guid.NewGuid().ToString("N");
        try
        {
            using RegistryKey registry = Registry.CurrentUser.CreateSubKey(key);
            Assert.False(HexPhotoTypes.Installed(registry, Exe, dev: false));

            HexPhotoTypes.Set(registry, Exe, dev: false, enabled: true, [".jpg", ".png", @"bad\key"]);
            Assert.True(HexPhotoTypes.Installed(registry, Exe, dev: false));

            using (RegistryKey command = registry.OpenSubKey(@"Software\Classes\bogzxo.Hex.Photo\shell\open\command")!)
                Assert.Equal("\"C:\\Hex Photos test\\Hex.exe\" --photo \"%1\"", command.GetValue(""));
            using (RegistryKey openWith = registry.OpenSubKey(@"Software\Classes\.jpg\OpenWithProgids")!)
                Assert.Contains("bogzxo.Hex.Photo", openWith.GetValueNames());
            using (RegistryKey associations = registry.OpenSubKey(@"Software\bogzxo\Hex Photos\Capabilities\FileAssociations")!)
                Assert.Equal("bogzxo.Hex.Photo", associations.GetValue(".png"));
            using (RegistryKey registered = registry.OpenSubKey(@"Software\RegisteredApplications")!)
                Assert.Equal(@"Software\bogzxo\Hex Photos\Capabilities", registered.GetValue("Hex Photos"));
            Assert.Null(registry.OpenSubKey(@"Software\Classes\bad"));
            // Never the editor's application key
            Assert.Null(registry.OpenSubKey(@"Software\Classes\Applications"));

            HexPhotoTypes.Set(registry, Exe, dev: false, enabled: false);
            Assert.False(HexPhotoTypes.Installed(registry, Exe, dev: false));
            using RegistryKey classes = registry.OpenSubKey(@"Software\Classes")!;
            Assert.Empty(classes.GetSubKeyNames());
            using RegistryKey after = registry.OpenSubKey(@"Software\RegisteredApplications")!;
            Assert.Empty(after.GetValueNames());
            Assert.Null(registry.OpenSubKey(@"Software\bogzxo"));
        }
        finally { Registry.CurrentUser.DeleteSubKeyTree(key, throwOnMissingSubKey: false); }
    }

    [Fact]
    public void UnregisteringLeavesWhatOthersWroteAndTheEditorsFileTypes()
    {
        if (!OperatingSystem.IsWindows())
            return;

        string key = @"Software\bogzxo\HexTests\" + Guid.NewGuid().ToString("N");
        try
        {
            using RegistryKey registry = Registry.CurrentUser.CreateSubKey(key);
            using (RegistryKey jpg = registry.CreateSubKey(@"Software\Classes\.jpg"))
            {
                jpg.SetValue("", "Other.Viewer");
                using RegistryKey others = jpg.CreateSubKey("OpenWithProgids");
                others.SetValue("Other.Viewer", "");
            }
            // The editor's Open with registration for a kind both have
            HexFileTypes.Set(registry, Exe, "W6Test.Hex", "Hex W6 Test", true, true, [".svg"]);

            HexPhotoTypes.Set(registry, Exe, dev: false, enabled: true, [".jpg", ".svg", ".webp"]);
            // Kinds dropped on a later register are taken back alone
            HexPhotoTypes.Set(registry, Exe, dev: false, enabled: true, [".jpg", ".svg"]);
            Assert.Null(registry.OpenSubKey(@"Software\Classes\.webp"));

            // Another Hex.exe can't take it over
            Assert.Throws<IOException>(() =>
            {
                if (OperatingSystem.IsWindows())
                    HexPhotoTypes.Set(registry, @"C:\Other\Hex.exe", dev: false, enabled: true, [".jpg"]);
            });

            HexPhotoTypes.Set(registry, Exe, dev: false, enabled: false);
            using (RegistryKey jpg = registry.OpenSubKey(@"Software\Classes\.jpg")!)
                Assert.Equal("Other.Viewer", jpg.GetValue(""));
            using (RegistryKey openWith = registry.OpenSubKey(@"Software\Classes\.jpg\OpenWithProgids")!)
                Assert.Equal(["Other.Viewer"], openWith.GetValueNames());
            using (RegistryKey svg = registry.OpenSubKey(@"Software\Classes\.svg\OpenWithProgids")!)
                Assert.Equal(["W6Test.Hex"], svg.GetValueNames());
            Assert.NotNull(registry.OpenSubKey(@"Software\Classes\W6Test.Hex"));
            Assert.Null(registry.OpenSubKey(@"Software\Classes\bogzxo.Hex.Photo"));

            // And the editor's going leaves nothing of Hex Photos' to trip over either
            HexFileTypes.Set(registry, Exe, "W6Test.Hex", "Hex W6 Test", true, false);
            Assert.Null(registry.OpenSubKey(@"Software\Classes\.svg"));
        }
        finally { Registry.CurrentUser.DeleteSubKeyTree(key, throwOnMissingSubKey: false); }
    }

    [Fact]
    public void DefaultAppsOpensOnHexPhotos()
    {
        if (!OperatingSystem.IsWindows())
            return;
        Assert.StartsWith("ms-settings:defaultapps?registeredAppUser=Hex%20Photos", HexPhotoTypes.DefaultAppsUri, StringComparison.Ordinal);
    }
}
