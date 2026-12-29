# Spec 05 — PyreactMC Runtime, `pyreact-ore-ui` Harness, and NetEase 3.11 Vanilla Assets

> Implementation-ready white-box reference derived strictly from source inspection of:
> - `d:\Happy2018newの个人文件\GitHub\PyreactMC` (read-only reference)
> - `d:\Happy2018newの个人文件\GitHub\pyreact-ore-ui` (read-only reference)
> - `D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data\` (read-only game assets)

---

## 1. PyreactMC ModSDK Surface & Runtime Architecture

### 1.1 Package & File Map

```text
PyreactMC/
├── jsonui/
│   └── PyreactBase.json            # 428 lines — static JsonUI screen pool & Primitive templates
├── pyreact/
│   ├── __init__.py                 # Public exports (`from pyreact import *`)
│   ├── native.py                   # Centralized ModSDK UI API wrapper + measure_text()
│   ├── host.py                     # PyreactScreenNode, SafeAreaProbeScreen, Root, runtime_init()
│   ├── navigator.py                # 16-slot native UI stack navigator + NavigatorScreen
│   ├── reconciler.py               # Fiber tree, mount/update/unmount, key-based child diff
│   ├── layout.py                   # RN/Yoga-subset flexbox layout engine + 2-pass measure/apply
│   ├── renderer.py                 # Style visible/zIndex + visual-only fast path (opacity/transform)
│   ├── primitives.py               # 9 Primitives: Panel, Label, Image, Item, PaperDoll, Input, Slider, ScrollView, Button
│   ├── hooks.py                    # use_state, use_ref, use_effect, use_memo, use_callback, use_animation_frame, use_event, use_custom_event
│   ├── animation.py                # Animation, Easing, _AnimatedTimeline, style interpolation
│   ├── style.py                    # Style, Translate, Scale, layout/visual/paint classification
│   ├── constants.py                # Color, Colors, FontSize, Flex*, Align*, Justify*, Position, Display, ButtonState, TextAlignment, ImageAdaptionType, PaperDollRenderType
│   ├── component.py                # @Component decorator
│   ├── element.py                  # Element, normalize_children, create_element, resolve_element
│   ├── debug.py                    # Clipboard IPC debug server (dump_tree, click, set_input, set_slider, scroll, navigator)
│   └── composites/
│       ├── animated.py             # Animated (enter/exit/transition via Panel)
│       ├── dropdown.py             # Dropdown (Button + Modal + ListView)
│       ├── filled_button.py        # FilledButton (Button + solid-color Image buttonBuilder)
│       ├── list_view.py            # ListView (ScrollView + Panel + optional numColumns rows)
│       ├── modal.py                # Modal (GetScreenSize + GetGlobalPosition inverse offset + transparent Button)
│       ├── safe_area.py            # SafeArea (subscribes to SafeAreaProbeScreen insets)
│       └── toggle.py               # Toggle (simulated via Button + 4 vanilla toggle textures; no ToggleUIControl)
└── examples/
    ├── CounterDemo.py              # Minimal counter with SafeArea, Label, Button
    ├── Game2048Demo.py             # 4x4 2048 game with OnKeyPressInGame, OnGamepadStickClientEvent, Animated
    └── AnimationDemo.py            # Fullscreen 320x210 5-scene motion lab (Shop/Loadout/Alerts/Dialog/Stress + FpsMeter)
```

---

### 1.2 Complete ModSDK API Inventory (PyreactMC Core + Examples)

Every single ModSDK symbol called anywhere in `PyreactMC` is listed below. No other `mod.*` APIs are imported or invoked by PyreactMC.

#### A. `mod.client.extraClientApi` Module-Level Functions

| API Call | Call Site(s) | Exact Arguments | Expected Return Type / Shape | Notes |
|---|---|---|---|---|
| `GetScreenNodeCls()` | `native.py:9` | `()` | `type` (`ScreenNode` base class) | Subclassed by `PyreactScreenNode` and `SafeAreaProbeScreen`. |
| `GetViewBinderCls()` | `native.py:10` | `()` | `class` (`ViewBinder`) | Accessed for bitmask flags `BF_EditChanged`, `BF_EditFinished`, `BF_SliderChanged`, `BF_SliderFinished`. |
| `GetViewViewRequestCls()` | `native.py:11` | `()` | `class` (`ViewRequest`) | Accessed for `ViewRequest.Refresh` (returned by slider binder callback). |
| `GetEngineNamespace()` | `host.py:341,871,879,886,893` | `()` | `str` (e.g. `"Minecraft"`) | Used in `ListenForEvent` / `UnListenForEvent`. |
| `GetEngineSystemName()` | `host.py:342,872,880,887,894` | `()` | `str` (e.g. `"Engine"`) | Used in `ListenForEvent` / `UnListenForEvent`. |
| `GetEngineCompFactory()` | `native.py:159`, `debug.py:33`, `AnimationDemo.py:1390` | `()` | `EngineCompFactory` | Only `.CreateGame(levelId)` is called inside PyreactMC. |
| `GetLevelId()` | `native.py:160`, `debug.py:34`, `AnimationDemo.py:1391` | `()` | `str` | Passed to `CreateGame(levelId)`. |
| `RegisterUI(namespace, uiName, clsPath, screenDef)` | `native.py:128` | `(str, str, str, str)` | `bool` (`False` treated as failure) | Called for `PyreactRuntime.safe_area_probe` and `PyreactRuntime.navigator_screen_00..15`. |
| `CreateUI(namespace, uiName, createParams)` | `native.py:134` | `(str, str, dict\|None)` | `ScreenNode\|None` | Used by `SafeAreaProbeScreen` with `{"isHud": 1}`. |
| `PushScreen(namespace, uiName, createParams)` | `native.py:139` | `(str, str, dict\|None)` | `ScreenNode\|None` | Used by `navigator.push/replace/reset` with `{"__pyreact_navigator_id": str, "__pyreact_entry_key": str}`. |
| `PopTopUI()` | `native.py:144` | `()` | `bool` (`False` treated as failure) | Pops actual topmost UI (native or PushScreen); triggers `PopScreenAfterClientEvent`. |
| `GetTopUI()` | `native.py:149` | `()` | `str\|None` | Returns topmost UI name; `navigator` matches against `(slot.screen_name, slot.screen_def, slot.ui_name, "navigatorScreenBase")`. |
| `GetTopScreen()` | `native.py:154` | `()` | `ScreenNode\|None` | Returns topmost PushScreen `ScreenNode` instance (`is` identity checked against `entry._host`). |

> **Note:** `GetClientSystemCls()` and `RegisterSystem()` are called by host mod entrypoints (shown in `README.md`), not inside `pyreact/`.

#### B. `ClientSystem` Methods (passed into `runtime_init(client_system)`)

| Method | Call Site(s) | Exact Arguments | Notes |
|---|---|---|---|
| `ListenForEvent(ns, sysName, eventName, instance, func[, priority])` | `host.py:870-899,911` | `(str, str, str, obj, callable, int=0)` | Priority `10` for `UiInitFinished`; `0..10` for `use_event`/`use_custom_event`. |
| `UnListenForEvent(ns, sysName, eventName, instance, func[, priority])` | `host.py:921` | `(str, str, str, obj, callable, int=0)` | Exact same tuple of arguments used in `ListenForEvent`. |

#### C. `ViewBinder` & `ViewRequest` Constants

| Constant | Call Site(s) | Usage |
|---|---|---|
| `ViewBinder.BF_EditChanged` | `host.py:488` | Combined via bitwise `\|` with `BF_EditFinished`. |
| `ViewBinder.BF_EditFinished` | `host.py:488` | Attached to dynamic handler `.binding_flags`. |
| `ViewBinder.BF_SliderChanged` | `host.py:643` | Combined via bitwise `\|` with `BF_SliderFinished`. |
| `ViewBinder.BF_SliderFinished` | `host.py:643` | Attached to dynamic handler `.binding_flags`. |
| `ViewRequest.Refresh` | `host.py:653` | Returned from slider binder handler. |

#### D. `ScreenNode` Base Class Methods, Lifecycle & Attributes

| Member | Call Site(s) | Exact Signature & Semantics |
|---|---|---|
| `__init__(self, namespace, name, param)` | `host.py:97,152` | Base constructor; `param` is `dict\|None` passed from `CreateUI`/`PushScreen`. |
| `Create(self)` | `host.py:99,184`, `navigator.py:801` | Lifecycle hook called once when native JsonUI screen is created. Note: root control `GetSize()` may still return `(0, 0)` here! |
| `Update(self)` | `host.py:103,200`, `navigator.py:817` | Per-frame UI update hook (game tick / UI update). Drives dirty component rerender, flexbox layout, controlled Input/Slider sync, clipboard debug poll, and effect flush. |
| `Destroy(self)` | `host.py:107,233`, `navigator.py:822` | Lifecycle hook called on screen destruction. Unmounts root fiber, unbinds dynamic ViewBinders, notifies `navigator`. |
| `OnActive(self)` | `host.py:188`, `navigator.py:811` | Called when screen becomes top of stack again. Sets `_pyreact_active = True`, `_ACTIVE_HOST[0] = self`, calls `schedule_layout()`. |
| `OnDeactive(self)` | `host.py:194`, `navigator.py:814` | Called when screen is covered by another screen. Sets `_pyreact_active = False`. |
| `self.screen_name` | `host.py:483,522,638,677` | `str` attribute populated by ModSDK `ScreenNode` (e.g. `"PyreactBase.navigatorScreen00"` or `"navigatorScreen00"`). Required for `_process_default` / `_process_default_unregister`. |
| `GetBaseUIControl(self, path)` | `native.py:73`, `debug.py:178,215,259` | `(str) -> BaseUIControl\|None`. Path starts with `/` (e.g. `"/root/panel_tmpl"`). |
| `Clone(self, templatePath, parentPath, newName, syncRefresh, forceUpdate)` | `native.py:105` | `(str, str, str, bool, bool) -> bool`. PyreactMC ALWAYS passes `syncRefresh=False, forceUpdate=False` and batches a single `UpdateScreen(True)` at commit boundary. |
| `RemoveChildControl(self, control)` | `native.py:119`, `primitives.py:1487` | `(BaseUIControl) -> bool`. Removes `control` and its entire native subtree. |
| `UpdateScreen(self, forceUpdate)` | `native.py:124` | `(bool) -> None`. PyreactMC passes `True`. Flushes pending Clone/SetSize/SetPosition/SetVisible/SetAlpha/Remove operations to native UI layout/renderer. |
| `_process_default(self, boundMethod, screenName)` | `host.py:510,664` | Internal ModSDK `ScreenNode` method that registers a dynamically-created class method decorated with `.binding_flags` and `.binding_name` onto the native ViewBinder registry. |
| `_process_default_unregister(self, boundMethod, screenName)` | `host.py:526,681` | Unregisters a dynamic ViewBinder method during `Destroy()`. |

#### E. `BaseUIControl` Methods & Type Adapters

| Method | Call Site(s) | Exact Arguments | Return Type | Notes |
|---|---|---|---|---|
| `SetVisible(visible, forceUpdate)` | `native.py:79` | `(bool, bool)` | `None` | PyreactMC passes `forceUpdate=False` by default. |
| `SetLayer(layer, syncRefresh, forceUpdate)` | `native.py:86` | `(int, bool, bool)` | `None` | PyreactMC passes `(int(layer), False, False)`. (Note: `pyreact-ore-ui` also calls 2-arg `SetLayer(layer, False)`). |
| `SetSize(size, resizeChildren)` | `native.py:184` | `((float, float), bool)` | `None` | Default `resizeChildren=True`; `ScrollViewPrimitive` explicitly passes `False` when sizing `scrolling_content`. |
| `GetSize()` | `native.py:169,278`, `dropdown.py:306` | `()` | `(float, float)` | Returns pixel size `(w, h)` in JsonUI logical coordinates. |
| `SetPosition(pos)` | `layout.py:1286`, `renderer.py:121`, `primitives.py` | `((float, float),)` | `None` | Position relative to native parent's top-left (all templates use `anchor_from/to: "top_left"`). |
| `GetGlobalPosition()` | `native.py:177`, `dropdown.py:300`, `modal.py:56` | `()` | `(float, float)` | Global `(x, y)` in current screen's JsonUI coordinate space. |
| `SetAlpha(alpha)` | `layout.py:1287`, `renderer.py:135`, `primitives.py` | `(float,)` | `None` | Range `0.0..1.0`. PyreactMC ignores native `propagate_alpha` and computes `inherited_opacity * color.a` in Python. |
| `SetMaxSize(size)` | `native.py:268,270,285` | `((float, float),)` | `None` | `(0.0, 0.0)` means unlimited; `(max_width, 99999.0)` enables wrapping for `measure_text`. Called on `label` (which inherits `BaseUIControl`). |
| `GetPropertyBag()` | `host.py:617`, `debug.py:231` | `()` | `dict\|None` | Used by `Slider` to read/preserve property bag before updating `#slider_value`. |
| `SetPropertyBag(bag)` | `host.py:623`, `primitives.py:1007`, `debug.py:237` | `(dict,)` | `None` | Sets `{"#slider_steps": int, "#slider_value": float}` on Slider control. |
| `GetChildByPath(relPath)` | `primitives.py:1029` | `(str,)` | `BaseUIControl\|None` | Relative path starting with `/` (e.g. `"/scroll_mouse/scroll_view"`). |
| `GetChildren()` | `primitives.py:1330,1484` | `()` | `list[BaseUIControl]\|None` | Checked via `hasattr(control, "GetChildren")`. |
| `asLabel()` | `native.py:210`, `primitives.py:275,331` | `()` | `LabelUIControl\|None` | Casts to Label interface. |
| `asImage()` | `primitives.py:386,583,1402,1446` | `()` | `ImageUIControl\|None` | Casts to Image interface. |
| `asButton()` | `primitives.py:1382` | `()` | `ButtonUIControl\|None` | Casts to Button interface. |
| `asTextEditBox()` | `host.py:452,545`, `primitives.py:853`, `debug.py:181` | `()` | `TextEditBoxUIControl\|None` | Casts to TextEditBox interface. |
| `asSlider()` | `host.py:608,700`, `primitives.py:931`, `debug.py:219` | `()` | `SliderUIControl\|None` | Casts to Slider interface. |
| `asScrollView()` | `primitives.py:1037` | `()` | `ScrollViewUIControl\|None` | Casts to ScrollView interface. |
| `asItemRenderer()` | `primitives.py:618` | `()` | `ItemRendererUIControl\|None` | Casts to ItemRenderer interface. |
| `asNeteasePaperDoll()` | `primitives.py:774` | `()` | `NeteasePaperDollUIControl\|None` | Casts to NeteasePaperDoll interface. |

