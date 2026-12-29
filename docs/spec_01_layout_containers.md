# Spec 01 — Core Control Tree, Layout Solver, and Container Components

> Implementation-ready white-box specification reverse-engineered directly from Minecraft Bedrock NetEase 3.11 (`libminecraftpe.so`, ARM64, imagebase = `0x0`).
> Every struct offset, bitflag, enum value, formula, tie-break rule, and edge case cites its verified binary address.

---

## 1. `UIControl` Architecture & Struct Layout

### 1.1 Memory Layout & Core Fields

Verified across `UIControl::calculateGlobalPosition` (`0x6f64270`), `UIControl::setPosition` (`0x6f6436c`), `UIControl::setCachedPositionDirty` (`0x6f643a8`), `UIControl::setSize` (`0x6f41834`), `UIControl::setMinSize` (`0x6f643f8`), `UIControl::setMaxSize` (`0x6f6440c`), `UIControl::getZOrder` (`0x6f64420`), `UIControlFactory::_populateControl` (`0x6f6a138`), and `UIControlFactory::_populateCommonProperties` (`0x6f6dbbc`).

| Offset | Size | Type | Field / Semantics | Verification Address |
|---|---|---|---|---|
| `+0x00` | 16 | `std::weak_ptr<UIControl>` | `std::enable_shared_from_this<UIControl>` control block | `0x6f6df00`, `0x6fd35b8` |
| `+0x10` | 1 | `uint8_t` | **ModSDK size lock** (bit 0): when `(& 1) != 0`, `UIControl::setSize` becomes a no-op | `0x6f41838` |
| `+0x11` | 1 | `uint8_t` | **ModSDK position lock** (bit 0): when `(& 1) != 0`, `UIControl::setPosition` becomes a no-op | `0x6f64390` |
| `+0x20` | 16 | `std::weak_ptr<...>` | Layout proxy / ancestor weak reference checked by `sub_6F62960` (`+0x28` ctrl block) | `0x6f62980` |
| `+0x30` | 8 | `Vec2` (`float[2]`) | `mCachedGlobalPosition` (`x, y` in logical screen coordinates) | `0x6f642d0`, `0x6f64310` |
| `+0x38` | 4 | `uint32_t` | `mFlags` bitfield (see §1.2) | `0x6f6430c`, `0x6f6dc4c` |
| `+0x40` | 24 | `std::string` | `mName` (libc++ SSO; fallback `"{ui_control}"` when JSON control has no name) | `0x6f6a2a8` |
| `+0x58` | 8 | `Vec2` (`float[2]`) | `mPosition` (local position relative to parent top-left) | `0x6f64304`, `0x6f64398` |
| `+0x60` | 8 | `Vec2` (`float[2]`) | `mSize` (`width, height`) | `0x6f41844` |
| `+0x68` | 8 | `Vec2` (`float[2]`) | `mMinSize` (`minWidth, minHeight`) | `0x6f643fc` |
| `+0x70` | 8 | `Vec2` (`float[2]`) | `mMaxSize` (`maxWidth, maxHeight`) | `0x6f64410` |
| `+0x78` | 4 | `float` | `mAlpha` (default `1.0f`; parsed via `sub_6F6E0AC`) | `0x6f6dcc8` |
| `+0x7c` | 4 | `int32_t` | `mZOrder` (default `0`; set to `-1` for `screen` controls, type case `11`) | `0x6f64424`, `0x6f6a71c` |
| `+0x80` | 4 | `int32_t` | `mLayer` (default `0`; parsed from `"layer"`) | `0x6f6dc98` |
| `+0x84` | 8 | `Vec2` (`float[2]`) | `mClipOffset` (parsed from `"clip_offset"`, default `(0, 0)`) | `0x6f6dd54` |
| `+0x8c` | 4 | `uint32_t` | `mClipStateChangeEventId` (hashed string from `"clip_state_change_event"`) | `0x6f6dec4` |
| `+0xa0` | 16 | `std::weak_ptr<UIControl>` | `mParent` (`ptr` at `+0xa0`, `shared_weak_count*` at `+0xa8`) | `0x6f6429c`, `0x6f642b0` |
| `+0xb0` | 24 | `std::vector<std::shared_ptr<UIControl>>` | `mChildren` (`begin` at `+0xb0`, `end` at `+0xb8`, `cap` at `+0xc0`; 16B stride) | `0x6f643b4`, `0x6f4039c` |
| `+0xc8` | 8 | `uint64_t` | `mComponentMask` (1 bit per attached `UIComponent` type) | `0x6f7bb2c`, `0x6f8bd28` |
| `+0xd0` | 24 | `std::vector<std::unique_ptr<UIComponent>>` | `mComponents` (dense sorted-by-bit-index pointer array; 8B stride) | `0x6f7bb60`, `0x6f8bd48` |
| `+0xe8` | 24 | `std::vector<UIComponent*>` | Renderable / tickable component fast-list #1 (populated if vtable `+0x60` returns true) | `0x6f8bd84` |
| `+0x100` | 24 | `std::vector<UIComponent*>` | Fast-list #2 (populated if vtable `+0x68` returns true) | `0x6f8bde0` |

### 1.2 `UIControl::mFlags` Bitfield (`+0x38`)

| Bit | Mask | Byte/Bit | Meaning | Default | Verification |
|---|---|---|---|---|---|
| 0 | `0x0001` | `+0x38` bit 0 | `cachedPositionDirty` — triggers lazy recomputation in `calculateGlobalPosition` | `1` on move | `0x6f642c4`, `0x6f6430c`, `0x6f643c8` |
| 2 | `0x0004` | `+0x38` bit 2 | `visible` — parsed from `"visible"` | `1` (`true`) | `0x6f6dc40` |
| 9 | `0x0200` | `+0x39` bit 1 | `clips_children` — parsed from `"clips_children"` | `0` (`false`) | `0x6f6dd30` |
| 10 | `0x0400` | `+0x39` bit 2 | `allow_clipping` — parsed from `"allow_clipping"` | **Inherited from parent**, or `1` if root (`v7 == 0 \|\| (parent->+0x39 & 4)`) | `0x6f6dd60`, `0x6f6dd8c` |
| 12 | `0x1000` | `+0x39` bit 4 | `enable_scissor_test` — parsed from `"enable_scissor_test"` | `0` (`false`) | `0x6f6ddb0` |
| 14 | `0x4000` | `+0x39` bit 6 | `propagate_alpha` — parsed from `"propagate_alpha"` | `0` (`false`) | `0x6f6dcfc` |

> **Implementation note (`allow_clipping` inheritance):** Unlike `clips_children` (which always defaults to `false`), `allow_clipping` defaults to `parent.allow_clipping` when a parent exists and `true` only at the root (`0x6f6dd60`). Setting `"allow_clipping": false` on a container automatically makes all descendants default to `allow_clipping = false` unless explicitly overridden.

### 1.3 Dense Component Bitmask Lookup

Every `UIComponent` subclass lazily allocates a unique global bit index `id` via `atomic_fetch_add(&unk_14CF4FD8, 1)` under a `__cxa_guard` and caches `mask = 1ULL << id` (e.g., `LayoutComponent` -> `qword_14CF50D0` at `0x6f7bf28`; `GridComponent` -> `qword_14CF5280` at `0x6f7a208`; `GridItemComponent` -> `qword_14CF51D8` at `0x6f7a8c0`; `StackPanelComponent` -> `qword_14CF53A0` at `0x6f80edc`; `CollectionComponent` -> `qword_14CF5298` at `0x6f6ee70`; `FactoryComponent` -> `qword_14CF50B8` at `0x6f76824`; `DataBindingComponent` -> `qword_14CF52F8` at `0x6f7a904`).

Lookup algorithm (`0x6f7bb2c..0x6f7bb64`, helper `sub_6F68218`):
```rust
fn get_component<T>(&self, bit: u64) -> Option<&T> {
    if (self.component_mask & bit) == 0 {
        return None;
    }
    let idx = (self.component_mask & (bit - 1)).count_ones() as usize;
    self.components.get(idx).and_then(|c| c.downcast_ref::<T>())
}
```
The dense array stays ordered by bit index using ARM64 NEON `vcnt_s8` + `vaddlv_u8` (`popcount`), giving $O(1)$ component access with minimal memory footprint.

### 1.4 Global Position Caching, Dirty Propagation, and ModSDK Locks

1. **`UIControl::setPosition(pos)` (`0x6f6436c`)**:
   - Checks `(*(uint8_t*)(this + 0x11) & 1) == 0` (ModSDK position lock).
   - Checks exact float inequality `mPosition.x != pos.x || mPosition.y != pos.y`.
   - If changed, writes `mPosition = pos` and calls `setCachedPositionDirty()` (`0x6f643a8`).
2. **`UIControl::setCachedPositionDirty()` (`0x6f643a8`)**:
   - Sets bit 0 of `mFlags` (`+0x38`).
   - Iterates `mChildren`: for each child whose `cachedPositionDirty` bit is currently `0`, recurses. Already-dirty subtrees are pruned immediately.
3. **`UIControl::calculateGlobalPosition()` (`0x6f64270`)**:
   - Starts with `parentGlobal = (0.0f, 0.0f)`.
   - Locks `mParent` (`+0xa0/+0xa8`). If non-null: if `(parent->mFlags & 1) != 0`, recursively calls `parent->calculateGlobalPosition()`, then reads `parentGlobal = parent->mCachedGlobalPosition`.
   - Computes `mCachedGlobalPosition = mPosition + parentGlobal` (`vadd_f32`), clears `mFlags &= ~1u`.
4. **`UIControl::setSize(size)` (`0x6f41834`)**:
   - Checks `(*(uint8_t*)(this + 0x10) & 1) == 0` (ModSDK size lock). If unlocked, writes `mSize = size` (`+0x60/+0x64`).
   - Note: `setSize` does **not** itself set `cachedPositionDirty`; layout variable commitment updates positions separately.

