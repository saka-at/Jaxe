"""The game window's icon (bin\\vicity-engine.exe and its window), drawn from the ViCity mark.

The mark is the launcher's (docs/assets/logo.svg, launcher/src/logo.ts): a V split by a stencil seam and an I on a
superellipse tile (|x|^5 + |y|^5 = 1 over the 1024 square) in the Sunset gradient, #ff4d7e to #ff9a3c. The game's icon
is a variant of it, so that the launcher and the running game can be told apart in the taskbar:

    A  play     the launcher's tile with a dark round badge holding a play triangle, bottom right
    B  night    the mark in the gradient on a dark tile with a gradient rim (the launcher's is bright)
    C  pad      the launcher's tile with a dark badge holding a game pad, bottom right

Written with Python's standard library only (no image library): a scanline rasteriser with 16 sub-rows a pixel and
exact coverage across, a PNG writer and an ICO writer. The output is deterministic.

    python tools/icon/engine_icon.py                    # apps/vicity/vicity-engine.ico, of the chosen variant
    python tools/icon/engine_icon.py --variant A        # another candidate (A, B or C)
    python tools/icon/engine_icon.py --sheet out.png    # also a sheet comparing the three with the launcher's icon

The ICO holds 16, 20, 24, 32, 40, 48, 64, 128 and 256 pixel images, each a PNG (as the launcher's icon.ico).
apps/vicity/build.rs puts it into the program as its icon resource; the window takes it from there.
"""

import argparse
import math
import os
import re
import struct
import sys
import zlib

# The variant built into the program. Change this letter (or pass --variant) to build another candidate.
CHOSEN = "B"

SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(ROOT, "apps", "vicity", "vicity-engine.ico")

A1 = (0xFF, 0x4D, 0x7E)
A2 = (0xFF, 0x9A, 0x3C)
INK = (0x14, 0x10, 0x1A)
WHITE = (0xFF, 0xFF, 0xFF)

# ---------- geometry, on the logo's 1024 square ----------


def superellipse(radius=512.0, centre=512.0, n=5.0, points=256):
    out = []
    for i in range(points):
        a = 2 * math.pi * i / points
        c, s = math.cos(a), math.sin(a)
        x = math.copysign(abs(c) ** (2 / n), c)
        y = math.copysign(abs(s) ** (2 / n), s)
        out.append((centre + radius * x, centre + radius * y))
    return out


def circle(cx, cy, r, points=96):
    return [(cx + r * math.cos(2 * math.pi * i / points), cy + r * math.sin(2 * math.pi * i / points)) for i in range(points)]


def round_rect(x0, y0, x1, y1, r, points=12):
    out = []
    for (cx, cy, a0) in ((x1 - r, y0 + r, -90), (x1 - r, y1 - r, 0), (x0 + r, y1 - r, 90), (x0 + r, y0 + r, 180)):
        for i in range(points + 1):
            a = math.radians(a0 + 90 * i / points)
            out.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return out


TILE = superellipse()
MARK = [
    [(178.24, 274.56), (328.32, 274.56), (408.96, 440.32), (408.96, 749.44)],
    [(666.56, 274.56), (516.48, 274.56), (435.84, 440.32), (435.84, 749.44)],
    [(713.60, 274.56), (845.76, 274.56), (845.76, 749.44), (713.60, 749.44)],
]

# ---------- rasteriser ----------

SUB = 16


def coverage(polys, size, scale=None):
    """The coverage (0..1) of the union (non-zero winding) of `polys`, given on the 1024 square, at `size` pixels."""
    k = size / 1024.0 if scale is None else scale
    edges = []
    for poly in polys:
        for i in range(len(poly)):
            (x0, y0), (x1, y1) = poly[i], poly[(i + 1) % len(poly)]
            if y0 == y1:
                continue
            w = 1 if y1 > y0 else -1
            if y0 > y1:
                x0, y0, x1, y1 = x1, y1, x0, y0
            edges.append((y0 * k, y1 * k, x0 * k, (x1 - x0) / (y1 - y0), w))
    cov = [0.0] * (size * size)
    for py in range(size):
        acc = [0.0] * (size + 1)
        for s in range(SUB):
            y = py + (s + 0.5) / SUB
            xs = []
            for (ya, yb, xa, slope, w) in edges:
                if ya <= y < yb:
                    xs.append((xa + (y - ya) * slope, w))
            if not xs:
                continue
            xs.sort()
            wind = 0
            for i in range(len(xs) - 1):
                wind += xs[i][1]
                if wind != 0:
                    span(acc, xs[i][0], xs[i + 1][0], size)
        row = py * size
        for px in range(size):
            cov[row + px] = min(1.0, acc[px] / SUB)
    return cov