#### F. Typed `BaseUIControl` Subclass Methods

| Subclass | Method | Call Site(s) | Exact Signature | Semantics / Caveats |
|---|---|---|---|---|
| `LabelUIControl` | `SetText(text, syncSize=False)` | `native.py:272,284`, `primitives.py:325` | `(str, bool)` | Expects UTF-8 `str` bytes (Py2.7). `syncSize=True` synchronously updates control's `GetSize()` to laid-out text bounds. |
| `LabelUIControl` | `SetTextColor(rgb)` | `primitives.py:310` | `((float, float, float),)` | 3-tuple RGB in `0.0..1.0` (alpha set separately via `SetAlpha`). |
| `LabelUIControl` | `SetTextFontSize(scale)` | `native.py:240,256,257`, `primitives.py:342` | `(float,)` | Scale multiplier (`1.0` = `font_size: "normal"` = 10px in PyreactMC). `font_size_to_scale(fontSize) = float(fontSize) * 0.1`. |
| `LabelUIControl` | `SetTextLinePadding(pad)` | `native.py:236,250`, `primitives.py:282` | `(float,)` | Extra vertical spacing between wrapped lines (px). Must be set before `SetText`. |
| `LabelUIControl` | `SetTextAlignment(align)` | `native.py:244,260`, `primitives.py:295` | `(str,)` | `"left"` \| `"center"` \| `"right"`. |
| `LabelUIControl` | `EnableTextShadow()` | `native.py:265`, `primitives.py:300` | `()` | Enables 1px drop shadow. |
| `LabelUIControl` | `DisableTextShadow()` | `native.py:248,267`, `primitives.py:303` | `()` | Disables drop shadow. |
| `ImageUIControl` | `SetSprite(texPath)` | `primitives.py:393,537,1414,1416,1448` | `(str,)` | Resource-pack texture path without `.png` extension (e.g. `"textures/ui/white_bg"`). |
| `ImageUIControl` | `SetSpriteColor(rgb)` | `primitives.py:397,1417,1449` | `((float, float, float),)` | 3-tuple RGB in `0.0..1.0`. |
| `ImageUIControl` | `SetSpriteUV(uv)` | `primitives.py:402,540` | `((float, float),)` | Top-left pixel origin `(u, v)` in source texture. |
| `ImageUIControl` | `SetSpriteUVSize(uvSize)` | `primitives.py:407,543` | `((float, float),)` | Sub-rect pixel size `(w, h)` in source texture. |
| `ImageUIControl` | `SetRotatePivot(pivot)` | `primitives.py:411` | `((float, float),)` | Normalized rotation pivot `(px, py)` in `0..1`. |
| `ImageUIControl` | `Rotate(deltaAngle)` | `primitives.py:417` | `(float,)` | **Incremental** rotation in degrees (NOT absolute!). `ImagePrimitive` tracks `last` angle and passes `target - last`. |
| `ImageUIControl` | `SetSpriteGray(gray)` | `primitives.py:422` | `(bool,)` | Enables/disables grayscale shader. |
| `ImageUIControl` | `SetSpriteClipRatio(ratio)` | `primitives.py:426` | `(float,)` | Clip ratio `0.0..1.0` along template's `clip_direction` (default `"left"`). |
| `ImageUIControl` | `SetImageAdaptionType(adaptionType[, nineSliceData])` | `primitives.py:434,440` | `(str[, (L, R, T, B)])` | `adaptionType` in `{"normal", "filled", "oldNineSlice", "originNineSlice"}`. **CRITICAL:** `nineSliceData` tuple order is **`(left, right, top, bottom)`** (differs from JsonUI `[L, T, R, B]`!). |
| `ButtonUIControl` | `AddTouchEventParams(params)` | `primitives.py:1458` | `(dict,)` | Called once on mount with `{"isSwallow": True}`. |
| `ButtonUIControl` | `SetButtonTouchUpCallback(callback)` | `primitives.py:1459` | `(bound_method,)` | Callback MUST be a bound method on the `ScreenNode` class. Invoked as `callback(args)` where `args` is a `dict` containing `"ButtonPath": str`. |
| `TextEditBoxUIControl` | `GetEditText()` | `host.py:456,549`, `primitives.py:897` | `() -> str\|unicode\|None` | Returns current text inside edit box. |
| `TextEditBoxUIControl` | `SetEditText(text)` | `host.py:466`, `primitives.py:873,887`, `debug.py:194` | `(str,)` | Sets UTF-8 `str` content of edit box. |
| `SliderUIControl` | `GetSliderValue()` | `host.py:612,704`, `primitives.py:986`, `debug.py:230,239` | `() -> float` | Returns `0.0..1.0` when `steps == 1`, or `0.0..float(steps - 1)` when `steps > 1`. |
| `SliderUIControl` | `SetSliderValue(value)` | `host.py:624`, `primitives.py:976`, `debug.py:238` | `(float,)` | Sets slider numeric value; always preceded by `SetPropertyBag({"#slider_steps": steps, "#slider_value": value})`. |
| `ScrollViewUIControl` | `SetScrollViewPos(pos)` | `primitives.py:1053` | `(float,)` | Scrolls to pixel Y offset from top. |
| `ScrollViewUIControl` | `SetScrollViewPercentValue(percent)` | `primitives.py:1065` | `(float\|int,)` | Scrolls to percentage `0..100`. |
| `ScrollViewUIControl` | `GetScrollViewPos()` | `primitives.py:1077` | `() -> float` | Returns current top pixel offset. |
| `ItemRendererUIControl` | `SetUiItem(itemName, aux, isEnchanted, userData)` | `primitives.py:635` | `(str, int, bool, dict\|None)` | E.g. `("minecraft:diamond_sword", 0, True, None)`. Empty `{}` userData normalized to `None`. |
| `NeteasePaperDollUIControl` | `RenderEntity(params)` | `primitives.py:791` | `(dict,)` | Keys: `entity_id`, `entity_identifier`, `render_depth`, `scale`, `init_rot_x/y/z`, `molang_dict`, `rotation_axis`. |
| `NeteasePaperDollUIControl` | `RenderSkeletonModel(params)` | `primitives.py:793` | `(dict,)` | Keys: `skeleton_model_name`, `animation`, `animation_looped`, `render_depth`, `light_direction`, + common keys. |
| `NeteasePaperDollUIControl` | `RenderBlockGeometryModel(params)` | `primitives.py:795` | `(dict,)` | Keys: `block_geometry_model_name` + common keys. |

#### G. Engine Components (`GetEngineCompFactory()`)

| Component | Method | Call Site(s) | Exact Signature | Return Type / Shape |
|---|---|---|---|---|
| `GameComponent` (`CreateGame(levelId)`) | `GetScreenSize()` | `native.py:161` | `()` | `(float, float)` — Full client logical screen `(width, height)` in JsonUI coordinates. |
| `GameComponent` | `GetClipboardContent()` | `debug.py:415` | `()` | `str\|None` — Used only when `debug=True` in `Update()`. |
| `GameComponent` | `SetClipboardContent(text)` | `debug.py:517` | `(str,)` | `bool` — Used only when `debug=True` to write JSON IPC ack. |
| `GameComponent` | `GetFps()` | `AnimationDemo.py:1394` | `()` | `float` — Used by `FpsMeter` demo widget. |

#### H. ModSDK Controls / APIs **NOT** Used by PyreactMC Core

- **`ToggleUIControl`**, **`GridUIControl`**, **`StackPanelUIControl`**, **`InputPanelUIControl`**, **`SelectionWheelUIControl`**, **`MiniMapUIControl`**, **`ProgressBarUIControl`**: Never cast or called by PyreactMC. (`Toggle` composite uses `Button` + 4 vanilla toggle PNGs; `ListView` uses `ScrollView` + `Panel` rows.)
- **`CreateCustomAudio` / sound playback**: PyreactMC itself plays NO sounds (sound is added by `pyreact-ore-ui` in Section 2).
- **`OnScriptTickClient`**: NOT subscribed by PyreactMC. Frame updates are driven by `ScreenNode.Update()` and `GameRenderTickEvent`.

---

### 1.3 Runtime Architecture, Screen Lifecycle & Event Loops

#### 1. Initialization & Engine Events (`host.py:runtime_init`)

`pyreact.runtime_init(client_system, debug=False)` subscribes to 4 engine events on `client_system`:

| Engine Event | Priority | Handler | Payload Shape | Behavior |
|---|---|---|---|---|
| `UiInitFinished` | `10` | `_RUNTIME_EVENT_HANDLER.on_ui_init_finished` | `dict` (unused) | 1. Registers & creates `SafeAreaProbeScreen` (`CreateUI("PyreactRuntime", "safe_area_probe", {"isHud": 1})`).<br>2. Calls `navigator._initialize()`, registering all 16 slots `navigator_screen_00..15`. |
| `ScreenSizeChangedClientEvent` | `0` | `_RUNTIME_EVENT_HANDLER.on_screen_size_changed` | `dict` (unused) | Clears `_SAFE_AREA_INSETS[0] = None` (probe recaptures on next `Update`) and calls `_ACTIVE_HOST[0].schedule_layout()`. |
| `PopScreenAfterClientEvent` | `0` | `_RUNTIME_EVENT_HANDLER.on_pop_screen_after` | `{"screenName": str, ...}` | Increments `navigator._pop_revision += 1` and refreshes active entry. |
| `GameRenderTickEvent` | `0` | `_RUNTIME_EVENT_HANDLER.on_game_render_tick` | `dict\|None` | Runs `navigator._tick()`, then if active host has `_animation_frames`, runs `_pyreact_tick_animation_frames(time.time())` and `_pyreact_flush()`. |

User components may subscribe to any engine event via `use_event(event_name, cb, active=True, priority=0)` or custom client system event via `use_custom_event(ns, sys_name, event_name, cb, active=True, priority=0)`:
- `Game2048Demo` subscribes to `OnKeyPressInGame` (`{"key": "37"|"65"|..., "isDown": "1"|"0"}`) and `OnGamepadStickClientEvent` (`{"x": float, "y": float}`).
- `Modal` subscribes to `ScreenSizeChangedClientEvent`.

