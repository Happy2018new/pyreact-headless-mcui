# -*- coding: utf-8 -*-
"""Pure-stdlib Python 2.7 / 3.x deterministic PNG generator for atomic_suite.

Generates high-contrast synthetic RGBA PNG textures under
``tests/fixtures/atomic_suite/textures/atomic/`` with zero third-party
dependencies so the Atomic Conformance Suite and Fuzzer never depend on
external art assets for synthetic rendering checks.
"""

import json
import os
import struct
import zlib


def _png_chunk(chunk_type, data):
    raw = chunk_type + data
    crc = zlib.crc32(raw) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + raw + struct.pack(">I", crc)


def encode_rgba_png(width, height, pixel_fn):
    """Encode a ``width x height`` RGBA PNG from ``pixel_fn(x, y) -> (r, g, b, a)``."""
    rows = []
    for y in range(height):
        row = bytearray(1 + width * 4)
        row[0] = 0  # Filter type 0 (None)
        offset = 1
        for x in range(width):
            r, g, b, a = pixel_fn(x, y)
            row[offset] = r & 0xFF
            row[offset + 1] = g & 0xFF
            row[offset + 2] = b & 0xFF
            row[offset + 3] = a & 0xFF
            offset += 4
        rows.append(bytes(row))
    raw_scanlines = b"".join(rows)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    compressed = zlib.compress(raw_scanlines, 9)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )


def write_png(out_path, width, height, pixel_fn):
    data = encode_rgba_png(width, height, pixel_fn)
    with open(out_path, "wb") as fp:
        fp.write(data)
    return len(data)


def _tex_solid_white(x, y):
    return (255, 255, 255, 255)


def _tex_pixel_grid_8x8(x, y):
    if x < 2 and y < 2:
        return (240, 40, 40, 255)   # Red TL
    if x >= 6 and y < 2:
        return (40, 220, 60, 255)   # Green TR
    if x < 2 and y >= 6:
        return (40, 110, 245, 255)  # Blue BL
    if x >= 6 and y >= 6:
        return (245, 215, 35, 255)  # Yellow BR
    if x == y:
        return (255, 50, 235, 255)  # Magenta diagonal
    if x + y == 7:
        return (40, 235, 245, 255)  # Cyan anti-diagonal
    if (x + y) % 2 == 0:
        return (235, 235, 240, 255)
    return (45, 50, 62, 255)


