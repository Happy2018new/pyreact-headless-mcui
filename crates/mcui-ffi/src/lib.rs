//! `mcui-ffi`: Panic-safe C ABI `cdylib` (`mcui_headless.dll`) for Python 2.7 `ctypes`.
//!
//! Exports all 11 symbols specified in `docs/FFI_PROTOCOL.md` §1.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::panic::{catch_unwind, AssertUnwindSafe};

use mcui_core::{EngineConfig, UiEngine};

/// Return static UTF-8 version string (caller must NOT free).
#[no_mangle]
pub extern "C" fn mcui_version() -> *const c_char {
    static VERSION: &[u8] = b"0.1.0\0";
    VERSION.as_ptr() as *const c_char
}

/// Free a heap-allocated UTF-8 C string returned by `mcui_engine_call`.
///
/// # Safety
/// `ptr` must be NULL or a pointer previously returned by `mcui_engine_call`.
#[no_mangle]
pub unsafe extern "C" fn mcui_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = CString::from_raw(ptr);
    }));
}

fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

fn string_to_raw_c(s: String) -> *mut c_char {
    let clean = if s.as_bytes().contains(&0) {
        s.replace('\0', "")
    } else {
        s
    };
    CString::new(clean)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

/// Create a new headless `UiEngine` handle from UTF-8 JSON configuration.
///
/// Returns NULL on invalid configuration, initialization failure, or panic.
///
/// # Safety
/// `config_json_utf8` may be NULL (uses defaults) or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn mcui_engine_new(config_json_utf8: *const c_char) -> *mut c_void {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let cfg: EngineConfig = match cstr_to_str(config_json_utf8) {
            None => EngineConfig::default(),
            Some(s) if s.trim().is_empty() => EngineConfig::default(),
            Some(s) => match serde_json::from_str(s) {
                Ok(c) => c,
                Err(_) => return std::ptr::null_mut(),
            },
        };
        match UiEngine::new(cfg) {
            Ok(engine) => Box::into_raw(Box::new(engine)) as *mut c_void,
            Err(_) => std::ptr::null_mut(),
        }
    }));
    res.unwrap_or(std::ptr::null_mut())
}

/// Destroy a `UiEngine` handle created by `mcui_engine_new`.
///
/// # Safety
/// `handle` must be NULL or a live pointer returned by `mcui_engine_new` (freed at most once).
#[no_mangle]
pub unsafe extern "C" fn mcui_engine_free(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = Box::from_raw(handle as *mut UiEngine);
    }));
}

/// Universal JSON-RPC entrypoint (`docs/FFI_PROTOCOL.md` §3).
///
/// Returns a heap-allocated UTF-8 JSON string that the caller MUST free via `mcui_free_string`.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; `req_json_utf8` must be a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn mcui_engine_call(
    handle: *mut c_void,
    req_json_utf8: *const c_char,
) -> *mut c_char {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return string_to_raw_c(
                r#"{"ok":false,"error":"NULL engine handle"}"#.to_string(),
            );
        }
        let Some(req_str) = cstr_to_str(req_json_utf8) else {
            return string_to_raw_c(
                r#"{"ok":false,"error":"NULL or non-UTF8 request string"}"#.to_string(),
            );
        };
        let engine = &mut *(handle as *mut UiEngine);
        let resp = engine.handle_rpc_json(req_str);
        string_to_raw_c(resp)
    }));
    match res {
        Ok(ptr) => ptr,
        Err(_) => string_to_raw_c(
            r#"{"ok":false,"error":"internal panic caught at FFI boundary"}"#.to_string(),
        ),
    }
}

/// Fast hot-path typed helper: `BaseUIControl.SetPosition((x, y))`. Returns `1` on ok, `0` on error.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_position(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    x: f32,
    y: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_position(sid, p, x, y))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetSize((w, h), resize_children)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    w: f32,
    h: f32,
    resize_children: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_size(sid, p, w, h, resize_children != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetAlpha(alpha)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_alpha(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    alpha: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_alpha(sid, p, alpha))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetVisible(visible, force_update)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_visible(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    visible: i32,
    force_update: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_visible(sid, p, visible != 0, force_update != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.GetSize()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, `out_w`, and `out_h` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_w: *mut f32,
    out_h: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_w.is_null() || out_h.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        if let Some([w, h]) = engine.fast_get_size(sid, p) {
            *out_w = w;
            *out_h = h;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.GetPosition()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, `out_x`, and `out_y` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_position(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_x: *mut f32,
    out_y: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_x.is_null() || out_y.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some([x, y]) = engine.fast_get_position(sid, p) {
            *out_x = x;
            *out_y = y;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.GetVisible()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_visible` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_visible(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_visible: *mut i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_visible.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(vis) = engine.fast_get_visible(sid, p) {
            *out_visible = i32::from(vis);
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.GetGlobalPosition()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, `out_x`, and `out_y` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_global_position(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_x: *mut f32,
    out_y: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_x.is_null() || out_y.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        if let Some([x, y]) = engine.fast_get_global_position(sid, p) {
            *out_x = x;
            *out_y = y;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScreenNode.GetBaseUIControl` existence check.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_control_exists(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        i32::from(engine.fast_control_exists(sid, p))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: check whether `child_name` exists directly under `parent_path`.
///
/// # Safety
/// `handle`, `screen_id`, `parent_path`, and `child_name` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_child_by_name(
    handle: *mut c_void,
    screen_id: *const c_char,
    parent_path: *const c_char,
    child_name: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(pp), Some(cname)) = (
            cstr_to_str(screen_id),
            cstr_to_str(parent_path),
            cstr_to_str(child_name),
        ) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        i32::from(engine.fast_get_child_by_name(sid, pp, cname))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: copy control type UTF-8 string into caller buffer.
/// Returns byte length `>= 0` (excluding NUL) on success, `-1` if control not found or error.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_buf` (with capacity `buf_len`) must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_control_type(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_buf: *mut c_char,
    buf_len: usize,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_buf.is_null() || buf_len == 0 {
            return -1;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return -1;
        };
        let engine = &*(handle as *const UiEngine);
        let Some(ctype) = engine.fast_get_control_type(sid, p) else {
            return -1;
        };
        let bytes = ctype.as_bytes();
        let copy_len = bytes.len().min(buf_len - 1);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf as *mut u8, copy_len);
        *(out_buf.add(copy_len)) = 0;
        copy_len as i32
    }));
    res.unwrap_or(-1)
}

/// Fast hot-path typed helper: `ScreenNode.Clone`.
///
/// # Safety
/// `handle`, `screen_id`, `src_path`, `parent_path`, and `new_name` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_clone_control(
    handle: *mut c_void,
    screen_id: *const c_char,
    src_path: *const c_char,
    parent_path: *const c_char,
    new_name: *const c_char,
    sync_refresh: i32,
    force_update: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(src), Some(par), Some(name)) = (
            cstr_to_str(screen_id),
            cstr_to_str(src_path),
            cstr_to_str(parent_path),
            cstr_to_str(new_name),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_clone_control(
            sid,
            src,
            par,
            name,
            sync_refresh != 0,
            force_update != 0,
        ))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScreenNode.RemoveChildControl` by full path.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_remove_control(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_remove_control(sid, p))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: remove direct child `child_name` under `parent_path`.
///
/// # Safety
/// `handle`, `screen_id`, `parent_path`, and `child_name` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_remove_child(
    handle: *mut c_void,
    screen_id: *const c_char,
    parent_path: *const c_char,
    child_name: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(par), Some(name)) = (
            cstr_to_str(screen_id),
            cstr_to_str(parent_path),
            cstr_to_str(child_name),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_remove_child(sid, par, name))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScreenNode.UpdateScreen(force_update)`.