#### 2. `SafeAreaProbeScreen` Mechanism (`host.py:93-135`)

- Registered as `RegisterUI("PyreactRuntime", "safe_area_probe", "pyreact.host.SafeAreaProbeScreen", "PyreactBase.safeAreaProbe")` and created via `CreateUI(..., {"isHud": 1})`.
- `PyreactBase.safeAreaProbe` inherits `common.base_screen` with `"$screen_content": "PyreactBase.safeAreaProbeContent"`.
- In `Create()` and `Update()`, while `_SAFE_AREA_INSETS[0] is None`, it measures:
  - Full screen control: `/variables_button_mappings_and_controls` (`GetSize()` and `GetGlobalPosition()`)
  - Safe content control: `/variables_button_mappings_and_controls/safezone_screen_matrix/inner_matrix/safezone_screen_panel/root_screen_panel` (`GetSize()` and `GetGlobalPosition()`)
  - Computes `left = safe_x - screen_x`, `top = safe_y - screen_y`, `right = screen_x + screen_w - safe_x - safe_w`, `bottom = screen_y + screen_h - safe_y - safe_h` (clamped `< 0.001 -> 0.0`), publishing `SafeAreaInsets(top, right, bottom, left)` to all subscribed `SafeArea` composites.

#### 3. Global `navigator` 16-Slot Screen Pool (`navigator.py`)

- Pre-registers 16 slots at `UiInitFinished`:
  - `namespace = "PyreactRuntime"`
  - `ui_name = "navigator_screen_00"` .. `"navigator_screen_15"`
  - `clsPath = "pyreact.navigator.NavigatorScreen"` (subclass of `PyreactScreenNode`)
  - `screen_def = "PyreactBase.navigatorScreen00"` .. `"PyreactBase.navigatorScreen15"`
- Commands: `push`, `pop`, `replace`, `pop_to`, `pop_to_top`, `clear`, `reset`, `close`.
- `push` acquires a free slot, appends `NavigationEntry`, calls `PushScreen("PyreactRuntime", slot.ui_name, {"__pyreact_navigator_id": id, "__pyreact_entry_key": key})`.
- Inside `NavigatorScreen.Create()`, calls `host._mount_element(entry.element, self, "/root")` and marks `navigator._screen_ready(entry)`.
- Popping uses `PopTopUI()` and waits asynchronously for `PopScreenAfterClientEvent` (timeout: `_POP_EVENT_TIMEOUT_TICKS = 30` render ticks) before advancing multi-step transitions (`replace`, `reset`, `pop(count>1)`, `pop_to`, `clear`, `close`).
- Active ownership check (`_actual_owned_top`): compares `GetTopScreen() is entry._host` AND `GetTopUI() in (slot.screen_name, slot.screen_def, slot.ui_name, "navigatorScreenBase")`.

#### 4. Screen Lifecycle & Commit/Flush Pipeline (`host.py`, `reconciler.py`, `layout.py`, `renderer.py`)

1. **`__init__(ns, name, param)`**: Sets `_ACTIVE_HOST[0] = self`, `_pyreact_active = True`, `_root_path = "/root"`.
2. **`Create()`**: Calls `create_root(Component).render("/root")` (or `NavigatorScreen` calls `_mount_element`):
   - `reconciler.create_fiber` -> `mount_fiber`:
     - Component fibers are transparent (no native control); Primitive fibers generate unique name `__pyr_<N>` or `<sanitized_key>__<N>`.
     - Clones template: `host.Clone(template_path, native_parent_path, native_name, False, False)`.
     - Calls `renderer.apply_style` (`SetVisible`, `SetLayer`) and `primitive.apply_props` (sets text/sprite/color/touch callbacks).
     - Attaches `ref` (`ref(control)` or `ref.current = control`).
     - Mounts children under `primitive.children_path(native_path, host)`.
   - Calls `UpdateScreen(True)`.
   - If `GetSize("/root") > (0, 0)`, runs `layout_tree` + `UpdateScreen(True)`; ALWAYS sets `_needs_layout = True` so first `Update()` performs authoritative layout once native sizes settle.
   - Flushes pending `use_effect` hooks.
   - If `debug=True`, prints `=====> PyreactRuntime AppReady:`.
3. **`Update()`** (every UI tick while `_pyreact_active`):
   - Lazily binds dynamic ViewBinders for Input/Slider if handlers or controlled values exist.
   - Polls clipboard IPC if `_debug_mode`.
   - Calls `_pyreact_flush()`:
     1. Rerenders dirty component fibers in ancestor-first depth order (`sorted(dirty, key=depth)`).
     2. If layout dirty (`_needs_layout | _commit_layout_dirty`): checks `GetSize(_root_path) > (0, 0)`, executes `layout.layout_tree(...)` (1-pass fast path, or 2-pass if any non-Panel/non-Label auto-sized leaf exists and changes size after `UpdateScreen(True)`).
     3. Else if only `_commit_native_dirty` (e.g., `apply_visual_fast` for `opacity`/`transform` or frame animation): calls `UpdateScreen(True)` without re-running layout.
     4. Flushes `_pending_effects`.
   - Reconciles controlled Input (`_pyreact_sync_controlled_inputs`) and controlled Slider (`_pyreact_sync_controlled_sliders`).
4. **`GameRenderTickEvent`** (`notify_game_render_tick`):
   - Calls `navigator._tick()`.
   - If active host has active `_animation_frames` (`use_animation_frame` for `Animated` or `Image.frames` sprite-sheet animation), invokes every active `callback(time.time())` and immediately calls `_pyreact_flush()`.
5. **`Destroy()`**:
   - Unmounts root fiber (calls `RemoveChildControl` **only** on each top-level native subtree root, not every descendant, to avoid O(N) SDK churn), runs all hook cleanups, unbinds dynamic ViewBinders, clears handler maps.

#### 5. Text Measurement Protocol (`native.py:187-308`)

Because newly-cloned target labels may reside under 0-sized unlaid-out parents, PyreactMC measures text via a dedicated off-screen singleton `/root/measure_lbl` (`visible: true, offset: [-10000, -10000]`):

1. Cache lookup on `(utf8_str, font_scale, line_padding, text_alignment, shadow, max_width)` (per-host dict `_pyreact_measure_cache`, cleared wholesale at `>= 2048` entries).
2. Reset singleton to clean defaults: `SetTextLinePadding(0.0)`, `SetTextFontSize(1.0)`, `SetTextAlignment("left")`, `DisableTextShadow()`.
3. Apply typography in exact order:
   - `SetTextLinePadding(float(line_padding))` (if set)
   - `scale = font_scale if (font_scale and font_scale > 0) else 1.0`; calls `SetTextFontSize(1.0)` then `SetTextFontSize(scale)` (works around SDK same-value cache skip)
   - `SetTextAlignment(text_alignment)` (if set)
   - `EnableTextShadow()` / `DisableTextShadow()`
   - `SetMaxSize((float(max_width), 99999.0))` if `max_width > 0`, else `SetMaxSize((0.0, 0.0))`
4. `label.SetText(utf8_bytes, True)` -> `ctrl.GetSize()` -> `(width, height)`.
5. Clean up: `label.SetText("", True)` and `label.SetMaxSize((0.0, 0.0))`.
6. Post-processing guards:
   - Clamp `width = min(width, max_width)` when `max_width > 0`.
   - Reject abnormal `width >= 4000.0 or height >= 4000.0` -> return `(0.0, 0.0)` (causes `layout_tree` to return `ready=False` and retry next frame).
   - Minimum width floor: if `width > 0.0 and (width / scale) < 4.0`, set `width = 4.0 * scale`.
7. Target `LabelPrimitive.apply_props` calls `label.SetText(text, False)` (never `syncSize=True` on target controls); layout applies the measured `(frame_w, frame_h)` via `SetSize`.
8. Under `Scale(sx, sy)`, `LabelPrimitive.apply_visual_scale` updates `SetTextFontSize(base_scale * abs(sy))`, and `adjust_visual_size` adds `+0.94px` (`_VISUAL_SIZE_EPSILON`) to both width and height to prevent native floating-point frame clipping.

#### 6. Dynamic ViewBinder Registration for `Input` and `Slider` (`host.py:474-717`)

Because cloned templates share static binding names (`%PyreactBase.message_text_edit_box0` and `%PyreactBase.slider0`):
- PyreactMC dynamically constructs a Python function `_handler`, sets `.func_name`, `.__name__`, `.binding_flags`, `.binding_name`, attaches it onto `self.__class__` (`setattr(cls, method_name, _handler)`), gets the bound method `getattr(self, method_name)`, and calls `self._process_default(bound, self.screen_name)`.
- When the engine fires the shared callback:
  - **Input** (`_handler(screen, args=None)`): scans all registered `self._input_handlers` paths, calls `edit_box.GetEditText()`, diffs against `self._input_values[path]`, and invokes `onChange(utf8_str)` only on changed paths.
  - **Slider** (`_handler(screen, value=None, is_finish=False, unused=None)`): scans all registered `self._slider_handlers` paths, calls `float(slider.GetSliderValue())`, diffs against `self._slider_values[path]`, invokes `onChange(float_val)`, and returns `ViewRequest.Refresh`.
- For controlled components (`value` prop supplied), `Update()` calls `_pyreact_sync_controlled_inputs()` / `_pyreact_sync_controlled_sliders()` to overwrite any diverged native value back to `props.value`.

---

### 1.4 Bundled JsonUI Template (`PyreactMC/jsonui/PyreactBase.json`)

Namespace: `"PyreactBase"`. All templates anchor at `"top_left"` -> `"top_left"`, `offset: [0, 0]`, `layer: 1`, `visible: false` (except `rootBase` and `measure_lbl` which have `visible: true`).

| Definition | Inherits / Type | Key Properties & Children |
|---|---|---|
| `safeAreaProbe` | `@common.base_screen` | `"$screen_content": "PyreactBase.safeAreaProbeContent"` |
| `safeAreaProbeContent` | `panel` | `size: ["100%", "100%"]` |
| `navigatorScreenBase` | `screen` | `is_showing_menu: true`, `render_only_when_topmost: true`, child `root@PyreactBase.rootBase` |
| `navigatorScreen00..15` | `@PyreactBase.navigatorScreenBase` | 16 identical screen aliases for the navigator pool |
| `rootBase` | `panel` | `size: ["100%", "100%"]`, `visible: true`, holds 9 hidden templates (`panel_tmpl`, `label_tmpl`, `image_tmpl`, `button_tmpl`, `input_tmpl`, `slider_tmpl`, `item_tmpl`, `paper_doll_tmpl`, `scroll_tmpl`) + visible `measure_lbl@PyreactBase.label` at `offset: [-10000, -10000]` |
| `panel` | `panel` | `size: [0, 0]`, `visible: false` |
| `label` | `label` | `max_size: ["100%", "100%"]`, `text: ""`, `color: [1,1,1]`, `font_size: "normal"`, `font_type: "smooth"`, `text_alignment: "left"`, `shadow: false` |
| `image` | `image` | `size: ["100%", "100%"]`, `texture: "textures/ui/white_bg"`, `color: [1,1,1]`, `keep_ratio: false`, `is_new_nine_slice: false`, `nineslice_size: [0,0,0,0]`, `clip_direction: "left"`, `clip_ratio: 0.0`, `grayscale: false` |
| `button` | `@common.button` | `$pressed_button_name: "#pyreact_pressed_button"`, 4 `button_mappings` (`menu_select`, `menu_ok`, gamepad `menu_left`/`menu_right`), 3 child state images (`default`, `hover`, `pressed` using `textures/ui/button_borderless_light{,hover,pressed}`, `layer: 0`, `size: ["100%", "100%"]`) |
| `input` | `@common.text_edit_box` | `$text_box_name: "%PyreactBase.message_text_edit_box0"`, `$text_edit_box_content_binding_name: "#PyreactBase.message_content_text_edit_box0"`, `$edit_box_default_texture: "textures/ui/edit_box_indent"`, `$edit_box_hover_texture: "textures/ui/edit_box_indent_hover"`, `$place_holder_text: "请输入..."`, `$place_holder_text_color: [0.5,0.5,0.5]`, `max_length: 512`, `size: [300, 27]`, `enabled_newline: false`, uses `edit_box_background_default/hover` (note NetEase spelling `"nine_slice_buttom"`) |
| `slider` | `@common.slider` | `$slider_name: "%PyreactBase.slider0"`, `$slider_value_binding_name: "#slider_value"`, `$slider_steps_binding_name: "#slider_steps"`, `$slider_direction: "horizontal"`, `$slider_box_size: [10, 16]`, `size: [100, 10]`, `property_bag: {"#slider_steps": 1, "#slider_value": 0.0}` |
| `item` | `custom` | `renderer: "inventory_item_renderer"`, `size: [0, 0]` |
| `paperDoll` | `custom` | `renderer: "netease_paper_doll_renderer"`, `init_rot_y: 0.0`, `rotation: "none"`, `screen_scale: 1.0` |
| `scrollBase` | `@common.scrolling_panel` | `$scrolling_content: "PyreactBase.scroll_content_panel"`, `$show_background: false`, `$scroll_view_name: "scroll_view"`, `$scroll_size: [2, "100%"]`, `$scroll_track_image_control: "common.empty_panel"`, `size: ["100%", "100%"]` |
| `scroll_content_panel` | `panel` | `size: ["100%", "100%c"]`, `visible: true` |

