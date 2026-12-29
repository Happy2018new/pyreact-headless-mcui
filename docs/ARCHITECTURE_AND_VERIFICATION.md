# Architecture & Verification Contract — `pyreact-headless-mcui`

> Ground truth specifications live in:
> - [`spec_01_layout_containers.md`](spec_01_layout_containers.md) — `UIControl`, `VisualTree`, `LayoutManager`, 21 `LayoutRuleTerm` types, `StackPanel`, `Grid`, `Collection`, `Factory`
> - [`spec_02_interactive_binding.md`](spec_02_interactive_binding.md) — `Input`, `Button`, `Toggle`, `Dropdown`, `Slider`, `TextEdit`, `ScrollView`, `Focus`, `DataBinding`
> - [`spec_03_anim_sound_modsdk.md`](spec_03_anim_sound_modsdk.md) — `UIAnimationController`, 32 easings, NetEase property animations, `SoundComponent`, ModSDK `gui` C++ glue
> - [`spec_04_font_text_sprite.md`](spec_04_font_text_sprite.md) — `GuiData`, `RenderBatch`, `SpriteComponent` (4 materials, 9-slice, clip, fill/keep_ratio/tiled, rotate), `BitmapFont`/`TrueTypeFont`/MSDF, 28 `§` colors, `TextComponent`
> - [`spec_05_pyreact_and_assets.md`](spec_05_pyreact_and_assets.md) — `PyreactMC`, `pyreact-ore-ui`, and NetEase 3.11 Windows vanilla/netease pack assets

---

## 1. Crate Boundaries & Public Interfaces

### 1.1 `mcui-json` (Pack Stack, JSONC & Template Resolution)
- `ResourcePackStack`: ordered high-to-low priority pack directories:
  1. User/Mod resource pack(s) (e.g. `pyreact-ore-ui/resource_pack/`)
  2. `vanilla_netease` (`D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data\resource_packs\vanilla_netease`)
  3. `vanilla` (`...\data\resource_packs\vanilla`)
  4. `vanilla_base` (`...\data\resource_packs\vanilla_base`)
  5. Optional fallback font dirs (`data/fonts/`)
- `strip_jsonc(input: &str) -> String`: strips UTF-8 BOM, `//` and `/* ... */` comments (respecting string literals), and trailing commas before `}` or `]`.
- `UiRegistry`:
  - Loads `_global_variables.json` bottom-up.
  - Loads `_ui_defs.json` bottom-up, merging namespace definitions across packs.
  - Resolves `name@ns.template` and `name@template`, dynamic `$var` template names (`root_screen_panel@$screen_content`), `$var` vs `$var|default`, `"variables": [{ "requires": "...", ... }]`, `"ignored"` expressions, `"controls"` merging/override, and all 11 `"modifications"` operations (`insert_front`, `insert_back`, `insert_after`, `insert_before`, `move_after`, `move_before`, `move_back`, `move_front`, `replace`, `remove`, `swap`).
  - Resolves texture path (`strip ext`, probe `.png`/`.tga`/`.jpg`), sibling 9-slice sidecar `.json` (`nineslice_size` scalar or `[L, T, R, B]`, `base_size`, `tiled`), and `.lang` localization strings (`key=value`).

### 1.2 `mcui-font` (Font Loading, Formatting & Measurement)
- `FontEngine`:
  - `BitmapFont`: `default8.png` (16×16 cells of 8×8, alpha != 0 width scan, space = `4.0f`, `lineHeight = scale * 10.0`, `shouldSnapToPixel = true`), `ascii_sga.png` (`rune`), `glyph_XX.png` (16×16 cells of 16×16 or 32×32 for `glyph_E0.png`, left-bearing shift `s * (1 - left)`, `0.1/256` UV bleed inset, PUA `U+E000..U+F8FF` handling).
  - `TrueTypeFont`: `ttf-parser` `hhea` metrics (`ascent`, `descent`, `line_gap`) + `ab_glyph_rasterizer` analytic coverage, `8.0 / target_font_render_size` normalization, `buildScale = 4.0 / 3.0`, `shouldSnapToPixel = false`.
  - `MsdfSmoothFont`: loads `vanilla/font/smooth/remapping.dat` (`31,232` `(u16, u16)` pairs), `smooth_XX.fontdata` (`u32 + 256*f32` advances), and `smooth_XX.png` (1024×1024 16×16×64×64 MSDF; decoded via median(R, G, B) smoothstep into alpha coverage).
  - `font_metadata.json` alias chains (`default`, `unicode`, `smooth`, `rune`, `MinecraftSeven`, `MinecraftTen`, NetEase fallback `FZLTHJW_1.ttf`).
