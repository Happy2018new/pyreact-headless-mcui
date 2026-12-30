//! Deterministic CPU rasterizer implementing Bedrock NetEase 3.11 `SpriteComponent::render`
//! (`0x6f487b4`), `drawImage` (`0x8afd204`), `drawNineslice` (`0x8afd548`), NetEase
//! `is_new_nine_slice` (`0x100cf014`), `flushImages` (`0x8afdaec`), glyph quad rasterization,
//! PNG I/O, and exact `explain_pixel(x, y)` hit attribution.

use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::display_list::{
    ClipDirection, DisplayList, GlyphQuadCmd, NineSliceMode, PlaceholderDrawCmd, RenderBatch,
    SpriteDrawCmd, TiledMode,
};
use crate::error::RenderError;
use crate::gui_data::{floor_to_i32, GuiData};
use crate::texture::{apply_sprite_material_tint, TextureId, TextureImage, TextureStore};

/// CPU RGBA8 framebuffer with PNG load/save and Porter-Duff straight-alpha blending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framebuffer {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// Row-major RGBA8 bytes (`width * height * 4`).
    pub pixels: Vec<u8>,
}

impl Framebuffer {
    /// Allocate a framebuffer cleared to opaque black `[0, 0, 0, 255]`.
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_clear_color(width, height, [0, 0, 0, 255])
    }

    /// Allocate a framebuffer cleared to transparent black `[0, 0, 0, 0]`.
    pub fn new_transparent(width: u32, height: u32) -> Self {
        Self::with_clear_color(width, height, [0, 0, 0, 0])
    }

    /// Allocate a framebuffer cleared to `rgba`.
    pub fn with_clear_color(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let count = (width as usize).saturating_mul(height as usize);
        let mut pixels = Vec::with_capacity(count * 4);
        for _ in 0..count {
            pixels.extend_from_slice(&rgba);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Wrap an existing RGBA8 byte buffer after validating its length.
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, RenderError> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if pixels.len() != expected {
            return Err(RenderError::InvalidBufferLen {
                width,
                height,
                expected,
                actual: pixels.len(),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Clear every pixel to `rgba`.
    pub fn clear(&mut self, rgba: [u8; 4]) {
        fill_rgba_slice(&mut self.pixels, rgba);
    }

    /// Clear only the physical rectangle `[rx..rx+rw, ry..ry+rh]` (clamped to bounds) to `rgba`.
    pub fn clear_region(&mut self, rx: u32, ry: u32, rw: u32, rh: u32, rgba: [u8; 4]) {
        let x0 = rx.min(self.width) as usize;
        let y0 = ry.min(self.height) as usize;
        let x1 = rx.saturating_add(rw).min(self.width) as usize;
        let y1 = ry.saturating_add(rh).min(self.height) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = (self.width as usize) * 4;
        let row_x0 = x0 * 4;
        let row_x1 = x1 * 4;
        for y in y0..y1 {
            let row_off = y * stride;
            fill_rgba_slice(&mut self.pixels[row_off + row_x0..row_off + row_x1], rgba);
        }
    }

    /// Read pixel `(x, y)` or `[0, 0, 0, 0]` if out of bounds.
    #[inline]
    pub fn get_pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        [
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        ]
    }

    /// Overwrite pixel `(x, y)` directly if in bounds.
    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        self.pixels[idx..idx + 4].copy_from_slice(&rgba);
    }

    /// Composite straight-alpha `src` (`[0.0, 1.0]` RGBA) over pixel `(x, y)` using
    /// OpenGL/D3D11 UI blend (`SRC_ALPHA, ONE_MINUS_SRC_ALPHA` for RGB;
    /// `ONE, ONE_MINUS_SRC_ALPHA` for A):
    /// - `out_rgb = src_rgb * src_a + dst_rgb * (1.0 - src_a)`
    /// - `out_a = src_a + dst_a * (1.0 - src_a)`
    #[inline]
    pub fn blend_pixel(&mut self, x: u32, y: u32, src: [f32; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let src_a = src[3].clamp(0.0_f32, 1.0_f32);
        if src_a <= 0.0_f32 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if src_a >= 1.0_f32 {
            self.pixels[idx] = f32_to_u8(src[0]);
            self.pixels[idx + 1] = f32_to_u8(src[1]);
            self.pixels[idx + 2] = f32_to_u8(src[2]);
            self.pixels[idx + 3] = 255;
            return;
        }
        const INV_255: f32 = 1.0_f32 / 255.0_f32;
        let inv_a = 1.0_f32 - src_a;
        let dst_r = (self.pixels[idx] as f32) * INV_255;
        let dst_g = (self.pixels[idx + 1] as f32) * INV_255;
        let dst_b = (self.pixels[idx + 2] as f32) * INV_255;
        let dst_a = (self.pixels[idx + 3] as f32) * INV_255;

        let out_r = src[0] * src_a + dst_r * inv_a;
        let out_g = src[1] * src_a + dst_g * inv_a;
        let out_b = src[2] * src_a + dst_b * inv_a;
        let out_a = src_a + dst_a * inv_a;

        self.pixels[idx] = f32_to_u8(out_r);
        self.pixels[idx + 1] = f32_to_u8(out_g);
        self.pixels[idx + 2] = f32_to_u8(out_b);
        self.pixels[idx + 3] = f32_to_u8(out_a);
    }

    /// Save this framebuffer to a PNG file on disk.
    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<(), RenderError> {
        let img = RgbaImage::from_raw(self.width, self.height, self.pixels.clone()).ok_or(
            RenderError::InvalidBufferLen {
                width: self.width,
                height: self.height,
                expected: (self.width as usize) * (self.height as usize) * 4,
                actual: self.pixels.len(),
            },
        )?;
        img.save_with_format(path, ImageFormat::Png)?;
        Ok(())
    }

    /// Encode this framebuffer as in-memory PNG bytes.
    pub fn encode_png(&self) -> Result<Vec<u8>, RenderError> {
        let img = RgbaImage::from_raw(self.width, self.height, self.pixels.clone()).ok_or(
            RenderError::InvalidBufferLen {
                width: self.width,
                height: self.height,
                expected: (self.width as usize) * (self.height as usize) * 4,
                actual: self.pixels.len(),
            },
        )?;
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png)?;
        Ok(buf.into_inner())
    }

    /// Load a PNG (or other supported image) from disk into a `Framebuffer`.
    pub fn load_png(path: impl AsRef<Path>) -> Result<Self, RenderError> {
        let img = image::open(path)?.to_rgba8();
        let (width, height) = img.dimensions();
        Ok(Self {
            width,
            height,
            pixels: img.into_raw(),
        })
    }

    /// Decode PNG bytes from memory into a `Framebuffer`.
    pub fn decode_png(bytes: &[u8]) -> Result<Self, RenderError> {
        let img = image::load_from_memory(bytes)?.to_rgba8();
        let (width, height) = img.dimensions();
        Ok(Self {
            width,
            height,
            pixels: img.into_raw(),
        })
    }
}

#[inline]
pub(crate) fn f32_to_u8(v: f32) -> u8 {
    (v.clamp(0.0_f32, 1.0_f32) * 255.0_f32 + 0.5_f32) as u8
}

#[inline]
fn fill_rgba_slice(dst: &mut [u8], rgba: [u8; 4]) {
    let rgba4 = [
        rgba[0], rgba[1], rgba[2], rgba[3], rgba[0], rgba[1], rgba[2], rgba[3], rgba[0], rgba[1],
        rgba[2], rgba[3], rgba[0], rgba[1], rgba[2], rgba[3],
    ];
    let mut chunks = dst.chunks_exact_mut(16);
    for c in &mut chunks {
        c.copy_from_slice(&rgba4);
    }
    for px in chunks.into_remainder().chunks_exact_mut(4) {
        px.copy_from_slice(&rgba);
    }
}

/// Classification of a draw command reported by [`explain_pixel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PixelHitKind {
    Sprite,
    Glyph,
    Placeholder,
}

/// One draw command whose transformed geometry and scissor cover a queried physical pixel `(x, y)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PixelHit {
    /// Command category.
    pub kind: PixelHitKind,
    /// Batch index inside `DisplayList::batches`.
    pub batch_index: usize,
    /// Control ID.
    pub control_id: u64,
    /// Control UI path.
    pub control_path: String,
    /// Control layer.
    pub layer: i32,
    /// Command logical rect `[x, y, w, h]`.
    pub rect_logical: [f32; 4],
    /// Command physical rect `[x, y, w, h]`.
    pub rect_phys: [f32; 4],
    /// Texture ID (for `Sprite`).
    pub texture_id: Option<TextureId>,
    /// Resolved texture path (for `Sprite`, if available in `TextureStore`).
    pub texture_path: Option<String>,
    /// Custom renderer name (for `Placeholder`).
    pub renderer: Option<String>,
    /// Effective RGBA tint color after batch tint/alpha.
    pub color: [f32; 4],
    /// Exact sampled & tinted RGBA at pixel `(x, y)` (when applicable).
    pub sampled_rgba: Option<[f32; 4]>,
    /// Nine-slice mode (for `Sprite`; `NineSliceMode::None` for others).
    pub nineslice: NineSliceMode,
    /// Bilinear filter state.
    pub bilinear: bool,
    /// Grayscale shader state.
    pub grayscale: bool,
    /// Italic shear in logical units (for `Glyph`).
    pub italic_shear_px: f32,
    /// Rotation angle in degrees (for `Sprite`).
    pub rotate_angle_deg: f32,
    /// Active logical scissor rect if any.
    pub scissor_logical: Option<[f32; 4]>,
}

/// Exact Bedrock `SpriteComponent::_updateRotateMatrix` (`0x6f48224`) screen-space CCW 3×3 matrix.
///
/// Column-major layout `[m00, m10, 0, m01, m11, 0, tx, ty, 1]`, matching `UIRenderContext::flushImages`:
/// `rx = m[0] * vx + m[3] * vy + m[6]`, `ry = m[1] * vx + m[4] * vy + m[7]`.
pub fn compute_rotate_matrix(
    rotate_angle_deg: f32,
    rotate_pivot: [f32; 2],
    ctrl_pos: [f32; 2],
    ctrl_size: [f32; 2],
) -> Option<[f32; 9]> {
    if !rotate_angle_deg.is_finite() || rotate_angle_deg == 0.0_f32 {
        return None;
    }
    const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0_f32; // 0.017453292f
    let theta = rotate_angle_deg * DEG_TO_RAD;
    let c = theta.cos();
    let s = theta.sin();
    let px = ctrl_pos[0] + rotate_pivot[0] * ctrl_size[0];
    let py = ctrl_pos[1] + rotate_pivot[1] * ctrl_size[1];
    let tx = px - (px * c + py * s);
    let ty = py - (py * c - px * s);
    Some([c, -s, 0.0, s, c, 0.0, tx, ty, 1.0])
}

#[inline]
fn transform_point_rot(m: &[f32; 9], vx: f32, vy: f32) -> [f32; 2] {
    [m[0] * vx + m[3] * vy + m[6], m[1] * vx + m[4] * vy + m[7]]
}

/// Exact Bedrock `clip_direction` / `clip_ratio` / `clip_pixelperfect` (`sub_6F4B474`).
pub fn apply_clip(
    dir: ClipDirection,
    clip_ratio: f32,
    clip_pixelperfect: bool,
    pos: &mut [f32; 2],
    size: &mut [f32; 2],
    uv: &mut [f32; 2],
    uv_size: &mut [f32; 2],
) {
    let ratio = clip_ratio.clamp(0.0_f32, 1.0_f32);
    if dir == ClipDirection::None || ratio == 0.0_f32 {
        return;
    }

    let (rx, ry) = if clip_pixelperfect {
        match dir {
            ClipDirection::Left | ClipDirection::Right => {
                let rx = if uv_size[0] > 0.0 {
                    (floor_to_i32(ratio * uv_size[0]) as f32) / uv_size[0]
                } else {
                    ratio
                };
                (rx, 0.0_f32)
            }
            ClipDirection::Up | ClipDirection::Down => {
                let ry = if uv_size[1] > 0.0 {
                    (floor_to_i32(ratio * uv_size[1]) as f32) / uv_size[1]
                } else {
                    ratio
                };
                (0.0_f32, ry)
            }
            ClipDirection::Center => {
                let rx = if uv_size[0] > 0.0 {
                    (floor_to_i32(ratio * uv_size[0]) as f32) / uv_size[0]
                } else {
                    ratio
                };
                let ry = if uv_size[1] > 0.0 {
                    (floor_to_i32(ratio * uv_size[1]) as f32) / uv_size[1]
                } else {
                    ratio
                };
                (rx, ry)
            }
            ClipDirection::None => (0.0_f32, 0.0_f32),
        }
    } else {
        match dir {
            ClipDirection::Left | ClipDirection::Right => (ratio, 0.0_f32),
            ClipDirection::Up | ClipDirection::Down => (0.0_f32, ratio),
            ClipDirection::Center => (ratio, ratio),
            ClipDirection::None => (0.0_f32, 0.0_f32),
        }
    };

    match dir {
        ClipDirection::Left | ClipDirection::Up => {
            size[0] -= size[0] * rx;
            size[1] -= size[1] * ry;
            uv_size[0] -= uv_size[0] * rx;
            uv_size[1] -= uv_size[1] * ry;
        }
        ClipDirection::Right | ClipDirection::Down => {
            pos[0] += size[0] * rx;
            pos[1] += size[1] * ry;
            uv[0] += uv_size[0] * rx;
            uv[1] += uv_size[1] * ry;
            size[0] -= size[0] * rx;
            size[1] -= size[1] * ry;
            uv_size[0] -= uv_size[0] * rx;
            uv_size[1] -= uv_size[1] * ry;
        }
        ClipDirection::Center => {
            pos[0] += (rx * 0.5_f32) * size[0];
            pos[1] += (ry * 0.5_f32) * size[1];
            uv[0] += (rx * 0.5_f32) * uv_size[0];
            uv[1] += (ry * 0.5_f32) * uv_size[1];
            size[0] -= size[0] * rx;
            size[1] -= size[1] * ry;
            uv_size[0] -= uv_size[0] * rx;
            uv_size[1] -= uv_size[1] * ry;
        }
        ClipDirection::None => {}
    }
}

