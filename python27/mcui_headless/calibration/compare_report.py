# -*- coding: utf-8 -*-
"""Batch Anti-Blindspot calibration comparator & ranked report generator (Py2.7).

Compares headless renders (``<case_tag>_headless.png``) against NetEase 3.11
reference WGC captures (``<case_tag>_netease311.png``) using
``mcui_headless.dll``'s built-in Rust Anti-Blindspot ``diff_png`` RPC:

  - Global metrics (``MAE``, ``RMSE``, ``max_channel_delta``, ``mismatch_pixels``)
  - Per-control worst-case bounding box stats
  - 4-connected BFS error clusters (respecting ``excluded_masks``)
  - Automated 1:1 overview + 4x nearest-neighbor zoom montage PNGs

Produces ranked ``calibration_report.json`` and ``calibration_report.md``
sorting worst failing controls and error clusters first so localized 1px
defects are NEVER hidden behind whole-frame averages.
"""

import argparse
import json
import os
import sys

# Allow running directly under D:\Program\Python27\python.exe
_THIS_DIR = os.path.dirname(os.path.abspath(__file__))
_PY27_ROOT = os.path.dirname(os.path.dirname(_THIS_DIR))
if _PY27_ROOT not in sys.path:
    sys.path.insert(0, _PY27_ROOT)

from mcui_headless.compat import (
    parse_json_utf8,
    to_fs_unicode_path,
    to_json_utf8,
    to_utf8_str,
)
from mcui_headless.native_bridge import NativeBridge
from mcui_headless.calibration import DEFAULT_NETEASE_DATA_ROOT


def _write_json_pretty(path, obj):
    u_path = to_fs_unicode_path(path)
    parent = os.path.dirname(u_path)
    if parent and not os.path.isdir(parent):
        os.makedirs(parent)
    clean = json.loads(to_json_utf8(obj).decode("utf-8"))
    text = json.dumps(clean, indent=2, ensure_ascii=False, sort_keys=False) + u"\n"
    with open(u_path, "wb") as fp:
        fp.write(text.encode("utf-8"))


def discover_pairs(headless_dir, ref_dir, headless_suffix="_headless.png",
                   ref_suffix="_netease311.png"):
    """Discover matched ``(case_tag, headless_png, ref_png)`` tuples and unmatched files."""
    u_hdir = to_fs_unicode_path(headless_dir)
    u_rdir = to_fs_unicode_path(ref_dir)
    h_suf = to_fs_unicode_path(headless_suffix)
    r_suf = to_fs_unicode_path(ref_suffix)

    headless_map = {}
    if os.path.isdir(u_hdir):
        for fname in sorted(os.listdir(u_hdir)):
            if fname.endswith(h_suf):
                tag = fname[:-len(h_suf)]
                headless_map[to_utf8_str(tag)] = os.path.join(u_hdir, fname)

    ref_map = {}
    if os.path.isdir(u_rdir):
        for fname in sorted(os.listdir(u_rdir)):
            if fname.endswith(r_suf):
                tag = fname[:-len(r_suf)]
                ref_map[to_utf8_str(tag)] = os.path.join(u_rdir, fname)

    matched = []
    missing_ref = []
    missing_headless = []

    for tag in sorted(headless_map.keys()):
        if tag in ref_map:
            matched.append((tag, headless_map[tag], ref_map[tag]))
        else:
            missing_ref.append(tag)

    for tag in sorted(ref_map.keys()):
        if tag not in headless_map:
            missing_headless.append(tag)

    return matched, missing_ref, missing_headless


def _load_json_if_exists(path):
    u_path = to_fs_unicode_path(path)
    if not os.path.isfile(u_path):
        return None
    try:
        with open(u_path, "rb") as fp:
            return parse_json_utf8(fp.read())
    except Exception:
        return None


