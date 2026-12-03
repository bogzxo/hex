using Hex.Dawn;
using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Tests;

public sealed class HexWhatsChangedTests
{
    [Theory]
    [InlineData("3.7.0", null, true, true, false, true)]
    [InlineData("3.7.0", "invalid", true, true, false, true)]
    [InlineData("3.7.0", "3.7", true, true, false, false)]
    [InlineData("3.7.0", "3.7.0", true, true, false, false)]
    [InlineData("3.7.0", "3.7.1", true, true, false, false)]
    [InlineData("3.10.0", "3.9.0", true, true, true, true)]
    [InlineData("3.7.0", " 3.6.5\n", true, true, true, true)]
    [InlineData("3.7.0", "3.6.5", false, true, false, true)]
    [InlineData("3.7.0", "3.6.5", true, false, false, true)]
    [InlineData("invalid", "3.6.5", true, true, false, false)]
    public void StartupShowsOnceAfterAnUpdate(string current, string? seen, bool enabled, bool hasRelease, bool show, bool remember)
    {
        Assert.Equal(new HexWhatsChanged.Startup(show, remember), HexWhatsChanged.Decide(current, seen, enabled, hasRelease));
        if (remember)
            Assert.Equal(default, HexWhatsChanged.Decide(current, current, enabled, hasRelease));
    }

    [Fact]
    public void ReleaseDataUsesExistingTextsAndCommandIds()
    {
        var releases = HexWhatsChanged.Read(Path.Combine(AppContext.BaseDirectory, HexWhatsChanged.Asset));
        var notes = Assert.Single(releases, release => release.Version == "3.7.0");
        Assert.Equal("Dexamphetamine", notes.Codename);
        Assert.Equal(5, notes.Highlights.Length);
        Assert.True(notes.Also.Length >= 2);
        Assert.Equal([HexWhatsChanged.PanelCommand, HexWhatsChanged.TabOverviewCommand], notes.CommandIds);

        var strings = HexText.Strings;
        foreach (var release in releases)
        {
            Assert.True(Version.TryParse(release.Version, out _));
            Assert.Contains(release.Headline, strings.Keys);
            foreach (var entry in release.Highlights.Concat(release.Also))
            {
                Assert.Contains(entry.Title, strings.Keys);
                if (entry.Detail is { } detail)
                    Assert.Contains(detail, strings.Keys);
                if (entry.Action is { } action)
                    Assert.Contains(action.Label, strings.Keys);
                if (entry.Secondary is { } secondary)
                    Assert.Contains(secondary.Label, strings.Keys);
            }
        }
    }

    [Fact]
    public void AcrylicRequiresSupportedWindowsAndTransparency()
    {
        var release = HexWhatsChanged.Read(Path.Combine(AppContext.BaseDirectory, HexWhatsChanged.Asset))
            .Single(release => release.Version == "3.7.0");
        var acrylic = Assert.Single(release.Highlights, entry => entry.Action?.Kind == HexWhatsChanged.ActionKind.Acrylic);
        var windows = new HexAppearanceEnvironment(Windows: true, WindowsBuild: 22621);
        Assert.True(acrylic.IsVisible("windows", windows));
        Assert.False(acrylic.IsVisible("linux", windows));
        Assert.False(acrylic.IsVisible("macos", windows));
        Assert.False(acrylic.IsVisible("windows", windows with { WindowsBuild = 22620 }));
        Assert.False(acrylic.IsVisible("windows", windows with { Contrast = true }));
        Assert.False(acrylic.IsVisible("windows", windows with { ReduceTransparency = true }));
        Assert.False(acrylic.IsVisible("windows", windows with { BackdropAvailable = false }));
        Assert.True(release.Highlights[0].IsVisible("macos", new()));
    }

    [Fact]
    public void ShortcutFollowsTheCommandBinding()
    {
        var command = new MenuItem { Shortcut = "Ctrl+J" };
        Assert.Equal(UIShortcutText.Shown("Ctrl+J"), HexWhatsChanged.ShortcutText(command));

        command.Shortcut = "Ctrl+Alt+F7";
        Assert.Equal(UIShortcutText.Shown("Ctrl+Alt+F7"), HexWhatsChanged.ShortcutText(command));
        Assert.Equal(["Ctrl", "Alt", "F7"], UIKeycaps.Split(command.Shortcut, mac: false));
        Assert.Equal(["⌥", "⌘", "F7"], UIKeycaps.Split(command.Shortcut, mac: true));

        command.Shortcut = string.Empty;
        Assert.Empty(HexWhatsChanged.ShortcutText(command));
    }
}
