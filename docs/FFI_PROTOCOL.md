# FFI & JSON-RPC Protocol — `mcui_headless.dll` ↔ Python 2.7 (`ctypes`)

> Zero third-party Python 2.7 packages required: `python27/mcui_headless/native_bridge.py` calls `mcui_headless.dll` (`x86_64-pc-windows-msvc`) purely through Python 2.7 stdlib `ctypes` + `json`.

---

## 1. Exported C ABI Symbols (`crates/mcui-ffi`)

```c
// Version & memory management
const char* mcui_version(void);
void        mcui_free_string(char* ptr);

// Engine lifecycle
void* mcui_engine_new(const char* config_json_utf8);
void  mcui_engine_free(void* handle);

// Universal JSON-RPC entrypoint (returns heap-allocated UTF-8 JSON; caller frees with mcui_free_string)
// Response envelope:
//   { "ok": true,  "data": <any> }
//   { "ok": false, "error": "<message>" }
char* mcui_engine_call(void* handle, const char* req_json_utf8);

// Fast hot-path typed helpers (return 1 on ok, 0 on error)
int32_t mcui_set_position(void* handle, const char* screen_id, const char* path, float x, float y);
int32_t mcui_set_size(void* handle, const char* screen_id, const char* path, float w, float h, int32_t resize_children);
int32_t mcui_set_alpha(void* handle, const char* screen_id, const char* path, float alpha);
int32_t mcui_set_visible(void* handle, const char* screen_id, const char* path, int32_t visible, int32_t force_update);
int32_t mcui_get_size(void* handle, const char* screen_id, const char* path, float* out_w, float* out_h);
int32_t mcui_get_global_position(void* handle, const char* screen_id, const char* path, float* out_x, float* out_y);
```

---

## 2. `mcui_engine_new` Config Schema

```json
{
  "game_data_root": "D:/MCStudioDownload/game/MinecraftPE_Netease/3.11.0.499929/data",
  "extra_packs": [
    "D:/Happy2018newの个人文件/GitHub/pyreact-ore-ui/resource_pack"
  ],
  "phys_width": 1920,
  "phys_height": 1020,
  "gui_scale": 4.0,
  "locale": "zh_CN",
  "touch_mode": false,
  "platform": 0,
  "safe_area_insets": [0.0, 0.0, 0.0, 0.0]
}
```
- `gui_scale`: `null` or `<= 0` uses automatic desktop scale from `GuiData::auto_desktop`; explicit float overrides scale directly.
- `platform`: `0` = Windows PC, `1` = iOS, `2` = Android.

---

## 3. JSON-RPC Operations (`mcui_engine_call`)

### A. Viewport & Screen Stack
| `op` | Request Fields | `data` Response |
|---|---|---|
| `set_viewport` | `phys_width`, `phys_height`, `gui_scale?`, `touch_mode?`, `safe_area_insets?` | `{ "phys_size": [w, h], "logical_size": [w, h], "gui_scale": f, "inv_gui_scale": f }` |
| `get_screen_info` | *(none)* | `{ "phys_size": [w, h], "logical_size": [w, h], "gui_scale": f, "inv_gui_scale": f, "touch_mode": bool, "platform": int }` |
| `create_screen` | `screen_id`, `screen_def` (e.g. `"PyreactBase.navigatorScreen00"`), `is_hud` (`bool`), `push` (`bool`), `env_vars?` (`object`) | `{ "screen_id": str, "root_size": [w, h] }` |
| `pop_screen` | `screen_id?` (if omitted, pops top non-HUD push screen) | `{ "popped": str \| null }` |
| `remove_screen` | `screen_id` | `{ "removed": bool }` |
| `set_screen_visible` | `screen_id`, `visible` | `true` |
| `update_screen` | `screen_id`, `force_update` (`bool`) | `{ "events": [...] }` |
| `tick` | `dt` (`f32`, seconds) | `{ "events": [...] }` |
| `set_global_bindings` | `screen_id?` (optional; global if omitted), `bindings` (`object` of `#key -> val`) | `true` |

