# -*- coding: utf-8 -*-
"""NetEase ModSDK ``EngineCompFactory``, ``GameComponent``, ``CustomAudioComponent``, and ``ActorMotionComponent``."""

from ..compat import to_utf8_str


class GameComponent(object):
    """Emulates ``clientApi.GetEngineCompFactory().CreateGame(levelId)``."""

    def __init__(self, context, level_id):
        self._context = context
        self._level_id = to_utf8_str(level_id)

    def _screen_info(self):
        return self._context.get_screen_info()

    def GetScreenSize(self):
        """Return logical JsonUI screen ``(width, height)``."""
        info = self._screen_info()
        logical = info.get("logical_size") or (480.0, 255.0)
        return (float(logical[0]), float(logical[1]))

    def GetScreenViewInfo(self):
        """Return physical viewport ``(view_w, view_h, 0.0, 0.0)``."""
        info = self._screen_info()
        phys = info.get("phys_size") or (1920.0, 1020.0)
        return (float(phys[0]), float(phys[1]), 0.0, 0.0)

    def GetClipboardContent(self):
        """Return current clipboard content as UTF-8 ``str``."""
        return to_utf8_str(self._context.clipboard)

    def SetClipboardContent(self, content):
        """Store clipboard content as UTF-8 ``str``."""
        self._context.clipboard = (
            "" if content is None else to_utf8_str(content)
        )
        return True

    def GetFps(self):
        """Return deterministic headless FPS."""
        return float(self._context.fps)


class CustomAudioComponent(object):
    """Emulates ``clientApi.GetEngineCompFactory().CreateCustomAudio(levelId)``."""

    def __init__(self, context, level_id):
        self._context = context
        self._level_id = to_utf8_str(level_id)

    def PlayCustomUIMusic(self, name, volume=1.0, pitch=1.0, loop=False):
        """Delegate UI custom audio playback to Rust ``record_custom_sound``."""
        res = self._context.bridge.call(
            "record_custom_sound",
            name=to_utf8_str(name),
            volume=float(volume),
            pitch=float(pitch),
            loop=bool(loop),
        )
        if res is None:
            return "-2"
        return to_utf8_str(res)

    def StopCustomMusic(self, name, fadeOutTime=0.0):
        _ = (name, fadeOutTime)
        return True


class ActorMotionComponent(object):
    """Emulates ``clientApi.GetEngineCompFactory().CreateActorMotion(entityId)``."""

    def __init__(self, context, entity_id):
        self._context = context
        self._entity_id = to_utf8_str(entity_id)

    def GetEntityId(self):
        return self._entity_id

    def GetMousePosition(self):
        """Return live cursor position ``(ui_x, ui_y)`` in UI logical coordinates on PC.

        Matches NetEase 3.11 ``ActorMotionComponentClient.GetMousePosition``
        (``if self.mIsPC: return gui.get_mouse_position(); return None``).
        """
        if self._context.platform != 0:
            return None
        pos = self._context.bridge.call("get_mouse_position")
        if isinstance(pos, (list, tuple)) and len(pos) >= 2:
            return (float(pos[0]), float(pos[1]))
        return (0.0, 0.0)


class EngineCompFactory(object):
    """Emulates ``clientApi.GetEngineCompFactory()``."""

    def __init__(self, context):
        self._context = context

    def CreateGame(self, levelId):
        return GameComponent(self._context, levelId)

    def CreateCustomAudio(self, levelId):
        return CustomAudioComponent(self._context, levelId)

    def CreateActorMotion(self, entityId):
        return ActorMotionComponent(self._context, entityId)
