# -*- coding: utf-8 -*-
"""Headless MCUI batch runner (Python 2.7.13 pure stdlib).

Runs any combination of:
  - Atomic Conformance Suite cases (``tests/fixtures/atomic_suite/``)
  - Deterministic seeded 2D JsonUI fuzzer seeds (``fuzzer.py``)
  - ``PyreactMC`` Demo screens (``CounterDemo``, ``Game2048Demo``, ``AnimationDemo``)
  - ``pyreact-ore-ui`` showcase boards (``t1_5state_matrix``, ``t1_b1``, ``settings_acc``, ...)

For each ``(case, resolution)`` pair, writes:
  - ``<case_tag>_headless.png``
  - ``<case_tag>_tree.json``
  - ``<case_tag>_sounds.json``
  - ``<case_tag>_masks.json``
  - ``<case_tag>_meta.json``
plus a batch ``headless_summary.json`` in ``--out-dir``.
"""

import argparse
import json
import os
import shutil
import sys
import tempfile
import time

# Allow running directly as a script under D:\Program\Python27\python.exe
_THIS_DIR = os.path.dirname(os.path.abspath(__file__))
_PY27_ROOT = os.path.dirname(os.path.dirname(_THIS_DIR))
if _PY27_ROOT not in sys.path:
    sys.path.insert(0, _PY27_ROOT)

from mcui_headless.compat import (
    parse_json_utf8,
    to_fs_unicode_path,
    to_json_utf8,
    to_py2_native,
    to_utf8_str,
)
from mcui_headless.runner import HeadlessSession
from mcui_headless.calibration import (
    DEFAULT_NETEASE_DATA_ROOT,
    atomic_suite_dir,
    default_oreui_repo,
    default_pyreact_repo,
)
from mcui_headless.calibration.fuzzer import write_fuzz_pack

PYREACT_DEMOS = ("CounterDemo", "Game2048Demo", "AnimationDemo")

OREUI_BOARDS = (
    "t1_5state_matrix",
    "t1_b1",
    "t1_b2",
    "t1_b3",
    "t1_b4",
    "calibration",
    "settings_acc",
    "settings_video",
    "settings_touch",
    "settings_ingame",
    "worlds_edit",
)


def format_scale_tag(gui_scale):
    if gui_scale is None or float(gui_scale) <= 0.0:
        return "auto"
    val = float(gui_scale)
    if abs(val - round(val)) < 1e-6:
        return str(int(round(val)))
    return ("%g" % val).replace(".", "p")


def make_case_tag(case_id, phys_width, phys_height, gui_scale):
    return "%s__%dx%d_s%s" % (
        to_utf8_str(case_id),
        int(phys_width),
        int(phys_height),
        format_scale_tag(gui_scale),
    )


def parse_resolution_spec(spec):
    """Parse ``'1280x720@3'`` or ``'1920x1020@4'`` or ``'1280x720'``."""
    raw = to_utf8_str(spec).strip().lower()
    gui_scale = None
    if "@" in raw:
        size_part, scale_part = raw.split("@", 1)
        gui_scale = float(scale_part)
    else:
        size_part = raw
    parts = size_part.split("x")
    if len(parts) != 2:
        raise ValueError("Invalid resolution spec (expected WxH[@S]): %r" % (spec,))
    return {
        "phys_width": int(parts[0]),
        "phys_height": int(parts[1]),
        "gui_scale": gui_scale,
    }


def parse_resolutions_csv(csv_str):
    if not csv_str:
        return None
    out = []
    for tok in csv_str.split(","):
        tok = tok.strip()
        if tok:
            out.append(parse_resolution_spec(tok))
    return out if out else None


def load_atomic_manifest(suite_dir=None):
    base = to_fs_unicode_path(suite_dir) if suite_dir else atomic_suite_dir()
    manifest_path = os.path.join(base, u"suite_manifest.json")
    with open(manifest_path, "rb") as fp:
        return parse_json_utf8(fp.read())


