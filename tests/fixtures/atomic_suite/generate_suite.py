# -*- coding: utf-8 -*-
"""Deterministic generator for the 40-screen Atomic Conformance Suite.

Writes:
  - ``tests/fixtures/atomic_suite/ui/atomic_common.json``
  - ``tests/fixtures/atomic_suite/ui/atomic_01_*.json`` .. ``atomic_40_*.json``
  - ``tests/fixtures/atomic_suite/ui/_ui_defs.json``
  - ``tests/fixtures/atomic_suite/suite_manifest.json``

Pure stdlib Python 2.7 / 3.x compatible. All 40 screens fit cleanly inside
the ``416 x 232`` stage at offset ``[4, 4]`` so every control stays visible
at both ``1280x720@3`` (logical ``427x240``) and ``1920x1020@4`` (logical ``480x255``).
"""

import json
import os
import sys

STAGE_OFFSET_X = 4
STAGE_OFFSET_Y = 4

DEFAULT_RESOLUTIONS = [
    {"phys_width": 1280, "phys_height": 720, "gui_scale": 3.0},
    {"phys_width": 1920, "phys_height": 1020, "gui_scale": 4.0},
]

ANCHORS_9 = [
    "top_left", "top_middle", "top_right",
    "left_middle", "center", "right_middle",
    "bottom_left", "bottom_middle", "bottom_right",
]

ANCHOR_COLORS_9 = [
    [0.95, 0.25, 0.25],
    [0.95, 0.60, 0.20],
    [0.95, 0.90, 0.25],
    [0.30, 0.88, 0.35],
    [0.25, 0.85, 0.90],
    [0.30, 0.55, 0.98],
    [0.65, 0.40, 0.98],
    [0.95, 0.35, 0.85],
    [0.92, 0.92, 0.96],
]


def _u(text):
    """Ensure text is unicode on Py2.7 and str on Py3."""
    if sys.version_info[0] < 3:
        if isinstance(text, str):
            return text.decode("utf-8")
        return text
    return text


def _write_json(path, obj):
    parent = os.path.dirname(path)
    if not os.path.isdir(parent):
        os.makedirs(parent)
    text = json.dumps(obj, indent=2, ensure_ascii=False, sort_keys=False) + "\n"
    if sys.version_info[0] < 3:
        if isinstance(text, unicode):
            data = text.encode("utf-8")
        else:
            data = text
    else:
        data = text.encode("utf-8")
    with open(path, "wb") as fp:
        fp.write(data)


def _solid(name, size, offset=None, color=None, layer=1, extra=None):
    body = {
        "size": size,
        "layer": layer,
    }
    if offset is not None:
        body["offset"] = offset
    if color is not None:
        body["color"] = color
    if extra:
        body.update(extra)
    return {name + "@atomic_common.solid": body}


def _size_has_children_dep(size):
    if not isinstance(size, (list, tuple)):
        return False
    for axis in size:
        if isinstance(axis, (str, unicode) if sys.version_info[0] < 3 else str) and "%c" in axis:
            return True
    return False


def _box(name, size, offset=None, controls=None, layer=1,
         border_color=None, fill_color=None, extra=None):
    # Bedrock JsonUI forbids `100%` children inside a `%c`/`%cm` parent (triggers C++ layout-cycle Assert Failure!).
    # For `%c`/`%cm` containers, use a direct tinted `solid` image control with the content children inside it.
    if _size_has_children_dep(size):
        body = {
            "size": size,
            "layer": layer,
            "color": border_color if border_color is not None else [0.22, 0.25, 0.31],
        }
        if offset is not None:
            body["offset"] = offset
        if controls:
            body["controls"] = list(controls)
        if extra:
            body.update(extra)
        return {name + "@atomic_common.solid": body}

    body = {
        "size": size,
        "layer": layer,
    }
    if offset is not None:
        body["offset"] = offset
    if border_color is not None:
        body["$box_border_color"] = border_color
    if fill_color is not None:
        body["$box_fill_color"] = fill_color
    if controls:
        body["controls"] = [
            {"border@atomic_common.solid": {"size": ["100%", "100%"], "color": "$box_border_color", "layer": 0}},
            {"fill@atomic_common.solid": {"anchor_from": "center", "anchor_to": "center", "size": ["100% - 2px", "100% - 2px"], "color": "$box_fill_color", "layer": 1}},
        ] + list(controls)
    if extra:
        body.update(extra)
    return {name + "@atomic_common.box": body}


def _caption(name, text, offset=None, size=None, layer=5, extra=None):
    body = {
        "text": _u(text),
        "layer": layer,
        "localize": False,
    }
    if offset is not None:
        body["offset"] = offset
    if size is not None:
        body["size"] = size
    if extra:
        body.update(extra)
    return {name + "@atomic_common.caption": body}


def _screen_doc(ns, content_controls, extra_defs=None):
    doc = {
        "namespace": ns,
        "screen@atomic_common.atomic_screen_base": {
            "$atomic_content": ns + ".content",
        },
        "content": {
            "type": "panel",
            "anchor_from": "top_left",
            "anchor_to": "top_left",
            "size": ["100%", "100%"],
            "controls": content_controls,
        },
    }
    if extra_defs:
        for k, v in extra_defs:
            doc[k] = v
    return doc


def build_atomic_common():
    return {
        "namespace": "atomic_common",
        "solid": {
            "type": "image",
            "texture": "textures/atomic/solid_white",
            "keep_ratio": False,
            "anchor_from": "top_left",
            "anchor_to": "top_left",
            "color": [1.0, 1.0, 1.0],
        },
        "box": {
            "type": "panel",
            "anchor_from": "top_left",
            "anchor_to": "top_left",
            "$box_border_color|default": [0.42, 0.48, 0.58],
            "$box_fill_color|default": [0.15, 0.17, 0.21],
            "controls": [
                {
                    "border@atomic_common.solid": {
                        "size": ["100%", "100%"],
                        "color": "$box_border_color",
                        "layer": 0,
                    }
                },
                {
                    "fill@atomic_common.solid": {
                        "anchor_from": "center",
                        "anchor_to": "center",
                        "size": ["100% - 2px", "100% - 2px"],
                        "color": "$box_fill_color",
                        "layer": 1,
                    }
                },
            ],
        },
        "caption": {
            "type": "label",
            "anchor_from": "top_left",
            "anchor_to": "top_left",
            "font_type": "default",
            "font_size": "normal",
            "font_scale_factor": 0.75,
            "color": [0.88, 0.90, 0.95],
            "shadow": False,
            "localize": False,
        },
        "empty_content": {
            "type": "panel",
            "size": ["100%", "100%"],
        },
        "atomic_screen_base": {
            "type": "screen",
            "is_showing_menu": True,
            "render_only_when_topmost": True,
            "force_render_below": False,
            "$atomic_content|default": "atomic_common.empty_content",
            "controls": [
                {
                    "backdrop@atomic_common.solid": {
                        "size": ["100%", "100%"],
                        "color": [0.094, 0.102, 0.118],
                        "layer": 0,
                    }
                },
                {
                    "stage@$atomic_content": {
                        "anchor_from": "top_left",
                        "anchor_to": "top_left",
                        "offset": [STAGE_OFFSET_X, STAGE_OFFSET_Y],
                        "size": [416, 232],
                        "layer": 2,
                    }
                },
            ],
        },
    }


# =========================================================================
# Category 1: Layout & Anchors (01..08)
# =========================================================================

def case_01_anchors_9x9():
    ns = "atomic_01_anchors_9x9"
    controls = [_caption("title", "01: Anchors 9x9 (anchor_from x anchor_to)", [2, 0])]
    for idx, anchor_from in enumerate(ANCHORS_9):
        row = idx // 3
        col = idx % 3
        px = 14 + col * 134
        py = 18 + row * 70
        markers = []
        for j, anchor_to in enumerate(ANCHORS_9):
            markers.append(_solid(
                "to_" + anchor_to,
                [8, 6],
                color=ANCHOR_COLORS_9[j],
                layer=3 + j,
                extra={"anchor_from": anchor_from, "anchor_to": anchor_to},
            ))
        markers.append(_caption("lbl", anchor_from, [3, 2], layer=15))
        controls.append(_box("from_" + anchor_from, [108, 48], [px, py], controls=markers, layer=2))
    return _screen_doc(ns, controls), {
        "category": "layout",
        "description": "All 9 anchor_from x 9 anchor_to combinations (81 pairs) in a 3x3 parent grid",
        "assertions": {"min_sprite_cmds": 99, "min_glyph_cmds": 20},
    }


