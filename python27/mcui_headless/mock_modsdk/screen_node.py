# -*- coding: utf-8 -*-
"""NetEase ModSDK ``ScreenNode`` base class & dynamic callback dispatch (Python 2.7).

Supports:
- Standard lifecycle: ``__init__``, ``Create``, ``Update``, ``Destroy``,
  ``OnActive``, ``OnDeactive``.
- Control tree access & mutation: ``GetBaseUIControl``, ``Clone``,
  ``RemoveChildControl``, ``UpdateScreen``, ``SetRemove``, ``SetScreenVisible``,
  ``RegisterUIAnimations``.
- Static ``@ViewBinder.binding(...)`` methods AND dynamic PyreactMC
  ``_process_default(boundMethod, screenName)`` /
  ``_process_default_unregister(boundMethod, screenName)`` registration for
  Input (``BF_EditChanged | BF_EditFinished``) and Slider
  (``BF_SliderChanged | BF_SliderFinished``).
- All 8 ``ButtonUIControl`` touch & hover callbacks plus 0-arg animation clip
  end callbacks (per ``spec_03`` §4.2).
"""

from ..compat import (
    normalize_control_path,
    to_json_utf8,
    to_py2_native,
    to_utf8_str,
)
from .binder import ViewBinder
from .controls import BaseUIControl


_BUTTON_EVENT_KINDS = frozenset(
    (
        "button_touch_up",
        "button_touch_down",
        "button_touch_move",
        "button_touch_move_in",
        "button_touch_move_out",
        "button_touch_cancel",
        "button_hover_in",
        "button_hover_out",
    )
)


