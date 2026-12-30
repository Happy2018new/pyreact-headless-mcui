# Specification 02-Delta: Windows 3.11 Ground Truth & NetEase ModSDK Python Wrapper Audit

> **Binary Provenance**:
> - **Windows x64**: Minecraft Bedrock NetEase Edition **3.11** (`nemc-Minecraft.Windows.unpacked.exe.i64`, image base `0x140000000`)
> - **Android ARM64 Baseline**: `libminecraftpe.so.i64` (documented in [spec_02_interactive_binding.md](spec_02_interactive_binding.md))
> - **Live Python Reflection**: NetEase 3.11 Windows client (`3.11.0.499929`), reflected from `mod.client.ui.*` and native `gui` module in pure-background mode (`scratch/netease311_modsdk_audit.json`, 13 control classes, 139 `ScreenNode` public attributes, 364 `gui.*` native functions).
>
> **Purpose**: Record every verified delta between Android `libminecraftpe.so`, Windows `Minecraft.Windows.exe`, NetEase's Python `mod.client.ui.*` wrapper layer, and the earlier relaxed `pyreact-headless-mcui` implementation so that headless simulation is a **strict / sound** Windows 3.11 equivalent with zero fabricated APIs and zero relaxed input semantics.

---

## 1. Windows 3.11 C++ Control Factory (`UIControlFactory::_createFromResolvedDef`)

Verified at **`0x1471d0680`** (master switch on control type enum):

| Case | JSON `type` | Populate Routine | Attached Interactive Components | `GestureComponent` Created? |
|---:|---|---|---|---|
| `0` | `button` | `0x1471d2370` | `ButtonComponent` (`0x1471d5720`), `InputComponent` (`0x1471e30f0`) | **CONDITIONAL ONLY**: calls `_populateGestureComponent` (`0x1471db580`) **iff** JSON `"is_handle_button_move_event": true`! |
| `3` | `dropdown` | inline in `0x1471d0680` | `ToggleComponent` (`0x1471f0210`), `DropdownComponent`, `InputComponent` | **NO** |
| `4` | `edit_box` | inline in `0x1471d0680` | `ButtonComponent`, `TextEditComponent` (`0x1471ee1b0`), `InputComponent` | **NO** |
| `8` | `input_panel` | inline in `0x1471d0680` | `InputComponent`, `GestureComponent` (`0x1471db580`) | **YES (unconditional)**; reads `"gesture_tracking_button"` (`+28`) and `"is_handle_button_move_event"` (`+17`, default `false`) |
| `14` | `scroll_view` | `0x1471d2460` | `InputComponent`, `ScrollViewComponent` (`0x1471e5f10`) | **NO** |
| `16` | `slider` | inline in `0x1471d0680` | `InputComponent`, `SliderComponent` (`0x1471e7180`) | **NO** |
| `17` | `slider_box` | inline in `0x1471d0680` | `InputComponent`, `SliderBoxComponent` | **NO** |
| `19` | `toggle` | inline in `0x1471d0680` | `InputComponent`, `ToggleComponent` | **NO** |

### Native `gui.set_handle_button_move_event` (`0x14b597c20`)
- Looks up the control's existing `GestureComponent` pointer.
- If `GestureComponent == nullptr` (e.g. a normal `button` created without `"is_handle_button_move_event": true`), it **returns `False` and NEVER creates a `GestureComponent`**.
- **Earlier Rust Headless Bug**: `control.rs` unconditionally attached `GestureComponent` to every `button`, and `engine.rs::fast_set_handle_button_move_event` called `c.gesture.get_or_insert_with(Default::default)` to lazily manufacture one.

---

## 2. Windows 3.11 C++ Interactive Widget & Input Pipeline Deltas

### 2.1 `GestureComponent::receive` (`0x147549250`) & `InputComponent::checkMultiTouch` (`0x1475499b0`)

