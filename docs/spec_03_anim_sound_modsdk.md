# Spec 03 — Animation, Easing Curves, Sound & NetEase ModSDK `gui` Glue Layer

> **Target Binary**: Minecraft Bedrock NetEase 3.11 ARM64 (`libminecraftpe.so.i64`, `imagebase = 0x0`)  
> **Scope**: Implementation-ready white-box specification for `pyreact-headless-mcui` (Rust core + Python 2.7 bridge) covering `UIAnimationController`, `AnimationComponent` & all 9 `UIAnimation` subclasses, all 32 easing curves, NetEase custom property animations, `SoundComponent`, and the NetEase ModSDK `gui` C++ glue layer.  
> **Verification Rule**: Every struct offset, constant, enum value, formula, and quirk below cites the exact ARM64 function address verified via Hex-Rays decompilation or disassembly.

---

## 1. `UIAnimationController` & Fixed-Timestep Execution Loop

### 1.1 Ownership & Memory Layout (`size = 112 bytes`)

`ScreenView` owns a heap-allocated `UIAnimationController*` at **`ScreenView + 424`** (`0x74a4fe4`, `0x98ea6e4`).

| Offset | Type | Field | Verified Ref |
|---|---|---|---|
| `+0..+23` | `std::vector<AnimEntry>` | Fixed-timestep animation callbacks (stride **64B**) | `0x73f69a0`, `0x73f6c20` |
| `+24..+47` | `std::vector<AnimEntry>` | Variable-dt animation callbacks (stride **64B**; e.g. `ScrollViewComponent` `sub_6F3EFA0`) | `0x6f3faa4`, `0x73f7038` |
| `+48..+87` | `std::unordered_map<std::string, std::function<void()>>` | NetEase clip-end callbacks keyed by `control_path + "_" + anim_name` | `0x73f7120`, `0x73f72fc`, `0x73f74e4`, `0x73f7688` |
| `+88..+111` | `std::vector<PendingCallback>` | Deferred clip-end callbacks queued during animation ticks (stride **40B**) | `0x73f77d4`, `0x73f7b34` |

- **`AnimEntry` (64 bytes)** (`0x6f3faa4`, `0x73f6c20`):
  - `+0..+15`: `std::weak_ptr<UIControl>` (target control)
  - `+16..+63`: `std::function<uint16_t(AnimationTickData&)>` (for `+0` vector) or `std::function<void(float)>` (for `+24` vector)
- **`PendingCallback` (40 bytes)** (`0x73f77d4`, `0x73f7b34`):
  - `+0..+15`: `std::weak_ptr<UIControl>`
  - `+16..+39`: `std::string anim_name`
- **Registration (`sub_6F3FAA4`, `0x6f3faa4`)**:
  - Parameter `a5 == 0` inserts into fixed-timestep vector (`+0`); `a5 == 1` inserts into variable-dt vector (`+24`).

### 1.2 Fixed-Timestep Loop & Sub-Step Clamping (`ScreenView::update`, `0x74a4f6c`)

`ScreenView` stores animation clock state at:
- `ScreenView + 1096` (`i64`): `mPrevTimeNs`
- `ScreenView + 1104` (`i64`): `mCurrTimeNs`
- `ScreenView + 1112` (`i64`): `mAccumNs`
- `ScreenView + 1120` (`f32`): `mFixedStepSec` = **`1.0f / 60.0f`** = IEEE-754 **`0x3C888889`** (`0.0166666675f`, initialized in `0x749d7f8`).

Per frame in `ScreenView::update` (`0x74a4fe4..0x74a50e8`):

```rust
// Verified at 0x74a4fe4..0x74a50e8
let step_sec: f32 = f32::from_bits(0x3C888889); // 1/60s = 0.0166666675f
let step_ns: i64 = (step_sec as f64 * 1e9) as i64; // 16_666_667 ns
let max_frame_ns: i64 = step_ns + (step_ns << 2);  // 5 * step_ns (0x74a500c)

let raw_delta_ns: i64 = curr_ns - prev_ns;
// CSEL clamps frame delta strictly below 5 * step_ns (max 5 sub-steps!)
let clamped_delta_ns: i64 = raw_delta_ns.min(max_frame_ns);
accum_ns += clamped_delta_ns;

let mut ran_full_step = false;
while accum_ns >= step_ns {
    accum_ns -= step_ns;
    ran_full_step = true;
    let tick_data = AnimationTickData {
        dt: step_sec,
        dt_sq: step_sec * step_sec,
        remainder_ratio: 0.0,
        remainder_s: 0.0,
        is_first_tick_sync: 0,
        prev_ns,
    };
    tick_fixed_animations(anim_ctrl, &tick_data, &mut pending_events); // 0x73f6c20
}

// Partial/interpolated tick ONLY if no full step executed this frame (0x74a5060..0x74a5098)
if !ran_full_step {
    let rem_s: f32 = (accum_ns as f32) * f32::from_bits(0x3089705F); // 1e-9f
    let tick_data = AnimationTickData {
        dt: step_sec,
        dt_sq: step_sec * step_sec,
        remainder_ratio: rem_s / step_sec,
        remainder_s: rem_s,
        is_first_tick_sync: 0,
        prev_ns,
    };
    tick_fixed_animations(anim_ctrl, &tick_data, &mut pending_events); // 0x73f6c20
}

// Variable-dt vector (+24) always runs once with clamped frame dt (0x74a50a8..0x74a50d4)
let frame_dt: f32 = (clamped_delta_ns as f32) * f32::from_bits(0x3089705F);
tick_variable_animations(anim_ctrl, frame_dt); // 0x73f7038
```

> **Critical Partial-Tick Quirk (`0x6f5fc50..0x6f5fca8`)**: In `AnimationComponent::tick` (`loc_6F5FC14`), when `tick_data.remainder_ratio != 0.0`, `dt` is zeroed to `0.0f` before ticking individual `UIAnimation` objects! Thus `UIAnimation` timers **only advance on full `1/60s` sub-steps**, never on fractional frames.

### 1.3 `AnimationTickData` Layout (`32 bytes`)

Verified at `0x74a4fe8..0x74a50c4` and `0x74a2260` (screen init / synchronous refresh):

| Offset | Type | Field | Notes |
|---|---|---|---|
| `+0` | `f32` | `dt` | `1/60.0f` (`0x3C888889`) |
| `+4` | `f32` | `dt_sq` | `dt * dt` |
| `+8` | `f32` | `remainder_ratio` | `0.0` on full step; `remainder_s / dt` on partial tick |
| `+12` | `f32` | `remainder_s` | `0.0` on full step; `accum_ns * 1e-9f` on partial tick |
| `+16` | `u8` | `is_first_tick_sync` | `0` in regular `ScreenView::update` (`0x74a4f6c`); **`1`** in synchronous init/refresh `sub_74A2260` (`0x74a2260`) |
| `+24` | `i64` | `prev_ns` | Timestamp used for first-tick catchup (`prev_ns - mCreationTimeNs`) |

### 1.4 Return Status Codes & Callback Flushing

In `UIAnimationController::tickFixed` (`0x73f6c20`, `0x73f6cfc..0x73f6de4`):
- Locks `entry.weak_control`. If expired, removes entry (`sub_6F97DA0`).
- Calls `status = entry.callback(tick_data)`:
  - **`0` (`Running`)**: Keeps entry in vector, advances index.
  - **`1` (`Finished`)**: Drains `AnimationComponent`'s pending `ScreenEvent` queue (`sub_6F5DBF8`) into `pending_events`, then removes entry via `sub_6F97DA0`.
  - **`2` (`FinishedAndDirty`)**: Sets `tree_dirty = true` (caller invokes `VisualTree::vtable+72` at `0x74a50e8` to rebuild layout/tree), drains `AnimationComponent` events (`sub_6F5DBF8`), and removes entry.
  - **Any other value**: Logs `"Unknown animationStatus: ..."` and removes entry.

**Deferred NetEase Callback Flush (`0x73f7b34`, invoked at end of `ScreenView::tick` `0x74a3a84`)**:
1. Moves `controller + 88` (`PendingCallback` vector) into a local temporary so callbacks re-entrantly modifying animations are safe.
2. For each `(weak_ctrl, anim_name)`:
   - Locks `weak_ctrl`; if alive, computes lookup key `control_path + "_" + anim_name` (`0x73f72fc`) and looks up `controller + 48` (`unordered_map`).
   - If found, invokes stored `std::function<void()>` with **0 arguments** (Python bridge `0x99088e4` calls `PyTuple_New(0)` + `PyObject_Call(fn, (), NULL)`).

---

