# -*- coding: utf-8 -*-
"""``ModSDKContext``, ``mod.common.mod.Mod``, and ``mod.client.extraClientApi`` (Python 2.7)."""

import types

from ..compat import to_json_utf8, to_utf8_str
from .binder import ViewBinder, ViewRequest
from .client_system import ClientSystem, EventBus
from .components import EngineCompFactory
from .screen_node import ScreenNode


ENGINE_NAMESPACE = "Minecraft"
ENGINE_SYSTEM_NAME = "Engine"


def _resolve_class(cls_or_path):
    """Resolve a dotted Python class path string or return a class directly."""
    if not isinstance(cls_or_path, basestring):
        return cls_or_path
    path = to_utf8_str(cls_or_path)
    if "." not in path:
        raise ImportError("Expected dotted class path, got: %r" % (path,))
    mod_name, attr_name = path.rsplit(".", 1)
    module = __import__(mod_name, fromlist=[attr_name])
    return getattr(module, attr_name)


class Mod(object):
    """Drop-in replacement for ``mod.common.mod.Mod`` decorators."""

    @staticmethod
    def Binding(name=None, version=None):
        def _decorator(cls):
            cls._mod_name = to_utf8_str(name) if name is not None else cls.__name__
            cls._mod_version = to_utf8_str(version) if version is not None else "0.0.0"
            return cls

        return _decorator

    @staticmethod
    def InitClient(func=None):
        def _mark(fn):
            fn._mod_init_client = True
            return fn

        if callable(func):
            return _mark(func)
        return _mark

    @staticmethod
    def DestroyClient(func=None):
        def _mark(fn):
            fn._mod_destroy_client = True
            return fn

        if callable(func):
            return _mark(func)
        return _mark

    @staticmethod
    def InitServer(func=None):
        def _mark(fn):
            fn._mod_init_server = True
            return fn

        if callable(func):
            return _mark(func)
        return _mark

    @staticmethod
    def DestroyServer(func=None):
        def _mark(fn):
            fn._mod_destroy_server = True
            return fn

        if callable(func):
            return _mark(func)
        return _mark