| Event Type | Exact Windows 3.11 C++ Behavior | Critical Consequence |
|---|---|---|
| **Case 1 (`Button`)** | Resets `mTracking (+16) = 0`. If `event.button_id == mTrackingButton (+28)` and `state == 1 (down)`, sets `mTracking = 1`; otherwise zeroes `#gesture_mouse_delta_x/y` and writes `#gesture_delta_source`. | Only tracks presses matching `gesture_tracking_button`. |
| **Case 6 (`Hover`)** | **ONLY if `mHandleButtonMoveEvent (+17) == 1`** (does **not** require `mTracking == 1`!): emits `ScreenEvent` type `4 - hovered` (`3` = hover-in, `4` = hover-out). `ScreenController` (`0x1416389e0`) maps `ScreenEvent 3 -> TouchEvent 5 (TouchMoveIn)` and `ScreenEvent 4 -> TouchEvent 6 (TouchMoveOut)`. | 1. A normal `button` without `"is_handle_button_move_event": true` has **NO `GestureComponent`** -> **NEVER emits `TouchMoveIn (5)` or `TouchMoveOut (6)`** (even while pressed and dragged out!).<br>2. A `button` WITH `"is_handle_button_move_event": true` emits `TouchMoveIn (5)` / `TouchMoveOut (6)` on **every** hover transition, even before press. |
| **Case 7 (`PointerMove`)** | While `mTracking (+16) == 1`: fetches sibling `InputComponent* v18`.<br>**Gate 1**: `if (*(BYTE*)(v18 + 100) != 1) return 0;` (`enable_multi_touch` MUST be `1`!).<br>**Gate 2**: `v19 = sub_1475499B0(v18, /*allow_if_neg1=*/0)`: reads `MiscData->currentTouchId (+976)`; if `currentTouchId == -1` (**PC mouse!**), returns **`0`**!<br>Only when `v19 != 0 && mHandleButtonMoveEvent (+17) != 0 && (\|x - last_x\| > 0.001 \|\| \|y - last_y\| > 0.001)` does it emit `ScreenEvent 2` -> `ScreenController` (`0x1416384e0`) -> `TouchEvent 4 (TouchMove)`. | **DOUBLE-BLOCKED ON WINDOWS PC MOUSE (`InputMode::Mouse`)**:<br>1. `ScreenNode.AddTouchEventHandler` checks `device_input_mgr.check_is_not_touch_mode()`, so `enable_multi_touch == 0` in PC mode.<br>2. Even if `enable_multi_touch` were `1`, PC mouse has `currentTouchId == -1`, so `checkMultiTouch(..., 0)` returns `0`.<br>Result: **`TouchMove (4)` NEVER fires in PC Mouse mode** — even if `"is_handle_button_move_event": true` is set in JSON! It ONLY fires in **Touch mode (`InputMode::Touch`)** on a control that has `GestureComponent` with `mHandleButtonMoveEvent == true`. |

> **Android `.so` vs Windows `.exe` Difference**: Android `GestureComponent::receive` fell through when `enable_multi_touch == 0`, whereas Windows 3.11 (`0x147549250`) explicitly checks `if (*(BYTE*)(v18 + 100) != 1) return 0;` AND calls `sub_1475499B0(v18, 0)` which rejects `currentTouchId == -1`.

### 2.2 `ButtonComponent::receive` (`0x147989fc0`) & `InputComponent::_emitButtonEvent` (`0x14754e8d0`)

Verified pseudocode in `0x147989fc0`:
```cpp
// Event 6 (Hover):
if (mAllowHoverStyle == 0 && input_mode == 3 /*GamePad*/)
    return !mConsumeEvent;
mHovered = event.hovered; // +81
if (event.hovered == 0 && mPressed == 1) // +80
    mPressed = 0; // <-- CLEARS mPressed ON DRAG-OUT!
_updateVisuals();
```
And in `InputComponent::_emitButtonEvent` (`0x14754e8d0` + `ScreenController` `0x141637b30`):
```cpp
// On Button Up (a4 == 0):
bool is_cancel = (input_mode != 3 /*GamePad*/) && !point_in_control(owner, pointer_pos);
// ScreenController: is_cancel ? TouchCancel(3) : TouchUp(0)
```