## 2. `AnimationComponent` & All 9 `UIAnimation` Subclasses

### 2.1 `AnimationComponent` Layout (`size = 120 bytes`, vtable `0x13EE5A18`, mask `qword_14CF5160`)

Verified from `0x6f6c4d0`, `0x6f6d564`, `0x6f5dbf8`, `0x6f5dd00`, `0x6f5fc14`:

| Offset | Type | Field | Notes |
|---|---|---|---|
| `+0` | `void*` | `vtable` | `0x13EE5A18` |
| `+8` | `UIControl*` | `mOwner` | Owning control |
| `+16..+39` | `std::vector<shared_ptr<UIAnimation>>` | `mActiveAnimations` | Currently active (ticked each step) |
| `+40..+63` | `std::vector<shared_ptr<UIAnimation>>` | `mAllAnimations` | All root/registered animations (for reset/NetEase lookup) |
| `+64..+87` | `std::vector<ScreenEvent>` | `mPendingEvents` | 96B `ScreenEvent` entries drained by `sub_6F5DBF8` (`0x6f5dbf8`) |
| `+88` | `u8` | `mRegisteredWithController` | `1` once registered on `UIAnimationController+0` |
| `+96` | `i64` | `mCreationTimeNs` | Creation timestamp for first-tick catchup |
| `+104` | `u8` | `mIsFirstTick` | Initialized to `1`, cleared to `0` at `0x6f5fcac` |
| `+105` | `u8` | `mInitialized` | Set after initial bind/sync |
| `+108` | `i32` | `mResetEventHash` | Component-level reset event hash (`-1` = none) |
| `+112` | `UIAnimationController*` | `mController` | Cached controller pointer for callback queueing (`0x73f77d4`) |

### 2.2 `AnimationComponent::tick` (`0x6f5fc14`) & Chaining (`0x6f603b0`)

1. **First-Tick Catchup (`0x6f5fc50..0x6f5fcac`)**:
   - If `tick_data.is_first_tick_sync != 0 && mIsFirstTick != 0 && mInitialized == 0`: computes catchup `dt = (tick_data.prev_ns - mCreationTimeNs) * 1e-9f` (`0x6f5fc80..0x6f5fc90`).
   - Otherwise, if `tick_data.remainder_ratio != 0.0`, `dt = 0.0f`; else `dt = tick_data.dt`.
   - Sets `mIsFirstTick = 0` (`0x6f5fcac`).
2. **Active List Pass (`0x6f5fcd0..0x6f5fdf4`)**:
   - Iterates `mActiveAnimations` (`+16..+24`). Skips any animation whose `play_state (+24) != 0` (`1 = paused/waiting play_event`, `2 = waiting rendered`).
   - Calls `sub_6F603B0(comp, anim, dt, &spawn_list)`:
     - Calls `still_running = anim->vtable+32(owner, dt)`.
     - If `still_running == true`: returns **`0`** (keep active).
     - If `still_running == false` (completed):
       1. **`destroy_at_end` (`anim + 96`) non-empty** (`0x6f603e0..0x6f60490`): calls `sub_6F6089C` to walk ancestors/self matching `destroy_at_end` control name and destroy it. If `end_event (+28) != -1`, pushes `ScreenEvent` type **`20`** (`AnimationEvent`) into `mPendingEvents`. Calls `sub_73F77D4(mController, owner, anim_name)` to queue NetEase clip callback. Returns **`3`** (which aborts `AnimationComponent::tick` immediately and returns controller status **`2` = `FinishedAndDirty`** at `0x6f5fd18 -> 0x6f6023c`!).
       2. **`next_anim` (`anim + 128`) non-null** (`0x6f604f0..0x6f605d0`): resets `next_anim->elapsed (+12) = 0.0f` (`0x6f60514`), pushes `(next_anim, max(anim.duration, 0.01f), anim.elapsed)` onto `spawn_list`, queues NetEase clip callback via `sub_73F77D4`, and returns **`1`**.
       3. **Terminal completion (no `next_anim`)**: if `end_event (+28) != -1`, pushes `ScreenEvent` type **`20`** (`AnimationEvent`) into `mPendingEvents`, queues NetEase clip callback via `sub_73F77D4`, and returns **`2`**.
   - On return `1` or `2`, `0x6f5fd14..0x6f5fdc4` erases `anim` from `mActiveAnimations` (`+16..+24`) **WITHOUT resetting `anim->elapsed (+12)`** (see §4.3!).
3. **Chained Overflow `dt` Loop (`0x6f5fe10..0x6f601bc`)**:
   - While `spawn_list` is non-empty:
     - Appends each `next_anim` to `mActiveAnimations`.
     - If `next_anim->play_state (+24) == 0` AND `old_elapsed >= old_dur` (`0x6f60080..0x6f60090`):
       - Computes **`overflow_dt = old_elapsed - old_dur`** (`FSUB S0, S0, S1` at `0x6f60090`).
       - Immediately ticks `next_anim` via `sub_6F603B0(comp, next_anim, overflow_dt, &next_spawn_list)` in the **same sub-step**! (Multi-hop chains with small durations can traverse multiple links in one `1/60s` step.)
4. **Return Value (`0x6f6023c..0x6f60250`)**:
   - Returns `2` if `destroy_at_end` triggered, `0` if any animation remains active/paused, or `1` if `mActiveAnimations` is now empty.

### 2.3 Base `UIAnimation` Struct (`0x6f5a5a0`, vtable `0x13EE5758`)

| Offset | Type | Field | JSON Key & Default | Verified Ref |
|---|---|---|---|---|
| `+0` | `void*` | `vtable` | Per-subclass vtable (`0x13EE5758..0x13EE59C0`) | `0x13ee5758` |
| `+8` | `u8` | `anim_type` | `0..8` (`0x7010ff0`) | `0x6f5a5a0` |
| `+12` | `f32` | `elapsed` | `0.0f` | `0x6f5a5a0` |
| `+16` | `EasingFn` | `easing_fn` | `"easing"` (default `linear` `0x13a156f0` via `0x13a16538`) | `0x6f5a5a0` |
| `+24` | `i32` | `play_state` | `0` = playing; `1` = waiting `play_event` / paused; `2` = waiting rendered (`wait_until_rendered_to_play && !has_rendered`) | `0x6f5a5a0`, `0x6f5b4ac` |
| `+28` | `i32` | `end_event` | `"end_event"` StringHash (`-1` if omitted) | `0x6f5a5a0` |
| `+32` | `i32` | `play_event` | `"play_event"` StringHash (`-1` if omitted -> starts playing unless `wait_until_rendered_to_play`) | `0x6f5a5a0` |
| `+36` | `i32` | `reset_event` | `"reset_event"` StringHash (`-1` if omitted) | `0x6f5a5a0` |
| `+40` | `f32` | `duration` | `"duration"` (default **`1.0f`**; clamped to **`fmaxf(duration, 0.01f)`** on every tick `0x6f5b184`) | `0x6f5a5a0`, `0x6f5b184` |
| `+48..+71` | `std::string` | `anim_name` | Animation definition name (used as callback key suffix) | `0x6f5a5a0` |
| `+72..+95` | `std::string` | `next` | `"next"` (e.g. `"@ns.next_anim"`) | `0x6f5a5a0` |
| `+96..+119` | `std::string` | `destroy_at_end` | `"destroy_at_end"` (control name to destroy on completion) | `0x6f5a5a0` |
| `+120` | `u8` | `resettable` | `"resettable"` (default **`true` = `1`**) | `0x6f5a5a0` |
| `+121` | `u8` | `wait_until_rendered_to_play` | `"wait_until_rendered_to_play"` (default `false = 0`) | `0x6f5a5a0` |
| `+122` | `u8` | `has_rendered` | Runtime flag set to `1` on first render notification | `0x6f5a5a0` |
| `+128..+143` | `shared_ptr<UIAnimation>` | `next_anim` | Resolved pointer to chained `UIAnimation` | `0x6f5f644` |
| `+144..+167` | `std::string` | `property_name` | NetEase property slot name (defaults to type string `"alpha"`, `"offset"`, etc.) | `0x6f5a5a0` |

**Standard `t` Progression Formula** (used by `alpha`, `clip`, `color`, `offset`, `size`, `uv`, `wait` — e.g. `0x6f5b180..0x6f5b1ac`):
```rust
self.elapsed += dt;
let dur = self.duration.max(0.01f32);
let t = (self.elapsed / dur).clamp(0.0f32, 1.0f32);
// apply easing(from, to, t)
let still_running = t < 1.0f32;
```

