# -*- coding: utf-8 -*-
"""Comprehensive Python 2.7 unit test suite for ``mcui_headless``.

Run strictly under Python 2.7:
    & 'D:\\Program\\Python27\\python.exe' -m unittest discover -s python27/tests -v
"""

import os
import py_compile
import sys
import tempfile
import types
import unittest

# Ensure python27/ is importable when invoked via `-m unittest discover -s python27/tests`
_TESTS_DIR = os.path.dirname(os.path.abspath(__file__))
_PY27_DIR = os.path.dirname(_TESTS_DIR)
if _PY27_DIR not in sys.path:
    sys.path.insert(0, _PY27_DIR)

from mcui_headless import (
    HeadlessSession,
    NativeBridge,
    NativeEngineError,
    install_mock_modsdk,
    uninstall_mock_modsdk,
)
from mcui_headless.compat import (
    parse_json_utf8,
    to_json_utf8,
    to_py2_native,
    to_utf8_str,
)


class InMemoryMockTransport(object):
    """Stateful in-memory FFI_PROTOCOL.md JSON-RPC transport for unit tests."""

    def __init__(self, phys_w=1920, phys_h=1020, gui_scale=4.0):
        self.phys_size = [float(phys_w), float(phys_h)]
        self.gui_scale = float(gui_scale)
        self.touch_mode = False
        self.platform = 0
        self.screens = {}  # screen_id -> {controls: {path: dict}, visible: bool}
        self.call_log = []
        self.pending_tick_events = []
        self.pending_input_events = []
        self.sound_log = []
        self.missing_sounds = set(["missing.sfx"])
        self.animations = {}
        self.closed = False
        self._sound_seq = 0
        self._frame = 0
        self.cold_audit_enabled = False
        self.warm_textures = set()
        self.cold_misses = []
        self.pointer_logical = [0.0, 0.0]
        self.last_touch_down_logical = [0.0, 0.0]

    def version(self):
        return "0.1.0-mock"

    def close(self):
        self.closed = True

    def _logical_size(self):
        return [
            self.phys_size[0] / self.gui_scale,
            self.phys_size[1] / self.gui_scale,
        ]

    def _make_ctrl(self, ctrl_type="panel", size=None):
        return {
            "type": ctrl_type,
            "visible": True,
            "layer": 0,
            "size": list(size) if size else [0.0, 0.0],
            "pos": [0.0, 0.0],
            "global_pos": [0.0, 0.0],
            "alpha": 1.0,
            "touch_enable": True,
            "property_bag": {},
            "text": "",
            "text_color": [1.0, 1.0, 1.0],
            "font_size": 1.0,
            "line_padding": 0.0,
            "alignment": "left",
            "shadow": False,
            "font_type": "smooth",
            "sprite": "",
            "sprite_color": [1.0, 1.0, 1.0],
            "uv": [0.0, 0.0],
            "uv_size": [0.0, 0.0],
            "pivot": [0.5, 0.5],
            "angle": 0.0,
            "gray": False,
            "clip_ratio": 0.0,
            "clip_direction": "left",
            "adaption": ("normal", None),
            "is_swallow": False,
            "toggle_state": False,
            "slider_value": 0.0,
            "edit_text": "",
            "edit_max_len": 512,
            "scroll_pos": 0.0,
            "scroll_percent": 0.0,
            "grid_dims": [1, 1],
            "stack_grid_count": 0,
            "custom_item": None,
            "paper_doll": None,
            "children": [],
            "anims": [],
            "sound_cancelled": False,
        }

    def _add_ctrl(self, screen, path, ctrl_type="panel", size=None):
        ctrls = screen["controls"]
        ctrls[path] = self._make_ctrl(ctrl_type, size=size)
        if path != "/":
            parent = path.rsplit("/", 1)[0] or "/"
            name = path.rsplit("/", 1)[1]
            if parent in ctrls and name not in ctrls[parent]["children"]:
                ctrls[parent]["children"].append(name)
        return ctrls[path]

    def _seed_screen_controls(self, screen):
        lw, lh = self._logical_size()
        self._add_ctrl(screen, "/", "screen", [lw, lh])
        self._add_ctrl(screen, "/variables_button_mappings_and_controls", "panel", [lw, lh])
        self._add_ctrl(screen, "/variables_button_mappings_and_controls/safezone_screen_matrix", "panel", [lw, lh])
        self._add_ctrl(screen, "/variables_button_mappings_and_controls/safezone_screen_matrix/inner_matrix", "panel", [lw, lh])
        self._add_ctrl(screen, "/variables_button_mappings_and_controls/safezone_screen_matrix/inner_matrix/safezone_screen_panel", "panel", [lw, lh])
        safe_ctrl = self._add_ctrl(
            screen,
            "/variables_button_mappings_and_controls/safezone_screen_matrix/inner_matrix/safezone_screen_panel/root_screen_panel",
            "panel",
            [lw - 20.0, lh - 10.0],
        )
        safe_ctrl["global_pos"] = [10.0, 5.0]
        self._add_ctrl(screen, "/root", "panel", [lw, lh])
        self._add_ctrl(screen, "/root/measure_lbl", "label", [0.0, 0.0])
        self._add_ctrl(screen, "/root/panel_tmpl", "panel", [0.0, 0.0])
        self._add_ctrl(screen, "/root/label_tmpl", "label", [0.0, 0.0])
        self._add_ctrl(screen, "/root/image_tmpl", "image", [0.0, 0.0])
        self._add_ctrl(screen, "/root/button_tmpl", "button", [100.0, 30.0])
        self._add_ctrl(screen, "/root/button_tmpl/default", "image", [100.0, 30.0])
        self._add_ctrl(screen, "/root/button_tmpl/hover", "image", [100.0, 30.0])
        self._add_ctrl(screen, "/root/button_tmpl/pressed", "image", [100.0, 30.0])
        self._add_ctrl(screen, "/root/input_tmpl", "edit_box", [200.0, 27.0])
        self._add_ctrl(screen, "/root/slider_tmpl", "slider", [100.0, 10.0])
        self._add_ctrl(screen, "/root/scroll_tmpl", "panel", [200.0, 100.0])
        self._add_ctrl(screen, "/root/scroll_tmpl/scroll_mouse", "panel", [200.0, 100.0])
        self._add_ctrl(screen, "/root/scroll_tmpl/scroll_mouse/scroll_view", "scroll_view", [200.0, 100.0])
        self._add_ctrl(screen, "/root/scroll_tmpl/scroll_mouse/scroll_view/scrolling_content", "panel", [200.0, 300.0])
        self._add_ctrl(screen, "/root/toggle_tmpl", "toggle", [24.0, 14.0])
        self._add_ctrl(screen, "/root/grid_tmpl", "grid", [100.0, 100.0])
        self._add_ctrl(screen, "/root/stack_tmpl", "stack_panel", [100.0, 100.0])
        self._add_ctrl(screen, "/root/item_tmpl", "custom", [16.0, 16.0])
        self._add_ctrl(screen, "/root/paper_doll_tmpl", "custom", [64.0, 64.0])

    def handle_rpc(self, req):
        op = req["op"]
        self.call_log.append(dict(req))

        if op == "force_error":
            return {"ok": False, "error": "injected failure"}

        if op == "prewarm_textures":
            return {"ok": True, "data": len(req.get("dirs") or [])}

        if op == "set_cold_texture_audit":
            self.cold_audit_enabled = bool(req.get("enabled", False))
            return {"ok": True, "data": self.cold_audit_enabled}

        if op == "reset_warm_textures":
            self.warm_textures.clear()
            del self.cold_misses[:]
            return {"ok": True, "data": True}

        if op == "take_cold_misses":
            out = list(self.cold_misses)
            del self.cold_misses[:]
            return {"ok": True, "data": out}

        if op == "get_warm_textures":
            return {"ok": True, "data": sorted(self.warm_textures)}

        if op == "hit_test":
            return {"ok": True, "data": None}

        if op == "get_rendered_rects":
            return {"ok": True, "data": []}

        if op == "set_viewport" or op == "resize":
            self.phys_size = [float(req["phys_width"]), float(req["phys_height"])]
            if req.get("gui_scale"):
                self.gui_scale = float(req["gui_scale"])
            if "touch_mode" in req:
                self.touch_mode = bool(req["touch_mode"])
            return {
                "ok": True,
                "data": {
                    "phys_size": list(self.phys_size),
                    "logical_size": self._logical_size(),
                    "gui_scale": self.gui_scale,
                    "inv_gui_scale": 1.0 / self.gui_scale,
                },
            }

        if op == "get_screen_info":
            return {
                "ok": True,
                "data": {
                    "phys_size": list(self.phys_size),
                    "logical_size": self._logical_size(),
                    "gui_scale": self.gui_scale,
                    "inv_gui_scale": 1.0 / self.gui_scale,
                    "touch_mode": self.touch_mode,
                    "platform": self.platform,
                },
            }

        if op == "get_mouse_position":
            return {"ok": True, "data": list(self.pointer_logical)}

        if op == "get_touch_pos":
            return {"ok": True, "data": list(self.last_touch_down_logical)}

        if op == "create_screen":
            sid = req["screen_id"]
            screen = {
                "screen_def": req["screen_def"],
                "is_hud": bool(req.get("is_hud", False)),
                "push": bool(req.get("push", False)),
                "visible": True,
                "controls": {},
            }
            self._seed_screen_controls(screen)
            self.screens[sid] = screen
            return {
                "ok": True,
                "data": {"screen_id": sid, "root_size": self._logical_size()},
            }

        if op == "pop_screen":
            sid = req.get("screen_id")
            if sid and sid in self.screens:
                self.screens.pop(sid, None)
                return {"ok": True, "data": {"popped": sid}}
            return {"ok": True, "data": {"popped": None}}

        if op == "remove_screen":
            sid = req["screen_id"]
            removed = self.screens.pop(sid, None) is not None
            return {"ok": True, "data": {"removed": removed}}

        if op == "set_screen_visible":
            scr = self.screens.get(req["screen_id"])
            if scr is not None:
                scr["visible"] = bool(req["visible"])
            return {"ok": True, "data": True}

        if op == "update_screen":
            return {"ok": True, "data": {"events": []}}

        if op == "tick":
            self._frame += 1
            evts = list(self.pending_tick_events)
            del self.pending_tick_events[:]
            return {"ok": True, "data": {"events": evts}}

        if op == "set_global_bindings":
            return {"ok": True, "data": True}

        if op in ("inject_pointer_move", "inject_pointer_down",
                  "inject_pointer_up", "inject_wheel", "inject_key"):
            if op in ("inject_pointer_move", "inject_pointer_down", "inject_pointer_up"):
                lpos = [
                    float(req.get("phys_x", 0.0)) / self.gui_scale,
                    float(req.get("phys_y", 0.0)) / self.gui_scale,
                ]
                self.pointer_logical = lpos
                if op == "inject_pointer_down":
                    self.last_touch_down_logical = list(lpos)
            evts = list(self.pending_input_events)
            del self.pending_input_events[:]
            return {"ok": True, "data": {"events": evts}}

        if op == "record_custom_sound":
            name = req["name"]
            if name in self.missing_sounds:
                return {"ok": True, "data": "-2"}
            self._sound_seq += 1
            handle = "snd_%d" % self._sound_seq
            self.sound_log.append(
                {
                    "frame": self._frame,
                    "time_s": self._frame / 60.0,
                    "control_path": "",
                    "sound_name": name,
                    "volume": float(req["volume"]),
                    "pitch": float(req["pitch"]),
                    "source": "custom_audio",
                }
            )
            return {"ok": True, "data": handle}

        if op == "get_sound_log":
            out = list(self.sound_log)
            if req.get("clear"):
                del self.sound_log[:]
            return {"ok": True, "data": out}

        if op == "register_ui_animations":
            self.animations["last"] = req["json_str"]
            return {"ok": True, "data": True}

        if op == "render_png":
            return {
                "ok": True,
                "data": {
                    "width": int(self.phys_size[0]),
                    "height": int(self.phys_size[1]),
                    "sprite_cmds": 4,
                    "glyph_cmds": 2,
                    "excluded_masks": [],
                },
            }

        if op == "dump_tree":
            scr = self.screens.get(req["screen_id"])
            return {
                "ok": True,
                "data": {"path": "/", "count": len(scr["controls"]) if scr else 0},
            }

        if op == "explain_pixel":
            return {
                "ok": True,
                "data": [{"control_path": "/root", "kind": "panel", "layer": 0}],
            }

        if op == "explain_layout":
            return {
                "ok": True,
                "data": {
                    "anchor_from": "top_left",
                    "anchor_to": "top_left",
                    "solved_pos": [0.0, 0.0],
                    "solved_size": [100.0, 30.0],
                },
            }

        if op == "diff_png":
            return {
                "ok": True,
                "data": {
                    "global": {"diff_pixels": 0, "diff_ratio": 0.0},
                    "worst_controls": [],
                    "clusters": [],
                    "components": [],
                    "montage_path": req.get("montage_out_path"),
                },
            }

        # Control-level operations
        sid = req.get("screen_id")
        scr = self.screens.get(sid)
        if scr is None:
            return {"ok": False, "error": "Unknown screen_id: %s" % sid}
        ctrls = scr["controls"]

        if op == "clone_control":
            tmpl = req["template_path"]
            parent = req["parent_path"]
            new_name = req["new_name"]
            if tmpl not in ctrls or parent not in ctrls:
                return {"ok": True, "data": False}
            new_root = (
                "/" + new_name if parent == "/" else parent + "/" + new_name
            )
            prefix = tmpl + "/"
            to_copy = [
                (p, c)
                for p, c in list(ctrls.iteritems())
                if p == tmpl or p.startswith(prefix)
            ]
            for src_path, src_ctrl in sorted(to_copy, key=lambda kv: len(kv[0])):
                suffix = src_path[len(tmpl):]
                dst_path = new_root + suffix
                cloned = dict(src_ctrl)
                cloned["children"] = []
                cloned["property_bag"] = dict(src_ctrl["property_bag"])
                cloned["size"] = list(src_ctrl["size"])
                cloned["pos"] = list(src_ctrl["pos"])
                ctrls[dst_path] = cloned
                pdir = dst_path.rsplit("/", 1)[0] or "/"
                cname = dst_path.rsplit("/", 1)[1]
                if pdir in ctrls and cname not in ctrls[pdir]["children"]:
                    ctrls[pdir]["children"].append(cname)
            return {"ok": True, "data": True}

        path = req.get("path")
        if op == "has_control":
            return {"ok": True, "data": path in ctrls}

        if op == "remove_control":
            if path not in ctrls:
                return {"ok": True, "data": False}
            prefix = path + "/"
            for p in list(ctrls.keys()):
                if p == path or p.startswith(prefix):
                    ctrls.pop(p, None)
            pdir = path.rsplit("/", 1)[0] or "/"
            cname = path.rsplit("/", 1)[1]
            if pdir in ctrls and cname in ctrls[pdir]["children"]:
                ctrls[pdir]["children"].remove(cname)
            return {"ok": True, "data": True}

        ctrl = ctrls.get(path)
        if ctrl is None:
            return {"ok": False, "error": "Control not found: %s" % path}

        if op == "get_control_type":
            return {"ok": True, "data": ctrl["type"]}
        if op == "get_children_names":
            return {"ok": True, "data": list(ctrl["children"])}
        if op == "set_visible":
            ctrl["visible"] = bool(req["visible"])
            return {"ok": True, "data": True}
        if op == "get_visible":
            return {"ok": True, "data": ctrl["visible"]}
        if op == "set_layer":
            ctrl["layer"] = int(req["layer"])
            return {"ok": True, "data": True}
        if op == "get_layer":
            return {"ok": True, "data": ctrl["layer"]}
        if op == "set_size":
            ctrl["size"] = [float(req["size"][0]), float(req["size"][1])]
            return {"ok": True, "data": True}
        if op == "get_size":
            return {"ok": True, "data": list(ctrl["size"])}
        if op == "set_full_size":
            return {"ok": True, "data": True}
        if op == "set_max_size":
            ctrl["max_size"] = list(req["size"])
            return {"ok": True, "data": True}
        if op == "set_min_size":
            ctrl["min_size"] = list(req["size"])
            return {"ok": True, "data": True}
        if op == "set_position":
            ctrl["pos"] = [float(req["pos"][0]), float(req["pos"][1])]
            ctrl["global_pos"] = list(ctrl["pos"])
            return {"ok": True, "data": True}
        if op == "get_position":
            return {"ok": True, "data": list(ctrl["pos"])}
        if op == "set_full_position":
            return {"ok": True, "data": True}
        if op == "get_global_position":
            return {"ok": True, "data": list(ctrl["global_pos"])}
        if op == "set_clip_children":
            ctrl["clips_children"] = bool(req["clips"])
            return {"ok": True, "data": True}
        if op == "get_clips_children":
            return {"ok": True, "data": bool(ctrl.get("clips_children", False))}
        if op == "set_clip_offset":
            ctrl["clip_offset"] = [float(req["offset"][0]), float(req["offset"][1])]
            return {"ok": True, "data": True}
        if op == "get_clip_offset":
            return {"ok": True, "data": list(ctrl.get("clip_offset", [0.0, 0.0]))}
        if op in ("set_anchor_from", "set_anchor_to"):
            return {"ok": True, "data": True}
        if op == "get_all_children_path":
            prefix = "/" if path == "/" else path + "/"
            return {
                "ok": True,
                "data": sorted(p for p in ctrls if p != path and p.startswith(prefix)),
            }
        if op == "set_ignore_button_hover_style":
            return {"ok": True, "data": True}
        if op == "set_alpha":
            ctrl["alpha"] = float(req["alpha"])
            return {"ok": True, "data": True}
        if op == "get_alpha":
            return {"ok": True, "data": ctrl["alpha"]}
        if op == "set_touch_enable":
            ctrl["touch_enable"] = bool(req["enabled"])
            # Emulate spec_05 §2.2.C NetEase quirk: SetTouchEnable resets
            # button state children back to /default visible, /hover & /pressed hidden!
            if ctrl["type"] == "button":
                for st in ("default", "hover", "pressed"):
                    st_ctrl = ctrls.get(path + "/" + st)
                    if st_ctrl is not None:
                        st_ctrl["visible"] = (st == "default")
            return {"ok": True, "data": True}
        if op == "get_property_bag":
            return {"ok": True, "data": dict(ctrl["property_bag"])}
        if op == "set_property_bag":
            ctrl["property_bag"] = dict(req["bag"])
            return {"ok": True, "data": True}

        # Typed ops
        if op == "set_text":
            ctrl["text"] = req["text"]
            if req.get("sync_size"):
                # Simple deterministic mock measurement based on UTF-8 char length
                u_len = len(req["text"].decode("utf-8"))
                ctrl["size"] = [u_len * 6.0 * ctrl["font_size"], 10.0 * ctrl["font_size"]]
            return {"ok": True, "data": {"size": list(ctrl["size"])}}
        if op == "get_text":
            return {"ok": True, "data": ctrl["text"]}
        if op == "set_text_color":
            ctrl["text_color"] = list(req["color"])
            return {"ok": True, "data": True}
        if op == "set_text_font_size":
            ctrl["font_size"] = float(req["scale"])
            return {"ok": True, "data": True}
        if op == "set_text_line_padding":
            ctrl["line_padding"] = float(req["padding"])
            return {"ok": True, "data": True}
        if op == "set_text_alignment":
            ctrl["alignment"] = req["alignment"]
            return {"ok": True, "data": True}
        if op == "set_text_shadow":
            ctrl["shadow"] = bool(req["enabled"])
            return {"ok": True, "data": True}
        if op == "set_text_font":
            ctrl["font_type"] = req["font_type"]
            return {"ok": True, "data": True}
        if op == "set_sprite":
            ctrl["sprite"] = req["texture"]
            return {"ok": True, "data": True}
        if op == "set_sprite_color":
            ctrl["sprite_color"] = list(req["color"])
            return {"ok": True, "data": True}
        if op == "set_sprite_uv":
            ctrl["uv"] = list(req["uv"])
            return {"ok": True, "data": True}
        if op == "set_sprite_uv_size":
            ctrl["uv_size"] = list(req["uv_size"])
            return {"ok": True, "data": True}
        if op == "set_rotate_pivot":
            ctrl["pivot"] = list(req["pivot"])
            return {"ok": True, "data": True}
        if op == "get_rotate_pivot":
            return {"ok": True, "data": list(ctrl.get("pivot", [0.5, 0.5]))}
        if op == "rotate_sprite":
            ctrl["angle"] += float(req["delta_deg"])
            return {"ok": True, "data": True}
        if op == "get_rotate_angle":
            return {"ok": True, "data": float(ctrl["angle"])}
        if op == "set_rotate_angle":
            ctrl["angle"] = float(req["angle_deg"])
            return {"ok": True, "data": True}
        if op == "set_sprite_gray":
            ctrl["gray"] = bool(req["gray"])
            return {"ok": True, "data": True}
        if op == "set_sprite_clip_ratio":
            ctrl["clip_ratio"] = float(req["ratio"])
            return {"ok": True, "data": True}
        if op == "set_clip_direction":
            ctrl["clip_direction"] = req["direction"]
            return {"ok": True, "data": True}
        if op == "set_image_adaption_type":
            ctrl["adaption"] = (req["adaption_type"], req.get("nine_slice_data"))
            return {"ok": True, "data": True}
        if op == "add_touch_event_params":
            ctrl["is_swallow"] = bool(req["is_swallow"])
            return {"ok": True, "data": True}
        if op == "set_handle_button_move_event":
            ctrl["handle_button_move_event"] = bool(req.get("enabled", True))
            return {"ok": True, "data": True}
        if op == "set_toggle_state":
            ctrl["toggle_state"] = bool(req["checked"])
            return {"ok": True, "data": True}
        if op == "get_toggle_state":
            return {"ok": True, "data": ctrl["toggle_state"]}
        if op == "set_slider_value":
            ctrl["slider_value"] = float(req["value"])
            return {"ok": True, "data": True}
        if op == "get_slider_value":
            return {"ok": True, "data": ctrl["slider_value"]}
        if op == "set_edit_text":
            ctrl["edit_text"] = req["text"]
            return {"ok": True, "data": True}
        if op == "get_edit_text":
            return {"ok": True, "data": ctrl["edit_text"]}
        if op == "set_edit_max_length":
            ctrl["edit_max_len"] = int(req["max_length"])
            return {"ok": True, "data": True}
        if op == "set_select_control":
            if ctrl["type"] != "edit_box":
                return {"ok": True, "data": {"selected": False, "events": []}}
            enable = bool(req.get("enable", False))
            events = []
            prev_path = scr.get("selected_text_edit")
            if enable:
                if not ctrl.get("focus_enabled", True):
                    return {"ok": True, "data": {"selected": False, "events": []}}
                if prev_path and prev_path != path and prev_path in ctrls:
                    old_c = ctrls[prev_path]
                    old_c["selected"] = False
                    events.append(
                        {
                            "kind": "edit_finished",
                            "screen_id": sid,
                            "control_path": prev_path,
                            "payload": {
                                "text": old_c.get("edit_text", ""),
                                "Text": old_c.get("edit_text", ""),
                                "Finish": False,
                                "Mode": "Cancel",
                            },
                        }
                    )
                ctrl["selected"] = True
                scr["selected_text_edit"] = path
                return {"ok": True, "data": {"selected": True, "events": events}}
            if prev_path == path or ctrl.get("selected"):
                ctrl["selected"] = False
                if prev_path == path:
                    scr["selected_text_edit"] = None
                events.append(
                    {
                        "kind": "edit_finished",
                        "screen_id": sid,
                        "control_path": path,
                        "payload": {
                            "text": ctrl.get("edit_text", ""),
                            "Text": ctrl.get("edit_text", ""),
                            "Finish": False,
                            "Mode": "Cancel",
                        },
                    }
                )
            return {"ok": True, "data": {"selected": True, "events": events}}
        if op == "set_scroll_pos":
            ctrl["scroll_pos"] = float(req["pos"])
            return {"ok": True, "data": True}
        if op == "get_scroll_pos":
            return {"ok": True, "data": ctrl["scroll_pos"]}
        if op == "set_scroll_percent":
            ctrl["scroll_percent"] = float(req["percent"])
            return {"ok": True, "data": True}
        if op == "get_scroll_percent":
            return {"ok": True, "data": ctrl["scroll_percent"]}
        if op == "get_scroll_content_path":
            return {"ok": True, "data": path + "/scrolling_content"}
        if op == "set_grid_dimension":
            ctrl["grid_dims"] = list(req["dims"])
            return {"ok": True, "data": True}
        if op == "set_stack_grid_item_count":
            ctrl["stack_grid_count"] = int(req["count"])
            return {"ok": True, "data": True}
        if op == "get_grid_item_path":
            cols = max(1, int((ctrl.get("grid_dims") or [1, 1])[0]))
            x = int(req["x"])
            y = int(req["y"])
            if x < 0 or y < 0 or x >= cols:
                return {"ok": True, "data": None}
            idx = y * cols + x
            children = ctrl["children"]
            if idx < len(children):
                return {"ok": True, "data": path + "/" + children[idx]}
            return {"ok": True, "data": None}
        if op == "set_stack_orientation":
            ctrl["stack_orientation"] = req["orientation"]
            return {"ok": True, "data": True}
        if op == "get_stack_orientation":
            return {"ok": True, "data": ctrl.get("stack_orientation", "vertical")}
        if op == "set_custom_item":
            ctrl["custom_item"] = dict(req)
            return {"ok": True, "data": True}
        if op == "set_custom_paper_doll":
            ctrl["paper_doll"] = dict(req)
            return {"ok": True, "data": True}
        if op in ("add_property_anim", "play_property_anim",
                  "pause_property_anim", "stop_property_anim",
                  "remove_property_anim", "reset_animation"):
            ctrl["anims"].append((op, req.get("anim_name")))
            return {"ok": True, "data": True}
        if op == "set_ui_sound_cancel":
            ctrl["sound_cancelled"] = True
            return {"ok": True, "data": True}

        return {"ok": False, "error": "Unsupported op: %s" % op}