///
/// # Safety
/// `handle` and `screen_id` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_update_screen(
    handle: *mut c_void,
    screen_id: *const c_char,
    sync_refresh: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let Some(sid) = cstr_to_str(screen_id) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_update_screen(sid, sync_refresh != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetLayer(layer, sync_refresh, force_update)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_layer(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    layer: i32,
    sync_refresh: i32,
    force_update: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_layer(sid, p, layer, sync_refresh != 0, force_update != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.GetLayer()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_layer` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_layer(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_layer: *mut i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_layer.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(layer) = engine.fast_get_layer(sid, p) {
            *out_layer = layer;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.GetAlpha()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_alpha` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_alpha(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_alpha: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_alpha.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(a) = engine.fast_get_alpha(sid, p) {
            *out_alpha = a;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetTouchEnable(enabled)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_touch_enable(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    enabled: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_touch_enable(sid, p, enabled != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetClipChildren(clip)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_clip_children(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    clip: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_clip_children(sid, p, clip != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetClipOffset((x, y))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_clip_offset(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    x: f32,
    y: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_clip_offset(sid, p, x, y))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetMaxSize((w, h))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_max_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    w: f32,
    h: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_max_size(sid, p, w, h))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetMinSize((w, h))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_min_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    w: f32,
    h: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_min_size(sid, p, w, h))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetFullSize`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, `axis`, and `follow_type` must be valid pointers.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mcui_set_full_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    axis: *const c_char,
    follow_type: *const c_char,
    relative_val: f32,
    abs_val: f32,
    fit: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(ax), Some(ft)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(axis),
            cstr_to_str(follow_type),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_full_size(sid, p, ax, ft, relative_val, abs_val, fit != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetFullPosition`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, `axis`, and `follow_type` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_full_position(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    axis: *const c_char,
    follow_type: *const c_char,
    relative_val: f32,
    abs_val: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(ax), Some(ft)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(axis),
            cstr_to_str(follow_type),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_full_position(sid, p, ax, ft, relative_val, abs_val))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetAnchorFrom(anchor)`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `anchor` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_anchor_from(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    anchor: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(anc)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(anchor),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_anchor_from(sid, p, anc))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `BaseUIControl.SetAnchorTo(anchor)`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `anchor` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_anchor_to(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    anchor: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(anc)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(anchor),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_anchor_to(sid, p, anc))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetSprite(texture_path)`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `texture_path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_sprite(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    texture_path: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(tex)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(texture_path),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_sprite(sid, p, tex))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetSpriteColor((r, g, b))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_sprite_color(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    r: f32,
    g: f32,
    b: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_sprite_color(sid, p, r, g, b))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetSpriteUV((u, v))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_sprite_uv(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    u: f32,
    v: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_sprite_uv(sid, p, u, v))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetSpriteUVSize((uw, vh))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_sprite_uv_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    uw: f32,
    vh: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_sprite_uv_size(sid, p, uw, vh))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetSpriteGray(gray)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_sprite_gray(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    gray: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_sprite_gray(sid, p, gray != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetSpriteClipRatio(ratio)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_sprite_clip_ratio(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    ratio: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_sprite_clip_ratio(sid, p, ratio))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetClipDirection(direction)`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `direction` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_clip_direction(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    direction: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(dir)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(direction),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_clip_direction(sid, p, dir))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.Rotate(delta_deg)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_rotate_sprite(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    delta_deg: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_rotate_sprite(sid, p, delta_deg))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetRotateAngle(angle_deg)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_rotate_angle(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    angle_deg: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_rotate_angle(sid, p, angle_deg))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetRotatePivot((px, py))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_rotate_pivot(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    px: f32,
    py: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_rotate_pivot(sid, p, px, py))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ImageUIControl.SetImageAdaptionType`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `adaption_type` must be valid pointers.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mcui_set_image_adaption_type(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    adaption_type: *const c_char,
    has_nine_slice: i32,
    l: f32,
    r: f32,
    t: f32,
    b: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(mode)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(adaption_type),
        ) else {
            return 0;
        };
        let ns = if has_nine_slice != 0 {
            Some([l, r, t, b])
        } else {
            None
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_image_adaption_type(sid, p, mode, ns))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.SetText(text, sync_size)`.
/// Writes resulting logical size into optional non-null `out_w`, `out_h`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `text` must be valid pointers; `out_w`/`out_h` may be NULL.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    text: *const c_char,
    sync_size: i32,
    out_w: *mut f32,
    out_h: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(txt)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(text),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        if let Some([w, h]) = engine.fast_set_text(sid, p, txt, sync_size != 0) {
            if !out_w.is_null() {
                *out_w = w;
            }
            if !out_h.is_null() {
                *out_h = h;
            }
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.SetTextColor((r, g, b))`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text_color(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    r: f32,
    g: f32,
    b: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_text_color(sid, p, r, g, b))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.SetTextFontSize(scale)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text_font_size(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    scale: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_text_font_size(sid, p, scale))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.SetTextLinePadding(padding)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text_line_padding(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    padding: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_text_line_padding(sid, p, padding))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.SetTextAlignment(alignment)`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `alignment` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text_alignment(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    alignment: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(align)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(alignment),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_text_alignment(sid, p, align))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.EnableTextShadow` / `DisableTextShadow`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text_shadow(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    enabled: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_text_shadow(sid, p, enabled != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `LabelUIControl.SetTextFont(font_type)`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `font_type` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_text_font(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    font_type: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p), Some(ft)) = (
            cstr_to_str(screen_id),
            cstr_to_str(path),
            cstr_to_str(font_type),
        ) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_text_font(sid, p, ft))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ButtonUIControl.AddTouchEventParams`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_add_touch_event_params(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    is_swallow: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_add_touch_event_params(sid, p, is_swallow != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `SliderUIControl.SetSliderValue(value)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_slider_value(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    value: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_slider_value(sid, p, value))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `SliderUIControl.GetSliderValue()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_value` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_slider_value(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_value: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_value.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(v) = engine.fast_get_slider_value(sid, p) {
            *out_value = v;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScrollViewUIControl.SetScrollViewPos(pos)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_scroll_pos(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    pos: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_scroll_pos(sid, p, pos))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScrollViewUIControl.GetScrollViewPos()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_pos` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_scroll_pos(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_pos: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_pos.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(v) = engine.fast_get_scroll_pos(sid, p) {
            *out_pos = v;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScrollViewUIControl.SetScrollViewPercentValue(percent)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_scroll_percent(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    percent: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_scroll_percent(sid, p, percent))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScrollViewUIControl.GetScrollViewPercentValue()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_percent` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_scroll_percent(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_percent: *mut f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_percent.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(v) = engine.fast_get_scroll_percent(sid, p) {
            *out_percent = v;
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ToggleUIControl.SetToggleState(checked)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_toggle_state(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    checked: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_toggle_state(sid, p, checked != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ToggleUIControl.GetToggleState()`.
///
/// # Safety
/// `handle`, `screen_id`, `path`, and `out_checked` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_get_toggle_state(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    out_checked: *mut i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_checked.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &*(handle as *const UiEngine);
        if let Some(st) = engine.fast_get_toggle_state(sid, p) {
            *out_checked = i32::from(st);
            1
        } else {
            0
        }
    }));
    res.unwrap_or(0)
}

/// Fast in-memory RGBA render with display-list fingerprinting and dirty-rect tracking.
///
/// Returned pointer is borrowed from the engine's internal framebuffer or patch buffer and
/// stays valid until the next render/viewport/free call on `handle`. Caller MUST NOT free it.
///
/// `out_dirty`: `0` = unchanged (`NULL`, `len=0`), `1` = dirty rect `(rx,ry,rw,rh)`,
/// `2` = full frame `(0,0,w,h)`, `-1` = error/panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; non-null `out_*` pointers must be writable.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mcui_render_rgba_fast(
    handle: *mut c_void,
    draw_placeholders: i32,
    bg_r: u8,
    bg_g: u8,
    bg_b: u8,
    bg_a: u8,
    force_full: i32,
    out_w: *mut u32,
    out_h: *mut u32,
    out_dirty: *mut i32,
    out_rx: *mut u32,
    out_ry: *mut u32,
    out_rw: *mut u32,
    out_rh: *mut u32,
    out_len: *mut usize,
) -> *const u8 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            if !out_dirty.is_null() {
                *out_dirty = -1;
            }
            if !out_len.is_null() {
                *out_len = 0;
            }
            return std::ptr::null();
        }
        let engine = &mut *(handle as *mut UiEngine);
        let meta = engine.render_rgba_fast(
            draw_placeholders != 0,
            [bg_r, bg_g, bg_b, bg_a],
            force_full != 0,
        );
        if !out_w.is_null() {
            *out_w = meta.width;
        }
        if !out_h.is_null() {
            *out_h = meta.height;
        }
        if !out_dirty.is_null() {
            *out_dirty = meta.dirty;
        }
        if !out_rx.is_null() {
            *out_rx = meta.rx;
        }
        if !out_ry.is_null() {
            *out_ry = meta.ry;
        }
        if !out_rw.is_null() {
            *out_rw = meta.rw;
        }
        if !out_rh.is_null() {
            *out_rh = meta.rh;
        }
        if !out_len.is_null() {
            *out_len = meta.len;
        }
        meta.ptr
    }));
    match res {
        Ok(ptr) => ptr,
        Err(_) => {
            if !out_dirty.is_null() {
                *out_dirty = -1;
            }
            if !out_len.is_null() {
                *out_len = 0;
            }
            std::ptr::null()
        }
    }
}

/// Fast in-memory RGBA render with 64x64 tile-diff delta encoding over `last_sent_rgba`.
///
/// Returned pointer is borrowed from the engine's internal framebuffer (`mode == 2`) or
/// `tile_pack_buf` (`mode == 3`) and stays valid until the next render/viewport/free call on
/// `handle`. Caller MUST NOT free it.
///
/// `out_mode`: `0` = unchanged (`NULL`, `len=0`), `2` = full RGBA frame `(0,0,w,h)`,
/// `3` = packed 64x64 tile-diff payload (`[u32_be count] + [u16_be tx, ty, tw, th, u8[tw*th*4]]*`),
/// `-1` = error/panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; non-null `out_*` pointers must be writable.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mcui_render_rgba_tiles(
    handle: *mut c_void,
    draw_placeholders: i32,
    bg_r: u8,
    bg_g: u8,
    bg_b: u8,
    bg_a: u8,
    force_full: i32,
    out_w: *mut u32,
    out_h: *mut u32,
    out_mode: *mut i32,
    out_dirty: *mut i32,
    out_rx: *mut u32,
    out_ry: *mut u32,
    out_rw: *mut u32,
    out_rh: *mut u32,
    out_tile_count: *mut u32,
    out_len: *mut usize,
) -> *const u8 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            if !out_mode.is_null() {
                *out_mode = -1;
            }
            if !out_dirty.is_null() {
                *out_dirty = -1;
            }
            if !out_tile_count.is_null() {
                *out_tile_count = 0;
            }
            if !out_len.is_null() {
                *out_len = 0;
            }
            return std::ptr::null();
        }
        let engine = &mut *(handle as *mut UiEngine);
        let meta = engine.render_rgba_tiles(
            draw_placeholders != 0,
            [bg_r, bg_g, bg_b, bg_a],
            force_full != 0,
        );
        if !out_w.is_null() {
            *out_w = meta.width;
        }
        if !out_h.is_null() {
            *out_h = meta.height;
        }
        if !out_mode.is_null() {
            *out_mode = meta.mode;
        }
        if !out_dirty.is_null() {
            *out_dirty = meta.dirty;
        }
        if !out_rx.is_null() {
            *out_rx = meta.rx;
        }
        if !out_ry.is_null() {
            *out_ry = meta.ry;
        }
        if !out_rw.is_null() {
            *out_rw = meta.rw;
        }
        if !out_rh.is_null() {
            *out_rh = meta.rh;
        }
        if !out_tile_count.is_null() {
            *out_tile_count = meta.tile_count;
        }
        if !out_len.is_null() {
            *out_len = meta.len;
        }
        meta.ptr
    }));
    match res {
        Ok(ptr) => ptr,
        Err(_) => {
            if !out_mode.is_null() {
                *out_mode = -1;
            }
            if !out_dirty.is_null() {
                *out_dirty = -1;
            }
            if !out_tile_count.is_null() {
                *out_tile_count = 0;
            }
            if !out_len.is_null() {
                *out_len = 0;
            }
            std::ptr::null()
        }
    }
}