def filter_atomic_cases(manifest, selector):
    cases = manifest.get("cases", [])
    if not selector:
        return []
    raw = to_utf8_str(selector).strip()
    if raw.lower() == "all":
        return list(cases)

    wanted = [tok.strip() for tok in raw.split(",") if tok.strip()]
    selected = []
    seen = set()
    for token in wanted:
        if token.startswith("category:"):
            cat = token.split(":", 1)[1].strip().lower()
            for c in cases:
                if c.get("category", "").lower() == cat and c["id"] not in seen:
                    selected.append(c)
                    seen.add(c["id"])
        else:
            matched = False
            for c in cases:
                if c["id"] == token or str(c.get("index")) == token:
                    if c["id"] not in seen:
                        selected.append(c)
                        seen.add(c["id"])
                    matched = True
            if not matched:
                raise ValueError("Unknown atomic case selector: %r" % (token,))
    return selected


def _write_json_pretty(path, obj):
    u_path = to_fs_unicode_path(path)
    parent = os.path.dirname(u_path)
    if parent and not os.path.isdir(parent):
        os.makedirs(parent)
    # Normalize strings through to_json_utf8 -> json.loads so Py2 mixed str/unicode never fails
    clean = json.loads(to_json_utf8(obj).decode("utf-8"))
    text = json.dumps(clean, indent=2, ensure_ascii=False, sort_keys=False) + u"\n"
    with open(u_path, "wb") as fp:
        fp.write(text.encode("utf-8"))


def _resolve_xy(step, gui_scale):
    if "phys_x" in step and "phys_y" in step:
        return float(step["phys_x"]), float(step["phys_y"])
    scale = float(gui_scale) if gui_scale and float(gui_scale) > 0.0 else 1.0
    return float(step.get("logical_x", 0.0)) * scale, float(step.get("logical_y", 0.0)) * scale


def execute_interactions(session, screen_id, interactions, gui_scale):
    """Execute a declarative interaction sequence against ``session``."""
    event_count = 0
    for step in (interactions or []):
        op = to_utf8_str(step.get("op", ""))
        if op == "settle":
            frames = int(step.get("frames", 2))
            dt = float(step.get("dt", 1.0 / 60.0))
            event_count += len(session.settle(frames=frames, dt=dt))
        elif op == "tick":
            dt = float(step.get("dt", 1.0 / 60.0))
            event_count += len(session.step_frame(dt=dt))
        elif op == "move_mouse":
            px, py = _resolve_xy(step, gui_scale)
            event_count += len(session.move_mouse(px, py))
        elif op == "mouse_down":
            px, py = _resolve_xy(step, gui_scale)
            event_count += len(session.mouse_down(px, py, button=int(step.get("button", 0))))
        elif op == "mouse_up":
            px, py = _resolve_xy(step, gui_scale)
            event_count += len(session.mouse_up(px, py, button=int(step.get("button", 0))))
        elif op == "click":
            px, py = _resolve_xy(step, gui_scale)
            event_count += len(session.click(
                px, py,
                button=int(step.get("button", 0)),
                settle_frames=int(step.get("settle_frames", 1)),
            ))
        elif op == "wheel":
            px, py = _resolve_xy(step, gui_scale)
            event_count += len(session.wheel(px, py, float(step.get("delta_y", -1.0))))
        elif op == "key_text":
            raw_text = step.get("text", "")
            u_text = raw_text.decode("utf-8") if isinstance(raw_text, str) else raw_text
            for ch in u_text:
                ch_utf8 = ch.encode("utf-8")
                code = ord(ch) if ord(ch) < 128 else 0
                event_count += len(session.key_press(code, True, text=ch_utf8))
                event_count += len(session.key_press(code, False))
        elif op == "set_toggle":
            session.bridge.call(
                "set_toggle_state",
                screen_id=screen_id,
                path=to_utf8_str(step["path"]),
                checked=bool(step.get("checked", True)),
            )
        elif op == "set_slider":
            session.bridge.call(
                "set_slider_value",
                screen_id=screen_id,
                path=to_utf8_str(step["path"]),
                value=float(step.get("value", 0.0)),
            )
        elif op == "set_edit_text":
            session.bridge.call(
                "set_edit_text",
                screen_id=screen_id,
                path=to_utf8_str(step["path"]),
                text=to_utf8_str(step.get("text", "")),
            )
        elif op == "set_scroll":
            session.bridge.call(
                "set_scroll_pos",
                screen_id=screen_id,
                path=to_utf8_str(step["path"]),
                pos=float(step.get("pos", 0.0)),
            )
        elif op == "set_global_bindings":
            session.set_global_bindings(step.get("bindings", {}), screen_id=screen_id)
        else:
            raise ValueError("Unsupported interaction op: %r" % (op,))
    return event_count