/// Exact Bedrock `fill` aspect-fill UV center cropping (`sub_6F4ACC0`).
pub fn apply_fill(size: [f32; 2], uv: &mut [f32; 2], uv_size: &mut [f32; 2]) {
    if uv_size[0] <= 0.0 || uv_size[1] <= 0.0 || size[0] <= 0.0 || size[1] <= 0.0 {
        return;
    }
    if (uv_size[0] / uv_size[1]) <= (size[0] / size[1]) {
        let new_h = (uv_size[0] * size[1]) / size[0];
        uv[1] += (uv_size[1] - new_h) * 0.5_f32;
        uv_size[1] = new_h;
    } else {
        let new_w = (uv_size[1] * size[0]) / size[1];
        uv[0] += (uv_size[0] - new_w) * 0.5_f32;
        uv_size[0] = new_w;
    }
}

/// Exact Bedrock `keep_ratio` aspect-fit letterboxing (`sub_6F4AE00`).
pub fn apply_keep_ratio(pos: &mut [f32; 2], size: &mut [f32; 2], uv_size: [f32; 2]) {
    if uv_size[0] <= 0.0 || uv_size[1] <= 0.0 || size[0] <= 0.0 || size[1] <= 0.0 {
        return;
    }
    let sx = size[0] / uv_size[0];
    let sy = size[1] / uv_size[1];
    if (sx - sy).abs() > f32::EPSILON {
        let s = sx.min(sy);
        let new_w = uv_size[0] * s;
        let new_h = uv_size[1] * s;
        pos[0] += (size[0] - new_w) * 0.5_f32;
        pos[1] += (size[1] - new_h) * 0.5_f32;
        size[0] = new_w;
        size[1] = new_h;
    }
}

/// Internal quad submitted to `flushImages`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SubmittedQuad {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) u0: f32,
    pub(crate) v0: f32,
    pub(crate) u1: f32,
    pub(crate) v1: f32,
    pub(crate) rot: Option<[f32; 9]>,
}

/// `UIRenderContext::drawImage` (`0x8afd204`): snaps `pos` via `truncf` and `size` via `ceilf`.
#[inline]
fn push_draw_image(
    out: &mut Vec<SubmittedQuad>,
    gui_data: &GuiData,
    pos: [f32; 2],
    size: [f32; 2],
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    rot: Option<[f32; 9]>,
) {
    let x = gui_data.round_to_nearest_pixel(pos[0]);
    let y = gui_data.round_to_nearest_pixel(pos[1]);
    let w = gui_data.ceil_to_nearest_pixel(size[0]);
    let h = gui_data.ceil_to_nearest_pixel(size[1]);
    if w > 0.0 && h > 0.0 {
        out.push(SubmittedQuad {
            x,
            y,
            w,
            h,
            u0,
            v0,
            u1,
            v1,
            rot,
        });
    }
}

/// Raw float quad submission used by `UIRenderContext::drawNineslice` (`0x8afd548`).
#[inline]
fn push_raw_quad(
    out: &mut Vec<SubmittedQuad>,
    pos: [f32; 2],
    size: [f32; 2],
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    rot: Option<[f32; 9]>,
) {
    if size[0] > 0.0 && size[1] > 0.0 {
        out.push(SubmittedQuad {
            x: pos[0],
            y: pos[1],
            w: size[0],
            h: size[1],
            u0,
            v0,
            u1,
            v1,
            rot,
        });
    }
}

/// Clip a single sub-quad against a logical `[cx0, cy0, cx1, cy1]` clip box,
/// linearly interpolating its normalized UVs when straddling the boundary.
fn clip_quad_to_rect(
    pos: [f32; 2],
    size: [f32; 2],
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    clip: [f32; 4],
) -> Option<([f32; 2], [f32; 2], f32, f32, f32, f32)> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let qx0 = pos[0];
    let qy0 = pos[1];
    let qx1 = pos[0] + size[0];
    let qy1 = pos[1] + size[1];

    let nx0 = qx0.max(clip[0]);
    let ny0 = qy0.max(clip[1]);
    let nx1 = qx1.min(clip[2]);
    let ny1 = qy1.min(clip[3]);
    if nx1 <= nx0 || ny1 <= ny0 {
        return None;
    }

    let inv_w = 1.0_f32 / size[0];
    let inv_h = 1.0_f32 / size[1];
    let tx0 = (nx0 - qx0) * inv_w;
    let tx1 = (nx1 - qx0) * inv_w;
    let ty0 = (ny0 - qy0) * inv_h;
    let ty1 = (ny1 - qy0) * inv_h;

    let nu0 = u0 + (u1 - u0) * tx0;
    let nu1 = u0 + (u1 - u0) * tx1;
    let nv0 = v0 + (v1 - v0) * ty0;
    let nv1 = v0 + (v1 - v0) * ty1;
    Some(([nx0, ny0], [nx1 - nx0, ny1 - ny0], nu0, nv0, nu1, nv1))
}

const MAX_TILES_PER_AXIS: u32 = 16_384;

/// Emit tiled quads matching `sub_6F4B7D8`, optionally clipped to `clip_rect`.
#[allow(clippy::too_many_arguments)]
fn emit_tiled_quads(
    out: &mut Vec<SubmittedQuad>,
    gui_data: &GuiData,
    pos: [f32; 2],
    size: [f32; 2],
    uv_px: [f32; 2],
    uv_size_px: [f32; 2],
    inv_tex: [f32; 2],
    mode: TiledMode,
    tiled_scale: [f32; 2],
    rot: Option<[f32; 9]>,
    clip_rect: Option<[f32; 4]>,
    use_draw_image_snap: bool,
) {
    let (step_x, step_y) = match mode {
        TiledMode::X => (tiled_scale[0] * uv_size_px[0], size[1]),
        TiledMode::Y => (size[0], tiled_scale[1] * uv_size_px[1]),
        TiledMode::Both => (
            tiled_scale[0] * uv_size_px[0],
            tiled_scale[1] * uv_size_px[1],
        ),
        TiledMode::None => (size[0], size[1]),
    };
    let step_x = step_x.abs();
    let step_y = step_y.abs();
    if step_x <= 1e-6 || step_y <= 1e-6 {
        return;
    }

    let end_x = pos[0] + size[0];
    let end_y = pos[1] + size[1];

    let mut iy: u32 = 0;
    while iy < MAX_TILES_PER_AXIS {
        let y = pos[1] + (iy as f32) * step_y;
        if y >= end_y - 1e-5 {
            break;
        }
        let ratio_y = ((end_y - y) / step_y).clamp(0.0_f32, 1.0_f32);
        let tile_h = ratio_y * step_y;
        let tile_uv_h = uv_size_px[1] * ratio_y;

        let mut ix: u32 = 0;
        while ix < MAX_TILES_PER_AXIS {
            let x = pos[0] + (ix as f32) * step_x;
            if x >= end_x - 1e-5 {
                break;
            }
            let ratio_x = ((end_x - x) / step_x).clamp(0.0_f32, 1.0_f32);
            let tile_w = ratio_x * step_x;
            let tile_uv_w = uv_size_px[0] * ratio_x;

            let u0 = uv_px[0] * inv_tex[0];
            let v0 = uv_px[1] * inv_tex[1];
            let u1 = (uv_px[0] + tile_uv_w) * inv_tex[0];
            let v1 = (uv_px[1] + tile_uv_h) * inv_tex[1];

            let quad = if let Some(c) = clip_rect {
                clip_quad_to_rect([x, y], [tile_w, tile_h], u0, v0, u1, v1, c)
            } else {
                Some(([x, y], [tile_w, tile_h], u0, v0, u1, v1))
            };
            if let Some((qp, qs, qu0, qv0, qu1, qv1)) = quad {
                if use_draw_image_snap {
                    push_draw_image(out, gui_data, qp, qs, qu0, qv0, qu1, qv1, rot);
                } else {
                    push_raw_quad(out, qp, qs, qu0, qv0, qu1, qv1, rot);
                }
            }
            ix += 1;
        }
        iy += 1;
    }
}

/// Emit native Bedrock `NinePatchLayer` sub-quads (`0x6f487b4` + `0x8afd548`).
#[allow(clippy::too_many_arguments)]
fn emit_bedrock_nineslice(
    out: &mut Vec<SubmittedQuad>,
    gui_data: &GuiData,
    cmd: &SpriteDrawCmd,
    slices_ltrb: [f32; 4],
    base_size: Option<[f32; 2]>,
    nineslice_tiled: bool,
    uv_px: [f32; 2],
    uv_size_px: [f32; 2],
    inv_tex: [f32; 2],
    rot: Option<[f32; 9]>,
) {
    // Overall control bounds snapped once before subdivision (`0x6f48f50`:
    // `sub_8B007BC` truncf on pos, `sub_8B00654` ceilf on size).
    let snapped_pos = gui_data.round_vec2(cmd.pos);
    let snapped_size = gui_data.ceil_vec2(cmd.size);
    if snapped_size[0] <= 0.0 || snapped_size[1] <= 0.0 {
        return;
    }

    let (scale_x, scale_y) = match base_size {
        Some([bw, bh]) if bw > 0.0 && bh > 0.0 => (uv_size_px[0] / bw, uv_size_px[1] / bh),
        _ => (1.0_f32, 1.0_f32),
    };

    let sl = slices_ltrb[0].max(0.0);
    let st = slices_ltrb[1].max(0.0);
    let sr = slices_ltrb[2].max(0.0);
    let sb = slices_ltrb[3].max(0.0);

    // Exact Bedrock `NinePatchLayer` (`spec_04` §3.5.1, verified on NetEase 3.11 `atomic_11`):
    // borders keep their exact `[L, T, R, B]` sizes without proportional collapsing; when
    // `ctrl_size < L + R` (or `T + B`), center is skipped and later-drawn right/bottom borders
    // overlap left/top borders at `x0 + size.x - sr` / `y0 + size.y - sb`.
    let dl = sl;
    let dr = sr;
    let dt = st;
    let db = sb;
    let cw = snapped_size[0] - dl - dr;
    let ch = snapped_size[1] - dt - db;

    let uv_l = (sl * scale_x).clamp(0.0, uv_size_px[0]);
    let uv_r = (sr * scale_x).clamp(0.0, (uv_size_px[0] - uv_l).max(0.0));
    let uv_t = (st * scale_y).clamp(0.0, uv_size_px[1]);
    let uv_b = (sb * scale_y).clamp(0.0, (uv_size_px[1] - uv_t).max(0.0));
    let uv_cw = (uv_size_px[0] - uv_l - uv_r).max(0.0_f32);
    let uv_ch = (uv_size_px[1] - uv_t - uv_b).max(0.0_f32);

    // Optional clipping box across the entire 9-slice control (`SpriteComponent_render_p2.c`).
    let clip_box = if cmd.clip_direction != ClipDirection::None && cmd.clip_ratio > 0.0_f32 {
        let mut cp = snapped_pos;
        let mut cs = snapped_size;
        let mut cuv = uv_px;
        let mut cuvs = uv_size_px;
        // Native Bedrock NinePatchLayer clips by raw `clip_ratio` without texel-level
        // `clip_pixelperfect` quantization (verified on NetEase 3.11 `atomic_12` clipped box).
        apply_clip(
            cmd.clip_direction,
            cmd.clip_ratio,
            false,
            &mut cp,
            &mut cs,
            &mut cuv,
            &mut cuvs,
        );
        Some([cp[0], cp[1], cp[0] + cs[0], cp[1] + cs[1]])
    } else {
        None
    };

    let eff_tiled = if cmd.tiled != TiledMode::None {
        cmd.tiled
    } else if nineslice_tiled {
        TiledMode::Both
    } else {
        TiledMode::None
    };

    let x0 = snapped_pos[0];
    let y0 = snapped_pos[1];
    let cols = [
        (x0, dl, uv_px[0], uv_l),
        (x0 + dl, cw, uv_px[0] + uv_l, uv_cw),
        (x0 + dl + cw, dr, uv_px[0] + uv_l + uv_cw, uv_r),
    ];
    let rows = [
        (y0, dt, uv_px[1], uv_t),
        (y0 + dt, ch, uv_px[1] + uv_t, uv_ch),
        (y0 + dt + ch, db, uv_px[1] + uv_t + uv_ch, uv_b),
    ];

    for (r_idx, &(ry, rh, rv, ruvh)) in rows.iter().enumerate() {
        if rh <= 0.0 {
            continue;
        }
        for (c_idx, &(cx, cw_cell, cu, cuvw)) in cols.iter().enumerate() {
            if cw_cell <= 0.0 {
                continue;
            }
            let tile_x =
                (c_idx == 1) && cuvw > 0.0 && matches!(eff_tiled, TiledMode::X | TiledMode::Both);
            let tile_y =
                (r_idx == 1) && ruvh > 0.0 && matches!(eff_tiled, TiledMode::Y | TiledMode::Both);

            if tile_x || tile_y {
                let cell_mode = match (tile_x, tile_y) {
                    (true, true) => TiledMode::Both,
                    (true, false) => TiledMode::X,
                    (false, true) => TiledMode::Y,
                    (false, false) => TiledMode::None,
                };
                // Convert texture-pixel center size back to GUI step using `1 / scale_x, 1 / scale_y`.
                let cell_scale = [cmd.tiled_scale[0] / scale_x, cmd.tiled_scale[1] / scale_y];
                emit_tiled_quads(
                    out,
                    gui_data,
                    [cx, ry],
                    [cw_cell, rh],
                    [cu, rv],
                    [cuvw, ruvh],
                    inv_tex,
                    cell_mode,
                    cell_scale,
                    rot,
                    clip_box,
                    false, // NinePatchLayer emits raw float sub-quads!
                );
            } else {
                let u0 = cu * inv_tex[0];
                let v0 = rv * inv_tex[1];
                let u1 = (cu + cuvw) * inv_tex[0];
                let v1 = (rv + ruvh) * inv_tex[1];
                let quad = if let Some(c) = clip_box {
                    clip_quad_to_rect([cx, ry], [cw_cell, rh], u0, v0, u1, v1, c)
                } else {
                    Some(([cx, ry], [cw_cell, rh], u0, v0, u1, v1))
                };
                if let Some((qp, qs, qu0, qv0, qu1, qv1)) = quad {
                    push_raw_quad(out, qp, qs, qu0, qv0, qu1, qv1, rot);
                }
            }
        }
    }
}

