# Atomic Conformance Suite, 2D JsonUI Fuzzer & NetEase 3.11 Calibration Harness

This package provides three decoupled verification tools for `pyreact-headless-mcui`:

1. **Atomic Conformance Suite** (`tests/fixtures/atomic_suite/`):
   - 40 single-feature 2D JsonUI test screens (`atomic_01_anchors_9x9` .. `atomic_40_excluded_custom_masks`)
   - 12 deterministic synthetic RGBA PNGs + 1 `base_size` sidecar JSON (`textures/atomic/`)
   - Declarative manifest (`suite_manifest.json`) with resolutions (`1280x720@3`, `1920x1020@4`), interaction scripts, and assertions.
2. **Deterministic Seeded 2D JsonUI Fuzzer** (`fuzzer.py`):
   - Cross-version SplitMix64/XorShift64* PRNG producing byte-for-byte identical Bedrock / NetEase 3.11 JsonUI trees in both Python 2.7.13 and Python 3.x.
3. **Pure-Background NetEase 3.11 Differential Calibration Harness**:
   - `headless_runner.py` (Python 2.7.13 pure stdlib): renders atomic cases, fuzzer seeds, `PyreactMC` demos, or `pyreact-ore-ui` boards via `HeadlessSession`.
   - `netease_311_driver.py` (Python 2.7 / 3 compatible; invokes Python 3 MCDK CLI): stages an isolated temporary calibration addon (never modifying reference repos or game files), launches a pure-background NetEase 3.11 instance guarded by pinned `native_focus_guard.dll` + patched `mcdk.exe`, resizes client area via `SWP_NOACTIVATE` + `DWMWCP_DONOTROUND`, audits client logs (`[UI][error] == 0`), and captures lossless client-area PNGs via pinned `native_wgc_capture.exe`.
   - `compare_report.py` (Python 2.7.13 pure stdlib): calls `mcui_headless.dll`'s built-in Rust Anti-Blindspot `diff_png` RPC across a batch of captures, generating ranked `calibration_report.json`, `calibration_report.md`, and 1:1 + 4x zoom montage PNGs.

---

## CLI Usage (Windows PowerShell 5.1)

### 1. Regenerate Synthetic Textures & 40 Atomic Fixtures

```powershell
& "D:\Program\Python27\python.exe" "tests\fixtures\atomic_suite\generate_textures.py"
& "D:\Program\Python27\python.exe" "tests\fixtures\atomic_suite\generate_suite.py"
```

### 2. Generate Deterministic Seeded Fuzz Screens

```powershell
# Inspect deterministic SHA-256 digests for seeds 1..5
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\fuzzer.py" --range 1:5 --print-digest

# Write a ready-to-load Bedrock resource pack for seeds 1..10
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\fuzzer.py" --range 1:10 --out-dir ".runtime\fuzz_pack"
```

### 3. Headless-Only Conformance & App Regression (Python 2.7.13)

```powershell
# List all 40 atomic cases, PyreactMC demos, and pyreact-ore-ui boards
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\headless_runner.py" --list-cases

# Run all 40 atomic cases at 1280x720@3 and 1920x1020@4
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\headless_runner.py" `
  --atomic all `
  --out-dir ".runtime\cal_headless"

# Run a single category + fuzzer seeds 1..5
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\headless_runner.py" `
  --atomic category:sprites `
  --fuzz-range 1:5 `
  --resolutions "1280x720@3,1920x1020@4" `
  --out-dir ".runtime\cal_headless"

# Run PyreactMC demos & pyreact-ore-ui boards offline
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\headless_runner.py" `
  --pyreact-demo CounterDemo,Game2048Demo,AnimationDemo `
  --oreui-board t1_5state_matrix,t1_b1,settings_acc `
  --out-dir ".runtime\cal_headless_apps"
```

### 4. Pure-Background NetEase 3.11 Reference Capture

> **Pure-Background Guarantee**: Always enforces pinned `native_focus_guard.dll` (`WS_EX_NOACTIVATE`), patched `mcdk.exe`, `SWP_NOACTIVATE` resize, and `native_wgc_capture.exe`. Never brings the game window to foreground or hijacks desktop input.

```powershell
# Dry-run addon staging only (no game launch)
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\netease_311_driver.py" `
  --atomic all --fuzz-range 1:5 --dry-run-stage

# Full pure-background capture of atomic suite + fuzz seeds at 1280x720@3 & 1920x1020@4
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\netease_311_driver.py" `
  --atomic all `
  --fuzz-range 1:5 `
  --resolutions "1280x720@3,1920x1020@4" `
  --out-dir ".runtime\cal_netease311"

# Capture pyreact-ore-ui t1_5state_matrix at exact 4x (1920x1020)
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\netease_311_driver.py" `
  --oreui-board t1_5state_matrix `
  --resolutions "1920x1020@4" `
  --out-dir ".runtime\cal_netease311_apps"
```

### 5. Anti-Blindspot Differential Comparison & Ranked Report (Python 2.7.13)

```powershell
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\compare_report.py" `
  --headless-dir ".runtime\cal_headless" `
  --ref-dir ".runtime\cal_netease311" `
  --out-dir ".runtime\cal_report" `
  --threshold 2 `
  --max-clusters 6 `
  --gate-max-delta 2 `
  --gate-max-mismatch-pixels 0
```

Outputs:
- `.runtime\cal_report\calibration_report.md` (ranked worst-first failing controls & clusters)
- `.runtime\cal_report\calibration_report.json`
- `.runtime\cal_report\diffs\<case_tag>_diff.json`
- `.runtime\cal_report\montages\<case_tag>_montage.png` (1:1 overview + 4x zoom top-K clusters)

### 6. Unit Verification (Python 2.7.13)

```powershell
& "D:\Program\Python27\python.exe" "python27\mcui_headless\calibration\test_calibration.py"
```