def _collect_control_bboxes_from_tree(tree_node, gui_scale, phys_w=0, phys_h=0):
    """Flatten a ``<tag>_tree.json`` dump into Rust ``ControlBbox`` dicts."""
    if not isinstance(tree_node, dict) or not gui_scale or gui_scale <= 0.0:
        return []
    out = []
    gs = float(gui_scale)
    next_id = [1]

    def _walk(node):
        if not isinstance(node, dict):
            return
        if not node.get("visible", True):
            return
        gpos = node.get("global_pos")
        size = node.get("size")
        path = node.get("path")
        if (isinstance(gpos, list) and len(gpos) >= 2
                and isinstance(size, list) and len(size) >= 2
                and path):
            sw = float(size[0])
            sh = float(size[1])
            if sw > 0.0 and sh > 0.0:
                x0 = int(round(float(gpos[0]) * gs))
                y0 = int(round(float(gpos[1]) * gs))
                x1 = int(round((float(gpos[0]) + sw) * gs))
                y1 = int(round((float(gpos[1]) + sh) * gs))
                if phys_w > 0:
                    x0 = max(0, min(phys_w, x0))
                    x1 = max(0, min(phys_w, x1))
                else:
                    x0 = max(0, x0)
                    x1 = max(0, x1)
                if phys_h > 0:
                    y0 = max(0, min(phys_h, y0))
                    y1 = max(0, min(phys_h, y1))
                else:
                    y0 = max(0, y0)
                    y1 = max(0, y1)
                if x1 > x0 and y1 > y0:
                    out.append({
                        "control_id": next_id[0],
                        "control_path": to_utf8_str(path),
                        "rect_phys": [x0, y0, x1 - x0, y1 - y0],
                    })
                    next_id[0] += 1
        for ch in (node.get("children") or []):
            _walk(ch)

    _walk(tree_node)
    return out


def _load_sibling_diff_context(headless_png, headless_suffix="_headless.png"):
    """Load sibling ``_masks.json`` and ``_tree.json``/``_meta.json`` next to ``headless_png``."""
    u_png = to_fs_unicode_path(headless_png)
    u_suf = to_fs_unicode_path(headless_suffix)
    if not u_png.endswith(u_suf):
        return None, None
    prefix = u_png[:-len(u_suf)]
    masks_data = _load_json_if_exists(prefix + u"_masks.json")
    excluded_masks = masks_data if isinstance(masks_data, list) else None

    tree_data = _load_json_if_exists(prefix + u"_tree.json")
    meta_data = _load_json_if_exists(prefix + u"_meta.json")
    control_bboxes = None
    if isinstance(tree_data, dict):
        gui_scale = 1.0
        phys_w = 0
        phys_h = 0
        if isinstance(meta_data, dict):
            sinfo = meta_data.get("screen_info") or {}
            gui_scale = float(sinfo.get("gui_scale") or meta_data.get("gui_scale") or 1.0)
            psize = sinfo.get("phys_size")
            if isinstance(psize, list) and len(psize) >= 2:
                phys_w = int(psize[0])
                phys_h = int(psize[1])
            else:
                phys_w = int(meta_data.get("phys_width") or 0)
                phys_h = int(meta_data.get("phys_height") or 0)
        control_bboxes = _collect_control_bboxes_from_tree(tree_data, gui_scale, phys_w, phys_h)
    return excluded_masks, control_bboxes


def _extract_controls(diff_data):
    if not isinstance(diff_data, dict):
        return []
    controls = diff_data.get("control_stats")
    if controls is None:
        controls = diff_data.get("worst_controls")
    return controls if isinstance(controls, list) else []


def summarize_case_diff(case_tag, headless_png, ref_png, diff_data,
                        montage_path=None, gate_max_delta=2,
                        gate_max_mismatch_pixels=0):
    """Normalize a Rust ``diff_png`` response into a ranked calibration record."""
    glob = (diff_data or {}).get("global") or {}
    controls = _extract_controls(diff_data)
    clusters = (diff_data or {}).get("clusters") or []
    masks = (diff_data or {}).get("excluded_masks") or []

    max_delta = int(glob.get("max_channel_delta", 0))
    mismatch_pixels = int(glob.get("mismatch_pixels", 0))
    mae = float(glob.get("mean_abs_error", 0.0))
    rmse = float(glob.get("rmse", 0.0))
    mismatch_ratio = float(glob.get("mismatch_ratio", 0.0))
    evaluated_pixels = int(glob.get("evaluated_pixels", 0))
    excluded_pixels = int(glob.get("excluded_pixels", 0))

    worst_ctrl = controls[0] if controls else None
    worst_ctrl_delta = int(worst_ctrl.get("max_delta", 0)) if isinstance(worst_ctrl, dict) else 0
    worst_ctrl_path = to_utf8_str(worst_ctrl.get("control_path", "")) if isinstance(worst_ctrl, dict) else ""

    top_cluster = clusters[0] if clusters else None
    top_cluster_delta = int(top_cluster.get("max_delta", 0)) if isinstance(top_cluster, dict) else 0
    top_cluster_px = int(top_cluster.get("pixel_count", 0)) if isinstance(top_cluster, dict) else 0

    passed = (
        max_delta <= int(gate_max_delta)
        and worst_ctrl_delta <= int(gate_max_delta)
        and mismatch_pixels <= int(gate_max_mismatch_pixels)
    )

    return {
        "case_tag": to_utf8_str(case_tag),
        "passed": passed,
        "global": {
            "width": int(glob.get("width", 0)),
            "height": int(glob.get("height", 0)),
            "evaluated_pixels": evaluated_pixels,
            "excluded_pixels": excluded_pixels,
            "max_channel_delta": max_delta,
            "mismatch_pixels": mismatch_pixels,
            "mismatch_ratio": mismatch_ratio,
            "mean_abs_error": mae,
            "rmse": rmse,
        },
        "worst_control": worst_ctrl,
        "worst_control_path": worst_ctrl_path,
        "worst_control_max_delta": worst_ctrl_delta,
        "worst_controls_top5": controls[:5],
        "cluster_count": len(clusters),
        "top_cluster_max_delta": top_cluster_delta,
        "top_cluster_pixels": top_cluster_px,
        "clusters_top5": clusters[:5],
        "excluded_mask_count": len(masks),
        "headless_png": to_utf8_str(headless_png),
        "ref_png": to_utf8_str(ref_png),
        "montage_png": to_utf8_str(montage_path) if montage_path else None,
    }