### B. Control Tree & Geometry (`BaseUIControl`)
| `op` | Request Fields | `data` Response |
|---|---|---|
| `has_control` | `screen_id`, `path` | `bool` |
| `get_control_type` | `screen_id`, `path` | `str \| null` |
| `get_children_names` | `screen_id`, `path` | `[str, ...]` |
| `clone_control` | `screen_id`, `template_path`, `parent_path`, `new_name`, `sync_refresh` (`bool`), `force_update` (`bool`) | `bool` |
| `remove_control` | `screen_id`, `path` | `bool` |
| `set_visible` | `screen_id`, `path`, `visible` (`bool`), `force_update` (`bool`) | `bool` |
| `get_visible` | `screen_id`, `path` | `bool` |
| `set_layer` | `screen_id`, `path`, `layer` (`i32`), `sync_refresh` (`bool`), `force_update` (`bool`) | `bool` |
| `get_layer` | `screen_id`, `path` | `i32` |
| `set_size` | `screen_id`, `path`, `size`: `[w, h]`, `resize_children` (`bool`) | `bool` |
| `get_size` | `screen_id`, `path` | `[w, h]` |
| `set_full_size` | `screen_id`, `path`, `axis` (`"x"\|"y"`), `follow_type`, `relative_value`, `absolute_value` | `bool` |
| `set_max_size` | `screen_id`, `path`, `size`: `[w, h]` | `bool` |
| `set_min_size` | `screen_id`, `path`, `size`: `[w, h]` | `bool` |
| `set_position` | `screen_id`, `path`, `pos`: `[x, y]` | `bool` |
| `get_position` | `screen_id`, `path` | `[x, y]` |
| `set_full_position` | `screen_id`, `path`, `axis` (`"x"\|"y"`), `follow_type`, `relative_value`, `absolute_value` | `bool` |
| `get_global_position` | `screen_id`, `path` | `[x, y]` |
| `set_anchor_from` | `screen_id`, `path`, `anchor` (`str`) | `bool` |
| `set_anchor_to` | `screen_id`, `path`, `anchor` (`str`) | `bool` |
| `set_clip_children` | `screen_id`, `path`, `clips` (`bool`) | `bool` |
| `set_clip_offset` | `screen_id`, `path`, `offset`: `[x, y]` | `bool` |
| `set_alpha` | `screen_id`, `path`, `alpha` (`f32`) | `bool` |
| `get_alpha` | `screen_id`, `path` | `f32` |
| `set_touch_enable` | `screen_id`, `path`, `enabled` (`bool`) | `bool` |
| `get_property_bag` | `screen_id`, `path` | `object` |
| `set_property_bag` | `screen_id`, `path`, `bag` (`object`) | `bool` |

### C. Typed Control Ops (`Label`, `Image`, `Button`, `Toggle`, `Slider`, `TextEdit`, `ScrollView`, `Grid`, `Custom`)
| `op` | Request Fields | `data` Response |
|---|---|---|
| `set_text` | `screen_id`, `path`, `text` (`str`), `sync_size` (`bool`) | `{ "size": [w, h] }` |
| `get_text` | `screen_id`, `path` | `str` |
| `set_text_color` | `screen_id`, `path`, `color`: `[r, g, b]` | `bool` |
| `set_text_font_size` | `screen_id`, `path`, `scale` (`f32`) | `bool` |
| `set_text_line_padding` | `screen_id`, `path`, `padding` (`f32`) | `bool` |
| `set_text_alignment` | `screen_id`, `path`, `alignment` (`"left"\|"center"\|"right"`) | `bool` |
| `set_text_shadow` | `screen_id`, `path`, `enabled` (`bool`) | `bool` |
| `set_text_font` | `screen_id`, `path`, `font_type` (`str`) | `bool` |
| `set_sprite` | `screen_id`, `path`, `texture` (`str`) | `bool` |
| `set_sprite_color` | `screen_id`, `path`, `color`: `[r, g, b]` | `bool` |
| `set_sprite_uv` | `screen_id`, `path`, `uv`: `[u, v]` | `bool` |
| `set_sprite_uv_size` | `screen_id`, `path`, `uv_size`: `[w, h]` | `bool` |
| `set_rotate_pivot` | `screen_id`, `path`, `pivot`: `[px, py]` | `bool` |
| `rotate_sprite` | `screen_id`, `path`, `delta_deg` (`f32`, **incremental** per ModSDK `Rotate`) | `bool` |
| `set_rotate_angle` | `screen_id`, `path`, `angle_deg` (`f32`, absolute) | `bool` |
| `set_sprite_gray` | `screen_id`, `path`, `gray` (`bool`) | `bool` |
| `set_sprite_clip_ratio` | `screen_id`, `path`, `ratio` (`f32`) | `bool` |
| `set_clip_direction` | `screen_id`, `path`, `direction` (`str`) | `bool` |
| `set_image_adaption_type` | `screen_id`, `path`, `adaption_type` (`"normal"\|"filled"\|"oldNineSlice"\|"originNineSlice"`), `nine_slice_data?`: `[L, R, T, B]` (ModSDK order!) | `bool` |
| `add_touch_event_params` | `screen_id`, `path`, `is_swallow` (`bool`) | `bool` |
| `set_toggle_state` | `screen_id`, `path`, `checked` (`bool`) | `bool` |
| `get_toggle_state` | `screen_id`, `path` | `bool` |
| `set_slider_value` | `screen_id`, `path`, `value` (`f32`) | `bool` |
| `get_slider_value` | `screen_id`, `path` | `f32` |
| `set_edit_text` | `screen_id`, `path`, `text` (`str`) | `bool` |
| `get_edit_text` | `screen_id`, `path` | `str` |
| `set_edit_max_length` | `screen_id`, `path`, `max_length` (`u32`) | `bool` |
| `set_scroll_pos` | `screen_id`, `path`, `pos` (`f32`) | `bool` |
| `get_scroll_pos` | `screen_id`, `path` | `f32` |
| `set_scroll_percent` | `screen_id`, `path`, `percent` (`f32`, `0..100`) | `bool` |
| `get_scroll_percent` | `screen_id`, `path` | `f32` |
| `get_scroll_content_path` | `screen_id`, `path` | `str \| null` |
| `set_grid_dimension` | `screen_id`, `path`, `dims`: `[cols, rows]` | `bool` |
| `set_stack_grid_item_count` | `screen_id`, `path`, `count` (`u32`) | `bool` |
| `set_custom_item` | `screen_id`, `path`, `item_name`, `aux`, `is_enchanted`, `user_data?` | `bool` |
| `set_custom_paper_doll` | `screen_id`, `path`, `render_type`, `params` | `bool` |

