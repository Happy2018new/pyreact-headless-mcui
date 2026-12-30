# -*- coding: utf-8 -*-
"""Pure-stdlib Python 2.7 ``ctypes`` bridge to ``mcui_headless.dll``.

Implements the complete C ABI and JSON-RPC protocol documented in
``docs/FFI_PROTOCOL.md`` with zero third-party dependencies:

- Auto-locates ``mcui_headless.dll`` via explicit path, ``MCUI_HEADLESS_DLL``,
  ``<repo>/target/release/mcui_headless.dll``, or
  ``<repo>/target/debug/mcui_headless.dll``.
- Uses ``ctypes.c_void_p`` for ``mcui_engine_call`` return values so every
  heap-allocated JSON response string is copied via ``ctypes.string_at`` and
  explicitly freed via ``mcui_free_string`` in a ``finally`` block.
- Binds all 6 fast hot-path typed C helpers when exported by the DLL, falling
  back transparently to JSON-RPC ``call(...)`` if a symbol is not yet exported.
- Supports an injectable ``transport`` for in-memory mock/unit testing without
  loading a native DLL.
"""

import ctypes
import os
import struct
import sys

from .compat import (
    parse_json_utf8,
    to_fs_unicode_path,
    to_json_utf8,
    to_py2_native,
    to_utf8_str,
)


# Binary MUDL v2 wire format constants
MUDL_MAGIC = "MUDL"
MUDL_VERSION = 2
MUDL_HEADER_BYTES = 28
MUDL_QUAD_BYTES = 48

TEX_ID_WHITE = 0
TEX_ID_GLYPH_ATLAS = 1
TEX_ID_STATIC_ATLAS = 2
TEX_ID_STATIC_BASE = 3


def parse_mudl_header(buf):
    """Unpack a 28-byte little-endian ``MUDL`` v2 header (``<4sIIIIII``).

    Returns ``{"magic", "version", "fb_w", "fb_h", "quad_count",
    "glyph_atlas_gen", "static_atlas_gen"}`` or ``None`` if invalid.
    """
    if not buf or len(buf) < MUDL_HEADER_BYTES:
        return None
    magic, version, fb_w, fb_h, quad_count, glyph_atlas_gen, static_atlas_gen = (
        struct.unpack("<4sIIIIII", buf[:MUDL_HEADER_BYTES])
    )
    if magic != MUDL_MAGIC or version != MUDL_VERSION:
        return None
    return {
        "magic": magic,
        "version": int(version),
        "fb_w": int(fb_w),
        "fb_h": int(fb_h),
        "quad_count": int(quad_count),
        "glyph_atlas_gen": int(glyph_atlas_gen),
        "static_atlas_gen": int(static_atlas_gen),
    }


class NativeEngineError(RuntimeError):
    """Raised when ``mcui_headless.dll`` or a transport returns an error."""

    def __init__(self, message, op=None, raw_error=None):
        msg = to_utf8_str(message)
        if op:
            full_msg = "[mcui:%s] %s" % (to_utf8_str(op), msg)
        else:
            full_msg = msg
        RuntimeError.__init__(self, full_msg)
        self.op = to_utf8_str(op) if op is not None else None
        self.raw_error = msg if raw_error is None else to_utf8_str(raw_error)


def _repo_root_unicode():
    here = to_fs_unicode_path(os.path.abspath(__file__))
    # <repo>/python27/mcui_headless/native_bridge.py -> go up 3 directories
    return os.path.dirname(os.path.dirname(os.path.dirname(here)))


def find_dll_path(explicit_path=None):
    """Locate ``mcui_headless.dll`` as a ``unicode`` Windows-safe path."""
    if explicit_path:
        return to_fs_unicode_path(explicit_path)

    env_path = os.environ.get("MCUI_HEADLESS_DLL")
    if env_path:
        return to_fs_unicode_path(env_path)

    root = _repo_root_unicode()
    candidates = (
        os.path.join(root, u"target", u"release", u"mcui_headless.dll"),
        os.path.join(root, u"target", u"debug", u"mcui_headless.dll"),
    )
    for candidate in candidates:
        if os.path.isfile(candidate):
            return candidate
    return candidates[1]


def _load_cdll_unicode(unicode_path):
    """Load a shared library from an arbitrary ``unicode`` path under Python 2.7.

    Python 2.7's ``_ctypes.LoadLibrary`` only accepts ANSI ``str`` bytes and
    raises ``TypeError`` on ``unicode`` (and fails on non-MBCS Unicode paths).
    Calling ``kernel32.LoadLibraryW`` with 64-bit ``c_void_p`` restype handles
    any Unicode Windows path cleanly on every locale.
    """
    if os.name == "nt":
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        load_lib_w = kernel32.LoadLibraryW
        load_lib_w.argtypes = [ctypes.c_wchar_p]
        load_lib_w.restype = ctypes.c_void_p
        hmod = load_lib_w(unicode_path)
        if not hmod:
            raise ctypes.WinError(ctypes.get_last_error())
        ascii_name = os.path.basename(unicode_path).encode("ascii", "replace")
        return ctypes.CDLL(ascii_name, handle=hmod)
    enc = sys.getfilesystemencoding() or "utf-8"
    return ctypes.CDLL(unicode_path.encode(enc))


def _bind_optional(dll, name, argtypes, restype):
    func = getattr(dll, name, None)
    if func is None:
        return None
    func.argtypes = argtypes
    func.restype = restype
    return func


