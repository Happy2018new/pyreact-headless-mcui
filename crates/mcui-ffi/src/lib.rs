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
}