def case_02_size_percent_px():
    ns = "atomic_02_size_percent_px"
    controls = [
        _caption("title", "02: Size %, px, 100%-12px, 50%+4px, 100%x, 100%y", [2, 0]),
        _box("parent_pct", [190, 95], [4, 14], controls=[
            _solid("s_100m12", ["100% - 12px", 16], [6, 6], [0.92, 0.35, 0.35], layer=3),
            _solid("s_50p4", ["50% + 4px", 18], [6, 26], [0.30, 0.82, 0.45], layer=3),
            _solid("s_25pct", ["25%", "30%"], [6, 50], [0.30, 0.58, 0.95], layer=3),
            _solid("s_px_only", [64, 24], [80, 50], [0.95, 0.78, 0.25], layer=3),
        ]),
        _box("parent_xy", [190, 95], [206, 14], controls=[
            # 100%x makes height equal to width (36x36)
            _solid("s_100x", [36, "100%x"], [8, 8], [0.85, 0.35, 0.90], layer=3),
            # 100%y makes width equal to height (44x44)
            _solid("s_100y", ["100%y", 44], [54, 8], [0.25, 0.85, 0.88], layer=3),
            # 50%x + 6px and 50%y - 4px
            _solid("s_50xp6", [40, "50%x + 6px"], [108, 8], [0.95, 0.55, 0.25], layer=3),
            _solid("s_50ym4", ["50%y - 4px", 48], [156, 8], [0.60, 0.90, 0.30], layer=3),
        ]),
        _box("parent_nested", [392, 104], [4, 118], controls=[
            _box("mid_half", ["50% - 8px", "100% - 12px"], [6, 6], controls=[
                _solid("inner_expr", ["75% - 4px", "50% + 6px"], [4, 4], [0.95, 0.45, 0.65], layer=4),
            ], layer=3),
            _box("mid_right", ["50% - 8px", "100% - 12px"], [200, 6], controls=[
                _solid("inner_sq_y", ["100%y", "80%"], [8, 8], [0.45, 0.78, 0.98], layer=4),
                _solid("inner_sq_x", ["40%", "100%x"], [88, 8], [0.95, 0.82, 0.32], layer=4),
            ], layer=3),
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "layout",
        "description": "Percentage, pixel, compound expressions (100%-12px, 50%+4px), and self-relative 100%x / 100%y",
        "assertions": {"min_sprite_cmds": 15, "min_glyph_cmds": 10},
    }


def case_03_size_c_cm_sm():
    ns = "atomic_03_size_c_cm_sm"
    controls = [
        _caption("title", "03: 100%c, 100%cm, 100%sm & inherit_max_sibling", [2, 0]),
        # 100%c container wrapping children sum
        _box("wrap_c", ["100%c + 8px", "100%c + 8px"], [6, 16], border_color=[0.95, 0.45, 0.35], controls=[
            {
                "stack_c": {
                    "type": "stack_panel",
                    "orientation": "horizontal",
                    "anchor_from": "center",
                    "anchor_to": "center",
                    "size": ["100%c", "100%cm"],
                    "layer": 3,
                    "controls": [
                        _solid("c1", [28, 22], color=[0.92, 0.35, 0.35], layer=3),
                        _solid("c2", [42, 38], color=[0.35, 0.85, 0.45], layer=3),
                        _solid("c3", [24, 18], color=[0.35, 0.60, 0.95], layer=3),
                    ],
                }
            }
        ]),
        # 100%cm container taking max child on both axes
        _box("wrap_cm", ["100%cm + 10px", "100%cm + 10px"], [6, 86], border_color=[0.35, 0.88, 0.90], controls=[
            _solid("cm_wide", [110, 16], [5, 5], [0.95, 0.78, 0.25], layer=3),
            _solid("cm_tall", [26, 62], [5, 5], [0.75, 0.40, 0.95], layer=4),
        ]),
        # 100%sm + inherit_max_sibling_width / height
        _box("parent_sm", [210, 194], [196, 16], border_color=[0.95, 0.80, 0.30], controls=[
            _caption("sm_lbl", "100%sm & inherit_max_sibling", [6, 4], layer=5),
            _solid("sib_driver_w", [130, 18], [8, 20], [0.92, 0.35, 0.35], layer=3),
            _solid("sib_follow_sm", ["100%sm", 18], [8, 44], [0.35, 0.85, 0.45], layer=3),
            _solid("sib_inherit_w", [40, 18], [8, 68], [0.35, 0.60, 0.95], layer=3, extra={
                "inherit_max_sibling_width": True,
            }),
            _solid("sib_driver_h", [28, 72], [8, 96], [0.95, 0.65, 0.25], layer=3),
            _solid("sib_follow_sm_h", [28, "100%sm"], [44, 96], [0.85, 0.35, 0.85], layer=3),
            _solid("sib_inherit_h", [28, 20], [80, 96], [0.25, 0.85, 0.88], layer=3, extra={
                "inherit_max_sibling_height": True,
            }),
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "layout",
        "description": "Content sizing 100%c, 100%cm, 100%sm, and inherit_max_sibling_width/height",
        "assertions": {"min_sprite_cmds": 15, "min_glyph_cmds": 12},
    }


def case_04_min_max_contained():
    ns = "atomic_04_min_max_contained"
    controls = [
        _caption("title", "04: min_size, max_size & contained overflow centering", [2, 0]),
        _box("min_box", [180, 86], [6, 16], controls=[
            _caption("l1", "min_size clamps 10% up to [96, 36]", [4, 4], layer=6),
            _solid("clamped_min", ["10%", "10%"], [8, 22], [0.35, 0.85, 0.45], layer=3, extra={
                "min_size": [96, 36],
            }),
        ]),
        _box("max_box", [180, 86], [202, 16], controls=[
            _caption("l2", "max_size clamps 100% down to [72, 30]", [4, 4], layer=6),
            _solid("clamped_max", ["100%", "100%"], [8, 22], [0.95, 0.40, 0.35], layer=3, extra={
                "max_size": [72, 30],
            }),
        ]),
        # Contained: child inside larger parent clamped to bounds
        _box("contained_fit", [150, 92], [6, 114], controls=[
            _caption("l3", "contained in parent", [4, 4], layer=6),
            _solid("child_fit", [44, 28], [18, 28], [0.35, 0.62, 0.96], layer=3, extra={
                "contained": True,
            }),
        ]),
        # Contained overflow: child LARGER than parent -> centered at (parent - self) * 0.5!
        _box("contained_overflow", [80, 40], [240, 140], border_color=[0.98, 0.85, 0.25], controls=[
            _solid("oversized_child", [124, 68], [0, 0], [0.88, 0.35, 0.85], layer=2, extra={
                "contained": True,
                "alpha": 0.65,
            }),
        ]),
        _caption("l4", "contained overflow centering (124x68 in 80x40)", [184, 114], layer=8),
    ]
    return _screen_doc(ns, controls), {
        "category": "layout",
        "description": "min_size, max_size clamping and contained overflow centering",
        "assertions": {"min_sprite_cmds": 12, "min_glyph_cmds": 20},
    }


def case_05_stack_panel_basic():
    ns = "atomic_05_stack_panel_basic"
    controls = [
        _caption("title", "05: StackPanel horiz/vert, fill sharing & hidden skipped", [2, 0]),
        _box("horiz_host", [396, 62], [6, 16], controls=[
            {
                "h_stack": {
                    "type": "stack_panel",
                    "orientation": "horizontal",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 6],
                    "size": [388, 50],
                    "layer": 3,
                    "controls": [
                        _solid("h_fixed1", [50, "100%"], color=[0.92, 0.32, 0.32], layer=3),
                        _solid("h_fill1", ["fill", "100%"], color=[0.30, 0.82, 0.42], layer=3),
                        _solid("h_hidden", [90, "100%"], color=[1.0, 0.0, 1.0], layer=3, extra={"visible": False}),
                        _solid("h_fixed2", [40, "100%"], color=[0.95, 0.78, 0.25], layer=3),
                        _solid("h_fill2", ["fill", "100%"], color=[0.30, 0.58, 0.96], layer=3),
                    ],
                }
            }
        ]),
        _box("vert_host", [180, 134], [6, 88], controls=[
            {
                "v_stack": {
                    "type": "stack_panel",
                    "orientation": "vertical",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 4],
                    "size": [172, 126],
                    "layer": 3,
                    "controls": [
                        _solid("v_top", ["100%", 22], color=[0.90, 0.45, 0.25], layer=3),
                        _solid("v_fill_a", ["100%", "fill"], color=[0.28, 0.82, 0.86], layer=3),
                        _solid("v_hidden", ["100%", 60], color=[1.0, 0.0, 1.0], layer=3, extra={"visible": False}),
                        _solid("v_fill_b", ["100%", "fill"], color=[0.70, 0.42, 0.95], layer=3),
                        _solid("v_bot", ["100%", 18], color=[0.95, 0.38, 0.72], layer=3),
                    ],
                }
            }
        ]),
        _box("auto_c_host", ["100%c + 8px", "100%c + 8px"], [206, 88], controls=[
            {
                "auto_stack": {
                    "type": "stack_panel",
                    "orientation": "vertical",
                    "anchor_from": "center",
                    "anchor_to": "center",
                    "size": [160, "default"],
                    "layer": 3,
                    "controls": [
                        _solid("a1", ["100%", 20], color=[0.40, 0.75, 0.95], layer=3),
                        _solid("a2", ["100%", 26], color=[0.45, 0.88, 0.50], layer=3),
                        _solid("a3", ["100%", 16], color=[0.95, 0.72, 0.30], layer=3),
                    ],
                }
            }
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "layout",
        "description": "Horizontal & vertical StackPanel, fill sharing remaining space, hidden children skipped",
        "assertions": {"min_sprite_cmds": 14, "min_glyph_cmds": 10},
    }


def case_06_stack_panel_anchors_priority():
    ns = "atomic_06_stack_panel_anchors_priority"
    controls = [
        _caption("title", "06: StackPanel use_child_anchors & use_priority overflow", [2, 0]),
        # use_child_anchors cross-axis positioning
        _box("anchor_host", [396, 86], [6, 16], controls=[
            {
                "anchored_stack": {
                    "type": "stack_panel",
                    "orientation": "horizontal",
                    "use_child_anchors": True,
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 4],
                    "size": [388, 78],
                    "layer": 3,
                    "controls": [
                        _solid("a_top", [72, 22], color=[0.92, 0.35, 0.35], layer=3, extra={
                            "anchor_from": "top_left", "anchor_to": "top_left",
                        }),
                        _solid("a_mid", [72, 26], color=[0.35, 0.85, 0.45], layer=3, extra={
                            "anchor_from": "left_middle", "anchor_to": "left_middle",
                        }),
                        _solid("a_bot", [72, 22], color=[0.35, 0.60, 0.96], layer=3, extra={
                            "anchor_from": "bottom_left", "anchor_to": "bottom_left",
                        }),
                        _solid("a_center", [72, 34], color=[0.95, 0.78, 0.25], layer=3, extra={
                            "anchor_from": "center", "anchor_to": "center",
                        }),
                    ],
                }
            }
        ]),
        # use_priority overflow hiding + show_when_controls_are_hidden indicator
        _caption("prio_lbl", "use_priority=true in 210px container (items total 290px -> high priority hidden)", [6, 110]),
        _box("prio_host", [218, 56], [6, 124], border_color=[0.95, 0.78, 0.25], controls=[
            {
                "prio_stack": {
                    "type": "stack_panel",
                    "orientation": "horizontal",
                    "use_priority": True,
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 4],
                    "size": [210, 48],
                    "layer": 3,
                    "controls": [
                        _solid("p0_keep", [70, "100%"], color=[0.30, 0.85, 0.45], layer=3, extra={"priority": 0}),
                        _solid("p1_keep", [70, "100%"], color=[0.32, 0.60, 0.96], layer=3, extra={"priority": 1}),
                        _solid("p3_drop", [80, "100%"], color=[0.92, 0.30, 0.30], layer=3, extra={"priority": 3}),
                        _solid("p2_drop", [70, "100%"], color=[0.95, 0.65, 0.25], layer=3, extra={"priority": 2}),
                        _solid("overflow_indicator", [26, "100%"], color=[0.95, 0.90, 0.25], layer=4, extra={
                            "priority": 0,
                            "priority_rule": "show_when_controls_are_hidden",
                        }),
                    ],
                }
            }
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "layout",
        "description": "StackPanel use_child_anchors cross-axis alignment and use_priority overflow hiding",
        "assertions": {"min_sprite_cmds": 10, "min_glyph_cmds": 15},
    }


def case_07_grid_basic_rescale():
    ns = "atomic_07_grid_basic_rescale"
    extra_defs = [
        ("grid_cell_uniform", {
            "type": "panel",
            "controls": [
                _box("cell_box", ["100% - 4px", "100% - 4px"], [2, 2],
                     border_color=[0.35, 0.82, 0.95], fill_color=[0.18, 0.32, 0.48], layer=2),
            ],
        }),
        ("grid_cell_fixed", {
            "type": "panel",
            "size": [34, 24],
            "controls": [
                _box("cell_box", ["100% - 4px", "100% - 4px"], [2, 2],
                     border_color=[0.95, 0.72, 0.30], fill_color=[0.42, 0.26, 0.16], layer=2),
            ],
        }),
    ]
    controls = [
        _caption("title", "07: GridComponent fixed 3x2 + horiz/vert rescaling", [2, 0]),
        _caption("l1", "Fixed 3x2", [6, 14]),
        _box("fixed_host", [164, 84], [6, 26], controls=[
            {
                "fixed_grid": {
                    "type": "grid",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 4],
                    "size": [156, 76],
                    "collection_name": "atomic_07_fixed",
                    "grid_dimensions": [3, 2],
                    "grid_item_template": ns + ".grid_cell_uniform",
                    "layer": 3,
                }
            }
        ]),
        _caption("l2", "Rescale horizontal (7 items)", [186, 14]),
        _box("rescale_h_host", [156, 84], [186, 26], controls=[
            {
                "rescale_h_grid": {
                    "type": "grid",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 4],
                    "size": [148, "default"],
                    "collection_name": "atomic_07_rescale_h",
                    "grid_rescaling_type": "horizontal",
                    "grid_fill_direction": "horizontal",
                    "maximum_grid_items": 7,
                    "grid_item_template": ns + ".grid_cell_fixed",
                    "layer": 3,
                }
            }
        ]),
        _caption("l3", "Rescale vertical (5 items)", [6, 118]),
        _box("rescale_v_host", [164, 88], [6, 130], controls=[
            {
                "rescale_v_grid": {
                    "type": "grid",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [4, 4],
                    "size": ["default", 80],
                    "collection_name": "atomic_07_rescale_v",
                    "grid_rescaling_type": "vertical",
                    "grid_fill_direction": "vertical",
                    "maximum_grid_items": 5,
                    "grid_item_template": ns + ".grid_cell_fixed",
                    "layer": 3,
                }
            }
        ]),
    ]
    return _screen_doc(ns, controls, extra_defs=extra_defs), {
        "category": "layout",
        "description": "GridComponent fixed 3x2, horizontal rescaling, and vertical rescaling",
        "assertions": {"min_sprite_cmds": 12, "min_glyph_cmds": 12},
    }


def case_08_factory_and_nested_clip():
    ns = "atomic_08_factory_and_nested_clip"
    extra_defs = [
        ("factory_badge", {
            "type": "panel",
            "size": [48, 22],
            "controls": [
                _solid("bg", ["100%", "100%"], color=[0.35, 0.85, 0.55], layer=2),
                _caption("txt", "FACTORY", [4, 5], layer=4),
            ],
        }),
    ]
    controls = [
        _caption("title", "08: clips_children, clip_offset, allow_clipping:false, nested scissor & factory", [2, 0]),
        # Parent with clips_children + clip_offset + escaped child
        _box("clip_parent", [120, 88], [14, 24], border_color=[0.95, 0.78, 0.25], extra={
            "clips_children": True,
            "enable_scissor_test": True,
            "clip_offset": [8, 4],
        }, controls=[
            # Overflowing red/cyan graphic that MUST be clipped to parent+clip_offset
            {
                "clipped_img": {
                    "type": "image",
                    "texture": "textures/atomic/clip_ruler_32x32",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [-20, -14],
                    "size": [168, 124],
                    "layer": 3,
                }
            },
            # Escaped child with allow_clipping: false protruding outside right edge
            _solid("escaped_badge", [52, 22], [96, 30], [0.95, 0.25, 0.85], layer=6, extra={
                "allow_clipping": False,
            }),
        ]),
        # Nested scissor intersection
        _box("outer_clip", [124, 96], [190, 24], border_color=[0.30, 0.85, 0.95], extra={
            "clips_children": True,
            "enable_scissor_test": True,
        }, controls=[
            _box("inner_clip", [124, 96], [52, 36], border_color=[0.95, 0.40, 0.35], extra={
                "clips_children": True,
                "enable_scissor_test": True,
            }, controls=[
                {
                    "nested_target": {
                        "type": "image",
                        "texture": "textures/atomic/pixel_grid_8x8",
                        "anchor_from": "top_left",
                        "anchor_to": "top_left",
                        "offset": [-24, -20],
                        "size": [160, 128],
                        "layer": 4,
                    }
                }
            ], layer=3),
        ]),
        # Declarative factory container
        _box("factory_host", [160, 68], [14, 146], border_color=[0.45, 0.90, 0.55], controls=[
            _caption("f_lbl", "Factory host", [6, 4], layer=5),
            {
                "factory_slot": {
                    "type": "stack_panel",
                    "orientation": "horizontal",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [6, 22],
                    "size": [148, 36],
                    "layer": 3,
                    "factory": {
                        "name": "atomic_item_factory",
                        "control_ids": {
                            "badge": ns + ".factory_badge",
                        },
                        "max_children_size": 4,
                        "insert_location": "back",
                    },
                    "controls": [
                        {"static_seed@atomic_08_factory_and_nested_clip.factory_badge": {}},
                    ],
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls, extra_defs=extra_defs), {
        "category": "layout",
        "description": "clips_children, clip_offset, allow_clipping:false escape, nested scissor intersection, and factory declaration",
        "assertions": {"min_sprite_cmds": 10, "min_glyph_cmds": 12},
    }


# =========================================================================
# Category 2: Sprites, 9-Slice, Clip, Materials & Rotation (09..18)
# =========================================================================

def case_09_sprite_nearest_vs_bilinear():
    ns = "atomic_09_sprite_nearest_vs_bilinear"
    controls = [
        _caption("title", "09: Sprite nearest vs bilinear + RGB tint + alpha", [2, 0]),
        _caption("l1", "Nearest (bilinear:false)", [10, 14]),
        {
            "img_nearest": {
                "type": "image",
                "texture": "textures/atomic/pixel_grid_8x8",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [10, 26],
                "size": [88, 88],
                "bilinear": False,
                "keep_ratio": False,
                "layer": 3,
            }
        },
        _caption("l2", "Bilinear (bilinear:true)", [112, 14]),
        {
            "img_bilinear": {
                "type": "image",
                "texture": "textures/atomic/pixel_grid_8x8",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [112, 26],
                "size": [88, 88],
                "bilinear": True,
                "keep_ratio": False,
                "layer": 3,
            }
        },
        _caption("l3", "Color Tints", [220, 14]),
        {
            "tint_r": {
                "type": "image",
                "texture": "textures/atomic/pixel_grid_8x8",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [220, 26],
                "size": [52, 52],
                "color": [1.0, 0.3, 0.3],
                "layer": 3,
            }
        },
        {
            "tint_g": {
                "type": "image",
                "texture": "textures/atomic/pixel_grid_8x8",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [280, 26],
                "size": [52, 52],
                "color": [0.3, 1.0, 0.4],
                "layer": 3,
            }
        },
        {
            "tint_b": {
                "type": "image",
                "texture": "textures/atomic/pixel_grid_8x8",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [340, 26],
                "size": [52, 52],
                "color": [0.35, 0.55, 1.0],
                "layer": 3,
            }
        },
        _caption("l4", "Alpha 1.0 / 0.65 / 0.30 & propagate_alpha", [10, 126]),
        _solid("alpha_bg", [380, 64], [10, 140], [0.22, 0.25, 0.30], layer=2),
        {
            "alpha_100": {
                "type": "image",
                "texture": "textures/atomic/color_bars_16x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [18, 146],
                "size": [52, 52],
                "alpha": 1.0,
                "layer": 3,
            }
        },
        {
            "alpha_065": {
                "type": "image",
                "texture": "textures/atomic/color_bars_16x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [82, 146],
                "size": [52, 52],
                "alpha": 0.65,
                "layer": 3,
            }
        },
        {
            "alpha_030": {
                "type": "image",
                "texture": "textures/atomic/color_bars_16x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [146, 146],
                "size": [52, 52],
                "alpha": 0.30,
                "layer": 3,
            }
        },
        {
            "prop_alpha_parent": {
                "type": "panel",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [224, 146],
                "size": [152, 52],
                "alpha": 0.45,
                "propagate_alpha": True,
                "layer": 3,
                "controls": [
                    {
                        "prop_child": {
                            "type": "image",
                            "texture": "textures/atomic/color_bars_16x16",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "size": [52, 52],
                            "alpha": 0.80,
                            "layer": 4,
                        }
                    }
                ],
            }
        },
    ]
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "Upscaled nearest vs bilinear filtering, RGB color tints, alpha blending, and propagate_alpha",
        "assertions": {"min_sprite_cmds": 11, "min_glyph_cmds": 15},
    }


def case_10_sprite_grayscale():
    ns = "atomic_10_sprite_grayscale"
    controls = [
        _caption("title", "10: Sprite grayscale luminance [0.3, 0.59, 0.11] (nearest & bilinear)", [2, 0]),
        _caption("l1", "Color Reference", [12, 18]),
        {
            "ref_color": {
                "type": "image",
                "texture": "textures/atomic/color_bars_16x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [12, 32],
                "size": [96, 96],
                "bilinear": False,
                "grayscale": False,
                "layer": 3,
            }
        },
        _caption("l2", "Grayscale Nearest", [132, 18]),
        {
            "gray_nearest": {
                "type": "image",
                "texture": "textures/atomic/color_bars_16x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [132, 32],
                "size": [96, 96],
                "bilinear": False,
                "grayscale": True,
                "layer": 3,
            }
        },
        _caption("l3", "Grayscale Bilinear", [252, 18]),
        {
            "gray_bilinear": {
                "type": "image",
                "texture": "textures/atomic/color_bars_16x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [252, 32],
                "size": [96, 96],
                "bilinear": True,
                "grayscale": True,
                "layer": 3,
            }
        },
        _caption("l4", "Grayscale + RGB Tint + Alpha 0.7", [12, 140]),
        {
            "gray_tinted": {
                "type": "image",
                "texture": "textures/atomic/pixel_grid_8x8",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [12, 154],
                "size": [112, 64],
                "grayscale": True,
                "color": [0.95, 0.70, 0.35],
                "alpha": 0.7,
                "layer": 3,
            }
        },
    ]
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "Grayscale shader nearest and bilinear verifying luminance [0.3, 0.59, 0.11] and tint",
        "assertions": {"min_sprite_cmds": 5, "min_glyph_cmds": 15},
    }


def case_11_nineslice_bedrock_scalar_and_4side():
    ns = "atomic_11_nineslice_bedrock_scalar_and_4side"
    controls = [
        _caption("title", "11: Native Bedrock Nine-Slice (scalar, [L,T,R,B], base_size, degenerate)", [2, 0]),
        _caption("l1", "Scalar nineslice_size: 6", [8, 16]),
        {
            "ns_scalar": {
                "type": "image",
                "texture": "textures/atomic/nineslice_frame_24x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8, 28],
                "size": [120, 62],
                "nineslice_size": 6,
                "layer": 3,
            }
        },
        _caption("l2", "Asymmetric [4, 3, 8, 5]", [144, 16]),
        {
            "ns_asym": {
                "type": "image",
                "texture": "textures/atomic/nineslice_asymmetric_32x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [144, 28],
                "size": [132, 62],
                "nineslice_size": [4, 3, 8, 5],
                "layer": 3,
            }
        },
        _caption("l3", "Sidecar base_size [16,16] on 32x32", [8, 104]),
        {
            "ns_base": {
                "type": "image",
                "texture": "textures/atomic/nineslice_base16_32x32",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8, 118],
                "size": [140, 68],
                "layer": 3,
            }
        },
        _caption("l4", "Degenerate small [8, 6] & [10, 48]", [172, 104]),
        {
            "ns_degen_tiny": {
                "type": "image",
                "texture": "textures/atomic/nineslice_frame_24x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [172, 122],
                "size": [8, 6],
                "nineslice_size": 6,
                "layer": 3,
            }
        },
        {
            "ns_degen_thin": {
                "type": "image",
                "texture": "textures/atomic/nineslice_frame_24x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [204, 122],
                "size": [10, 48],
                "nineslice_size": 6,
                "layer": 3,
            }
        },
    ]
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "Native Bedrock nineslice_size scalar, asymmetric [L,T,R,B], base_size UV ratio, and degenerate small boxes",
        "assertions": {"min_sprite_cmds": 6, "min_glyph_cmds": 15},
    }


def case_12_nineslice_netease_old():
    ns = "atomic_12_nineslice_netease_old"
    controls = [
        _caption("title", "12: NetEase is_new_nine_slice + nine_slice_buttom typo & clamping", [2, 0]),
        _caption("l1", "Typo nine_slice_buttom: 5 (L=4,T=3,R=8,B=5)", [8, 16]),
        {
            "ne_typo": {
                "type": "image",
                "texture": "textures/atomic/nineslice_asymmetric_32x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8, 28],
                "size": [124, 62],
                "is_new_nine_slice": True,
                "nine_slice_left": 4,
                "nine_slice_top": 3,
                "nine_slice_right": 8,
                "nine_slice_buttom": 5,
                "layer": 3,
            }
        },
        _caption("l2", "nine_slice_bottom overrides buttom", [156, 16]),
        {
            "ne_override": {
                "type": "image",
                "texture": "textures/atomic/nineslice_frame_24x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [156, 28],
                "size": [124, 62],
                "is_new_nine_slice": True,
                "nine_slice_left": 6,
                "nine_slice_top": 6,
                "nine_slice_right": 6,
                "nine_slice_buttom": 2,
                "nine_slice_bottom": 6,
                "layer": 3,
            }
        },
        _caption("l3", "Clamped > 0.5*tex (20 on 24x24)", [8, 104]),
        {
            "ne_clamped": {
                "type": "image",
                "texture": "textures/atomic/nineslice_frame_24x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8, 118],
                "size": [124, 62],
                "is_new_nine_slice": True,
                "nine_slice_left": 20,
                "nine_slice_top": 20,
                "nine_slice_right": 20,
                "nine_slice_buttom": 20,
                "layer": 3,
            }
        },
        _caption("l4", "With clip_ratio:0.35 (fallback to native!)", [156, 104]),
        {
            "ne_clipped_fallback": {
                "type": "image",
                "texture": "textures/atomic/nineslice_frame_24x24",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [156, 118],
                "size": [124, 62],
                "is_new_nine_slice": True,
                "nine_slice_left": 6,
                "nine_slice_top": 6,
                "nine_slice_right": 6,
                "nine_slice_buttom": 6,
                "clip_direction": "left",
                "clip_ratio": 0.35,
                "layer": 3,
            }
        },
    ]
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "NetEase is_new_nine_slice with nine_slice_buttom typo, bottom override, 0.5*tex clamp, and clip fallback",
        "assertions": {"min_sprite_cmds": 5, "min_glyph_cmds": 15},
    }


def case_13_nineslice_sidecar_json():
    ns = "atomic_13_nineslice_sidecar_json"
    controls = [
        _caption("title", "13: Vanilla sidecar JSON (button_borderless_light & background_indent_no_top)", [2, 0]),
        _caption("l1", "textures/ui/button_borderless_light (sidecar nineslice:1, base:[4,4])", [8, 16]),
        {
            "btn_sm": {
                "type": "image",
                "texture": "textures/ui/button_borderless_light",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8, 30],
                "size": [48, 22],
                "layer": 3,
            }
        },
        {
            "btn_md": {
                "type": "image",
                "texture": "textures/ui/button_borderless_light",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [68, 30],
                "size": [120, 30],
                "layer": 3,
            }
        },
        {
            "btn_lg": {
                "type": "image",
                "texture": "textures/ui/button_borderless_light",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [200, 30],
                "size": [180, 58],
                "layer": 3,
            }
        },
        _caption("l2", "textures/ui/background_indent_no_top (sidecar [1,0,1,1], base:[3,2])", [8, 102]),
        {
            "indent_sm": {
                "type": "image",
                "texture": "textures/ui/background_indent_no_top",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8, 118],
                "size": [80, 44],
                "layer": 3,
            }
        },
        {
            "indent_lg": {
                "type": "image",
                "texture": "textures/ui/background_indent_no_top",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [104, 118],
                "size": [180, 84],
                "layer": 3,
            }
        },
    ]
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "Vanilla sidecar .json 9-slice resolution for button_borderless_light and background_indent_no_top",
        "assertions": {"min_sprite_cmds": 6, "min_glyph_cmds": 15},
    }