**Standard Reset State Formula** (`0x6f5b4ac`, `0x6f5b6e0`, `0x6f5ba60`, `0x6f5c298`, `0x6f5c6d0`, `0x6f5d2b8`, `0x6f5d658`):
```rust
self.play_state = if self.play_event != -1 {
    1
} else if self.wait_until_rendered_to_play {
    if self.has_rendered { 0 } else { 2 }
} else {
    0
};
self.elapsed = 0.0;
```

### 2.4 All 9 `UIAnimation` Subclasses (`anim_type 0..8`, `0x7010ff0` & `0x6f5f644`)

| Type | Name | Vtable | Ctor / Tick / Reset | Subclass Fields (offset from `UIAnimation*`) & Exact Semantics |
|---|---|---|---|---|
| `0` | `"alpha"` | `0x13EE57B0` | `0x6f9ad44` / `0x6f5b420` / `0x6f5b4a4` | `+168 f32 from (1.0)`, `+172 f32 to (1.0)`, `+176 f32 start_scale` (`owner->mAlpha` at `+120` if `"scale_from_starting_alpha"` true, else `1.0f`).<br>**Tick**: `owner->mAlpha (+120) = start_scale * easing(from, to, t)`.<br>**Reset quirk (`0x6f5b4e4..0x6f5b4f0`)**: writes `owner->mAlpha = from` (**ignores `start_scale`!**). |
| `1` | `"clip"` | `0x13EE5808` | `0x6f9ae38` / `0x6f5b580` / `0x6f5b6d8` | `+168 f32 from (1.0)`, `+172 f32 to (1.0)`.<br>**Tick**: requires `SpriteComponent` (`qword_14CF4FC8`); returns `false` immediately if absent. Writes `sprite->mClipRatio (+468) = easing(from, to, t)`.<br>**Reset**: writes `sprite->mClipRatio = from`. |
| `2` | `"color"` | `0x13EE5860` | `0x6f9af1c` / `0x6f5b87c` / `0x6f5ba48` | `+168..+183 Color4 from`, `+184..+199 Color4 to`.<br>**Tick**: requires `SpriteComponent` (does **NOT** animate `TextComponent`!). Eases R, G, B, A independently and writes `sprite + 412..424` (`v8[103..106]`).<br>**Reset**: writes `from` (16B) to `sprite + 412`. |
| `3` | `"flip_book"` | `0x13EE58B8` | `0x6f5bb8c` / `0x6f5bef4` / `0x6f5c290` | `+168 f32 frame_timer (0)`, `+172 f32 curr_frame ("initial_frame", def 0)`, `+176 f32 fps (0.0)`, `+180 i32 frame_count (1)`, `+184 f32 frame_step (1.0, unused in UV math)`, `+188 u8 reversed (0)`, `+189 u8 reversible (0)`, `+190 u8 orientation (0=horiz, 1=vert via 0x7013d68)`, `+191 u8 looping (1)`, `+192 u8 more_row (0, NetEase)`, `+193 u8 flipbook_end_event_enabled (0, NetEase)`, `+194 u8 loop_flag ("loop", def 1, NetEase)`.<br>**Tick (`0x6f5bef4`)**:<br>1. Requires `SpriteComponent` (returns `false` if absent).<br>2. If `curr_frame + 1.0 >= frame_count && !looping`: if `resettable`, sets `play_state = 1` and returns **`true`** (stays paused in active list!); else returns **`false`**.<br>3. `interval = 1.0f / fmaxf(fps, 0.1f)`. `frame_timer += dt`. Single `if` (NOT `while`, max 1 frame/substep!): if `frame_timer >= interval`, `frame_timer -= interval; curr_frame += 1.0f`.<br>4. Wrap when `curr_frame >= frame_count`: `curr_frame = 0.0f`; if `reversible`, `reversed ^= 1`; if `(loop_flag & 1) == 0`, calls `sub_6F6444C(owner, (owner->flags >> 2) & 2)` (hides control!); if `flipbook_end_event_enabled != 0`, fires NetEase event `536899595` (`0x2000700B`).<br>5. UV math (requires loaded texture size `(tex_w, tex_h)` and `frame_count >= 1`): `idx = reversed ? (frame_count - 1.0 - curr_frame) : curr_frame`; `step = (orientation != 0 ? tex_h : tex_w) / frame_count`; `off = idx * step`. If `more_row != 0`: `(u, v) = (0.0, off * tex_h / tex_w)`. Else if `orientation != 0`: `(0.0, off)`. Else: `(off, 0.0)`. Writes `sprite->mUV (+396, +400)`. Returns `true`.<br>**Reset (`0x6f5c290`)**: zeros `frame_timer (+168)`, `curr_frame (+172)` (ignores `initial_frame`!), and `sprite->mUV = (0, 0)`. |
| `4` | `"aseprite_flip_book"` | `0x13EE5910` | `0x6f5c390` / `0x6f5c54c` / `0x6f5c6c8` | `+168 f32 timer (0.0)`.<br>**Tick (`0x6f5c54c`)**: requires `SpriteComponent`; queries aseprite metadata on `sprite+80` (`sub_702246C`); `timer += dt`; looks up frame UV at `(u32)(i32)(timer * 1000.0f)` ms (`sub_7021E44`); writes `sprite->mUV (+396, +400)`. Always returns **`true`** (infinite loop while `SpriteComponent` exists).<br>**Reset quirk (`0x6f5c6c8`)**: resets `play_state`, `elapsed (+12) = 0`, and `sprite->mUV = (0, 0)`, **but does NOT zero `timer (+168)`!** |
| `5` | `"offset"` | `0x13EE5968` | `0x6f5c7c4(..., 0)` / `0x6f5d030` / `0x6f5d288` | Shared class with `"size"`! `+168 i32 mode (0=offset, 1=size)`, `+176 LayoutRule current`, `+232 LayoutRule from`, `+288 LayoutRule to`.<br>**Ctor (`0x6f5c7c4`)**: merges/harmonizes X and Y `LayoutRuleTerm` (12B each) vectors between `from` and `to` (`sub_6F5CC5C`, `sub_6F5CDB0`) so both have matching term types & lengths (inserting `0.0` terms where absent).<br>**Tick (`0x6f5d030`)**: eases every 12B term's float coefficient (`+4`) between `from` and `to` into `current`. Writes `LayoutComponent` (`qword_14CF50D0`) via `sub_6FC3BF4` (offset) and marks layout vars `256` (`0x0100` = X/Y) dirty (`sub_6FC3C64`, `sub_6FC3D7C`). Returns `false` if no `LayoutComponent`.<br>**Reset (`0x6f5d288`)**: copies `from` into `current` and pushes to `LayoutComponent`. |
| `6` | `"size"` | `0x13EE5968` | `0x6f5c7c4(..., 1)` / `0x6f5d030` / `0x6f5d288` | Identical to `"offset"` with `mode (+168) = 1`, writing `LayoutComponent` size via `sub_6FCCC68` and marking layout vars `770` (`0x0302` = W/H) dirty (`0x6f5d1f0..0x6f5d220`). |
| `7` | `"uv"` | `0x13EE59C0` | `0x6f9afe4` / `0x6f5d4d0` / `0x6f5d650` | `+168 Vec2 from`, `+176 Vec2 to`.<br>**Tick (`0x6f5d4d0`)**: requires `SpriteComponent`; eases `u` and `v` independently, writes `sprite->mUV (+396, +400)`.<br>**Reset (`0x6f5d650`)**: writes `from` to `sprite->mUV (+396, +400)`. |
| `8` | `"wait"` | `0x13EE5758` | `0x6f5a5a0` / `0x6f5b16c` / `0x6f5b284` | Base class directly. In `sub_6F5B1B0` (`0x6f5b1b0`), reads `owner`'s `PropertyBag["wait_duration_scaler"]` (default `1.0f`) and multiplies `duration (+40)` in place. `tick` (`0x6f5b16c`) only advances `elapsed` and returns `t < 1.0f`. |

---

## 3. All 32 Easing Curves (`0..31`)

### 3.1 Name Parser, Dispatch & Sine LUT

