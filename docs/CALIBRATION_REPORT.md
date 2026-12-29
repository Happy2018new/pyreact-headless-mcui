# NetEase 3.11 Differential Calibration Report (`pyreact-headless-mcui`)

> **Target Game**: Minecraft Bedrock Edition NetEase `3.11.0.499929` (`Minecraft.Windows.exe`, pure-background managed MCDK + pinned `native_focus_guard.dll` + `SWP_NOACTIVATE` + pinned `native_wgc_capture.exe`).  
> **Reverse-Engineering Ground Truth**: `libminecraftpe.so` (NetEase Bedrock `3.11.100.303923`, ARM64), documented in [`docs/spec_01`–`spec_05`](ARCHITECTURE_AND_VERIFICATION.md).  
> **Host Runtime**: Rust `1.90.0` (`x86_64-pc-windows-msvc`, `mcui_headless.dll` + `mcui-cli.exe`) + direct Python `2.7.13` 64-bit (`D:\Program\Python27\python.exe`, zero third-party packages).

---

## 1. Automated Test Suite Status

| Suite | Command | Result |
|---|---|---|
| Rust workspace (`mcui-json`, `mcui-font`, `mcui-render`, `mcui-core`, `mcui-ffi`) | `RUSTFLAGS="-D warnings" cargo test --workspace` | **55 / 55 PASS** (0 warnings) |
| Release & debug C ABI DLL + CLI build | `cargo build --release -p mcui-ffi` & `cargo build -p mcui-ffi` | **PASS** (0 warnings) |
| Python 2.7 `NativeBridge` & `MockModSDK` unit tests | `D:\Program\Python27\python.exe -m unittest discover -s python27/tests -v` | **13 / 13 PASS** |
| Calibration harness & fuzzer determinism tests | `D:\Program\Python27\python.exe -m unittest discover -s python27/mcui_headless/calibration -p "test_*.py" -v` | **6 / 6 PASS** |
| Headless conformance + fuzz + PyreactMC demo suite | `headless_runner.py --atomic all --fuzz-seeds 1,2,3 --pyreact-demo CounterDemo,Game2048Demo,AnimationDemo` | **46 / 46 PASS** (0 runtime errors) |
| Headless `pyreact-ore-ui` showcase boards | `headless_runner.py --oreui-board t1_5state_matrix,settings_acc --resolutions 1920x1020@4` | **2 / 2 PASS** (0 runtime errors) |

---

## 2. Empirical NetEase 3.11 Calibration Findings Applied

Differential pixel-level comparison (global MAE/RMSE + per-control worst-case bbox + 4-connected BFS clusters + 4× zoom montages) against live NetEase 3.11 Windows WGC captures uncovered and resolved **9 subtle runtime behaviors**:

1. **`f64` Exact Axis-Aligned UV Interpolation (`crates/mcui-render/src/rasterizer.rs`)**:
   Eliminated 1-ULP `f32` reciprocal truncation (`20.5 * (1.0f32 / 41.0f32) = 0.49999997`) that dropped a 1px row on nearest-neighbor sprites (`oreui_t1_5state_matrix` `MaxDelta`: `204 -> 10`).
2. **`BitmapFont` `0.1/256` Local UV Bleed Inset (`crates/mcui-font/`, `crates/mcui-render/`)**:
   Passed `BitmapFont::buildChar` (`0x6ee4ad8`) cell UV inset `[0.1/16, 0.1/16, 15.9/16, 15.9/16]` (and PUA `[0, 0, 15.99/16, 15.99/16]`) through `GlyphQuadCmd::local_uv`, turning `atomic_05`, `13`, `19`, `22`, `23`, `24`, `25`, `27`, `28` into strict `0`-pixel passes.
3. **Bedrock Native 9-Slice Clipping & Degenerate Overlap (`crates/mcui-render/src/rasterizer.rs`)**:
   - `NinePatchLayer` clips directly by raw `clip_ratio` without `clip_pixelperfect` texel quantization (`atomic_12`: `957 px -> 1 px`).
   - Borders keep their exact `[L, T, R, B]` GUI sizes without proportional collapsing when `ctrl_size < L + R` or `T + B`, matching `spec_04` §3.5.1 (`atomic_11`: `317 px -> 5 px`).
