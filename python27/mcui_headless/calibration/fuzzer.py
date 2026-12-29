# -*- coding: utf-8 -*-
"""Deterministic seeded 2D JsonUI tree fuzzer (Python 2.7.13 & Python 3.x).

Uses an explicit pure-Python SplitMix64 / XorShift64* PRNG so that
``generate_fuzz_screen(seed)`` produces the **exact byte-for-byte identical**
Bedrock / NetEase 3.11 JsonUI document under BOTH Python 2.7 and Python 3!

Every generated screen:
- Uses namespace ``fuzz_seed_<N>`` and screen definition ``fuzz_seed_<N>.screen``
- Paints an opaque dark backdrop (``textures/atomic/solid_white``) and fits
  all generated subtrees cleanly inside the ``416 x 232`` stage at ``[4, 4]``
- Combines ``panel``, ``stack_panel``, ``grid``, ``image`` (nearest/bilinear,
  grayscale, native 9-slice, NetEase ``is_new_nine_slice`` with
  ``nine_slice_buttom``, clip_direction/clip_ratio/clip_pixelperfect,
  fill/keep_ratio, tiled/tiled_scale, rotate_angle/rotate_pivot, tint+alpha),
  ``label`` (ASCII+CJK+§ codes+shadow+alignment+word-wrap+fonts), and nested
  ``clips_children`` within 100% valid Bedrock / NetEase 3.11 JsonUI schema.
"""

import argparse
import hashlib
import json
import os
import shutil
import sys

MASK64 = (1 << 64) - 1

ANCHORS = (
    "top_left", "top_middle", "top_right",
    "left_middle", "center", "right_middle",
    "bottom_left", "bottom_middle", "bottom_right",
)

CLIP_DIRECTIONS = ("left", "right", "up", "down", "center")

FONT_TYPES = ("default", "unicode", "smooth", "MinecraftSeven")

FONT_SIZES = ("small", "normal", "large")

TEXT_ALIGNMENTS = ("left", "center", "right")

ATOMIC_TEXTURES = (
    "textures/atomic/pixel_grid_8x8",
    "textures/atomic/color_bars_16x16",
    "textures/atomic/nineslice_frame_24x24",
    "textures/atomic/nineslice_asymmetric_32x24",
    "textures/atomic/wide_banner_32x8",
    "textures/atomic/tall_pillar_8x32",
    "textures/atomic/clip_ruler_32x32",
    "textures/atomic/tile_pattern_16x16",
    "textures/atomic/rotate_arrow_16x16",
    "textures/ui/button_borderless_light",
)

SAMPLE_TEXTS = (
    u"Hello MCUI 3.11",
    u"\u00A7eGold \u00A7lBold\u00A7r & \u00A7bCyan",
    u"\u4f60\u597d\u4e16\u754c \u6d4b\u8bd5 2026",
    u"\u00A7gNetEase\u00A7r \u00A7vResin\u00A7r \u00A77Gray",
    u"Wrap check: long sentence with multiple words and \u4e2d\u6587\u6df7\u6392!",
    u"\u00A7oItalic Text\u00A7r\nLine Two",
    u"9-Slice & Clip\n\u5e03\u5c40\u5bf9\u9f50",
    u"FPS 60.0 | Scale 4x",
)

ROTATE_ANGLES = (0.0, 15.0, 30.0, 45.0, 90.0, 180.0, -30.0, -45.0)


