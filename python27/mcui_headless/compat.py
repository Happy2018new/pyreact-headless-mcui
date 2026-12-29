# -*- coding: utf-8 -*-
"""Python 2.7 UTF-8 bytes <-> unicode and JSON serialization helpers.

NetEase MCPE ModSDK represents all runtime strings as UTF-8 encoded Python 2
``str`` bytes.  Python 2.7's ``json.loads`` produces ``unicode`` strings and
dict keys, while ``json.dumps(..., ensure_ascii=False)`` raises
``UnicodeDecodeError`` if UTF-8 ``str`` and ``unicode`` are mixed in the same
structure.  The helpers below enforce a single deterministic boundary:

- Outgoing FFI payloads: ``to_json_utf8(obj)`` -> UTF-8 ``str`` bytes.
- Incoming FFI responses / ModSDK strings: ``to_py2_native(obj)`` /
  ``to_utf8_str(val)`` -> UTF-8 ``str`` bytes.
"""

import json
import os
import sys


def to_utf8_str(value):
    """Convert any Python 2 string/value to UTF-8 ``str`` bytes."""
    if value is None:
        return None
    if isinstance(value, str):
        return value
    if isinstance(value, unicode):
        return value.encode("utf-8")
    return str(value)


def to_unicode(value):
    """Decode UTF-8 ``str`` (falling back to filesystem encoding) to ``unicode``."""
    if value is None:
        return None
    if isinstance(value, unicode):
        return value
    if isinstance(value, str):
        try:
            return value.decode("utf-8")
        except UnicodeDecodeError:
            enc = sys.getfilesystemencoding() or "mbcs"
            return value.decode(enc, "replace")
    return unicode(value)


def to_fs_unicode_path(path):
    """Convert a filesystem path (UTF-8 str, MBCS str, or unicode) to ``unicode``.

    On Windows Python 2.7, paths containing non-ASCII characters (for example CJK
    or Japanese folder names) must be passed as ``unicode`` to ``ctypes.CDLL``
    and ``os.path.exists`` so Win32 wide APIs (``LoadLibraryW``) are used.
    """
    if path is None:
        return None
    if isinstance(path, unicode):
        return path
    if isinstance(path, str):
        # First try UTF-8 if it points to an existing file/directory or is pure ASCII.
        try:
            u_utf8 = path.decode("utf-8")
        except UnicodeDecodeError:
            u_utf8 = None
        enc = sys.getfilesystemencoding() or "mbcs"
        try:
            u_mbcs = path.decode(enc)
        except UnicodeDecodeError:
            u_mbcs = None
        if u_utf8 is not None and (u_mbcs is None or u_utf8 == u_mbcs):
            return u_utf8
        if u_utf8 is not None and os.path.exists(u_utf8):
            return u_utf8
        if u_mbcs is not None and os.path.exists(u_mbcs):
            return u_mbcs
        return u_utf8 if u_utf8 is not None else u_mbcs
    return unicode(path)


def to_py2_native(obj):
    """Recursively convert JSON-decoded ``unicode`` keys/values into UTF-8 ``str``."""
    if isinstance(obj, unicode):
        return obj.encode("utf-8")
    if isinstance(obj, dict):
        result = {}
        for k, v in obj.iteritems():
            result[to_py2_native(k)] = to_py2_native(v)
        return result
    if isinstance(obj, list):
        return [to_py2_native(item) for item in obj]
    if isinstance(obj, tuple):
        return tuple(to_py2_native(item) for item in obj)
    return obj


def _to_json_unicode(obj):
    """Recursively normalize strings to ``unicode`` so ``json.dumps`` never fails."""
    if isinstance(obj, str):
        try:
            return obj.decode("utf-8")
        except UnicodeDecodeError:
            return obj.decode("utf-8", "replace")
    if isinstance(obj, dict):
        result = {}
        for k, v in obj.iteritems():
            key = _to_json_unicode(k)
            if not isinstance(key, unicode):
                key = unicode(key)
            result[key] = _to_json_unicode(v)
        return result
    if isinstance(obj, list):
        return [_to_json_unicode(item) for item in obj]
    if isinstance(obj, tuple):
        return [_to_json_unicode(item) for item in obj]
    return obj


def to_json_utf8(obj):
    """Serialize ``obj`` to compact UTF-8 ``str`` JSON bytes."""
    normalized = _to_json_unicode(obj)
    encoded = json.dumps(normalized, ensure_ascii=False, separators=(",", ":"))
    if isinstance(encoded, unicode):
        return encoded.encode("utf-8")
    return encoded


def parse_json_utf8(raw):
    """Parse JSON bytes or unicode into native Python 2 objects (UTF-8 ``str``)."""
    if isinstance(raw, str):
        raw = raw.decode("utf-8")
    return to_py2_native(json.loads(raw))


def normalize_control_path(path):
    """Normalize a JsonUI control path to UTF-8 ``str`` with a leading slash."""
    if path is None:
        return "/"
    s = to_utf8_str(path)
    if not s:
        return "/"
    if not s.startswith("/"):
        s = "/" + s
    if len(s) > 1 and s.endswith("/"):
        s = s.rstrip("/")
        if not s:
            s = "/"
    return s


def join_control_path(base_path, rel_path):
    """Join a base control path and relative child path into a normalized path."""
    base = normalize_control_path(base_path)
    rel = to_utf8_str(rel_path) if rel_path is not None else ""
    rel_clean = rel.strip("/")
    if not rel_clean:
        return base
    if base == "/":
        return "/" + rel_clean
    return base + "/" + rel_clean
