using Hex.Shell;
using Horizon.HIDL.Runtime;
using Microsoft.Win32;
using Xunit;

namespace Hex.Tests;

public sealed class HexFileTypesTests
{
    [Fact]
    public void Settings_registers_known_extensions_and_removes_the_Open_with_entries()
    {
        if (!OperatingSystem.IsWindows())
            return;

        string key = @"Software\bogzxo\HexTests\" + Guid.NewGuid().ToString("N");
        const string exe = @"C:\Hex W6 test\Hex.exe";
        try
        {
            using RegistryKey registry = Registry.CurrentUser.CreateSubKey(key);
            var settings = new WindowsSource(registry, exe);
            string progId = HexFileTypes.ProgId(HexVersion.Dev);

            Assert.False(Assert.IsType<BooleanValue>(settings.Get("file_types")).Value);
            settings.Set("file_types", Values.Bool(true));
            Assert.True(Assert.IsType<BooleanValue>(settings.Get("file_types")).Value);

            using (RegistryKey command = registry.OpenSubKey($@"Software\Classes\{progId}\shell\open\command")!)
                Assert.Equal("\"C:\\Hex W6 test\\Hex.exe\" \"%1\"", command.GetValue(""));
            using (RegistryKey json = registry.OpenSubKey(@"Software\Classes\.json")!)
                Assert.Null(json.GetValue(""));
            using (RegistryKey openWith = registry.OpenSubKey(@"Software\Classes\.json\OpenWithProgids")!)
                Assert.Contains(progId, openWith.GetValueNames());
            if (!HexVersion.Dev)
            {
                using RegistryKey supported = registry.OpenSubKey(@"Software\Classes\Applications\Hex.exe\SupportedTypes")!;
                Assert.Contains(".json", supported.GetValueNames());
                Assert.Contains(".cs", supported.GetValueNames());
            }

            settings.Reset("file_types");
            Assert.False(Assert.IsType<BooleanValue>(settings.Get("file_types")).Value);
            using RegistryKey classes = registry.OpenSubKey(@"Software\Classes")!;
            Assert.Empty(classes.GetSubKeyNames());
            using RegistryKey registered = registry.OpenSubKey(@"Software\RegisteredApplications")!;
            Assert.Empty(registered.GetValueNames());
        }
        finally { Registry.CurrentUser.DeleteSubKeyTree(key, throwOnMissingSubKey: false); }
    }

    [Fact]
    public void Updating_and_uninstalling_preserves_the_default_and_other_handlers()
    {
        if (!OperatingSystem.IsWindows())
            return;

        string key = @"Software\bogzxo\HexTests\" + Guid.NewGuid().ToString("N");
        const string exe = @"C:\Hex W6 test\Hex.exe";
        try
        {
            using RegistryKey registry = Registry.CurrentUser.CreateSubKey(key);
            using RegistryKey file = registry.CreateSubKey(@"Software\Classes\.json");
            file.SetValue("", "W6Test.Other");
            using RegistryKey other = file.CreateSubKey("OpenWithProgids");
            other.SetValue("W6Test.Other", "");
            using RegistryKey initiallyEmpty = registry.CreateSubKey(@"Software\Classes\.test-empty\OpenWithProgids");

            HexFileTypes.Set(registry, exe, "W6Test.Hex", "Hex W6 Test", true, true, [".json", ".test-old", ".test-empty"]);
            HexFileTypes.Set(registry, exe, "W6Test.Hex", "Hex W6 Test", true, true, [".json", ".test-new", @"bad\key"]);
            Assert.Null(registry.OpenSubKey(@"Software\Classes\.test-old"));
            Assert.Null(registry.OpenSubKey(@"Software\Classes\bad"));
            Assert.Throws<IOException>(() =>
            {
                if (OperatingSystem.IsWindows())
                    HexFileTypes.Set(registry, @"C:\Other\Hex.exe", "W6Test.Hex", "Hex W6 Test", true, true, [".json"]);
            });

            HexFileTypes.Set(registry, exe, "W6Test.Hex", "Hex W6 Test", true, false);
            Assert.Equal("W6Test.Other", file.GetValue(""));
            Assert.Equal(["W6Test.Other"], other.GetValueNames());
            Assert.Null(registry.OpenSubKey(@"Software\Classes\.test-new"));
            using RegistryKey empty = registry.OpenSubKey(@"Software\Classes\.test-empty\OpenWithProgids")!;
            Assert.Empty(empty.GetValueNames());
        }
        finally { Registry.CurrentUser.DeleteSubKeyTree(key, throwOnMissingSubKey: false); }
    }
}
