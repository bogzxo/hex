using System.Globalization;
using System.Numerics;

using Hex.Core;
using Hex.Dawn;
using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Tests;

public sealed class AppleIsmsTests
{
    /* HexGlass.Veil & HexGlass.Island */

    [Fact]
    public void HexGlassVeilLetsAuroraShineUnderFluidGlassAndStaysClamped()
    {
        float fluid = HexGlass.Veil(0.82f);
        Assert.Equal(Math.Clamp(0.76f - 0.82f * 0.72f, 0.05f, 0.54f), fluid, 5);
        Assert.InRange(fluid, 0.05f, 0.54f);

        Assert.Equal(0.54f, HexGlass.Veil(0.0f), 5);
        Assert.Equal(0.05f, HexGlass.Veil(1.0f), 5);
        Assert.True(HexGlass.Veil(0.82f) < HexGlass.Veil(0.30f));
    }

    [Fact]
    public void HexGlassIslandClampsBlurClarityAndBend()
    {
        UIGlass soft = HexGlass.Island(blur: 6.0f, clarity: 0.10f, bend: 20.0f);
        Assert.Equal(14.0f, soft.Blur, 4);
        Assert.Equal(0.18f, soft.Clarity, 4);
        Assert.Equal(6.0f, soft.Bend, 4);

        UIGlass clear = HexGlass.Island(blur: 22.0f, clarity: 1.0f, bend: 8.0f);
        Assert.Equal(22.0f, clear.Blur, 4);
        Assert.Equal(0.46f, clear.Clarity, 4);
        Assert.Equal(3.6f, clear.Bend, 4);
    }

    /* HexWorkspace.FileTags & HexFinderTag */

    [Fact]
    public void WorkspaceFileTagsRoundTripAndOmitKeyWhenEmpty()
    {
        string root = Path.Combine(Path.GetTempPath(), "hex-finder-tags-test");
        string fileA = Path.Combine(root, "src", "Program.cs");
        string fileB = Path.Combine(root, "docs", "Notes.md");

        var empty = new HexWorkspace();
        empty.Add(root);
        string emptyHidl = empty.Write(root);
        Assert.DoesNotContain("file_tags", emptyHidl, StringComparison.Ordinal);

        var workspace = new HexWorkspace();
        workspace.Add(root);
        workspace.FileTags[fileA] = HexFinderTag.Red | HexFinderTag.Blue;
        workspace.FileTags[fileB] = HexFinderTag.Green | HexFinderTag.Purple | HexFinderTag.Gray;

        string written = workspace.Write(root);
        Assert.Contains("file_tags", written, StringComparison.Ordinal);

        var restored = new HexWorkspace();
        restored.Read(written, root);
        Assert.Equal(2, restored.FileTags.Count);
        Assert.Equal(HexFinderTag.Red | HexFinderTag.Blue, restored.FileTags[fileA]);
        Assert.Equal(HexFinderTag.Green | HexFinderTag.Purple | HexFinderTag.Gray, restored.FileTags[fileB]);

        restored.Read("let workspace = { folders: [] };", root);
        Assert.Empty(restored.FileTags);
    }

    [Fact]
    public void FinderTagColorsToggleCacheAndMergeCorrectly()
    {
        // Authentic macOS Finder tag colors
        Assert.Equal(new Vector4(0xFF / 255f, 0x45 / 255f, 0x3A / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Red));
        Assert.Equal(new Vector4(0xFF / 255f, 0x9F / 255f, 0x0A / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Orange));
        Assert.Equal(new Vector4(0xFF / 255f, 0xD6 / 255f, 0x0A / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Yellow));
        Assert.Equal(new Vector4(0x32 / 255f, 0xD7 / 255f, 0x4B / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Green));
        Assert.Equal(new Vector4(0x0A / 255f, 0x84 / 255f, 0xFF / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Blue));
        Assert.Equal(new Vector4(0xBF / 255f, 0x5A / 255f, 0xF2 / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Purple));
        Assert.Equal(new Vector4(0x8E / 255f, 0x8E / 255f, 0x93 / 255f, 1.0f), HexFinderTags.ColorOf(HexFinderTag.Gray));

        // Toggle on and off
        HexFinderTag mask = HexFinderTag.None;
        mask = HexFinderTags.Toggle(mask, HexFinderTag.Blue);
        mask = HexFinderTags.Toggle(mask, HexFinderTag.Red);
        Assert.Equal(HexFinderTag.Red | HexFinderTag.Blue, mask);
        mask = HexFinderTags.Toggle(mask, HexFinderTag.Red);
        Assert.Equal(HexFinderTag.Blue, mask);

        // Cached bitmask array lookup allocates nothing on repeated calls
        Vector4[] first = HexFinderTags.ColorsOf(HexFinderTag.Red | HexFinderTag.Green);
        Vector4[] second = HexFinderTags.ColorsOf(HexFinderTag.Red | HexFinderTag.Green);
        Assert.Same(first, second);
        Assert.Equal([HexFinderTags.RedColor, HexFinderTags.GreenColor], first);

        // Explorer & tab dot merging
        Assert.Null(HexFinderTags.MergeExplorerDots(null, HexFinderTag.None));
        Assert.Empty(HexFinderTags.MergeTabDots([], HexFinderTag.None));

        IReadOnlyList<Vector4>? tagsOnly = HexFinderTags.MergeExplorerDots(null, HexFinderTag.Orange);
        Assert.Same(HexFinderTags.ColorsOf(HexFinderTag.Orange), tagsOnly);

        var presence = new List<Vector4> { new(0.2f, 0.8f, 0.9f, 1.0f) };
        Assert.Same(presence, HexFinderTags.MergeExplorerDots(presence, HexFinderTag.None));

        IReadOnlyList<Vector4>? merged = HexFinderTags.MergeExplorerDots(presence, HexFinderTag.Red | HexFinderTag.Blue);
        Assert.NotNull(merged);
        Assert.Equal(3, merged!.Count);
        Assert.Equal(HexFinderTags.RedColor, merged[0]);
        Assert.Equal(HexFinderTags.BlueColor, merged[1]);
        Assert.Equal(presence[0], merged[2]);

        IReadOnlyList<Vector4> tabMerged = HexFinderTags.MergeTabDots(presence, HexFinderTag.Yellow);
        Assert.Equal(2, tabMerged.Count);
        Assert.Equal(HexFinderTags.YellowColor, tabMerged[0]);
        Assert.Equal(presence[0], tabMerged[1]);
    }