def case_14_clip_all_directions():
    ns = "atomic_14_clip_all_directions"
    dirs = ["left", "right", "up", "down", "center"]
    controls = [_caption("title", "14: clip_direction (left/right/up/down/center) @ 0.35 & 0.70 + pixelperfect", [2, 0])]
    for i, d in enumerate(dirs):
        x = 8 + i * 80
        controls.append(_caption("hdr_" + d, d, [x + 12, 14]))
        # Row 1: ratio 0.35, clip_pixelperfect: true
        controls.append(_box("bg_r1_" + d, [64, 52], [x, 26], controls=[
            {
                "clip_035_pp_" + d: {
                    "type": "image",
                    "texture": "textures/atomic/clip_ruler_32x32",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [2, 2],
                    "size": [60, 48],
                    "clip_direction": d,
                    "clip_ratio": 0.35,
                    "clip_pixelperfect": True,
                    "keep_ratio": False,
                    "layer": 3,
                }
            }
        ]))
        # Row 2: ratio 0.35, clip_pixelperfect: false
        controls.append(_box("bg_r2_" + d, [64, 52], [x, 86], controls=[
            {
                "clip_035_nopp_" + d: {
                    "type": "image",
                    "texture": "textures/atomic/clip_ruler_32x32",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [2, 2],
                    "size": [60, 48],
                    "clip_direction": d,
                    "clip_ratio": 0.35,
                    "clip_pixelperfect": False,
                    "keep_ratio": False,
                    "layer": 3,
                }
            }
        ]))
        # Row 3: ratio 0.70, clip_pixelperfect: true
        controls.append(_box("bg_r3_" + d, [64, 52], [x, 146], controls=[
            {
                "clip_070_pp_" + d: {
                    "type": "image",
                    "texture": "textures/atomic/clip_ruler_32x32",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [2, 2],
                    "size": [60, 48],
                    "clip_direction": d,
                    "clip_ratio": 0.70,
                    "clip_pixelperfect": True,
                    "keep_ratio": False,
                    "layer": 3,
                }
            }
        ]))
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "All 5 active clip_directions at ratios 0.35 and 0.70 with clip_pixelperfect true/false",
        "assertions": {"min_sprite_cmds": 30, "min_glyph_cmds": 15},
    }


def case_15_fill_and_keep_ratio():
    ns = "atomic_15_fill_and_keep_ratio"
    specs = [
        ("wide_fill_sq", "textures/atomic/wide_banner_32x8", [8, 28], [76, 76], True, False, "wide fill=T"),
        ("wide_keep_sq", "textures/atomic/wide_banner_32x8", [96, 28], [76, 76], False, True, "wide keep=T"),
        ("wide_stretch", "textures/atomic/wide_banner_32x8", [184, 28], [76, 76], False, False, "wide stretch"),
        ("wide_both", "textures/atomic/wide_banner_32x8", [272, 28], [76, 76], True, True, "fill+keep (fill wins)"),
        ("tall_fill_sq", "textures/atomic/tall_pillar_8x32", [8, 126], [76, 76], True, False, "tall fill=T"),
        ("tall_keep_sq", "textures/atomic/tall_pillar_8x32", [96, 126], [76, 76], False, True, "tall keep=T"),
        ("tall_fill_wide", "textures/atomic/tall_pillar_8x32", [184, 126], [108, 48], True, False, "tall in wide fill"),
        ("wide_keep_tall", "textures/atomic/wide_banner_32x8", [304, 126], [48, 86], False, True, "wide in tall keep"),
    ]
    controls = [_caption("title", "15: fill:true (aspect crop) vs keep_ratio:true (aspect fit)", [2, 0])]
    for name, tex, pos, sz, fill_v, keep_v, lbl in specs:
        controls.append(_caption("lbl_" + name, lbl, [pos[0], pos[1] - 11]))
        controls.append(_box("box_" + name, sz, pos, controls=[
            {
                name: {
                    "type": "image",
                    "texture": tex,
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [2, 2],
                    "size": [sz[0] - 4, sz[1] - 4],
                    "fill": fill_v,
                    "keep_ratio": keep_v,
                    "layer": 3,
                }
            }
        ]))
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "fill aspect-crop vs keep_ratio aspect-fit for wide and tall textures, plus fill-over-keep priority",
        "assertions": {"min_sprite_cmds": 18, "min_glyph_cmds": 15},
    }