- `SectionCodeParser`:
  - Exact 28-entry `§` RGBA color palette with NetEase 3.11 overrides (`§7 = #C6C6C6`, `§g = #F0CF17`, `§v = #EB7214`), `§l` bold (preserving exact `getLineLength` +1.0 vs `_drawText` +1.0 ASCII / +0.5 Unicode), `§o` italic `±1.0f` X-shear, `§r` reset, Thai combining marks `U+0E31..U+0E4E` (mask `0x3FC003F9`).
- `measure_text` (`MinecraftUIMeasureStrategy::measureText` `0x8af8cbc`):
  - Exact space/`\n` tokenization, CJK char-by-char wrap vs Western hyphenation (`!hide_hyphen`), `"..."` ellipsis truncation (`0x8afab44`), `font_size` table `[0.5, 1.0, 2.0, 4.0]` × `font_scale_factor`, `line_padding`, and `auto_scale` binary search (`[0.0, 10.0]`, tol `0.01`).

### 1.3 `mcui-render` (GuiData, DisplayList, CPU Rasterizer & Diff Engine)
- `GuiData`:
  - Physical `(phys_w, phys_h)` + scale table `[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]` (or explicit override `gui_scale`), `inv_gui_scale = 1.0 / gui_scale`, logical `(phys_w * inv_gui_scale, phys_h * inv_gui_scale)`.
  - Exact snapping helpers:
    - `round_to_nearest_pixel(x) = inv_gui_scale * (gui_scale * x).trunc()` (`0x6e8acf4`)
    - `ceil_to_nearest_pixel(s) = inv_gui_scale * (gui_scale * s).ceil()` (`0x6e8ad18`)
- `DisplayList`:
  - Ordered `RenderBatch` groups by scissor rect (with degenerate `< 1.0f` batch skip and normalized `[0,1]` clamping), each containing 3 ordered queues: Sprites -> CustomPlaceholder -> Text.
  - Tracks per-command `control_id` & `control_path` so `explain_pixel(x, y)` returns the exact stack of commands/controls that painted pixel `(x, y)`!
  - Tracks `excluded_masks: Vec<ExcludedRect>` for `ItemRenderer`, `PaperDoll`, `Banner`/`Shield`/`MobHead`, `Minimap`, `Panorama`.
- Deterministic CPU Rasterizer:
  - 4 exact 2D Sprite materials: nearest, bilinear, grayscale+nearest, grayscale+bilinear.
  - `drawImage` snapping: `pos` via `truncf`, `size` via `ceilf`.
  - Native `NinePatchLayer` (overall `truncf`, float sub-quads, `base_size` UV ratio) vs NetEase `is_new_nine_slice`/`oldNineSlice` (clamped to `0.5 * tex` in `f64`, scaled by `invGuiScale`, 9 independent `drawImage` calls, fallback to native when clipped!).
  - All 6 `clip_direction`s (`none`, `left`, `right`, `up`, `down`, `center`) + `clip_ratio` + `clip_pixelperfect` (`floorf`).
  - `fill` (aspect-fill UV crop), `keep_ratio` (aspect-fit letterbox), `tiled` (`false`, `true`, `x`, `y`) + `tiled_scale`.
  - `rotate_angle` (degrees, CCW screen-space 3×3 matrix around normalized `rotate_pivot`).
  - Exact `flushText` `+1.0f` top offset, shadow color `(0.25, 0.25, 0.25, 1.0)` and shadow offset `(0.65, 0.65) * (1.0 ASCII | 0.7692308 Unicode)`.
- Anti-Blindspot Diff & Visualization Engine (pure Rust, zero Python deps!):
  - PNG load/save (`image` crate).
  - Global metrics + **per-control bbox worst-case error** (max channel delta, MAE, RMSE, mismatch pixel ratio) + **4-connected error cluster BFS** (sorted by cluster area & max delta, ignoring `excluded_masks`).
  - Automated **1:1 & 4× nearest-neighbor zoom montage PNG** of top-K worst mismatch clusters / controls (side-by-side: Reference | Headless | Amplified AbsDiff | Overlay).