/// Emit NetEase `is_new_nine_slice` / ModSDK `"oldNineSlice"` sub-quads (`sub_100CF014`).
#[allow(clippy::too_many_arguments)]
fn emit_netease_old_nineslice(
    out: &mut Vec<SubmittedQuad>,
    gui_data: &GuiData,
    cmd: &SpriteDrawCmd,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    tex_w: f32,
    tex_h: f32,
    uv_px: [f32; 2],
    inv_tex: [f32; 2],
    rot: Option<[f32; 9]>,
) {
    // 1. Clamp each slice to 0.5 * full texture dimension in f64 (`0x100cf2d8..0x100cf31c`).
    let half_w = 0.5_f64 * (tex_w as f64);
    let half_h = 0.5_f64 * (tex_h as f64);
    let l = if (left as f64) > half_w {
        half_w as f32
    } else {
        left
    };
    let t = if (top as f64) > half_h {
        half_h as f32
    } else {
        top
    };
    let r = if (right as f64) > half_w {
        half_w as f32
    } else {
        right
    };
    let b = if (bottom as f64) > half_h {
        half_h as f32
    } else {
        bottom
    };

    // 2. Scale border thickness by `inv_gui_scale` (`0x100cf324`, `0x100cf3d4`, `0x100cf670`).
    let inv_s = gui_data.inv_gui_scale;
    let dst_l = l * inv_s;
    let dst_t = t * inv_s;
    let dst_r = r * inv_s;
    let dst_b = b * inv_s;
    let dst_cw = cmd.size[0] - (l + r) * inv_s;
    let dst_ch = cmd.size[1] - (t + b) * inv_s;

    // 3. UV computation (`0x100cf2f0..0x100cf3e4`).
    let (uv_min_x, uv_min_y, uv_max_x, uv_max_y) = match cmd.uv_size {
        Some([uw, uh]) if uw > 0.0 || uh > 0.0 => (
            uv_px[0] * inv_tex[0],
            uv_px[1] * inv_tex[1],
            (uv_px[0] + uw) * inv_tex[0],
            (uv_px[1] + uh) * inv_tex[1],
        ),
        _ => (0.0_f32, 0.0_f32, 1.0_f32, 1.0_f32),
    };
    let uv_l = l * inv_tex[0];
    let uv_t = t * inv_tex[1];
    let uv_r = r * inv_tex[0];
    let uv_b = b * inv_tex[1];
    let uv_in_min_x = uv_min_x + uv_l;
    let uv_in_min_y = uv_min_y + uv_t;
    let uv_in_max_x = uv_max_x - uv_r;
    let uv_in_max_y = uv_max_y - uv_b;

    let x0 = cmd.pos[0];
    let x1 = x0 + dst_l;
    let x2 = x1 + dst_cw;
    let y0 = cmd.pos[1];
    let y1 = y0 + dst_t;
    let y2 = y1 + dst_ch;

    // 4. Emit up to 9 independent `drawImage` calls (each snapping pos=truncf, size=ceilf!)
    //    with the exact guards from `0x100cf36c..0x100cf7f0`.
    if dst_l > 0.0 && dst_t > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x0, y0],
            [dst_l, dst_t],
            uv_min_x,
            uv_min_y,
            uv_in_min_x,
            uv_in_min_y,
            rot,
        );
    }
    if dst_t > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x1, y0],
            [dst_cw, dst_t],
            uv_in_min_x,
            uv_min_y,
            uv_in_max_x,
            uv_in_min_y,
            rot,
        );
    }
    if dst_t > 0.0 && dst_r > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x2, y0],
            [dst_r, dst_t],
            uv_in_max_x,
            uv_min_y,
            uv_max_x,
            uv_in_min_y,
            rot,
        );
    }
    if dst_l > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x0, y1],
            [dst_l, dst_ch],
            uv_min_x,
            uv_in_min_y,
            uv_in_min_x,
            uv_in_max_y,
            rot,
        );
    }
    if dst_cw > 0.0 && dst_ch > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x1, y1],
            [dst_cw, dst_ch],
            uv_in_min_x,
            uv_in_min_y,
            uv_in_max_x,
            uv_in_max_y,
            rot,
        );
    }
    if dst_ch > 0.0 && dst_r > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x2, y1],
            [dst_r, dst_ch],
            uv_in_max_x,
            uv_in_min_y,
            uv_max_x,
            uv_in_max_y,
            rot,
        );
    }
    if dst_l > 0.0 && dst_b > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x0, y2],
            [dst_l, dst_b],
            uv_min_x,
            uv_in_max_y,
            uv_in_min_x,
            uv_max_y,
            rot,
        );
    }
    if dst_b > 0.0 && dst_cw > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x1, y2],
            [dst_cw, dst_b],
            uv_in_min_x,
            uv_in_max_y,
            uv_in_max_x,
            uv_max_y,
            rot,
        );
    }
    if dst_r > 0.0 && dst_b > 0.0 {
        push_draw_image(
            out,
            gui_data,
            [x2, y2],
            [dst_r, dst_b],
            uv_in_max_x,
            uv_in_max_y,
            uv_max_x,
            uv_max_y,
            rot,
        );
    }
}

/// Expand a `SpriteDrawCmd` into exact `SubmittedQuad`s following `SpriteComponent::render` (`0x6f487b4`).
pub(crate) fn expand_sprite_quads(
    cmd: &SpriteDrawCmd,
    texture: Option<&TextureImage>,
    gui_data: &GuiData,
) -> Vec<SubmittedQuad> {
    let mut out = Vec::new();
    // 1. Early out (`0x6f487e4`).
    if cmd.clip_direction != ClipDirection::None && cmd.clip_ratio >= 1.0_f32 {
        return out;
    }
    if cmd.size[0] <= 0.0 || cmd.size[1] <= 0.0 {
        return out;
    }

    // 2. Texture & UV resolution.
    let (tex_w, tex_h) = match texture {
        Some(t) => (t.width.max(1) as f32, t.height.max(1) as f32),
        None => (1.0_f32, 1.0_f32),
    };
    let inv_tex = [1.0_f32 / tex_w, 1.0_f32 / tex_h];
    let mut uv_px = cmd.uv.unwrap_or([0.0, 0.0]);
    let mut uv_size_px = match cmd.uv_size {
        Some([uw, uh]) if uw != 0.0 || uh != 0.0 => [uw, uh],
        _ => [tex_w, tex_h],
    };

    // 3. Rotation matrix (`0x6f48224`).
    let rot = compute_rotate_matrix(cmd.rotate_angle_deg, cmd.rotate_pivot, cmd.pos, cmd.size);

    // 4 & 5. Nine-slice branches A & B.
    match cmd.nineslice {
        NineSliceMode::NetEaseOld {
            top,
            bottom,
            left,
            right,
        } => {
            // Branch A: NetEase `is_new_nine_slice` fast path ONLY when NOT clipped (`0x6f487b4`).
            let is_clipped = cmd.clip_direction != ClipDirection::None && cmd.clip_ratio != 0.0_f32;
            if is_clipped {
                // Falls back to native Bedrock path with [left, top, right, bottom]!
                emit_bedrock_nineslice(
                    &mut out,
                    gui_data,
                    cmd,
                    [left, top, right, bottom],
                    None,
                    false,
                    uv_px,
                    uv_size_px,
                    inv_tex,
                    rot,
                );
            } else {
                emit_netease_old_nineslice(
                    &mut out, gui_data, cmd, top, bottom, left, right, tex_w, tex_h, uv_px,
                    inv_tex, rot,
                );
            }
            return out;
        }
        NineSliceMode::Bedrock {
            slices_ltrb,
            base_size,
            tiled,
        } => {
            emit_bedrock_nineslice(
                &mut out,
                gui_data,
                cmd,
                slices_ltrb,
                base_size,
                tiled,
                uv_px,
                uv_size_px,
                inv_tex,
                rot,
            );
            return out;
        }
        NineSliceMode::None => {}
    }

    // 6. Branch C: Standard Single-Quad / Tiled / Aspect Cascade (`0x6f48fd0..0x6f49844`).
    let mut pos = cmd.pos;
    let mut size = cmd.size;

    if cmd.clip_direction != ClipDirection::None && cmd.clip_ratio > 0.0_f32 {
        if cmd.tiled != TiledMode::None {
            // `sub_6F4A8C0`: tiled + clipped (preserve tile phase, clip to clipped dest rect).
            let mut cp = pos;
            let mut cs = size;
            let mut cuv = uv_px;
            let mut cuvs = uv_size_px;
            apply_clip(
                cmd.clip_direction,
                cmd.clip_ratio,
                cmd.clip_pixelperfect,
                &mut cp,
                &mut cs,
                &mut cuv,
                &mut cuvs,
            );
            let clip_box = [cp[0], cp[1], cp[0] + cs[0], cp[1] + cs[1]];
            emit_tiled_quads(
                &mut out,
                gui_data,
                pos,
                size,
                uv_px,
                uv_size_px,
                inv_tex,
                cmd.tiled,
                cmd.tiled_scale,
                rot,
                Some(clip_box),
                true,
            );
        } else {
            // `sub_6F4A9AC`: keep_ratio first (if set), then clip, then drawImage.
            if cmd.keep_ratio {
                apply_keep_ratio(&mut pos, &mut size, uv_size_px);
            }
            apply_clip(
                cmd.clip_direction,
                cmd.clip_ratio,
                cmd.clip_pixelperfect,
                &mut pos,
                &mut size,
                &mut uv_px,
                &mut uv_size_px,
            );
            push_draw_image(
                &mut out,
                gui_data,
                pos,
                size,
                uv_px[0] * inv_tex[0],
                uv_px[1] * inv_tex[1],
                (uv_px[0] + uv_size_px[0]) * inv_tex[0],
                (uv_px[1] + uv_size_px[1]) * inv_tex[1],
                rot,
            );
        }
    } else if cmd.tiled != TiledMode::None {
        // `sub_6F4ABD4` -> `sub_6F4B7D8`
        emit_tiled_quads(
            &mut out,
            gui_data,
            pos,
            size,
            uv_px,
            uv_size_px,
            inv_tex,
            cmd.tiled,
            cmd.tiled_scale,
            rot,
            None,
            true,
        );
    } else if cmd.fill {
        // `sub_6F4ACC0` (takes precedence over `keep_ratio`!)
        apply_fill(size, &mut uv_px, &mut uv_size_px);
        push_draw_image(
            &mut out,
            gui_data,
            pos,
            size,
            uv_px[0] * inv_tex[0],
            uv_px[1] * inv_tex[1],
            (uv_px[0] + uv_size_px[0]) * inv_tex[0],
            (uv_px[1] + uv_size_px[1]) * inv_tex[1],
            rot,
        );
    } else if cmd.keep_ratio {
        // `sub_6F4AE00`
        apply_keep_ratio(&mut pos, &mut size, uv_size_px);
        push_draw_image(
            &mut out,
            gui_data,
            pos,
            size,
            uv_px[0] * inv_tex[0],
            uv_px[1] * inv_tex[1],
            (uv_px[0] + uv_size_px[0]) * inv_tex[0],
            (uv_px[1] + uv_size_px[1]) * inv_tex[1],
            rot,
        );
    } else {
        push_draw_image(
            &mut out,
            gui_data,
            pos,
            size,
            uv_px[0] * inv_tex[0],
            uv_px[1] * inv_tex[1],
            (uv_px[0] + uv_size_px[0]) * inv_tex[0],
            (uv_px[1] + uv_size_px[1]) * inv_tex[1],
            rot,
        );
    }
    out
}

/// Physical vertex with UV coordinates for general 2-triangle quad rasterization.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PhysVert {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) u: f32,
    pub(crate) v: f32,
}

#[inline]
fn edge_fn(a: PhysVert, b: PhysVert, px: f32, py: f32) -> f32 {
    (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x)
}

/// Top-left edge rule in Y-down CW winding:
/// - Top edge: `dy == 0 && dx > 0`
/// - Left edge: `dy < 0`
#[inline]
fn is_top_left_edge(a: PhysVert, b: PhysVert) -> bool {
    let dy = b.y - a.y;
    let dx = b.x - a.x;
    dy < 0.0 || (dy == 0.0 && dx > 0.0)
}

/// Evaluate whether pixel center `(cx, cy)` lies inside triangle `(v0, v1, v2)` using
/// exact D3D11/OpenGL top-left fill convention, returning interpolated `(u, v)` if covered.
#[inline]
fn eval_triangle_uv(
    a: PhysVert,
    mut b: PhysVert,
    mut c: PhysVert,
    cx: f32,
    cy: f32,
) -> Option<(f32, f32)> {
    let mut area = edge_fn(a, b, c.x, c.y);
    if area.abs() < 1e-6 {
        return None;
    }
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        area = -area;
    }
    let w2 = edge_fn(a, b, cx, cy);
    let w0 = edge_fn(b, c, cx, cy);
    let w1 = edge_fn(c, a, cx, cy);

    let pass2 = if is_top_left_edge(a, b) {
        w2 >= 0.0
    } else {
        w2 > 0.0
    };
    let pass0 = if is_top_left_edge(b, c) {
        w0 >= 0.0
    } else {
        w0 > 0.0
    };
    let pass1 = if is_top_left_edge(c, a) {
        w1 >= 0.0
    } else {
        w1 > 0.0
    };

    if pass0 && pass1 && pass2 {
        let inv_area = 1.0_f32 / area;
        let b0 = w0 * inv_area;
        let b1 = w1 * inv_area;
        let b2 = w2 * inv_area;
        let u = b0 * a.u + b1 * b.u + b2 * c.u;
        let v = b0 * a.v + b1 * b.v + b2 * c.v;
        Some((u, v))
    } else {
        None
    }
}