4. **Layout Percentage Division `pct / 100.0f` (`crates/mcui-core/src/layout.rs`)**:
   Exact `num / 100.0_f32` matches Bedrock's IEEE-754 rounding (`30%` of `95px` = `28.500002` -> `ceil_to_nearest_pixel = 29.0`, turning `atomic_02` from `95 px -> 0 px PASS`).
5. **`StackPanel` `use_priority` Overflow Indicator Reservation (`crates/mcui-core/src/layout.rs`)**:
   Reserves `show_when_controls_are_hidden` indicator size out of available space once overflow occurs (`atomic_06`: `18,444 px -> 12 px`).
6. **NetEase 3.11 `zh_CN` `"smooth"` & Default `backup_font_type = "UnicodeFont"` (`crates/mcui-font/src/font_engine.rs`)**:
   In `zh_CN` locale, pure-ASCII `"smooth"` renders with `OldSmoothFont` (MSDF, `8.0` units), whereas any string containing non-ASCII Unicode switches the entire string to `"UnicodeFont"` (`glyph_XX.png`), and TTF aliases (`MinecraftSeven`, `MinecraftTen`) likewise fall back to `"UnicodeFont"` when encountering unsupported CJK glyphs (`atomic_20`: `12,243 px -> 1,892 px`, `MAE 1.295 -> 0.041`).
7. **`TrueTypeFont` Effective Build Scale `1.0f` (`crates/mcui-font/src/ttf_font.rs`)**:
   `norm_scale = 8.0 / target_font_render_size` already normalizes TrueType glyphs into 8-unit font space; setting `TTF_BUILD_SCALE = 1.0` aligned all 6 `MinecraftSeven` & `MinecraftTen` bands to exact 1:1 scale (`atomic_21`: `19,371 px -> 8,330 px`, `MAE 2.215 -> 0.365`; fixed `fuzz_seed_1` `lbl_032` line wrapping).
8. **`MsdfSmoothFont` (`OldSmoothFont`) `4/3` `getLineLength` Measurement Quirk (`crates/mcui-font/src/font_engine.rs`)**:
   Verified across 4 independent cases (`CounterDemo` `"Count: 0"`, `fuzz_seed_1` `lbl_008`, `fuzz_seed_2` `lbl_021` & `lbl_048`): `OldSmoothFont` draws quads at `1.0` (`8.0` units) while `Font::getLineLength` measures line lengths at `4.0 / 3.0`, fixing MSDF wrapping and center/right alignment (`fuzz_seed_1`: `12,837 -> 5,753 px`; `fuzz_seed_2`: `4,283 -> 3,560 px`).
9. **`propagate_alpha` vs NetEase `is_new_nine_slice` (`crates/mcui-core/src/render_bridge.rs`)**:
   Standard sprites and labels multiply `ctrl_alpha * parent_prop_alpha` (`atomic_09` `prop_alpha_parent/prop_child`), while NetEase `is_new_nine_slice` (`oldNineSlice`) uses its own explicit `ctrl_alpha` (`fuzz_seed_1` `pnl_002/img_005`).

---

## 3. Verified Real-Game Scoreboard (NetEase 3.11 Windows)

### 3.1 Strict `0`-Pixel Exact Passes (`MaxDelta <= 1`, `Mismatch = 0`, 10 Screens)