### 1.5 Layout Proxy Ancestor Resolution (`sub_6F62960`)

Used by `LayoutRule::addTerms` (`0x7530094`, `0x75303a0`) when resolving parent-percentage `%` terms (`x%`, `y%`). If a control has an ancestor with the `LayoutProxyComponent` (bitmask `qword_14CF5238`, attached automatically to `auto_expand` grids at `0x6f7a110`), `sub_6F62960` walks upward via `mParent` to find the layout proxy target rather than using the immediate parent blindly (`0x6f62960..0x6f62c68`).

---

## 2. `VisualTree` Dirty Bits & `ScreenView` Update Loop

### 2.1 `VisualTree` Dirty State Layout

Verified in `sub_6F8E7A0`, `sub_6F8E7E4`, `sub_6F8E810`, `sub_6F8E834`, `sub_6F8E84C`, `sub_6F8DA24`, and `ScreenView::_updateVisualTree` (`0x74a0314`).

| Offset on `VisualTree` | Type | Purpose | Verification |
|---|---|---|---|
| `+0x08` | `std::shared_ptr<UIControl>` | `mRootControl` (returned by `sub_6F8DA24`) | `0x6f8da24` |
| `+0x40` | `uint32_t` | `mDirtyFlags` bitmask (bits `1, 2, 4, 8, 16`) | `0x6f8e81c`, `0x6f8e83c` |
| `+0x44` | `uint8_t` | `mForceUpdate` flag (set by `sub_6F8E84C`) | `0x6f8e84c` |
| `+0x68..+0x70` | `vector<...>` | Dirty layout controls list #1 (checked in `layoutVarsDirty`) | `0x6f8e7a8` |
| `+0x80..+0x88` | `vector<...>` | Dirty layout controls list #2 (checked in `layoutVarsDirty`) | `0x6f8e7d0` |
| `+0x98..+0xa0` | `vector<...>` | Dirty layout controls list #3 (checked in `layoutVarsDirty`) | `0x6f8e7bc` |
| `+0xb0..+0xb8` | `vector<...>` | Dirty binding controls list (checked in `bindingsDirty`) | `0x6f8e7f0` |
| `+0xc8` | `uint8_t` | `mAllLayoutVarsDirty` boolean | `0x6f8e7dc` |
| `+0xc9` | `uint8_t` | `mAllBindingsDirty` boolean | `0x6f8e7f0` |

**Dirty bit meanings (`VisualTree + 0x40`, verified across `0x6f8e818`, `0x74a0380..0x74a08f0`, `0x7500100..0x750011c`):**

| Bit | Value | Constant / Semantic | Triggered By / Cleared By |
|---|---|---|---|
| Bit 0 | `1` (`0x01`) | `TreeStructureDirty` / `ControlsDirty` | Adding/removing controls (e.g., Factory create/destroy at `0x7500100`), `setDirty(true)` sets `7 = 1\|2\|4` (`0x6f8e818`). Triggers `VisualTree::vtable+96` (`0x74a039c`, `0x74a04f0`, `0x74a06a4`). |
| Bit 1 | `2` (`0x02`) | `FocusOrInputTreeDirty` | Set by `setDirty(true)`. If focused control unchanged, triggers focus refresh `sub_74AE9AC` (`0x74a0440..0x74a0498`). |
| Bit 2 | `4` (`0x04`) | `LayoutDirty` | Set by `setDirty(true)` or variable invalidation. Runs `LayoutManager::processLayout` (`sub_752D630`) at `0x74a05ac`; when `sub_752D630` returns `0` (or completes), clears bit `4` and sets bit `8` (`0x74a05b8..0x74a05cc`)! |
| Bit 3 | `8` (`0x08`) | `PostLayoutCommitDirty` | Set right after layout finishes (`0x74a05cc`). After convergence loop exits, clears bit `8` and runs `sub_6F658CC` over registered controls at `a1 + 128..136` (`0x74a06d8..0x74a06f4`), then emits `ScreenEvent(12)`! |
| Bit 4 | `16` (`0x10`) | `FocusResetOrFactoryRebuilt` | Set by `FactoryComponent` create when screen active (`0x750011c`). After convergence loop, invokes focus reset (`sub_7515434`, `sub_74A27EC`, `sub_74B5730`) at `0x74a0714`, `0x74a0840..0x74a0868`. |

**Dirty predicates:**
- `isLayoutVarsDirty()` (`sub_6F8E7A0`): returns `true` if any of the 3 dirty-control vectors (`+0x68`, `+0x98`, `+0x80`) is non-empty OR `mAllLayoutVarsDirty` (`+0xc8`) is non-zero.
- `isBindingsDirty()` (`sub_6F8E7E4`): returns `true` if dirty-binding vector (`+0xb0`) is non-empty OR `mAllBindingsDirty` (`+0xc9`) is non-zero.
- `setAllDirty(bool b)` (`sub_6F8E810`): writes `mDirtyFlags = b ? 7 : 0` (bits `1 | 2 | 4`).
- `clearDirtyBit(int mask)` (`sub_6F8E834`): `mDirtyFlags &= ~mask`.

### 2.2 `ScreenView::_updateVisualTree` Convergence Loop (`0x74a0314`)

Entry guard: returns immediately if `VisualTree::vtable+16()` (`isDirty()`) is false (`0x74a0358`).
Pre-loop: if bit `1` is set, clears bit `1` and calls `VisualTree::vtable+96()` (`0x74a0380..0x74a039c`).

Then executes the fixed-point convergence loop (`0x74a0400..0x74a06a4`):
```text
while layoutVarsDirty() || bindingsDirty() || hasDirtyBit(2) || hasDirtyBit(4):
    1. If layoutVarsDirty():
         v7 |= _updateLayoutVariables(0)                 // sub_74A823C (0x74a041c)
    2. If hasDirtyBit(2):
         clearDirtyBit(2)
         if currentFocusedControl == initialFocusedControl:
             sub_74AE9AC(this, ...)                      // refresh focus (0x74a0498)
    3. If hasDirtyBit(1):
         clearDirtyBit(1); VisualTree::vtable+96()       // rebuild flat lists (0x74a04f0)
    4. If bindingsDirty():
         _updateBindings(forceAll=a3)                    // sub_74A1A58 (0x74a050c)
    5. Inner layout-binding settle loop (0x74a0518..0x74a054c):
         while layoutVarsDirty():
             v7 |= _updateLayoutVariables(0)             // sub_74A823C
             _updateBindings(forceAll=a3)                // sub_74A1A58
    6. Pre-layout text/content pass over list at a1+272..280 (0x74a0554..0x74a0580):
         for each ctrl: sub_6F688A4(ctrl, sub_74C391C, &uiContext)
    7. Layout solve (0x74a05ac..0x74a05cc):
         if hasDirtyBit(4) && LayoutManager::processLayout(a1+496, visualTree, ...) == 0:
             clearDirtyBit(4)
             setDirtyBit(8)                              // VisualTree::vtable+40(8)
    8. Post-layout text/content pass over list at a1+272..280 (0x74a05d0..0x74a05fc):
         for each ctrl: sub_6F688A4(ctrl, sub_74C391C, &uiContext)
    9. Early-exit guard (0x74a0614..0x74a0670):
         wasDirty1OrLayout = hasDirtyBit(1) || layoutVarsDirty()
         if v7 != 0:
             sub_74A27EC(this, a2, 0, 1, 0)
             if !wasDirty1OrLayout && (hasDirtyBit(1) || layoutVarsDirty()):
                 break                                   // prevents infinite re-dirty oscillation
   10. If hasDirtyBit(1):
         clearDirtyBit(1); VisualTree::vtable+96()
   11. sub_74B4DF0(this, 0)                              // incremental tick/finalize
```

**Post-loop finalization (`0x74a06d8..0x74a0904`):**
1. If bit `8` is set: clear bit `8` and run `sub_6F658CC` on every control in `a1+128..136`, OR-ing return values into `v31` (`0x74a06d8..0x74a06f4`).
2. Save `hadBit16 = hasDirtyBit(16)` (`0x74a0714`), clear all dirty flags via `sub_6F8E810(vt, 0)` (`0x74a072c`).
3. If `v31 == 0` (`0x74a0730..0x74a07a8`):
   - Refreshes cached control lists (`a1+176`, `a1+128`, `a1+320`) via `sub_74B55B8`.
   - Constructs a `ScreenEvent` with `eventType = 12` (`ScreenEventType::LayoutChanged`, `LODWORD(v50) = 12` at `0x74a0784`) and dispatches it via `sub_74A5ED0` (`0x74a07a8`)!
4. Else (`v31 != 0`): calls `sub_74B50B8` (`0x74a0738`).
5. If `hadBit16`: resets focus (`sub_7515434`, `sub_74A27EC`, `sub_74B5730`).
6. Calls `sub_74B4DF0(this, 1)` and finalizes focus state (`0x74a0874..0x74a0904`).

### 2.3 `ScreenView::forceUpdate` (`0x74a2260`, called by ModSDK `UpdateScreen(True)`)

1. Sets `*(uint8_t*)(this + 1411) = 1`, notifies screen controller (`vtable+64`), runs `sub_74A0080`, and sets `VisualTree::mForceUpdate = 1` (`sub_6F8E84C(vt, 1)` at `0x74a22b8`).
2. Advances animations using `std::chrono::steady_clock::now()` nanosecond delta (`dt = ns * 1e-9f`, `dt^2`) via `sub_73F6C20` (`0x74a22c4..0x74a231c`). If any animation mutated layout, marks `VisualTree::vtable+72()` (`0x74a2334`). Appends emitted animation events into the deque at `this+1200`.
3. Calls `_updateVisualTree(this, a2=1, a3=0)` (`sub_74A0314` at `0x74a245c`).
4. If input mode == `3` (controller/gamepad) and screen state requires focus rebuild, resets focus and calls `_updateVisualTree(this, 1, 0)` a second time (`0x74a24c4..0x74a2520`).
5. Marks dirty bit `1` for next frame and marks screen initialized (`this+1412 = 1`, `this+1177 = 1` at `0x74a2570..0x74a2584`).

