# Spec 04: GuiData, RenderBatch, SpriteComponent, NineSlice, Fonts & TextComponent

> **Target Binary**: Minecraft Bedrock Edition NetEase `3.11.0.499929` (`libminecraftpe.so`, ARM64 / AArch64, `imagebase = 0x0`).
> **Verification Standard**: Every struct offset, bitmask, IEEE-754 float constant, enum value, edge case, and formula below is verified directly from Hex-Rays decompilation / ARM64 disassembly / memory dumps of `libminecraftpe.so` and cross-checked against the shipped NetEase `3.11.0.499929` vanilla resource pack.

---

## 1. `GuiData` Scale Calculation & Pixel Snapping

### 1.1 Struct Layout & Scale Table
Verified from `GuiData::setScreenSizeData` (`0x6e90770`), `sub_6E8AAB0`, `sub_6E8ACF4`, `sub_6E8AD10`, `sub_6E8AD18`:

| Offset | Type | Field | Notes |
|---|---|---|---|
| `+0x44` | `Vec2` (`f32[2]`) | `mTotalScreenSize` | Physical framebuffer pixels |
| `+0x4C` | `Vec2` (`f32[2]`) | `mScreenSize` | Effective screen size |
| `+0x54` | `Vec2` (`f32[2]`) | `mGuiSize` | Virtual GUI coordinate size (`trunc(round_away(screenSize * invGuiScale))`) |
| `+0x60` | `f32` | `mGuiScale` | Integer scale in `[1.0..8.0]` (unless forced) |
| `+0x64` | `f32` | `mInvGuiScale` | `1.0f / mGuiScale` (read by `sub_6E8AD10` / PLT `sub_EAE7500`) |

**Scale Table (`aFf_1` at `0x31753f4`)**:
- `0x31753f4` holds a leading `0.65f` (`0x3f266666`); the 8-entry indexed table starts at **`0x31753f8`** (`index 0..7`):
  ```rust
  pub const GUI_SCALE_TABLE: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
  ```

### 1.2 Screen Size to `mGuiScale` & `mGuiSize` (`0x6e90770`, `0x6e905d8`, `0x6e8ff3c`, `0x6e8fc68`)
1. If forced GUI scale `!= 0.0f`, `mGuiScale = forcedScale` directly.
2. Otherwise compute `eff = totalSize * safeZone * extraScale`.
3. Compute `defaultIdx` (`sub_6E8FF3C`) and `maxIdx` (`sub_6E8FC68`) based on `platformProfile = AppPlatform::vtable+1824()`:
   - **Case `0` (Desktop / Windows / Win32)**: `ws = eff.x * (1.0 / 376.0)` (`0.0026595744f`), `hs = eff.y * (1.0 / 250.0)` (`0.004f`).
   - **Case `4` (Console / Split-screen)**: if `clientInstance->vtable+480()`, `ws = eff.x * (1.0 / 430.0)` (`0.0023255814f`), `hs = eff.y * (1.0 / 240.0)` (`0.004166667f`); else same as Case `0`.
   - **Case `5` (`0x6e90208`, default scale only)**: `ws = eff.x * (1.0 / 380.0)` (`0.002631579f`), `hs = eff.y * (1.0 / 220.0)` (`0.0045454544f`).
   - **Mobile (`platformProfile <= 2 && dpi >= 1`)**: diagonal inches `diag = sqrt(w*w + h*h) / dpi`; `denom = if diag < 7.5 { 81.0 } else { 66.0 }`; `s = llroundf(dpi / denom)`.
   - **Fallback**: `ws = eff.x * (1.0 / 320.0)` (`0.003125f`), `hs = eff.y * (1.0 / 210.0)` (`0.004761905f`).
   - For non-mobile profiles, `s = min(ws, hs)`, mapped to table index `0..7`: `<= 1 -> 0`, `2 -> 1`, ..., `7 -> 6`, `>= 8 -> 7`.
4. Clamp `defaultIdx` to `[ceil(maxIdx / 2), maxIdx]`.
5. Apply user `guiScaleModifier` (clamped to `[ceil(trunc(maxScale) * 0.5) - baseScale, maxScale - baseScale]`) and look up `mGuiScale = GUI_SCALE_TABLE[clamp(idx, 0, 7)]` (`0x6e905d8`).
6. Set `mInvGuiScale = 1.0f / mGuiScale`.
7. Compute `mGuiSize` (`0x6e907cc..0x6e907d0`, `FRINTA` then `FRINTZ`):
   ```rust
   // ARM64 FRINTA (round half away from zero) followed by FRINTZ (trunc)
   m_gui_size.x = (screen_size.x * m_inv_gui_scale).round().trunc();
   m_gui_size.y = (screen_size.y * m_inv_gui_scale).round().trunc();
   ```

### 1.3 Pixel Snapping Primitives
- **`GuiData::roundToNearestPixel`** (`0x6e8acf4`, ARM64 `FRINTZ` — **truncation toward zero**, NOT half-up rounding!):
  ```rust
  #[inline]
  pub fn round_to_nearest_pixel(gui_scale: f32, inv_gui_scale: f32, v: f32) -> f32 {
      inv_gui_scale * (gui_scale * v).trunc()
  }
  ```
- **`GuiData::ceilToNearestPixel`** (`0x6e8ad18` -> `0xeae331c` -> `0x13a17940`):
  ```rust
  #[inline]
  pub fn ceil_to_nearest_pixel(gui_scale: f32, inv_gui_scale: f32, v: f32) -> f32 {
      let scaled = gui_scale * v;
      let t = scaled.trunc();
      let mut i = scaled as i32;
      if t < scaled { i += 1; } // exact ceilf semantics within i32 range
      inv_gui_scale * (i as f32)
  }
  ```
- **Integer Floor Helper** (`sub_EAE3CF4` -> `0x13a17928`, used by `clip_pixelperfect`):
  ```rust
  #[inline]
  pub fn floor_to_i32(v: f32) -> i32 {
      let t = v.trunc();
      let mut i = v as i32;
      if t > v { i -= 1; } // exact floorf semantics within i32 range
      i
  }
  ```
- **`UIRenderContext` Vector Snapping Helpers**:
  - `sub_8B007BC` (`UIRenderContext::vtable+328`): snaps `Vec2` in place using `roundToNearestPixel` (`truncf`).
  - `sub_8B00654` (`UIRenderContext::vtable+320`): snaps `Vec2` in place using `ceilToNearestPixel` (`ceilf`).

---

## 2. `RenderBatch` Queues & Clipping / Scissor Pipeline

### 2.1 `RenderBatch` Structure (Stride `272` Bytes, `0x74a659c`)
`ScreenView::_renderBatch` (`0x74a659c`) iterates over an array of 272-byte `RenderBatch` records (`a3[3] .. a3[4]`). Each batch groups adjacent controls sharing render state and contains **three ordered queues**:

| Offset | Type | Field | Notes |
|---|---|---|---|
| `+0x00` | `i32` | `batchType` | `1` = custom-render batch with begin/end hooks (`vtable+88`/`+96`), `2` = post-custom sprite flush |
| `+0x0C` | `f32` | `alpha` | Batch propagated alpha |
| `+0x10` | `Color` (`f32[4]`) | `tintColor` | Passed to `flushImages` (`vtable+80`) |
| `+0x20` | `u32` | `materialIndex` | Passed to `sub_6F3CB40` (`0x6f3cb40`) |
| `+0x28` | `f32[4]` | `clipRect` | `(minX, maxX, minY, maxY)` in GUI coordinates |
| `+0x38` | `bool` | `hasClip` | Enables scissor or stencil clipping |
| `+0x39` | `bool` | `hasInvertedClip` | Secondary scissor/stencil flag (`+57`) |
| `+0x40` | `Vec<Rect>` | `multiClipRects` | Used when `MiscData` flag `& 4` (multi-rect stencil mode) |
| `+0xC0` | `bool` | `hasCustomRender` | Enables `CustomRenderComponent` execution |
| `+0xC4` | `u32` | `customPass` | Passed to `sub_6FC728C` |
| `+0xC8..+0xD0` | `Vec<CustomRenderComponent*>` | **Queue 2: CustomRender** | Rendered after Sprites, before Text |
| `+0xE0..+0xE8` | `Vec<SpriteComponent*>` | **Queue 1: Sprites** | Rendered FIRST (`sub_6F487B4`) |
| `+0xF8..+0x100` | `Vec<TextComponent*>` | **Queue 3: Text** | Rendered LAST (`vtable+160` -> `0x6f4c9f0`) |

### 2.2 Per-Batch Execution Order (`0x74a659c`)
For each non-empty `RenderBatch`:
1. **Clip Setup** (`+56 != 0`):
   - **Hardware Scissor Mode** (`qword_14CEBE10->vtable+16()` returns true, `0x74a6d10`):
     - Checks if clip rect is degenerate: `isEmpty = (maxX - minX) < 1.0f || (maxY - minY) < 1.0f` (`0x74a6d18..0x74a6d30`).
     - Calls `UIRenderContext::enableScissorTest(clipRect)` (`vtable+184` -> `sub_8B00F28`).
     - If `isEmpty`, **skips all three queues** and jumps straight to clip teardown (`LABEL_62`).
   - **Stencil Clipping Fallback** (`0x74a66e4..0x74a6834`):
     - Calls `beginClipping` (`vtable+136`), writes clip quad(s) via `vtable+160` (`sub_8AFFE1C` -> `sub_6EAC8C8`), optionally inverts via `vtable+168` if `+57 != 0`.
2. **Queue 1 — Sprites** (`+224..+232`, `0x74a6880` in `ScreenView_renderBatch_p2.c`):
   - Reserves image buffer via `vtable+336`.
   - Calls `SpriteComponent::render` (`0x6f487b4`) for every sprite in the batch.
   - Flushes all queued quads with `UIRenderContext::flushImages(tintColor, material, alpha)` (`vtable+80` -> `0x8afdaec`).
3. **Queue 2 — CustomRender** (`+200..+208`):
   - If `batchType == 1`, calls `vtable+88` (begin).
   - If `+192 != 0`, calls `vtable+104(51)` and invokes `sub_6FC728C(comp, ctx, pass)` on each custom renderer.
   - If `batchType == 2`, calls `flushImages(white, material, alpha)`; else if `batchType == 1`, calls `vtable+96` (end).