def evaluate_assertions(assertions, render_info, sounds, masks):
    """Evaluate declarative assertions from ``suite_manifest.json``."""
    failures = []
    if not assertions:
        return failures
    sprite_cmds = int((render_info or {}).get("sprite_cmds", 0))
    glyph_cmds = int((render_info or {}).get("glyph_cmds", 0))

    min_sprites = assertions.get("min_sprite_cmds")
    if min_sprites is not None and sprite_cmds < int(min_sprites):
        failures.append("sprite_cmds %d < expected min %d" % (sprite_cmds, int(min_sprites)))

    min_glyphs = assertions.get("min_glyph_cmds")
    if min_glyphs is not None and glyph_cmds < int(min_glyphs):
        failures.append("glyph_cmds %d < expected min %d" % (glyph_cmds, int(min_glyphs)))

    sound_names = [to_utf8_str(s.get("sound_name", "")) for s in (sounds or []) if isinstance(s, dict)]
    for expected_snd in assertions.get("expect_sounds", []):
        if to_utf8_str(expected_snd) not in sound_names:
            failures.append("missing expected sound %r (got %r)" % (expected_snd, sound_names))

    for forbidden_snd in assertions.get("forbid_sounds", []):
        if to_utf8_str(forbidden_snd) in sound_names:
            failures.append("forbidden sound fired: %r" % (forbidden_snd,))

    expect_masks = assertions.get("expect_excluded_masks")
    if expect_masks is not None and len(masks or []) < int(expect_masks):
        failures.append("excluded_masks count %d < expected %d" % (len(masks or []), int(expect_masks)))

    return failures


def _save_case_artifacts(session, screen_id, out_dir, case_tag, assertions=None, extra_meta=None):
    u_out = to_fs_unicode_path(out_dir)
    if not os.path.isdir(u_out):
        os.makedirs(u_out)

    tag_u = to_fs_unicode_path(case_tag)
    png_path = os.path.join(u_out, tag_u + u"_headless.png")
    tree_path = os.path.join(u_out, tag_u + u"_tree.json")
    sounds_path = os.path.join(u_out, tag_u + u"_sounds.json")
    masks_path = os.path.join(u_out, tag_u + u"_masks.json")
    meta_path = os.path.join(u_out, tag_u + u"_meta.json")

    render_info = session.render_png(png_path, draw_placeholders=False) or {}
    tree = session.dump_tree(screen_id=screen_id)
    sounds = session.get_sound_log(clear=False) or []
    masks = render_info.get("excluded_masks", []) if isinstance(render_info, dict) else []
    screen_info = session.get_screen_info() or {}

    _write_json_pretty(tree_path, tree)
    _write_json_pretty(sounds_path, sounds)
    _write_json_pretty(masks_path, masks)

    assertion_failures = evaluate_assertions(assertions, render_info, sounds, masks)
    meta = {
        "case_tag": to_utf8_str(case_tag),
        "screen_id": to_utf8_str(screen_id),
        "screen_info": screen_info,
        "render_info": render_info,
        "sound_count": len(sounds),
        "excluded_mask_count": len(masks),
        "assertion_failures": assertion_failures,
        "passed": len(assertion_failures) == 0,
        "artifacts": {
            "png": to_utf8_str(png_path),
            "tree": to_utf8_str(tree_path),
            "sounds": to_utf8_str(sounds_path),
            "masks": to_utf8_str(masks_path),
            "meta": to_utf8_str(meta_path),
        },
    }
    if extra_meta:
        meta.update(extra_meta)
    _write_json_pretty(meta_path, meta)
    return meta