    /* HexSpotlightCalc */

    [Theory]
    [InlineData("2 + 3 * 4", "14")]
    [InlineData("(2 + 3) * 4", "20")]
    [InlineData("2 ^ 10", "1024")]
    [InlineData("17 % 5", "2")]
    [InlineData("-2 ^ 2", "-4")]
    [InlineData("(-2) ^ 2", "4")]
    [InlineData("1 << 10", "1024")]
    [InlineData("1024 >> 3", "128")]
    [InlineData("0xFF & 0x0F", "15")]
    [InlineData("0x10 | 0x05", "21")]
    [InlineData("sqrt(144)", "12")]
    [InlineData("abs(-42)", "42")]
    [InlineData("log2(1024)", "10")]
    [InlineData("round(3.6)", "4")]
    [InlineData("floor(3.9)", "3")]
    [InlineData("ceil(3.1)", "4")]
    [InlineData("sin(0) + cos(0)", "1")]
    public void SpotlightCalcEvaluatesArithmeticBitwiseAndMathFunctions(string expr, string expected)
    {
        Assert.True(HexSpotlightCalc.TryEvaluate(expr, out SpotlightCalcResult result));
        Assert.Equal(expected, result.Answer);
        Assert.Equal(expected, result.CopyText);
    }

    [Fact]
    public void SpotlightCalcEvaluatesHexBinaryAndConstants()
    {
        Assert.True(HexSpotlightCalc.TryEvaluate("0xFF", out SpotlightCalcResult hex));
        Assert.Equal("255", hex.Answer);
        Assert.Contains("0xFF", hex.Secondary, StringComparison.Ordinal);
        Assert.Contains("0b11111111", hex.Secondary, StringComparison.Ordinal);

        Assert.True(HexSpotlightCalc.TryEvaluate("0b1010_0101", out SpotlightCalcResult bin));
        Assert.Equal("165", bin.Answer);
        Assert.Contains("0xA5", bin.Secondary, StringComparison.Ordinal);

        Assert.True(HexSpotlightCalc.TryEvaluate("pi", out SpotlightCalcResult pi));
        Assert.True(Math.Abs(double.Parse(pi.Answer, CultureInfo.InvariantCulture) - Math.PI) < 1e-5);

        Assert.True(HexSpotlightCalc.TryEvaluate("tau", out SpotlightCalcResult tau));
        Assert.True(Math.Abs(double.Parse(tau.Answer, CultureInfo.InvariantCulture) - Math.Tau) < 1e-5);

        Assert.True(HexSpotlightCalc.TryEvaluate("2 * e", out SpotlightCalcResult twoE));
        Assert.True(Math.Abs(double.Parse(twoE.Answer, CultureInfo.InvariantCulture) - 2.0 * Math.E) < 1e-5);
    }

    [Theory]
    [InlineData("4096 bytes in kb", 4.0, "KB")]
    [InlineData("2.5 gb in mb", 2560.0, "MB")]
    [InlineData("16.6667 ms in fps", 60.0, "fps")]
    [InlineData("60 fps in ms", 16.6667, "ms")]
    [InlineData("120 hz in ms", 8.3333, "ms")]
    [InlineData("24 px in rem", 1.5, "rem")]
    [InlineData("1.5 rem in px", 24.0, "px")]
    [InlineData("90 deg in rad", 1.5708, "rad")]
    [InlineData("pi rad in deg", 180.0, "deg")]
    public void SpotlightCalcEvaluatesDeveloperUnitConversions(string query, double expectedValue, string expectedUnit)
    {
        Assert.True(HexSpotlightCalc.TryEvaluate(query, out SpotlightCalcResult result));
        Assert.EndsWith(" " + expectedUnit, result.Answer, StringComparison.Ordinal);

        double actual = double.Parse(result.CopyText, CultureInfo.InvariantCulture);
        Assert.True(Math.Abs(actual - expectedValue) < 0.001, $"Expected ~{expectedValue} {expectedUnit} for '{query}', got '{result.Answer}'");
    }