---

## 3. `LayoutComponent` Struct & Size/Offset Expression Grammar

### 3.1 `LayoutComponent` Memory Layout (`sizeof = 392 = 0x188` bytes)

Verified from `LayoutComponent::LayoutComponent` (`0x6fd9134`), `UIControlFactory::_populateLayoutComponent` (`0x6f7baa0`), `LayoutComponent::getVariable` (`0x6fcdd58`), `LayoutComponent::setOffsetDelta` (`0x6fcde30`), and `LayoutComponent::receive` (`0x6fda91c`).

| Offset | Size | Type | Field | Default (`0x6fd9134`) |
|---|---|---|---|---|
| `+0x00` | 8 | `void*` | vtable `0x13eeb3f8` | `0x13eeb3f8` |
| `+0x08` | 8 | `UIControl*` | `mOwner` | `owner` |
| `+0x18` | 16 | `std::weak_ptr<LayoutVariables>` | `mLayoutVariables` | `nullptr` |
| `+0x28` | 88 | `std::unique_ptr<LayoutVariable>[11]` | `mVariables[0..10]` (lazily allocated, `80B` each, `0x6fcdd98`) | all `nullptr` |
| `+0x80` | 56 | `LayoutOffset` | `mOffset` (`x` terms `+0x80`, `y` terms `+0x98`, modes `+0xb0/+0xb4`) | empty, modes `0` |
| `+0xb8` | 56 | `LayoutSize` | `mSize` (`w` terms `+0xb8`, `h` terms `+0xd0`, modes `+0xe8/+0xec`) | empty, modes `0` |
| `+0xf0` | 56 | `LayoutSize` | `mMinSize` (`w` terms `+0xf0`, `h` terms `+0x108`, modes `+0x120/+0x124`) | empty, modes `0` |
| `+0x128` | 56 | `LayoutSize` | `mMaxSize` (`w` terms `+0x128`, `h` terms `+0x140`, modes `+0x158/+0x15c`) | empty, modes `0` |
| `+0x160` | 8 | `Vec2` | `mOffsetDelta` (accumulated drag/cursor/slider delta) | `(0.0, 0.0)` |
| `+0x168` | 8 | `Vec2` | Auxiliary position cache | `(0.0, 0.0)` |
| `+0x170` | 8 | `Vec2` | `mDragStartPointerPos` (saved on button down when draggable, `0x6fdab48`) | `(0.0, 0.0)` |
| `+0x178` | 4 | `int32_t` | `mPriority` (`"priority"`, `0x6f7be6c`) | `0` |
| `+0x17c` | 1 | `uint8_t` | `mDraggable` (`"draggable"`, `0x7013570`) | `0` (`not_draggable`) |
| `+0x17d` | 1 | `uint8_t` | `mAnchorFrom` (`"anchor_from"`, `0x7010a14`) | `4` (`center`, word `0x0404` at `+0x17d`) |
| `+0x17e` | 1 | `uint8_t` | `mAnchorTo` (`"anchor_to"`, `0x7010a14`) | `4` (`center`) |
| `+0x17f` | 1 | `uint8_t` | `mPriorityRule` (`"priority_rule"`, `0x7013858`) | `0` (`default`) |
| `+0x180` | 2 | `uint16_t` | `mFlags` (see table below) | `(old & 0xFE00) \| 0x0010` |

**`LayoutComponent::mFlags` (`+0x180`):**

| Bit | Mask | Field | Verification |
|---|---|---|---|
| 0 | `0x0001` | `isDragging` (active pointer drag state) | `0x6fdab38`, `0x6fdad08` |
| 1 | `0x0002` | `contained` (`"contained"`, clamps `mOffsetDelta` inside parent) | `0x6f7bbcc`, `0x6fcde5c` |
| 2 | `0x0004` | `follows_cursor` (`"follows_cursor"`, moves center to pointer on hover event 7) | `0x6f7bc14`, `0x6fdabcc` |
| 3 | `0x0008` | `follows_cursor_inside_parent` (`"follows_cursor_inside_parent"`) | `0x6f7bc38` |
| 4 | `0x0010` | `visibleInitialized` (controls whether invisible child participates in fill/layout) | `0x6fd99a8`, `0x6fd9fd0`, `0x6fda008` |
| 5 | `0x0020` | `inherit_max_sibling_width` (`"inherit_max_sibling_width"`) | `0x6f7be24`, `0x743dad4` |
| 6 | `0x0040` | `inherit_max_sibling_height` (`"inherit_max_sibling_height"`) | `0x6f7be48`, `0x6f7be54` |
| 7 | `0x0080` | `mDelayLayout` (skips `LayoutComponent::initialize`, set on recycled grid items) | `0x6fd9944`, `0x6fd40c4` |
| 8 | `0x0100` | `mVariablesInitialized` (prevents re-running full `initializeVariables`, only re-marks dirty) | `0x6fda048`, `0x6fda110` |

> **Verified note on `follow_edges` & `use_anchored_offset`:** Neither `"follow_edges"` nor `"use_anchored_offset"` is parsed in `_populateLayoutComponent` (`0x6f7baa0`) or `_populateCommonProperties` (`0x6f6dbbc`) in NetEase 3.11. The cursor-following properties are strictly `"follows_cursor"` and `"follows_cursor_inside_parent"`.

### 3.2 Anchor, Draggable, and Priority Rule Enums

**Anchor enum (`sub_7010A14`, default = `4`):**

| Value | JSON String | Horizontal Factor ($f_x$) | Vertical Factor ($f_y$) | Bitmask Verification (`0x7530a78..0x7530ac4`) |
|---|---|---|---|---|
| `0` | `"top_left"` | `0.0` | `0.0` | X: `(1<<0) & 0x49 != 0`; Y: `0 <= 2` |
| `1` | `"top_middle"` | `0.5` | `0.0` | X: `(1<<1) & 0x92 != 0`; Y: `1 <= 2` |
| `2` | `"top_right"` | `1.0` | `0.0` | X: neither; Y: `2 <= 2` |
| `3` | `"left_middle"` | `0.0` | `0.5` | X: `(1<<3) & 0x49 != 0`; Y: `3-3 < 3` |
| `4` | `"center"` | `0.5` | `0.5` | X: `(1<<4) & 0x92 != 0`; Y: `4-3 < 3` |
| `5` | `"right_middle"` | `1.0` | `0.5` | X: neither; Y: `5-3 < 3` |
| `6` | `"bottom_left"` | `0.0` | `1.0` | X: `(1<<6) & 0x49 != 0`; Y: `> 5` |
| `7` | `"bottom_middle"` | `0.5` | `1.0` | X: `(1<<7) & 0x92 != 0`; Y: `> 5` |
| `8` | `"bottom_right"` | `1.0` | `1.0` | X: `a4 > 7`; Y: `> 5` |

- `0x49 = 0b001001001` (bits 0, 3, 6 -> left column -> `0.0`).
- `0x92 = 0b010010010` (bits 1, 4, 7 -> middle column -> `0.5`).
- Bits 2, 5, 8 -> right column -> `1.0`.
- Notice in `sub_7530A30` (`0x7530ad4`): if `factor == 0.0f`, **no term is emitted** (zero contribution).
- Anchor positioning formula for standard layout (`0x743c458..0x743c598`):
  - `anchor_from` (`sub_6FC3BE4`, `+0x17e` or `+0x17d` — wait: `0x6f7bb90` calls `sub_6FDA30C(anchor_from)` and `0x6f7bbb4` calls `sub_6FC3BEC(anchor_to)`):
    - Parent anchor term (term type `7`, multiplier `+1.0f`): `+ anchor_factor(anchor_to, axis) * parent.size[axis]` (`sub_6FC3BE4` = getter for `anchor_to`, wait: verify pairing: `0x6f7bb90` sets `anchor_from` via `sub_6FDA30C`, paired with getter `sub_6FDA314` (`-1.0f`, self size, term type `6`); `0x6f7bbb4` sets `anchor_to` via `sub_6FC3BEC`, paired with getter `sub_6FC3BE4` (`+1.0f`, parent size, term type `7`)!).
    - Wait — let's double check the exact Bedrock convention confirmed at `0x743c458..0x743c498` and `0x6f7bb84..0x6f7bbb4`:
      - `sub_6FC3BEC` = setter for `"anchor_to"` (`0x6f7bbb4`) -> getter `sub_6FC3BE4` -> used on **parent** with `+1.0f` (term type `7`)! Wait: in Bedrock JSON UI, `anchor_from` is the point on the **parent** and `anchor_to` is the point on **self** — wait, let's check `0x6f7bb84` vs `0x6f7bba8`!
      - Look directly at `0x6f7bb84`:
        - `v14 = sub_7010A14(a2, "anchor_from", 11, 4); sub_6FDA30C(v13, v14);`
        - `v15 = sub_7010A14(a2, "anchor_to", 9, 4); sub_6FC3BEC(v13, v15);`
      - And look directly at `0x743c458..0x743c498` (`a2` = self, `a3` = parent):
        - `v15 = sub_6FC3BE4(v12); sub_7530A30(rule, parent=a3, axis, v15, termType=7, +1.0f);`
        - `v16 = sub_6FDA314(v12); sub_7530A30(rule, self=a2, axis, v16, termType=6, -1.0f);`
      - **CRITICAL VERIFICATION**: `sub_6FC3BEC`/`sub_6FC3BE4` is `anchor_to`? Wait — in Bedrock JSON UI, `anchor_from` is on parent and `anchor_to` is on self! Why is `sub_6FC3BE4` passed `a3` (parent) and `sub_6FDA314` passed `a2` (self)? Because `sub_6FC3BEC` stores to `+0x17e` (`mAnchorTo`) or `+0x17d` (`mAnchorFrom`), and in Bedrock's C++ code `anchor_from` and `anchor_to` are named from the control's perspective:
        - Wait: in `sub_6F7BAA0`: `"anchor_from"` -> `sub_6FDA30C`; `"anchor_to"` -> `sub_6FC3BEC`.
        - In `sub_743C374`: `sub_6FC3BE4` is applied to `a3` (parent, `+1.0`, term 7) and `sub_6FDA314` is applied to `a2` (self, `-1.0`, term 6)!
        - Wait: in Minecraft Bedrock's actual JSON UI spec, `"anchor_from": "top_right", "anchor_to": "top_left"` places the control's `top_left` corner at the parent's `top_right` corner (`x = +1.0 * parent.w - 0.0 * self.w`)! Wait — why did `0x743c458` call `sub_6FC3BE4` (next to `sub_6FC3BEC` `"anchor_to"`) on `a3` and `sub_6FDA314` (next to `sub_6FDA30C` `"anchor_from"`) on `a2`?!
        - Let's double check! `sub_6FC3BE4` is at `0x6fc3be4` (`LayoutComponent::getAnchorFrom()`!) and `sub_6FC3BEC` is at `0x6fc3bec` (`LayoutComponent::setAnchorTo()`!) — adjacent 8-byte inline getter/setters in the binary do NOT have to be for the same field! In C++ headers, if `getAnchorFrom()` is declared right before `setAnchorTo()`, or `setAnchorFrom()` (`0x6fda30c`) is right before `getAnchorTo()` (`0x6fda314`), they sit 8 bytes apart!
        - Therefore: `anchor_from` = point on **parent** (`+factor * parent_size`, term type `7`), `anchor_to` = point on **self** (`-factor * self_size`, term type `6`):
          $$\text{pos}_{\text{axis}} = f(\text{anchor\_from}, \text{axis}) \cdot \text{parent.size}_{\text{axis}} - f(\text{anchor\_to}, \text{axis}) \cdot \text{self.size}_{\text{axis}} + \text{offset}_{\text{axis}} + \text{offset\_delta}_{\text{axis}}$$
        - (Verified by `PyreactBase.json` and vanilla Bedrock UI: e.g. `"anchor_from": "bottom_middle", "anchor_to": "top_middle"` attaches child's top-middle to parent's bottom-middle!)