4. **Queue 3 — Text** (`+248..+256`):
   - Calls `UIRenderContext::setTextAlpha(alpha)` (`vtable+32`).
   - Calls `TextComponent::render` (`vtable+160` -> `0x6f4c9f0`) for each text component.
   - Calls `UIRenderContext::flushText(deltaTime, ...)` (`vtable+56` -> `0x8afbf5c`).
5. **Clip Teardown** (`+56 != 0`):
   - Hardware scissor: `UIRenderContext::disableScissorTest()` (`vtable+192` -> `sub_8B010B8`).
   - Stencil fallback: `endClipping` (`vtable+144`), clears stencil mask (`vtable+160` / `vtable+176`).

### 2.3 Scissor Normalization, Clamping & Visibility Culling
- **`UIRenderContext::enableScissorTest`** (`sub_8B00F28`, `0x8b00f28`):
  Reads GUI screen size `(guiW, guiH)` from `GuiData + 0x54` (`sub_6E8ACE4` + `16/20`), normalizes the GUI-space clip rect `(minX, maxX, minY, maxY)` to `[0.0, 1.0]`:
  ```rust
  let nx0 = (rect.min_x / gui_w).clamp(0.0, 1.0);
  let ny0 = (rect.min_y / gui_h).clamp(0.0, 1.0);
  let nx1 = (rect.max_x / gui_w).clamp(0.0, 1.0);
  let ny1 = (rect.max_y / gui_h).clamp(0.0, 1.0);
  // Stored in ScreenContext (+112..+128):
  scissor_origin = Vec2::new(nx0, ny0);           // v12[14]
  scissor_size   = Vec2::new(nx1 - nx0, ny1 - ny0); // v12[15]
  scissor_enabled = true;                         // v12[16] = 1
  ```
  `disableScissorTest` (`sub_8B010B8`) simply clears `scissor_enabled = 0`.
- **Control-Level Clip Culling (`sub_749B2D0`, `0x749b2d0`)**:
  During batch collection, controls subject to `allow_clipping` (`UIControl +0x38` bit 10) are tested against the active `clips_children` rect (offset by `clip_offset` at `UIControl +0x84`):
  - Rounds `(clipSize)`, `(ctrlPos)`, `(clipMin)`, `(ctrlSize)` with `FRINTA` (`vrnda_f32` -> `i32`).
  - If `clipW * clipH == 0`: `clippedOut = false` (`0x749b398`, degenerate zero-area clip is treated as non-culling here).
  - Else tests strict disjointness in rounded integer space (`0x749b380`):
    `clippedOut = (ctrlMinX > clipMaxX) || (ctrlMinY > clipMaxY) || (clipMinX > ctrlMaxX) || (clipMinY > ctrlMaxY)`.
  - Emits `ScreenEvent(23 = ClippedStateChanged)` when clipped state toggles (`0x749b3c4`).

---

## 3. `SpriteComponent` Complete Rendering Pipeline

### 3.1 Struct Layout (`584` Bytes)
Verified from constructor `sub_6F47F14` (`0x6f47f14`), clone `sub_6F48620` (`0x6f48620`), destructor `sub_6F480E0` (`0x6f480e0`), `_populateSpriteComponent` (`0x6f72c64`), and `render` (`0x6f487b4`):

| Offset | Type | Default (`0x6f47f14`) | Field / JSON Property |
|---|---|---|---|
| `+0x08` | `UIControl*` | owner | Owning `UIControl` |
| `+0x10` | `bool` | `false` | `default_size_scales_to_ratio` |
| `+0x14` | `Vec2` | `(0.0, 0.0)` | Cached content/aspect size |
| `+0x1C` | `f32` | `1.0` | Component scale / alpha |
| `+0x20` | `ResourceLocation` | empty | `texture` + `texture_file_system` (`+32` fileSystem, `+40` path, `+64` hash) |
| `+0x50` | `TextureMetadata` | empty | Loaded `.json` sidecar metadata (`nineslice_size`, `base_size`, etc.) |
| `+0x100` | `TexturePtr` | empty | Resolved GPU texture handle (`sub_934F6FC`) |
| `+0x120` | `u32[2]` | `(0, 0)` | Loaded texture pixel dimensions `(texW, texH)` |
| `+0x188` | `i32` | `1` | Material/state index |
| `+0x18C` | `Vec2` | `(0.0, 0.0)` | `uv` (pixels) |
| `+0x194` | `Vec2` | `(0.0, 0.0)` | `uv_size` (pixels; `(0,0)` falls back to metadata or full `(texW, texH)`) |
| `+0x19C` | `Color` (`f32[4]`) | `(1, 1, 1, 1)` | `color` (RGBA) |
| `+0x1AC` | `f32[4]` | `(0, 0, 0, 0)` | `nineslice_size` = `[left, top, right, bottom]` (`0x6fe0c14`) |
| `+0x1BC` | `u8` | `0` | `clip_direction` (`0=none, 1=left, 2=right, 3=up, 4=down, 5=center`) |
| `+0x1C0` | `Vec2` | `(1.0, 1.0)` | `tiled_scale` |
| `+0x1C8` | `Vec2` | `(0.0, 0.0)` | `invTexSize = (1.0 / max(texW, 1), 1.0 / max(texH, 1))` (`0x6f49f30`) |
| `+0x1D0` | `u32` | `0` | `tiled` mode (`0=false, 1="x", 2="y", 3=true/"xy"/"yx"`) |
| `+0x1D4` | `f32` | `0.0` | `clip_ratio` |
| `+0x1D8` | `u16` | `0x060D` | Bitfield flags (see table below) |
| `+0x1DA` | `bool` | `false` | `is_new_nine_slice` (NetEase legacy/ModSDK `"oldNineSlice"` mode) |
| `+0x1DC` | `f32` | `0.0` | `nine_slice_top` (parsed as `int -> f32` in `0x6f72c64`) |
| `+0x1E0` | `f32` | `0.0` | `nine_slice_bottom` (falls back to typo **`nine_slice_buttom`**!) |
| `+0x1E4` | `f32` | `0.0` | `nine_slice_left` |
| `+0x1E8` | `f32` | `0.0` | `nine_slice_right` |
| `+0x1F0` | `f32` | `0.0` | `rotate_angle` (degrees, local) |
| `+0x1F4` | `f32` | `0.0` | Inherited parent rotation angle (degrees) |
| `+0x1F8` | `Vec2` | `(0.0, 0.0)` | Inherited parent world pivot |
| `+0x200` | `Vec2` | `(0.5, 0.5)` | `rotate_pivot` (normalized `[0..1]`, default `0x2bcbc50`) |
| `+0x208` | `f32[9]` | Identity | Column-major 3x3 rotation matrix (`+520..+552`) |
| `+0x230` | `std::string` | `""` | `zip_folder` |

**`SpriteComponent` Flags (`+0x1D8`, `u16`, default `0x060D = bits 0, 2, 3, 9, 10`)**:

| Bit | Mask | JSON Property | Default |
|---|---|---|---|
| 0 | `0x0001` | `clip_pixelperfect` | `true` |
| 1 | `0x0002` | `hasExplicitNineSlice` (set iff any component of `nineslice_size != 0.0`) | `false` |
| 2 | `0x0004` | `pixel_perfect` | `true` |
| 3 | `0x0008` | `keep_ratio` | `true` |
| 4 | `0x0010` | `fill` | `false` |
| 5 | `0x0020` | `grayscale` | `false` |
| 6 | `0x0040` | `bilinear` | `false` |
| 8 | `0x0100` | `force_texture_reload` | `false` |
| 9 | `0x0200` | `textureDirty` (internal) | `true` |
| 10 | `0x0400` | `allow_debug_missing_texture` | `true` |
| 11 | `0x0800` | `color_corrected` | `false` |

> **NetEase Typo Compatibility (`0x6f72c64`)**: `_populateSpriteComponent` first reads `nine_slice_buttom` (default `0`), then passes that value as the default when reading `nine_slice_bottom`! So `nine_slice_bottom` wins if present; otherwise `nine_slice_buttom` is honored. All four `nine_slice_*` JSON properties are parsed via `sub_7012524` (integer) and cast `(float)(int)`.

### 3.2 Sprite Material Selection (`sub_6F3CB40`, `0x6f3cb40`)
`SpriteComponent` selects one of 4 shader materials from the `(grayscale, bilinear)` bits (`flags +0x1D8` bits 5 & 6):

| Material Index | `grayscale` | `bilinear` | Material Name (`0x6f3cb40`) |
|---|---|---|---|
| `1` | `false` | `false` | `"ui_textured_and_glcolor_sprite"` |
| `2` | `false` | `true` | `"ui_textured_and_glcolor_bilinear_sprite"` |
| `3` | `true` | `false` | `"ui_grayscale"` |
| `4` | `true` | `true` | `"ui_grayscale_bilinear"` |

(Indices `5..16` in `0x6f3cb40` are reserved for glint, stencil, banner, shield, mob/dragon heads, conduit, items, multicolor tint, and item models.)

### 3.3 `drawImage`, `drawNineslice` & `flushImages` Snapping Semantics
- **`UIRenderContext::drawImage`** (`0x8afd204`):
  - Snaps **destination position** with `GuiData::roundToNearestPixel` (`truncf`, `0x6e8acf4`).
  - Snaps **destination size** with `GuiData::ceilToNearestPixel` (`ceilf`, `0x6e8ad18`)!
  - Pushes an 88-byte quad record (`+8` pos, `+16` size, `+24` uvMin, `+32` uvSize, `+40` colorCorrected, `+44..+76` 3x3 rotMatrix, `+80` hasRot).
- **`UIRenderContext::drawNineslice`** (`0x8afd548` + `0x8afd994`):
  - Emits up to 9 sub-quads (4 corners + 4 edges + center) **WITHOUT per-sub-quad pixel snapping** — all sub-quad positions and sizes remain raw `f32`, multiplying pixel-space UVs by `invTexSize` stored at `NinesliceInfo.invTexSize`.
  - Overall control bounds were already snapped once by `SpriteComponent::render` before subdivision (`sub_8B00654` `ceilf` on `ctrlSize`, `sub_8B007BC` `truncf` on `ctrlPos`, at `0x6f48f50` / `SpriteComponent_render_p1.c`).