def _build_engine_config(game_data_root, extra_packs, res, locale="zh_CN", touch_mode=False):
    cfg = {
        "game_data_root": to_utf8_str(game_data_root),
        "extra_packs": [to_utf8_str(p) for p in extra_packs],
        "phys_width": int(res["phys_width"]),
        "phys_height": int(res["phys_height"]),
        "locale": to_utf8_str(locale),
        "touch_mode": bool(touch_mode),
        "platform": 0,
        "safe_area_insets": [0.0, 0.0, 0.0, 0.0],
    }
    if res.get("gui_scale") is not None:
        cfg["gui_scale"] = float(res["gui_scale"])
    return cfg


def run_raw_screen_case(case_id, screen_def, extra_packs, res, out_dir,
                        game_data_root=DEFAULT_NETEASE_DATA_ROOT,
                        dll_path=None, transport=None, locale="zh_CN",
                        touch_mode=False, global_bindings=None,
                        interactions=None, assertions=None, category="raw"):
    """Run a single raw JsonUI screen (atomic or fuzzer) in a fresh ``HeadlessSession``."""
    t0 = time.time()
    cfg = _build_engine_config(game_data_root, extra_packs, res, locale=locale, touch_mode=touch_mode)
    screen_id = to_utf8_str(case_id)
    case_tag = make_case_tag(case_id, res["phys_width"], res["phys_height"], res.get("gui_scale"))

    with HeadlessSession(config=cfg, dll_path=dll_path, transport=transport,
                         auto_install=False, touch_mode=touch_mode) as session:
        session.bridge.call(
            "create_screen",
            screen_id=screen_id,
            screen_def=to_utf8_str(screen_def),
            is_hud=False,
            push=True,
        )
        if global_bindings:
            session.set_global_bindings(global_bindings, screen_id=screen_id)
        session.bridge.call("update_screen", screen_id=screen_id, force_update=True)
        screen_info = session.get_screen_info() or {}
        eff_scale = screen_info.get("gui_scale") or res.get("gui_scale") or 1.0
        dispatched = execute_interactions(
            session,
            screen_id,
            interactions if interactions is not None else [{"op": "settle", "frames": 2}],
            eff_scale,
        )
        elapsed_ms = round((time.time() - t0) * 1000.0, 2)
        return _save_case_artifacts(
            session,
            screen_id,
            out_dir,
            case_tag,
            assertions=assertions,
            extra_meta={
                "kind": category,
                "case_id": to_utf8_str(case_id),
                "screen_def": to_utf8_str(screen_def),
                "dispatched_events": dispatched,
                "elapsed_ms": elapsed_ms,
            },
        )


def _stage_pyreact_base_pack(pyreact_repo):
    """Create a read-only-safe temp resource pack containing ``PyreactBase.json``."""
    tmp_pack = to_fs_unicode_path(tempfile.mkdtemp(prefix="mcui_pyreact_base_"))
    ui_dir = os.path.join(tmp_pack, u"ui")
    os.makedirs(ui_dir)
    src_json = os.path.join(to_fs_unicode_path(pyreact_repo), u"jsonui", u"PyreactBase.json")
    if not os.path.isfile(src_json):
        shutil.rmtree(tmp_pack, ignore_errors=True)
        raise IOError("Missing PyreactBase.json at: %s" % to_utf8_str(src_json))
    shutil.copy2(src_json, os.path.join(ui_dir, u"PyreactBase.json"))
    with open(os.path.join(ui_dir, u"_ui_defs.json"), "wb") as fp:
        fp.write(b'{\n  "ui_defs": ["ui/PyreactBase.json"]\n}\n')
    return tmp_pack


def _purge_modules(prefixes):
    for mod_name in list(sys.modules.keys()):
        for pref in prefixes:
            if mod_name == pref or mod_name.startswith(pref + "."):
                sys.modules.pop(mod_name, None)
                break


