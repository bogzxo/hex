"""Makes the files of the mark of HexRS in assets/mark from the numbers below.

    python packaging/mark.py [--font inter.ttf] [--look folder]

The font is that of the name beside the mark, the engine's own if none is given. With a folder it also puts each size there as a
file of its own, to look at. Needs the packages pillow, numpy and fonttools.

    hexrs.ico       the program, its windows and its installer on Windows, and the mark inside HexRS
    file.ico        the files that belong to HexRS, on Windows
    hexrs.icns      the app on macOS
    mark.svg        the master for the website and for print
    mark_one.svg    the same in the color of the text around it
    name.svg        the mark with the name beside it, in the color of the text around it

The mark is a hexagon with the sun in it, which is half below the horizon. What lies below the horizon are three bars, the water.
An icon isn't one drawing that is scaled: at each size the edges of the bars and the sides of the hexagon are on whole pixels, so
that the gaps stay open and even. The smallest one is a drawing of its own.
"""
import argparse
import io
import struct
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent.parent / "assets/mark"
FIELD = 64.0
# The corners of the hexagon on a field of 64, and from where to where the sky and the bars go.
LEFT, RIGHT, TOP, SHOULDER, HIP, FOOT = 6.0, 58.0, 2.0, 17.0, 47.0, 62.0
SKY = (2.7, 33.0)
BARS = [(37.0, 43.0), (46.8, 51.3), (54.8, 58.0)]
SOFT = 0.7
SUN = (32.0, 33.7, 12.5)
SUNLIGHT = "#fff0cf"
GLOW = ((32.0, 33.0), (36.0, 36.0), [(0, "#ffd98a"), (0.36, "#ffa64d"), (0.68, "#ec5f33"), (1, "#a8324b")])
WATER = ((32.0, 34.0), (27.0, 34.0), [(0, "#ffe2a0"), (0.28, "#ffad55"), (0.62, "#e4552f"), (1, "#93294a")])
# In the program for Windows: lists, the taskbar and the desktop at 100, 125, 150 and 200 %.
WINDOWS = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 96, 128, 256]
# In pixels: the sky, then each bar with the gap before it. All of them together are as high as the icon or nearly so.
SNAPPED = {
    16: (8, [(1, 2), (1, 2), (1, 1)]),
    20: (10, [(1, 3), (1, 2), (1, 2)]),
    24: (13, [(1, 3), (1, 3), (1, 2)]),
    30: (16, [(1, 4), (1, 3), (1, 3)]),
    32: (17, [(1, 5), (1, 3), (1, 3)]),
    36: (18, [(2, 4), (2, 4), (2, 3)]),
    40: (21, [(2, 5), (2, 4), (2, 3)]),
    48: (26, [(2, 6), (2, 5), (2, 4)]),
}


def rgb(color):
    return np.array([int(color[at : at + 2], 16) for at in (1, 3, 5)], dtype=np.float64) / 255


def band(low, high, middle=FIELD / 2, half=(RIGHT - LEFT) / 2, top=TOP, shoulder=SHOULDER, hip=HIP, foot=FOOT):
    """The part of the hexagon between two heights, as its corners."""

    def reach(y):
        if y < shoulder:
            return max(0.0, (y - top) / (shoulder - top)) * half
        if y > hip:
            return max(0.0, (foot - y) / (foot - hip)) * half
        return half

    heights = [low, *[y for y in (shoulder, hip) if low < y < high], high]
    right = [(middle + reach(y), y) for y in heights]
    return right + [(2 * middle - x, y) for x, y in reversed(right)]


def gradient(size, scale, corner, light):
    """The colors of a gradient around a middle, for each pixel of a square."""
    (cx, cy), (rx, ry), stops = light
    at = (np.arange(size) + 0.5) / scale
    x, y = np.meshgrid(at + corner[0], at + corner[1])
    share = np.clip(np.hypot((x - cx) / rx, (y - cy) / ry), 0, 1)
    ends = [end for end, _ in stops]
    colors = np.array([rgb(color) for _, color in stops])
    return np.stack([np.interp(share, ends, colors[:, part]) for part in range(3)], axis=-1)


