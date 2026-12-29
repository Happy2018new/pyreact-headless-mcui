# -*- coding: utf-8 -*-
"""Pure-background NetEase 3.11 differential calibration driver (Py2.7 & Py3).

Stages an isolated temporary Bedrock/NetEase 3.11 calibration addon
(NEVER modifying ``PyreactMC``, ``pyreact-ore-ui``, ``tests/fixtures/``, or
NetEase game files!), launches a managed pure-background MCDK instance guarded
by pinned ``native_focus_guard.dll`` + patched ``mcdk.exe``, captures exact
client-area WGC PNGs via pinned ``native_wgc_capture.exe`` without EVER
bringing the game window to foreground or hijacking mouse/keyboard, audits
client logs for ``[UI][error] == 0`` and ``Traceback == 0``, and cleanly stops
the instance.

Architecture boundary:
  - This module itself is pure-stdlib Python 2.7.13 & Python 3.x compatible.
  - Managed MCDK CLI scripts (``instances.py``, ``_window.py``) require CPython
    3.12+; this driver explicitly invokes ``--python3`` (default
    ``D:\\Program\\Python\\python.exe``) via ``subprocess`` for MCDK calls.
"""

import argparse
import ctypes
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

# Allow direct execution under Python 2.7 or Python 3
_THIS_DIR = os.path.dirname(os.path.abspath(__file__))
_PY27_ROOT = os.path.dirname(os.path.dirname(_THIS_DIR))
if _PY27_ROOT not in sys.path:
    sys.path.insert(0, _PY27_ROOT)

from mcui_headless.calibration import (
    DEFAULT_NETEASE_GAME_EXE,
    DEFAULT_PYTHON3_EXE,
    PINNED_GUARD_SHA256,
    PINNED_MCDK_SHA256,
    PINNED_WGC_SHA256,
    atomic_suite_dir,
    default_oreui_repo,
    default_pyreact_repo,
)
from mcui_headless.calibration.fuzzer import generate_fuzz_screen, serialize_fuzz_json

CREATE_NO_WINDOW = 0x08000000
SWP_NOZORDER = 0x0004
SWP_NOACTIVATE = 0x0010
SWP_NOOWNERZORDER = 0x0200
DWMWA_WINDOW_CORNER_PREFERENCE = 33
DWMWCP_DONOTROUND = 1

CAL_BP_UUID = "ca11b001-3110-4ca1-9001-000000000001"
CAL_BP_MOD_UUID = "ca11b001-3110-4ca1-9001-000000000002"
CAL_RP_UUID = "ca11b001-3110-4ca1-9001-000000000011"
CAL_RP_MOD_UUID = "ca11b001-3110-4ca1-9001-000000000012"


def _u(path):
    if sys.version_info[0] >= 3:
        return path
    if path is None or isinstance(path, unicode):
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


def _to_utf8(val):
    if sys.version_info[0] >= 3:
        return str(val)
    if isinstance(val, unicode):
        return val.encode("utf-8")
    return str(val)


def _format_scale_tag(gui_scale):
    if gui_scale is None or float(gui_scale) <= 0.0:
        return "auto"
    val = float(gui_scale)
    if abs(val - round(val)) < 1e-6:
        return str(int(round(val)))
    return ("%g" % val).replace(".", "p")


def make_case_tag(case_id, phys_width, phys_height, gui_scale):
    return "%s__%dx%d_s%s" % (
        _to_utf8(case_id),
        int(phys_width),
        int(phys_height),
        _format_scale_tag(gui_scale),
    )


def _sha256_file(path):
    h = hashlib.sha256()
    with open(_u(path), "rb") as fp:
        while True:
            chunk = fp.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def verify_pinned_binary(path, expected_sha256, label):
    u_path = _u(path)
    if not os.path.isfile(u_path):
        raise RuntimeError("Missing pinned %s at %s; refusing unguarded operation!" % (label, _to_utf8(u_path)))
    actual = _sha256_file(u_path)
    if actual.lower() != expected_sha256.lower():
        raise RuntimeError(
            "Pinned %s SHA256 mismatch at %s: got %s expected %s"
            % (label, _to_utf8(u_path), actual, expected_sha256)
        )
    return u_path


def _write_json(path, obj):
    u_path = _u(path)
    parent = os.path.dirname(u_path)
    if parent and not os.path.isdir(parent):
        os.makedirs(parent)
    text = json.dumps(obj, indent=2, ensure_ascii=False, sort_keys=False) + "\n"
    data = text.encode("utf-8") if (sys.version_info[0] >= 3 or isinstance(text, unicode)) else text
    with open(u_path, "wb") as fp:
        fp.write(data)


def _read_json(path):
    with open(_u(path), "rb") as fp:
        return json.loads(fp.read().decode("utf-8"))


def _copy_tree_merge(src_dir, dst_dir):
    """Read-only copy of ``src_dir`` into ``dst_dir`` merging subdirectories cleanly."""
    u_src = _u(src_dir)
    u_dst = _u(dst_dir)
    if not os.path.isdir(u_src):
        return
    if not os.path.isdir(u_dst):
        os.makedirs(u_dst)
    for root, dirs, files in os.walk(u_src):
        # Skip __pycache__ and .pyc artifacts
        dirs[:] = [d for d in dirs if d != "__pycache__" and not d.startswith(".")]
        rel = os.path.relpath(root, u_src)
        target_root = u_dst if rel == "." else os.path.join(u_dst, rel)
        if not os.path.isdir(target_root):
            os.makedirs(target_root)
        for fname in files:
            if fname.endswith(".pyc") or fname.endswith(".pyo"):
                continue
            shutil.copy2(os.path.join(root, fname), os.path.join(target_root, fname))


# =========================================================================
# Staged Temporary Calibration Behavior Pack Templates (Python 2.7 ModSDK)
# =========================================================================

_MOD_MAIN_PY = """# -*- coding: utf-8 -*-
from mod.common.mod import Mod
import mod.client.extraClientApi as clientApi


@Mod.Binding(name="McuiCalibrationMod", version="1.0.0")
class McuiCalibrationMod(object):
    def __init__(self):
        pass

    @Mod.InitClient()
    def init_client(self):
        clientApi.RegisterSystem(
            "McuiCalibration",
            "CalibrationClientSystem",
            "mcui_calibration_mod.client_system.CalibrationClientSystem",
        )

    @Mod.DestroyClient()
    def destroy_client(self):
        pass
"""

