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


_BUTTON_TOUCH_EVENT_KINDS = frozenset(
    (
        "button_touch_up",
        "button_touch_down",
        "button_touch_move",
        "button_touch_move_in",
        "button_touch_move_out",
        "button_touch_cancel",
        "button_screen_exit",
    )
)

_BUTTON_HOVER_EVENT_KINDS = frozenset(
    (
        "button_hover_in",
        "button_hover_out",
    )
)

_BUTTON_EVENT_KINDS = _BUTTON_TOUCH_EVENT_KINDS | _BUTTON_HOVER_EVENT_KINDS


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
        self._button_touch_params = {}  # path -> args (AddTouchEventParams registered)
        self._button_hover_params = {}  # path -> args (AddHoverEventParams registered on PC)
        self._anim_callbacks = {}  # (path, anim_name) -> callback
        self._view_binders = []  # [{"func", "flags", "name", "screen_name"}]
        self._full_size_cache = {}
        self._full_pos_cache = {}
        self._max_size_cache = {}
        self._min_size_cache = {}
        self._stack_orientation_cache = {}
        # Per-control redundant-FFI short-circuit & read caches (keyed by normalized path).
        self._pos_cache = {}  # path -> ((fx, fy), geom_seq)
        self._pos_written = {}  # path -> ((fx, fy), geom_seq)
        self._size_cache = {}  # path -> ((fw, fh), geom_seq)
        self._size_written = {}  # path -> ((fw, fh, resize_children), geom_seq)
        self._size_locked = set()  # paths where SetSize(..., False) locked size in Rust
        self._geom_seq = 0
        self._ancestor_geom_seq = {}  # path -> geom_seq (O(depth) descendant invalidation)
        self._vis_cache = {}  # path -> bool
        self._alpha_cache = {}  # path -> float
        self._layer_cache = {}  # path -> int
        self._sprite_cache = {}  # path -> str
        self._sprite_color_cache = {}  # path -> (r, g, b)
        self._adaption_cache = {}  # path -> (mode, nine_slice_tuple_or_None)
        # Path-tree index for O(1) new-Clone skip and O(subtree_size) cache purge.
        self._tracked_paths = set()  # all paths in any cache or with tracked descendants
        self._children_by_parent = {}  # parent_path -> set(direct_child_paths)
        self._button_cb_kinds = {}  # path -> set(kind)
        self._anim_cb_names = {}  # path -> set(anim_name)
        self._last_bridge_gen = getattr(self._bridge, "_state_gen", 0)
        self._last_binding_gen = getattr(self._bridge, "_binding_gen", 0)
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
        exists = self._bridge.control_exists(self._screen_id, norm)
        if not exists:
            return None
        ctrl = BaseUIControl(self, norm)
        self._control_cache[norm] = ctrl
        self._track_path(norm)
        return ctrl

    def Clone(self, templatePath, parentPath, newName, syncRefresh=True,
              forceUpdate=True):
        if self._bridge is None:
            return False
        norm_parent = normalize_control_path(parentPath)
        name_str = to_utf8_str(newName)
        ok = self._bridge.clone_control(
            self._screen_id,
            normalize_control_path(templatePath),
            norm_parent,
            name_str,
            bool(syncRefresh),
            bool(forceUpdate),
        )
        if ok:
            self._invalidate_geometry_caches()
            target_path = (
                "/" + name_str
                if norm_parent == "/"
                else norm_parent + "/" + name_str
            )
            if target_path in self._tracked_paths:
                self._purge_subtree_caches(target_path)
        return ok

    def RemoveChildControl(self, control):
        if self._bridge is None or control is None:
            return False
        if isinstance(control, BaseUIControl):
            path = control.GetPath()
        else:
            path = normalize_control_path(control)
        self._invalidate_geometry_caches()
        self._purge_subtree_caches(path)
        return self._bridge.remove_control(self._screen_id, path)

    # ---- FFI Cache Coherence & Invalidation ----

    def _sync_bridge_gen(self):
        """Detect engine-level mutations (tick/input/resize/bindings) in O(1)."""
        bridge = self._bridge
        if bridge is None:
            return
        bg = getattr(bridge, "_state_gen", 0)
        bind_g = getattr(bridge, "_binding_gen", 0)
        if self._last_bridge_gen != bg or self._last_binding_gen != bind_g:
            bind_changed = self._last_binding_gen != bind_g
            self._last_bridge_gen = bg
            self._last_binding_gen = bind_g
            self._invalidate_dynamic_caches(include_bindings=bind_changed)

    def _is_geom_entry_valid(self, path, stored_seq):
        """Return False if any strict ancestor of ``path`` had SetPosition/SetSize after ``stored_seq``."""
        anc_map = self._ancestor_geom_seq
        if not anc_map or path == "/":
            return True
        idx = path.rfind("/")
        while idx > 0:
            anc = path[:idx]
            aseq = anc_map.get(anc)
            if aseq is not None and aseq > stored_seq:
                return False
            idx = path.rfind("/", 0, idx)
        root_seq = anc_map.get("/")
        if root_seq is not None and root_seq > stored_seq:
            return False
        return True

    def _bump_ancestor_geom(self, path):
        self._geom_seq += 1
        seq = self._geom_seq
        self._ancestor_geom_seq[path] = seq
        return seq

    def _invalidate_geometry_caches(self):
        """Clear cached control positions and sizes (O(1))."""
        self._pos_cache.clear()
        self._pos_written.clear()
        self._size_cache.clear()
        self._size_written.clear()
        self._ancestor_geom_seq.clear()

    def _invalidate_dynamic_caches(self, include_bindings=False,
                                   include_alpha=True):
        """Clear geometry and visibility caches (plus alpha/sprite/adaption when bindings or ticks change)."""
        self._invalidate_geometry_caches()
        self._vis_cache.clear()
        if include_alpha or include_bindings:
            self._alpha_cache.clear()
            self._sprite_color_cache.clear()
        if include_bindings:
            self._sprite_cache.clear()
            self._adaption_cache.clear()

    def _track_path(self, path):
        """Link ``path`` and any untracked ancestors into ``_children_by_parent`` (amortized O(1))."""
        tracked = self._tracked_paths
        if path in tracked:
            return
        cbp = self._children_by_parent
        cur = path
        while cur not in tracked:
            tracked.add(cur)
            if cur == "/":
                break
            idx = cur.rfind("/")
            parent = "/" if idx <= 0 else cur[:idx]
            children = cbp.get(parent)
            if children is None:
                cbp[parent] = set((cur,))
            else:
                children.add(cur)
            cur = parent

    def _collect_subtree_bfs(self, roots):
        """BFS over ``_children_by_parent`` detaching and returning all nodes in the subtrees."""
        cbp = self._children_by_parent
        to_purge = []
        queue = list(roots)
        idx = 0
        while idx < len(queue):
            cur = queue[idx]
            idx += 1
            to_purge.append(cur)
            children = cbp.pop(cur, None)
            if children:
                queue.extend(children)
        return to_purge

    def _purge_paths(self, paths):
        """Evict all cached entries for exact paths in ``paths`` (O(len(paths)))."""
        if not paths:
            return
        tracked = self._tracked_paths
        ctrl_cache = self._control_cache
        type_cache = self._control_type_cache
        pos_cache = self._pos_cache
        pos_written = self._pos_written
        size_cache = self._size_cache
        size_written = self._size_written
        anc_geom = self._ancestor_geom_seq
        vis_cache = self._vis_cache
        alpha_cache = self._alpha_cache
        layer_cache = self._layer_cache
        sprite_cache = self._sprite_cache
        sprite_color_cache = self._sprite_color_cache
        adapt_cache = self._adaption_cache
        size_locked = self._size_locked
        max_cache = self._max_size_cache
        min_cache = self._min_size_cache
        orient_cache = self._stack_orientation_cache
        full_size = self._full_size_cache
        full_pos = self._full_pos_cache
        btn_cbs = self._button_callbacks
        btn_kinds = self._button_cb_kinds
        btn_touch_params = self._button_touch_params
        btn_hover_params = self._button_hover_params
        anim_cbs = self._anim_callbacks
        anim_names = self._anim_cb_names

        for p in paths:
            tracked.discard(p)
            ctrl_cache.pop(p, None)
            type_cache.pop(p, None)
            pos_cache.pop(p, None)
            pos_written.pop(p, None)
            size_cache.pop(p, None)
            size_written.pop(p, None)
            anc_geom.pop(p, None)
            vis_cache.pop(p, None)
            alpha_cache.pop(p, None)
            layer_cache.pop(p, None)
            sprite_cache.pop(p, None)
            sprite_color_cache.pop(p, None)
            adapt_cache.pop(p, None)
            size_locked.discard(p)
            max_cache.pop(p, None)
            min_cache.pop(p, None)
            orient_cache.pop(p, None)
            if full_size:
                full_size.pop((p, "x"), None)
                full_size.pop((p, "y"), None)
            if full_pos:
                full_pos.pop((p, "x"), None)
                full_pos.pop((p, "y"), None)
            kinds = btn_kinds.pop(p, None)
            if kinds:
                for k in kinds:
                    btn_cbs.pop((p, k), None)
            btn_touch_params.pop(p, None)
            btn_hover_params.pop(p, None)
            anames = anim_names.pop(p, None)
            if anames:
                for a in anames:
                    anim_cbs.pop((p, a), None)

    def _purge_subtree_caches(self, root_path):
        """Purge ``root_path`` and all tracked descendants in O(subtree_size)."""
        if root_path not in self._tracked_paths:
            return
        if root_path != "/":
            slash = root_path.rfind("/")
            parent = "/" if slash <= 0 else root_path[:slash]
            siblings = self._children_by_parent.get(parent)
            if siblings is not None:
                siblings.discard(root_path)
                if not siblings:
                    self._children_by_parent.pop(parent, None)
        to_purge = self._collect_subtree_bfs((root_path,))
        self._purge_paths(to_purge)

    def _purge_descendant_caches(self, root_path):
        """Purge cached descendants strictly under ``root_path`` (e.g. after Grid refresh) in O(subtree_size)."""
        direct_children = self._children_by_parent.pop(root_path, None)
        if not direct_children:
            return
        to_purge = self._collect_subtree_bfs(direct_children)
        self._purge_paths(to_purge)

    def UpdateScreen(self, forceUpdate=True):
        if self._bridge is None:
            return None
        res = self._bridge.update_screen(self._screen_id, bool(forceUpdate))
        # Rust layout / StackPanel priority / scroll & slider sync may mutate geometry or
        # visibility, but never mutates alpha/layer/sprite unless bindings or animations ran.
        self._invalidate_dynamic_caches(include_bindings=False, include_alpha=False)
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

    def GetChildrenName(self, parentPath):
        if self._bridge is None:
            return []
        norm = normalize_control_path(parentPath)
        names = self._bridge.call(
            "get_children_names",
            screen_id=self._screen_id,
            path=norm,
        )
        if not names:
            return []
        return [to_utf8_str(n) for n in names]

    def GetAllChildrenPath(self, parentPath):
        if self._bridge is None:
            return []
        norm = normalize_control_path(parentPath)
        paths = self._bridge.call(
            "get_all_children_path",
            screen_id=self._screen_id,
            path=norm,
        )
        if not paths:
            return []
        return [to_utf8_str(p) for p in paths]

    def SetStackGridCount(self, componentPath, count):
        if self._bridge is None:
            return False
        norm = normalize_control_path(componentPath)
        self._invalidate_geometry_caches()
        self._purge_descendant_caches(norm)
        return bool(
            self._bridge.call(
                "set_stack_grid_item_count",
                screen_id=self._screen_id,
                path=norm,
                count=int(count),
            )
        )

    def SetIgnoreButtonHoverStyle(self, ignore):
        if self._bridge is None:
            return False
        return bool(
            self._bridge.call(
                "set_ignore_button_hover_style",
                screen_id=self._screen_id,
                ignore=bool(ignore),
            )
        )

    def SetSelectControl(self, componentPath, enable):
        """Official NetEase ModSDK ``ScreenNode.SetSelectControl(componentPath, enable)``.

        Selects or deselects a ``TextEditBox`` control (requiring ``focus_enabled: true``
        when enabling) and synchronously dispatches any resulting ``BF_EditFinished``
        events on deselection.
        """
        if self._bridge is None:
            return False
        norm = normalize_control_path(componentPath)
        res = self._bridge.set_select_control(
            self._screen_id, norm, bool(enable)
        )
        self._vis_cache.clear()
        if isinstance(res, dict):
            evts = res.get("events")
            if evts and self._context is not None:
                self._context.dispatch_native_events(evts)
            return bool(res.get("selected", False))
        return bool(res)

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

    def _register_button_touch_params(self, path, args):
        norm = normalize_control_path(path)
        self._track_path(norm)
        self._button_touch_params[norm] = args

    def _register_button_hover_params(self, path, args):
        norm = normalize_control_path(path)
        self._track_path(norm)
        self._button_hover_params[norm] = args

    def _register_button_callback(self, path, kind, callback):
        norm = normalize_control_path(path)
        k = to_utf8_str(kind)
        key = (norm, k)
        if callback is None:
            self._button_callbacks.pop(key, None)
            kinds = self._button_cb_kinds.get(norm)
            if kinds is not None:
                kinds.discard(k)
                if not kinds:
                    self._button_cb_kinds.pop(norm, None)
        else:
            self._track_path(norm)
            self._button_callbacks[key] = callback
            kinds = self._button_cb_kinds.get(norm)
            if kinds is None:
                self._button_cb_kinds[norm] = set((k,))
            else:
                kinds.add(k)

    def _register_anim_callback(self, path, anim_name, callback):
        norm = normalize_control_path(path)
        aname = to_utf8_str(anim_name)
        key = (norm, aname)
        if callback is None:
            self._anim_callbacks.pop(key, None)
            anames = self._anim_cb_names.get(norm)
            if anames is not None:
                anames.discard(aname)
                if not anames:
                    self._anim_cb_names.pop(norm, None)
            return False
        self._track_path(norm)
        self._anim_callbacks[key] = callback
        anames = self._anim_cb_names.get(norm)
        if anames is None:
            self._anim_cb_names[norm] = set((aname,))
        else:
            anames.add(aname)
        return True

    def _unregister_anim_callback(self, path, anim_name):
        norm = normalize_control_path(path)
        aname = to_utf8_str(anim_name)
        anames = self._anim_cb_names.get(norm)
        if anames is not None:
            anames.discard(aname)
            if not anames:
                self._anim_cb_names.pop(norm, None)
        return self._anim_callbacks.pop((norm, aname), None) is not None

    def _is_anim_callback_registered(self, path, anim_name):
        norm = normalize_control_path(path)
        return (norm, to_utf8_str(anim_name)) in self._anim_callbacks

    # ---- Native event dispatch (FFI_PROTOCOL.md Section 3.E) ----

    def _matching_binders(self, flag_bit, binding_name=None):
        bname = to_utf8_str(binding_name) if binding_name is not None else None
        if bname == "":
            bname = None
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
            if kind in _BUTTON_HOVER_EVENT_KINDS:
                # Real NetEase 3.11 `OnButtonHoverCallback` checks:
                # 1. `AddHoverEventParams()` was registered on PC (`platform == 0`)
                # 2. Current `OptionId.INPUT_MODE != 1` (Touch mode suppresses hover!)
                is_touch = (
                    self._context is not None and bool(self._context.touch_mode)
                )
                if (not is_touch) and (control_path in self._button_hover_params):
                    cb = self._button_callbacks.get((control_path, kind))
                    if callable(cb):
                        args["AddHoverEventParams"] = self._button_hover_params[
                            control_path
                        ]
                        cb(args)
                        dispatched = True
            else:
                # Real NetEase 3.11 `OnButtonTouchCallback` only fires if
                # `AddTouchEventParams()` was called on this button!
                if control_path in self._button_touch_params:
                    cb = self._button_callbacks.get((control_path, kind))
                    if callable(cb):
                        args["AddTouchEventParams"] = self._button_touch_params[
                            control_path
                        ]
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
            if "Text" in args and args["Text"] is not None:
                args["Text"] = to_utf8_str(args["Text"])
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
        self._button_cb_kinds.clear()
        self._button_touch_params.clear()
        self._button_hover_params.clear()
        self._anim_callbacks.clear()
        self._anim_cb_names.clear()
        del self._view_binders[:]
        self._full_size_cache.clear()
        self._full_pos_cache.clear()
        self._max_size_cache.clear()
        self._min_size_cache.clear()
        self._stack_orientation_cache.clear()
        self._invalidate_dynamic_caches(include_bindings=True)
        self._size_locked.clear()
        self._layer_cache.clear()
        self._tracked_paths.clear()
        self._children_by_parent.clear()