def mask(size, draw):
    image = Image.new("L", (size, size))
    draw(ImageDraw.Draw(image))
    return np.asarray(image, dtype=np.float64)[..., None] / 255


def polygon(points, scale, soft=0.0, corner=(0.0, 0.0)):
    points = [((x - corner[0]) * scale, (y - corner[1]) * scale) for x, y in points]

    def draw(brush):
        brush.polygon(points, fill=255)
        if soft:
            wide = soft * scale
            brush.line([*points, points[0], points[1]], fill=255, width=round(wide * 2))
            for x, y in points:
                brush.ellipse((x - wide, y - wide, x + wide, y + wide), fill=255)

    return draw


def over(below, color, cover):
    """`color` over an image with its alpha multiplied in."""
    return np.concatenate([color * cover, cover], axis=-1) + below * (1 - cover)


def shrunk(image, times):
    size = image.shape[0] // times
    small = image.reshape(size, times, size, times, 4).mean(axis=(1, 3))
    alpha = small[..., 3:]
    color = np.divide(small[..., :3], alpha, out=np.zeros_like(small[..., :3]), where=alpha > 0)
    return Image.fromarray((np.concatenate([color, alpha], axis=-1) * 255).round().astype(np.uint8), "RGBA")


def drawn(size, one=None):
    """The mark in a square of `size` pixels. `one` is a single color, with a hole for the sun."""
    times = max(4, 1024 // size)
    big = size * times
    if size in SNAPPED:
        # Everything here is in pixels of the icon.
        sky, bars = SNAPPED[size]
        high = sky + sum(gap + bar for gap, bar in bars)
        top = (size - high) // 2
        edges = [(top, top + sky)]
        for gap, bar in bars:
            edges.append((edges[-1][1] + gap, edges[-1][1] + gap + bar))
        unit = high / (FOOT - TOP)
        shape = dict(
            middle=size / 2,
            # An even number of pixels, so that the upright sides are sharp.
            half=round(high * (RIGHT - LEFT) / (FOOT - TOP) / 2),
            top=top,
            shoulder=top + round(sky * 0.48),
            hip=edges[2][0],
            # Below the last bar, which is still wide enough to be seen then.
            foot=edges[3][1] + max(1.2, size * 0.055),
        )
        parts, soft, base, grid = [band(low, end, **shape) for low, end in edges], 0.0, (0.0, 0.0), times
        sun = (size / 2, edges[0][1], round(SUN[2] * unit * 1.06))
        corner = (FIELD / 2 - size / 2 / unit, FIELD / 2 - (top + high / 2) / unit)
    else:
        # The numbers above, with the flat edges moved to the nearest pixel. The soft line around each part is wider than it.
        unit = size / (FOOT - TOP + 1.2)
        corner = (FIELD / 2 - size / 2 / unit,) * 2

        def fit(y):
            return corner[1] + round((y - corner[1]) * unit) / unit

        edges = [(low if low == SKY[0] else fit(low - SOFT) + SOFT, fit(end + SOFT) - SOFT) for low, end in (SKY, *BARS)]
        parts, soft, base, grid = [band(low, end) for low, end in edges], SOFT, corner, unit * times
        sun = (SUN[0], edges[0][1] + SOFT, SUN[2])
    lights = [np.broadcast_to(rgb(one), (big, big, 3)) if one else gradient(big, unit * times, corner, light) for light in (GLOW, WATER)]
    image = np.zeros((big, big, 4))
    for at, part in enumerate(parts):
        image = over(image, lights[min(at, 1)], mask(big, polygon(part, grid, soft, base)))
    x, y, r = (sun[0] - base[0]) * grid, (sun[1] - base[1]) * grid, sun[2] * grid

    def disc(brush):
        brush.ellipse((x - r, y - r, x + r, y + r), fill=255)
        brush.rectangle((0, y, big, big), fill=0)

    cover = mask(big, disc)
    image = image * (1 - cover) if one else over(image, np.broadcast_to(rgb(SUNLIGHT), (big, big, 3)), cover)
    return shrunk(image, times)


# A page with the mark on it, for the files that belong to HexRS. In pixels: width and height of the page, the corner that is folded
# over, and the size of the mark.
PAGE = {16: (12, 16, 4, 0), 20: (16, 20, 5, 0), 24: (18, 24, 6, 0), 32: (26, 32, 8, 20), 40: (32, 40, 9, 24), 48: (38, 48, 11, 30)}


def page(size):
    """The icon of a file."""
    wide, high, fold, side = PAGE.get(size, (round(size * 0.39) * 2, size, round(size * 0.22), round(size * 0.6 / 2) * 2))
    times = max(4, 1024 // size)
    big, line = size * times, max(1, size // 64)
    left = (size - wide) // 2
    right = left + wide

    def outline(inset):
        cut = fold + inset * 0.42
        return [(left + inset, inset), (right - cut, inset), (right - inset, cut), (right - inset, high - inset), (left + inset, high - inset)]

    image = np.zeros((big, big, 4))
    for color, points in (
        ("#a39d95", outline(0)),
        ("#fbfaf8", outline(line)),
        ("#d3cdc4", [(right - fold, 0), (right - fold, fold), (right, fold)]),
    ):
        image = over(image, np.broadcast_to(rgb(color), (big, big, 3)), mask(big, polygon(points, times)))
    image = shrunk(image, times)
    if side:
        mark = drawn(side)
        image.alpha_composite(mark, ((size - side) // 2, high - side - max(3, round(high * 0.13))))
        return image
    # Too small for the whole mark: the sun over two bars.
    brush, unit = ImageDraw.Draw(image), size // 8
    low, middle = high - 2 * unit - 1, size // 2
    reach = wide // 2 - 2
    sun = Image.new("RGBA", (size * 8,) * 2)
    ImageDraw.Draw(sun).ellipse([(middle - reach) * 8, (low - reach) * 8, (middle + reach) * 8 - 1, (low + reach) * 8 - 1], fill="#ee7434")
    sun = sun.resize((size, size), Image.Resampling.BOX).crop((0, 0, size, low - unit // 2))
    image.alpha_composite(sun)
    brush.rectangle((middle - reach, low, middle + reach - 1, low + unit // 2), fill="#d2482f")
    return image


def ico(images):
    """An icon file for Windows with each of the images as it is."""
    entries, data, start = b"", b"", 6 + 16 * len(images)
    for image in images:
        packed = io.BytesIO()
        image.save(packed, "PNG", optimize=True)
        side = image.width % 256
        entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, packed.tell(), start + len(data))
        data += packed.getvalue()
    return struct.pack("<HHH", 0, 1, len(images)) + entries + data


def tile(size):
    """The icon of the app on macOS, the mark on a dark tile with the margin and the corners that Apple's own have."""
    times = 2 if size > 256 else 4
    big = size * times
    side, turn = big * 824 / 1024, big * 185 / 1024
    start = (big - side) / 2

    def draw(brush):
        brush.rounded_rectangle((start, start, start + side, start + side), turn, fill=255)

    down = ((np.arange(big) + 0.5) / big)[:, None, None]
    ground = np.broadcast_to(rgb("#2b2a31") * (1 - down) + rgb("#131216") * down, (big, big, 3))
    image = shrunk(over(np.zeros((big, big, 4)), ground, mask(big, draw)), times)
    mark = drawn(round(size * 0.29) * 2)
    image.alpha_composite(mark, ((size - mark.width) // 2,) * 2)
    return image


def shape(points):
    return "M" + "L".join(f"{x:g} {y:g}" for x, y in ((round(x, 2), round(y, 2)) for x, y in points)) + "Z"


def vector(one=False):
    """The parts of the mark as SVG, on a field of 64."""
    x, y, r = SUN
    parts = [shape(band(*edges)) for edges in (SKY, *BARS)]
    if one:
        # The sun is cut out of the sky's lower edge, by as much more as the line around the sky is wide.
        r += SOFT
        right, left = [f"{end:g} {SKY[1]:g}" for end in (RIGHT, LEFT)]
        assert f"{right}L{left}" in parts[0]
        parts[0] = parts[0].replace(f"{right}L{left}", f"{right}L{x + r:g} {SKY[1]:g}A{r:g} {r:g} 0 0 0 {x - r:g} {SKY[1]:g}L{left}")
        return "".join(f'<path d="{part}"/>' for part in parts), 'fill="currentColor" stroke="currentColor"'
    lights = ""
    for name, ((cx, cy), (rx, ry), stops) in (("sky", GLOW), ("water", WATER)):
        lights += f'<radialGradient id="{name}" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1" gradientTransform="translate({cx:g} {cy:g}) scale({rx:g} {ry:g})">'
        lights += "".join(f'<stop offset="{at:g}" stop-color="{color}"/>' for at, color in stops) + "</radialGradient>"
    drawn = "".join(
        f'<path d="{part}" fill="url(#{light})" stroke="url(#{light})"/>' for part, light in zip(parts, ("sky", "water", "water", "water"))
    )
    # A little lower than the sky ends, or a line of it shows below the sun.
    sun = f'<path d="M{x - r:g} {y:g}A{r:g} {r:g} 0 0 1 {x + r:g} {y:g}v.15H{x - r:g}Z" fill="{SUNLIGHT}" stroke="none"/>'
    return f"<defs>{lights}</defs>{drawn}{sun}", ""


def svg(wide, high, inside):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {wide:g} {high:g}" role="img" aria-label="HexRS">{inside}</svg>\n'


def group(one=False):
    inside, color = vector(one)
    return f'<g stroke-width="{SOFT * 2:g}" stroke-linejoin="round"{color and " " + color}>{inside}</g>'


def name(font):
    """The mark and the name beside it, as outlines, so that nobody needs the font."""
    font = TTFont(font)
    glyphs, letters, widths = font.getGlyphSet(), font.getBestCmap(), font["hmtx"]
    tall = font["OS/2"].sCapHeight
    # The capitals are as high as the sky and the first bar are together.
    size = 33.0 / tall
    pen, at = SVGPathPen(glyphs, ntos=lambda number: f"{round(number, 2):g}"), 76.0
    for letter in "HexRS":
        glyph = letters[ord(letter)]
        glyphs[glyph].draw(TransformPen(pen, (size, 0, 0, -size, at, 32 + 33.0 / 2)))
        at += widths[glyph][0] * size
    # The font has one weight, the line makes it that of a heading.
    bold = 'fill="currentColor" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"'
    return svg(round(at), 64, group() + f'<path {bold} d="{pen.getCommands()}"/>')


def main():
    root = HERE.parent.parent
    wanted = argparse.ArgumentParser()
    wanted.add_argument("--font", type=Path, default=root.parent / "horizon/Horizon/Assets/fonts/inter/inter.ttf")
    wanted.add_argument("--look", type=Path)
    wanted = wanted.parse_args()
    HERE.mkdir(parents=True, exist_ok=True)
    for file, text in (("mark.svg", svg(64, 64, group())), ("mark_one.svg", svg(64, 64, group(True))), ("name.svg", name(wanted.font))):
        (HERE / file).write_text(text, encoding="utf-8", newline="\n")
    apple = [16, 32, 64, 128, 256, 512, 1024]
    with ProcessPoolExecutor(4) as pool:
        marks, pages, tiles = [list(pool.map(make, sizes)) for make, sizes in ((drawn, WINDOWS), (page, WINDOWS), (tile, apple))]
    (HERE / "hexrs.ico").write_bytes(ico(marks))
    (HERE / "file.ico").write_bytes(ico(pages))
    tiles[-1].save(HERE / "hexrs.icns", append_images=tiles[:-1])
    if wanted.look:
        for kind, images in (("mark", marks), ("page", pages), ("tile", tiles)):
            for image in images:
                image.save(wanted.look / f"{kind}_{image.width}.png")


if __name__ == "__main__":
    main()
