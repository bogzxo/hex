using Hex.Core;
using Hex.Dawn;

using Horizon.Platform;

namespace Hex.Tests;

public sealed class MacNativeFeaturesTests
{
    /* HexUrlRouter */

    [Fact]
    public void UrlRouterParsesOpenFileWithLineColumnAndPercentEncoding()
    {
        Assert.True(HexUrlRouter.TryParse("hex://open?path=%2FUsers%2Fdev%2FMy%20Project%2Fc%2B%2B%2Fmain.cpp&line=42&column=10", out HexUrlTarget target));
        Assert.Equal(HexUrlAction.OpenFile, target.Action);
        Assert.Equal("/Users/dev/My Project/c++/main.cpp", target.Path);
        Assert.Equal(42, target.Line);
        Assert.Equal(10, target.Column);

        // Literal '+' in file paths stays intact (not mangled into space) and 'col' alias is accepted.
        Assert.True(HexUrlRouter.TryParse("hex://open?path=/src/c++/Engine.cs&line=7&col=3", out HexUrlTarget plusPath));
        Assert.Equal("/src/c++/Engine.cs", plusPath.Path);
        Assert.Equal(7, plusPath.Line);
        Assert.Equal(3, plusPath.Column);

        // Missing line/column defaults to 0.
        Assert.True(HexUrlRouter.TryParse("HEX://OPEN/?path=C%3A%5Ccode%5CProgram.cs", out HexUrlTarget defaults));
        Assert.Equal(HexUrlAction.OpenFile, defaults.Action);
        Assert.Equal(@"C:\code\Program.cs", defaults.Path);
        Assert.Equal(0, defaults.Line);
        Assert.Equal(0, defaults.Column);

        // Roundtrip BuildOpenFileUrl -> TryParse.
        string built = HexUrlRouter.BuildOpenFileUrl("/Users/dev/Spaces & Symbols/App.cs", line: 99, column: 4);
        Assert.True(HexUrlRouter.TryParse(built, out HexUrlTarget roundtrip));
        Assert.Equal(HexUrlAction.OpenFile, roundtrip.Action);
        Assert.Equal("/Users/dev/Spaces & Symbols/App.cs", roundtrip.Path);
        Assert.Equal(99, roundtrip.Line);
        Assert.Equal(4, roundtrip.Column);
    }

    [Fact]
    public void UrlRouterParsesWorkspaceNoteAndAgentRoutes()
    {
        Assert.True(HexUrlRouter.TryParse("hex://workspace?path=%2FUsers%2Fdev%2Fhorizon%2Fhex.hex-workspace", out HexUrlTarget ws));
        Assert.Equal(HexUrlAction.OpenWorkspace, ws.Action);
        Assert.Equal("/Users/dev/horizon/hex.hex-workspace", ws.Path);

        Assert.True(HexUrlRouter.TryParse("hex://note?text=Check+render+pass%0ALine%202", out HexUrlTarget note));
        Assert.Equal(HexUrlAction.QuickNote, note.Action);
        Assert.Equal("Check render pass\nLine 2", note.Text);

        Assert.True(HexUrlRouter.TryParse("hex://note", out HexUrlTarget emptyNote));
        Assert.Equal(HexUrlAction.QuickNote, emptyNote.Action);
        Assert.Null(emptyNote.Text);

        Assert.True(HexUrlRouter.TryParse("hex://agent?prompt=Explain%20the%20shader&chat=12", out HexUrlTarget agent));
        Assert.Equal(HexUrlAction.Agent, agent.Action);
        Assert.Equal("Explain the shader", agent.Prompt);
        Assert.Equal("12", agent.Chat);

        Assert.True(HexUrlRouter.TryParse("hex://agent?chat=Review+Session", out HexUrlTarget agentChatOnly));
        Assert.Equal(HexUrlAction.Agent, agentChatOnly.Action);
        Assert.Null(agentChatOnly.Prompt);
        Assert.Equal("Review Session", agentChatOnly.Chat);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("https://open?path=/tmp/a.cs")]
    [InlineData("file:///Users/dev/a.cs")]
    [InlineData("hex://")]
    [InlineData("hex://unknown?path=/tmp/a.cs")]
    [InlineData("hex://open")]
    [InlineData("hex://open?path=")]
    [InlineData("hex://open?line=10")]
    [InlineData("hex://workspace")]
    [InlineData("hex://workspace?path=%20%20")]
    [InlineData("not a url at all")]
    public void UrlRouterRejectsInvalidOrIncompleteUrls(string? invalid)
    {
        Assert.False(HexUrlRouter.TryParse(invalid, out _));
    }

    /* Two-Way Finder Tags Mapping */