class DeterministicRng(object):
    """Cross-version SplitMix64 + XorShift64* PRNG identical on Py2.7 and Py3."""

    def __init__(self, seed):
        z = (int(seed) + 0x9E3779B97F4A7C15) & MASK64
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        self._state = (z ^ (z >> 31)) & MASK64
        if self._state == 0:
            self._state = 0x2545F4914F6CDD1D

    def next_u64(self):
        x = self._state
        x = (x ^ (x >> 12)) & MASK64
        x = (x ^ ((x << 25) & MASK64)) & MASK64
        x = (x ^ (x >> 27)) & MASK64
        self._state = x
        return (x * 0x2545F4914F6CDD1D) & MASK64

    def rand_float(self):
        # 53 bits of deterministic IEEE-754 precision
        return float(self.next_u64() >> 11) / float(1 << 53)

    def randint(self, lo, hi):
        """Inclusive integer in [lo, hi]."""
        span = int(hi) - int(lo) + 1
        return int(lo) + int(self.next_u64() % span)

    def choice(self, seq):
        return seq[int(self.next_u64() % len(seq))]

    def chance(self, prob):
        return self.rand_float() < prob

    def rand_color(self):
        return [
            float(self.randint(200, 980)) / 1000.0,
            float(self.randint(200, 980)) / 1000.0,
            float(self.randint(200, 980)) / 1000.0,
        ]

    def rand_fixed(self, lo_int, hi_int, scale):
        return float(self.randint(lo_int, hi_int)) / float(scale)