| Interaction Step (While Mouse/Touch Held) | Real Windows 3.11 Visual (`ButtonComponent`) | Real Windows 3.11 Callback (`GestureComponent` absent vs present) | Earlier Rust Headless Bug |
|---|---|---|---|
| Press inside button | `mPressed=1` -> `/pressed` | `TouchDown (1)` | Matched |
| Drag **OUT** while still held | `Event 6 (hovered=0)` clears **`mPressed=0, mHovered=0`** -> skin pops UP to **`/default`** | Absent: **NO `TouchMoveOut`**!<br>Present (`is_handle_button_move_event: true`): emits `TouchMoveOut (6)` | Rust unconditionally emitted `TouchMoveOut (6)` even without `GestureComponent`, masking OreUI's `_pressed` desync bug! |
| Drag **BACK IN** while still held | `Event 6 (hovered=1)` sets `mHovered=1` (Mouse) while **`mPressed` STAYS `0`** -> skin shows **`/hover` (RAISED UP)**, NEVER `/pressed`! (Touch mode: stays `/default`) | Absent: **NO `TouchMoveIn`**!<br>Present: emits `TouchMoveIn (5)` | Rust erroneously set `b.pressed = inside` (`true`), re-sinking the button to `/pressed` and emitting `TouchMoveIn (5)` unconditionally! |
| Release **OUTSIDE** | `/default` | `TouchCancel (3)` | Matched |
| Release **BACK INSIDE** (after drag-out & back-in) | Mouse: `/hover`; Touch: `/default` | **`TouchUp (0)`** (`is_cancel = !point_in_control(...) == false`) | Matched |

### 2.3 Other 4 Interactive Primitives (`Slider`, `Toggle/Dropdown`, `EditBox`, `ScrollView`)

| Primitive | Windows 3.11 Address | Parity vs Android `spec_02` |
|---|---|---|
| **`SliderComponent`** | `0x1471a3dc0` (`receive`), `0x1471a3f20` (`_handleButtonEvent`), `0x1471a4530` (`_handleHover`), `0x1471a5250` (`_handleSliderMove`) | **Identical to `spec_02`**: does NOT check `enable_multi_touch` or `currentTouchId`, so `Event 7 (PointerMove)` drags smoothly at 60fps in **BOTH PC Mouse and Touch**! Press sets `mDragging (+52) = 1` only; Move locks main axis (`\|delta[main]\| > 1.0`) or aborts on cross-axis (`\|delta[cross]\| > 1.0`); once `mDragLocked (+53) == 1`, continues outside rect; Up commits iff `mHovered \|\| mDragLocked`. |
| **`ToggleComponent` / `DropdownComponent`** | `0x1471bbd70` (`receive`), `0x1471bbde0` (`_handleButtonEvent`) | **Identical to `spec_02`**: handles `Event 1` (toggle/radio group), `Event 6` (hover), `Event 11` (clear hover), `Event 17` (focus). |
| **`TextEditComponent`** | `0x1471b4900` (`receive`) | **Identical to `spec_02`**: handles `Event 21` (deselect), `Event 6` (hover color swap), `Event 1` (focus/select), text editing. Note: `case 4` also attaches `ButtonComponent`. |
| **`ScrollViewComponent`** | `0x147557550` (`receive`), `0x147557700` (`_handleScrollbarButton`), `0x147557a40` (`_handlePointerMove`) | **Identical to `spec_02`**: `scrollbar_touch_button (+96)` handles thumb/track; `touch_box (+100)` handles touch drag and suppresses child button click (`return 0` Consume) when `total_drag_distance (+216) > drag_threshold (+120)` (`5.0f`). |
| **`gui.add_touch_event_handler`** | `0x14b581aa0` | Writes `enable_multi_touch -> InputComponent+100`, `swalllow_touch -> InputComponent+101`. |
| **`PyButtonHoverHandler`** | `0x14b5c60a0` | Emits `{"isHoverIn": bool, "PrevButtonDownID": str, "ButtonPath": str}` (+ `TouchPosX`, `TouchPosY` **only when `isHoverIn == True`**). |

---

## 3. Live NetEase 3.11 Python `mod.client.ui.*` Wrapper Audit

Reflected live from NetEase 3.11 (`3.11.0.499929`) via pure-background probe (`netease311_modsdk_audit.json`).

