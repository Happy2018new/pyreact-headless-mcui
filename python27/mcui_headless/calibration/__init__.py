# -*- coding: utf-8 -*-
"""Atomic conformance, seeded JsonUI fuzzing, and NetEase 3.11 calibration tools.

All modules in this package are pure-stdlib Python 2.7.13 / 3.x compatible.
"""

import os
import sys

# Default reference locations on the development workstation (strictly read-only).
DEFAULT_NETEASE_DATA_ROOT = u"D:\\MCStudioDownload\\game\\MinecraftPE_Netease\\3.11.0.499929\\data"
DEFAULT_NETEASE_GAME_EXE = u"D:\\MCStudioDownload\\game\\MinecraftPE_Netease\\3.11.0.499929\\Minecraft.Windows.exe"
DEFAULT_PYTHON27_EXE = u"D:\\Program\\Python27\\python.exe"
DEFAULT_PYTHON3_EXE = u"D:\\Program\\Python\\python.exe"

PINNED_GUARD_SHA256 = "04b073e1aea6fe16a70573e64c6aac31940431409ac90c79f250e02f35a3ec93"
PINNED_MCDK_SHA256 = "b8eb8959f97a4348006837bb7897d1e5cb957855d1746145974d8f37c00be9f9"
PINNED_WGC_SHA256 = "cb9122a6713e9c627ee9ea7658e7610e7f72d7b451412b0c6331a5bb1fbcb5a8"


def _to_unicode_path(path):
    if sys.version_info[0] >= 3:
        return path
    if isinstance(path, unicode):
        return path
    enc = sys.getfilesystemencoding() or "mbcs"
    try:
        u = path.decode("utf-8")
        if os.path.exists(u):
            return u
    except UnicodeDecodeError:
        pass
    try:
        return path.decode(enc)
    except UnicodeDecodeError:
        return path.decode("utf-8", "replace")


def repo_root():
    """Return the absolute path of ``pyreact-headless-mcui`` (unicode on Py2.7)."""
    here = _to_unicode_path(os.path.abspath(__file__))
    # <repo>/python27/mcui_headless/calibration/__init__.py -> up 4 dirs
    return os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(here))))


def github_parent_dir():
    """Return parent directory containing sibling read-only reference repos."""
    return os.path.dirname(repo_root())


def atomic_suite_dir():
    return os.path.join(repo_root(), u"tests", u"fixtures", u"atomic_suite")


def default_pyreact_repo():
    return os.path.join(github_parent_dir(), u"PyreactMC")


def default_oreui_repo():
    return os.path.join(github_parent_dir(), u"pyreact-ore-ui")


__all__ = [
    "DEFAULT_NETEASE_DATA_ROOT",
    "DEFAULT_NETEASE_GAME_EXE",
    "DEFAULT_PYTHON27_EXE",
    "DEFAULT_PYTHON3_EXE",
    "PINNED_GUARD_SHA256",
    "PINNED_MCDK_SHA256",
    "PINNED_WGC_SHA256",
    "atomic_suite_dir",
    "default_oreui_repo",
    "default_pyreact_repo",
    "github_parent_dir",
    "repo_root",
]