class ModSDKContext(object):
    """Holds all runtime ModSDK state for a single ``HeadlessSession``."""

    def __init__(self, bridge, platform=0, touch_mode=False, fps=60.0,
                 level_id="headless_level", local_player_id="-1"):
        self.bridge = bridge
        self.event_bus = EventBus()
        self.platform = int(platform)
        self.touch_mode = bool(touch_mode)
        self.fps = float(fps)
        self.level_id = to_utf8_str(level_id)
        self.local_player_id = to_utf8_str(local_player_id)
        self.clipboard = ""
        self.hud_hidden = False

        self._registered_uis = {}  # (ns, ui_name) -> (cls_or_path, screen_def)
        self._screens_by_id = {}  # screen_id -> ScreenNode
        self._push_stack = []  # bottom -> top push ScreenNode instances
        self._hud_screens = []  # CreateUI(..., {"isHud": 1})
        self._overlay_screens = []  # CreateUI(..., non-HUD)
        self._systems = {}  # (ns, sys_name) -> ClientSystem
        self._pending_screen_init = None
        self._screen_seq = 0
        self._screen_info_cache = None
        self._screen_info_gen = -1

    def get_screen_info(self):
        """Return cached screen info, querying native engine only after viewport/engine changes."""
        bridge_gen = getattr(self.bridge, "_viewport_gen", None)
        if (
            self._screen_info_cache is not None
            and self._screen_info_gen == bridge_gen
        ):
            return self._screen_info_cache
        info = self.bridge.call("get_screen_info")
        if not isinstance(info, dict):
            return {
                "phys_size": [1920.0, 1020.0],
                "logical_size": [480.0, 255.0],
                "gui_scale": 4.0,
            }
        self._screen_info_cache = info
        self._screen_info_gen = getattr(self.bridge, "_viewport_gen", None)
        return info

    def invalidate_screen_info_cache(self):
        """Invalidate cached ``get_screen_info`` snapshot."""
        self._screen_info_cache = None
        self._screen_info_gen = -1

    def invalidate_all_screen_caches(self, include_bindings=False):
        """Invalidate cached control geometry/visibility/alpha on all live screens."""
        for screen in list(self._screens_by_id.itervalues()):
            if not getattr(screen, "_removed", False):
                screen._invalidate_dynamic_caches(include_bindings=include_bindings)

    def _default_env_vars(self):
        return {
            "$touch": bool(self.touch_mode),
            "$desktop_screen": not bool(self.touch_mode),
            "$pocket_screen": bool(self.touch_mode),
            "$win10_edition": self.platform == 0,
            "$is_netease": True,
        }

    def _alloc_screen_id(self, ui_name):
        base = to_utf8_str(ui_name)
        if base not in self._screens_by_id:
            return base
        self._screen_seq += 1
        return "%s#%d" % (base, self._screen_seq)

    @staticmethod
    def _short_screen_name(screen_def, ui_name):
        sdef = to_utf8_str(screen_def) if screen_def else ""
        if "." in sdef:
            return sdef.rsplit(".", 1)[1]
        return sdef or to_utf8_str(ui_name)

    def consume_pending_screen_init(self):
        pending = self._pending_screen_init
        self._pending_screen_init = None
        return pending

    # ---- UI Registration & Screen Stack ----

    def register_ui(self, namespace, ui_name, cls_path, screen_def):
        ns = to_utf8_str(namespace)
        name = to_utf8_str(ui_name)
        sdef = to_utf8_str(screen_def)
        cls_ref = (
            to_utf8_str(cls_path)
            if isinstance(cls_path, basestring)
            else cls_path
        )
        self._registered_uis[(ns, name)] = (cls_ref, sdef)
        return True

    def create_ui(self, namespace, ui_name, create_params=None):
        ns = to_utf8_str(namespace)
        name = to_utf8_str(ui_name)
        reg = self._registered_uis.get((ns, name))
        if reg is None:
            return None
        cls_ref, screen_def = reg
        cls = _resolve_class(cls_ref)

        is_hud = (
            bool(create_params.get("isHud"))
            if isinstance(create_params, dict)
            else False
        )
        screen_id = self._alloc_screen_id(name)
        short_name = self._short_screen_name(screen_def, name)

        self.bridge.call(
            "create_screen",
            screen_id=screen_id,
            screen_def=screen_def,
            is_hud=is_hud,
            push=False,
            env_vars=self._default_env_vars(),
        )

        self._pending_screen_init = {
            "screen_id": screen_id,
            "screen_def": screen_def,
            "screen_name": short_name,
            "is_hud": is_hud,
        }
        try:
            screen = cls(ns, name, create_params)
        finally:
            self._pending_screen_init = None

        self._screens_by_id[screen_id] = screen
        if is_hud:
            self._hud_screens.append(screen)
        else:
            self._overlay_screens.append(screen)
        screen.Create()
        return screen

    def push_screen(self, namespace, ui_name, create_params=None):
        ns = to_utf8_str(namespace)
        name = to_utf8_str(ui_name)
        reg = self._registered_uis.get((ns, name))
        if reg is None:
            return None
        cls_ref, screen_def = reg
        cls = _resolve_class(cls_ref)

        prev_top = self._push_stack[-1] if self._push_stack else None
        screen_id = self._alloc_screen_id(name)
        short_name = self._short_screen_name(screen_def, name)

        self.bridge.call(
            "create_screen",
            screen_id=screen_id,
            screen_def=screen_def,
            is_hud=False,
            push=True,
            env_vars=self._default_env_vars(),
        )

        if prev_top is not None:
            prev_top.OnDeactive()

        self._pending_screen_init = {
            "screen_id": screen_id,
            "screen_def": screen_def,
            "screen_name": short_name,
            "is_hud": False,
        }
        try:
            screen = cls(ns, name, create_params)
        finally:
            self._pending_screen_init = None

        # Push onto stack BEFORE Create() so navigator._screen_ready() inside
        # Create() sees GetTopScreen() is screen and GetTopUI() matches slot!
        self._push_stack.append(screen)
        self._screens_by_id[screen_id] = screen

        screen.Create()
        if self._push_stack and self._push_stack[-1] is screen:
            screen.OnActive()
        return screen

    def pop_top_ui(self):
        if not self._push_stack:
            return False
        top = self._push_stack.pop()
        self._screens_by_id.pop(top._screen_id, None)

        self.bridge.call("pop_screen", screen_id=top._screen_id)

        try:
            top.OnDeactive()
        finally:
            try:
                top.Destroy()
            finally:
                top._removed = True
                top._clear_internal_state()

        self.event_bus.emit(
            ENGINE_NAMESPACE,
            ENGINE_SYSTEM_NAME,
            "PopScreenAfterClientEvent",
            {
                "screenName": top.screen_name,
                "screenDef": top._screen_def,
                "uiName": top.name,
            },
        )

        if self._push_stack:
            self._push_stack[-1].OnActive()
        return True

    def remove_screen(self, screen):
        if screen is None or getattr(screen, "_removed", False):
            return False
        if self._push_stack and self._push_stack[-1] is screen:
            return self.pop_top_ui()

        found = False
        for lst in (self._push_stack, self._hud_screens, self._overlay_screens):
            if screen in lst:
                lst.remove(screen)
                found = True
        if screen._screen_id in self._screens_by_id:
            self._screens_by_id.pop(screen._screen_id, None)
            found = True
        if not found:
            return False

        self.bridge.call("remove_screen", screen_id=screen._screen_id)
        try:
            screen.Destroy()
        finally:
            screen._removed = True
            screen._clear_internal_state()
        return True

    def get_top_ui(self):
        if not self._push_stack:
            return None
        return self._push_stack[-1].screen_name

    def get_top_screen(self):
        if not self._push_stack:
            return None
        return self._push_stack[-1]

    def get_ui(self, namespace, ui_name):
        ns = to_utf8_str(namespace)
        name = to_utf8_str(ui_name)
        for lst in (reversed(self._push_stack), reversed(self._overlay_screens),
                    reversed(self._hud_screens)):
            for scr in lst:
                if scr.namespace == ns and scr.name == name:
                    return scr
        return None

    def active_screen_id(self):
        top = self.get_top_screen()
        if top is not None:
            return top._screen_id
        if self._overlay_screens:
            return self._overlay_screens[-1]._screen_id
        if self._hud_screens:
            return self._hud_screens[-1]._screen_id
        return None

    # ---- ClientSystem registry ----

    def register_system(self, namespace, system_name, cls_path):
        ns = to_utf8_str(namespace)
        sname = to_utf8_str(system_name)
        cls = _resolve_class(cls_path)
        inst = cls(ns, sname)
        self._systems[(ns, sname)] = inst
        return inst

    def get_system(self, namespace, system_name):
        return self._systems.get(
            (to_utf8_str(namespace), to_utf8_str(system_name))
        )

    # ---- Frame update & native event dispatch ----

    def update_active_screens(self):
        for screen in list(self._hud_screens):
            if not screen._removed:
                screen.Update()
        for screen in list(self._overlay_screens):
            if not screen._removed:
                screen.Update()
        top = self.get_top_screen()
        if top is not None and not top._removed:
            top.Update()

    def dispatch_native_events(self, events):
        if not events:
            return []
        dispatched = []
        for event in events:
            if not isinstance(event, dict):
                continue
            sid = event.get("screen_id")
            if sid:
                screen = self._screens_by_id.get(to_utf8_str(sid))
            else:
                screen = self.get_top_screen()
            if screen is not None and not screen._removed:
                screen._dispatch_native_event(event)
                dispatched.append(event)
        return dispatched

    def destroy_all(self):
        # Tear down push screens top-down without emitting PopScreenAfterClientEvent
        # during shutdown so cleanup never triggers new navigator transitions.
        while self._push_stack:
            screen = self._push_stack.pop()
            self._screens_by_id.pop(screen._screen_id, None)
            try:
                if self.bridge.is_open:
                    self.bridge.call("remove_screen", screen_id=screen._screen_id)
            except Exception:
                pass
            try:
                screen.Destroy()
            except Exception:
                pass
            screen._removed = True
            screen._clear_internal_state()

        for lst in (self._overlay_screens, self._hud_screens):
            while lst:
                screen = lst.pop()
                self._screens_by_id.pop(screen._screen_id, None)
                try:
                    if self.bridge.is_open:
                        self.bridge.call(
                            "remove_screen", screen_id=screen._screen_id
                        )
                except Exception:
                    pass
                try:
                    screen.Destroy()
                except Exception:
                    pass
                screen._removed = True
                screen._clear_internal_state()

        for sys_inst in list(self._systems.itervalues()):
            try:
                sys_inst.Destroy()
            except Exception:
                pass
        self._systems.clear()
        self.event_bus.clear()
        self.invalidate_screen_info_cache()