class _FuzzBuilder(object):
    def __init__(self, seed, max_depth=3, max_children=4):
        self.seed = int(seed)
        self.ns = "fuzz_seed_%d" % self.seed
        self.rng = DeterministicRng(self.seed)
        self.max_depth = int(max_depth)
        self.max_children = int(max_children)
        self.counter = 0
        self.extra_defs = []

    def _next_id(self, prefix):
        self.counter += 1
        return "%s_%03d" % (prefix, self.counter)

    def _make_image(self, in_stack=False, stack_orient="vertical"):
        rng = self.rng
        name = self._next_id("img")
        tex = rng.choice(ATOMIC_TEXTURES)
        ctrl = {
            "type": "image",
            "texture": tex,
            "layer": rng.randint(1, 6),
        }

        if not in_stack:
            ctrl["anchor_from"] = rng.choice(ANCHORS)
            ctrl["anchor_to"] = rng.choice(ANCHORS)
            ctrl["offset"] = [
                float(rng.randint(-8, 24) * 10 + (3 if rng.chance(0.2) else 0)) / 10.0,
                float(rng.randint(-8, 18) * 10 + (7 if rng.chance(0.2) else 0)) / 10.0,
            ]
            w_spec = rng.choice([
                rng.randint(24, 96),
                "%d%%" % rng.randint(25, 85),
                "100% - 8px",
            ])
            h_spec = rng.choice([
                rng.randint(20, 68),
                "%d%%" % rng.randint(25, 85),
                "100% - 8px",
            ])
            ctrl["size"] = [w_spec, h_spec]
        else:
            if stack_orient == "horizontal":
                ctrl["size"] = [rng.choice([rng.randint(24, 60), "fill"]), rng.randint(22, 46)]
            else:
                ctrl["size"] = [rng.randint(48, 120), rng.choice([rng.randint(18, 38), "fill"])]

        # Color tint & alpha
        if rng.chance(0.45):
            ctrl["color"] = rng.rand_color()
        if rng.chance(0.35):
            ctrl["alpha"] = rng.rand_fixed(45, 100, 100)

        # Filtering & grayscale
        ctrl["bilinear"] = rng.chance(0.35)
        if rng.chance(0.25):
            ctrl["grayscale"] = True

        # Pick ONE mutually-meaningful sprite mode so features don't cancel awkwardly
        mode = rng.randint(0, 7)
        if mode == 0:
            # Native Bedrock scalar or 4-side 9-slice
            ctrl["texture"] = rng.choice([
                "textures/atomic/nineslice_frame_24x24",
                "textures/atomic/nineslice_asymmetric_32x24",
            ])
            ctrl["nineslice_size"] = 6 if rng.chance(0.5) else [4, 3, 8, 5]
        elif mode == 1:
            # NetEase oldNineSlice with nine_slice_buttom typo
            ctrl["texture"] = "textures/atomic/nineslice_asymmetric_32x24"
            ctrl["is_new_nine_slice"] = True
            ctrl["nine_slice_left"] = 4
            ctrl["nine_slice_top"] = 3
            ctrl["nine_slice_right"] = 8
            ctrl["nine_slice_buttom"] = 5
        elif mode == 2:
            # Clipped sprite
            ctrl["texture"] = "textures/atomic/clip_ruler_32x32"
            ctrl["clip_direction"] = rng.choice(CLIP_DIRECTIONS)
            ctrl["clip_ratio"] = rng.rand_fixed(15, 80, 100)
            ctrl["clip_pixelperfect"] = rng.chance(0.5)
            ctrl["keep_ratio"] = False
        elif mode == 3:
            # Aspect fill
            ctrl["texture"] = rng.choice([
                "textures/atomic/wide_banner_32x8",
                "textures/atomic/tall_pillar_8x32",
            ])
            ctrl["fill"] = True
            ctrl["keep_ratio"] = False
        elif mode == 4:
            # Keep ratio
            ctrl["texture"] = rng.choice([
                "textures/atomic/wide_banner_32x8",
                "textures/atomic/tall_pillar_8x32",
            ])
            ctrl["keep_ratio"] = True
            ctrl["fill"] = False
        elif mode == 5:
            # Tiled
            ctrl["texture"] = "textures/atomic/tile_pattern_16x16"
            ctrl["tiled"] = rng.choice([True, "x", "y"])
            if rng.chance(0.5):
                ctrl["tiled_scale"] = rng.choice([[2.0, 0.5], [0.5, 2.0], [1.5, 1.5]])
        elif mode == 6:
            # Rotated
            ctrl["texture"] = "textures/atomic/rotate_arrow_16x16"
            ctrl["rotate_angle"] = rng.choice(ROTATE_ANGLES)
            ctrl["rotate_pivot"] = rng.choice([[0.5, 0.5], [0.0, 0.0], [1.0, 0.5]])
            ctrl["keep_ratio"] = False
        else:
            # Plain stretched or sidecar
            ctrl["keep_ratio"] = False

        return {name: ctrl}

    def _make_label(self, in_stack=False):
        rng = self.rng
        name = self._next_id("lbl")
        ctrl = {
            "type": "label",
            "text": rng.choice(SAMPLE_TEXTS),
            "font_type": rng.choice(FONT_TYPES),
            "font_size": rng.choice(FONT_SIZES),
            "text_alignment": rng.choice(TEXT_ALIGNMENTS),
            "shadow": rng.chance(0.45),
            "color": rng.rand_color(),
            "localize": False,
            "layer": rng.randint(2, 8),
        }
        if rng.chance(0.35):
            ctrl["font_scale_factor"] = rng.rand_fixed(75, 125, 100)
        if rng.chance(0.30):
            ctrl["line_padding"] = float(rng.choice([0, 2, 4]))

        if not in_stack:
            ctrl["anchor_from"] = rng.choice(ANCHORS)
            ctrl["anchor_to"] = rng.choice(ANCHORS)
            ctrl["offset"] = [rng.randint(0, 14), rng.randint(0, 14)]
            ctrl["size"] = rng.choice([
                ["default", "default"],
                [rng.randint(60, 130), "default"],
                [rng.randint(70, 120), rng.randint(18, 42)],
            ])
        else:
            ctrl["size"] = [rng.randint(60, 110), "default"]

        return {name: ctrl}

    def _make_grid(self):
        rng = self.rng
        name = self._next_id("grid")
        tmpl_name = self._next_id("grid_cell")
        cols = rng.randint(2, 3)
        rows = rng.randint(2, 2)
        cell_color = rng.rand_color()
        border_color = rng.rand_color()

        self.extra_defs.append((tmpl_name, {
            "type": "panel",
            "controls": [
                {
                    "b": {
                        "type": "image",
                        "texture": "textures/atomic/solid_white",
                        "size": ["100% - 2px", "100% - 2px"],
                        "anchor_from": "center",
                        "anchor_to": "center",
                        "color": border_color,
                        "layer": 1,
                    }
                },
                {
                    "f": {
                        "type": "image",
                        "texture": "textures/atomic/solid_white",
                        "size": ["100% - 4px", "100% - 4px"],
                        "anchor_from": "center",
                        "anchor_to": "center",
                        "color": cell_color,
                        "layer": 2,
                    }
                },
            ],
        }))

        return {
            name: {
                "type": "grid",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [rng.randint(4, 14), rng.randint(4, 14)],
                "size": [rng.randint(84, 140), rng.randint(48, 72)],
                "grid_dimensions": [cols, rows],
                "grid_item_template": self.ns + "." + tmpl_name,
                "layer": rng.randint(2, 5),
            }
        }

    def _make_container(self, depth, box_size, box_offset, in_stack=False):
        rng = self.rng
        kind = rng.choice(("panel", "stack_panel")) if depth < self.max_depth else "panel"
        name = self._next_id("sp" if kind == "stack_panel" else "pnl")

        bg_col = [rng.rand_fixed(120, 260, 1000) for _ in range(3)]
        border_col = rng.rand_color()

        ctrl = {
            "type": kind,
            "layer": rng.randint(1, 5),
            "size": box_size,
        }
        if not in_stack:
            ctrl["anchor_from"] = "top_left"
            ctrl["anchor_to"] = "top_left"
            ctrl["offset"] = box_offset

        if kind == "stack_panel":
            orient = rng.choice(("horizontal", "vertical"))
            ctrl["orientation"] = orient
            if rng.chance(0.4):
                ctrl["use_child_anchors"] = True
        else:
            orient = "vertical"
            if rng.chance(0.45):
                ctrl["clips_children"] = True
                ctrl["enable_scissor_test"] = True
                if rng.chance(0.4):
                    ctrl["clip_offset"] = [rng.randint(0, 6), rng.randint(0, 6)]
            if rng.chance(0.25):
                ctrl["alpha"] = rng.rand_fixed(65, 100, 100)
                ctrl["propagate_alpha"] = rng.chance(0.5)

        children = []
        if kind == "panel":
            # Visual frame so container bounds are always inspectable
            children.append({
                self._next_id("frm"): {
                    "type": "image",
                    "texture": "textures/atomic/solid_white",
                    "size": ["100%", "100%"],
                    "color": border_col,
                    "layer": 0,
                }
            })
            children.append({
                self._next_id("bg"): {
                    "type": "image",
                    "texture": "textures/atomic/solid_white",
                    "anchor_from": "center",
                    "anchor_to": "center",
                    "size": ["100% - 2px", "100% - 2px"],
                    "color": bg_col,
                    "layer": 1,
                }
            })

        n_children = rng.randint(2, self.max_children)
        for _ in range(n_children):
            roll = rng.rand_float()
            if depth + 1 < self.max_depth and roll < 0.22:
                sub_sz = [rng.randint(60, 120), rng.randint(44, 80)]
                sub_off = [rng.randint(4, 24), rng.randint(4, 20)]
                children.append(
                    self._make_container(depth + 1, sub_sz, sub_off, in_stack=(kind == "stack_panel"))
                )
            elif kind == "panel" and depth <= 1 and roll < 0.32:
                children.append(self._make_grid())
            elif roll < 0.72:
                img_entry = self._make_image(in_stack=(kind == "stack_panel"), stack_orient=orient)
                # Occasional allow_clipping: false escape child when inside clipped panel
                if kind == "panel" and ctrl.get("clips_children") and rng.chance(0.25):
                    for v in img_entry.values():
                        v["allow_clipping"] = False
                children.append(img_entry)
            else:
                children.append(self._make_label(in_stack=(kind == "stack_panel")))

        # Occasional hidden child inside stack_panel to stress invisible skipping
        if kind == "stack_panel" and rng.chance(0.35):
            children.append({
                self._next_id("hidden"): {
                    "type": "image",
                    "texture": "textures/atomic/solid_white",
                    "size": [40, 20],
                    "color": [1.0, 0.0, 1.0],
                    "visible": False,
                    "layer": 2,
                }
            })

        ctrl["controls"] = children
        return {name: ctrl}

    def build(self):
        # Partition the 416x232 stage into 4 clean quadrants so generated trees
        # cover the full viewport cleanly without degenerate off-screen spills.
        quadrants = (
            ([198, 102], [4, 16]),
            ([198, 102], [210, 16]),
            ([198, 102], [4, 124]),
            ([198, 102], [210, 124]),
        )
        stage_controls = [
            {
                "fuzz_header": {
                    "type": "label",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 2],
                    "font_type": "default",
                    "font_size": "normal",
                    "font_scale_factor": 0.75,
                    "color": [0.90, 0.92, 0.96],
                    "text": "Fuzz Seed #%d (2D JsonUI Differential Test)" % self.seed,
                    "localize": False,
                    "layer": 10,
                }
            }
        ]
        for sz, off in quadrants:
            stage_controls.append(self._make_container(0, sz, off, in_stack=False))

        doc = {
            "namespace": self.ns,
            "screen": {
                "type": "screen",
                "is_showing_menu": True,
                "render_only_when_topmost": True,
                "force_render_below": False,
                "controls": [
                    {
                        "backdrop": {
                            "type": "image",
                            "texture": "textures/atomic/solid_white",
                            "keep_ratio": False,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "size": ["100%", "100%"],
                            "color": [0.094, 0.102, 0.118],
                            "layer": 0,
                        }
                    },
                    {
                        "stage": {
                            "type": "panel",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [4, 4],
                            "size": [416, 232],
                            "layer": 2,
                            "controls": stage_controls,
                        }
                    },
                ],
            },
        }
        for k, v in self.extra_defs:
            doc[k] = v
        return doc