/// Compute physical-pixel vertices `[TL, TR, BR, BL]` for a `SubmittedQuad`.
pub(crate) fn submitted_quad_phys_verts(quad: &SubmittedQuad, gui_data: &GuiData) -> [PhysVert; 4] {
    let gs = gui_data.gui_scale;
    let corners_logical = [
        ([quad.x, quad.y], quad.u0, quad.v0),
        ([quad.x + quad.w, quad.y], quad.u1, quad.v0),
        ([quad.x + quad.w, quad.y + quad.h], quad.u1, quad.v1),
        ([quad.x, quad.y + quad.h], quad.u0, quad.v1),
    ];
    let mut out = [PhysVert {
        x: 0.0,
        y: 0.0,
        u: 0.0,
        v: 0.0,
    }; 4];
    for (i, (p, u, v)) in corners_logical.into_iter().enumerate() {
        let tp = match quad.rot {
            Some(ref m) => transform_point_rot(m, p[0], p[1]),
            None => p,
        };
        out[i] = PhysVert {
            x: tp[0] * gs,
            y: tp[1] * gs,
            u,
            v,
        };
    }
    out
}

/// Evaluate coverage and interpolated `(u, v)` of a `SubmittedQuad` at physical pixel `(px, py)`.
fn eval_submitted_quad_at_pixel(
    quad: &SubmittedQuad,
    gui_data: &GuiData,
    px: i32,
    py: i32,
) -> Option<(f32, f32)> {
    let cx = (px as f32) + 0.5_f32;
    let cy = (py as f32) + 0.5_f32;
    if quad.rot.is_none() {
        let gs = gui_data.gui_scale;
        let x0 = quad.x * gs;
        let y0 = quad.y * gs;
        let x1 = (quad.x + quad.w) * gs;
        let y1 = (quad.y + quad.h) * gs;
        if x0 <= cx && cx < x1 && y0 <= cy && cy < y1 {
            let tx = (cx - x0) / (x1 - x0);
            let ty = (cy - y0) / (y1 - y0);
            let u = quad.u0 + tx * (quad.u1 - quad.u0);
            let v = quad.v0 + ty * (quad.v1 - quad.v0);
            return Some((u, v));
        }
        return None;
    }
    let v = submitted_quad_phys_verts(quad, gui_data);
    eval_triangle_uv(v[0], v[1], v[2], cx, cy).or_else(|| eval_triangle_uv(v[0], v[2], v[3], cx, cy))
}

/// Mutable horizontal band slice of a [`Framebuffer`] for bit-exact parallel rasterization.
struct BandTarget<'a> {
    pixels: &'a mut [u8],
    width: u32,
    y_offset: i32,
    y_end: i32,
}

impl<'a> BandTarget<'a> {
    #[inline]
    fn blend_pixel(&mut self, px: i32, py: i32, src: [f32; 4]) {
        if px < 0 || px >= (self.width as i32) || py < self.y_offset || py >= self.y_end {
            return;
        }
        let src_a = src[3].clamp(0.0_f32, 1.0_f32);
        if src_a <= 0.0_f32 {
            return;
        }
        let local_y = (py - self.y_offset) as usize;
        let idx = (local_y * (self.width as usize) + (px as usize)) * 4;
        if src_a >= 1.0_f32 {
            self.pixels[idx] = f32_to_u8(src[0]);
            self.pixels[idx + 1] = f32_to_u8(src[1]);
            self.pixels[idx + 2] = f32_to_u8(src[2]);
            self.pixels[idx + 3] = 255;
            return;
        }
        const INV_255: f32 = 1.0_f32 / 255.0_f32;
        let inv_a = 1.0_f32 - src_a;
        let dst_r = (self.pixels[idx] as f32) * INV_255;
        let dst_g = (self.pixels[idx + 1] as f32) * INV_255;
        let dst_b = (self.pixels[idx + 2] as f32) * INV_255;
        let dst_a = (self.pixels[idx + 3] as f32) * INV_255;

        let out_r = src[0] * src_a + dst_r * inv_a;
        let out_g = src[1] * src_a + dst_g * inv_a;
        let out_b = src[2] * src_a + dst_b * inv_a;
        let out_a = src_a + dst_a * inv_a;

        self.pixels[idx] = f32_to_u8(out_r);
        self.pixels[idx + 1] = f32_to_u8(out_g);
        self.pixels[idx + 2] = f32_to_u8(out_b);
        self.pixels[idx + 3] = f32_to_u8(out_a);
    }

    #[inline]
    fn fill_solid_rect(&mut self, px_start: i32, px_end: i32, py_start: i32, py_end: i32, src: [f32; 4]) {
        let src_a = src[3].clamp(0.0_f32, 1.0_f32);
        if src_a <= 0.0_f32 {
            return;
        }
        let stride = (self.width as usize) * 4;
        let x0 = (px_start as usize) * 4;
        let x1 = (px_end as usize) * 4;
        if src_a >= 1.0_f32 {
            let rgba = [f32_to_u8(src[0]), f32_to_u8(src[1]), f32_to_u8(src[2]), 255];
            for py in py_start..py_end {
                let row_off = ((py - self.y_offset) as usize) * stride;
                fill_rgba_slice(&mut self.pixels[row_off + x0..row_off + x1], rgba);
            }
            return;
        }
        // Tight Q16 fixed-point integer alpha blend: exact for opaque/0.5/0.0 and <= 1 LSB
        // everywhere else while allowing LLVM to auto-vectorize across pixels.
        let r_clamped = src[0].clamp(0.0_f32, 1.0_f32);
        let g_clamped = src[1].clamp(0.0_f32, 1.0_f32);
        let b_clamped = src[2].clamp(0.0_f32, 1.0_f32);
        let inv_a = 1.0_f32 - src_a;
        let inv_a_q16 = (inv_a * 65536.0_f32 + 0.5_f32) as u32;
        let sr_q16 = (r_clamped * src_a * 255.0_f32 * 65536.0_f32 + 32768.0_f32) as u32;
        let sg_q16 = (g_clamped * src_a * 255.0_f32 * 65536.0_f32 + 32768.0_f32) as u32;
        let sb_q16 = (b_clamped * src_a * 255.0_f32 * 65536.0_f32 + 32768.0_f32) as u32;
        let sa_q16 = (src_a * 255.0_f32 * 65536.0_f32 + 32768.0_f32) as u32;
        for py in py_start..py_end {
            let row_off = ((py - self.y_offset) as usize) * stride;
            for px_bytes in self.pixels[row_off + x0..row_off + x1].chunks_exact_mut(4) {
                px_bytes[0] = (((px_bytes[0] as u32) * inv_a_q16 + sr_q16) >> 16).min(255) as u8;
                px_bytes[1] = (((px_bytes[1] as u32) * inv_a_q16 + sg_q16) >> 16).min(255) as u8;
                px_bytes[2] = (((px_bytes[2] as u32) * inv_a_q16 + sb_q16) >> 16).min(255) as u8;
                px_bytes[3] = (((px_bytes[3] as u32) * inv_a_q16 + sa_q16) >> 16).min(255) as u8;
            }
        }
    }
}

/// Rasterize a convex quad `[TL, TR, BR, BL]` with an arbitrary per-pixel color sampler closure.
fn rasterize_convex_quad<F>(
    fb: &mut BandTarget<'_>,
    verts: [PhysVert; 4],
    clip: [i32; 4],
    mut sample_fn: F,
) where
    F: FnMut(f32, f32) -> [f32; 4],
{
    let min_x_f = verts[0]
        .x
        .min(verts[1].x)
        .min(verts[2].x)
        .min(verts[3].x);
    let max_x_f = verts[0]
        .x
        .max(verts[1].x)
        .max(verts[2].x)
        .max(verts[3].x);
    let min_y_f = verts[0]
        .y
        .min(verts[1].y)
        .min(verts[2].y)
        .min(verts[3].y);
    let max_y_f = verts[0]
        .y
        .max(verts[1].y)
        .max(verts[2].y)
        .max(verts[3].y);

    let px_start = ((min_x_f - 0.5_f32).ceil() as i32).max(clip[0]);
    let px_end = ((max_x_f - 0.5_f32).ceil() as i32).min(clip[2]);
    let py_start = ((min_y_f - 0.5_f32).ceil() as i32).max(clip[1]);
    let py_end = ((max_y_f - 0.5_f32).ceil() as i32).min(clip[3]);

    if px_start >= px_end || py_start >= py_end {
        return;
    }

    for py in py_start..py_end {
        let cy = (py as f32) + 0.5_f32;
        for px in px_start..px_end {
            let cx = (px as f32) + 0.5_f32;
            if let Some((u, v)) = eval_triangle_uv(verts[0], verts[1], verts[2], cx, cy)
                .or_else(|| eval_triangle_uv(verts[0], verts[2], verts[3], cx, cy))
            {
                let src = sample_fn(u, v);
                fb.blend_pixel(px, py, src);
            }
        }
    }
}

/// Rasterize an axis-aligned quad fast path.
#[allow(clippy::too_many_arguments)]
fn rasterize_aligned_quad<F>(
    fb: &mut BandTarget<'_>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    clip: [i32; 4],
    mut sample_fn: F,
) where
    F: FnMut(f32, f32) -> [f32; 4],
{
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let px_start = ((x0 - 0.5_f32).ceil() as i32).max(clip[0]);
    let px_end = ((x1 - 0.5_f32).ceil() as i32).min(clip[2]);
    let py_start = ((y0 - 0.5_f32).ceil() as i32).max(clip[1]);
    let py_end = ((y1 - 0.5_f32).ceil() as i32).min(clip[3]);
    if px_start >= px_end || py_start >= py_end {
        return;
    }

    // Compute exact normalized screen-to-UV interpolation in f64 (avoiding f32 reciprocal
    // truncation like `20.5 * (1.0f32 / 41.0f32) = 0.49999997` that drops a 1px row on
    // nearest-neighbor pixel glyphs at exact midpoint texel boundaries).
    let x0_64 = x0 as f64;
    let y0_64 = y0 as f64;
    let w64 = (x1 as f64) - x0_64;
    let h64 = (y1 as f64) - y0_64;
    let u0_64 = u0 as f64;
    let v0_64 = v0 as f64;
    let du_64 = (u1 as f64) - u0_64;
    let dv_64 = (v1 as f64) - v0_64;

    for py in py_start..py_end {
        let ty = ((py as f64) + 0.5_f64 - y0_64) / h64;
        let v = (v0_64 + ty * dv_64) as f32;
        for px in px_start..px_end {
            let tx = ((px as f64) + 0.5_f64 - x0_64) / w64;
            let u = (u0_64 + tx * du_64) as f32;
            let src = sample_fn(u, v);
            fb.blend_pixel(px, py, src);
        }
    }
}

/// Fast bit-exact nearest-neighbor axis-aligned textured sprite rasterizer.
///
/// Hoists row sampling & texel row slicing outside the inner pixel loop, immediately skips
/// `alpha == 0` texels (massive win for atlas glyph quads), and copies untinted opaque texels
/// directly with zero per-pixel bounds checks.
#[allow(clippy::too_many_arguments)]
fn rasterize_aligned_nearest_sprite(
    fb: &mut BandTarget<'_>,
    tex: &TextureImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    clip: [i32; 4],
    eff_color: [f32; 4],
    grayscale: bool,
) {
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0.0 || h <= 0.0 || tex.width == 0 || tex.height == 0 {
        return;
    }
    let px_start = ((x0 - 0.5_f32).ceil() as i32).max(clip[0]);
    let px_end = ((x1 - 0.5_f32).ceil() as i32).min(clip[2]);
    let py_start = ((y0 - 0.5_f32).ceil() as i32).max(clip[1]);
    let py_end = ((y1 - 0.5_f32).ceil() as i32).min(clip[3]);
    if px_start >= px_end || py_start >= py_end {
        return;
    }

    const INV_255: f32 = 1.0_f32 / 255.0_f32;
    let x0_64 = x0 as f64;
    let y0_64 = y0 as f64;
    let w64 = (x1 as f64) - x0_64;
    let h64 = (y1 as f64) - y0_64;
    let u0_64 = u0 as f64;
    let v0_64 = v0 as f64;
    let du_64 = (u1 as f64) - u0_64;
    let dv_64 = (v1 as f64) - v0_64;

    let tex_w = tex.width;
    let tex_h = tex.height;
    let tex_w_f = tex_w as f32;
    let tex_h_f = tex_h as f32;
    let max_tx = (tex_w - 1) as i64;
    let max_ty = (tex_h - 1) as i64;
    let tex_stride = (tex_w as usize) * 4;
    let dst_stride = (fb.width as usize) * 4;

    let untinted_opaque = !grayscale
        && eff_color[0] == 1.0_f32
        && eff_color[1] == 1.0_f32
        && eff_color[2] == 1.0_f32
        && eff_color[3] >= 1.0_f32;

    for py in py_start..py_end {
        let ty = ((py as f64) + 0.5_f64 - y0_64) / h64;
        let v = (v0_64 + ty * dv_64) as f32;
        let tex_y = ((v * tex_h_f).floor() as i64).clamp(0, max_ty) as usize;
        let tex_row = &tex.pixels[tex_y * tex_stride..(tex_y + 1) * tex_stride];
        let dst_row_off = ((py - fb.y_offset) as usize) * dst_stride;
        let dst_row = &mut fb.pixels[dst_row_off..dst_row_off + dst_stride];

        for px in px_start..px_end {
            let tx_norm = ((px as f64) + 0.5_f64 - x0_64) / w64;
            let u = (u0_64 + tx_norm * du_64) as f32;
            let tex_x = ((u * tex_w_f).floor() as i64).clamp(0, max_tx) as usize;
            let tidx = tex_x * 4;
            let ta = tex_row[tidx + 3];
            if ta == 0 {
                continue;
            }
            let didx = (px as usize) * 4;
            if untinted_opaque && ta == 255 {
                dst_row[didx] = tex_row[tidx];
                dst_row[didx + 1] = tex_row[tidx + 1];
                dst_row[didx + 2] = tex_row[tidx + 2];
                dst_row[didx + 3] = 255;
                continue;
            }
            let diffuse = [
                (tex_row[tidx] as f32) * INV_255,
                (tex_row[tidx + 1] as f32) * INV_255,
                (tex_row[tidx + 2] as f32) * INV_255,
                (ta as f32) * INV_255,
            ];
            let src = apply_sprite_material_tint(diffuse, eff_color, grayscale);
            let src_a = src[3].clamp(0.0_f32, 1.0_f32);
            if src_a <= 0.0_f32 {
                continue;
            }
            if src_a >= 1.0_f32 {
                dst_row[didx] = f32_to_u8(src[0]);
                dst_row[didx + 1] = f32_to_u8(src[1]);
                dst_row[didx + 2] = f32_to_u8(src[2]);
                dst_row[didx + 3] = 255;
            } else {
                let inv_a = 1.0_f32 - src_a;
                let dst_r = (dst_row[didx] as f32) * INV_255;
                let dst_g = (dst_row[didx + 1] as f32) * INV_255;
                let dst_b = (dst_row[didx + 2] as f32) * INV_255;
                let dst_a = (dst_row[didx + 3] as f32) * INV_255;
                dst_row[didx] = f32_to_u8(src[0] * src_a + dst_r * inv_a);
                dst_row[didx + 1] = f32_to_u8(src[1] * src_a + dst_g * inv_a);
                dst_row[didx + 2] = f32_to_u8(src[2] * src_a + dst_b * inv_a);
                dst_row[didx + 3] = f32_to_u8(src_a + dst_a * inv_a);
            }
        }
    }
}

