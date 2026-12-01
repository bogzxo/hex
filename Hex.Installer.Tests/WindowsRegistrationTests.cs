using Hex.Platform;
using Hex.Shell;
using Microsoft.Win32;

namespace Hex.Installation.Tests;

public sealed class WindowsRegistrationTests
{
    [Fact]
    public void Persists_the_Windows_choices()
    {
        var selected = new InstallChoices(WindowsExplorerMenu: true, WindowsFileTypes: true);
        Assert.Equal(selected, InstallChoices.FromJson(selected.ToJson()));
        Assert.NotEqual(new InstallChoices(), selected);
        Assert.False(InstallChoices.FromJson(null).WindowsExplorerMenu);
        Assert.False(InstallChoices.FromJson(null).WindowsFileTypes);
    }

    [Theory]
    [InlineData(false, false, "bogzxo.Hex.Dawn")]
    [InlineData(false, true, "bogzxo.Hex.Dusk")]
    [InlineData(true, false, "bogzxo.Hex.Dawn.Dev")]
    [InlineData(true, true, "bogzxo.Hex.Dusk.Dev")]
    public void Shortcuts_target_the_selected_mode_and_channel(bool dev, bool dusk, string expectedId)
    {
        if (!OperatingSystem.IsWindows())
            return;

        string folder = Directory.CreateTempSubdirectory("HexW6ShortcutTest-").FullName;
        try
        {
            string exe = Environment.ProcessPath!;
            string link = Path.Combine(folder, "Hex-W6-test.lnk");
            string appId = PlatformRegistration.InstalledAppId(dev, dusk);
            Assert.Equal(expectedId, appId);
            WindowsShortcut.Create(link, exe, dusk ? "--dusk" : "", folder, exe, appId);
            Assert.Equal(exe, WindowsShortcut.ReadTarget(link), ignoreCase: true);
        }
        finally { Directory.Delete(folder, recursive: true); }
    }

    [Fact]
    public void Installer_removes_only_its_Explorer_protocol_and_toast_keys()
    {
        if (!OperatingSystem.IsWindows())
            return;

        string key = @"Software\bogzxo\HexTests\" + Guid.NewGuid().ToString("N");
        const string exe = @"C:\Hex W6 Test\Hex.exe";
        const string other = @"C:\Other Hex W6 Test\Hex.exe";
        const string icon = @"C:\Hex W6 Test\Assets\hex_icon.png";
        const string verb = "HexW6Test";
        try
        {
            using RegistryKey registry = Registry.CurrentUser.CreateSubKey(key);
            HexExplorerMenu.Set(registry, exe, verb, "Open in Hex W6 Test", true);
            HexShellRegistration.SetEditorProtocol(registry, exe, true);
            string dawn = PlatformRegistration.InstalledAppId(false, false);
            string dusk = PlatformRegistration.InstalledAppId(false, true);
            const string toastKeys = @"Software\Classes\AppUserModelId\";
            using (RegistryKey identity = registry.CreateSubKey(toastKeys + dawn))
                identity.SetValue("IconUri", new Uri(icon).AbsoluteUri);
            using (RegistryKey identity = registry.CreateSubKey(toastKeys + dusk))
                identity.SetValue("IconUri", other);

            Assert.True(HexExplorerMenu.Installed(registry, exe, verb));
            Assert.True(HexExplorerMenu.OwnsCommand(registry, @"Software\Classes\Directory\Background\shell\" + verb,
                HexExplorerMenu.Command(exe, "%V")));
            Assert.Throws<IOException>(() =>
            {
                if (OperatingSystem.IsWindows())
                    HexExplorerMenu.Set(registry, other, verb, "Other", true);
            });
            HexExplorerMenu.Set(registry, other, verb, "", false);
            HexShellRegistration.SetEditorProtocol(registry, other, false);
            Assert.True(HexExplorerMenu.Installed(registry, exe, verb));
            Assert.True(HexExplorerMenu.OwnsCommand(registry, @"Software\Classes\hex\shell\open", HexExplorerMenu.Command(exe)));

            HexExplorerMenu.Set(registry, exe, verb, "", false);
            HexShellRegistration.SetEditorProtocol(registry, exe, false);
            PlatformRegistration.RemoveToastIdentity(registry, icon, dawn);
            PlatformRegistration.RemoveToastIdentity(registry, icon, dusk);
            Assert.False(HexExplorerMenu.Installed(registry, exe, verb));
            Assert.Null(registry.OpenSubKey(@"Software\Classes\hex"));
            Assert.Null(registry.OpenSubKey(toastKeys + dawn));
            using RegistryKey untouched = registry.OpenSubKey(toastKeys + dusk)!;
            Assert.Equal(other, untouched.GetValue("IconUri"));
        }
        finally { Registry.CurrentUser.DeleteSubKeyTree(key, throwOnMissingSubKey: false); }
    }
}