---

### 1.5 PyreactMC Demo Screens (Stage 2 Verification Targets)

| Demo Module & Component | Entrypoint Usage | Primitives / Composites Exercised | Events & Interactions |
|---|---|---|---|
| `examples.CounterDemo.CounterDemo` | `navigator.push(CounterDemo)` or `create_root(CounterDemo).render("/root")` | `SafeArea`, `Label` (CJK + shadow + `FontSize.large`), `Button` (default vanilla 3-state textures + padding) | Touch click increments counter via `use_state`. Tests `SafeAreaProbeScreen`, CJK `measure_text`, button click & relayout. |
| `examples.Game2048Demo.Game2048Demo` | `navigator.push(Game2048Demo)` | `Panel`, `Image` (`white_bg` + solid colors), `Label`, `FilledButton`, `Animated` (`Translate`, `Scale`, `opacity`, `Easing.back_out`, `Easing.ease_out`, `onTransitionComplete`) | `OnKeyPressInGame` (`37/38/39/40`, `65/87/68/83`, `isDown=="1"`), `OnGamepadStickClientEvent`, `GameRenderTickEvent` animations, stable fiber `key` reconciliation. |
| `examples.AnimationDemo.AnimationDemo` | `navigator.push(AnimationDemo)` | Fullscreen 320×210 5-scene lab: **Shop** (`ListView` 3-col `ScrollView`, `Item` renderer with `enchant`, `Scale`, `ShopToastHub`, `ShopWalletBar`), **Loadout** (flex layout morph + stagger), **Alerts** (`visible` presence enter/exit), **Dialog** (overlay modal + zIndex), **Stress** (24/60/120 concurrent `Animated` tiles), **FpsMeter** (`game.GetFps()`), **PulseDot** (`use_animation_frame` visual-fast `Scale`) | `GameRenderTickEvent`, `navigator.pop` on `"X"` button, `ListView` scrolling, rapid scene/easing/speed switching. |

---

## 2. `pyreact-ore-ui` Test Harness, Extensions & Asset Usage

### 2.1 Directory Structure

