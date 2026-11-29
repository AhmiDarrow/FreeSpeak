"""Makes FreeSpeak's app icon at every size from the master in this folder.

    python3 branding/icon/icons.py

The master, freespeak-icon-source.png, is the speech bubble alone on a clear background,
trimmed to the drawing and kept at the drawing's own pixels. From it this writes:

- freespeak-icon-<size>.png for 16 to 1024 px: the bubble centred on a clear square with a
  small even margin. Bigger than the master it is scaled by nearest neighbour; smaller, each
  pixel is the average of the master's pixels it covers. Every pixel is fully clear or fully
  opaque (no soft fringe). A size in FIXED is drawn by hand and kept as it is.
- freespeak.ico: the PNGs from 16 to 256 px.
- freespeak-icon-foreground.png and freespeak-icon-monochrome.png (1024 px): the bubble and its
  white silhouette laid out as the middle 72 dp of Android's 108 dp adaptive layer, inside the
  66 dp circle every launcher mask keeps (crates/freespeak-cli/remedy.toml names them).
- freespeak-home-<size>.png: the rail's Home mark, the house from freespeak-home-source.png
  with the bubble inside, at the sizes in HOME_SIZES.

Then run android.py for the Android launcher icons. Needs Pillow.
"""

from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SIZES = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
# Drawn by hand (averaging turned the mouth, chain and lock to mud): kept as it is.
FIXED = [16]
# Up to this size every pixel takes the nearest of the drawing's own colours, so nothing is muddy.
SNAPPED = 48
# Drawn 2 px smaller and given a 1 px black outline, which averaging otherwise loses.
OUTLINED = [24]
# The drawing's colours: outline, mints (main, mid, light, shadow), teeth, chain and lock greys,
# tongue reds.
PALETTE = [
    (2, 3, 3), (88, 205, 161), (54, 164, 128), (171, 242, 183), (29, 125, 98), (249, 248, 249),
    (148, 146, 151), (192, 191, 193), (89, 89, 92), (246, 82, 73), (199, 54, 50),
]


# The Home mark: the house from the owner's drawing on its own 128-cell grid (11 px cells of
# the 1408 px design), cut to the house (96 x 104 cells) with the inside clear, and the app
# icon's bubble standing where the drawing has its bubble.
# The rail shows it 40 px across: 1x to 2x screens (3x takes 60 twice over, 2.5x 50).
HOME_SIZES = [40, 48, 50, 60, 64, 70, 80]
# The drawing's bubble box in house cells: left, top, width, height.
HOME_BUBBLE = (19, 33, 59, 60)
# The house's colours: outline, mints (main, mid, light, dark).
HOUSE_PALETTE = [(26, 31, 33), (77, 193, 153), (42, 143, 110), (118, 220, 171), (27, 90, 70)]


def master():
    return Image.open(HERE / "freespeak-icon-source.png").convert("RGBA")


def home(bubble, house, size):
    """The Home mark at `size` px: the house, scaled to fill the square, with the bubble in it."""
    # Every size is small, so all of them take the drawings' own colours (nothing muddy).
    scale = size / max(house.size)
    out = snapped(placed(house, scale, size), HOUSE_PALETTE)
    ox = (size - round(house.width * scale)) // 2
    oy = (size - round(house.height * scale)) // 2
    bx, by, bw, bh = HOME_BUBBLE
    fit = min(bw * scale / bubble.width, bh * scale / bubble.height)
    # Drawn 2 px smaller and outlined, as the 24 px icon is: averaging loses the outline.
    inner = snapped(scaled(bubble, fit * (bw * scale - 2) / (bw * scale)))
    art = Image.new("RGBA", (inner.width + 2, inner.height + 2), (0, 0, 0, 0))
    art.paste(inner, (1, 1))
    art = outlined(art)
    cx, cy = ox + (bx + bw / 2) * scale, oy + (by + bh / 2) * scale
    out.alpha_composite(art, (round(cx - art.width / 2), round(cy - art.height / 2)))
    return out


def scaled(src, scale):
    """`src` scaled by `scale`: nearest neighbour up, area average down, alpha 0 or 255."""
    w, h = max(1, round(src.width * scale)), max(1, round(src.height * scale))
    if scale >= 1:
        return src.resize((w, h), Image.NEAREST)
    # Averaging premultiplied colour keeps the clear pixels from darkening the edge.
    out = src.convert("RGBa").resize((w, h), Image.BOX).convert("RGBA")
    alpha = out.getchannel("A").point(lambda a: 255 if a >= 128 else 0)
    out.putalpha(alpha)
    return Image.composite(out, Image.new("RGBA", out.size, (0, 0, 0, 0)), alpha)