    [Fact]
    public void FinderTagsBidirectionalConversionAndColorSuffixParsing()
    {
        Assert.Empty(HexFinderTagsMac.ToFinderTagNames(HexFinderTag.None));

        string[] names = HexFinderTagsMac.ToFinderTagNames(HexFinderTag.Red | HexFinderTag.Blue | HexFinderTag.Gray);
        Assert.Equal(["Red", "Blue", "Gray"], names);
        Assert.Equal(HexFinderTag.Red | HexFinderTag.Blue | HexFinderTag.Gray, HexFinderTagsMac.ParseFinderTagList(names));

        // Standard Finder tag strings with macOS \n<0..7> color suffix.
        Assert.Equal(HexFinderTag.Gray, HexFinderTagsMac.ParseFinderTagName("Gray\n1"));
        Assert.Equal(HexFinderTag.Green, HexFinderTagsMac.ParseFinderTagName("Green\n2"));
        Assert.Equal(HexFinderTag.Purple, HexFinderTagsMac.ParseFinderTagName("Purple\n3"));
        Assert.Equal(HexFinderTag.Blue, HexFinderTagsMac.ParseFinderTagName("Blue\n4"));
        Assert.Equal(HexFinderTag.Yellow, HexFinderTagsMac.ParseFinderTagName("Yellow\n5"));
        Assert.Equal(HexFinderTag.Red, HexFinderTagsMac.ParseFinderTagName("Red\n6"));
        Assert.Equal(HexFinderTag.Orange, HexFinderTagsMac.ParseFinderTagName("Orange\n7"));

        // Custom-named Finder tags that carry a color index suffix map to their color dot cleanly.
        Assert.Equal(HexFinderTag.Blue, HexFinderTagsMac.ParseFinderTagName("Review\n4"));
        Assert.Equal(HexFinderTag.Red, HexFinderTagsMac.ParseFinderTagName("Urgent\n6"));
        Assert.Equal(HexFinderTag.Gray, HexFinderTagsMac.ParseFinderTagName("grey"));

        // Uncolored custom tags and blank strings map to None.
        Assert.Equal(HexFinderTag.None, HexFinderTagsMac.ParseFinderTagName("Archive"));
        Assert.Equal(HexFinderTag.None, HexFinderTagsMac.ParseFinderTagName("Archive\n0"));
        Assert.Equal(HexFinderTag.None, HexFinderTagsMac.ParseFinderTagName("   "));
        Assert.Equal(HexFinderTag.None, HexFinderTagsMac.ParseFinderTagName(null));

        // Combined list parsing handles duplicates, custom tags, and color suffixes.
        HexFinderTag combined = HexFinderTagsMac.ParseFinderTagList(["Red\n6", "Review\n4", "Archive\n0", "red", null]);
        Assert.Equal(HexFinderTag.Red | HexFinderTag.Blue, combined);

        // Merging preserves uncolored custom Finder tags while updating Hex color tags.
        string[] merged = HexFinderTagsMac.MergeFinderTagNames(["ClientA\n0", "Red\n6", "Sprint"], HexFinderTag.Green | HexFinderTag.Purple);
        Assert.Equal(["ClientA", "Sprint", "Green", "Purple"], merged);

        // Color index roundtrip for every tag.
        foreach (HexFinderTag tag in HexFinderTags.All)
        {
            int idx = HexFinderTagsMac.ToFinderColorIndex(tag);
            Assert.InRange(idx, 1, 7);
            Assert.Equal(tag, HexFinderTagsMac.FromFinderColorIndex(idx));
        }
    }

    /* NSUserActivity Handoff Payload Roundtrip */

    [Fact]
    public void HandoffPayloadBuildsSerializesAndParsesRoundtrip()
    {
        HandoffActivityPayload built = DawnScene.BuildHandoffPayload(
            workspace: "/Users/dev/horizon",
            filePath: "/Users/dev/horizon/hex/Hex.Dawn/Shell/DawnScene.cs",
            line: 128,
            column: 14);

        Assert.Equal(DawnScene.HANDOFF_EDITING_ACTIVITY_TYPE, built.ActivityType);
        Assert.Equal("DawnScene.cs", built.Title);
        Assert.Equal("/Users/dev/horizon", built.Workspace);
        Assert.Equal("/Users/dev/horizon/hex/Hex.Dawn/Shell/DawnScene.cs", built.FilePath);
        Assert.Equal(128, built.Line);
        Assert.Equal(14, built.Column);
        Assert.StartsWith("hex://open?path=", built.Url, StringComparison.Ordinal);

        Dictionary<string, string> userInfo = DawnScene.ToHandoffUserInfo(built);
        Assert.True(DawnScene.TryParseHandoffPayload(built.ActivityType, userInfo, out HandoffActivityPayload parsed));
        Assert.Equal(built, parsed);

        // URL-only fallback when path/line/column keys are omitted.
        var urlOnly = new Dictionary<string, string>
        {
            ["url"] = "hex://open?path=%2FUsers%2Fdev%2Fapp.cs&line=55&column=9"
        };
        Assert.True(DawnScene.TryParseHandoffPayload(DawnScene.HANDOFF_EDITING_ACTIVITY_TYPE, urlOnly, out HandoffActivityPayload fromUrl));
        Assert.Equal("/Users/dev/app.cs", fromUrl.FilePath);
        Assert.Equal(55, fromUrl.Line);
        Assert.Equal(9, fromUrl.Column);

        // Unknown activity types and empty dictionaries are rejected.
        Assert.False(DawnScene.TryParseHandoffPayload("com.example.other", userInfo, out _));
        Assert.False(DawnScene.TryParseHandoffPayload(DawnScene.HANDOFF_EDITING_ACTIVITY_TYPE, new Dictionary<string, string>(), out _));
        Assert.False(DawnScene.TryParseHandoffPayload(null, userInfo, out _));
    }

