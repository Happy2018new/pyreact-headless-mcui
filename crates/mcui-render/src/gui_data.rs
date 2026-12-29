//! Exact Minecraft Bedrock NetEase 3.11 `GuiData` scaling & pixel snapping.
//!
//! Verified against `libminecraftpe.so`:
//! - `GuiData::setScreenSizeData` (`0x6e90770`, `0x6e905d8`, `0x6e8ff3c`, `0x6e8fc68`)
//! - Scale table `aFf_1` (`0x31753f4` mobile min `0.65f`, `0x31753f8` `[1.0..=8.0]`)
//! - `GuiData::roundToNearestPixel` (`0x6e8acf4` — ARM64 `FRINTZ`, truncation toward zero)
//! - `GuiData::ceilToNearestPixel` (`0x6e8ad18` — exact `ceilf`)
//! - `UIRenderContext::enableScissorTest` (`0x8b00f28`)

use serde::{Deserialize, Serialize};

/// Mobile minimum GUI scale stored at `0x31753f4` (`0x3f266666`).
pub const GUI_SCALE_MOBILE_MIN: f32 = 0.65_f32;

/// 8-entry desktop/standard GUI scale table stored at `0x31753f8`.
pub const GUI_SCALE_TABLE: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];

/// Exact integer floor helper matching `sub_EAE3CF4` -> `0x13a17928` (used by `clip_pixelperfect`).
#[inline]
pub fn floor_to_i32(v: f32) -> i32 {
    let t = v.trunc();
    let mut i = v as i32;
    if t > v {
        i -= 1;
    }
    i
}

/// Exact `GuiData::roundToNearestPixel` (`0x6e8acf4`, ARM64 `FRINTZ` — truncates toward zero!).
#[inline]
pub fn round_to_nearest_pixel_raw(gui_scale: f32, inv_gui_scale: f32, x: f32) -> f32 {
    inv_gui_scale * (gui_scale * x).trunc()
}

/// Exact `GuiData::ceilToNearestPixel` (`0x6e8ad18` -> `0x13a17940`).
#[inline]
pub fn ceil_to_nearest_pixel_raw(gui_scale: f32, inv_gui_scale: f32, s: f32) -> f32 {
    inv_gui_scale * (gui_scale * s).ceil()
}

/// Screen resolution, GUI scale, inverse scale, and exact pixel snapping primitives.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GuiData {
    /// Physical framebuffer width in pixels (`mTotalScreenSize.x`).
    pub phys_w: u32,
    /// Physical framebuffer height in pixels (`mTotalScreenSize.y`).
    pub phys_h: u32,
    /// Active GUI scale factor (`mGuiScale`).
    pub gui_scale: f32,
    /// Reciprocal `1.0f32 / gui_scale` (`mInvGuiScale`, `0x6e8ad10`).
    pub inv_gui_scale: f32,
    /// Exact float logical width `phys_w as f32 * inv_gui_scale`.
    pub logical_w: f32,
    /// Exact float logical height `phys_h as f32 * inv_gui_scale`.
    pub logical_h: f32,
    /// Bedrock `mGuiSize.x`: `(phys_w as f32 * inv_gui_scale).round().trunc()` (`0x6e907cc`).
    pub gui_size_w: f32,
    /// Bedrock `mGuiSize.y`: `(phys_h as f32 * inv_gui_scale).round().trunc()` (`0x6e907d0`).
    pub gui_size_h: f32,
}

impl GuiData {
    /// Construct `GuiData` with explicit physical dimensions and `gui_scale`.
    ///
    /// Non-finite or non-positive `gui_scale` falls back safely to `1.0`.
    pub fn new(phys_w: u32, phys_h: u32, gui_scale: f32) -> Self {
        let scale = if gui_scale.is_finite() && gui_scale > 0.0 {
            gui_scale
        } else {
            1.0_f32
        };
        let inv_gui_scale = 1.0_f32 / scale;
        let logical_w = (phys_w as f32) * inv_gui_scale;
        let logical_h = (phys_h as f32) * inv_gui_scale;
        // ARM64 FRINTA (round half away from zero) followed by FRINTZ (trunc) (`0x6e907cc..0x6e907d0`)
        let gui_size_w = logical_w.round().trunc();
        let gui_size_h = logical_h.round().trunc();
        Self {
            phys_w,
            phys_h,
            gui_scale: scale,
            inv_gui_scale,
            logical_w,
            logical_h,
            gui_size_w,
            gui_size_h,
        }
    }