def placed(src, scale, canvas):
    """`src` scaled by `scale`, centred on a clear `canvas` px square."""
    art = scaled(src, scale)
    out = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    out.paste(art, ((canvas - art.width) // 2, (canvas - art.height) // 2))
    return out


def snapped(im, palette=PALETTE):
    """`im` with every opaque pixel moved to the nearest `palette` colour."""
    out = im.copy()
    px = out.load()
    for y in range(im.height):
        for x in range(im.width):
            r, g, b, a = px[x, y]
            if a:
                near = min(palette, key=lambda p: (p[0] - r) ** 2 + (p[1] - g) ** 2 + (p[2] - b) ** 2)
                px[x, y] = (*near, 255)
    return out


def outlined(im):
    """`im` with a 1 px black ring round its opaque pixels (4-connected)."""
    out = im.copy()
    a, px = im.getchannel("A").load(), out.load()
    for y in range(im.height):
        for x in range(im.width):
            near = ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1))
            if not a[x, y] and any(0 <= i < im.width and 0 <= j < im.height and a[i, j] for i, j in near):
                px[x, y] = (*PALETTE[0], 255)
    return out


def icon(src, size):
    """The app icon at `size` px: the bubble filling the square less a small even margin."""
    margin = 1 if size in OUTLINED else round(size / 32)
    im = placed(src, (size - 2 * margin) / max(src.size), size)
    if size <= SNAPPED:
        im = snapped(im)
    return outlined(im) if size in OUTLINED else im


def adaptive_scale(src, layer):
    """The scale that keeps the bubble unclipped on a `layer` px 108 dp adaptive layer: inside
    Android's 66 dp safe circle, and inside a house mask (Lawnchair's and the like: the roof
    from 40% down each side of the 72 dp the launcher shows, up to the top centre), which cuts
    the bubble's top corners sooner than the circle does."""
    a = src.getchannel("A").load()
    cx, cy = src.width / 2, src.height / 2
    # Every opaque pixel's outer corner, from the centre: (|dx|, dy) with dy < 0 upwards.
    pts = {
        (abs(x + (x >= cx) - cx), y + (y >= cy) - cy)
        for y in range(src.height)
        for x in range(src.width)
        if a[x, y]
    }
    view = layer * 72 / 108
    circle = (layer * 33 / 108) / max((dx * dx + dy * dy) ** 0.5 for dx, dy in pts)
    # A point at scale s is under the roof while view/2 >= s * (2 * 0.4 * dx - dy).
    # 3% slack so the mask's soft edge does not shave the outline's corners.
    house = 0.97 * (view / 2) / max(0.8 * dx - dy for dx, dy in pts)
    return min(circle, house)


def silhouette(im):
    """The bubble as white: its light parts, with its black lines left as gaps."""
    out = Image.new("RGBA", im.size, (0, 0, 0, 0))
    src, dst = im.load(), out.load()
    for y in range(im.height):
        for x in range(im.width):
            r, g, b, a = src[x, y]
            if a and max(r, g, b) >= 48:
                dst[x, y] = (255, 255, 255, 255)
    return out


def main():
    src = master()
    for size in SIZES:
        if size not in FIXED:
            icon(src, size).save(HERE / f"freespeak-icon-{size}.png", optimize=True)
    pngs = [Image.open(HERE / f"freespeak-icon-{s}.png").convert("RGBA") for s in ICO_SIZES]
    pngs[-1].save(HERE / "freespeak.ico", sizes=[(s, s) for s in ICO_SIZES], append_images=pngs[:-1])
    # 1024 px stands for the 72 dp the launcher shows of the 108 dp layer.
    front = placed(src, adaptive_scale(src, 1024 * 108 / 72), 1024)
    front.save(HERE / "freespeak-icon-foreground.png", optimize=True)
    silhouette(front).save(HERE / "freespeak-icon-monochrome.png", optimize=True)
    house = Image.open(HERE / "freespeak-home-source.png").convert("RGBA")
    for size in HOME_SIZES:
        home(src, house, size).save(HERE / f"freespeak-home-{size}.png", optimize=True)


if __name__ == "__main__":
    main()