**Draggable enum (`sub_7013570`, default = `0`):**
- `0` = `"not_draggable"`, `1` = `"horizontal"`, `2` = `"vertical"`, `3` = `"both"`.

**Priority rule enum (`sub_7013858`, default = `0`):**
- `0` = `"default"` (normal priority item; can be hidden on overflow if `priority >= 1`),
- `1` = `"show_when_controls_are_hidden"` (overflow indicator control — hidden when nothing overflows, shown when items overflow).

### 3.3 `contained` Clamping Formula (`LayoutComponent::setOffsetDelta`, `0x6fcde30`)

When `mFlags & 0x02` (`contained == true`) and `parent != nullptr`:
```rust
let delta = new_offset_delta;
let max_delta = parent.size - self.size;
// First clamp to [0, max_delta]:
let mut clamped = Vec2::new(
    delta.x.max(0.0).min(max_delta.x),
    delta.y.max(0.0).min(max_delta.y),
);
// If parent is strictly smaller than self on an axis, CENTER self inside parent!
if parent.size.x < self.size.x {
    clamped.x = (parent.size.x - self.size.x) * 0.5;
}
if parent.size.y < self.size.y {
    clamped.y = (parent.size.y - self.size.y) * 0.5;
}
```
Notice the exact NEON implementation (`0x6fcde8c..0x6fcdedc`): `vbic(delta, vcltz(delta))` clamps negatives to `0.0`, then `vbsl(vcgt(v10, max_delta), max_delta, v10)` clamps to `max_delta`, and finally if `parent.size[axis] < self.size[axis]`, overrides with `(parent.size - self.size) * 0.5f`. It then immediately updates layout variables `4` (`OffsetDeltaX`) and `5` (`OffsetDeltaY`) via `sub_743D80C`.

### 3.4 Size & Offset Expression Parser Grammar (`0x6f7c250`, `0x7023880`, `0x702318c`, `0x70224a4`)

Property parsing flow for `"offset"`, `"size"`, `"min_size"`, `"max_size"`:
1. **`0x6f7c250`**: First checks if the JSON value is a string starting with `'@'` (`*v19 == 64`) or an object containing `"anim_type"` — if so, creates a UI animation (`sub_6F6C4D0`) instead of static terms.
2. **`sub_7012998` (`0x7012998`)**: Expects a 2-element JSON array `[x_expr, y_expr]`. If missing/null, returns empty `LayoutAxisPair` (modes `0, 0`).
3. **`sub_7023880` (`0x7023880`)**: Calls `sub_702318C(arr, index=0, axis_pct_type=1)` for X/Width and `sub_702318C(arr, index=1, axis_pct_type=2)` for Y/Height.
4. **`sub_702318C` (`0x702318c`)**: For each element:
   - If JSON **number** (`sub_EAE3CE8`): emits 1 term `{ type = 0 (Pixel), value = float(n), op = 0 (Add) }` and sets axis mode = `1` (`Custom`).
   - If JSON **non-string, non-number**: returns empty vector and sets axis mode = `0` (`Default`).
   - If JSON **string**: invokes `sub_70224A4(str, axis_pct_type)` (`axis_pct_type = 1` for X/W, `2` for Y/H).

**Axis Mode Enum (`*(uint32_t*)(axis + 24)` in `0x70224a4`):**
- `0` = `Default` (keyword `"default"` or non-string/non-number)
- `1` = `Custom` (one or more pixel/percentage terms parsed)
- `2` = `Fill` (exact string `"fill"`, `0x7022e20`)
- `3` = `Invalid` / empty initial state (`0x70224e4`)

**Tokenization & Term Parsing (`sub_70224A4`, `0x70224a4..0x7022de0`):**
- Exact match `"fill"` -> mode `2`, no terms.
- Exact match `"default"` -> mode `0`, no terms.
- Otherwise strips spaces (`sub_EAE3F40`) and splits keeping delimiter tokens (`qword_14CF5BE0`: `"%"`, `"x"`, `"y"`, `"c"`, `"m"`, `"s"`, `"px"`, `"+"`, `"-"`, `0x70225b8`).
- Maintains persistent sign operator `op` (`v93`: `0` = `+`, `1` = `-`, initialized to `0`), last parsed float `num` (`v94 = 0.0f`), and `hasDanglingNum` (`v14 = 0`).
- Iterates tokens `i = 0..N-1`:
  - **Non-delimiter token**: parsed via `std::stringstream >> float` into `num`; sets `hasDanglingNum = 1` (`0x7022920..0x7022688`).
  - **`"+"`**: sets `op = 0` (`Add`).
  - **`"-"`**: sets `op = 1` (`Subtract`). *(Quirk at `0x7022908..0x7022918`: `"-"` overwrites `op = 1` without toggling, and `op` persists across subsequent terms until another `"+"` or `"-"` appears!)*
  - **`"px"`**: pushes `{ type = 0, value = num, op }`, clears `hasDanglingNum = 0`, sets mode = `1`.
  - **`"%"`**: converts `value = num * 0.01f` (`0x7022c54`), peeks at token `i + 1` (and `i + 2` if needed):

| Suffix after `%` | `axis_pct_type == 1` (X / Width) | `axis_pct_type == 2` (Y / Height) | Tokens Consumed | Meaning |
|---|---|---|---|---|
| *(none / end / other)* | `1` (`ParentWidth`) | `2` (`ParentHeight`) | 0 | `%` of parent's same axis (`0x70229c4`, `0x7022c40`) |
| `x` | `3` (`SelfWidth`) | `3` (`SelfWidth`) | 1 | `%x` of self's width (`0x7022b44`) |
| `y` | `4` (`SelfHeight`) | `4` (`SelfHeight`) | 1 | `%y` of self's height (`0x7022b4c`) |
| `c` (not followed by `m`) | `5` (`ChildrenSumWidth`) | `6` (`ChildrenSumHeight`) | 1 | `%c` sum of children on axis (`0x7022c18`) |
| `cm` | `7` (`ChildrenMaxWidth`) | `8` (`ChildrenMaxHeight`) | 2 | `%cm` max of children on axis (`0x7022bf8`) |
| `sm` | `9` (`SiblingsMaxWidth`) | `10` (`SiblingsMaxHeight`) | 2 | `%sm` max of siblings on axis (`0x7022aa0`) |

- If `hasDanglingNum == 1` after the loop ends, logs `"Dangling number (no % or px in Size)"` (`0x7022d94`) and ignores the dangling number.
- Standalone `"x"`, `"y"`, `"c"`, `"m"`, `"s"` tokens not preceded by `"%"` are silently ignored (`0x7022748..0x7022900`).

---

## 4. `LayoutVariables` Two-Phase Topological Solver

### 4.1 `LayoutVariable` Types (`0..10`)

Verified in `LayoutComponent::initializeVariables` (`0x6fda818`), `LayoutComponent::isVariableValid` (`0x6fda464`), `LayoutVariable::initialize` (`0x743b628`), and `LayoutVariable::commit` (`0x743ad14`).