/// Compute effective physical clip rectangle `[x0, y0, x1, y1]` combining framebuffer bounds,
/// batch scissor, and per-command scissor.
pub(crate) fn resolve_clip_bounds(
    fb_w: u32,
    fb_h: u32,
    gui_data: &GuiData,
    batch_scissor: Option<[f32; 4]>,
    cmd_scissor: Option<[f32; 4]>,
) -> Option<[i32; 4]> {
    let mut x0 = 0_i32;
    let mut y0 = 0_i32;
    let mut x1 = fb_w as i32;
    let mut y1 = fb_h as i32;

    if let Some(sc) = batch_scissor {
        let [sx0, sy0, sx1, sy1] = gui_data.scissor_to_phys_bounds(sc)?;
        x0 = x0.max(sx0);
        y0 = y0.max(sy0);
        x1 = x1.min(sx1);
        y1 = y1.min(sy1);
    }
    if let Some(sc) = cmd_scissor {
        if Some(sc) != batch_scissor {
            let [sx0, sy0, sx1, sy1] = gui_data.scissor_to_phys_bounds(sc)?;
            x0 = x0.max(sx0);
            y0 = y0.max(sy0);
            x1 = x1.min(sx1);
            y1 = y1.min(sy1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some([x0, y0, x1, y1])
    }
}

#[inline]
fn sample_sprite_color(
    texture: Option<&TextureImage>,
    u: f32,
    v: f32,
    tint: [f32; 4],
    bilinear: bool,
    grayscale: bool,
) -> [f32; 4] {
    let diffuse = match texture {
        Some(tex) => {
            if bilinear {
                tex.sample_bilinear(u, v)
            } else {
                tex.sample_nearest(u, v)
            }
        }
        None => [1.0, 1.0, 1.0, 1.0],
    };
    apply_sprite_material_tint(diffuse, tint, grayscale)
}

/// Sample a glyph bitmap (`is_rgba` = RGBA8 or 1-channel alpha) with nearest or bilinear filtering.
fn sample_glyph_color(cmd: &GlyphQuadCmd, u: f32, v: f32, effective_color: [f32; 4]) -> [f32; 4] {
    let w = cmd.glyph_w;
    let h = cmd.glyph_h;
    if w == 0 || h == 0 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    const INV_255: f32 = 1.0_f32 / 255.0_f32;

    if cmd.is_rgba {
        let fetch = |x: i64, y: i64| -> [f32; 4] {
            let cx = x.clamp(0, (w - 1) as i64) as usize;
            let cy = y.clamp(0, (h - 1) as i64) as usize;
            let idx = (cy * (w as usize) + cx) * 4;
            [
                (cmd.pixels[idx] as f32) * INV_255,
                (cmd.pixels[idx + 1] as f32) * INV_255,
                (cmd.pixels[idx + 2] as f32) * INV_255,
                (cmd.pixels[idx + 3] as f32) * INV_255,
            ]
        };
        let tex = if cmd.bilinear {
            let tx = u * (w as f32) - 0.5_f32;
            let ty = v * (h as f32) - 0.5_f32;
            let x0 = tx.floor() as i64;
            let y0 = ty.floor() as i64;
            let fx = tx - (x0 as f32);
            let fy = ty - (y0 as f32);
            let c00 = fetch(x0, y0);
            let c10 = fetch(x0 + 1, y0);
            let c01 = fetch(x0, y0 + 1);
            let c11 = fetch(x0 + 1, y0 + 1);
            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;
            [
                c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11,
                c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11,
                c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11,
                c00[3] * w00 + c10[3] * w10 + c01[3] * w01 + c11[3] * w11,
            ]
        } else {
            let tx = (u * (w as f32)).floor() as i64;
            let ty = (v * (h as f32)).floor() as i64;
            fetch(tx, ty)
        };
        [
            (tex[0] * effective_color[0]).clamp(0.0, 1.0),
            (tex[1] * effective_color[1]).clamp(0.0, 1.0),
            (tex[2] * effective_color[2]).clamp(0.0, 1.0),
            (tex[3] * effective_color[3]).clamp(0.0, 1.0),
        ]
    } else {
        let fetch_a = |x: i64, y: i64| -> f32 {
            let cx = x.clamp(0, (w - 1) as i64) as usize;
            let cy = y.clamp(0, (h - 1) as i64) as usize;
            (cmd.pixels[cy * (w as usize) + cx] as f32) * INV_255
        };
        let a = if cmd.bilinear {
            let tx = u * (w as f32) - 0.5_f32;
            let ty = v * (h as f32) - 0.5_f32;
            let x0 = tx.floor() as i64;
            let y0 = ty.floor() as i64;
            let fx = tx - (x0 as f32);
            let fy = ty - (y0 as f32);
            let a00 = fetch_a(x0, y0);
            let a10 = fetch_a(x0 + 1, y0);
            let a01 = fetch_a(x0, y0 + 1);
            let a11 = fetch_a(x0 + 1, y0 + 1);
            a00 * (1.0 - fx) * (1.0 - fy)
                + a10 * fx * (1.0 - fy)
                + a01 * (1.0 - fx) * fy
                + a11 * fx * fy
        } else {
            let tx = (u * (w as f32)).floor() as i64;
            let ty = (v * (h as f32)).floor() as i64;
            fetch_a(tx, ty)
        };
        [
            effective_color[0].clamp(0.0, 1.0),
            effective_color[1].clamp(0.0, 1.0),
            effective_color[2].clamp(0.0, 1.0),
            (a * effective_color[3]).clamp(0.0, 1.0),
        ]
    }
}

fn glyph_phys_verts(cmd: &GlyphQuadCmd, gui_data: &GuiData) -> [PhysVert; 4] {
    let gs = gui_data.gui_scale;
    let x = cmd.pos[0];
    let y = cmd.pos[1];
    let w = cmd.size[0];
    let h = cmd.size[1];
    let s = cmd.italic_shear_px;
    let [u0, v0, u1, v1] = cmd.local_uv;
    // Exact `spec_04` §5.2 italic vertex shear:
    // TL = (x + s, y), TR = (x + w + s, y), BR = (x + w - s, y + h), BL = (x - s, y + h)
    [
        PhysVert {
            x: (x + s) * gs,
            y: y * gs,
            u: u0,
            v: v0,
        },
        PhysVert {
            x: (x + w + s) * gs,
            y: y * gs,
            u: u1,
            v: v0,
        },
        PhysVert {
            x: (x + w - s) * gs,
            y: (y + h) * gs,
            u: u1,
            v: v1,
        },
        PhysVert {
            x: (x - s) * gs,
            y: (y + h) * gs,
            u: u0,
            v: v1,
        },
    ]
}

fn rasterize_placeholder(
    fb: &mut BandTarget<'_>,
    cmd: &PlaceholderDrawCmd,
    gui_data: &GuiData,
    clip: [i32; 4],
) {
    let Some(tint) = cmd.debug_tint else {
        return;
    };
    if cmd.size[0] <= 0.0 || cmd.size[1] <= 0.0 || tint[3] <= 0.0 {
        return;
    }
    let gs = gui_data.gui_scale;
    let x0 = cmd.pos[0] * gs;
    let y0 = cmd.pos[1] * gs;
    let x1 = (cmd.pos[0] + cmd.size[0]) * gs;
    let y1 = (cmd.pos[1] + cmd.size[1]) * gs;

    let raw_px_start = ((x0 - 0.5_f32).ceil() as i32).max(0);
    let raw_px_end = ((x1 - 0.5_f32).ceil() as i32).min(fb.width as i32);
    let raw_py_start = (y0 - 0.5_f32).ceil() as i32;
    let raw_py_end = (y1 - 0.5_f32).ceil() as i32;

    let px_start = raw_px_start.max(clip[0]);
    let px_end = raw_px_end.min(clip[2]);
    let py_start = raw_py_start.max(clip[1]);
    let py_end = raw_py_end.min(clip[3]);
    if px_start >= px_end || py_start >= py_end {
        return;
    }

    let border_tint = [tint[0], tint[1], tint[2], (tint[3] * 2.0).min(1.0)];
    for py in py_start..py_end {
        for px in px_start..px_end {
            let is_border = px == raw_px_start
                || px == raw_px_end - 1
                || py == raw_py_start
                || py == raw_py_end - 1;
            let c = if is_border { border_tint } else { tint };
            fb.blend_pixel(px, py, c);
        }
    }
}

/// Compute effective physical clip rectangle `[x0, y0, x1, y1]` combining framebuffer bounds,
/// batch scissor, per-command scissor, and an optional global dirty-region scissor.
fn resolve_clip_bounds_in_region(
    fb_w: u32,
    fb_h: u32,
    gui_data: &GuiData,
    batch_scissor: Option<[f32; 4]>,
    cmd_scissor: Option<[f32; 4]>,
    region_clip: Option<[i32; 4]>,
) -> Option<[i32; 4]> {
    let mut clip = resolve_clip_bounds(fb_w, fb_h, gui_data, batch_scissor, cmd_scissor)?;
    if let Some(rc) = region_clip {
        clip[0] = clip[0].max(rc[0]);
        clip[1] = clip[1].max(rc[1]);
        clip[2] = clip[2].min(rc[2]);
        clip[3] = clip[3].min(rc[3]);
        if clip[2] <= clip[0] || clip[3] <= clip[1] {
            return None;
        }
    }
    Some(clip)
}

/// Flattened visible draw command used for exact command-level dirty-rect diffing.
enum FlatCmd<'a> {
    Sprite {
        cmd: &'a SpriteDrawCmd,
        eff_color: [f32; 4],
        clip: [i32; 4],
    },
    Placeholder {
        cmd: &'a PlaceholderDrawCmd,
        clip: [i32; 4],
    },
    Glyph {
        cmd: &'a GlyphQuadCmd,
        eff_color: [f32; 4],
        clip: [i32; 4],
    },
}

fn flatten_batches<'a>(
    batches: &'a [RenderBatch],
    gui_data: &GuiData,
    fb_w: u32,
    fb_h: u32,
) -> Vec<FlatCmd<'a>> {
    let mut out = Vec::new();
    for batch in batches {
        if batch.is_empty() || batch.is_degenerate_scissor() || batch.alpha <= 0.0_f32 {
            continue;
        }
        for cmd in &batch.sprites {
            let eff_color = [
                cmd.color[0] * batch.tint_color[0],
                cmd.color[1] * batch.tint_color[1],
                cmd.color[2] * batch.tint_color[2],
                cmd.color[3] * batch.tint_color[3] * batch.alpha,
            ];
            if eff_color[3] <= 0.0_f32
                || cmd.size[0] <= 0.0
                || cmd.size[1] <= 0.0
                || (cmd.clip_direction != ClipDirection::None && cmd.clip_ratio >= 1.0_f32)
            {
                continue;
            }
            let Some(clip) =
                resolve_clip_bounds(fb_w, fb_h, gui_data, batch.scissor, cmd.scissor)
            else {
                continue;
            };
            out.push(FlatCmd::Sprite {
                cmd,
                eff_color,
                clip,
            });
        }
        for ph in &batch.placeholders {
            let Some(tint) = ph.debug_tint else {
                continue;
            };
            if ph.size[0] <= 0.0 || ph.size[1] <= 0.0 || tint[3] <= 0.0_f32 {
                continue;
            }
            let Some(clip) =
                resolve_clip_bounds(fb_w, fb_h, gui_data, batch.scissor, ph.scissor)
            else {
                continue;
            };
            out.push(FlatCmd::Placeholder { cmd: ph, clip });
        }
        for cmd in &batch.glyphs {
            let eff_color = [
                cmd.color[0],
                cmd.color[1],
                cmd.color[2],
                cmd.color[3] * batch.alpha,
            ];
            if eff_color[3] <= 0.0_f32
                || cmd.size[0] <= 0.0
                || cmd.size[1] <= 0.0
                || cmd.glyph_w == 0
                || cmd.glyph_h == 0
            {
                continue;
            }
            let expected_len = (cmd.glyph_w as usize)
                .saturating_mul(cmd.glyph_h as usize)
                .saturating_mul(if cmd.is_rgba { 4 } else { 1 });
            if cmd.pixels.len() < expected_len {
                continue;
            }
            let Some(clip) =
                resolve_clip_bounds(fb_w, fb_h, gui_data, batch.scissor, cmd.scissor)
            else {
                continue;
            };
            out.push(FlatCmd::Glyph {
                cmd,
                eff_color,
                clip,
            });
        }
    }
    out
}