def run_pyreact_demo_case(demo_name, res, out_dir,
                          pyreact_repo=None,
                          game_data_root=DEFAULT_NETEASE_DATA_ROOT,
                          dll_path=None, transport=None, locale="zh_CN",
                          touch_mode=False, settle_frames=6):
    """Run a ``PyreactMC`` Demo (``CounterDemo``, ``Game2048Demo``, ``AnimationDemo``)."""
    t0 = time.time()
    pyreact_root = to_fs_unicode_path(pyreact_repo) if pyreact_repo else default_pyreact_repo()
    tmp_pack = _stage_pyreact_base_pack(pyreact_root)
    pyreact_root_str = pyreact_root.encode(sys.getfilesystemencoding() or "mbcs") if isinstance(pyreact_root, unicode) else pyreact_root
    added_sys_path = False

    try:
        if pyreact_root_str not in sys.path:
            sys.path.insert(0, pyreact_root_str)
            added_sys_path = True

        _purge_modules(("pyreact", "examples", "_pyreact_pkg"))
        cfg = _build_engine_config(game_data_root, [tmp_pack], res, locale=locale, touch_mode=touch_mode)
        case_id = "pyreact_" + to_utf8_str(demo_name)
        case_tag = make_case_tag(case_id, res["phys_width"], res["phys_height"], res.get("gui_scale"))

        with HeadlessSession(config=cfg, dll_path=dll_path, transport=transport,
                             auto_install=True, touch_mode=touch_mode) as session:
            import imp
            import pyreact
            pyreact.runtime_init(session.client_system, debug=False)
            session.fire_ui_init_finished()
            session.settle(frames=2)

            # PyreactMC/examples/*.py use `from ..pyreact import *` relative to a parent package.
            # Alias ALL loaded `pyreact.*` submodules so `pyreact.hooks` is never imported twice!
            pkg = imp.new_module("_pyreact_pkg")
            pkg.__path__ = [pyreact_root_str]
            pkg.pyreact = pyreact
            sys.modules["_pyreact_pkg"] = pkg
            for _mname, _mobj in list(sys.modules.items()):
                if _mname == "pyreact" or _mname.startswith("pyreact."):
                    sys.modules["_pyreact_pkg." + _mname] = _mobj
            ex_pkg = imp.new_module("_pyreact_pkg.examples")
            ex_pkg.__path__ = [os.path.join(pyreact_root_str, "examples")]
            sys.modules["_pyreact_pkg.examples"] = ex_pkg

            if demo_name == "CounterDemo":
                from _pyreact_pkg.examples.CounterDemo import CounterDemo as demo_cls
            elif demo_name == "Game2048Demo":
                from _pyreact_pkg.examples.Game2048Demo import Game2048Demo as demo_cls
            elif demo_name == "AnimationDemo":
                from _pyreact_pkg.examples.AnimationDemo import AnimationDemo as demo_cls
            else:
                raise ValueError("Unknown PyreactMC demo: %r" % (demo_name,))

            pyreact.navigator.push(demo_cls)
            # Advance a deterministic virtual clock during settle so PyreactMC `Animated`
            # enter transitions (e.g. Game2048Demo 0.2s tile spawn) complete deterministically.
            _real_time_fn = time.time
            _vclock = [_real_time_fn()]
            def _fake_time():
                return _vclock[0]
            time.time = _fake_time
            try:
                _frames = max(int(settle_frames), 36)
                for _ in range(_frames):
                    _vclock[0] += 1.0 / 60.0
                    session.step_frame(1.0 / 60.0)
            finally:
                time.time = _real_time_fn
            screen_id = session._resolve_screen_id(None)
            elapsed_ms = round((time.time() - t0) * 1000.0, 2)
            return _save_case_artifacts(
                session,
                screen_id,
                out_dir,
                case_tag,
                extra_meta={
                    "kind": "pyreact_demo",
                    "case_id": case_id,
                    "demo_name": to_utf8_str(demo_name),
                    "elapsed_ms": elapsed_ms,
                },
            )
    finally:
        if added_sys_path and pyreact_root_str in sys.path:
            sys.path.remove(pyreact_root_str)
        _purge_modules(("pyreact", "examples", "_pyreact_pkg"))
        shutil.rmtree(tmp_pack, ignore_errors=True)


