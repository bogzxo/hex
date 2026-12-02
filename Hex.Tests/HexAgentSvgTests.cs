using System.Numerics;

using Hex.Dawn;

namespace Hex.Tests;

public class HexAgentSvgTests
{
    private const string Box = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"60\"><rect width=\"120\" height=\"60\" fill=\"currentColor\"/></svg>";

    [Fact]
    public void A_closed_svg_fence_and_an_svg_on_lines_of_its_own_are_pictures_between_the_words()
    {
        var pieces = HexAgentSvg.Split($"Before.\n\n```svg\n{Box}\n```\nAfter.\n\n{Box}\nEnd.");
        Assert.Equal([false, true, false, true, false], pieces.Select(piece => piece.Svg));
        Assert.Equal("Before.\n\n", pieces[0].Text);
        Assert.Equal(Box, pieces[1].Text);
        Assert.Equal("After.\n\n", pieces[2].Text);
        Assert.Equal(Box, pieces[3].Text);
        Assert.Equal("End.", pieces[4].Text);
        Assert.True(Assert.Single(HexAgentSvg.Split("<svg viewBox=\"0 0 10 10\"/>")).Svg);
    }

    [Fact]
    public void An_svg_still_being_written_stays_code_and_one_in_another_fence_is_never_a_picture()
    {
        // Streaming: the fence not closed yet, or the element not ended yet
        Assert.DoesNotContain(HexAgentSvg.Split("Look:\n```svg\n<svg width=\"10\" height=\"10\">\n<rect"), piece => piece.Svg);
        Assert.DoesNotContain(HexAgentSvg.Split("Look:\n<svg width=\"10\" height=\"10\">\n<rect/>"), piece => piece.Svg);
        string unfinished = "Look:\n```svg\n<svg/>";
        Assert.Equal(unfinished, string.Concat(HexAgentSvg.Split(unfinished).Select(piece => piece.Text)));

        // An example inside a longer fence, a code block of another language, an indented one
        Assert.DoesNotContain(HexAgentSvg.Split($"````md\n```svg\n{Box}\n```\n````"), piece => piece.Svg);
        Assert.DoesNotContain(HexAgentSvg.Split($"```xml\n{Box}\n```"), piece => piece.Svg);
        Assert.DoesNotContain(HexAgentSvg.Split($"    {Box}"), piece => piece.Svg);
        // A fence of tildes, with attributes after its language, closed by a longer fence
        Assert.Contains(HexAgentSvg.Split($"~~~svg title\n{Box}\n~~~~"), piece => piece.Svg && piece.Text == Box);
        // Words with no picture come back as they were, in one piece
        Assert.Equal(["plain **words**"], HexAgentSvg.Split("plain **words**").Select(piece => piece.Text));
    }