def generate_fuzz_screen(seed, max_depth=3, max_children=4):
    """Return a deterministic valid Bedrock/NetEase 3.11 JsonUI dict for ``seed``."""
    return _FuzzBuilder(seed, max_depth=max_depth, max_children=max_children).build()


def serialize_fuzz_json(doc):
    """Serialize a fuzz JsonUI dict to canonical UTF-8 JSON bytes."""
    text = json.dumps(
        doc,
        indent=2,
        ensure_ascii=False,
        sort_keys=True,
        separators=(",", ": "),
    ) + "\n"
    if sys.version_info[0] < 3:
        return text.encode("utf-8") if isinstance(text, unicode) else text
    return text.encode("utf-8")


def fuzz_digest(seed, max_depth=3, max_children=4):
    """Return SHA-256 hex digest of canonical serialized fuzz JsonUI for ``seed``."""
    raw = serialize_fuzz_json(generate_fuzz_screen(seed, max_depth=max_depth, max_children=max_children))
    return hashlib.sha256(raw).hexdigest()


def write_fuzz_pack(seeds, out_pack_dir, atomic_textures_dir=None,
                    max_depth=3, max_children=4):
    """Write a complete self-contained Bedrock resource pack for ``seeds``.

    Returns dict ``{"pack_dir", "screen_defs", "ui_files", "digests"}``.
    """
    ui_dir = os.path.join(out_pack_dir, "ui")
    if not os.path.isdir(ui_dir):
        os.makedirs(ui_dir)

    manifest = {
        "format_version": 2,
        "header": {
            "name": "MCUI Headless Fuzz Resource Pack",
            "description": "Deterministic seeded 2D JsonUI fuzzing screens",
            "uuid": "f0220001-3110-4f02-9001-000000000001",
            "version": [1, 0, 0],
            "min_engine_version": [1, 18, 0],
        },
        "modules": [
            {
                "type": "resources",
                "uuid": "f0220001-3110-4f02-9001-000000000002",
                "version": [1, 0, 0],
            }
        ],
    }
    with open(os.path.join(out_pack_dir, "manifest.json"), "wb") as fp:
        fp.write(serialize_fuzz_json(manifest))

    ui_defs = []
    screen_defs = []
    digests = {}
    for seed in seeds:
        s = int(seed)
        doc = generate_fuzz_screen(s, max_depth=max_depth, max_children=max_children)
        raw = serialize_fuzz_json(doc)
        rel_ui = "ui/fuzz_seed_%d.json" % s
        with open(os.path.join(out_pack_dir, rel_ui), "wb") as fp:
            fp.write(raw)
        ui_defs.append(rel_ui)
        screen_defs.append("fuzz_seed_%d.screen" % s)
        digests[s] = hashlib.sha256(raw).hexdigest()

    with open(os.path.join(ui_dir, "_ui_defs.json"), "wb") as fp:
        fp.write(serialize_fuzz_json({"ui_defs": ui_defs}))

    if atomic_textures_dir and os.path.isdir(atomic_textures_dir):
        dst_tex = os.path.join(out_pack_dir, "textures", "atomic")
        if not os.path.isdir(dst_tex):
            os.makedirs(dst_tex)
        for fname in os.listdir(atomic_textures_dir):
            src_f = os.path.join(atomic_textures_dir, fname)
            if os.path.isfile(src_f):
                shutil.copy2(src_f, os.path.join(dst_tex, fname))

    return {
        "pack_dir": out_pack_dir,
        "screen_defs": screen_defs,
        "ui_files": ui_defs,
        "digests": digests,
    }