### 3.1 Enums
- `InputMode`: `Undefined = -1`, `Mouse = 0`, `Touch = 1`, `GamePad = 2` *(note: differs from Bedrock C++ internal `0=Undef, 1=Mouse, 2=Touch, 3=GamePad`!)*
- `TouchEvent`: `TouchUp = 0`, `TouchDown = 1`, `TouchCancel = 3`, `TouchMove = 4`, `TouchMoveIn = 5`, `TouchMoveOut = 6`, `TouchScreenExit = 7`
- `HoverEvent`: `HoverMoveOut = 0`, `HoverMoveIn = 1`
- `ButtonState`: `Up = 0`, `Down = 1`

### 3.2 Real Wrapper Filter & Registration Rules (`ButtonUIControl` & `ScreenNode`)
1. **`ButtonUIControl.__init__`**: sets `self.mIsPC = (clientApi.GetPlatform() == 0)`.
2. **`ButtonUIControl.AddTouchEventParams(self, args=None)`**:
   - Stores `self.buttonArgs = args` and calls `ScreenNode.AddTouchEventHandler(...)` -> `gui.add_touch_event_handler(...)` (setting `enable_multi_touch` via `device_input_mgr.check_is_not_touch_mode()`, i.e. `False` in PC mouse mode, `True` in Touch mode) + `gui.set_trackpad_button_id(...)` (no-op if no `GestureComponent`).
   - **Gating rule**: Calling `SetButtonTouch*Callback(...)` **WITHOUT** calling `AddTouchEventParams()` never registers `OnButtonTouchCallback` with C++, so **zero touch callbacks fire**!
   - Injects `args["AddTouchEventParams"] = self.buttonArgs` into the callback dict.
3. **`ButtonUIControl.AddHoverEventParams(self, args=None)`**:
   - Stores `self.buttonHoverArgs = args` and calls `_addButtonHoverEventHandler` which **checks `if self.mIsPC:`** (no-op on non-PC platforms `platform != 0`!).
   - **Gating rule**: Calling `SetButtonHoverInCallback` / `SetButtonHoverOutCallback` **WITHOUT** calling `AddHoverEventParams()` never registers `OnButtonHoverCallback` with C++, so **zero hover callbacks fire**!
   - **`OnButtonHoverCallback` runtime filter**: queries `GetToggleOption(OptionId.INPUT_MODE)` and **suppresses hover callbacks when `INPUT_MODE == 1` (Touch mode)**!
   - Injects `args["AddHoverEventParams"] = self.buttonHoverArgs` into the callback dict.
4. **`ButtonUIControl.SetButtonTouchMoveCallback(self, callback)`**:
   - **ONLY assigns `self.onButtonTouchMoveCallback = callback`**. It NEVER calls `gui.set_handle_button_move_event` and NEVER mutates C++ components!

### 3.3 Fabricated / Mismatched Methods Removed From `mock_modsdk`

Every public attribute on `mock_modsdk` classes MUST be a strict subset of real NetEase 3.11 `dir()` (enforced by automated unit test in `test_mock_modsdk.py`):

| Class | Old `mock_modsdk` (Invalid in Real 3.11) | Real NetEase 3.11 Truth | Action |
|---|---|---|---|
| `ButtonUIControl` | `SetHandleButtonMoveEvent` | **Does NOT exist** (only raw C++ `gui.set_handle_button_move_event` exists, and it fails without `GestureComponent`) | **DELETED** |
| `ButtonUIControl` | `SetButtonTouchMoveCallback` auto-enabling `handle_button_move_event` | Only stores Python callback | **REMOVED side-effect** |
| `BaseUIControl` | `SetClipChildren` | **`SetClipsChildren`** + **`GetClipsChildren`** | **RENAMED + added getter** |
| `BaseUIControl` | `ResetAnimation` | **`resetAnimation`** (lowercase `r`) | **RENAMED** |
| `BaseUIControl` | `asToggle` / `ToggleUIControl` | **`asSwitchToggle`** / **`SwitchToggleUIControl`** | **RENAMED** |
| `BaseUIControl` | `AddPropertyAnimation`, `PlayPropertyAnimation`, `PausePropertyAnimation`, `StopPropertyAnimation`, `RemovePropertyAnimation` | **Do NOT exist** (real methods are `SetAnimation`, `PlayAnimation`, `PauseAnimation`, `StopAnimation`, `RemoveAnimation`) | **DELETED** |
| `BaseUIControl` | `SetUiSoundCancel`, `GetName`, `GetChildren`, `GetAlpha` | **Do NOT exist** on `BaseUIControl` (`GetChildrenName` is on `ScreenNode`) | **DELETED** |
| `GridUIControl` | `SetStackGridItemCount` | **Does NOT exist** on `GridUIControl` (real method is `ScreenNode.SetStackGridCount`) | **DELETED** from `GridUIControl`; added to `ScreenNode` |
| `ImageUIControl` | `SetRotateAngle` | **Does NOT exist** (real methods: `Rotate`, `RotateAround`, `GetRotateAngle`, `SetRotatePivot`, `GetRotatePivot`) | **DELETED**; added `GetRotateAngle` |
| `ScreenNode` | `RegisterUIAnimations` | **Does NOT exist** on `ScreenNode` (real method is `clientApi.RegisterUIAnimations(data, override=True)`) | **MOVED** to `extraClientApi` |