| Type ID | Name | Component Precondition (`0x6fda464`) | Target Committed in `sub_743AD14` (`0x743ad14`) |
|---|---|---|---|
| `0` | `PositionX` | Always valid | `UIControl::setPosition({v, cur.y})` (`0x743aff8`) |
| `1` | `PositionY` | Always valid | `UIControl::setPosition({cur.x, v})` (`0x743aeac`) |
| `2` | `SizeX` (Width) | Always valid | `UIControl::setSize({v, cur.h})`, `setMinSize({min, cur.minH})`, `setMaxSize({max, cur.maxH})` (`0x743b0b0..0x743b114`) |
| `3` | `SizeY` (Height) | Always valid | `UIControl::setSize({cur.w, v})`, `setMinSize({cur.minW, min})`, `setMaxSize({cur.maxW, max})` (`0x743b1b4..0x743b218`) |
| `4` | `OffsetDeltaX` | Always valid | `LayoutComponent::setOffsetDelta({v, cur.y}, parent=null)` (`0x743ae80`) |
| `5` | `OffsetDeltaY` | Always valid | `LayoutComponent::setOffsetDelta({cur.x, v}, parent=null)` (`0x743b080`) |
| `6` | `GridPositionX` | Control has `GridItemComponent` (`qword_14CF51D8`) | `GridItemComponent::setGridPosition({(int)v, cur.y})` (`0x743afd8`) |
| `7` | `GridPositionY` | Control has `GridItemComponent` (`qword_14CF51D8`) | `GridItemComponent::setGridPosition({cur.x, (int)v})` (`0x743b194`) |
| `8` | `GridDimensionX` | Control has `GridComponent` (`qword_14CF5280`) | `GridComponent::setGridDimensions({(int)v, cur.y})` (`0x743b248`) |
| `9` | `GridDimensionY` | Control has `GridComponent` (`qword_14CF5280`) | `GridComponent::setGridDimensions({cur.x, (int)v})` (`0x743b248`) |
| `10` | `Priority` | Control has `StackPanelComponent` (`qword_14CF53A0`) | Side-effect only (term type `20` hides overflow children; no value committed) |

**`LayoutVariable` Struct (`sizeof = 80 = 0x50` bytes, `0x6fcddd0`, `0x743df28`, `0x743b628`):**
- `+0x00`: `UIControl* mOwner`
- `+0x20` (`a1[8]` float): `float mValue` (evaluated & clamped result)
- `+0x28` (`a1+40`): `LayoutRule mRule` (vector of 48-byte `LayoutRuleTerm`s)
- `+0x40` (`a1+64`): `MinMaxRules* mMinMax` (optional heap struct: `+0x00` `float minVal`, `+0x08` `LayoutRule minRule`, `+0x20` `float maxVal`, `+0x28` `LayoutRule maxRule`)
- `+0x48` (`+72`): `uint8_t mType` (`0..10`)
- `+0x49` (`+73`): `uint8_t mFlags`: bit 0 (`0x01`) = `isSatisfied`, bit 1 (`0x02`) = `isOverride` / locked constant.

### 4.2 `LayoutManager::processLayout` (`0x752d630`)

1. Synchronizes root control's `SizeX`/`SizeY` variables (`2`, `3`) and `UIControl::setSize` to the viewport size (`v7[4], v7[5]` at `0x752d704..0x752d734`).
2. Clears `LayoutVariables` unsatisfied queue (`sub_743FD24`).
3. Traverses visual tree via `sub_6F8E614` to gather/prepare layout components.
4. Calls `LayoutComponent::initialize(root, layoutVars, force=0)` (`sub_6FD96DC` -> `sub_6FD9900`) recursively down the tree (`0x752d808`).
5. Calls `LayoutVariables::solve()` (`sub_743F738` at `0x752d814`) and returns its `uint32_t` status mask (`0` when clean).

### 4.3 `LayoutVariables::solve` Two-Phase Algorithm (`0x743f738` + `0x743f9a4`)

```text
// LayoutVariables fields:
//   +0x00..+0x10: vector<PostLayoutOverride> mPostLayoutOverrides (stride 112B)
//   +0x18..+0x28: vector<UnsatisfiedVarRef>  mUnsatisfiedVars     (stride 48B; +40 = bool satisfied)

fn solve(&mut self) -> u32:
    if self.unsatisfied_vars.is_empty(): return 0
    let mut result_flags = 0u32

    // PHASE 1: Topological wave relaxation (phase = 1)
    solve_wave(self, &mut result_flags, phase = 1)              // sub_743F9A4 (0x743f778)
    self.unsatisfied_vars.clear()                               // (0x743f77c..0x743f7a0)

    // POST-LAYOUT OVERRIDE PASS (inherit_max_sibling_width / height, 0x743f7a8..0x743f890)
    // 1. Evaluate all deferred override functors (vtable+48) into override.computed_val (+96)
    for ov in &mut self.post_layout_overrides:
        ov.computed_val = (ov.functor)()                        // sub_74C4680 / sub_74C451C
    // 2. Invalidate dependents of each overridden variable (re-populates unsatisfied_vars!)
    for ov in &self.post_layout_overrides:
        ov.layout_component.invalidate_dependents(&ov.var_ref, false) // sub_6FDB3C0 (0x743f81c)
    // 3. Write overridden value directly into LayoutVariable and commit to UIControl
    for ov in &self.post_layout_overrides:
        let var = ov.var_ref.resolve()
        var.value = ov.computed_val
        if let Some(mm) = var.min_max { mm.min_val = ov.computed_val; mm.max_val = ov.computed_val; }
        var.flags |= 1                                          // mark satisfied
        commit_variable(var.owner, var.type, ov.computed_val, ov.computed_val, ov.computed_val)

    // PHASE 2: Re-solve invalidated dependents (phase = 2)
    solve_wave(self, &mut result_flags, phase = 2)              // sub_743F9A4 (0x743f89c)
    report_debug_layout_vars(self)                              // sub_743FB24 (0x743f8a4)
    self.unsatisfied_vars.clear()
    self.post_layout_overrides.clear()
    return result_flags
```

**Wave Relaxation (`sub_743F9A4`, `0x743f9a4`):**
```text
prev_unsolved = unsatisfied_vars.len()
loop:
    unsolved = 0
    for entry in unsatisfied_vars:
        if entry.done: continue
        let Some(var) = entry.resolve() else { continue }
        if (var.flags & 1) != 0:                                // already satisfied
            if phase == 1: register_post_layout_override(var, self, entry)  // sub_743DA3C
            entry.done = true
            continue
        unsolved += 1
        // Variable is ready iff ALL dependencies of minRule, maxRule, and mainRule are satisfied!
        let min_max_ok = match var.min_max {
            None => true,
            Some(mm) => is_rule_satisfied(&mm.min_rule) && is_rule_satisfied(&mm.max_rule),
        }
        if min_max_ok && is_rule_satisfied(&var.rule):          // sub_752F8F8
            let status = evaluate_variable(var)                 // sub_743DF28
            if unsatisfied_vars.is_empty(): return              // re-entrancy guard
            result_flags |= status
            if phase == 1: register_post_layout_override(var, self, entry)
            entry.done = true
            unsolved -= 1                                       // v14 = v15
    if unsolved >= prev_unsolved:
        break                                                   // fixed-point reached (or cycle!)
    prev_unsolved = unsolved
// Any remaining unsolved entries indicate a layout dependency cycle and are left at prior values.
```

**Post-Layout Override Registration (`sub_743DA3C`, `0x743da3c`) & Computation (`sub_74C4680`, `sub_74C451C`):**
- Triggered in Phase 1 for `SizeX` (`varType == 2`) when `inherit_max_sibling_width` is set (`sub_6FDA71C`), or `SizeY` (`varType == 3`) when `inherit_max_sibling_height` is set.
- Both override functors (`0x74c4680`, `0x74c451c`) initialize `max_v = self_var.value`, iterate **ALL** children of `owner->mParent` (including invisible siblings! Verified at `0x743f1a0..0x743f228` — there is NO visibility check!), read each sibling's `LayoutVariable(varType).value`, and return `max(max_v, sibling_val)`.

### 4.4 Variable Evaluation, Min/Max Clamping, and NaN/Inf Sanitization

**`LayoutVariable::evaluate` (`0x743df28`):**
1. Evaluates main rule: `val = sum(term.evaluate(owner, varType) for term in mRule)` (`sub_752F96C`).
2. Evaluates min bound: if `mMinMax != null && !mMinMax.minRule.isEmpty()` (`sub_7532730`), `minVal = evaluateRule(minRule)`, else **`minVal = -32768.0f`** (`0x743dfbc`).
3. Evaluates max bound: if `mMinMax != null && !mMinMax.maxRule.isEmpty()`, `maxVal = evaluateRule(maxRule)`, else **`maxVal = 32767.0f`** (`0x743dfc0`).
4. Clamps (`0x743dfd4..0x743dfdc`):
   ```rust
   let mut clamped = if val <= min_val { min_val } else { val };
   if val > max_val { clamped = max_val; }
   ```
   *(Edge-case note: If `min_val > max_val` and `val <= min_val`, note the second comparison tests raw `val > max_val`, NOT `clamped > max_val`! So when `val <= max_val < min_val`, `clamped` equals `min_val`; when `val > min_val > max_val`, `clamped` equals `max_val`.)*
5. Stores `mValue = clamped`, stores `mMinMax->minVal = minVal`, `mMinMax->maxVal = maxVal`, sets `mFlags |= 1` (satisfied), and commits via `sub_743AD14(owner, varType, clamped, minVal, maxVal)`.

**NaN / Infinity Sanitization (DOUBLE-ENFORCED):**
- Inside **`LayoutRuleTerm::evaluate`** (`0x752ed50`, exit epilogue at `0x752f140..0x752f170`): every single return path checks `v != v` (NaN) and `fabsf(v) == INFINITY`; if either holds, returns **`0.0f`**!
- Inside **`LayoutVariable::commit`** (`0x743ad14`, `0x743ad48..0x743adec`): independently checks `isnan` and `fabsf == INFINITY` on all three of `(val, minVal, maxVal)`, forcing any non-finite component to **`0.0f`** before writing to `UIControl`!

---

## 5. Complete Reference of All 21 `LayoutRuleTerm` Types (`0..20`)

Every `LayoutRuleTerm` is `48` bytes (`0x30`):
- `+0x00`: `int32_t mType` (`0..20`)
- `+0x08`: union payload:
  - `float mFactor` (types `0..2, 4..7, 9, 11..13, 18`), OR
  - `uint8_t mAxisOrRescale` (`+0x08`), `uint8_t mDimType` (`+0x09`), `int32_t mCollectionIndex` (`+0x0c`) (types `15..17`)
