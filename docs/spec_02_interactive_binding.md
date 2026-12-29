# Specification 02: Interactive Controls, Input Pipeline, Focus & Data Binding

> **Binary Provenance**: Minecraft Bedrock NetEase Edition **3.11** (Android ARM64 `libminecraftpe.so`, image base `0x0`).
> Every struct offset, bitmask, constant, enum discriminant, formula, and tie-break rule below is cited directly to verified disassembly/decompilation addresses in `libminecraftpe.so`.
> **Target**: Headless implementation in Rust + Python 2.7 (`pyreact-headless-mcui`).

---

## 0. Shared `UIControl` Primitives & Component Storage

Interactive and binding components query a common set of fields and bitflags on `UIControl`:

| Offset | Type | Meaning | Verified At |
|---:|---|---|---|
| `+16` | `u8` (bit 0) | NetEase `mLockSizeByModSDK` (blocks layout/scrollbar writes to `+96..+100`) | `0x6f3ec74`, `0x6f3ed08` |
| `+48`, `+52` | `f32`, `f32` | Cached global position `(x, y)` | `0x6f40a64`, `0x6f3f338` |
| `+56` | `u32` bitfield | Control state flags (see table below) | `0x6f40a64`, `0x6f40c44`, `0x6f42c2c`, `0x6f51b18`, `0x6f64f30` |
| `+64..+88` | `std::string` | Control name (`a3 + 8` as `u64*`) | `0x6f74abc`, `0x6f7d058` |
| `+96`, `+100` | `f32`, `f32` | Resolved size `(width, height)` | `0x6f40a64`, `0x6f3dbb8` |
| `+120` | `f32` | Control alpha | `0x6f402a0` |
| `+176..+192` | `vector<shared_ptr<UIControl>>` | Children list | `0x6f40258` |
| `+200` | `u64` | Component presence bitset | `0x6f3db3c`, `0x6f8a3ec` |
| `+208..+224` | `vector<unique_ptr<UIComponent>>` | Dense sorted component pointer array; index = `popcount(bitset & (mask - 1))` | `0x6f3db50..0x6f3db74`, `0x6f68218` |
| `+280..+304` | `vector<DeferredResolution>` | Post-build control-reference resolution callbacks (stride 80B) | `0x6f7d274`, `0x6f74ccc` |

### `UIControl+56` (`u32`) Bitflags

| Bit Mask | Byte/Bit | Semantics | Verified At |
|---:|---|---|---|
| `0x0001` | `*(+56) & 1` | Global position dirty; forces `sub_6F64270` recompute before hit-test/read | `0x6f40a64`, `0x6f3f32c` |
| `0x0002` | `*(+56) & 2` | `mHover` (pointer currently hovering) | `0x6f64440`, `0x74af694` |
| `0x0004` | `*(+56) & 4` | Local visible | `0x6f40c44` |
| `0x0008` | `*(+56) & 8` | Tree/effective visible; control is visible iff `(~flags & 0x0C) == 0` | `0x6f40c44` |
| `0x0020` | `*(+56) & 0x20` | Active/enabled in hierarchy | `0x6f4079c`, `0x6f41868` |
| `0x0040` | `*(+56) & 0x40` | Local enabled (`sub_6F40B04`) | `0x6f40b04`, `0x6f42c2c` |
| `0x0080` | `*(+56) & 0x80` | Tree enabled; control is **locked/disabled** iff `(flags & 0xC0) != 0xC0` (`sub_6F42C2C`) | `0x6f42c2c`, `0x6f577d0` |
| `0x0100` | `*(+57) & 1` | Selected (`#text_edit_selected`, `sub_6F51B18`) | `0x6f51b18`, `0x6f516b8` |
| `0x0200` | `*(+57) & 2` | `clips_children` (`sub_6F64F30`) | `0x6f64f30`, `0x6fd8804` |

### Component Event Return Code (`EventResult`)
Component `receive(...)` virtual methods (vtable slot 4, `+32`) return `u16`/`u32`:
- **`0` = `Consume`** (event handled; stop propagation to lower-layer controls).
- **`1` = `Ignore` / Pass-through** (continue dispatching to lower-layer controls).
Verified in `ButtonComponent::receive` (`0x6fc4e60`, returns `!mConsumeEvent` or `0` when locked) and `ScrollViewComponent::receive` (`0x6f3efcc`, returns `1` on touch button up unless `drag_distance > 5.0f`, in which case it returns `0` to suppress child button clicks).

---

## 1. `InputComponent`, `ScreenView` Input Collection & `ScreenEvent` Dispatch

### 1.1 `InputComponent` Layout & Defaults
- **Constructor**: `0x6fd60f8` | **Size**: `224` bytes | **Vtable**: `0x13eeb350` | **Component Bitmask**: `qword_14CF5100`
- **JSON Populate**: `_populateInputComponent` (`0x6f7ac20`)

