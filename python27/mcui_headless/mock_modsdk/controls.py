# -*- coding: utf-8 -*-
"""NetEase ModSDK ``BaseUIControl`` and all 11 typed control subclasses (Python 2.7).

Every method signature and multi-arity overload follows:
- ``docs/FFI_PROTOCOL.md``
- ``docs/spec_05_pyreact_and_assets.md`` (§1.2, §2.2)
- ``docs/spec_03_anim_sound_modsdk.md`` (§4, §5, §6)
"""

from ..compat import (
    join_control_path,
    normalize_control_path,
    to_py2_native,
    to_utf8_str,
)


# Allowed Bedrock control types per ModSDK `as*()` adapter.
# If `get_control_type` returns None (unknown/untyped mock), casting is permitted
# so permissive transports work seamlessly; if it returns a concrete type string
# (e.g. "panel" vs "scroll_view"), incompatible casts return None just like
# real NetEase MCPE (required by PyreactMC ScrollViewPrimitive._get_scroll_view!).
_ADAPTER_TYPES = {
    "label": frozenset(("label",)),
    "image": frozenset(("image",)),
    "button": frozenset(("button",)),
    "text_edit_box": frozenset(("edit_box", "text_edit_box", "input")),
    "slider": frozenset(("slider",)),
    "scroll_view": frozenset(("scroll_view",)),
    "switch_toggle": frozenset(("toggle",)),
    "input_panel": frozenset(("input_panel",)),
    "grid": frozenset(("grid", "stack_grid")),
    "stack_panel": frozenset(("stack_panel",)),
    "item_renderer": frozenset(
        ("custom", "item", "item_renderer", "inventory_item_renderer")
    ),
    "paper_doll": frozenset(
        (
            "custom",
            "paper_doll",
            "netease_paper_doll",
            "netease_paper_doll_renderer",
        )
    ),
}


def _to_rgb3(color):
    return [float(color[0]), float(color[1]), float(color[2])]


def _to_vec2(val):
    return [float(val[0]), float(val[1])]


