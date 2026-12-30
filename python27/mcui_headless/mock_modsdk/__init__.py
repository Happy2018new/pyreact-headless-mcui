# -*- coding: utf-8 -*-
"""Drop-in NetEase ModSDK module hierarchy installer for Python 2.7."""

import sys
import types

from .binder import ViewBinder, ViewRequest
from .client_system import ClientSystem, EventBus
from .components import (
    ActorMotionComponent,
    CustomAudioComponent,
    EngineCompFactory,
    GameComponent,
)
from .controls import (
    BaseUIControl,
    ButtonUIControl,
    GridUIControl,
    ImageUIControl,
    InputPanelUIControl,
    ItemRendererUIControl,
    LabelUIControl,
    NeteasePaperDollUIControl,
    ScrollViewUIControl,
    SliderUIControl,
    StackPanelUIControl,
    SwitchToggleUIControl,
    TextEditBoxUIControl,
)
from .extra_client_api import (
    ENGINE_NAMESPACE,
    ENGINE_SYSTEM_NAME,
    Mod,
    ModSDKContext,
    build_extra_client_api_module,
)
from .screen_node import ScreenNode


_MOD_KEYS = (
    "mod",
    "mod.common",
    "mod.common.mod",
    "mod.client",
    "mod.client.extraClientApi",
)
_SENTINEL = object()

_ACTIVE_CONTEXT = [None]
_SAVED_MODULES = [None]


def get_active_context():
    """Return the currently installed ``ModSDKContext`` (or ``None``)."""
    return _ACTIVE_CONTEXT[0]


def _extract_context(session_or_context):
    if isinstance(session_or_context, ModSDKContext):
        return session_or_context
    ctx = getattr(session_or_context, "context", None)
    if isinstance(ctx, ModSDKContext):
        return ctx
    ctx = getattr(session_or_context, "_context", None)
    if isinstance(ctx, ModSDKContext):
        return ctx
    raise TypeError(
        "install_mock_modsdk expects a HeadlessSession or ModSDKContext, got %r"
        % (session_or_context,)
    )


def install_mock_modsdk(session):
    """Install drop-in ``mod.*`` modules into ``sys.modules`` bound to ``session``.

    Restorable cleanly via ``uninstall_mock_modsdk()``.
    """
    ctx = _extract_context(session)

    if _SAVED_MODULES[0] is None:
        snapshot = {}
        for key in _MOD_KEYS:
            snapshot[key] = sys.modules.get(key, _SENTINEL)
        _SAVED_MODULES[0] = snapshot

    _ACTIVE_CONTEXT[0] = ctx
    ScreenNode._context_provider = staticmethod(get_active_context)
    ClientSystem._context_provider = staticmethod(get_active_context)

    mod_pkg = types.ModuleType("mod")
    mod_pkg.__path__ = []
    mod_common = types.ModuleType("mod.common")
    mod_common.__path__ = []
    mod_common_mod = types.ModuleType("mod.common.mod")
    mod_common_mod.Mod = Mod
    mod_client = types.ModuleType("mod.client")
    mod_client.__path__ = []
    extra_api = build_extra_client_api_module(get_active_context)

    mod_pkg.common = mod_common
    mod_common.mod = mod_common_mod
    mod_pkg.client = mod_client
    mod_client.extraClientApi = extra_api

    sys.modules["mod"] = mod_pkg
    sys.modules["mod.common"] = mod_common
    sys.modules["mod.common.mod"] = mod_common_mod
    sys.modules["mod.client"] = mod_client
    sys.modules["mod.client.extraClientApi"] = extra_api
    return extra_api


def uninstall_mock_modsdk():
    """Restore ``sys.modules`` to its exact pre-install state and clear active context."""
    _ACTIVE_CONTEXT[0] = None
    ScreenNode._context_provider = None
    ClientSystem._context_provider = None

    snapshot = _SAVED_MODULES[0]
    _SAVED_MODULES[0] = None
    if snapshot is None:
        return
    for key, prev_mod in snapshot.iteritems():
        if prev_mod is _SENTINEL:
            sys.modules.pop(key, None)
        else:
            sys.modules[key] = prev_mod


__all__ = [
    "ENGINE_NAMESPACE",
    "ENGINE_SYSTEM_NAME",
    "EventBus",
    "ClientSystem",
    "EngineCompFactory",
    "GameComponent",
    "CustomAudioComponent",
    "ActorMotionComponent",
    "ViewBinder",
    "ViewRequest",
    "Mod",
    "ModSDKContext",
    "ScreenNode",
    "BaseUIControl",
    "LabelUIControl",
    "ImageUIControl",
    "ButtonUIControl",
    "TextEditBoxUIControl",
    "SliderUIControl",
    "ScrollViewUIControl",
    "SwitchToggleUIControl",
    "InputPanelUIControl",
    "GridUIControl",
    "StackPanelUIControl",
    "ItemRendererUIControl",
    "NeteasePaperDollUIControl",
    "get_active_context",
    "install_mock_modsdk",
    "uninstall_mock_modsdk",
]