- **Parser (`sub_13A16538`, `0x13a16538`)**: Lowercases input ASCII string via SIMD helper `sub_139898E4`, matches against all 32 names below, and falls back to **`0` (`linear`)** on unknown strings.
- **Dispatch (`sub_13A156C8`, `0x13a156c8`)**: Returns `sub_13A156F0` (`linear`) if `idx == 0` or `idx > 31`; otherwise indexes 31-entry function pointer table **`0x14701528[idx - 1]`**.
- **Signature**: `fn(a1: f32, a2: f32, t: f32) -> f32` where `a1 = from`, `a2 = to`, `t ∈ [0.0, 1.0]`. Let `d = a2 - a1`.
- **65536-Entry Sine LUT (`flt_14FC5134`)**: Used by `spring`, `sine*3`, and `elastic*3`:
  ```rust
  // Scale = 0x4622F983 = 10430.3779296875f = 65536.0 / (2.0 * PI)
  fn sin_lut(rad: f32) -> f32 {
      let idx = ((rad * f32::from_bits(0x4622F983)) as i32 as u16) as usize;
      SIN_LUT_65536[idx] // sin(idx * 2*PI / 65536)
  }
  fn cos_lut(rad: f32) -> f32 {
      let idx = (((rad * f32::from_bits(0x4622F983)) + 16384.0f32) as i32 as u16) as usize;
      SIN_LUT_65536[idx]
  }
  ```

### 3.2 Complete 32-Curve Formula Table

| Idx | Name | Address | Exact Verified Formula (`d = a2 - a1`) |
|---:|---|---|---|
| `0` | `linear` | `0x13a156f0` | `a1 + d * t` |
| `1` | `spring` | `0x13a156fc` | **Bedrock custom**: `u = t.clamp(0.0, 1.0)`; `angle = (u * 3.1415927f) * (2.5f * u*u*u + 0.2f)`; `a1 + ((1.0 - u) * 1.2f + 1.0f) * d * (u + sin_lut(angle) * (1.0 - u).powf(2.2f))` |
| `2` | `in_quad` | `0x13a1580c` | `a1 + d * t * t` |
| `3` | `out_quad` | `0x13a1581c` | `a1 + (a1 - a2) * t * (t - 2.0)` |
| `4` | `in_out_quad` | `0x13a15834` | `u = 2*t`; if `u < 1.0`: `a1 + 0.5*d * u*u`; else: `a1 - 0.5*d * ((u - 1.0)*(u - 3.0) - 1.0)` |
| `5` | `in_cubic` | `0x13a15880` | `a1 + d * t*t*t` |
| `6` | `out_cubic` | `0x13a15894` | `u = t - 1.0`; `a1 + d * (u*u*u + 1.0)` |
| `7` | `in_out_cubic` | `0x13a158b4` | `u = 2*t`; if `u < 1.0`: `a1 + 0.5*d * u*u*u`; else: `w = u - 2.0; a1 + 0.5*d * (w*w*w + 2.0)` |
| `8` | `in_quart` | `0x13a158fc` | `a1 + d * t^4` |
| `9` | `out_quart` | `0x13a15910` | `u = t - 1.0`; `a1 + (a1 - a2) * (u^4 - 1.0)` |
| `10` | `in_out_quart` | `0x13a1592c` | `u = 2*t`; if `u < 1.0`: `a1 + 0.5*d * u^4`; else: `w = u - 2.0; a1 - 0.5*d * (w^4 - 2.0)` |
| `11` | `in_quint` | `0x13a15978` | `a1 + d * t^5` |
| `12` | `out_quint` | `0x13a15990` | `u = t - 1.0`; `a1 + d * (u^5 + 1.0)` |
| `13` | `in_out_quint` | `0x13a159b4` | `u = 2*t`; if `u < 1.0`: `a1 + 0.5*d * u^5`; else: `w = u - 2.0; a1 + 0.5*d * (w^5 + 2.0)` |
| `14` | `in_sine` | `0x13a15a04` | `a2 + (a1 - a2) * cos_lut(t * 1.5707964f)` |
| `15` | `out_sine` | `0x13a15aa8` | `a1 + d * sin_lut(t * 1.5707964f)` |
| `16` | `in_out_sine` | `0x13a15b44` | `a1 + (a1 - a2) * 0.5f * (cos_lut(t * 3.1415927f) - 1.0f)` |
| `17` | `in_expo` | `0x13a15bf8` | `a1 + d * exp2f(10.0f * (t - 1.0f))` *(Note: NO `t==0` guard; `exp2f(-10) = 1/1024`)* |
| `18` | `out_expo` | `0x13a15c2c` | `a1 + d * (1.0f - exp2f(-10.0f * t))` *(Note: NO `t==1` guard; `1 - 1/1024 = 0.9990234375`)* |
| `19` | `in_out_expo` | `0x13a15c64` | If `2*t < 1.0`: `a1 + 0.5*d * exp2f(20.0*t - 10.0)`; else: `a1 + 0.5*d * (2.0 - exp2f(-20.0*t + 10.0))` *(No endpoint guards)* |
| `20` | `in_circ` | `0x13a15cd0` | `a1 + (a1 - a2) * (sqrtf(1.0f - t*t) - 1.0f)` |
| `21` | `out_circ` | `0x13a15cf0` | `u = t - 1.0f`; `a1 + d * sqrtf(1.0f - u*u)` |
| `22` | `in_out_circ` | `0x13a15d10` | `u = 2*t`; if `u < 1.0`: `a1 - 0.5*d * (sqrtf(1.0 - u*u) - 1.0)`; else: `w = u - 2.0; a1 + 0.5*d * (sqrtf(1.0 - w*w) + 1.0)` |
| `23` | `in_bounce` | `0x13a15d64` | `a2 + (a1 - a2) * bounce_out_unit(1.0 - t)` (exact float offsets: `0.45454544 - t`, `0.18181819 - t`, `0.04545456 - t`) |
| `24` | `out_bounce` | `0x13a15e38` | `a1 + d * bounce_out_unit(t)` where `bounce_out_unit(x)`:<br>• `x < 0.36363637` (`4/11`): `7.5625 * x^2`<br>• `x < 0.72727275` (`8/11`): `7.5625 * (x - 0.54545456)^2 + 0.75`<br>• `x < 0.90909094` (`10/11`): `7.5625 * (x - 0.8181818)^2 + 0.9375`<br>• else: `7.5625 * (x - 0.95454544)^2 + 0.984375` |
| `25` | `in_out_bounce` | `0x13a15f0c` | If `t < 0.5`: `a1 + 0.5*d * (1.0 - bounce_out_unit(1.0 - 2*t))`; else: `a1 + 0.5*d * (1.0 + bounce_out_unit(2*t - 1.0))` |
| `26` | `in_back` | `0x13a160d8` | `a1 + d * t*t * (2.70158f * t - 1.70158f)` (`s = 1.70158`) |
| `27` | `out_back` | `0x13a16108` | `u = t - 1.0`; `a1 + d * (u*u * (2.70158f * u + 1.70158f) + 1.0f)` |
| `28` | `in_out_back` | `0x13a16144` | `u = 2*t`; if `u < 1.0`: `a1 + 0.5*d * u*u * (7.189819f * t - 2.5949094f)`; else: `w = u - 2.0; a1 + 0.5*d * (w*w * (3.5949094f * w + 2.5949094f) + 2.0f)` (`s2 = 2.5949094 = 1.70158 * 1.525`) |
| `29` | `in_elastic` | `0x13a161c4` | If `t == 0.0`: `a1`; if `t == 1.0`: `a2`; else: `angle = t * 0x41A78D36 (20.9439507 = 2π/0.3) + 0xC1B41E34 (-22.5147476 = -2.15π/0.3)`; `a1 + (a1 - a2) * exp2f(10.0*t - 10.0) * sin_lut(angle)` |
| `30` | `out_elastic` | `0x13a162c0` | If `t == 0.0`: `a1`; if `t == 1.0`: `a2`; else: `angle = t * 0x41A78D36 (20.9439507) + 0xBFC90FDC (-1.5707965 = -π/2)`; `a2 + d * exp2f(-10.0*t) * sin_lut(angle)` |
| `31` | `in_out_elastic` | `0x13a163a8` | If `t == 0.0`: `a1`; if `2*t == 2.0`: `a2`; `angle = t * 0x42278D36 (41.8879013 = 4π/0.3) + 0xC1B41E34 (-22.5147476)`.<br>• If `2*t < 1.0`: `a1 - 0.5*d * exp2f(20.0*t - 10.0) * sin_lut(angle)` (`FMSUB` at `0x13a1647c`)<br>• Else: `a2 + 0.5*d * exp2f(-20.0*t + 10.0) * sin_lut(angle)` (`FMADD` at `0x13a164f4`) |

---

## 4. NetEase Custom Property Animations

### 4.1 Python-to-C++ API Table (`gui_methods.txt` indices 199, 267, 349–358)