_CLIENT_SYSTEM_PY_TMPL = """# -*- coding: utf-8 -*-
\"\"\"Auto-staged NetEase 3.11 calibration client system (Python 2.7 ModSDK).\"\"\"

import json
import os
import mod.client.extraClientApi as clientApi

ClientSystem = clientApi.GetClientSystemCls()
ScreenNode = clientApi.GetScreenNodeCls()

ENABLE_PYREACT = %(enable_pyreact)r
ENABLE_OREUI = %(enable_oreui)r
REGISTERED_RAW_SCREENS = %(raw_screens_repr)s

_ACTIVE_SYSTEM = [None]
_ACTIVE_RAW_NODE = [None]
_CURRENT_TAG = [""]
_UI_INIT_DONE = [False]

if ENABLE_PYREACT:
    import pyreact
if ENABLE_OREUI:
    import oreui
    oreui.configure_pyreact(pyreact)
    from oreui_showcase import boards as _ore_boards


class CalibrationScreenNode(ScreenNode):
    def __init__(self, namespace, name, param):
        ScreenNode.__init__(self, namespace, name, param)
        self._cal_param = param or {}
        _ACTIVE_RAW_NODE[0] = self

    def Create(self):
        self.UpdateScreen(True)

    def Destroy(self):
        if _ACTIVE_RAW_NODE[0] is self:
            _ACTIVE_RAW_NODE[0] = None


def get_calibration_system():
    return _ACTIVE_SYSTEM[0]


def pop_raw_only():
    if _ACTIVE_RAW_NODE[0] is not None:
        try:
            top = clientApi.GetTopUI()
            if top and top not in ("hud_screen", "-1"):
                clientApi.PopTopUI()
        except Exception:
            pass
        _ACTIVE_RAW_NODE[0] = None


def pop_calibration_ui():
    if ENABLE_PYREACT:
        try:
            if getattr(pyreact.navigator, "_entries", None):
                pyreact.navigator.close()
        except Exception:
            pass
    try:
        for _ in range(4):
            top = clientApi.GetTopUI()
            if not top or top in ("hud_screen", "-1"):
                break
            clientApi.PopTopUI()
    except Exception:
        pass
    _ACTIVE_RAW_NODE[0] = None
    return {"ok": True}


def _push_or_reset_navigator(target):
    entries = getattr(pyreact.navigator, "_entries", None)
    if entries:
        pyreact.navigator.reset(target)
    else:
        pyreact.navigator.push(target)


def switch_raw_screen(ui_name, tag="", global_bindings=None):
    pop_calibration_ui()
    clientApi.HideHudGUI(True)
    _CURRENT_TAG[0] = tag or ui_name
    node = clientApi.PushScreen("McuiCal", ui_name, {"tag": _CURRENT_TAG[0]})
    if node is not None:
        node.UpdateScreen(True)
    return {
        "ok": node is not None,
        "ui_name": ui_name,
        "top_ui": clientApi.GetTopUI(),
    }


def switch_pyreact_demo(demo_name):
    if not ENABLE_PYREACT:
        return {"ok": False, "error": "PyreactMC not staged in this addon"}
    pop_raw_only()
    clientApi.HideHudGUI(True)
    if demo_name == "CounterDemo":
        from examples.CounterDemo import CounterDemo as cls
    elif demo_name == "Game2048Demo":
        from examples.Game2048Demo import Game2048Demo as cls
    elif demo_name == "AnimationDemo":
        from examples.AnimationDemo import AnimationDemo as cls
    else:
        return {"ok": False, "error": "Unknown PyreactMC demo: " + str(demo_name)}
    _CURRENT_TAG[0] = "pyreact_" + demo_name
    _push_or_reset_navigator(cls)
    return {"ok": True, "demo_name": demo_name, "top_ui": clientApi.GetTopUI()}


def switch_oreui_board(board_id, touch_mode=False):
    if not ENABLE_OREUI:
        return {"ok": False, "error": "pyreact-ore-ui not staged in this addon"}
    pop_raw_only()
    clientApi.HideHudGUI(True)
    from oreui.core import set_animations_enabled, set_input_mode, set_oracle_mode
    set_input_mode(1 if touch_mode else 2)
    set_animations_enabled(False)
    set_oracle_mode(True, (49.0 / 255.0, 50.0 / 255.0, 51.0 / 255.0, 1.0))
    _CURRENT_TAG[0] = "oreui_" + board_id
    element = _ore_boards.build_board(board_id)
    _push_or_reset_navigator(element)
    return {"ok": True, "board_id": board_id, "top_ui": clientApi.GetTopUI()}


def get_screen_metrics():
    game = clientApi.GetEngineCompFactory().CreateGame(clientApi.GetLevelId())
    screen_size = game.GetScreenSize()
    view_info = game.GetScreenViewInfo()
    safe_size = None
    if ENABLE_PYREACT:
        try:
            ss = pyreact.get_safe_area_size()
            if ss:
                safe_size = [float(ss[0]), float(ss[1])]
        except Exception:
            safe_size = None
    return {
        "ready": _ACTIVE_SYSTEM[0] is not None,
        "ui_init_done": _UI_INIT_DONE[0],
        "screen_size": [float(screen_size[0]), float(screen_size[1])] if screen_size else None,
        "view_info": [float(v) for v in view_info] if view_info else None,
        "safe_size": safe_size,
        "top_ui": clientApi.GetTopUI(),
        "tag": _CURRENT_TAG[0],
    }


class CalibrationClientSystem(ClientSystem):
    def __init__(self, namespace, systemName):
        ClientSystem.__init__(self, namespace, systemName)
        _ACTIVE_SYSTEM[0] = self
        if ENABLE_PYREACT:
            pyreact.runtime_init(self, debug=True)
        self.ListenForEvent(
            clientApi.GetEngineNamespace(),
            clientApi.GetEngineSystemName(),
            "UiInitFinished",
            self,
            self.on_ui_init_finished,
            0,
        )

    def on_ui_init_finished(self, _args=None):
        cls_path = "mcui_calibration_mod.client_system.CalibrationScreenNode"
        for ui_name, screen_def in REGISTERED_RAW_SCREENS:
            clientApi.RegisterUI("McuiCal", ui_name, cls_path, screen_def)
        clientApi.HideHudGUI(True)
        _UI_INIT_DONE[0] = True

    def Destroy(self):
        if _ACTIVE_SYSTEM[0] is self:
            _ACTIVE_SYSTEM[0] = None
        self.UnListenAllEvents()
"""


