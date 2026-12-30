# -*- coding: utf-8 -*-
"""High-level ``HeadlessSession`` orchestrator for Python 2.7."""

from .compat import normalize_control_path, to_py2_native, to_utf8_str
from .mock_modsdk import (
    ENGINE_NAMESPACE,
    ENGINE_SYSTEM_NAME,
    ClientSystem,
    ModSDKContext,
    get_active_context,
    install_mock_modsdk,
    uninstall_mock_modsdk,
)
from .native_bridge import NativeBridge


class HeadlessSession(object):
    """End-to-end headless MCUI session tying ``NativeBridge`` + ``MockModSDK`` together.

    Usage::

        with HeadlessSession(config={...}) as session:
            import pyreact
            pyreact.runtime_init(session.client_system)
            session.fire_ui_init_finished()
            pyreact.navigator.push(MyScreen)
            session.settle(frames=3)
            session.render_png("out.png")
    """

    def __init__(self, config=None, dll_path=None, transport=None, bridge=None,
                 auto_install=True, platform=None, touch_mode=None, fps=60.0,
                 level_id="headless_level"):
        cfg = dict(config) if isinstance(config, dict) else None
        if platform is None:
            platform = cfg.get("platform", 0) if cfg is not None else 0
        if touch_mode is None:
            touch_mode = cfg.get("touch_mode", False) if cfg is not None else False

        if bridge is not None:
            self.bridge = bridge
            self._owns_bridge = False
        else:
            auto_create = True if transport is None else False
            self.bridge = NativeBridge(
                config=cfg if cfg is not None else {},
                dll_path=dll_path,
                transport=transport,
                auto_create=auto_create,
            )
            self._owns_bridge = True

        self._context = ModSDKContext(
            bridge=self.bridge,
            platform=int(platform),
            touch_mode=bool(touch_mode),
            fps=float(fps),
            level_id=level_id,
        )
        self._installed = False
        self._closed = False
        self.extra_client_api = None

        if auto_install:
            self.install()

        self.client_system = ClientSystem("HeadlessHost", "HeadlessClient")
        self.client_system._context = self._context

    @property
    def context(self):
        return self._context

    @property
    def event_bus(self):
        return self._context.event_bus

    def install(self):
        """Install MockModSDK into ``sys.modules`` bound to this session."""
        self.extra_client_api = install_mock_modsdk(self._context)
        self._installed = True
        return self.extra_client_api

    def uninstall(self):
        """Uninstall MockModSDK if this session is the active installed context."""
        if self._installed and get_active_context() is self._context:
            uninstall_mock_modsdk()
        self._installed = False

    def close(self):
        """Destroy screens, uninstall MockModSDK, and release the native engine handle."""
        if self._closed:
            return
        self._closed = True
        try:
            self.client_system.Destroy()
        except Exception:
            pass
        try:
            self._context.destroy_all()
        finally:
            try:
                self.uninstall()
            finally:
                if self._owns_bridge:
                    self.bridge.close()

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc_val, exc_tb):
        self.close()
        return False

    # ---- Events & Viewport ----

    def fire_event(self, event_name, args=None, namespace=ENGINE_NAMESPACE,
                   system_name=ENGINE_SYSTEM_NAME):
        """Emit an event on the ``ClientSystem`` event bus (priority-descending)."""
        return self._context.event_bus.emit(
            namespace, system_name, event_name, args=args
        )

    def fire_ui_init_finished(self, args=None):
        """Broadcast ``UiInitFinished`` so PyreactMC registers SafeAreaProbe & 16 navigator slots."""
        return self.fire_event("UiInitFinished", args={} if args is None else args)

    def prewarm_textures(self, dirs=None):
        """Parallel-decode `.png` textures under ``dirs`` into Rust ``TextureStore``."""
        return self.bridge.prewarm_textures(dirs=dirs)

    def resize(self, phys_w, phys_h, gui_scale=None):
        """Resize the headless viewport in-place without destroying textures/fonts/atlases,
        invalidate cached screen/control geometry, and emit ``ScreenSizeChangedClientEvent``."""
        self.bridge.resize(phys_w, phys_h, gui_scale=gui_scale)
        self._context.invalidate_screen_info_cache()
        self._context.invalidate_all_screen_caches(include_bindings=False)
        self.fire_event("ScreenSizeChangedClientEvent", args={})
        return self.get_screen_info()

    def set_viewport(self, phys_width, phys_height, gui_scale=None,
                     touch_mode=None, safe_area_insets=None):
        """Resize the headless viewport and emit ``ScreenSizeChangedClientEvent``."""
        kwargs = {
            "phys_width": int(phys_width),
            "phys_height": int(phys_height),
        }
        if gui_scale is not None:
            kwargs["gui_scale"] = float(gui_scale)
        if touch_mode is not None:
            kwargs["touch_mode"] = bool(touch_mode)
            self._context.touch_mode = bool(touch_mode)
        if safe_area_insets is not None:
            kwargs["safe_area_insets"] = [float(v) for v in safe_area_insets]
        info = self.bridge.call("set_viewport", **kwargs)
        self._context.invalidate_screen_info_cache()
        self._context.invalidate_all_screen_caches(include_bindings=False)
        self.fire_event("ScreenSizeChangedClientEvent", args={})
        return info

    def get_screen_info(self):
        return self._context.get_screen_info()

    def get_clipboard(self):
        """Return shared headless clipboard content as UTF-8 ``str``."""
        return to_utf8_str(self._context.clipboard)

    def set_clipboard(self, text):
        """Store shared headless clipboard content as UTF-8 ``str``."""
        self._context.clipboard = "" if text is None else to_utf8_str(text)
        return True

    def set_global_bindings(self, bindings, screen_id=None):
        kwargs = {"bindings": to_py2_native(bindings or {})}
        if screen_id is not None:
            kwargs["screen_id"] = to_utf8_str(screen_id)
        res = self.bridge.call("set_global_bindings", **kwargs)
        self._context.invalidate_all_screen_caches(include_bindings=True)
        return res

    # ---- Frame stepping ----

    def step_frame(self, dt=1.0 / 60.0):
        """Advance one deterministic frame: render tick -> ScreenNode.Update -> Rust tick -> dispatch."""
        self.fire_event("GameRenderTickEvent", args={})
        self._context.update_active_screens()
        res = self.bridge.call("tick", dt=float(dt))
        events = res.get("events", []) if isinstance(res, dict) else []
        return self._context.dispatch_native_events(events)

    def settle(self, frames=3, dt=1.0 / 60.0):
        """Run ``frames`` deterministic frames so Create -> layout -> SafeAreaProbe converges."""
        all_events = []
        for _ in range(int(frames)):
            all_events.extend(self.step_frame(dt=dt))
        return all_events

    # ---- Input injection ----

    def _dispatch_rpc_events(self, res):
        events = res.get("events", []) if isinstance(res, dict) else []
        return self._context.dispatch_native_events(events)

    def move_mouse(self, phys_x, phys_y):
        res = self.bridge.call(
            "inject_pointer_move",
            phys_x=float(phys_x),
            phys_y=float(phys_y),
        )
        return self._dispatch_rpc_events(res)

    def mouse_down(self, phys_x, phys_y, button=0):
        res = self.bridge.call(
            "inject_pointer_down",
            phys_x=float(phys_x),
            phys_y=float(phys_y),
            button=int(button),
        )
        return self._dispatch_rpc_events(res)

    def mouse_up(self, phys_x, phys_y, button=0):
        res = self.bridge.call(
            "inject_pointer_up",
            phys_x=float(phys_x),
            phys_y=float(phys_y),
            button=int(button),
        )
        return self._dispatch_rpc_events(res)

    def click(self, phys_x, phys_y, button=0, settle_frames=1, dt=1.0 / 60.0):
        """Inject pointer move + down + up and optionally settle frames."""
        events = []
        events.extend(self.move_mouse(phys_x, phys_y))
        events.extend(self.mouse_down(phys_x, phys_y, button=button))
        events.extend(self.mouse_up(phys_x, phys_y, button=button))
        if settle_frames and settle_frames > 0:
            events.extend(self.settle(frames=settle_frames, dt=dt))
        return events

    def wheel(self, phys_x, phys_y, delta_y):
        res = self.bridge.call(
            "inject_wheel",
            phys_x=float(phys_x),
            phys_y=float(phys_y),
            delta_y=float(delta_y),
        )
        return self._dispatch_rpc_events(res)

    def key_press(self, key_code, is_down, text=None, screen_name=None):
        """Inject a key event into Rust and emit ``OnKeyPressInGame`` on the EventBus."""
        code_int = int(key_code)
        down_bool = bool(is_down)
        kwargs = {
            "key_code": code_int,
            "is_down": down_bool,
        }
        if text is not None:
            kwargs["text"] = to_utf8_str(text)
        res = self.bridge.call("inject_key", **kwargs)
        dispatched = self._dispatch_rpc_events(res)

        top_name = (
            to_utf8_str(screen_name)
            if screen_name is not None
            else (self._context.get_top_ui() or "")
        )
        self.fire_event(
            "OnKeyPressInGame",
            {
                "key": str(code_int),
                "isDown": "1" if down_bool else "0",
                "screenName": top_name,
            },
        )
        return dispatched

    # ---- Rendering, Introspection & Diff ----

    def _resolve_screen_id(self, screen_id):
        if screen_id is not None:
            return to_utf8_str(screen_id)
        active = self._context.active_screen_id()
        if active is None:
            raise RuntimeError("No active screen found; specify screen_id explicitly")
        return active

    def render_png(self, out_path, draw_placeholders=False, bg_rgba=None):
        kwargs = {
            "out_path": to_utf8_str(out_path),
            "draw_placeholders": bool(draw_placeholders),
        }
        if bg_rgba is not None:
            kwargs["bg_rgba"] = [int(c) for c in bg_rgba]
        return self.bridge.call("render_png", **kwargs)

    def render_rgba_fast(self, draw_placeholders=False, bg_rgba=None,
                         force_full=False):
        return self.bridge.render_rgba_fast(
            draw_placeholders=draw_placeholders,
            bg_rgba=bg_rgba,
            force_full=force_full,
        )

    def render_rgba_tiles(self, draw_placeholders=False, bg_rgba=None,
                          force_full=False):
        return self.bridge.render_rgba_tiles(
            draw_placeholders=draw_placeholders,
            bg_rgba=bg_rgba,
            force_full=force_full,
        )

    def export_display_list(self, draw_placeholders=False, no_text=False):
        return self.bridge.export_display_list(
            draw_placeholders=draw_placeholders,
            no_text=no_text,
        )

    def export_display_list_info(self, draw_placeholders=False, no_text=False):
        return self.bridge.export_display_list_info(
            draw_placeholders=draw_placeholders,
            no_text=no_text,
        )

    @property
    def last_quad_count(self):
        return self.bridge.last_quad_count

    @property
    def last_glyph_atlas_gen(self):
        return self.bridge.last_glyph_atlas_gen

    @property
    def last_static_atlas_gen(self):
        return self.bridge.last_static_atlas_gen

    def get_texture_rgba(self, tex_id):
        return self.bridge.get_texture_rgba(tex_id)

    def set_cold_texture_audit(self, enabled):
        """Enable or disable 1-frame cold-texture blank simulation (``0x6f489d0``)."""
        return self.bridge.set_cold_texture_audit(enabled)

    def reset_warm_textures(self):
        """Clear all warmed textures and pending cold misses for cold-texture auditing."""
        return self.bridge.reset_warm_textures()

    def take_cold_misses(self):
        """Return deduplicated list of cold texture misses since last call and clear them."""
        return self.bridge.take_cold_misses()

    def get_warm_textures(self):
        """Return sorted list of currently warmed texture paths."""
        return self.bridge.get_warm_textures()

    def hit_test(self, x, y, screen_id=None, is_physical=False):
        """Query the first interactive/swallowing control at ``(x, y)`` (logical GUI units
        by default, or physical pixels when ``is_physical=True``), plus ``all_hits``."""
        return self.bridge.hit_test(
            x, y, screen_id=screen_id, is_physical=is_physical
        )

    def get_rendered_rects(self, screen_id=None):
        """Return visible rendered draw-command rects in logical GUI units (post-layout,
        post-visibility, post-clipping, excluding transparent images)."""
        return self.bridge.get_rendered_rects(screen_id=screen_id)

    def dump_tree(self, screen_id=None):
        sid = self._resolve_screen_id(screen_id)
        return self.bridge.call("dump_tree", screen_id=sid)

    def explain_pixel(self, x, y):
        return self.bridge.call("explain_pixel", phys_x=int(x), phys_y=int(y))

    def explain_layout(self, path, screen_id=None):
        sid = self._resolve_screen_id(screen_id)
        return self.bridge.call(
            "explain_layout",
            screen_id=sid,
            path=normalize_control_path(path),
        )

    def get_sound_log(self, clear=False):
        return self.bridge.call("get_sound_log", clear=bool(clear))

    def diff_png(self, ref_png_path, montage_out_path=None,
                 actual_png_path=None, threshold=2, max_clusters=6,
                 use_excluded_masks=True, max_components=None,
                 min_component_area=None, excluded_masks=None):
        kwargs = {
            "ref_png_path": to_utf8_str(ref_png_path),
            "threshold": int(threshold),
            "max_clusters": int(max_clusters),
            "use_excluded_masks": bool(use_excluded_masks),
        }
        if actual_png_path is not None:
            kwargs["actual_png_path"] = to_utf8_str(actual_png_path)
        if montage_out_path is not None:
            kwargs["montage_out_path"] = to_utf8_str(montage_out_path)
        if max_components is not None:
            kwargs["max_components"] = int(max_components)
        if min_component_area is not None:
            kwargs["min_component_area"] = int(min_component_area)
        if excluded_masks is not None:
            kwargs["excluded_masks"] = excluded_masks
        return self.bridge.call("diff_png", **kwargs)