def _parse_seeds(raw_seeds, seed_range):
    seeds = []
    if raw_seeds:
        for tok in raw_seeds.split(","):
            tok = tok.strip()
            if tok:
                seeds.append(int(tok))
    if seed_range:
        parts = seed_range.split(":")
        if len(parts) != 2:
            raise ValueError("Expected --range START:END (inclusive), got %r" % (seed_range,))
        lo, hi = int(parts[0]), int(parts[1])
        for s in range(lo, hi + 1):
            if s not in seeds:
                seeds.append(s)
    return seeds or [1]


def main(argv=None):
    parser = argparse.ArgumentParser(description="Seeded 2D JsonUI tree fuzzer")
    parser.add_argument("--seeds", default="", help="Comma-separated seed integers (e.g. 1,2,3)")
    parser.add_argument("--range", dest="seed_range", default="", help="Inclusive seed range START:END (e.g. 1:5)")
    parser.add_argument("--out-dir", default="", help="Output resource pack directory")
    parser.add_argument("--max-depth", type=int, default=3)
    parser.add_argument("--max-children", type=int, default=4)
    parser.add_argument("--print-digest", action="store_true", help="Print SHA-256 digests per seed")
    args = parser.parse_args(argv)

    seeds = _parse_seeds(args.seeds, args.seed_range)
    if args.out_dir:
        here = os.path.dirname(os.path.abspath(__file__))
        repo = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(here))))
        atomic_tex = os.path.join(repo, "tests", "fixtures", "atomic_suite", "textures", "atomic")
        res = write_fuzz_pack(
            seeds,
            args.out_dir,
            atomic_textures_dir=atomic_tex if os.path.isdir(atomic_tex) else None,
            max_depth=args.max_depth,
            max_children=args.max_children,
        )
        print("Wrote %d fuzz screen(s) into %s" % (len(seeds), res["pack_dir"]))
        if args.print_digest:
            for s in seeds:
                print("  seed=%d sha256=%s" % (s, res["digests"][s]))
    else:
        for s in seeds:
            if args.print_digest:
                print("seed=%d sha256=%s" % (s, fuzz_digest(s, args.max_depth, args.max_children)))
            else:
                raw = serialize_fuzz_json(generate_fuzz_screen(s, args.max_depth, args.max_children))
                sys.stdout.write(raw.decode("utf-8") if sys.version_info[0] >= 3 else raw)
    return 0


if __name__ == "__main__":
    sys.exit(main())