| `gui` Method | Wrapper | Impl | `PyArg_ParseTuple` | Return & Exact Behavior |
|---|---|---|---|---|
| `register_property_animation` | `0x98faf0c` | `0x98e7328` | `(json_str: s, overwrite: i)` | Parses JSON; requires `"namespace"` string. If `overwrite == 0`, checks every top-level key against `IUIDefRepository`; on collision returns error string **`"register_property_animation: \"%s\" has exited"`** (exact typo in binary!). On success returns **`True`** (otherwise error string). |
| `unregister_property_animation` | `0x98faf94` | `0x98e7b68` | `(namespace: s, anim_name: s)` | Removes from `IUIDefRepository`. Returns **`True`** on success, error string if not found. |
| `add_property_anim_to_control` | `0x98fb014` | `0x98e8210` | `(screen: s, path: s, prop_name: s, ns: s, anim_name: s, auto_play: i)` | Fails (returns error string) if `prop_name` already exists on control or `ns.anim_name` missing in `IUIDefRepository`. Instantiates `"@ns.anim_name"` via `sub_6F6CC44` (`0x6f6cc44`), attaches to `AnimationComponent` (`0x6f5de18` / `0x6f5e564`), registers control with `ScreenView`'s `UIAnimationController`, and calls `play` (`0x6f5e658`) if `auto_play != 0` else `pause` (`0x6f5e994`). Returns **`True`** on success. |
| `remove_property_anim_for_control` | `0x98fb0b8` | `0x98e6b74` -> `0x6f5ee54` | `(screen: s, path: s, prop_name: s)` | Supports `"all"` wildcard (`0x98e6eb4..0x98e6ee0`, iterating `sub_6F5F2B4`). Removes matching animation(s) from both `mActiveAnimations (+16)` and `mAllAnimations (+40)`. |
| `play_property_animation` | `0x98fab94` | `0x98e6b74` -> `0x6f5e658` | `(screen: s, path: s, prop_name: s)` | Supports `"all"` wildcard. Sets `anim->play_state (+24) = 0`, pushes `anim` back into `mActiveAnimations (+16)` if absent, registers component on `UIAnimationController`. **Does NOT reset `anim->elapsed (+12)`!** |
| `pause_property_animation` | `0x98facbc` | `0x98e6b74` -> `0x6f5e994` | `(screen: s, path: s, prop_name: s)` | Supports `"all"` wildcard. Sets `anim->play_state (+24) = 1` (keeps in `mActiveAnimations` with current `elapsed`). |
| `stop_property_animation` | `0x98fade4` | `0x98e6b74` -> `0x6f5eaac` | `(screen: s, path: s, prop_name: s)` | Supports `"all"` wildcard. Sets `anim->play_state (+24) = 1`, resets **`anim->elapsed (+12) = 0.0f`**, and if `anim->resettable (+120) != 0`, calls `anim->vtable+32(owner, 0.0f)` (`tick(0.0)`) to immediately snap the control property back to `from`! |
| `reset_animation` | `0x98f8418` | `0x98d4ec0` | `(screen: s, path: s)` (`ss`) | Resets all resettable animations on `AnimationComponent` via `vtable+56` (`reset`). Returns `None`. |
| `set_uianim_flipbook_end_event_enabled` | `0x98f62b4` | `0x98d523c` | `(screen: s, path: s, anim_name: s, enabled: i)` (`sssi`) | Finds `flip_book` anim matching `anim_name` and sets `+193 = enabled != 0`. Returns `None`. |
| `add_anim_clip_callback` | `0x98fb1e0` | `0x98e9638` | `(screen: s, path: s, anim_name: s, py_cb: O)` | Registers 0-arg callable (`0x99088b4` -> `0x99088e4`) on `UIAnimationController+48` under key `control_path + "_" + anim_name`. Returns `True` or error string. (Exposed in ModSDK Python as `SetAnimationCallBack` / `RegisterAnimationCallback`.) |
| `remove_anim_clip_callback` | `0x98fb270` | `0x98e9d64` | `(screen: s, path: s, anim_name: s)` | Removes key from `UIAnimationController+48`. |
| `is_anim_clip_callback_registered` | `0x98fb2fc` | `0x98ea470` | `(screen: s, path: s, anim_name: s)` | Returns `bool` (`True`/`False`) or error string if `UIAnimationController` null (`"is_anim_clip_registered: can't not get animation controller, path: %s"`). |

### 4.2 Callback Invocation Semantics (`0x99088e4`)

- Key format (`0x73f72fc`): exact concatenation `control_full_path + "_" + anim_name`.
- Timing: queued by `sub_73F77D4` inside `sub_6F603B0` when a `UIAnimation` clip finishes (including intermediate clips in a `next` chain AND `destroy_at_end` clips), then flushed **at the end of `ScreenView::tick`** (`0x74a3a84` -> `0x73f7b34`).
- Arguments: **`0` positional arguments** (`PyTuple_New(0)` at `0x9908908`, `PyObject_Call(cb, (), NULL)` at `0x9908918`).

### 4.3 Critical Quirk — Elapsed-Time Retention on Natural Completion

Verified across `0x6f5fc14` (`AnimationComponent::tick`), `0x6f603b0`, `0x6f5e658` (`play_property_animation`), and `0x6f5eaac` (`stop_property_animation`):

1. When a non-chained animation completes naturally (`t >= 1.0`), `0x6f5fd14..0x6f5fdc4` erases its `shared_ptr` from `mActiveAnimations (+16..+24)`, **leaving it in `mAllAnimations (+40..+48)` with `anim->elapsed (+12) >= anim->duration` UNCHANGED**.
2. Calling `play_property_animation` (`0x6f5e658`) later looks up the animation in `mAllAnimations (+40..+48)`, sets `play_state = 0`, and re-appends it to `mActiveAnimations (+16..+24)` **without resetting `elapsed (+12)`**.
3. Consequently, on the very next `1/60s` sub-step, `elapsed / duration >= 1.0` immediately evaluates `t = 1.0`, applies `to`, fires the end callback, and removes it again in 1 tick — **unless `stop_property_animation` (`0x6f5eaac`, which sets `elapsed = 0.0f`) or `reset_animation` (`0x98d4ec0`) was called first!**
4. Note: `play_property_animation` on a `next`-chained root only starts from the root; when link A chains to link B during playback, `0x6f60514` explicitly zeros `B->elapsed = 0.0f`, so link B always plays cleanly from 0.

---

## 5. `SoundComponent` & Custom UI Audio

### 5.1 Memory Layout (`size = 80 bytes`, vtable `0x13EE4FF8`, mask `qword_14CF5388`)

Verified from `_populateSoundComponent` (`0x6f7f564`), `clone` (`0x6f47bc0`), `addSound` (`0x6f47ca4`), `receive` (`0x6f47f04`), and `play` (`0x6f47de4`):

| Offset | Type | Field | Notes |
|---|---|---|---|
| `+0` | `void*` | `vtable` | `0x13EE4FF8` (`+32 = receive 0x6f47f04`, `+40 = play 0x6f47de4`) |
| `+8` | `UIControl*` | `mOwner` | Owning control |
| `+16` | `SoundPlayer*` | `mSoundPlayer` | Copied from `UIControlFactory + 40` (`0x6f7f664`) |
| `+24` | `f32` | `mLegacyVolume` | Initialized to `1.0f` (`0x6f7f5dc`) |
| `+28` | `f32` | `mLegacyPitch` | Initialized to `1.0f` |
| `+32..+55` | `std::string` | `mLegacySoundName` | Initialized to `""` (empty; never written by `_populateSoundComponent`!) |
| `+56..+79` | `std::vector<SoundEntry>` | `mSounds` | Stride **64 bytes** |

**`SoundEntry` (64 bytes, `0x6f47ca4`)**:
- `+0..+23`: `std::string sound_name`
- `+24`: `f32 volume` (default `1.0f`)
- `+28`: `f32 pitch` (default `1.0f`)
- `+32`: `i64 last_played_ns` (**initialized to `steady_clock::now()` at creation time** at `0x6f47d70`! So `min_seconds_between_plays > 0` also suppresses playback for that initial window right after control creation.)
- `+40`: `i64 min_ms` = `(i64)(float)(min_seconds_between_plays * 1000.0f)` (default `0`)
- `+48`: `i32 event_type` (**always hardcoded `1` (`Button`)** at `0x6f7f6f8` & `0x6f7f8dc`! JSON `"event_type"` is parsed into `v37` at `0x6f7f848` and completely discarded!)
- `+52`: `u32 button_hash` (`StringHash` via `sub_92A23A0` if `"button_name"` non-empty, else `0`)
- `+56`: `u8 has_button_filter` (`1` if `"button_name"` non-empty, else `0`)