### D. Animations & Sounds
| `op` | Request Fields | `data` Response |
|---|---|---|
| `register_ui_animations` | `json_str` (`str`), `overwrite` (`bool`) | `bool` |
| `add_property_anim` | `screen_id`, `path`, `anim_name` (`str`) | `bool` |
| `play_property_anim` | `screen_id`, `path`, `anim_name` (`str`) | `bool` |
| `pause_property_anim` | `screen_id`, `path`, `anim_name` (`str`) | `bool` |
| `stop_property_anim` | `screen_id`, `path`, `anim_name` (`str`) | `bool` |
| `remove_property_anim` | `screen_id`, `path`, `anim_name` (`str`) | `bool` |
| `reset_animation` | `screen_id`, `path` | `bool` |
| `set_ui_sound_cancel` | `screen_id`, `path` | `bool` |
| `record_custom_sound` | `name` (`str`), `volume` (`f32`), `pitch` (`f32`), `loop` (`bool`) | `str` (handle id or `"-2"` if missing) |
| `get_sound_log` | `clear` (`bool`) | `[{ "frame", "time_s", "control_path", "sound_name", "volume", "pitch", "source" }, ...]` |

### E. Input Injection
| `op` | Request Fields | `data` Response |
|---|---|---|
| `inject_pointer_move` | `phys_x` (`f32`), `phys_y` (`f32`) | `{ "events": [...] }` |
| `inject_pointer_down` | `phys_x` (`f32`), `phys_y` (`f32`), `button` (`i32`, `0`=left) | `{ "events": [...] }` |
| `inject_pointer_up` | `phys_x` (`f32`), `phys_y` (`f32`), `button` (`i32`, `0`=left) | `{ "events": [...] }` |
| `inject_wheel` | `phys_x` (`f32`), `phys_y` (`f32`), `delta_y` (`f32`) | `{ "events": [...] }` |
| `inject_key` | `key_code` (`i32`), `is_down` (`bool`), `text?` (`str`) | `{ "events": [...] }` |

Event object schema inside `"events"`:
```json
{
  "kind": "button_touch_up | button_touch_down | button_touch_move | button_touch_move_in | button_touch_move_out | button_touch_cancel | button_hover_in | button_hover_out | edit_changed | edit_finished | slider_changed | slider_finished | toggle_changed | anim_clip_finished",
  "screen_id": "navigator_screen_00",
  "control_path": "/root/__pyr_3",
  "payload": {}
}
```

### F. Rendering, Introspection & Anti-Blindspot Diff
| `op` | Request Fields | `data` Response |
|---|---|---|
| `render_png` | `out_path` (`str`), `draw_placeholders` (`bool`, default `false`), `bg_rgba?`: `[r,g,b,a]` (default `[0,0,0,255]`) | `{ "width": u32, "height": u32, "sprite_cmds": usize, "glyph_cmds": usize, "excluded_masks": [...] }` |
| `dump_tree` | `screen_id` | Recursive control tree JSON (`path`, `type`, `pos`, `global_pos`, `size`, `visible`, `enabled`, `alpha`, `layer`, `clips_children`, `lock_size`, `lock_pos`, `text?`, `texture?`) |
| `explain_pixel` | `phys_x` (`u32`), `phys_y` (`u32`) | `[{ "control_path", "kind", "layer", "rect_logical", "texture_or_text", "color", "nineslice", "bilinear" }, ...]` |
| `explain_layout` | `screen_id`, `path` | `{ "anchor_from", "anchor_to", "offset", "size_spec", "min_size", "max_size", "solved_pos", "solved_size", "global_pos", "lock_size", "lock_pos" }` |
| `diff_png` | `ref_png_path` (`str`), `actual_png_path?` (`str`, if omitted uses last rendered framebuffer), `montage_out_path?` (`str`), `threshold` (`u8`, default `2`), `max_clusters` (`usize`, default `6`), `use_excluded_masks` (`bool`, default `true`) | Full `DiffReport` JSON (`global`, `worst_controls`, `clusters`, `montage_path`) |