class BaseUIControl(object):
    """Emulates NetEase ModSDK ``BaseUIControl`` backed by ``NativeBridge``."""

    def __init__(self, screen_node, path):
        self._screen = screen_node
        self._bridge = screen_node._bridge
        self._screen_id = screen_node._screen_id
        self._path = normalize_control_path(path)
        self.FullPath = self._path
        self._cached_type_name = None
        if self._path not in screen_node._tracked_paths:
            screen_node._track_path(self._path)

    def __repr__(self):
        return "<%s screen=%r path=%r>" % (
            self.__class__.__name__,
            self._screen_id,
            self._path,
        )

    def _call(self, op, **kwargs):
        return self._bridge.call(
            op, screen_id=self._screen_id, path=self._path, **kwargs
        )

    def _get_type_name(self):
        cached = self._cached_type_name
        if cached is not None:
            return cached
        type_cache = getattr(self._screen, "_control_type_cache", None)
        if type_cache is not None:
            cached = type_cache.get(self._path)
            if cached is not None:
                self._cached_type_name = cached
                return cached
        ctrl_type = self._bridge.get_control_type(self._screen_id, self._path)
        if ctrl_type is None:
            return None
        norm_type = to_utf8_str(ctrl_type).lower()
        self._cached_type_name = norm_type
        if type_cache is not None:
            type_cache[self._path] = norm_type
        return norm_type

    def _cast(self, adapter_key, cls):
        ctrl_type = self._get_type_name()
        if ctrl_type is not None:
            allowed = _ADAPTER_TYPES.get(adapter_key)
            if allowed is not None and ctrl_type not in allowed:
                return None
        inst = cls(self._screen, self._path)
        inst._cached_type_name = ctrl_type
        return inst

    # ---- Path & hierarchy ----

    def GetPath(self):
        return self._path

    def GetChildByPath(self, relPath):
        full_path = join_control_path(self._path, relPath)
        return self._screen.GetBaseUIControl(full_path)

    def GetChildByName(self, childName):
        return self.GetChildByPath(childName)

    # ---- Visibility & layer (all ModSDK arities) ----

    def SetVisible(self, visible, forceUpdate=True):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        vis = bool(visible)
        if scr._vis_cache.get(path) is vis:
            return True
        fu = bool(forceUpdate)
        ok = self._bridge.set_visible(self._screen_id, path, vis, fu)
        if ok:
            if fu:
                scr._invalidate_dynamic_caches(include_bindings=False, include_alpha=False)
            scr._vis_cache[path] = vis
        return ok

    def GetVisible(self):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        cached = scr._vis_cache.get(path)
        if cached is not None:
            return cached
        val = bool(self._bridge.get_visible(self._screen_id, path))
        scr._vis_cache[path] = val
        return val

    def SetLayer(self, layer, syncRefresh=True, forceUpdate=False):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        li = int(layer)
        if scr._layer_cache.get(path) == li:
            return True
        sr = bool(syncRefresh)
        fu = bool(forceUpdate)
        ok = self._bridge.set_layer(self._screen_id, path, li, sr, fu)
        if ok:
            if sr or fu:
                scr._invalidate_dynamic_caches(include_bindings=False, include_alpha=False)
            scr._layer_cache[path] = li
        return ok

    def GetLayer(self):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        cached = scr._layer_cache.get(path)
        if cached is not None:
            return cached
        val = int(self._bridge.get_layer(self._screen_id, path))
        scr._layer_cache[path] = val
        return val

    # ---- Geometry & layout ----

    def SetSize(self, size, resizeChildren=True):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        fw = float(size[0])
        fh = float(size[1])
        rc = bool(resizeChildren)
        wkey = (fw, fh, rc)
        cached = scr._size_written.get(path)
        if (
            cached is not None
            and cached[0] == wkey
            and scr._is_geom_entry_valid(path, cached[1])
        ):
            return True
        ok = self._bridge.set_size(self._screen_id, path, fw, fh, rc)
        if ok:
            seq = scr._bump_ancestor_geom(path)
            scr._size_written[path] = (wkey, seq)
            if not rc:
                scr._size_locked.add(path)
                scr._size_cache[path] = ((fw, fh), seq)
            elif path in scr._size_locked:
                scr._size_cache.pop(path, None)
            else:
                scr._size_cache[path] = ((fw, fh), seq)
        return ok

    def GetSize(self):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        cached = scr._size_cache.get(path)
        if cached is not None and scr._is_geom_entry_valid(path, cached[1]):
            return cached[0]
        val = self._bridge.get_size(self._screen_id, path)
        scr._size_cache[path] = (val, scr._geom_seq)
        return val

    def SetFullSize(self, axis, paramDict, relativeValue=None,
                    absoluteValue=None):
        axis_str = to_utf8_str(axis)
        if isinstance(paramDict, dict):
            follow_type = to_utf8_str(paramDict.get("followType", "none"))
            rel = float(paramDict.get("relativeValue", 0.0))
            abs_val = float(paramDict.get("absoluteValue", 0.0))
            fit = bool(paramDict.get("fit", False))
        else:
            follow_type = to_utf8_str(paramDict)
            rel = float(relativeValue) if relativeValue is not None else 0.0
            abs_val = float(absoluteValue) if absoluteValue is not None else 0.0
            fit = False
        self._screen._full_size_cache[(self._path, axis_str)] = {
            "fit": fit,
            "followType": follow_type,
            "relativeValue": rel,
            "absoluteValue": abs_val,
        }
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_full_size(
            self._screen_id,
            self._path,
            axis_str,
            follow_type,
            rel,
            abs_val,
            fit,
        )

    def GetFullSize(self, axis):
        axis_str = to_utf8_str(axis)
        cached = self._screen._full_size_cache.get((self._path, axis_str))
        if cached is not None:
            return dict(cached)
        w, h = self.GetSize()
        abs_val = w if axis_str == "x" else h
        return {
            "fit": False,
            "followType": "none",
            "relativeValue": 0.0,
            "absoluteValue": float(abs_val),
        }

    def SetMaxSize(self, size):
        fw = float(size[0])
        fh = float(size[1])
        self._screen._max_size_cache[self._path] = (fw, fh)
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_max_size(self._screen_id, self._path, fw, fh)

    def GetMaxSize(self):
        return self._screen._max_size_cache.get(self._path, (0.0, 0.0))

    def SetMinSize(self, size):
        fw = float(size[0])
        fh = float(size[1])
        self._screen._min_size_cache[self._path] = (fw, fh)
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_min_size(self._screen_id, self._path, fw, fh)

    def GetMinSize(self):
        return self._screen._min_size_cache.get(self._path, (0.0, 0.0))

    def SetPosition(self, pos):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        val = (float(pos[0]), float(pos[1]))
        cached = scr._pos_written.get(path)
        if (
            cached is not None
            and cached[0] == val
            and scr._is_geom_entry_valid(path, cached[1])
        ):
            return True
        ok = self._bridge.set_position(self._screen_id, path, val[0], val[1])
        if ok:
            seq = scr._bump_ancestor_geom(path)
            scr._pos_cache[path] = (val, seq)
            scr._pos_written[path] = (val, seq)
        return ok

    def GetPosition(self):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        cached = scr._pos_cache.get(path)
        if cached is not None and scr._is_geom_entry_valid(path, cached[1]):
            return cached[0]
        val = self._bridge.get_position(self._screen_id, path)
        scr._pos_cache[path] = (val, scr._geom_seq)
        return val

    def SetFullPosition(self, axis, paramDict, relativeValue=None,
                        absoluteValue=None):
        axis_str = to_utf8_str(axis)
        if isinstance(paramDict, dict):
            follow_type = to_utf8_str(paramDict.get("followType", "none"))
            rel = float(paramDict.get("relativeValue", 0.0))
            abs_val = float(paramDict.get("absoluteValue", 0.0))
        else:
            follow_type = to_utf8_str(paramDict)
            rel = float(relativeValue) if relativeValue is not None else 0.0
            abs_val = float(absoluteValue) if absoluteValue is not None else 0.0
        self._screen._full_pos_cache[(self._path, axis_str)] = {
            "followType": follow_type,
            "relativeValue": rel,
            "absoluteValue": abs_val,
        }
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_full_position(
            self._screen_id, self._path, axis_str, follow_type, rel, abs_val
        )

    def GetFullPosition(self, axis):
        axis_str = to_utf8_str(axis)
        cached = self._screen._full_pos_cache.get((self._path, axis_str))
        if cached is not None:
            return dict(cached)
        x, y = self.GetPosition()
        abs_val = x if axis_str == "x" else y
        return {
            "followType": "none",
            "relativeValue": 0.0,
            "absoluteValue": float(abs_val),
        }

    def GetGlobalPosition(self):
        return self._bridge.get_global_position(self._screen_id, self._path)

    def SetAnchorFrom(self, anchor):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_anchor_from(
            self._screen_id, self._path, to_utf8_str(anchor)
        )

    def SetAnchorTo(self, anchor):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_anchor_to(
            self._screen_id, self._path, to_utf8_str(anchor)
        )

    # ---- Clipping, alpha, touch, property bag ----

    def SetClipsChildren(self, clips):
        return self._bridge.set_clip_children(
            self._screen_id, self._path, bool(clips)
        )

    def GetClipsChildren(self):
        return bool(self._call("get_clips_children"))

    def SetClipOffset(self, offset):
        return self._bridge.set_clip_offset(
            self._screen_id, self._path, float(offset[0]), float(offset[1])
        )

    def GetClipOffset(self):
        val = self._call("get_clip_offset")
        if isinstance(val, (list, tuple)) and len(val) >= 2:
            return (float(val[0]), float(val[1]))
        return (0.0, 0.0)

    def SetAlpha(self, alpha):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        fa = float(alpha)
        if scr._alpha_cache.get(path) == fa:
            return True
        ok = self._bridge.set_alpha(self._screen_id, path, fa)
        if ok:
            scr._alpha_cache[path] = fa
        return ok

    def SetTouchEnable(self, enabled):
        # Button SetTouchEnable resets /default, /hover, /pressed visibility in Rust!
        self._screen._vis_cache.clear()
        return self._bridge.set_touch_enable(
            self._screen_id, self._path, bool(enabled)
        )

    def GetPropertyBag(self):
        bag = self._call("get_property_bag")
        if isinstance(bag, dict):
            return to_py2_native(bag)
        return {}

    def SetPropertyBag(self, bag):
        payload = {} if bag is None else to_py2_native(bag)
        self._screen._invalidate_dynamic_caches(include_bindings=True)
        return bool(self._call("set_property_bag", bag=payload))

    # ---- Animations (strict NetEase 3.11 public names) ----

    def resetAnimation(self):
        self._screen._invalidate_dynamic_caches(include_bindings=False)
        return bool(self._call("reset_animation"))

    def SetAnimation(self, propertyName, namespace, animName, autoPlay=False):
        full_name = "%s.%s" % (to_utf8_str(namespace), to_utf8_str(animName))
        ok = bool(self._call("add_property_anim", anim_name=full_name))
        if ok and autoPlay:
            self._screen._invalidate_dynamic_caches(include_bindings=False)
            self._call("play_property_anim", anim_name=to_utf8_str(propertyName))
        return ok

    def PlayAnimation(self, propertyName="all"):
        self._screen._invalidate_dynamic_caches(include_bindings=False)
        return bool(
            self._call("play_property_anim", anim_name=to_utf8_str(propertyName))
        )

    def PauseAnimation(self, propertyName="all"):
        return bool(
            self._call("pause_property_anim", anim_name=to_utf8_str(propertyName))
        )

    def StopAnimation(self, propertyName="all"):
        self._screen._invalidate_dynamic_caches(include_bindings=False)
        return bool(
            self._call("stop_property_anim", anim_name=to_utf8_str(propertyName))
        )

    def RemoveAnimation(self, propertyName="all"):
        return bool(
            self._call("remove_property_anim", anim_name=to_utf8_str(propertyName))
        )

    def SetAnimEndCallback(self, animName, callback):
        return self._screen._register_anim_callback(
            self._path, to_utf8_str(animName), callback
        )

    def RemoveAnimEndCallback(self, animName):
        return self._screen._unregister_anim_callback(
            self._path, to_utf8_str(animName)
        )

    def IsAnimEndCallbackRegistered(self, animName):
        return self._screen._is_anim_callback_registered(
            self._path, to_utf8_str(animName)
        )

    # ---- Type adapters ----

    def asLabel(self):
        return self._cast("label", LabelUIControl)

    def asImage(self):
        return self._cast("image", ImageUIControl)

    def asButton(self):
        return self._cast("button", ButtonUIControl)

    def asTextEditBox(self):
        return self._cast("text_edit_box", TextEditBoxUIControl)

    def asSlider(self):
        return self._cast("slider", SliderUIControl)

    def asScrollView(self):
        return self._cast("scroll_view", ScrollViewUIControl)

    def asSwitchToggle(self):
        return self._cast("switch_toggle", SwitchToggleUIControl)

    def asInputPanel(self):
        return self._cast("input_panel", InputPanelUIControl)

    def asGrid(self):
        return self._cast("grid", GridUIControl)

    def asStackPanel(self):
        return self._cast("stack_panel", StackPanelUIControl)

    def asItemRenderer(self):
        return self._cast("item_renderer", ItemRendererUIControl)

    def asNeteasePaperDoll(self):
        return self._cast("paper_doll", NeteasePaperDollUIControl)


class LabelUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``LabelUIControl``."""

    def SetText(self, text, syncSize=False):
        t = "" if text is None else to_utf8_str(text)
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_text(
            self._screen_id, self._path, t, bool(syncSize)
        )

    def GetText(self):
        val = self._call("get_text")
        return "" if val is None else to_utf8_str(val)

    def SetTextColor(self, color):
        return self._bridge.set_text_color(
            self._screen_id,
            self._path,
            float(color[0]),
            float(color[1]),
            float(color[2]),
        )

    def SetTextFontSize(self, scale):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_text_font_size(
            self._screen_id, self._path, float(scale)
        )

    def SetTextLinePadding(self, padding):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_text_line_padding(
            self._screen_id, self._path, float(padding)
        )

    def SetTextAlignment(self, alignment):
        return self._bridge.set_text_alignment(
            self._screen_id, self._path, to_utf8_str(alignment)
        )

    def EnableTextShadow(self):
        return self._bridge.set_text_shadow(self._screen_id, self._path, True)

    def DisableTextShadow(self):
        return self._bridge.set_text_shadow(self._screen_id, self._path, False)

    def SetTextFont(self, fontType):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_text_font(
            self._screen_id, self._path, to_utf8_str(fontType)
        )


class ImageUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ImageUIControl``."""

    def SetSprite(self, texturePath):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        tex = to_utf8_str(texturePath)
        if scr._sprite_cache.get(path) == tex:
            return True
        ok = self._bridge.set_sprite(self._screen_id, path, tex)
        if ok:
            scr._sprite_cache[path] = tex
        return ok

    def SetSpriteColor(self, color):
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        rgb = (float(color[0]), float(color[1]), float(color[2]))
        if scr._sprite_color_cache.get(path) == rgb:
            return True
        ok = self._bridge.set_sprite_color(
            self._screen_id,
            path,
            rgb[0],
            rgb[1],
            rgb[2],
        )
        if ok:
            scr._sprite_color_cache[path] = rgb
        return ok

    def SetSpriteUV(self, uv):
        return self._bridge.set_sprite_uv(
            self._screen_id, self._path, float(uv[0]), float(uv[1])
        )

    def SetSpriteUVSize(self, uvSize):
        return self._bridge.set_sprite_uv_size(
            self._screen_id, self._path, float(uvSize[0]), float(uvSize[1])
        )

    def SetRotatePivot(self, pivot):
        return self._bridge.set_rotate_pivot(
            self._screen_id, self._path, float(pivot[0]), float(pivot[1])
        )

    def GetRotatePivot(self):
        val = self._call("get_rotate_pivot")
        if isinstance(val, (list, tuple)) and len(val) >= 2:
            return (float(val[0]), float(val[1]))
        return (0.5, 0.5)

    def Rotate(self, deltaDeg):
        """Incremental rotation in degrees (matches ModSDK ``ImageUIControl.Rotate``)."""
        return self._bridge.rotate_sprite(
            self._screen_id, self._path, float(deltaDeg)
        )

    def GetRotateAngle(self):
        val = self._call("get_rotate_angle")
        return float(val) if val is not None else 0.0

    def SetSpriteGray(self, gray):
        return self._bridge.set_sprite_gray(
            self._screen_id, self._path, bool(gray)
        )

    def SetSpriteClipRatio(self, ratio):
        return self._bridge.set_sprite_clip_ratio(
            self._screen_id, self._path, float(ratio)
        )

    def SetClipDirection(self, direction):
        return self._bridge.set_clip_direction(
            self._screen_id, self._path, to_utf8_str(direction)
        )

    def SetImageAdaptionType(self, adaptionType, nineSliceData=None):
        """Set image adaption mode; ``nineSliceData`` is in ModSDK ``(L, R, T, B)`` order."""
        scr = self._screen
        scr._sync_bridge_gen()
        path = self._path
        mode = to_utf8_str(adaptionType)
        if nineSliceData is not None:
            ns_key = (
                float(nineSliceData[0]),
                float(nineSliceData[1]),
                float(nineSliceData[2]),
                float(nineSliceData[3]),
            )
        else:
            ns_key = None
        cache_val = (mode, ns_key)
        if scr._adaption_cache.get(path) == cache_val:
            return True
        ok = self._bridge.set_image_adaption_type(
            self._screen_id,
            path,
            mode,
            ns_key,
        )
        if ok:
            scr._adaption_cache[path] = cache_val
        return ok


class ButtonUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ButtonUIControl`` (strict NetEase 3.11 parity)."""

    def AddTouchEventParams(self, args=None):
        is_swallow = True
        if isinstance(args, dict) and "isSwallow" in args:
            is_swallow = bool(args["isSwallow"])
        self._screen._register_button_touch_params(self._path, args)
        return self._bridge.add_touch_event_params(
            self._screen_id, self._path, is_swallow
        )

    def AddHoverEventParams(self, args=None):
        # Real NetEase 3.11 `_addButtonHoverEventHandler` checks `self.mIsPC` (`platform == 0`)!
        ctx = self._screen._context
        is_pc = (ctx.platform == 0) if ctx is not None else True
        if not is_pc:
            return False
        self._screen._register_button_hover_params(self._path, args)
        return True

    def SetButtonTouchUpCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_touch_up", callback
        )

    def SetButtonTouchDownCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_touch_down", callback
        )

    def SetButtonTouchCancelCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_touch_cancel", callback
        )

    def SetButtonTouchMoveCallback(self, callback):
        # Real NetEase 3.11 ONLY stores the Python callback; it NEVER enables
        # `handle_button_move_event` or mutates C++ GestureComponent!
        self._screen._register_button_callback(
            self._path, "button_touch_move", callback
        )

    def SetButtonTouchMoveOutCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_touch_move_out", callback
        )

    def SetButtonTouchMoveInCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_touch_move_in", callback
        )

    def SetButtonScreenExitCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_screen_exit", callback
        )

    def SetButtonHoverInCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_hover_in", callback
        )

    def SetButtonHoverOutCallback(self, callback):
        self._screen._register_button_callback(
            self._path, "button_hover_out", callback
        )


class TextEditBoxUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``TextEditBoxUIControl``."""

    def SetEditText(self, text):
        t = "" if text is None else to_utf8_str(text)
        self._screen._vis_cache.clear()
        return bool(self._call("set_edit_text", text=t))

    def GetEditText(self):
        val = self._call("get_edit_text")
        return "" if val is None else to_utf8_str(val)

    def SetEditTextMaxLength(self, maxLength):
        return bool(
            self._call("set_edit_max_length", max_length=int(maxLength))
        )


class SliderUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``SliderUIControl``."""

    def SetSliderValue(self, value):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_slider_value(
            self._screen_id, self._path, float(value)
        )

    def GetSliderValue(self):
        return self._bridge.get_slider_value(self._screen_id, self._path)


class ScrollViewUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ScrollViewUIControl``."""

    def SetScrollViewPos(self, pos):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_scroll_pos(
            self._screen_id, self._path, float(pos)
        )

    def GetScrollViewPos(self):
        return self._bridge.get_scroll_pos(self._screen_id, self._path)

    def SetScrollViewPercentValue(self, percent):
        self._screen._invalidate_geometry_caches()
        return self._bridge.set_scroll_percent(
            self._screen_id, self._path, float(percent)
        )

    def GetScrollViewPercentValue(self):
        return self._bridge.get_scroll_percent(self._screen_id, self._path)

    def GetScrollViewContentPath(self):
        val = self._call("get_scroll_content_path")
        return to_utf8_str(val) if val is not None else None

    def GetScrollViewContentControl(self):
        path = self.GetScrollViewContentPath()
        if not path:
            return None
        return self._screen.GetBaseUIControl(path)


class SwitchToggleUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``SwitchToggleUIControl``."""

    def SetToggleState(self, checked):
        self._screen._vis_cache.clear()
        return self._bridge.set_toggle_state(
            self._screen_id, self._path, bool(checked)
        )

    def GetToggleState(self):
        return self._bridge.get_toggle_state(self._screen_id, self._path)


class InputPanelUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``InputPanelUIControl``."""

    def GetIsModal(self):
        return bool(self._call("get_input_modal"))

    def SetIsModal(self, isModal):
        return bool(self._call("set_input_modal", modal=bool(isModal)))

    def GetIsSwallow(self):
        return bool(self._call("get_input_swallow"))

    def SetIsSwallow(self, isSwallow):
        return bool(self._call("set_input_swallow", swallow=bool(isSwallow)))

    def GetOffsetDelta(self):
        val = self._call("get_offset_delta")
        if isinstance(val, (list, tuple)) and len(val) >= 2:
            return (float(val[0]), float(val[1]))
        return (0.0, 0.0)

    def SetOffsetDelta(self, offsetDelta):
        return bool(
            self._call(
                "set_offset_delta",
                delta=[float(offsetDelta[0]), float(offsetDelta[1])],
            )
        )

    def ResetDrag(self):
        return bool(self._call("reset_drag"))


class GridUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``GridUIControl``."""

    def SetGridDimension(self, dims):
        self._screen._invalidate_geometry_caches()
        self._screen._purge_descendant_caches(self._path)
        return bool(
            self._call(
                "set_grid_dimension", dims=[int(dims[0]), int(dims[1])]
            )
        )

    def GetGridItem(self, x, y):
        path = self._call("get_grid_item_path", x=int(x), y=int(y))
        if not path:
            return None
        return self._screen.GetBaseUIControl(to_utf8_str(path))


class StackPanelUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``StackPanelUIControl``."""

    def SetOrientation(self, orientation):
        orient_str = to_utf8_str(orientation)
        self._screen._invalidate_geometry_caches()
        ok = bool(self._call("set_stack_orientation", orientation=orient_str))
        if ok:
            self._screen._stack_orientation_cache[self._path] = orient_str
        return ok

    def GetOrientation(self):
        val = self._call("get_stack_orientation")
        if val is not None:
            return to_utf8_str(val)
        return self._screen._stack_orientation_cache.get(self._path, "vertical")


class ItemRendererUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ItemRendererUIControl``."""

    def SetUiItem(self, itemName, auxValue=0, isEnchanted=False, userData=None):
        kwargs = {
            "item_name": to_utf8_str(itemName),
            "aux": int(auxValue),
            "is_enchanted": bool(isEnchanted),
        }
        if userData is not None:
            kwargs["user_data"] = to_py2_native(userData)
        return bool(self._call("set_custom_item", **kwargs))


class NeteasePaperDollUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``NeteasePaperDollUIControl``."""

    def RenderEntity(self, params):
        return bool(
            self._call(
                "set_custom_paper_doll",
                render_type="entity",
                params={} if params is None else to_py2_native(params),
            )
        )

    def RenderSkeletonModel(self, params):
        return bool(
            self._call(
                "set_custom_paper_doll",
                render_type="skeleton",
                params={} if params is None else to_py2_native(params),
            )
        )

    def RenderBlockGeometryModel(self, params):
        return bool(
            self._call(
                "set_custom_paper_doll",
                render_type="block_geometry",
                params={} if params is None else to_py2_native(params),
            )
        )

    def GetModelId(self):
        return -1