### 5.2 Forced Allocation & Dual Playback (`0x6f6a138`, `0x6f6b4b8`, `0x6f7f564`, `0x6f47de4`)

`_populateSoundComponent(factory, json, control, force_alloc)` allocates a `SoundComponent` if **`(force_alloc & 1) != 0` OR JSON contains `"sounds"`** (`0x6f7f5d0`):

| Control Type (`0x6f6a138` switch) | Call Site | `force_alloc` | Notes |
|---|---|---|---|
| `button` (`case 0` -> `0x6f6b4b8`) | `0x6f6b53c` | **`1` (FORCED)** | Always gets `SoundComponent` even without `"sounds"` |
| `dropdown` (`case 3`) | `0x6f6a904` | **`1` (FORCED)** | Always gets `SoundComponent` |
| `toggle` (`case 19`) | `0x6f6a6b0` | **`1` (FORCED)** | Always gets `SoundComponent` |
| `edit_box` / `case 15` & `case 29` (`LABEL_74`) | `0x6f6abe8..0x6f6abec` | **`1` (FORCED)** | `v59 = 1` before `sub_6F7F564` |
| `input_panel` (`case 8`), `scroll_view` (`case 11`), `slider` (`case 16`), `selection_wheel` (`case 23`) | `0x6f6ab0c`, `0x6f6a77c`, `0x6f6a574` | `0` (optional) | Allocated only when JSON has `"sounds"` key |

**Population & Dual-Playback Semantics**:
1. In `_populateSoundComponent` (`0x6f7f688..0x6f7f8dc`):
   - If top-level `"sound_name"` is non-empty, pushes `(sound_name, sound_volume=1.0, sound_pitch=1.0, min_ms=0, event_type=1, button_filter=none)` into `mSounds (+56)` via `sub_6F47CA4`.
   - Then iterates `"sounds"` JSON array and pushes every entry into `mSounds (+56)` via `sub_6F47CA4`.
   - **If both top-level `sound_name` and `"sounds": [...]` are defined, BOTH are present in `mSounds` and BOTH fire!**
2. On `ScreenEvent` in `sub_6F47DE4` (`0x6f47de4`):
   - Requires `mSoundPlayer != nullptr` AND `event.type == 1` (`Button`).
   - If `*(u8*)(event + 40) != 0` (button down/active) AND `(owner->flags (+56) & 0x40) != 0` (`enabled`):
     1. Calls `mSoundPlayer->playUI(mLegacySoundName (+32), mLegacyVolume (+24), mLegacyPitch (+28))` unconditionally (`0x6f47e38` — even when `mLegacySoundName` is `""`, which `SoundPlayer` no-ops).
     2. Iterates `mSounds (+56)`: for each entry where `entry.event_type == 1`, `now_ns > entry.last_played_ns + 1_000_000 * entry.min_ms`, and `(!entry.has_button_filter || event.button_id (+8) == entry.button_hash)`:
        - Calls `mSoundPlayer->playUI(entry.sound_name, entry.volume, entry.pitch)` and updates `entry.last_played_ns = now_ns`.

### 5.3 Critical Quirk — NetEase `set_ui_sound_cancel` Component-Removal Bitmask Bug (`0x98f30c8` -> `0x98ca454` -> `0x98ca888`)

- `gui.set_ui_sound_cancel(screen_name, control_path)` (`0x98f30c8`) invokes `sub_98CA454`, which calls `sub_98CA888(control, &tmp_sound)` to delete the control's `SoundComponent`.
- **Verified Bug in `sub_98CA888` (`0x98ca888..0x98ca94c`)**:
  - Checks `(control->mComponentMask (+200) & qword_14CF5388) != 0`, computes the packed index `v4 = popcount(mask & (bit - 1))` (`sub_6F68218`), destroys the `SoundComponent` pointer, shifts all subsequent component pointers in `control->mComponents (+208..+216)` left by 1, and decrements `mComponents.end` (`a1[27]`).
  - **IT NEVER CLEARS `qword_14CF5388` FROM `control->mComponentMask (+200)`!**
- **Headless Implementation Guidance**: Emulate the intended effect cleanly (remove/disable `SoundComponent` on that control so button clicks emit no sound) while optionally offering a strict-bug-audit warning if another component is queried after `set_ui_sound_cancel`.

### 5.4 ModSDK Custom UI Music (`PlayCustomUIMusic`)