class TestPython27SyntaxAndRealDll(unittest.TestCase):
    """Verify strict Python 2.7.13 compliance and real compiled DLL loading."""

    def test_running_under_python_27(self):
        self.assertEqual(sys.version_info[:2], (2, 7))

    def test_all_python27_files_compile_cleanly(self):
        py_files = []
        for root, _dirs, files in os.walk(_PY27_DIR):
            for fname in files:
                if fname.endswith(".py"):
                    py_files.append(os.path.join(root, fname))
        self.assertTrue(len(py_files) >= 10)
        tmp_dir = tempfile.mkdtemp(prefix="mcui_py27_compile_")
        try:
            for idx, path in enumerate(py_files):
                cfile = os.path.join(tmp_dir, "f_%d.pyc" % idx)
                py_compile.compile(path, cfile=cfile, doraise=True)
        finally:
            for fname in os.listdir(tmp_dir):
                os.remove(os.path.join(tmp_dir, fname))
            os.rmdir(tmp_dir)

    def test_native_bridge_loads_real_compiled_dll_and_reads_version(self):
        # Load real target/debug/mcui_headless.dll without requiring engine ABI yet
        bridge = NativeBridge(auto_create=False)
        try:
            ver = bridge.version()
            self.assertIsInstance(ver, str)
            self.assertEqual(ver, "0.1.0")
            self.assertFalse(bridge.is_mock)
            dll_path = bridge.dll_path
            self.assertTrue(os.path.isfile(dll_path))
        finally:
            bridge.close()

        # Also verify explicit dll_path and MCUI_HEADLESS_DLL env var resolution
        prev_env = os.environ.get("MCUI_HEADLESS_DLL")
        try:
            os.environ["MCUI_HEADLESS_DLL"] = dll_path.encode("utf-8")
            bridge_env = NativeBridge(auto_create=False)
            try:
                self.assertEqual(bridge_env.version(), "0.1.0")
            finally:
                bridge_env.close()
        finally:
            if prev_env is None:
                os.environ.pop("MCUI_HEADLESS_DLL", None)
            else:
                os.environ["MCUI_HEADLESS_DLL"] = prev_env

    def test_utf8_and_json_roundtrip_with_cjk(self):
        cjk_str = "中文测试"
        cjk_uni = u"中文测试"
        self.assertIsInstance(cjk_str, str)
        self.assertIsInstance(cjk_uni, unicode)
        self.assertEqual(to_utf8_str(cjk_uni), cjk_str)

        # Mixed UTF-8 str and unicode inside one nested dict must serialize cleanly
        mixed = {
            "key_str": cjk_str,
            u"key_uni": [cjk_uni, {"nested": cjk_str}],
        }
        raw_json = to_json_utf8(mixed)
        self.assertIsInstance(raw_json, str)
        parsed = parse_json_utf8(raw_json)
        self.assertIsInstance(parsed["key_str"], str)
        self.assertIsInstance(parsed["key_uni"][0], str)
        self.assertEqual(parsed["key_str"], cjk_str)
        self.assertEqual(parsed["key_uni"][0], cjk_str)
        self.assertEqual(to_py2_native(u"中文测试"), cjk_str)