    [Fact]
    public void SpotlightCalcEvaluatesColorLiterals()
    {
        Assert.True(HexSpotlightCalc.TryEvaluate("#0A84FF", out SpotlightCalcResult hex));
        Assert.True(hex.SwatchColor.HasValue);
        Assert.Equal(10 / 255.0f, hex.SwatchColor!.Value.X, 4);
        Assert.Equal(132 / 255.0f, hex.SwatchColor.Value.Y, 4);
        Assert.Equal(255 / 255.0f, hex.SwatchColor.Value.Z, 4);
        Assert.Equal(1.0f, hex.SwatchColor.Value.W, 4);
        Assert.Contains("rgb(10, 132, 255)", hex.Answer, StringComparison.Ordinal);
        Assert.Contains("#0A84FF", hex.Secondary, StringComparison.Ordinal);
        Assert.Contains("HSL(", hex.Secondary, StringComparison.Ordinal);
        Assert.Contains("Vector4(", hex.Secondary, StringComparison.Ordinal);

        Assert.True(HexSpotlightCalc.TryEvaluate("#0A84FF80", out SpotlightCalcResult hexAlpha));
        Assert.True(hexAlpha.SwatchColor.HasValue);
        Assert.Equal(128 / 255.0f, hexAlpha.SwatchColor!.Value.W, 3);
        Assert.Contains("#0A84FF80", hexAlpha.Secondary, StringComparison.Ordinal);

        Assert.True(HexSpotlightCalc.TryEvaluate("rgb(10, 132, 255)", out SpotlightCalcResult rgb));
        Assert.Equal("#0A84FF", rgb.Answer);
        Assert.True(rgb.SwatchColor.HasValue);
        Assert.Contains("Vector4(", rgb.Secondary, StringComparison.Ordinal);
        Assert.Contains("HSL(", rgb.Secondary, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("Program.cs")]
    [InlineData("open settings")]
    [InlineData("e")]
    [InlineData("42")]
    [InlineData("1 / 0")]
    [InlineData("sqrt(-1)")]
    [InlineData("log2(0)")]
    [InlineData("0 ms in fps")]
    [InlineData("#ZZZZZZ")]
    [InlineData("#12345")]
    [InlineData("rgb(300, 0, 0)")]
    [InlineData("(((1 + 2")]
    [InlineData("10 bytes in deg")]
    [InlineData("1 << 99")]
    public void SpotlightCalcRejectsInvalidAndNonCalcQueriesWithoutThrowing(string query)
    {
        Assert.False(HexSpotlightCalc.TryEvaluate(query, out _));
    }

    [Fact]
    public void SpotlightCalcHandlesExplicitEqualsPrefixAndLargeMultiply()
    {
        Assert.True(HexSpotlightCalc.TryEvaluate("1024 * 64", out SpotlightCalcResult mul));
        Assert.Equal("65536", mul.Answer);
        Assert.Equal("65536", mul.CopyText);
        Assert.Contains("0x10000", mul.Secondary, StringComparison.Ordinal);

        Assert.True(HexSpotlightCalc.TryEvaluate("= 42", out SpotlightCalcResult explicitNum));
        Assert.Equal("42", explicitNum.Answer);
        Assert.Equal("42", explicitNum.CopyText);
    }

    /* HexActivityPill hover width & zero-alloc percentage formatting */

    [Fact]
    public void ActivityPillExpandsWidthBy44WhenHoveredAndActiveClampedTo320()
    {
        // Base width for short active label clamps to 190px; hovered active adds +44px -> 234px.
        float shortBase = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 40.0f, isActive: true, isHovered: false);
        float shortHover = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 40.0f, isActive: true, isHovered: true);
        Assert.Equal(190.0f, shortBase, 3);
        Assert.Equal(234.0f, shortHover, 3);

