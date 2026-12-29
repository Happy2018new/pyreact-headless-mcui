# -*- coding: utf-8 -*-
"""NetEase ModSDK ``ViewBinder`` and ``ViewRequest`` emulation (Python 2.7)."""

from ..compat import to_utf8_str


class ViewBinder(object):
    """Bitmask flags and decorators matching NetEase ModSDK ``ViewBinder``."""

    BF_EditChanged = 1 << 0
    BF_EditFinished = 1 << 1
    BF_SliderChanged = 1 << 2
    BF_SliderFinished = 1 << 3
    BF_ButtonClickUp = 1 << 4
    BF_ButtonClickDown = 1 << 5
    BF_ToggleChanged = 1 << 6

    # Additional standard ModSDK ViewBinder flags
    BF_ButtonClick = BF_ButtonClickUp
    BF_ButtonClickCancel = 1 << 7
    BF_InteractButtonClick = 1 << 8
    BF_BindString = 1 << 9
    BF_BindBool = 1 << 10
    BF_BindInt = 1 << 11
    BF_BindFloat = 1 << 12
    BF_BindColor = 1 << 13
    BF_BindGridSize = 1 << 14

    @staticmethod
    def binding(bind_flag, binding_name=None):
        """Decorator attaching ``binding_flags`` and ``binding_name`` onto a ScreenNode method."""
        flags = int(bind_flag)
        bname = to_utf8_str(binding_name) if binding_name is not None else None

        def _decorator(func):
            func.binding_flags = flags
            func.binding_name = bname
            return func

        return _decorator

    @staticmethod
    def binding_collection(bind_flag, collection_name, binding_name=None):
        """Decorator attaching collection binding metadata onto a ScreenNode method."""
        flags = int(bind_flag)
        cname = to_utf8_str(collection_name)
        bname = to_utf8_str(binding_name) if binding_name is not None else None

        def _decorator(func):
            func.binding_flags = flags
            func.collection_name = cname
            func.binding_name = bname
            return func

        return _decorator


class ViewRequest(object):
    """Return values for ``ViewBinder`` callbacks."""

    Nothing = 0
    Refresh = 1
    Exit = 2