def run_oreui_board_case(board_id, res, out_dir,
                         pyreact_repo=None, oreui_repo=None,
                         game_data_root=DEFAULT_NETEASE_DATA_ROOT,
                         dll_path=None, transport=None, locale="zh_CN",
                         touch_mode=False, settle_frames=8):
    """Run a ``pyreact-ore-ui`` showcase board (e.g. ``t1_5state_matrix``, ``t1_b1``, ``settings_acc``)."""
    t0 = time.time()
    pyreact_root = to_fs_unicode_path(pyreact_repo) if pyreact_repo else default_pyreact_repo()
    oreui_root = to_fs_unicode_path(oreui_repo) if oreui_repo else default_oreui_repo()
    oreui_rp = os.path.join(oreui_root, u"resource_pack")
    showcase_bp = os.path.join(oreui_root, u"examples", u"showcase_addon", u"behavior_pack")
    tmp_pack = _stage_pyreact_base_pack(pyreact_root)

    fs_enc = sys.getfilesystemencoding() or "mbcs"
    added_paths = []
    for p in (showcase_bp, oreui_root, pyreact_root):
        p_str = p.encode(fs_enc) if isinstance(p, unicode) else p
        if p_str not in sys.path:
            sys.path.insert(0, p_str)
            added_paths.append(p_str)

    try:
        _purge_modules(("oreui", "oreui_showcase", "pyreact"))
        extra_packs = [oreui_rp, tmp_pack]
        cfg = _build_engine_config(game_data_root, extra_packs, res, locale=locale, touch_mode=touch_mode)
        case_id = "oreui_" + to_utf8_str(board_id)
        case_tag = make_case_tag(case_id, res["phys_width"], res["phys_height"], res.get("gui_scale"))

        with HeadlessSession(config=cfg, dll_path=dll_path, transport=transport,
                             auto_install=True, touch_mode=touch_mode) as session:
            import pyreact
            import oreui
            oreui.configure_pyreact(pyreact)
            from oreui.core import set_animations_enabled, set_input_mode, set_oracle_mode
            from oreui_showcase import boards

            pyreact.runtime_init(session.client_system, debug=False)
            session.fire_ui_init_finished()
            session.settle(frames=2)

            set_input_mode(1 if touch_mode else 2)
            set_animations_enabled(False)
            set_oracle_mode(True, (49.0 / 255.0, 50.0 / 255.0, 51.0 / 255.0, 1.0))

            element = boards.build_board(to_utf8_str(board_id))
            pyreact.navigator.push(element)
            session.settle(frames=int(settle_frames))
            screen_id = session._resolve_screen_id(None)
            elapsed_ms = round((time.time() - t0) * 1000.0, 2)
            return _save_case_artifacts(
                session,
                screen_id,
                out_dir,
                case_tag,
                extra_meta={
                    "kind": "oreui_board",
                    "case_id": case_id,
                    "board_id": to_utf8_str(board_id),
                    "elapsed_ms": elapsed_ms,
                },
            )
    finally:
        for p_str in added_paths:
            if p_str in sys.path:
                sys.path.remove(p_str)
        _purge_modules(("oreui", "oreui_showcase", "pyreact"))
        shutil.rmtree(tmp_pack, ignore_errors=True)


def _parse_seed_args(raw_seeds, raw_range):
    seeds = []
    if raw_seeds:
        for tok in raw_seeds.split(","):
            tok = tok.strip()
            if tok:
                seeds.append(int(tok))
    if raw_range:
        parts = raw_range.split(":")
        if len(parts) != 2:
            raise ValueError("Expected --fuzz-range START:END (inclusive), got %r" % (raw_range,))
        for s in range(int(parts[0]), int(parts[1]) + 1):
            if s not in seeds:
                seeds.append(s)
    return seeds