def _tex_color_bars_16x16(x, y):
    if y < 8:
        palette = (
            (255, 0, 0, 255),
            (0, 255, 0, 255),
            (0, 0, 255, 255),
            (255, 255, 0, 255),
            (0, 255, 255, 255),
            (255, 0, 255, 255),
            (255, 255, 255, 255),
            (0, 0, 0, 255),
        )
        return palette[x // 2]
    if y < 12:
        g = int(round((x * 255.0) / 15.0))
        return (g, g, g, 255)
    alphas = (255, 192, 128, 64)
    return (245, 120, 30, alphas[y - 12])


def _nineslice_pattern(x, y, w, h, left, top, right, bottom):
    in_l = x < left
    in_r = x >= (w - right)
    in_t = y < top
    in_b = y >= (h - bottom)
    if in_t and in_l:
        return (230, 50, 50, 255)     # TL Red
    if in_t and in_r:
        return (50, 210, 70, 255)     # TR Green
    if in_b and in_l:
        return (55, 120, 240, 255)    # BL Blue
    if in_b and in_r:
        return (240, 210, 40, 255)    # BR Yellow
    if in_t:
        return (40, 210, 220, 255)    # Top Cyan
    if in_b:
        return (220, 60, 200, 255)    # Bottom Magenta
    if in_l:
        return (240, 140, 40, 255)    # Left Orange
    if in_r:
        return (150, 80, 230, 255)    # Right Purple
    # Center 1px inner white outline + 2x2 slate checker
    if x == left or x == (w - right - 1) or y == top or y == (h - bottom - 1):
        return (245, 245, 250, 255)
    if ((x // 2) + (y // 2)) % 2 == 0:
        return (190, 196, 208, 255)
    return (145, 152, 166, 255)


def _tex_nineslice_frame_24x24(x, y):
    return _nineslice_pattern(x, y, 24, 24, 6, 6, 6, 6)


def _tex_nineslice_asymmetric_32x24(x, y):
    return _nineslice_pattern(x, y, 32, 24, 4, 3, 8, 5)


def _tex_nineslice_base16_32x32(x, y):
    # 8px texture borders match nineslice_size=[4,4,4,4] with base_size=[16,16] (scale=2.0)
    return _nineslice_pattern(x, y, 32, 32, 8, 8, 8, 8)


def _tex_wide_banner_32x8(x, y):
    if x < 4:
        return (235, 55, 55, 255)
    if x >= 28:
        return (55, 115, 235, 255)
    if x in (15, 16) and y in (3, 4):
        return (255, 255, 255, 255)
    if y == 0 or y == 7:
        return (240, 220, 80, 255) if (x % 4 == 0) else (60, 68, 84, 255)
    t = float(x - 4) / 23.0
    r = int(round(40 + 180 * t))
    g = int(round(200 - 100 * t))
    b = int(round(90 + 140 * (1.0 - t)))
    return (r, g, b, 255)


def _tex_tall_pillar_8x32(x, y):
    if y < 4:
        return (50, 215, 75, 255)
    if y >= 28:
        return (240, 205, 45, 255)
    if x in (3, 4) and y in (15, 16):
        return (255, 255, 255, 255)
    if x == 0 or x == 7:
        return (240, 120, 235, 255) if (y % 4 == 0) else (60, 68, 84, 255)
    t = float(y - 4) / 23.0
    r = int(round(60 + 170 * (1.0 - t)))
    g = int(round(80 + 140 * t))
    b = int(round(220 - 110 * t))
    return (r, g, b, 255)


def _tex_clip_ruler_32x32(x, y):
    if x == 0 or x == 31 or y == 0 or y == 31:
        return (245, 245, 250, 255)
    if (x % 4 == 0 and y < 4) or (y % 4 == 0 and x < 4):
        return (25, 25, 30, 255)
    if x == 15 or x == 16 or y == 15 or y == 16:
        return (35, 38, 46, 255)
    if x < 16 and y < 16:
        return (235, 95, 85, 255)    # TL Coral
    if x >= 16 and y < 16:
        return (75, 215, 130, 255)   # TR Mint
    if x < 16 and y >= 16:
        return (80, 155, 240, 255)   # BL Sky
    return (240, 200, 65, 255)       # BR Gold


def _tex_tile_pattern_16x16(x, y):
    if x == 0 or y == 0 or x == 15 or y == 15:
        return (215, 225, 240, 255)
    if 2 <= x <= 4 and 2 <= y <= 4:
        return (235, 65, 65, 255)
    if (4 <= x <= 12 and 10 <= y <= 12) or (10 <= x <= 12 and 4 <= y <= 12):
        return (245, 245, 250, 255)
    return (52, 82, 128, 255)


def _tex_flipbook_4frames_64x16(x, y):
    frame = x // 16
    lx = x % 16
    if lx == 0 or lx == 15 or y == 0 or y == 15:
        return (20, 22, 26, 255)
    # 1..4 distinct 3x3 white dots in the center row
    dot_positions = (
        ((6, 6),),
        ((4, 6), (9, 6)),
        ((3, 6), (7, 6), (11, 6)),
        ((4, 4), (9, 4), (4, 9), (9, 9)),
    )
    for dx, dy in dot_positions[frame]:
        if dx <= lx < dx + 3 and dy <= y < dy + 3:
            return (255, 255, 255, 255)
    bg = (
        (220, 55, 55, 255),
        (55, 195, 80, 255),
        (55, 115, 230, 255),
        (230, 195, 40, 255),
    )
    return bg[frame]


def _tex_rotate_arrow_16x16(x, y):
    if x == 0 or y == 0 or x == 15 or y == 15:
        return (0, 0, 0, 0)  # Transparent 1px outer margin
    if x <= 3 and y <= 3:
        return (55, 225, 95, 255)    # Green TL corner marker
    if x >= 12 and y >= 12:
        return (55, 220, 240, 255)   # Cyan BR corner marker
    # Upward pointing bright red arrow
    if (7 <= x <= 8 and 3 <= y <= 13) or (y == 3 and 6 <= x <= 9) or (y == 4 and 5 <= x <= 10) or (y == 5 and 4 <= x <= 11):
        return (245, 55, 55, 255)
    return (54, 60, 74, 255)


TEXTURES = (
    ("solid_white.png", 4, 4, _tex_solid_white),
    ("pixel_grid_8x8.png", 8, 8, _tex_pixel_grid_8x8),
    ("color_bars_16x16.png", 16, 16, _tex_color_bars_16x16),
    ("nineslice_frame_24x24.png", 24, 24, _tex_nineslice_frame_24x24),
    ("nineslice_asymmetric_32x24.png", 32, 24, _tex_nineslice_asymmetric_32x24),
    ("nineslice_base16_32x32.png", 32, 32, _tex_nineslice_base16_32x32),
    ("wide_banner_32x8.png", 32, 8, _tex_wide_banner_32x8),
    ("tall_pillar_8x32.png", 8, 32, _tex_tall_pillar_8x32),
    ("clip_ruler_32x32.png", 32, 32, _tex_clip_ruler_32x32),
    ("tile_pattern_16x16.png", 16, 16, _tex_tile_pattern_16x16),
    ("flipbook_4frames_64x16.png", 64, 16, _tex_flipbook_4frames_64x16),
    ("rotate_arrow_16x16.png", 16, 16, _tex_rotate_arrow_16x16),
)


def generate_all(out_dir=None):
    if out_dir is None:
        here = os.path.dirname(os.path.abspath(__file__))
        out_dir = os.path.join(here, "textures", "atomic")
    if not os.path.isdir(out_dir):
        os.makedirs(out_dir)

    written = []
    for name, w, h, fn in TEXTURES:
        path = os.path.join(out_dir, name)
        nbytes = write_png(path, w, h, fn)
        written.append((name, w, h, nbytes))

    # Sidecar .json for nineslice_base16_32x32 testing base_size UV scaling
    sidecar_path = os.path.join(out_dir, "nineslice_base16_32x32.json")
    sidecar = {
        "nineslice_size": [4, 4, 4, 4],
        "base_size": [16, 16],
    }
    with open(sidecar_path, "wb") as fp:
        raw = (json.dumps(sidecar, indent=2, sort_keys=True) + "\n").encode("utf-8")
        fp.write(raw)

    return written


if __name__ == "__main__":
    results = generate_all()
    for name, w, h, nbytes in results:
        print("generated %-32s %2dx%-2d (%d bytes)" % (name, w, h, nbytes))
    print("generated nineslice_base16_32x32.json sidecar")