#[inline]
fn flat_cmd_eq(a: &FlatCmd<'_>, b: &FlatCmd<'_>) -> bool {
    match (a, b) {
        (
            FlatCmd::Sprite {
                cmd: sa,
                eff_color: ca,
                clip: cla,
            },
            FlatCmd::Sprite {
                cmd: sb,
                eff_color: cb,
                clip: clb,
            },
        ) => {
            cla == clb
                && ca == cb
                && sa.pos == sb.pos
                && sa.size == sb.size
                && sa.texture_id == sb.texture_id
                && sa.uv == sb.uv
                && sa.uv_size == sb.uv_size
                && sa.material == sb.material
                && sa.nineslice == sb.nineslice
                && sa.clip_direction == sb.clip_direction
                && sa.clip_ratio == sb.clip_ratio
                && sa.clip_pixelperfect == sb.clip_pixelperfect
                && sa.fill == sb.fill
                && sa.keep_ratio == sb.keep_ratio
                && sa.tiled == sb.tiled
                && sa.tiled_scale == sb.tiled_scale
                && sa.pixel_perfect == sb.pixel_perfect
                && sa.color_corrected == sb.color_corrected
                && sa.rotate_angle_deg == sb.rotate_angle_deg
                && sa.rotate_pivot == sb.rotate_pivot
        }
        (
            FlatCmd::Placeholder {
                cmd: pa,
                clip: cla,
            },
            FlatCmd::Placeholder {
                cmd: pb,
                clip: clb,
            },
        ) => cla == clb && pa.pos == pb.pos && pa.size == pb.size && pa.debug_tint == pb.debug_tint,
        (
            FlatCmd::Glyph {
                cmd: ga,
                eff_color: ca,
                clip: cla,
            },
            FlatCmd::Glyph {
                cmd: gb,
                eff_color: cb,
                clip: clb,
            },
        ) => {
            cla == clb
                && ca == cb
                && ga.pos == gb.pos
                && ga.size == gb.size
                && ga.italic_shear_px == gb.italic_shear_px
                && ga.glyph_w == gb.glyph_w
                && ga.glyph_h == gb.glyph_h
                && ga.is_rgba == gb.is_rgba
                && ga.bilinear == gb.bilinear
                && ga.local_uv == gb.local_uv
                && ga.pixels == gb.pixels
        }
        _ => false,
    }
}

fn flat_cmd_phys_bbox(
    cmd: &FlatCmd<'_>,
    textures: &TextureStore,
    gui_data: &GuiData,
) -> Option<[i32; 4]> {
    let gs = gui_data.gui_scale;
    match cmd {
        FlatCmd::Sprite {
            cmd: sp, clip, ..
        } => {
            let tex = sp.texture_id.and_then(|id| textures.get(id));
            let quads = expand_sprite_quads(sp, tex, gui_data);
            if quads.is_empty() {
                return None;
            }
            let mut min_x = clip[2];
            let mut min_y = clip[3];
            let mut max_x = clip[0];
            let mut max_y = clip[1];
            for q in &quads {
                let (qx0, qy0, qx1, qy1) = if q.rot.is_none() {
                    (
                        ((q.x * gs - 0.5_f32).ceil() as i32).max(clip[0]),
                        ((q.y * gs - 0.5_f32).ceil() as i32).max(clip[1]),
                        (((q.x + q.w) * gs - 0.5_f32).ceil() as i32).min(clip[2]),
                        (((q.y + q.h) * gs - 0.5_f32).ceil() as i32).min(clip[3]),
                    )
                } else {
                    let v = submitted_quad_phys_verts(q, gui_data);
                    let min_xf = v[0].x.min(v[1].x).min(v[2].x).min(v[3].x);
                    let max_xf = v[0].x.max(v[1].x).max(v[2].x).max(v[3].x);
                    let min_yf = v[0].y.min(v[1].y).min(v[2].y).min(v[3].y);
                    let max_yf = v[0].y.max(v[1].y).max(v[2].y).max(v[3].y);
                    (
                        ((min_xf - 0.5_f32).ceil() as i32).max(clip[0]),
                        ((min_yf - 0.5_f32).ceil() as i32).max(clip[1]),
                        ((max_xf - 0.5_f32).ceil() as i32).min(clip[2]),
                        ((max_yf - 0.5_f32).ceil() as i32).min(clip[3]),
                    )
                };
                if qx0 < qx1 && qy0 < qy1 {
                    if qx0 < min_x {
                        min_x = qx0;
                    }
                    if qy0 < min_y {
                        min_y = qy0;
                    }
                    if qx1 > max_x {
                        max_x = qx1;
                    }
                    if qy1 > max_y {
                        max_y = qy1;
                    }
                }
            }
            if min_x < max_x && min_y < max_y {
                Some([min_x, min_y, max_x, max_y])
            } else {
                None
            }
        }
        FlatCmd::Placeholder { cmd: ph, clip } => {
            let x0 = ((ph.pos[0] * gs - 0.5_f32).ceil() as i32).max(clip[0]);
            let y0 = ((ph.pos[1] * gs - 0.5_f32).ceil() as i32).max(clip[1]);
            let x1 = (((ph.pos[0] + ph.size[0]) * gs - 0.5_f32).ceil() as i32).min(clip[2]);
            let y1 = (((ph.pos[1] + ph.size[1]) * gs - 0.5_f32).ceil() as i32).min(clip[3]);
            if x0 < x1 && y0 < y1 {
                Some([x0, y0, x1, y1])
            } else {
                None
            }
        }
        FlatCmd::Glyph {
            cmd: g, clip, ..
        } => {
            let (x0, y0, x1, y1) = if g.italic_shear_px == 0.0_f32 {
                (
                    ((g.pos[0] * gs - 0.5_f32).ceil() as i32).max(clip[0]),
                    ((g.pos[1] * gs - 0.5_f32).ceil() as i32).max(clip[1]),
                    (((g.pos[0] + g.size[0]) * gs - 0.5_f32).ceil() as i32).min(clip[2]),
                    (((g.pos[1] + g.size[1]) * gs - 0.5_f32).ceil() as i32).min(clip[3]),
                )
            } else {
                let v = glyph_phys_verts(g, gui_data);
                let min_xf = v[0].x.min(v[1].x).min(v[2].x).min(v[3].x);
                let max_xf = v[0].x.max(v[1].x).max(v[2].x).max(v[3].x);
                let min_yf = v[0].y.min(v[1].y).min(v[2].y).min(v[3].y);
                let max_yf = v[0].y.max(v[1].y).max(v[2].y).max(v[3].y);
                (
                    ((min_xf - 0.5_f32).ceil() as i32).max(clip[0]),
                    ((min_yf - 0.5_f32).ceil() as i32).max(clip[1]),
                    ((max_xf - 0.5_f32).ceil() as i32).min(clip[2]),
                    ((max_yf - 0.5_f32).ceil() as i32).min(clip[3]),
                )
            };
            if x0 < x1 && y0 < y1 {
                Some([x0, y0, x1, y1])
            } else {
                None
            }
        }
    }
}

/// Compute a conservative, bit-exact physical dirty rectangle `[rx, ry, rw, rh]` covering all
/// draw commands that changed, were added, or were removed between `old_dl` and `new_dl`.
///
/// Returns `None` when the two display lists produce bit-identical pixels.
pub fn compute_display_list_dirty_rect(
    old_dl: &DisplayList,
    new_dl: &DisplayList,
    textures: &TextureStore,
    gui_data: &GuiData,
) -> Option<[u32; 4]> {
    compute_batches_dirty_rect(&old_dl.batches, &new_dl.batches, textures, gui_data)
}

/// Compute a conservative, bit-exact physical dirty rectangle `[rx, ry, rw, rh]` between two
/// [`RenderBatch`] slices (used for both full display lists and incremental backdrop snapshots).
pub fn compute_batches_dirty_rect(
    old_batches: &[RenderBatch],
    new_batches: &[RenderBatch],
    textures: &TextureStore,
    gui_data: &GuiData,
) -> Option<[u32; 4]> {
    let fb_w = gui_data.phys_w;
    let fb_h = gui_data.phys_h;
    if fb_w == 0 || fb_h == 0 {
        return None;
    }
    // Zero-allocation fast path when both batch slices are structurally identical.
    if old_batches == new_batches {
        return None;
    }

    let old_cmds = flatten_batches(old_batches, gui_data, fb_w, fb_h);
    let new_cmds = flatten_batches(new_batches, gui_data, fb_w, fb_h);

    let old_len = old_cmds.len();
    let new_len = new_cmds.len();
    let min_len = old_len.min(new_len);

    // 1. Match identical prefix.
    let mut prefix = 0usize;
    while prefix < min_len && flat_cmd_eq(&old_cmds[prefix], &new_cmds[prefix]) {
        prefix += 1;
    }
    if prefix == old_len && prefix == new_len {
        return None;
    }

    // 2. Match identical suffix without overlapping prefix.
    let mut suffix = 0usize;
    let max_suffix = min_len - prefix;
    while suffix < max_suffix
        && flat_cmd_eq(
            &old_cmds[old_len - 1 - suffix],
            &new_cmds[new_len - 1 - suffix],
        )
    {
        suffix += 1;
    }

    let old_mid = &old_cmds[prefix..(old_len - suffix)];
    let new_mid = &new_cmds[prefix..(new_len - suffix)];

    let mut min_x = fb_w as i32;
    let mut min_y = fb_h as i32;
    let mut max_x = 0_i32;
    let mut max_y = 0_i32;

    let mut union_cmd = |c: &FlatCmd<'_>| {
        if let Some([x0, y0, x1, y1]) = flat_cmd_phys_bbox(c, textures, gui_data) {
            if x0 < min_x {
                min_x = x0;
            }
            if y0 < min_y {
                min_y = y0;
            }
            if x1 > max_x {
                max_x = x1;
            }
            if y1 > max_y {
                max_y = y1;
            }
        }
    };

    if old_mid.len() == new_mid.len() {
        // Equal-length middle slice: matched indices form a strictly increasing common
        // subsequence, so only differing indices can change any framebuffer pixel.
        for k in 0..old_mid.len() {
            if !flat_cmd_eq(&old_mid[k], &new_mid[k]) {
                union_cmd(&old_mid[k]);
                union_cmd(&new_mid[k]);
            }
        }
    } else {
        // Different-length middle slice: greedy bounded-lookahead common-subsequence match
        // (every skipped pair has strictly increasing (i, j) with identical commands; every
        // unmatched command from BOTH slices is unioned conservatively).
        const LOOKAHEAD: usize = 32;
        let mut i = 0usize;
        let mut j = 0usize;
        while i < old_mid.len() && j < new_mid.len() {
            if flat_cmd_eq(&old_mid[i], &new_mid[j]) {
                i += 1;
                j += 1;
                continue;
            }
            let mut synced = false;
            for d in 1..=LOOKAHEAD {
                if i + d < old_mid.len() && flat_cmd_eq(&old_mid[i + d], &new_mid[j]) {
                    for c in &old_mid[i..i + d] {
                        union_cmd(c);
                    }
                    i += d;
                    synced = true;
                    break;
                }
                if j + d < new_mid.len() && flat_cmd_eq(&old_mid[i], &new_mid[j + d]) {
                    for c in &new_mid[j..j + d] {
                        union_cmd(c);
                    }
                    j += d;
                    synced = true;
                    break;
                }
            }
            if !synced {
                union_cmd(&old_mid[i]);
                union_cmd(&new_mid[j]);
                i += 1;
                j += 1;
            }
        }
        for c in &old_mid[i..] {
            union_cmd(c);
        }
        for c in &new_mid[j..] {
            union_cmd(c);
        }
    }

    if min_x >= max_x || min_y >= max_y {
        return None;
    }

    // Pad by 1px on all sides for safety, clamped to screen bounds.
    let rx0 = (min_x - 1).max(0) as u32;
    let ry0 = (min_y - 1).max(0) as u32;
    let rx1 = (max_x + 1).min(fb_w as i32) as u32;
    let ry1 = (max_y + 1).min(fb_h as i32) as u32;
    if rx1 <= rx0 || ry1 <= ry0 {
        None
    } else {
        Some([rx0, ry0, rx1 - rx0, ry1 - ry0])
    }
}

/// Pre-expanded sprite entry so horizontal band workers skip per-band quad expansion.
struct PreparedSprite<'a> {
    tex: Option<&'a TextureImage>,
    /// If `Some(rgba)`, every texel of `tex` (or lack of `tex`) evaluates to this exact solid
    /// tinted RGBA color, bypassing per-pixel texture sampling completely!
    uniform_solid: Option<[f32; 4]>,
    eff_color: [f32; 4],
    bilinear: bool,
    grayscale: bool,
    clip: [i32; 4],
    quads: Vec<SubmittedQuad>,
    min_y: i32,
    max_y: i32,
}

