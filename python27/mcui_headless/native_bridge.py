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
import sys

from .compat import (
    parse_json_utf8,
    to_fs_unicode_path,
    to_json_utf8,
    to_py2_native,
    to_utf8_str,
)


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

        # C ABI function handles
        self._fn_version = None
        self._fn_free_string = None
        self._fn_engine_new = None
        self._fn_engine_free = None
        self._fn_engine_call = None

        # Fast hot-path typed helpers
        self._fn_set_position = None
        self._fn_set_size = None
        self._fn_set_alpha = None
        self._fn_set_visible = None
        self._fn_get_size = None
        self._fn_get_position = None
        self._fn_get_visible = None
        self._fn_get_global_position = None
        self._fn_render_rgba_fast = None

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
        c_size_t_p = ctypes.POINTER(ctypes.c_size_t)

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

        # Optional fast hot-path typed helpers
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
        self._fn_set_visible = _bind_optional(
            dll,
            "mcui_set_visible",
            [c_void_p, c_char_p, c_char_p, c_int32, c_int32],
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
        return True

    def close(self):
        """Free the native engine handle (idempotent)."""
        if self._closed:
            return
        self._closed = True
        self._viewport_gen += 1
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
        if op_name == "set_viewport":
            self._viewport_gen += 1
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