def _rank_key(rec):
    glob = rec.get("global") or {}
    return (
        1 if rec.get("passed") else 0,
        -int(glob.get("max_channel_delta", 0)),
        -int(rec.get("worst_control_max_delta", 0)),
        -int(glob.get("mismatch_pixels", 0)),
        -float(glob.get("mean_abs_error", 0.0)),
        rec.get("case_tag", ""),
    )


def render_markdown_report(report):
    """Build a crisp ranked Markdown calibration report highlighting failing controls & clusters."""
    lines = []
    s = report["summary"]
    lines.append("# NetEase 3.11 vs Headless MCUI Differential Calibration Report")
    lines.append("")
    lines.append("## Executive Summary")
    lines.append("")
    lines.append("| Metric | Value |")
    lines.append("|---|---|")
    lines.append("| Total Matched Cases | %d |" % s["matched_cases"])
    lines.append("| Passed | %d |" % s["passed_cases"])
    lines.append("| Failed | %d |" % s["failed_cases"])
    lines.append("| Runtime Diff Errors | %d |" % s["error_cases"])
    lines.append("| Missing Reference Captures | %d |" % len(report.get("missing_ref", [])))
    lines.append("| Missing Headless Renders | %d |" % len(report.get("missing_headless", [])))
    lines.append("| Threshold / Max Delta Gate | threshold=%d, max_delta<=%d, max_mismatch_px<=%d |" % (
        s["threshold"], s["gate_max_delta"], s["gate_max_mismatch_pixels"]
    ))
    lines.append("")

    lines.append("## Ranked Cases (Worst-First)")
    lines.append("")
    lines.append("| Rank | Status | Case Tag | MaxDelta | Mismatch Px | MAE | RMSE | Clusters | Worst Control |")
    lines.append("|---:|:---:|---|---:|---:|---:|---:|---:|---|")
    for idx, rec in enumerate(report.get("cases", []), 1):
        g = rec["global"]
        status = "PASS" if rec["passed"] else "FAIL"
        wctrl = rec.get("worst_control_path") or "-"
        if rec.get("worst_control_max_delta", 0) > 0:
            wctrl = "%s (D=%d)" % (wctrl, rec["worst_control_max_delta"])
        lines.append(
            "| %d | %s | `%s` | %d | %d (%.4f%%) | %.3f | %.3f | %d | `%s` |"
            % (
                idx,
                status,
                rec["case_tag"],
                g["max_channel_delta"],
                g["mismatch_pixels"],
                g["mismatch_ratio"] * 100.0,
                g["mean_abs_error"],
                g["rmse"],
                rec["cluster_count"],
                wctrl,
            )
        )
    lines.append("")

    failing = [r for r in report.get("cases", []) if not r["passed"]]
    if failing:
        lines.append("## Detailed Failing Controls & Error Clusters")
        lines.append("")
        for rec in failing:
            g = rec["global"]
            lines.append("### `%s` (MaxDelta=%d, MismatchPx=%d, MAE=%.3f)" % (
                rec["case_tag"], g["max_channel_delta"], g["mismatch_pixels"], g["mean_abs_error"]
            ))
            lines.append("")
            if rec.get("montage_png"):
                lines.append("- **Montage (1:1 + 4x Zoom)**: `%s`" % rec["montage_png"])
            lines.append("- **Reference PNG**: `%s`" % rec["ref_png"])
            lines.append("- **Headless PNG**: `%s`" % rec["headless_png"])
            lines.append("")

            top_ctrls = rec.get("worst_controls_top5") or []
            if top_ctrls:
                lines.append("#### Top Failing Controls")
                lines.append("| Control Path | BBox [x,y,w,h] | MaxDelta | Mismatch Px | MAE |")
                lines.append("|---|---|---:|---:|---:|")
                for c in top_ctrls:
                    lines.append("| `%s` | `%s` | %d | %d | %.3f |" % (
                        to_utf8_str(c.get("control_path", "")),
                        c.get("rect_phys"),
                        int(c.get("max_delta", 0)),
                        int(c.get("mismatch_pixels", 0)),
                        float(c.get("mean_abs_error", 0.0)),
                    ))
                lines.append("")

            top_clusters = rec.get("clusters_top5") or []
            if top_clusters:
                lines.append("#### Top 4-Connected Error Clusters")
                lines.append("| Cluster | BBox [x,y,w,h] | Pixels | MaxDelta | MeanDelta | Overlapping Controls |")
                lines.append("|---:|---|---:|---:|---:|---|")
                for cl in top_clusters:
                    ov = ", ".join(to_utf8_str(p) for p in (cl.get("overlapping_controls") or [])[:4]) or "-"
                    lines.append("| #%d | `%s` | %d | %d | %.2f | `%s` |" % (
                        int(cl.get("id", 0)),
                        cl.get("bbox"),
                        int(cl.get("pixel_count", 0)),
                        int(cl.get("max_delta", 0)),
                        float(cl.get("mean_delta", 0.0)),
                        ov,
                    ))
                lines.append("")

    if report.get("errors"):
        lines.append("## Diff Errors")
        lines.append("")
        for err in report["errors"]:
            lines.append("- `%s`: %s" % (err["case_tag"], err["error"]))
        lines.append("")

    return "\n".join(lines) + "\n"