    /// Construct desktop/Windows `GuiData` implementing `GuiData::setScreenSizeData` (`0x6e90770`).
    ///
    /// Uses Desktop platform profile (Case `0`):
    /// - `ws = phys_w * (1.0 / 376.0)` (`0.0026595744f`)
    /// - `hs = phys_h * (1.0 / 250.0)` (`0.004f`)
    /// - `s = min(ws, hs)` mapped into `GUI_SCALE_TABLE` (`0..=7`)
    /// - `scale_modifier` clamped to `[ceil(trunc(max_scale) * 0.5) - base_scale, max_scale - base_scale]`
    pub fn auto_desktop(phys_w: u32, phys_h: u32, scale_modifier: i32) -> Self {
        // Exact desktop inverse denominators from `0x6e8ff3c` / `0x6e8fc68`
        const INV_DESKTOP_W: f32 = 1.0_f32 / 376.0_f32; // 0.0026595744f
        const INV_DESKTOP_H: f32 = 1.0_f32 / 250.0_f32; // 0.004f

        let ws = (phys_w as f32) * INV_DESKTOP_W;
        let hs = (phys_h as f32) * INV_DESKTOP_H;
        let s = ws.min(hs);

        // Map continuous scale `s` to table index 0..=7: <= 1 -> 0, 2 -> 1, ..., 7 -> 6, >= 8 -> 7
        let max_idx: i32 = ((s.trunc() as i32) - 1).clamp(0, 7);
        let min_default_idx: i32 = ((max_idx as f32) * 0.5_f32).ceil() as i32;
        let default_idx: i32 = max_idx.clamp(min_default_idx, max_idx);

        let max_scale = GUI_SCALE_TABLE[max_idx as usize];
        let base_scale = GUI_SCALE_TABLE[default_idx as usize];
        let min_allowed_scale = (max_scale.trunc() * 0.5_f32).ceil();

        let min_mod = (min_allowed_scale as i32) - (base_scale as i32);
        let max_mod = (max_scale as i32) - (base_scale as i32);
        let clamped_mod = scale_modifier.clamp(min_mod, max_mod);

        let final_idx = (default_idx + clamped_mod).clamp(0, 7) as usize;
        Self::new(phys_w, phys_h, GUI_SCALE_TABLE[final_idx])
    }

    /// Construct mobile `GuiData` with optional `0.65f` mobile minimum scale (`0x31753f4`).
    pub fn auto_mobile(phys_w: u32, phys_h: u32, dpi: f32, scale_modifier: i32) -> Self {
        if dpi < 1.0 || !dpi.is_finite() {
            return Self::new(phys_w, phys_h, GUI_SCALE_MOBILE_MIN);
        }
        let wf = phys_w as f32;
        let hf = phys_h as f32;
        let diag_inches = (wf * wf + hf * hf).sqrt() / dpi;
        let denom = if diag_inches < 7.5_f32 { 81.0_f32 } else { 66.0_f32 };
        let s = (dpi / denom).round() as i32;
        if s <= 0 {
            return Self::new(phys_w, phys_h, GUI_SCALE_MOBILE_MIN);
        }
        let base_idx = (s - 1).clamp(0, 7);
        let final_idx = (base_idx + scale_modifier).clamp(0, 7) as usize;
        Self::new(phys_w, phys_h, GUI_SCALE_TABLE[final_idx])
    }

    /// Exact `GuiData::roundToNearestPixel` (`0x6e8acf4`): `inv_gui_scale * (gui_scale * x).trunc()`.
    ///
    /// Note: Truncates toward zero (ARM64 `FRINTZ`), NOT half-up rounding!
    #[inline]
    pub fn round_to_nearest_pixel(&self, x: f32) -> f32 {
        round_to_nearest_pixel_raw(self.gui_scale, self.inv_gui_scale, x)
    }

    /// Exact `GuiData::ceilToNearestPixel` (`0x6e8ad18`): `inv_gui_scale * (gui_scale * s).ceil()`.
    #[inline]
    pub fn ceil_to_nearest_pixel(&self, s: f32) -> f32 {
        ceil_to_nearest_pixel_raw(self.gui_scale, self.inv_gui_scale, s)
    }