| Case Tag | MaxDelta | Mismatch Px | Match % | MAE | Notes |
|---|---:|---:|---:|---:|---|
| `atomic_02_size_percent_px__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0070 | `%`, `px`, `%x`, `%y`, nested exprs |
| `atomic_05_stack_panel_basic__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0357 | Horiz/vert `StackPanel`, `fill`, hidden skip |
| `atomic_13_nineslice_sidecar_json__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0005 | Sidecar `.json` `nineslice_size` & `base_size` |
| `atomic_19_text_bitmap_ascii_cjk__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0001 | `default8.png` + `glyph_XX.png` ASCII & CJK |
| `atomic_22_text_section_colors_28__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0744 | All 28 `§` colors incl. NetEase `§7/§g/§v` |
| `atomic_23_text_bold_italic_shadow__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0015 | ASCII/CJK bold, italic shear, shadow `1.0/0.769` |
| `atomic_24_text_alignment_and_locked__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0009 | Left/center/right align, `locked_color`/`alpha` |
| `atomic_25_text_wordwrap_cjk_western__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0001 | Western & CJK word wrap, `line_padding` |
| `atomic_27_text_default_autosize__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0002 | `[default, default]` & `[120, default]` in `100%c` |
| `atomic_28_text_thai_and_edge_cases__1280x720_s2` | 1 | 0 | **100.0000%** | 0.0002 | Thai combining `U+0E31..0E4E`, empty/spaces/codes |

### 3.2 Near-Exact Atomic Screens (`99.8%–99.9999%`, Sub-Texel / D3D11 Tie-Break Only)

| Case Tag | MaxDelta | Mismatch Px | Match % | MAE | Remaining Diff Cause |
|---|---:|---:|---:|---:|---|
| `atomic_12_nineslice_netease_old__1280x720_s2` | 212 | 1 | **99.9999%** | 0.0007 | 1px `.5`-boundary caption descender tie-break |
| `atomic_03_size_c_cm_sm__1280x720_s2` | 188 | 3 | **99.9997%** | 0.0076 | 3px `.5`-boundary caption tie-break |
| `atomic_40_excluded_custom_masks__1280x720_s2` | 188 | 3 | **99.9997%** | 0.0007 | `60,160` 3D px cleanly masked; 3px caption tie-break |
| `atomic_10_sprite_grayscale__1280x720_s2` | 212 | 4 | **99.9996%** | 0.0116 | 4px `.5`-boundary caption tie-break |
| `atomic_14_clip_all_directions__1280x720_s2` | 212 | 4 | **99.9996%** | 0.0009 | 4px `.5`-boundary caption tie-break |
| `atomic_01_anchors_9x9__1280x720_s2` | 188 | 5 | **99.9995%** | 0.0018 | 5px `.5`-boundary caption tie-break |
| `atomic_04_min_max_contained__1280x720_s2` | 188 | 5 | **99.9995%** | 0.0072 | 5px `.5`-boundary caption tie-break |
| `atomic_11_nineslice_bedrock_scalar_and_4side__1280x720_s2` | 212 | 5 | **99.9995%** | 0.0013 | 5px `.5`-boundary caption tie-break |
| `atomic_06_stack_panel_anchors_priority__1280x720_s2` | 212 | 12 | **99.9987%** | 0.0073 | 12px `.5`-boundary caption tie-break |
| `atomic_18_subpixel_snap_stress__1280x720_s2` | 194 | 76 | **99.9918%** | 0.0133 | Two 1px same-layer `layer=3` overlap columns |
| `atomic_16_tiled_modes__1280x720_s2` | 193 | 104 | **99.9887%** | 0.0117 | 1px nearest-neighbor texel boundary seam |
| `atomic_09_sprite_nearest_vs_bilinear__1280x720_s2` | 17 | 832 | **99.9097%** | 0.0396 | Bilinear filter LSB rounding (`MaxDelta <= 17`) |
| `atomic_17_rotate_angles_pivots__1280x720_s2` | 212 | 1,331 | **99.8556%** | 0.0592 | D3D11 NDC `1/360` ULP nearest-neighbor seam on `72/16=4.5` |
| `atomic_15_fill_and_keep_ratio__1280x720_s2` | 212 | 1,761 | **99.8089%** | 0.0521 | Nearest-neighbor texel seam on stretched thin grid lines |
| `atomic_20_text_smooth_msdf__1280x720_s2` | 117 | 1,892 | **99.7947%** | 0.0409 | Pure-ASCII MSDF AA ramp only (all 4 CJK/mixed lines 0px!) |
| `atomic_21_text_ttf_and_scales__1280x720_s2` | 217 | 8,330 | **99.0961%** | 0.3650 | `ab_glyph_rasterizer` vs `stb_truetype` 20px atlas AA |

### 3.3 Random Fuzzer & Real Applications (`pyreact-ore-ui` & `PyreactMC`)

| Case Tag | Resolution | MaxDelta | Mismatch Px | Match % | MAE | Notes |
|---|---|---:|---:|---:|---:|---|
| `oreui_t1_5state_matrix__1920x1020_s4` | `1920x1020@4x` | **10** | 6,855 | **99.650%** | **0.0151** | Every button/9-slice/switch/slider/glyph 0px exact; `<=10` LSB bilinear AA |
| `oreui_settings_acc__1920x1020_s4` | `1920x1020@4x` | **10** | 10,546 | **99.461%** | **0.0272** | Full OreUI settings page; `<=10` LSB bilinear AA only |
| `fuzz_seed_2__1280x720_s2` | `1280x720@2x` | 210 | 3,560 | **99.614%** | **0.0920** | ~50 random nested panels/clips/rotations/labels |
| `fuzz_seed_3__1280x720_s2` | `1280x720@2x` | 216 | 3,965 | **99.570%** | **0.2449** | ~50 random nested panels/clips/rotations/labels |
| `fuzz_seed_1__1280x720_s2` | `1280x720@2x` | 206 | 5,753 | **99.376%** | **0.2844** | ~50 random controls incl. MSDF bold/right-align & TTF italic |
| `pyreact_AnimationDemo__1280x720_s2` | `1280x720@2x` | 194 | 8,309 | **99.077%** | **0.1555** | `21,712` 3D `ItemRenderer` px masked; remaining diff = live `PulseDot`/FPS |

### 3.4 Expected / Non-Defect Differences Documented

- **`atomic_26_text_ellipsis_and_autoscale`**: Single-line ellipsis, multi-line ellipsis, and `hide_hyphen: false/true` all match `0 px` exactly; NetEase 3.11 logs `Unknown property [auto_scale]` as a top-left overlay banner because `auto_scale` is a C++/ModSDK runtime flag rather than a JSON UI key in 3.11.
- **`atomic_39_modal_layering_and_zorder`**: All z-order layers, modal dialog, and `bg_btn` match `0 px`; the sole rectangle (`MaxDelta = 51`, `modal_ok_btn`) is the scripted pointer hover triggered by `headless_runner.py` executing `atomic_39`'s manifest interaction test (`forbid_sounds: ["random.burp"]`, `expect_sounds: ["random.click"]`).
- **`pyreact_CounterDemo` & `pyreact_Game2048Demo`**: Both demos intentionally leave the 3D Minecraft superflat world visible behind semi-transparent cards (and `Game2048Demo` spawns 2 RNG initial tiles); foreground UI layout, smooth/CJK text metrics, and centering were individually verified against the real NetEase 3.11 captures.
- **`atomic_07_grid_basic_rescale` & `atomic_08_factory_and_nested_clip`**: Both JSON fixtures were updated (`collection_name`, `size: "default"` on rescaling grids, and no leading `@` in `factory.control_ids`) to conform cleanly to NetEase 3.11's C++ loader; headless execution passes 100% (`grid` layout was additionally verified pixel-for-pixel via `grid_024` inside `fuzz_seed_1`).

---

## 4. Reproducing Calibration Locally

```powershell
$env:PATH = "C:\Users\Happy2018new\.cargo\bin;" + $env:PATH
$env:RUSTFLAGS = "-D warnings"

