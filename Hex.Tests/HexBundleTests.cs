using Hex.Core;
using Hex.Dawn;

namespace Hex.Tests;

/// <summary>Which program folders are a macOS app's, the one Hex writes nothing into.</summary>
public sealed class HexBundleTests
{
    [Theory]
    [InlineData("com.bogzxo.hex", "com.bogzxo.hex.resident.plist")]
    [InlineData("com.bogzxo.hex.dev", "com.bogzxo.hex.dev.resident.plist")]
    public void ResidentAgentIsNamedForItsBundle(string bundleIdentifier, string plist)
    {
        Assert.Equal(plist, HexStartup.MacResidentPlist(bundleIdentifier));
    }

    [Theory]
    [InlineData("/Applications/Hex.app/Contents/MacOS/", "/Applications/Hex.app")]
    [InlineData("/Users/a/Hex Dev.app/Contents/MacOS", "/Users/a/Hex Dev.app")]
    public void AnAppsMacOSFolderHasItsBundle(string folder, string app)
    {
        // Off macOS the path comes back with this system's separators.
        Assert.Equal(app, HexBundle.RootOf(folder)?.Replace('\\', '/'));
        Assert.True(HexBundle.IsBundleProgram(folder));
    }

    [Theory]
    [InlineData("/usr/local/bin/")]
    [InlineData("/Applications/Hex.app/Contents/Resources/")]
    [InlineData("/Applications/Hex/Contents/MacOS/")]
    [InlineData("/tmp/MacOS/")]
    public void AnyOtherFolderIsNotOne(string folder)
    {
        Assert.Null(HexBundle.RootOf(folder));
        Assert.False(HexBundle.IsBundleProgram(folder));
    }
}