def compare_batch(headless_dir, ref_dir, out_dir,
                  dll_path=None, transport=None,
                  game_data_root=DEFAULT_NETEASE_DATA_ROOT,
                  threshold=2, max_clusters=6,
                  use_excluded_masks=True,
                  gate_max_delta=2, gate_max_mismatch_pixels=0,
                  headless_suffix="_headless.png",
                  ref_suffix="_netease311.png"):
    """Run Rust Anti-Blindspot ``diff_png`` across all matched PNG pairs and write reports."""
    u_out = to_fs_unicode_path(out_dir)
    diffs_dir = os.path.join(u_out, u"diffs")
    montages_dir = os.path.join(u_out, u"montages")
    for d in (u_out, diffs_dir, montages_dir):
        if not os.path.isdir(d):
            os.makedirs(d)

    matched, missing_ref, missing_headless = discover_pairs(
        headless_dir, ref_dir, headless_suffix=headless_suffix, ref_suffix=ref_suffix
    )

    cfg = {
        "game_data_root": to_utf8_str(game_data_root),
        "extra_packs": [],
        "phys_width": 64,
        "phys_height": 64,
        "gui_scale": 1.0,
    }

    records = []
    errors = []

    with NativeBridge(config=cfg, dll_path=dll_path, transport=transport,
                      auto_create=(transport is None)) as bridge:
        for case_tag, h_png, r_png in matched:
            tag_u = to_fs_unicode_path(case_tag)
            montage_path = os.path.join(montages_dir, tag_u + u"_montage.png")
            diff_json_path = os.path.join(diffs_dir, tag_u + u"_diff.json")
            try:
                diff_kwargs = {
                    "ref_png_path": to_utf8_str(r_png),
                    "actual_png_path": to_utf8_str(h_png),
                    "montage_out_path": to_utf8_str(montage_path),
                    "threshold": int(threshold),
                    "max_clusters": int(max_clusters),
                    "use_excluded_masks": bool(use_excluded_masks),
                }
                sib_masks, sib_bboxes = _load_sibling_diff_context(
                    h_png, headless_suffix=headless_suffix
                )
                if sib_masks is not None:
                    diff_kwargs["excluded_masks"] = sib_masks
                if sib_bboxes is not None:
                    diff_kwargs["control_bboxes"] = sib_bboxes
                diff_data = bridge.call("diff_png", **diff_kwargs)
                _write_json_pretty(diff_json_path, diff_data)
                rec = summarize_case_diff(
                    case_tag,
                    h_png,
                    r_png,
                    diff_data,
                    montage_path=montage_path,
                    gate_max_delta=gate_max_delta,
                    gate_max_mismatch_pixels=gate_max_mismatch_pixels,
                )
                records.append(rec)
            except Exception as exc:
                errors.append({
                    "case_tag": case_tag,
                    "headless_png": to_utf8_str(h_png),
                    "ref_png": to_utf8_str(r_png),
                    "error": to_utf8_str(str(exc)),
                })

    records.sort(key=_rank_key)
    passed_cases = sum(1 for r in records if r["passed"])
    failed_cases = len(records) - passed_cases

    report = {
        "schema_version": 1,
        "summary": {
            "matched_cases": len(matched),
            "passed_cases": passed_cases,
            "failed_cases": failed_cases,
            "error_cases": len(errors),
            "threshold": int(threshold),
            "max_clusters": int(max_clusters),
            "use_excluded_masks": bool(use_excluded_masks),
            "gate_max_delta": int(gate_max_delta),
            "gate_max_mismatch_pixels": int(gate_max_mismatch_pixels),
            "all_passed": (failed_cases == 0 and len(errors) == 0 and len(matched) > 0),
        },
        "missing_ref": missing_ref,
        "missing_headless": missing_headless,
        "cases": records,
        "errors": errors,
    }

    json_out = os.path.join(u_out, u"calibration_report.json")
    md_out = os.path.join(u_out, u"calibration_report.md")
    _write_json_pretty(json_out, report)

    md_text = render_markdown_report(report)
    with open(md_out, "wb") as fp:
        fp.write(to_utf8_str(md_text))

    report["report_json_path"] = to_utf8_str(json_out)
    report["report_md_path"] = to_utf8_str(md_out)
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Batch Anti-Blindspot differential calibration comparator using mcui_headless.dll"
    )
    parser.add_argument("--headless-dir", required=True, help="Directory with <case_tag>_headless.png files")
    parser.add_argument("--ref-dir", required=True, help="Directory with <case_tag>_netease311.png reference captures")
    parser.add_argument("--out-dir", default="calibration_report", help="Output directory for diffs, montages, JSON & Markdown report")
    parser.add_argument("--dll-path", default=None, help="Explicit path to mcui_headless.dll")
    parser.add_argument("--game-data-root", default=DEFAULT_NETEASE_DATA_ROOT)
    parser.add_argument("--threshold", type=int, default=2, help="Per-channel mismatch threshold (default 2)")
    parser.add_argument("--max-clusters", type=int, default=6, help="Max 4-connected clusters per case (default 6)")
    parser.add_argument("--gate-max-delta", type=int, default=2, help="Max allowed channel delta for PASS (default 2)")
    parser.add_argument("--gate-max-mismatch-pixels", type=int, default=0, help="Max allowed mismatch pixels for PASS (default 0)")
    parser.add_argument("--no-excluded-masks", action="store_true", help="Disable excluded_masks ignoring")
    parser.add_argument("--headless-suffix", default="_headless.png")
    parser.add_argument("--ref-suffix", default="_netease311.png")
    args = parser.parse_args(argv)

    report = compare_batch(
        headless_dir=args.headless_dir,
        ref_dir=args.ref_dir,
        out_dir=args.out_dir,
        dll_path=args.dll_path,
        game_data_root=args.game_data_root,
        threshold=args.threshold,
        max_clusters=args.max_clusters,
        use_excluded_masks=not args.no_excluded_masks,
        gate_max_delta=args.gate_max_delta,
        gate_max_mismatch_pixels=args.gate_max_mismatch_pixels,
        headless_suffix=args.headless_suffix,
        ref_suffix=args.ref_suffix,
    )
    s = report["summary"]
    print(
        "Calibration report: %d/%d passed (%d failed, %d errors)\n  JSON: %s\n  MD:   %s"
        % (
            s["passed_cases"],
            s["matched_cases"],
            s["failed_cases"],
            s["error_cases"],
            report["report_json_path"],
            report["report_md_path"],
        )
    )
    return 0 if s["all_passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
