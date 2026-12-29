# -*- coding: utf-8 -*-
"""Python 2.7 unit tests for atomic_suite, fuzzer, headless_runner, driver staging & compare_report."""

import json
import os
import py_compile
import shutil
import sys
import tempfile
import unittest

_THIS_DIR = os.path.dirname(os.path.abspath(__file__))
_PY27_ROOT = os.path.dirname(os.path.dirname(_THIS_DIR))
if _PY27_ROOT not in sys.path:
    sys.path.insert(0, _PY27_ROOT)

from mcui_headless.compat import parse_json_utf8, to_fs_unicode_path
from mcui_headless.calibration import atomic_suite_dir
from mcui_headless.calibration.fuzzer import (
    fuzz_digest,
    generate_fuzz_screen,
    serialize_fuzz_json,
    write_fuzz_pack,
)
from mcui_headless.calibration.headless_runner import (
    filter_atomic_cases,
    load_atomic_manifest,
    run_raw_screen_case,
)
from mcui_headless.calibration.netease_311_driver import (
    inspect_png_pure_stdlib,
    stage_calibration_addon,
)
from mcui_headless.calibration.compare_report import compare_batch


class _FakeRenderTransport(object):
    """Minimal in-memory mock transport exercising headless_runner + compare_report."""

    def __init__(self):
        self.calls = []
        self.sounds = []

    def handle_rpc(self, req):
        op = req["op"]
        self.calls.append(op)
        if op == "create_screen":
            return {"ok": True, "data": {"screen_id": req["screen_id"], "root_size": [426.0, 240.0]}}
        if op == "get_screen_info":
            return {"ok": True, "data": {
                "phys_size": [1280, 720],
                "logical_size": [426.67, 240.0],
                "gui_scale": 3.0,
                "inv_gui_scale": 1.0 / 3.0,
                "touch_mode": False,
                "platform": 0,
            }}
        if op in ("update_screen", "tick", "inject_pointer_move", "inject_pointer_down",
                  "inject_pointer_up", "inject_wheel", "inject_key"):
            if op == "inject_pointer_down":
                self.sounds.append({
                    "frame": 1, "time_s": 0.016, "control_path": "/stage/interactive_btn",
                    "sound_name": "random.click", "volume": 0.85, "pitch": 1.1, "source": "sound_component",
                })
            return {"ok": True, "data": {"events": []}}
        if op in ("set_global_bindings", "set_toggle_state", "set_slider_value",
                  "set_edit_text", "set_scroll_pos"):
            return {"ok": True, "data": True}
        if op == "render_png":
            out_path = to_fs_unicode_path(req["out_path"])
            with open(out_path, "wb") as fp:
                fp.write(b"\x89PNG\r\n\x1a\nMOCKPNG")
            return {"ok": True, "data": {
                "width": 1280, "height": 720, "sprite_cmds": 25, "glyph_cmds": 40,
                "excluded_masks": [
                    {"control_path": "/stage/custom_item", "rect_phys": [100, 100, 168, 168]},
                    {"control_path": "/stage/custom_doll", "rect_phys": [300, 100, 288, 372]},
                ],
            }}
        if op == "dump_tree":
            return {"ok": True, "data": {"path": "/", "type": "screen", "children": []}}
        if op == "get_sound_log":
            return {"ok": True, "data": list(self.sounds)}
        if op == "diff_png":
            tag = os.path.basename(req["actual_png_path"])
            if req.get("montage_out_path"):
                with open(to_fs_unicode_path(req["montage_out_path"]), "wb") as fp:
                    fp.write(b"\x89PNG\r\n\x1a\nMONTAGE")
            if "fail_severe" in tag:
                return {"ok": True, "data": {
                    "global": {
                        "width": 1280, "height": 720, "evaluated_pixels": 921600,
                        "excluded_pixels": 0, "mean_abs_error": 1.4, "rmse": 5.2,
                        "max_channel_delta": 88, "mismatch_pixels": 420, "mismatch_ratio": 0.00045,
                    },
                    "control_stats": [{
                        "control_id": 7, "control_path": "/stage/btn_primary",
                        "rect_phys": [10, 20, 120, 40], "evaluated_pixels": 4800,
                        "mismatch_pixels": 420, "mismatch_ratio": 0.0875,
                        "max_delta": 88, "mean_abs_error": 12.4, "rmse": 21.0,
                    }],
                    "clusters": [{
                        "id": 0, "bbox": [14, 24, 30, 14], "pixel_count": 420,
                        "max_delta": 88, "mean_delta": 41.2,
                        "overlapping_controls": ["/stage/btn_primary"],
                    }],
                    "excluded_masks": [],
                    "threshold": 2,
                }}
            return {"ok": True, "data": {
                "global": {
                    "width": 1280, "height": 720, "evaluated_pixels": 921600,
                    "excluded_pixels": 0, "mean_abs_error": 0.0, "rmse": 0.0,
                    "max_channel_delta": 0, "mismatch_pixels": 0, "mismatch_ratio": 0.0,
                },
                "control_stats": [],
                "clusters": [],
                "excluded_masks": [],
                "threshold": 2,
            }}
        return {"ok": True, "data": True}