def case_16_tiled_modes():
    ns = "atomic_16_tiled_modes"
    controls = [
        _caption("title", "16: tiled modes (true, x, y) + tiled_scale [2.0, 0.5] & [0.5, 2.0]", [2, 0]),
        _caption("l1", "tiled: true", [8, 16]),
        _box("b1", [92, 74], [8, 28], controls=[{
            "t_xy": {
                "type": "image",
                "texture": "textures/atomic/tile_pattern_16x16",
                "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [2, 2], "size": [88, 70],
                "tiled": True, "layer": 3,
            }
        }]),
        _caption("l2", "tiled: \"x\"", [110, 16]),
        _box("b2", [92, 74], [110, 28], controls=[{
            "t_x": {
                "type": "image",
                "texture": "textures/atomic/tile_pattern_16x16",
                "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [2, 2], "size": [88, 70],
                "tiled": "x", "layer": 3,
            }
        }]),
        _caption("l3", "tiled: \"y\"", [212, 16]),
        _box("b3", [92, 74], [212, 28], controls=[{
            "t_y": {
                "type": "image",
                "texture": "textures/atomic/tile_pattern_16x16",
                "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [2, 2], "size": [88, 70],
                "tiled": "y", "layer": 3,
            }
        }]),
        _caption("l4", "tiled: true, scale [2.0, 0.5]", [8, 114]),
        _box("b4", [180, 86], [8, 126], controls=[{
            "t_scale_a": {
                "type": "image",
                "texture": "textures/atomic/tile_pattern_16x16",
                "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [2, 2], "size": [176, 82],
                "tiled": True, "tiled_scale": [2.0, 0.5], "layer": 3,
            }
        }]),
        _caption("l5", "tiled: true, scale [0.5, 2.0]", [204, 114]),
        _box("b5", [180, 86], [204, 126], controls=[{
            "t_scale_b": {
                "type": "image",
                "texture": "textures/atomic/tile_pattern_16x16",
                "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [2, 2], "size": [176, 82],
                "tiled": True, "tiled_scale": [0.5, 2.0], "layer": 3,
            }
        }]),
    ]
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "tiled true, x, y modes and tiled_scale [2.0, 0.5] / [0.5, 2.0]",
        "assertions": {"min_sprite_cmds": 15, "min_glyph_cmds": 15},
    }


def case_17_rotate_angles_pivots():
    ns = "atomic_17_rotate_angles_pivots"
    angles = [0, 30, 90, 180, -45]
    controls = [_caption("title", "17: rotate_angle (0,30,90,180,-45) with pivot [0.5,0.5] & [0.0,0.0]", [2, 0])]
    for row_idx, (pivot_lbl, pivot) in enumerate((("pivot [0.5,0.5]", [0.5, 0.5]), ("pivot [0.0,0.0]", [0.0, 0.0]))):
        y = 28 + row_idx * 102
        controls.append(_caption("plbl_" + str(row_idx), pivot_lbl, [6, y - 12]))
        for col_idx, deg in enumerate(angles):
            x = 22 + col_idx * 76
            controls.append(_box("ref_%d_%d" % (row_idx, col_idx), [36, 36], [x, y + 12],
                                 border_color=[0.35, 0.40, 0.48], fill_color=[0.14, 0.16, 0.20], layer=2))
            controls.append({
                "rot_%d_%d" % (row_idx, col_idx): {
                    "type": "image",
                    "texture": "textures/atomic/rotate_arrow_16x16",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [x, y + 12],
                    "size": [36, 36],
                    "rotate_angle": float(deg),
                    "rotate_pivot": pivot,
                    "keep_ratio": False,
                    "layer": 4,
                }
            })
            controls.append(_caption("albl_%d_%d" % (row_idx, col_idx), "%d deg" % deg, [x + 2, y + 58], layer=5))
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "CCW screen-space rotation across 0, 30, 90, 180, -45 degrees around center [0.5,0.5] and corner [0,0] pivots",
        "assertions": {"min_sprite_cmds": 20, "min_glyph_cmds": 15},
    }


def case_18_subpixel_snap_stress():
    ns = "atomic_18_subpixel_snap_stress"
    controls = [_caption("title", "18: Subpixel snap stress (truncf pos vs ceilf size at 2x/3x/4x)", [2, 0])]
    frac_offsets = [10.1, 10.4, 10.7, 10.9]
    frac_sizes = [20.1, 20.4, 20.6, 20.9]
    for r, fy in enumerate(frac_offsets):
        for c, fw in enumerate(frac_sizes):
            x = 12.0 + c * 92.0 + (fy - 10.0)
            y = 24.0 + r * 44.0 + (fy - 10.0)
            w = fw + 30.0
            h = 18.0 + (fw - 20.0)
            controls.append(_solid(
                "frac_%d_%d" % (r, c),
                [w, h],
                [x, y],
                ANCHOR_COLORS_9[(r * 4 + c) % 9],
                layer=3,
            ))
            # Adjacent touching sibling at exact float x + w to reveal trunc/ceil seam behavior
            controls.append(_solid(
                "adj_%d_%d" % (r, c),
                [18.3, h],
                [x + w, y],
                [0.92, 0.92, 0.96],
                layer=3,
            ))
    return _screen_doc(ns, controls), {
        "category": "sprites",
        "description": "Fractional positions (10.1/10.4/10.7/10.9) and sizes (20.1/20.4/20.6/20.9) stressing truncf/ceilf snapping",
        "assertions": {"min_sprite_cmds": 32, "min_glyph_cmds": 10},
    }


# =========================================================================
# Category 3: Fonts & TextComponent (19..28)
# =========================================================================

def case_19_text_bitmap_ascii_cjk():
    ns = "atomic_19_text_bitmap_ascii_cjk"
    pua = u"\uE000 \uE001 \uE002 \uE010"
    controls = [
        _caption("title", "19: BitmapFont default & unicode (ASCII + CJK + PUA U+E000)", [2, 0]),
        _box("b_def", [396, 90], [6, 18], controls=[
            {
                "def_ascii": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 8], "font_type": "default", "font_size": "normal",
                    "text": "default ASCII: Hello World 0123456789 !?@#%&()[]", "localize": False, "layer": 3,
                }
            },
            {
                "def_cjk": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 30], "font_type": "default", "font_size": "normal",
                    "text": u"default CJK: \u4f60\u597d\u4e16\u754c \u50cf\u7d20\u5b57\u4f53\u6d4b\u8bd5 2026", "localize": False, "layer": 3,
                }
            },
            {
                "def_pua": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 54], "font_type": "default", "font_size": "normal",
                    "text": u"default PUA: " + pua + u" End", "localize": False, "layer": 3,
                }
            },
        ]),
        _box("b_uni", [396, 90], [6, 118], controls=[
            {
                "uni_ascii": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 8], "font_type": "unicode", "font_size": "normal",
                    "text": "unicode ASCII: Forced Unicode glyph_00 sheet 12345", "localize": False, "layer": 3,
                }
            },
            {
                "uni_cjk": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 30], "font_type": "unicode", "font_size": "normal",
                    "text": u"unicode CJK: \u6211\u7684\u4e16\u754c \u7f51\u6613\u7248 3.11 \u5b57\u4f53\u6821\u51c6", "localize": False, "layer": 3,
                }
            },
            {
                "uni_pua": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 54], "font_type": "unicode", "font_size": "normal",
                    "text": u"unicode PUA: " + pua, "localize": False, "layer": 3,
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "BitmapFont default and unicode rendering ASCII, CJK, and PUA U+E000 glyphs",
        "assertions": {"min_glyph_cmds": 60},
    }


def case_20_text_smooth_msdf():
    ns = "atomic_20_text_smooth_msdf"
    controls = [
        _caption("title", "20: Smooth MSDF font (PyreactBase default) - ASCII, CJK & mixed", [2, 0]),
        _box("b_smooth", [396, 198], [6, 18], controls=[
            {
                "sm_ascii": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 10], "font_type": "smooth", "font_size": "normal",
                    "text": "Smooth ASCII: The quick brown fox jumps over 0123456789", "localize": False, "layer": 3,
                }
            },
            {
                "sm_cjk": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 36], "font_type": "smooth", "font_size": "normal",
                    "text": u"\u5e73\u6ed1\u5b57\u4f53\u6d4b\u8bd5\uff1a\u6211\u7684\u4e16\u754c\u57fa\u5ca9\u7248\u65e0\u5934\u6e32\u67d3\u5f15\u64ce", "localize": False, "layer": 3,
                }
            },
            {
                "sm_mixed": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 64], "font_type": "smooth", "font_size": "normal",
                    "text": u"Mixed \u6df7\u6392: FPS 60.0 | Scale 4.0x | \u8bbe\u7f6e Settings [OK]", "localize": False, "layer": 3,
                }
            },
            {
                "sm_large": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 96], "font_type": "smooth", "font_size": "large",
                    "text": u"Large Smooth \u5927\u53f7\u6587\u5b57", "localize": False, "layer": 3,
                }
            },
            {
                "sm_scaled": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 140], "font_type": "smooth", "font_size": "normal",
                    "font_scale_factor": 1.35, "shadow": True,
                    "text": u"Scale 1.35 + Shadow \u9634\u5f71\u6d4b\u8bd5", "localize": False, "layer": 3,
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "MSDF smooth font rendering ASCII, CJK, mixed text, large size, and fractional scale",
        "assertions": {"min_glyph_cmds": 60},
    }


def case_21_text_ttf_and_scales():
    ns = "atomic_21_text_ttf_and_scales"
    controls = [
        _caption("title", "21: TrueType (MinecraftSeven, MinecraftTen) + font_size & font_scale_factor", [2, 0]),
        _box("b_seven", [396, 102], [6, 16], controls=[
            {
                "seven_small": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 6], "font_type": "MinecraftSeven", "font_size": "small",
                    "text": "MinecraftSeven small (0.5x): 0123456789 ABCDEF", "localize": False, "layer": 3,
                }
            },
            {
                "seven_normal": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 18], "font_type": "MinecraftSeven", "font_size": "normal",
                    "text": "MinecraftSeven normal (1.0x): Play Realms Settings", "localize": False, "layer": 3,
                }
            },
            {
                "seven_large": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 36], "font_type": "MinecraftSeven", "font_size": "large",
                    "text": "Seven large (2.0x)", "localize": False, "layer": 3,
                }
            },
            {
                "seven_scale125": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 70], "font_type": "MinecraftSeven", "font_size": "normal",
                    "font_scale_factor": 1.25,
                    "text": "Seven factor=1.25", "localize": False, "layer": 3,
                }
            },
        ]),
        _box("b_ten", [396, 100], [6, 124], controls=[
            {
                "ten_normal": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 6], "font_type": "MinecraftTen", "font_size": "normal",
                    "text": "MINECRAFT TEN NORMAL 1.0X", "localize": False, "layer": 3,
                }
            },
            {
                "ten_large": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 24], "font_type": "MinecraftTen", "font_size": "large",
                    "text": "TEN LARGE 2X", "localize": False, "layer": 3,
                }
            },
            {
                "ten_xl": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 54], "font_type": "default", "font_size": "extra_large",
                    "font_scale_factor": 0.75,
                    "text": "XL*0.75", "localize": False, "layer": 3,
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "TrueType MinecraftSeven & MinecraftTen with small/normal/large/extra_large and font_scale_factor",
        "assertions": {"min_glyph_cmds": 50},
    }


def case_22_text_section_colors_28():
    ns = "atomic_22_text_section_colors_28"
    codes = [
        "0", "1", "2", "3", "4", "5", "6", "7",
        "8", "9", "a", "b", "c", "d", "e", "f",
        "g", "h", "i", "j", "m", "n", "p", "q",
        "s", "t", "u", "v",
    ]
    sec = u"\u00A7"
    controls = [_caption("title", "22: All 28 Section Color Codes (incl. NetEase overrides 7, g, v + r)", [2, 0])]
    swatch_controls = []
    for idx, ch in enumerate(codes):
        row = idx // 4
        col = idx % 4
        tag = " (NE)" if ch in ("7", "g", "v") else ""
        swatch_controls.append({
            "col_" + ch: {
                "type": "label",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [8 + col * 96, 8 + row * 22],
                "font_type": "default",
                "font_size": "normal",
                "text": sec + ch + u"Code " + ch + tag + sec + u"r.",
                "localize": False,
                "layer": 3,
            }
        })
    # Light gray backdrop card so §0 black is also legible!
    controls.append(_box("palette_card", [396, 174], [6, 18],
                         border_color=[0.55, 0.58, 0.65], fill_color=[0.24, 0.26, 0.30],
                         controls=swatch_controls))
    controls.append({
        "reset_chain": {
            "type": "label",
            "anchor_from": "top_left",
            "anchor_to": "top_left",
            "offset": [10, 200],
            "font_type": "default",
            "color": [0.40, 0.90, 0.85],
            "text": u"Base -> " + sec + u"7NE7 " + sec + u"gNEg " + sec + u"vNEv " + sec + u"rResetBackToBase",
            "localize": False,
            "layer": 4,
        }
    })
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "All 28 section color codes including NetEase 3.11 overrides (§7, §g, §v) and §r reset",
        "assertions": {"min_glyph_cmds": 120},
    }