- **`UIRenderContext::flushImages`** (`0x8afdaec`):
  - Emits 4 vertices per 88-byte quad in winding order:
    1. Bottom-Left: `(x, y + h)`, UV `(u, v + dv)`
    2. Bottom-Right: `(x + w, y + h)`, UV `(u + du, v + dv)`
    3. Top-Right: `(x + w, y)`, UV `(u + du, v)`
    4. Top-Left: `(x, y)`, UV `(u, v)`
  - If `hasRot` (`+80 != 0`), transforms each corner `(vx, vy)` by the column-major 3x3 matrix `m[0..9]`:
    ```rust
    let rx = m[0] * vx + m[3] * vy + m[6];
    let ry = m[1] * vx + m[4] * vy + m[7];
    ```

### 3.4 `SpriteComponent::render` (`0x6f487b4`) Decision Tree
1. **Early out**: If `clip_direction != 0 && clip_ratio == 1.0f`, return immediately (`0x6f487e4`).
2. **Texture & UV Resolution**:
   - Loads texture (`vtable+256` / `+264` if `zip_folder` non-empty) and sidecar metadata (`vtable+280`).
   - Calls `sub_6F49E24` to sync `(texW, texH)` and `invTexSize = (1.0 / max(texW, 1), 1.0 / max(texH, 1))`.
   - `uvSize`: if `this.uv_size == (0, 0)`, uses texture atlas entry size if non-zero, else `(texW as f32, texH as f32)`.
   - `uv`: if `this.uv == (0, 0)` and texture has atlas entry, uses atlas entry UV origin.
3. **Update Rotation Matrix**: Calls `SpriteComponent::_updateRotateMatrix` (`0x6f48224`).
4. **Branch A — NetEase `is_new_nine_slice` Fast Path** (`+474 != 0 && !(clip_direction != 0 && clip_ratio != 0.0f)`):
   Calls `sub_EAE3EE8 -> sub_100CF014` (Section 3.5.2 below) and returns!
5. **Branch B — Native Bedrock Nine-Slice Path**:
   Active if ANY of:
   - `is_new_nine_slice != 0` (when clipping is active! Populates `slice = [left, top, right, bottom]` from `+484, +476, +488, +480`), OR
   - `hasExplicitNineSlice` (`flags & 2 != 0`), OR
   - Sidecar `.json` metadata contains `nineslice_size` (`sub_7021E98`).
   Uses `sub_8B00654` (`ceilf` on `ctrlSize`) + `sub_8B007BC` (`truncf` on `ctrlPos`), subdivides into 9 regions, optionally tiles/clips edges & center, and submits via `drawNineslice` (`vtable+72` -> `0x8afd548`). (Section 3.5.1 below.)
6. **Branch C — Standard Single-Quad / Tiled / Aspect Cascade** (`0x6f48fd0..0x6f49844`, strictly prioritized!):
   1. If `clip_direction != 0 && clip_ratio > 0.0f`:
      - If `tiled != 0`: `sub_6F4A8C0` (tiled + clipped).
      - Else: `sub_6F4A9AC` (applies `keep_ratio` first if `flags & 8`, then `sub_6F4B474` clip, then `drawImage`).
   2. Else if `tiled != 0`: `sub_6F4ABD4` (tiles via `sub_6F4B7D8`, emitting one `drawImage` per tile).
   3. Else if `fill` (`flags & 0x10`): `sub_6F4ACC0` (aspect-fill center UV crop + `drawImage`).
   4. Else if `keep_ratio` (`flags & 0x08`): `sub_6F4AE00` (aspect-fit letterbox + `drawImage`).
   5. Else: direct `drawImage` with `uv * invTexSize`, `uvSize * invTexSize`.

> **Priority Caveat**: Notice `fill` (`0x10`) takes precedence over `keep_ratio` (`0x08`), `tiled` takes precedence over both `fill` and `keep_ratio`, and clipping with `keep_ratio` works (`0x6f4a9ac`), whereas clipping with `fill` ignores `fill`!

### 3.5 Nine-Slice Modes Compared: Native Bedrock vs NetEase `is_new_nine_slice`

#### 3.5.1 Native Bedrock Nine-Slice (`0x6f487b4` + `0x6fe0c14` + `0x8afd548`)
- `nineslice_size` JSON parser (`0x701330c` -> `0x6fe0c14`): accepts either a single number `s` (expands to `[s, s, s, s]`) or a 4-element array `[left, top, right, bottom]`!
- **Base size scaling (`base_size` from texture `.json` sidecar, `SpriteComponent_render_p1.c` `0x6f48f70..0x6f48fb0`)**:
  ```rust
  let (scale_x, scale_y) = if base_size.x == 0.0 || base_size.y == 0.0 {
      (1.0, 1.0)
  } else {
      (uv_size.x / base_size.x, uv_size.y / base_size.y)
  };
  ```
  - Screen-space border sizes are `[left, top, right, bottom]` directly in GUI units (zeroed along an axis if `ctrlSize[axis] == 0.0f` via `vbic` / `vceqz_f32`!).
  - Texture-pixel UV border sizes are `[left * scale_x, top * scale_y, right * scale_x, bottom * scale_y]`.
  - Center destination size: `(ctrlSize.x - (left + right), ctrlSize.y - (top + bottom))` (NOTE: NOT clamped to 0 if control is smaller than borders!).
  - Overall `ctrlPos` is snapped via `truncf` (`sub_8B007BC`) and `ctrlSize` via `ceilf` (`sub_8B00654`); sub-quads are emitted as raw floats via `drawNineslice` (`0x8afd548`).
  - Supports `tiled` (`tiled == 1` tiles top/bottom edges & center in X; `tiled == 2` tiles left/right edges & center in Y; `tiled == 3` tiles all edges & center) AND `clip_direction` / `clip_ratio` (`SpriteComponent_render_p2.c`, selectively clipping the perpendicular edges & center and omitting hidden opposite corners!).

#### 3.5.2 NetEase `is_new_nine_slice` / ModSDK `"oldNineSlice"` (`sub_100CF014`, `0x100cf014`)
Used whenever `is_new_nine_slice: true` AND `!(clip_direction != 0 && clip_ratio != 0.0f)`:
1. Fetches `invGuiScale = GuiData::getInvGuiScale()` (`0x6e8ad10` = `1.0f / mGuiScale`) and full texture dimensions `(texW, texH)` (`sub_934F6E0`).
2. **Clamps each slice to half the full texture dimension (double-precision comparison, `0x100cf2d8..0x100cf31c`)**:
   ```rust
   let half_w = 0.5_f64 * (tex_w as f64);
   let half_h = 0.5_f64 * (tex_h as f64);
   let l = if (nine_slice_left as f64)   > half_w { half_w as f32 } else { nine_slice_left };
   let t = if (nine_slice_top as f64)    > half_h { half_h as f32 } else { nine_slice_top };
   let r = if (nine_slice_right as f64)  > half_w { half_w as f32 } else { nine_slice_right };
   let b = if (nine_slice_bottom as f64) > half_h { half_h as f32 } else { nine_slice_bottom };
   ```
   *(Note: clamps against full `texW`/`texH` even when `uv_size` is set!)*
3. **Scales screen-space border sizes by `invGuiScale` (`0x100cf324`, `0x100cf3d4`, `0x100cf670`)**:
   ```rust
   let dst_l = l * inv_gui_scale;
   let dst_t = t * inv_gui_scale;
   let dst_r = r * inv_gui_scale;
   let dst_b = b * inv_gui_scale;
   let dst_cw = ctrl_size.x - (l + r) * inv_gui_scale;
   let dst_ch = ctrl_size.y - (t + b) * inv_gui_scale;
   ```
   *(Because `l..b` are physical texture pixels, multiplying by `invGuiScale` renders the 9-slice border at 1:1 physical screen pixels regardless of GUI scale!)*
4. **UV Computation (`0x100cf2f0..0x100cf3e4`)**:
   - If `uv_size.x > 0.0 || uv_size.y > 0.0`: `uv_min = uv / tex_size`, `uv_max = (uv + uv_size) / tex_size`.
   - Else: `uv_min = (0.0, 0.0)`, `uv_max = (1.0, 1.0)`.
   - `uv_l = l / tex_w`, `uv_t = t / tex_h`, `uv_r = r / tex_w`, `uv_b = b / tex_h`.
   - `uv_in_min = (uv_min.x + uv_l, uv_min.y + uv_t)`, `uv_in_max = (uv_max.x - uv_r, uv_max.y - uv_b)`, `uv_c = uv_in_max - uv_in_min`.
5. **Sub-Quad Emission (`0x100cf36c..0x100cf7f0`)**:
   Emits up to 9 **separate `UIRenderContext::drawImage` (`vtable+64`, `0x8afd204`) calls** — meaning **every single sub-quad is independently pixel-snapped (`pos = truncf`, `size = ceilf`)**! Exact guards verified from disassembly:
   - TL: `dst_l > 0 && dst_t > 0`
   - TM: `dst_t > 0` *(does NOT check `dst_cw > 0`!)*
   - TR: `dst_t > 0 && dst_r > 0`
   - ML: `dst_l > 0` *(does NOT check `dst_ch > 0`!)*
   - Center: `dst_cw > 0 && dst_ch > 0`
   - MR: `dst_ch > 0 && dst_r > 0`
   - BL: `dst_l > 0 && dst_b > 0`
   - BM: `dst_b > 0 && dst_cw > 0`
   - BR: `dst_r > 0 && dst_b > 0`

### 3.6 `clip_direction`, `clip_ratio` & `clip_pixelperfect` (`0x70113c0`, `0x6f4b474`)
**`clip_direction` Enum (`sub_70113C0`, `0x70113c0`)**:
`0 = none` (default), `1 = "left"`, `2 = "right"`, `3 = "up"`, `4 = "down"`, `5 = "center"`.

**Exact Clipping Formulas (`sub_6F4B474`, `0x6f4b474`)**:
Given destination `(pos, size)` and pixel-space `(uv, uvSize)`:
1. Compute `(rx, ry)` (fraction to remove from X and Y):
   - If `clip_pixelperfect` (`flags & 1 != 0`):
     - `dir in {1, 2}` (`left`, `right`): `rx = floor(clip_ratio * uvSize.x) / uvSize.x`, `ry = 0.0`
     - `dir in {3, 4}` (`up`, `down`): `rx = 0.0`, `ry = floor(clip_ratio * uvSize.y) / uvSize.y`
     - `dir == 5` (`center`): `rx = floor(clip_ratio * uvSize.x) / uvSize.x`, `ry = floor(clip_ratio * uvSize.y) / uvSize.y`
   - Else (`clip_pixelperfect == false`):
     - `dir in {1, 2}`: `rx = clip_ratio`, `ry = 0.0`
     - `dir in {3, 4}`: `rx = 0.0`, `ry = clip_ratio`
     - `dir == 5`: `rx = clip_ratio`, `ry = clip_ratio`