        // Idle pill stays compact (84px minimum, or content-sized above 84px) and never expands on hover.
        float idleShort = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 40.0f, isActive: false, isHovered: false);
        float idleShortHover = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 40.0f, isActive: false, isHovered: true);
        Assert.Equal(84.0f, idleShort, 3);
        Assert.Equal(idleShort, idleShortHover, 3);

        float idleContent = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 100.0f, isActive: false, isHovered: false);
        float idleContentHover = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 100.0f, isActive: false, isHovered: true);
        Assert.Equal(140.0f, idleContent, 3);
        Assert.Equal(idleContent, idleContentHover, 3);

        // Mid-sized active label (26 + 200 + 14 = 240px) adds +44px cleanly below the 320px ceiling.
        float midBase = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 200.0f, isActive: true, isHovered: false);
        float midHover = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 200.0f, isActive: true, isHovered: true);
        Assert.Equal(240.0f, midBase, 3);
        Assert.Equal(284.0f, midHover, 3);

        // Wide active label clamps base to 280px and hover expansion clamps to 320px.
        float wideBase = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 400.0f, isActive: true, isHovered: false);
        float wideHover = HexActivityPill.ComputeTargetWidth(measuredLabelWidth: 400.0f, isActive: true, isHovered: true);
        Assert.Equal(280.0f, wideBase, 3);
        Assert.Equal(320.0f, wideHover, 3);
    }

    [Fact]
    public void ActivityPillFormatsCachedPercentagesWithoutAllocating()
    {
        string first = HexActivityPill.FormatPercent(0.65f);
        string second = HexActivityPill.FormatPercent(0.65f);
        Assert.Equal("65%", first);
        Assert.Same(first, second);

        Assert.Equal("0%", HexActivityPill.FormatPercent(0.0f));
        Assert.Equal("100%", HexActivityPill.FormatPercent(1.0f));
        Assert.Equal("100%", HexActivityPill.FormatPercent(1.5f));
        Assert.Equal(string.Empty, HexActivityPill.FormatPercent(-1.0f));
        Assert.Equal(string.Empty, HexActivityPill.FormatPercent(float.NaN));
    }

    /* Safari Tab Overview filtering & responsive column count */

    [Fact]
    public void TabOverviewFilterMatchesMultiTermTitleAndPathQueries()
    {
        Assert.True(DawnScene.MatchesTabOverviewFilter("PlayerController.cs", "apple_demo/PlayerController.cs", ""));
        Assert.True(DawnScene.MatchesTabOverviewFilter("PlayerController.cs", "apple_demo/PlayerController.cs", "   "));
        Assert.True(DawnScene.MatchesTabOverviewFilter("PlayerController.cs", "apple_demo/PlayerController.cs", "player"));
        Assert.True(DawnScene.MatchesTabOverviewFilter("PlayerController.cs", "apple_demo/PlayerController.cs", "demo ctrl".Replace("ctrl", "controller")));
        Assert.True(DawnScene.MatchesTabOverviewFilter("hud.hor", "apple_demo/hud.hor", "apple hor"));
        Assert.False(DawnScene.MatchesTabOverviewFilter("README.md", "apple_demo/README.md", "player"));
        Assert.False(DawnScene.MatchesTabOverviewFilter("Untitled", null, "demo"));
    }

    [Theory]
    [InlineData(640.0f, 1, 2)]
    [InlineData(640.0f, 6, 2)]
    [InlineData(960.0f, 2, 2)]
    [InlineData(960.0f, 3, 3)]
    [InlineData(960.0f, 8, 3)]
    [InlineData(1440.0f, 3, 3)]
    [InlineData(1440.0f, 4, 4)]
    [InlineData(1440.0f, 12, 4)]
    public void TabOverviewColumnsAdaptResponsivelyBetweenTwoAndFour(float availableWidth, int cardCount, int expectedColumns)
    {
        Assert.Equal(expectedColumns, DawnScene.ComputeTabOverviewColumns(availableWidth, cardCount));
    }

    /* Stage Focus Mode chrome invariants & Markdown Quick Look classification */

    [Fact]
    public void FocusModeCenterStyleFramesGenerouslyAndRespectsFlushAndInactiveStates()
    {
        var glassFocus = DawnScene.FocusModeCenterStyle(focusMode: true, flush: false, glassy: true, defaultInset: 5.0f, defaultRadius: 14.0f, defaultLift: 10.0f);
        Assert.Equal((16.0f, 18.0f, 22.0f), glassFocus);

        var flatFocus = DawnScene.FocusModeCenterStyle(focusMode: true, flush: false, glassy: false, defaultInset: 5.0f, defaultRadius: 14.0f, defaultLift: 0.0f);
        Assert.Equal((16.0f, 18.0f, 0.0f), flatFocus);

        // Flush skins (e.g. Solstice / Visual Studio square) keep their flush framing unchanged.
        var flushFocus = DawnScene.FocusModeCenterStyle(focusMode: true, flush: true, glassy: true, defaultInset: 0.0f, defaultRadius: 0.0f, defaultLift: 0.0f);
        Assert.Equal((0.0f, 0.0f, 0.0f), flushFocus);

        // Inactive focus mode preserves the default chrome dimensions.
        var inactive = DawnScene.FocusModeCenterStyle(focusMode: false, flush: false, glassy: true, defaultInset: 5.0f, defaultRadius: 14.0f, defaultLift: 10.0f);
        Assert.Equal((5.0f, 14.0f, 10.0f), inactive);
    }

    [Fact]
    public void QuickLookClassifiesMarkdownSeparatelyFromPlainText()
    {
        Assert.Equal(QuickLookKind.Markdown, DawnScene.ClassifyQuickLook("README.md"));
        Assert.Equal(QuickLookKind.Markdown, DawnScene.ClassifyQuickLook("docs/guide.markdown"));
        Assert.Equal(QuickLookKind.Layout, DawnScene.ClassifyQuickLook("hud.hor"));
        Assert.Equal(QuickLookKind.Text, DawnScene.ClassifyQuickLook("PlayerController.cs"));
    }

    /* Tab Overview top margin clearance & path deduplication */

    [Fact]
    public void TabOverviewTopMarginClearsTitleBarAndDeduplicatesNormalizedPaths()
    {
        Assert.Equal(54.0f, DawnScene.ComputeTabOverviewTopMargin(0.0f), 3);
        Assert.Equal(54.0f, DawnScene.ComputeTabOverviewTopMargin(36.0f), 3);
        Assert.Equal(56.0f, DawnScene.ComputeTabOverviewTopMargin(40.0f), 3);
        Assert.Equal(68.0f, DawnScene.ComputeTabOverviewTopMargin(52.0f), 3);

        string root = Path.Combine(Path.GetTempPath(), "hex-tab-dedupe-test");
        string fileA = Path.Combine(root, "hud.hor");
        string fileADup = Path.Combine(root, ".", "hud.hor");
        string fileB = Path.Combine(root, "PlayerController.cs");

        string?[] paths = [fileA, fileB, fileADup, null, null];
        List<int> keptFirst = DawnScene.DeduplicateTabOverviewIndices(paths, preferredIndex: 1);
        Assert.Equal([0, 1, 3, 4], keptFirst);

        // When the duplicate entry is the active document, prefer its index while still keeping 1 card per path.
        List<int> keptPreferred = DawnScene.DeduplicateTabOverviewIndices(paths, preferredIndex: 2);
        Assert.Equal([2, 1, 3, 4], keptPreferred);
    }

    /* Vertical Glass Dock wave magnification springs & spread */

    [Fact]
    public void DockMagnifySpringsElevateUnderPointerSpreadNeighborsAndSettleCleanly()
    {
        var springs = new UISpring[] { new(1.0f), new(1.0f), new(1.0f), new(1.0f) };
        float[] centers = [260.0f, 218.0f, 176.0f, 134.0f];
        float pointerY = 218.0f;

        for (int step = 0; step < 60; step++)
            DawnScene.StepDockMagnifySprings(springs, centers, pointerY, hovered: true, dt: 1.0f / 60.0f, speedScale: 1.0f);

        // Hovered icon reaches near max boost (1.24), immediate neighbors elevate partially, distant icon stays near 1.0.
        Assert.InRange(springs[1].Value, 1.22f, 1.25f);
        Assert.True(springs[0].Value > 1.05f && springs[0].Value < springs[1].Value);
        Assert.True(springs[2].Value > 1.05f && springs[2].Value < springs[1].Value);
        Assert.Equal(1.0f, springs[3].Value, 3);

        // Spread pushes upper neighbor up (+Y), lower neighbor down (-Y), and leaves hovered center at 0.
        Assert.Equal(0.0f, DawnScene.ComputeDockSpreadY(centers[1], pointerY, springs[1].Value), 4);
        Assert.True(DawnScene.ComputeDockSpreadY(centers[0], pointerY, springs[0].Value) > 0.0f);
        Assert.True(DawnScene.ComputeDockSpreadY(centers[2], pointerY, springs[2].Value) < 0.0f);

        // Exiting dock settles every spring cleanly back to 1.0f.
        bool moving = true;
        for (int step = 0; step < 90 && moving; step++)
            moving = DawnScene.StepDockMagnifySprings(springs, centers, pointerY, hovered: false, dt: 1.0f / 60.0f, speedScale: 1.0f);

        Assert.False(moving);
        foreach (UISpring s in springs)
            Assert.Equal(1.0f, s.Value, 4);

        // Zero animation speed snaps immediately to neutral on exit.
        springs[1].Snap(1.24f);
        Assert.False(DawnScene.StepDockMagnifySprings(springs, centers, pointerY, hovered: false, dt: 1.0f / 60.0f, speedScale: 0.0f));
        Assert.Equal(1.0f, springs[1].Value, 4);
    }

    /* Quick Note link parsing, hot corner hit-testing & toast clearance */

    [Fact]
    public void QuickNoteParsesDeduplicatedLinksAndChecksHotCornerAndToastClearance()
    {
        string note =
            "Check jump arc at [PlayerController.cs:24] and rim shader [shaders/GlassOptics.slang:2].\n"
            + "Duplicate [playercontroller.cs:24] ignored, invalid [bad:0] and [nope:-3] and [no_line] ignored.";

        List<QuickNoteLink> links = DawnScene.ParseQuickNoteLinks(note);
        Assert.Equal(2, links.Count);
        Assert.Equal("PlayerController.cs", links[0].FileName);
        Assert.Equal(24, links[0].Line);
        Assert.Equal("PlayerController.cs:24", links[0].Display);
        Assert.Equal("shaders/GlassOptics.slang", links[1].FileName);
        Assert.Equal(2, links[1].Line);
        Assert.Equal("GlassOptics.slang:2", links[1].Display);
        Assert.Empty(DawnScene.ParseQuickNoteLinks(string.Empty));

        var frame = new UIRect(new Vector2(0.0f, 0.0f), new Vector2(1280.0f, 720.0f));
        Assert.True(DawnScene.IsInQuickNoteHotCorner(frame, new Vector2(1272.0f, 6.0f)));
        Assert.True(DawnScene.IsInQuickNoteHotCorner(frame, new Vector2(1266.0f, 14.0f)));
        Assert.False(DawnScene.IsInQuickNoteHotCorner(frame, new Vector2(1260.0f, 6.0f)));
        Assert.False(DawnScene.IsInQuickNoteHotCorner(frame, new Vector2(1275.0f, 20.0f)));

        float baseY = DawnScene.ComputeQuickNoteBottomY(frame, statusBarHeight: 24.0f, toastsBounds: null, activeToastCount: 0);
        Assert.Equal(36.0f, baseY, 3);

        var activeToastRect = new UIRect(new Vector2(866.0f, 36.0f), new Vector2(1266.0f, 128.0f));
        float shiftedY = DawnScene.ComputeQuickNoteBottomY(frame, statusBarHeight: 24.0f, toastsBounds: activeToastRect, activeToastCount: 1);
        Assert.Equal(142.0f, shiftedY, 3);
    }

    /* Look Up hex color extraction around caret & WCAG contrast ratio */

    [Fact]
    public void LookUpExtractsHexColorsAroundCaretAndComputesContrastRatio()
    {
        const string line = "// Accent tint: #0A84FF, short #0AF, alpha #0A84FF80, rgba4 #0AF8, bad #1234567";

        int col6 = line.IndexOf("#0A84FF", StringComparison.Ordinal);
        Assert.True(DawnScene.TryExtractHexColorAtColumn(line, col6 + 3, out LookUpColorMatch m6));
        Assert.Equal("#0A84FF", m6.RawHex);
        Assert.Equal(10 / 255.0f, m6.Color.X, 4);
        Assert.Equal(132 / 255.0f, m6.Color.Y, 4);
        Assert.Equal(1.0f, m6.Color.Z, 4);
        Assert.Equal(1.0f, m6.Color.W, 4);

        int col3 = line.IndexOf("#0AF,", StringComparison.Ordinal);
        Assert.True(DawnScene.TryExtractHexColorAtColumn(line, col3, out LookUpColorMatch m3));
        Assert.Equal("#0AF", m3.RawHex);
        Assert.Equal(0.0f, m3.Color.X, 4);
        Assert.Equal(0xAA / 255.0f, m3.Color.Y, 4);
        Assert.Equal(1.0f, m3.Color.Z, 4);

        int col8 = line.IndexOf("#0A84FF80", StringComparison.Ordinal);
        Assert.True(DawnScene.TryExtractHexColorAtColumn(line, col8 + 8, out LookUpColorMatch m8));
        Assert.Equal("#0A84FF80", m8.RawHex);
        Assert.Equal(0x80 / 255.0f, m8.Color.W, 4);

        int col4 = line.IndexOf("#0AF8", StringComparison.Ordinal);
        Assert.True(DawnScene.TryExtractHexColorAtColumn(line, col4 + 2, out LookUpColorMatch m4));
        Assert.Equal("#0AF8", m4.RawHex);
        Assert.Equal(0x88 / 255.0f, m4.Color.W, 4);

        // Invalid 7-digit token and caret far away from any hex literal are rejected cleanly.
        int colBad = line.IndexOf("#1234567", StringComparison.Ordinal);
        Assert.False(DawnScene.TryExtractHexColorAtColumn(line, colBad + 2, out _));
        Assert.False(DawnScene.TryExtractHexColorAtColumn(line, 3, out _));

        // WCAG contrast: pure white over pure black is 21:1, identical colors are 1:1.
        Assert.Equal(21.0f, DawnScene.ComputeContrastRatio(Vector4.One, new Vector4(0.0f, 0.0f, 0.0f, 1.0f)), 2);
        Assert.Equal(1.0f, DawnScene.ComputeContrastRatio(new Vector4(0.2f, 0.2f, 0.2f, 1.0f), new Vector4(0.2f, 0.2f, 0.2f, 1.0f)), 2);
        Assert.True(DawnScene.ComputeContrastRatio(m6.Color, new Vector4(0.08f, 0.09f, 0.12f, 1.0f)) > 4.5f);
    }

    /* Wave 7-B Fluid Motion: Focus Mode springs, ActivityDockPill, Overlay exits, HDR Quick Look & Accessibility */

    [Fact]
    public void FocusModeChromeSpringsAnimateSmoothlyAndSnapWhenMotionDisabled()
    {
        var inset = new UISpring(5.0f);
        var radius = new UISpring(14.0f);
        var lift = new UISpring(10.0f);

        // With motion enabled, stepping advances smoothly toward Focus Mode targets (16, 18, 22).
        bool moving = DawnScene.StepFocusModeChromeSprings(
            ref inset, ref radius, ref lift,
            targetInset: 16.0f, targetRadius: 18.0f, targetLift: 22.0f,
            dt: 1.0f / 60.0f, speedScale: 1.0f, motionEnabled: true);
        Assert.True(moving);
        Assert.InRange(inset.Value, 5.01f, 15.99f);
        Assert.InRange(radius.Value, 14.01f, 17.99f);
        Assert.InRange(lift.Value, 10.01f, 21.99f);

        for (int i = 0; i < 120 && moving; i++)
        {
            moving = DawnScene.StepFocusModeChromeSprings(
                ref inset, ref radius, ref lift,
                targetInset: 16.0f, targetRadius: 18.0f, targetLift: 22.0f,
                dt: 1.0f / 60.0f, speedScale: 1.0f, motionEnabled: true);
        }

        Assert.False(moving);
        Assert.Equal(16.0f, inset.Value, 2);
        Assert.Equal(18.0f, radius.Value, 2);
        Assert.Equal(22.0f, lift.Value, 2);

        // With speedScale == 0 or motionEnabled == false, springs snap instantaneously.
        bool snappedZero = DawnScene.StepFocusModeChromeSprings(
            ref inset, ref radius, ref lift,
            targetInset: 5.0f, targetRadius: 14.0f, targetLift: 10.0f,
            dt: 1.0f / 60.0f, speedScale: 0.0f, motionEnabled: true);
        Assert.False(snappedZero);
        Assert.Equal(5.0f, inset.Value, 4);
        Assert.Equal(14.0f, radius.Value, 4);
        Assert.Equal(10.0f, lift.Value, 4);

        bool snappedOff = DawnScene.StepFocusModeChromeSprings(
            ref inset, ref radius, ref lift,
            targetInset: 16.0f, targetRadius: 18.0f, targetLift: 22.0f,
            dt: 1.0f / 60.0f, speedScale: 1.0f, motionEnabled: false);
        Assert.False(snappedOff);
        Assert.Equal(16.0f, inset.Value, 4);
    }

    [Fact]
    public void ActivityDockPillSnapsOnInitialLayoutThenSpringsSmoothlyWithoutMutatingActivityChildren()
    {
        bool previousMotion = UIDrawList.Motion;
        UIDrawList.Motion = true;
        try
        {
            var host = new StackPanel { Direction = UIDirection.Horizontal, Spacing = 0.0f };
            var activity = host.Add(new StackPanel { Direction = UIDirection.Vertical, Spacing = 4.0f, Padding = new UIEdges(4.0f) });
            var btn0 = activity.Add(new Button { Size = new Vector2(38.0f, 38.0f), Selected = true });
            var btn1 = activity.Add(new Button { Size = new Vector2(38.0f, 38.0f), Selected = false });
            var btn2 = activity.Add(new Button { Size = new Vector2(38.0f, 38.0f), Selected = false });

            int activityCountBefore = activity.Children.Count;
            var pill = new ActivityDockPill(activity);
            pill.EnsureAttached();

            // Inserted safely in host alongside activity so activity.Children stays unchanged.
            Assert.Equal(activityCountBefore, activity.Children.Count);
            Assert.Same(host, pill.Parent);
            Assert.Equal(2, host.Children.Count);

            // Arrange synthetic vertical dock layout (UI Y points upward: top button has largest Y).
            activity.ArrangeTree(new UIRect(new Vector2(0.0f, 0.0f), new Vector2(46.0f, 200.0f)));
            btn0.ArrangeTree(new UIRect(new Vector2(4.0f, 158.0f), new Vector2(42.0f, 196.0f)));
            btn1.ArrangeTree(new UIRect(new Vector2(4.0f, 116.0f), new Vector2(42.0f, 154.0f)));
            btn2.ArrangeTree(new UIRect(new Vector2(4.0f, 74.0f), new Vector2(42.0f, 112.0f)));

            // First layout snaps immediately (never flies in from 0).
            bool firstMoving = pill.StepPill(1.0f / 60.0f, speedScale: 1.0f);
            Assert.False(firstMoving);
            Assert.True(pill.IsInitialized);
            Assert.Equal(158.0f, pill.CurrentY, 3);
            Assert.Equal(38.0f, pill.CurrentHeight, 3);

            // Switch active button to btn2: springs smoothly from 158 toward 74.
            btn0.Selected = false;
            btn2.Selected = true;

            bool moving = pill.StepPill(1.0f / 60.0f, speedScale: 1.0f);
            Assert.True(moving);
            Assert.Equal(74.0f, pill.TargetY, 3);
            Assert.InRange(pill.CurrentY, 74.5f, 157.5f);

            for (int i = 0; i < 120 && moving; i++)
                moving = pill.StepPill(1.0f / 60.0f, speedScale: 1.0f);

            Assert.False(moving);
            Assert.True(pill.IsSettled);
            Assert.Equal(74.0f, pill.CurrentY, 2);

            // Motion speed 0 snaps immediately on switch.
            btn2.Selected = false;
            btn1.Selected = true;
            Assert.False(pill.StepPill(1.0f / 60.0f, speedScale: 0.0f));
            Assert.Equal(116.0f, pill.CurrentY, 3);
        }
        finally
        {
            UIDrawList.Motion = previousMotion;
        }
    }

    [Fact]
    public void OverlayExitSpringsSettleCleanlyAndSnapInstantlyWhenMotionDisabled()
    {
        // Verify exit spring curves matching TimeMachine (1 -> 0.94), QuickNote (1 -> 0.88 + diagonal (+24,-24)),
        // LookUp (1 -> 0.94), and ActivityPopover (1 -> 0.96 + +4px rise).
        var scale = new UISpring(1.0f);
        var opacity = new UISpring(1.0f);
        var offset = new UISpring2D(Vector2.Zero);

        scale.SetTarget(0.88f);
        opacity.SetTarget(0.0f);
        offset.SetTarget(new Vector2(24.0f, -24.0f));

        bool moving = true;
        int steps = 0;
        while (moving && steps < 180)
        {
            moving = scale.Step(1.0f / 60.0f, UISpringPreset.Snappy, speedScale: 1.0f);
            moving |= opacity.Step(1.0f / 60.0f, UISpringPreset.Snappy, speedScale: 1.0f);
            moving |= offset.Step(1.0f / 60.0f, UISpringPreset.Snappy, speedScale: 1.0f, positionEpsilon: 0.1f);
            steps++;
        }

        Assert.False(moving);
        Assert.InRange(steps, 10, 120);
        Assert.Equal(0.88f, scale.Value, 2);
        Assert.Equal(0.0f, opacity.Value, 2);
        Assert.Equal(24.0f, offset.Value.X, 1);
        Assert.Equal(-24.0f, offset.Value.Y, 1);

        // Zero animation speed snaps immediately in a single step.
        scale.Snap(1.0f);
        scale.SetTarget(0.94f);
        Assert.False(scale.Step(1.0f / 60.0f, UISpringPreset.Snappy, speedScale: 0.0f));
        Assert.Equal(0.94f, scale.Value, 4);
    }

    [Fact]
    public void QuickLookAndPictureViewerDetectHdrAndExrAssets()
    {
        Assert.Equal(QuickLookKind.Image, DawnScene.ClassifyQuickLook("aurora_probe.hdr"));
        Assert.Equal(QuickLookKind.Image, DawnScene.ClassifyQuickLook("lighting/studio.EXR"));
        Assert.Equal(QuickLookKind.Image, DawnScene.ClassifyQuickLook("env.pic"));

        Assert.True(DawnScene.IsPicture("aurora_probe.hdr"));
        Assert.True(DawnScene.IsPicture("lighting/studio.exr"));
        Assert.True(DawnScene.IsPicture("icon.png"));
        Assert.False(DawnScene.IsPicture("Program.cs"));

        // Verify HDR pipeline preference gating respects HORIZON_HDR=off and self-test isolation.
        Assert.False(DawnScene.ResolvePreferHdrPipeline("on", 2.5f, selfTest: true));
        Assert.False(DawnScene.ResolvePreferHdrPipeline("on", 2.5f, selfTest: false, envOverride: "off"));
        Assert.False(DawnScene.ResolvePreferHdrPipeline("off", 2.5f, selfTest: false));
        Assert.False(DawnScene.ResolvePreferHdrPipeline("auto", 1.0f, selfTest: false));
        Assert.True(DawnScene.ResolvePreferHdrPipeline("auto", 2.2f, selfTest: false));
        Assert.True(DawnScene.ResolvePreferHdrPipeline("on", 1.0f, selfTest: false));
    }

    [Fact]
    public void AccessibilityTraitsResolveMotionTransparencyAndContrastBoostDeterministically()
    {
        var normal = DawnScene.ResolveAccessibilityTraits(userGlass: true, osReduceMotion: false, osReduceTransparency: false, osIncreaseContrast: false, selfTest: false);
        Assert.Equal((true, true, false), normal);

        var reduced = DawnScene.ResolveAccessibilityTraits(userGlass: true, osReduceMotion: true, osReduceTransparency: true, osIncreaseContrast: true, selfTest: false);
        Assert.Equal((false, false, true), reduced);

        // Self-tests ignore ambient OS overrides to remain deterministic.
        var deterministic = DawnScene.ResolveAccessibilityTraits(userGlass: true, osReduceMotion: true, osReduceTransparency: true, osIncreaseContrast: true, selfTest: true);
        Assert.Equal((true, true, false), deterministic);

        Vector4 subtle = new(1.0f, 1.0f, 1.0f, 0.16f);
        Vector4 boosted = DawnScene.ApplyContrastOutline(subtle, Vector4.One, increaseContrast: true);
        Assert.True(boosted.W >= 0.72f);
        Assert.Equal(subtle, DawnScene.ApplyContrastOutline(subtle, Vector4.One, increaseContrast: false));
    }

    [Fact]
    public void PanelDropStateAnimatesHapticDropAndSnapsCleanlyWhenDisabledOrClosed()
    {
        var panel = new Panel();
        PanelDropState drop = default;
        Assert.True(drop.IsSettled);
        Assert.False(drop.Active);

        // Opening with motion enabled initializes the visual haptic-drop pose without altering layout bounds.
        drop.BeginOpen(allowMotion: true);
        drop.ApplyTo(panel);
        Assert.True(drop.Active);
        Assert.False(drop.IsSettled);
        Assert.Equal(PanelDropState.DROP_OFFSET_Y, drop.OffsetY.Value, 3);
        Assert.Equal(PanelDropState.START_SCALE, drop.Scale.Value, 3);
        Assert.Equal(0.0f, drop.Opacity, 3);
        Assert.Equal(new Vector2(0.0f, PanelDropState.DROP_OFFSET_Y), panel.VisualOffset);
        Assert.Equal(new Vector2(PanelDropState.START_SCALE), panel.VisualScale);
        Assert.Equal(0.0f, panel.Opacity, 3);

        // First frame moves cleanly toward rest with rapid opacity rise and tight detent spring.
        bool moving = drop.Step(1.0f / 60.0f, speedScale: 1.0f, motionEnabled: true);
        drop.ApplyTo(panel);
        Assert.True(moving);
        Assert.True(drop.Active);
        Assert.InRange(drop.OffsetY.Value, 0.01f, PanelDropState.DROP_OFFSET_Y - 0.01f);
        Assert.InRange(drop.Scale.Value, PanelDropState.START_SCALE + 0.0005f, 1.03f);
        Assert.InRange(drop.Opacity, 0.05f, 0.99f);
        Assert.Equal(new Vector2(0.0f, drop.OffsetY.Value), panel.VisualOffset);

        // Settles cleanly within a crisp haptic-drop window.
        int steps = 1;
        while (moving && steps < 120)
        {
            moving = drop.Step(1.0f / 60.0f, speedScale: 1.0f, motionEnabled: true);
            steps++;
        }
        drop.ApplyTo(panel);
        Assert.False(moving);
        Assert.InRange(steps, 4, 90);
        Assert.True(drop.IsSettled);
        Assert.Equal(Vector2.Zero, panel.VisualOffset);
        Assert.Equal(Vector2.One, panel.VisualScale);
        Assert.Equal(1.0f, panel.Opacity, 4);

        // Closing mid-flight snaps cleanly to neutral transforms.
        drop.BeginOpen(allowMotion: true);
        drop.Step(1.0f / 60.0f, speedScale: 1.0f, motionEnabled: true);
        drop.SnapNeutral();
        drop.ApplyTo(panel);
        Assert.True(drop.IsSettled);
        Assert.Equal(Vector2.Zero, panel.VisualOffset);
        Assert.Equal(Vector2.One, panel.VisualScale);
        Assert.Equal(1.0f, panel.Opacity, 4);

        // Opening with motion/SlideTime disabled snaps immediately to neutral.
        drop.BeginOpen(allowMotion: false);
        drop.ApplyTo(panel);
        Assert.True(drop.IsSettled);
        Assert.Equal(Vector2.Zero, panel.VisualOffset);
        Assert.Equal(Vector2.One, panel.VisualScale);
        Assert.Equal(1.0f, panel.Opacity, 4);

        // Disabling motion mid-flight (speedScale == 0 or motionEnabled == false) snaps immediately in one step.
        drop.BeginOpen(allowMotion: true);
        Assert.False(drop.Step(1.0f / 60.0f, speedScale: 0.0f, motionEnabled: true));
        Assert.True(drop.IsSettled);
        drop.BeginOpen(allowMotion: true);
        Assert.False(drop.Step(1.0f / 60.0f, speedScale: 1.0f, motionEnabled: false));
        Assert.True(drop.IsSettled);
    }
}