def case_23_text_bold_italic_shadow():
    ns = "atomic_23_text_bold_italic_shadow"
    sec = u"\u00A7"
    controls = [
        _caption("title", "23: Bold (ASCII vs CJK), Italic, Shadow (1.0 vs 0.7692308) & Reset", [2, 0]),
        _box("card", [396, 200], [6, 18], controls=[
            {
                "row1": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [10, 10], "font_type": "default", "shadow": False,
                    "text": u"Normal | " + sec + u"lBold ASCII +1.0" + sec + u"r | " + sec + u"oItalic Shear" + sec + u"r",
                    "localize": False, "layer": 3,
                }
            },
            {
                "row2": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [10, 34], "font_type": "default", "shadow": False,
                    "text": u"\u666e\u901a | " + sec + u"l\u7c97\u4f53\u4e2d\u6587 +0.5" + sec + u"r | " + sec + u"o\u659c\u4f53\u4e2d\u6587" + sec + u"r",
                    "localize": False, "layer": 3,
                }
            },
            {
                "row3": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [10, 62], "font_type": "default", "shadow": True, "font_size": "large",
                    "text": sec + u"eShadow ASCII (1.0x)",
                    "localize": False, "layer": 3,
                }
            },
            {
                "row4": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [10, 96], "font_type": "default", "shadow": True, "font_size": "large",
                    "text": sec + u"b\u9634\u5f71\u4e2d\u6587 (0.769x)",
                    "localize": False, "layer": 3,
                }
            },
            {
                "row5": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [10, 134], "font_type": "default", "shadow": True,
                    "text": sec + u"c" + sec + u"l" + sec + u"oBold+Italic+Red+Shadow " + sec + u"aColorKeepsStyle" + sec + u"r Clean",
                    "localize": False, "layer": 3,
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "Bold ASCII/CJK shift, italic shear, ASCII vs Unicode shadow offset, and Bedrock color-keeps-style semantics",
        "assertions": {"min_glyph_cmds": 80},
    }


def case_24_text_alignment_and_locked():
    ns = "atomic_24_text_alignment_and_locked"
    controls = [
        _caption("title", "24: Text alignment (left/center/right) + locked_color & locked_alpha", [2, 0]),
        _box("box_left", [180, 56], [6, 18], controls=[{
            "lbl_left": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [172, 48], "font_type": "default",
                "text_alignment": "left",
                "text": "Left Line 1\nShort\nLonger Third Line",
                "localize": False, "layer": 3,
            }
        }]),
        _box("box_center", [180, 56], [6, 84], controls=[{
            "lbl_center": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [172, 48], "font_type": "default",
                "text_alignment": "center",
                "text": "Center Line 1\nShort\nLonger Third Line",
                "localize": False, "layer": 3,
            }
        }]),
        _box("box_right", [180, 56], [6, 150], controls=[{
            "lbl_right": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [172, 48], "font_type": "default",
                "text_alignment": "right",
                "text": "Right Line 1\nShort\nLonger Third Line",
                "localize": False, "layer": 3,
            }
        }]),
        _box("box_locked", [196, 188], [202, 18], controls=[
            {
                "lbl_enabled": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 12], "font_type": "default", "enabled": True,
                    "color": [0.95, 0.85, 0.30],
                    "locked_color": [0.40, 0.80, 0.90],
                    "locked_alpha": 0.65,
                    "text": "Enabled: uses color (yellow)",
                    "localize": False, "layer": 3,
                }
            },
            {
                "lbl_disabled_self": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 44], "font_type": "default", "enabled": False,
                    "color": [0.95, 0.85, 0.30],
                    "locked_color": [0.40, 0.80, 0.90],
                    "locked_alpha": 0.65,
                    "text": "Disabled: locked_color+alpha",
                    "localize": False, "layer": 3,
                }
            },
            {
                "disabled_parent": {
                    "type": "panel", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 84], "size": [180, 60], "enabled": False, "layer": 3,
                    "controls": [{
                        "lbl_inherited_disabled": {
                            "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                            "offset": [0, 0], "font_type": "default", "enabled": True,
                            "color": [1.0, 0.3, 0.3],
                            "locked_color": [0.75, 0.50, 0.95],
                            "locked_alpha": 0.55,
                            "text": "Inherited disabled parent",
                            "localize": False, "layer": 4,
                        }
                    }],
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "Left/center/right multiline alignment and disabled locked_color + locked_alpha (direct and inherited)",
        "assertions": {"min_glyph_cmds": 80},
    }


def case_25_text_wordwrap_cjk_western():
    ns = "atomic_25_text_wordwrap_cjk_western"
    controls = [
        _caption("title", "25: Word wrap (English, long token, CJK, explicit \\n, line_padding)", [2, 0]),
        _box("wrap_en", [118, 92], [6, 18], controls=[{
            "lbl_en": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [110, 84], "font_type": "default",
                "text": "Quick brown fox jumps over Supercalifragilisticexpialidocious end.",
                "localize": False, "layer": 3,
            }
        }]),
        _box("wrap_cjk", [118, 92], [134, 18], controls=[{
            "lbl_cjk": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [110, 84], "font_type": "default",
                "text": u"\u8fd9\u662f\u4e00\u6bb5\u6ca1\u6709\u7a7a\u683c\u7684\u4e2d\u6587\u81ea\u52a8\u6362\u884c\u6d4b\u8bd5\u6587\u672c\uff0c\u9a8c\u8bc1\u9010\u5b57\u62c6\u5206\u4e0e\u884c\u9ad8\u8ba1\u7b97\u3002",
                "localize": False, "layer": 3,
            }
        }]),
        _box("wrap_nl", [136, 92], [262, 18], controls=[{
            "lbl_nl": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [128, 84], "font_type": "default",
                "text": "Line 1\n\nLine 3 after blank\nLine 4",
                "localize": False, "layer": 3,
            }
        }]),
        _box("pad_0", [118, 92], [6, 120], controls=[{
            "lbl_p0": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [110, 84], "font_type": "default",
                "line_padding": 0.0,
                "text": "pad=0.0\nSecond\nThird\nFourth",
                "localize": False, "layer": 3,
            }
        }]),
        _box("pad_4", [118, 92], [134, 120], controls=[{
            "lbl_p4": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [110, 84], "font_type": "default",
                "line_padding": 4.0,
                "text": "pad=4.0\nSecond\nThird\nFourth",
                "localize": False, "layer": 3,
            }
        }]),
        _box("pad_neg", [136, 92], [262, 120], controls=[{
            "lbl_pn": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [128, 84], "font_type": "default",
                "line_padding": -1.0,
                "text": "pad=-1.0\nSecond\nThird\nFourth",
                "localize": False, "layer": 3,
            }
        }]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "English word wrapping, long unbroken token splitting, CJK char-by-char wrap, explicit newlines, and line_padding",
        "assertions": {"min_glyph_cmds": 90},
    }


def case_26_text_ellipsis_and_autoscale():
    ns = "atomic_26_text_ellipsis_and_autoscale"
    controls = [
        _caption("title", "26: Ellipsis truncation (...), hide_hyphen & auto_scale", [2, 0]),
        _caption("l1", "Single-line ellipsis (90x12)", [6, 16]),
        _box("ell_1", [98, 18], [6, 28], controls=[{
            "lbl_ell_1": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 3], "size": [90, 12], "font_type": "default",
                "text": "This text is way too long for ninety pixels",
                "localize": False, "layer": 3,
            }
        }]),
        _caption("l2", "Multi-line ellipsis (110x24)", [120, 16]),
        _box("ell_2", [118, 30], [120, 28], controls=[{
            "lbl_ell_2": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 3], "size": [110, 24], "font_type": "default",
                "text": "First line wraps cleanly onto second line then truncates with dots at the end.",
                "localize": False, "layer": 3,
            }
        }]),
        _caption("l3", "hide_hyphen: false vs true", [6, 66]),
        _box("hyp_f", [80, 48], [6, 78], controls=[{
            "lbl_hyp_f": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [72, 40], "font_type": "default",
                "hide_hyphen": False,
                "text": "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                "localize": False, "layer": 3,
            }
        }]),
        _box("hyp_t", [80, 48], [96, 78], controls=[{
            "lbl_hyp_t": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [72, 40], "font_type": "default",
                "hide_hyphen": True,
                "text": "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                "localize": False, "layer": 3,
            }
        }]),
        _caption("l4", "auto_scale: true (shrinks to fit 120x16)", [6, 138]),
        _box("as_box", [128, 24], [6, 150], controls=[{
            "lbl_autoscale": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [4, 4], "size": [120, 16], "font_type": "default",
                "auto_scale": True,
                "text": "AutoScaled Long Headline Fits Inside Box",
                "localize": False, "layer": 3,
            }
        }]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "Ellipsis truncation in fixed bboxes, hide_hyphen false/true, and auto_scale binary search",
        "assertions": {"min_glyph_cmds": 60},
    }


def case_27_text_default_autosize():
    ns = "atomic_27_text_default_autosize"
    controls = [
        _caption("title", "27: Text default autosize ([default, default] & [120px, default]) inside 100%c boxes", [2, 0]),
        _box("auto_1", ["100%c + 8px", "100%c + 8px"], [8, 20], border_color=[0.95, 0.45, 0.35], controls=[{
            "t1": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": ["default", "default"], "font_type": "default",
                "text": "Exact Auto Width & Height", "localize": False, "layer": 3,
            }
        }]),
        _box("auto_2", ["100%c + 8px", "100%c + 8px"], [8, 52], border_color=[0.35, 0.85, 0.45], controls=[{
            "t2": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": ["default", "default"], "font_type": "smooth",
                "text": u"Smooth \u81ea\u9002\u5e94\u5bbd\u9ad8 123", "localize": False, "layer": 3,
            }
        }]),
        _box("auto_wrap_h", ["100%c + 8px", "100%c + 8px"], [8, 92], border_color=[0.35, 0.60, 0.96], controls=[{
            "t3": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": [120, "default"], "font_type": "default",
                "text": "Fixed 120px width with default height grows vertically across multiple wrapped lines!",
                "localize": False, "layer": 3,
            }
        }]),
        _box("auto_wrap_cjk", ["100%c + 8px", "100%c + 8px"], [152, 92], border_color=[0.95, 0.80, 0.28], controls=[{
            "t4": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": [120, "default"], "font_type": "smooth",
                "text": u"\u56fa\u5b9a 120px \u5bbd\u5ea6\u7684\u4e2d\u6587\u81ea\u52a8\u6491\u5f00\u5916\u5c42 100%c \u8fb9\u6846\u9ad8\u5ea6\u6d4b\u8bd5\u3002",
                "localize": False, "layer": 3,
            }
        }]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "Text-driven layout sizing [default, default] and [120px, default] enclosed in 100%c bordered boxes",
        "assertions": {"min_sprite_cmds": 5, "min_glyph_cmds": 60},
    }


def case_28_text_thai_and_edge_cases():
    ns = "atomic_28_text_thai_and_edge_cases"
    sec = u"\u00A7"
    controls = [
        _caption("title", "28: Thai combining marks (U+0E31..0E4E), empty, spaces & color-only", [2, 0]),
        _box("thai_box", [396, 60], [6, 18], controls=[{
            "lbl_thai": {
                "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [8, 10], "font_type": "default", "font_size": "large",
                "text": u"\u0e01\u0e31\u0e49 \u0e19\u0e49\u0e33 \u0e44\u0e01\u0e48 \u0e17\u0e35\u0e48\u0e19\u0e35\u0e48 \u0e1c\u0e39\u0e49\u0e40\u0e25\u0e48\u0e19",
                "localize": False, "layer": 3,
            }
        }]),
        _box("edge_empty", ["100%c + 12px", "100%c + 8px"], [6, 90], border_color=[0.92, 0.35, 0.35], controls=[{
            "lbl_empty": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": ["default", "default"], "font_type": "default",
                "text": "", "localize": False, "layer": 3,
            }
        }]),
        _box("edge_spaces", ["100%c + 12px", "100%c + 8px"], [6, 122], border_color=[0.35, 0.85, 0.45], controls=[{
            "lbl_spaces": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": ["default", "default"], "font_type": "default",
                "text": "      ", "localize": False, "layer": 3,
            }
        }]),
        _box("edge_trail", ["100%c + 12px", "100%c + 8px"], [6, 154], border_color=[0.35, 0.60, 0.96], controls=[{
            "lbl_trail": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": ["default", "default"], "font_type": "default",
                "text": "Trail   ", "localize": False, "layer": 3,
            }
        }]),
        _box("edge_codes_only", ["100%c + 12px", "100%c + 8px"], [6, 186], border_color=[0.95, 0.80, 0.28], controls=[{
            "lbl_codes": {
                "type": "label", "anchor_from": "center", "anchor_to": "center",
                "size": ["default", "default"], "font_type": "default",
                "text": sec + u"a" + sec + u"l" + sec + u"o" + sec + u"r",
                "localize": False, "layer": 3,
            }
        }]),
    ]
    return _screen_doc(ns, controls), {
        "category": "fonts",
        "description": "Thai combining marks U+0E31..0E4E zero-width overlay, empty string, spaces, trailing spaces, color-codes-only",
        "assertions": {"min_glyph_cmds": 15},
    }


# =========================================================================
# Category 4: Interactive Widgets, Bindings, Animations & Sounds (29..40)
# =========================================================================