```text
pyreact-ore-ui/
├── oreui/
│   ├── __init__.py
│   ├── core/
│   │   ├── pyreact_bridge.py       # Host PyreactMC module binding (`configure_pyreact`) + `safe_use_event`
│   │   ├── _text.py                # Dual-pool movable-type glyph-atlas renderer (`OreLabelPrimitive`, `OreFieldTextPrimitive`)
│   │   ├── _button.py              # Native 3-state Pressable & Navigation button primitives + 6 touch dispatchers + gradient UV
│   │   ├── _input.py               # Editable (Input/Search/Multiline) & ReadOnly (Panel-based) input primitives
│   │   ├── _slider.py              # Inset-travel, drag-locked, discrete-tick `NativeOreSlider`
│   │   ├── _scroll.py              # Dual-mode PC/Touch `OreScrollContainer` + 3D mouse scrollbar thumb sizing
│   │   ├── _clip.py                # `NativeOreClipPanel` (`clips_children: true`)
│   │   ├── _image.py               # `OreImage` (`contain`/`cover`/`fill` + `_SmoothImage` + animated sprite-sheets)
│   │   ├── _joined.py              # `NativeOreJoinedRow` physical-pixel seam snapping
│   │   ├── _page_cache.py          # 8-page LRU `OrePageCache`
│   │   ├── _portal.py              # `OrePortalHost`, `OrePortal`, 5-tier Escape/Back stack, PaperDoll suppression
│   │   ├── _shield.py              # `OreTouchShield` rectangle-subtraction touch guard around live Inputs
│   │   ├── _skins.py               # Pre-composited 9-slice skin lookup & `apply_skin_to_image_control`
│   │   ├── _protocol_visuals.py    # 9 Bedrock custom protocols (`geo-item://`, `paperdoll://`, etc.)
│   │   ├── input_mode.py           # PC (`mouse=2`) vs Touch (`touch=1`) via `GetPlatform` / `IsTouchWithMouse`
│   │   ├── metrics.py              # `get_gui_scale`, `snap_physical_px`, `rem` (`1rem == 5.0px`), `use_viewport`
│   │   ├── sound.py                # Isolated `pyreact_ore.*` 4-channel round-robin `PlayCustomUIMusic` engine
│   │   ├── nineslice_helper.py     # Applies `originNineSlice` to PyreactMC `Button` state children via `ref`
│   │   └── theme.py                # Semantic color/bevel/Editor theme/9-slice token resolvers
│   ├── components/                 # 16 T1 component modules (`button`, `containers`, `ddui`, `editor`, `feedback`, `gameplay`, `inputs`, `lists_social`, `media`, `navigation`, `overlays`, `selection`, `settings_widgets`, `t1_registry`, `typography`, `_utils`)
│   ├── templates/                  # T2 screens: `settings_screen.py` (15 main / 19 in-game tabs), `worlds_edit.py` (7 tabs)
│   └── tokens/                     # Pre-baked Python 2.7 data modules: `assets_catalog`, `colors`, `cover_variants`, `harness_fixtures`, `icons`, `protocol_fallbacks`, `skins_manifest`, `sounds_manifest`, `spacing`, `typography`, `_font_atlas`, `_rare_font_atlas`, `_body_font`, `_heading_font`, `_seven_kerning`, `_ten_kerning`
├── resource_pack/                  # Complete NetEase resource pack (textures, UI templates, sounds; NO .json 9-slice sidecars)
├── examples/showcase_addon/        # Live NetEase 3.11 addon (`modMain.py`, `client_system.py`, `boards.py`, `t1_matrix_board.py`)
├── tests/                          # Layer A offline PyreactMC harness (`pyreact_harness.py`) + pytest suites
└── tools/                          # Asset pipeline (`build_typography.py`, `build_skin.py`), Layer B pixel gates (`verify_t1_5state_matrix.py`, `verify_pyreact_pixel.py`, `checkpoint_a_cases.py`)
```

---

### 2.2 Extra ModSDK Surface Beyond PyreactMC

To run `pyreact-ore-ui` screens faithfully in `pyreact-headless-mcui`, the following **additional** ModSDK APIs, signatures, events, and JsonUI features MUST be supported on top of Section 1.2:

#### A. Additional `mod.*` / `extraClientApi` Calls

| API Call | Call Site(s) | Exact Arguments | Return Type / Semantics |
|---|---|---|---|
| `mod.common.mod.Mod` (`@Mod.Binding`, `@Mod.InitClient`, `@Mod.DestroyClient`) | `examples/.../modMain.py:4,8,13,21` | Decorators on mod class | Mod entrypoint registration. |
| `clientApi.RegisterSystem(ns, sysName, clsPath)` | `modMain.py:15` | `(str, str, str)` | Registers `OreUiShowcaseClientSystem`. |
| `clientApi.GetClientSystemCls()` | `client_system.py:15` | `()` | Returns `ClientSystem` base class (also needs `UnListenAllEvents()`). |
| `clientApi.GetPlatform()` | `oreui/core/input_mode.py:28` | `()` | `int`: `0` = Windows PC, `1` = iOS, `2` = Android. |
| `clientApi.IsTouchWithMouse()` | `oreui/core/input_mode.py:32` | `()` | `bool`: `True` switches to `InputMode.touch (1)`. |
| `clientApi.HideHudGUI(hide)` | `tests/pyreact_harness.py:625` (mocked) | `(bool,)` | Optional HUD toggle. |

#### B. Additional Engine Components

| Component | Method | Call Site(s) | Exact Arguments & Return |
|---|---|---|---|
| `GameComponent` (`CreateGame(levelId)`) | `GetScreenViewInfo()` | `oreui/core/metrics.py:41`, `client_system.py:41` | `() -> (view_w, view_h, ...)` (physical viewport pixels). Used to compute exact GUI scale: `S = float(vsz[0]) / float(lsz[0])`. |
| `CustomAudioComponent` (`CreateCustomAudio(levelId)`) | `PlayCustomUIMusic(name, volume, pitch, loop)` | `oreui/core/sound.py:46,72,74` | `(str, float, float, bool) -> str\|int`. Returns `"-2"`/`-2` if missing asset (triggers vanilla fallback), `"-3"` on same-name rapid-click lockout (avoided by `_0.._3` round-robin channels). |

#### C. Additional `BaseUIControl` & Subclass Methods / Arities

| Control | Method | Call Site(s) | Exact Signature & Semantics |
|---|---|---|---|
| `ButtonUIControl` | `SetTouchEnable(enabled)` | `_button.py:286` | `(bool,) -> None`. **Engine quirk relied upon:** `SetTouchEnable` resets native button state to `/default`, so `_button.py` calls `SetTouchEnable(not locked)` FIRST and then `_show_button_state(...)` to lock `visualState` previews! |
| `ButtonUIControl` | `SetButtonTouchDownCallback(cb)` | `_button.py:239` | `(bound_method,)`. Receives `{"ButtonPath": str}`. Drives `/content` `pressOffset` sink and drag `"start"`. |
| `ButtonUIControl` | `SetButtonTouchCancelCallback(cb)` | `_button.py:242` | `(bound_method,)`. Fires on release outside button bounds; resets `/content` to `(0, 0)` and drag `"outside"`. |
| `ButtonUIControl` | `SetButtonTouchMoveCallback(cb)` | `_button.py:280` | `(bound_method,)`. Lazily bound when `onDrag` is provided. |
| `ButtonUIControl` | `SetButtonTouchMoveOutCallback(cb)` | `_button.py:244` | `(bound_method,)`. Sets `inside = False`, lifts `/content` back to `0.0`. |
| `ButtonUIControl` | `SetButtonTouchMoveInCallback(cb)` | `_button.py:246` | `(bound_method,)`. Restores `inside = True`, sinks `/content` to `pressOffset`. |
| `BaseUIControl` (Input & Slider) | `SetTouchEnable(enabled)` | `_input.py:55-56`, `_slider.py:211` | `(bool,)`. Input blurs itself via `SetTouchEnable(False); SetTouchEnable(True)`. Slider locks interaction when `disabled=True`. |
| `BaseUIControl` | `SetSize(size)` (1-arg form) | `_text.py:307`, `_input.py:85,112` | `((float, float),)` — default `resizeChildren=True`. |
| `BaseUIControl` | `SetLayer(layer, syncRefresh)` (2-arg form) | `_scroll.py:143` | `(int, bool)` — default `forceUpdate=False`. |
| `BaseUIControl` | `GetChildByPath(relPath)` | `nineslice_helper.py:40` | `(str,)` — e.g. `"/default"`, `"/hover"`, `"/pressed"`. |

#### D. Additional Engine Events

| Event | Call Site(s) | Payload | Behavior |
|---|---|---|---|
| `OnKeyPressInGame` | `_portal.py:155`, `settings_screen.py:728` | `{"key": "27", "isDown": "0"\|"1"}` | `Esc` (`key == "27"`, release `isDown == "0"`) drives 5-tier Escape stack: (1) blur focused `NativeOreInput` -> (2) dismiss dropdown -> (3) close topmost Modal/Drawer -> (4) sub-route back -> (5) `navigator.pop()`. Also used for keybind capture in Settings. |
| `OnBackButtonReleaseClientEvent` | `_portal.py:156` | `dict\|None` | Android back button; triggers same 5-tier stack. |

#### E. Runtime Monkey-Patches & Class-Name Contracts

`pyreact-ore-ui` subclasses PyreactMC Primitives WITHOUT modifying `PyreactMC`:
1. **Class-name preservation**: All subclasses dynamically set `__name__` (or use `type("LabelPrimitive", ...)` / `"ButtonPrimitive"` / `"InputPrimitive"` / `"SliderPrimitive"` / `"ScrollViewPrimitive"` / `"PanelPrimitive"` / `"ImagePrimitive"`) so `PyreactMC/pyreact/layout.py` and `debug.py` recognize them while `reconciler._same_type` still distinguishes distinct classes (`type(ft) is type(et)`).
2. **Text metric hooks** (`_text.py:install_text_metrics`): Wraps `pyreact.native.measure_text` and `pyreact.layout._resolve_label_max_width` strictly for `OreString` / `OreLabelPrimitive`; non-Ore `pr.Label` passes through untouched.
3. **Host ScreenNode class patching**:
   - `_button.py` attaches 6 `_ore_dispatch_touch_*` methods onto `host.__class__`.
   - `_slider.py` wraps `host.__class__._pyreact_dispatch_slider_change` and `_pyreact_sync_controlled_sliders` to suspend controlled-value overwrite during active drag (`BF_SliderChanged`) and fire `onChangeEnd` + sound once on `BF_SliderFinished`.

---

### 2.3 Showcase Boards, `t1_5state_matrix`, and Verification Harnesses

#### A. All Registered Showcase Boards (`examples/showcase_addon/behavior_pack/oreui_showcase/boards.py`)

| Board ID | Component | Purpose / Target Resolution |
|---|---|---|
| `calibration` | `CalibrationBoard` | Phase 1 coordinate, 9-slice, and movable-type typography calibration board. |
| `t1_b1` | `T1B1Board` | Default startup board; 26 T1-B1 atomic components (Typography, Buttons, Icons, Badges, NineSlicePanel, Gradient, AnimatedSprite, Banners, Switch, HardcoreSwitch, Checkbox, RadioGroup, ProgressBar). |
| `t1_b2` | `T1B2Board` | T1-B2 forms, containers & navigation (NavigationBar, TabBar, SideMenu, SearchBar, ToggleRow, Slider, Dropdown, Accordion, Toast, InputLegend). |
| `t1_b3` | `T1B3Board` | T1-B3 lists & settings widgets (WorldCard, ResourcePackRow, FriendRow, GamertagCard, StorageGauge, ControlModePreview, KeybindRow, LanguageOptionRow, BuildInfoRow). |
| `t1_b4` | `T1B4Board` | T1-B4 gameplay, DDUI & Editor (McPanel, FurnaceProgress, ContainerGrid with `ItemRenderer`, TradeOfferRow, HealthHeartBar, InventoryHotbar, DduiRenderer, EditorThemeProvider/ToolRail/Panel/Vector3Input). |
| `t1_5state_matrix` | `T1FiveStateMatrixBoard` (`t1_matrix_board.py`) | **Primary visual parity matrix**: exact `480.0 × 255.0` logical (`1920 × 1020` @ `4.0x` GUI scale). Renders `OreNavigationBar` (`480×24`), left pane (`160×231`) with Primary Button (`default`/`hover`/`pressed`), Realms Button (`default`/`hover`/`pressed`), SideMenu (`hover`/`selected`), and right pane (`320×231`) with `OreTextFieldWithButton` (`readOnly`), editable `OreTextField`, 3-option `OreSegmentedControl`, `OreDropdown` (`hover`), 7-state `OreSwitch` strip (`off`: default/hover/pressed/disabled, `on`: default/hover/pressed), 3-state Secondary Button strip (`default`/`hover`/`pressed`), and `NativeOreSlider` (`value=100`). Every cell is placed at exact `0.25`-logical-px (`1` physical px @ `4x`) coordinates matching Official Harness DOM bounding boxes. |
| `settings_acc`, `settings_video`, `settings_touch`, `settings_ingame` | `SettingsTemplate` | T2 Settings screen (`15` main tabs: `accessibility`, `keyboard-and-mouse`, `controller`, `touch`, `party`, `general`, `video`, `audio`, `global_resources`, `language`, `storage`, `account`, `view_subscriptions`, `creator`, `preview`; `19` in-game tabs adding `game`, `multiplayer`, `level_texture_pack`, `addon`). |
| `edit_world_adv`, `edit_world_gen`, `edit_world_packs` | `EditWorldTemplate` | T2 Edit World screen (`7` tabs: `general`, `advanced`, `multiplayer`, `cheats`, `resource-packs`, `behavior-packs`, `experimental`). |

#### B. Checkpoint A Resolution Matrix (`tools/checkpoint_a_cases.py`)

| GUI Scale | Physical Client Size | Logical JsonUI Size | Input Modes Tested |
|---|---|---|---|
| `2x` | `1260 × 720` | `630.0 × 360.0` | `2` (PC mouse), `1` (Touch) |
| `3x` | `1500 × 840` | `500.0 × 280.0` | `2` (PC mouse), `1` (Touch) |
| `4x` | `1920 × 1020` | `480.0 × 255.0` | `2` (PC mouse), `1` (Touch) |

#### C. Two-Layer Test Harness

- **Layer A (`tests/pyreact_harness.py`)**: Host Python 3 offline harness (`OfflineRenderSession`) with an in-memory `MockScreenNode` / `MockControl` mocking `mod.client.extraClientApi`. Validates layout frames, sprite existence in `resource_pack/`, absence of vanilla grey fallback buttons, non-empty movable-type glyph cloning on every `OreText`, and interactive button/input/slider callbacks.
- **Layer B (`tools/verify_t1_5state_matrix.py`, `tools/verify_pyreact_pixel.py`)**: Live NetEase 3.11 Windows background-capture pixel comparison against Official Bedrock 1.26.71 Harness screenshots at identical physical resolutions (`1920×1020` @ `4x` for `t1_5state_matrix`).

---

### 2.4 `pyreact-ore-ui` Resource Pack Structure

```text
pyreact-ore-ui/resource_pack/
├── manifest.json
├── ui/
│   ├── _ui_defs.json               # ["ui/PyreactBase.json", "ui/OreUI.json"]
│   ├── PyreactBase.json            # PyreactMC base + 20 extra `ore_*_tmpl` slots inside `rootBase`
│   └── OreUI.json                  # 1,692 lines — namespace "OreUI" templates
├── sounds/
│   ├── sound_definitions.json      # 1,205 lines — isolated `pyreact_ore.<key>` + `_0.._3` 4-channel aliases (`stream: false`, `volume: 1.0`)
│   └── pyreact_ore/*.ogg           # 19 UI sound effects
└── textures/
    ├── ui/
    │   └── white_bg.png            # 2×2 RGBA solid white
    └── pyreact_ore/
        ├── cover/                  # 16 PNGs (pre-filtered cover images)
        ├── editor/ (+ subdirs)     # 164 PNGs (editor icons, anim, brushes, compass, entity, particles)
        ├── gradients/              # 13 PNGs (baked gradients)
        ├── hbui/ (+ anim/)         # 1,206 PNGs (Ore UI icons & sprite-sheet animations)
        ├── protocol_fallbacks/     # 76 PNGs (deterministic fallback renders for 9 custom protocols)
        ├── skin/                   # 192 PNGs (pre-composited 9-slice button/field/switch/scroll/slider/nav skins)
        ├── type/                   # 63 PNGs (movable-type pixel & smooth CJK/Latin/Emoji glyph atlases)
        └── vanilla/ (+ subdirs)    # 48 PNGs (hearts, hardcore hearts, sidebar icons, world previews)
```

> **CRITICAL 9-Slice Observation:** `pyreact-ore-ui/resource_pack/textures/` contains **ZERO `.json` 9-slice sidecar files**!
> Instead, 9-slice borders are specified in two places:
> 1. In `OreUI.json` directly on controls (`"nineslice_size": [L, T, R, B]`, e.g., `field_default`: `[2, 3, 2, 2]`, `slider_thumb_default`: `[2, 2, 2, 4]`, `slider_thumb_pressed`: `[2, 4, 2, 2]`, `scroll_thumb_default`: `[2, 2, 2, 5]`).
> 2. At runtime in Python via `SKINS` (`oreui/tokens/skins_manifest.py`) and `NINE_SLICES` (`oreui/tokens/assets_catalog.py`), applied via `image.SetImageAdaptionType("originNineSlice", (L, R, T, B))`.

#### 20 Extra `ore_*_tmpl` Templates Added to `PyreactBase.rootBase`

| Template Path under `/root` | `OreUI` Definition | Key Features Exercised |
|---|---|---|
| `ore_glyph_tmpl` | `OreUI.glyph` (`@OreUI.smooth_glyph`) | `bilinear: true`, `keep_ratio: false`, `uv: [0,0]`, `uv_size: [1,1]` |
| `ore_pixel_glyph_tmpl` | `OreUI.pixel_glyph` | `bilinear: false` (nearest-neighbor pixel fonts), `texture: ".../type/seven_v2_000"` |
| `ore_smooth_glyph_tmpl` | `OreUI.smooth_glyph` | `bilinear: true` (smooth CJK/Sans), `texture: ".../type/cjk32_reg_000"` |
| `ore_smooth_image_tmpl` | `OreUI.smooth_image` (`@PyreactBase.image`) | `bilinear: true` |
| `ore_field_text_tmpl` | `OreUI.field_text` | `panel`, `layer: 2`, view binding `source_control_name: "display_text"`, `resolve_sibling_scope: true`, `(not #text_edit_selected) -> #visible` |
| `ore_clip_panel_tmpl` | `OreUI.clip_panel` (`@PyreactBase.panel`) | `clips_children: true` |
| `ore_pressable_tmpl` | `OreUI.pressable` (`@PyreactBase.button`) | `focus_enabled: false`, `sound_volume: 0.0`, children `default`/`hover`/`pressed` (`layer: 0`) + `content` (`panel`, `layer: 3`) |
| `ore_nav_unsel_tmpl` / `ore_nav_sel_tmpl` | `OreUI.navigation_{unselected,selected}` | 3-strip bevel state panels (`top_bevel` `["100%", 1]`, `mid_fill` `["100%", "100% - 2px"]` @ `[0, 1]`, `bot_bevel` `bottom_left` `["100%", 1]`) + `content` (`layer: 3`) |
| `ore_scroll_tmpl` / `ore_scroll_mouse_tmpl` / `ore_scroll_touch_tmpl` | `OreUI.scroll{,_mouse_only,_touch_only}` | Overrides `scroll_size: [6, "100%"]`, `scroll_speed: 40`, `OreUI.scroll_track` (`size: ["100%", "100% - 8px"]`), `OreUI.scroll_thumb_default` (`size: ["100%", "100% - 7px"]`, `offset: [0, 4]`) |
| `ore_slider_tmpl` / `ore_step_tmpl` | `OreUI.slider` / `OreUI.slider_step` | `slider_box_size: [16, 16]`, `slider_bar_default/hover` (`size: ["100% + 16px", 6]` centered for inset thumb travel!), 4 thumb states, empty `$slider_step_factory_control_ids` (ticks cloned manually as `stk0..N`) |
| `ore_input_tmpl` / `ore_search_input_tmpl` / `ore_multiline_input_tmpl` | `OreUI.{,search_,multiline_}input` | Custom `centering_panel/clipper_panel` (`clips_children: true`), `display_text@common.text_edit_box_label` with `alpha: 0.0, locked_alpha: 1.0` + `(not #text_edit_selected) -> #enabled` (hides native text while unfocused so movable-type `OreFieldText` shows!), 4 skin states (`default`/`hover`/`pressed`/`locked`) |
| `ore_readonly_{,search_,multiline_}input_tmpl` | `OreUI.readonly_*_input` | Pure `panel` (NO `text_edit_box`!) with `background` (`field_disabled`) + `centering_panel/clipper_panel` |

---

### 2.5 Chinese Glyph & Typography Rendering in `pyreact-ore-ui`

`pyreact-ore-ui` does **NOT** use NetEase's native `Label` font rendering (`font_type` / `font_scale_factor`) for `OreText` / `OreHeading` / `OreCaption` / `OreLabel`. Instead, it implements a **dual-pool movable-type bitmap/atlas renderer** (`oreui/core/_text.py` + `oreui/tokens/typography.py`):

1. **Native Label Suppression**: `OreLabelPrimitive.apply_props` passes `content=""` to `LabelPrimitive.apply_props`, leaving the underlying native `Label` empty and acting purely as a layout anchor.
2. **Dual Image-Control Pools**: Inside `paint()`, each visible glyph is emitted as a cloned `Image` child of the Label control from one of two templates:
   - **Pixel pool** (`pxg0..N` cloned from `/root/ore_pixel_glyph_tmpl`, **`bilinear: false`**): used for nearest-neighbor pixel-art fonts (`is_pixel == 1`).
   - **Smooth pool** (`smg0..N` cloned from `/root/ore_smooth_glyph_tmpl`, **`bilinear: true`**): used for anti-aliased CJK and Noto Sans glyphs (`is_pixel == 0`).
   - Both pools coexist inside a single mixed CJK+English label!
3. **63 Pre-Baked Atlas PNGs (`resource_pack/textures/pyreact_ore/type/`)**:
   - Pixel Latin/Emoji (`1024×1024`, `fontmode="1"`, `bilinear: false`):
     - `seven_v2_000..001.png` (`denom=60`, `Minecraft Seven v2`)
     - `seven_v4_000.png` (`denom=64`, `Minecraft-Seven-v4`)
     - `seven_pp_000.png`, `seven_pp_bold_000.png` (`denom=54`, `Minecraft Seven Pixel Perfect` Regular/Bold)
     - `ten_000..002.png` (`denom=60`, `Minecraft Ten v2` display headers)
     - `five_v3_000.png`, `five_bold_000.png` (`denom=60`, `Minecraft Five v3` / Bold)
     - `emoji_000.png` (`denom=64`, `Minecraft Legacy Emoji` PUA `U+E000..U+E2FF`)
   - Smooth Latin/KR/CJK (`1024×1024` or `2048×2048`, transparent RGB pre-bled to `(255, 255, 255, 0)` so bilinear filtering produces zero dark halos, `bilinear: true`):
     - `body_reg_000.png`, `body_bold_000.png` (`NotoSansMerged-Regular` / `NotoSans-Bold`, `denom=64`)
     - `kr_000.png` (Hangul)
     - Tier-1 Core CJK (~8,425 UI characters, stored in `_font_atlas.py`):
       - `cjk32_reg_000..003.png` (4 pages) & `cjk32_bold_000..004.png` (5 pages) — used when `font_logical * gui_scale <= 32.5`
       - `cjk64_reg_000..013.png` (14 pages) & `cjk64_bold_000..014.png` (15 pages) — used when `font_logical * gui_scale > 32.5`
     - Tier-2 Rare CJK (~22,366 remaining NotoSansSC codepoints, lazy-loaded via `_rare_font_atlas.py`):
       - `cjk32_rare_000..010.png` (11 pages, `32px` Regular)
4. **Glyph Record Schema**: 10-element list `[page_tex_name, u, v, cell_w, cell_h, denom_px, advance_px, baseline_px, is_pixel_int, x_off_px]`.
5. **Layout & Positioning Math**:
   - `1.0 rem == 5.0` logical JsonUI px (`LOGICAL_PX_PER_REM = 5.0`).
   - Supports Minecraft `§0..§f`, `§l`, `§r` formatting codes, kerning (`_seven_kerning.py`, `_ten_kerning.py`), CJK kinshoku line-breaking (`CLOSING`/`OPENING` sets), contextual CJK punctuation tightening (`-0.5 * font`), single-line `ellipsis` (`…`), and whitespace skipping (no quads cloned for spaces).
   - For each quad: `gscale = font / denom`, `gw = cell_w * gscale`, `gh = cell_h * gscale`, `gx = row_x + x_off * gscale`, `gy = row * line_height + base_offset_in_line - baseline_px * gscale`.
   - Shadow draws a second quad first at `(gx + 1.0 * vscale, gy + 1.0 * vscale)` with `rgb=(0,0,0), alpha=alpha * 0.30` (or explicit `shadowColor`).
   - Applied via `SetSprite("textures/pyreact_ore/type/" + page)`, `SetSpriteUV((u, v))`, `SetSpriteUVSize((w, h))`, `SetSpriteColor(rgb)`, `SetPosition((gx, gy))`, `SetSize((gw, gh))`, `SetAlpha(alpha)`.
6. **Rendering Requirement Implied for `pyreact-headless-mcui`**:
   - Our renderer MUST accurately honor `bilinear: false` (nearest-neighbor) vs `bilinear: true` (linear texture sampling) per `Image` control, exact sub-pixel `SetPosition` / `SetSize`, exact `SetSpriteUV` / `SetSpriteUVSize` texel coordinates, and RGB-tint (`SetSpriteColor`) × `SetAlpha` alpha blending!
   - Native `Label` text rendering IS still needed for: (a) all pure `PyreactMC` demos (`CounterDemo`, `Game2048Demo`, `AnimationDemo`), and (b) focused `NativeOreInput`'s `display_text` (`SetTextFontSize((font_px * 0.1) * abs(vscale_y))`, `SetTextColor`).

---

## 3. NetEase 3.11 Windows Vanilla Assets (`3.11.0.499929\data\`)

Root path: `D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data\`

### 3.1 Complete Font Asset Inventory & Binary Formats

#### A. Standalone Engine Fonts (`data\fonts\`)

| File Path (relative to `data\`) | Format | Size (bytes) | Role |
|---|---|---|---|
| `fonts\FZLTH_GBK.TTF` | TrueType | 7,766,089 | FangZheng LanTingHei (GBK CJK UI font) |
| `fonts\FZLTZCH_GBK.TTF` | TrueType | 7,673,687 | FangZheng LanTingZhongCuHei (GBK Bold CJK) |
| `fonts\HYLLHJ.ttf` | TrueType | 1,319,944 | HanYi LiLiangHeiJian |
| `fonts\MINECRAFT_CHINESE.TTF` | TrueType | 16,162,247 | NetEase Minecraft Chinese pixel-style TTF |
| `fonts\Mojangles.ttf` | TrueType | 71,900 | Bedrock Mojangles Latin pixel font |
| `fonts\MC_SEVEN.ttf` | TrueType | 20,640 | Minecraft Seven |
| `fonts\MC_FIVE.ttf` | TrueType | 9,072 | Minecraft Five |
| `fonts\MC_BOLD.ttf` | TrueType | 8,528 | Minecraft Bold |
| `fonts\MC_TEN.ttf` | TrueType | 7,840 | Minecraft Ten |
| `fonts\MinecraftTen.ttf` | TrueType | 7,840 | Minecraft Ten (duplicate copy) |
| `fonts\mciconfont.ttf` | TrueType | 8,936 | NetEase UI icon font |

#### B. Vanilla Pack Fonts (`data\resource_packs\vanilla\font\`)

| Asset | Exact Path / Count | Format & Exact Dimensions | Notes |
|---|---|---|---|
| `default8.png` | `vanilla\font\default8.png` | PNG `128 × 128` (16×16 grid of `8×8` cells, indexed color, 1,306 B) | Legacy Bedrock ASCII/CP437 pixel bitmap font (`DefaultFont` / `UIFont` / `UnicodeFont` reference `"default8"`). |
| `ascii_sga.png` | `vanilla\font\ascii_sga.png` | PNG `128 × 128` (16×16 grid of `8×8` cells, 383 B) | Standard Galactic Alphabet (`RuneFont`, `"font_type": "rune"`). |
| `notfound.png` | `vanilla\font\notfound.png` | PNG `128 × 128` (994 B) | Missing-glyph placeholder sheet. |
| `glyph_00.png` .. `glyph_FF.png` | 225 PNG files (`glyph_00`..`glyph_D7`, `glyph_E0`..`glyph_E1`, `glyph_F9`..`glyph_FF`) | PNG `256 × 256` (16×16 grid of `16×16` cells; **exception:** `glyph_E0.png` is `512 × 512` RGBA, 16×16 grid of `32×32` emoticons!) | BMP Unicode bitmap pages indexed by high byte `cp >> 8`; cell `(row, col) = ((cp & 0xFF) >> 4, cp & 0x0F)`. `glyph_4E.png`..`glyph_9F.png` contain CJK Unified Ideographs. |
| `emoticons.json` | `vanilla\font\emoticons.json` | JSON array (12,464 B, 634 lines) | Maps named icons (e.g. `"xbox_face_button_down": "0xE000"`) to PUA codepoints in `glyph_E0.png`/`glyph_E1.png`. |
| `minecraft-seven.ttf` | `vanilla\font\minecraft-seven.ttf` | TrueType (188,416 B) | Referenced as `MinecraftSevenOriginal` (`target_font_render_size: 20`). |
| `minecraft-ten.ttf` | `vanilla\font\minecraft-ten.ttf` | TrueType (127,504 B) | Referenced as `MinecraftTenOriginal`. |
| `smooth\smooth_XX.png` | 128 PNG files (`smooth_00`..`smooth_7F`, etc.) | PNG `1024 × 1024` RGBA8 (16×16 grid of `64×64` MSDF glyph cells) | Multi-channel Signed Distance Field (`font_format: "msdf"`, `OldSmoothFont`, used by `"font_type": "smooth"` — **NOTE:** `PyreactBase.label` specifies `"font_type": "smooth"`!). |
| `smooth\smooth_XX.fontdata` | 128 binary files | **Exact binary layout (1,028 bytes)**:<br>- Bytes `0..4`: `uint32` little-endian header (`0`)<br>- Bytes `4..1028`: `256 × float32` little-endian normalized glyph advance widths (e.g., `smooth_00.fontdata`: `' '` [32] = `0.19089574`, `'A'` [65] = `0.46916300`). | Per-page advance table matching the 256 cells of `smooth_XX.png`. |
| `smooth\remapping.dat` | `vanilla\font\smooth\remapping.dat` | **Exact binary layout (124,928 bytes)**:<br>- `31,232` consecutive pairs of `(uint16_le src_codepoint, uint16_le remapped_slot)`. | Remaps sparse Unicode codepoints (e.g. CJK `'人'` `0x4EBA -> 0x2100`, `'一'` `0x4E00 -> 0x2101`) into contiguous `smooth_XX` pages (`page = slot >> 8`, `cell = slot & 0xFF`) to reduce texture binds. |
| `font_metadata.json` | `vanilla\font\font_metadata.json` | JSONC (with `//` comments, 7,538 B) | Base font definitions & aliases (overridden by `vanilla_netease\font\font_metadata.json`). |

#### C. NetEase Overlay Pack Fonts (`data\resource_packs\vanilla_netease\font\`)

| File | Format | Size (bytes) | `font_metadata.json` Flags |
|---|---|---|---|
| `font_metadata.json` | JSONC (7,475 B) | 7,475 | Overrides `vanilla\font\font_metadata.json`! |
| `FZLTHJW_1.ttf` | TrueType | 2,307,444 | `isCocosFont: true`, **`isFallbackFont: true`**, `lowPerformanceCompatible: true` |
| `FZLTZHJW_2.ttf` | TrueType | 2,286,964 | `isCocosFont: true`, `lowPerformanceCompatible: true` |
| `FZLTDHJW_3.ttf` | TrueType | 2,252,656 | `isCocosFont: true`, `lowPerformanceCompatible: true` |
| `HanYiLiLiangHeiJian.ttf` | TrueType | 1,351,400 | `isCocosFont: true`, `lowPerformanceCompatible: true` |
| `MC_TEN.ttf` | TrueType | 7,016 | `isCocosFont: true`, `lowPerformanceCompatible: true` |
| `unifont-16.0.04.ttf` | TrueType | 11,934,928 | `isCocosFont: true`, **`isLazyLoadCocosFont: false`**, `lowPerformanceCompatible: true` (added ONLY in `vanilla_netease`) |

#### D. HBUI / Cohtml Web Fonts (`data\gui\dist\hbui\fonts\`)

18 OTF/TTF files used by Bedrock's OreUI web frontend (not directly loaded by JsonUI, but used by `pyreact-ore-ui/tools/build_typography.py` to bake `textures/pyreact_ore/type/*.png`):
`Minecraft-Five-*.otf`, `Minecraft-Five-Bold-*.otf`, `MinecraftFiveV3-*.ttf`, `Minecraft-Seven-*.otf`, `Minecraft-Seven-v4-*.ttf`, `Minecraft-Ten-*.otf`, `NotoSans-{Bold,BoldItalic,Italic,Merged-Regular}-*.ttf`, `NotoSans{Arabic,Mongolian,Syriac,TamilSupplement}-Regular-*.ttf`, `NotoSans{JP,KR,SC,TC}-Regular-*.otf`.

#### E. `font_metadata.json` Schema & Special Aliases

Both `vanilla` and `vanilla_netease` `font_metadata.json` use JSONC (`//` comments) with top-level keys:
- `"version": 1`
- `"fonts": [...]` — entries specify `font_format` (`"ttf"` or `"msdf"`), `font_name`, `font_file` (pack-relative without extension for TTF, prefix `"font/smooth/smooth_"` for MSDF), optional `version`, `target_font_render_size` (`20` for `MinecraftSevenOriginal`), `lowPerformanceCompatible`, plus NetEase extensions `isCocosFont`, `isFallbackFont`, `isLazyLoadCocosFont`.
- `"font_aliases": [...]` — ordered fallback chains mapping an `alias` name to an array of `{ "font_reference": str, "font_ranges"?: [{"first": int, "last": int}], "font_scale"?: float }` (and optional `"font_scale_factor"` / `"font_scale_factor_override"` on the alias).
  - **256-char sheet override rule** (documented in header comment of `font_metadata.json`): glyphs are organized in 256-codepoint sheets; if two entries cover the same sheet, the later entry in `fonts[]` overrides it.
  - **Reserved Bedrock special aliases** (maps JsonUI `"font_type"` property):
    - `"default"` -> `UIFont` (alias -> `default8`) / `DefaultFont`
    - `"unicode"` -> `UnicodeFont` (alias -> `default8` + `glyph_XX.png`)
    - `"smooth"` -> `SmoothFontLatin` (`OldSmoothFont` MSDF + `UnicodeFont` for Hangul samples & PUA `57344..63743`)
    - `"rune"` -> `RuneFont` (`ascii_sga.png`)
    - `"MinecraftSeven"` -> `noto-sans-regular` (`8192..8447`, `65280..65535`) + `MinecraftSevenOriginal`
    - `"MinecraftTen"` -> `MinecraftTenOriginal` + `noto-sans-regular` (`8192..8447`, `65280..65535`)
    - Additional aliases: `SmoothFontWithHangulFallback`, `SmoothWithEmoticons` (`font_scale: 0.65` for PUA), `MinecraftTenEmoticon`, `SmoothSmall` (`font_scale_factor: 1` in `vanilla_netease`, `font_scale_factor_override: 1` in `vanilla`).

#### F. Note on `graphics_settings/` (No `font_settings.json` in NetEase 3.11)

- There is **NO** `graphics_settings/font_settings.json` anywhere in `3.11.0.499929\`.
- `data\resource_packs\vanilla_netease\graphics_settings\` contains 5 files:
  - `fog_color.json` (water fog uniform colors)
  - `post_process.json` & `post_process_rngl.json` (bloom/dof/vignette passes)
  - `precompile_config.json` (lists precompiled shader materials, including UI materials: `ui_text`, `ui_text_msdf`, `ui_text_smooth`, `ui_fill_color`, `ui_fill_gradient`, `ui_fill_stencil`, `ui_texture_and_color`, `ui_texture_and_color_tint`, `ui_textured`, `ui_textured_and_glcolor`, `ui_textured_and_glcolor_sprite`, `ui_item`, `ui_item_glint`)
  - `precompile_config_editor.json`

---

### 3.2 Vanilla & NetEase JsonUI Architecture (`resource_packs/*/ui/`)

#### A. UI Definition Registry Files (`_ui_defs.json`)

| Pack | File | Entry Count | Purpose |
|---|---|---|---|
| `vanilla_base` | `vanilla_base/ui/_ui_defs.json` | 1 | `ui/startup_screen.json` |
| `vanilla` | `vanilla/ui/_ui_defs.json` | 200 | All standard Bedrock UI screens, sections, and common templates |
| `vanilla_netease` | `vanilla_netease/ui/_ui_defs.json` | 108 | Overlays `ui_common.json`, `ui_template_buttons.json`, `ui_template_toggles.json`, `hud_screen.json`, `pause_screen.json`, `settings_screen.json`, `start_screen.json`, etc., plus NetEase-only `ui/netease/*`, pet/shop/achievement UIs |
| `chemistry` | `chemistry/ui/_ui_defs.json` | 9 | Chemistry tables (only when chemistry capability active) |
| `furnace_recipe_book` | `furnace_recipe_book/ui/` | 2 | `furnace_screen.json`, `furnace_screen_pocket.json` (no `_ui_defs.json`, direct path overlay) |

#### B. Global Variables (`vanilla/ui/_global_variables.json`)

443 lines of flat `"$var_name": value` JSONC dictionary loaded globally into every UI namespace before screen instantiation. Defines:
- Button/toggle/tab/border/glyph text colors (`$light_button_*`, `$dark_button_*`, `$text_box_text_color`, `$place_holder_text_color`, `$body_text_color`, etc.)
- Minecraft formatting color tokens `$0_color_format` .. `$f_color_format`
- Slider/dropdown/panel/scoreboard/store/rarity/dressing-room color tokens
- Transition durations (`$transition_time_push`, `$transition_time_pop`, etc.)

#### C. Core Common Template Files & Namespaces

> **Important filename note:** In Bedrock / NetEase 3.11, `button`, `text_edit_box`, `slider`, `scrolling_panel`, `toggle`, and `base_screen` ALL live inside **`ui_common.json`** under `"namespace": "common"` — there are NO separate `common_buttons.json` / `common_scroll_view.json` / `common_sliders.json` / `common_text_edit.json` files. Styled button/toggle/dialog/tab templates use the `ui_template_*.json` naming convention:

| File | Namespace | Defs (vanilla) | Overridden in `vanilla_netease`? | Key Templates |
|---|---|---|---|---|
| `ui/ui_common.json` | `common` | 346 | **Yes** (316 defs overlaid) | `base_screen`, `safezone_outer_matrix`, `safezone_inner_matrix`, `screen_panel`, `safezone_buffer`, `empty_panel`, `button`, `text_edit_box`, `text_edit_box_label`, `text_edit_box_place_holder_label`, `slider`, `slider_box`, `slider_bar_default/hover`, `slider_background`, `slider_progress`, `slider_button_layout`, `slider_step`, `scrolling_panel`, `scrolling_panel_base`, `scroll_view_control`, `scroll_background_and_viewport`, `scroll_bar_and_track`, `scroll_box`, `scrollbar_track`, `scrollbar_box_image`, `toggle` |
| `ui/ui_common_classic.json` | `common-classic` | 9 | No | Classic container borders |
| `ui/ui_template_buttons.json` | `common_buttons` | 63 | **Yes** (adds `edit_button_panel`) | `light_text_button`, `dark_text_button`, `light_content_button`, `new_ui_button_panel`, etc. |
| `ui/ui_template_toggles.json` | `common_toggles` | 56 | **Yes** (3 defs overlaid) | `light_text_toggle`, `switch_toggle`, `light_ui_toggle_collection`, etc. |
| `ui/ui_template_dialogs.json` | `common_dialogs` | 25 | No | `main_panel_no_buttons`, `full_screen_background`, etc. |
| `ui/ui_template_tabs.json` | `common_tabs` | 19 | No | Tab strip templates |
| `ui/ui_art_assets_common.json` | `common_art` | 13 | No | Shared art primitives |
| `ui/gameplay_common.json` | `gameplay` | 14 | Yes (listed in `_ui_defs`) | Container/gameplay helpers |
| `ui/settings_sections/settings_common.json` | `settings_common` | 101 | **Yes** | `option_toggle`, `option_slider`, `option_dropdown`, `option_text_edit` |

#### D. Exact Control Trees Inherited by PyreactMC & `pyreact-ore-ui`

Our JsonUI loader MUST expand these `common.*` inheritance chains cleanly so every path queried by PyreactMC & OreUI resolves to the exact expected control:

1. **`PyreactBase.safeAreaProbe@common.base_screen`** (`$screen_content: "PyreactBase.safeAreaProbeContent"`):
   ```text
   /
   ├── variables_button_mappings_and_controls          <-- queried by SafeAreaProbeScreen
   │   ├── bg_no_safezone_screen_panel (@$screen_bg_content)
   │   ├── safezone_screen_matrix (@common.safezone_outer_matrix, stack_panel horizontal, ["100%", "100%"])
   │   │   ├── outer_left  (#safezone_outer_left)
   │   │   ├── inner_left  (#safezone_inner_left)
   │   │   ├── inner_matrix (@common.safezone_inner_matrix, stack_panel vertical, ["fill", "100%"])
   │   │   │   ├── outer_top (#safezone_outer_top)
   │   │   │   ├── inner_top (#safezone_inner_top)
   │   │   │   ├── safezone_screen_panel (@common.screen_panel, ["100%", "fill"])
   │   │   │   │   └── root_screen_panel (@$screen_content -> PyreactBase.safeAreaProbeContent)  <-- queried by SafeAreaProbeScreen
   │   │   │   ├── inner_bottom (#safezone_inner_bottom)
   │   │   │   └── outer_bottom (#safezone_outer_bottom)
   │   │   ├── inner_right (#safezone_inner_right)
   │   │   └── outer_right (#safezone_outer_right)
   │   └── screen_background (@common_dialogs.full_screen_background)
   └── loading_bars_background
   ```
2. **`PyreactBase.button@common.button`**:
   - Inherits `default_control: "default"`, `hover_control: "hover"`, `pressed_control: "pressed"`, `locked_control: ""`, `type: "button"`, `sound_name: "random.click"`.
   - `PyreactBase.button` adds children `/default`, `/hover`, `/pressed`; `OreUI.pressable` adds `/content` (`layer: 3`); `OreUI.navigation_*` turns `/default`, `/hover`, `/pressed` into `panel`s containing `/top_bevel`, `/mid_fill`, `/bot_bevel`.
3. **`PyreactBase.scrollBase@common.scrolling_panel`** (and `OreUI.scroll`, `scroll_mouse_only`, `scroll_touch_only`):
   ```text
   <scroll_root>
   ├── scroll_touch (@common.scrolling_panel_base, ignored: "(not $touch)")
   │   └── scroll_view (@common.scroll_view_control)
   │       └── panel (ignored: "(not $scroll_bar_contained)")
   │           ├── background_and_viewport (@common.scroll_background_and_viewport, clips_children: true)
   │           │   ├── background (@$scroll_background_image_control)
   │           │   └── scrolling_view_port (clips_children: true)
   │           │       └── scrolling_content (@$scrolling_content -> PyreactBase.scroll_content_panel)
   │           └── bar_and_track (@common.scroll_bar_and_track)
   └── scroll_mouse (@common.scrolling_panel_base, ignored: "$touch")
       └── scroll_view (@common.scroll_view_control)
           └── stack_panel (ignored: "$scroll_bar_contained", horizontal)
               ├── background_and_viewport (@common.scroll_background_and_viewport, clips_children: true)
               │   ├── background
               │   └── scrolling_view_port (clips_children: true)
               │       └── scrolling_content (@$scrolling_content)
               └── bar_and_track (@common.scroll_bar_and_track)
                   └── stack_panel/panel/centered_panel
                       ├── track (@common.scrollbar_track -> bar_indent/@$scroll_track_image_control)
                       └── scroll_box (@common.scroll_box)
                           └── box (scrollbar_box, draggable: vertical)
                               ├── mouse_box (@$scroll_box_mouse_image_control)   <-- sized by OreScrollBase
                               └── touch_box (@$scroll_box_touch_image_control)
   ```
4. **`PyreactBase.input@common.text_edit_box`** & **`OreUI.input`**:
   ```text
   <input_root> (type: edit_box)
   ├── centering_panel/clipper_panel (clips_children: true)
   │   ├── display_text (@common.text_edit_box_label)
   │   └── visibility_panel/place_holder_control (@common.text_edit_box_place_holder_label)
   ├── [centering_panel/search_icon] (search_input only)
   ├── default (image)
   ├── hover (image)
   ├── pressed (image)
   └── locked (image)
   ```
5. **`PyreactBase.slider@common.slider`** & **`OreUI.slider`**:
   ```text
   <slider_root> (type: slider, property_bag: {"#slider_steps": 1, "#slider_value": 0.0})
   ├── slider_box (@common.slider_box, type: slider_box, default/hover/indent/locked)
   ├── slider_bar_default (slider_background + slider_progress with clip_direction: "left")
   └── slider_bar_hover   (slider_background_hover + slider_progress_hover, visible: false)
   ```

#### E. Real-World Bedrock JsonUI Grammar & Resolution Semantics

1. **JSONC Lexer**: Files routinely contain `//` line comments, `/* ... */` block comments (including `+***` Mojang headers), UTF-8 BOM, and occasional trailing commas before `}` or `]`.
2. **Namespaces & Inheritance (`name@parent`)**:
   - File declares `"namespace": "<ns>"`. Every other top-level key defines a template.
   - Syntax `"<local_name>@<target_ns>.<template>"` inherits from `<target_ns>.<template>`; `"<local_name>@<template>"` inherits from same namespace.
   - Dynamic template references: `"root_screen_panel@$screen_content"` and `"$text_edit_text_control@common.text_edit_box_label"` resolve `$var` from the current variable scope BEFORE instantiating the child!
   - When a derived control redefines `"controls": [...]`, it overrides or merges child entries by child name; when absent, it inherits the parent's `controls`.
3. **`$variables`, `$var|default`, and `variables` Conditional Blocks**:
   - Variables propagate top-down from global (`_global_variables.json`) -> screen environment built-ins (`$touch`, `$desktop_screen`, `$pocket_screen`, `$win10_edition`, `$is_netease`, `$is_holographic`, `$education_edition`, etc.) -> ancestor controls -> derived control -> base template.
   - `"$foo|default": val` assigns `$foo = val` **only if `$foo` is not already defined** in an ancestor or overriding control; plain `"$foo": val` unconditionally sets/overrides `$foo` for this control and its descendants.
   - `"variables": [ { "requires": "<expr>", "$a": ..., "$b": ... }, ... ]` evaluates each block's boolean expression (supporting `$var`, `(not $var)`, `($a and $b)`, `($a or $b)`, `($a = 'str')`) and applies its variable assignments if true.
4. **`ignored` Expressions**:
   - `"ignored": true | "$touch" | "(not $touch)" | "($slider_direction = 'vertical')"` — when truthy at instantiation time, the control (and its subtree) is **completely omitted** from the instantiated UI tree (never created, never returned by `GetBaseUIControl`). This is how `scroll_mouse` vs `scroll_touch` selects the active scroll branch!
5. **`controls` Array**:
   - Ordered JSON array of single-key objects: `[{"child_name@ns.tmpl": { ...overrides... }}, ...]`. Order determines draw/stack order (alongside `layer`).
6. **`bindings` Array**:
   - Supports `binding_type`: `"global"` (default), `"view"`, `"collection"`, `"collection_details"`, `"none"`.
   - `OreUI.json` critically depends on `binding_type: "view"` with `resolve_sibling_scope: true`, `source_control_name: "display_text"`, and simple expression evaluation on `#property` names: `"(not #text_edit_selected)" -> "#visible"` / `"#enabled"`, `"(#item_name = '')" -> "#visible"`.