- `+0x10`: `UIControl* mExtraControl` (used by type `13` to hold parent StackPanel control, `0x752f230`)
- `+0x18..+0x28`: `std::vector<LayoutVarRef> mDependencies` (stride `40` bytes; `sub_73FA324` resolves weak ref -> `LayoutVariable*`, `sub_743D804` reads `float mValue`).

Constant epsilon used in division guards: **`FLT_EPSILON = 1.1920929e-7f`** (`0x34000000` loaded via `MOVI V0.2S, #0x34,LSL#24` at `0x752ef64`, `0x752f024`, `0x752df58`).

| Type | Name / Role | Created At | Dependencies (`mDependencies`) | Exact Evaluation Formula (`0x752ed50`) | Edge Cases |
|---|---|---|---|---|---|
| `0` | `ParentRelative` (`%`) | `0x753008c`, `0x75303a0` | `[proxyParent.SizeX or SizeY]` | `factor * prod(deps)` | Empty/expired deps -> `0.0f`. Uses `sub_6F62960` proxy parent. |
| `1` | `SelfRelative` (`%x`/`%y`) | `0x753003c`, `0x753024c` | `[self.SizeX or SizeY]` | `factor * prod(deps)` | Empty/expired deps -> `0.0f`. |
| `2` | `ChildrenSum` (`%c`) | `0x752fef0..0x7530388` | `[child.SizeX or SizeY]` (1 term per child!) | `factor * child.size` (summed across terms in rule) | Skipped if control is a rescaling Grid (`sub_6FD2DBC`). |
| `3` | `ChildrenMax` (`%cm`) | `0x7530118..0x7530204` | `[child_0.size, child_1.size, ...]` | `max(0.0f, max_i(dep_i.val))` (`0x752f0a4`) | **Ignores `factor` (`factor` zeroed at `0x75301f8`)!** Always computes unscaled max (even if `"50%cm"` was written!). |
| `4` | `GridTemplateSize` | `0x7531570` (`0x7531688`) | `[grid.GridDim(8/9), template.Size(2/3)]` | `factor * gridDim * templateSize` | `factor` = sum of `%c` weights (+ `1.0` if default), `0x743cc68..0x743cd6c`. |
| `5` | `ConstantPixel` (`px`) | `0x7530208`, `0x752fd84` | `[]` | `factor` (`default` case at `0x752ef9c`) | Used for pixel offsets/sizes and `min_size = 0.0f` on fill. |
| `6` | `AnchorToSelf` | `0x7530a30` (`a5=6`) | `[self.SizeX or SizeY]` | `(-anchor_factor) * self.size` | Omitted if `anchor_factor == 0.0f`. |
| `7` | `AnchorFromParent` | `0x7530a30` (`a5=7`) | `[parent.SizeX or SizeY]` | `(+anchor_factor) * parent.size` | Omitted if `anchor_factor == 0.0f`. |
| `8` | `GridItemPosUniform` | `0x7530dd4` (`0x75311dc`) | `[parent.GridDim, parent.Size, item.GridPos]` | `(parent.Size * item.GridPos) / parent.GridDim` (`sub_752DEE0`) | Requires exactly 3 deps; returns `0.0f` if `|parent.GridDim| < 1.1920929e-7f`. |
| `9` | `GridItemPosRescaled` | `0x7530dd4` (`0x7530f18`) | `[item.Size, item.GridPos]` | `1.0f * item.Size * item.GridPos` | Used on the rescaled axis (`X` when `Horizontal`, `Y` when `Vertical`). |
| `10` | `GridItemSizeDefault` | `0x7531370` (`0x7531458`) | `[parent.GridDim, parent.Size]` | `parent.Size / parent.GridDim` (`0x752ef1c`) | Requires exactly 2 deps; returns `0.0f` if `|parent.GridDim| < 1.1920929e-7f`. |
| `11` | `StackPanelPrevSibling` | `0x7531be4` (`0x7531c3c`) | `[prevSibling.Pos(0/1)]` or `[prevSibling.Size(2/3)]` | `factor * dep.val * vis_mult` (`0x752ee70..0x752eedc`) | If `dep` is Size (`varType == 2\|\|3`) AND `!prevSibling.visible`, `vis_mult = 0.0f`; else `1.0f`. Position deps ALWAYS pass `1.0f`! |
| `12` | `StackPanelFillParent` | `0x753205c` (`0x75320ac`) | `[parent.Size(2/3)]` | `1.0f * parent.Size * (1.0f / N_vis_fill)` (`0x752f1a0`, `sub_752DD80`) | `N_vis_fill = 1 + count(visible other siblings with fill & flags&0x10)`. |
| `13` | `StackPanelFillSubSib` | `0x753205c` (`0x7532130`) | `[sibling.Size(2/3)]`, `+0x10 = parent` | `-1.0f * sibling.Size * (1.0f / N_vis_fill)` if `sibling.visible`, else `0.0f` (`0x752f22c..0x752f29c`) | One term per non-fill sibling (`!hasFill(sib)`). |
| `14` | `GridItemCenterGap` | `0x7530dd4` (`0x753104c`) | `[parent.Size, item.Size]` | `fmodf(parent.Size, item.Size) * 0.5f` (`0x752efe4..0x752f04c`) | Centers rescaled grid items inside leftover space; returns `0.0f` if `|item.Size| < 1.1920929e-7f`. |
| `15` | `GridPosFromIndex` | `0x7530ba8` (`0x7530ca8`) | `[parent.Size, item.Size]`, `+8=rescaleType`, `+12=collIdx` | See §7.2 (`sub_752E918`) | Computes column (`varType==6`: `collIdx % stride`) or row (`varType==7`: `collIdx / stride`). |
| `16` | `GridDimRescaling` | `0x753178c` (`0x75318ac`) | `[parent.Size, template.Size]`, `+8=rescaleType`, `+9=varType(8/9)` | See §7.2 (`sub_752EAAC`) | Computes dynamic column/row count for rescaling grids. |
| `17` | `GridDimRescalingAlt` | `0x75319b8` (`0x7531ad8`) | `[parent.Size, template.Size]`, `+8=rescaleType`, `+9=varType(8/9)` | See §7.2 (`sub_752EC70`) | Secondary rescaling dimension term (when `fill_direction` is set). |
| `18` | `OffsetDelta` | `0x7532330` (`0x7532364`) | `[self.OffsetDeltaX(4) or OffsetDeltaY(5)]` | `1.0f * self.OffsetDelta` | Appended at end of standard `PositionX`/`PositionY` rules (`0x743c4cc`). |
| `19` | `SiblingsMax` (`%sm`) | `0x75300d8..0x7530614` | `[sib_0.size, sib_1.size, ...]` (filtered!) | `max(0.0f, max_i(dep_i.val))` (`0x752eee0`) | **Ignores `factor` (`0x7530600`)!** Excludes siblings whose first term on same axis is also `%sm` (cycle prevention at `0x75304f4`)! |
| `20` | `StackPanelPriority` | `0x7531d8c` (`0x743d170`) | `[child_0.Size, child_1.Size, ...]` | Side-effect: sorts children by `mPriority` & hides overflow (`sub_752DF90`), returns `0.0f` | Attached to `LayoutVariable(10)` on `StackPanel` when `use_priority == true`. |

---

## 6. `StackPanelComponent`

### 6.1 Struct & JSON Properties (`0x6f80d4c`, `sizeof = 32` bytes)

| Offset | Type | JSON Property | Default | Values (`0x7013d68`) |
|---|---|---|---|---|
| `+0x00` | `void*` | vtable `0x13ee5150` | — | — |
| `+0x08` | `UIControl*` | `mOwner` | — | — |
| `+0x10` | `uint8_t` | `"orientation"` | `1` (`"vertical"`) | `0 = "horizontal"`, `1 = "vertical"`, `2 = "none"` |
| `+0x18` | `uint8_t` | `"use_child_anchors"` | `0` (`false`) | `bool` |
| `+0x19` | `uint8_t` | `"use_priority"` | `0` (`false`) | `bool` |

### 6.2 Container & Child Rule Generation (`0x743be5c`, `0x743d080`)

Let `mainAxis` = `0` (`X`/`Width`) if `orientation == 0 (horizontal)`, or `1` (`Y`/`Height`) if `orientation == 1 (vertical)`.

1. **StackPanel own sizing (`sub_743D080`, `0x743d080`):**
   - **Main axis (`SizeX` when horizontal, `SizeY` when vertical):** If own size mode on main axis is `Default` (`0`, i.e., `"default"` or omitted), replaces the rule with `100%c` (sum of children along main axis, term type `2` per child, `0x743d1f4..0x743d2cc`)!
   - **Cross axis:** Retains standard default (`100%` of parent, from `sub_743C374` `0x743c618`)!
   - **Priority variable (`varType == 10`):** If `use_priority == true`, attaches term type `20` via `0x7531d8c` (`0x743d170`).

2. **StackPanel child sizing (`sub_743BE5C`, `0x743bef0..0x743c02c`):**
   - If child has `fill` (`mode == 2`) on the **main axis** (`(varType == 2 && horiz) || (varType == 3 && vert)`):
     - Sets `minRule = ConstantPixel(0.0f)` (`sub_752FD84` at `0x743bfe8`) so fill never becomes negative!
     - If child specifies `max_size` (`sub_6FDA808`), parses `max_size` into `maxRule` (`0x743c02c`).
     - Emits fill sharing rules via `0x753205c`:
       - 1 term of type `12`: `+parent.size[mainAxis] / N_vis_fill`
       - 1 term of type `13` per **non-fill** sibling: `-sibling.size[mainAxis] / N_vis_fill` (contributing `0` if sibling invisible).
   - Otherwise (cross-axis or non-fill main-axis): falls through to standard `sub_743C374` (`100%` of parent if `"default"`).