class TestAtomicSuiteAndCalibration(unittest.TestCase):
    def test_atomic_manifest_and_40_fixtures(self):
        suite_dir = atomic_suite_dir()
        manifest = load_atomic_manifest(suite_dir)
        cases = manifest["cases"]
        self.assertEqual(len(cases), 40)

        defs_path = os.path.join(suite_dir, u"ui", u"_ui_defs.json")
        with open(defs_path, "rb") as fp:
            ui_defs = parse_json_utf8(fp.read())["ui_defs"]
        self.assertEqual(len(ui_defs), 41)  # atomic_common.json + 40 atomic_*.json

        for c in cases:
            self.assertIn(c["ui_file"], ui_defs)
            full_ui = os.path.join(suite_dir, to_fs_unicode_path(c["ui_file"]))
            self.assertTrue(os.path.isfile(full_ui), "Missing UI file: %s" % c["ui_file"])
            with open(full_ui, "rb") as fp:
                doc = parse_json_utf8(fp.read())
            self.assertEqual(doc["namespace"], c["id"])
            self.assertIn("screen@atomic_common.atomic_screen_base", doc)

        # Verify category filtering
        self.assertEqual(len(filter_atomic_cases(manifest, "category:layout")), 8)
        self.assertEqual(len(filter_atomic_cases(manifest, "category:sprites")), 10)
        self.assertEqual(len(filter_atomic_cases(manifest, "category:fonts")), 10)

    def test_synthetic_textures_valid_pngs(self):
        tex_dir = os.path.join(atomic_suite_dir(), u"textures", u"atomic")
        pngs = [f for f in os.listdir(tex_dir) if f.endswith(u".png")]
        self.assertEqual(len(pngs), 12)
        for fname in pngs:
            info = inspect_png_pure_stdlib(os.path.join(tex_dir, fname))
            self.assertGreater(info["width"], 0)
            self.assertGreater(info["height"], 0)
        sidecar = os.path.join(tex_dir, u"nineslice_base16_32x32.json")
        self.assertTrue(os.path.isfile(sidecar))

    def test_fuzzer_determinism_seeds_1_to_5(self):
        digests_a = {}
        digests_b = {}
        for seed in range(1, 6):
            doc1 = generate_fuzz_screen(seed)
            doc2 = generate_fuzz_screen(seed)
            self.assertEqual(serialize_fuzz_json(doc1), serialize_fuzz_json(doc2))
            self.assertEqual(doc1["namespace"], "fuzz_seed_%d" % seed)
            self.assertIn("screen", doc1)
            digests_a[seed] = fuzz_digest(seed)
            digests_b[seed] = fuzz_digest(seed)
        self.assertEqual(digests_a, digests_b)
        # All 5 seeds must produce distinct trees
        self.assertEqual(len(set(digests_a.values())), 5)

        tmp_pack = to_fs_unicode_path(tempfile.mkdtemp(prefix="mcui_fuzz_ut_"))
        try:
            res = write_fuzz_pack([1, 2, 3], tmp_pack)
            self.assertEqual(len(res["screen_defs"]), 3)
            self.assertTrue(os.path.isfile(os.path.join(tmp_pack, u"manifest.json")))
            self.assertTrue(os.path.isfile(os.path.join(tmp_pack, u"ui", u"_ui_defs.json")))
        finally:
            shutil.rmtree(tmp_pack, ignore_errors=True)

    def test_headless_runner_with_mock_transport(self):
        tmp_out = to_fs_unicode_path(tempfile.mkdtemp(prefix="mcui_hr_ut_"))
        try:
            manifest = load_atomic_manifest()
            case29 = filter_atomic_cases(manifest, "atomic_29_button_4states_and_sound")[0]
            transport = _FakeRenderTransport()
            meta = run_raw_screen_case(
                case_id=case29["id"],
                screen_def=case29["screen_def"],
                extra_packs=[atomic_suite_dir()],
                res={"phys_width": 1280, "phys_height": 720, "gui_scale": 3.0},
                out_dir=tmp_out,
                transport=transport,
                interactions=case29["interactions"],
                assertions=case29["assertions"],
            )
            self.assertTrue(meta["passed"], "Assertion failures: %r" % (meta["assertion_failures"],))
            for key in ("png", "tree", "sounds", "masks", "meta"):
                self.assertTrue(os.path.isfile(to_fs_unicode_path(meta["artifacts"][key])))
        finally:
            shutil.rmtree(tmp_out, ignore_errors=True)

    def test_netease_driver_dry_run_stage(self):
        tmp_stage = to_fs_unicode_path(tempfile.mkdtemp(prefix="mcui_stage_ut_"))
        try:
            staged = stage_calibration_addon(
                stage_dir=tmp_stage,
                include_atomic=True,
                fuzz_seeds=[1, 2],
                include_pyreact=False,
                include_oreui=False,
            )
            self.assertEqual(staged["raw_screen_count"], 42)
            self.assertTrue(os.path.isfile(os.path.join(tmp_stage, u".mcdev.json")))
            self.assertTrue(os.path.isfile(os.path.join(tmp_stage, u"behavior_pack", u"manifest.json")))
            self.assertTrue(os.path.isfile(os.path.join(tmp_stage, u"resource_pack", u"manifest.json")))
            # Verify staged Python 2.7 ModSDK scripts compile cleanly!
            mod_dir = os.path.join(tmp_stage, u"behavior_pack", u"mcui_calibration_mod")
            for fn in (u"__init__.py", u"modMain.py", u"client_system.py"):
                py_compile.compile(os.path.join(mod_dir, fn), doraise=True)
        finally:
            shutil.rmtree(tmp_stage, ignore_errors=True)

    def test_compare_report_ranking_and_markdown(self):
        tmp_root = to_fs_unicode_path(tempfile.mkdtemp(prefix="mcui_cmp_ut_"))
        try:
            h_dir = os.path.join(tmp_root, u"headless")
            r_dir = os.path.join(tmp_root, u"ref")
            o_dir = os.path.join(tmp_root, u"out")
            os.makedirs(h_dir)
            os.makedirs(r_dir)
            for tag in (u"case_pass_ok__1280x720_s3", u"case_fail_severe__1280x720_s3"):
                with open(os.path.join(h_dir, tag + u"_headless.png"), "wb") as fp:
                    fp.write(b"\x89PNG\r\n\x1a\nH")
                with open(os.path.join(r_dir, tag + u"_netease311.png"), "wb") as fp:
                    fp.write(b"\x89PNG\r\n\x1a\nR")

            report = compare_batch(
                headless_dir=h_dir,
                ref_dir=r_dir,
                out_dir=o_dir,
                transport=_FakeRenderTransport(),
            )
            self.assertEqual(report["summary"]["matched_cases"], 2)
            self.assertEqual(report["summary"]["passed_cases"], 1)
            self.assertEqual(report["summary"]["failed_cases"], 1)
            # Worst failing case MUST rank first!
            self.assertEqual(report["cases"][0]["case_tag"], "case_fail_severe__1280x720_s3")
            self.assertEqual(report["cases"][0]["worst_control_path"], "/stage/btn_primary")
            self.assertTrue(os.path.isfile(to_fs_unicode_path(report["report_json_path"])))
            self.assertTrue(os.path.isfile(to_fs_unicode_path(report["report_md_path"])))
        finally:
            shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    unittest.main(verbosity=2)