def _select_names(raw, allowed):
    if not raw:
        return []
    val = to_utf8_str(raw).strip()
    if val.lower() == "all":
        return list(allowed)
    out = []
    for tok in val.split(","):
        tok = tok.strip()
        if not tok:
            continue
        if tok not in allowed:
            raise ValueError("Unknown target %r (allowed: %r)" % (tok, allowed))
        if tok not in out:
            out.append(tok)
    return out


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Python 2.7 Headless MCUI batch runner (atomic suite, fuzzer, PyreactMC demos, pyreact-ore-ui boards)"
    )
    parser.add_argument("--atomic", default="", help="'all', comma-separated atomic IDs/indices, or 'category:<name>'")
    parser.add_argument("--fuzz-seeds", default="", help="Comma-separated fuzzer seeds (e.g. 1,2,3)")
    parser.add_argument("--fuzz-range", default="", help="Inclusive fuzzer seed range START:END (e.g. 1:10)")
    parser.add_argument("--pyreact-demo", default="", help="CounterDemo, Game2048Demo, AnimationDemo, or 'all'")
    parser.add_argument("--oreui-board", default="", help="Ore UI board ID (e.g. t1_5state_matrix, t1_b1, settings_acc) or 'all'")
    parser.add_argument("--resolutions", default="", help="Override resolutions CSV, e.g. '1280x720@3,1920x1020@4'")
    parser.add_argument("--touch-mode", action="store_true", help="Enable touch mode")
    parser.add_argument("--locale", default="zh_CN")
    parser.add_argument("--game-data-root", default=DEFAULT_NETEASE_DATA_ROOT)
    parser.add_argument("--dll-path", default=None)
    parser.add_argument("--pyreact-repo", default=None)
    parser.add_argument("--oreui-repo", default=None)
    parser.add_argument("--out-dir", default="headless_out")
    parser.add_argument("--list-cases", action="store_true", help="List all available targets and exit")
    args = parser.parse_args(argv)

    manifest = load_atomic_manifest()
    if args.list_cases:
        print("Atomic Conformance Suite (%d cases):" % len(manifest.get("cases", [])))
        for c in manifest.get("cases", []):
            print("  %02d. %-42s [%s]" % (c["index"], c["id"], c["category"]))
        print("PyreactMC Demos: " + ", ".join(PYREACT_DEMOS))
        print("pyreact-ore-ui Boards: " + ", ".join(OREUI_BOARDS))
        return 0

    override_res = parse_resolutions_csv(args.resolutions)
    atomic_cases = filter_atomic_cases(manifest, args.atomic)
    fuzz_seeds = _parse_seed_args(args.fuzz_seeds, args.fuzz_range)
    pyreact_demos = _select_names(args.pyreact_demo, PYREACT_DEMOS)
    oreui_boards = _select_names(args.oreui_board, OREUI_BOARDS)

    if not (atomic_cases or fuzz_seeds or pyreact_demos or oreui_boards):
        parser.error("Specify at least one of --atomic, --fuzz-seeds/--fuzz-range, --pyreact-demo, or --oreui-board")

    suite_dir = atomic_suite_dir()
    results = []
    errors = []

    # 1. Atomic suite
    for case in atomic_cases:
        res_list = override_res or case.get("resolutions") or [{"phys_width": 1280, "phys_height": 720, "gui_scale": 3.0}]
        for res in res_list:
            try:
                meta = run_raw_screen_case(
                    case_id=case["id"],
                    screen_def=case["screen_def"],
                    extra_packs=[suite_dir],
                    res=res,
                    out_dir=args.out_dir,
                    game_data_root=args.game_data_root,
                    dll_path=args.dll_path,
                    locale=args.locale,
                    touch_mode=bool(args.touch_mode or case.get("touch_mode", False)),
                    global_bindings=case.get("global_bindings"),
                    interactions=case.get("interactions"),
                    assertions=case.get("assertions"),
                    category="atomic:" + case.get("category", ""),
                )
                results.append(meta)
                status_s = "PASS" if meta["passed"] else "FAIL"
                print("[%s] %-52s (%6.1f ms)" % (status_s, meta["case_tag"], meta["elapsed_ms"]))
            except Exception as exc:
                err_rec = {"case_id": case["id"], "resolution": res, "error": to_utf8_str(str(exc))}
                errors.append(err_rec)
                print("[ERR ] %s @ %dx%d: %s" % (case["id"], res["phys_width"], res["phys_height"], exc))

    # 2. Fuzzer seeds
    if fuzz_seeds:
        fuzz_pack_tmp = to_fs_unicode_path(tempfile.mkdtemp(prefix="mcui_fuzz_pack_"))
        try:
            atomic_tex = os.path.join(suite_dir, u"textures", u"atomic")
            write_fuzz_pack(fuzz_seeds, fuzz_pack_tmp, atomic_textures_dir=atomic_tex)
            res_list = override_res or [{"phys_width": 1280, "phys_height": 720, "gui_scale": 3.0}]
            for seed in fuzz_seeds:
                cid = "fuzz_seed_%d" % seed
                sdef = cid + ".screen"
                for res in res_list:
                    try:
                        meta = run_raw_screen_case(
                            case_id=cid,
                            screen_def=sdef,
                            extra_packs=[fuzz_pack_tmp, suite_dir],
                            res=res,
                            out_dir=args.out_dir,
                            game_data_root=args.game_data_root,
                            dll_path=args.dll_path,
                            locale=args.locale,
                            touch_mode=args.touch_mode,
                            category="fuzz",
                        )
                        results.append(meta)
                        print("[PASS] %-52s (%6.1f ms)" % (meta["case_tag"], meta["elapsed_ms"]))
                    except Exception as exc:
                        errors.append({"case_id": cid, "resolution": res, "error": to_utf8_str(str(exc))})
                        print("[ERR ] %s: %s" % (cid, exc))
        finally:
            shutil.rmtree(fuzz_pack_tmp, ignore_errors=True)

    # 3. PyreactMC Demos
    for demo in pyreact_demos:
        res_list = override_res or [{"phys_width": 1280, "phys_height": 720, "gui_scale": 3.0}]
        for res in res_list:
            try:
                meta = run_pyreact_demo_case(
                    demo_name=demo,
                    res=res,
                    out_dir=args.out_dir,
                    pyreact_repo=args.pyreact_repo,
                    game_data_root=args.game_data_root,
                    dll_path=args.dll_path,
                    locale=args.locale,
                    touch_mode=args.touch_mode,
                )
                results.append(meta)
                print("[PASS] %-52s (%6.1f ms)" % (meta["case_tag"], meta["elapsed_ms"]))
            except Exception as exc:
                errors.append({"case_id": "pyreact_" + demo, "resolution": res, "error": to_utf8_str(str(exc))})
                print("[ERR ] pyreact_%s: %s" % (demo, exc))

    # 4. pyreact-ore-ui Boards
    for board in oreui_boards:
        default_board_res = [{"phys_width": 1920, "phys_height": 1020, "gui_scale": 4.0}]
        res_list = override_res or default_board_res
        for res in res_list:
            try:
                meta = run_oreui_board_case(
                    board_id=board,
                    res=res,
                    out_dir=args.out_dir,
                    pyreact_repo=args.pyreact_repo,
                    oreui_repo=args.oreui_repo,
                    game_data_root=args.game_data_root,
                    dll_path=args.dll_path,
                    locale=args.locale,
                    touch_mode=args.touch_mode,
                )
                results.append(meta)
                print("[PASS] %-52s (%6.1f ms)" % (meta["case_tag"], meta["elapsed_ms"]))
            except Exception as exc:
                errors.append({"case_id": "oreui_" + board, "resolution": res, "error": to_utf8_str(str(exc))})
                print("[ERR ] oreui_%s: %s" % (board, exc))

    passed_count = sum(1 for r in results if r.get("passed"))
    summary = {
        "total_runs": len(results) + len(errors),
        "completed": len(results),
        "passed": passed_count,
        "assertion_failed": len(results) - passed_count,
        "runtime_errors": len(errors),
        "results": results,
        "errors": errors,
    }
    summary_path = os.path.join(to_fs_unicode_path(args.out_dir), u"headless_summary.json")
    _write_json_pretty(summary_path, summary)
    print(
        "Headless summary: %d/%d passed, %d runtime errors -> %s"
        % (passed_count, summary["total_runs"], len(errors), to_utf8_str(summary_path))
    )
    return 0 if (len(errors) == 0 and passed_count == len(results)) else 1


if __name__ == "__main__":
    sys.exit(main())