3. **StackPanel child positioning (`sub_743BE5C`, `0x743bf20..0x743c27c`):**
   - Let `isCrossAxis = (varType == 1 && horiz) || (varType == 0 && vert)`.
   - Finds child's index `idx` in `parent->mChildren` (`0x743c0c4..0x743c100`).
   - **Main axis, `idx > 0`**: emits two terms of type `11` (`sub_7531BE4`, `0x743c24c`):
     - `prevChild.pos[mainAxis]` (always included even if `prevChild` is invisible!)
     - `+ prevChild.size[mainAxis]` (multiplied by `0.0f` if `!prevChild.visible`!)
   - **Main axis `idx == 0`, OR cross axis**:
     - If `!use_child_anchors`: sets position directly to `(0.0f, 0.0f)` (`0x743c12c`).
   - **If `use_child_anchors == true` (`0x743c13c..0x743c1d4`)**:
     - Adds anchor terms on **cross axis** relative to `parent`, and on **main axis** (`v16 == 0`) sets `anchor_from` target to `self` (`a3 = a2` at `0x743c190`)! Specifically:
       - Cross axis: `+f(anchor_from) * parent.size[cross] - f(anchor_to) * self.size[cross]`.
       - Main axis: `+f(anchor_from) * self.size[main] - f(anchor_to) * self.size[main]`.
   - **Note on child `offset`:** StackPanel child positioning in `sub_743BE5C` does NOT add the child's JSON `offset` property (matching official Bedrock behavior where `offset` is ignored on direct StackPanel children).

4. **Priority Overflow Algorithm (`sub_752DF90`, `0x752df90`, term type `20`):**
   - Reads container's main-axis size `avail = (orientation == 1) ? h : w`. If `avail <= 0.0f`, returns immediately (`0x752e048`).
   - First pass: sums main-axis sizes of all children whose `priority_rule == 0 (default)` (`sub_752E7DC`). Tracks index `firstOverflowIdx` where cumulative sum first strictly exceeds `avail` (`v11 < v17`).
   - **If nothing overflows (`0x752e1c0..0x752e1f4`):** makes every `priority_rule == 0` child visible and every `priority_rule == 1 (show_when_controls_are_hidden)` child invisible!
   - **If overflow occurs (`0x752e10c..0x752e670`):**
     - Copies the dependency list and sorts it in **ascending order of `mPriority`** (`0 < 1 < 2 < ...`, `sub_753A290` / `sub_7537428`, using `sub_753A144` which reads `LayoutComponent::mPriority` at `+0x178`).
     - Walks sorted children, subtracting each child's main-axis size from remaining `avail`:
       - Children with `priority == 0` are **always kept visible** (the hide guard at `0x752e3c8` explicitly checks `v11 < 0.0f && mPriority >= 1`!).
       - When `avail < 0.0f` and `mPriority >= 1`: hides that child (`sub_6F434F4(child, 0, 1, 1)`) and restores `avail` to its pre-subtraction value (`v11 = v39`).
       - Children with `priority_rule == 1 (show_when_controls_are_hidden)` are shown when any child was hidden (`0x752e488..0x752e4b0`).
     - Writes `firstOverflowIdx` into the StackPanel's `PropertyBag` under key `"<control_name>_first_hidden_child_index"` (`0x752e5e0..0x752e628`).

---

## 7. `GridComponent`, `GridItemComponent`, and `CollectionComponent`

### 7.1 `GridComponent` Struct & Properties (`0x6fd25b8`, `0x6f79d20`, `sizeof = 328 = 0x148` bytes)