struct PreparedBatch<'a> {
    sprites: Vec<PreparedSprite<'a>>,
    placeholders: Vec<(&'a PlaceholderDrawCmd, [i32; 4])>,
    glyphs: Vec<(&'a GlyphQuadCmd, [f32; 4], [i32; 4], i32, i32)>,
}

fn prepare_batches<'a>(
    batches: &'a [RenderBatch],
    textures: &'a TextureStore,
    gui_data: &GuiData,
    fb_w: u32,
    fb_h: u32,
    region_clip: Option<[i32; 4]>,
) -> Vec<PreparedBatch<'a>> {
    let gs = gui_data.gui_scale;
    let mut out = Vec::with_capacity(batches.len());

    for batch in batches {
        if batch.is_empty() || batch.is_degenerate_scissor() || batch.alpha <= 0.0_f32 {
            continue;
        }
        let mut pb = PreparedBatch {
            sprites: Vec::with_capacity(batch.sprites.len()),
            placeholders: Vec::new(),
            glyphs: Vec::new(),
        };

        for cmd in &batch.sprites {
            let eff_color = [
                cmd.color[0] * batch.tint_color[0],
                cmd.color[1] * batch.tint_color[1],
                cmd.color[2] * batch.tint_color[2],
                cmd.color[3] * batch.tint_color[3] * batch.alpha,
            ];
            if eff_color[3] <= 0.0_f32 {
                continue;
            }
            let Some(clip) = resolve_clip_bounds_in_region(
                fb_w,
                fb_h,
                gui_data,
                batch.scissor,
                cmd.scissor,
                region_clip,
            ) else {
                continue;
            };
            let tex = cmd.texture_id.and_then(|id| textures.get(id));
            let grayscale = cmd.material.is_grayscale();
            let uniform_solid = match tex {
                None => Some(apply_sprite_material_tint(
                    [1.0, 1.0, 1.0, 1.0],
                    eff_color,
                    grayscale,
                )),
                Some(t) => t.uniform_rgba.map(|px| {
                    const INV_255: f32 = 1.0_f32 / 255.0_f32;
                    apply_sprite_material_tint(
                        [
                            (px[0] as f32) * INV_255,
                            (px[1] as f32) * INV_255,
                            (px[2] as f32) * INV_255,
                            (px[3] as f32) * INV_255,
                        ],
                        eff_color,
                        grayscale,
                    )
                }),
            };
            // Skip fully transparent uniform sprites (e.g. OreTouchShield `transparent` textures).
            if let Some(solid) = uniform_solid {
                if solid[3] <= 0.0_f32 {
                    continue;
                }
            }
            // Fast conservative reject before quad expansion when rasterizing a sub-region.
            if region_clip.is_some()
                && (!cmd.rotate_angle_deg.is_finite() || cmd.rotate_angle_deg == 0.0_f32)
            {
                let (pad_x, pad_y) = match cmd.nineslice {
                    NineSliceMode::None => (0.0_f32, 0.0_f32),
                    NineSliceMode::Bedrock { slices_ltrb, .. } => (
                        slices_ltrb[0].max(slices_ltrb[2]).max(0.0_f32),
                        slices_ltrb[1].max(slices_ltrb[3]).max(0.0_f32),
                    ),
                    NineSliceMode::NetEaseOld {
                        top,
                        bottom,
                        left,
                        right,
                    } => {
                        let scale_m = 1.0_f32.max(gui_data.inv_gui_scale);
                        (
                            left.max(right).max(0.0_f32) * scale_m,
                            top.max(bottom).max(0.0_f32) * scale_m,
                        )
                    }
                };
                let est_x0 = ((cmd.pos[0] - pad_x) * gs).floor() as i32 - 2;
                let est_y0 = ((cmd.pos[1] - pad_y) * gs).floor() as i32 - 2;
                let est_x1 = ((cmd.pos[0] + cmd.size[0] + pad_x) * gs).ceil() as i32 + 2;
                let est_y1 = ((cmd.pos[1] + cmd.size[1] + pad_y) * gs).ceil() as i32 + 2;
                if est_x1 <= clip[0] || est_x0 >= clip[2] || est_y1 <= clip[1] || est_y0 >= clip[3]
                {
                    continue;
                }
            }
            let quads = expand_sprite_quads(cmd, tex, gui_data);
            if quads.is_empty() {
                continue;
            }
            let mut min_x = clip[2];
            let mut max_x = clip[0];
            let mut min_y = clip[3];
            let mut max_y = clip[1];
            for q in &quads {
                if q.rot.is_none() {
                    let x0 = ((q.x * gs - 0.5_f32).ceil() as i32).max(clip[0]);
                    let x1 = (((q.x + q.w) * gs - 0.5_f32).ceil() as i32).min(clip[2]);
                    let y0 = ((q.y * gs - 0.5_f32).ceil() as i32).max(clip[1]);
                    let y1 = (((q.y + q.h) * gs - 0.5_f32).ceil() as i32).min(clip[3]);
                    if x0 < x1 && y0 < y1 {
                        if x0 < min_x {
                            min_x = x0;
                        }
                        if x1 > max_x {
                            max_x = x1;
                        }
                        if y0 < min_y {
                            min_y = y0;
                        }
                        if y1 > max_y {
                            max_y = y1;
                        }
                    }
                } else {
                    let v = submitted_quad_phys_verts(q, gui_data);
                    let min_xf = v[0].x.min(v[1].x).min(v[2].x).min(v[3].x);
                    let max_xf = v[0].x.max(v[1].x).max(v[2].x).max(v[3].x);
                    let min_yf = v[0].y.min(v[1].y).min(v[2].y).min(v[3].y);
                    let max_yf = v[0].y.max(v[1].y).max(v[2].y).max(v[3].y);
                    let x0 = ((min_xf - 0.5_f32).ceil() as i32).max(clip[0]);
                    let x1 = ((max_xf - 0.5_f32).ceil() as i32).min(clip[2]);
                    let y0 = ((min_yf - 0.5_f32).ceil() as i32).max(clip[1]);
                    let y1 = ((max_yf - 0.5_f32).ceil() as i32).min(clip[3]);
                    if x0 < x1 && y0 < y1 {
                        if x0 < min_x {
                            min_x = x0;
                        }
                        if x1 > max_x {
                            max_x = x1;
                        }
                        if y0 < min_y {
                            min_y = y0;
                        }
                        if y1 > max_y {
                            max_y = y1;
                        }
                    }
                }
            }
            if min_x >= max_x || min_y >= max_y {
                continue;
            }
            pb.sprites.push(PreparedSprite {
                tex,
                uniform_solid,
                eff_color,
                bilinear: cmd.material.is_bilinear(),
                grayscale,
                clip,
                quads,
                min_y,
                max_y,
            });
        }

        for ph in &batch.placeholders {
            let Some(tint) = ph.debug_tint else {
                continue;
            };
            if ph.size[0] <= 0.0 || ph.size[1] <= 0.0 || tint[3] <= 0.0_f32 {
                continue;
            }
            if let Some(clip) = resolve_clip_bounds_in_region(
                fb_w,
                fb_h,
                gui_data,
                batch.scissor,
                ph.scissor,
                region_clip,
            ) {
                let x0 = ((ph.pos[0] * gs - 0.5_f32).ceil() as i32).max(clip[0]);
                let y0 = ((ph.pos[1] * gs - 0.5_f32).ceil() as i32).max(clip[1]);
                let x1 = (((ph.pos[0] + ph.size[0]) * gs - 0.5_f32).ceil() as i32).min(clip[2]);
                let y1 = (((ph.pos[1] + ph.size[1]) * gs - 0.5_f32).ceil() as i32).min(clip[3]);
                if x0 < x1 && y0 < y1 {
                    pb.placeholders.push((ph, clip));
                }
            }
        }

        for cmd in &batch.glyphs {
            let eff_color = [
                cmd.color[0],
                cmd.color[1],
                cmd.color[2],
                cmd.color[3] * batch.alpha,
            ];
            if eff_color[3] <= 0.0_f32
                || cmd.size[0] <= 0.0
                || cmd.size[1] <= 0.0
                || cmd.glyph_w == 0
                || cmd.glyph_h == 0
            {
                continue;
            }
            let expected_len = (cmd.glyph_w as usize)
                .saturating_mul(cmd.glyph_h as usize)
                .saturating_mul(if cmd.is_rgba { 4 } else { 1 });
            if cmd.pixels.len() < expected_len {
                continue;
            }
            let Some(clip) = resolve_clip_bounds_in_region(
                fb_w,
                fb_h,
                gui_data,
                batch.scissor,
                cmd.scissor,
                region_clip,
            ) else {
                continue;
            };
            let shear = cmd.italic_shear_px.abs();
            let min_x = (((cmd.pos[0] - shear) * gs - 0.5_f32).ceil() as i32).max(clip[0]);
            let max_x =
                (((cmd.pos[0] + cmd.size[0] + shear) * gs - 0.5_f32).ceil() as i32).min(clip[2]);
            let min_y = ((cmd.pos[1] * gs - 0.5_f32).ceil() as i32).max(clip[1]);
            let max_y = (((cmd.pos[1] + cmd.size[1]) * gs - 0.5_f32).ceil() as i32).min(clip[3]);
            if min_x >= max_x || min_y >= max_y {
                continue;
            }
            pb.glyphs.push((cmd, eff_color, clip, min_y, max_y));
        }

        if !pb.sprites.is_empty() || !pb.placeholders.is_empty() || !pb.glyphs.is_empty() {
            out.push(pb);
        }
    }
    out
}

fn rasterize_prepared_band(
    batches: &[PreparedBatch<'_>],
    gui_data: &GuiData,
    target: &mut BandTarget<'_>,
) {
    let gs = gui_data.gui_scale;
    let band_y0 = target.y_offset;
    let band_y1 = target.y_end;

    for batch in batches {
        // Queue 1: Sprites
        for sp in &batch.sprites {
            if sp.max_y <= band_y0 || sp.min_y >= band_y1 {
                continue;
            }
            let clip = [
                sp.clip[0],
                sp.clip[1].max(band_y0),
                sp.clip[2],
                sp.clip[3].min(band_y1),
            ];
            if clip[1] >= clip[3] {
                continue;
            }
            if let Some(solid) = sp.uniform_solid {
                for q in &sp.quads {
                    if q.rot.is_none() {
                        let x0 = q.x * gs;
                        let y0 = q.y * gs;
                        let x1 = (q.x + q.w) * gs;
                        let y1 = (q.y + q.h) * gs;
                        if x1 > x0 && y1 > y0 {
                            let px_start = ((x0 - 0.5_f32).ceil() as i32).max(clip[0]);
                            let px_end = ((x1 - 0.5_f32).ceil() as i32).min(clip[2]);
                            let py_start = ((y0 - 0.5_f32).ceil() as i32).max(clip[1]);
                            let py_end = ((y1 - 0.5_f32).ceil() as i32).min(clip[3]);
                            if px_start < px_end && py_start < py_end {
                                target.fill_solid_rect(px_start, px_end, py_start, py_end, solid);
                            }
                        }
                    } else {
                        let verts = submitted_quad_phys_verts(q, gui_data);
                        rasterize_convex_quad(target, verts, clip, |_, _| solid);
                    }
                }
            } else {
                for q in &sp.quads {
                    if q.rot.is_none() {
                        let y0 = q.y * gs;
                        let y1 = (q.y + q.h) * gs;
                        if (((y1 - 0.5_f32).ceil() as i32) <= clip[1])
                            || (((y0 - 0.5_f32).ceil() as i32) >= clip[3])
                        {
                            continue;
                        }
                        if !sp.bilinear {
                            if let Some(tex) = sp.tex {
                                rasterize_aligned_nearest_sprite(
                                    target,
                                    tex,
                                    q.x * gs,
                                    y0,
                                    (q.x + q.w) * gs,
                                    y1,
                                    q.u0,
                                    q.v0,
                                    q.u1,
                                    q.v1,
                                    clip,
                                    sp.eff_color,
                                    sp.grayscale,
                                );
                                continue;
                            }
                        }
                        rasterize_aligned_quad(
                            target,
                            q.x * gs,
                            y0,
                            (q.x + q.w) * gs,
                            y1,
                            q.u0,
                            q.v0,
                            q.u1,
                            q.v1,
                            clip,
                            |u, v| {
                                sample_sprite_color(
                                    sp.tex,
                                    u,
                                    v,
                                    sp.eff_color,
                                    sp.bilinear,
                                    sp.grayscale,
                                )
                            },
                        );
                    } else {
                        let verts = submitted_quad_phys_verts(q, gui_data);
                        rasterize_convex_quad(target, verts, clip, |u, v| {
                            sample_sprite_color(
                                sp.tex,
                                u,
                                v,
                                sp.eff_color,
                                sp.bilinear,
                                sp.grayscale,
                            )
                        });
                    }
                }
            }
        }

        // Queue 2: CustomRender Placeholders
        for &(ph, base_clip) in &batch.placeholders {
            let clip = [
                base_clip[0],
                base_clip[1].max(band_y0),
                base_clip[2],
                base_clip[3].min(band_y1),
            ];
            if clip[1] < clip[3] {
                rasterize_placeholder(target, ph, gui_data, clip);
            }
        }

        // Queue 3: Text Glyphs
        for &(cmd, eff_color, base_clip, min_y, max_y) in &batch.glyphs {
            if max_y <= band_y0 || min_y >= band_y1 {
                continue;
            }
            let clip = [
                base_clip[0],
                base_clip[1].max(band_y0),
                base_clip[2],
                base_clip[3].min(band_y1),
            ];
            if clip[1] >= clip[3] {
                continue;
            }
            if cmd.italic_shear_px == 0.0_f32 {
                let [u0, v0, u1, v1] = cmd.local_uv;
                rasterize_aligned_quad(
                    target,
                    cmd.pos[0] * gs,
                    cmd.pos[1] * gs,
                    (cmd.pos[0] + cmd.size[0]) * gs,
                    (cmd.pos[1] + cmd.size[1]) * gs,
                    u0,
                    v0,
                    u1,
                    v1,
                    clip,
                    |u, v| sample_glyph_color(cmd, u, v, eff_color),
                );
            } else {
                let verts = glyph_phys_verts(cmd, gui_data);
                rasterize_convex_quad(target, verts, clip, |u, v| {
                    sample_glyph_color(cmd, u, v, eff_color)
                });
            }
        }
    }
}

/// Check whether a `DisplayList` contains any visible command at `layer >= layer_threshold`.
pub fn display_list_has_overlay(display_list: &DisplayList, layer_threshold: i32) -> bool {
    for batch in &display_list.batches {
        if batch.is_empty() || batch.is_degenerate_scissor() || batch.alpha <= 0.0_f32 {
            continue;
        }
        if batch.sprites.iter().any(|s| s.layer >= layer_threshold)
            || batch
                .placeholders
                .iter()
                .any(|p| p.layer >= layer_threshold)
            || batch.glyphs.iter().any(|g| g.layer >= layer_threshold)
        {
            return true;
        }
    }
    false
}

/// Find a clean batch split index `split_idx` such that every non-empty batch in
/// `batches[..split_idx]` contains ONLY commands with `layer < layer_threshold` and every
/// non-empty batch in `batches[split_idx..]` contains ONLY commands with `layer >= layer_threshold`.
///
/// Returns `None` if there are no overlay commands, no backdrop commands, or if low/high layers
/// are interleaved across or within batches (guaranteeing 100% paint-order safety).
pub fn find_overlay_batch_split(batches: &[RenderBatch], layer_threshold: i32) -> Option<usize> {
    let mut split_idx: Option<usize> = None;
    let mut has_any_low = false;

    for (i, batch) in batches.iter().enumerate() {
        if batch.is_empty() || batch.is_degenerate_scissor() || batch.alpha <= 0.0_f32 {
            continue;
        }
        let mut batch_low = false;
        let mut batch_high = false;
        for s in &batch.sprites {
            if s.layer >= layer_threshold {
                batch_high = true;
            } else {
                batch_low = true;
            }
            if batch_low && batch_high {
                return None;
            }
        }
        for p in &batch.placeholders {
            if p.layer >= layer_threshold {
                batch_high = true;
            } else {
                batch_low = true;
            }
            if batch_low && batch_high {
                return None;
            }
        }
        for g in &batch.glyphs {
            if g.layer >= layer_threshold {
                batch_high = true;
            } else {
                batch_low = true;
            }
            if batch_low && batch_high {
                return None;
            }
        }

        if split_idx.is_none() {
            if batch_high {
                split_idx = Some(i);
            } else if batch_low {
                has_any_low = true;
            }
        } else if batch_low {
            // Interleaved low-layer batch after an overlay batch -> cannot split safely.
            return None;
        }
    }

    match split_idx {
        Some(idx) if has_any_low && idx > 0 => Some(idx),
        _ => None,
    }
}

/// Rasterize an arbitrary slice of [`RenderBatch`]es into an existing [`Framebuffer`].
///
/// Used by the layer-split backdrop snapshot cache to rasterize the `layer < 500` prefix and
/// `layer >= 500` overlay suffix independently with zero `DisplayList` cloning.
pub fn rasterize_batches_into(
    batches: &[RenderBatch],
    textures: &TextureStore,
    gui_data: &GuiData,
    fb: &mut Framebuffer,
) {
    rasterize_batches_into_region_inner(batches, textures, gui_data, fb, None);
}

/// Rasterize only the physical sub-rectangle `region = [rx, ry, rw, rh]` of an arbitrary slice
/// of [`RenderBatch`]es into an existing [`Framebuffer`].
pub fn rasterize_batches_into_region(
    batches: &[RenderBatch],
    textures: &TextureStore,
    gui_data: &GuiData,
    fb: &mut Framebuffer,
    region: [u32; 4],
) {
    if fb.width == 0 || fb.height == 0 {
        return;
    }
    let rx0 = region[0].min(fb.width) as i32;
    let ry0 = region[1].min(fb.height) as i32;
    let rx1 = region[0].saturating_add(region[2]).min(fb.width) as i32;
    let ry1 = region[1].saturating_add(region[3]).min(fb.height) as i32;
    if rx0 >= rx1 || ry0 >= ry1 {
        return;
    }
    rasterize_batches_into_region_inner(
        batches,
        textures,
        gui_data,
        fb,
        Some([rx0, ry0, rx1, ry1]),
    );
}

/// Rasterize an entire [`DisplayList`] into a freshly allocated opaque-black [`Framebuffer`].
pub fn rasterize(
    display_list: &DisplayList,
    textures: &TextureStore,
    gui_data: &GuiData,
) -> Framebuffer {
    let mut fb = Framebuffer::new(gui_data.phys_w, gui_data.phys_h);
    rasterize_into(display_list, textures, gui_data, &mut fb);
    fb
}

/// Rasterize an entire [`DisplayList`] into an existing [`Framebuffer`].
///
/// Executes each non-degenerate `RenderBatch` in exact Bedrock queue order:
/// Queue 1 (`sprites`) -> Queue 2 (`placeholders`) -> Queue 3 (`glyphs`).
pub fn rasterize_into(
    display_list: &DisplayList,
    textures: &TextureStore,
    gui_data: &GuiData,
    fb: &mut Framebuffer,
) {
    rasterize_batches_into_region_inner(&display_list.batches, textures, gui_data, fb, None);
}

/// Rasterize only the physical sub-rectangle `region = [rx, ry, rw, rh]` of [`DisplayList`]
/// directly into an existing [`Framebuffer`], producing bit-exact pixels inside `region`
/// while leaving all pixels outside `region` untouched.
///
/// Callers should clear `region` (e.g., via [`Framebuffer::clear_region`]) beforehand.
pub fn rasterize_into_region(
    display_list: &DisplayList,
    textures: &TextureStore,
    gui_data: &GuiData,
    fb: &mut Framebuffer,
    region: [u32; 4],
) {
    if fb.width == 0 || fb.height == 0 {
        return;
    }
    let rx0 = region[0].min(fb.width) as i32;
    let ry0 = region[1].min(fb.height) as i32;
    let rx1 = region[0].saturating_add(region[2]).min(fb.width) as i32;
    let ry1 = region[1].saturating_add(region[3]).min(fb.height) as i32;
    if rx0 >= rx1 || ry0 >= ry1 {
        return;
    }
    rasterize_batches_into_region_inner(
        &display_list.batches,
        textures,
        gui_data,
        fb,
        Some([rx0, ry0, rx1, ry1]),
    );
}

fn rasterize_batches_into_region_inner(
    batches: &[RenderBatch],
    textures: &TextureStore,
    gui_data: &GuiData,
    fb: &mut Framebuffer,
    region_clip: Option<[i32; 4]>,
) {
    if fb.width == 0 || fb.height == 0 || batches.is_empty() {
        return;
    }
    let (ry0, ry1, rw, rh) = match region_clip {
        Some([rx0, ry0, rx1, ry1]) => (ry0, ry1, (rx1 - rx0) as usize, (ry1 - ry0) as usize),
        None => (0_i32, fb.height as i32, fb.width as usize, fb.height as usize),
    };
    if rw == 0 || rh == 0 {
        return;
    }

    let prepared = prepare_batches(batches, textures, gui_data, fb.width, fb.height, region_clip);
    if prepared.is_empty() {
        return;
    }

    let region_pixels = rw.saturating_mul(rh);
    let num_threads = if rh >= 256 && region_pixels >= 120_000 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(4)
            .min(rh)
    } else {
        1
    };

    let row_stride = (fb.width as usize) * 4;
    let y_byte_start = (ry0 as usize) * row_stride;
    let y_byte_end = (ry1 as usize) * row_stride;
    let region_rows_slice = &mut fb.pixels[y_byte_start..y_byte_end];

    if num_threads <= 1 {
        let mut target = BandTarget {
            pixels: region_rows_slice,
            width: fb.width,
            y_offset: ry0,
            y_end: ry1,
        };
        rasterize_prepared_band(&prepared, gui_data, &mut target);
        return;
    }

    let band_rows = rh.div_ceil(num_threads).max(1);
    let band_bytes = band_rows * row_stride;
    let width = fb.width;
    let prepared_ref = &prepared;

    std::thread::scope(|s| {
        for (band_idx, chunk) in region_rows_slice.chunks_mut(band_bytes).enumerate() {
            let y_offset = ry0 + (band_idx * band_rows) as i32;
            let rows_in_chunk = (chunk.len() / row_stride) as i32;
            let y_end = y_offset + rows_in_chunk;
            s.spawn(move || {
                let mut target = BandTarget {
                    pixels: chunk,
                    width,
                    y_offset,
                    y_end,
                };
                rasterize_prepared_band(prepared_ref, gui_data, &mut target);
            });
        }
    });
}