2. Apply transform by `dir` (`0x6f4b590..0x6f4b650`):
   - **Case `1` (`left`) & Case `3` (`up`)** — shrinks from right/bottom edge toward left/top:
     ```rust
     size.x -= size.x * rx;        size.y -= size.y * ry;
     uv_size.x -= uv_size.x * rx;  uv_size.y -= uv_size.y * ry;
     ```
   - **Case `2` (`right`) & Case `4` (`down`)** — shrinks from left/top edge toward right/bottom:
     ```rust
     pos.x += size.x * rx;         pos.y += size.y * ry;
     uv.x  += uv_size.x * rx;      uv.y  += uv_size.y * ry;
     size.x -= size.x * rx;        size.y -= size.y * ry;
     uv_size.x -= uv_size.x * rx;  uv_size.y -= uv_size.y * ry;
     ```
   - **Case `5` (`center`)** — shrinks symmetrically on all 4 sides toward center:
     ```rust
     pos.x += (rx * 0.5) * size.x;     pos.y += (ry * 0.5) * size.y;
     uv.x  += (rx * 0.5) * uv_size.x;  uv.y  += (ry * 0.5) * uv_size.y;
     size.x -= size.x * rx;            size.y -= size.y * ry;
     uv_size.x -= uv_size.x * rx;      uv_size.y -= uv_size.y * ry;
     ```

### 3.7 `fill`, `keep_ratio`, `tiled` & `rotate_angle` / `rotate_pivot`
- **`fill` (`sub_6F4ACC0`, `0x6f4acc0`)** — aspect-fill (center-crops UV, keeps full `ctrlSize`):
  ```rust
  if (uv_size.x / uv_size.y) <= (ctrl_size.x / ctrl_size.y) {
      let new_h = (uv_size.x * ctrl_size.y) / ctrl_size.x;
      uv.y += (uv_size.y - new_h) * 0.5;
      uv_size.y = new_h;
  } else {
      let new_w = (uv_size.y * ctrl_size.x) / ctrl_size.y;
      uv.x += (uv_size.x - new_w) * 0.5;
      uv_size.x = new_w;
  }
  ```
- **`keep_ratio` (`sub_6F4AE00`, `0x6f4ae00`, and `sub_6F4A9AC`, `0x6f4a9ac`)** — aspect-fit (letterboxes dest rect, keeps full UV):
  ```rust
  let sx = ctrl_size.x / uv_size.x;
  let sy = ctrl_size.y / uv_size.y;
  if (sx - sy).abs() > f32::EPSILON { // 0.00000011920929f
      let s = sx.min(sy);
      let new_size = Vec2::new(uv_size.x * s, uv_size.y * s);
      pos += (ctrl_size - new_size) * 0.5;
      size = new_size;
  }
  ```
- **`tiled` Parser (`sub_6F6CA54`, `0x6f6ca54`) & Loop (`sub_6F4B7D8`, `0x6f4b7d8`)**:
  - JSON values: `true` / `"xy"` (`0x7978 = 31096`) / `"yx"` (`0x7879 = 30841`) -> `3`; `"x"` -> `1`; `"y"` -> `2`; `false` / other -> `0`.
  - Tile step:
    - `mode == 1` (`"x"`): `stepX = tiled_scale.x * uvSize.x`, `stepY = destSize.y`
    - `mode == 2` (`"y"`): `stepX = destSize.x`, `stepY = tiled_scale.y * uvSize.y`
    - `mode == 3` (`true`): `stepX = tiled_scale.x * uvSize.x`, `stepY = tiled_scale.y * uvSize.y`
  - Loops `x` from `pos.x` to `pos.x + destSize.x` by `|stepX|` and `y` from `pos.y` to `pos.y + destSize.y` by `|stepY|`:
    - `ratioX = ((endX - x) / stepX).clamp(0.0, 1.0)`, `ratioY = ((endY - y) / stepY).clamp(0.0, 1.0)`.
    - Emits tile at `(x, y)` with `tileSize = (ratioX * stepX, ratioY * stepY)` and `tileUvSize = (uvSize.x * ratioX, uvSize.y * ratioY)`.
- **`rotate_angle` & `rotate_pivot` (`sub_6F48224`, `0x6f48224`)**:
  - Local angle `theta_l = rotate_angle * (PI / 180.0)` (`0.017453292f`), local world pivot `P_l = ctrlGlobalPos + rotate_pivot * ctrlSize`.
  - Parent angle `theta_p = parent_angle * (PI / 180.0)`, parent world pivot `P_p`.
  - Each single rotation about pivot `(px, py)` by angle `theta` forms the 2D screen-space counter-clockwise (Y-down) affine matrix:
    ```text
    R(theta, px, py) = [  cos(t)   sin(t)   px - (px*cos(t) + py*sin(t)) ]
                       [ -sin(t)   cos(t)   py - (py*cos(t) - px*sin(t)) ]
                       [    0         0                  1               ]
    ```
    *(Verified at `0x6f48304..0x6f48418`: `m00 = cos`, `m10 = -sin`, `m01 = +sin`, `m11 = cos`, `tx = px - px*cos - py*sin`, `ty = py - py*cos + px*sin`! Because Y increases downward on screen, `+sin` in `x' = x*cos + y*sin` and `-sin` in `y' = -x*sin + y*cos` rotates **counter-clockwise on screen** for positive `rotate_angle`!)*
  - Composes `M = R_parent * R_local`, stored column-major in `SpriteComponent + 0x208..0x228` (`[m00, m10, 0, m01, m11, 0, tx, ty, 1]`).

### 3.8 ModSDK `SetImageAdaptionType` (`sub_98B6B60`, `0x98b6b60`)
Maps Python API `SetImageAdaptionType(adaptionType, adaptionData)` directly to `SpriteComponent` fields:

| `adaptionType` | `keep_ratio` | `fill` | `is_new_nine_slice` | Slice Data (`adaptionData = (left, right, top, bottom)`) |
|---|---|---|---|---|
| `"normal"` | `1` | `0` | `0` | Clears all slices and `nineslice_size = [0,0,0,0]` |
| `"filled"` | `0` | `1` | `0` | Clears all slices and `nineslice_size = [0,0,0,0]` |
| `"oldNineSlice"` | `0` | `0` | `1` | Sets `nine_slice_left=(int)d[0]`, `right=(int)d[1]`, `top=(int)d[2]`, `bottom=(int)d[3]` |
| `"originNineSlice"` | `0` | `0` | `0` | Sets `nineslice_size = [d[0], d[2], d[1], d[3]]` (`[left, top, right, bottom]`) |

---

## 4. Font Architecture: `BitmapFont`, `TrueTypeFont` & `NeteaseSpecificFont`

### 4.1 `Font` Base Virtual Interface
Verified from vtables `0x13ee08b0` (`BitmapFont`) and `0x13edb840` (`TrueTypeFont`):

| VTable Offset | Method | `BitmapFont` | `TrueTypeFont` |
|---|---|---|---|
| `+0x20` (`32`) | `getLineLength(str, showColor, fontSize, ...)` | `0x6ef6a88 -> 0x6ef6aa8` | `0x6ef6a88 -> 0x6ef6aa8` |
| `+0x60` (`96`) | `_drawText(ctx, str, color, ...)` | `0x6ef9c44` | `0x6ef9c44` |
| `+0x68` (`104`) | `getGlyphSheet(cp, outIdx, forceUnicode)` | `0x6ee5780` | `0x6e4e9b0` |
| `+0x70` (`112`) | `supportsChar(cp)` | `0x6ee3be0` | `0x6e4e004` |
| `+0x80` (`128`) | `getLineLength(ptr, len, showColor, scale)` | `0x6ef6aa8` | `0x6ef6aa8` |
| `+0x88` (`136`) | `getLineHeight()` | `0x6ee43a8`: `buildScale * 10.0f` | `0x6e4e6ec`: `(ascent - descent + lineGap) * normScale` |
| `+0x90` (`144`) | `buildScale()` / `getFontScale()` | `0x6ee4394`: `mScale > 0 ? mScale : 1.0f` | `0x6e4e6dc`: **`4.0f / 3.0f` (`1.3333334f`)** |
| `+0xA0` (`160`) | `getFontOffset()` | `0x6ef6ec8`: `(0.0, 0.0)` | `0x6ef6ec8`: `(0.0, 0.0)` |
| `+0xA8` (`168`) | `shouldSnapToPixel()` | `0x6ee43cc`: **`true` (`1`)** | `0x6e4e740`: **`false` (`0`)** |
| `+0xC8` (`200`) | `_getCharWidth(cp, forceUnicode)` | `0x6ee415c` | `0x6e4e04c` |
| `+0x110` (`272`) | `_scanGlyph(cp, sheet, forceUnicode)` | `0x6ee43dc` | `0x6e4e78c` |
| `+0x128` (`296`) | `buildChar(quads, cp, color, italic, forceUnicode, x, y)` | `0x6ee4ad8` | `0x6e4fb28` |
| `+0x138` (`312`) | `getMaterial(sheet, smooth)` | `0x6ee33cc` (`"ui_text"` / `"ui_text_smooth"`) | `0x6e4da04` |

### 4.2 `BitmapFont` (`0x6ee2e50..0x6ee58f0`)
- **ASCII Sheet `default8.png` Scanning (`sub_6EE3068`, `0x6ee3068`)**:
  - Divides RGBA texture `(W, H)` into a `16 x 16` grid: `cellW = W >> 4`, `cellH = H >> 4`, `scale = 8.0f / (cellW as f32)`.
  - For each glyph `i` in `0..256`:
    - **Space (`i == 32`)**: hardcoded **`4.0f`** (`0x40800000` at `a1 + 936`).
    - Scans pixel columns from right (`cellW - 1`) down to `0`, checking EVERY row `0..cellH-1` for **`alpha != 0`** (strict `*(u8*)(pixel + 3) != 0` — alpha threshold is `> 0`, NOT `>= 128`!).
    - Let `lastCol` = 1-based column count (i.e. `x + 1` of rightmost opaque pixel, or `0` if blank).
    - **Advance width** stored at `BitmapFont + 808 + 4 * i`:
      ```rust
      width[i] = scale * (last_col as f32) + 1.0; // blank glyph => 1.0f
      ```