7. **`modifications` Array (Add-on Overlay Schema)**:
   - Empirically verified: NetEase 3.11's built-in `vanilla` and `vanilla_netease` packs contain **0** `modifications` blocks — `vanilla_netease` merges into existing namespaces (`common`, `common_buttons`, `common_toggles`) by re-declaring keys in overlay files.
   - Third-party add-on packs use `"modifications": [ { "array_name": "controls"|"bindings"|"button_mappings"|"variables", "operation": "<op>", "control_name"?: str, "where"?: dict, "value": ... } ]` where `<op>` is one of `insert_front`, `insert_back`, `insert_after`, `insert_before`, `move_after`, `move_before`, `move_back`, `move_front`, `replace`, `remove`, `swap`. Supporting these 11 operations ensures full compatibility with standard Bedrock add-ons.

---

### 3.3 Texture 9-Slice Sidecar `.json` Schema

Empirically audited across **all 344 `.json` sidecars** in `vanilla/textures/ui/` (and confirmed **0** sidecars in `vanilla_netease/textures/ui/` and **0** in `pyreact-ore-ui/resource_pack/textures/`):

| Schema Variant | File Count | Example File | Exact JSON |
|---|---|---|---|
| Standard 9-slice (scalar) | 260 | `button_borderless_light.json` | `{"nineslice_size": 1, "base_size": [4, 4]}` |
| Standard 9-slice (4-array) | 70 | `background_indent_no_top.json`<br>`dialog_background_hollow_1.json` | `{"nineslice_size": [1, 0, 1, 1], "base_size": [3, 2]}`<br>`{"nineslice_size": [8, 23, 8, 76], "base_size": [18, 101]}` |
| Tiled 9-slice | 4 | `book_pagecrease_left.json`<br>`book_pageedge_left.json` | `{"nineslice_size": 7, "base_size": [110, 14], "tiled": true}`<br>`{"nineslice_size": [40, 40, 0, 40], "base_size": [40, 120], "tiled": true}` |
| `base_size` only (no 9-slice) | 6 | `auto_save.json` | `{"base_size": [162, 30]}` |
| Aseprite spritesheet metadata | 4 | `Wishlist_PDP_UI.json` | `{"frames": [...], "meta": {...}}` (not a 9-slice sidecar) |