class ScreenNode(object):
    """Drop-in replacement for NetEase ModSDK ``ScreenNode``."""

    _context_provider = None

    def __init__(self, namespace, name, param=None):
        self.namespace = to_utf8_str(namespace)
        self.name = to_utf8_str(name)
        self.params = param

        ctx = (
            self._context_provider()
            if callable(self._context_provider)
            else None
        )
        pending = ctx.consume_pending_screen_init() if ctx is not None else None

        self._context = ctx
        self._bridge = ctx.bridge if ctx is not None else None
        if pending is not None:
            self._screen_id = to_utf8_str(pending["screen_id"])
            self._screen_def = to_utf8_str(pending["screen_def"])
            self.screen_name = to_utf8_str(pending["screen_name"])
            self._is_hud = bool(pending.get("is_hud", False))
        else:
            self._screen_id = self.name
            self._screen_def = self.name
            self.screen_name = self.name
            self._is_hud = False

        self._control_cache = {}
        self._control_type_cache = {}
        self._button_callbacks = {}  # (path, kind) -> callback
        self._anim_callbacks = {}  # (path, anim_name) -> callback
        self._view_binders = []  # [{"func", "flags", "name", "screen_name"}]
        self._full_size_cache = {}
        self._full_pos_cache = {}
        self._max_size_cache = {}
        self._min_size_cache = {}
        self._stack_orientation_cache = {}
        self._removed = False

        self._scan_static_view_binders()

    def _scan_static_view_binders(self):
        """Auto-register methods decorated with ``@ViewBinder.binding`` on subclasses."""
        seen = set()
        for cls in self.__class__.__mro__:
            for attr_name, raw_obj in cls.__dict__.iteritems():
                if attr_name in seen:
                    continue
                seen.add(attr_name)
                flags = getattr(raw_obj, "binding_flags", None)
                if flags is None:
                    continue
                bound = getattr(self, attr_name, None)
                if callable(bound):
                    self._process_default(bound, self.screen_name)

    # ---- Lifecycle hooks (overridden by subclasses) ----

    def Create(self):
        pass

    def Update(self):
        pass

    def Destroy(self):
        pass

    def OnActive(self):
        pass

    def OnDeactive(self):
        pass

    # ---- Control tree operations ----

    def GetBaseUIControl(self, path):
        if self._bridge is None:
            return None
        norm = normalize_control_path(path)
        ctrl = self._control_cache.get(norm)
        if ctrl is not None:
            return ctrl
        exists = bool(
            self._bridge.call(
                "has_control", screen_id=self._screen_id, path=norm
            )
        )
        if not exists:
            return None
        ctrl = BaseUIControl(self, norm)
        self._control_cache[norm] = ctrl
        return ctrl

    def Clone(self, templatePath, parentPath, newName, syncRefresh=True,
              forceUpdate=True):
        if self._bridge is None:
            return False
        norm_parent = normalize_control_path(parentPath)
        name_str = to_utf8_str(newName)
        ok = bool(
            self._bridge.call(
                "clone_control",
                screen_id=self._screen_id,
                template_path=normalize_control_path(templatePath),
                parent_path=norm_parent,
                new_name=name_str,
                sync_refresh=bool(syncRefresh),
                force_update=bool(forceUpdate),
            )
        )
        if ok:
            target_path = (
                "/" + name_str
                if norm_parent == "/"
                else norm_parent + "/" + name_str
            )
            if (
                target_path in self._control_cache
                or target_path in self._control_type_cache
            ):
                self._purge_subtree_caches(target_path)
        return ok

    def RemoveChildControl(self, control):
        if self._bridge is None or control is None:
            return False
        if isinstance(control, BaseUIControl):
            path = control.GetPath()
        else:
            path = normalize_control_path(control)
        self._purge_subtree_caches(path)
        return bool(
            self._bridge.call(
                "remove_control", screen_id=self._screen_id, path=path
            )
        )

    def _purge_subtree_caches(self, root_path):
        prefix = root_path + "/"
        for cache in (self._control_cache, self._control_type_cache):
            for key in list(cache.keys()):
                if key == root_path or key.startswith(prefix):
                    cache.pop(key, None)
        for key in list(self._button_callbacks.keys()):
            p = key[0]
            if p == root_path or p.startswith(prefix):
                self._button_callbacks.pop(key, None)
        for key in list(self._anim_callbacks.keys()):
            p = key[0]
            if p == root_path or p.startswith(prefix):
                self._anim_callbacks.pop(key, None)
        for cache in (self._max_size_cache, self._min_size_cache,
                      self._stack_orientation_cache):
            for key in list(cache.keys()):
                if key == root_path or key.startswith(prefix):
                    cache.pop(key, None)
        for cache in (self._full_size_cache, self._full_pos_cache):
            for key in list(cache.keys()):
                p = key[0]
                if p == root_path or p.startswith(prefix):
                    cache.pop(key, None)

    def _purge_descendant_caches(self, root_path):
        """Purge cached descendants strictly under ``root_path`` (e.g. after Grid refresh)."""
        prefix = "/" if root_path == "/" else root_path + "/"
        for cache in (self._control_cache, self._control_type_cache):
            for key in list(cache.keys()):
                if key != root_path and key.startswith(prefix):
                    cache.pop(key, None)
        for key in list(self._button_callbacks.keys()):
            p = key[0]
            if p != root_path and p.startswith(prefix):
                self._button_callbacks.pop(key, None)
        for key in list(self._anim_callbacks.keys()):
            p = key[0]
            if p != root_path and p.startswith(prefix):
                self._anim_callbacks.pop(key, None)
        for cache in (self._max_size_cache, self._min_size_cache,
                      self._stack_orientation_cache):
            for key in list(cache.keys()):
                if key != root_path and key.startswith(prefix):
                    cache.pop(key, None)
        for cache in (self._full_size_cache, self._full_pos_cache):
            for key in list(cache.keys()):
                p = key[0]
                if p != root_path and p.startswith(prefix):
                    cache.pop(key, None)

    def UpdateScreen(self, forceUpdate=True):
        if self._bridge is None:
            return None
        res = self._bridge.call(
            "update_screen",
            screen_id=self._screen_id,
            force_update=bool(forceUpdate),
        )
        if isinstance(res, dict) and res.get("events") and self._context is not None:
            self._context.dispatch_native_events(res["events"])
        return res

    def SetRemove(self):
        if self._context is not None:
            return self._context.remove_screen(self)
        return False

    def SetScreenVisible(self, visible):
        if self._bridge is None:
            return False
        return bool(
            self._bridge.call(
                "set_screen_visible",
                screen_id=self._screen_id,
                visible=bool(visible),
            )
        )

    def RegisterUIAnimations(self, jsonData, overwrite=True):
        if self._bridge is None:
            return False
        if isinstance(jsonData, dict):
            json_str = to_json_utf8(jsonData)
        else:
            json_str = to_utf8_str(jsonData)
        return bool(
            self._bridge.call(
                "register_ui_animations",
                json_str=json_str,
                overwrite=bool(overwrite),
            )
        )

    # ---- Dynamic ViewBinder registration (PyreactMC host.py contract) ----

    def _process_default(self, boundMethod, screenName=None):
        """Register a bound ViewBinder handler dynamically on this ScreenNode."""
        flags = int(getattr(boundMethod, "binding_flags", 0))
        bname = getattr(boundMethod, "binding_name", None)
        if bname is not None:
            bname = to_utf8_str(bname)
        sname = (
            to_utf8_str(screenName)
            if screenName is not None
            else self.screen_name
        )
        raw_fn = getattr(boundMethod, "__func__", boundMethod)
        for entry in self._view_binders:
            existing_fn = getattr(entry["func"], "__func__", entry["func"])
            if (
                existing_fn is raw_fn
                and entry["flags"] == flags
                and entry["name"] == bname
            ):
                return
        self._view_binders.append(
            {
                "func": boundMethod,
                "flags": flags,
                "name": bname,
                "screen_name": sname,
            }
        )

    def _process_default_unregister(self, boundMethod, screenName=None):
        """Unregister a dynamic ViewBinder handler previously added via ``_process_default``."""
        _ = screenName
        raw_fn = getattr(boundMethod, "__func__", boundMethod)
        bname = getattr(boundMethod, "binding_name", None)
        if bname is not None:
            bname = to_utf8_str(bname)
        kept = []
        for entry in self._view_binders:
            existing_fn = getattr(entry["func"], "__func__", entry["func"])
            if existing_fn is raw_fn and (bname is None or entry["name"] == bname):
                continue
            kept.append(entry)
        self._view_binders = kept

    # ---- Internal callback registration ----

    def _register_button_callback(self, path, kind, callback):
        norm = normalize_control_path(path)
        key = (norm, to_utf8_str(kind))
        if callback is None:
            self._button_callbacks.pop(key, None)
        else:
            self._button_callbacks[key] = callback

    def _register_anim_callback(self, path, anim_name, callback):
        norm = normalize_control_path(path)
        key = (norm, to_utf8_str(anim_name))
        if callback is None:
            self._anim_callbacks.pop(key, None)
            return False
        self._anim_callbacks[key] = callback
        return True

    def _unregister_anim_callback(self, path, anim_name):
        norm = normalize_control_path(path)
        return self._anim_callbacks.pop((norm, to_utf8_str(anim_name)), None) is not None

    def _is_anim_callback_registered(self, path, anim_name):
        norm = normalize_control_path(path)
        return (norm, to_utf8_str(anim_name)) in self._anim_callbacks

    # ---- Native event dispatch (FFI_PROTOCOL.md Section 3.E) ----

    def _matching_binders(self, flag_bit, binding_name=None):
        bname = to_utf8_str(binding_name) if binding_name is not None else None
        matched = []
        for entry in list(self._view_binders):
            if (entry["flags"] & flag_bit) == 0:
                continue
            if bname is not None and entry["name"] is not None:
                if entry["name"] != bname:
                    continue
            matched.append(entry["func"])
        return matched

    def _dispatch_native_event(self, event):
        if not isinstance(event, dict):
            return False
        kind = to_utf8_str(event.get("kind", ""))
        control_path = normalize_control_path(event.get("control_path", "/"))
        payload = event.get("payload")
        if isinstance(payload, dict):
            payload = to_py2_native(payload)
        else:
            payload = {}

        if kind in _BUTTON_EVENT_KINDS:
            args = dict(payload)
            args.setdefault("ButtonPath", control_path)
            dispatched = False
            cb = self._button_callbacks.get((control_path, kind))
            if callable(cb):
                cb(args)
                dispatched = True
            # Also notify ViewBinder button handlers if registered
            bflag = None
            if kind == "button_touch_up":
                bflag = ViewBinder.BF_ButtonClickUp
            elif kind == "button_touch_down":
                bflag = ViewBinder.BF_ButtonClickDown
            elif kind == "button_touch_cancel":
                bflag = ViewBinder.BF_ButtonClickCancel
            if bflag is not None:
                bname = payload.get("binding_name")
                for binder_fn in self._matching_binders(bflag, bname):
                    binder_fn(args)
                    dispatched = True
            return dispatched

        if kind in ("edit_changed", "edit_finished"):
            flag_bit = (
                ViewBinder.BF_EditChanged
                if kind == "edit_changed"
                else ViewBinder.BF_EditFinished
            )
            args = dict(payload)
            args.setdefault("controlPath", control_path)
            if "text" in args and args["text"] is not None:
                args["text"] = to_utf8_str(args["text"])
            bname = payload.get("binding_name")
            binders = self._matching_binders(flag_bit, bname)
            for binder_fn in binders:
                binder_fn(args)
            return bool(binders)

        if kind in ("slider_changed", "slider_finished"):
            flag_bit = (
                ViewBinder.BF_SliderChanged
                if kind == "slider_changed"
                else ViewBinder.BF_SliderFinished
            )
            raw_val = payload.get("value")
            value = float(raw_val) if raw_val is not None else 0.0
            is_finish = (kind == "slider_finished") or bool(
                payload.get("is_finish", False)
            )
            bname = payload.get("binding_name")
            binders = self._matching_binders(flag_bit, bname)
            for binder_fn in binders:
                binder_fn(value, is_finish)
            return bool(binders)

        if kind == "toggle_changed":
            args = dict(payload)
            args.setdefault("controlPath", control_path)
            bname = payload.get("binding_name")
            binders = self._matching_binders(ViewBinder.BF_ToggleChanged, bname)
            for binder_fn in binders:
                binder_fn(args)
            return bool(binders)

        if kind == "anim_clip_finished":
            anim_name = to_utf8_str(payload.get("anim_name", ""))
            cb = self._anim_callbacks.get((control_path, anim_name))
            if callable(cb):
                # Spec 03 §4.2: NetEase clip callbacks take 0 positional args!
                cb()
                return True
            return False

        return False

    def _clear_internal_state(self):
        self._control_cache.clear()
        self._control_type_cache.clear()
        self._button_callbacks.clear()
        self._anim_callbacks.clear()
        del self._view_binders[:]
        self._full_size_cache.clear()
        self._full_pos_cache.clear()
        self._max_size_cache.clear()
        self._min_size_cache.clear()
        self._stack_orientation_cache.clear()