    /// Snap a logical `Vec2` in place using `round_to_nearest_pixel` (`sub_8B007BC`).
    #[inline]
    pub fn round_vec2(&self, v: [f32; 2]) -> [f32; 2] {
        [
            self.round_to_nearest_pixel(v[0]),
            self.round_to_nearest_pixel(v[1]),
        ]
    }

    /// Snap a logical `Vec2` in place using `ceil_to_nearest_pixel` (`sub_8B00654`).
    #[inline]
    pub fn ceil_vec2(&self, v: [f32; 2]) -> [f32; 2] {
        [
            self.ceil_to_nearest_pixel(v[0]),
            self.ceil_to_nearest_pixel(v[1]),
        ]
    }

    /// Convert logical X coordinate to physical pixel X: `x * gui_scale`.
    #[inline]
    pub fn to_phys_x(&self, x: f32) -> f32 {
        x * self.gui_scale
    }

    /// Convert logical Y coordinate to physical pixel Y: `y * gui_scale`.
    #[inline]
    pub fn to_phys_y(&self, y: f32) -> f32 {
        y * self.gui_scale
    }

    /// Convert logical `[x, y]` to physical pixel coordinates.
    #[inline]
    pub fn to_phys_vec2(&self, v: [f32; 2]) -> [f32; 2] {
        [self.to_phys_x(v[0]), self.to_phys_y(v[1])]
    }

    /// Normalize a logical scissor rect `[x, y, w, h]` into `[0.0, 1.0]` UV-like screen bounds,
    /// matching `UIRenderContext::enableScissorTest` (`sub_8B00F28`).
    ///
    /// Returns `(origin: [nx0, ny0], size: [nw, nh])`.
    #[inline]
    pub fn normalize_scissor(&self, rect_xywh: [f32; 4]) -> ([f32; 2], [f32; 2]) {
        let gw = self.gui_size_w.max(1.0_f32);
        let gh = self.gui_size_h.max(1.0_f32);
        let nx0 = (rect_xywh[0] / gw).clamp(0.0_f32, 1.0_f32);
        let ny0 = (rect_xywh[1] / gh).clamp(0.0_f32, 1.0_f32);
        let nx1 = ((rect_xywh[0] + rect_xywh[2]) / gw).clamp(0.0_f32, 1.0_f32);
        let ny1 = ((rect_xywh[1] + rect_xywh[3]) / gh).clamp(0.0_f32, 1.0_f32);
        ([nx0, ny0], [(nx1 - nx0).max(0.0), (ny1 - ny0).max(0.0)])
    }

    /// Convert a logical scissor rect `[x, y, w, h]` into inclusive-start, exclusive-end
    /// physical pixel bounds `[x0, y0, x1, y1]` clamped to `[0..phys_w, 0..phys_h]`.
    ///
    /// Returns `None` if the scissor is degenerate (`w < 1.0` or `h < 1.0` per `0x74a6d18`,
    /// or zero physical pixels after clamping).
    pub fn scissor_to_phys_bounds(&self, rect_xywh: [f32; 4]) -> Option<[i32; 4]> {
        if rect_xywh[2] < 1.0_f32 || rect_xywh[3] < 1.0_f32 {
            return None;
        }
        let px0_f = (rect_xywh[0] * self.gui_scale).clamp(0.0, self.phys_w as f32);
        let py0_f = (rect_xywh[1] * self.gui_scale).clamp(0.0, self.phys_h as f32);
        let px1_f = ((rect_xywh[0] + rect_xywh[2]) * self.gui_scale).clamp(0.0, self.phys_w as f32);
        let py1_f = ((rect_xywh[1] + rect_xywh[3]) * self.gui_scale).clamp(0.0, self.phys_h as f32);

        // Pixel-center coverage consistency: px + 0.5 in [px0_f, px1_f)
        let x0 = ((px0_f - 0.5_f32).ceil() as i32).clamp(0, self.phys_w as i32);
        let y0 = ((py0_f - 0.5_f32).ceil() as i32).clamp(0, self.phys_h as i32);
        let x1 = ((px1_f - 0.5_f32).ceil() as i32).clamp(0, self.phys_w as i32);
        let y1 = ((py1_f - 0.5_f32).ceil() as i32).clamp(0, self.phys_h as i32);

        if x1 <= x0 || y1 <= y0 {
            None
        } else {
            Some([x0, y0, x1, y1])
        }
    }
}