- Verified against the full 364-entry `gui` `PyMethodDef` table (`gui_methods.txt`): `PlayCustomUIMusic` / `StopCustomMusic` are **not** in the `gui` C++ module (they belong to ModSDK's `customAudio` / `clientApi` audio subsystem).
- In `pyreact-headless-mcui`, intercept both `SoundPlayer::playUI(name, volume, pitch)` and `customAudio.PlayCustomUIMusic` / `StopCustomMusic` into a unified deterministic audio event log `(timestamp_ns, kind, name, volume, pitch, loop, control_path)` for test assertions.

---

## 6. NetEase ModSDK `gui` C++ Glue Layer

### 6.1 Verified High-Value `gui` C++ Methods & Exact Quirks

Every entry below was decompiled directly from `libminecraftpe.so.i64` (format strings from `PyArg_ParseTuple` `sub_EAE6320`):

| `gui` Method | Wrapper | Impl | Format / Args | Return | Verified C++ Behavior & Quirks |
|---|---|---|---|---|---|
| `set_size` | `0x98f09c8` | `0x98a4f30` | `ssOi`: `(screen, path, (w, h), resize_children)` | `bool` | **Quirk #1 (`mLockSizeByModSDK`)**:<br>• `resize_children != 0` (`0x98a5174`): constructs pixel `LayoutRule` (`sub_7023A58`), writes to `LayoutComponent` (`sub_6FCCC68`), marks vars `0x0302` (W/H) dirty (`sub_6FC3C64`, `sub_6FC3D7C`). Does **NOT** set `control+16`.<br>• `resize_children == 0` (`0x98a52cc`): sets `*(control+16) = 0`, calls `UIControl::setSize` (`0x6f41834`), then **locks `*(control+16) = 1` (`mLockSizeByModSDK = true`)**! |
| `set_position` | `0x98f0cf0` | `0x98b729c` | `ssO`: `(screen, path, (x, y))` | `None` | **Quirk #2 (`mLockPosByModSDK`)**: Sets `*(control+17) = 0`, calls `UIControl::setPosition` (`0x6f6436c`), then **locks `*(control+17) = 1` (`mLockPosByModSDK = true`)**! |
| `set_size_x` / `set_size_y` | `0x98f852c` / `0x98f864c` | `0x98ae700` / ... | `ssOsff`: `(screen, path, fit_bool, follow_type, abs_val, rel_val)` | `bool` | Backend of ModSDK `SetFullSize`. If `fit_bool` truthy (`0x98ae954`): clears `use_default` (fit-to-text/children). Else parses `follow_type` via `sub_98A91AC` (`"parent"`, `"children"`, `"maxChildren"`, `"maxSibling"`, `"y"`, `"none"`; if enum `7` or `9`, forces `rel_val = 1.0f`) and builds 2-term `LayoutRule [Term(follow, rel_val), Term(pixel, abs_val)]`. Marks layout var dirty + notifies `VisualTree::vtable+48`. **Quirk #3: Does NOT clear `mLockSizeByModSDK (+16)`!** If `set_size(..., resize_children=False)` ran earlier, layout output is silently blocked by `0x6f41838`! |
| `set_position_x` / `set_position_y` | `0x98f8984` / `0x98f8a9c` | `0x98b05f0` / ... | `sssff`: `(screen, path, follow_type, abs_val, rel_val)` | `bool` | Backend of ModSDK `SetFullPosition`. Builds 2-term offset `LayoutRule` via `sub_98A91AC` and writes to `LayoutComponent` (`sub_6FC3BF4`). **Quirk #3b: Does NOT clear `mLockPosByModSDK (+17)`!** |
| `set_anchor_from` / `set_anchor_to` | `0x98f8bb4` / `0x98f8cc0` | `0x98acc10` / `0x98ad124` | `sss`: `(screen, path, anchor_str)` | `bool` | Parses 9-anchor string (`sub_98AA524`), calls `LayoutComponent::setAnchorFrom` (`0x6fda30c`) / `setAnchorTo`, marks all 4 layout vars (`X, Y, W, H`) dirty (`0x98acf04`, `0x98acf20`). |
| `set_visible` | `0x98f0ae0` | `0x98a7cb0` | `ssOiiO`: `(screen, path, visible, force_layout, set_children, record_set)` | `None` | Calls `sub_6F64F04` + `sub_6F434F4(ctrl, visible, force_layout, set_children)`. If changed on `"pause.pause_screen"` emits event `1073741938`. If `record_set` truthy & changed, records `(screen, path)` in deferred visible set (cleared via `clear_visible_set`). |
| `set_visible_new` | `0x98f0b98` | `0x98a8350` | `ssOiiO`: `(screen, path, visible, force_layout, set_children, force_update)` | `None` | Same visibility mutation as `set_visible`, **EXCEPT** if visibility actually changed (`v25 == 1`) AND `force_update` is truthy (`0x98a8670..0x98a8684`), **immediately calls `update_screen(screen, True, True)` (`sub_989B86C`)** synchronously! |
| `set_image_adaption_type` | `0x98f9738` | `0x98b6b60` | `sssO`: `(screen, path, mode_str, slice_tuple)` | `bool` | **Quirk #4 (Nine-Slice Arg Permutation!)**:<br>• `"normal"` (`0x98b7060`): `isNormal=1, isFilled=0, isOldNineSlice=0`, zeros slices.<br>• `"filled"` (`0x98b70dc`): `isNormal=0, isFilled=1, isOldNineSlice=0`, zeros slices.<br>• `"oldNineSlice"` (`0x98b6f40`): `isOldNineSlice=1`; parses `"ffff"` `(a, b, c, d)` and calls `setTop((int)c)`, `setBottom((int)d)`, `setLeft((int)a)`, `setRight((int)b)` (`0x98b6f98..0x98b6fc8`, truncating floats to `int`!).<br>• `"originNineSlice"` (`0x98b6fe0`): `isOldNineSlice=0`; parses `"ffff"` `(v43=L, v42=R, v41=T, v40=B)` and calls `UI::SliceSize(v43, v41, v42, v40)` (`0x98b7038`) — **SWAPPING `(L, R, T, B)` into `[L, T, R, B]`!** |
| `set_text` | `0x98f6a70` | `0x98b90b8` | `sssO`: `(screen, path, text, sync_size)` | `None` | Calls `TextComponent::setText` (`0x6f4f6c4`). **Quirk #5 (`syncSize=True`)**: if `sync_size` is truthy (`0x98b936c`), fetches `ScreenView` and immediately invokes `TextComponent->vtable+152(text_comp, *(ScreenView + 1168))` (`UIMeasureStrategy` synchronous text re-measurement at `0x98b95d4`) so `GetSize()` immediately reflects updated dimensions! |
| `update_screen` | `0x98f1b74` | `0x989b86c` | `sOO`: `(screen_name, sync_refresh, force_update)` | `None` | **Quirk #6 (`forceUpdate` vs `syncRefresh`)**:<br>• If `force_update` (`a3`) is truthy AND `screen_name` is `"-1"` or `"current"` (`0x989bb74..0x989bee4`): gets top screen (`ISceneStack->vtable+368`), releases GIL, calls `Screen->vtable+144()`, and returns!<br>• Otherwise (`0x989bbf8..0x989bdec`): finds `ScreenView` by `screen_name` (`ISceneStack->vtable+560`), marks `VisualTree->vtable+40(4)` (`DIRTY_BINDINGS`), and if `sync_refresh` (`a2`) is truthy, releases GIL and runs **`sub_74A2260(screen_view)`** (full synchronous resize + 2-pass `_bindData` + layout solve + animation first-tick sync; plus `VisualTree->vtable+72` if `MiscData` flag set). |
| `set_grid_dimension` | `0x98f15cc` | `0x98bb930` | `ssO`: `(screen, path, (cols, rows))` (`ii`) | `None` | Calls `GridComponent::setGridDimensions` (`0x6fcb310`) + refresh (`0x6fcb324`), marks `LayoutComponent` vars `0x0908` & `0x09080302` (`W, H, GridCols, GridRows`) dirty, and marks `VisualTree->vtable+40(8)` (`DIRTY_COLLECTION`). |
| `set_stack_grid_item_count` | `0x98f177c` | `0x98bc698` | `ssi`: `(screen, path, count)` | `None` | Looks up NetEase `StackGridComponent` (`qword_14CF54C0`) and calls `sub_100D0684(comp, count)`. |
| `set_toggle_state` | `0x98f6d40` | `0x98c5c50` | `ssO`: `(screen, path, state_bool)` | `bool` | Calls `ToggleComponent::setChecked` (`0x6f572ac`), then **synthesizes and immediately dispatches `ScreenEvent(type=16)` (`ToggleChangeEvent`)** to `ScreenController->vtable+32` (`0x98c61d4..0x98c622c`) with `(toggle_group, toggle_index, new_state, property_bag)` (and updates radio-group siblings if `isRadioGroup` `0x6f57e9c`). |
| `set_slider_value` | `0x98f77a8` | `0x98d970c` -> `0x6f45dcc` | `ssf`: `(screen, path, value)` | `None` | **Quirk #7**: No-op while user is dragging (`*(slider+52) & 1 != 0`). If stepped (`*(slider+88) & 1 != 0`): no-op if `owner.size == (0, 0)`; truncates `value` to `int`, clamps `[0, slider_steps - 1]`, repositions thumb (`0x6f46024`), updates progress if step changed (`0x6f4653c`). If continuous: clamps `[0.0, 1.0]`, writes `*(slider+56)`, repositions thumb (`0x6f46024`). |
| `set_scroll_view_pos` | `0x98f6810` | `0x98d6410` -> `0x6f3d9c0` | `ssf`: `(screen, path, pos_y)` | `None` | Constructs **`Vec2(0.0f, pos_y)`** (vertical Y-axis only!) and calls `ScrollViewComponent::setScrollPos(comp, (0, pos_y), clamp=1)` (`0x6f3da14`). |
| `set_scroll_view_percent_value` | `0x98f6940` | `0x98d6b2c` -> `0x6f3de7c` | `ssi`: `(screen, path, percent_int)` | `None` | Calls `ScrollViewComponent::setScrollPercent(comp, percent_int)` (`0x6f3de7c`, `[0..100]`). |
| `set_sprite_rot_relative_angle` | `0x98f46d0` | `0x98a2014` | `ssO`: `(screen, path, angle_float)` | `None` | Writes `f32 angle` to `SpriteComponent + 496` (`0x98a2214`) and recomputes rotated quad (`sub_6F48224`). |
| `set_sprite_rot_relative_anchor` | `0x98f4770` | `0x98a23b4` | `ssO`: `(screen, path, (ax, ay))` (`ff`) | `None` | Writes `(f32 ax, f32 ay)` to `SpriteComponent + 512, +516` (`0x98a25cc..0x98a25d0`) and recomputes rotated quad (`sub_6F48224`). |
| `set_ui_sound_cancel` | `0x98f30c8` | `0x98ca454` -> `0x98ca888` | `ss`: `(screen, path)` | `None` | Deletes `SoundComponent` from `UIControl+208` without clearing bit `qword_14CF5388` in `UIControl+200` (see §5.3). |

### 6.2 `UIControl` Lock Flag Enforcement (`0x6f41834`, `0x6f6436c`)

```rust
// UIControl::setSize (0x6f41834)
if (control.mLockSizeByModSDK /* +16 */ & 1) == 0 {
    control.size = new_size; // +96, +100
}

// UIControl::setPosition (0x6f6436c)
if (control.mLockPosByModSDK /* +17 */ & 1) == 0 && control.pos != new_pos {
    control.pos = new_pos; // +88, +92
    control.on_position_changed(); // 0x6f643a8
}
```

### 6.3 Complete UI-Relevant `gui` Module Index (`gui_methods.txt`, 364 total entries)

Grouped index of all UI-emulation-relevant `gui.*` C++ entry points (excluding NetEase login/store/minimap/paperdoll/HUD-chat/telemetry/debug helpers that are stubbed in headless mode):

1. **Event & Callback Registration (`0..9`, `72..84`, `187..190`, `235`, `241..242`, `309..312`)**:
   - Legacy & handler variants: `register_focus_moved_handler` (`0x98ef4fc`), `register_button_click_handler` (`0x98ef590`), `register_scrolling_event_handler` (`0x98ef630`), `register_text_edit_changed` / `_handler` (`0x98ef6c4`, `0x98f1fe4`, `0x98f2098`), `register_url_click` (`0x98ef764`), `register_text_edit_finished` / `_handler` (`0x98ef7f0`, `0x98f212c`, `0x98f21d0`), `register_toggle_changed` / `_handler` (`0x98ef884`, `0x98f2264`, `0x98f2308`), `register_slider_changed` / `_handler` (`0x98ef918`, `0x98f239c`, `0x98f2440`), `register_slider_finished` / `_handler` (`0x98ef9ac`, `0x98f7998`, `0x98f7a3c`), `register_combox_changed` (`0x98efa40`), `add_dropdown_changed_handler` (`0x98f7708`).
   - Button touch & hover: `get_button_id` (`0x98f1c5c`), `remove_button_state_handler` (`0x98f1d8c`), `remove_button_handler` (`0x98f1e18`), `register_interact_button_handler` / `unregister_` (`0x98f1eac`, `0x98f1f50`), `add_touch_event_handler` / `remove_` (`0x98f5ba4`, `0x98f5c3c`), `set_trackpad_button_id` (`0x98f5cc8`), `set_handle_button_move_event` (`0x98f5d54`), `set_ignore_button_hover_style` (`0x98f54bc`), `add_hover_event_handler` / `remove_` (`0x98f9984`, `0x98f9aac`), `add_hover_button_handler` / `remove_button_hover_handler` (`0x98f9a1c`, `0x98f9b38`).
2. **Data Binding Registration (`10..20`, `85..97`)**:
   - Global bindings: `bind_string` (`0x98efad4`), `bind_bool` (`0x98efb74`), `bind_int` (`0x98efc14`), `bind_float` (`0x98efcb4`), `bind_grid_size` (`0x98efd54`), `bind_color` (`0x98efdf4`), plus `*_handler` (`0x98f24d4..0x98f2808`) & `unbind_handler` (`0x98f28ac`).
   - Collection bindings: `bind_{string,bool,float,int,color}_for_collection` (`0x98efe94..0x98f0124`), plus `*_handler` (`0x98f2940..0x98f2c00`) & `unbind_for_collection_handler` (`0x98f2cb0`).
3. **Screen Stack, Tree Mutation & Queries (`21..23`, `33..35`, `47..49`, `53..54`, `70..71`, `98..99`, `136..137`, `144`, `148..149`, `164..166`, `191`, `233`, `261`, `308`, `329`)**:
   - `push_screen` (`0x98f01c8`), `pop_screen` (`0x98f0250`), `exit_screen` (`0x98f02c8`), `pop_top_minecraft_ui` (`0x98f9954`), `get_top_screen` (`0x98f4058`), `get_all_screen_fullnames` (`0x98f4088`), `is_ui_screen_in_screen_stack` (`0x98fa2bc`), `update_screen` (`0x98f1b74`), `update_button_screen` (`0x98f1c14`), `add_dirty_flag` (`0x98f434c`).
   - Control tree: `check_ui_def` (`0x98f0724`), `add_child` (`0x98f076c`), `remove_child` (`0x98f07f8`), `clone` (`0x98f12d0`), `add_template` (`0x98f5de0`), `remove_component` (`0x98f1360`), `set_name` (`0x98f0f30`), `set_layer` / `get_layer` (`0x98f0fd0`, `0x98f2de0`), `set_order` / `get_order` (`0x98f1070`, `0x98f2d50`), `get_all_children_path_from_parent` (`0x98f4db0`), `get_children_name_from_parent` (`0x98f4e58`), `get_root_children_names` (`0x98f4ed8`), `get_control_def_type` (`0x98f75ec`).
   - Viewport: `get_client_screen_size` (`0x98f4530`), `get_client_ui_screen_size` (`0x98f4560`), `get_gui_scale` (`0x98f8110`), `get_localize_text` (`0x98f0464`).
4. **Transform, Layout, Anchor, Clip & Visibility (`38..46`, `55`, `106..107`, `184..186`, `224..225`, `270..307`)**:
   - Size & position: `set_size` / `get_size` (`0x98f09c8`, `0x98f0a60`), `set_position` / `get_position` (`0x98f0cf0`, `0x98f0d90`), `set_global_position` / `get_global_position` (`0x98f0e90`, `0x98f0e10`), `set_layout_size` / `get_layout_size` / `set_layout_pos` (`0x98f5a04..0x98f5b14`), `set_size_x` / `get_size_x` / `set_size_y` / `get_size_y` (`0x98f852c..0x98f86ec`), `set_max_size` / `get_max_size` / `set_min_size` / `get_min_size` (`0x98f876c..0x98f8904`), `set_position_x` / `get_position_x` / `set_position_y` / `get_position_y` (`0x98f8984..0x98f8b34`), `set_anchor_from` / `get_anchor_from` / `set_anchor_to` / `get_anchor_to` (`0x98f8bb4..0x98f8d4c`), `set_offset_delta` / `get_offset_delta` / `reset_drag` (`0x98f97c8..0x98f98d4`).
   - Visibility, alpha, enable, input modal/swallow, clipping: `set_visible` (`0x98f0ae0`), `set_visible_new` (`0x98f0b98`), `get_visible` (`0x98f6f80`), `is_visible_in_tree` (`0x98f7000`), `clear_visible_set` (`0x98f315c`), `set_enable` (`0x98f0c50`), `set_alpha` (`0x98f1400`), `set_response` (`0x98f31ac`), `set_input_modal` / `get_input_modal` (`0x98f9520`, `0x98f95ac`), `set_input_swallow` / `get_input_swallow` (`0x98f962c`, `0x98f96b8`), `set_clip_direction` / `get_` (`0x98f8ed8`, `0x98f8f64`), `set_clip_offset` / `get_` (`0x98f8fe4`, `0x98f9070`), `set_clips_children` / `get_` (`0x98f90f0`, `0x98f917c`), `set_stack_panel_orientation` / `get_` (`0x98f9414`, `0x98f94a0`).
5. **Sprite / Image, Text, Widget & PropertyBag Controls (`36..37`, `50..52`, `56..61`, `113..118`, `150..163`, `211..222`, `236..237`, `286..287`, `294..297`, `304`, `340..343`)**:
   - Sprite: `set_sprite` (`0x98f0884`), `set_sprite_color` (`0x98f0928`), `set_sprite_gray` (`0x98f4590`), `set_sprite_bright` (`0x98f4630`), `set_sprite_rot_{relative,global}_{angle,anchor}` & `get_*` & `get_sprite_rot_rect` (`0x98f46d0..0x98f4b50`), `set_sprite_uv` (`0x98f4bd0`), `set_sprite_uv_size` (`0x98f4c70`), `set_sprite_clip_ratio` (`0x98f4d10`), `set_image_adaption_type` (`0x98f9738`).
   - Text & TextEdit: `set_text` / `get_text` (`0x98f6a70`, `0x98f6b14`), `set_text_color` / `get_text_color` (`0x98f1190`, `0x98f1110`), `set_text_default_font` (`0x98f14a0`), `set_text_font_size` (`0x98f152c`), `set_text_alignment` / `get_` (`0x98f8dcc`, `0x98f8e58`), `set_text_line_padding` / `get_` (`0x98f91fc`, `0x98f9288`), `set_text_shadow` / `get_` (`0x98f9308`, `0x98f9394`), `set_edit_text` / `get_edit_text` (`0x98f6b94`, `0x98f6c34`), `set_edit_text_max_length` (`0x98f1230`), `set_edit_box_return_key_type` (`0x98f6cb4`).
   - Grid, ScrollView, Toggle, Slider, SelectionWheel, PropertyBag: `set_grid_dimension` / `get_grid_dimension` / `get_grid_item_name` (`0x98f15cc..0x98f16ec`), `set_stack_grid_item_count` (`0x98f177c`), `set_scroll_view_pos` / `get_` / `set_scroll_view_percent_value` / `get_` (`0x98f6810..0x98f69e0`), `set_toggle_state` / `get_toggle_state` (`0x98f6d40`, `0x98f6dcc`), `set_select_control` (`0x98f6e4c`), `set_slider_value` / `get_slider_value` (`0x98f77a8`, `0x98f7848`), `set_selection_wheel_*` / `get_*` (`0x98fa7b4..0x98fa94c`), `set_{bool,int,float,string}_attribute` (`0x98f33e8..0x98f35d4`), `get_property_bag_value` / `set_property_bag_value` (`0x98f3678`, `0x98f36f8`).
6. **Input Simulation, Sound & Animations (`105`, `196..197`, `199`, `205..210`, `267`, `349..358`)**:
   - `simulate_button_event` (`0x98f60ac`), `simulate_ui_click` (`0x98f6178`), `simulate_keyboard_event` (`0x98f6660`), `simulate_touch_with_mouse` / `is_touch_with_mouse` (`0x98f6584`, `0x98f6714`), `setHoldTimeThresholdInMs` / `getHoldTimeThresholdInMs` (`0x98f6744`, `0x98f67d0`), `set_ui_sound_cancel` (`0x98f30c8`), plus all 12 animation methods listed in §4.1.