def stage_calibration_addon(stage_dir,
                            include_atomic=True,
                            fuzz_seeds=None,
                            include_pyreact=False,
                            include_oreui=False,
                            pyreact_repo=None,
                            oreui_repo=None,
                            suite_dir=None):
    """Stage a temporary calibration addon project (NEVER modifies reference repos!)."""
    u_stage = _u(stage_dir)
    if os.path.isdir(u_stage):
        shutil.rmtree(u_stage)
    bp_dir = os.path.join(u_stage, u"behavior_pack")
    rp_dir = os.path.join(u_stage, u"resource_pack")
    rp_ui_dir = os.path.join(rp_dir, u"ui")
    os.makedirs(bp_dir)
    os.makedirs(rp_ui_dir)

    if include_oreui:
        include_pyreact = True

    u_suite = _u(suite_dir) if suite_dir else atomic_suite_dir()
    u_pyreact = _u(pyreact_repo) if pyreact_repo else default_pyreact_repo()
    u_oreui = _u(oreui_repo) if oreui_repo else default_oreui_repo()

    merged_ui_defs = []
    raw_screens = []  # list of (ui_name, screen_def)

    def _add_ui_def(rel_path):
        norm = rel_path.replace("\\", "/")
        if norm not in merged_ui_defs:
            merged_ui_defs.append(norm)

    # 1. Stage PyreactBase.json first (if requested)
    if include_pyreact:
        pb_src = os.path.join(u_pyreact, u"jsonui", u"PyreactBase.json")
        if not os.path.isfile(pb_src):
            raise RuntimeError("Missing PyreactBase.json at %s" % _to_utf8(pb_src))
        shutil.copy2(pb_src, os.path.join(rp_ui_dir, u"PyreactBase.json"))
        _add_ui_def("ui/PyreactBase.json")

    # 2. Stage ore-ui resource pack ON TOP so OreUI's extended PyreactBase.json supersedes base PyreactMC!
    if include_oreui:
        ore_rp_src = os.path.join(u_oreui, u"resource_pack")
        _copy_tree_merge(ore_rp_src, rp_dir)
        ore_defs_file = os.path.join(ore_rp_src, u"ui", u"_ui_defs.json")
        if os.path.isfile(ore_defs_file):
            for entry in _read_json(ore_defs_file).get("ui_defs", []):
                _add_ui_def(_to_utf8(entry))

    # 3. Stage atomic conformance suite textures & UI defs
    if include_atomic or fuzz_seeds:
        _copy_tree_merge(os.path.join(u_suite, u"textures"), os.path.join(rp_dir, u"textures"))
    if include_atomic:
        _copy_tree_merge(os.path.join(u_suite, u"ui"), rp_ui_dir)
        atomic_defs = _read_json(os.path.join(u_suite, u"ui", u"_ui_defs.json"))
        for entry in atomic_defs.get("ui_defs", []):
            _add_ui_def(_to_utf8(entry))
        atomic_manifest = _read_json(os.path.join(u_suite, u"suite_manifest.json"))
        for case in atomic_manifest.get("cases", []):
            raw_screens.append((_to_utf8(case["id"]), _to_utf8(case["screen_def"])))

    # 4. Stage deterministic fuzzer screens
    for seed in (fuzz_seeds or []):
        s = int(seed)
        doc = generate_fuzz_screen(s)
        rel_ui = "ui/fuzz_seed_%d.json" % s
        with open(os.path.join(rp_dir, _u(rel_ui)), "wb") as fp:
            fp.write(serialize_fuzz_json(doc))
        _add_ui_def(rel_ui)
        ui_name = "fuzz_seed_%d" % s
        raw_screens.append((ui_name, ui_name + ".screen"))

    # Write merged _ui_defs.json and resource pack manifest.json
    _write_json(os.path.join(rp_ui_dir, u"_ui_defs.json"), {"ui_defs": merged_ui_defs})
    _write_json(os.path.join(rp_dir, u"manifest.json"), {
        "format_version": 2,
        "header": {
            "name": "MCUI Calibration Resources",
            "description": "Auto-staged temporary differential calibration resource pack",
            "uuid": CAL_RP_UUID,
            "version": [1, 0, 0],
            "min_engine_version": [1, 18, 0],
        },
        "modules": [{
            "type": "resources",
            "uuid": CAL_RP_MOD_UUID,
            "version": [1, 0, 0],
        }],
    })

    # 5. Stage Behavior Pack (mcui_calibration_mod + optional pyreact / oreui)
    _write_json(os.path.join(bp_dir, u"manifest.json"), {
        "format_version": 2,
        "header": {
            "name": "MCUI Calibration Behavior Pack",
            "description": "Auto-staged temporary differential calibration behavior pack",
            "uuid": CAL_BP_UUID,
            "version": [1, 0, 0],
            "min_engine_version": [1, 18, 0],
        },
        "modules": [{
            "type": "data",
            "uuid": CAL_BP_MOD_UUID,
            "version": [1, 0, 0],
        }],
        "dependencies": [{
            "uuid": CAL_RP_UUID,
            "version": [1, 0, 0],
        }],
    })

    if include_pyreact:
        _copy_tree_merge(os.path.join(u_pyreact, u"pyreact"), os.path.join(bp_dir, u"pyreact"))
        ex_dst = os.path.join(bp_dir, u"examples")
        _copy_tree_merge(os.path.join(u_pyreact, u"examples"), ex_dst)
        ex_init = os.path.join(ex_dst, u"__init__.py")
        if not os.path.isfile(ex_init):
            with open(ex_init, "wb") as fp:
                fp.write(b"# -*- coding: utf-8 -*-\n")
        for _fn in os.listdir(ex_dst):
            if _fn.endswith(".py"):
                _fp = os.path.join(ex_dst, _fn)
                with open(_fp, "rb") as _rf:
                    _raw = _rf.read()
                if b"from ..pyreact" in _raw:
                    with open(_fp, "wb") as _wf:
                        _wf.write(_raw.replace(b"from ..pyreact", b"from pyreact"))

    if include_oreui:
        _copy_tree_merge(os.path.join(u_oreui, u"oreui"), os.path.join(bp_dir, u"oreui"))
        _copy_tree_merge(
            os.path.join(u_oreui, u"examples", u"showcase_addon", u"behavior_pack", u"oreui_showcase"),
            os.path.join(bp_dir, u"oreui_showcase"),
        )

    mod_dir = os.path.join(bp_dir, u"mcui_calibration_mod")
    os.makedirs(mod_dir)
    with open(os.path.join(mod_dir, u"__init__.py"), "wb") as fp:
        fp.write(b"# -*- coding: utf-8 -*-\n")
    with open(os.path.join(mod_dir, u"modMain.py"), "wb") as fp:
        fp.write(_MOD_MAIN_PY.encode("utf-8"))
    cs_src = _CLIENT_SYSTEM_PY_TMPL % {
        "enable_pyreact": bool(include_pyreact),
        "enable_oreui": bool(include_oreui),
        "raw_screens_repr": repr(raw_screens),
    }
    with open(os.path.join(mod_dir, u"client_system.py"), "wb") as fp:
        fp.write(cs_src.encode("utf-8"))

    # 6. Write .mcdev.json matching pyreact-ore-ui/examples/showcase_addon/.mcdev.json
    _write_json(os.path.join(u_stage, u".mcdev.json"), {
        "included_mod_dirs": ["./"],
        "auto_hot_reload_mods": True,
        "auto_hot_reload_ui": False,
    })

    return {
        "stage_dir": _to_utf8(u_stage),
        "behavior_pack": _to_utf8(bp_dir),
        "resource_pack": _to_utf8(rp_dir),
        "ui_defs_count": len(merged_ui_defs),
        "raw_screen_count": len(raw_screens),
        "include_pyreact": bool(include_pyreact),
        "include_oreui": bool(include_oreui),
    }