def case_29_button_4states_and_sound():
    ns = "atomic_29_button_4states_and_sound"
    def _btn_state(name, color, label_txt):
        return {
            name: {
                "type": "panel",
                "size": ["100%", "100%"],
                "controls": [
                    _solid("bg", ["100%", "100%"], color=color, layer=1),
                    _caption("txt", label_txt, [8, 12], layer=3),
                ],
            }
        }
    controls = [
        _caption("title", "29: Button 4 states (default/hover/pressed/locked) + sound_name/volume", [2, 0]),
        {
            "interactive_btn": {
                "type": "button",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [16, 26],
                "size": [140, 36],
                "layer": 3,
                "enabled": True,
                "default_control": "default",
                "hover_control": "hover",
                "pressed_control": "pressed",
                "locked_control": "locked",
                "sound_name": "random.click",
                "sound_volume": 0.85,
                "sound_pitch": 1.1,
                "button_mappings": [
                    {
                        "from_button_id": "button.menu_select",
                        "to_button_id": "#atomic_btn_press",
                        "mapping_type": "pressed",
                    }
                ],
                "controls": [
                    _btn_state("default", [0.28, 0.45, 0.72], "DEFAULT"),
                    _btn_state("hover", [0.35, 0.72, 0.45], "HOVER"),
                    _btn_state("pressed", [0.88, 0.42, 0.25], "PRESSED"),
                    _btn_state("locked", [0.35, 0.35, 0.38], "LOCKED"),
                ],
            }
        },
        {
            "locked_btn": {
                "type": "button",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [180, 26],
                "size": [140, 36],
                "layer": 3,
                "enabled": False,
                "default_control": "default",
                "hover_control": "hover",
                "pressed_control": "pressed",
                "locked_control": "locked",
                "controls": [
                    _btn_state("default", [0.28, 0.45, 0.72], "DEFAULT"),
                    _btn_state("hover", [0.35, 0.72, 0.45], "HOVER"),
                    _btn_state("pressed", [0.88, 0.42, 0.25], "PRESSED"),
                    _btn_state("locked", [0.38, 0.32, 0.42], "LOCKED (enabled:false)"),
                ],
            }
        },
    ]
    # Center of interactive_btn in logical coords: stage(4,4) + offset(16,26) + (70,18) = (90, 48)
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "ButtonComponent default/hover/pressed/locked visual states and SoundComponent click playback",
        "interactions": [
            {"op": "move_mouse", "logical_x": 90, "logical_y": 48},
            {"op": "settle", "frames": 1},
            {"op": "click", "logical_x": 90, "logical_y": 48},
            {"op": "move_mouse", "logical_x": 90, "logical_y": 48},
            {"op": "settle", "frames": 1},
        ],
        "assertions": {
            "min_sprite_cmds": 3,
            "expect_sounds": ["random.click"],
        },
    }


def case_30_toggle_8states_and_radio():
    ns = "atomic_30_toggle_8states_and_radio"
    def _state(name, color, txt):
        return {
            name: {
                "type": "panel",
                "size": ["100%", "100%"],
                "controls": [
                    _solid("bg", ["100%", "100%"], color=color, layer=1),
                    _caption("lbl", txt, [4, 10], layer=3),
                ],
            }
        }
    def _make_toggle(name, offset, size, toggle_name, default_state=False,
                     enabled=True, radio=False, idx=0):
        return {
            name: {
                "type": "toggle",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": offset,
                "size": size,
                "layer": 3,
                "enabled": enabled,
                "toggle_name": toggle_name,
                "toggle_default_state": default_state,
                "radio_toggle_group": radio,
                "toggle_group_forced_index": idx if radio else -1,
                "checked_control": "checked",
                "unchecked_control": "unchecked",
                "checked_hover_control": "checked_hover",
                "unchecked_hover_control": "unchecked_hover",
                "checked_locked_control": "checked_locked",
                "unchecked_locked_control": "unchecked_locked",
                "checked_locked_hover_control": "checked_locked_hover",
                "unchecked_locked_hover_control": "unchecked_locked_hover",
                "button_mappings": [
                    {
                        "from_button_id": "button.menu_select",
                        "to_button_id": "button.menu_select",
                        "mapping_type": "pressed",
                    }
                ],
                "controls": [
                    _state("unchecked", [0.30, 0.34, 0.42], "OFF"),
                    _state("checked", [0.24, 0.72, 0.40], "ON"),
                    _state("unchecked_hover", [0.42, 0.50, 0.65], "OFF+HOV"),
                    _state("checked_hover", [0.35, 0.88, 0.52], "ON+HOV"),
                    _state("unchecked_locked", [0.22, 0.22, 0.24], "OFF+LCK"),
                    _state("checked_locked", [0.22, 0.42, 0.28], "ON+LCK"),
                    _state("unchecked_locked_hover", [0.28, 0.26, 0.30], "OFF+LH"),
                    _state("checked_locked_hover", [0.28, 0.50, 0.35], "ON+LH"),
                ],
            }
        }
    controls = [
        _caption("title", "30: Toggle 8-state visuals + locked + 3-way radio_toggle_group", [2, 0]),
        _make_toggle("standalone_toggle", [12, 24], [96, 32], "atomic_solo", default_state=False),
        _make_toggle("locked_off", [124, 24], [96, 32], "atomic_lck1", default_state=False, enabled=False),
        _make_toggle("locked_on", [236, 24], [96, 32], "atomic_lck2", default_state=True, enabled=False),
        _caption("rlbl", "Radio group (clicking R2 clears R1):", [12, 74]),
        _make_toggle("radio_0", [12, 90], [88, 32], "atomic_radio", default_state=True, radio=True, idx=0),
        _make_toggle("radio_1", [112, 90], [88, 32], "atomic_radio", default_state=False, radio=True, idx=1),
        _make_toggle("radio_2", [212, 90], [88, 32], "atomic_radio", default_state=False, radio=True, idx=2),
    ]
    # Click standalone_toggle (4+12+48=64, 4+24+16=44) and radio_1 (4+112+44=160, 4+90+16=110)
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "ToggleComponent 8 visual states, locked states, and mutually exclusive radio_toggle_group",
        "interactions": [
            {"op": "click", "logical_x": 64, "logical_y": 44},
            {"op": "click", "logical_x": 160, "logical_y": 110},
            {"op": "settle", "frames": 2},
        ],
        "assertions": {"min_sprite_cmds": 6},
    }


def case_31_dropdown_open_close():
    ns = "atomic_31_dropdown_open_close"
    controls = [
        _caption("title", "31: DropdownComponent closed -> open -> outside dismiss", [2, 0]),
        {
            "dd_area": {
                "type": "panel",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [12, 22],
                "size": [380, 188],
                "layer": 2,
                "controls": [
                    _box("area_bg", ["100%", "100%"], [0, 0], layer=0),
                    {
                        "dd_toggle": {
                            "type": "dropdown",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [14, 14],
                            "size": [148, 28],
                            "layer": 4,
                            "dropdown_name": "atomic_dd",
                            "toggle_name": "atomic_dd",
                            "dropdown_content_control": "dd_content",
                            "dropdown_area": "dd_area",
                            "checked_control": "open_face",
                            "unchecked_control": "closed_face",
                            "button_mappings": [
                                {
                                    "from_button_id": "button.menu_select",
                                    "to_button_id": "button.menu_select",
                                    "mapping_type": "pressed",
                                }
                            ],
                            "controls": [
                                {
                                    "closed_face": {
                                        "type": "panel", "size": ["100%", "100%"],
                                        "controls": [
                                            _solid("bg", ["100%", "100%"], color=[0.26, 0.42, 0.68], layer=1),
                                            _caption("t", "Dropdown [Closed v]", [8, 8], layer=3),
                                        ],
                                    }
                                },
                                {
                                    "open_face": {
                                        "type": "panel", "size": ["100%", "100%"],
                                        "controls": [
                                            _solid("bg", ["100%", "100%"], color=[0.24, 0.68, 0.42], layer=1),
                                            _caption("t", "Dropdown [Open ^]", [8, 8], layer=3),
                                        ],
                                    }
                                },
                            ],
                        }
                    },
                    {
                        "dd_content": {
                            "type": "input_panel",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [14, 44],
                            "size": [148, 84],
                            "layer": 20,
                            "modal": True,
                            "bindings": [
                                {
                                    "binding_type": "view",
                                    "source_control_name": "dd_toggle",
                                    "resolve_sibling_scope": True,
                                    "source_property_name": "#toggle_state",
                                    "target_property_name": "#visible",
                                }
                            ],
                            "controls": [
                                _box("menu_bg", ["100%", "100%"], [0, 0],
                                     border_color=[0.95, 0.80, 0.30], fill_color=[0.18, 0.22, 0.28], layer=1),
                                _caption("opt1", "Option Alpha", [8, 10], layer=4),
                                _caption("opt2", "Option Beta", [8, 34], layer=4),
                                _caption("opt3", "Option Gamma", [8, 58], layer=4),
                            ],
                        }
                    },
                ],
            }
        },
    ]
    # Toggle center: stage(4,4) + area(12,22) + toggle(14,14) + (74,14) = (104, 54)
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "DropdownComponent with sibling ToggleComponent opening dropdown_content and clamping inside dropdown_area",
        "interactions": [
            {"op": "click", "logical_x": 104, "logical_y": 54},
            {"op": "settle", "frames": 2},
        ],
        "assertions": {"min_sprite_cmds": 5},
    }


def case_32_slider_horiz_vert_stepped():
    ns = "atomic_32_slider_horiz_vert_stepped"
    def _slider(name, offset, size, direction="horizontal", steps=1, inverted=False, init_val=0.5):
        return {
            name: {
                "type": "slider",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": offset,
                "size": size,
                "layer": 3,
                "slider_name": name,
                "slider_track_button": "button.menu_select",
                "slider_direction": direction,
                "slider_steps": steps,
                "slider_inverted": inverted,
                "slider_box_control": "thumb",
                "background_control": "track_bg",
                "progress_control": "track_fill",
                "property_bag": {
                    "#slider_steps": steps,
                    "#slider_value": init_val,
                },
                "controls": [
                    _solid("track_bg", ["100%", "100%"], color=[0.26, 0.28, 0.34], layer=1),
                    _solid("track_fill", ["100%", "100%"], color=[0.25, 0.78, 0.45], layer=2, extra={
                        "clip_direction": "left" if direction == "horizontal" else "down",
                        "clip_ratio": 0.5,
                    }),
                    {
                        "thumb": {
                            "type": "slider_box",
                            "size": [12, 20] if direction == "horizontal" else [20, 12],
                            "layer": 4,
                            "default_control": "d",
                            "hover_control": "h",
                            "controls": [
                                _solid("d", ["100%", "100%"], color=[0.92, 0.94, 0.98], layer=1),
                                _solid("h", ["100%", "100%"], color=[0.98, 0.85, 0.30], layer=1),
                            ],
                        }
                    },
                ],
            }
        }
    controls = [
        _caption("title", "32: Slider continuous, stepped (5), vertical & inverted", [2, 0]),
        _caption("l1", "Continuous horizontal (0.65)", [12, 20]),
        _slider("sl_cont", [12, 34], [210, 12], "horizontal", steps=1, init_val=0.65),
        _caption("l2", "Stepped horizontal (steps=5, val=3)", [12, 70]),
        _slider("sl_step", [12, 84], [210, 12], "horizontal", steps=5, init_val=3.0),
        _caption("l3", "Inverted continuous horizontal (0.3)", [12, 120]),
        _slider("sl_inv", [12, 134], [210, 12], "horizontal", steps=1, inverted=True, init_val=0.3),
        _caption("l4", "Vertical (0.4)", [280, 20]),
        _slider("sl_vert", [296, 36], [12, 150], "vertical", steps=1, init_val=0.4),
    ]
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "Horizontal continuous, stepped (5 steps), inverted, and vertical SliderComponent",
        "interactions": [
            {"op": "set_slider", "path": "/stage/sl_cont", "value": 0.75},
            {"op": "set_slider", "path": "/stage/sl_step", "value": 3.0},
            {"op": "settle", "frames": 2},
        ],
        "assertions": {"min_sprite_cmds": 12},
    }


def case_33_text_edit_states():
    ns = "atomic_33_text_edit_states"
    def _edit_box(name, offset, size, placeholder, max_len=32, text_type="ExtendedASCII"):
        return {
            name: {
                "type": "edit_box",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": offset,
                "size": size,
                "layer": 3,
                "text_box_name": name,
                "max_length": max_len,
                "text_type": text_type,
                "enabled_newline": False,
                "text_control": "edit_text",
                "place_holder_control": "placeholder_text",
                "button_mappings": [
                    {
                        "from_button_id": "button.menu_select",
                        "to_button_id": "button.menu_select",
                        "mapping_type": "pressed",
                    }
                ],
                "controls": [
                    _box("bg", ["100%", "100%"], [0, 0],
                         border_color=[0.45, 0.65, 0.92], fill_color=[0.12, 0.14, 0.18], layer=1),
                    {
                        "edit_text": {
                            "type": "label", "anchor_from": "left_middle", "anchor_to": "left_middle",
                            "offset": [6, 0], "size": ["100% - 12px", "default"],
                            "font_type": "default", "color": [0.95, 0.96, 0.98],
                            "text": "", "localize": False, "layer": 3,
                        }
                    },
                    {
                        "placeholder_text": {
                            "type": "label", "anchor_from": "left_middle", "anchor_to": "left_middle",
                            "offset": [6, 0], "size": ["100% - 12px", "default"],
                            "font_type": "default", "color": [0.52, 0.56, 0.64],
                            "text": placeholder, "localize": False, "layer": 3,
                        }
                    },
                ],
            }
        }
    controls = [
        _caption("title", "33: TextEditComponent placeholder, #text_edit_selected, max_length & NumberChars", [2, 0]),
        _caption("l1", "Standard EditBox (max_length=32):", [10, 18]),
        _edit_box("edit_main", [10, 32], [220, 26], "Type text here...", max_len=32, text_type="ExtendedASCII"),
        _solid("selected_badge", [92, 26], [242, 32], [0.25, 0.85, 0.45], layer=4, extra={
            "bindings": [
                {
                    "binding_type": "view",
                    "source_control_name": "edit_main",
                    "resolve_sibling_scope": True,
                    "source_property_name": "#text_edit_selected",
                    "target_property_name": "#visible",
                }
            ],
        }),
        _caption("l2", "Max length 8:", [10, 74]),
        _edit_box("edit_max8", [10, 88], [220, 26], "Max 8 chars...", max_len=8, text_type="ExtendedASCII"),
        _caption("l3", "NumberChars only:", [10, 130]),
        _edit_box("edit_nums", [10, 144], [220, 26], "0-9 only...", max_len=12, text_type="NumberChars"),
    ]
    # Click edit_main at logical (4+10+60=74, 4+32+13=49), type "Hello123"
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "TextEditComponent placeholder visibility, #text_edit_selected binding, max_length, and NumberChars",
        "interactions": [
            {"op": "click", "logical_x": 74, "logical_y": 49},
            {"op": "key_text", "text": "Hello123"},
            {"op": "set_edit_text", "path": "/stage/edit_max8", "text": "12345678"},
            {"op": "set_edit_text", "path": "/stage/edit_nums", "text": "42901"},
            {"op": "settle", "frames": 2},
        ],
        "assertions": {"min_glyph_cmds": 20},
    }


