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
    "toggle": frozenset(("toggle",)),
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
        ctrl_type = self._call("get_control_type")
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

    def GetName(self):
        if self._path == "/":
            return ""
        return self._path.rsplit("/", 1)[-1]

    def GetChildByPath(self, relPath):
        full_path = join_control_path(self._path, relPath)
        return self._screen.GetBaseUIControl(full_path)

    def GetChildByName(self, childName):
        return self.GetChildByPath(childName)

    def GetChildren(self):
        names = self._call("get_children_names")
        if not names:
            return []
        result = []
        for name in names:
            child_path = join_control_path(self._path, name)
            ctrl = self._screen.GetBaseUIControl(child_path)
            if ctrl is not None:
                result.append(ctrl)
        return result

    # ---- Visibility & layer (all ModSDK arities) ----

    def SetVisible(self, visible, forceUpdate=True):
        return self._bridge.set_visible(
            self._screen_id, self._path, bool(visible), bool(forceUpdate)
        )

    def GetVisible(self):
        return self._bridge.get_visible(self._screen_id, self._path)

    def SetLayer(self, layer, syncRefresh=True, forceUpdate=True):
        return bool(
            self._call(
                "set_layer",
                layer=int(layer),
                sync_refresh=bool(syncRefresh),
                force_update=bool(forceUpdate),
            )
        )

    def GetLayer(self):
        val = self._call("get_layer")
        return int(val) if val is not None else 0

    # ---- Geometry & layout ----

    def SetSize(self, size, resizeChildren=True):
        return self._bridge.set_size(
            self._screen_id,
            self._path,
            float(size[0]),
            float(size[1]),
            bool(resizeChildren),
        )

    def GetSize(self):
        return self._bridge.get_size(self._screen_id, self._path)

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
        return bool(
            self._call(
                "set_full_size",
                axis=axis_str,
                follow_type=follow_type,
                relative_value=rel,
                absolute_value=abs_val,
            )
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
        vec = _to_vec2(size)
        self._screen._max_size_cache[self._path] = (vec[0], vec[1])
        return bool(self._call("set_max_size", size=vec))

    def GetMaxSize(self):
        return self._screen._max_size_cache.get(self._path, (0.0, 0.0))

    def SetMinSize(self, size):
        vec = _to_vec2(size)
        self._screen._min_size_cache[self._path] = (vec[0], vec[1])
        return bool(self._call("set_min_size", size=vec))

    def GetMinSize(self):
        return self._screen._min_size_cache.get(self._path, (0.0, 0.0))

    def SetPosition(self, pos):
        return self._bridge.set_position(
            self._screen_id, self._path, float(pos[0]), float(pos[1])
        )

    def GetPosition(self):
        return self._bridge.get_position(self._screen_id, self._path)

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
        return bool(
            self._call(
                "set_full_position",
                axis=axis_str,
                follow_type=follow_type,
                relative_value=rel,
                absolute_value=abs_val,
            )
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
        return bool(self._call("set_anchor_from", anchor=to_utf8_str(anchor)))

    def SetAnchorTo(self, anchor):
        return bool(self._call("set_anchor_to", anchor=to_utf8_str(anchor)))

    # ---- Clipping, alpha, touch, property bag ----

    def SetClipChildren(self, clips):
        return bool(self._call("set_clip_children", clips=bool(clips)))

    def SetClipOffset(self, offset):
        return bool(self._call("set_clip_offset", offset=_to_vec2(offset)))

    def SetAlpha(self, alpha):
        return self._bridge.set_alpha(
            self._screen_id, self._path, float(alpha)
        )

    def GetAlpha(self):
        val = self._call("get_alpha")
        return float(val) if val is not None else 1.0

    def SetTouchEnable(self, enabled):
        return bool(self._call("set_touch_enable", enabled=bool(enabled)))

    def GetPropertyBag(self):
        bag = self._call("get_property_bag")
        if isinstance(bag, dict):
            return to_py2_native(bag)
        return {}

    def SetPropertyBag(self, bag):
        payload = {} if bag is None else to_py2_native(bag)
        return bool(self._call("set_property_bag", bag=payload))

    # ---- Animations & sound cancellation ----

    def ResetAnimation(self):
        return bool(self._call("reset_animation"))

    def AddPropertyAnimation(self, animName):
        return bool(
            self._call("add_property_anim", anim_name=to_utf8_str(animName))
        )

    def SetAnimation(self, propertyName, namespace, animName, autoPlay=False):
        full_name = "%s.%s" % (to_utf8_str(namespace), to_utf8_str(animName))
        ok = bool(self._call("add_property_anim", anim_name=full_name))
        if ok and autoPlay:
            self._call("play_property_anim", anim_name=to_utf8_str(propertyName))
        return ok

    def PlayPropertyAnimation(self, animName="all"):
        return bool(
            self._call("play_property_anim", anim_name=to_utf8_str(animName))
        )

    def PlayAnimation(self, propertyName="all"):
        return self.PlayPropertyAnimation(propertyName)

    def PausePropertyAnimation(self, animName="all"):
        return bool(
            self._call("pause_property_anim", anim_name=to_utf8_str(animName))
        )

    def PauseAnimation(self, propertyName="all"):
        return self.PausePropertyAnimation(propertyName)

    def StopPropertyAnimation(self, animName="all"):
        return bool(
            self._call("stop_property_anim", anim_name=to_utf8_str(animName))
        )

    def StopAnimation(self, propertyName="all"):
        return self.StopPropertyAnimation(propertyName)

    def RemovePropertyAnimation(self, animName="all"):
        return bool(
            self._call("remove_property_anim", anim_name=to_utf8_str(animName))
        )

    def RemoveAnimation(self, propertyName="all"):
        return self.RemovePropertyAnimation(propertyName)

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

    def SetUiSoundCancel(self):
        return bool(self._call("set_ui_sound_cancel"))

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

    def asToggle(self):
        return self._cast("toggle", ToggleUIControl)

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
        return self._call("set_text", text=t, sync_size=bool(syncSize))

    def GetText(self):
        val = self._call("get_text")
        return "" if val is None else to_utf8_str(val)

    def SetTextColor(self, color):
        return bool(self._call("set_text_color", color=_to_rgb3(color)))

    def SetTextFontSize(self, scale):
        return bool(self._call("set_text_font_size", scale=float(scale)))

    def SetTextLinePadding(self, padding):
        return bool(
            self._call("set_text_line_padding", padding=float(padding))
        )

    def SetTextAlignment(self, alignment):
        return bool(
            self._call("set_text_alignment", alignment=to_utf8_str(alignment))
        )

    def EnableTextShadow(self):
        return bool(self._call("set_text_shadow", enabled=True))

    def DisableTextShadow(self):
        return bool(self._call("set_text_shadow", enabled=False))

    def SetTextFont(self, fontType):
        return bool(
            self._call("set_text_font", font_type=to_utf8_str(fontType))
        )


class ImageUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ImageUIControl``."""

    def SetSprite(self, texturePath):
        return bool(
            self._call("set_sprite", texture=to_utf8_str(texturePath))
        )

    def SetSpriteColor(self, color):
        return bool(self._call("set_sprite_color", color=_to_rgb3(color)))

    def SetSpriteUV(self, uv):
        return bool(self._call("set_sprite_uv", uv=_to_vec2(uv)))

    def SetSpriteUVSize(self, uvSize):
        return bool(self._call("set_sprite_uv_size", uv_size=_to_vec2(uvSize)))

    def SetRotatePivot(self, pivot):
        return bool(self._call("set_rotate_pivot", pivot=_to_vec2(pivot)))

    def Rotate(self, deltaDeg):
        """Incremental rotation in degrees (matches ModSDK ``ImageUIControl.Rotate``)."""
        return bool(self._call("rotate_sprite", delta_deg=float(deltaDeg)))

    def SetRotateAngle(self, angleDeg):
        """Absolute rotation in degrees."""
        return bool(self._call("set_rotate_angle", angle_deg=float(angleDeg)))

    def SetSpriteGray(self, gray):
        return bool(self._call("set_sprite_gray", gray=bool(gray)))

    def SetSpriteClipRatio(self, ratio):
        return bool(self._call("set_sprite_clip_ratio", ratio=float(ratio)))

    def SetClipDirection(self, direction):
        return bool(
            self._call("set_clip_direction", direction=to_utf8_str(direction))
        )

    def SetImageAdaptionType(self, adaptionType, nineSliceData=None):
        """Set image adaption mode; ``nineSliceData`` is in ModSDK ``(L, R, T, B)`` order."""
        kwargs = {"adaption_type": to_utf8_str(adaptionType)}
        if nineSliceData is not None:
            kwargs["nine_slice_data"] = [
                float(nineSliceData[0]),
                float(nineSliceData[1]),
                float(nineSliceData[2]),
                float(nineSliceData[3]),
            ]
        return bool(self._call("set_image_adaption_type", **kwargs))


class ButtonUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ButtonUIControl``."""

    def AddTouchEventParams(self, params=None):
        is_swallow = True
        if isinstance(params, dict) and "isSwallow" in params:
            is_swallow = bool(params["isSwallow"])
        return bool(self._call("add_touch_event_params", is_swallow=is_swallow))

    def AddHoverEventParams(self):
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
        return bool(self._call("set_slider_value", value=float(value)))

    def GetSliderValue(self):
        val = self._call("get_slider_value")
        return float(val) if val is not None else 0.0


class ScrollViewUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ScrollViewUIControl``."""

    def SetScrollViewPos(self, pos):
        return bool(self._call("set_scroll_pos", pos=float(pos)))

    def GetScrollViewPos(self):
        val = self._call("get_scroll_pos")
        return float(val) if val is not None else 0.0

    def SetScrollViewPercentValue(self, percent):
        return bool(self._call("set_scroll_percent", percent=float(percent)))

    def GetScrollViewPercentValue(self):
        val = self._call("get_scroll_percent")
        return float(val) if val is not None else 0.0

    def GetScrollViewContentPath(self):
        val = self._call("get_scroll_content_path")
        return to_utf8_str(val) if val is not None else None

    def GetScrollViewContentControl(self):
        path = self.GetScrollViewContentPath()
        if not path:
            return None
        return self._screen.GetBaseUIControl(path)


class ToggleUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``ToggleUIControl``."""

    def SetToggleState(self, checked):
        return bool(self._call("set_toggle_state", checked=bool(checked)))

    def GetToggleState(self):
        return bool(self._call("get_toggle_state"))


class GridUIControl(BaseUIControl):
    """Emulates NetEase ModSDK ``GridUIControl``."""

    def SetGridDimension(self, dims):
        self._screen._purge_descendant_caches(self._path)
        return bool(
            self._call(
                "set_grid_dimension", dims=[int(dims[0]), int(dims[1])]
            )
        )

    def SetStackGridItemCount(self, count):
        self._screen._purge_descendant_caches(self._path)
        return bool(
            self._call("set_stack_grid_item_count", count=int(count))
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