- **Unicode Sheet `glyph_XX.png` Scanning (`sub_6EE43DC`, `0x6ee43dc`)**:
  - Sheet filename format (`0x6ee35a4`): `<prefix>` + uppercase 2-digit zero-padded hex page `(cp >> 8)` (e.g. `glyph_4E.png`).
  - Cell pixel dimensions: `cellW = ((W >> 4) as f32 * buildScale) as i32`, `cellH = ((H >> 4) as f32 * buildScale) as i32`.
  - Space (`cp == 32 || cp == 0`): width = **`4.0f`**, left-bearing offset = `0.0f`.
  - Scans **both** rightmost opaque column `right = max_x + 1` (`alpha != 0`) AND leftmost opaque column `left = min_x` (`alpha != 0`).
  - Scale `s = if (0xE0..=0xF8).contains(&(cp >> 8)) { 1.0 } else { 8.0 / (cellW as f32) }`.
  - **Advance width**: if glyph is completely blank, **`4.0f`**; else **`s * ((right - left) as f32) + 1.0f`** (`0x6ee4984..0x6ee4990`).
  - **Left-bearing shift** (stored in map at `BitmapFont + 1888`, applied during `buildChar`):
    - If `left == 1`: `0.0f`.
    - Else: **`s * (1.0f - left as f32)`** (`0x6ee49dc`, aligns every Unicode glyph's leftmost inked pixel to column `1`).
- **Quad Geometry & UV Bleed Margin (`BitmapFont::buildChar`, `0x6ee4ad8`)**:
  - Space (`cp == 32`): emits NO quad, returns width (`4.0f`).
  - Standard glyphs (NOT `U+E000..U+F8FF`):
    - Quad size: `8.0f x 8.0f` at `(x + leftOffset, y)`.
    - Cell `(col, row) = (cp & 0xF, (cp >> 4) & 0xF)`:
      ```rust
      // 0.1px bleed inset on all 4 edges of the 16x16 cell in 256px normalized coordinates:
      // 0.1 / 256.0 = 0.000390625f,  15.8 / 256.0 = 0.06171875f
      let u0 = (16 * col) as f32 / 256.0 + 0.000390625;
      let v0 = (16 * row) as f32 / 256.0 + 0.000390625;
      let u1 = u0 + 0.06171875;
      let v1 = v0 + 0.06171875;
      ```
  - Private Use Area Emoji (`0xE000 <= cp <= 0xF8FF`, `(cp - 57344) >> 8 <= 0x18`):
    - `u0 = (16 * col) as f32 / 256.0`, `v0 = (16 * row) as f32 / 256.0` (NO `0.1px` inset).
    - `u1 = u0 + 0.062460937` (`15.99 / 256.0`), `v1 = v0 + 0.062460937`.
    - Forces vertex color RGB to white `(1.0, 1.0, 1.0, color.a)`, quad size = `pageCellWidth` (`v41`), vertical centering:
      `y += ((quadSize - 4.0) - 4.0 * buildScale) * -0.5` (`0x6ee4e94`).
- **ASCII vs Unicode Sheet Routing (`0x6ee5780`, `0x6ef6b04`, `0x6ef7b58`)**:
  - A string triggers **Unicode mode (`forceUnicode = 1`)** if `font.mForceUnicode != 0` OR global `byte_14CF4C78 != 0` OR any codepoint `cp` in the string satisfies:
    `cp != 160 (NBSP) && cp >= 128 && !(0xE000..=0xF8FF).contains(&cp)` AND `cp` is NOT in the ASCII codepage remap table `qword_14CF4C60..qword_14CF4C68` (`0x6ef6b84`).
  - `lineHeight = buildScale * 10.0f` (`0x6ee43a8`, normally `10.0f`).
  - `shouldSnapToPixel() = true` (`0x6ee43cc`).

### 4.3 `TrueTypeFont` (`0x6e4baec..0x6e51600`)
- **Metadata Loading (`sub_6E4BAEC`, `0x6e4baec`)**:
  - Reads JSON fields `"font_file"`, `"version"` (default `1`), `"target_font_render_size"` (default `64`, stored as `u8` at `+792`), `"font_format"` (if `"ttc"`, reads `"collection_index"` default `-1` and `"first_sheet_is_shared"` default `false`).
  - Searches file extensions `[".ttf", ".otf", ".ttc"]` (`0x6e4c914..0x6e4c954`).
  - Initial atlas dimension at `+794` (`u16`): **`word_3173658 = 2048`** (`0x0800`).
- **8-Unit Normalization (`0x6e4beb8` at `0x6e4c048`)**:
  ```rust
  // Offset +796 (a1[199]): maps stb_truetype pixel coordinates into 8-unit font space
  norm_scale = 8.0_f32 / (target_font_render_size as f32);
  ```
- **`hhea` Vertical Metrics (`sub_6E4C688`, `0x6e4c804..0x6e4c88c`)**:
  Reads big-endian `i16` fields directly from the TrueType `hhea` table (`+4 = ascent`, `+6 = descent`, `+8 = lineGap`):
  ```rust
  let stb_scale = (target_font_render_size as f32) / ((hhea_ascent - hhea_descent) as f32); // +968
  let ascent    = stb_scale * (hhea_ascent as f32);   // +972 (a1[243])
  let descent   = stb_scale * (hhea_descent as f32);  // +976 (a1[244], typically negative)
  let line_gap  = stb_scale * (hhea_line_gap as f32); // +980 (a1[245])
  // TrueTypeFont::getLineHeight (0x6e4e6ec):
  let line_height = (ascent - descent + line_gap) * norm_scale;
  // Note: (ascent - descent) * norm_scale == 8.0f identically, so line_height == 8.0 + line_gap * norm_scale!
  ```
- **Build Scale & Pixel Snapping**:
  - **`buildScale()` (`0x6e4e6dc`)**: hardcoded **`1.3333334f` (`4.0f / 3.0f`)**!
  - **`shouldSnapToPixel()` (`0x6e4e740`)**: **`false` (`0`)**!
- **Atlas Packing & `4086` Quirk (`sub_6E512FC`, `0x6e512fc`)**:
  - Uses `stb_truetype` (`stbtt_PackFontRanges` at `0x6e4ab48`, `2x2` oversampling `v43 = 0x200000002`, `padding = 1`, single-channel 8-bit alpha texture format `61`).
  - Atlas size ladder (`dword_317365C` at `0x317365c`, verified raw bytes):
    ```rust
    pub const TTF_ATLAS_SIZES: [u32; 5] = [256, 512, 1024, 2048, 4086]; // NOTE: 4086 (0x0FF6), NOT 4096!
    ```
  - Starts at index matching `+794` (`2048 -> idx 3`) and retries upward up to `idx 4` (`4086`) if packing fails.
- **28-Byte `stbtt_packedchar` Layout & `buildChar` (`0x6e4e04c`, `0x6e4fb28`)**:
  ```rust
  #[repr(C)]
  pub struct StbttPackedChar {
      pub x0: u16, pub y0: u16, pub x1: u16, pub y1: u16, // +0..+8  atlas rect
      pub xoff: f32,  pub yoff: f32,                      // +8..+16 top-left bearing
      pub xadvance: f32,                                  // +16..+20
      pub xoff2: f32, pub yoff2: f32,                     // +20..+28 bottom-right bearing
  }
  ```
  - `_getCharWidth` (`0x6e4e04c` at `0x6e4e27c`): `norm_scale * packed.xadvance`.
  - `buildChar` (`0x6e4fb28` at `0x6e4fc70..0x6e4fccc`):
    ```rust
    let qx = x + packed.xoff * norm_scale;
    let qy = y + packed.yoff * norm_scale + ascent * norm_scale;
    let qw = (packed.xoff2 - packed.xoff) * norm_scale;
    let qh = (packed.yoff2 - packed.yoff) * norm_scale;
    let inv_atlas = 1.0 / (atlas_dim as f32);
    let (u0, v0, u1, v1) = (
        packed.x0 as f32 * inv_atlas, packed.y0 as f32 * inv_atlas,
        packed.x1 as f32 * inv_atlas, packed.y1 as f32 * inv_atlas,
    );
    let advance = norm_scale * packed.xadvance;
    ```

### 4.4 `NeteaseSpecificFont` & Regional Default Font Override (`0x6f811b8`)
Verified in `_populateTextComponent` (`0x6f81704..0x6f82630`, `populate_text_p2.c` & `04_font_clean.txt` Step 272):
1. Parses `"font_type"` and `"backup_font_type"` strings and resolves both via `FontRepository` (`sub_6F6CFFC`).
2. **Primary / Backup Assignment**:
   - Both valid: `primary = font_type`, `backup = backup_font_type`.
   - Only `font_type` valid: `primary = font_type`, `backup = "UnicodeFont"`.
   - Only `backup_font_type` valid: `primary = backup_font_type`, `backup = "UnicodeFont"`.
   - Neither valid: `primary = "UnicodeFont"`, `backup = defaultFont`.
3. **NetEase Regional Default Override (`0x6f821a8..0x6f82630`)**:
   If `"font_type"` was **omitted/null** in JSON AND the NetEase regional font feature gate (`v118->vtable+472()`) is active:
   - Reads the configured NetEase default font name from `DataUtils::MiscData + 944` (`qword_14CEBB30`).
   - If `*(u8*)(v118 + 1432) != 0` (force-default flag), overrides that name to `"default"`.
   - Dispatches on the name:
     - `"rune"` -> `rune` font handle (`a1 + 216`)
     - `"default"` -> `default` bitmap font handle (`a1 + 136`)
     - `"unicode"` -> `unicode` font handle (`a1 + 272`)
     - `"smooth"` -> `smooth` TTF font handle (`a1 + 352`, NetEase Chinese/CJK default)
     - Any other value -> `"UnicodeFont"` lookup on `a1 + 112`.
4. **`font_scale_factor`**: Read via `sub_701262C(json, "font_scale_factor", 1.0f)` and stored at **both** `TextComponent + 316` (current runtime scale, mutated by `auto_scale` binary search) and `TextComponent + 400` (initial/base `font_scale_factor`).

---

## 5. `Font` Formatting (`§` Codes), Shadow, Bold/Italic & Measurement

### 5.1 Complete 28-Entry `§` Color Code Table
**Validation (`sub_E616C84`, `0xe616c84`)**:
Valid color suffixes are `'0'..='9'` plus `'a'..='v'` EXCEPT `{'k', 'l', 'o', 'r'}` (excluded via `(0x6Cu >> (c - 'k')) & 1 == 0`).

**Lookup & Override Mechanism**:
- `sub_E616200` -> `sub_E6162AC` maps the 28 UTF-8 SSO keys (`"\xC2\xA70"` .. `"\xC2\xA7v"` at `0x3b386f0`, stride `24` bytes) to the 28-element `Color[28]` array at **`xmmword_14E7F150`** (`448 = 0x1C0` bytes).
- Compiled-in static defaults are written at `0xe63c014..0xe63c178`.
- On UI startup, `sub_700485C` reads 28 `$*_color_format` / `$material_*_color` arrays from `ui/_global_variables.json` via `sub_7006554` (always setting `a = 1.0f`) and bulk-copies them into `xmmword_14E7F150` via `sub_E6179E0` (`memcpy(..., 0x1C0)`).
- **Important**: In NetEase `3.11.0.499929` `data/resource_packs/vanilla/ui/_global_variables.json`, **3 colors differ visibly from the compiled-in defaults** (`§7`, `§g`, `§v`)!

| Idx | Code | Global Variable (`0x700485c`) | Compiled-in RGBA (`0xe63c014`) | Compiled Hex | `_global_variables.json` RGB (NetEase 3.11) | Runtime Hex |
|---|---|---|---|---|---|---|
| 0 | `§0` | `$0_color_format` | `(0.0, 0.0, 0.0, 1.0)` | `#000000` | `[0.0, 0.0, 0.0]` | `#000000` |
| 1 | `§1` | `$1_color_format` | `(0.0, 0.0, 0.6666667, 1.0)` | `#0000AA` | `[0.0, 0.0, 0.667]` | `#0000AA` |
| 2 | `§2` | `$2_color_format` | `(0.0, 0.6666667, 0.0, 1.0)` | `#00AA00` | `[0.0, 0.667, 0.0]` | `#00AA00` |
| 3 | `§3` | `$3_color_format` | `(0.0, 0.6666667, 0.6666667, 1.0)` | `#00AAAA` | `[0.0, 0.667, 0.667]` | `#00AAAA` |
| 4 | `§4` | `$4_color_format` | `(0.6666667, 0.0, 0.0, 1.0)` | `#AA0000` | `[0.667, 0.0, 0.0]` | `#AA0000` |
| 5 | `§5` | `$5_color_format` | `(0.6666667, 0.0, 0.6666667, 1.0)` | `#AA00AA` | `[0.667, 0.0, 0.667]` | `#AA00AA` |
| 6 | `§6` | `$6_color_format` | `(1.0, 0.6666667, 0.0, 1.0)` | `#FFAA00` | `[1.0, 0.667, 0.0]` | `#FFAA00` |
| 7 | `§7` | `$7_color_format` | `(0.6666667, 0.6666667, 0.6666667, 1.0)` | `#AAAAAA` | **`[0.776, 0.776, 0.776]`** | **`#C6C6C6`** |
| 8 | `§8` | `$8_color_format` | `(0.3333333, 0.3333333, 0.3333333, 1.0)` | `#555555` | `[0.333, 0.333, 0.333]` | `#555555` |
| 9 | `§9` | `$9_color_format` | `(0.3333333, 0.3333333, 1.0, 1.0)` | `#5555FF` | `[0.333, 0.333, 1.0]` | `#5555FF` |
| 10 | `§a` | `$a_color_format` | `(0.3333333, 1.0, 0.3333333, 1.0)` | `#55FF55` | `[0.333, 1.0, 0.333]` | `#55FF55` |
| 11 | `§b` | `$b_color_format` | `(0.3333333, 1.0, 1.0, 1.0)` | `#55FFFF` | `[0.333, 1.0, 1.0]` | `#55FFFF` |
| 12 | `§c` | `$c_color_format` | `(1.0, 0.3333333, 0.3333333, 1.0)` | `#FF5555` | `[1.0, 0.333, 0.333]` | `#FF5555` |
| 13 | `§d` | `$d_color_format` | `(1.0, 0.3333333, 1.0, 1.0)` | `#FF55FF` | `[1.0, 0.333, 1.0]` | `#FF55FF` |
| 14 | `§e` | `$e_color_format` | `(1.0, 1.0, 0.3333333, 1.0)` | `#FFFF55` | `[1.0, 1.0, 0.333]` | `#FFFF55` |
| 15 | `§f` | `$f_color_format` | `(1.0, 1.0, 1.0, 1.0)` | `#FFFFFF` | `[1.0, 1.0, 1.0]` | `#FFFFFF` |
| 16 | `§g` | `$coin_color` | `(0.8705883, 0.8392158, 0.0196078, 1.0)` | `#DED605` | **`[0.94, 0.81, 0.09]`** | **`#F0CF17`** |
| 17 | `§h` | `$material_quartz_color` | `(0.8901961, 0.8313726, 0.8196079, 1.0)` | `#E3D4D1` | `[0.89, 0.831, 0.82]` | `#E3D4D1` |
| 18 | `§i` | `$material_iron_color` | `(0.8078432, 0.7921569, 0.7921569, 1.0)` | `#CECACA` | `[0.808, 0.792, 0.792]` | `#CECACA` |
| 19 | `§j` | `$material_netherite_color` | `(0.2666667, 0.2274510, 0.2313726, 1.0)` | `#443A3B` | `[0.267, 0.227, 0.231]` | `#443A3B` |
| 20 | `§m` | `$material_redstone_color` | `(0.5921569, 0.0862745, 0.0274510, 1.0)` | `#971607` | `[0.592, 0.086, 0.027]` | `#971607` |
| 21 | `§n` | `$material_copper_color` | `(0.7058824, 0.4078432, 0.3019608, 1.0)` | `#B4684D` | `[0.706, 0.408, 0.302]` | `#B4684D` |
| 22 | `§p` | `$material_gold_color` | `(0.8705883, 0.6941177, 0.1764706, 1.0)` | `#DEB12D` | `[0.871, 0.694, 0.176]` | `#DEB12D` |
| 23 | `§q` | `$material_emerald_color` | `(0.0666667, 0.6274510, 0.2117647, 1.0)` | `#11A036` | `[0.067, 0.627, 0.212]` | `#11A036` |
| 24 | `§s` | `$material_diamond_color` | `(0.1725490, 0.7294118, 0.6588235, 1.0)` | `#2CBAA8` | `[0.173, 0.729, 0.659]` | `#2CBAA8` |
| 25 | `§t` | `$material_lapis_color` | `(0.1294118, 0.2862745, 0.4823530, 1.0)` | `#21497B` | `[0.129, 0.286, 0.482]` | `#21497B` |
| 26 | `§u` | `$material_amethyst_color` | `(0.6039216, 0.3607843, 0.7764707, 1.0)` | `#9A5CC6` | `[0.604, 0.361, 0.776]` | `#9A5CC6` |
| 27 | `§v` | `$material_resin_color` | `(0.9254903, 0.4470589, 0.0784314, 1.0)` | `#EC7214` | **`[0.92, 0.447, 0.078]`** | **`#EB7214`** |

*(Color codes replace only RGB and **preserve `baseColor.a`** at `0x6ef7dd4`! Unlike Java Edition, color codes in Bedrock do **NOT** clear bold/italic/obfuscated — only `§r` does! Note also that `§m` and `§n` are intercepted as Material Color Codes by `sub_E616C84` BEFORE reaching the style switch in `0x6ef7da8` / `0x6ef86fc`.)*

### 5.2 Style Codes & Glyph Tessellation (`sub_6EF79F0`, `0x6ef79f0`)
- **`§l` (Bold, `Font + 701`) — Advance vs Draw Quirk**:
  - In **`Font::getLineLength` (`0x6ef6aa8`, `0x6ef6cd8`, `0x6ef6e10`)**: ALWAYS adds **`+1.0f`** per visible character (when `scaledCharW > 0.0f`), regardless of ASCII vs Unicode!
  - In **`Font::_drawText` (`0x6ef79f0`, `0x6ef8480..0x6ef8638`)**:
    ```rust
    let bold_shift = if is_unicode_glyph { 0.5_f32 } else { 1.0_f32 }; // is_unicode = (cp > 255) || forceUnicode
    // Draws glyph a second time at (x + bold_shift, y), and advances cursor by +(char_width + bold_shift)!
    ```
- **`§o` (Italic, `Font + 700`)**:
  - Stored as `i32` (`0` or `1`) at `GlyphQuad + 32`.
  - During quad vertex emission (`0x6ef8c5c..0x6ef8ce0`), shears top vertices right by **`+1.0f`** and bottom vertices left by **`-1.0f`** (total horizontal shear `2.0f` in font units):
    ```text
    BL = (x - italic,     y + h)
    BR = (x + w - italic, y + h)
    TR = (x + w + italic, y    )
    TL = (x + italic,     y    )
    ```
- **`§k` (Obfuscated, `Font + 704`)**:
  - In Unicode mode (`forceUnicode != 0`): draws `'.'` (`U+002E`) while preserving the original character's advance width (`0x6ef83dc..0x6ef847c`).
  - In ASCII mode (`forceUnicode == 0`): if original advance width `<= 9.0f`, picks a random ASCII glyph from `qword_14CF4C60..qword_14CF4C68` with identical advance width (`0x6ef8534..0x6ef85e8`).
- **`§r` (Reset, `0x6ef8428`, `0x6ef8784`)**:
  - Resets RGB+A color to `resetColor` (or `baseColor` if `resetColor == (0,0,0,0)`), clears `italic`, `bold`, `strike`, `underline` (`+700..+703 = 0`) and `obfuscated` (`+704 = 0`).
- **Show-Color-Symbol Mode (`showColorSymbol == true`, `0x6ef7de4`)**:
  - Draws `§` and the code character itself at `50%` alpha (`baseColor.a * 0.5f`), while still applying the formatting effect to subsequent text.
- **NBSP (`U+00A0`) & NUL (`U+0000`)**: Mapped to `' '` (`0x20`) at `0x6ef7e04`.
- **Newline (`'\n'`)**: Resets `x = 0.0f` and advances `y += lineHeight + linePadding` (`0x6ef8190`; initial `y = linePadding * 0.5f` at `0x6ef7c40`).

### 5.3 Shadow Color & Offset (`0x6ef5038`, `0x6ef9c44`)
1. **Shadow Offset (`sub_6EF5038`, `0x6ef50d4..0x6ef5218`)**:
   - Base shadow offset vector in `TextComponent` (`+344`) and `UIRenderContext::drawText` (`0x8afbc98`): **`(0.65f, 0.65f)`** (`0x3F266666`).
   - Multiplier `m` (`0x6ef50d4..0x6ef51a0`):
     - If string is pure ASCII (and `byte_14CF4C78 == 0`): **`m = 1.0f`** -> effective offset **`(0.65f, 0.65f)`** in font-space units (or `1.0f * shadowOffset` when caller passes `(1.0, 1.0)`).
     - If string contains any non-ASCII Unicode char (or `byte_14CF4C78 != 0`): **`m = 0.7692308f`** (`1.0 / 1.3 = 0.5 / 0.65`!) -> effective offset **`(0.5f, 0.5f)`** in font-space units!
2. **Shadow Color (`sub_6EF9C44`, `0x6ef9e18..0x6ef9e58`)**:
   - Draws the shadow pass FIRST at `(x + shadowOffset.x * m, y + shadowOffset.y * m)` with shader uniform tint **`xmmword_2BD4D10 = (0.25f, 0.25f, 0.25f, 1.0f)`**!
   - Therefore, every glyph (including `§`-colored runs!) renders its shadow as **`(r * 0.25f, g * 0.25f, b * 0.25f, a * 1.0f)`**!
   - Foreground pass draws second at `(x, y)` with uniform tint `(1.0f, 1.0f, 1.0f, 1.0f)`.

### 5.4 Thai Combining Marks (`U+0E31..U+0E4E`)
Verified at `0x6ef6c4c`, `0x6ef6d48` (`getLineLength`) and `0x6ef81e8` (`_drawText`):
```rust
#[inline]
pub fn is_thai_combining_mark(cp: u32) -> bool {
    let d = cp.wrapping_sub(0x0E31);
    d <= 0x1D && ((1u32 << d) & 0x3FC0_03F9) != 0
}
// Matches exact 16 codepoints:
// U+0E31, U+0E34..=U+0E3A (7), U+0E47..=U+0E4E (8)
```
- In `getLineLength`: skipped completely (**`0` width**).
- In `_drawText`: subtracts `_getCharWidth(cp)` from cursor `x` **before** drawing, so the combining mark overlays the preceding base glyph without advancing `x`.

### 5.5 `Font::getLineLength` (`0x6ef6aa8`)
1. Determines `forceUnicode` by scanning the string (Section 4.2).
2. Runs bidirectional/shaping preprocessing (`vtable+344`).
3. Accumulates float width `curW` across codepoints, tracking `maxW = max(maxW, curW)` on `'\n'` (`0x6ef6c8c`, `0x6ef6d9c`):
   - Skips Thai combining marks.
   - If `!showColorSymbol`: consumes `§` + next char (`0` width), sets `bold = true` on `'l'`, `bold = false` on `'r'`.
   - If `showColorSymbol`: measures `§` and the code char as visible characters, while STILL toggling `bold` on `'l'`/`'r'`.
   - Adds `charW = _getCharWidth(cp, forceUnicode) * charScale`; if `charW > 0.0f && bold`, adds **`+1.0f`**!
4. Final return value (`0x6ef6e38..0x6ef6e44`, ARM64 `FCVTPS` = **`ceilf` to `i32`**!):
   ```rust
   max((max_w * scale).ceil() as i32, (cur_w * scale).ceil() as i32)
   ```

---

## 6. `TextComponent`, Alignment, Word-Wrapping & Ellipsis Truncation

### 6.1 `TextComponent` Struct Layout (`736` Bytes)
Verified from ctor `sub_6F4BFEC` (`0x6f4bfec`), `_populateTextComponent` (`0x6f811b8`), `render` (`0x6f4c9f0`), `calculateUpdatedTextSize` (`0x6f4d550`):

| Offset | Type | Default (`0x6f4bfec`) | Field / JSON Property |
|---|---|---|---|
| `+0x08` | `UIControl*` | owner | Owning `UIControl` |
| `+0x14` | `Vec2` | `(0.0, 0.0)` | Measured text size `(measuredW, measuredH)` |
| `+0x20` | `FontHandle` (80B) | default | Active font handle (primary or switched to backup) |
| `+0x70` | `FontHandle` (80B) | default | Primary `font_type` handle |
| `+0xC0` | `FontHandle` (80B) | default | `backup_font_type` handle |
| `+0x110` | `f32` | `0.0` | Horizontal scroll offset (used in TextEdit `0x6f4d1e4`) |
| `+0x114` | `Color` (`f32[4]`) | `(1, 1, 1, 1)` | `color` (RGBA, default via `0x2bd1110` + `FMOV 1.0`) |
| `+0x124` | `f32` | `1.0` | `locked_alpha` |
| `+0x128` | `Color` (`f32[4]`) | `(1, 1, 1, 1)` | `locked_color` |
| `+0x138` | `u32` | `1` (`"normal"`) | `font_size` enum (`0x7013a80`) |
| `+0x13C` | `f32` | `1.0` | Runtime `font_scale_factor` (mutated by `auto_scale`) |
| `+0x140` | `f32` | `0.0` | `line_padding` |
| `+0x144` | `u32` | `0` (`"left"`) | `text_alignment` (`0="left", 1="right", 2="center"`, `0x7011f30`) |
| `+0x148` | `Color` (`f32[4]`) | `(0, 0, 0, 1)` | Shadow color (`0x3f81868`) |
| `+0x158` | `Vec2` | `(0.65, 0.65)` | Shadow offset (`0x3F266666`) |
| `+0x190` | `f32` | `1.0` | Initial/base `font_scale_factor` |
| `+0x1A0` | `u64` | `0` | Measurement cache hash `(textHash ^ size ^ minSize ^ maxSize ^ showColor)` |
| `+0x1B0` | `std::string` | `""` | Unwrapped input copy (`+432`) |
| `+0x1C8` | `std::string` | `""` | Wrapped/truncated output text (`+456`) |
| `+0x1F8` | `std::string` | `""` | Resolved/localized source text (`+504`) |
| `+0x258` | `Vec<i32>` | empty | Caret offset map across inserted `\n`s (`+600`) |
| `+0x278` | `Vec<std::string>` | empty | `notify_on_ellipses` property bag names (`+632`) |
| `+0x2CC` | `bool` | `false` | `hideText` / suppress render (`+716`) |
| `+0x2CD` | `bool` | `false` | `auto_expand` (`+717`) |
| `+0x2CE` | `bool` | `false` | `auto_scale` (`+718`) |
| `+0x2D1` | `u16` | `0x0244` | Flags: bit 0=`shadow`, bit 1=`showColorSymbol`/editMode, bit 2=`localize`, bit 3=`showCaret`, bit 4=`hide_hyphen`, bit 5=`enable_profanity_filter`, bit 6=`profanityToggle`, bit 7=`hasBackupFont`, bit 8=`notify_ellipses_sibling`, bit 9=`textDirty` |

**`font_size` Multiplier Table (`flt_2BD45F0` at `0x2bd45f0`, parser `0x7013a80`)**:
```rust
pub const FONT_SIZE_MULTIPLIERS: [f32; 4] = [
    0.5, // 0 = "small"
    1.0, // 1 = "normal" (default)
    2.0, // 2 = "large"
    4.0, // 3 = "extra_large"
];
// Effective scale passed in TextMeasureData:
let effective_font_size = font_scale_factor * FONT_SIZE_MULTIPLIERS[font_size_enum];
```

### 6.2 `TextComponent::render` (`0x6f4c9f0`) & `UIRenderContext::flushText` (`0x8afbf5c`)
1. **Enabled / Locked Color & Alpha (`0x6f4ca94..0x6f4cad8`)**:
   - Checks `UIControl + 0x38` (flags): if **`(flags & 0xC0) == 0xC0`** (both `enabled` and `inheritedEnabled` are set):
     - Uses `color` (`+276`) and `alpha = batchAlpha`.
   - Else (disabled / locked):
     - Uses **`locked_color`** (`+296`) and **`alpha = batchAlpha * locked_alpha`** (`+292`).
2. **Matrix Setup & `+1.0f` Top Offset (`UIRenderContext::flushText`, `0x8afbf5c` at `0x8afc078..0x8afc224`)**:
   - Skips item if `alpha <= 0.0f`.
   - Translates modelview by `font->getFontOffset() * effectiveFontSize`.
   - Scales modelview by **`totalScale = font->buildScale() * effectiveFontSize`**:
     - `BitmapFont`: `totalScale = 1.0 * font_scale_factor * font_size_mult`.
     - `TrueTypeFont`: `totalScale = (4.0 / 3.0) * font_scale_factor * font_size_mult`.
   - Computes draw origin in font-local coordinates:
     ```rust
     let mut draw_x = rect.min_x / total_scale;
     let mut draw_y = (rect.min_y + 1.0) / total_scale; // CRITICAL +1.0f GUI-unit top inset! (0x8afc140)
     if font.should_snap_to_pixel() {
         draw_x = gui_data.round_to_nearest_pixel(draw_x); // truncf
         draw_y = gui_data.round_to_nearest_pixel(draw_y); // truncf
     }
     ```
3. **Horizontal & Vertical Alignment (`0x8afc398`, `0x8afce0c`, `0x8afd00c`)**:
   - **Box Horizontal Offset (`sub_8AFCE0C`)**:
     - `left (0)` -> `0.0f`
     - `right (1)` -> `roundToNearestPixel((rect.max_x - rect.min_x) / total_scale)`
     - `center (2)` -> `roundToNearestPixel((rect.max_x - rect.min_x) / (2.0 * total_scale))`
   - If `text_alignment == 0` (`left`): renders the entire string in one call at `(draw_x, draw_y)`.
   - If `text_alignment in {1, 2}` (`right`, `center`):
     - Splits string on `'\n'` (`sub_8AFC948`).
     - If `lines.len() >= 2` and the full string contains non-ASCII, forces `mForceUnicode = 1` across all lines (`0x8afc440..0x8afc470`).
     - For each line `k`:
       ```rust
       let line_w = font.get_line_length(&lines[k], false, effective_font_size) as f32;
       let line_off = match text_alignment {
           1 => gui_data.round_to_nearest_pixel(line_w / total_scale),
           2 => gui_data.round_to_nearest_pixel(line_w / (2.0 * total_scale)),
           _ => 0.0,
       };
       let line_x = (box_offset - line_off) + draw_x;
       let line_y = ((line_padding + font.get_line_height()) * (k as f32)) + draw_y;
       // Note: Font::_drawText also starts at internal cursor y = line_padding * 0.5f!
       ```
   - **Vertical Alignment**: `TextComponent` / `UIRenderContext` has **no** separate vertical-alignment enum; vertical centering/bottom alignment is performed solely by `LayoutComponent` anchors (`anchor_from`/`anchor_to`), combined with `flushText`'s `+1.0f` top offset and `_drawText`'s `line_padding * 0.5f` vertical start offset.

### 6.3 `TextComponent::calculateUpdatedTextSize` (`0x6f4d550`) & `getMaxSize` (`0x6f4ecc8`)
1. **Cache Check (`0x6f4d7ec..0x6f4d8c4`)**:
   Computes a 64-bit hash of `(text, ctrlSize, minSize, maxSize, showColorSymbol)`; skips re-layout if unchanged and not dirty (`sub_6F4E4FC`).
2. **Available Measure Bounds (`sub_6F4ECC8`, `0x6f4ecc8`)**:
   Starts with `avail = ctrl.size`:
   - If **both** width and height are `default` (`LayoutComponent` type 2 & 3 unset/default): `avail = (32767.0f, 32767.0f)` (`1191181824 = 0x46FFFE00`).
   - If only width is `default` and `avail.y > FLT_EPSILON`: `avail.x = 32767.0f`.
   - If only height is `default` and `avail.x > FLT_EPSILON`: `avail.y = 32767.0f`.
   - If `LayoutComponent` has `max_size`: clamps `avail.x = min(avail.x, max_size.x)` (if `max_size.x > FLT_EPSILON`), same for Y.
   - If `LayoutComponent` has `min_size`: clamps `avail.x = max(avail.x, min_size.x)` (if `min_size.x > FLT_EPSILON`), same for Y.
   - If `avail.x < FLT_EPSILON && avail.y < FLT_EPSILON`: returns without measuring!
3. **Backup Font Switching (`0x6f4d96c..0x6f4dacc`)**:
   Resets active font to primary `font_type`. If `backup_font_type` is valid, tests `Font::supportsString(primary, text)` (`sub_6EF6ED4`, checks every non-`§` codepoint via `vtable+112`): if primary lacks any glyph AND `backup_font_type` supports the full string, switches active font to `backup_font_type`!
4. **Initial Measurement**: Calls `MinecraftUIMeasureStrategy::measureText(font, text, avail.x as i32, avail.y as i32, textMeasureData, caretData)` (`0x8af8cbc`).
5. **`auto_scale` Binary Search (`TextComponent + 718`, `0x6f4dc3c..0x6f4e0ec`)**:
   - Searches `lo = 0.0f`, `hi = 10.0f`:
     ```rust
     while (hi - lo) > 0.01_f64 as f32 { // exact double comparison `(double)(hi - lo) <= 0.01`
         let mid = lo + (hi - lo) * 0.5;
         let m = measure_text(font, text, ctrl.w as i32, ctrl.h as i32, mid * font_size_mult);
         let overflows = m.text.is_empty()
             || m.using_ellipses
             || (ctrl.w - m.width) <= f32::EPSILON
             || (ctrl.h - m.height) <= f32::EPSILON;
         if overflows { hi = mid; } else { lo = mid; }
     }
     font_scale_factor = lo.max(0.0); // written back to +316, followed by final measure at lo!
     ```
6. **Output Size Selection (`0x6f4dfac..0x6f4e3c4`)**:
   - If `auto_scale`: `(outW, outH) = (m.width, m.height)`.
   - Else if `auto_expand` (`+717`): keeps `ctrl.w`, sets `outH = m.height`.
   - Else: updates `outW` / `outH` according to whether X/Y size is content-driven (`default` / `100%c`).
   - Clamps `(outW, outH)` up to `min_size` if `LayoutComponent` has `min_size` (`0x6f4e154..0x6f4e15c`).
   - If `outH != prevMeasuredH`, sets `"newline_refresh" = true` in control's PropertyBag (`0x6f4e168..0x6f4e18c`).
   - If `m.using_ellipses`, sets `"#using_ellipses" = true` in PropertyBag and notifies `notify_on_ellipses` / sibling controls (`0x6f4e260..0x6f4e28c`).

### 6.4 Word-Wrapping & Ellipsis Truncation (`MinecraftUIMeasureStrategy::measureText`, `0x8af8cbc`)
This is the live JSON-UI wrapping and ellipsis engine called by `TextComponent::calculateUpdatedTextSize`:

1. **Line Height Metrics (`0x8af8da4..0x8af8e44`)**:
   - `glyphBoxH = font.buildScale() * 4.0f + 4.0f` (`sub_6EE515C`, `8.0f` for BitmapFont, `9.333333f` for TrueTypeFont).
   - `firstLineMinH = (linePadding + glyphBoxH) * effectiveFontSize` (`v17`).
   - `lineStep = (linePadding + font.getLineHeight()) * (effectiveFontSize * font.buildScale())` (`v23`).
   - `lineCheckH = min(firstLineMinH, lineStep)` (`v24`), initial `curY = max(0.0f, firstLineMinH - lineStep)` (`v25`).
   - **Too-small box early out (`0x8af8e84`)**: Measures `" "` width `spaceW`. If **`spaceW > maxW || firstLineMinH > maxH`**, immediately returns `text = ""`, `size = (maxW, maxH)`, **`usingEllipses = true`**!
2. **Word Tokenization (`sub_8AFA9D0`, `0x8afa9d0`)**:
   - Scans raw UTF-8 bytes for the next `' '` (`0x20`) or `'\n'` (`0x0A`) delimiter:
     - If `text[pos]` is `' '` or `'\n'`, returns that single byte as a 1-byte token.
     - Otherwise returns the maximal contiguous span up to (not including) the next `' '` or `'\n'`.
   - **CJK vs ASCII Behavior**: Because CJK text has no ASCII spaces between ideographs, an entire CJK sentence arrives as a single "word" token whose measured width exceeds `maxW`, which automatically routes it into the character-by-character splitter (`sub_8AFAE9C`) below!
3. **Line Fitting & Wrapping Loop (`0x8af9014..0x8af987c`)**:
   While `curY + lineCheckH <= maxH` and tokens remain:
   - Candidate `cand = curLine + token`.
   - **Fits (`measureWidth(cand) <= maxW`)**: `curLine = cand`.
   - **Overflows, and single `token` itself exceeds `maxW` (`measureWidth(token) > maxW`)**:
     Loops calling **`sub_8AFAE9C`** (`0x8afae9c`) to split `token` by UTF-8 codepoint boundary:
     - **Hyphen decision (`0x8afaf04`, `0x8afb360`)**:
       `useHyphen = !hide_hyphen && I18n::getCurrentLanguage()->shouldUseHyphens()` (`sub_B96A13C()->vtable+216()` — returns **`false` for CJK languages**, `true` for Latin/Western languages!).
     - Reserves `hyphenW = useHyphen ? measureWidth("-") : 0`.
     - Finds the longest prefix of `token` (in UTF-8 codepoints via `sub_EAE360C`) such that `measureWidth(curLine + prefix) + hyphenW <= maxW`.
     - If split occurred (`remaining` non-empty) and `useHyphen`, appends `"-"` (`0x339aba9`) to `curLine`.
     - Strips a single trailing `' '` from `curLine` if present (`0x8af92b4`), appends `'\n'`, pushes `curLine` to `lines`, increments `curY += lineStep`.
     - If `remaining == " "`, consumes it (`remaining = ""`).
     - Breaks out of the word-split loop if `curY + lineStep > maxH` (which triggers vertical overflow & ellipsis below!).
   - **Overflows, but `token` alone fits on a fresh line**:
     - Strips trailing `' '` from `curLine` if present (`0x8af9514`), appends `'\n'`, pushes `curLine`, sets `curY += lineStep`.
     - If `token == " "`, drops the leading space on the new line (and also skips an immediately following `'\n'` if present, `0x8af9720`)!
     - Starts next `curLine = token`.
   - **Explicit `'\n'` (`0x8af97ec`)**: If `curLine` ends with `'\n'`, pushes `curLine`, increments `curY += lineStep`, clears `curLine`.
4. **Vertical Overflow & Ellipsis `"..."` Truncation (`0x8af8ec0..0x8af9a80` -> `sub_8AFAB44`, `0x8afab44`)**:
   Triggered whenever `curY + lineCheckH > maxH` while unconsumed tokens remain:
   - Sets **`usingEllipses = true`** (`v111 = 1`).
   - If `lines` is empty: returns empty string, `usingEllipses = true`.
   - Pops the last emitted line from `lines` into `lastLine`.
   - **Unless `caretData.shouldTrackCaret` (`*(u8*)(a6 + 4) != 0`, i.e., active TextEdit box!)**, calls **`sub_8AFAB44`** (`0x8afab44`):
     ```rust
     let ellipsis_w = font.get_line_length("...", show_color, font_size);
     if ellipsis_w > max_w {
         last_line.clear(); // box cannot even fit "..."
     } else {
         last_line.pop();          // strips the trailing '\n'
         last_line.push_str("..."); // ASCII "..." (0x339abc1)
         while font.get_line_length(&last_line, show_color, font_size) > max_w {
             // Removes trailing "...", removes 1 UTF-8 codepoint (sub_EAE3610 / sub_EAE360C), re-appends "..."
             let len = last_line.len();
             last_line.truncate(len - 3);
             pop_last_utf8_codepoint(&mut last_line);
             last_line.push_str("...");
         }
     }
     ```
   - Appends `'\n'` back to `lastLine` and pushes it back into `lines`.
5. **Final Output (`0x8af98b8..0x8af9bf4`)**:
   - Concatenates all `lines` into `out.text`.
   - `out.width = max(measureWidth(line) for line in lines)` (`v112`).
   - `out.height = max(curY, lineStep)` (`0x8af9b88`).

*(Note: The legacy non-UI `Font::_formatText` at `0x6ef5adc` — called by `Font::getWordWrapHeight` `0x6ef7498` and `Font::drawWordWrap` `0x6ef57d4` for signs/chat/HUD — uses a separate, simpler space/`\n` splitter with `sub_6EF6738` + `sub_6EF7034` that unconditionally appends `'-'` unless the split character is `' '` or `'-'` and has no `"..."` ellipsis support. JSON UI `TextComponent` exclusively uses `MinecraftUIMeasureStrategy::measureText` at `0x8af8cbc`.)*