### 3.4 Real NetEase 3.11 Public API Whitelist (13 Control Classes + `ScreenNode`)

- **`BaseUIControl` (61)**: `FullPath`, `GetAnchorFrom`, `GetAnchorTo`, `GetChildByName`, `GetChildByPath`, `GetClipOffset`, `GetClipsChildren`, `GetFullPosition`, `GetFullSize`, `GetGlobalPosition`, `GetLayer`, `GetMaxSize`, `GetMinSize`, `GetPath`, `GetPosition`, `GetPropertyBag`, `GetSize`, `GetVisible`, `IsAnimEndCallbackRegistered`, `PauseAnimation`, `PlayAnimation`, `RemoveAnimEndCallback`, `RemoveAnimation`, `SetAlpha`, `SetAnchorFrom`, `SetAnchorTo`, `SetAnimEndCallback`, `SetAnimation`, `SetClipOffset`, `SetClipsChildren`, `SetFullPosition`, `SetFullSize`, `SetGlobalPosition`, `SetLayer`, `SetMaxSize`, `SetMinSize`, `SetPosition`, `SetPropertyBag`, `SetSize`, `SetTouchEnable`, `SetVisible`, `StopAnimation`, `SupportedAnimProperties`, `asButton`, `asGrid`, `asImage`, `asInputPanel`, `asItemRenderer`, `asLabel`, `asMiniMap`, `asNeteaseComboBox`, `asNeteasePaperDoll`, `asProgressBar`, `asScrollView`, `asSelectionWheel`, `asSlider`, `asStackPanel`, `asSwitchToggle`, `asTextEditBox`, `getUISubClasses`, `resetAnimation`.
- **`ButtonUIControl` (+13)**: `AddHoverEventParams`, `AddTouchEventParams`, `OnButtonHoverCallback`, `OnButtonTouchCallback`, `SetButtonHoverInCallback`, `SetButtonHoverOutCallback`, `SetButtonScreenExitCallback`, `SetButtonTouchCancelCallback`, `SetButtonTouchDownCallback`, `SetButtonTouchMoveCallback`, `SetButtonTouchMoveInCallback`, `SetButtonTouchMoveOutCallback`, `SetButtonTouchUpCallback`.
- **`InputPanelUIControl` (+7)**: `GetIsModal`, `GetIsSwallow`, `GetOffsetDelta`, `ResetDrag`, `SetIsModal`, `SetIsSwallow`, `SetOffsetDelta`.
- **`SwitchToggleUIControl` (+2)**: `GetToggleState`, `SetToggleState`.
- **`SliderUIControl` (+2)**: `GetSliderValue`, `SetSliderValue`.
- **`ScrollViewUIControl` (+6)**: `GetScrollViewContentControl`, `GetScrollViewContentPath`, `GetScrollViewPercentValue`, `GetScrollViewPos`, `SetScrollViewPercentValue`, `SetScrollViewPos`.
- **`TextEditBoxUIControl` (+4)**: `GetEditText`, `SetEditBoxReturnKeyType`, `SetEditText`, `SetEditTextMaxLength`.
- **`LabelUIControl` (+13)**: `DisableTextShadow`, `EnableTextShadow`, `GetText`, `GetTextAlignment`, `GetTextColor`, `GetTextLinePadding`, `IsTextShadowEnabled`, `SetText`, `SetTextAlignment`, `SetTextColor`, `SetTextFont`, `SetTextFontSize`, `SetTextLinePadding`.
- **`ImageUIControl` (+21)**: `GetClipDirection`, `GetGlobalRotateAngle`, `GetGlobalRotatePoint`, `GetRotateAngle`, `GetRotatePivot`, `GetRotateRect`, `Rotate`, `RotateAround`, `SetClipDirection`, `SetImageAdaptionType`, `SetRotatePivot`, `SetSprite`, `SetSpriteClipRatio`, `SetSpriteColor`, `SetSpriteGray`, `SetSpritePlatformFrame`, `SetSpritePlatformHead`, `SetSpritePlatformHeadById`, `SetSpriteUV`, `SetSpriteUVSize`, `SetUiAnimFlipbookEndEventEnabled`.
- **`GridUIControl` (+2)**: `GetGridItem`, `SetGridDimension`.
- **`StackPanelUIControl` (+2)**: `GetOrientation`, `SetOrientation`.
- **`ItemRendererUIControl` (+2)**: `GetUiItem`, `SetUiItem`.
- **`NeteasePaperDollUIControl` (+4)**: `GetModelId`, `RenderBlockGeometryModel`, `RenderEntity`, `RenderSkeletonModel`.
- **`ScreenNode` (key verified methods added/retained)**: `Clone`, `Create`, `Destroy`, `GetAllChildrenPath`, `GetBaseUIControl`, `GetChildrenName`, `OnActive`, `OnDeactive`, `RemoveChildControl`, `SetIgnoreButtonHoverStyle`, `SetRemove`, `SetScreenVisible`, `SetStackGridCount`, `Update`, `UpdateScreen`.

