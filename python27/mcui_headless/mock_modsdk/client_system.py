# -*- coding: utf-8 -*-
"""Priority-ordered ModSDK ``EventBus`` and ``ClientSystem`` emulation (Python 2.7)."""

from ..compat import to_py2_native, to_utf8_str


class EventBus(object):
    """In-process event bus honoring descending priority and FIFO tie-breaking.

    Higher ``priority`` listeners execute first (for example ``UiInitFinished``
    with ``priority=10`` in ``pyreact.runtime_init`` runs strictly before mod
    handlers registered at default ``priority=0``).
    """

    def __init__(self):
        # key: (namespace, system_name, event_name) -> list of
        # [priority, seq, owner_tag, instance, func]
        self._listeners = {}
        self._seq = 0
        self.server_notifications = []

    def listen(self, namespace, system_name, event_name, instance, func,
               priority=0, owner_tag=None):
        key = (
            to_utf8_str(namespace),
            to_utf8_str(system_name),
            to_utf8_str(event_name),
        )
        prio = int(priority)
        bucket = self._listeners.get(key)
        if bucket is None:
            bucket = []
            self._listeners[key] = bucket

        # Avoid exact duplicate registration for the same owner/instance/func/priority
        for entry in bucket:
            if (
                entry[0] == prio
                and entry[2] == owner_tag
                and entry[3] is instance
                and entry[4] == func
            ):
                return

        self._seq += 1
        bucket.append((prio, self._seq, owner_tag, instance, func))

    def unlisten(self, namespace, system_name, event_name, instance, func,
                 priority=0, owner_tag=None):
        key = (
            to_utf8_str(namespace),
            to_utf8_str(system_name),
            to_utf8_str(event_name),
        )
        bucket = self._listeners.get(key)
        if not bucket:
            return False
        prio = int(priority)
        for idx, entry in enumerate(bucket):
            if (
                entry[0] == prio
                and (owner_tag is None or entry[2] == owner_tag)
                and entry[3] is instance
                and entry[4] == func
            ):
                del bucket[idx]
                if not bucket:
                    self._listeners.pop(key, None)
                return True
        return False

    def unlisten_owner(self, owner_tag):
        """Remove every listener registered by ``owner_tag``."""
        removed = 0
        for key in list(self._listeners.keys()):
            bucket = self._listeners[key]
            kept = [entry for entry in bucket if entry[2] != owner_tag]
            removed += len(bucket) - len(kept)
            if kept:
                self._listeners[key] = kept
            else:
                self._listeners.pop(key, None)
        return removed

    def emit(self, namespace, system_name, event_name, args=None):
        """Dispatch an event in descending ``priority`` order (FIFO on ties)."""
        key = (
            to_utf8_str(namespace),
            to_utf8_str(system_name),
            to_utf8_str(event_name),
        )
        bucket = self._listeners.get(key)
        if not bucket:
            return 0
        payload = {} if args is None else to_py2_native(args)
        # Snapshot sorted by (-priority, seq) so handlers may mutate listeners safely.
        ordered = sorted(bucket, key=lambda e: (-e[0], e[1]))
        count = 0
        for entry in ordered:
            func = entry[4]
            if callable(func):
                func(payload)
                count += 1
        return count

    def listener_count(self, namespace=None, system_name=None, event_name=None):
        if namespace is None and system_name is None and event_name is None:
            return sum(len(v) for v in self._listeners.itervalues())
        key = (
            to_utf8_str(namespace),
            to_utf8_str(system_name),
            to_utf8_str(event_name),
        )
        return len(self._listeners.get(key, ()))

    def clear(self):
        self._listeners.clear()
        del self.server_notifications[:]


class ClientSystem(object):
    """Drop-in replacement for NetEase ModSDK ``ClientSystem``."""

    _context_provider = None

    def __init__(self, namespace, systemName):
        self.namespace = to_utf8_str(namespace)
        self.systemName = to_utf8_str(systemName)
        self._owner_tag = id(self)
        self._context = (
            self._context_provider()
            if callable(self._context_provider)
            else None
        )

    def _get_bus(self):
        ctx = self._context
        if ctx is None and callable(self._context_provider):
            ctx = self._context_provider()
            self._context = ctx
        if ctx is None:
            raise RuntimeError(
                "ClientSystem has no active ModSDKContext / EventBus"
            )
        return ctx.event_bus

    def ListenForEvent(self, namespace, systemName, eventName, instance, func,
                       priority=0):
        self._get_bus().listen(
            namespace,
            systemName,
            eventName,
            instance,
            func,
            priority=priority,
            owner_tag=self._owner_tag,
        )

    def UnListenForEvent(self, namespace, systemName, eventName, instance, func,
                         priority=0):
        self._get_bus().unlisten(
            namespace,
            systemName,
            eventName,
            instance,
            func,
            priority=priority,
            owner_tag=self._owner_tag,
        )

    def UnListenAllEvents(self):
        self._get_bus().unlisten_owner(self._owner_tag)

    def NotifyToServer(self, eventName, eventData=None):
        bus = self._get_bus()
        bus.server_notifications.append(
            (
                self.namespace,
                self.systemName,
                to_utf8_str(eventName),
                {} if eventData is None else to_py2_native(eventData),
            )
        )

    def BroadcastEvent(self, eventName, eventData=None):
        return self._get_bus().emit(
            self.namespace,
            self.systemName,
            eventName,
            args=eventData,
        )

    def CreateEventData(self):
        return {}

    def Destroy(self):
        self.UnListenAllEvents()