    [Theory]
    [InlineData("<script>alert(1)</script>", "<script>")]
    [InlineData("<foreignObject><div xmlns=\"http://www.w3.org/1999/xhtml\">x</div></foreignObject>", "<foreignObject>")]
    [InlineData("<rect width=\"5\" height=\"5\" onclick=\"evil()\"/>", "rect onclick")]
    [InlineData("<image href=\"file:///C:/secret.png\" width=\"5\" height=\"5\"/>", "image href")]
    [InlineData("<image href=\"https://example.com/x.png\" width=\"5\" height=\"5\"/>", "image href")]
    [InlineData("<use href=\"other.svg#a\"/>", "use href")]
    [InlineData("<use xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:href=\"http://example.com/a.svg#b\"/>", "use href")]
    [InlineData("<rect width=\"5\" height=\"5\" fill=\"url(https://example.com/p.svg#g)\"/>", "rect fill")]
    [InlineData("<rect width=\"5\" height=\"5\" style=\"fill:url('file:///x')\"/>", "rect style")]
    [InlineData("<style>@import url(https://example.com/a.css);</style>", "<style>")]
    [InlineData("<a href=\"javascript:evil()\"><rect width=\"5\" height=\"5\"/></a>", "a href")]
    [InlineData("<image src=\"https://example.com/x.png\"/>", "image src")]
    [InlineData("<g xml:base=\"https://example.com/a.svg\"><use href=\"#a\"/></g>", "g base")]
    [InlineData("<style>.a{fill:u\\72l(https://example.com/a.svg#a)}</style>", "<style>")]
    [InlineData("<animate attributeName=\"href\" to=\"https://example.com/x.png\"/>", "<animate>")]
    public void Each_forbidden_construct_is_taken_out(string inside, string said)
    {
        HexAgentSvg.Clean clean = HexAgentSvg.Sanitize($"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\">{inside}<circle r=\"3\"/></svg>", null, out string? error)!;
        Assert.Null(error);
        Assert.Contains(said, clean.Removed);
        foreach (string gone in new[] { "script", "foreignObject", "onclick", "file:", "https:", "other.svg", "@import", "javascript:" })
            Assert.DoesNotContain(gone, clean.Svg, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("circle", clean.Svg, StringComparison.Ordinal);
    }

    [Fact]
    public void What_stays_in_the_picture_stays_and_current_colour_follows_the_theme()
    {
        string source = "<svg width=\"40\" height=\"20\"><defs><linearGradient id=\"g\"/></defs><style>.a{fill:red}</style>"
            + "<rect class=\"a\" fill=\"url(#g)\" width=\"5\" height=\"5\"/><use href=\"#g\"/>"
            + "<image href=\"data:image/png;base64,iVBORw0KGgo=\" width=\"1\" height=\"1\"/><path stroke=\"currentColor\" d=\"M0 0L4 4\"/></svg>";
        HexAgentSvg.Clean clean = HexAgentSvg.Sanitize(source, "#d0d0d0", out string? error)!;
        Assert.Null(error);
        Assert.Empty(clean.Removed);
        // Put in SVG's namespace, which the renderer reads
        Assert.Contains("xmlns=\"http://www.w3.org/2000/svg\"", clean.Svg, StringComparison.Ordinal);
        Assert.Contains("url(#g)", clean.Svg, StringComparison.Ordinal);
        Assert.Contains("data:image/png", clean.Svg, StringComparison.Ordinal);
        Assert.Contains(".a{fill:red}", clean.Svg, StringComparison.Ordinal);
        Assert.Contains("stroke=\"#d0d0d0\"", clean.Svg, StringComparison.Ordinal);
        Assert.Contains("color=\"#d0d0d0\"", clean.Svg, StringComparison.Ordinal);
        Assert.Equal(new Vector2(40, 20), clean.Size);
    }

    [Fact]
    public void Limits_and_broken_svg_are_an_error_never_a_blank()
    {
        Assert.Null(HexAgentSvg.Sanitize("<svg><rect></svg>", null, out string? broken));
        Assert.StartsWith("The SVG isn't well formed", broken, StringComparison.Ordinal);
        Assert.Null(HexAgentSvg.Sanitize("<div/>", null, out string? notSvg));
        Assert.NotNull(notSvg);
        Assert.Null(HexAgentSvg.Sanitize("<!DOCTYPE svg [<!ENTITY x SYSTEM \"file:///c:/windows/win.ini\">]><svg>&x;</svg>", null, out string? dtd));
        Assert.NotNull(dtd);
        Assert.Null(HexAgentSvg.Sanitize("<svg>" + new string(' ', HexAgentSvg.MOST_CHARS) + "</svg>", null, out string? big));
        Assert.NotNull(big);
        Assert.Null(HexAgentSvg.Sanitize("<svg>" + string.Concat(Enumerable.Repeat("<g/>", HexAgentSvg.MOST_ELEMENTS + 1)) + "</svg>", null, out string? many));
        Assert.NotNull(many);
        Assert.Null(HexAgentSvg.Sanitize(string.Concat(Enumerable.Repeat("<g>", HexAgentSvg.MOST_DEPTH + 1)).Insert(0, "<svg>") + string.Concat(Enumerable.Repeat("</g>", HexAgentSvg.MOST_DEPTH + 1)) + "</svg>", null, out string? deep));
        Assert.NotNull(deep);
        Assert.Null(HexAgentSvg.Sanitize("<svg width=\"100000\" height=\"100000\"/>", null, out string? huge));
        Assert.NotNull(huge);
    }

    [Fact]
    public void A_pictures_size_comes_from_its_width_height_or_view_box_and_its_pixels_are_capped()
    {
        Assert.Equal(new Vector2(200, 100), HexAgentSvg.Sanitize("<svg viewBox=\"0 0 200 100\"/>", null, out _)!.Size);
        Assert.Equal(new Vector2(400, 200), HexAgentSvg.Sanitize("<svg width=\"400\" viewBox=\"0 0 200 100\"/>", null, out _)!.Size);
        Assert.Equal(new Vector2(300, 150), HexAgentSvg.Sanitize("<svg width=\"100%\"/>", null, out _)!.Size);
        Assert.Equal(2.0f, HexAgentSvg.DensityFor(new Vector2(400, 300), 2.0f));
        Assert.Equal(0.5f, HexAgentSvg.DensityFor(new Vector2(4000, 2000), 0.5f));
        float squareDensity = HexAgentSvg.DensityFor(new Vector2(4000, 4000), 2.0f);
        Assert.InRange(squareDensity * squareDensity * 4000 * 4000, 7_999_999, 8_000_001);
        Assert.Equal(1.0f, HexAgentSvg.DensityFor(new Vector2(100, 4096), 3.0f));
    }
}