# 1. Rust unit + real-asset integration tests & release DLL build
cargo test --workspace
cargo build --release -p mcui-ffi

# 2. Pure-stdlib Python 2.7 tests (zero third-party deps)
& 'D:\Program\Python27\python.exe' -m unittest discover -s python27/tests -v
& 'D:\Program\Python27\python.exe' -m unittest discover -s python27/mcui_headless/calibration -p "test_*.py" -v

# 3. Render headless conformance + fuzz + PyreactMC + OreUI targets
& 'D:\Program\Python27\python.exe' python27/mcui_headless/calibration/headless_runner.py `
  --atomic all --fuzz-seeds 1,2,3 --pyreact-demo CounterDemo,Game2048Demo,AnimationDemo `
  --resolutions 1280x720@2 --out-dir out/cal_headless_s2

& 'D:\Program\Python27\python.exe' python27/mcui_headless/calibration/headless_runner.py `
  --oreui-board t1_5state_matrix,settings_acc --resolutions 1920x1020@4 --out-dir out/cal_headless_apps

# 4. Run Anti-Blindspot diff & 4x zoom montage report against NetEase 3.11 WGC captures
& 'D:\Program\Python27\python.exe' python27/mcui_headless/calibration/compare_report.py `
  --headless-dir out/cal_headless_s2 --ref-dir out/cal_netease311_s2 --out-dir out/cal_report_s2_final
```