def span(acc, a, b, size):
    a, b = max(0.0, a), min(float(size), b)
    if b <= a:
        return
    ia, ib = int(a), int(b)
    if ia == ib:
        acc[ia] += b - a
        return
    acc[ia] += ia + 1 - a
    for i in range(ia + 1, ib):
        acc[i] += 1.0
    if ib < size:
        acc[ib] += b - ib


def mul(a, b):
    return [x * y for x, y in zip(a, b)]


def minus(a, b):
    return [x * (1.0 - y) for x, y in zip(a, b)]


class Canvas:
    """Straight RGBA in [0, 1], drawn with "over"."""

    def __init__(self, size):
        self.size = size
        self.px = [(0.0, 0.0, 0.0, 0.0)] * (size * size)

    def paint(self, cov, colour, alpha=1.0):
        """`colour`: an (r, g, b) tuple, or a function of (x, y) on the 1024 square giving one."""
        n = self.size
        for i, c in enumerate(cov):
            if c <= 0.0:
                continue
            a = c * alpha
            rgb = colour((i % n + 0.5) * 1024 / n, (i // n + 0.5) * 1024 / n) if callable(colour) else colour
            r0, g0, b0, a0 = self.px[i]
            out = a + a0 * (1 - a)
            if out <= 0:
                continue
            mix = lambda s, d: (s / 255.0 * a + d * a0 * (1 - a)) / out
            self.px[i] = (mix(rgb[0], r0), mix(rgb[1], g0), mix(rgb[2], b0), out)

    def paint_alpha(self, cov, colour, alpha_of):
        n = self.size
        for i, c in enumerate(cov):
            if c <= 0.0:
                continue
            a = c * alpha_of((i % n + 0.5) * 1024 / n, (i // n + 0.5) * 1024 / n)
            if a <= 0:
                continue
            r0, g0, b0, a0 = self.px[i]
            out = a + a0 * (1 - a)
            mix = lambda s, d: (s / 255.0 * a + d * a0 * (1 - a)) / out
            self.px[i] = (mix(colour[0], r0), mix(colour[1], g0), mix(colour[2], b0), out)

    def rgba(self):
        out = bytearray()
        for (r, g, b, a) in self.px:
            out += bytes((round(r * 255), round(g * 255), round(b * 255), round(a * 255)))
        return bytes(out)


def gradient(x, y):
    t = max(0.0, min(1.0, (x + y) / 2048.0))
    return tuple(A1[i] + (A2[i] - A1[i]) * t for i in range(3))


def gloss(x, y):
    return 0.18 * max(0.0, 1.0 - y / 563.0)


# ---------- the variants ----------


def launcher_like(c, size, holes=None):
    """The launcher's icon (tile, gloss, mark, rim), with `holes` cut out of all of it."""
    tile = coverage([TILE], size)
    inner = coverage([superellipse(509.0)], size)
    mark = coverage(MARK, size)
    if holes is not None:
        tile, inner, mark = minus(tile, holes), minus(inner, holes), minus(mark, holes)
    c.paint(tile, gradient)
    c.paint_alpha(tile, WHITE, gloss)
    c.paint(mark, INK)
    c.paint_alpha(minus(tile, inner), WHITE, lambda x, y: 0.16)


def badge_geometry():
    cx, cy, r = 786.0, 786.0, 238.0
    return cx, cy, r, 40.0


def variant_play(size):
    c = Canvas(size)
    cx, cy, r, gap = badge_geometry()
    launcher_like(c, size, coverage([circle(cx, cy, r + gap)], size))
    c.paint(coverage([circle(cx, cy, r)], size), INK)
    t = r * 0.52
    tri = [(cx - t * 0.62, cy - t), (cx + t, cy), (cx - t * 0.62, cy + t)]
    c.paint(coverage([tri], size), gradient)
    return c


def variant_night(size):
    c = Canvas(size)
    tile = coverage([TILE], size)
    inner = coverage([superellipse(488.0)], size)
    c.paint(tile, (0x1B, 0x16, 0x24))
    c.paint_alpha(tile, WHITE, lambda x, y: 0.10 * max(0.0, 1.0 - y / 563.0))
    c.paint(minus(tile, inner), gradient)
    c.paint(coverage(MARK, size), gradient)
    return c


def variant_pad(size):
    c = Canvas(size)
    cx, cy, r, gap = badge_geometry()
    launcher_like(c, size, coverage([circle(cx, cy, r + gap)], size))
    c.paint(coverage([circle(cx, cy, r)], size), INK)
    # A game pad: a body with two grips, a cross on the left and two buttons on the right, in the gradient.
    w, h = r * 1.32, r * 0.62
    body = round_rect(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2 - h * 0.08, h * 0.40)
    grips = [circle(cx - w * 0.30, cy + h * 0.30, h * 0.36), circle(cx + w * 0.30, cy + h * 0.30, h * 0.36)]
    pad = coverage([body] + grips, size)
    s = h * 0.13
    lx, rx, my = cx - w * 0.26, cx + w * 0.26, cy - h * 0.04
    cross = [
        [(lx - 3 * s, my - s), (lx + 3 * s, my - s), (lx + 3 * s, my + s), (lx - 3 * s, my + s)],
        [(lx - s, my - 3 * s), (lx + s, my - 3 * s), (lx + s, my + 3 * s), (lx - s, my + 3 * s)],
    ]
    buttons = [circle(rx - 1.9 * s, my + 0.9 * s, 1.35 * s, 24), circle(rx + 1.9 * s, my - 0.9 * s, 1.35 * s, 24)]
    c.paint(minus(pad, coverage(cross + buttons, size)), gradient)
    return c


VARIANTS = {"A": ("play", variant_play), "B": ("night", variant_night), "C": ("pad", variant_pad)}

# ---------- files ----------


def png(width, height, rgba):
    raw = b"".join(b"\x00" + rgba[y * width * 4:(y + 1) * width * 4] for y in range(height))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    head = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    """`images`: (size, png bytes), smallest first."""
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, data = b"", b""
    for size, blob in images:
        d = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", d, d, 0, 0, 1, 32, len(blob), offset + len(data))
        data += blob
    return head + entries + data


def unpng(blob):
    """An 8-bit RGBA or RGB, non-interlaced PNG's (width, height, rgba): enough for the launcher's icon."""
    assert blob[:8] == b"\x89PNG\r\n\x1a\n"
    at, idat, width, height, kind = 8, b"", 0, 0, 6
    while at < len(blob):
        n = struct.unpack(">I", blob[at:at + 4])[0]
        tag, body = blob[at + 4:at + 8], blob[at + 8:at + 8 + n]
        if tag == b"IHDR":
            width, height, depth, kind, _, _, lace = struct.unpack(">IIBBBBB", body)
            assert depth == 8 and kind in (2, 6) and lace == 0
        elif tag == b"IDAT":
            idat += body
        at += 12 + n
    bpp = 4 if kind == 6 else 3
    raw, stride = zlib.decompress(idat), width * bpp
    out, prev = bytearray(), bytearray(stride)
    for y in range(height):
        f, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b, c = prev[x], prev[x - bpp] if x >= bpp else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        prev = line
        if bpp == 4:
            out += line
        else:
            for x in range(width):
                out += line[x * 3:x * 3 + 3] + b"\xff"
    return width, height, bytes(out)


def ico_images(path):
    d = open(path, "rb").read()
    out = {}
    for i in range(struct.unpack_from("<H", d, 4)[0]):
        w, _, _, _, _, _, size, off = struct.unpack_from("<BBBBHHII", d, 6 + 16 * i)
        blob = d[off:off + size]
        if blob[:4] == b"\x89PNG":
            out[w or 256] = unpng(blob)
    return out


# ---------- comparison sheet ----------


def pixel_font():
    """The overlay's own 5 x 9 glyphs (crates/vicity-gpu/src/overlay/font.rs), for the sheet's labels."""
    text = open(os.path.join(ROOT, "crates", "vicity-gpu", "src", "overlay", "font.rs"), encoding="utf-8").read()
    rows = re.findall(r'^\s*"([.#/]{53})",', text, re.M)
    return {chr(0x20 + i): r.split("/") for i, r in enumerate(rows)}


class Sheet:
    def __init__(self, width, height, colour):
        self.w, self.h = width, height
        self.px = bytearray(bytes(colour) * (width * height))

    def rect(self, x, y, w, h, colour):
        for yy in range(max(0, y), min(self.h, y + h)):
            at = (yy * self.w + max(0, x)) * 3
            n = max(0, min(self.w, x + w) - max(0, x))
            self.px[at:at + 3 * n] = bytes(colour) * n

    def image(self, x, y, size, rgba, zoom=1):
        for yy in range(size * zoom):
            for xx in range(size * zoom):
                i = ((yy // zoom) * size + xx // zoom) * 4
                a = rgba[i + 3] / 255.0
                if a <= 0:
                    continue
                at = ((y + yy) * self.w + x + xx) * 3
                for k in range(3):
                    self.px[at + k] = round(rgba[i + k] * a + self.px[at + k] * (1 - a))

    def text(self, x, y, s, colour, font, scale=2):
        for ch in s:
            g = font.get(ch.upper() if ch.upper() in font and ch not in font else ch, font["?"])
            for gy, row in enumerate(g):
                for gx, bit in enumerate(row):
                    if bit == "#":
                        self.rect(x + gx * scale, y + gy * scale, scale, scale, colour)
            x += 6 * scale

    def png(self):
        rgba = bytearray()
        for i in range(0, len(self.px), 3):
            rgba += self.px[i:i + 3] + b"\xff"
        return png(self.w, self.h, bytes(rgba))


def sheet(path, drawn, chosen):
    font = pixel_font()
    launcher = ico_images(os.path.join(ROOT, "launcher", "src-tauri", "icons", "icon.ico"))
    shown = [16, 24, 32, 48, 256]
    rows = [("LAUNCHER (NOW)", {s: launcher[s][2] for s in shown})]
    for key, (name, _) in VARIANTS.items():
        label = f"{key} {name.upper()}" + (" (WIRED IN)" if key == chosen else "")
        rows.append((label, {s: drawn[key][s] for s in shown}))
    pad, label_w, row_h = 24, 330, 256 + 2 * 24
    panel_w = sum(shown) + pad * (len(shown) + 2) + 16 * 3 + pad
    width = label_w + 2 * panel_w + pad
    height = 70 + row_h * len(rows) + pad
    s = Sheet(width, height, (0x0E, 0x0C, 0x13))
    s.text(pad, 18, "VICITY-ENGINE.EXE ICON CANDIDATES  (16 24 32 48 256 PX, AND 16 PX ZOOMED X3)", (0xF5, 0xF3, 0xF8), font)
    s.text(label_w, 46, "LIGHT TASKBAR", (0xC4, 0xBE, 0xD0), font)
    s.text(label_w + panel_w, 46, "DARK TASKBAR", (0xC4, 0xBE, 0xD0), font)
    for r, (label, images) in enumerate(rows):
        y = 70 + r * row_h
        s.text(pad, y + row_h // 2 - 9, label, (0xFF, 0x9A, 0x3C) if "WIRED" in label else (0xF5, 0xF3, 0xF8), font)
        for p, bg in enumerate([(0xEE, 0xF1, 0xF6), (0x1C, 0x1C, 0x1C)]):
            x0 = label_w + p * panel_w
            s.rect(x0, y + 8, panel_w - pad, row_h - 16, bg)
            x = x0 + pad
            for size in shown:
                s.image(x, y + row_h // 2 - size // 2, size, images[size])
                x += size + pad
            s.image(x, y + row_h // 2 - 24, 16, images[16], zoom=3)
    open(path, "wb").write(s.png())


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--variant", default=CHOSEN, choices=sorted(VARIANTS))
    ap.add_argument("--out", default=OUT)
    ap.add_argument("--sheet", help="also write a comparison sheet (PNG) of every variant beside the launcher's icon")
    args = ap.parse_args()
    keys = sorted(VARIANTS) if args.sheet else [args.variant]
    drawn = {}
    for key in keys:
        draw = VARIANTS[key][1]
        drawn[key] = {size: draw(size).rgba() for size in SIZES}
    images = [(size, png(size, size, drawn[args.variant][size])) for size in SIZES]
    open(args.out, "wb").write(ico(images))
    print(f"{args.out}: variant {args.variant} ({VARIANTS[args.variant][0]}), {len(images)} sizes")
    if args.sheet:
        sheet(args.sheet, drawn, args.variant)
        print(f"{args.sheet}: comparison sheet")


if __name__ == "__main__":
    sys.exit(main())
