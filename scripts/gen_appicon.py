"""Draw Ayn's app icon (a white "a" on a rounded #1F06AC square) with no
dependencies, and write it to crates/ayn-desktop/assets/appicon/:

    icon.png   1024 px, transparent corners (Linux, and the source for the rest)
    icon.ico   16-256 px (Windows executable icon)
    Ayn.icns   macOS app bundle icon (only when `iconutil` exists, i.e. on a Mac)

    python3 scripts/gen_appicon.py

The shapes match assets/appicon/icon.svg, which is the readable source.
"""
import math
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/ayn-desktop/assets/appicon"
BLUE = (0x1F, 0x06, 0xAC)
WHITE = (255, 255, 255)

# Everything is drawn on a 1024 grid and scaled to the size asked for.
HALF, CORNER = 412, 184          # rounded square around (512, 512)
RING_C, RING_R, STROKE = (470, 540), 168, 96
STEM_X, STEM_Y0, STEM_Y1 = 686, 352, 728


def in_square(x, y):
    dx, dy = abs(x - 512) - (HALF - CORNER), abs(y - 512) - (HALF - CORNER)
    return math.hypot(max(dx, 0), max(dy, 0)) + min(max(dx, dy), 0) <= CORNER


def in_mark(x, y):
    ring = abs(math.hypot(x - RING_C[0], y - RING_C[1]) - RING_R) <= STROKE / 2
    cy = min(max(y, STEM_Y0), STEM_Y1)
    stem = math.hypot(x - STEM_X, y - cy) <= STROKE / 2
    return ring or stem


def render(size, samples=3):
    """RGBA bytes of the icon at `size` px, anti-aliased by supersampling."""
    scale = 1024 / size
    rows = bytearray()
    for py in range(size):
        rows.append(0)  # PNG filter: none
        for px in range(size):
            cover = white = 0
            for sy in range(samples):
                for sx in range(samples):
                    x = (px + (sx + .5) / samples) * scale
                    y = (py + (sy + .5) / samples) * scale
                    if in_square(x, y):
                        cover += 1
                        if in_mark(x, y):
                            white += 1
            n = samples * samples
            if cover == 0:
                rows += bytes((0, 0, 0, 0))
                continue
            w = white / cover
            rgb = [round(BLUE[i] + (WHITE[i] - BLUE[i]) * w) for i in range(3)]
            rows += bytes(rgb + [round(255 * cover / n)])
    return png(size, bytes(rows))


def png(size, raw):
    def chunk(tag, data):
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico(images):
    """ICO file holding PNG images, as (size, png bytes)."""
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, data = b"", b""
    for size, blob in images:
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(blob), offset + len(data))
        data += blob
    return head + entries + data


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    cache = {}

    def at(size):
        if size not in cache:
            cache[size] = render(size)
        return cache[size]

    (OUT / "icon.png").write_bytes(at(1024))
    (OUT / "icon.ico").write_bytes(ico([(s, at(s)) for s in (16, 32, 48, 64, 128, 256)]))
    print("wrote icon.png, icon.ico")

    try:
        with tempfile.TemporaryDirectory() as tmp:
            iconset = Path(tmp) / "Ayn.iconset"
            iconset.mkdir()
            for base in (16, 32, 128, 256, 512):
                (iconset / f"icon_{base}x{base}.png").write_bytes(at(base))
                (iconset / f"icon_{base}x{base}@2x.png").write_bytes(at(base * 2))
            subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(OUT / "Ayn.icns")], check=True)
        print("wrote Ayn.icns")
    except FileNotFoundError:
        print("iconutil not found: keeping the committed Ayn.icns", file=sys.stderr)


if __name__ == "__main__":
    main()