/// Report every sprite, placeholder, and glyph command whose transformed quad and scissor cover
/// physical pixel `(x, y)` in exact paint order.
pub fn explain_pixel(
    display_list: &DisplayList,
    textures: &TextureStore,
    gui_data: &GuiData,
    x: u32,
    y: u32,
) -> Vec<PixelHit> {
    let mut hits = Vec::new();
    if x >= gui_data.phys_w || y >= gui_data.phys_h {
        return hits;
    }
    let px = x as i32;
    let py = y as i32;
    let cx = (px as f32) + 0.5_f32;
    let cy = (py as f32) + 0.5_f32;
    let gs = gui_data.gui_scale;

    for (batch_index, batch) in display_list.batches.iter().enumerate() {
        if batch.is_empty() || batch.is_degenerate_scissor() || batch.alpha <= 0.0_f32 {
            continue;
        }

        // Queue 1: Sprites
        for cmd in &batch.sprites {
            let eff_color = [
                cmd.color[0] * batch.tint_color[0],
                cmd.color[1] * batch.tint_color[1],
                cmd.color[2] * batch.tint_color[2],
                cmd.color[3] * batch.tint_color[3] * batch.alpha,
            ];
            if eff_color[3] <= 0.0_f32 {
                continue;
            }
            let Some(clip) = resolve_clip_bounds(
                gui_data.phys_w,
                gui_data.phys_h,
                gui_data,
                batch.scissor,
                cmd.scissor,
            ) else {
                continue;
            };
            if px < clip[0] || px >= clip[2] || py < clip[1] || py >= clip[3] {
                continue;
            }

            let tex = cmd.texture_id.and_then(|id| textures.get(id));
            let quads = expand_sprite_quads(cmd, tex, gui_data);
            let bilinear = cmd.material.is_bilinear();
            let grayscale = cmd.material.is_grayscale();

            for q in &quads {
                if let Some((u, v)) = eval_submitted_quad_at_pixel(q, gui_data, px, py) {
                    let sampled = sample_sprite_color(tex, u, v, eff_color, bilinear, grayscale);
                    hits.push(PixelHit {
                        kind: PixelHitKind::Sprite,
                        batch_index,
                        control_id: cmd.control_id,
                        control_path: cmd.control_path.clone(),
                        layer: cmd.layer,
                        rect_logical: [cmd.pos[0], cmd.pos[1], cmd.size[0], cmd.size[1]],
                        rect_phys: [
                            cmd.pos[0] * gs,
                            cmd.pos[1] * gs,
                            cmd.size[0] * gs,
                            cmd.size[1] * gs,
                        ],
                        texture_id: cmd.texture_id,
                        texture_path: tex.map(|t| t.path.clone()),
                        renderer: None,
                        color: eff_color,
                        sampled_rgba: Some(sampled),
                        nineslice: cmd.nineslice,
                        bilinear,
                        grayscale,
                        italic_shear_px: 0.0,
                        rotate_angle_deg: cmd.rotate_angle_deg,
                        scissor_logical: cmd.scissor.or(batch.scissor),
                    });
                    break;
                }
            }
        }

        // Queue 2: Placeholders
        for ph in &batch.placeholders {
            if ph.size[0] <= 0.0 || ph.size[1] <= 0.0 {
                continue;
            }
            let Some(clip) = resolve_clip_bounds(
                gui_data.phys_w,
                gui_data.phys_h,
                gui_data,
                batch.scissor,
                ph.scissor,
            ) else {
                continue;
            };
            if px < clip[0] || px >= clip[2] || py < clip[1] || py >= clip[3] {
                continue;
            }
            let x0 = ph.pos[0] * gs;
            let y0 = ph.pos[1] * gs;
            let x1 = (ph.pos[0] + ph.size[0]) * gs;
            let y1 = (ph.pos[1] + ph.size[1]) * gs;
            if x0 <= cx && cx < x1 && y0 <= cy && cy < y1 {
                hits.push(PixelHit {
                    kind: PixelHitKind::Placeholder,
                    batch_index,
                    control_id: ph.control_id,
                    control_path: ph.control_path.clone(),
                    layer: ph.layer,
                    rect_logical: [ph.pos[0], ph.pos[1], ph.size[0], ph.size[1]],
                    rect_phys: [x0, y0, ph.size[0] * gs, ph.size[1] * gs],
                    texture_id: None,
                    texture_path: None,
                    renderer: Some(ph.renderer.clone()),
                    color: ph.debug_tint.unwrap_or([0.0, 0.0, 0.0, 0.0]),
                    sampled_rgba: ph.debug_tint,
                    nineslice: NineSliceMode::None,
                    bilinear: false,
                    grayscale: false,
                    italic_shear_px: 0.0,
                    rotate_angle_deg: 0.0,
                    scissor_logical: ph.scissor.or(batch.scissor),
                });
            }
        }

        // Queue 3: Text Glyphs
        for cmd in &batch.glyphs {
            let eff_color = [
                cmd.color[0],
                cmd.color[1],
                cmd.color[2],
                cmd.color[3] * batch.alpha,
            ];
            if eff_color[3] <= 0.0_f32
                || cmd.size[0] <= 0.0
                || cmd.size[1] <= 0.0
                || cmd.glyph_w == 0
                || cmd.glyph_h == 0
            {
                continue;
            }
            let expected_len = (cmd.glyph_w as usize)
                .saturating_mul(cmd.glyph_h as usize)
                .saturating_mul(if cmd.is_rgba { 4 } else { 1 });
            if cmd.pixels.len() < expected_len {
                continue;
            }
            let Some(clip) = resolve_clip_bounds(
                gui_data.phys_w,
                gui_data.phys_h,
                gui_data,
                batch.scissor,
                cmd.scissor,
            ) else {
                continue;
            };
            if px < clip[0] || px >= clip[2] || py < clip[1] || py >= clip[3] {
                continue;
            }

            let hit_uv = if cmd.italic_shear_px == 0.0_f32 {
                let x0 = cmd.pos[0] * gs;
                let y0 = cmd.pos[1] * gs;
                let x1 = (cmd.pos[0] + cmd.size[0]) * gs;
                let y1 = (cmd.pos[1] + cmd.size[1]) * gs;
                if x0 <= cx && cx < x1 && y0 <= cy && cy < y1 {
                    let [u0, v0, u1, v1] = cmd.local_uv;
                    let tx = (cx - x0) / (x1 - x0);
                    let ty = (cy - y0) / (y1 - y0);
                    Some((u0 + tx * (u1 - u0), v0 + ty * (v1 - v0)))
                } else {
                    None
                }
            } else {
                let verts = glyph_phys_verts(cmd, gui_data);
                eval_triangle_uv(verts[0], verts[1], verts[2], cx, cy)
                    .or_else(|| eval_triangle_uv(verts[0], verts[2], verts[3], cx, cy))
            };

            if let Some((u, v)) = hit_uv {
                let sampled = sample_glyph_color(cmd, u, v, eff_color);
                hits.push(PixelHit {
                    kind: PixelHitKind::Glyph,
                    batch_index,
                    control_id: cmd.control_id,
                    control_path: cmd.control_path.clone(),
                    layer: cmd.layer,
                    rect_logical: [cmd.pos[0], cmd.pos[1], cmd.size[0], cmd.size[1]],
                    rect_phys: [
                        cmd.pos[0] * gs,
                        cmd.pos[1] * gs,
                        cmd.size[0] * gs,
                        cmd.size[1] * gs,
                    ],
                    texture_id: None,
                    texture_path: None,
                    renderer: None,
                    color: eff_color,
                    sampled_rgba: Some(sampled),
                    nineslice: NineSliceMode::None,
                    bilinear: cmd.bilinear,
                    grayscale: false,
                    italic_shear_px: cmd.italic_shear_px,
                    rotate_angle_deg: 0.0,
                    scissor_logical: cmd.scissor.or(batch.scissor),
                });
            }
        }
    }

    hits
}