def build_extra_client_api_module(get_context):
    """Construct a synthetic ``mod.client.extraClientApi`` module bound to ``get_context``."""
    mod_api = types.ModuleType("mod.client.extraClientApi")

    def _ctx():
        ctx = get_context()
        if ctx is None:
            raise RuntimeError(
                "MockModSDK is not installed or has no active HeadlessSession"
            )
        return ctx

    def GetScreenNodeCls():
        return ScreenNode

    def GetViewBinderCls():
        return ViewBinder

    def GetViewViewRequestCls():
        return ViewRequest

    def GetClientSystemCls():
        return ClientSystem

    def GetEngineNamespace():
        return ENGINE_NAMESPACE

    def GetEngineSystemName():
        return ENGINE_SYSTEM_NAME

    def GetLevelId():
        return _ctx().level_id

    def GetLocalPlayerId():
        return _ctx().local_player_id

    def GetTouchPos():
        pos = _ctx().bridge.call("get_touch_pos")
        if isinstance(pos, (list, tuple)) and len(pos) >= 2:
            return (float(pos[0]), float(pos[1]))
        return (0.0, 0.0)

    def GetEngineCompFactory():
        return EngineCompFactory(_ctx())

    def RegisterUI(namespace, uiName, clsPath, screenDef):
        return _ctx().register_ui(namespace, uiName, clsPath, screenDef)

    def CreateUI(namespace, uiName, createParams=None):
        return _ctx().create_ui(namespace, uiName, createParams)

    def PushScreen(namespace, uiName, createParams=None):
        return _ctx().push_screen(namespace, uiName, createParams)

    def PopTopUI():
        return _ctx().pop_top_ui()

    def GetTopUI():
        return _ctx().get_top_ui()

    def GetTopScreen():
        return _ctx().get_top_screen()

    def GetUI(namespace, uiName):
        return _ctx().get_ui(namespace, uiName)

    def RegisterSystem(namespace, systemName, clsPath):
        return _ctx().register_system(namespace, systemName, clsPath)

    def GetSystem(namespace, systemName):
        return _ctx().get_system(namespace, systemName)

    def GetPlatform():
        return _ctx().platform

    def IsTouchWithMouse():
        ctx = _ctx()
        return bool(ctx.touch_mode and ctx.platform == 0)

    def HideHudGUI(hide):
        _ctx().hud_hidden = bool(hide)
        return True

    def RegisterUIAnimations(data, override=True):
        if isinstance(data, dict):
            json_str = to_json_utf8(data)
        else:
            json_str = to_utf8_str(data)
        return bool(
            _ctx().bridge.call(
                "register_ui_animations",
                json_str=json_str,
                overwrite=bool(override),
            )
        )

    exports = {
        "GetScreenNodeCls": GetScreenNodeCls,
        "GetViewBinderCls": GetViewBinderCls,
        "GetViewViewRequestCls": GetViewViewRequestCls,
        "GetClientSystemCls": GetClientSystemCls,
        "GetEngineNamespace": GetEngineNamespace,
        "GetEngineSystemName": GetEngineSystemName,
        "GetLevelId": GetLevelId,
        "GetLocalPlayerId": GetLocalPlayerId,
        "GetTouchPos": GetTouchPos,
        "GetEngineCompFactory": GetEngineCompFactory,
        "RegisterUI": RegisterUI,
        "CreateUI": CreateUI,
        "PushScreen": PushScreen,
        "PopTopUI": PopTopUI,
        "GetTopUI": GetTopUI,
        "GetTopScreen": GetTopScreen,
        "GetUI": GetUI,
        "RegisterSystem": RegisterSystem,
        "GetSystem": GetSystem,
        "GetPlatform": GetPlatform,
        "IsTouchWithMouse": IsTouchWithMouse,
        "HideHudGUI": HideHudGUI,
        "RegisterUIAnimations": RegisterUIAnimations,
    }
    for name, fn in exports.iteritems():
        setattr(mod_api, name, fn)
    return mod_api