/// Parallel-decode and cache all `.png` textures under the requested pack-relative
/// subdirectories using `rayon`.
///
/// `dirs_json` may be NULL or empty to scan the default UI texture directories, or a UTF-8 JSON
/// array of pack-relative directory strings (e.g. `["textures/pyreact_ore","textures/ui"]`).
/// Returns the number of newly prewarmed textures (`>= 0`), or `-1` on invalid arguments / panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; `dirs_json` may be NULL or a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn mcui_prewarm_textures(
    handle: *mut c_void,
    dirs_json: *const c_char,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return -1;
        }
        let dirs_owned: Vec<String> = match cstr_to_str(dirs_json) {
            None => Vec::new(),
            Some(s) if s.trim().is_empty() => Vec::new(),
            Some(s) => match serde_json::from_str::<Vec<String>>(s) {
                Ok(v) => v,
                Err(_) => return -1,
            },
        };
        let engine = &mut *(handle as *mut UiEngine);
        let dir_refs: Vec<&str> = dirs_owned.iter().map(String::as_str).collect();
        engine.prewarm_textures(&dir_refs) as i32
    }));
    res.unwrap_or(-1)
}

/// Resize the viewport in-place without destroying `TextureStore`, `FontEngine`, `GlyphAtlas`,
/// or `StaticAtlas`.
///
/// Pass `gui_scale <= 0.0` (or non-finite) to auto-compute `gui_scale` from `(phys_w, phys_h)`.
/// Returns `1` on success, `0` on invalid dimensions / NULL handle / panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer.
#[no_mangle]
pub unsafe extern "C" fn mcui_resize(
    handle: *mut c_void,
    phys_w: u32,
    phys_h: u32,
    gui_scale: f32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let engine = &mut *(handle as *mut UiEngine);
        let gs = if gui_scale.is_finite() && gui_scale > 0.0 {
            Some(gui_scale)
        } else {
            None
        };
        i32::from(engine.resize(phys_w, phys_h, gs))
    }));
    res.unwrap_or(0)
}

/// Export the current visible screen stack as a little-endian binary `MUDL` v2 quad list.
///
/// Contract:
/// - `out_len` must be non-null; receives the exact byte length on `0` or `-2`.
/// - If `out_buf` is NULL: size-query mode — writes `needed` to `*out_len`, returns `0`.
/// - If `out_buf` is non-NULL and `buf_cap >= needed`: copies `needed` bytes into `out_buf`,
///   writes `needed` to `*out_len`, returns `0`.
/// - If `out_buf` is non-NULL and `buf_cap < needed`: writes `needed` to `*out_len`, returns `-2`.
/// - Returns `-1` on NULL `handle`, NULL `out_len`, or caught panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; `out_len` must be writable; if `out_buf` is
/// non-null, it must be writable for at least `buf_cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn mcui_export_display_list(
    handle: *mut c_void,
    out_buf: *mut u8,
    buf_cap: usize,
    out_len: *mut usize,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_len.is_null() {
            return -1;
        }
        let engine = &mut *(handle as *mut UiEngine);
        let no_text = engine.no_text;
        let bytes = engine.export_display_list(false, no_text);
        let needed = bytes.len();
        *out_len = needed;
        if out_buf.is_null() {
            return 0;
        }
        if buf_cap < needed {
            return -2;
        }
        if needed > 0 {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, needed);
        }
        0
    }));
    res.unwrap_or(-1)
}