#### Exact Field Semantics & CRITICAL 4-Side Order Comparison

- **`base_size`**: `[base_w, base_h]` in logical design pixels (reference size for 9-slice scaling when actual PNG resolution differs from logical base size, e.g., HD texture packs).
- **`tiled`**: optional `bool` (default `false`); when `true`, center/edge slices tile instead of stretching.
- **`nineslice_size`**: scalar `N` (equivalent to `[N, N, N, N]`) OR 4-element array.

> **CRITICAL SIDE-ORDERING DIFFERENCE (VERIFIED AGAINST REAL ASSETS):**
>
> | Context | Format | Exact Element Order | Concrete Proof |
> |---|---|---|---|
> | **Bedrock Texture Sidecar `.json`** (`textures/ui/*.json`) | `nineslice_size: [a, b, c, d]` | **`[left, top, right, bottom]`** (`[L, T, R, B]`) | `background_indent_no_top.json`: `base_size=[3,2]`, `nineslice_size=[1, 0, 1, 1]` (top=0!). `arrow_dark_left_stretch.json`: `[7, 0, 1, 0]`, `arrow_dark_right_stretch.json`: `[1, 0, 7, 0]`. |
> | **Bedrock JsonUI `image` control** (`OreUI.json`, `PyreactBase.json`) | `"nineslice_size": [a, b, c, d]` | **`[left, top, right, bottom]`** (`[L, T, R, B]`) | `OreUI.json` `input` (`field_default`): `[2, 3, 2, 2]` (top=3). `slider_thumb_pressed`: `[2, 4, 2, 2]` (top=4). `slider_thumb_default`: `[2, 2, 2, 4]` (bottom=4). |
> | **ModSDK `ImageUIControl.SetImageAdaptionType`** (`"originNineSlice"`, `"oldNineSlice"`) | `nineSliceData = (a, b, c, d)` | **`(left, right, top, bottom)`** (`(L, R, T, B)`) | `PyreactMC/pyreact/primitives.py:428` ("顺序为左、右、上、下"); `pyreact-ore-ui/oreui/tokens/skins_manifest.py`: `field_default` = `(2, 2, 3, 2)` (top=3 at index 2!), `btn_primary_pressed` = `(2, 2, 4, 2)` (top=4 at index 2!). |
> | **NetEase Legacy JsonUI `is_new_nine_slice` fields** (`PyreactBase.json`) | Separate scalar keys | `nine_slice_left`, `nine_slice_right`, `nine_slice_top`, **`nine_slice_buttom`** | Note exact NetEase spelling `"buttom"` in `PyreactBase.json:244,255,270`! |