### 3.5 Live-Verified Pointer Query APIs (`ActorMotionComponentClient.GetMousePosition` & `extraClientApi.GetTouchPos`)

Verified live on NetEase 3.11 Windows (`3.11.0.499929`, `render_view = 1768x1068`, `gui_scale = 4.0`, `GetScreenSize() = (442.0, 267.0)`, Win32 non-DPI `GetClientRect = 1178x711`) using pure-background Win32 `PostMessageW(hwnd, WM_MOUSEMOVE / WM_LBUTTONDOWN / WM_LBUTTONUP)` with zero focus steal:

1. **`clientApi.GetEngineCompFactory().CreateActorMotion(clientApi.GetLocalPlayerId()).GetMousePosition()`**:
   - Native handler: `gui.get_mouse_position` (`0x14b5bc8f0`, registered at `0x14b5b71fb`).
   - Python wrapper bytecode: `if self.mIsPC: return gui.get_mouse_position(); return None` (returns `None` on non-PC platforms `platform != 0`).
   - **Coordinate space**: returns **exact UI logical coordinates `(ui_x, ui_y)`** in `[0..screen_w, 0..screen_h]` — identical to `TouchPosX/TouchPosY` and `GetGlobalPosition()` (e.g., `PostMessageW` `(400, 300)` -> `(150.0, 112.75)`; held drag `(640, 420)` -> `(240.0, 157.75)`).
   - **Held drag behavior**: updates in real time while left mouse button is held and moved, making it the official, supported ModSDK mechanism for continuous PC pointer-drag tracking on `button` controls where `TouchMove (4)` is C++-blocked!
   - Live `ActorMotionComponentClient` public `dir()` whitelist (22): `BeginSprinting`, `Destroy`, `EndSprinting`, `GetEntityId`, `GetInputVector`, `GetKey`, `GetMotion`, `GetMousePosition`, `GetTag`, `LockInputVector`, `LockVerticalMove`, `SetKey`, `SetMotion`, `SetRotationSpeed`, `SetSpeedInLiquid`, `SetTag`, `UnLockVerticalMove`, `UnlockInputVector`, `inputMoveVector`, `mEntityId`, `mIsPC`, `motion`.
2. **`clientApi.GetTouchPos()`**:
   - Returns `(ui_x, ui_y)` in UI logical coordinates of the **last pointer-down press position** (does not update on passive mouse move or mid-drag move).