    /* CoreSpotlight Metadata Generation */

    [Fact]
    public void SpotlightMetadataBuildsCanonicalIdentifiersContentTypesAndKeywords()
    {
        string filePath = Path.Combine(Path.GetTempPath(), "hex-spotlight-test", "PlayerController.cs");
        SpotlightItemMetadata fileMeta = MacSpotlightIndex.BuildSpotlightMetadata(filePath, workspaceName: "Horizon", isWorkspace: false);

        Assert.Equal(MacSpotlightIndex.FILES_DOMAIN, fileMeta.DomainIdentifier);
        Assert.StartsWith("hex://open?path=", fileMeta.UniqueIdentifier, StringComparison.Ordinal);
        Assert.True(HexUrlRouter.TryParse(fileMeta.UniqueIdentifier, out HexUrlTarget fileTarget));
        Assert.Equal(HexUrlAction.OpenFile, fileTarget.Action);
        Assert.Equal(Path.GetFullPath(filePath), fileTarget.Path);
        Assert.Equal("PlayerController.cs", fileMeta.Title);
        Assert.Equal("public.source-code", fileMeta.ContentType);
        Assert.Contains("Hex", fileMeta.Keywords);
        Assert.Contains("Horizon", fileMeta.Keywords);
        Assert.Contains("cs", fileMeta.Keywords);

        string wsPath = Path.Combine(Path.GetTempPath(), "hex-spotlight-test", "demo.hex-workspace");
        SpotlightItemMetadata wsMeta = MacSpotlightIndex.BuildSpotlightMetadata(wsPath, workspaceName: "Demo", isWorkspace: true);
        Assert.Equal(MacSpotlightIndex.WORKSPACE_DOMAIN, wsMeta.DomainIdentifier);
        Assert.StartsWith("hex://workspace?path=", wsMeta.UniqueIdentifier, StringComparison.Ordinal);
        Assert.Equal("com.bogzxo.hex.workspace", wsMeta.ContentType);
        Assert.Equal("Demo", wsMeta.Title);
        Assert.Contains("Workspace", wsMeta.Keywords);

        string mdPath = Path.Combine(Path.GetTempPath(), "hex-spotlight-test", "README.md");
        SpotlightItemMetadata mdMeta = MacSpotlightIndex.BuildSpotlightMetadata(mdPath, isWorkspace: false);
        Assert.Equal("net.daringfireball.markdown", mdMeta.ContentType);
    }

    /* Keychain Normalization & Non-macOS Safety */

    [Fact]
    public void KeychainNormalizationAndCrossPlatformSafety()
    {
        Assert.Equal(HexKeychain.DEFAULT_SERVICE, HexKeychain.NormalizeService(null));
        Assert.Equal(HexKeychain.DEFAULT_SERVICE, HexKeychain.NormalizeService("   "));
        Assert.Equal("com.bogzxo.hex", HexKeychain.DEFAULT_SERVICE);
        Assert.Equal("custom.service", HexKeychain.NormalizeService("  custom.service  "));

        Assert.Null(HexKeychain.NormalizeAccount(null));
        Assert.Null(HexKeychain.NormalizeAccount("   "));
        Assert.Equal("openai.api_key", HexKeychain.NormalizeAccount(" openai.api_key "));

        if (!OperatingSystem.IsMacOS())
        {
            Assert.False(HexKeychain.TryGetSecret("test.account", out byte[]? value));
            Assert.Null(value);
            Assert.False(HexKeychain.TrySetSecret("test.account", "secret"u8));
            Assert.False(HexKeychain.TryDeleteSecret("test.account"));
            Assert.Equal(MacLoginItemStatus.NotSupported, HexStartup.QueryMacStatus());
        }
    }

    /* Sequoia Move & Resize Menu */

    [Fact]
    public void MacWindowMoveAndResizeMenuMapsAllSixSequoiaTilingCommands()
    {
        var invoked = new List<WindowTileKind>();
        PlatformMenu menu = DawnScene.BuildMoveAndResizeMenu(invoked.Add);

        Assert.Equal("Move & Resize", menu.Title);
        List<PlatformMenuItem> actions = [.. menu.Items.Where(item => !item.IsSeparator)];
        Assert.Equal(["Left", "Right", "Top", "Bottom", "Center", "Fill"], actions.Select(item => item.Label));

        foreach (PlatformMenuItem item in actions)
            item.Picked?.Invoke();

        Assert.Equal(
            [
                WindowTileKind.LeftHalf,
                WindowTileKind.RightHalf,
                WindowTileKind.TopHalf,
                WindowTileKind.BottomHalf,
                WindowTileKind.CenterStage,
                WindowTileKind.Fill
            ],
            invoked);
    }
}