---

### 3.4 NetEase 3.11 Resource Pack Search Paths & Priority Order

#### A. Built-In Packs in `data\resource_packs\` (25 Directories)

- **Core Always-Loaded Packs**:
  - `vanilla_base` (`uuid: 9ae3d2cc-...`, `min_engine_version: [1, 13, 0]`): minimal startup screen & `White.png`.
  - `vanilla` (`uuid: 0575c61f-...`, `min_engine_version: [1, 26, 20]`): complete Bedrock UI templates (`ui_common.json`, 200 UI files), 344 texture 9-slice sidecars, `default8.png`, 225 `glyph_*.png`, 128 MSDF `smooth/` pages, `minecraft-seven.ttf`, `minecraft-ten.ttf`, 28 `.lang` files (`zh_CN.lang` = 789,909 B).
  - `vanilla_netease` (`uuid: 351d3903-...`, `min_engine_version: [1, 13, 0]`, `pack_size: 46,111,440` in `netease_config.json`): NetEase China Edition overlay pack. **ESSENTIAL** because it supplies:
    - **`textures/ui/white_bg.png`** (`32×32` RGBA — does **NOT** exist in `vanilla/textures/ui/`! Required by `PyreactBase.image`!).
    - NetEase `font/font_metadata.json` + `FZLTHJW_1.ttf` (fallback), `FZLTZHJW_2.ttf`, `FZLTDHJW_3.ttf`, `HanYiLiLiangHeiJian.ttf`, `MC_TEN.ttf`, `unifont-16.0.04.ttf`.
    - NetEase `ui/_ui_defs.json` (108 files) & `ui/ui_common.json` overlay + `texts/zh_CN.lang` (338,779 B NetEase localization overlay).
- **Optional / Feature Packs**: `chemistry` (+ `chemistry_1.20.50..1.21.30`), `furnace_recipe_book`, `persona`, `beta`, `oreui`, `vanilla_login`, `vanilla_music`, `vanilla_trial`, `experimental_*`.
- **Encrypted Pack Manifest**: `data\netease_resource_packs.json` (771 bytes) is encrypted with header `Netease Encrypted\r\n` (`4e65746561736520456e637279707465640d0a`); headless runtime loads directories directly from filesystem config without needing to decrypt it.

#### B. Recommended Pack Stack & Resolution Order for `pyreact-headless-mcui`

Ordered from **highest priority (index 0, wins lookups)** to **lowest priority (base fallback)**:

1. **User / Mod Resource Pack(s)** (e.g., `pyreact-ore-ui/resource_pack/` or addon `resource_pack/` in declared world/global pack order)
2. **`data/resource_packs/vanilla_netease/`** (NetEase China overlay — provides `white_bg.png`, NetEase fonts, NetEase UI overrides, NetEase `zh_CN.lang`)
3. **`data/resource_packs/vanilla/`** (Bedrock base UI, 344 9-slice sidecars, `default8.png`, `glyph_*.png`, `smooth/`, `minecraft-seven/ten.ttf`, `zh_CN.lang`)
4. **`data/resource_packs/vanilla_base/`** (Minimal fallback: `startup_screen.json`, `White.png`)
5. *(Optional, opt-in)* `data/resource_packs/chemistry/`, `furnace_recipe_book/`, `persona/`
6. *(Standalone font fallback dir)* `data/fonts/` and `data/gui/dist/hbui/fonts/`

#### C. Asset & UI Merge Rules Across the Pack Stack

| Asset Type | Resolution / Merge Semantics |
|---|---|
| **Textures (`textures/...`)** | Strip any extension if passed; probe highest-priority pack first for `<path>.png`, `<path>.tga`, `<path>.jpg`. Also probe sibling `<path>.json` in the **same** winning pack (or falling back down the stack if the higher pack only replaces the PNG without a sidecar) to extract `nineslice_size`, `base_size`, `tiled`. |
| **`ui/_global_variables.json`** | Load bottom-up (lowest -> highest priority); merge dictionaries so higher-priority packs override individual `$var` keys. |
| **`ui/_ui_defs.json` & UI JSONs** | Load bottom-up (lowest -> highest priority). For each `ui_defs` entry, parse JSONC, merge top-level definitions into its `"namespace"` map (higher-priority definitions with the same base name override or apply `modifications` to lower-priority ones). Note: `pyreact-ore-ui/resource_pack/ui/PyreactBase.json` completely supersedes `PyreactMC/jsonui/PyreactBase.json` when mounted as the top pack. |
| **`font/font_metadata.json`** | Highest-priority pack providing `font/font_metadata.json` wins (`vanilla_netease` overrides `vanilla`), while referenced `font_file` paths (`font/minecraft-seven`, `font/smooth/smooth_`, `font/FZLTHJW_1`, `font/default8`, `font/glyph_XX`) resolve top-down through the pack stack! |
| **`texts/<locale>.lang`** | Load bottom-up (e.g. `vanilla/texts/zh_CN.lang` then `vanilla_netease/texts/zh_CN.lang` then mod pack `texts/zh_CN.lang`); parse `key=value` lines (stripping `#` comments), higher-priority pack overrides duplicate keys. |
| **`sounds/sound_definitions.json`** | Load bottom-up; merge `"sound_definitions"` map by sound event key (`pyreact_ore.*` never collides with vanilla keys). |