# =========================================================================
# Pure-Background MCDK + WGC Control Plane (via Python 3 subprocess + Win32)
# =========================================================================

def _run_subprocess(cmd, timeout=90):
    kwargs = {
        "stdout": subprocess.PIPE,
        "stderr": subprocess.PIPE,
        "creationflags": CREATE_NO_WINDOW if os.name == "nt" else 0,
    }
    proc = subprocess.Popen(cmd, **kwargs)
    if sys.version_info[0] >= 3:
        out_b, err_b = proc.communicate(timeout=timeout)
    else:
        # Python 2.7 compatible poll timeout
        deadline = time.time() + float(timeout)
        while proc.poll() is None and time.time() < deadline:
            time.sleep(0.05)
        if proc.poll() is None:
            proc.terminate()
            raise RuntimeError("Subprocess timed out after %ss: %r" % (timeout, cmd))
        out_b, err_b = proc.communicate()
    out_s = out_b.decode("utf-8", "replace")
    err_s = err_b.decode("utf-8", "replace")
    return proc.returncode, out_s, err_s


def _resolve_bg_tools(oreui_repo=None):
    u_oreui = _u(oreui_repo) if oreui_repo else default_oreui_repo()
    bg_dir = os.path.join(u_oreui, u".runtime", u"bg_debug")
    scripts_dir = os.path.join(u_oreui, u".agents", u"skills", u"pyreact-debugging", u"scripts")
    return {
        "scripts_dir": scripts_dir,
        "instances_py": os.path.join(scripts_dir, u"instances.py"),
        "guard_dll": verify_pinned_binary(os.path.join(bg_dir, u"native_focus_guard.dll"), PINNED_GUARD_SHA256, "native_focus_guard.dll"),
        "mcdk_exe": verify_pinned_binary(os.path.join(bg_dir, u"mcdk.exe"), PINNED_MCDK_SHA256, "patched mcdk.exe"),
        "wgc_exe": verify_pinned_binary(os.path.join(bg_dir, u"native_wgc_capture.exe"), PINNED_WGC_SHA256, "native_wgc_capture.exe"),
    }


def _enable_dpi_awareness():
    if os.name != "nt":
        return
    try:
        ctypes.windll.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    except Exception:
        try:
            ctypes.windll.shcore.SetProcessDpiAwareness(2)
        except Exception:
            pass


def _query_window_guard(python3_exe, scripts_dir, pid, exe_name):
    """Query ``_window.py`` background guard + foreground snapshot via Python 3."""
    snippet = (
        "import json, sys; sys.path.insert(0, %r); "
        "from _window import _find_game_window, _list_windows_windows, background_guard_state, foreground_snapshot; "
        "pid=%d; exe=%r; "
        "w=_find_game_window(_list_windows_windows(), pid=pid, process_name=exe); "
        "g=background_guard_state(pid, exe); "
        "fg=foreground_snapshot(); "
        "print(json.dumps({'window': w, 'guard': g, 'fg': fg}))"
    ) % (_to_utf8(scripts_dir), int(pid), _to_utf8(exe_name))
    rc, out, err = _run_subprocess([_to_utf8(python3_exe), "-X", "utf8", "-c", snippet], timeout=20)
    if rc != 0:
        raise RuntimeError("Window guard probe failed: %s" % (err or out))
    return json.loads(out.strip())