class TestMockModSDKLifecycle(unittest.TestCase):
    """Full ModSDK lifecycle, EventBus, ViewBinder, Button, Controls & Audio tests."""

    def setUp(self):
        uninstall_mock_modsdk()
        self.transport = InMemoryMockTransport()
        self.session = HeadlessSession(transport=self.transport)

    def tearDown(self):
        self.session.close()
        uninstall_mock_modsdk()

    def test_install_uninstall_restores_sys_modules(self):
        self.session.close()
        dummy_mod = types.ModuleType("mod")
        sys.modules["mod"] = dummy_mod
        try:
            with HeadlessSession(transport=InMemoryMockTransport()) as sess:
                import mod.client.extraClientApi as api
                from mod.common.mod import Mod

                self.assertEqual(api.GetEngineNamespace(), "Minecraft")
                self.assertEqual(api.GetEngineSystemName(), "Engine")
                self.assertEqual(api.GetLevelId(), "headless_level")
                self.assertIsNotNone(Mod)
                self.assertIs(sess.extra_client_api, api)
            # Restored to exact previous module object
            self.assertIs(sys.modules.get("mod"), dummy_mod)
            self.assertNotIn("mod.client.extraClientApi", sys.modules)
        finally:
            sys.modules.pop("mod", None)

    def test_mod_decorators_and_register_system(self):
        from mod.common.mod import Mod
        import mod.client.extraClientApi as clientApi

        ClientSystemCls = clientApi.GetClientSystemCls()
        calls = []

        @Mod.Binding(name="demo_mod", version="1.2.3")
        class DemoMod(object):
            @Mod.InitClient()
            def init_client(self):
                calls.append("init")

            @Mod.DestroyClient()
            def destroy_client(self):
                calls.append("destroy")

        self.assertEqual(DemoMod._mod_name, "demo_mod")
        self.assertEqual(DemoMod._mod_version, "1.2.3")
        self.assertTrue(DemoMod.init_client._mod_init_client)
        self.assertTrue(DemoMod.destroy_client._mod_destroy_client)

        class DummySystem(ClientSystemCls):
            def __init__(self, ns, name):
                ClientSystemCls.__init__(self, ns, name)
                self.events = []
                self.ListenForEvent(
                    clientApi.GetEngineNamespace(),
                    clientApi.GetEngineSystemName(),
                    "UiInitFinished",
                    self,
                    self.on_init,
                )

            def on_init(self, args):
                self.events.append(args)

        # Register via class object directly or dotted path
        sys_inst = clientApi.RegisterSystem("demo_mod", "DemoClient", DummySystem)
        self.assertIs(clientApi.GetSystem("demo_mod", "DemoClient"), sys_inst)
        self.session.fire_ui_init_finished({"ok": 1})
        self.assertEqual(len(sys_inst.events), 1)
        self.assertEqual(clientApi.GetPlatform(), 0)
        self.assertFalse(clientApi.IsTouchWithMouse())
        self.assertTrue(clientApi.HideHudGUI(True))
        self.assertTrue(self.session.context.hud_hidden)

    def test_priority_sorted_event_bus_and_unlisten(self):
        import mod.client.extraClientApi as clientApi

        cs = self.session.client_system
        ns = clientApi.GetEngineNamespace()
        sname = clientApi.GetEngineSystemName()
        order = []

        class Listener(object):
            def __init__(self, tag):
                self.tag = tag

            def handle(self, args):
                order.append((self.tag, args.get("step")))

        l_low = Listener("low_0")
        l_mid = Listener("mid_5")
        l_high_a = Listener("high_10_a")
        l_high_b = Listener("high_10_b")

        cs.ListenForEvent(ns, sname, "UiInitFinished", l_low, l_low.handle, 0)
        cs.ListenForEvent(ns, sname, "UiInitFinished", l_high_a, l_high_a.handle, 10)
        cs.ListenForEvent(ns, sname, "UiInitFinished", l_mid, l_mid.handle, 5)
        cs.ListenForEvent(ns, sname, "UiInitFinished", l_high_b, l_high_b.handle, 10)

        self.session.fire_ui_init_finished({"step": 1})
        self.assertEqual(
            order,
            [("high_10_a", 1), ("high_10_b", 1), ("mid_5", 1), ("low_0", 1)],
        )

        # UnListenForEvent removes exact matching listener
        del order[:]
        cs.UnListenForEvent(ns, sname, "UiInitFinished", l_mid, l_mid.handle, 5)
        self.session.fire_ui_init_finished({"step": 2})
        self.assertEqual(
            order,
            [("high_10_a", 2), ("high_10_b", 2), ("low_0", 2)],
        )

        # UnListenAllEvents removes all remaining listeners owned by cs
        del order[:]
        cs.UnListenAllEvents()
        self.session.fire_ui_init_finished({"step": 3})
        self.assertEqual(order, [])

        # BroadcastEvent and NotifyToServer
        received = []
        cs.ListenForEvent(cs.namespace, cs.systemName, "CustomEvt", l_low, received.append)
        cs.BroadcastEvent("CustomEvt", {"msg": u"中文测试"})
        self.assertEqual(len(received), 1)
        self.assertIsInstance(received[0]["msg"], str)
        self.assertEqual(received[0]["msg"], "中文测试")
        cs.NotifyToServer("SyncReq", {"x": 42})
        self.assertEqual(len(self.session.event_bus.server_notifications), 1)

    def test_screen_stack_lifecycle_and_pop_event(self):
        import mod.client.extraClientApi as clientApi

        ScreenNodeCls = clientApi.GetScreenNodeCls()
        trace = []
        pop_events = []

        self.session.client_system.ListenForEvent(
            clientApi.GetEngineNamespace(),
            clientApi.GetEngineSystemName(),
            "PopScreenAfterClientEvent",
            self,
            pop_events.append,
        )

        class TraceScreen(ScreenNodeCls):
            def Create(self):
                trace.append(("Create", self.name, self.screen_name))

            def OnActive(self):
                trace.append(("OnActive", self.name))

            def OnDeactive(self):
                trace.append(("OnDeactive", self.name))

            def Update(self):
                trace.append(("Update", self.name))

            def Destroy(self):
                trace.append(("Destroy", self.name))

        # Register HUD probe + two push screens
        self.assertTrue(
            clientApi.RegisterUI(
                "PyreactRuntime", "safe_area_probe", TraceScreen, "PyreactBase.safeAreaProbe"
            )
        )
        self.assertTrue(
            clientApi.RegisterUI(
                "PyreactRuntime", "navigator_screen_00", TraceScreen, "PyreactBase.navigatorScreen00"
            )
        )
        self.assertTrue(
            clientApi.RegisterUI(
                "PyreactRuntime", "navigator_screen_01", TraceScreen, "PyreactBase.navigatorScreen01"
            )
        )

        hud = clientApi.CreateUI("PyreactRuntime", "safe_area_probe", {"isHud": 1})
        self.assertIsNotNone(hud)
        self.assertIsNone(clientApi.GetTopScreen())
        self.assertIsNone(clientApi.GetTopUI())

        s0 = clientApi.PushScreen("PyreactRuntime", "navigator_screen_00", {"slot": 0})
        self.assertIs(clientApi.GetTopScreen(), s0)
        self.assertEqual(clientApi.GetTopUI(), "navigatorScreen00")
        self.assertEqual(s0.screen_name, "navigatorScreen00")

        s1 = clientApi.PushScreen("PyreactRuntime", "navigator_screen_01", {"slot": 1})
        self.assertIs(clientApi.GetTopScreen(), s1)
        self.assertEqual(clientApi.GetTopUI(), "navigatorScreen01")

        # Verify Create / OnActive / OnDeactive ordering
        self.assertEqual(
            trace,
            [
                ("Create", "safe_area_probe", "safeAreaProbe"),
                ("Create", "navigator_screen_00", "navigatorScreen00"),
                ("OnActive", "navigator_screen_00"),
                ("OnDeactive", "navigator_screen_00"),
                ("Create", "navigator_screen_01", "navigatorScreen01"),
                ("OnActive", "navigator_screen_01"),
            ],
        )

        # Stepping frame calls Update on HUD and top push screen (NOT covered s0!)
        del trace[:]
        self.session.step_frame()
        self.assertEqual(
            trace,
            [("Update", "safe_area_probe"), ("Update", "navigator_screen_01")],
        )

        # PopTopUI destroys s1, fires PopScreenAfterClientEvent, re-activates s0!
        del trace[:]
        self.assertTrue(clientApi.PopTopUI())
        self.assertIs(clientApi.GetTopScreen(), s0)
        self.assertEqual(clientApi.GetTopUI(), "navigatorScreen00")
        self.assertEqual(
            trace,
            [
                ("OnDeactive", "navigator_screen_01"),
                ("Destroy", "navigator_screen_01"),
                ("OnActive", "navigator_screen_00"),
            ],
        )
        self.assertEqual(len(pop_events), 1)
        self.assertEqual(pop_events[0]["screenName"], "navigatorScreen01")

        # Pop s0 -> empty stack -> subsequent PopTopUI returns False
        self.assertTrue(clientApi.PopTopUI())
        self.assertIsNone(clientApi.GetTopScreen())
        self.assertFalse(clientApi.PopTopUI())

    def test_dynamic_view_binder_input_and_slider_dispatch(self):
        import mod.client.extraClientApi as clientApi

        ScreenNodeCls = clientApi.GetScreenNodeCls()
        ViewBinder = clientApi.GetViewBinderCls()
        ViewRequest = clientApi.GetViewViewRequestCls()

        edit_calls = []
        slider_calls = []
        static_toggle_calls = []

        class DynamicBinderScreen(ScreenNodeCls):
            @ViewBinder.binding(ViewBinder.BF_ToggleChanged, "#my_toggle")
            def on_static_toggle(self, args):
                static_toggle_calls.append(args)

        clientApi.RegisterUI(
            "TestNs", "binder_scr", DynamicBinderScreen, "PyreactBase.navigatorScreen00"
        )
        scr = clientApi.PushScreen("TestNs", "binder_scr", {})
        self.assertTrue(scr.Clone("/root/input_tmpl", "/root", "inp0", False, False))
        self.assertTrue(scr.Clone("/root/slider_tmpl", "/root", "sld0", False, False))

        # Dynamically register Input handler exactly like PyreactMC/pyreact/host.py:488-515
        inp_ctrl = scr.GetBaseUIControl("/root/inp0").asTextEditBox()
        inp_ctrl.SetEditText(u"中文测试")
        self.assertIsInstance(inp_ctrl.GetEditText(), str)
        self.assertEqual(inp_ctrl.GetEditText(), "中文测试")

        def _dyn_input_handler(screen, args=None):
            val = screen.GetBaseUIControl("/root/inp0").asTextEditBox().GetEditText()
            edit_calls.append((val, args))

        _dyn_input_handler.__name__ = "__dyn_input"
        _dyn_input_handler.binding_flags = (
            ViewBinder.BF_EditChanged | ViewBinder.BF_EditFinished
        )
        _dyn_input_handler.binding_name = "%PyreactBase.message_text_edit_box0"
        setattr(DynamicBinderScreen, "__dyn_input", _dyn_input_handler)
        bound_inp = getattr(scr, "__dyn_input")
        scr._process_default(bound_inp, scr.screen_name)

        # Dynamically register Slider handler exactly like PyreactMC/pyreact/host.py:643-668
        sld_ctrl = scr.GetBaseUIControl("/root/sld0").asSlider()
        sld_ctrl.SetSliderValue(0.75)
        self.assertAlmostEqual(sld_ctrl.GetSliderValue(), 0.75)

        def _dyn_slider_handler(screen, value=None, is_finish=False, unused=None):
            slider_calls.append((value, is_finish))
            return ViewRequest.Refresh

        _dyn_slider_handler.__name__ = "__dyn_slider"
        _dyn_slider_handler.binding_flags = (
            ViewBinder.BF_SliderChanged | ViewBinder.BF_SliderFinished
        )
        _dyn_slider_handler.binding_name = "%PyreactBase.slider0"
        setattr(DynamicBinderScreen, "__dyn_slider", _dyn_slider_handler)
        bound_sld = getattr(scr, "__dyn_slider")
        scr._process_default(bound_sld, scr.screen_name)

        # Queue edit_changed, edit_finished, slider_changed, slider_finished, toggle_changed
        self.transport.pending_tick_events.extend(
            [
                {
                    "kind": "edit_changed",
                    "screen_id": "binder_scr",
                    "control_path": "/root/inp0",
                    "payload": {"text": u"中文测试"},
                },
                {
                    "kind": "edit_finished",
                    "screen_id": "binder_scr",
                    "control_path": "/root/inp0",
                    "payload": {"text": u"中文测试"},
                },
                {
                    "kind": "slider_changed",
                    "screen_id": "binder_scr",
                    "control_path": "/root/sld0",
                    "payload": {"value": 0.5, "is_finish": False},
                },
                {
                    "kind": "slider_finished",
                    "screen_id": "binder_scr",
                    "control_path": "/root/sld0",
                    "payload": {"value": 0.75},
                },
                {
                    "kind": "toggle_changed",
                    "screen_id": "binder_scr",
                    "control_path": "/root/toggle_tmpl",
                    "payload": {"state": True, "binding_name": "#my_toggle"},
                },
            ]
        )
        self.session.step_frame()

        self.assertEqual(len(edit_calls), 2)
        self.assertEqual(edit_calls[0][0], "中文测试")
        self.assertIsInstance(edit_calls[0][1]["text"], str)
        self.assertEqual(slider_calls, [(0.5, False), (0.75, True)])
        self.assertEqual(len(static_toggle_calls), 1)
        self.assertTrue(static_toggle_calls[0]["state"])

        # Unregister dynamic handlers via _process_default_unregister -> no longer fired
        scr._process_default_unregister(bound_inp, scr.screen_name)
        scr._process_default_unregister(bound_sld, scr.screen_name)
        self.transport.pending_tick_events.append(
            {
                "kind": "edit_changed",
                "screen_id": "binder_scr",
                "control_path": "/root/inp0",
                "payload": {"text": "ignored"},
            }
        )
        self.session.step_frame()
        self.assertEqual(len(edit_calls), 2)

    def test_all_button_touch_and_hover_callbacks_and_touch_enable_quirk(self):
        import mod.client.extraClientApi as clientApi

        ScreenNodeCls = clientApi.GetScreenNodeCls()
        events_seen = []

        class BtnScreen(ScreenNodeCls):
            def on_down(self, args):
                events_seen.append(("down", args["ButtonPath"]))

            def on_up(self, args):
                events_seen.append(("up", args["ButtonPath"]))

            def on_cancel(self, args):
                events_seen.append(("cancel", args["ButtonPath"]))

            def on_move(self, args):
                events_seen.append(("move", args["ButtonPath"]))

            def on_move_out(self, args):
                events_seen.append(("move_out", args["ButtonPath"]))

            def on_move_in(self, args):
                events_seen.append(("move_in", args["ButtonPath"]))

            def on_hover_in(self, args):
                events_seen.append(("hover_in", args["ButtonPath"]))

            def on_hover_out(self, args):
                events_seen.append(("hover_out", args["ButtonPath"]))

        clientApi.RegisterUI("TestNs", "btn_scr", BtnScreen, "PyreactBase.navigatorScreen00")
        scr = clientApi.PushScreen("TestNs", "btn_scr", {})
        self.assertTrue(scr.Clone("/root/button_tmpl", "/root", "btn0", False, False))

        btn_base = scr.GetBaseUIControl("/root/btn0")
        btn = btn_base.asButton()
        self.assertIsNotNone(btn)
        btn.AddTouchEventParams({"isSwallow": True})
        btn.AddHoverEventParams()
        btn.SetButtonTouchDownCallback(scr.on_down)
        btn.SetButtonTouchUpCallback(scr.on_up)
        btn.SetButtonTouchCancelCallback(scr.on_cancel)
        btn.SetButtonTouchMoveCallback(scr.on_move)
        btn.SetButtonTouchMoveOutCallback(scr.on_move_out)
        btn.SetButtonTouchMoveInCallback(scr.on_move_in)
        btn.SetButtonHoverInCallback(scr.on_hover_in)
        btn.SetButtonHoverOutCallback(scr.on_hover_out)

        # Verify SetTouchEnable quirk (spec_05 §2.2.C): resets state children to /default
        hover_child = btn_base.GetChildByPath("/hover")
        default_child = btn_base.GetChildByPath("/default")
        hover_child.SetVisible(True, False)
        default_child.SetVisible(False, False)
        btn.SetTouchEnable(False)
        self.assertTrue(default_child.GetVisible())
        self.assertFalse(hover_child.GetVisible())

        # Dispatch all 6 touch + 2 hover native events via input injection
        all_kinds = [
            "button_hover_in",
            "button_touch_down",
            "button_touch_move",
            "button_touch_move_out",
            "button_touch_move_in",
            "button_touch_cancel",
            "button_touch_up",
            "button_hover_out",
        ]
        for k in all_kinds:
            self.transport.pending_input_events.append(
                {
                    "kind": k,
                    "screen_id": "btn_scr",
                    "control_path": "/root/btn0",
                    "payload": {},
                }
            )
        self.session.move_mouse(200.0, 100.0)

        self.assertEqual(
            events_seen,
            [
                ("hover_in", "/root/btn0"),
                ("down", "/root/btn0"),
                ("move", "/root/btn0"),
                ("move_out", "/root/btn0"),
                ("move_in", "/root/btn0"),
                ("cancel", "/root/btn0"),
                ("up", "/root/btn0"),
                ("hover_out", "/root/btn0"),
            ],
        )

    def test_all_typed_controls_and_multi_arity_methods(self):
        import mod.client.extraClientApi as clientApi

        ScreenNodeCls = clientApi.GetScreenNodeCls()
        clientApi.RegisterUI("TestNs", "ctrl_scr", ScreenNodeCls, "PyreactBase.navigatorScreen00")
        scr = clientApi.PushScreen("TestNs", "ctrl_scr", {})

        # Label: UTF-8 CJK + syncSize + typography
        lbl_base = scr.GetBaseUIControl("/root/label_tmpl")
        lbl = lbl_base.asLabel()
        self.assertIsNotNone(lbl)
        self.assertIsNone(lbl_base.asImage())  # strict type filtering
        lbl.SetTextLinePadding(2.0)
        lbl.SetTextFontSize(1.5)
        lbl.SetTextAlignment("center")
        lbl.EnableTextShadow()
        lbl.DisableTextShadow()
        lbl.SetTextColor((0.2, 0.4, 0.8))
        lbl.SetTextFont("smooth")
        lbl.SetText(u"中文测试", True)
        self.assertIsInstance(lbl.GetText(), str)
        self.assertEqual(lbl.GetText(), "中文测试")
        self.assertGreater(lbl_base.GetSize()[0], 0.0)

        # BaseUIControl multi-arity: SetSize (1 & 2 args), SetLayer (1, 2, 3 args), SetVisible (1 & 2 args)
        lbl_base.SetSize((120.0, 24.0))
        self.assertEqual(lbl_base.GetSize(), (120.0, 24.0))
        lbl_base.SetSize((80.0, 16.0), False)
        self.assertEqual(lbl_base.GetSize(), (80.0, 16.0))
        lbl_base.SetLayer(5)
        self.assertEqual(lbl_base.GetLayer(), 5)
        lbl_base.SetLayer(6, False)
        self.assertEqual(lbl_base.GetLayer(), 6)
        lbl_base.SetLayer(7, False, False)
        self.assertEqual(lbl_base.GetLayer(), 7)
        lbl_base.SetVisible(False)
        self.assertFalse(lbl_base.GetVisible())
        lbl_base.SetVisible(True, False)
        self.assertTrue(lbl_base.GetVisible())
        lbl_base.SetPosition((12.5, 34.5))
        self.assertEqual(lbl_base.GetPosition(), (12.5, 34.5))
        self.assertEqual(lbl_base.GetGlobalPosition(), (12.5, 34.5))
        lbl_base.SetAlpha(0.5)
        self.assertAlmostEqual(
            self.transport.screens["ctrl_scr"]["controls"]["/root/label_tmpl"]["alpha"],
            0.5,
        )
        self.assertFalse(hasattr(lbl_base, "GetAlpha"))
        self.assertFalse(hasattr(lbl_base, "GetName"))
        self.assertFalse(hasattr(lbl_base, "GetChildren"))
        self.assertFalse(hasattr(lbl_base, "SetClipChildren"))
        self.assertFalse(hasattr(lbl_base, "ResetAnimation"))
        self.assertFalse(hasattr(lbl_base, "AddPropertyAnimation"))
        self.assertFalse(hasattr(lbl_base, "PlayPropertyAnimation"))
        self.assertFalse(hasattr(lbl_base, "SetUiSoundCancel"))
        self.assertFalse(hasattr(lbl_base, "asToggle"))
        lbl_base.SetMaxSize((200.0, 99999.0))
        lbl_base.SetMinSize((10.0, 10.0))
        lbl_base.SetFullSize("x", {"followType": "parent", "relativeValue": 1.0, "absoluteValue": -8.0})
        self.assertEqual(lbl_base.GetFullSize("x")["followType"], "parent")
        lbl_base.SetFullPosition("y", {"followType": "parent", "relativeValue": 0.5, "absoluteValue": 2.0})
        self.assertAlmostEqual(lbl_base.GetFullPosition("y")["relativeValue"], 0.5)
        lbl_base.SetAnchorFrom("top_left")
        lbl_base.SetAnchorTo("top_left")
        lbl_base.SetClipsChildren(True)
        self.assertTrue(lbl_base.GetClipsChildren())
        lbl_base.SetClipOffset((1.0, 2.0))
        self.assertEqual(lbl_base.GetClipOffset(), (1.0, 2.0))
        lbl_base.SetPropertyBag({"#k": u"值"})
        bag = lbl_base.GetPropertyBag()
        self.assertIsInstance(bag["#k"], str)
        self.assertEqual(bag["#k"], "值")

        # Image: 1-arg and 2-arg SetImageAdaptionType + incremental Rotate + GetRotateAngle
        img = scr.GetBaseUIControl("/root/image_tmpl").asImage()
        self.assertFalse(hasattr(img, "SetRotateAngle"))
        img.SetSprite("textures/ui/white_bg")
        img.SetSpriteColor((1.0, 0.5, 0.0))
        img.SetSpriteUV((4.0, 8.0))
        img.SetSpriteUVSize((16.0, 16.0))
        img.SetRotatePivot((0.5, 0.5))
        self.assertEqual(img.GetRotatePivot(), (0.5, 0.5))
        img.Rotate(15.0)
        img.Rotate(30.0)
        self.assertAlmostEqual(img.GetRotateAngle(), 45.0)
        img.SetSpriteGray(True)
        img.SetSpriteClipRatio(0.6)
        img.SetClipDirection("left")
        img.SetImageAdaptionType("normal")
        img.SetImageAdaptionType("originNineSlice", (2, 2, 3, 2))
        self.assertEqual(
            self.transport.screens["ctrl_scr"]["controls"]["/root/image_tmpl"]["adaption"],
            ("originNineSlice", [2.0, 2.0, 3.0, 2.0]),
        )

        # ScrollView: outer panel must return None from asScrollView(); inner scroll_view succeeds!
        scroll_root = scr.GetBaseUIControl("/root/scroll_tmpl")
        self.assertIsNone(scroll_root.asScrollView())
        sv = scroll_root.GetChildByPath("/scroll_mouse/scroll_view").asScrollView()
        self.assertIsNotNone(sv)
        sv.SetScrollViewPos(42.0)
        self.assertAlmostEqual(sv.GetScrollViewPos(), 42.0)
        sv.SetScrollViewPercentValue(50.0)
        self.assertAlmostEqual(sv.GetScrollViewPercentValue(), 50.0)
        self.assertEqual(
            sv.GetScrollViewContentPath(),
            "/root/scroll_tmpl/scroll_mouse/scroll_view/scrolling_content",
        )

        # SwitchToggle, Grid, StackPanel, ItemRenderer, PaperDoll
        tog = scr.GetBaseUIControl("/root/toggle_tmpl").asSwitchToggle()
        tog.SetToggleState(True)
        self.assertTrue(tog.GetToggleState())

        grid = scr.GetBaseUIControl("/root/grid_tmpl").asGrid()
        self.assertFalse(hasattr(grid, "SetStackGridItemCount"))
        grid.SetGridDimension((4, 3))
        scr.SetStackGridCount("/root/grid_tmpl", 12)

        sp = scr.GetBaseUIControl("/root/stack_tmpl").asStackPanel()
        sp.SetOrientation("horizontal")
        self.assertEqual(sp.GetOrientation(), "horizontal")

        item = scr.GetBaseUIControl("/root/item_tmpl").asItemRenderer()
        self.assertTrue(item.SetUiItem("minecraft:diamond_sword", 0, True, None))

        doll = scr.GetBaseUIControl("/root/paper_doll_tmpl").asNeteasePaperDoll()
        self.assertTrue(doll.RenderEntity({"entity_identifier": "minecraft:cow"}))
        self.assertTrue(doll.RenderSkeletonModel({"skeleton_model_name": "hero"}))
        self.assertTrue(doll.RenderBlockGeometryModel({"block_geometry_model_name": "geo"}))

        # Animation callback (0 positional args per spec_03 §4.2) via real clientApi.RegisterUIAnimations
        anim_fired = []
        self.assertFalse(hasattr(scr, "RegisterUIAnimations"))
        self.assertTrue(clientApi.RegisterUIAnimations({"namespace": "demo", "fade": {}}))
        lbl_base.SetAnimation("alpha", "demo", "fade", autoPlay=True)
        lbl_base.PlayAnimation("fade")
        lbl_base.SetAnimEndCallback("fade", lambda: anim_fired.append("done"))
        self.assertTrue(lbl_base.IsAnimEndCallbackRegistered("fade"))
        self.transport.pending_tick_events.append(
            {
                "kind": "anim_clip_finished",
                "screen_id": "ctrl_scr",
                "control_path": "/root/label_tmpl",
                "payload": {"anim_name": "fade"},
            }
        )
        self.session.step_frame()
        self.assertEqual(anim_fired, ["done"])

        # RemoveChildControl removes subtree and invalidates cache
        self.assertTrue(scr.Clone("/root/panel_tmpl", "/root", "temp_box", False, False))
        temp_ctrl = scr.GetBaseUIControl("/root/temp_box")
        self.assertIsNotNone(temp_ctrl)
        self.assertTrue(scr.RemoveChildControl(temp_ctrl))
        self.assertIsNone(scr.GetBaseUIControl("/root/temp_box"))

    def test_game_component_custom_audio_and_session_helpers(self):
        import mod.client.extraClientApi as clientApi

        factory = clientApi.GetEngineCompFactory()
        level_id = clientApi.GetLevelId()
        game = factory.CreateGame(level_id)
        audio = factory.CreateCustomAudio(level_id)

        self.assertEqual(game.GetScreenSize(), (480.0, 255.0))
        self.assertEqual(game.GetScreenViewInfo(), (1920.0, 1020.0, 0.0, 0.0))
        self.assertAlmostEqual(game.GetFps(), 60.0)
        game.SetClipboardContent(u"剪贴板内容")
        clip = game.GetClipboardContent()
        self.assertIsInstance(clip, str)
        self.assertEqual(clip, "剪贴板内容")

        # CustomAudioComponent.PlayCustomUIMusic (valid + missing "-2" fallback)
        h1 = audio.PlayCustomUIMusic("pyreact_ore.click_0", 0.5, 1.0, False)
        self.assertIsInstance(h1, str)
        self.assertNotEqual(h1, "-2")
        h_miss = audio.PlayCustomUIMusic("missing.sfx", 1.0, 1.0, False)
        self.assertEqual(h_miss, "-2")

        log = self.session.get_sound_log(clear=False)
        self.assertEqual(len(log), 1)
        self.assertEqual(log[0]["sound_name"], "pyreact_ore.click_0")
        self.assertEqual(len(self.session.get_sound_log(clear=True)), 1)
        self.assertEqual(self.session.get_sound_log(clear=False), [])

        # Session viewport resize emits ScreenSizeChangedClientEvent
        resizes = []
        self.session.client_system.ListenForEvent(
            "Minecraft", "Engine", "ScreenSizeChangedClientEvent", self, resizes.append
        )
        vp = self.session.set_viewport(1260, 720, gui_scale=2.0, touch_mode=True)
        self.assertEqual(vp["logical_size"], [630.0, 360.0])
        self.assertEqual(len(resizes), 1)
        self.assertTrue(clientApi.IsTouchWithMouse())

        # key_press dispatches OnKeyPressInGame with exact ModSDK string payload
        keys = []
        self.session.client_system.ListenForEvent(
            "Minecraft", "Engine", "OnKeyPressInGame", self, keys.append
        )
        self.session.key_press(27, False)
        self.assertEqual(len(keys), 1)
        self.assertEqual(keys[0]["key"], "27")
        self.assertEqual(keys[0]["isDown"], "0")

        # Rendering, introspection, diff, and error propagation
        ScreenNodeCls = clientApi.GetScreenNodeCls()
        clientApi.RegisterUI("TestNs", "s0", ScreenNodeCls, "PyreactBase.navigatorScreen00")
        clientApi.PushScreen("TestNs", "s0", {})
        self.session.settle(frames=3)
        self.assertEqual(self.session.render_png("out.png")["width"], 1260)
        self.assertEqual(self.session.dump_tree()["path"], "/")
        self.assertEqual(self.session.explain_pixel(10, 20)[0]["control_path"], "/root")
        self.assertEqual(self.session.explain_layout("/root")["anchor_from"], "top_left")
        self.assertEqual(self.session.diff_png("ref.png")["global"]["diff_pixels"], 0)
        self.assertRaises(NativeEngineError, self.session.bridge.call, "force_error")

    def test_manual_install_mock_modsdk_and_real_pyreact_runtime(self):
        # Verify manual auto_install=False + install_mock_modsdk(session)
        # AND drive the REAL unmodified PyreactMC runtime under Python 2.7!
        self.session.close()
        transport = InMemoryMockTransport()
        sess = HeadlessSession(transport=transport, auto_install=False)
        try:
            install_mock_modsdk(sess)
            pyreact_root = os.path.join(
                os.path.dirname(os.path.dirname(_PY27_DIR)), "PyreactMC"
            )
            if not os.path.isdir(os.path.join(pyreact_root, "pyreact")):
                return
            if pyreact_root not in sys.path:
                sys.path.insert(0, pyreact_root)

            import pyreact

            input_changes = []
            slider_changes = []

            @pyreact.Component
            def MiniCounterApp():
                count, set_count = pyreact.use_state(0)
                text, set_text = pyreact.use_state("初始")
                level, set_level = pyreact.use_state(0.25)

                def _on_text(val):
                    input_changes.append(val)
                    set_text(val)

                def _on_slider(val):
                    slider_changes.append(val)
                    set_level(val)

                return pyreact.SafeArea(
                    style=pyreact.Style(width="100%", height="100%"),
                    children=[
                        pyreact.Label(
                            content="计数:%d %s" % (count, text),
                            fontSize=pyreact.FontSize.large,
                            shadow=True,
                        ),
                        pyreact.Button(
                            key="inc_btn",
                            style=pyreact.Style(width=80, height=24),
                            onClick=lambda: set_count(count + 1),
                            children=pyreact.Label(content="+1"),
                        ),
                        pyreact.Input(
                            key="name_inp",
                            style=pyreact.Style(width=120, height=24),
                            value=text,
                            onChange=_on_text,
                        ),
                        pyreact.Slider(
                            key="vol_sld",
                            style=pyreact.Style(width=100, height=12),
                            value=level,
                            onChange=_on_slider,
                        ),
                    ],
                )

            pyreact.runtime_init(sess.client_system)
            sess.fire_ui_init_finished()
            self.assertTrue(pyreact.navigator.is_ready)

            # SafeAreaProbeScreen should capture insets from mock common.base_screen
            sess.settle(frames=2)
            insets = pyreact.get_safe_area_insets()
            self.assertIsNotNone(insets)
            self.assertAlmostEqual(insets.left, 10.0)
            self.assertAlmostEqual(insets.top, 5.0)
            self.assertAlmostEqual(insets.right, 10.0)
            self.assertAlmostEqual(insets.bottom, 5.0)

            # Push real PyreactMC component onto navigator and settle layout
            self.assertTrue(pyreact.navigator.push(MiniCounterApp))
            sess.settle(frames=3)
            self.assertEqual(pyreact.navigator.depth, 1)
            top_host = pyreact.navigator.top._host
            self.assertIsNotNone(top_host)

            scr_ctrls = transport.screens[top_host._screen_id]["controls"]
            labels = [
                c["text"]
                for p, c in scr_ctrls.iteritems()
                if c["type"] == "label"
                and p != "/root/label_tmpl"
                and p != "/root/measure_lbl"
            ]
            self.assertTrue(
                any("计数:0 初始" in t for t in labels),
                "Expected initial CJK label in %r" % (labels,),
            )

            # Click the cloned Button -> count increments to 1
            btn_paths = [
                p
                for p, c in sorted(scr_ctrls.iteritems())
                if c["type"] == "button" and p != "/root/button_tmpl"
            ]
            self.assertEqual(len(btn_paths), 1)
            transport.pending_input_events.append(
                {
                    "kind": "button_touch_up",
                    "screen_id": top_host._screen_id,
                    "control_path": btn_paths[0],
                    "payload": {},
                }
            )
            sess.mouse_up(40.0, 20.0)
            sess.settle(frames=2)

            # Edit the cloned Input & trigger dynamic ViewBinder edit_changed
            inp_paths = [
                p
                for p, c in sorted(scr_ctrls.iteritems())
                if c["type"] == "edit_box" and p != "/root/input_tmpl"
            ]
            self.assertEqual(len(inp_paths), 1)
            scr_ctrls[inp_paths[0]]["edit_text"] = "中文测试"
            transport.pending_tick_events.append(
                {
                    "kind": "edit_changed",
                    "screen_id": top_host._screen_id,
                    "control_path": inp_paths[0],
                    "payload": {"text": "中文测试"},
                }
            )

            # Drag the cloned Slider & trigger dynamic ViewBinder slider_finished
            sld_paths = [
                p
                for p, c in sorted(scr_ctrls.iteritems())
                if c["type"] == "slider" and p != "/root/slider_tmpl"
            ]
            self.assertEqual(len(sld_paths), 1)
            scr_ctrls[sld_paths[0]]["slider_value"] = 0.8
            transport.pending_tick_events.append(
                {
                    "kind": "slider_finished",
                    "screen_id": top_host._screen_id,
                    "control_path": sld_paths[0],
                    "payload": {"value": 0.8},
                }
            )
            sess.settle(frames=2)

            self.assertEqual(input_changes, ["中文测试"])
            self.assertEqual(len(slider_changes), 1)
            self.assertAlmostEqual(slider_changes[0], 0.8)

            labels_after = [
                c["text"]
                for p, c in scr_ctrls.iteritems()
                if c["type"] == "label"
                and p != "/root/label_tmpl"
                and p != "/root/measure_lbl"
            ]
            self.assertTrue(
                any("计数:1 中文测试" in t for t in labels_after),
                "Expected updated CJK label in %r" % (labels_after,),
            )

            # Pop via navigator -> PopTopUI -> PopScreenAfterClientEvent -> depth == 0
            self.assertTrue(pyreact.navigator.pop())
            sess.settle(frames=2)
            self.assertEqual(pyreact.navigator.depth, 0)
        finally:
            sess.close()

    def test_ffi_caches_screen_info_control_lookup_and_type_invalidation(self):
        import mod.client.extraClientApi as clientApi

        def _count_op(op_name):
            return sum(1 for r in self.transport.call_log if r.get("op") == op_name)

        # 1. GameComponent._screen_info() caches get_screen_info across repeated reads
        game = clientApi.GetEngineCompFactory().CreateGame(clientApi.GetLevelId())
        del self.transport.call_log[:]
        for _ in range(25):
            self.assertEqual(game.GetScreenSize(), (480.0, 255.0))
            self.assertEqual(game.GetScreenViewInfo(), (1920.0, 1020.0, 0.0, 0.0))
        self.assertEqual(_count_op("get_screen_info"), 1)

        # Viewport change MUST invalidate _screen_info_cache immediately
        self.session.set_viewport(1280, 720, gui_scale=2.0)
        self.assertEqual(game.GetScreenSize(), (640.0, 360.0))
        self.assertEqual(game.GetScreenViewInfo(), (1280.0, 720.0, 0.0, 0.0))
        self.assertEqual(_count_op("get_screen_info"), 2)

        # Direct bridge.create_engine() MUST also invalidate _screen_info_cache
        self.session.bridge.create_engine({})
        self.assertEqual(game.GetScreenSize(), (640.0, 360.0))
        self.assertEqual(_count_op("get_screen_info"), 3)

        # 2. ScreenNode.GetBaseUIControl caches hits (0 repeat has_control) and
        #    BaseUIControl caches control type string (0 repeat get_control_type)
        ScreenNodeCls = clientApi.GetScreenNodeCls()
        clientApi.RegisterUI("TestNs", "cache_scr", ScreenNodeCls, "PyreactBase.navigatorScreen00")
        scr = clientApi.PushScreen("TestNs", "cache_scr", {})
        del self.transport.call_log[:]

        c1 = scr.GetBaseUIControl("/root/image_tmpl")
        for _ in range(20):
            self.assertIs(scr.GetBaseUIControl("/root/image_tmpl"), c1)
        self.assertEqual(_count_op("has_control"), 1)

        for _ in range(20):
            img = c1.asImage()
            self.assertIsNotNone(img)
            self.assertIsNone(img.asLabel())
            self.assertIsNone(c1.asScrollView())
        self.assertEqual(_count_op("get_control_type"), 1)

        # 3. RemoveChildControl purges both _control_cache and _control_type_cache
        self.assertTrue(scr.Clone("/root/image_tmpl", "/root", "ephem", False, False))
        ephem = scr.GetBaseUIControl("/root/ephem")
        self.assertIsNotNone(ephem.asImage())
        self.assertTrue(scr.RemoveChildControl(ephem))
        self.assertIsNone(scr.GetBaseUIControl("/root/ephem"))

        # 4. SetGridDimension / ScreenNode.SetStackGridCount purge descendant caches under grid
        grid_ctrl = scr.GetBaseUIControl("/root/grid_tmpl").asGrid()
        self.assertTrue(scr.Clone("/root/panel_tmpl", "/root/grid_tmpl", "cell_0", False, False))
        self.assertIsNotNone(scr.GetBaseUIControl("/root/grid_tmpl/cell_0"))
        self.assertIn("/root/grid_tmpl/cell_0", scr._control_cache)
        grid_ctrl.SetGridDimension((2, 2))
        self.assertNotIn("/root/grid_tmpl/cell_0", scr._control_cache)
        self.assertIn("/root/grid_tmpl", scr._control_cache)

        self.assertIsNotNone(scr.GetBaseUIControl("/root/grid_tmpl/cell_0"))
        scr.SetStackGridCount("/root/grid_tmpl", 4)
        self.assertNotIn("/root/grid_tmpl/cell_0", scr._control_cache)

        # 5. NativeBridge fast typed get_position & get_visible via real compiled DLL
        with NativeBridge(config={"phys_width": 640, "phys_height": 360, "gui_scale": 2.0}) as nb:
            nb.call(
                "register_ui_animations",
                json_str='{"namespace":"ft","scr":{"type":"screen","controls":[{"box":{"type":"panel","size":[10,10]}}]}}',
                overwrite=True,
            )
            nb.call(
                "create_screen",
                screen_id="s0",
                screen_def="ft.scr",
                is_hud=False,
                push=True,
            )
            self.assertTrue(nb.set_position("s0", "/box", 13.5, 27.25))
            self.assertEqual(nb.get_position("s0", "/box"), (13.5, 27.25))
            self.assertTrue(nb.get_visible("s0", "/box"))
            self.assertTrue(nb.set_visible("s0", "/box", False, False))
            self.assertFalse(nb.get_visible("s0", "/box"))

    def test_zero_json_direct_c_abi_and_backdrop_cache_on_real_dll(self):
        """Verify all new zero-JSON direct C ABI symbols bypass bridge.call & match semantics."""
        with NativeBridge(config={"phys_width": 320, "phys_height": 180, "gui_scale": 2.0}) as nb:
            ui_json = (
                '{"namespace":"zjson","scr":{"type":"screen","controls":['
                '{"root":{"type":"panel","size":[160,90],"controls":['
                '{"bg":{"type":"image","texture":"","color":[0.2,0.3,0.4,1.0],"size":[160,90],"layer":4,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"img_t":{"type":"image","texture":"","size":[20,20],"layer":10,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"lbl_t":{"type":"label","text":"a","size":[40,10],"layer":12,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"btn_t":{"type":"button","size":[30,15],"layer":12}},'
                '{"sld_t":{"type":"slider","size":[60,10],"layer":12}},'
                '{"tog_t":{"type":"toggle","size":[20,10],"layer":12}},'
                '{"scrim":{"type":"image","texture":"","color":[0.0,0.0,0.0,1.0],"alpha":0.0,"visible":false,"size":[160,90],"layer":802,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"drawer":{"type":"image","texture":"","color":[0.2,0.2,0.2,1.0],"visible":false,"size":[60,90],"layer":806,"anchor_from":"top_left","anchor_to":"top_left","offset":[160,0]}}'
                ']}}]}}'
            )
            nb.call("register_ui_animations", json_str=ui_json, overwrite=True)
            nb.call("create_screen", screen_id="s0", screen_def="zjson.scr", is_hud=False, push=True)

            # Intercept bridge.call: NONE of the direct C ABI methods below may invoke JSON-RPC!
            rpc_calls = []
            orig_call = nb.call

            def _trap_call(op, **kwargs):
                rpc_calls.append(op)
                return orig_call(op, **kwargs)

            nb.call = _trap_call
            try:
                self.assertTrue(nb.control_exists("s0", "/root/img_t"))
                self.assertFalse(nb.control_exists("s0", "/root/img_c"))
                self.assertTrue(nb.clone_control("s0", "/root/img_t", "/root", "img_c", False, False))
                self.assertTrue(nb.get_child_by_name("s0", "/root", "img_c"))
                self.assertEqual(nb.get_control_type("s0", "/root/img_c"), "image")

                self.assertTrue(nb.set_layer("s0", "/root/img_c", 25, False, False))
                self.assertEqual(nb.get_layer("s0", "/root/img_c"), 25)
                self.assertTrue(nb.set_alpha("s0", "/root/img_c", 0.75))
                self.assertAlmostEqual(nb.get_alpha("s0", "/root/img_c"), 0.75, places=5)
                self.assertTrue(nb.set_sprite("s0", "/root/img_c", "textures/ui/white_bg"))
                self.assertTrue(nb.set_sprite_color("s0", "/root/img_c", 0.5, 0.6, 0.7))
                self.assertTrue(nb.set_sprite_uv("s0", "/root/img_c", 1.0, 2.0))
                self.assertTrue(nb.set_sprite_uv_size("s0", "/root/img_c", 8.0, 8.0))
                self.assertTrue(nb.set_sprite_gray("s0", "/root/img_c", True))
                self.assertTrue(nb.set_sprite_clip_ratio("s0", "/root/img_c", 0.25))
                self.assertTrue(nb.set_clip_direction("s0", "/root/img_c", "left"))
                self.assertTrue(nb.rotate_sprite("s0", "/root/img_c", 10.0))
                self.assertTrue(nb.set_rotate_angle("s0", "/root/img_c", 30.0))
                self.assertTrue(nb.set_rotate_pivot("s0", "/root/img_c", 0.5, 0.5))
                self.assertTrue(nb.set_image_adaption_type("s0", "/root/img_c", "originNineSlice", (2, 2, 2, 2)))
                self.assertTrue(nb.set_clip_children("s0", "/root/img_c", True))
                self.assertTrue(nb.set_clip_offset("s0", "/root/img_c", 1.0, 1.0))
                self.assertTrue(nb.set_max_size("s0", "/root/img_c", 100.0, 50.0))
                self.assertTrue(nb.set_min_size("s0", "/root/img_c", 5.0, 5.0))
                self.assertTrue(nb.set_full_size("s0", "/root/img_c", "x", "parent", 0.5, 0.0, False))
                self.assertTrue(nb.set_full_position("s0", "/root/img_c", "x", "parent", 0.1, 2.0))
                self.assertTrue(nb.set_anchor_from("s0", "/root/img_c", "top_left"))
                self.assertTrue(nb.set_anchor_to("s0", "/root/img_c", "top_left"))

                res_txt = nb.set_text("s0", "/root/lbl_t", u"中文测试", True)
                self.assertIn("size", res_txt)
                self.assertGreater(res_txt["size"][0], 0.0)
                self.assertTrue(nb.set_text_color("s0", "/root/lbl_t", 1.0, 0.5, 0.25))
                self.assertTrue(nb.set_text_font_size("s0", "/root/lbl_t", 1.5))
                self.assertTrue(nb.set_text_line_padding("s0", "/root/lbl_t", 2.0))
                self.assertTrue(nb.set_text_alignment("s0", "/root/lbl_t", "center"))
                self.assertTrue(nb.set_text_shadow("s0", "/root/lbl_t", True))
                self.assertTrue(nb.set_text_font("s0", "/root/lbl_t", "smooth"))

                self.assertTrue(nb.add_touch_event_params("s0", "/root/btn_t", True))
                self.assertTrue(nb.set_touch_enable("s0", "/root/btn_t", False))
                self.assertTrue(nb.set_slider_value("s0", "/root/sld_t", 0.6))
                self.assertAlmostEqual(nb.get_slider_value("s0", "/root/sld_t"), 0.6, places=5)
                self.assertTrue(nb.set_toggle_state("s0", "/root/tog_t", True))
                self.assertTrue(nb.get_toggle_state("s0", "/root/tog_t"))
                self.assertEqual(nb.update_screen("s0", True), {"events": []})
                self.assertTrue(nb.remove_child("s0", "/root", "img_c"))
                self.assertFalse(nb.control_exists("s0", "/root/img_c"))

                # Exercise overlay scrim + drawer slide with backdrop snapshot cache
                bg = (24, 25, 27, 255)
                f0 = nb.render_rgba_fast(False, bg, False)
                self.assertEqual(f0["dirty"], 2)
                nb.set_visible("s0", "/root/scrim", True, False)
                nb.set_visible("s0", "/root/drawer", True, False)
                for alpha, dx in ((0.2, 140.0), (0.5, 115.0), (0.7, 100.0)):
                    nb.set_alpha("s0", "/root/scrim", alpha)
                    nb.set_position("s0", "/root/drawer", dx, 0.0)
                    f_cached = nb.render_rgba_fast(False, bg, False)
                    f_full = nb.render_rgba_fast(False, bg, True)
                    self.assertEqual(f_cached["dirty"], 2)
                    self.assertEqual(f_cached["rgba"], f_full["rgba"])
                nb.set_visible("s0", "/root/scrim", False, False)
                nb.set_visible("s0", "/root/drawer", False, False)
                f_closed = nb.render_rgba_fast(False, bg, False)
                self.assertEqual(f_closed["rgba"], f0["rgba"])
            finally:
                nb.call = orig_call

            self.assertEqual(rpc_calls, [], "Expected 0 JSON-RPC calls, got: %r" % (rpc_calls,))

    def test_render_rgba_tiles_bit_exact_and_byte_savings_on_real_dll(self):
        """Verify 64x64 tile-diff payload produces 100% bit-exact RGBA on real DLL."""
        import struct

        def _apply_tiles(canvas_ba, width, payload, expected_count):
            count = struct.unpack(">I", payload[:4])[0]
            self.assertEqual(count, expected_count)
            off = 4
            for _ in range(count):
                tx, ty, tw, th = struct.unpack(">HHHH", payload[off:off + 8])
                off += 8
                row_bytes = tw * 4
                for row in range(th):
                    dst = ((ty + row) * width + tx) * 4
                    canvas_ba[dst:dst + row_bytes] = payload[off:off + row_bytes]
                    off += row_bytes
            self.assertEqual(off, len(payload))

        bg = (24, 25, 27, 255)
        cfg = {"phys_width": 1280, "phys_height": 720, "gui_scale": 2.0}
        with HeadlessSession(config=cfg, auto_install=False) as sess:
            ui_json = (
                '{"namespace":"pytile","scr":{"type":"screen","controls":['
                '{"root":{"type":"panel","size":[640,360],"controls":['
                '{"bg":{"type":"image","texture":"","color":[0.12,0.14,0.16,1.0],"keep_ratio":false,"size":[640,360],"layer":1,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"scroll_pane":{"type":"panel","size":[220,260],"offset":[20,50],"clips_children":true,"layer":5,"anchor_from":"top_left","anchor_to":"top_left","controls":['
                '{"card0":{"type":"image","texture":"","color":[0.3,0.5,0.7,1.0],"keep_ratio":false,"size":[200,48],"offset":[10,10],"layer":1,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"card1":{"type":"image","texture":"","color":[0.7,0.4,0.2,1.0],"keep_ratio":false,"size":[200,48],"offset":[10,70],"layer":1,"anchor_from":"top_left","anchor_to":"top_left"}}'
                ']}},'
                '{"drawer":{"type":"image","texture":"","color":[0.2,0.21,0.23,1.0],"keep_ratio":false,"visible":false,"size":[180,360],"layer":806,"anchor_from":"top_left","anchor_to":"top_left","offset":[640,0]}}'
                ']}}]}}'
            )
            sess.bridge.call("register_ui_animations", json_str=ui_json, overwrite=True)
            sess.bridge.call(
                "create_screen",
                screen_id="s0",
                screen_def="pytile.scr",
                is_hud=False,
                push=True,
            )

            full_bytes = 1280 * 720 * 4

            # 1. Frame 0 -> mode=2 (full frame)
            r0 = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r0["mode"], 2)
            self.assertEqual(r0["width"], 1280)
            self.assertEqual(r0["height"], 720)
            self.assertEqual(r0["tile_count"], 0)
            self.assertEqual(len(r0["payload"]), full_bytes)
            canvas = bytearray(r0["payload"])

            # 2. Idle frame -> mode=0 (0 bytes)
            r_idle = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r_idle["mode"], 0)
            self.assertEqual(r_idle["tile_count"], 0)
            self.assertEqual(r_idle["payload"], "")

            # 3. Simulated scroll frame inside scroll_pane -> mode=3, 100% bit-exact
            sess.bridge.set_position("s0", "/root/scroll_pane/card0", 10.0, 22.0)
            sess.bridge.set_position("s0", "/root/scroll_pane/card1", 10.0, 82.0)
            r_scroll = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r_scroll["mode"], 3)
            self.assertGreater(r_scroll["tile_count"], 0)
            self.assertLess(len(r_scroll["payload"]), full_bytes // 3)
            _apply_tiles(canvas, 1280, r_scroll["payload"], r_scroll["tile_count"])
            ref_scroll = sess.render_rgba_fast(False, bg, True)
            self.assertEqual(str(canvas), ref_scroll["rgba"])

            # 4. Simulated drawer slide frame -> mode=3, 100% bit-exact
            sess.bridge.set_visible("s0", "/root/drawer", True, False)
            sess.bridge.set_position("s0", "/root/drawer", 540.0, 0.0)
            r_drw1 = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r_drw1["mode"], 3)
            self.assertLess(len(r_drw1["payload"]), full_bytes // 3)
            _apply_tiles(canvas, 1280, r_drw1["payload"], r_drw1["tile_count"])
            ref_drw1 = sess.render_rgba_fast(False, bg, True)
            self.assertEqual(str(canvas), ref_drw1["rgba"])

            # Next drawer tick (only newly uncovered strip changes!) -> even smaller!
            sess.bridge.set_position("s0", "/root/drawer", 460.0, 0.0)
            r_drw2 = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r_drw2["mode"], 3)
            self.assertLess(len(r_drw2["payload"]), full_bytes // 3)
            _apply_tiles(canvas, 1280, r_drw2["payload"], r_drw2["tile_count"])
            ref_drw2 = sess.render_rgba_fast(False, bg, True)
            self.assertEqual(str(canvas), ref_drw2["rgba"])

            # 5. Hide drawer + change full-screen /bg color (>75% pixels) -> mode=2 fallback
            sess.bridge.set_visible("s0", "/root/drawer", False, False)
            sess.bridge.set_sprite_color("s0", "/root/bg", 0.35, 0.45, 0.55)
            r_full_fb = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r_full_fb["mode"], 2)
            self.assertEqual(r_full_fb["tile_count"], 0)
            self.assertEqual(len(r_full_fb["payload"]), full_bytes)
            ref_full_fb = sess.render_rgba_fast(False, bg, True)
            self.assertEqual(r_full_fb["payload"], ref_full_fb["rgba"])

            # 6. force_full=True -> mode=2 even when unchanged
            r_force = sess.render_rgba_tiles(False, bg, True)
            self.assertEqual(r_force["mode"], 2)
            self.assertEqual(len(r_force["payload"]), full_bytes)

            # 7. Viewport resize -> mode=2 at new dimensions
            sess.set_viewport(640, 360, gui_scale=1.0)
            r_res = sess.render_rgba_tiles(False, bg, False)
            self.assertEqual(r_res["mode"], 2)
            self.assertEqual((r_res["width"], r_res["height"]), (640, 360))
            self.assertEqual(len(r_res["payload"]), 640 * 360 * 4)

    def test_export_display_list_and_texture_registry_on_real_dll(self):
        """Verify MUDL binary DisplayList & Texture Registry C ABI bindings in Python 2.7."""
        import struct

        cfg = {"phys_width": 640, "phys_height": 360, "gui_scale": 2.0}
        with HeadlessSession(config=cfg, auto_install=False) as sess:
            ui_json = (
                '{"namespace":"pymudl","scr":{"type":"screen","controls":['
                '{"root":{"type":"panel","size":[320,180],"controls":['
                '{"bg":{"type":"image","texture":"","color":[0.1,0.2,0.3,1.0],"keep_ratio":false,"size":[320,180],"layer":1,"anchor_from":"top_left","anchor_to":"top_left"}},'
                '{"clip_box":{"type":"panel","size":[100,60],"offset":[20,20],"clips_children":true,"layer":5,"anchor_from":"top_left","anchor_to":"top_left","controls":['
                '{"bar":{"type":"image","texture":"","color":[1.0,0.5,0.0,0.5],"keep_ratio":false,"grayscale":true,"clip_direction":"left","clip_ratio":0.25,"clip_pixelperfect":false,"size":[80,20],"offset":[5,5],"layer":1,"anchor_from":"top_left","anchor_to":"top_left"}}'
                ']}}'
                ']}}]}}'
            )
            sess.bridge.call("register_ui_animations", json_str=ui_json, overwrite=True)
            sess.bridge.call(
                "create_screen",
                screen_id="s0",
                screen_def="pymudl.scr",
                is_hud=False,
                push=True,
            )

            # Intercept JSON-RPC: export_display_list & get_texture_rgba must use direct C ABI!
            rpc_calls = []
            orig_call = sess.bridge.call

            def _trap(op, **kwargs):
                rpc_calls.append(op)
                return orig_call(op, **kwargs)

            sess.bridge.call = _trap
            try:
                mudl = sess.export_display_list()
                self.assertIsInstance(mudl, str)
                self.assertGreaterEqual(len(mudl), 28)

                magic, ver, fb_w, fb_h, qcount, glyph_gen, static_gen = struct.unpack(
                    "<4sIIIIII", mudl[:28]
                )
                self.assertEqual(magic, "MUDL")
                self.assertEqual(ver, 2)
                self.assertEqual((fb_w, fb_h), (640, 360))
                self.assertEqual(qcount, 2)
                self.assertEqual(len(mudl), 28 + qcount * 48)
                self.assertEqual(glyph_gen, 0)
                self.assertEqual(static_gen, 0)
                self.assertEqual(sess.last_quad_count, 2)
                self.assertEqual(sess.last_glyph_atlas_gen, 0)
                self.assertEqual(sess.last_static_atlas_gen, 0)

                info = sess.export_display_list_info()
                self.assertEqual(info["version"], 2)
                self.assertEqual(info["quad_count"], 2)
                self.assertEqual(info["static_atlas_gen"], 0)
                self.assertEqual(info["glyph_atlas_gen"], 0)

                # Unpack quad 0 (bg) and quad 1 (clipped grayscale bar)
                q0 = struct.unpack("<ffffffffhhhhIHH", mudl[28:76])
                self.assertEqual(q0[0:4], (0.0, 0.0, 640.0, 360.0))
                self.assertEqual(q0[8:12], (0, 0, 640, 360))
                self.assertEqual(q0[13], 0)  # tex_id = 0 (solid white)
                self.assertEqual(q0[14], 0)  # flags = 0

                q1 = struct.unpack("<ffffffffhhhhIHH", mudl[76:124])
                # bar logical pos=(25,25), size=(80*0.75=60, 20) @2x => phys (50,50,170,90)
                self.assertEqual(q1[0:4], (50.0, 50.0, 170.0, 90.0))
                # clip_box logical (20,20,100,60) @2x => phys (40,40,240,160)
                self.assertEqual(q1[8:12], (40, 40, 240, 160))
                self.assertEqual(q1[13], 0)
                self.assertEqual(q1[14] & 0x02, 0x02)  # grayscale bit set

                # Verify incremental SetPosition updates quad coordinates cleanly
                sess.bridge.set_position("s0", "/root/clip_box/bar", 15.0, 10.0)
                sess.bridge.update_screen("s0", True)
                mudl2 = sess.export_display_list(no_text=True)
                q1_moved = struct.unpack("<ffffffffhhhhIHH", mudl2[76:124])
                self.assertEqual(q1_moved[0:4], (70.0, 60.0, 190.0, 100.0))

                # Texture registry queries: tex_id=0 (white), tex_id=1 (glyph atlas),
                # tex_id=2 (static atlas), unknown -> None
                t0 = sess.get_texture_rgba(0)
                self.assertIsNotNone(t0)
                self.assertEqual(t0[0:3], (1, 1, 1))
                self.assertEqual(t0[3], "\xff\xff\xff\xff")

                t1 = sess.get_texture_rgba(1)
                self.assertIsNotNone(t1)
                self.assertEqual(t1[0:3], (1, 1, 0))
                self.assertEqual(len(t1[3]), 4)

                t2 = sess.get_texture_rgba(2)
                self.assertIsNotNone(t2)
                self.assertEqual(t2[0:3], (1, 1, 0))
                self.assertEqual(len(t2[3]), 4)

                self.assertIsNone(sess.get_texture_rgba(9999))
                self.assertIsNone(sess.get_texture_rgba(-1))
            finally:
                sess.bridge.call = orig_call

            self.assertEqual(rpc_calls, [], "Expected 0 JSON-RPC calls, got: %r" % (rpc_calls,))

    def test_prewarm_textures_static_atlas_and_inplace_resize_on_real_dll(self):
        """Verify prewarm_textures, StaticAtlas (tex_id=2), and in-place resize via real DLL."""
        import shutil
        import struct
        import zlib

        def _make_png(w, h, rgba):
            raw_row = "\x00" + ("".join(chr(c) for c in rgba) * w)
            raw = raw_row * h
            def _chunk(tag, data):
                crc = zlib.crc32(tag + data) & 0xFFFFFFFF
                return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)
            ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
            return (
                "\x89PNG\r\n\x1a\n"
                + _chunk("IHDR", ihdr)
                + _chunk("IDAT", zlib.compress(raw))
                + _chunk("IEND", "")
            )

        tmp_pack = tempfile.mkdtemp(prefix="mcui_py27_prewarm_")
        try:
            ui_dir = os.path.join(tmp_pack, "textures", "ui")
            os.makedirs(ui_dir)
            with open(os.path.join(ui_dir, "icon_a.png"), "wb") as fp:
                fp.write(_make_png(16, 16, (200, 80, 40, 255)))
            with open(os.path.join(ui_dir, "icon_b.png"), "wb") as fp:
                fp.write(_make_png(24, 24, (40, 180, 220, 255)))

            cfg = {
                "extra_packs": [tmp_pack],
                "phys_width": 640,
                "phys_height": 360,
                "gui_scale": 2.0,
            }
            with HeadlessSession(config=cfg, auto_install=False) as sess:
                count = sess.prewarm_textures(["textures/ui"])
                self.assertEqual(count, 2)
                self.assertEqual(sess.prewarm_textures(["textures/ui"]), 0)

                ui_json = (
                    '{"namespace":"prwpy","scr":{"type":"screen","controls":['
                    '{"root":{"type":"panel","size":["100%","100%"],"anchor_from":"top_left","anchor_to":"top_left","controls":['
                    '{"a":{"type":"image","texture":"textures/ui/icon_a","size":[16,16],"offset":[4,4],"anchor_from":"top_left","anchor_to":"top_left"}},'
                    '{"b":{"type":"image","texture":"textures/ui/icon_b","size":[24,24],"offset":[-4,-4],"anchor_from":"bottom_right","anchor_to":"bottom_right"}}'
                    ']}}]}}'
                )
                sess.bridge.call("register_ui_animations", json_str=ui_json, overwrite=True)
                sess.bridge.call(
                    "create_screen",
                    screen_id="s0",
                    screen_def="prwpy.scr",
                    is_hud=False,
                    push=True,
                )

                info1 = sess.export_display_list_info()
                self.assertEqual(info1["version"], 2)
                self.assertEqual((info1["fb_w"], info1["fb_h"]), (640, 360))
                self.assertEqual(info1["quad_count"], 2)
                self.assertEqual(info1["static_atlas_gen"], 2)

                # Both small textures packed into tex_id == 2 (StaticAtlas)
                buf = info1["buf"]
                q0 = struct.unpack("<ffffffffhhhhIHH", buf[28:76])
                q1 = struct.unpack("<ffffffffhhhhIHH", buf[76:124])
                self.assertEqual(q0[13], 2)
                self.assertEqual(q1[13], 2)

                t2 = sess.get_texture_rgba(2)
                self.assertIsNotNone(t2)
                self.assertEqual(t2[0:3], (1024, 1024, 2))
                self.assertEqual(len(t2[3]), 1024 * 1024 * 4)

                # In-place resize preserves StaticAtlas (gen stays 2) & updates logical layout!
                resize_events = []
                sess.client_system.ListenForEvent(
                    "Minecraft",
                    "Engine",
                    "ScreenSizeChangedClientEvent",
                    self,
                    resize_events.append,
                )
                sc_info = sess.resize(1280, 720, gui_scale=2.0)
                self.assertEqual(sc_info["phys_size"], [1280, 720])
                self.assertEqual(sc_info["logical_size"], [640.0, 360.0])
                self.assertEqual(len(resize_events), 1)
                self.assertEqual(sess.bridge.get_size("s0", "/root"), (640.0, 360.0))
                self.assertEqual(
                    sess.bridge.get_global_position("s0", "/root/b"),
                    (612.0, 332.0),
                )

                info2 = sess.export_display_list_info()
                self.assertEqual((info2["fb_w"], info2["fb_h"]), (1280, 720))
                self.assertEqual(info2["static_atlas_gen"], 2)  # preserved without repacking!
        finally:
            shutil.rmtree(tmp_pack, ignore_errors=True)

    def test_mock_modsdk_write_dedup_cache_and_zero_stale_reads(self):
        """Verify Python-side FFI write-dedup cache skips no-op calls AND never serves stale reads."""
        import mod.client.extraClientApi as clientApi

        def _count_op(op_name):
            return sum(1 for r in self.transport.call_log if r.get("op") == op_name)

        ScreenNodeCls = clientApi.GetScreenNodeCls()
        clientApi.RegisterUI("TestNs", "dedup_scr", ScreenNodeCls, "PyreactBase.navigatorScreen00")
        scr = clientApi.PushScreen("TestNs", "dedup_scr", {})
        img_base = scr.GetBaseUIControl("/root/image_tmpl")
        img = img_base.asImage()
        lbl_base = scr.GetBaseUIControl("/root/label_tmpl")
        lbl = lbl_base.asLabel()
        del self.transport.call_log[:]

        # 1. Repeated no-op SetPosition/SetSize/SetVisible/SetAlpha/SetLayer/SetSprite skip FFI!
        for _ in range(10):
            self.assertTrue(img_base.SetPosition((12.0, 34.0)))
            self.assertTrue(img_base.SetSize((80.0, 40.0), True))
            self.assertTrue(img_base.SetVisible(False, False))
            self.assertTrue(img_base.SetAlpha(0.65))
            self.assertTrue(img_base.SetLayer(7, False, False))
            self.assertTrue(img.SetSprite("textures/ui/white_bg"))

        self.assertEqual(_count_op("set_position"), 1)
        self.assertEqual(_count_op("set_size"), 1)
        self.assertEqual(_count_op("set_visible"), 1)
        self.assertEqual(_count_op("set_alpha"), 1)
        self.assertEqual(_count_op("set_layer"), 1)
        self.assertEqual(_count_op("set_sprite"), 1)

        # 2. Subsequent GetPosition/GetSize/GetVisible/GetLayer hit cache (0 FFI)!
        self.assertEqual(img_base.GetPosition(), (12.0, 34.0))
        self.assertEqual(img_base.GetSize(), (80.0, 40.0))
        self.assertFalse(img_base.GetVisible())
        self.assertEqual(img_base.GetLayer(), 7)
        self.assertEqual(_count_op("get_position"), 0)
        self.assertEqual(_count_op("get_size"), 0)
        self.assertEqual(_count_op("get_visible"), 0)
        self.assertEqual(_count_op("get_layer"), 0)

        # 3. Changing resizeChildren flag (True -> False) MUST NOT be deduped (sets lock flag in Rust!)
        self.assertTrue(img_base.SetSize((80.0, 40.0), False))
        self.assertEqual(_count_op("set_size"), 2)
        self.assertTrue(img_base.SetSize((80.0, 40.0), False))
        self.assertEqual(_count_op("set_size"), 2)

        # 4. UpdateScreen(True) MUST invalidate cached geometry, visibility, and alpha (zero stale reads!)
        scr.UpdateScreen(True)
        self.assertEqual(img_base.GetPosition(), (12.0, 34.0))
        self.assertEqual(img_base.GetSize(), (80.0, 40.0))
        self.assertFalse(img_base.GetVisible())
        self.assertEqual(_count_op("get_position"), 1)
        self.assertEqual(_count_op("get_size"), 1)
        self.assertEqual(_count_op("get_visible"), 1)
        # SetSprite persists safely across UpdateScreen when no bindings changed
        self.assertTrue(img.SetSprite("textures/ui/white_bg"))
        self.assertEqual(_count_op("set_sprite"), 1)

        # 5. Ancestor SetPosition / SetSize MUST invalidate descendant cached geometry!
        root_ctrl = scr.GetBaseUIControl("/root")
        del self.transport.call_log[:]
        # Already cached from step 4 -> 0 FFI reads!
        img_base.GetPosition()
        img_base.GetSize()
        self.assertEqual(_count_op("get_position"), 0)
        self.assertEqual(_count_op("get_size"), 0)
        # Ancestor SetPosition invalidates child geometry!
        root_ctrl.SetPosition((5.0, 5.0))
        img_base.GetPosition()
        img_base.GetSize()
        self.assertEqual(_count_op("get_position"), 1)
        self.assertEqual(_count_op("get_size"), 1)
        # Repeated read hits cache again
        img_base.GetPosition()
        img_base.GetSize()
        self.assertEqual(_count_op("get_position"), 1)
        self.assertEqual(_count_op("get_size"), 1)
        # Ancestor SetSize invalidates child geometry!
        root_ctrl.SetSize((400.0, 200.0), True)
        img_base.GetPosition()
        img_base.GetSize()
        self.assertEqual(_count_op("get_position"), 2)
        self.assertEqual(_count_op("get_size"), 2)

        # 6. SetText MUST invalidate geometry (syncSize updates label size in Rust!)
        lbl_base.GetSize()
        del self.transport.call_log[:]
        lbl.SetText("hello world", True)
        sz = lbl_base.GetSize()
        self.assertGreater(sz[0], 0.0)
        self.assertEqual(_count_op("get_size"), 1)

        # 7. Clone & RemoveChildControl MUST invalidate geometry!
        img_base.GetPosition()
        del self.transport.call_log[:]
        self.assertTrue(scr.Clone("/root/image_tmpl", "/root", "c_dup", False, False))
        img_base.GetPosition()
        self.assertEqual(_count_op("get_position"), 1)
        dup = scr.GetBaseUIControl("/root/c_dup")
        self.assertTrue(scr.RemoveChildControl(dup))
        img_base.GetPosition()
        self.assertEqual(_count_op("get_position"), 2)

        # 8. ScrollView & Slider mutations MUST invalidate cached geometry!
        sv = scr.GetBaseUIControl("/root/scroll_tmpl/scroll_mouse/scroll_view").asScrollView()
        content = sv.GetScrollViewContentControl()
        content.GetPosition()
        del self.transport.call_log[:]
        sv.SetScrollViewPos(42.0)
        content.GetPosition()
        self.assertEqual(_count_op("get_position"), 1)

        sld = scr.GetBaseUIControl("/root/slider_tmpl").asSlider()
        sld.GetSize()
        del self.transport.call_log[:]
        sld.SetSliderValue(0.5)
        sld.GetSize()
        self.assertEqual(_count_op("get_size"), 1)

        # 9. Session.resize MUST invalidate cached geometry & visibility on all live screens!
        img_base.GetSize()
        img_base.GetVisible()
        del self.transport.call_log[:]
        self.session.resize(1280, 720, gui_scale=2.0)
        img_base.GetSize()
        img_base.GetVisible()
        self.assertEqual(_count_op("get_size"), 1)
        self.assertEqual(_count_op("get_visible"), 1)

        # 10. Real DLL end-to-end zero-stale-read test: StackPanel layout + resize + SetText
        with HeadlessSession(
            config={"phys_width": 640, "phys_height": 360, "gui_scale": 2.0},
            auto_install=True,
        ) as rsess:
            import mod.client.extraClientApi as realApi

            RealScreenNodeCls = realApi.GetScreenNodeCls()
            ui_json = (
                '{"namespace":"cache_real","scr":{"type":"screen","controls":['
                '{"root":{"type":"panel","size":["100%","100%"],"anchor_from":"top_left","anchor_to":"top_left","controls":['
                '{"stk":{"type":"stack_panel","orientation":"vertical","size":[100,100],"anchor_from":"top_left","anchor_to":"top_left","controls":['
                '{"a":{"type":"panel","size":[100,20]}},'
                '{"b":{"type":"panel","size":[100,20]}}'
                ']}},'
                '{"lbl":{"type":"label","text":"hi","size":["default","default"],"anchor_from":"top_left","anchor_to":"top_left"}}'
                ']}}]}}'
            )
            rsess.bridge.call("register_ui_animations", json_str=ui_json, overwrite=True)
            realApi.RegisterUI("RealNs", "real_scr", RealScreenNodeCls, "cache_real.scr")
            rscr = realApi.PushScreen("RealNs", "real_scr", {})

            root_c = rscr.GetBaseUIControl("/root")
            a_c = rscr.GetBaseUIControl("/root/stk/a")
            b_c = rscr.GetBaseUIControl("/root/stk/b")
            lbl_c = rscr.GetBaseUIControl("/root/lbl")

            self.assertEqual(root_c.GetSize(), (320.0, 180.0))
            self.assertEqual(b_c.GetPosition(), (0.0, 20.0))

            # Hiding `a` with forceUpdate=True shifts `b` to y=0.0 in Rust -> MUST NOT read stale y=20.0!
            a_c.SetVisible(False, True)
            self.assertEqual(b_c.GetPosition(), (0.0, 0.0))

            # SetText with syncSize=True resizes label in Rust -> MUST NOT read stale width!
            w_before = lbl_c.GetSize()[0]
            lbl_c.asLabel().SetText("a much longer label text string", True)
            self.assertGreater(lbl_c.GetSize()[0], w_before)

            # In-place resize updates `/root` size from (320, 180) -> (640, 360) -> MUST NOT read stale size!
            rsess.resize(1280, 720, gui_scale=2.0)
            self.assertEqual(root_c.GetSize(), (640.0, 360.0))

    def test_clone_o1_cache_skip_subtree_bfs_purge_and_adaption_dedup(self):
        """Verify O(1) new-Clone skip, O(subtree) BFS cache purge, and SetImageAdaptionType dedup."""
        import mod.client.extraClientApi as clientApi

        def _count_op(op_name):
            return sum(1 for r in self.transport.call_log if r.get("op") == op_name)

        ScreenNodeCls = clientApi.GetScreenNodeCls()
        clientApi.RegisterUI("TestNs", "tree_idx_scr", ScreenNodeCls, "PyreactBase.navigatorScreen00")
        scr = clientApi.PushScreen("TestNs", "tree_idx_scr", {})

        # 1. Brand-new Clone() MUST skip _purge_subtree_caches completely in O(1)!
        purge_calls = []
        orig_purge = scr._purge_subtree_caches

        def _spy_purge(root_path):
            purge_calls.append(root_path)
            return orig_purge(root_path)

        scr._purge_subtree_caches = _spy_purge
        try:
            self.assertTrue(scr.Clone("/root/panel_tmpl", "/root", "branch_a", False, False))
            self.assertTrue(scr.Clone("/root/image_tmpl", "/root/branch_a", "leaf_1", False, False))
            self.assertTrue(scr.Clone("/root/button_tmpl", "/root/branch_a", "btn_1", False, False))
            self.assertTrue(scr.Clone("/root/panel_tmpl", "/root", "branch_b", False, False))
            self.assertTrue(scr.Clone("/root/image_tmpl", "/root/branch_b", "leaf_2", False, False))
            self.assertEqual(purge_calls, [])

            # Populate caches on BOTH branches (deep access directly on leaf_1 & leaf_2 without
            # fetching branch_a/branch_b first to verify ancestor-chain tracking!)
            leaf1 = scr.GetBaseUIControl("/root/branch_a/leaf_1").asImage()
            btn1 = scr.GetBaseUIControl("/root/branch_a/btn_1").asButton()
            leaf2 = scr.GetBaseUIControl("/root/branch_b/leaf_2").asImage()

            btn1.SetButtonTouchUpCallback(lambda _a: None)
            leaf1.SetAnimEndCallback("fade", lambda: None)
            leaf1.SetSprite("textures/ui/a")
            leaf1.SetSpriteColor((0.5, 0.6, 0.7))
            leaf1.SetImageAdaptionType("originNineSlice", (2, 2, 3, 3))
            leaf2.SetSprite("textures/ui/b")
            leaf2.SetSpriteColor((0.1, 0.2, 0.3))
            leaf2.SetImageAdaptionType("originNineSlice", (4, 4, 4, 4))

            # 2. SetImageAdaptionType & SetSpriteColor write-dedup skips redundant FFI!
            del self.transport.call_log[:]
            for _ in range(8):
                self.assertTrue(leaf1.SetImageAdaptionType("originNineSlice", (2, 2, 3, 3)))
                self.assertTrue(leaf1.SetSpriteColor((0.5, 0.6, 0.7)))
            self.assertEqual(_count_op("set_image_adaption_type"), 0)
            self.assertEqual(_count_op("set_sprite_color"), 0)

            # Mutating mode or nine-slice data DOES invoke FFI!
            self.assertTrue(leaf1.SetImageAdaptionType("originNineSlice", (3, 3, 3, 3)))
            self.assertTrue(leaf1.SetImageAdaptionType("normal"))
            self.assertTrue(leaf1.SetImageAdaptionType("normal"))
            self.assertEqual(_count_op("set_image_adaption_type"), 2)

            # Binding invalidation clears _adaption_cache & _sprite_color_cache!
            self.session.set_global_bindings({"#dummy": True})
            self.assertTrue(leaf1.SetImageAdaptionType("normal"))
            self.assertTrue(leaf1.SetSpriteColor((0.5, 0.6, 0.7)))
            self.assertEqual(_count_op("set_image_adaption_type"), 3)
            self.assertEqual(_count_op("set_sprite_color"), 1)

            # Re-populate sibling leaf2 caches after binding invalidation
            leaf2.SetSprite("textures/ui/b")
            leaf2.SetImageAdaptionType("originNineSlice", (4, 4, 4, 4))

            # 3. RemoveChildControl("/root/branch_a") purges branch_a subtree ONLY (siblings untouched!)
            self.assertTrue(scr.RemoveChildControl("/root/branch_a"))
            self.assertEqual(purge_calls, ["/root/branch_a"])
            self.assertNotIn("/root/branch_a", scr._tracked_paths)
            self.assertNotIn("/root/branch_a/leaf_1", scr._control_cache)
            self.assertNotIn("/root/branch_a/leaf_1", scr._sprite_cache)
            self.assertNotIn("/root/branch_a/leaf_1", scr._adaption_cache)
            self.assertNotIn("/root/branch_a/leaf_1", scr._sprite_color_cache)
            self.assertNotIn(("/root/branch_a/btn_1", "button_touch_up"), scr._button_callbacks)
            self.assertNotIn(("/root/branch_a/leaf_1", "fade"), scr._anim_callbacks)
            # Sibling branch_b MUST remain intact!
            self.assertIn("/root/branch_b/leaf_2", scr._control_cache)
            self.assertIn("/root/branch_b/leaf_2", scr._adaption_cache)
            self.assertIn("/root/branch_b/leaf_2", scr._sprite_cache)

            # 4. Overwriting an ALREADY-TRACKED path via Clone() DOES purge that subtree!
            self.assertTrue(scr.Clone("/root/panel_tmpl", "/root", "branch_b", False, False))
            self.assertEqual(purge_calls, ["/root/branch_a", "/root/branch_b"])
            self.assertNotIn("/root/branch_b/leaf_2", scr._control_cache)
            self.assertNotIn("/root/branch_b/leaf_2", scr._adaption_cache)
        finally:
            scr._purge_subtree_caches = orig_purge

    def test_wave1a_slider_gesture_cold_audit_hit_test_and_rendered_rects_real_dll(self):
        """End-to-end Python 2.7 + real DLL verification for Wave 1A RE fixes and audit APIs."""
        import shutil
        import struct
        import zlib

        def _make_png(w, h, rgba):
            raw_row = "\x00" + ("".join(chr(c) for c in rgba) * w)
            raw = raw_row * h
            def _chunk(tag, data):
                crc = zlib.crc32(tag + data) & 0xFFFFFFFF
                return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)
            ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
            return (
                "\x89PNG\r\n\x1a\n"
                + _chunk("IHDR", ihdr)
                + _chunk("IDAT", zlib.compress(raw))
                + _chunk("IEND", "")
            )

        tmp_pack = tempfile.mkdtemp(prefix="mcui_py27_wave1a_")
        try:
            skin_dir = os.path.join(tmp_pack, "textures", "pyreact_ore", "skin")
            os.makedirs(skin_dir)
            with open(os.path.join(skin_dir, "btn.png"), "wb") as fp:
                fp.write(_make_png(8, 8, (220, 60, 40, 255)))
            with open(os.path.join(skin_dir, "hover_warm.png"), "wb") as fp:
                fp.write(_make_png(8, 8, (40, 200, 90, 255)))
            with open(os.path.join(skin_dir, "transparent.png"), "wb") as fp:
                fp.write(_make_png(4, 4, (0, 0, 0, 0)))

            cfg = {
                "extra_packs": [tmp_pack],
                "phys_width": 640,
                "phys_height": 360,
                "gui_scale": 2.0,
            }
            with HeadlessSession(config=cfg, auto_install=True) as rsess:
                import mod.client.extraClientApi as api

                ViewBinder = api.GetViewBinderCls()
                ScreenNodeCls = api.GetScreenNodeCls()

                ui_json = (
                    '{"namespace":"w1apy","scr":{"type":"screen","controls":['
                    '{"btn":{"type":"button","anchor_from":"top_left","anchor_to":"top_left","offset":[10,10],"size":[60,24],"layer":5,"controls":['
                    '{"default":{"type":"image","texture":"textures/pyreact_ore/skin/btn","size":["100%","100%"]}},'
                    '{"hover":{"type":"image","texture":"textures/pyreact_ore/skin/hover_warm","size":["100%","100%"]}},'
                    '{"pressed":{"type":"image","texture":"textures/pyreact_ore/skin/btn","size":["100%","100%"]}},'
                    '{"trans":{"type":"image","texture":"textures/pyreact_ore/skin/transparent","size":["100%","100%"]}}'
                    ']}},'
                    '{"gbtn":{"type":"button","is_handle_button_move_event":true,"anchor_from":"top_left","anchor_to":"top_left","offset":[90,10],"size":[60,24],"layer":5,"controls":['
                    '{"default":{"type":"image","texture":"textures/pyreact_ore/skin/btn","size":["100%","100%"]}},'
                    '{"hover":{"type":"image","texture":"textures/pyreact_ore/skin/hover_warm","size":["100%","100%"]}},'
                    '{"pressed":{"type":"image","texture":"textures/pyreact_ore/skin/btn","size":["100%","100%"]}}'
                    ']}},'
                    '{"preloader":{"type":"image","texture":"textures/pyreact_ore/skin/hover_warm","anchor_from":"top_left","anchor_to":"top_left","offset":[0,0],"size":[1,1],"alpha":0.002}},'
                    '{"sld":{"type":"slider","anchor_from":"top_left","anchor_to":"top_left","offset":[10,60],"size":[100,16],"slider_name":"vol","slider_direction":"horizontal"}}'
                    ']}}'
                )
                rsess.bridge.call("register_ui_animations", json_str=ui_json, overwrite=True)

                slider_events = []

                class Wave1AScreen(ScreenNodeCls):
                    @ViewBinder.binding(
                        ViewBinder.BF_SliderChanged | ViewBinder.BF_SliderFinished,
                        "vol",
                    )
                    def on_slider(self, value, is_finish):
                        slider_events.append((value, is_finish))

                api.RegisterUI("W1ANs", "w1a_scr", Wave1AScreen, "w1apy.scr")
                scr = api.PushScreen("W1ANs", "w1a_scr", {})

                # 1. Strict Windows 3.11 parity (`spec_02_win311_delta`):
                #    - Normal `btn` has NO `is_handle_button_move_event: true` -> NO GestureComponent!
                #      - `SetHandleButtonMoveEvent` does NOT exist on ButtonUIControl.
                #      - Dragging OUT while held clears `/pressed` -> `/default` with ZERO move_out / touch_move!
                #      - Dragging BACK IN while held shows `/hover` (RAISED, NEVER `/pressed`)!
                #      - Releasing inside fires `TouchUp`!
                #    - Gesture `gbtn` (`is_handle_button_move_event: true`):
                #      - In PC Mouse mode: emits ZERO `button_touch_move(4)` (`0x147549250` + `0x1475499b0`)!
                #      - In Touch mode: emits `button_touch_move(4)` even outside rect with exact TouchPosX/Y!
                move_events = []
                move_out_events = []
                up_events = []
                cancel_events = []
                hover_in_events = []
                btn = scr.GetBaseUIControl("/btn").asButton()
                self.assertFalse(hasattr(btn, "SetHandleButtonMoveEvent"))
                btn.AddTouchEventParams({"isSwallow": True})
                btn.AddHoverEventParams({"tag": "h1"})
                btn.SetButtonTouchMoveCallback(move_events.append)
                btn.SetButtonTouchMoveOutCallback(move_out_events.append)
                btn.SetButtonTouchUpCallback(up_events.append)
                btn.SetButtonTouchCancelCallback(cancel_events.append)
                btn.SetButtonHoverInCallback(hover_in_events.append)

                rsess.move_mouse(40.0, 40.0)
                self.assertEqual(len(hover_in_events), 1)
                self.assertEqual(hover_in_events[0]["AddHoverEventParams"], {"tag": "h1"})
                rsess.mouse_down(40.0, 40.0)
                self.assertTrue(scr.GetBaseUIControl("/btn/pressed").GetVisible())
                # Drag OUT while held -> skin pops UP to /default, ZERO move_out, ZERO touch_move!
                rsess.move_mouse(300.0, 200.0)
                self.assertEqual(move_events, [])
                self.assertEqual(move_out_events, [])
                self.assertTrue(scr.GetBaseUIControl("/btn/default").GetVisible())
                self.assertFalse(scr.GetBaseUIControl("/btn/pressed").GetVisible())
                # Drag BACK IN while held -> skin stays RAISED (/hover), NOT /pressed!
                rsess.move_mouse(40.0, 40.0)
                self.assertTrue(scr.GetBaseUIControl("/btn/hover").GetVisible())
                self.assertFalse(scr.GetBaseUIControl("/btn/pressed").GetVisible())
                # Release back inside -> TouchUp (NOT cancel)!
                rsess.mouse_up(40.0, 40.0)
                self.assertEqual(len(up_events), 1)
                self.assertEqual(len(cancel_events), 0)
                self.assertEqual(up_events[0]["AddTouchEventParams"], {"isSwallow": True})

                # Gesture button `gbtn`: PC Mouse mode MUST block TouchMove(4); Touch mode emits it!
                # Meanwhile official ActorMotionComponent.GetMousePosition() MUST track live UI
                # logical coords during PC held drag (and return None on non-PC platform != 0)!
                g_moves = []
                g_cancels = []
                gbtn = scr.GetBaseUIControl("/gbtn").asButton()
                gbtn.AddTouchEventParams({"isSwallow": True})
                gbtn.SetButtonTouchMoveCallback(g_moves.append)
                gbtn.SetButtonTouchCancelCallback(g_cancels.append)

                pid = api.GetLocalPlayerId()
                motion_comp = api.GetEngineCompFactory().CreateActorMotion(pid)
                self.assertEqual(motion_comp.GetEntityId(), pid)

                rsess.move_mouse(220.0, 40.0)   # inside gbtn logical [90..150, 10..34] -> phys [180..300, 20..68]
                self.assertAlmostEqual(motion_comp.GetMousePosition()[0], 110.0, places=3)
                self.assertAlmostEqual(motion_comp.GetMousePosition()[1], 20.0, places=3)
                rsess.mouse_down(220.0, 40.0)
                self.assertAlmostEqual(api.GetTouchPos()[0], 110.0, places=3)
                self.assertAlmostEqual(api.GetTouchPos()[1], 20.0, places=3)
                rsess.move_mouse(300.0, 200.0)
                self.assertEqual(g_moves, [])   # PC Mouse mode double-blocks TouchMove(4)!
                self.assertAlmostEqual(motion_comp.GetMousePosition()[0], 150.0, places=3)
                self.assertAlmostEqual(motion_comp.GetMousePosition()[1], 100.0, places=3)
                self.assertAlmostEqual(api.GetTouchPos()[0], 110.0, places=3)  # still press point!
                rsess.context.platform = 1
                self.assertIsNone(motion_comp.GetMousePosition())
                rsess.context.platform = 0
                rsess.mouse_up(300.0, 200.0)
                self.assertEqual(len(g_cancels), 1)

                # Switch to Touch mode: `gbtn` DOES emit TouchMove(4) outside rect, and `btn` clears hover!
                rsess.set_viewport(640, 360, gui_scale=2.0, touch_mode=True)
                self.assertFalse(scr.GetBaseUIControl("/btn/hover").GetVisible())
                rsess.mouse_down(220.0, 40.0)
                rsess.move_mouse(300.0, 200.0)  # logical (150, 100)
                self.assertEqual(len(g_moves), 1)
                self.assertEqual(g_moves[0]["TouchEvent"], 4)
                self.assertEqual(g_moves[0]["ButtonState"], 1)
                self.assertAlmostEqual(g_moves[0]["TouchPosX"], 150.0, places=3)
                self.assertAlmostEqual(g_moves[0]["TouchPosY"], 100.0, places=3)
                rsess.mouse_up(300.0, 200.0)
                rsess.mouse_down(40.0, 40.0)
                rsess.mouse_up(40.0, 40.0)
                self.assertFalse(scr.GetBaseUIControl("/btn/hover").GetVisible())
                self.assertTrue(scr.GetBaseUIControl("/btn/default").GetVisible())
                rsess.set_viewport(640, 360, gui_scale=2.0, touch_mode=False)

                # 2. SliderComponent: mouse_down does NOT fire SliderChanged; drag + up commits!
                del slider_events[:]
                rsess.move_mouse(60.0, 136.0)   # logical (30, 68) => norm = 0.2
                rsess.mouse_down(60.0, 136.0)
                self.assertEqual(slider_events, [])
                rsess.move_mouse(160.0, 136.0)  # logical (80, 68) => norm = 0.7
                self.assertEqual(len(slider_events), 1)
                self.assertAlmostEqual(slider_events[0][0], 0.7, places=3)
                self.assertFalse(slider_events[0][1])
                rsess.mouse_up(180.0, 136.0)    # logical (90, 68) => norm = 0.8
                self.assertEqual(len(slider_events), 2)
                self.assertAlmostEqual(slider_events[1][0], 0.8, places=3)
                self.assertTrue(slider_events[1][1])

                # 3. Cold-texture audit: Frame 0 skips & records misses (including alpha=0.002 preloader),
                #    Frame 1 draws normally with 0 new misses, hover has 0 cold misses!
                rsess.set_cold_texture_audit(True)
                rsess.reset_warm_textures()
                f0 = rsess.render_rgba_fast(bg_rgba=(5, 6, 7, 255))
                self.assertGreater(f0["dirty"], 0)
                misses0 = rsess.take_cold_misses()
                self.assertIn("textures/pyreact_ore/skin/btn", misses0)
                self.assertIn("textures/pyreact_ore/skin/hover_warm", misses0)
                warm = rsess.get_warm_textures()
                self.assertIn("textures/pyreact_ore/skin/btn", warm)
                self.assertIn("textures/pyreact_ore/skin/hover_warm", warm)

                # Frame 1 draws btn AND hovering btn uses preloaded hover_warm with ZERO cold misses!
                f1 = rsess.render_rgba_fast(bg_rgba=(5, 6, 7, 255))
                self.assertGreater(f1["dirty"], 0)
                self.assertEqual(rsess.take_cold_misses(), [])
                rsess.move_mouse(40.0, 40.0)
                rsess.render_rgba_fast(bg_rgba=(5, 6, 7, 255))
                self.assertEqual(rsess.take_cold_misses(), [])
                rsess.set_cold_texture_audit(False)

                # 4. hit_test & get_rendered_rects
                hit_btn = rsess.hit_test(30.0, 20.0)
                self.assertIsNotNone(hit_btn)
                self.assertEqual(hit_btn["path"], "/btn")
                self.assertEqual(hit_btn["kind"], "button")
                self.assertEqual(hit_btn["rect"], [10.0, 10.0, 60.0, 24.0])
                self.assertEqual(hit_btn["all_hits"], ["/btn"])

                hit_sld = rsess.hit_test(60.0, 68.0)
                self.assertIsNotNone(hit_sld)
                self.assertEqual(hit_sld["path"], "/sld")
                self.assertEqual(hit_sld["kind"], "slider")

                self.assertIsNone(rsess.hit_test(300.0, 170.0))

                rects = rsess.get_rendered_rects()
                rect_paths = [r["path"] for r in rects]
                self.assertIn("/btn/hover", rect_paths)
                self.assertNotIn("/btn/trans", rect_paths)
        finally:
            shutil.rmtree(tmp_pack, ignore_errors=True)

    def test_strict_netease_311_public_api_whitelist_and_button_gating(self):
        """Every public attr on mock_modsdk controls & ScreenNode MUST exist in real NetEase 3.11."""
        from mcui_headless.mock_modsdk import (
            ActorMotionComponent,
            BaseUIControl,
            ButtonUIControl,
            GameComponent,
            GridUIControl,
            ImageUIControl,
            InputPanelUIControl,
            ItemRendererUIControl,
            LabelUIControl,
            NeteasePaperDollUIControl,
            ScreenNode,
            ScrollViewUIControl,
            SliderUIControl,
            StackPanelUIControl,
            SwitchToggleUIControl,
            TextEditBoxUIControl,
        )

        # Reflected directly from live NetEase 3.11.0.499929 (`docs/spec_02_win311_delta.md` §3.4)
        base_whitelist = frozenset((
            "FullPath", "GetAnchorFrom", "GetAnchorTo", "GetChildByName",
            "GetChildByPath", "GetClipOffset", "GetClipsChildren",
            "GetFullPosition", "GetFullSize", "GetGlobalPosition", "GetLayer",
            "GetMaxSize", "GetMinSize", "GetPath", "GetPosition",
            "GetPropertyBag", "GetSize", "GetVisible",
            "IsAnimEndCallbackRegistered", "PauseAnimation", "PlayAnimation",
            "RemoveAnimEndCallback", "RemoveAnimation", "SetAlpha",
            "SetAnchorFrom", "SetAnchorTo", "SetAnimEndCallback",
            "SetAnimation", "SetClipOffset", "SetClipsChildren",
            "SetFullPosition", "SetFullSize", "SetGlobalPosition", "SetLayer",
            "SetMaxSize", "SetMinSize", "SetPosition", "SetPropertyBag",
            "SetSize", "SetTouchEnable", "SetVisible", "StopAnimation",
            "SupportedAnimProperties", "asButton", "asGrid", "asImage",
            "asInputPanel", "asItemRenderer", "asLabel", "asMiniMap",
            "asNeteaseComboBox", "asNeteasePaperDoll", "asProgressBar",
            "asScrollView", "asSelectionWheel", "asSlider", "asStackPanel",
            "asSwitchToggle", "asTextEditBox", "getUISubClasses",
            "resetAnimation",
        ))
        class_whitelists = {
            BaseUIControl: base_whitelist,
            ButtonUIControl: base_whitelist | frozenset((
                "AddHoverEventParams", "AddTouchEventParams",
                "OnButtonHoverCallback", "OnButtonTouchCallback",
                "SetButtonHoverInCallback", "SetButtonHoverOutCallback",
                "SetButtonScreenExitCallback", "SetButtonTouchCancelCallback",
                "SetButtonTouchDownCallback", "SetButtonTouchMoveCallback",
                "SetButtonTouchMoveInCallback", "SetButtonTouchMoveOutCallback",
                "SetButtonTouchUpCallback",
            )),
            GridUIControl: base_whitelist | frozenset((
                "GetGridItem", "SetGridDimension",
            )),
            ImageUIControl: base_whitelist | frozenset((
                "GetClipDirection", "GetGlobalRotateAngle",
                "GetGlobalRotatePoint", "GetRotateAngle", "GetRotatePivot",
                "GetRotateRect", "Rotate", "RotateAround", "SetClipDirection",
                "SetImageAdaptionType", "SetRotatePivot", "SetSprite",
                "SetSpriteClipRatio", "SetSpriteColor", "SetSpriteGray",
                "SetSpritePlatformFrame", "SetSpritePlatformHead",
                "SetSpritePlatformHeadById", "SetSpriteUV", "SetSpriteUVSize",
                "SetUiAnimFlipbookEndEventEnabled",
            )),
            InputPanelUIControl: base_whitelist | frozenset((
                "GetIsModal", "GetIsSwallow", "GetOffsetDelta", "ResetDrag",
                "SetIsModal", "SetIsSwallow", "SetOffsetDelta",
            )),
            ItemRendererUIControl: base_whitelist | frozenset((
                "GetUiItem", "SetUiItem",
            )),
            LabelUIControl: base_whitelist | frozenset((
                "DisableTextShadow", "EnableTextShadow", "GetText",
                "GetTextAlignment", "GetTextColor", "GetTextLinePadding",
                "IsTextShadowEnabled", "SetText", "SetTextAlignment",
                "SetTextColor", "SetTextFont", "SetTextFontSize",
                "SetTextLinePadding",
            )),
            NeteasePaperDollUIControl: base_whitelist | frozenset((
                "GetModelId", "RenderBlockGeometryModel", "RenderEntity",
                "RenderSkeletonModel",
            )),
            ScrollViewUIControl: base_whitelist | frozenset((
                "GetScrollViewContentControl", "GetScrollViewContentPath",
                "GetScrollViewPercentValue", "GetScrollViewPos",
                "SetScrollViewPercentValue", "SetScrollViewPos",
            )),
            SliderUIControl: base_whitelist | frozenset((
                "GetSliderValue", "SetSliderValue",
            )),
            StackPanelUIControl: base_whitelist | frozenset((
                "GetOrientation", "SetOrientation",
            )),
            SwitchToggleUIControl: base_whitelist | frozenset((
                "GetToggleState", "SetToggleState",
            )),
            TextEditBoxUIControl: base_whitelist | frozenset((
                "GetEditText", "SetEditBoxReturnKeyType", "SetEditText",
                "SetEditTextMaxLength",
            )),
            ScreenNode: frozenset((
                "Clone", "Create", "Destroy", "GetAllChildrenPath",
                "GetBaseUIControl", "GetChildrenName", "OnActive", "OnDeactive",
                "RemoveChildControl", "SetIgnoreButtonHoverStyle", "SetRemove",
                "SetScreenVisible", "SetSelectControl", "SetStackGridCount",
                "Update", "UpdateScreen",
            )),
            GameComponent: frozenset((
                "GetClipboardContent", "GetFps", "GetScreenSize",
                "GetScreenViewInfo", "SetClipboardContent",
            )),
            ActorMotionComponent: frozenset((
                "BeginSprinting", "Destroy", "EndSprinting", "GetEntityId",
                "GetInputVector", "GetKey", "GetMotion", "GetMousePosition",
                "GetTag", "LockInputVector", "LockVerticalMove", "SetKey",
                "SetMotion", "SetRotationSpeed", "SetSpeedInLiquid", "SetTag",
                "UnLockVerticalMove", "UnlockInputVector", "inputMoveVector",
                "mEntityId", "mIsPC", "motion",
            )),
        }

        for cls, allowed in class_whitelists.iteritems():
            public = set(a for a in dir(cls) if not a.startswith("_"))
            illegal = sorted(public - allowed)
            self.assertEqual(
                illegal,
                [],
                "%s exposes non-NetEase-3.11 public attrs: %r" % (cls.__name__, illegal),
            )

        # Verify AddTouchEventParams / AddHoverEventParams / mIsPC / TouchMode gating
        import mod.client.extraClientApi as clientApi
        ScreenNodeCls = clientApi.GetScreenNodeCls()
        clientApi.RegisterUI("GateNs", "gate_scr", ScreenNodeCls, "ns.gate_scr")
        scr = clientApi.PushScreen("GateNs", "gate_scr", {})
        btn = scr.GetBaseUIControl("/root/button_tmpl").asButton()

        hits = []
        btn.SetButtonTouchUpCallback(lambda a: hits.append(("up", a)))
        btn.SetButtonHoverInCallback(lambda a: hits.append(("hover_in", a)))

        # WITHOUT AddTouchEventParams / AddHoverEventParams -> ZERO callbacks fire!
        self.transport.pending_input_events.extend([
            {"kind": "button_touch_up", "screen_id": "gate_scr", "control_path": "/root/button_tmpl", "payload": {}},
            {"kind": "button_hover_in", "screen_id": "gate_scr", "control_path": "/root/button_tmpl", "payload": {"isHoverIn": True}},
        ])
        self.session.mouse_up(10.0, 10.0)
        self.assertEqual(hits, [])

        # Non-PC platform (`platform != 0`): AddHoverEventParams returns False and never registers!
        self.session.context.platform = 1
        self.assertFalse(btn.AddHoverEventParams({"p": 1}))
        self.transport.pending_input_events.append(
            {"kind": "button_hover_in", "screen_id": "gate_scr", "control_path": "/root/button_tmpl", "payload": {"isHoverIn": True}}
        )
        self.session.move_mouse(10.0, 10.0)
        self.assertEqual(hits, [])

        # PC platform (`platform == 0`): AddHoverEventParams succeeds; suppressed in touch_mode, fires in Mouse mode!
        self.session.context.platform = 0
        self.assertTrue(btn.AddHoverEventParams({"p": 2}))
        self.assertTrue(btn.AddTouchEventParams({"isSwallow": True}))

        self.session.context.touch_mode = True
        self.transport.pending_input_events.append(
            {"kind": "button_hover_in", "screen_id": "gate_scr", "control_path": "/root/button_tmpl", "payload": {"isHoverIn": True}}
        )
        self.session.move_mouse(10.0, 10.0)
        self.assertEqual(hits, [])

        self.session.context.touch_mode = False
        self.transport.pending_input_events.extend([
            {"kind": "button_hover_in", "screen_id": "gate_scr", "control_path": "/root/button_tmpl", "payload": {"isHoverIn": True}},
            {"kind": "button_touch_up", "screen_id": "gate_scr", "control_path": "/root/button_tmpl", "payload": {}},
        ])
        self.session.mouse_up(10.0, 10.0)
        self.assertEqual([h[0] for h in hits], ["hover_in", "up"])
        self.assertEqual(hits[0][1]["AddHoverEventParams"], {"p": 2})
        self.assertEqual(hits[1][1]["AddTouchEventParams"], {"isSwallow": True})

    def test_stage13_r3_hover_penetration_and_r4_input_apis_on_real_dll(self):
        """End-to-end Python 2.7 + real DLL tests for Stage 13 R3 & R4."""
        cfg = {"phys_width": 640, "phys_height": 360, "gui_scale": 2.0}
        with HeadlessSession(config=cfg, auto_install=True) as rsess:
            import mod.client.extraClientApi as api

            ScreenNodeCls = api.GetScreenNodeCls()
            ViewBinder = api.GetViewBinderCls()

            # 1. Shared session & GameComponent clipboard (Py2.7 UTF-8 str + unicode CJK/emoji)
            game = api.GetEngineCompFactory().CreateGame(api.GetLevelId())
            self.assertEqual(rsess.get_clipboard(), "")
            self.assertEqual(game.GetClipboardContent(), "")
            self.assertTrue(rsess.set_clipboard("中文剪贴板\xf0\x9f\x98\x80"))
            clip_game = game.GetClipboardContent()
            self.assertIsInstance(clip_game, str)
            self.assertEqual(clip_game, "中文剪贴板\xf0\x9f\x98\x80")
            self.assertTrue(game.SetClipboardContent(u"回写\u200b\ufdd0内容"))
            clip_sess = rsess.get_clipboard()
            self.assertIsInstance(clip_sess, str)
            self.assertEqual(clip_sess, u"回写\u200b\ufdd0内容".encode("utf-8"))

            # 2. SetSelectControl + OnKeyPressInGame + UTF-8 U+FDD0/\u200b/CJK/emoji + Backspace + BF_EditFinished
            ui_r4 = (
                '{"namespace":"s13r4","scr":{"type":"screen","controls":['
                '{"ed_nofocus":{"type":"edit_box","focus_enabled":false,"text_box_name":"%s13.nf","size":[80,20],"controls":[{"display_text":{"type":"label","size":["100%","100%"]}}]}},'
                '{"ed_a":{"type":"edit_box","focus_enabled":true,"max_length":32,"text_box_name":"%s13.box","offset":[-10000,-10000],"size":[1,1],"controls":[{"display_text":{"type":"label","size":["100%","100%"]}}]}},'
                '{"ed_b":{"type":"edit_box","focus_enabled":true,"enabled_newline":true,"text_box_name":"%s13.box","offset":[-10000,-10000],"size":[1,1],"controls":[{"display_text":{"type":"label","size":["100%","100%"]}}]}}'
                ']}}'
            )
            rsess.bridge.call("register_ui_animations", json_str=ui_r4, overwrite=True)

            edit_changed = []
            edit_finished = []
            key_events = []

            class R4Screen(ScreenNodeCls):
                @ViewBinder.binding(ViewBinder.BF_EditChanged, "%s13.box")
                def on_changed(self, args):
                    edit_changed.append(dict(args))

                @ViewBinder.binding(ViewBinder.BF_EditFinished, "%s13.box")
                def on_finished(self, args):
                    edit_finished.append(dict(args))

            rsess.client_system.ListenForEvent(
                api.GetEngineNamespace(),
                api.GetEngineSystemName(),
                "OnKeyPressInGame",
                self,
                key_events.append,
            )
            api.RegisterUI("S13Ns", "r4_scr", R4Screen, "s13r4.scr")
            scr = api.PushScreen("S13Ns", "r4_scr", {})

            # focus_enabled=false rejected!
            self.assertFalse(scr.SetSelectControl("/ed_nofocus", True))

            # focus_enabled=true offscreen box selected!
            self.assertTrue(scr.SetSelectControl("/ed_a", True))
            self.assertEqual(
                scr.GetBaseUIControl("/ed_a/display_text").GetPropertyBag().get("#text_edit_selected"),
                True,
            )

            # UTF-8 U+FDD0 + \u200b + CJK + emoji roundtrip & Backspace pops 1 full UTF-8 char
            ed_a = scr.GetBaseUIControl("/ed_a").asTextEditBox()
            guard = (u"\ufdd0\u200b").encode("utf-8")
            self.assertTrue(ed_a.SetEditText(guard))
            self.assertEqual(ed_a.GetEditText(), guard)

            rsess.key_press(0, True, text=u"中文\U0001f600")
            self.assertEqual(ed_a.GetEditText(), guard + "中文\xf0\x9f\x98\x80")
            self.assertEqual(len(edit_changed), 3)
            self.assertIsInstance(edit_changed[-1]["text"], str)
            self.assertFalse(edit_changed[-1]["Finish"])
            self.assertEqual(len(key_events), 1)
            self.assertEqual(key_events[0]["screenName"], "scr")
            self.assertEqual(key_events[0]["key"], "0")
            self.assertEqual(key_events[0]["isDown"], "1")

            # Backspace pops 4-byte emoji -> leaves guard + "中文"
            rsess.key_press(8, True)
            self.assertEqual(ed_a.GetEditText(), guard + "中文")
            self.assertEqual(key_events[-1]["key"], "8")
            self.assertEqual(key_events[-1]["isDown"], "1")
            # "\b" pops 3-byte CJK '文' -> leaves guard + "中"
            rsess.key_press(8, True, text="\b")
            self.assertEqual(ed_a.GetEditText(), guard + "中")

            # Switching selection to /ed_b fires BF_EditFinished (Finish=False, Mode="Cancel") for /ed_a!
            self.assertEqual(len(edit_finished), 0)
            self.assertTrue(scr.SetSelectControl("/ed_b", True))
            self.assertEqual(len(edit_finished), 1)
            self.assertEqual(edit_finished[0]["controlPath"], "/ed_a")
            self.assertFalse(edit_finished[0]["Finish"])
            self.assertEqual(edit_finished[0]["Mode"], "Cancel")

            # /ed_b has enabled_newline=true -> Enter appends "\n" and does NOT finish
            rsess.key_press(13, True)
            self.assertEqual(scr.GetBaseUIControl("/ed_b").asTextEditBox().GetEditText(), "\n")
            self.assertEqual(len(edit_finished), 1)

            # SetSelectControl(False) deselects /ed_b & fires BF_EditFinished (Finish=False)!
            self.assertTrue(scr.SetSelectControl("/ed_b", False))
            self.assertEqual(len(edit_finished), 2)
            self.assertEqual(edit_finished[1]["controlPath"], "/ed_b")
            self.assertFalse(edit_finished[1]["Finish"])
            self.assertEqual(edit_finished[1]["Mode"], "Cancel")

            # Re-select /ed_a and press Escape (27) -> deselects & fires BF_EditFinished (Finish=False)!
            self.assertTrue(scr.SetSelectControl("/ed_a", True))
            rsess.key_press(27, True)
            self.assertEqual(len(edit_finished), 3)
            self.assertEqual(edit_finished[2]["controlPath"], "/ed_a")
            self.assertFalse(edit_finished[2]["Finish"])
            self.assertEqual(edit_finished[2]["Mode"], "Cancel")

            # Re-select single-line /ed_a and press Enter (13) -> submits with Finish=True, Mode="Finished"!
            self.assertTrue(scr.SetSelectControl("/ed_a", True))
            rsess.key_press(13, True)
            self.assertEqual(len(edit_finished), 4)
            self.assertEqual(edit_finished[3]["controlPath"], "/ed_a")
            self.assertTrue(edit_finished[3]["Finish"])
            self.assertEqual(edit_finished[3]["Mode"], "Finished")

            # 3. C++ 0x6fd7b20 hover penetration parity on real DLL
            def _make_r3_ui(ns, box_hover_enabled):
                he = "true" if box_hover_enabled else "false"
                return (
                    '{"namespace":"%s","scr":{"type":"screen","controls":['
                    '{"bg_btn":{"type":"button","anchor_from":"top_left","anchor_to":"top_left","offset":[10,10],"size":[120,40],"layer":10}},'
                    '{"hidden_tab":{"type":"panel","visible":false,"anchor_from":"top_left","anchor_to":"top_left","offset":[-500,-500],"size":[100,20],"layer":12,"controls":['
                    '{"slider_box":{"type":"slider_box","size":[16,16],"layer":4,"hover_enabled":%s,"consume_hover_events":false}}'
                    ']}},'
                    '{"modal_btn":{"type":"button","anchor_from":"top_left","anchor_to":"top_left","offset":[10,10],"size":[120,40],"layer":1308}}'
                    ']}}'
                ) % (ns, he)

            # 3a. hover_enabled=false on hidden offscreen slider_box reproduces penetration bug!
            rsess.bridge.call("register_ui_animations", json_str=_make_r3_ui("s13r3_bug", False), overwrite=True)
            api.RegisterUI("S13Ns", "r3_bug", ScreenNodeCls, "s13r3_bug.scr")
            scr_bug = api.PushScreen("S13Ns", "r3_bug", {})
            bug_hovers = []
            for p in ("/modal_btn", "/bg_btn"):
                b = scr_bug.GetBaseUIControl(p).asButton()
                b.AddHoverEventParams()
                b.SetButtonHoverInCallback(lambda a, _l=bug_hovers: _l.append(a["ButtonPath"]))
            rsess.move_mouse(60.0, 50.0)
            self.assertIn("/modal_btn", bug_hovers)
            self.assertIn("/bg_btn", bug_hovers)

            # 3b. hover_enabled=true + consume_hover_events=false fixes penetration!
            rsess.bridge.call("register_ui_animations", json_str=_make_r3_ui("s13r3_fix", True), overwrite=True)
            api.RegisterUI("S13Ns", "r3_fix", ScreenNodeCls, "s13r3_fix.scr")
            scr_fix = api.PushScreen("S13Ns", "r3_fix", {})
            fix_hovers = []
            for p in ("/modal_btn", "/bg_btn"):
                b = scr_fix.GetBaseUIControl(p).asButton()
                b.AddHoverEventParams()
                b.SetButtonHoverInCallback(lambda a, _l=fix_hovers: _l.append(a["ButtonPath"]))
            rsess.move_mouse(60.0, 50.0)
            self.assertEqual(fix_hovers, ["/modal_btn"])


if __name__ == "__main__":
    unittest.main()
