# pyreact-headless-mcui

Standalone headless Minecraft Bedrock (NetEase 3.11 ModSDK) 2D JsonUI runtime, pixel-accurate CPU renderer, and Python 2.7 ModSDK test harness for [PyreactMC](https://github.com/Happy2018new) and general 2D Bedrock JsonUI.

## Architecture

- **Rust Core (`crates/`)** compiled to `x86_64-pc-windows-msvc` `cdylib` (`mcui_headless.dll`):
  - `mcui-json`: Resource pack stack, JSONC parser, `_ui_defs.json`, `_global_variables.json`, `@ns.template` inheritance, `$var` / `$var|default` / `variables` / `requires` / `ignored` / `modifications`, 9-slice texture `.json` sidecars, `.lang` localization.
  - `mcui-font`: `BitmapFont` (`default8.png` + `glyph_XX.png` alpha-scan), `TrueTypeFont` (`hhea` 8-unit normalization, `buildScale = 4/3`), `MSDF SmoothFont` (`smooth_XX.png` + `.fontdata` + `remapping.dat`), `font_metadata.json` alias chains, exact 28-entry `§` color/style parser (including NetEase 3.11 overrides), `MinecraftUIMeasureStrategy::measureText` word-wrap & `"..."` ellipsis.
  - `mcui-render`: `GuiData` scale table & asymmetric `truncf`/`ceilf` pixel snapping, `DisplayList` + `RenderBatch` scissor queues, deterministic exact CPU rasterizer (4 sprite materials, native `NinePatchLayer` & NetEase `oldNineSlice`, all 6 clip directions, `fill`/`keep_ratio`/`tiled`, CCW `rotate_angle`/`rotate_pivot`), PNG I/O, and built-in Anti-Blindspot Diff Engine (per-control worst-case bbox metrics, connected error clusters, 1:1/4x worst-region zoom montage, `explain_pixel(x, y)`).
  - `mcui-core`: `UIControl` tree with NetEase ModSDK size/pos locks (`+0x10`/`+0x11`), `VisualTree` multi-pass dirty convergence, `LayoutManager` 2-phase topological solver with all 21 `LayoutRuleTerm` types, `StackPanel`/`Grid`/`Collection`/`Factory`, `Input`/`Button`/`Toggle`/`Dropdown`/`Slider`/`TextEdit`/`ScrollView`/`Focus`, 2-pass `DataBinding` expression evaluator, `UIAnimationController` (32 easings + NetEase property animations), and `SoundEventRecorder`.
  - `mcui-ffi`: Stable C ABI (`cdylib`) for Python 2.7 `ctypes` + standalone CLI (`mcui-cli`).
- **Python 2.7 Runtime (`python27/mcui_headless/`)**:
  - Zero third-party Python 2.7 dependencies (pure stdlib `ctypes` matching 64-bit `Python 2.7.13`).
  - Drop-in `mod.client.extraClientApi`, `ScreenNode`, `BaseUIControl` (and typed subclasses), `ViewBinder`, `ViewRequest`, `GameComponent`, and `CustomAudioComponent`.

## White-Box Specifications (`docs/`)

All algorithms, struct offsets, float constants, and NetEase 3.11 quirks are reverse-engineered from `libminecraftpe.so` (NetEase Bedrock `3.11.100.303923`, ARM64) and documented in:

- `docs/spec_01_layout_containers.md` — `UIControl`, `VisualTree`, `LayoutManager`, all 21 `LayoutRuleTerm` types, `StackPanel`, `Grid`, `Collection`, `Factory`
- `docs/spec_02_interactive_binding.md` — `Input`, `Button`, `Toggle`, `Dropdown`, `Slider`, `TextEdit`, `ScrollView`, `Focus`, `DataBinding`
- `docs/spec_03_anim_sound_modsdk.md` — `UIAnimationController`, 32 easings, NetEase property animations, `SoundComponent`, ModSDK `gui` glue layer
- `docs/spec_04_font_text_sprite.md` — `GuiData`, `RenderBatch`, `SpriteComponent`, 9-slice, `BitmapFont`/`TrueTypeFont`, 28 `§` colors, `TextComponent` wrap/ellipsis
- `docs/spec_05_pyreact_and_assets.md` — `PyreactMC` / `pyreact-ore-ui` ModSDK API inventory & NetEase 3.11 vanilla asset formats