| Offset | Type | JSON Key / Field | Default | Verified At |
|---:|---|---|---|---|
| `+16..+32` | `vector<ButtonMapping>` | `button_mappings` (stride **28 bytes**, see §1.2) | empty | `0x6f7ac20`, `0x6fd6914` |
| `+40..+56` | `vector<HoverButton>` | Hover button mappings (stride 8B: `u32 to_hash`, `u8 scope`) | empty | `0x6f7ac20`, `0x6fd7c90`, `0x98c29b0` |
| `+64..+72` | `vector<...>` | Hover event listeners | empty | `0x6fd60f8` |
| `+88` | `u8` | `any_button_scope` (when `from_button_id == "any"`) | `0` | `0x6fd6904`, `0x98c29d0` |
| `+89` | `bool` | `always_handle_pointer` | `false` | `0x6f7ac20` |
| `+90` | `bool` | `always_handle_controller_direction` (also bindable via `#always_handle_controller_direction`) | `false` | `0x6f7ac20`, `0x6fc90e8` |
| `+91` | `bool` | `listen_to_any_button` (set when `from_button_id == "any"`) | `false` | `0x6fd6904` |
| `+92` | `bool` | `always_listen_to_input` (routes control to priority listener list `ScreenView+248`) | `false` | `0x6f7ac20`, `0x74b0c10` |
| `+93` | `bool` | `modal` | `false` | `0x6f7ac20`, `0x74af014` |
| `+94` | `bool` | `inline_modal` | `false` | `0x6f7ac20` |
| `+95` | `bool` | Internal hover suppression flag | `false` | `0x6fd60f8` |
| `+96` | `bool` | `hover_enabled` | `true` | `0x6f7ac20` |
| `+97` | `bool` | `consume_hover_events` | `true` | `0x6f7ac20` |
| `+98` | `bool` | `prevent_touch_input` | `false` | `0x6f7ac20` |
| `+99` | `bool` | `gamepad_deflection_mode` | `false` | `0x6f7ac20` |
| `+100` | `bool` | NetEase `enable_multi_touch` | `false` | `0x98c2694`, `0x98c29e0` |
| `+101` | `bool` | NetEase `is_swallow` (JSON/Python dict key **`"swalllow_touch"`** — three `l`'s!) | `false` | `0x98c26cc`, `0x98c29f0` |
| `+104..+120` | `std::set<int>` | Active touch pointer IDs (multi-touch tracking) | empty | `0x6fd60f8` |
| `+184..+216` | `unordered_map<u32, DoublePressEntry>` | Per-button double-press tracker (`+24 u8 state`, `+32 i64 ns`, `+40 Vec2 pos`) | empty | `0x6fd74ac` |

### 1.2 `button_mappings` Grammar & 28-Byte `ButtonMapping` Struct
Populated in `_populateInputComponent` (`0x6f7ac20`) and NetEase `add_touch_event_handler` (`0x98c20c8` -> `0x98c23e0..0x98c29f0`):

| Offset | Type | JSON Property | Allowed Values & Defaults | Verified At |
|---:|---|---|---|---|
| `+0` | `u32` | `from_button_id` | Hashed button ID string; special values: `""` (empty, if `mapping_type == "pressed"` & non-empty `to_button_id` registers a **hover button** into `+40..+56` via `0x6fd66f4`), `"any"` (sets `+91 = true`, `+88 = scope` via `0x6fd6904`) | `0x6f7ac20`, `0x98c28c8..0x98c29d0` |
| `+4` | `u32` | `to_button_id` | Hashed output button ID | `0x6f7ac20`, `0x98c2430` |
| `+8` | `u32` | `mapping_type` | `0 = "global"`, `1 = "double_pressed"`, `2 = "pressed"` (**default**), `3 = "focused"` | `0x6f7ac20`, `0x98c270c..0x98c27b0` |
| `+12` | `u8` | `scope` | `0 = "controller"` (**default**), `1 = "view"`, `2 = "global"` | `0x6f7ac20`, `0x98c27b8..0x98c281c` |
| `+13` | `u8` | Runtime state | `0 = up`, `1 = down`, `2 = reset/ignored` | `0x6fd6914` |
| `+14` | `bool` | `button_up_right_of_first_refusal` | `false` | `0x6f7ac20`, `0x98c24f0` |
| `+15` | `bool` | `handle_select` | `true` | `0x6f7ac20`, `0x98c25c4` |
| `+16` | `bool` | `handle_deselect` | `true` | `0x6f7ac20`, `0x98c25f8` |
| `+17` | `bool` | `alternate_input_scope` | `false` | `0x6f7ac20`, `0x98c262c` |
| `+18` | `bool` | `consume_event` | `true` | `0x6f7ac20`, `0x98c2660` |
| `+20` | `u32` | `input_mode_condition` | `0 = "none"` (**default**), `1 = "not_gamepad"`, `2 = "not_gaze"` / `"gamepad_and_not_gaze"` (in NetEase `0x98c2834..0x98c28ac`) | `0x6f7ac20`, `0x98c2834` |
| `+24` | `bool` | `ignore_input_scope` | `false` | `0x6f7ac20` |

### 1.3 `ScreenView` Input Collection Sorting, Priority Listeners & Modal Filtering
- **Z-order insertion (`0x74b0890`)**: Controls are inserted into a z-sorted vector (`ScreenView+104`, membership flag `0x2`) ordered **descending** by cumulative `layer` (`sub_6F64420`). Insertion finds the **first** existing element with `existing.layer <= new.layer` and inserts **before** it.
  - **Tie-break rule**: Later-visited controls (later in JSON `controls` array / deeper DFS order) with the **same** cumulative layer sit **in front of** earlier controls and receive input first.
- **Priority listeners (`0x74b0c10`)**: Controls with `InputComponent::always_listen_to_input` (`+92`) are additionally registered in `ScreenView+248` (flag `0x100`) and receive input regardless of modal blocking or hover state.
- **Modal search (`0x74af014` + `0x7500d48`)**:
  - Scans visible (`(~flags & 0x0C) == 0`) controls with `InputComponent::modal` (`+93 == 1`).
  - Selects the control with the **strictly highest** (`>`) cumulative layer (`0x7500d48`); ties keep the earlier winner.
  - Falls back to the screen's root control if no visible modal control exists.
  - Only controls inside the active modal subtree (plus `always_listen_to_input` priority listeners and `inline_modal` subtrees) are eligible for pointer hit-testing and input dispatch.

### 1.4 Pointer Hit-Testing, Clipping Ancestor Check & Hover Update
- **Control bounds hit-test (`sub_6F40A64`)**:
  1. If `*(ctrl + 56) & 1`, recomputes global position via `sub_6F64270`.
  2. Inclusive AABB check: `pos.x >= x && pos.x <= x + w && pos.y >= y && pos.y <= y + h`.
- **Clipping ancestor check (`0x6fd8804`)**:
  - Walks parent pointers upward until finding the **FIRST** ancestor with `clips_children` (`*(ancestor + 57) & 2` / `0x200`).
  - Tests `sub_6F40A64(first_clipping_ancestor, pos)` and **stops immediately** (does **not** check higher clipping ancestors beyond the first!).
  - Returns `true` if no ancestor has `clips_children`.
- **Hover update (`0x6fd7c90`)**:
  - Control is hover-eligible iff: visible (`0x0C`), (`!locked` OR focusable), passes `sub_6F40A64(ctrl, pos)`, passes `0x6fd8804` clipping check, and not blocked by a higher-layer `consume_hover_events` (`+97`) control.
  - On hover state transition, updates `UIControl+56` bit `0x02`, emits `ScreenEvent` type **`6` (Hover)**, and for each entry in `+40..+56` emits `ScreenEvent` type **`1` (Button)** with button state `1` (enter) or `0` (leave).

### 1.5 Double-Press Detection (`0x6fd74ac`)
Per `from_button_id` entry in `InputComponent+184`:
- **Time window**: `now_ns - prev_ns <= 499_999_999` (strictly `< 500 ms` using `steady_clock`).
- **Spatial window**: `sqrtf((x - prev_x)^2 + (y - prev_y)^2) < 10.0f` (strictly `< 10.0` UI pixels).
- **State machine**:
  - On button down (`state == 1`):
    - If `entry.state != 0` AND within time & distance windows: sets `entry.state = 2` and returns `true` (triggers `double_pressed` mapping).
    - Otherwise: sets `entry.state = 1`, records `now_ns` and `(x, y)`, returns `false`.
  - On button up (`state == 0`):
    - If `entry.state == 2`: resets `entry.state = 0` and **still returns `true`** so the release event also matches the `double_pressed` mapping (`0x6fd74ac`).

### 1.6 `ScreenEvent` Type Enum Table
Verified across `ScreenController::handleEvent` (`0x7489afc`), `InputComponent` (`0x6fd71ac`, `0x6fd7c90`, `0x6fd7b20`, `0x6fd81b8`, `0x6fd836c`), `GestureComponent` (`0x6fd1ce4`), `ToggleComponent` (`0x6f5841c`), `SliderComponent` (`0x6f46178`), `ScrollViewComponent` (`0x6f3efcc`), `TextEditComponent` (`0x74acc7c`), `ButtonComponent` (`0x6fc4e3c`), and `FocusComponent` (`0x6fcf958`):

| Event ID | Name | Producer / Consumer | Key Payload Fields | Verified At |
|---:|---|---|---|---|
| `1` | `Button` | `InputComponent` -> `Button`/`Toggle`/`Slider`/`ScrollView`/`Gesture`/`TextEdit`/`ScreenController` (`0x7496a30`) | `+8 u32 id`, `+16 u8 state (0=up,1=down,2=cancel)`, `+17 u8 prev/substate`, `+32 Vec2 pos`, `handle_select`/`handle_deselect` | `0x6fd6914`, `0x7489afc`, `0x6f3efcc` |
| `2` | `TouchMove` / `GestureMove` | `GestureComponent` -> `ScreenController` (`0x7497310`) | Pointer move when `mHandleButtonMoveEvent` (`+17`) & delta `> 0.001` | `0x6fd1ce4`, `0x7489afc` |
| `3` | `HoverEnter` (NetEase) | `GestureComponent` (`+17`) -> `ScreenController` (`0x749778c`) | Triggers NetEase hover callback with `isHoverIn = True` | `0x6fd1ce4`, `0x7489afc` |
| `4` | `HoverExit` (NetEase) | `GestureComponent` (`+17`) -> `ScreenController` (`0x749778c`) | Triggers NetEase hover callback with `isHoverIn = False` | `0x6fd1ce4`, `0x7489afc` |
| `5` | `PointerHeld` / `ButtonCancel` | `ScreenController` (`0x7497c20`) | Button cancel / held release | `0x7489afc` |
| `6` | `Hover` | `InputComponent` (`0x6fd7c90`) / `ScreenView` (`0x74af67c`) -> `Button`/`Toggle`/`Slider`/`TextEdit`/`Gesture`/`ScreenController` (`0x7497e14`) | `+8 PropertyBag*`, hovered bool, pointer `(x, y)` | `0x6fd7c90`, `0x6fc4e60`, `0x74af67c` |
| `7` | `PointerMove` | `ScreenView` -> `Gesture`/`Slider`/`ScrollView` | `+16 Vec2 delta`, `+24 Vec2 pos` (or `+32`) | `0x6fd1ce4`, `0x6f44da4`, `0x6f3f56c` |
| `8` | `PointerHeldEvents` | `ScreenController+1584` (`a1[198]`) | Dispatched to registered listeners | `0x7489bec` |
| `9` | `PointerLocation` / `RawTouch` | `ScreenController+1536` (`a1[192]`) | Dispatched to registered listeners | `0x7489c40` |
| `10` | `FocusLayoutChange` (sibling) | Sent via component vtable `+40` to `FocusComponent` (`0x6fcf958`) | Saves focused control center `(x + w*0.5, y + h*0.5)` for post-layout re-focus | `0x6fcf958`, `0x6fcf97c` |
| `11` | `InputModeChanged` | `ScreenView` -> `Button`/`ScreenController+1560` (`a1[195]`) | New `InputMode` (`3 = touch`); clears hover visuals on `ButtonComponent` | `0x6fc4e60`, `0x7489cbc` |
| `12` | `LayoutFinished` / `ViewUpdate` | `ScreenView` -> `ScrollView`/`FocusComponent`/`Slider` | Triggers thumb resize (`0x6f3e918`) and deferred focus restore (`0x6fcfafc`) | `0x6f3efcc`, `0x6fcfafc` |
| `13` | `ScrollRequest` | Mouse wheel / `ScreenView` -> `ScrollViewComponent` (`0x6f3ff88`) | `+16 Vec2 delta` | `0x6f3efcc`, `0x6f3ff88` |
| `14` | `ScrollDirection` | Directional / focus scroll -> `ScrollViewComponent` (`0x6f3fd9c`) | `+8 Vec2 delta` | `0x6f3efcc`, `0x6f3fd9c` |
| `15` | `TextEditChanged` | `ScreenView::_processTextInput` (`0x74acc7c`) -> `ScreenController` (`0x7497fec`) | `+8 u32 name_hash`, `+12 i32 collection_index`, `+16 u8 finished`, `+24 PropertyBag*`, `+32 i32 char_result`, `+36 bool has_selected` | `0x74acc7c`, `0x7489cb8` |
| `16` | `ToggleChanged` | `ToggleComponent` (`0x6f5841c`) -> sibling `DropdownComponent` (`0x6fcd788`) & `ScreenController` (`0x7498190`) | `toggle_name_hash`, `collection_index`, `bool new_state` | `0x6f5841c`, `0x6fcd788`, `0x7489b74` |
| `17` | `ControllerDirection` | Gamepad stick -> `GestureComponent`/`ToggleComponent`/`SliderComponent` | Stick ID (`3` for right stick in `GestureComponent`), `(x, y)` deflection | `0x6fd1ce4`, `0x6f5831c`, `0x6f45160` |
| `18` | `RawInput` | `ScreenController+1472` (`a1[184]`) | Single callback functor | `0x7489bb4` |
| `19` | `SliderChanged` | `SliderComponent` (`0x6f46178`) -> `ScreenController` (`0x74982e0`) | `slider_name_hash`, `collection_index`, `f32 value`, `bool finished` | `0x6f46178`, `0x7489b9c` |
| `20` | `AnimationEvent` | `ScreenController` (`0x749849c`) | Animation end/play event | `0x7489b60` |
| `21` | `EnabledChanged` / `FocusChanged` | `UIControl` -> `ButtonComponent` (`0x6fc4e3c`), `TextEditComponent` (`0x6f516b8`) | Re-evaluates locked visuals / deselects text edit if disabled | `0x6fc4e3c`, `0x6f516b8` |
| `22..25` | `TTS` / `ClipState` / `Custom` | `ScreenController` (`0x74985e4`, `0x7498770`, `0x74988f8`, `0x7498a48`) | Routed to controller tables | `0x7489c90..0x7489d48` |
| `26` | `SaveRestoreScrollPos` | `ScreenView` -> `ScrollViewComponent` (`0x6f3e3ec`) | `+8 map*`, `+16 u8 is_save (1=save, 0=restore)` | `0x6f3efcc`, `0x6f3e3ec` |

---

## 2. `ButtonComponent`, `GestureComponent` & NetEase Button Callbacks

### 2.1 `ButtonComponent`
- **Constructor**: `0x6fc42e4` | **Size**: `88` bytes | **Vtable**: `0x13eea890` | **Component Bitmask**: `qword_14CF52B0`
- **JSON Populate**: `_populateButtonComponent` (`0x6f6e488`)

| Offset | Type | Field | Default | Verified At |
|---:|---|---|---|---|
| `+16..+24` | `weak_ptr<UIControl>` | `default_control` | null | `0x6f6e488` |
| `+32..+40` | `weak_ptr<UIControl>` | `hover_control` | null | `0x6f6e488` |
| `+48..+56` | `weak_ptr<UIControl>` | `pressed_control` | null | `0x6f6e488` |
| `+64..+72` | `weak_ptr<UIControl>` | `locked_control` | null | `0x6f6e488` |
| `+80` | `bool` | `mPressed` | `false` | `0x6fc42e4` |
| `+81` | `bool` | `mHovered` | `false` | `0x6fc42e4` |
| `+82` | `bool` | `mConsumeEvent` | `true` (`0x01010000` word init) | `0x6fc42e4`, `0x6f6e488` |
| `+83` | `bool` | NetEase `mAllowHoverStyle` (`set_ignore_button_hover_style` `0x98fb644` sets `+83 = (arg == 0)`) | `true` | `0x6fc42e4`, `0x98fb644` |

**Visual State Precedence (`_updateVisuals`, `0x6fc451c`)**:
1. **Locked** (`sub_6F42C2C(owner)` i.e. `(flags & 0xC0) != 0xC0`): shows `locked_control`. **Fallback quirk**: if `locked_control` is null/expired, falls back to showing `default_control` (`v4 = 1`)!
2. **Pressed** (`mPressed == true`): shows `pressed_control` (falls back to `default_control` if null).
3. **Hovered** (`mHovered == true`): shows `hover_control` (falls back to `default_control` if null).
4. **Default**: shows `default_control`.
All other non-selected state controls are hidden.

**Event Handling (`receive`, `0x6fc4e60`)**:
- If owner is locked (`sub_6F42C2C`), returns `0` (`Consume`) without updating pressed/hover.
- Event `11` (`InputModeChanged`): sets `mHovered = false`, updates visuals.
- Event `6` (`Hover`): if `mAllowHoverStyle || input_mode != 3` (touch), updates `mHovered = event.hovered`; if `!mHovered && mPressed`, clears `mPressed = false`; updates visuals.
- Event `1` (`Button`): updates `mPressed` on `state == 1` (if `handle_select`) and clears on `state == 0`/`2` (if `handle_deselect`); returns `!mConsumeEvent` (`0` = Consume when `mConsumeEvent == true`, `1` = Ignore when `false`).

### 2.2 `GestureComponent`
- **Receive**: `0x6fd1ce4` | **Component Bitmask**: `qword_14CF5310`

| Offset | Type | Field | Verified At |
|---:|---|---|---|
| `+16` | `bool` | `mTracking` (true while tracking button held) | `0x6fd1ce4` |
| `+17` | `bool` | NetEase `mHandleButtonMoveEvent` (set by `set_handle_button_move_event` `0x98d3f20` -> `0x6fd25b0`) | `0x6fd1ce4`, `0x6fd25b0` |
| `+20`, `+24` | `f32`, `f32` | Last emitted pointer `(x, y)` | `0x6fd1ce4` |
| `+28` | `u32` | `gesture_tracking_button` hash | `0x6fd1ce4` |

**Behavior (`0x6fd1ce4`)**:
- **Event `1` (`Button`)** matching `+28`:
  - Down (`state == 1`): sets `mTracking = true`, records initial pointer `(x, y)`.
  - Up/Cancel (`state == 0` / `2`): sets `mTracking = false`, resets `#gesture_mouse_delta_x = 0.0`, `#gesture_mouse_delta_y = 0.0`, `#gesture_delta_source = 1`.
- **Event `7` (`PointerMove`)** while `mTracking == true`:
  - Writes `#gesture_delta_source = 7`, `#gesture_mouse_delta_x`, `#gesture_mouse_delta_y` to owner's `PropertyBag`.
  - If `mHandleButtonMoveEvent != 0` AND (`|x - last_x| > 0.001` OR `|y - last_y| > 0.001`, double constant `0x3F50624DD2F1A9FC = 0.001`): emits **`ScreenEvent` type `2` (`TouchMove`)** and updates `last_x, last_y`.
- **Event `6` (`Hover`)**: if `mHandleButtonMoveEvent != 0`, emits **`ScreenEvent` type `3` (`HoverEnter`)** on hover-in or **`ScreenEvent` type `4` (`HoverExit`)** on hover-out.
- **Event `17` (`ControllerDirection`)** with stick ID `3`: writes `#gesture_delta_source = 17` and stick deltas.

### 2.3 NetEase ModSDK Button Touch/Hover Callback Glue
- **`add_touch_event_handler`** (`0x98c20c8`): parses Python dict keys (`from_button_id`, `to_button_id`, `mapping_type`, `scope`, `input_mode_condition`, `button_up_right_of_first_refusal`, `handle_select`, `handle_deselect`, `alternate_input_scope`, `consume_event`, `enable_multi_touch`, **`swalllow_touch`**) and mutates the target control's `InputComponent`.
- **`register_interact_button_handler`** (`0x98f1eac` -> `0x98c3b9c`): registers a `brstd::function` (vtable `0x140c48d8`) onto `ScreenController+1432` (`sub_748B470`) keyed by hashed `to_button_id`.
- **`register_button_click_handler`** (`0x98ef590` -> `0x9898528`): registers a `brstd::function` (vtable `0x140c4610`) onto `ScreenController+1432`.
- **Exact Python Callback Parameter Dictionaries**:
  1. **Touch/Button Event Callback (`0x990267c`, `off_140C48D8` slot 2)**:
     Calls Python method `callback(args_dict)` with dict keys:
     - `"#collection_name"`: `str` (from `PropertyBag`, default `""`)
     - `"#collection_index"`: `int` (from `PropertyBag`)
     - `"ButtonState"`: `int` (from `PropertyBag`: `0=up`, `1=down`, `2=cancel`/`out` — exact NetEase mapping)
     - `"ButtonStateNew"`: `int` (from `PropertyBag`)
     - `"TouchEvent"`: `int` (via `sub_1002810C`: `0=TouchUp`, `1=TouchDown`, `3=TouchCancel`, `4=TouchMove`, `5=TouchMoveIn`, `6=TouchMoveOut`, `7=TouchScreenExit`)
     - `"PrevButtonDownID"`: `str` (from `PropertyBag`, default `"-1"`)
     - `"TouchPosX"`: `float` (from `PropertyBag`)
     - `"TouchPosY"`: `float` (from `PropertyBag`)
     - `"TouchId"`: `int` (multi-touch pointer ID from `MiscData`)
     - `"ButtonPath"`: `str` (from `PropertyBag`)
  2. **Hover Event Callback (`0x99036d0`, `off_140C48F0` slot 2)**:
     Calls Python method `callback(args_dict)` with dict keys:
     - `"isHoverIn"`: `bool` (`True` for hover-in event `3`, `False` for hover-out event `4`)
     - `"PrevButtonDownID"`: `str` (default `"-1"`)
     - `"TouchPosX"`: `float` (**only present when `isHoverIn == True`**, `0x990396c..0x99039b4`!)
     - `"TouchPosY"`: `float` (**only present when `isHoverIn == True`**!)
     - `"ButtonPath"`: `str` (default `""`)
  3. **TextEdit Callback (`0x99049f8`, `off_140C4920` slot 2)**:
     - `"Mode"`: `str` (`"Finished"`, etc.)
     - `"Text"`: `str` (current text from `TextEditComponent`)
     - `"Finish"`: `bool`
     - `"CollectionIndex"`: `int`

---

## 3. `ToggleComponent` & `DropdownComponent`

### 3.1 `ToggleComponent`
- **Constructor**: `0x6f58064` | **Size**: `272` bytes | **Vtable**: `0x13ee5560` | **Component Bitmask**: `qword_14CF5208`
- **JSON Populate**: `_populateToggleComponent` (`0x6f84898`)

| Offset | Type | JSON Key / Field | Default | Verified At |
|---:|---|---|---|---|
| `+16..+24` | `weak_ptr<UIControl>` | `checked_control` | null | `0x6f84898`, `0x6f577d0` |
| `+32..+40` | `weak_ptr<UIControl>` | `unchecked_control` | null | `0x6f84898`, `0x6f577d0` |
| `+48..+56` | `weak_ptr<UIControl>` | `checked_hover_control` | null | `0x6f84898`, `0x6f577d0` |
| `+64..+72` | `weak_ptr<UIControl>` | `unchecked_hover_control` | null | `0x6f84898`, `0x6f577d0` |
| `+80..+88` | `weak_ptr<UIControl>` | `checked_locked_control` | null | `0x6f84898`, `0x6f577d0` |
| `+96..+104` | `weak_ptr<UIControl>` | `checked_locked_hover_control` | null | `0x6f84898`, `0x6f577d0` |
| `+112..+120` | `weak_ptr<UIControl>` | `unchecked_locked_control` | null | `0x6f84898`, `0x6f577d0` |
| `+128..+136` | `weak_ptr<UIControl>` | `unchecked_locked_hover_control` | null | `0x6f84898`, `0x6f577d0` |
| `+144` | `u8` bitfield | `0x01=mChecked`, `0x02=mHovered`, `0x04=radio_toggle_group`, `0x08=toggle_default_state`, `0x10=enable_directional_toggling` | `0` | `0x6f84898`, `0x6f577d0` |
| `+176` | `u32` | `toggle_name` hash | `0` | `0x6f84898` |
| `+180` | `u32` | `toggle_on_button` hash | `0` | `0x6f84898` |
| `+184` | `u32` | `toggle_off_button` hash | `0` | `0x6f84898` |
| `+188` | `i32` | `toggle_group_forced_index` (also written to `#toggle_group_forced_index`) | `-1` | `0x6f84898` |
| `+192` | `i32` | `toggle_group_default_selected` | `0` | `0x6f84898` |

**8-State Visual Selection (`_updateVisuals`, `0x6f577d0`)**:
1. First hides **all 8** state controls.
2. Computes selector bitmask `idx = ((2 * flags) & 4) | (8 * ((ctrl_flags & 0xC0) != 0xC0)) | (mChecked ? 2 : 1)`:

| `locked` (`&8`) | `hovered` (`&4`) | `checked` (`2`/`1`) | `idx` | Control Enabled |
|---|---|---|---:|---|
| `false` | `false` | `false` | `1` | `unchecked_control` (`+32`) |
| `false` | `false` | `true` | `2` | `checked_control` (`+16`) |
| `false` | `true` | `false` | `5` | `unchecked_hover_control` (`+64`) |
| `false` | `true` | `true` | `6` | `checked_hover_control` (`+48`) |
| `true` | `false` | `false` | `9` | `unchecked_locked_control` (`+112`) |
| `true` | `false` | `true` | `10` | `checked_locked_control` (`+80`) |
| `true` | `true` | `false` | `13` | `unchecked_locked_hover_control` (`+128`) |
| `true` | `true` | `true` | `14` | `checked_locked_hover_control` (`+96`) |

**Interactions & Radio Group Semantics**:
- **State Transition (`0x6f5841c`)**:
  1. Updates `flags & 0x01`, writes `#toggle_state` (`bool`) to owner's `PropertyBag`.
  2. Calls `_updateVisuals` (`0x6f577d0`).
  3. Dispatches `ScreenEvent` type `16` (`ToggleChanged`) to **sibling components on the same `UIControl`** via vtable `+40` (this is how `DropdownComponent` reacts!).
  4. Emits `ScreenEvent` type `16` to `ScreenView`/`ScreenController`.
  5. If `radio_toggle_group` (`flags & 0x04`) and new state is `true`: `0x6f585a4` walks the radio group and clears (`false`) every other `ToggleComponent` with matching `toggle_name` hash (`+176`). Note: clicking an already-checked radio toggle does **not** uncheck it.
- **Hover Toggle (`0x6f58210`)**: if `PropertyBag["#toggle_on_hover"] == true` and pointer enters hover, toggles state (or selects if radio group).
- **Directional Toggling (`0x6f5831c`)**: on Event `17` (`ControllerDirection`), requires `enable_directional_toggling` (`flags & 0x10`) and `|x| > 0.8f && |x| > |y|`; `x > 0.0f` sets `true`, `x <= 0.0f` sets `false` (unless `radio_toggle_group`).

### 3.2 `DropdownComponent`
- **Constructor**: `0x6fcd5e0` | **Size**: `56` bytes | **Vtable**: `0x13eead70` | **Component Bitmask**: `qword_14CF5340`
- **JSON Populate**: `_populateDropdownComponent` (`0x6f79658`)

| Offset | Type | JSON Key / Field | Verified At |
|---:|---|---|---|
| `+16` | `u32` | `dropdown_name` hash (must match sibling `ToggleComponent::toggle_name`) | `0x6f79658`, `0x6fcd788` |
| `+24..+32` | `weak_ptr<UIControl>` | `dropdown_content_control` | `0x6f79658`, `0x6f9d748` |
| `+40..+48` | `weak_ptr<UIControl>` | `dropdown_area` | `0x6f79658`, `0x6f9d948` |

**Sibling Event Handler (`0x6fcd788`, vtable slot 5 / `+40`)**:
- Fires when owner is **unlocked**, `event.type == 16` (`ToggleChanged`), `event.toggle_hash == dropdown_name`, and `event.new_state == true`.
- Calls `_updateDropdownPosition` (`0x6fcd828`):
  ```rust
  // 0x6fcd828: owner_y = owner.pos.y, content_h = content.size.y, area_y = area.pos.y, area_h = area.size.y
  let target_y = if content_h >= area_h {
      area_y + (area_h - content_h) * 0.5
  } else if owner_y + content_h > area_y + area_h {
      (area_y + area_h - content_h).max(area_y)
  } else {
      owner_y.max(area_y)
  };
  // Replaces content_ctrl's LayoutComponent Y-offset rule with single pixel value (target_y - owner_y),
  // marks layout dirty, and zeroes offset_delta.y.
  ```
- Closing / outside-dismiss is driven purely by the sibling `ToggleComponent`'s `toggle_off_button` / `button_mappings` and data bindings on `dropdown_content_control`'s `#visible` bound to `#toggle_state`.

---

## 4. `SliderComponent` & `SliderBoxComponent`

### 4.1 `SliderComponent`
- **JSON Populate**: `_populateSliderComponent` (`0x6f7dc78`) | **Size**: `248` bytes | **Vtable**: `0x13ee4ea8` | **Component Bitmask**: `qword_14CF5148`

| Offset | Type | JSON Key / Field | Default | Verified At |
|---:|---|---|---|---|
| `+16..+24` | `weak_ptr<UIControl>` | `slider_box_control` | null | `0x6f7dc78` |
| `+52` | `bool` | `mDragging` | `false` | `0x6f44da4` |
| `+53` | `bool` | `mDragLocked` (axis-lock acquired after `> 1.0px` main-axis move) | `false` | `0x6f44da4` |
| `+54` | `u8` | `slider_direction` (`0 = horizontal`, `1 = vertical`, `2 = uninitialized`) | `0` | `0x6f7dc78`, `0x6f4629c` |
| `+55` | `bool` | `slider_inverted` | `false` | `0x6f7dc78`, `0x6f4629c` |
| `+56` | `f32` | `mNormalizedValue` in `[0.0, 1.0]` | `0.0` | `0x6f4629c` |
| `+60` | `i32` | `mCurrentStep` | `0` | `0x6f4629c` |
| `+64` | `i32` | `slider_steps` (stepped mode enabled iff `slider_steps > 1`) | `1` | `0x6f7dc78` |
| `+68` | `f32` | `slider_speed` | `1.0` | `0x6f7dc78` |
| `+72` | `f32` | `slider_timeout` (gamepad step repeat delay) | **`0.25` if stepped else `0.0`** | `0x6f7dc78` |
| `+88` | `u8` bitfield | `0x01=stepped (steps>1)`, `0x02=hovered`, `0x04=slider_select_on_hover` | computed | `0x6f7dc78`, `0x6f452d8` |
| `+160..+168` | `weak_ptr<UIControl>` | `progress_control` | null | `0x6f7dc78`, `0x6f46d54` |
| `+176..+184` | `weak_ptr<UIControl>` | `progress_hover_control` | null | `0x6f7dc78`, `0x6f46d54` |
| `+192..+200` | `weak_ptr<UIControl>` | `background_control` | null | `0x6f7dc78`, `0x6f452d8` |
| `+208..+216` | `weak_ptr<UIControl>` | `background_hover_control` | null | `0x6f7dc78`, `0x6f452d8` |

### 4.2 Drag State Machine, Value Math & Progress Clip
- **Axis Drag Lock (`receive`, `0x6f44da4`)**:
  - On `slider_select_button` down: sets `mDragging = true`, `mDragLocked = false`, records start pointer pos.
  - On Event `7` (`PointerMove`) while `mDragging && !mDragLocked`:
    - Let `delta_main` = `dx` (horizontal) or `dy` (vertical), and `delta_cross` = the orthogonal delta.
    - If `|delta_cross| > 1.0f`: **aborts drag** (`mDragging = false`), allowing an enclosing `ScrollViewComponent` to take over!
    - Else if `|delta_main| <= 1.0f`: waits (does not move slider yet).
    - Else (`|delta_main| > 1.0f`): sets `mDragLocked = true` and invokes `_handleSliderMove`.
  - On `slider_select_button` up: clears `mDragging`, `mDragLocked`, emits `ScreenEvent` type `19` with `finished = true`.
- **Pointer-to-Value Math (`_handleSliderMove`, `0x6f4629c`)**:
  ```rust
  // 0x6f4629c: track_pos, track_size along main axis (X if dir==0, Y if dir==1)
  let clamped = pointer_main.clamp(track_pos, track_pos + track_size);
  let offset = clamped - (track_pos + track_size * 0.5);
  let mut norm = (offset / track_size) + 0.5;
  if slider_inverted { norm = 1.0 - norm; }
  if stepped {
      let max_idx = (slider_steps - 1) as f32;
      let step = (norm * max_idx + 0.5).floor().clamp(0.0, max_idx) as i32;
      m_current_step = step;
      m_normalized_value = (step as f32) / max_idx;
      property_bag["#slider_value"] = step as f32;
  } else {
      m_normalized_value = norm.clamp(0.0, 1.0);
      property_bag["#slider_value"] = m_normalized_value;
  }
  ```
- **Thumb Layout (`_updateLayout`, `0x6f44584`)**: positions `slider_box_control` centered at `(inverted ? 1.0 - norm : norm) * track_size`.
- **Progress Clip (`_updateProgress`, `0x6f46d54`)**: sets `SpriteComponent::mClipRatio` (`+468`) = **`1.0f - mNormalizedValue`** on **both** `progress_control` and `progress_hover_control`.
- **Controller Direction (`_handleControllerDirection`, `0x6f45160` & `_step`, `0x6f46024`)**: steps by ±1 on timeout (`slider_timeout`) in stepped mode, or adjusts continuous value by `deflection * slider_speed * dt`.
- **Event Emission (`_emitSliderEvent`, `0x6f46178`)**: emits `ScreenEvent` type **`19`** with `(slider_name_hash, collection_index, value, finished)`.
- **Hover Visuals (`_handleHover`, `0x6f452d8`)**: swaps `background_control`/`background_hover_control` and `progress_control`/`progress_hover_control`; if `slider_select_on_hover` (`flags & 4`), activates on hover.

### 4.3 `SliderBoxComponent`
- **Populate**: `_populateSliderBoxComponent` (`0x6f7ed98`) | **Size**: `104` bytes | **Vtable**: `0x13ee4e00` | **Component Bitmask**: `qword_14CF5130`
- **4 visual child controls** (`_updateVisuals`, `0x6f43c10`): `default_control`, `hover_control`, `locked_control`, `indent_control` (shown when slider thumb is actively pressed/indented).

---

## 5. `TextEditComponent`

- **JSON Populate**: `_populateTextEditComponent` (`0x6f83060`) | **Size**: `232` bytes | **Vtable**: `0x13ee5368` | **Component Bitmask**: `qword_14CF53B8`

| Offset | Type | JSON Key / Field | Default | Verified At |
|---:|---|---|---|---|
| `+16` | `i32` | `max_length` (constructor initializes `128`, but `_populateTextEditComponent` defaults missing key to **`0`**!) | `0` (populate) / `128` (ctor) | `0x6f83060` |
| `+20` | `bool` | `constrain_to_rect` | `false` | `0x6f83060`, `0x6f531c8` |
| `+21` | `bool` | `enabled_newline` | `false` | `0x6f83060`, `0x6f53414` |
| `+24` | `i32` | `text_type`: `0 = "ExtendedASCII"`, `1 = "IdentifierChars"`, `2 = "NumberChars"` | `0` | `0x6f83060`, `0x6f527c0` |
| `+112`, `+128` | `Color` (4×f32) | Saved normal text color (`TextComponent+276`) & `hover_text_color` | white | `0x6f51b4c`, `0x6f51c78` |
| `+144` | `bool` | `mHovered` | `false` | `0x6f51b4c` |
| `+145` | `bool` | `mOpenTextParam` | `false` | `0x6f83060` |
| `+168..+176` | `weak_ptr<UIControl>` | `text_control` | null | `0x6f83060`, `0x6f53648` |
| `+184..+192` | `weak_ptr<UIControl>` | `place_holder_control` | null | `0x6f83060`, `0x6f52e14` |
| `+224` | `u32` | `text_box_name` hash | `0` | `0x6f83060`, `0x6f52c04` |
| `+228` | `bool` | `can_be_deselected` (also bindable `#can_be_deselected`) | `true` | `0x6f83060`, `0x6fc8e60` |
| `+229` | `bool` | `mSelected` | `false` | `0x6f516b8`, `0x6f525a4` |
| `+231` | `bool` | `always_listening` (if `true` and visible, `ScreenView::_processTextInput` `0x74a3d90` auto-selects it when no box is selected!) | `false` | `0x6f83060`, `0x74a3d90` |

### 5.1 Selection, Hover & Placeholder Swapping
- **`receive` (`0x6f516b8`)**:
  - Selection (`_select`, `0x6f525a4`): sets `mSelected = true`, sets `UIControl+56` bit **`0x100`** (`#text_edit_selected` also updated in `PropertyBag`), hides `place_holder_control`, shows `text_control`, opens virtual keyboard (`_openVirtualKeyboard`, `0x6f527c0`, passing `text_type` `+24`, `max_length` `+16`, `enabled_newline` `+21` to `AppPlatform::showKeyboard`).
  - Deselection (`_deselect`, `0x6f52020`): respects `can_be_deselected` (`+228`), clears `mSelected` and bit `0x100`, calls `_setText` (`0x6f52e14`) which restores `place_holder_control` visibility **iff** text is empty (`len == 0`) and `!mSelected`.
  - Hover (`_onHoverEnter` `0x6f51b4c`, `_onHoverLeave` `0x6f51c78`): toggles hover child visual and swaps `TextComponent+276` color between saved normal color and hover color.
  - Event `21` (`EnabledChanged`): if control becomes disabled/locked, forces deselection.
  - Click inside selected box (`_handleSelectClickPos`, `0x6f5190c`): computes click caret offset within `text_control`.

### 5.2 Character Input Pipeline (`_processChar` `0x6f53414` & `ScreenView::_processTextInput` `0x74a3b9c`)
1. `ScreenView::_processTextInput` (`0x74a3b9c`):
   - Finds currently selected `TextEditComponent`; if none, scans for any visible `TextEditComponent` with `always_listening == true` (`0x74a3d90`) and selects it (`0x749f390`).
   - Drains the queued UTF-8 character deque (`ScreenView+1368..1400`), calling `TextEditComponent::_processChar` (`0x6f53414`) per character.
2. `_processChar` (`0x6f53414`) return codes:
   - **`0`**: control disabled/locked (ignored).
   - **`1`**: input is `'\n'` or `'\r'` AND `!enabled_newline` -> finishes editing (deselects and fires `TextEditChanged` with `finished` handling).
   - **`2`**: input is `'\b'` (`0x08`) -> pops last UTF-8 codepoint (using UTF-8 length helper `sub_EAE3610` / substring `sub_EAE360C`).
   - **`3`**: candidate text accepted by `_canFitText` (`0x6f531c8`) -> updates text.
   - **`4`**: rejected by `_canFitText` -> reverts keyboard buffer to accepted text.
3. `_canFitText` (`0x6f531c8`):
   - Checks `max_length == 0 || utf8_codepoint_len(candidate) <= max_length`.
   - If `constrain_to_rect == true` (`+20`), measures wrapped text height against `text_control` rect height and rejects if it overflows.
   - Note on `text_type` (`0=ExtendedASCII`, `1=IdentifierChars`, `2=NumberChars`): in `libminecraftpe.so`, `text_type` (`+24`) is passed to `AppPlatform::showKeyboard` (`0x6f527c0`) for OS/IME filtering; for headless parity, filter incoming characters by ASCII `0x20..=0x7E` (plus `\n` if `enabled_newline`) for `ExtendedASCII` (or allow UTF-8 as IME permits), `[A-Za-z0-9_]` for `IdentifierChars`, and `[0-9]` (plus `-`/`.` if needed) for `NumberChars` when simulating keyboard input.
4. Emits `ScreenEvent` type **`15`** (`TextEditChanged`) via `sub_74ACC7C` (`0x74acc7c`).

---

## 6. `ScrollViewComponent` & Scrollbar Controls

### 6.1 Layout, Defaults & Axis Detection
- **Constructor**: `0x6f3d654` | **Size**: `240` bytes | **Vtable**: `0x13ee4c08` | **Component Bitmask**: `qword_14CF50E8`
- **JSON Populate**: `_populateScrollViewComponent` (`0x6f7cf88`)
- **Orientation Detection (`0x6fda444`)**: `ScrollViewComponent` does **NOT** store its own orientation field! Instead, every scroll/layout method fetches `LayoutComponent` (`qword_14CF50D0`) on **`scrollbar_box`** (`+64`) and reads `*(u8*)(layout_comp + 380)` (`draggable`):
  - **`1`** = Horizontal scroll view
  - **`2`** = Vertical scroll view

| Offset | Type | JSON Key / Field | Default | Verified At |
|---:|---|---|---|---|
| `+16..+24` | `weak_ptr<UIControl>` | `scroll_view_port` | null | `0x6f7cf88` |
| `+32..+40` | `weak_ptr<UIControl>` | `scroll_content` | null | `0x6f7cf88` |
| `+48..+56` | `weak_ptr<UIControl>` | `scrollbar_track` | null | `0x6f7cf88` |
| `+64..+72` | `weak_ptr<UIControl>` | `scrollbar_box` (thumb) | null | `0x6f7cf88` |
| `+80..+88` | `weak_ptr<UIControl>` | `scroll_box_and_track_panel` | null | `0x6f7cf88` |
| `+96` | `u32` | `scrollbar_track_button` hash | `""` hash | `0x6f7cf88`, `0x6f3efcc` |
| `+100` | `u32` | `scrollbar_touch_button` hash | `""` hash | `0x6f7cf88`, `0x6f3efcc` |
| `+104` | `u32` | `"scrollbar.active"` hash | constant | `0x6f7d0c0`, `0x6f7d120` |
| `+108` | `u32` | `"scrollbar.released"` hash | constant | `0x6f7d0c8`, `0x6f7d12c` |
| `+112` | `u32` | `"scrollbar.hitBottom"` hash | constant | `0x6f7d0e8`, `0x6f7d150` |
| `+116` | `u8` | Touch/box button held state (`1 = down`) | `0` | `0x6f3efcc`, `0x6f3f56c` |
| `+117` | `u8` | `mDraggingThumb` (`1 = direct scrollbar_box drag`) | `0` | `0x6f3f56c`, `0x6f404bc` |
| `+120` | `f32` | Click-suppression drag distance threshold | **`5.0f`** | `0x6f3d670`, `0x6f3f13c` |
| `+124` | `f32` | `scroll_speed` | `1.0f` | `0x6f7cf88` |
| `+128` | `bool` | `gesture_control_enabled` (bindable `#gesture_control_enabled`) | `false` | `0x6f7cf88`, `0x6fc9508` |
| `+129` | `bool` | `always_handle_scrolling` | `false` | `0x6f7cf88` |
| `+130` | `bool` | `touch_mode` | `false` | `0x6f7cf88`, `0x6f4023c` |
| `+131` | `bool` | `allow_scroll_even_when_content_fits` | **`true`** | `0x6f7cf88`, `0x6f3f6c0` |
| `+132` | `bool` | `scrollbar_always_visible` | `false` | `0x6f7cf88`, `0x6f3ebbc` |
| `+133` | `bool` | `can_scroll` (bindable `#can_scroll`) | **`true`** | `0x6f7cf88`, `0x6fc8ac8` |
| `+144` | `f32` | Saved scroll position for save/restore (`-1.0f` unset) | `-1.0f` | `0x6f3d6ac`, `0x6f3e424` |
| `+152` | `f32` | Current scroll position `mScrollPos` | `0.0f` | `0x6f3dc54`, `0x6f40e64` |
| `+180` | `f32` | Physics target/current position | `0.0f` | `0x6f3dc58`, `0x6f41460` |
| `+184` | `f32` | Scroll velocity `px/s` | `0.0f` | `0x6f3dc60`, `0x6f41460` |
| `+188` | `f32` | Pending touch-drag target delta accumulator | `0.0f` | `0x6f3f864`, `0x6f41460` |
| `+192` | `bool` | `mIsTouchDragging` | `false` | `0x6f3efcc` |
| `+212` | `bool` | `mInertiaActive` | `false` | `0x6f3f134` |
| `+216` | `f32` | Accumulated `|delta|` during current touch gesture | `1.0f` (ctor) / `0.0f` (down) | `0x6f3d6e8`, `0x6f3f868` |
| `+220` | `bool` | `mScrollbarActive` | `false` | `0x6f3f128`, `0x6f40208` |
| `+224` | `f32` | Scrollbar fade/auto-hide alpha timer (`[0.0, 1.0]`) | `0.0f` | `0x6f40204`, `0x6f40ca8` |
| `+228` | `bool` | `jump_to_bottom_on_update` | `false` | `0x6f7d6a8` |
| `+232` | `f32` | Cached content main-axis extent | `0.0f` | `0x6f3eb20` |

### 6.2 Event Handling (`receive`, `0x6f3efcc`)
1. **Event `1` (`Button`)**:
   - `id == scrollbar_track_button` (`+96`): calls `sub_6F3F1E8` (track click jump):
     ```rust
     // 0x6f3f1e8
     let ratio = if track_size <= 0.5 { 1.0 } else { (pointer_main - track_pos) / track_size };
     let target = content_main * ratio - viewport_main * 0.5;
     set_scroll_pos(target); // 0x6f3da14 clamps to [0.0, max(0.0, content_main - viewport_main)]
     ```
   - `id == scrollbar_touch_button` (`+100`):
     - On down (`state == 1`): calls `sub_6F401D4` (wakes scrollbar alpha to `1.0` & sets `#scroll_bar_visible = true` if `touch_mode`); if not already dragging, zeroes velocity (`+184`), smoothing buffer (`+196..+212`), and `total_drag_distance` (`+216 = 0.0`); sets `mIsTouchDragging = true`; returns `1` (`Ignore` so child buttons also see press).
     - On up/cancel (`state == 0` / `2`): clears `mScrollbarActive = false`, if `mIsTouchDragging` sets `mInertiaActive = true`, clears `mIsTouchDragging = false`. **Critical click-suppression rule (`0x6f3f138..0x6f3f14c`)**: if `total_drag_distance (+216) > 5.0f (+120)`, returns **`0` (`Consume`)** to prevent child buttons from firing click after a scroll drag; otherwise returns **`1` (`Ignore`)**!
2. **Event `7` (`PointerMove`, `0x6f3f56c`)**:
   - Ignores if `!can_scroll` (`+133 == 0`) or button state `+116 != 1`.
   - If `content_height <= viewport_height` AND `!allow_scroll_even_when_content_fits` (`+131 == 0`): ignores.
   - If `mDraggingThumb` (`+117 == 1`): direct thumb drag (`0x6f404bc`):
     `new_pos = current_pos + (delta_pointer_main * content_main) / track_main` -> `setScrollPos`.
   - Else if `gesture_control_enabled` (`+128 != 0`):
     `drag_accum (+188) -= delta_main; total_drag_distance (+216) += delta_main.abs();`
3. **Event `12` (`LayoutFinished`)**: calls `_updateScrollbarSize` (`0x6f3e918`), `sub_6F3F93C`, `sub_6F3FAA4`.
4. **Event `13` (`ScrollRequest`, `0x6f3ff88`, wheel/scroll)**:
   - **Verified Engine Quirk (`0x6f4011c`)**: `static float sNegScrollSpeed = -this->mScrollSpeed;` (`dword_14CF54F0`, guarded by `__cxa_guard_acquire(&byte_14CF5508)`). The negated `scroll_speed` is cached in a **process-global static** on the very first scroll!
   - Computes `target_x = current_pos + delta.x` (horizontal does **not** multiply by `scroll_speed`), `target_y = current_pos + delta.y * sNegScrollSpeed` -> `setScrollPos`.
5. **Event `14` (`ScrollDirection`, `0x6f3fd9c`)**: `target = current_pos + event.delta_main` -> `setScrollPos`.
6. **Event `26` (`SaveRestoreScrollPos`, `0x6f3e3ec`)**: saves/restores `mLastScrollPos` (`+144`) in a map keyed by FNV-1a/hash of control path (`+148`).

### 6.3 Scroll Physics, Overscroll, 1/8px Quantization & Thumb Geometry
- **Physics Step (`0x6f41460`)**:
  - Clamps frame `dt = min(dt, 0.25f)`.
  - Uses a **50 ms (`0.05s`)** velocity averaging window during touch dragging.
  - Sub-steps physics in increments of **`dt_step <= 0.01f`**:
    - **While dragging**: critically damped spring-damper toward touch target: **`k = 1000.0`**, **`c = 63.245552`** (`2 * sqrt(1000)`).
    - **Released & inside `[0, max_scroll]`**: constant friction deceleration **`200.0 px/s²`** opposing velocity (clamps to 0 when crossing zero).
    - **Released & outside `[0, max_scroll]` (overscroll)**: critically damped return spring: **`k = 300.0`**, **`c = 34.641018`** (`2 * sqrt(300)`).
  - Velocity clamped to **`[-2000.0, +2000.0] px/s`**.
  - Position hard-clamped to **`[-overscroll_limit, max_scroll + overscroll_limit]`**, where:
    - `max_scroll = max(0.0f, content_main - viewport_main)`
    - `overscroll_limit = max(0.0f, viewport_main * 0.25f)` (`0x6f40e64`).
- **1/8px Quantization & Layout Sync (`0x6f40e64`)**:
  - Content offset is quantized to **1/8 pixel** (`0.125 px`) using ARM64 fixed-point conversion `vcvts_n_s32_f32(pos, 3)` (i.e. `trunc(pos * 8.0f) as i32 as f32 / 8.0f`).
  - **Thumb size (`0x6f3e918`)**:
    ```rust
    let ratio = if cached_content_main <= 0.0 { 1.0 }
                else { (viewport_main / content_main).clamp(0.1, 1.0) }; // min 10% of track!
    if ratio == 1.0 {
        bag["#scrollbar_hit_bottom"] = true;
        if !scrollbar_always_visible {
            hide(scroll_box_and_track_panel);
            bag["#scroll_bar_visible"] = false;
        }
    } else {
        show(scroll_box_and_track_panel);
        bag["#scroll_bar_visible"] = true;
        let thumb_size = track_size * ratio;
        if (scrollbar_box.flags_16 & 1) == 0 { // !mLockSizeByModSDK
            scrollbar_box.size[main_axis] = thumb_size;
        }
    }
    ```
  - **Thumb offset (`0x6f40e64`)**:
    ```rust
    let pos_ratio = if max_scroll <= 0.5 { 1.0 } else { quantized_pos / max_scroll };
    let thumb_offset = (track_size - thumb_size) * pos_ratio;
    ```
  - **PropertyBag Bindings**:
    - `#scrollbar_hit_bottom`: initialized `false` (`0x6f3d718`); set `true` when `ratio == 1.0` (`0x6f3ebbc`) or `quantized_pos >= content_h - viewport_h` (`0x6f40e64`) or `setScrollPos` hits bottom (`0x6f3dc50`).
    - `#scrolled_to_end`: initialized `true` (`0x6f3d760`); updated to `pos >= max_scroll` (`0x6f40e64`).
    - `#force_scroll_to_end`: if `true` in `PropertyBag`, snaps to `max_scroll` and resets `#force_scroll_to_end = false` (`0x6f40e64`).
    - `#scroll_bar_visible`: reflects track/box visibility (`0x6f3ec10`, `0x6f40314`, `0x6f40ca8`).

---

## 7. `FocusComponent`, `FocusContainerComponent` & `FocusManager`

### 7.1 `FocusComponent`
- **Constructor**: `0x6fcef68` | **Size**: `152` bytes | **Vtable**: `0x13eeaec0` | **Component Bitmask**: `qword_14CF51A8`
- **JSON Populate**: `_populateFocusComponent` (`0x6f76a14`)

| JSON Key | Type | Default | Direction Enum / Notes | Verified At |
|---|---|---|---|---|
| `default_focus_precedence` | `i32` | `0` | Higher wins; bindable `#default_focus_precedence` | `0x6f76b04`, `0x6fc920c` |
| `focus_enabled` | `bool` | `false` | Bindable `#focus_enabled` | `0x6f76b28` |
| `focus_wrap_enabled` | `bool` | `true` | Bindable `#focus_wrap_enabled` | `0x6f76b4c` |
| `focus_magnet_enabled` | `bool` | `false` | — | `0x6f76b70` |
| `focus_identifier` | `string` | `""` | Bindable `#focus_identifier` | `0x6f76ba0`, `0x6fca018` |
| `reset_on_focus_lost` | `bool` | `true` | — | `0x6f76bd8` |
| `focus_change_up` / `down` / `left` / `right` | `string` | `""` | Directions: `1=up`, `2=down`, `3=left`, `4=right`; bindable `#focus_change_*` | `0x6f76c08..0x6f76d14` |
| `focus_mapping` | `array<obj>` | `[]` | Array of `{focus_identifier, focus_change_up/down/left/right}`; blank explicit string logs parse error | `0x6f76d48..0x6f772bc` |

- **Post-Layout Focus Restoration (`0x6fcf958` -> `0x6fcf97c`, `0x6fcfafc` -> `0x6fcfb0c`)**:
  - On sibling Event `10` (`0x6fcf958`): if the currently focused control is within this component's subtree, caches its center point `(x + w * 0.5, y + h * 0.5)` at `this+28`, sets `*(this+144) |= 4`, and notifies `FocusManager` (`0x75181b8(mgr, 1)`).
  - On Event `12` (`LayoutFinished`, `0x6fcfb0c`): if `*(this+144) & 4` and focus needs restore (`0x75181d8`), restores focus nearest to the cached center point (`0x7518148`, `0x751818c`, `0x75181b8(mgr, 0)`) and clears bit `4`.

### 7.2 `FocusContainerComponent`
- **Component Bitmask**: `qword_14CF5418` (`0x6fcbeac`)
- **Navigation Modes (`0x6fcbf70`)**, configurable per direction (`1=up, 2=down, 3=left, 4=right`, bindable via `#focus_navigation_mode_*`):
  - `0` = `"none"` (or `""`) — free directional exit
  - `1` = `"contained"` — traps focus inside container
  - `2` = `"stop"` — blocks movement at container edge
  - `3` = `"custom"` — uses custom target identifier

### 7.3 `FocusManager` Rules
- **Default Focus Selection (`0x7515434`)**:
  1. Finds `max_prec = max(0, max over all focusable controls of default_focus_precedence)`.
  2. Collects all focusable controls where `default_focus_precedence == max_prec`.
  3. **Tie-break rule (`0x7515668`)**: chooses the control minimizing **`x + screen_width * y`** (strict top-to-bottom, left-to-right reading order).
- **Nearest-Control Re-Acquisition (`0x7515f00`)**:
  - Filters focusable controls that are visible (`sub_6F40C44`), enabled/focusable (`sub_6F65160`), and pass `InputComponent`'s clipping ancestor test (`0x6fd8804`).
  - Minimizes squared Euclidean distance `(x - ref_x)^2 + (y - ref_y)^2`, calling `setFocus` (`0x751581c` -> `0x751a23c`).
- **Container & History Fallback (`0x75163a8`, `0x7514568`)**:
  - When moving or losing focus, queries the active `FocusContainerComponent` (`0x6fd0bbc`) first; if null, scans the focus history stack backwards with wrap-around (`0x7514568`) for the most recent still-valid focusable control.
- **Gamepad Directional Movement & Scroll-on-Focus (`0x74a4814`, `0x74b457c`)**:
  - Left thumbstick (`stick == 0`) or D-pad compares `|x|` vs `|y|` against stick deadzone threshold (`ScreenView+616`) to pick direction `1..4` (`up/down/left/right`), triggers `FocusManager` move, and emits `ScreenEvent` type `14` (`ScrollDirection`) to any ancestor `ScrollViewComponent` if the newly focused control lies outside the viewport.

---

## 8. `DataBindingComponent` & Binding Expression Engine

### 8.1 Struct, 3-Bucket Routing & Enum Tables
- **Constructor**: `0x6fc7474` | **Size**: `96` bytes | **Component Bitmask**: `qword_14CF52F8`
- **JSON Populate**: `_populateDataBindingComponent` (`0x6f745dc`)
- **Entry size**: `224` bytes per binding (`0x6fe11b8`), stored across **3 distinct vectors**:

| Component Offset | Vector Purpose | Populated When (`0x6fe1188..0x6fe11e4`) | Executed By |
|---:|---|---|---|
| `+16` (`+0x10`) | **Pass 2 (Non-structural)** | `condition in {none(0), once(1), visible(4), visibility_changed(5)}` AND `!_isStructuralBinding` | `ScreenView::_bindData` Pass 2 (`0x74a1d28` -> `0x6fc83d4`) |
| `+40` (`+0x28`) | **Pass 1 (Structural)** | `condition in {none(0), once(1), visible(4), visibility_changed(5)}` AND `_isStructuralBinding == true` | `ScreenView::_bindData` Pass 1 (`0x74a1b3c` -> `0x6fc83cc`) |
| `+64` (`+0x40`) | **Per-Tick Continuous** | `condition in {always(2), always_when_visible(3)}` (`(cond & ~1) == 2`) | `ScreenView::_updateBindings` (`0x74a4c28` -> `0x6fc7f78`) |

**`_isStructuralBinding` (`0x6fcce8c`)**: returns `true` iff:
1. Owner has `GridComponent` (`qword_14CF5280`) AND target property equals `GridComponent::mGridDimensionBinding` (`+56`) OR FNV-1a == `0xc1e6da12` (`"#maximum_grid_items"`), **OR**
2. Owner has `FactoryComponent`/`CollectionComponent` (`qword_14CF5298`) AND target property FNV-1a == `0xd2db8f87` (`"#collection_length"`).

#### `binding_type` Enum (`0x7014334`)
| Value | JSON String | Notes |
|---:|---|---|
| `0` | `"none"` | Ignored |
| `1` | `"global"` | **Default** (when key missing or unrecognized); queries `ScreenController` global binding (`vtable+160`) |
| `2` | `"collection"` | Requires non-empty `binding_collection_name`; queries collection binding (`vtable+152`) when `collection_index >= 0` |
| `3` | `"collection_details"` | Binds `binding_collection_name` + `binding_collection_prefix` metadata (`0x6fc7968`) |
| `4` | `"view"` | Reads `source_control_name`'s `PropertyBag`, evaluates `source_property_name` expression, writes `target_property_name` |

#### `binding_condition` Enum (`0x7014008`) & Evaluation Gate (`0x6fc7f78`)
| Value | JSON String | Bucket | Execution Condition in `0x6fc7f78` |
|---:|---|---|---|
| `0` | `"none"` | Pass 1/2 | **Default**; runs unconditionally whenever its bucket runs |
| `1` | `"once"` | Pass 1/2 | Runs iff `entry.has_bound (+220) == 0` AND (`collection_name.empty()` OR `collection_index != -1`); then sets `+220 = 1` |
| `2` | `"always"` | Per-Tick (`+64`) | Runs every tick unconditionally |
| `3` | `"always_when_visible"` | Per-Tick (`+64`) | Runs every tick iff owner is visible (`sub_6F40A58(ctrl) == true`) |
| `4` | `"visible"` | Pass 1/2 | Runs during `_bindData` iff owner is visible |
| `5` | `"visibility_changed"` | Pass 1/2 | Runs iff `entry.prev_visible (+221) != is_visible`; updates `+221 = is_visible` |

#### View Binding Resolution Scope (`0x6f749e0..0x6f74c00`)
- `resolve_sibling_scope` (default `false`) and `resolve_ancestor_scope` (default `false`) are **mutually exclusive** (both `true` logs parse failure `0x6f75d10`).
- Scope enum passed to deferred control resolver (`0x6f74a80..0x6f74c00`):
  - `0`: Global/default child-or-tree lookup (when `source_control_name` non-empty and neither flag set)
  - `1`: **Self** (when `source_control_name` is empty — copies own control name)
  - `2`: **Sibling scope** (`resolve_sibling_scope: true`)
  - `3`: **Ancestor scope** (`resolve_ancestor_scope: true`)

### 8.2 Two-Pass `_bindData` & Frame Tick Order
Verified in `ScreenView::tick` (`0x74a360c`) -> `ScreenView::_updateLayoutAndBindings` (`0x74a0314`) -> `ScreenView::_bindData` (`0x74a1a58`) & `ScreenView::_updateBindings` (`0x74a4c28`):
1. `0x74a0314` loops while `treeDirty` (`sub_6F8E7A0`), `bindingsDirty` (`sub_6F8E7E4`), or layout flags (`2`/`4`) remain set:
   - Rebuilds collections/grids/factories (`0x74a823c`) if `treeDirty`.
   - Runs **`_bindData` (`0x74a1a58`)** if `bindingsDirty`:
     - **Pass 1 (`0x74a1b3c..0x74a1d18`)**: pre-order DFS over dirty subtrees; for each `DataBindingComponent` (skipping grid items whose parent `GridComponent` is still uninitialized via `0x74a4d30`), runs `+40` structural bindings (`0x6fc83cc`). If any binding marks `treeDirty` (`sub_6F8E7A0`), stops descending that branch and **skips Pass 2** so the enclosing `while` loop rebuilds collections/grids first!
     - **Pass 2 (`0x74a1d28..end`)**: runs only when `!treeDirty`; pre-order DFS running `+16` non-structural bindings (`0x6fc83d4`).
2. After `0x74a0314` converges, `ScreenView::tick` (`0x74a396c`) runs **`ScreenView::_updateBindings` (`0x74a4c28`)**, iterating `ScreenView+80..+88` (all controls with per-tick bindings) and calling `0x6fc7f78` on `+64` (`always` / `always_when_visible`).

### 8.3 Binding Expression Grammar, Lexer & Evaluator
- **Entry Parser**: `0x7014e80` (used for BOTH `binding_name` and `source_property_name`):
  - Leading `'$'` (`36`): resolves UI JSON variable via `sub_7006FB4` in a loop (variables can expand to another `$var`, an `(...)` expression, or a `#binding`).
  - Leading `'('` (`40`): invokes expression parser **`sub_700A9EC`** (`0x700a9ec`); if the expression has **zero `#` references** (`*((u8*)expr + 24) != 0`), it is **constant-folded at parse time** via `sub_7007B7C`!
  - Leading `'#'` (`35`): produces a single binding-property token via `sub_7006838`.
- **Token Classification (`0x7006838` -> `0x70069f4` -> `0x7006f2c`)**:
  Each token is **48 bytes**: `+0 u8 op`, `+1 u8 val_type` (`1=bool, 2=int, 3=float, 4=string, 5=Json::Value`), `+2 u8 kind` (`1=literal, 3=operator, 4=parenthesized subexpr, 5=#binding_ref`), `+8..+39` payload, `+40 i32 variant_idx` (`0=Json::Value, 1=subexpr_vec`).
  Classification priority in `0x70069f4`:
  1. Exact keywords `"and"` (`op=1`), `"or"` (`op=2`), `"not"` (`op=10`).
  2. Quoted string (`'...'` or `"..."` with `len >= 2` and matching delimiters): strips quotes -> `kind=1, type=4 (string)`.
  3. Starts with `'#'`: `kind=5 (#binding_ref)` (looked up in `PropertyBag` at eval time via `0x70078e4`; missing key yields `Json::nullValue`).
  4. Base-10 integer parse (`0x6bebc98`): `kind=1, type=2 (int)`.
  5. Float parse (`0x6bebe58`): `kind=1, type=3 (float)`.
  6. Bool parse (`0xeae4088`, `"true"`/`"false"`): `kind=1, type=1 (bool)`.
  7. Single-char operator (`0x7006f2c`): `'>'` (`3`), `'<'` (`4`), `'='` (`5`), `'+'` (`6`), `'-'` (`7`), `'*'` (`8`), `'/'` (`9`).
  8. Fallback: bare string literal (`kind=1, type=4`).

- **Complete Operator Table, Precedence & Type Coercions (`0x7007b7c` + `0x7008c30`)**:
  - **Parentheses `(...)`**: recursively evaluated first (`0x7007cbc`).
  - **Unary operators** (`+` op 6, `-` op 7, `not` op 10): eagerly reduced whenever at start of expression or immediately following another operator (`prev.kind == 3`, bitmask `0x4C0` at `0x7007e5c` & `0x7007f34`):
    - `not x`: `!as_bool(x)` -> `bool` (`0x70080f8`).
    - `-x`: if `float` -> `-as_float(x)` (`float`), else `-as_int(x)` (`int`) (`0x7007f80..0x70081d0`).
    - `+x`: if `float` -> `as_float(x)` (`float`), else `as_int(x)` (`int`) (`0x7008028..0x700825c`).
  - **Binary operators** (left-associative shift-reduce via `0x700849c..0x7008564` & `0x7008c30`):

| Op | Token | Prec | Exact Runtime Semantics & Coercions (`0x7008c30`) |
|---:|---|---:|---|
| `1` | `and` | `1` | `as_bool(L) && as_bool(R)` -> `bool` |
| `2` | `or` | `1` | `as_bool(L) \|\| as_bool(R)` -> `bool` |
| `3` | `>` | `2` | `str, str`: lexicographic `memcmp > 0`; one `str` & one non-`str`: **`as_bool(L) && !as_bool(R)`** (`0x70097e0`); else: `as_float(L) > as_float(R)` -> `bool` |
| `4` | `<` | `2` | `str, str`: lexicographic `memcmp < 0`; one `str` & one non-`str`: **`!as_bool(L) && as_bool(R)`** (`0x7009730`); else: `as_float(L) < as_float(R)` -> `bool` |
| `5` | `=` | `2` | `str, str`: exact byte+length match; one `str` & one non-`str`: **`!as_bool(L) && !as_bool(R)`** (`0x70091a4..0x70098f8`); either `bool`: `as_bool(L) == as_bool(R)`; else: `as_float(L) == as_float(R)` -> `bool` |
| `6` | `+` | `3` | `str + int` / `int + str`: `itoa(base 10)` + concat, **re-lexed through `0x7006838`**!; `str + any` / `any + str`: string concat, **re-lexed through `0x7006838`**!; either `float`: `as_float(L) + as_float(R)` (`float`); else: `as_int(L) + as_int(R)` (`int`) |
| `7` | `-` | `3` | `str - str`: **removes ALL non-overlapping occurrences** of `R` from `L` (`0x702c4c8`), re-lexed; non-`str` - `str`: **returns `L` unchanged** (`0x70096e4`); either `float`: `float` sub; else: `int` sub |
| `8` | `*` | `4` | `str * str`: if `L` matches `"%.<N>s"` (`0x702c738`), **prefix-truncates `R` to `N` bytes**, re-lexed; non-`str` * `str`: **returns `L` unchanged**; either `float`: `float` mul; else: `int` mul |
| `9` | `/` | `4` | `str / str`: **counts non-overlapping occurrences** of `R` in `L` (`0x702c858`) -> `int`!; non-`str` / `str`: returns `0.0f` (if `L` float) or `0` (`int`); divisor `as_float(R) == 0.0`: **returns `L` unchanged** (`0x70096e0`); either `float`: `float` div; else: signed `int` div |

> **Note**: Operators `!=`, `<=`, `>=`, `%`, `&&`, `||` do **NOT** exist in Bedrock's expression grammar (`0x70069f4`, `0x7006f2c`). Also notice the **re-lexing quirk** on string `+`/`-`/`*`: concatenating `'1' + '2'` produces an **integer** `12` because the result string is passed back through `sub_7006838` (`0x7009bb4`, `0x700957c`, `0x70090c8`)!

### 8.4 Target Property Application (`0x6fc83ec`, FNV-1a 32-bit Dispatch)
After writing the evaluated `Json::Value` into `UIControl`'s `PropertyBag`, `DataBindingComponent::_applyBoundProperty` (`0x6fc83ec`) hashes the target property name with **FNV-1a 32-bit** (`seed = 0x811c9dc5`, `prime = 0x01000193`) and applies it directly to target components:

| FNV-1a Hash | Target Property | Affected Component & Behavior (`0x6fc83ec`) |
|---:|---|---|
| `0x5a338454` | `#visible` | `UIControl` visibility (`0x6f434f4`, default `true`) |
| `0xa79a3c9f` | `#enabled` | `UIControl` enabled/locked flag |
| `0x46c12dca` | `#alpha` | `UIControl` alpha (`default 1.0f`) |
| `0x519966e5` | `#color` | `SpriteComponent` (`0x6f4b230`) AND `TextComponent` (`0x6f4fd18`) color (default `[1,1,1,1]`) |
| `0x1a8939d5` | `#offset` | `LayoutComponent` offset |
| `0x3c7cd832`, `0x3d7cd9c5` | `#size_binding_x`, `#size_binding_y` | `LayoutComponent+184` size rule (percentage/relative mode, `a2=1`) |
| `0xe22e4f66` | `#priority` | `LayoutComponent+376` (`i32`, default `0`) |
| `0x43227fe5` | `#texture` | `SpriteComponent` texture path |
| `0x4c2f578c` | `#texture_file_system` | `SpriteComponent` resource file system |
| `0xb49b00aa` | `#zip_folder` | `SpriteComponent` zip folder |
| `0x334101a9`, `0x9f904b8b` | `#uv`, `#uv_size` | `SpriteComponent` UV origin & UV size |
| `0x8a456694` | `#nineslice_size` | `SpriteComponent` nine-slice insets |
| `0x21592b48` | `#clip_ratio` | `SpriteComponent` clip ratio |
| `0x291b1ee6`, `0xb50e0905` | `#bilinear`, `#grayscale` | `SpriteComponent` sampling & grayscale flags |
| `0x9193d53c`, `0x5132f9ac`, `0x14097807` | `#font_type`, `#font_scale_factor`, `#text_alignment` | `TextComponent` font & alignment (`0x6f4f2c4`, etc.) |
| `0xc1e6da12` | `#maximum_grid_items` | `GridComponent+108` (also dynamic match against `GridComponent::mGridDimensionBinding` `+56`); forces `0x6fcb324` + layout dirty |
| `0xd2db8f87` | `#collection_length` | `FactoryComponent`/`CollectionComponent+16` (int or string array length); triggers `0x6fc5590` + layout dirty |
| `0x1c8f8e00`, `0xadf02c21` | `#toggle_state`, `#toggle_group_forced_index` | `ToggleComponent` state & forced group index |
| `0x7e2cd241`, `0x80e16853`, `0xcf2d3da3` | `#slider_value`, `#slider_steps`, `#slider_timeout` | `SliderComponent` value (`0x6f45dcc`), step count, repeat timeout (`0x6f45790`) |
| `0xa0957d43` | `#can_be_deselected` | `TextEditComponent` (`0x6f53728`, default `true`) |
| `0x80ef1fd5`, `0x8a453eec` | `#gesture_control_enabled`, `#can_scroll` | `ScrollViewComponent` (`0x6f41854`, `0x6f3d9b8`) |
| `0xc3987d4b`, `0xd22661b9` | `#modal`, `#always_handle_controller_direction` | `InputComponent+93`, `InputComponent+90` (`0x6fc90e8`) |
| `0x259d4320`, `0x3013bf4d`, `0x52ab770d`, `0x54ac3430` | `#focus_enabled`, `#focus_wrap_enabled`, `#default_focus_precedence`, `#focus_identifier` | `FocusComponent` properties |
| `0x9acc09cd`, `0xaecf0dec`, `0xf00cbb21`, `0xe72fe642` | `#focus_change_up`, `_down`, `_left`, `_right` | `FocusComponent` directional overrides |
| `0xa892fbbb`, `0x4442fe6e`, `0x70c08923`, `0x45cac9ac` | `#focus_navigation_mode_up`, `_down`, `_left`, `_right` | `FocusContainerComponent` navigation mode (`0x6fcbf70`) |

**Additional 8 Verified Hash Cases (Exact Side-Effects in `0x6fc83ec`)**:
- `0x5a66c6c5`: `GridComponent+16..+20` (`[cols, rows]` int array -> `sub_6FCB324`, same path as `mGridDimensionBinding` for fixed `#grid_dimensions` / grid size override).
- `0x8feb27ef` & `0xf8a28f2a`: `LayoutComponent+184` size rule X/Y with pixel/absolute axis mode (`a3=0` at `0x6fc96a8`, pair to `#size_binding_x`/`#size_binding_y`).
- `0x01821c87`: `UIControl` boolean toggle (`0x6f64fe4` / `0x6f64ff0`, default `true`, e.g. `clips_children`/`propagate_alpha` flag).
- `0xd69dd336` & `0xd79dd4c9` (1-byte `'x'`/`'y'` FNV-1a pair): component getter `0x6fccb9c` X/Y float pair.
- `0xea4ceef5`: `AnimationComponent` (`0x6fcb6ac`): if `int(val) >= 1`, triggers `sub_EAE4004`.
- `0xee696d78`: `SelectionWheelComponent` (`0x6fccd60`): updates selected slice index (`0x6f42904`/`0x6f4290c`).