### 1.4 `mcui-core` (Runtime Engine & Scene Graph)
- `UiEngine`: owns `ResourcePackStack`, `UiRegistry`, `FontEngine`, `TextureCache`, `GuiData`, screen stack (`ScreenView`s), global property bag, sound event log (`SoundEvent { frame, time_s, control_path, sound_name, volume, pitch, source }`).
- `UiControl`: exact ModSDK locks (`lock_size_by_modsdk`, `lock_pos_by_modsdk`), flags (`pos_dirty`, `hovered`, `visible_self`, `visible_tree`, `enabled_self`, `enabled_tree`, `selected`), `position`, `size`, `alpha`, `propagate_alpha`, `layer`, `clips_children`, `clip_offset`, `allow_clipping`, `property_bag`, components.
- `VisualTree` multi-pass dirty convergence (`DIRTY_VISIBILITY=1`, `DIRTY_COLLECTIONS=2`, `DIRTY_LAYOUT=4`, `DIRTY_BATCHES=8`, `DIRTY_FOCUS=16`, `bindings_dirty`, `layout_vars_dirty`).
- `LayoutManager` + 2-phase `LayoutVariables::solve` + all 21 `LayoutRuleTerm` types (`0..20`) + `StackPanel` + `Grid` + `Collection` + `Factory`.
- Interactive components (`Input`, `Button`, `Gesture`, `Toggle` 8 states + radio groups, `Dropdown`, `Slider`, `TextEdit`, `ScrollView` with 1/8px quantization & overscroll, `Focus`) + 2-pass `DataBinding` expression evaluator.
- `UIAnimationController` (fixed 1/60s step, max 5 steps, all 9 `anim_type` subclasses, all 32 easings, NetEase property animations) + `SoundComponent`.

### 1.5 `mcui-ffi` (`mcui_headless.dll` C ABI) & `python27/mcui_headless/`
- Pure C ABI (`extern "C"`):
  - Engine handle (`*mut EngineHandle`): `mcui_engine_new`, `mcui_engine_free`.
  - Single clean JSON-RPC command entry `mcui_engine_call(handle, cmd_json_utf8) -> *mut c_char` (for rich control tree mutations, queries, input injection, diffing, dumps) PLUS fast typed C functions for hot-path calls (`mcui_set_position`, `mcui_set_size`, `mcui_set_alpha`, `mcui_set_visible`, `mcui_set_sprite_uv`, `mcui_render_rgba`, `mcui_save_png`, `mcui_free_string`).
- Python 2.7 (`D:\Program\Python27\python.exe`, 64-bit) uses **only** stdlib (`ctypes`, `json`, `os`, `sys`, `time`) — ZERO third-party packages!

---

## 2. Verification Methodology (Engine Fidelity vs Product Fidelity)

1. **Decouple Two Questions**:
   - **Engine Fidelity (`Headless === Real NetEase 3.11`)**: verified by running identical JsonUI / PyreactMC / `pyreact-ore-ui` screens in both `pyreact-headless-mcui` and live NetEase 3.11 (background managed MCDK + WGC capture), gated on **per-control worst-case error & connected error clusters** (NEVER whole-frame average alone).
   - **Product Fidelity (`App === Target Design Spec`)**: once Engine Fidelity passes, AI agents iterate on PyreactMC apps at millisecond speed offline with `explain_pixel` / `explain_layout` / `sound_log`.
2. **Atomic Conformance Suite + Differential Fuzzing**:
   - 35+ single-feature atomic JsonUI tests (anchors, `%c`/`%cm`/`%sm`/`fill`, `StackPanel` priority, `Grid` rescaling, 9-slice native vs `oldNineSlice`, all 6 `clip_direction`s, `fill`/`keep_ratio`/`tiled`, `rotate_angle`, `BitmapFont`/`TrueTypeFont`/`SmoothFont`, `§` colors/bold/italic/shadow, CJK wrap/ellipsis, `Button`/`Toggle`/`Slider`/`TextEdit`/`ScrollView`/`DataBinding`/animations/sounds).
   - Seeded random 2D JsonUI tree fuzzer comparing Headless vs NetEase 3.11 to catch unknown interaction edge cases automatically.