def case_34_scroll_view_mouse_touch():
    ns = "atomic_34_scroll_view_mouse_touch"
    rows = []
    for i in range(12):
        c = ANCHOR_COLORS_9[i % 9]
        rows.append(_box("row_%02d" % i, ["100%", 26], border_color=c, fill_color=[c[0] * 0.25, c[1] * 0.25, c[2] * 0.25], controls=[
            _caption("r_lbl", "Scroll Row #%02d (26px tall)" % i, [8, 8], layer=4),
        ], layer=3))
    controls = [
        _caption("title", "34: ScrollViewComponent PC wheel/thumb vs Touch drag + 1/8px quantization", [2, 0]),
        {
            "main_scroll": {
                "type": "scroll_view",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [12, 20],
                "size": [240, 180],
                "layer": 3,
                "scroll_view_port": "viewport",
                "scroll_content": "content_stack",
                "scrollbar_track": "sb_track",
                "scrollbar_box": "sb_thumb",
                "scroll_box_and_track_panel": "sb_panel",
                "scroll_speed": 12.0,
                "gesture_control_enabled": True,
                "scrollbar_always_visible": True,
                "controls": [
                    _box("sv_border", ["100%", "100%"], [0, 0], layer=0),
                    {
                        "viewport": {
                            "type": "panel",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [4, 4],
                            "size": [220, 172],
                            "clips_children": True,
                            "enable_scissor_test": True,
                            "layer": 2,
                            "controls": [
                                {
                                    "content_stack": {
                                        "type": "stack_panel",
                                        "orientation": "vertical",
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left",
                                        "size": ["100%", "100%c"],
                                        "layer": 3,
                                        "controls": rows,
                                    }
                                }
                            ],
                        }
                    },
                    {
                        "sb_panel": {
                            "type": "panel",
                            "anchor_from": "top_right",
                            "anchor_to": "top_right",
                            "offset": [-3, 4],
                            "size": [10, 172],
                            "layer": 4,
                            "controls": [
                                _solid("sb_track", ["100%", "100%"], color=[0.20, 0.22, 0.26], layer=1),
                                _solid("sb_thumb", ["100%", 40], color=[0.78, 0.84, 0.94], layer=2, extra={
                                    "draggable": "vertical",
                                    "contained": True,
                                }),
                            ],
                        }
                    },
                ],
            }
        },
    ]
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "ScrollViewComponent with 12-row vertical stack, scrollbar thumb sizing, wheel scroll, and 1/8px quantization",
        "interactions": [
            {"op": "wheel", "logical_x": 110, "logical_y": 110, "delta_y": -3.0},
            {"op": "set_scroll", "path": "/stage/main_scroll", "pos": 43.375},
            {"op": "settle", "frames": 3},
        ],
        "assertions": {"min_sprite_cmds": 12, "min_glyph_cmds": 20},
    }


def case_35_databinding_view_expr():
    ns = "atomic_35_databinding_view_expr"
    controls = [
        _caption("title", "35: DataBinding view exprs (not, =, +, >, and) + resolve_sibling_scope", [2, 0]),
        {
            "state_source": {
                "type": "panel",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [10, 20],
                "size": [10, 10],
                "property_bag": {
                    "#text_edit_selected": False,
                    "#item_name": "",
                    "#val_a": 7,
                    "#val_b": 6,
                    "#flag_a": True,
                    "#flag_b": False,
                },
            }
        },
        # 1) (not #text_edit_selected) -> true (green visible box)
        _box("expr_not", [180, 36], [10, 22], border_color=[0.30, 0.88, 0.45], controls=[
            _caption("lbl", "(not #text_edit_selected) == true", [6, 12], layer=4),
        ], extra={
            "bindings": [{
                "binding_type": "view",
                "source_control_name": "state_source",
                "resolve_sibling_scope": True,
                "source_property_name": "(not #text_edit_selected)",
                "target_property_name": "#visible",
            }],
        }),
        # 2) (#item_name = '') -> true (cyan visible box)
        _box("expr_eq_empty", [180, 36], [10, 68], border_color=[0.30, 0.85, 0.92], controls=[
            _caption("lbl", "(#item_name = '') == true", [6, 12], layer=4),
        ], extra={
            "bindings": [{
                "binding_type": "view",
                "source_control_name": "state_source",
                "resolve_sibling_scope": True,
                "source_property_name": "(#item_name = '')",
                "target_property_name": "#visible",
            }],
        }),
        # 3) ((#val_a + #val_b) > 10) -> 13 > 10 -> true (gold visible box)
        _box("expr_arith", [180, 36], [10, 114], border_color=[0.95, 0.80, 0.28], controls=[
            _caption("lbl", "((#val_a + #val_b) > 10) == true", [6, 12], layer=4),
        ], extra={
            "bindings": [{
                "binding_type": "view",
                "source_control_name": "state_source",
                "resolve_sibling_scope": True,
                "source_property_name": "((#val_a + #val_b) > 10)",
                "target_property_name": "#visible",
            }],
        }),
        # 4) (#flag_a and #flag_b) -> false (red box MUST be hidden!)
        _box("expr_hidden", [180, 36], [210, 22], border_color=[0.95, 0.25, 0.25], fill_color=[0.65, 0.12, 0.12], controls=[
            _caption("lbl", "MUST BE HIDDEN", [6, 12], layer=4),
        ], extra={
            "bindings": [{
                "binding_type": "view",
                "source_control_name": "state_source",
                "resolve_sibling_scope": True,
                "source_property_name": "(#flag_a and #flag_b)",
                "target_property_name": "#visible",
            }],
        }),
        # 5) (#flag_a and (not #flag_b)) -> true (purple visible box)
        _box("expr_bool", [180, 36], [210, 68], border_color=[0.75, 0.42, 0.96], controls=[
            _caption("lbl", "(#flag_a and (not #flag_b)) == true", [6, 12], layer=4),
        ], extra={
            "bindings": [{
                "binding_type": "view",
                "source_control_name": "state_source",
                "resolve_sibling_scope": True,
                "source_property_name": "(#flag_a and (not #flag_b))",
                "target_property_name": "#visible",
            }],
        }),
    ]
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "DataBinding view expressions with resolve_sibling_scope, boolean not/and, equality, and arithmetic >",
        "assertions": {"min_sprite_cmds": 8, "min_glyph_cmds": 20},
    }