class NativeBridge(object):
    """Python 2.7 ``ctypes`` client for ``mcui_headless.dll`` (or mock transport)."""

    def __init__(self, config=None, dll_path=None, transport=None,
                 auto_create=None):
        self._transport = transport
        self._dll = None
        self._dll_path = None
        self._handle = None
        self._closed = False
        self._viewport_gen = 0
        self._state_gen = 0
        self._binding_gen = 0
        self._last_mudl_header = None

        # C ABI function handles
        self._fn_version = None
        self._fn_free_string = None
        self._fn_engine_new = None
        self._fn_engine_free = None
        self._fn_engine_call = None
        self._fn_prewarm_textures = None
        self._fn_resize = None

        # Fast hot-path typed helpers
        self._type_buf = ctypes.create_string_buffer(64)
        self._fn_control_exists = None
        self._fn_get_child_by_name = None
        self._fn_get_control_type = None
        self._fn_clone_control = None
        self._fn_remove_control = None
        self._fn_remove_child = None
        self._fn_update_screen = None
        self._fn_set_position = None
        self._fn_set_size = None
        self._fn_set_alpha = None
        self._fn_get_alpha = None
        self._fn_set_visible = None
        self._fn_set_layer = None
        self._fn_get_layer = None
        self._fn_get_size = None
        self._fn_get_position = None
        self._fn_get_visible = None
        self._fn_get_global_position = None
        self._fn_set_touch_enable = None
        self._fn_set_clip_children = None
        self._fn_set_clip_offset = None
        self._fn_set_max_size = None
        self._fn_set_min_size = None
        self._fn_set_full_size = None
        self._fn_set_full_position = None
        self._fn_set_anchor_from = None
        self._fn_set_anchor_to = None
        self._fn_set_sprite = None
        self._fn_set_sprite_color = None
        self._fn_set_sprite_uv = None
        self._fn_set_sprite_uv_size = None
        self._fn_set_sprite_gray = None
        self._fn_set_sprite_clip_ratio = None
        self._fn_set_clip_direction = None
        self._fn_rotate_sprite = None
        self._fn_set_rotate_angle = None
        self._fn_set_rotate_pivot = None
        self._fn_set_image_adaption_type = None
        self._fn_set_text = None
        self._fn_set_text_color = None
        self._fn_set_text_font_size = None
        self._fn_set_text_line_padding = None
        self._fn_set_text_alignment = None
        self._fn_set_text_shadow = None
        self._fn_set_text_font = None
        self._fn_add_touch_event_params = None
        self._fn_set_handle_button_move_event = None
        self._fn_set_select_control = None
        self._fn_set_cold_texture_audit = None
        self._fn_reset_warm_textures = None
        self._fn_set_slider_value = None
        self._fn_get_slider_value = None
        self._fn_set_scroll_pos = None
        self._fn_get_scroll_pos = None
        self._fn_set_scroll_percent = None
        self._fn_get_scroll_percent = None
        self._fn_set_toggle_state = None
        self._fn_get_toggle_state = None
        self._fn_render_rgba_fast = None
        self._fn_render_rgba_tiles = None
        self._fn_export_display_list = None
        self._fn_export_display_list_ex = None
        self._fn_get_texture_rgba = None

        # Reusable ctypes buffers for zero-churn binary MUDL / RGBA texture fetch
        self._mudl_buf = ctypes.create_string_buffer(262144)  # 256 KB (>5,400 quads)
        self._mudl_buf_cap = 262144
        self._tex_buf = None
        self._tex_buf_cap = 0

        if self._transport is None:
            self._load_dll(dll_path)
            should_create = (
                bool(auto_create)
                if auto_create is not None
                else (config is not None)
            )
            if should_create:
                self.create_engine(config if config is not None else {})
        else:
            if config is not None and hasattr(self._transport, "configure"):
                self._transport.configure(to_py2_native(config))

    def _load_dll(self, dll_path):
        resolved = find_dll_path(dll_path)
        if not os.path.isfile(resolved):
            raise NativeEngineError(
                "mcui_headless.dll not found at: %s"
                % resolved.encode("utf-8", "replace")
            )
        self._dll_path = resolved
        dll = _load_cdll_unicode(resolved)
        self._dll = dll

        c_void_p = ctypes.c_void_p
        c_char_p = ctypes.c_char_p
        c_float = ctypes.c_float
        c_int32 = ctypes.c_int32
        c_uint8 = ctypes.c_uint8
        c_uint32 = ctypes.c_uint32
        c_float_p = ctypes.POINTER(c_float)
        c_uint32_p = ctypes.POINTER(c_uint32)
        c_int32_p = ctypes.POINTER(c_int32)
        c_size_t = ctypes.c_size_t
        c_size_t_p = ctypes.POINTER(c_size_t)

        # Core C ABI symbols (docs/FFI_PROTOCOL.md Section 1)
        self._fn_version = _bind_optional(dll, "mcui_version", [], c_char_p)
        self._fn_free_string = _bind_optional(
            dll, "mcui_free_string", [c_void_p], None
        )
        self._fn_engine_new = _bind_optional(
            dll, "mcui_engine_new", [c_char_p], c_void_p
        )
        self._fn_engine_free = _bind_optional(
            dll, "mcui_engine_free", [c_void_p], None
        )
        # IMPORTANT: restype MUST be c_void_p (not c_char_p) so we retain the
        # exact raw pointer to pass back to mcui_free_string without leaking!
        self._fn_engine_call = _bind_optional(
            dll, "mcui_engine_call", [c_void_p, c_char_p], c_void_p
        )
        self._fn_prewarm_textures = _bind_optional(
            dll, "mcui_prewarm_textures", [c_void_p, c_char_p], c_int32
        )
        self._fn_resize = _bind_optional(
            dll, "mcui_resize", [c_void_p, c_uint32, c_uint32, c_float], c_int32
        )

        # Optional fast hot-path typed helpers (zero-JSON direct C ABI)
        self._fn_control_exists = _bind_optional(
            dll, "mcui_control_exists", [c_void_p, c_char_p, c_char_p], c_int32
        )
        self._fn_get_child_by_name = _bind_optional(
            dll,
            "mcui_get_child_by_name",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_get_control_type = _bind_optional(
            dll,
            "mcui_get_control_type",
            [c_void_p, c_char_p, c_char_p, c_char_p, c_size_t],
            c_int32,
        )
        self._fn_clone_control = _bind_optional(
            dll,
            "mcui_clone_control",
            [c_void_p, c_char_p, c_char_p, c_char_p, c_char_p, c_int32, c_int32],
            c_int32,
        )
        self._fn_remove_control = _bind_optional(
            dll, "mcui_remove_control", [c_void_p, c_char_p, c_char_p], c_int32
        )
        self._fn_remove_child = _bind_optional(
            dll,
            "mcui_remove_child",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_update_screen = _bind_optional(
            dll, "mcui_update_screen", [c_void_p, c_char_p, c_int32], c_int32
        )
        self._fn_set_position = _bind_optional(
            dll,
            "mcui_set_position",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_size = _bind_optional(
            dll,
            "mcui_set_size",
            [c_void_p, c_char_p, c_char_p, c_float, c_float, c_int32],
            c_int32,
        )
        self._fn_set_alpha = _bind_optional(
            dll,
            "mcui_set_alpha",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_get_alpha = _bind_optional(
            dll,
            "mcui_get_alpha",
            [c_void_p, c_char_p, c_char_p, c_float_p],
            c_int32,
        )
        self._fn_set_visible = _bind_optional(
            dll,
            "mcui_set_visible",
            [c_void_p, c_char_p, c_char_p, c_int32, c_int32],
            c_int32,
        )
        self._fn_set_layer = _bind_optional(
            dll,
            "mcui_set_layer",
            [c_void_p, c_char_p, c_char_p, c_int32, c_int32, c_int32],
            c_int32,
        )
        self._fn_get_layer = _bind_optional(
            dll,
            "mcui_get_layer",
            [c_void_p, c_char_p, c_char_p, c_int32_p],
            c_int32,
        )
        self._fn_get_size = _bind_optional(
            dll,
            "mcui_get_size",
            [c_void_p, c_char_p, c_char_p, c_float_p, c_float_p],
            c_int32,
        )
        self._fn_get_position = _bind_optional(
            dll,
            "mcui_get_position",
            [c_void_p, c_char_p, c_char_p, c_float_p, c_float_p],
            c_int32,
        )
        self._fn_get_visible = _bind_optional(
            dll,
            "mcui_get_visible",
            [c_void_p, c_char_p, c_char_p, c_int32_p],
            c_int32,
        )
        self._fn_get_global_position = _bind_optional(
            dll,
            "mcui_get_global_position",
            [c_void_p, c_char_p, c_char_p, c_float_p, c_float_p],
            c_int32,
        )
        self._fn_set_touch_enable = _bind_optional(
            dll,
            "mcui_set_touch_enable",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_clip_children = _bind_optional(
            dll,
            "mcui_set_clip_children",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_clip_offset = _bind_optional(
            dll,
            "mcui_set_clip_offset",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_max_size = _bind_optional(
            dll,
            "mcui_set_max_size",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_min_size = _bind_optional(
            dll,
            "mcui_set_min_size",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_full_size = _bind_optional(
            dll,
            "mcui_set_full_size",
            [
                c_void_p,
                c_char_p,
                c_char_p,
                c_char_p,
                c_char_p,
                c_float,
                c_float,
                c_int32,
            ],
            c_int32,
        )
        self._fn_set_full_position = _bind_optional(
            dll,
            "mcui_set_full_position",
            [c_void_p, c_char_p, c_char_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_anchor_from = _bind_optional(
            dll,
            "mcui_set_anchor_from",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_set_anchor_to = _bind_optional(
            dll,
            "mcui_set_anchor_to",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_set_sprite = _bind_optional(
            dll,
            "mcui_set_sprite",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_set_sprite_color = _bind_optional(
            dll,
            "mcui_set_sprite_color",
            [c_void_p, c_char_p, c_char_p, c_float, c_float, c_float],
            c_int32,
        )
        self._fn_set_sprite_uv = _bind_optional(
            dll,
            "mcui_set_sprite_uv",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_sprite_uv_size = _bind_optional(
            dll,
            "mcui_set_sprite_uv_size",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_sprite_gray = _bind_optional(
            dll,
            "mcui_set_sprite_gray",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_sprite_clip_ratio = _bind_optional(
            dll,
            "mcui_set_sprite_clip_ratio",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_set_clip_direction = _bind_optional(
            dll,
            "mcui_set_clip_direction",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_rotate_sprite = _bind_optional(
            dll,
            "mcui_rotate_sprite",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_set_rotate_angle = _bind_optional(
            dll,
            "mcui_set_rotate_angle",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_set_rotate_pivot = _bind_optional(
            dll,
            "mcui_set_rotate_pivot",
            [c_void_p, c_char_p, c_char_p, c_float, c_float],
            c_int32,
        )
        self._fn_set_image_adaption_type = _bind_optional(
            dll,
            "mcui_set_image_adaption_type",
            [
                c_void_p,
                c_char_p,
                c_char_p,
                c_char_p,
                c_int32,
                c_float,
                c_float,
                c_float,
                c_float,
            ],
            c_int32,
        )
        self._fn_set_text = _bind_optional(
            dll,
            "mcui_set_text",
            [
                c_void_p,
                c_char_p,
                c_char_p,
                c_char_p,
                c_int32,
                c_float_p,
                c_float_p,
            ],
            c_int32,
        )
        self._fn_set_text_color = _bind_optional(
            dll,
            "mcui_set_text_color",
            [c_void_p, c_char_p, c_char_p, c_float, c_float, c_float],
            c_int32,
        )
        self._fn_set_text_font_size = _bind_optional(
            dll,
            "mcui_set_text_font_size",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_set_text_line_padding = _bind_optional(
            dll,
            "mcui_set_text_line_padding",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_set_text_alignment = _bind_optional(
            dll,
            "mcui_set_text_alignment",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_set_text_shadow = _bind_optional(
            dll,
            "mcui_set_text_shadow",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_text_font = _bind_optional(
            dll,
            "mcui_set_text_font",
            [c_void_p, c_char_p, c_char_p, c_char_p],
            c_int32,
        )
        self._fn_add_touch_event_params = _bind_optional(
            dll,
            "mcui_add_touch_event_params",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_handle_button_move_event = _bind_optional(
            dll,
            "mcui_set_handle_button_move_event",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_select_control = _bind_optional(
            dll,
            "mcui_set_select_control",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_set_cold_texture_audit = _bind_optional(
            dll,
            "mcui_set_cold_texture_audit",
            [c_void_p, c_int32],
            c_int32,
        )
        self._fn_reset_warm_textures = _bind_optional(
            dll,
            "mcui_reset_warm_textures",
            [c_void_p],
            c_int32,
        )
        self._fn_set_slider_value = _bind_optional(
            dll,
            "mcui_set_slider_value",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_get_slider_value = _bind_optional(
            dll,
            "mcui_get_slider_value",
            [c_void_p, c_char_p, c_char_p, c_float_p],
            c_int32,
        )
        self._fn_set_scroll_pos = _bind_optional(
            dll,
            "mcui_set_scroll_pos",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_get_scroll_pos = _bind_optional(
            dll,
            "mcui_get_scroll_pos",
            [c_void_p, c_char_p, c_char_p, c_float_p],
            c_int32,
        )
        self._fn_set_scroll_percent = _bind_optional(
            dll,
            "mcui_set_scroll_percent",
            [c_void_p, c_char_p, c_char_p, c_float],
            c_int32,
        )
        self._fn_get_scroll_percent = _bind_optional(
            dll,
            "mcui_get_scroll_percent",
            [c_void_p, c_char_p, c_char_p, c_float_p],
            c_int32,
        )
        self._fn_set_toggle_state = _bind_optional(
            dll,
            "mcui_set_toggle_state",
            [c_void_p, c_char_p, c_char_p, c_int32],
            c_int32,
        )
        self._fn_get_toggle_state = _bind_optional(
            dll,
            "mcui_get_toggle_state",
            [c_void_p, c_char_p, c_char_p, c_int32_p],
            c_int32,
        )
        self._fn_render_rgba_fast = _bind_optional(
            dll,
            "mcui_render_rgba_fast",
            [
                c_void_p,
                c_int32,
                c_uint8,
                c_uint8,
                c_uint8,
                c_uint8,
                c_int32,
                c_uint32_p,
                c_uint32_p,
                c_int32_p,
                c_uint32_p,
                c_uint32_p,
                c_uint32_p,
                c_uint32_p,
                c_size_t_p,
            ],
            c_void_p,
        )
        self._fn_render_rgba_tiles = _bind_optional(
            dll,
            "mcui_render_rgba_tiles",
            [
                c_void_p,
                c_int32,
                c_uint8,
                c_uint8,
                c_uint8,
                c_uint8,
                c_int32,
                c_uint32_p,
                c_uint32_p,
                c_int32_p,
                c_int32_p,
                c_uint32_p,
                c_uint32_p,
                c_uint32_p,
                c_uint32_p,
                c_uint32_p,
                c_size_t_p,
            ],
            c_void_p,
        )
        self._fn_export_display_list = _bind_optional(
            dll,
            "mcui_export_display_list",
            [c_void_p, c_void_p, c_size_t, c_size_t_p],
            c_int32,
        )
        self._fn_export_display_list_ex = _bind_optional(
            dll,
            "mcui_export_display_list_ex",
            [c_void_p, c_int32, c_int32, c_void_p, c_size_t, c_size_t_p],
            c_int32,
        )
        self._fn_get_texture_rgba = _bind_optional(
            dll,
            "mcui_get_texture_rgba",
            [
                c_void_p,
                c_uint32,
                c_uint32_p,
                c_uint32_p,
                c_uint32_p,
                c_void_p,
                c_size_t,
                c_size_t_p,
            ],
            c_int32,
        )

    @property
    def dll_path(self):
        return self._dll_path

    @property
    def is_mock(self):
        return self._transport is not None

    @property
    def has_engine_abi(self):
        if self._transport is not None:
            return True
        return (
            self._fn_engine_new is not None
            and self._fn_engine_free is not None
            and self._fn_engine_call is not None
            and self._fn_free_string is not None
        )

    @property
    def is_open(self):
        if self._closed:
            return False
        if self._transport is not None:
            return True
        return self._handle is not None

    def version(self):
        """Return native DLL version string (UTF-8 ``str``)."""
        if self._transport is not None:
            if hasattr(self._transport, "version"):
                return to_utf8_str(self._transport.version())
            return "mock-0.1.0"
        if self._fn_version is None:
            raise NativeEngineError("Symbol mcui_version is not exported by DLL")
        raw = self._fn_version()
        if raw is None:
            return ""
        return to_utf8_str(raw)

    def create_engine(self, config=None):
        """Create a native engine handle via ``mcui_engine_new``."""
        self._viewport_gen += 1
        self._state_gen += 1
        self._binding_gen += 1
        self._last_mudl_header = None
        if self._transport is not None:
            if config is not None and hasattr(self._transport, "configure"):
                self._transport.configure(to_py2_native(config))
            self._closed = False
            return True
        if self._handle is not None:
            self.close()
        if self._fn_engine_new is None:
            raise NativeEngineError(
                "Symbol mcui_engine_new is not exported by DLL"
            )
        payload = to_json_utf8(config if config is not None else {})
        handle = self._fn_engine_new(payload)
        if not handle:
            raise NativeEngineError("mcui_engine_new returned NULL handle")
        self._handle = handle
        self._closed = False
        self._viewport_gen += 1
        self._state_gen += 1
        self._binding_gen += 1
        return True

    def close(self):
        """Free the native engine handle (idempotent)."""
        if self._closed:
            return
        self._closed = True
        self._viewport_gen += 1
        self._state_gen += 1
        self._binding_gen += 1
        self._last_mudl_header = None
        if self._transport is not None:
            if hasattr(self._transport, "close"):
                try:
                    self._transport.close()
                except Exception:
                    pass
            return
        handle = self._handle
        self._handle = None
        if handle and self._fn_engine_free is not None:
            try:
                self._fn_engine_free(handle)
            except Exception:
                pass

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc_val, exc_tb):
        self.close()
        return False

    # ---- Universal JSON-RPC entrypoint ----

    def call(self, op, **kwargs):
        """Invoke a JSON-RPC operation and return its ``data`` payload.

        All returned strings/keys are converted to Python 2 UTF-8 ``str``.
        Raises ``NativeEngineError`` if the engine returns ``{"ok": false}``.
        """
        op_name = to_utf8_str(op)
        if op_name in ("set_viewport", "resize"):
            self._viewport_gen += 1
            self._state_gen += 1
        elif op_name in ("set_global_bindings", "set_screen_bindings", "set_bindings"):
            self._state_gen += 1
            self._binding_gen += 1
        elif op_name in (
            "tick",
            "inject_pointer_move",
            "inject_pointer_down",
            "inject_pointer_up",
            "inject_wheel",
            "inject_key",
        ):
            self._state_gen += 1
        req = {}
        for k, v in kwargs.iteritems():
            req[to_utf8_str(k)] = v
        req["op"] = op_name

        if self._transport is not None:
            return self._call_transport(op_name, req)

        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op=op_name,
            )
        if self._fn_engine_call is None or self._fn_free_string is None:
            raise NativeEngineError(
                "Symbols mcui_engine_call / mcui_free_string not exported by DLL",
                op=op_name,
            )

        payload = to_json_utf8(req)
        ptr = self._fn_engine_call(self._handle, payload)
        if not ptr:
            raise NativeEngineError(
                "mcui_engine_call returned NULL pointer", op=op_name
            )
        try:
            raw_json = ctypes.string_at(ptr)
        finally:
            self._fn_free_string(ptr)

        resp = parse_json_utf8(raw_json)
        if not isinstance(resp, dict):
            raise NativeEngineError(
                "Malformed JSON-RPC response (expected object)", op=op_name
            )
        if not resp.get("ok"):
            raise NativeEngineError(
                resp.get("error", "Unknown native engine error"), op=op_name
            )
        return resp.get("data")

    def _call_transport(self, op_name, req):
        if self._closed:
            raise NativeEngineError("Mock transport is closed", op=op_name)
        # Round-trip through JSON UTF-8 so mock tests exercise exact serialization
        # and UTF-8 str <-> unicode semantics identically to the native DLL!
        wire_req = parse_json_utf8(to_json_utf8(req))
        transport = self._transport
        if hasattr(transport, "handle_rpc"):
            raw_resp = transport.handle_rpc(wire_req)
        elif hasattr(transport, "call"):
            params = dict(wire_req)
            params.pop("op", None)
            raw_resp = transport.call(op_name, params)
        elif callable(transport):
            raw_resp = transport(wire_req)
        else:
            raise NativeEngineError(
                "Invalid transport object (expected handle_rpc, call, or callable)",
                op=op_name,
            )

        if isinstance(raw_resp, basestring):
            resp = parse_json_utf8(raw_resp)
        else:
            resp = parse_json_utf8(to_json_utf8(raw_resp))

        if isinstance(resp, dict) and "ok" in resp:
            if not resp.get("ok"):
                raise NativeEngineError(
                    resp.get("error", "Transport returned ok=False"),
                    op=op_name,
                )
            return resp.get("data")
        return resp

    # ---- Fast hot-path typed helpers with transparent JSON-RPC fallback ----

    def control_exists(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_control_exists is not None
        ):
            return bool(self._fn_control_exists(self._handle, sid, p) == 1)
        return bool(self.call("has_control", screen_id=sid, path=p))

    def get_child_by_name(self, screen_id, parent_path, child_name):
        sid = to_utf8_str(screen_id)
        pp = to_utf8_str(parent_path)
        cn = to_utf8_str(child_name)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_child_by_name is not None
        ):
            return bool(self._fn_get_child_by_name(self._handle, sid, pp, cn) == 1)
        full = "/" + cn if pp == "/" else pp + "/" + cn
        return bool(self.call("has_control", screen_id=sid, path=full))

    def get_control_type(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_control_type is not None
        ):
            n = self._fn_get_control_type(
                self._handle, sid, p, self._type_buf, len(self._type_buf)
            )
            if n < 0:
                return None
            return self._type_buf.raw[:n]
        return self.call("get_control_type", screen_id=sid, path=p)

    def clone_control(self, screen_id, template_path, parent_path, new_name,
                      sync_refresh=False, force_update=False):
        sid = to_utf8_str(screen_id)
        tp = to_utf8_str(template_path)
        pp = to_utf8_str(parent_path)
        nn = to_utf8_str(new_name)
        if (
            self._transport is None
            and self._handle
            and self._fn_clone_control is not None
        ):
            res = self._fn_clone_control(
                self._handle,
                sid,
                tp,
                pp,
                nn,
                1 if sync_refresh else 0,
                1 if force_update else 0,
            )
            return bool(res == 1)
        return bool(
            self.call(
                "clone_control",
                screen_id=sid,
                template_path=tp,
                parent_path=pp,
                new_name=nn,
                sync_refresh=bool(sync_refresh),
                force_update=bool(force_update),
            )
        )

    def remove_control(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_remove_control is not None
        ):
            return bool(self._fn_remove_control(self._handle, sid, p) == 1)
        return bool(self.call("remove_control", screen_id=sid, path=p))

    def remove_child(self, screen_id, parent_path, child_name):
        sid = to_utf8_str(screen_id)
        pp = to_utf8_str(parent_path)
        cn = to_utf8_str(child_name)
        if (
            self._transport is None
            and self._handle
            and self._fn_remove_child is not None
        ):
            return bool(self._fn_remove_child(self._handle, sid, pp, cn) == 1)
        full = "/" + cn if pp == "/" else pp + "/" + cn
        return bool(self.call("remove_control", screen_id=sid, path=full))

    def update_screen(self, screen_id, force_update=True):
        sid = to_utf8_str(screen_id)
        if (
            self._transport is None
            and self._handle
            and self._fn_update_screen is not None
        ):
            self._fn_update_screen(self._handle, sid, 1 if force_update else 0)
            return {"events": []}
        return self.call(
            "update_screen", screen_id=sid, force_update=bool(force_update)
        )

    def set_position(self, screen_id, path, x, y):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fx = float(x)
        fy = float(y)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_position is not None
        ):
            res = self._fn_set_position(self._handle, sid, p, fx, fy)
            return bool(res == 1)
        return bool(
            self.call("set_position", screen_id=sid, path=p, pos=[fx, fy])
        )

    def set_size(self, screen_id, path, w, h, resize_children=True):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fw = float(w)
        fh = float(h)
        rc = 1 if resize_children else 0
        if (
            self._transport is None
            and self._handle
            and self._fn_set_size is not None
        ):
            res = self._fn_set_size(self._handle, sid, p, fw, fh, rc)
            return bool(res == 1)
        return bool(
            self.call(
                "set_size",
                screen_id=sid,
                path=p,
                size=[fw, fh],
                resize_children=bool(resize_children),
            )
        )

    def set_alpha(self, screen_id, path, alpha):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fa = float(alpha)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_alpha is not None
        ):
            res = self._fn_set_alpha(self._handle, sid, p, fa)
            return bool(res == 1)
        return bool(self.call("set_alpha", screen_id=sid, path=p, alpha=fa))

    def set_visible(self, screen_id, path, visible, force_update=False):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        vis = 1 if visible else 0
        fu = 1 if force_update else 0
        if (
            self._transport is None
            and self._handle
            and self._fn_set_visible is not None
        ):
            res = self._fn_set_visible(self._handle, sid, p, vis, fu)
            return bool(res == 1)
        return bool(
            self.call(
                "set_visible",
                screen_id=sid,
                path=p,
                visible=bool(visible),
                force_update=bool(force_update),
            )
        )

    def get_size(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_size is not None
        ):
            out_w = ctypes.c_float(0.0)
            out_h = ctypes.c_float(0.0)
            res = self._fn_get_size(
                self._handle, sid, p, ctypes.byref(out_w), ctypes.byref(out_h)
            )
            if res == 1:
                return (float(out_w.value), float(out_h.value))
            return (0.0, 0.0)
        data = self.call("get_size", screen_id=sid, path=p)
        if data and len(data) >= 2:
            return (float(data[0]), float(data[1]))
        return (0.0, 0.0)

    def get_position(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_position is not None
        ):
            out_x = ctypes.c_float(0.0)
            out_y = ctypes.c_float(0.0)
            res = self._fn_get_position(
                self._handle, sid, p, ctypes.byref(out_x), ctypes.byref(out_y)
            )
            if res == 1:
                return (float(out_x.value), float(out_y.value))
            return (0.0, 0.0)
        data = self.call("get_position", screen_id=sid, path=p)
        if data and len(data) >= 2:
            return (float(data[0]), float(data[1]))
        return (0.0, 0.0)

    def get_visible(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_visible is not None
        ):
            out_vis = ctypes.c_int32(0)
            res = self._fn_get_visible(
                self._handle, sid, p, ctypes.byref(out_vis)
            )
            if res == 1:
                return bool(out_vis.value != 0)
            return False
        return bool(self.call("get_visible", screen_id=sid, path=p))

    def get_global_position(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_global_position is not None
        ):
            out_x = ctypes.c_float(0.0)
            out_y = ctypes.c_float(0.0)
            res = self._fn_get_global_position(
                self._handle, sid, p, ctypes.byref(out_x), ctypes.byref(out_y)
            )
            if res == 1:
                return (float(out_x.value), float(out_y.value))
            return (0.0, 0.0)
        data = self.call("get_global_position", screen_id=sid, path=p)
        if data and len(data) >= 2:
            return (float(data[0]), float(data[1]))
        return (0.0, 0.0)

    def get_alpha(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_alpha is not None
        ):
            out_a = ctypes.c_float(1.0)
            res = self._fn_get_alpha(self._handle, sid, p, ctypes.byref(out_a))
            return float(out_a.value) if res == 1 else 1.0
        val = self.call("get_alpha", screen_id=sid, path=p)
        return float(val) if val is not None else 1.0

    def set_layer(self, screen_id, path, layer, sync_refresh=False,
                  force_update=False):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        li = int(layer)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_layer is not None
        ):
            res = self._fn_set_layer(
                self._handle,
                sid,
                p,
                li,
                1 if sync_refresh else 0,
                1 if force_update else 0,
            )
            return bool(res == 1)
        return bool(
            self.call(
                "set_layer",
                screen_id=sid,
                path=p,
                layer=li,
                sync_refresh=bool(sync_refresh),
                force_update=bool(force_update),
            )
        )

    def get_layer(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_layer is not None
        ):
            out_l = ctypes.c_int32(0)
            res = self._fn_get_layer(self._handle, sid, p, ctypes.byref(out_l))
            return int(out_l.value) if res == 1 else 0
        val = self.call("get_layer", screen_id=sid, path=p)
        return int(val) if val is not None else 0

    def set_touch_enable(self, screen_id, path, enabled):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_touch_enable is not None
        ):
            res = self._fn_set_touch_enable(
                self._handle, sid, p, 1 if enabled else 0
            )
            return bool(res == 1)
        return bool(
            self.call(
                "set_touch_enable",
                screen_id=sid,
                path=p,
                enabled=bool(enabled),
            )
        )

    def set_clip_children(self, screen_id, path, clips):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_clip_children is not None
        ):
            res = self._fn_set_clip_children(
                self._handle, sid, p, 1 if clips else 0
            )
            return bool(res == 1)
        return bool(
            self.call(
                "set_clip_children", screen_id=sid, path=p, clips=bool(clips)
            )
        )

    def set_clip_offset(self, screen_id, path, x, y):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fx = float(x)
        fy = float(y)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_clip_offset is not None
        ):
            return bool(
                self._fn_set_clip_offset(self._handle, sid, p, fx, fy) == 1
            )
        return bool(
            self.call("set_clip_offset", screen_id=sid, path=p, offset=[fx, fy])
        )

    def set_max_size(self, screen_id, path, w, h):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fw = float(w)
        fh = float(h)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_max_size is not None
        ):
            return bool(self._fn_set_max_size(self._handle, sid, p, fw, fh) == 1)
        return bool(
            self.call("set_max_size", screen_id=sid, path=p, size=[fw, fh])
        )

    def set_min_size(self, screen_id, path, w, h):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fw = float(w)
        fh = float(h)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_min_size is not None
        ):
            return bool(self._fn_set_min_size(self._handle, sid, p, fw, fh) == 1)
        return bool(
            self.call("set_min_size", screen_id=sid, path=p, size=[fw, fh])
        )

    def set_full_size(self, screen_id, path, axis, follow_type,
                      relative_value, absolute_value, fit=False):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        ax = to_utf8_str(axis)
        ft = to_utf8_str(follow_type)
        rel = float(relative_value)
        abs_v = float(absolute_value)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_full_size is not None
        ):
            res = self._fn_set_full_size(
                self._handle, sid, p, ax, ft, rel, abs_v, 1 if fit else 0
            )
            return bool(res == 1)
        return bool(
            self.call(
                "set_full_size",
                screen_id=sid,
                path=p,
                axis=ax,
                follow_type=ft,
                relative_value=rel,
                absolute_value=abs_v,
            )
        )

    def set_full_position(self, screen_id, path, axis, follow_type,
                          relative_value, absolute_value):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        ax = to_utf8_str(axis)
        ft = to_utf8_str(follow_type)
        rel = float(relative_value)
        abs_v = float(absolute_value)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_full_position is not None
        ):
            res = self._fn_set_full_position(
                self._handle, sid, p, ax, ft, rel, abs_v
            )
            return bool(res == 1)
        return bool(
            self.call(
                "set_full_position",
                screen_id=sid,
                path=p,
                axis=ax,
                follow_type=ft,
                relative_value=rel,
                absolute_value=abs_v,
            )
        )

    def set_anchor_from(self, screen_id, path, anchor):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        anc = to_utf8_str(anchor)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_anchor_from is not None
        ):
            return bool(self._fn_set_anchor_from(self._handle, sid, p, anc) == 1)
        return bool(
            self.call("set_anchor_from", screen_id=sid, path=p, anchor=anc)
        )

    def set_anchor_to(self, screen_id, path, anchor):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        anc = to_utf8_str(anchor)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_anchor_to is not None
        ):
            return bool(self._fn_set_anchor_to(self._handle, sid, p, anc) == 1)
        return bool(
            self.call("set_anchor_to", screen_id=sid, path=p, anchor=anc)
        )

    def set_sprite(self, screen_id, path, texture):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        tex = to_utf8_str(texture)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_sprite is not None
        ):
            return bool(self._fn_set_sprite(self._handle, sid, p, tex) == 1)
        return bool(self.call("set_sprite", screen_id=sid, path=p, texture=tex))

    def set_sprite_color(self, screen_id, path, r, g, b):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fr = float(r)
        fg = float(g)
        fb = float(b)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_sprite_color is not None
        ):
            return bool(
                self._fn_set_sprite_color(self._handle, sid, p, fr, fg, fb) == 1
            )
        return bool(
            self.call(
                "set_sprite_color", screen_id=sid, path=p, color=[fr, fg, fb]
            )
        )

    def set_sprite_uv(self, screen_id, path, u, v):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fu = float(u)
        fv = float(v)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_sprite_uv is not None
        ):
            return bool(
                self._fn_set_sprite_uv(self._handle, sid, p, fu, fv) == 1
            )
        return bool(self.call("set_sprite_uv", screen_id=sid, path=p, uv=[fu, fv]))

    def set_sprite_uv_size(self, screen_id, path, uw, vh):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fuw = float(uw)
        fvh = float(vh)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_sprite_uv_size is not None
        ):
            return bool(
                self._fn_set_sprite_uv_size(self._handle, sid, p, fuw, fvh) == 1
            )
        return bool(
            self.call(
                "set_sprite_uv_size", screen_id=sid, path=p, uv_size=[fuw, fvh]
            )
        )

    def set_sprite_gray(self, screen_id, path, gray):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_sprite_gray is not None
        ):
            return bool(
                self._fn_set_sprite_gray(self._handle, sid, p, 1 if gray else 0)
                == 1
            )
        return bool(
            self.call("set_sprite_gray", screen_id=sid, path=p, gray=bool(gray))
        )

    def set_sprite_clip_ratio(self, screen_id, path, ratio):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fr = float(ratio)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_sprite_clip_ratio is not None
        ):
            return bool(
                self._fn_set_sprite_clip_ratio(self._handle, sid, p, fr) == 1
            )
        return bool(
            self.call("set_sprite_clip_ratio", screen_id=sid, path=p, ratio=fr)
        )

    def set_clip_direction(self, screen_id, path, direction):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        d = to_utf8_str(direction)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_clip_direction is not None
        ):
            return bool(
                self._fn_set_clip_direction(self._handle, sid, p, d) == 1
            )
        return bool(
            self.call("set_clip_direction", screen_id=sid, path=p, direction=d)
        )

    def rotate_sprite(self, screen_id, path, delta_deg):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fd = float(delta_deg)
        if (
            self._transport is None
            and self._handle
            and self._fn_rotate_sprite is not None
        ):
            return bool(self._fn_rotate_sprite(self._handle, sid, p, fd) == 1)
        return bool(
            self.call("rotate_sprite", screen_id=sid, path=p, delta_deg=fd)
        )

    def set_rotate_angle(self, screen_id, path, angle_deg):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fa = float(angle_deg)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_rotate_angle is not None
        ):
            return bool(
                self._fn_set_rotate_angle(self._handle, sid, p, fa) == 1
            )
        return bool(
            self.call("set_rotate_angle", screen_id=sid, path=p, angle_deg=fa)
        )

    def set_rotate_pivot(self, screen_id, path, px, py):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fx = float(px)
        fy = float(py)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_rotate_pivot is not None
        ):
            return bool(
                self._fn_set_rotate_pivot(self._handle, sid, p, fx, fy) == 1
            )
        return bool(
            self.call("set_rotate_pivot", screen_id=sid, path=p, pivot=[fx, fy])
        )

    def set_image_adaption_type(self, screen_id, path, adaption_type,
                                nine_slice_data=None):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        mode = to_utf8_str(adaption_type)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_image_adaption_type is not None
        ):
            if nine_slice_data is not None:
                res = self._fn_set_image_adaption_type(
                    self._handle,
                    sid,
                    p,
                    mode,
                    1,
                    float(nine_slice_data[0]),
                    float(nine_slice_data[1]),
                    float(nine_slice_data[2]),
                    float(nine_slice_data[3]),
                )
            else:
                res = self._fn_set_image_adaption_type(
                    self._handle, sid, p, mode, 0, 0.0, 0.0, 0.0, 0.0
                )
            return bool(res == 1)
        kwargs = {"screen_id": sid, "path": p, "adaption_type": mode}
        if nine_slice_data is not None:
            kwargs["nine_slice_data"] = [
                float(nine_slice_data[0]),
                float(nine_slice_data[1]),
                float(nine_slice_data[2]),
                float(nine_slice_data[3]),
            ]
        return bool(self.call("set_image_adaption_type", **kwargs))

    def set_text(self, screen_id, path, text, sync_size=False):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        t = "" if text is None else to_utf8_str(text)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text is not None
        ):
            out_w = ctypes.c_float(0.0)
            out_h = ctypes.c_float(0.0)
            self._fn_set_text(
                self._handle,
                sid,
                p,
                t,
                1 if sync_size else 0,
                ctypes.byref(out_w),
                ctypes.byref(out_h),
            )
            return {"size": [float(out_w.value), float(out_h.value)]}
        return self.call(
            "set_text",
            screen_id=sid,
            path=p,
            text=t,
            sync_size=bool(sync_size),
        )

    def set_text_color(self, screen_id, path, r, g, b):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fr = float(r)
        fg = float(g)
        fb = float(b)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text_color is not None
        ):
            return bool(
                self._fn_set_text_color(self._handle, sid, p, fr, fg, fb) == 1
            )
        return bool(
            self.call(
                "set_text_color", screen_id=sid, path=p, color=[fr, fg, fb]
            )
        )

    def set_text_font_size(self, screen_id, path, scale):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fs = float(scale)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text_font_size is not None
        ):
            return bool(
                self._fn_set_text_font_size(self._handle, sid, p, fs) == 1
            )
        return bool(
            self.call("set_text_font_size", screen_id=sid, path=p, scale=fs)
        )

    def set_text_line_padding(self, screen_id, path, padding):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fp = float(padding)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text_line_padding is not None
        ):
            return bool(
                self._fn_set_text_line_padding(self._handle, sid, p, fp) == 1
            )
        return bool(
            self.call(
                "set_text_line_padding", screen_id=sid, path=p, padding=fp
            )
        )

    def set_text_alignment(self, screen_id, path, alignment):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        al = to_utf8_str(alignment)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text_alignment is not None
        ):
            return bool(
                self._fn_set_text_alignment(self._handle, sid, p, al) == 1
            )
        return bool(
            self.call("set_text_alignment", screen_id=sid, path=p, alignment=al)
        )

    def set_text_shadow(self, screen_id, path, enabled):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text_shadow is not None
        ):
            return bool(
                self._fn_set_text_shadow(
                    self._handle, sid, p, 1 if enabled else 0
                )
                == 1
            )
        return bool(
            self.call(
                "set_text_shadow", screen_id=sid, path=p, enabled=bool(enabled)
            )
        )

    def set_text_font(self, screen_id, path, font_type):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        ft = to_utf8_str(font_type)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_text_font is not None
        ):
            return bool(self._fn_set_text_font(self._handle, sid, p, ft) == 1)
        return bool(
            self.call("set_text_font", screen_id=sid, path=p, font_type=ft)
        )

    def add_touch_event_params(self, screen_id, path, is_swallow=True):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_add_touch_event_params is not None
        ):
            return bool(
                self._fn_add_touch_event_params(
                    self._handle, sid, p, 1 if is_swallow else 0
                )
                == 1
            )
        return bool(
            self.call(
                "add_touch_event_params",
                screen_id=sid,
                path=p,
                is_swallow=bool(is_swallow),
            )
        )

    def set_handle_button_move_event(self, screen_id, path, enabled):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        en = bool(enabled)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_handle_button_move_event is not None
        ):
            return bool(
                self._fn_set_handle_button_move_event(
                    self._handle, sid, p, 1 if en else 0
                )
                == 1
            )
        return bool(
            self.call(
                "set_handle_button_move_event",
                screen_id=sid,
                path=p,
                enabled=en,
            )
        )

    def set_select_control(self, screen_id, path, enable):
        """Select/deselect a TextEditComponent via JSON-RPC so emitted ``edit_finished``
        events are returned synchronously for immediate ``BF_EditFinished`` dispatch."""
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        en = bool(enable)
        res = self.call(
            "set_select_control",
            screen_id=sid,
            path=p,
            enable=en,
        )
        if isinstance(res, dict):
            return {
                "selected": bool(res.get("selected", False)),
                "events": list(res.get("events") or []),
            }
        return {"selected": bool(res), "events": []}

    def set_cold_texture_audit(self, enabled):
        en = bool(enabled)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_cold_texture_audit is not None
        ):
            rc = int(self._fn_set_cold_texture_audit(self._handle, 1 if en else 0))
            if rc != 1:
                raise NativeEngineError(
                    "mcui_set_cold_texture_audit failed",
                    op="set_cold_texture_audit",
                )
            return en
        return bool(self.call("set_cold_texture_audit", enabled=en))

    def reset_warm_textures(self):
        if (
            self._transport is None
            and self._handle
            and self._fn_reset_warm_textures is not None
        ):
            rc = int(self._fn_reset_warm_textures(self._handle))
            if rc != 1:
                raise NativeEngineError(
                    "mcui_reset_warm_textures failed",
                    op="reset_warm_textures",
                )
            return True
        return bool(self.call("reset_warm_textures"))

    def take_cold_misses(self):
        res = self.call("take_cold_misses")
        return list(res) if isinstance(res, list) else []

    def get_warm_textures(self):
        res = self.call("get_warm_textures")
        return list(res) if isinstance(res, list) else []

    def hit_test(self, x, y, screen_id=None, is_physical=False):
        kwargs = {
            "x": float(x),
            "y": float(y),
            "is_physical": bool(is_physical),
        }
        if screen_id is not None:
            kwargs["screen_id"] = to_utf8_str(screen_id)
        return self.call("hit_test", **kwargs)

    def get_rendered_rects(self, screen_id=None):
        kwargs = {}
        if screen_id is not None:
            kwargs["screen_id"] = to_utf8_str(screen_id)
        res = self.call("get_rendered_rects", **kwargs)
        return list(res) if isinstance(res, list) else []

    def set_slider_value(self, screen_id, path, value):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fv = float(value)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_slider_value is not None
        ):
            return bool(
                self._fn_set_slider_value(self._handle, sid, p, fv) == 1
            )
        return bool(
            self.call("set_slider_value", screen_id=sid, path=p, value=fv)
        )

    def get_slider_value(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_slider_value is not None
        ):
            out_v = ctypes.c_float(0.0)
            res = self._fn_get_slider_value(
                self._handle, sid, p, ctypes.byref(out_v)
            )
            return float(out_v.value) if res == 1 else 0.0
        val = self.call("get_slider_value", screen_id=sid, path=p)
        return float(val) if val is not None else 0.0

    def set_scroll_pos(self, screen_id, path, pos):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fp = float(pos)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_scroll_pos is not None
        ):
            return bool(self._fn_set_scroll_pos(self._handle, sid, p, fp) == 1)
        return bool(
            self.call("set_scroll_pos", screen_id=sid, path=p, pos=fp)
        )

    def get_scroll_pos(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_scroll_pos is not None
        ):
            out_v = ctypes.c_float(0.0)
            res = self._fn_get_scroll_pos(
                self._handle, sid, p, ctypes.byref(out_v)
            )
            return float(out_v.value) if res == 1 else 0.0
        val = self.call("get_scroll_pos", screen_id=sid, path=p)
        return float(val) if val is not None else 0.0

    def set_scroll_percent(self, screen_id, path, percent):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        fp = float(percent)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_scroll_percent is not None
        ):
            return bool(
                self._fn_set_scroll_percent(self._handle, sid, p, fp) == 1
            )
        return bool(
            self.call("set_scroll_percent", screen_id=sid, path=p, percent=fp)
        )

    def get_scroll_percent(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_scroll_percent is not None
        ):
            out_v = ctypes.c_float(0.0)
            res = self._fn_get_scroll_percent(
                self._handle, sid, p, ctypes.byref(out_v)
            )
            return float(out_v.value) if res == 1 else 0.0
        val = self.call("get_scroll_percent", screen_id=sid, path=p)
        return float(val) if val is not None else 0.0

    def set_toggle_state(self, screen_id, path, checked):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_set_toggle_state is not None
        ):
            return bool(
                self._fn_set_toggle_state(
                    self._handle, sid, p, 1 if checked else 0
                )
                == 1
            )
        return bool(
            self.call(
                "set_toggle_state",
                screen_id=sid,
                path=p,
                checked=bool(checked),
            )
        )

    def get_toggle_state(self, screen_id, path):
        sid = to_utf8_str(screen_id)
        p = to_utf8_str(path)
        if (
            self._transport is None
            and self._handle
            and self._fn_get_toggle_state is not None
        ):
            out_v = ctypes.c_int32(0)
            res = self._fn_get_toggle_state(
                self._handle, sid, p, ctypes.byref(out_v)
            )
            return bool(out_v.value != 0) if res == 1 else False
        return bool(self.call("get_toggle_state", screen_id=sid, path=p))

    def render_rgba_fast(self, draw_placeholders=False, bg_rgba=None,
                         force_full=False):
        """Fast in-memory RGBA render with dirty-rect / unchanged-frame tracking.

        Returns ``{"dirty": int, "width": int, "height": int,
        "rect": (rx, ry, rw, rh), "rgba": str_bytes}``.
        """
        if bg_rgba is None:
            r, g, b, a = 0, 0, 0, 255
        else:
            r = max(0, min(255, int(bg_rgba[0])))
            g = max(0, min(255, int(bg_rgba[1])))
            b = max(0, min(255, int(bg_rgba[2])))
            a = max(0, min(255, int(bg_rgba[3]))) if len(bg_rgba) >= 4 else 255

        if self._transport is not None:
            return self.call(
                "render_rgba_fast",
                draw_placeholders=bool(draw_placeholders),
                bg_rgba=[r, g, b, a],
                force_full=bool(force_full),
            )

        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op="render_rgba_fast",
            )
        if self._fn_render_rgba_fast is None:
            raise NativeEngineError(
                "Symbol mcui_render_rgba_fast is not exported by DLL",
                op="render_rgba_fast",
            )

        out_w = ctypes.c_uint32(0)
        out_h = ctypes.c_uint32(0)
        out_dirty = ctypes.c_int32(0)
        out_rx = ctypes.c_uint32(0)
        out_ry = ctypes.c_uint32(0)
        out_rw = ctypes.c_uint32(0)
        out_rh = ctypes.c_uint32(0)
        out_len = ctypes.c_size_t(0)

        ptr = self._fn_render_rgba_fast(
            self._handle,
            1 if draw_placeholders else 0,
            r,
            g,
            b,
            a,
            1 if force_full else 0,
            ctypes.byref(out_w),
            ctypes.byref(out_h),
            ctypes.byref(out_dirty),
            ctypes.byref(out_rx),
            ctypes.byref(out_ry),
            ctypes.byref(out_rw),
            ctypes.byref(out_rh),
            ctypes.byref(out_len),
        )
        dirty = int(out_dirty.value)
        if dirty < 0:
            raise NativeEngineError(
                "mcui_render_rgba_fast failed (dirty=%d)" % dirty,
                op="render_rgba_fast",
            )
        length = int(out_len.value)
        rgba = ctypes.string_at(ptr, length) if (ptr and length > 0) else ""
        return {
            "dirty": dirty,
            "width": int(out_w.value),
            "height": int(out_h.value),
            "rect": (
                int(out_rx.value),
                int(out_ry.value),
                int(out_rw.value),
                int(out_rh.value),
            ),
            "rgba": rgba,
        }

    def render_rgba_tiles(self, draw_placeholders=False, bg_rgba=None,
                          force_full=False):
        """Fast in-memory RGBA render with 64x64 tile-diff delta encoding.

        Returns ``{"mode": 0|2|3, "width": w, "height": h, "tile_count": n,
        "payload": bytes, "dirty": dirty, "rect": (rx, ry, rw, rh)}``.
        """
        if bg_rgba is None:
            r, g, b, a = 0, 0, 0, 255
        else:
            r = max(0, min(255, int(bg_rgba[0])))
            g = max(0, min(255, int(bg_rgba[1])))
            b = max(0, min(255, int(bg_rgba[2])))
            a = max(0, min(255, int(bg_rgba[3]))) if len(bg_rgba) >= 4 else 255

        if self._transport is not None:
            return self.call(
                "render_rgba_tiles",
                draw_placeholders=bool(draw_placeholders),
                bg_rgba=[r, g, b, a],
                force_full=bool(force_full),
            )

        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op="render_rgba_tiles",
            )
        if self._fn_render_rgba_tiles is None:
            raise NativeEngineError(
                "Symbol mcui_render_rgba_tiles is not exported by DLL",
                op="render_rgba_tiles",
            )

        out_w = ctypes.c_uint32(0)
        out_h = ctypes.c_uint32(0)
        out_mode = ctypes.c_int32(0)
        out_dirty = ctypes.c_int32(0)
        out_rx = ctypes.c_uint32(0)
        out_ry = ctypes.c_uint32(0)
        out_rw = ctypes.c_uint32(0)
        out_rh = ctypes.c_uint32(0)
        out_tile_count = ctypes.c_uint32(0)
        out_len = ctypes.c_size_t(0)

        ptr = self._fn_render_rgba_tiles(
            self._handle,
            1 if draw_placeholders else 0,
            r,
            g,
            b,
            a,
            1 if force_full else 0,
            ctypes.byref(out_w),
            ctypes.byref(out_h),
            ctypes.byref(out_mode),
            ctypes.byref(out_dirty),
            ctypes.byref(out_rx),
            ctypes.byref(out_ry),
            ctypes.byref(out_rw),
            ctypes.byref(out_rh),
            ctypes.byref(out_tile_count),
            ctypes.byref(out_len),
        )
        mode = int(out_mode.value)
        if mode < 0:
            raise NativeEngineError(
                "mcui_render_rgba_tiles failed (mode=%d)" % mode,
                op="render_rgba_tiles",
            )
        length = int(out_len.value)
        payload = ctypes.string_at(ptr, length) if (ptr and length > 0) else ""
        return {
            "mode": mode,
            "width": int(out_w.value),
            "height": int(out_h.value),
            "tile_count": int(out_tile_count.value),
            "payload": payload,
            "dirty": int(out_dirty.value),
            "rect": (
                int(out_rx.value),
                int(out_ry.value),
                int(out_rw.value),
                int(out_rh.value),
            ),
        }

    @property
    def last_mudl_header(self):
        return dict(self._last_mudl_header) if self._last_mudl_header is not None else None

    @property
    def last_quad_count(self):
        if self._last_mudl_header is None:
            return 0
        return self._last_mudl_header["quad_count"]

    @property
    def last_glyph_atlas_gen(self):
        if self._last_mudl_header is None:
            return 0
        return self._last_mudl_header["glyph_atlas_gen"]

    @property
    def last_static_atlas_gen(self):
        if self._last_mudl_header is None:
            return 0
        return self._last_mudl_header["static_atlas_gen"]

    def prewarm_textures(self, dirs=None):
        """Parallel-decode `.png` files under ``dirs`` into Rust ``TextureStore`` using ``rayon``.

        Pass ``dirs=None`` to scan default UI texture directories.
        Returns the count of newly decoded textures.
        """
        norm_dirs = None if dirs is None else [to_utf8_str(d) for d in dirs]
        if self._transport is not None:
            res = self.call("prewarm_textures", dirs=norm_dirs or [])
            return int(res) if res is not None else 0
        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op="prewarm_textures",
            )
        if self._fn_prewarm_textures is not None:
            payload = None if norm_dirs is None else to_json_utf8(norm_dirs)
            rc = int(self._fn_prewarm_textures(self._handle, payload))
            if rc < 0:
                raise NativeEngineError(
                    "mcui_prewarm_textures failed (rc=%d)" % rc,
                    op="prewarm_textures",
                )
            return rc
        res = self.call("prewarm_textures", dirs=norm_dirs or [])
        return int(res) if res is not None else 0

    def resize(self, phys_w, phys_h, gui_scale=None):
        """Resize the viewport in-place without destroying textures, fonts, or atlases."""
        pw = int(phys_w)
        ph = int(phys_h)
        gs = float(gui_scale) if gui_scale is not None else 0.0
        self._viewport_gen += 1
        self._state_gen += 1
        if self._transport is not None:
            kwargs = {"phys_width": pw, "phys_height": ph}
            if gui_scale is not None:
                kwargs["gui_scale"] = gs
            self.call("set_viewport", **kwargs)
            return True
        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op="resize",
            )
        if self._fn_resize is not None:
            rc = int(self._fn_resize(self._handle, pw, ph, gs))
            if rc != 1:
                raise NativeEngineError(
                    "mcui_resize failed (phys=%dx%d, gui_scale=%r)" % (pw, ph, gui_scale),
                    op="resize",
                )
            return True
        kwargs = {"phys_width": pw, "phys_height": ph}
        if gui_scale is not None:
            kwargs["gui_scale"] = gs
        self.call("set_viewport", **kwargs)
        return True

    def export_display_list(self, draw_placeholders=False, no_text=False):
        """Export the current visible screen stack as binary ``MUDL`` v2 ``bytes``.

        Uses a preallocated reusable ``ctypes`` buffer so steady-state frames
        complete in a single C ABI call with zero buffer reallocation churn.
        Also updates ``last_quad_count``, ``last_glyph_atlas_gen``, and
        ``last_static_atlas_gen`` from the 28-byte ``MUDL`` v2 header.
        """
        if self._transport is not None:
            data = self.call(
                "export_display_list",
                draw_placeholders=bool(draw_placeholders),
                no_text=bool(no_text),
            )
            self._last_mudl_header = parse_mudl_header(data) if isinstance(data, str) else None
            return data

        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op="export_display_list",
            )

        use_ex = bool(draw_placeholders) or bool(no_text)
        if use_ex:
            if self._fn_export_display_list_ex is None:
                raise NativeEngineError(
                    "Symbol mcui_export_display_list_ex is not exported by DLL",
                    op="export_display_list",
                )
        elif self._fn_export_display_list is None:
            raise NativeEngineError(
                "Symbol mcui_export_display_list is not exported by DLL",
                op="export_display_list",
            )

        out_len = ctypes.c_size_t(0)
        if use_ex:
            rc = self._fn_export_display_list_ex(
                self._handle,
                1 if draw_placeholders else 0,
                1 if no_text else 0,
                self._mudl_buf,
                self._mudl_buf_cap,
                ctypes.byref(out_len),
            )
        else:
            rc = self._fn_export_display_list(
                self._handle,
                self._mudl_buf,
                self._mudl_buf_cap,
                ctypes.byref(out_len),
            )

        if rc == -2:
            needed = int(out_len.value)
            new_cap = max(needed, self._mudl_buf_cap * 2)
            self._mudl_buf = ctypes.create_string_buffer(new_cap)
            self._mudl_buf_cap = new_cap
            if use_ex:
                rc = self._fn_export_display_list_ex(
                    self._handle,
                    1 if draw_placeholders else 0,
                    1 if no_text else 0,
                    self._mudl_buf,
                    self._mudl_buf_cap,
                    ctypes.byref(out_len),
                )
            else:
                rc = self._fn_export_display_list(
                    self._handle,
                    self._mudl_buf,
                    self._mudl_buf_cap,
                    ctypes.byref(out_len),
                )

        if rc != 0:
            raise NativeEngineError(
                "mcui_export_display_list failed (rc=%d)" % int(rc),
                op="export_display_list",
            )

        length = int(out_len.value)
        if length <= 0:
            self._last_mudl_header = None
            return ""
        buf = ctypes.string_at(self._mudl_buf, length)
        self._last_mudl_header = parse_mudl_header(buf)
        return buf

    def export_display_list_info(self, draw_placeholders=False, no_text=False):
        """Export binary ``MUDL`` v2 buffer along with parsed header fields
        (``quad_count``, ``glyph_atlas_gen``, ``static_atlas_gen``, ``fb_w``, ``fb_h``)."""
        buf = self.export_display_list(
            draw_placeholders=draw_placeholders, no_text=no_text
        )
        hdr = self._last_mudl_header or parse_mudl_header(buf) or {}
        return {
            "buf": buf,
            "version": hdr.get("version", MUDL_VERSION),
            "fb_w": hdr.get("fb_w", 0),
            "fb_h": hdr.get("fb_h", 0),
            "quad_count": hdr.get("quad_count", 0),
            "glyph_atlas_gen": hdr.get("glyph_atlas_gen", 0),
            "static_atlas_gen": hdr.get("static_atlas_gen", 0),
        }

    def get_texture_rgba(self, tex_id):
        """Fetch ``(width, height, gen, rgba_bytes)`` for ``tex_id``, or ``None``.

        - ``tex_id == 0``: static 1x1 white RGBA8
        - ``tex_id == 1``: dynamic RGBA8 glyph atlas
        - ``tex_id == 2``: dynamic RGBA8 static small-texture / movable-type atlas
        - ``tex_id >= 3``: large/repeating static loaded texture
        """
        tid = int(tex_id)
        if tid < 0:
            return None

        if self._transport is not None:
            return self.call("get_texture_rgba", tex_id=tid)

        if self._closed or not self._handle:
            raise NativeEngineError(
                "Engine handle is not initialized or already closed",
                op="get_texture_rgba",
            )
        if self._fn_get_texture_rgba is None:
            raise NativeEngineError(
                "Symbol mcui_get_texture_rgba is not exported by DLL",
                op="get_texture_rgba",
            )

        out_w = ctypes.c_uint32(0)
        out_h = ctypes.c_uint32(0)
        out_gen = ctypes.c_uint32(0)
        out_len = ctypes.c_size_t(0)

        if self._tex_buf is None:
            # Query required size first before lazily allocating reusable texture buffer.
            rc = self._fn_get_texture_rgba(
                self._handle,
                tid,
                ctypes.byref(out_w),
                ctypes.byref(out_h),
                ctypes.byref(out_gen),
                None,
                0,
                ctypes.byref(out_len),
            )
            if rc < 0:
                return None
            needed = int(out_len.value)
            if needed <= 0:
                return (int(out_w.value), int(out_h.value), int(out_gen.value), "")
            self._tex_buf = ctypes.create_string_buffer(needed)
            self._tex_buf_cap = needed
            rc = self._fn_get_texture_rgba(
                self._handle,
                tid,
                ctypes.byref(out_w),
                ctypes.byref(out_h),
                ctypes.byref(out_gen),
                self._tex_buf,
                self._tex_buf_cap,
                ctypes.byref(out_len),
            )
        else:
            rc = self._fn_get_texture_rgba(
                self._handle,
                tid,
                ctypes.byref(out_w),
                ctypes.byref(out_h),
                ctypes.byref(out_gen),
                self._tex_buf,
                self._tex_buf_cap,
                ctypes.byref(out_len),
            )
            if rc == -2:
                needed = int(out_len.value)
                new_cap = max(needed, self._tex_buf_cap * 2)
                self._tex_buf = ctypes.create_string_buffer(new_cap)
                self._tex_buf_cap = new_cap
                rc = self._fn_get_texture_rgba(
                    self._handle,
                    tid,
                    ctypes.byref(out_w),
                    ctypes.byref(out_h),
                    ctypes.byref(out_gen),
                    self._tex_buf,
                    self._tex_buf_cap,
                    ctypes.byref(out_len),
                )

        if rc != 0:
            return None

        length = int(out_len.value)
        rgba = ctypes.string_at(self._tex_buf, length) if length > 0 else ""
        return (int(out_w.value), int(out_h.value), int(out_gen.value), rgba)