/// Extended binary `MUDL` v1 display-list export allowing explicit `draw_placeholders` and `no_text`.
///
/// Return codes and buffer contract are identical to [`mcui_export_display_list`].
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; `out_len` must be writable; if `out_buf` is
/// non-null, it must be writable for at least `buf_cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn mcui_export_display_list_ex(
    handle: *mut c_void,
    draw_placeholders: i32,
    no_text: i32,
    out_buf: *mut u8,
    buf_cap: usize,
    out_len: *mut usize,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_len.is_null() {
            return -1;
        }
        let engine = &mut *(handle as *mut UiEngine);
        let bytes = engine.export_display_list(draw_placeholders != 0, no_text != 0);
        let needed = bytes.len();
        *out_len = needed;
        if out_buf.is_null() {
            return 0;
        }
        if buf_cap < needed {
            return -2;
        }
        if needed > 0 {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, needed);
        }
        0
    }));
    res.unwrap_or(-1)
}

/// Fetch raw RGBA8 texture pixels and metadata from the persistent texture registry.
///
/// - `tex_id == 0`: static `1x1` opaque white `[255, 255, 255, 255]` (`gen = 1`).
/// - `tex_id == 1`: dynamic RGBA8 glyph atlas (`gen = glyph_atlas_gen`).
/// - `tex_id == 2`: dynamic RGBA8 static small-texture / movable-type atlas (`gen = static_atlas_gen`).
/// - `tex_id >= 3`: large/repeating static loaded texture (`TextureId(tex_id - 3)`, `gen = 1`).
///
/// Contract:
/// - `out_len` must be non-null; optional `out_w`, `out_h`, `out_gen` are populated on `0` or `-2`.
/// - If `out_buf` is NULL: size/metadata query mode — returns `0`.
/// - If `out_buf` is non-NULL and `buf_cap >= needed`: copies `needed` bytes into `out_buf`, returns `0`.
/// - If `out_buf` is non-NULL and `buf_cap < needed`: writes `needed` to `*out_len`, returns `-2`.
/// - Returns `-1` on NULL `handle`, NULL `out_len`, unknown `tex_id`, or caught panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer; non-null output pointers must be writable; if
/// `out_buf` is non-null, it must be writable for at least `buf_cap` bytes.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mcui_get_texture_rgba(
    handle: *mut c_void,
    tex_id: u32,
    out_w: *mut u32,
    out_h: *mut u32,
    out_gen: *mut u32,
    out_buf: *mut u8,
    buf_cap: usize,
    out_len: *mut usize,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || out_len.is_null() {
            return -1;
        }
        let engine = &*(handle as *const UiEngine);
        let Some((w, h, gen, pixels)) = engine.get_texture_rgba(tex_id) else {
            return -1;
        };
        let needed = pixels.len();
        if !out_w.is_null() {
            *out_w = w;
        }
        if !out_h.is_null() {
            *out_h = h;
        }
        if !out_gen.is_null() {
            *out_gen = gen;
        }
        *out_len = needed;
        if out_buf.is_null() {
            return 0;
        }
        if buf_cap < needed {
            return -2;
        }
        if needed > 0 {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), out_buf, needed);
        }
        0
    }));
    res.unwrap_or(-1)
}

/// Fast hot-path typed helper: `ButtonUIControl.SetHandleButtonMoveEvent(enabled)`.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_handle_button_move_event(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    enabled: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_handle_button_move_event(sid, p, enabled != 0))
    }));
    res.unwrap_or(0)
}

/// Fast hot-path typed helper: `ScreenNode.SetSelectControl(path, enable)`.
///
/// Selects or deselects a `TextEditComponent` (requiring `focus_enabled == true` when enabling).
/// Any resulting `edit_finished` events are queued on the engine and drained on next `tick`/`update_screen`.
/// Returns `1` on success, `0` on failure / invalid control / NULL handle.
///
/// # Safety
/// `handle`, `screen_id`, and `path` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_select_control(
    handle: *mut c_void,
    screen_id: *const c_char,
    path: *const c_char,
    enable: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let (Some(sid), Some(p)) = (cstr_to_str(screen_id), cstr_to_str(path)) else {
            return 0;
        };
        let engine = &mut *(handle as *mut UiEngine);
        i32::from(engine.fast_set_select_control(sid, p, enable != 0))
    }));
    res.unwrap_or(0)
}

/// Enable or disable cold-texture 1-frame blank audit mode (`SpriteComponent::render 0x6f489d0`).
///
/// Returns `1` on success, `0` on NULL handle or caught panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer.
#[no_mangle]
pub unsafe extern "C" fn mcui_set_cold_texture_audit(
    handle: *mut c_void,
    enabled: i32,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let engine = &mut *(handle as *mut UiEngine);
        engine.set_cold_texture_audit(enabled != 0);
        1
    }));
    res.unwrap_or(0)
}