def case_36_databinding_global_collection():
    ns = "atomic_36_databinding_global_collection"
    controls = [
        _caption("title", "36: DataBinding global #bindings + collection_panel items", [2, 0]),
        _box("global_card", [380, 52], [10, 18], controls=[
            {
                "bound_title": {
                    "type": "label", "anchor_from": "top_left", "anchor_to": "top_left",
                    "offset": [8, 8], "font_type": "default", "text": "#atomic_title",
                    "localize": False, "layer": 4,
                    "bindings": [{
                        "binding_type": "global",
                        "binding_name": "#atomic_title",
                    }],
                }
            },
            _solid("bound_badge", [86, 20], [280, 16], [1.0, 1.0, 1.0], layer=4, extra={
                "bindings": [
                    {
                        "binding_type": "global",
                        "binding_name": "#atomic_show_badge",
                        "binding_name_override": "#visible",
                    },
                    {
                        "binding_type": "global",
                        "binding_name": "#atomic_tint",
                        "binding_name_override": "#color",
                    },
                ],
            }),
        ]),
        _box("coll_card", [380, 128], [10, 82], controls=[
            _caption("clbl", "Collection panel (atomic_items):", [8, 6], layer=4),
            {
                "coll_stack": {
                    "type": "stack_panel",
                    "orientation": "vertical",
                    "collection_name": "atomic_items",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [8, 22],
                    "size": [364, 96],
                    "layer": 3,
                    "controls": [
                        {
                            "item_0": {
                                "type": "panel", "size": ["100%", 26], "collection_index": 0,
                                "controls": [
                                    _solid("bg", ["100%", 22], color=[0.24, 0.32, 0.46], layer=1),
                                    {
                                        "lbl": {
                                            "type": "label", "anchor_from": "left_middle", "anchor_to": "left_middle",
                                            "offset": [8, 0], "font_type": "default", "text": "#item_label",
                                            "localize": False, "layer": 3,
                                            "bindings": [{
                                                "binding_type": "collection",
                                                "binding_collection_name": "atomic_items",
                                                "binding_name": "#item_label",
                                            }],
                                        }
                                    },
                                ],
                            }
                        },
                        {
                            "item_1": {
                                "type": "panel", "size": ["100%", 26], "collection_index": 1,
                                "controls": [
                                    _solid("bg", ["100%", 22], color=[0.28, 0.42, 0.34], layer=1),
                                    {
                                        "lbl": {
                                            "type": "label", "anchor_from": "left_middle", "anchor_to": "left_middle",
                                            "offset": [8, 0], "font_type": "default", "text": "#item_label",
                                            "localize": False, "layer": 3,
                                            "bindings": [{
                                                "binding_type": "collection",
                                                "binding_collection_name": "atomic_items",
                                                "binding_name": "#item_label",
                                            }],
                                        }
                                    },
                                ],
                            }
                        },
                    ],
                }
            },
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "Global #bindings (#atomic_title, #atomic_show_badge, #atomic_tint) and collection bindings",
        "global_bindings": {
            "#atomic_title": "Global Bound Title OK",
            "#atomic_show_badge": True,
            "#atomic_tint": [0.25, 0.90, 0.55, 1.0],
        },
        "assertions": {"min_sprite_cmds": 6, "min_glyph_cmds": 15},
    }


def case_37_anim_keyframes_easings():
    ns = "atomic_37_anim_keyframes_easings"
    extra_defs = [
        ("anim_offset_linear", {
            "anim_type": "offset", "duration": 1.0, "easing": "linear",
            "from": [12, 26], "to": [280, 26],
        }),
        ("anim_offset_spring", {
            "anim_type": "offset", "duration": 1.0, "easing": "spring",
            "from": [12, 60], "to": [280, 60],
        }),
        ("anim_size_cubic", {
            "anim_type": "size", "duration": 1.0, "easing": "in_out_cubic",
            "from": [32, 22], "to": [180, 22],
        }),
        ("anim_alpha_bounce", {
            "anim_type": "alpha", "duration": 1.0, "easing": "out_bounce",
            "from": 0.15, "to": 1.0,
        }),
        ("anim_color_elastic", {
            "anim_type": "color", "duration": 1.0, "easing": "out_elastic",
            "from": [0.95, 0.25, 0.25, 1.0], "to": [0.25, 0.85, 0.95, 1.0],
        }),
        ("anim_uv_linear", {
            "anim_type": "uv", "duration": 1.0, "easing": "linear",
            "from": [0, 0], "to": [16, 0],
        }),
    ]
    controls = [
        _caption("title", "37: Animations (offset/size/alpha/color/uv) across 5 easings", [2, 0]),
        _solid("bar_linear", [48, 22], color=[0.95, 0.35, 0.35], layer=3, extra={
            "offset": "@" + ns + ".anim_offset_linear",
        }),
        _solid("bar_spring", [48, 22], color=[0.30, 0.85, 0.45], layer=3, extra={
            "offset": "@" + ns + ".anim_offset_spring",
        }),
        _solid("bar_cubic_size", "@" + ns + ".anim_size_cubic", [12, 94], [0.35, 0.60, 0.96], layer=3),
        _solid("bar_bounce_alpha", [140, 22], [12, 128], [0.95, 0.82, 0.25], layer=3, extra={
            "alpha": "@" + ns + ".anim_alpha_bounce",
        }),
        _solid("bar_elastic_color", [140, 22], [12, 162], layer=3, extra={
            "color": "@" + ns + ".anim_color_elastic",
        }),
        {
            "bar_uv_scroll": {
                "type": "image",
                "texture": "textures/atomic/flipbook_4frames_64x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [220, 128],
                "size": [56, 56],
                "uv": "@" + ns + ".anim_uv_linear",
                "uv_size": [16, 16],
                "layer": 3,
            }
        },
    ]
    return _screen_doc(ns, controls, extra_defs=extra_defs), {
        "category": "animations",
        "description": "UIAnimation offset/size/alpha/color/uv across linear, spring, in_out_cubic, out_bounce, out_elastic",
        "interactions": [
            {"op": "settle", "frames": 30, "dt": 1.0 / 60.0},
        ],
        "assertions": {"min_sprite_cmds": 7},
    }


def case_38_anim_flipbook_and_chain():
    ns = "atomic_38_anim_flipbook_and_chain"
    extra_defs = [
        ("anim_flip4", {
            "anim_type": "flip_book",
            "initial_uv": [0, 0],
            "frame_count": 4,
            "frame_step": 16,
            "fps": 4.0,
            "looping": True,
        }),
        ("chain_step1", {
            "anim_type": "offset",
            "duration": 0.25,
            "easing": "linear",
            "from": [16, 110],
            "to": [140, 110],
            "next": "@" + ns + ".chain_step2",
        }),
        ("chain_step2", {
            "anim_type": "wait",
            "duration": 0.15,
            "next": "@" + ns + ".chain_step3",
        }),
        ("chain_step3", {
            "anim_type": "offset",
            "duration": 0.25,
            "easing": "out_quad",
            "from": [140, 110],
            "to": [260, 110],
        }),
        ("anim_destroy_self", {
            "anim_type": "alpha",
            "duration": 0.20,
            "from": 1.0,
            "to": 0.0,
            "destroy_at_end": "ephemeral_toast",
        }),
    ]
    controls = [
        _caption("title", "38: flip_book UV stepping + next chain + destroy_at_end", [2, 0]),
        {
            "flip_sprite": {
                "type": "image",
                "texture": "textures/atomic/flipbook_4frames_64x16",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [16, 26],
                "size": [64, 64],
                "uv": "@" + ns + ".anim_flip4",
                "uv_size": [16, 16],
                "layer": 3,
            }
        },
        _solid("chained_mover", [56, 32], color=[0.30, 0.85, 0.90], layer=3, extra={
            "offset": "@" + ns + ".chain_step1",
        }),
        {
            "ephemeral_toast": {
                "type": "panel",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [16, 164],
                "size": [140, 32],
                "layer": 3,
                "alpha": "@" + ns + ".anim_destroy_self",
                "controls": [
                    _solid("bg", ["100%", "100%"], color=[0.92, 0.32, 0.32], layer=1),
                    _caption("txt", "Destroys at 0.20s", [8, 10], layer=3),
                ],
            }
        },
    ]
    return _screen_doc(ns, controls, extra_defs=extra_defs), {
        "category": "animations",
        "description": "flip_book 4-frame UV animation, multi-hop next chain (offset->wait->offset), and destroy_at_end",
        "interactions": [
            {"op": "settle", "frames": 36, "dt": 1.0 / 60.0},
        ],
        "assertions": {"min_sprite_cmds": 3},
    }


def case_39_modal_layering_and_zorder():
    ns = "atomic_39_modal_layering_and_zorder"
    controls = [
        _caption("title", "39: Cumulative layer z-order, consume_event & modal:true blocker", [2, 0]),
        # Cumulative layer stack (1 -> 5 -> 10)
        {
            "layer_base": {
                "type": "panel", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [16, 26], "size": [160, 120], "layer": 1,
                "controls": [
                    _solid("z_low", [90, 70], [0, 0], [0.90, 0.30, 0.30], layer=1),
                    _solid("z_mid", [90, 70], [30, 22], [0.30, 0.85, 0.45], layer=5),
                    _solid("z_high", [90, 70], [60, 44], [0.30, 0.58, 0.96], layer=10),
                ],
            }
        },
        # Lower background button blocked by modal overlay
        {
            "bg_btn": {
                "type": "button", "anchor_from": "top_left", "anchor_to": "top_left",
                "offset": [16, 166], "size": [140, 34], "layer": 2,
                "default_control": "d", "hover_control": "h", "pressed_control": "p",
                "sound_name": "random.burp",
                "button_mappings": [{
                    "from_button_id": "button.menu_select",
                    "to_button_id": "#bg_click",
                    "mapping_type": "pressed",
                    "consume_event": True,
                }],
                "controls": [
                    _solid("d", ["100%", "100%"], color=[0.42, 0.25, 0.25], layer=1),
                    _solid("h", ["100%", "100%"], color=[0.95, 0.20, 0.20], layer=1),
                    _solid("p", ["100%", "100%"], color=[1.0, 0.0, 0.0], layer=1),
                ],
            }
        },
        # Modal overlay panel at layer 20
        {
            "modal_dialog": {
                "type": "input_panel",
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "offset": [206, 36],
                "size": [188, 154],
                "layer": 20,
                "modal": True,
                "controls": [
                    _box("dlg_bg", ["100%", "100%"], [0, 0],
                         border_color=[0.95, 0.80, 0.28], fill_color=[0.18, 0.20, 0.26], layer=1),
                    _caption("dlg_title", "MODAL (layer 20)", [12, 12], layer=4),
                    {
                        "modal_ok_btn": {
                            "type": "button", "anchor_from": "top_left", "anchor_to": "top_left",
                            "offset": [24, 56], "size": [140, 36], "layer": 5,
                            "default_control": "d", "hover_control": "h", "pressed_control": "p",
                            "sound_name": "random.click",
                            "button_mappings": [{
                                "from_button_id": "button.menu_select",
                                "to_button_id": "#modal_ok",
                                "mapping_type": "pressed",
                                "consume_event": True,
                            }],
                            "controls": [
                                _solid("d", ["100%", "100%"], color=[0.26, 0.68, 0.40], layer=1),
                                _solid("h", ["100%", "100%"], color=[0.35, 0.88, 0.55], layer=1),
                                _solid("p", ["100%", "100%"], color=[0.95, 0.78, 0.25], layer=1),
                            ],
                        }
                    },
                ],
            }
        },
    ]
    # Try clicking blocked bg_btn (86, 187) then modal_ok_btn (4+206+24+70=304, 4+36+56+18=114)
    return _screen_doc(ns, controls), {
        "category": "interactive",
        "description": "Cumulative layer z-order, consume_event, and modal:true blocking lower-layer clicks",
        "interactions": [
            {"op": "click", "logical_x": 86, "logical_y": 187},
            {"op": "click", "logical_x": 304, "logical_y": 114},
            {"op": "settle", "frames": 2},
        ],
        "assertions": {
            "min_sprite_cmds": 7,
            "expect_sounds": ["random.click"],
            "forbid_sounds": ["random.burp"],
        },
    }


def case_40_excluded_custom_masks():
    ns = "atomic_40_excluded_custom_masks"
    controls = [
        _caption("title", "40: Custom renderers (inventory_item & netease_paper_doll) + excluded_masks", [2, 0]),
        _box("row_host", [396, 188], [6, 20], controls=[
            {
                "mixed_stack": {
                    "type": "stack_panel",
                    "orientation": "horizontal",
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "offset": [10, 14],
                    "size": [376, 156],
                    "layer": 3,
                    "controls": [
                        _box("left_2d", [92, 120], controls=[
                            _caption("l1", "2D Left", [10, 10], layer=4),
                            _solid("swatch", [64, 64], [14, 32], [0.35, 0.85, 0.45], layer=3),
                        ], layer=3),
                        _box("item_frame", [72, 72], border_color=[0.95, 0.78, 0.25], controls=[
                            {
                                "custom_item": {
                                    "type": "custom",
                                    "renderer": "inventory_item_renderer",
                                    "anchor_from": "center",
                                    "anchor_to": "center",
                                    "size": [56, 56],
                                    "layer": 4,
                                    "property_bag": {
                                        "#item_id_aux": 17694720,
                                    },
                                }
                            }
                        ], layer=3),
                        _box("doll_frame", [112, 140], border_color=[0.92, 0.35, 0.85], controls=[
                            {
                                "custom_doll": {
                                    "type": "custom",
                                    "renderer": "netease_paper_doll_renderer",
                                    "anchor_from": "center",
                                    "anchor_to": "center",
                                    "size": [96, 124],
                                    "init_rot_y": 25.0,
                                    "rotation": "none",
                                    "screen_scale": 1.0,
                                    "layer": 4,
                                }
                            }
                        ], layer=3),
                        _box("right_2d", ["fill", 120], controls=[
                            _caption("l2", "2D Fill Right", [8, 10], layer=4),
                            _solid("swatch2", ["100% - 16px", 64], [8, 32], [0.35, 0.58, 0.96], layer=3),
                        ], layer=3),
                    ],
                }
            }
        ]),
    ]
    return _screen_doc(ns, controls), {
        "category": "custom_masks",
        "description": "inventory_item_renderer and netease_paper_doll_renderer layout participation and excluded_masks emission",
        "assertions": {
            "min_sprite_cmds": 10,
            "expect_excluded_masks": 2,
        },
    }


ALL_CASES = [
    ("atomic_01_anchors_9x9", case_01_anchors_9x9),
    ("atomic_02_size_percent_px", case_02_size_percent_px),
    ("atomic_03_size_c_cm_sm", case_03_size_c_cm_sm),
    ("atomic_04_min_max_contained", case_04_min_max_contained),
    ("atomic_05_stack_panel_basic", case_05_stack_panel_basic),
    ("atomic_06_stack_panel_anchors_priority", case_06_stack_panel_anchors_priority),
    ("atomic_07_grid_basic_rescale", case_07_grid_basic_rescale),
    ("atomic_08_factory_and_nested_clip", case_08_factory_and_nested_clip),
    ("atomic_09_sprite_nearest_vs_bilinear", case_09_sprite_nearest_vs_bilinear),
    ("atomic_10_sprite_grayscale", case_10_sprite_grayscale),
    ("atomic_11_nineslice_bedrock_scalar_and_4side", case_11_nineslice_bedrock_scalar_and_4side),
    ("atomic_12_nineslice_netease_old", case_12_nineslice_netease_old),
    ("atomic_13_nineslice_sidecar_json", case_13_nineslice_sidecar_json),
    ("atomic_14_clip_all_directions", case_14_clip_all_directions),
    ("atomic_15_fill_and_keep_ratio", case_15_fill_and_keep_ratio),
    ("atomic_16_tiled_modes", case_16_tiled_modes),
    ("atomic_17_rotate_angles_pivots", case_17_rotate_angles_pivots),
    ("atomic_18_subpixel_snap_stress", case_18_subpixel_snap_stress),
    ("atomic_19_text_bitmap_ascii_cjk", case_19_text_bitmap_ascii_cjk),
    ("atomic_20_text_smooth_msdf", case_20_text_smooth_msdf),
    ("atomic_21_text_ttf_and_scales", case_21_text_ttf_and_scales),
    ("atomic_22_text_section_colors_28", case_22_text_section_colors_28),
    ("atomic_23_text_bold_italic_shadow", case_23_text_bold_italic_shadow),
    ("atomic_24_text_alignment_and_locked", case_24_text_alignment_and_locked),
    ("atomic_25_text_wordwrap_cjk_western", case_25_text_wordwrap_cjk_western),
    ("atomic_26_text_ellipsis_and_autoscale", case_26_text_ellipsis_and_autoscale),
    ("atomic_27_text_default_autosize", case_27_text_default_autosize),
    ("atomic_28_text_thai_and_edge_cases", case_28_text_thai_and_edge_cases),
    ("atomic_29_button_4states_and_sound", case_29_button_4states_and_sound),
    ("atomic_30_toggle_8states_and_radio", case_30_toggle_8states_and_radio),
    ("atomic_31_dropdown_open_close", case_31_dropdown_open_close),
    ("atomic_32_slider_horiz_vert_stepped", case_32_slider_horiz_vert_stepped),
    ("atomic_33_text_edit_states", case_33_text_edit_states),
    ("atomic_34_scroll_view_mouse_touch", case_34_scroll_view_mouse_touch),
    ("atomic_35_databinding_view_expr", case_35_databinding_view_expr),
    ("atomic_36_databinding_global_collection", case_36_databinding_global_collection),
    ("atomic_37_anim_keyframes_easings", case_37_anim_keyframes_easings),
    ("atomic_38_anim_flipbook_and_chain", case_38_anim_flipbook_and_chain),
    ("atomic_39_modal_layering_and_zorder", case_39_modal_layering_and_zorder),
    ("atomic_40_excluded_custom_masks", case_40_excluded_custom_masks),
]


def generate_suite(suite_dir=None):
    if suite_dir is None:
        suite_dir = os.path.dirname(os.path.abspath(__file__))
    ui_dir = os.path.join(suite_dir, "ui")
    if not os.path.isdir(ui_dir):
        os.makedirs(ui_dir)

    _write_json(os.path.join(ui_dir, "atomic_common.json"), build_atomic_common())

    ui_defs = ["ui/atomic_common.json"]
    manifest_cases = []

    for index, (case_id, builder) in enumerate(ALL_CASES, 1):
        doc, meta = builder()
        rel_ui = "ui/" + case_id + ".json"
        _write_json(os.path.join(suite_dir, rel_ui), doc)
        ui_defs.append(rel_ui)

        entry = {
            "index": index,
            "id": case_id,
            "screen_def": case_id + ".screen",
            "ui_file": rel_ui,
            "category": meta["category"],
            "description": meta["description"],
            "resolutions": DEFAULT_RESOLUTIONS,
            "touch_mode": bool(meta.get("touch_mode", False)),
            "global_bindings": meta.get("global_bindings", {}),
            "interactions": meta.get("interactions", [{"op": "settle", "frames": 2}]),
            "assertions": meta.get("assertions", {}),
        }
        manifest_cases.append(entry)

    _write_json(os.path.join(ui_dir, "_ui_defs.json"), {"ui_defs": ui_defs})

    manifest = {
        "schema_version": 1,
        "suite_name": "atomic_conformance_suite",
        "pack_dir": ".",
        "case_count": len(manifest_cases),
        "default_resolutions": DEFAULT_RESOLUTIONS,
        "cases": manifest_cases,
    }
    _write_json(os.path.join(suite_dir, "suite_manifest.json"), manifest)
    return len(manifest_cases)


if __name__ == "__main__":
    count = generate_suite()
    print("Generated %d atomic JsonUI screens, _ui_defs.json, and suite_manifest.json" % count)