def inspect_png_pure_stdlib(png_path):
    """Pure-stdlib RGBA/RGB PNG validator: returns (w, h, mean_luma, missing_magenta_pixels)."""
    with open(_u(png_path), "rb") as fp:
        data = fp.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError("Not a valid PNG file: %s" % _to_utf8(png_path))
    pos = 8
    w = h = bit_depth = color_type = 0
    idat_parts = []
    while pos + 8 <= len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        ctype = data[pos + 4:pos + 8]
        chunk = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            w, h, bit_depth, color_type = struct.unpack(">IIBB", chunk[:10])
        elif ctype == b"IDAT":
            idat_parts.append(chunk)
        elif ctype == b"IEND":
            break
    if w <= 0 or h <= 0 or bit_depth != 8 or color_type not in (2, 6):
        return {"width": w, "height": h, "mean_luma": -1.0, "missing_magenta_pixels": 0}

    bpp = 4 if color_type == 6 else 3
    raw = bytearray(zlib.decompress(b"".join(idat_parts)))
    stride = w * bpp
    prev = bytearray(stride)
    magenta = 0
    luma_sum = 0
    sample_count = 0

    idx = 0
    for y in range(h):
        ftype = raw[idx]
        idx += 1
        cur = bytearray(stride)
        for i in range(stride):
            x_byte = raw[idx + i]
            a = cur[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if ftype == 0:
                val = x_byte
            elif ftype == 1:
                val = (x_byte + a) & 0xFF
            elif ftype == 2:
                val = (x_byte + b) & 0xFF
            elif ftype == 3:
                val = (x_byte + ((a + b) >> 1)) & 0xFF
            elif ftype == 4:
                p = a + b - c
                pa = abs(p - a)
                pb = abs(p - b)
                pc = abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                val = (x_byte + pr) & 0xFF
            else:
                val = x_byte
            cur[i] = val
        idx += stride
        prev = cur

        # Sample every 2nd pixel on large frames for speed while checking every row;
        # detect genuine missing-texture magenta+black checkerboard transitions (not solid
        # magenta synthetic test bars in atomic_09/10).
        step = bpp * (2 if w >= 1280 else 1)
        for off in range(0, stride, step):
            r = cur[off]
            g = cur[off + 1]
            bl = cur[off + 2]
            luma_sum += (r + g + bl)
            sample_count += 3
            if r >= 240 and g <= 15 and bl >= 240:
                # Check if adjacent pixel (right or above) is near-black (missing-texture checkerboard)
                adj_black = False
                if off + bpp < stride:
                    nr, ng, nb = cur[off + bpp], cur[off + bpp + 1], cur[off + bpp + 2]
                    if nr <= 10 and ng <= 10 and nb <= 10:
                        adj_black = True
                if not adj_black and y > 0:
                    pr, pg, pb = prev[off], prev[off + 1], prev[off + 2]
                    if pr <= 10 and pg <= 10 and pb <= 10:
                        adj_black = True
                if adj_black:
                    magenta += 1

    mean_luma = float(luma_sum) / float(sample_count) if sample_count else 0.0
    return {
        "width": w,
        "height": h,
        "mean_luma": round(mean_luma, 2),
        "missing_magenta_pixels": magenta,
    }


class BackgroundNetEase311Driver(object):
    """Managed pure-background NetEase 3.11 calibration instance driver."""

    def __init__(self, python3_exe=DEFAULT_PYTHON3_EXE, game_exe=DEFAULT_NETEASE_GAME_EXE,
                 oreui_repo=None, owner="mcui-calibration"):
        self.python3_exe = _u(python3_exe)
        self.game_exe = _u(game_exe)
        self.owner = _to_utf8(owner)
        self.tools = _resolve_bg_tools(oreui_repo=oreui_repo)
        self.session_file = None
        self._owns_instance = False

    def start(self, project_dir, wait_s=120, max_retries=2):
        cmd = [
            _to_utf8(self.python3_exe), "-X", "utf8",
            _to_utf8(self.tools["instances_py"]), "start",
            "--project", _to_utf8(project_dir),
            "--owner", self.owner,
            "--preset", "ui",
            "--mcdk", _to_utf8(self.tools["mcdk_exe"]),
            "--noactivate-dll", _to_utf8(self.tools["guard_dll"]),
            "--noactivate-sha256", PINNED_GUARD_SHA256,
            "--noactivate-mcdk-sha256", PINNED_MCDK_SHA256,
            "--game-exe", _to_utf8(self.game_exe),
            "--wait", str(int(wait_s)),
        ]
        last_err = None
        for attempt in range(max(1, int(max_retries))):
            rc, out, err = _run_subprocess(cmd, timeout=int(wait_s) + 45)
            if rc == 0:
                info = json.loads(out.strip())
                noact = info.get("noactivation") or {}
                if not noact.get("background_safe") or not noact.get("window_noactivate"):
                    raise RuntimeError("Background focus guard not active after start: %r" % (noact,))
                self.session_file = info["session_file"]
                self._owns_instance = True
                return info
            last_err = "Background instances.py start failed (%d): %s" % (rc, err or out)
            if attempt + 1 < int(max_retries) and "noactivation" in last_err.lower():
                time.sleep(2.0)
                continue
            break
        raise RuntimeError(last_err)

    def attach(self, session_file):
        self.session_file = _to_utf8(session_file)
        self._owns_instance = False
        return self.status()

    def status(self):
        cmd = [
            _to_utf8(self.python3_exe), "-X", "utf8",
            _to_utf8(self.tools["instances_py"]), "status",
            "--session", self.session_file,
            "--owner", self.owner,
        ]
        rc, out, err = _run_subprocess(cmd, timeout=30)
        if rc != 0:
            raise RuntimeError("instances.py status failed: %s" % (err or out))
        return json.loads(out.strip())

    def exec_mcdk(self, script_args, timeout=60):
        cmd = [
            _to_utf8(self.python3_exe), "-X", "utf8",
            _to_utf8(self.tools["instances_py"]), "exec",
            "--session", self.session_file,
            "--owner", self.owner,
            "--",
        ] + list(script_args)
        rc, out, err = _run_subprocess(cmd, timeout=timeout)
        if rc != 0:
            raise RuntimeError("instances.py exec failed (%d): %s\n%s" % (rc, out, err))
        return out.strip()

    def stop(self, force=False):
        if not self.session_file:
            return None
        cmd = [
            _to_utf8(self.python3_exe), "-X", "utf8",
            _to_utf8(self.tools["instances_py"]), "stop",
            "--session", self.session_file,
            "--owner", self.owner,
        ]
        if force:
            cmd.append("--force")
        rc, out, err = _run_subprocess(cmd, timeout=45)
        self._owns_instance = False
        if rc != 0:
            raise RuntimeError("instances.py stop failed: %s" % (err or out))
        return json.loads(out.strip()) if out.strip() else {}

    def calibrate_background_window(self, status, target_client_size):
        """Gate 1: Disable Win11 DWM rounded corners & resize client area via SWP_NOACTIVATE."""
        _enable_dpi_awareness()
        from ctypes import wintypes

        pid = int(status["game_pid"])
        exe_name = os.path.basename(status["game_executable"])
        probe_before = _query_window_guard(self.python3_exe, self.tools["scripts_dir"], pid, exe_name)
        guard = probe_before.get("guard") or {}
        win = probe_before.get("window")
        fg_before = probe_before.get("fg") or {}
        if win is None:
            raise RuntimeError("Owned game PID %d has no visible window" % pid)
        if not guard.get("background_safe") or not guard.get("window_noactivate"):
            raise RuntimeError("Unsafe background guard state before calibration: %r" % (guard,))

        hwnd = int(win["hwnd"])
        pref = ctypes.c_int(DWMWCP_DONOTROUND)
        hr = ctypes.windll.dwmapi.DwmSetWindowAttribute(
            wintypes.HWND(hwnd),
            ctypes.c_uint(DWMWA_WINDOW_CORNER_PREFERENCE),
            ctypes.byref(pref),
            ctypes.sizeof(pref),
        )
        if hr != 0:
            raise RuntimeError("DwmSetWindowAttribute(DWMWCP_DONOTROUND) failed: HRESULT %d" % hr)

        user32 = ctypes.WinDLL("user32", use_last_error=True)
        w_rect = wintypes.RECT()
        c_rect = wintypes.RECT()
        user32.GetWindowRect(wintypes.HWND(hwnd), ctypes.byref(w_rect))
        user32.GetClientRect(wintypes.HWND(hwnd), ctypes.byref(c_rect))
        cur_cw = int(c_rect.right - c_rect.left)
        cur_ch = int(c_rect.bottom - c_rect.top)

        if target_client_size and (cur_cw, cur_ch) != tuple(target_client_size):
            tw, th = int(target_client_size[0]), int(target_client_size[1])
            outer_w = tw + ((w_rect.right - w_rect.left) - cur_cw)
            outer_h = th + ((w_rect.bottom - w_rect.top) - cur_ch)
            work = wintypes.RECT()
            user32.SystemParametersInfoW(0x0030, 0, ctypes.byref(work), 0)
            nx = max(int(work.left), min(int(w_rect.left), int(work.right) - outer_w))
            ny = max(int(work.top), min(int(w_rect.top), int(work.bottom) - outer_h))
            user32.SetWindowPos(
                wintypes.HWND(hwnd),
                wintypes.HWND(0),
                nx, ny, outer_w, outer_h,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            )
            time.sleep(0.45)
            user32.GetClientRect(wintypes.HWND(hwnd), ctypes.byref(c_rect))
            cur_cw = int(c_rect.right - c_rect.left)
            cur_ch = int(c_rect.bottom - c_rect.top)

        probe_after = _query_window_guard(self.python3_exe, self.tools["scripts_dir"], pid, exe_name)
        fg_after = probe_after.get("fg") or {}
        if fg_after.get("pid") == pid:
            raise RuntimeError("Owned game became foreground during background calibration!")
        if target_client_size and (cur_cw, cur_ch) != tuple(target_client_size):
            raise RuntimeError("Client size (%d,%d) != requested %r" % (cur_cw, cur_ch, target_client_size))

        return {
            "hwnd": hwnd,
            "client_width": cur_cw,
            "client_height": cur_ch,
            "dwm_donotround": True,
            "foreground_unchanged": (fg_before.get("hwnd") == fg_after.get("hwnd")),
        }

    def audit_client_logs(self, since_marker=None):
        """Gate 3: Verify 0 new [UI][error] and 0 Python Tracebacks since ``since_marker``."""
        raw = self.exec_mcdk(["mcdk.py", "call", "get_latest_logs"])
        try:
            payload = json.loads(raw)
        except Exception:
            payload = None
        if isinstance(payload, dict) and payload.get("isError"):
            raise RuntimeError("MCDK get_latest_logs returned error")
        if isinstance(payload, dict) and "content" in payload:
            raw = "\n".join(item.get("text", "") for item in payload["content"])
        lines = raw.splitlines()
        marker_found = True
        if since_marker:
            idx = None
            for i, ln in enumerate(lines):
                if since_marker in ln:
                    idx = i
                    break
            if idx is None:
                marker_found = False
            else:
                lines = lines[idx + 1:]
        ui_errors = [ln for ln in lines if "[ui][error]" in ln.lower()]
        tracebacks = [ln for ln in lines if "Traceback (most recent call last)" in ln]
        return {
            "since_marker": since_marker,
            "marker_found": marker_found,
            "ui_error_count": len(ui_errors),
            "traceback_count": len(tracebacks),
            "ui_errors_sample": ui_errors[:5],
            "tracebacks_sample": tracebacks[:5],
        }

    def capture_wgc_png(self, status, out_png):
        """Gate 4: Pure-background WGC capture with foreground & magenta checks."""
        _enable_dpi_awareness()
        pid = int(status["game_pid"])
        identity = str(status["game_identity"])
        exe_name = os.path.basename(status["game_executable"])

        before = _query_window_guard(self.python3_exe, self.tools["scripts_dir"], pid, exe_name)
        guard = before.get("guard") or {}
        win = before.get("window")
        fg_before = before.get("fg") or {}
        if win is None:
            raise RuntimeError("Owned game PID %d has no visible window" % pid)
        if win.get("minimized"):
            raise RuntimeError("Owned game is minimized; activation/restoration is forbidden")
        if not guard.get("background_safe") or not guard.get("window_noactivate"):
            raise RuntimeError("Unsafe background window guard state: %r" % (guard,))

        u_out = _u(out_png)
        parent = os.path.dirname(u_out)
        if parent and not os.path.isdir(parent):
            os.makedirs(parent)
        if os.path.isfile(u_out):
            os.unlink(u_out)

        rc, out, err = _run_subprocess([
            _to_utf8(self.tools["wgc_exe"]),
            str(win["hwnd"]),
            str(pid),
            identity,
            _to_utf8(os.path.abspath(u_out)),
        ], timeout=20)
        after = _query_window_guard(self.python3_exe, self.tools["scripts_dir"], pid, exe_name)
        fg_after = after.get("fg") or {}

        if rc != 0:
            raise RuntimeError("native_wgc_capture.exe failed (%d): %s" % (rc, err or out))
        frame = json.loads(out.strip())
        if not frame.get("ok"):
            raise RuntimeError("WGC frame capture failed: %r" % (frame,))
        if fg_after.get("pid") == pid:
            raise RuntimeError("Owned game became foreground during WGC capture!")

        png_info = inspect_png_pure_stdlib(u_out)
        if png_info["missing_magenta_pixels"] > 0:
            raise RuntimeError(
                "Missing-texture magenta checkerboard (%d sampled pixels) detected in %s!"
                % (png_info["missing_magenta_pixels"], _to_utf8(u_out))
            )
        return {
            "capture_method": "windows_graphics_capture_background",
            "ok": True,
            "background_safe": True,
            "window_noactivate": True,
            "foreground_unchanged": (
                fg_before.get("hwnd") == fg_after.get("hwnd")
                and fg_before.get("pid") == fg_after.get("pid")
            ),
            "hwnd": win["hwnd"],
            "pid": pid,
            "width": png_info["width"],
            "height": png_info["height"],
            "mean_luma": png_info["mean_luma"],
            "missing_magenta_pixels": png_info["missing_magenta_pixels"],
            "path": _to_utf8(u_out),
        }

    def run_probe_script(self, tmp_dir, filename, py2_code):
        probe_path = os.path.join(_u(tmp_dir), _u(filename))
        with open(probe_path, "wb") as fp:
            fp.write(py2_code.encode("utf-8"))
        raw = self.exec_mcdk(["mcdk.py", "exec", _to_utf8(probe_path)], timeout=45)
        parsed = json.loads(raw) if raw else {}
        if isinstance(parsed, (str, bytes) if sys.version_info[0] >= 3 else basestring):
            try:
                parsed = json.loads(parsed)
            except Exception:
                pass
        return parsed


def _parse_resolutions(csv_str):
    if not csv_str:
        return [{"phys_width": 1280, "phys_height": 720, "gui_scale": 3.0}]
    out = []
    for tok in csv_str.split(","):
        tok = tok.strip().lower()
        if not tok:
            continue
        scale = None
        if "@" in tok:
            sz_s, sc_s = tok.split("@", 1)
            scale = float(sc_s)
        else:
            sz_s = tok
        w_s, h_s = sz_s.split("x")
        out.append({"phys_width": int(w_s), "phys_height": int(h_s), "gui_scale": scale})
    return out


def _parse_seeds(raw_seeds, raw_range):
    seeds = []
    if raw_seeds:
        for tok in raw_seeds.split(","):
            tok = tok.strip()
            if tok:
                seeds.append(int(tok))
    if raw_range:
        a, b = raw_range.split(":")
        for s in range(int(a), int(b) + 1):
            if s not in seeds:
                seeds.append(s)
    return seeds


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Pure-background NetEase 3.11 calibration stager & WGC capture driver"
    )
    parser.add_argument("--atomic", default="", help="'all' or comma-separated atomic case IDs")
    parser.add_argument("--fuzz-seeds", default="", help="Comma-separated fuzzer seeds")
    parser.add_argument("--fuzz-range", default="", help="Inclusive fuzzer seed range START:END")
    parser.add_argument("--pyreact-demo", default="", help="Comma-separated PyreactMC demos (CounterDemo,Game2048Demo,AnimationDemo)")
    parser.add_argument("--oreui-board", default="", help="Comma-separated pyreact-ore-ui board IDs (t1_5state_matrix,t1_b1,...)")
    parser.add_argument("--resolutions", default="1280x720@3", help="CSV of WxH[@S] client sizes")
    parser.add_argument("--touch-mode", action="store_true")
    parser.add_argument("--stage-dir", default="", help="Directory for temporary staged addon (auto temp dir if omitted)")
    parser.add_argument("--out-dir", default="netease311_captures")
    parser.add_argument("--reuse-session", default="", help="Reuse an existing managed background session.json")
    parser.add_argument("--owner", default="mcui-calibration")
    parser.add_argument("--python3", default=DEFAULT_PYTHON3_EXE)
    parser.add_argument("--game-exe", default=DEFAULT_NETEASE_GAME_EXE)
    parser.add_argument("--pyreact-repo", default=None)
    parser.add_argument("--oreui-repo", default=None)
    parser.add_argument("--settle-sec", type=float, default=0.6, help="Seconds to wait after screen switch before WGC capture")
    parser.add_argument("--keep-stage", action="store_true", help="Do not delete temporary staged addon on exit")
    parser.add_argument("--dry-run-stage", action="store_true", help="Stage temporary addon, validate, and exit without launching game")
    args = parser.parse_args(argv)

    u_suite = atomic_suite_dir()
    atomic_manifest = _read_json(os.path.join(u_suite, u"suite_manifest.json"))
    all_atomic_ids = [_to_utf8(c["id"]) for c in atomic_manifest.get("cases", [])]

    atomic_ids = []
    if args.atomic:
        if args.atomic.strip().lower() == "all":
            atomic_ids = list(all_atomic_ids)
        else:
            for tok in args.atomic.split(","):
                tok = tok.strip()
                if tok:
                    if tok not in all_atomic_ids:
                        raise ValueError("Unknown atomic case ID: %r" % (tok,))
                    atomic_ids.append(tok)

    fuzz_seeds = _parse_seeds(args.fuzz_seeds, args.fuzz_range)
    demos = [t.strip() for t in args.pyreact_demo.split(",") if t.strip()]
    boards = [t.strip() for t in args.oreui_board.split(",") if t.strip()]
    resolutions = _parse_resolutions(args.resolutions)

    if not (atomic_ids or fuzz_seeds or demos or boards):
        parser.error("Specify at least one of --atomic, --fuzz-seeds/--fuzz-range, --pyreact-demo, or --oreui-board")

    auto_stage = not bool(args.stage_dir)
    stage_dir = _u(args.stage_dir) if args.stage_dir else _u(tempfile.mkdtemp(prefix="mcui_cal_addon_"))

    try:
        staged = stage_calibration_addon(
            stage_dir=stage_dir,
            include_atomic=bool(atomic_ids),
            fuzz_seeds=fuzz_seeds,
            include_pyreact=bool(demos or boards),
            include_oreui=bool(boards),
            pyreact_repo=args.pyreact_repo,
            oreui_repo=args.oreui_repo,
            suite_dir=u_suite,
        )
        if args.dry_run_stage:
            print(json.dumps({"dry_run_stage": True, "staged": staged}, indent=2, ensure_ascii=False))
            return 0

        u_out = _u(args.out_dir)
        if not os.path.isdir(u_out):
            os.makedirs(u_out)

        driver = BackgroundNetEase311Driver(
            python3_exe=args.python3,
            game_exe=args.game_exe,
            oreui_repo=args.oreui_repo,
            owner=args.owner,
        )
        try:
            if args.reuse_session:
                driver.attach(args.reuse_session)
            else:
                driver.start(stage_dir)

            # Wait until CalibrationClientSystem is live in game
            t_end = time.time() + 40.0
            while time.time() < t_end:
                try:
                    m = driver.run_probe_script(
                        u_out,
                        "_wait_cal_ready.py",
                        "import json\nfrom mcui_calibration_mod import client_system\n"
                        "_result = json.dumps(client_system.get_screen_metrics())\n",
                    )
                    if isinstance(m, dict) and m.get("ready") and m.get("ui_init_done") and m.get("view_info"):
                        break
                except Exception:
                    pass
                time.sleep(0.8)
            else:
                raise RuntimeError("Timed out waiting for CalibrationClientSystem readiness")

            # Build capture task list
            tasks = []
            for aid in atomic_ids:
                tasks.append(("raw", aid, aid))
            for s in fuzz_seeds:
                fid = "fuzz_seed_%d" % s
                tasks.append(("raw", fid, fid))
            for d in demos:
                tasks.append(("pyreact", "pyreact_" + d, d))
            for b in boards:
                tasks.append(("oreui", "oreui_" + b, b))

            capture_records = []
            failures = []

            for res in resolutions:
                status = driver.status()
                win_cal = driver.calibrate_background_window(
                    status, (res["phys_width"], res["phys_height"])
                )
                for kind, case_id, target in tasks:
                    tag = make_case_tag(case_id, res["phys_width"], res["phys_height"], res.get("gui_scale"))
                    marker = "MCUI_CAL_%s_%d" % (tag, int(time.time() * 1000))
                    if kind == "raw":
                        code = (
                            "import json\n"
                            "from mcui_calibration_mod import client_system\n"
                            "print('[%s]')\n"
                            "sw = client_system.switch_raw_screen(%r, tag=%r)\n"
                            "m = client_system.get_screen_metrics()\n"
                            "_result = json.dumps({'switch': sw, 'metrics': m})\n"
                        ) % (marker, target, tag)
                    elif kind == "pyreact":
                        code = (
                            "import json\n"
                            "from mcui_calibration_mod import client_system\n"
                            "print('[%s]')\n"
                            "sw = client_system.switch_pyreact_demo(%r)\n"
                            "m = client_system.get_screen_metrics()\n"
                            "_result = json.dumps({'switch': sw, 'metrics': m})\n"
                        ) % (marker, target)
                    else:
                        code = (
                            "import json\n"
                            "from mcui_calibration_mod import client_system\n"
                            "print('[%s]')\n"
                            "sw = client_system.switch_oreui_board(%r, touch_mode=%r)\n"
                            "m = client_system.get_screen_metrics()\n"
                            "_result = json.dumps({'switch': sw, 'metrics': m})\n"
                        ) % (marker, target, bool(args.touch_mode))

                    try:
                        sw_res = driver.run_probe_script(u_out, "_switch_case.py", code)
                        # Wait until a non-HUD screen is actually mounted before settling & capturing
                        t_mount = time.time() + 6.0
                        last_m = sw_res.get("metrics") if isinstance(sw_res, dict) else {}
                        while time.time() < t_mount:
                            top_ui = (last_m or {}).get("top_ui")
                            if top_ui and top_ui not in ("-1", "hud_screen"):
                                break
                            time.sleep(0.25)
                            try:
                                last_m = driver.run_probe_script(
                                    u_out,
                                    "_poll_mounted.py",
                                    "import json\nfrom mcui_calibration_mod import client_system\n"
                                    "_result = json.dumps(client_system.get_screen_metrics())\n",
                                )
                            except Exception:
                                pass
                        if isinstance(sw_res, dict):
                            sw_res["metrics_after_mount"] = last_m
                        time.sleep(float(args.settle_sec))
                        log_audit = driver.audit_client_logs(since_marker=marker)
                        png_path = os.path.join(u_out, _u(tag + "_netease311.png"))
                        cap = driver.capture_wgc_png(status, png_path)
                        rec = {
                            "case_tag": tag,
                            "case_id": case_id,
                            "kind": kind,
                            "window_calibration": win_cal,
                            "switch": sw_res,
                            "log_audit": log_audit,
                            "capture": cap,
                            "passed": (
                                bool(cap.get("foreground_unchanged"))
                                and bool(win_cal.get("foreground_unchanged"))
                                and log_audit.get("ui_error_count", 0) == 0
                                and log_audit.get("traceback_count", 0) == 0
                            ),
                        }
                        _write_json(os.path.join(u_out, _u(tag + "_netease311.json")), rec)
                        capture_records.append(rec)
                        print("[%s] %-52s -> %s" % ("PASS" if rec["passed"] else "FAIL", tag, cap["path"]))
                    except Exception as exc:
                        failures.append({"case_tag": tag, "error": _to_utf8(str(exc))})
                        print("[ERR ] %s: %s" % (tag, exc))

            summary = {
                "total": len(capture_records) + len(failures),
                "captured": len(capture_records),
                "passed": sum(1 for r in capture_records if r.get("passed")),
                "failures": failures,
                "records": capture_records,
            }
            _write_json(os.path.join(u_out, u"netease311_summary.json"), summary)
            return 0 if (not failures and summary["passed"] == summary["captured"]) else 1
        finally:
            if driver._owns_instance:
                try:
                    driver.stop(force=False)
                except Exception:
                    try:
                        driver.stop(force=True)
                    except Exception:
                        pass
    finally:
        if auto_stage and not args.keep_stage and not args.dry_run_stage:
            shutil.rmtree(stage_dir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