/// Reset all warmed textures and pending cold misses for cold-texture auditing.
///
/// Returns `1` on success, `0` on NULL handle or caught panic.
///
/// # Safety
/// `handle` must be a valid `UiEngine` pointer.
#[no_mangle]
pub unsafe extern "C" fn mcui_reset_warm_textures(handle: *mut c_void) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return 0;
        }
        let engine = &mut *(handle as *mut UiEngine);
        engine.reset_warm_textures();
        1
    }));
    res.unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_c_abi_lifecycle_and_fast_helpers() {
        unsafe {
            let ver = CStr::from_ptr(mcui_version()).to_str().unwrap();
            assert_eq!(ver, "0.1.0");

            let cfg = CString::new(r#"{"phys_width":640,"phys_height":360,"gui_scale":2.0}"#).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            // Call get_screen_info via mcui_engine_call
            let req = CString::new(r#"{"op":"get_screen_info"}"#).unwrap();
            let ptr = mcui_engine_call(handle, req.as_ptr());
            assert!(!ptr.is_null());
            let resp_str = CStr::from_ptr(ptr).to_str().unwrap().to_string();
            mcui_free_string(ptr);
            let resp: serde_json::Value = serde_json::from_str(&resp_str).unwrap();
            assert_eq!(resp["ok"], serde_json::json!(true));
            assert_eq!(resp["data"]["logical_size"], serde_json::json!([320.0, 180.0]));

            // Register a screen & exercise all 6 fast helpers
            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"ffi\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"box\":{\"type\":\"panel\",\"size\":[10,10]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            let p1 = mcui_engine_call(handle, reg.as_ptr());
            mcui_free_string(p1);

            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"ffi.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            let p2 = mcui_engine_call(handle, create.as_ptr());
            mcui_free_string(p2);

            let sid = CString::new("s0").unwrap();
            let path = CString::new("/box").unwrap();
            assert_eq!(mcui_set_size(handle, sid.as_ptr(), path.as_ptr(), 42.0, 24.0, 0), 1);
            assert_eq!(mcui_set_position(handle, sid.as_ptr(), path.as_ptr(), 7.0, 9.0), 1);
            assert_eq!(mcui_set_alpha(handle, sid.as_ptr(), path.as_ptr(), 0.5), 1);
            assert_eq!(mcui_set_visible(handle, sid.as_ptr(), path.as_ptr(), 1, 0), 1);

            let (mut w, mut h) = (0.0_f32, 0.0_f32);
            assert_eq!(mcui_get_size(handle, sid.as_ptr(), path.as_ptr(), &mut w, &mut h), 1);
            assert_eq!((w, h), (42.0, 24.0));

            let (mut gx, mut gy) = (0.0_f32, 0.0_f32);
            assert_eq!(
                mcui_get_global_position(handle, sid.as_ptr(), path.as_ptr(), &mut gx, &mut gy),
                1
            );
            assert_eq!((gx, gy), (7.0, 9.0));

            let (mut px, mut py) = (0.0_f32, 0.0_f32);
            assert_eq!(
                mcui_get_position(handle, sid.as_ptr(), path.as_ptr(), &mut px, &mut py),
                1
            );
            assert_eq!((px, py), (7.0, 9.0));

            let mut vis = -1i32;
            assert_eq!(
                mcui_get_visible(handle, sid.as_ptr(), path.as_ptr(), &mut vis),
                1
            );
            assert_eq!(vis, 1);
            assert_eq!(mcui_set_visible(handle, sid.as_ptr(), path.as_ptr(), 0, 0), 1);
            assert_eq!(
                mcui_get_visible(handle, sid.as_ptr(), path.as_ptr(), &mut vis),
                1
            );
            assert_eq!(vis, 0);

            mcui_engine_free(handle);
        }
    }

    #[test]
    fn test_extended_zero_json_c_abi_symbols() {
        unsafe {
            let cfg =
                CString::new(r#"{"phys_width":640,"phys_height":360,"gui_scale":2.0}"#).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"ext\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"root\":{\"type\":\"panel\",\"size\":[320,180],\"controls\":[{\"img_t\":{\"type\":\"image\",\"size\":[20,20],\"texture\":\"\"}},{\"lbl_t\":{\"type\":\"label\",\"size\":[60,12],\"text\":\"hi\"}},{\"btn_t\":{\"type\":\"button\",\"size\":[40,20]}},{\"sld_t\":{\"type\":\"slider\",\"size\":[80,10]}},{\"tog_t\":{\"type\":\"toggle\",\"size\":[20,10]}}]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));
            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"ext.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            let sid = CString::new("s0").unwrap();
            let root = CString::new("/root").unwrap();
            let img_t = CString::new("/root/img_t").unwrap();
            let cloned_name = CString::new("img_clone").unwrap();
            let cloned_path = CString::new("/root/img_clone").unwrap();

            assert_eq!(mcui_control_exists(handle, sid.as_ptr(), img_t.as_ptr()), 1);
            assert_eq!(mcui_control_exists(handle, sid.as_ptr(), cloned_path.as_ptr()), 0);
            assert_eq!(
                mcui_clone_control(
                    handle,
                    sid.as_ptr(),
                    img_t.as_ptr(),
                    root.as_ptr(),
                    cloned_name.as_ptr(),
                    0,
                    0
                ),
                1
            );
            assert_eq!(mcui_control_exists(handle, sid.as_ptr(), cloned_path.as_ptr()), 1);
            assert_eq!(
                mcui_get_child_by_name(handle, sid.as_ptr(), root.as_ptr(), cloned_name.as_ptr()),
                1
            );

            let mut type_buf = [0i8; 64];
            let tlen = mcui_get_control_type(
                handle,
                sid.as_ptr(),
                cloned_path.as_ptr(),
                type_buf.as_mut_ptr(),
                type_buf.len(),
            );
            assert_eq!(tlen, 5);
            assert_eq!(CStr::from_ptr(type_buf.as_ptr()).to_str().unwrap(), "image");

            assert_eq!(mcui_set_layer(handle, sid.as_ptr(), cloned_path.as_ptr(), 42, 0, 0), 1);
            let mut layer = 0i32;
            assert_eq!(mcui_get_layer(handle, sid.as_ptr(), cloned_path.as_ptr(), &mut layer), 1);
            assert_eq!(layer, 42);

            let tex = CString::new("textures/ui/white_bg").unwrap();
            let clip_dir = CString::new("left").unwrap();
            let adapt = CString::new("originNineSlice").unwrap();
            let axis_x = CString::new("x").unwrap();
            let follow_parent = CString::new("parent").unwrap();
            let anc_tl = CString::new("top_left").unwrap();
            assert_eq!(mcui_set_sprite(handle, sid.as_ptr(), cloned_path.as_ptr(), tex.as_ptr()), 1);
            assert_eq!(mcui_set_sprite_color(handle, sid.as_ptr(), cloned_path.as_ptr(), 0.2, 0.4, 0.6), 1);
            assert_eq!(mcui_set_sprite_uv(handle, sid.as_ptr(), cloned_path.as_ptr(), 4.0, 8.0), 1);
            assert_eq!(mcui_set_sprite_uv_size(handle, sid.as_ptr(), cloned_path.as_ptr(), 16.0, 16.0), 1);
            assert_eq!(mcui_set_sprite_gray(handle, sid.as_ptr(), cloned_path.as_ptr(), 1), 1);
            assert_eq!(mcui_set_sprite_clip_ratio(handle, sid.as_ptr(), cloned_path.as_ptr(), 0.25), 1);
            assert_eq!(mcui_set_clip_direction(handle, sid.as_ptr(), cloned_path.as_ptr(), clip_dir.as_ptr()), 1);
            assert_eq!(mcui_rotate_sprite(handle, sid.as_ptr(), cloned_path.as_ptr(), 15.0), 1);
            assert_eq!(mcui_set_rotate_angle(handle, sid.as_ptr(), cloned_path.as_ptr(), 45.0), 1);
            assert_eq!(mcui_set_rotate_pivot(handle, sid.as_ptr(), cloned_path.as_ptr(), 0.5, 0.5), 1);
            assert_eq!(mcui_set_image_adaption_type(handle, sid.as_ptr(), cloned_path.as_ptr(), adapt.as_ptr(), 1, 2.0, 2.0, 3.0, 3.0), 1);
            assert_eq!(mcui_set_clip_children(handle, sid.as_ptr(), cloned_path.as_ptr(), 1), 1);
            assert_eq!(mcui_set_clip_offset(handle, sid.as_ptr(), cloned_path.as_ptr(), 1.0, 2.0), 1);
            assert_eq!(mcui_set_max_size(handle, sid.as_ptr(), cloned_path.as_ptr(), 100.0, 50.0), 1);
            assert_eq!(mcui_set_min_size(handle, sid.as_ptr(), cloned_path.as_ptr(), 10.0, 10.0), 1);
            assert_eq!(mcui_set_full_size(handle, sid.as_ptr(), cloned_path.as_ptr(), axis_x.as_ptr(), follow_parent.as_ptr(), 0.5, -4.0, 0), 1);
            assert_eq!(mcui_set_full_position(handle, sid.as_ptr(), cloned_path.as_ptr(), axis_x.as_ptr(), follow_parent.as_ptr(), 0.1, 2.0), 1);
            assert_eq!(mcui_set_anchor_from(handle, sid.as_ptr(), cloned_path.as_ptr(), anc_tl.as_ptr()), 1);
            assert_eq!(mcui_set_anchor_to(handle, sid.as_ptr(), cloned_path.as_ptr(), anc_tl.as_ptr()), 1);

            let lbl = CString::new("/root/lbl_t").unwrap();
            let txt = CString::new("hello").unwrap();
            let align = CString::new("center").unwrap();
            let font = CString::new("smooth").unwrap();
            let (mut lw, mut lh) = (0.0f32, 0.0f32);
            assert_eq!(mcui_set_text(handle, sid.as_ptr(), lbl.as_ptr(), txt.as_ptr(), 1, &mut lw, &mut lh), 1);
            assert!(lw > 0.0 && lh > 0.0);
            assert_eq!(mcui_set_text_color(handle, sid.as_ptr(), lbl.as_ptr(), 0.9, 0.8, 0.7), 1);
            assert_eq!(mcui_set_text_font_size(handle, sid.as_ptr(), lbl.as_ptr(), 1.25), 1);
            assert_eq!(mcui_set_text_line_padding(handle, sid.as_ptr(), lbl.as_ptr(), 2.0), 1);
            assert_eq!(mcui_set_text_alignment(handle, sid.as_ptr(), lbl.as_ptr(), align.as_ptr()), 1);
            assert_eq!(mcui_set_text_shadow(handle, sid.as_ptr(), lbl.as_ptr(), 1), 1);
            assert_eq!(mcui_set_text_font(handle, sid.as_ptr(), lbl.as_ptr(), font.as_ptr()), 1);

            let btn = CString::new("/root/btn_t").unwrap();
            assert_eq!(mcui_add_touch_event_params(handle, sid.as_ptr(), btn.as_ptr(), 1), 1);
            assert_eq!(mcui_set_touch_enable(handle, sid.as_ptr(), btn.as_ptr(), 0), 1);

            let sld = CString::new("/root/sld_t").unwrap();
            assert_eq!(mcui_set_slider_value(handle, sid.as_ptr(), sld.as_ptr(), 0.75), 1);
            let mut sv = 0.0f32;
            assert_eq!(mcui_get_slider_value(handle, sid.as_ptr(), sld.as_ptr(), &mut sv), 1);
            assert!((sv - 0.75).abs() < 1e-5);

            let tog = CString::new("/root/tog_t").unwrap();
            assert_eq!(mcui_set_toggle_state(handle, sid.as_ptr(), tog.as_ptr(), 1), 1);
            let mut tv = 0i32;
            assert_eq!(mcui_get_toggle_state(handle, sid.as_ptr(), tog.as_ptr(), &mut tv), 1);
            assert_eq!(tv, 1);

            assert_eq!(mcui_update_screen(handle, sid.as_ptr(), 1), 1);
            assert_eq!(
                mcui_remove_child(handle, sid.as_ptr(), root.as_ptr(), cloned_name.as_ptr()),
                1
            );
            assert_eq!(mcui_control_exists(handle, sid.as_ptr(), cloned_path.as_ptr()), 0);

            mcui_engine_free(handle);
        }
    }

    #[test]
    fn test_render_rgba_fast_dirty_modes() {
        unsafe {
            let cfg = CString::new(r#"{"phys_width":640,"phys_height":360,"gui_scale":2.0}"#).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"fast\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"box\":{\"type\":\"image\",\"texture\":\"\",\"color\":[1.0,0.0,0.0,1.0],\"size\":[20,20],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\",\"offset\":[10,10]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));

            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"fast.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            let (mut w, mut h, mut dirty) = (0u32, 0u32, -1i32);
            let (mut rx, mut ry, mut rw, mut rh) = (0u32, 0u32, 0u32, 0u32);
            let mut len = 0usize;

            // 1. First render -> dirty=2 (full frame)
            let p1 = mcui_render_rgba_fast(
                handle, 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh, &mut len,
            );
            assert_eq!(dirty, 2);
            assert_eq!((w, h, rx, ry, rw, rh), (640, 360, 0, 0, 640, 360));
            assert_eq!(len, 640 * 360 * 4);
            assert!(!p1.is_null());

            // 2. Unchanged frame -> dirty=0 (fingerprint hit)
            let p2 = mcui_render_rgba_fast(
                handle, 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh, &mut len,
            );
            assert_eq!(dirty, 0);
            assert_eq!(len, 0);
            assert!(p2.is_null());

            // 3. Small move -> dirty=1 (partial rect patch)
            let sid = CString::new("s0").unwrap();
            let path = CString::new("/box").unwrap();
            assert_eq!(mcui_set_position(handle, sid.as_ptr(), path.as_ptr(), 20.0, 10.0), 1);
            let p3 = mcui_render_rgba_fast(
                handle, 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh, &mut len,
            );
            assert_eq!(dirty, 1);
            assert!(rw > 0 && rw < 640 && rh > 0 && rh < 360);
            assert_eq!(len, (rw as usize) * (rh as usize) * 4);
            assert!(!p3.is_null());

            // 4. force_full=1 -> dirty=2 even when unchanged
            let p4 = mcui_render_rgba_fast(
                handle, 0, 0, 0, 0, 255, 1,
                &mut w, &mut h, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh, &mut len,
            );
            assert_eq!(dirty, 2);
            assert_eq!((rx, ry, rw, rh), (0, 0, 640, 360));
            assert_eq!(len, 640 * 360 * 4);
            assert!(!p4.is_null());

            mcui_engine_free(handle);
        }
    }

    #[test]
    fn test_render_rgba_tiles_ffi_bit_exact() {
        unsafe {
            let cfg = CString::new(r#"{"phys_width":640,"phys_height":360,"gui_scale":2.0}"#).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"tiles\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"bg\":{\"type\":\"image\",\"texture\":\"\",\"color\":[0.1,0.12,0.14,1.0],\"size\":[320,180],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\"}},{\"box\":{\"type\":\"image\",\"texture\":\"\",\"color\":[1.0,0.0,0.0,1.0],\"size\":[20,20],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\",\"offset\":[10,10]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));
            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"tiles.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            let (mut w, mut h) = (0u32, 0u32);
            let (mut mode, mut dirty) = (-1i32, -1i32);
            let (mut rx, mut ry, mut rw, mut rh) = (0u32, 0u32, 0u32, 0u32);
            let mut tile_count = 0u32;
            let mut len = 0usize;

            // 1. Initial render -> mode=2 (full frame)
            let p1 = mcui_render_rgba_tiles(
                handle, 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut mode, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh,
                &mut tile_count, &mut len,
            );
            assert_eq!(mode, 2);
            assert_eq!(tile_count, 0);
            assert_eq!((w, h, rx, ry, rw, rh), (640, 360, 0, 0, 640, 360));
            assert_eq!(len, 640 * 360 * 4);
            let mut canvas = std::slice::from_raw_parts(p1, len).to_vec();

            // 2. Unchanged frame -> mode=0 (0 bytes)
            let p2 = mcui_render_rgba_tiles(
                handle, 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut mode, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh,
                &mut tile_count, &mut len,
            );
            assert_eq!(mode, 0);
            assert_eq!(tile_count, 0);
            assert_eq!(len, 0);
            assert!(p2.is_null());

            // 3. Move small box -> mode=3 (packed 64x64 tiles)
            let sid = CString::new("s0").unwrap();
            let path = CString::new("/box").unwrap();
            assert_eq!(mcui_set_position(handle, sid.as_ptr(), path.as_ptr(), 45.0, 22.0), 1);
            let p3 = mcui_render_rgba_tiles(
                handle, 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut mode, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh,
                &mut tile_count, &mut len,
            );
            assert_eq!(mode, 3);
            assert!(tile_count > 0);
            assert!(len > 4 && len < 640 * 360 * 4);
            assert!(!p3.is_null());

            // Decode tile payload onto canvas and compare bit-exact vs force_full!
            let payload = std::slice::from_raw_parts(p3, len);
            let n_tiles = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
            assert_eq!(n_tiles, tile_count);
            let mut off = 4usize;
            for _ in 0..n_tiles {
                let tx = u16::from_be_bytes([payload[off], payload[off + 1]]) as usize;
                let ty = u16::from_be_bytes([payload[off + 2], payload[off + 3]]) as usize;
                let tw = u16::from_be_bytes([payload[off + 4], payload[off + 5]]) as usize;
                let th = u16::from_be_bytes([payload[off + 6], payload[off + 7]]) as usize;
                off += 8;
                let row_bytes = tw * 4;
                for row in 0..th {
                    let dst = ((ty + row) * (w as usize) + tx) * 4;
                    canvas[dst..dst + row_bytes].copy_from_slice(&payload[off..off + row_bytes]);
                    off += row_bytes;
                }
            }
            assert_eq!(off, payload.len());

            let p_ref = mcui_render_rgba_fast(
                handle, 0, 0, 0, 0, 255, 1,
                &mut w, &mut h, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh, &mut len,
            );
            let ref_rgba = std::slice::from_raw_parts(p_ref, len);
            assert_eq!(canvas.as_slice(), ref_rgba);

            // 4. NULL handle safety -> mode=-1
            let p_null = mcui_render_rgba_tiles(
                std::ptr::null_mut(), 0, 0, 0, 0, 255, 0,
                &mut w, &mut h, &mut mode, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh,
                &mut tile_count, &mut len,
            );
            assert!(p_null.is_null());
            assert_eq!(mode, -1);

            mcui_engine_free(handle);
        }
    }

    #[test]
    fn test_c_abi_export_display_list_and_texture_registry_parity() {
        unsafe {
            let cfg =
                CString::new(r#"{"phys_width":320,"phys_height":180,"gui_scale":2.0}"#).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"mudl_ffi\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"bg\":{\"type\":\"image\",\"texture\":\"\",\"color\":[0.15,0.25,0.35,1.0],\"keep_ratio\":false,\"size\":[160,90],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\"}},{\"bar\":{\"type\":\"image\",\"texture\":\"\",\"color\":[0.9,0.2,0.1,0.75],\"keep_ratio\":false,\"clip_direction\":\"left\",\"clip_ratio\":0.25,\"size\":[80,20],\"offset\":[10,15],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\"}},{\"clipped\":{\"type\":\"panel\",\"size\":[40,30],\"offset\":[100,10],\"clips_children\":true,\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\",\"controls\":[{\"inner\":{\"type\":\"image\",\"texture\":\"\",\"color\":[0.2,0.8,0.4,1.0],\"keep_ratio\":false,\"grayscale\":true,\"size\":[80,60],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\"}}]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));
            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"mudl_ffi.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            // 1. Null safety
            let mut out_len: usize = 0;
            assert_eq!(
                mcui_export_display_list(std::ptr::null_mut(), std::ptr::null_mut(), 0, &mut out_len),
                -1
            );
            assert_eq!(
                mcui_export_display_list(handle, std::ptr::null_mut(), 0, std::ptr::null_mut()),
                -1
            );

            // 2. Size query (out_buf == NULL -> rc == 0, out_len == needed)
            assert_eq!(
                mcui_export_display_list(handle, std::ptr::null_mut(), 0, &mut out_len),
                0
            );
            assert_eq!(out_len, 28 + 3 * 48);

            // 3. Too-small buffer -> rc == -2, out_len == needed
            let mut small = [0u8; 16];
            let mut needed = 0usize;
            assert_eq!(
                mcui_export_display_list(handle, small.as_mut_ptr(), small.len(), &mut needed),
                -2
            );
            assert_eq!(needed, 28 + 3 * 48);

            // 4. Exact export into preallocated buffer -> rc == 0
            let mut buf = vec![0u8; needed + 64];
            let mut actual = 0usize;
            assert_eq!(
                mcui_export_display_list(handle, buf.as_mut_ptr(), buf.len(), &mut actual),
                0
            );
            assert_eq!(actual, needed);
            buf.truncate(actual);

            let (hdr, quads) = mcui_render::decode_mudl_buffer(&buf).expect("decode MUDL");
            assert_eq!(
                (hdr.version, hdr.fb_w, hdr.fb_h, hdr.quad_count, hdr.glyph_atlas_gen, hdr.static_atlas_gen),
                (2, 320, 180, 3, 0, 0)
            );
            assert_eq!(quads.len(), 3);
            assert_eq!(quads[2].flags & mcui_render::QUAD_FLAG_GRAYSCALE, mcui_render::QUAD_FLAG_GRAYSCALE);

            // 5. Texture registry C ABI: tex_id=0 (1x1 white), tex_id=1 (glyph atlas), unknown=9999 -> -1
            let (mut tw, mut th, mut tgen) = (0u32, 0u32, 0u32);
            let mut tlen = 0usize;
            let mut tbuf = [0u8; 16];
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    0,
                    &mut tw,
                    &mut th,
                    &mut tgen,
                    tbuf.as_mut_ptr(),
                    tbuf.len(),
                    &mut tlen
                ),
                0
            );
            assert_eq!((tw, th, tgen, tlen), (1, 1, 1, 4));
            assert_eq!(&tbuf[0..4], &[255, 255, 255, 255]);

            // Buffer too small for tex_id=0 -> -2
            let mut tiny = [0u8; 2];
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    0,
                    &mut tw,
                    &mut th,
                    &mut tgen,
                    tiny.as_mut_ptr(),
                    tiny.len(),
                    &mut tlen
                ),
                -2
            );
            assert_eq!(tlen, 4);

            // tex_id=1 (empty glyph atlas -> 1x1, gen=0)
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    1,
                    &mut tw,
                    &mut th,
                    &mut tgen,
                    tbuf.as_mut_ptr(),
                    tbuf.len(),
                    &mut tlen
                ),
                0
            );
            assert_eq!((tw, th, tgen, tlen), (1, 1, 0, 4));

            // tex_id=2 (empty static atlas -> 1x1, gen=0)
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    2,
                    &mut tw,
                    &mut th,
                    &mut tgen,
                    tbuf.as_mut_ptr(),
                    tbuf.len(),
                    &mut tlen
                ),
                0
            );
            assert_eq!((tw, th, tgen, tlen), (1, 1, 0, 4));

            // Unknown tex_id -> -1
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    9999,
                    &mut tw,
                    &mut th,
                    &mut tgen,
                    tbuf.as_mut_ptr(),
                    tbuf.len(),
                    &mut tlen
                ),
                -1
            );

            // 6. Parity check against mcui_render_rgba_fast!
            let (mut rw_w, mut rw_h, mut dirty) = (0u32, 0u32, -1i32);
            let (mut rx, mut ry, mut rw, mut rh) = (0u32, 0u32, 0u32, 0u32);
            let mut flen = 0usize;
            let fptr = mcui_render_rgba_fast(
                handle, 0, 10, 15, 20, 255, 1,
                &mut rw_w, &mut rw_h, &mut dirty, &mut rx, &mut ry, &mut rw, &mut rh, &mut flen,
            );
            let ref_px = std::slice::from_raw_parts(fptr, flen);
            let mudl_fb = mcui_render::rasterize_mudl_reference(&buf, |_| None, [10, 15, 20, 255])
                .expect("software rasterize MUDL");
            let mut mismatch_gt1 = 0usize;
            for (a, b) in mudl_fb.pixels.iter().zip(ref_px.iter()) {
                if (*a as i32 - *b as i32).abs() > 1 {
                    mismatch_gt1 += 1;
                }
            }
            assert_eq!(mismatch_gt1, 0);

            mcui_engine_free(handle);
        }
    }

    #[test]
    fn test_c_abi_prewarm_textures_and_inplace_resize() {
        unsafe {
            let tmp_root = std::env::temp_dir().join("mcui_ffi_prewarm_resize_pack");
            let _ = std::fs::remove_dir_all(&tmp_root);
            let ui_dir = tmp_root.join("textures").join("ui");
            std::fs::create_dir_all(&ui_dir).unwrap();
            mcui_render::Framebuffer::with_clear_color(16, 16, [200, 100, 50, 255])
                .save_png(ui_dir.join("badge.png"))
                .unwrap();

            let cfg_val = serde_json::json!({
                "extra_packs": [tmp_root.to_string_lossy().into_owned()],
                "phys_width": 640,
                "phys_height": 360,
                "gui_scale": 2.0
            });
            let cfg = CString::new(cfg_val.to_string()).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            // Prewarm via C ABI
            assert_eq!(mcui_prewarm_textures(std::ptr::null_mut(), std::ptr::null()), -1);
            let bad_json = CString::new("not json").unwrap();
            assert_eq!(mcui_prewarm_textures(handle, bad_json.as_ptr()), -1);
            let dirs = CString::new(r#"["textures/ui"]"#).unwrap();
            assert_eq!(mcui_prewarm_textures(handle, dirs.as_ptr()), 1);
            assert_eq!(mcui_prewarm_textures(handle, dirs.as_ptr()), 0);

            // Create screen using the prewarmed 16x16 badge -> packed into StaticAtlas (tex_id == 2)
            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"prw\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"root\":{\"type\":\"panel\",\"size\":[\"100%\",\"100%\"],\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\",\"controls\":[{\"badge\":{\"type\":\"image\",\"texture\":\"textures/ui/badge\",\"size\":[16,16],\"anchor_from\":\"bottom_right\",\"anchor_to\":\"bottom_right\"}}]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));
            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"prw.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            // Export MUDL v2 -> populates StaticAtlas (tex_id = 2, gen = 1)
            let mut out_len = 0usize;
            assert_eq!(
                mcui_export_display_list(handle, std::ptr::null_mut(), 0, &mut out_len),
                0
            );
            let mut buf = vec![0u8; out_len];
            assert_eq!(
                mcui_export_display_list(handle, buf.as_mut_ptr(), buf.len(), &mut out_len),
                0
            );
            let (hdr, quads) = mcui_render::decode_mudl_buffer(&buf).unwrap();
            assert_eq!(hdr.version, 2);
            assert_eq!(hdr.static_atlas_gen, 1);
            assert_eq!(quads.len(), 1);
            assert_eq!(quads[0].tex_id, mcui_render::TEX_ID_STATIC_ATLAS);

            // Verify mcui_get_texture_rgba(tex_id=2) returns StaticAtlas (1024x1024, gen=1)
            let (mut sw, mut sh, mut sgen) = (0u32, 0u32, 0u32);
            let mut slen = 0usize;
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    2,
                    &mut sw,
                    &mut sh,
                    &mut sgen,
                    std::ptr::null_mut(),
                    0,
                    &mut slen
                ),
                0
            );
            assert_eq!((sw, sh, sgen, slen), (1024, 1024, 1, 1024 * 1024 * 4));

            // In-place resize via C ABI mcui_resize
            assert_eq!(mcui_resize(std::ptr::null_mut(), 1280, 720, 2.0), 0);
            assert_eq!(mcui_resize(handle, 0, 720, 2.0), 0);
            assert_eq!(mcui_resize(handle, 1280, 720, 2.0), 1);

            // Layout updated to logical 640x360 and StaticAtlas preserved (gen still 1)!
            let sid = CString::new("s0").unwrap();
            let root_p = CString::new("/root").unwrap();
            let (mut rw, mut rh) = (0.0f32, 0.0f32);
            assert_eq!(mcui_get_size(handle, sid.as_ptr(), root_p.as_ptr(), &mut rw, &mut rh), 1);
            assert_eq!((rw, rh), (640.0, 360.0));

            let mut sgen2 = 0u32;
            assert_eq!(
                mcui_get_texture_rgba(
                    handle,
                    2,
                    &mut sw,
                    &mut sh,
                    &mut sgen2,
                    std::ptr::null_mut(),
                    0,
                    &mut slen
                ),
                0
            );
            assert_eq!(sgen2, 1);

            mcui_engine_free(handle);
            let _ = std::fs::remove_dir_all(&tmp_root);
        }
    }

    #[test]
    fn test_c_abi_cold_texture_audit_gesture_move_hit_test_and_rendered_rects() {
        unsafe {
            let tmp_root = std::env::temp_dir().join("mcui_ffi_wave1a_pack");
            let _ = std::fs::remove_dir_all(&tmp_root);
            let ui_dir = tmp_root.join("textures").join("ui");
            std::fs::create_dir_all(&ui_dir).unwrap();
            mcui_render::Framebuffer::with_clear_color(8, 8, [180, 90, 40, 255])
                .save_png(ui_dir.join("btn.png"))
                .unwrap();

            let cfg_val = serde_json::json!({
                "extra_packs": [tmp_root.to_string_lossy().into_owned()],
                "phys_width": 320,
                "phys_height": 180,
                "gui_scale": 2.0
            });
            let cfg = CString::new(cfg_val.to_string()).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"w1a\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"btn\":{\"type\":\"button\",\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\",\"offset\":[10,10],\"size\":[40,20],\"controls\":[{\"bg\":{\"type\":\"image\",\"texture\":\"textures/ui/btn\",\"size\":[\"100%\",\"100%\"]}}]}},{\"gbtn\":{\"type\":\"button\",\"is_handle_button_move_event\":true,\"anchor_from\":\"top_left\",\"anchor_to\":\"top_left\",\"offset\":[60,10],\"size\":[40,20]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));
            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"w1a.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            let sid = CString::new("s0").unwrap();
            let btn = CString::new("/btn").unwrap();
            let gbtn = CString::new("/gbtn").unwrap();
            // Strict Windows 3.11 (`0x14b597c20`): button without `is_handle_button_move_event: true`
            // has NO GestureComponent -> returns 0; button WITH GestureComponent returns 1!
            assert_eq!(
                mcui_set_handle_button_move_event(handle, sid.as_ptr(), btn.as_ptr(), 1),
                0
            );
            assert_eq!(
                mcui_set_handle_button_move_event(handle, sid.as_ptr(), gbtn.as_ptr(), 1),
                1
            );
            assert_eq!(mcui_set_cold_texture_audit(handle, 1), 1);
            assert_eq!(mcui_reset_warm_textures(handle), 1);
            assert_eq!(mcui_set_cold_texture_audit(std::ptr::null_mut(), 1), 0);
            assert_eq!(mcui_reset_warm_textures(std::ptr::null_mut()), 0);

            // Frame 0 export skips cold sprite
            let mut out_len = 0usize;
            assert_eq!(
                mcui_export_display_list(handle, std::ptr::null_mut(), 0, &mut out_len),
                0
            );
            assert_eq!(out_len, 28);

            let call_json = |req: &str| -> serde_json::Value {
                let c = CString::new(req).unwrap();
                let ptr = mcui_engine_call(handle, c.as_ptr());
                let s = CStr::from_ptr(ptr).to_str().unwrap().to_string();
                mcui_free_string(ptr);
                serde_json::from_str(&s).unwrap()
            };

            let misses = call_json(r#"{"op":"take_cold_misses"}"#);
            assert_eq!(misses["data"], serde_json::json!(["textures/ui/btn"]));
            let warm = call_json(r#"{"op":"get_warm_textures"}"#);
            assert_eq!(warm["data"], serde_json::json!(["textures/ui/btn"]));

            let hit = call_json(r#"{"op":"hit_test","x":25.0,"y":20.0}"#);
            assert_eq!(hit["data"]["path"], serde_json::json!("/btn"));
            assert_eq!(hit["data"]["kind"], serde_json::json!("button"));

            let rects = call_json(r#"{"op":"get_rendered_rects"}"#);
            assert_eq!(rects["data"].as_array().unwrap().len(), 1);
            assert_eq!(rects["data"][0]["path"], serde_json::json!("/btn/bg"));

            mcui_engine_free(handle);
            let _ = std::fs::remove_dir_all(&tmp_root);
        }
    }

    #[test]
    fn test_c_abi_set_select_control() {
        unsafe {
            let cfg = CString::new(r#"{"phys_width":320,"phys_height":180,"gui_scale":2.0}"#).unwrap();
            let handle = mcui_engine_new(cfg.as_ptr());
            assert!(!handle.is_null());

            let reg = CString::new(
                r#"{"op":"register_ui_animations","json_str":"{\"namespace\":\"sel\",\"scr\":{\"type\":\"screen\",\"controls\":[{\"ed_ok\":{\"type\":\"edit_box\",\"focus_enabled\":true,\"size\":[80,20]}},{\"ed_no\":{\"type\":\"edit_box\",\"focus_enabled\":false,\"size\":[80,20]}}]}}","overwrite":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, reg.as_ptr()));
            let create = CString::new(
                r#"{"op":"create_screen","screen_id":"s0","screen_def":"sel.scr","is_hud":false,"push":true}"#,
            )
            .unwrap();
            mcui_free_string(mcui_engine_call(handle, create.as_ptr()));

            let sid = CString::new("s0").unwrap();
            let ed_ok = CString::new("/ed_ok").unwrap();
            let ed_no = CString::new("/ed_no").unwrap();

            assert_eq!(mcui_set_select_control(std::ptr::null_mut(), sid.as_ptr(), ed_ok.as_ptr(), 1), 0);
            assert_eq!(mcui_set_select_control(handle, sid.as_ptr(), ed_no.as_ptr(), 1), 0);
            assert_eq!(mcui_set_select_control(handle, sid.as_ptr(), ed_ok.as_ptr(), 1), 1);
            assert_eq!(mcui_set_select_control(handle, sid.as_ptr(), ed_ok.as_ptr(), 0), 1);

            // Draining via tick returns the queued edit_finished event!
            let tick_req = CString::new(r#"{"op":"tick","dt":0.016}"#).unwrap();
            let p = mcui_engine_call(handle, tick_req.as_ptr());
            let resp: serde_json::Value = serde_json::from_str(CStr::from_ptr(p).to_str().unwrap()).unwrap();
            mcui_free_string(p);
            assert_eq!(resp["data"]["events"][0]["kind"], serde_json::json!("edit_finished"));
            assert_eq!(resp["data"]["events"][0]["control_path"], serde_json::json!("/ed_ok"));

            mcui_engine_free(handle);
        }
    }
}