| Offset | Type | JSON Property / Runtime State | Default (`0x6fd25b8` / `0x6f79d20`) |
|---|---|---|---|
| `+0x00` | `void*` | vtable `0x13eeb0b8` | — |
| `+0x10` | `int32_t[2]` | `mGridDimensions` (`cols, rows`; `"grid_dimensions"`) | `(0, 0)` |
| `+0x18` | `std::shared_ptr<UIControl>` | `mGridItemTemplate` (`"grid_item_template"`) | `nullptr` |
| `+0x28` | `std::shared_ptr<UIControlFactory>` | `mControlFactory` | factory ptr |
| `+0x38` | `std::string` | `mGridDimensionBinding` (`"grid_dimension_binding"`) | `""` |
| `+0x50` | `std::string` | `mCollectionName` (`"collection_name"`) | `""` |
| `+0x68` | `uint8_t` | `mGridRescalingType` (`"grid_rescaling_type"`: `0=horiz, 1=vert, 2=none`) | `2` (`none`, word `514 = 0x0202`) |
| `+0x69` | `uint8_t` | `mGridFillDirection` (`"grid_fill_direction"`: `0=horiz, 1=vert, 2=none`) | `2` (`none`) |
| `+0x6c` | `int32_t` | `mMaximumGridItems` (`"maximum_grid_items"`) | `0` |
| `+0x70` | `std::vector<std::shared_ptr<UIControl>>` | `mRecycledControls` (`begin` `+0x70`, `end` `+0x78`, `cap` `+0x80`) | empty |
| `+0x88` | `uint8_t` | `mAutoExpand` (`"auto_expand"` — also attaches `LayoutProxyComponent`!) | `0` (`false`) |
| `+0x89` | `uint8_t` | `mNeedsRefresh` | `1` (`true`) |
| `+0x8c` | `int32_t` | `mTotalCreatedCount` (monotonic suffix counter for child naming) | `0` |
| `+0x90` | `int32_t[2]` | `mDefaultGridDimensions` (copy of initial `"grid_dimensions"`, `0x6fd468c`) | `(0, 0)` |
| `+0x98` | `LayoutSize` (56B) | Cached template size | empty |
| `+0xd0` | `std::string` | `mTemplateBaseName` (captured from first created item's name, `0x6fd3a04`) | `""` |
| `+0xe8` | `int32_t[2]` | `mRenderedRange` (`[startIdx, endIdx]`, returned by `0x6fd2e20`) | `(0, 0)` |
| `+0xf0` | `...` (88B) | Grid size observer/property binding helper (vtables `0x13eeb8f0`, `0x13eeb920`) | — |

**Total Grid Item Count (`GridComponent::getGridItemCount`, `0x6fd2c90`):**
```rust
fn get_grid_item_count(&self) -> i32 {
    match self.rescaling_type {
        0 | 1 => self.maximum_grid_items,            // Horizontal or Vertical rescaling
        2 => self.grid_dimensions.0 * self.grid_dimensions.1, // None: cols * rows
        _ => 0,
    }
}
```
Also written into owner's `PropertyBag` under `"#grid_number_size"` during `refreshGridItems` (`0x6fd2ea8`).

### 7.2 Grid Layout Rules (`0x743baa0`, `0x743cad8`, `0x752e918`, `0x752eaac`, `0x752ec70`)

1. **Grid Container's Own `SizeX`/`SizeY` (`sub_743CAD8`, `0x743cad8`):**
   - Only applies when rescaling is active (`sub_6FD2DBC` returns true, i.e., `rescaling_type != 2`).
   - Sums all `%c` weights on that axis (`factor = (isDefault ? 1.0 : 0.0) + sum(term.val * sign for term in axis where type == ChildrenSum)`).
   - If `factor > 0.0f`, replaces rule with term type `4` (`sub_7531570`): `factor * grid.GridDim[axis] * template.Size[axis]`.
2. **Grid Container's `GridDimensionX(8)` / `GridDimensionY(9)` (`sub_752EAAC` term `16` & `sub_752EC70` term `17`):**
   - Let `N = getGridItemCount()` (or `children.len()` if no `GridComponent`), `ratio = parent.Size / template.Size`.
   - **Term `16` (`sub_752EAAC`, `0x752eaac`):**
     - If `rescaleType == 1` (`Vertical`):
       - `fit = max(1.0f, floorf(ratio))`
       - If `varType == 9` (Rows): returns `ceilf(fit)` (= `fit`).
       - If `varType == 8` (Cols): returns `ceilf(N / fit)` (`vcvtps_s32_f32`).
     - Else (`rescaleType == 0`, `Horizontal`):
       - `cols = max(1, (int)ratio)` (truncation!)
       - If `varType != 9` (Cols): returns `(float)cols`.
       - If `varType == 9` (Rows): returns `ceilf(max(1.0f, N / cols))`.
   - **Term `17` (`sub_752EC70`, `0x752ec70`):**
     - If `(rescaleType == 1 && varType == 9)` or `(rescaleType == 0 && varType == 8)`: returns `max(1.0f, floorf(parent.Size / template.Size))`. Else returns `1.0f`.
3. **Grid Item `GridPositionX(6)` / `GridPositionY(7)` (`sub_743BAA0` -> `0x7530ba8` -> `sub_752E918`):**
   - If grid is **NOT rescaling** (`sub_6FD2DBC == 0`): immediately sets constant `mValue = GridItemComponent.gridPosition[x or y]` (`0x743bc1c`), marks `mFlags |= 3` (override + satisfied), and commits.
   - If grid **IS rescaling**: attaches term type `15` (`sub_752E918`, `0x752e918`) with `collIdx = GridItemComponent.mCollectionIndex`:
     - If `rescaleType == 1` (`Vertical`): `fit = max(1.0f, floorf(parent.H / item.H))`; `stride = ceil(children.len() / fit)` (`vcvtps_s32_f32`).
     - Else (`Horizontal`): `stride = max(1, (int)(parent.W / item.W))`.
     - If `varType == 6` (`GridPosX`): returns `(float)(collIdx % stride)`.
     - If `varType == 7` (`GridPosY`): returns `(float)(collIdx / stride)`.
4. **Grid Item `PositionX(0)` / `PositionY(1)` (`0x7530dd4`):**
   - On the **rescaled axis** (`(varType == 0 && rescaleType == 0) || (varType == 1 && rescaleType == 1)`):
     $$\text{pos} = \text{item.Size} \cdot \text{item.GridPos} + 0.5 \cdot \text{fmodf}(\text{parent.Size}, \text{item.Size})$$
     (Term `9` + Term `14`).
   - On a **non-rescaled axis** (or `rescaleType == None`):
     $$\text{pos} = \frac{\text{parent.Size} \cdot \text{item.GridPos}}{\text{parent.GridDim}}$$
     (Term `8`; `0.0f` if `|parent.GridDim| < FLT_EPSILON`).
5. **Grid Item `SizeX(2)` / `SizeY(3)` (`0x743bcc4..0x743bcf8` -> `0x7531370`):**
   - If item's `size` expression on that axis is empty (`*v30 == v30[1]`): attaches term type `10` -> `parent.Size / parent.GridDim`.
   - Otherwise uses standard `sub_743C374` (item's own explicit `size` expression).

### 7.3 Virtualized Recycling & `refreshGridItems` (`0x6fd2e28`, `0x6fd3770`, `0x6fd3d68`, `0x6fd3f34`)

- Called during render/scroll culling from `sub_749B5C4` (`0x749b7c4`) with visible index range `[startIdx, endIdx]`.
- Clamps `startIdx = min(gridItemCount, max(0, a2))`, `endIdx = min(gridItemCount, max(0, a3))`. No-op if unchanged from `mRenderedRange` (`+0xe8/+0xec`).
- **`_createGridItemAt` (`sub_6FD3770`, `0x6fd3770`):**
  - If `mRecycledControls` (`+0x70`) is non-empty, pops a recycled control instead of cloning `mGridItemTemplate`!
  - Otherwise clones `mGridItemTemplate` via `UIControlFactory::cloneControl` (`sub_6F69DAC`).
  - Sets `GridItemComponent::mCollectionIndex = idx`, hides initially, names `"<baseName><mTotalCreatedCount>"` (when `count <= cols * rows`).
- **`_recycleGridItem` (`sub_6FD3D68`, `0x6fd3d68`):**
  - Removes child from parent (`sub_6F67734`), pushes into `mRecycledControls` (`+0x70`), and resets its `LayoutComponent` (`sub_6FD4554`).
- **`_reassignGridItemIndex` (`sub_6FD3F34`, `0x6fd3f34`):**
  - Updates `GridItemComponent.mCollectionIndex = newIdx`. If previous index was `-1` (newly popped/created), sets `LayoutComponent::mFlags |= 0x80` (`mDelayLayout`); otherwise invalidates variables `6, 7` (`GridPosX/Y`) and `0..3` (`Pos/Size`).
  - Walks subtree DFS calling `DataBindingComponent::vtable+120` (invalidate bindings) and marks control visible/dirty.

### 7.4 `GridItemComponent` (`0x6f7a5ec`) & `CollectionComponent` (`0x6f6ed0c`)

- **`GridItemComponent`** (`sizeof = 32` bytes, created at `0x6f7a6a8` ONLY if parent has `GridComponent`!):
  - `+0x10`: `int32_t mCollectionIndex` (`v14[4]`, computed as `col + cols * row` in `0x6fd2aa8` & `0x6fd2d6c`)
  - `+0x14`: `int32_t mGridPositionX` (`v14[5]`, parsed from `"grid_position"[0]`)
  - `+0x18`: `int32_t mGridPositionY` (`v14[6]`, parsed from `"grid_position"[1]`)
  - Auto-attaches a `DataBindingComponent` (`96` bytes, `0x6f7a7bc`) if the grid item does not already have one!
- **`CollectionComponent`** (`sizeof = 72` bytes, vtable `0x13eea938`, `0x6fc4f68`, `0x6f6ed0c`):
  - Attached on `collection_panel` (type `2`) and `stack_panel` (type `18`).
  - Parses `"collection_name"` (`0x6f6edf4`, default `""`), stored via `sub_6FC50A8`.
  - Provides collection index scope (`mCollectionIndex` at `+0x10`) for descendant `DataBindingComponent` collection bindings (`binding_type: "collection"`).

---

## 8. `FactoryComponent`

### 8.1 Struct Layout & JSON Properties (`0x6fcdf14`, `0x6f7615c`, `sizeof = 176 = 0xb0` bytes)

| Offset | Size | Type | Field / JSON Property | Default (`0x6fcdf14` / `0x6f7615c`) |
|---|---|---|---|---|
| `+0x00` | 8 | `void*` | vtable `0x13eeae18` (`clone` = `0x6fcdf94`) | `0x13eeae18` |
| `+0x08` | 8 | `UIControl*` | `mOwner` | `owner` |
| `+0x10` | 16 | `std::weak_ptr<UIControlFactory>` | `mControlFactory` | factory weak_ptr |
| `+0x20` | 24 | `std::string` | `mFactoryName` (`"name"`; error if empty when `inlineFlag == 0`) | `""` |
| `+0x38` | 40 | `std::unordered_map<std::string, std::string>` | `mControlIds` (`"control_ids"`, key -> template path) | empty (load factor `1.0f` at `+0x58`) |
| `+0x60` | 24 | `std::vector<pair<std::string, Json::Value>>` | `mFactoryVariables` (`"factory_variables"`, 40B stride; captures resolved `$var` from enclosing scope at parse time, `0x6f76668`) | empty |
| `+0x78` | 16 | `std::shared_ptr<UIControl>` | `mControlTemplate` (`"control_name"`, mutually exclusive with `"control_ids"`: if `"control_name"` is non-empty, `"control_ids"` is skipped and owner's existing children are cleared at `0x6f76364..0x6f76438`!) | `nullptr` |
| `+0x88` | 24 | `std::vector<std::weak_ptr<UIControl>>` | `mCreatedControls` (tracks live dynamically-spawned instances) | empty |
| `+0xa0` | 1 | `uint8_t` | `mInsertIntoParent` (`a2 & 1` from `_populateFactoryComponent`: `1` = insert as sibling inside `owner->parent`, `0` = insert as child of `owner`) | `1` |
| `+0xa4` | 4 | `int32_t` | `mMaxChildrenSize` (`"max_children_size"`, `0` = unlimited) | `0` |
| `+0xa8` | 4 | `uint32_t` | `mInsertLocation` (`"insert_location"`: `"front"` -> `0`, anything else / default `"back"` -> `1`, `0x6f76710..0x6f7676c`) | `1` (`Back`) |

### 8.2 Runtime Create, Destroy, and Capacity Pruning

Factories are indexed on `ScreenView` at `+200..+208` (registered during `ScreenView` tree scan at `0x74afd4c`, component bitmask `qword_14CF50B8`).

1. **Create (`ScreenView` `0x74ffd14` -> `FactoryComponent::createControl` `0x6fc5d8c`):**
   - `0x74ffd14` searches all registered factory controls matching `factoryName == control.name || factoryName == factory.mFactoryName`, then calls `sub_6FC5D8C(factory, propertyBag, ...)`.
   - Marks `VisualTree` dirty bit `1` (`0x7500100`), plus bit `16` if screen is not yet fully active (`(v5+1412 & 1) == 0`, `0x750011c`).
   - Inside `sub_6FC5D8C`:
     1. Prunes expired `weak_ptr` entries from `mCreatedControls` (`sub_6FCE670`, `0x6fc5df4`).
     2. Reads `"name"` from `propertyBag`. If `propertyBag["exclusive"] == true`, calls `destroyControl(name)` (`sub_6FCE78C`, `0x6fc5e78`) first!
     3. Resolves target parent: `mInsertIntoParent != 0 ? owner->getParent() : owner` (`0x6fc60b8..0x6fc6190`).
     4. **Template path (`mControlTemplate != null`):** clones `mControlTemplate` into `targetParent` at `mInsertLocation` via `sub_6F69DAC` (`0x6fc61b0`).
     5. **Dynamic ID path (`mControlIds`):** looks up `propertyBag["control_id"]` in `mControlIds`; collects all `$`-prefixed keys (`*key == '$'`) from `propertyBag` overlaid with captured `mFactoryVariables` (`0x6fc61f8..0x6fc62b0`), and builds a fresh subtree via `UIControlFactory::createControlTree` (`sub_6F69804`, `0x6fc6304`) at `mInsertLocation`.
     6. Renames root of created control if `"name"` was non-empty (`0x6fc63b0`).
     7. Walks created subtree DFS (`0x6fc63d4..0x6fc654c`), invoking `sub_6F65020(node, propertyBag)` (propagates property bag) and `sub_6F5DF70` on any descendant `GridComponent`.
     8. Registers subtree with `VisualTree` (`vtable+64` at `0x6fc6598`), appends `weak_ptr` to `mCreatedControls` (`+0x88`), and runs `_pruneMaxChildren` (`sub_6FCEA68`, `0x6fc6630`).
2. **Capacity Pruning (`sub_6FCEA68`, `0x6fcea68`):**
   - If `mMaxChildrenSize >= 1`: loops `while targetParent.children.len() > mMaxChildrenSize`:
     - If `mInsertLocation == 1` (`Back`): pops **front** (oldest child, `sub_6F678C4`, `0x6fceb14`).
     - If `mInsertLocation == 0` (`Front`): pops **back** (oldest child, `sub_6F67AA0`, `0x6fceae8`).
3. **Destroy Single (`ScreenView` `0x75001d4` -> `FactoryComponent::destroyControl` `0x6fce78c`):**
   - Iterates `mCreatedControls`; removes expired entries and destroys any control whose `mName == targetName` via `sub_6FCEBA4` (unregisters from `VisualTree::vtable+80`, notifies parent, detaches via `sub_6F65974`), then marks `VisualTree` dirty bit `1` (`0x7500240`).
4. **Destroy All (`ScreenView` `0x7500464` -> `FactoryComponent::destroyAllControls` `0x6fcedec`):**
   - Destroys every live control in `mCreatedControls` via `sub_6FCEBA4`, clears `mCreatedControls`, and marks `VisualTree` dirty bit `1` (`0x75004d0`).
