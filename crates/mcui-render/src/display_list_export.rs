//! Binary GPU DisplayList (`MUDL` v2, Little-Endian) encoder, dynamic shelf-packed
//! RGBA8 `GlyphAtlas` (`tex_id = 1`), dynamic shelf-packed RGBA8 `StaticAtlas` (`tex_id = 2`),
//! and reference software parity decoder/rasterizer.
//!
//! Shares exact coordinate snapping, 9-slice decomposition, tiling, clipping, scissor
//! resolution, and material/grayscale math directly with [`crate::rasterizer`].

use std::collections::HashMap;

use crate::display_list::{
    ClipDirection, DisplayList, GlyphQuadCmd, NineSliceMode, PlaceholderDrawCmd, SpriteDrawCmd,
    TiledMode,
};
use crate::gui_data::GuiData;
use crate::rasterizer::{
    expand_sprite_quads, f32_to_u8, resolve_clip_bounds, submitted_quad_phys_verts, Framebuffer,
};
use crate::texture::{
    apply_sprite_material_tint, TextureId, TextureImage, TextureStore, WrapMode,
};

/// 4-byte binary magic prefix for `MUDL` display list buffers.
pub const MUDL_MAGIC: [u8; 4] = *b"MUDL";
/// Binary wire format version (`2`: adds `static_atlas_gen` to 28-byte header).
pub const MUDL_VERSION: u32 = 2;
/// Header size in bytes (`28`: `<4sIIIIII`).
pub const MUDL_HEADER_BYTES: usize = 28;
/// Encoded quad size in bytes (`48`).
pub const MUDL_QUAD_BYTES: usize = 48;

/// Reserved texture ID for `1x1` solid opaque white `[255, 255, 255, 255]`.
pub const TEX_ID_WHITE: u16 = 0;
/// Reserved texture ID for the dynamic RGBA8 glyph atlas.
pub const TEX_ID_GLYPH_ATLAS: u16 = 1;
/// Reserved texture ID for the dynamic RGBA8 small-texture / movable-type static atlas.
pub const TEX_ID_STATIC_ATLAS: u16 = 2;
/// Base texture ID for large or repeating static textures (`wire_tex_id = 3 + TextureId.0`).
pub const TEX_ID_STATIC_BASE: u16 = 3;

/// Maximum width/height (in texels) eligible for automatic packing into [`StaticAtlas`].
pub const STATIC_ATLAS_MAX_ITEM_DIM: u32 = 128;

/// `GpuQuad::flags` bit 0: bilinear texture sampling (`0` = nearest, `1` = linear).
pub const QUAD_FLAG_BILINEAR: u16 = 0x01;
/// `GpuQuad::flags` bit 1: apply Bedrock `ui_grayscale` luma desaturation in fragment shader.
pub const QUAD_FLAG_GRAYSCALE: u16 = 0x02;
/// `GpuQuad::flags` bit 2: repeat UV wrap (`0` = clamp-to-edge, `1` = repeat).
pub const QUAD_FLAG_REPEAT_UV: u16 = 0x04;

/// Static 1x1 white RGBA8 texel for `tex_id = 0`.
pub const WHITE_1X1_RGBA: [u8; 4] = [255, 255, 255, 255];

/// Decoded 28-byte `MUDL` v2 header (`<4sIIIIII`):
/// `(magic="MUDL", version=2, fb_w, fb_h, quad_count, glyph_atlas_gen, static_atlas_gen)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MudlHeader {
    pub version: u32,
    pub fb_w: u32,
    pub fb_h: u32,
    pub quad_count: u32,
    pub glyph_atlas_gen: u32,
    pub static_atlas_gen: u32,
}

/// 48-byte binary quad entry matching the `MUDL` v1 wire layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuQuad {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub clip_x0: i16,
    pub clip_y0: i16,
    pub clip_x1: i16,
    pub clip_y1: i16,
    pub rgba: u32,
    pub tex_id: u16,
    pub flags: u16,
}

impl GpuQuad {
    /// Append this quad as 48 little-endian bytes to `out`.
    #[inline]
    pub fn write_le(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.x0.to_le_bytes());
        out.extend_from_slice(&self.y0.to_le_bytes());
        out.extend_from_slice(&self.x1.to_le_bytes());
        out.extend_from_slice(&self.y1.to_le_bytes());
        out.extend_from_slice(&self.u0.to_le_bytes());
        out.extend_from_slice(&self.v0.to_le_bytes());
        out.extend_from_slice(&self.u1.to_le_bytes());
        out.extend_from_slice(&self.v1.to_le_bytes());
        out.extend_from_slice(&self.clip_x0.to_le_bytes());
        out.extend_from_slice(&self.clip_y0.to_le_bytes());
        out.extend_from_slice(&self.clip_x1.to_le_bytes());
        out.extend_from_slice(&self.clip_y1.to_le_bytes());
        out.extend_from_slice(&self.rgba.to_le_bytes());
        out.extend_from_slice(&self.tex_id.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
    }

    /// Decode a 48-byte little-endian slice into a `GpuQuad`.
    #[inline]
    pub fn read_le(b: &[u8]) -> Option<Self> {
        if b.len() < MUDL_QUAD_BYTES {
            return None;
        }
        Some(Self {
            x0: f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            y0: f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            x1: f32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            y1: f32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            u0: f32::from_le_bytes([b[16], b[17], b[18], b[19]]),
            v0: f32::from_le_bytes([b[20], b[21], b[22], b[23]]),
            u1: f32::from_le_bytes([b[24], b[25], b[26], b[27]]),
            v1: f32::from_le_bytes([b[28], b[29], b[30], b[31]]),
            clip_x0: i16::from_le_bytes([b[32], b[33]]),
            clip_y0: i16::from_le_bytes([b[34], b[35]]),
            clip_x1: i16::from_le_bytes([b[36], b[37]]),
            clip_y1: i16::from_le_bytes([b[38], b[39]]),
            rgba: u32::from_le_bytes([b[40], b[41], b[42], b[43]]),
            tex_id: u16::from_le_bytes([b[44], b[45]]),
            flags: u16::from_le_bytes([b[46], b[47]]),
        })
    }
}

/// Pack `[r, g, b, a]` in `[0.0, 1.0]` into `R | (G << 8) | (B << 16) | (A << 24)`.
#[inline]
pub fn pack_rgba_u32(c: [f32; 4]) -> u32 {
    let r = f32_to_u8(c[0]) as u32;
    let g = f32_to_u8(c[1]) as u32;
    let b = f32_to_u8(c[2]) as u32;
    let a = f32_to_u8(c[3]) as u32;
    r | (g << 8) | (b << 16) | (a << 24)
}

#[inline]
fn clip_i32_to_i16(clip: [i32; 4]) -> [i16; 4] {
    [
        clip[0].clamp(0, i16::MAX as i32) as i16,
        clip[1].clamp(0, i16::MAX as i32) as i16,
        clip[2].clamp(0, i16::MAX as i32) as i16,
        clip[3].clamp(0, i16::MAX as i32) as i16,
    ]
}

#[inline]
fn fnv1a_64_glyph(w: u32, h: u32, is_rgba: bool, pixels: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &w.to_le_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for &b in &h.to_le_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= u64::from(is_rgba);
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    for &b in pixels {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Inner texel placement of a packed glyph inside [`GlyphAtlas`] (excluding its 1px clamp border).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphAtlasRect {
    pub inner_x: u16,
    pub inner_y: u16,
    pub width: u16,
    pub height: u16,
    pub is_rgba: bool,
}

#[derive(Debug, Clone, Copy)]
struct AtlasShelf {
    y: u32,
    height: u32,
    next_x: u32,
}

/// Dynamic shelf-packed RGBA8 glyph atlas (`tex_id = 1`).
///
/// - Lazily allocates a `1024x1024` RGBA8 buffer on first glyph insertion and auto-grows by
///   doubling (`1024 -> 2048 -> 4096`) while preserving all existing packed glyphs in-place
///   at `[0..old_w, 0..old_h]`.
/// - Every glyph is written with a 1-texel clamp-duplicated border around its inner rect so
///   GPU `GL_LINEAR` bilinear filtering matches `mcui-render`'s per-glyph edge clamping with
///   zero neighbor bleed.
/// - Single-channel `Alpha8` glyphs are stored as `[255, 255, 255, alpha]` (including `a == 0`
///   texels) so bilinear interpolation never introduces dark RGB fringes.
#[derive(Debug, Clone)]
pub struct GlyphAtlas {
    width: u32,
    height: u32,
    initial_dim: u32,
    max_dim: u32,
    pixels: Vec<u8>,
    gen: u32,
    shelves: Vec<AtlasShelf>,
    next_shelf_y: u32,
    entries: Vec<GlyphAtlasRect>,
    by_hash: HashMap<u64, Vec<usize>>,
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    pub const INITIAL_DIM: u32 = 1024;
    pub const MAX_DIM: u32 = 4096;

    /// Create an empty lazy-allocated `GlyphAtlas` (`1x1` transparent until first glyph).
    pub fn new() -> Self {
        Self::with_initial_dim(Self::INITIAL_DIM, Self::MAX_DIM)
    }

    /// Create a `GlyphAtlas` with custom initial and max power-of-two dimensions (for tests).
    pub fn with_initial_dim(initial_dim: u32, max_dim: u32) -> Self {
        let init_pow2 = initial_dim.max(16).next_power_of_two();
        let max_pow2 = max_dim.max(init_pow2).next_power_of_two();
        Self {
            width: 1,
            height: 1,
            initial_dim: init_pow2,
            max_dim: max_pow2,
            pixels: vec![0, 0, 0, 0],
            gen: 0,
            shelves: Vec::new(),
            next_shelf_y: 0,
            entries: Vec::new(),
            by_hash: HashMap::new(),
        }
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn generation(&self) -> u32 {
        self.gen
    }

    #[inline]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    #[inline]
    pub fn glyph_count(&self) -> usize {
        self.entries.len()
    }

    fn ensure_allocated(&mut self, min_w: u32, min_h: u32) {
        if self.gen == 0 && self.width == 1 && self.height == 1 {
            let mut dim = self.initial_dim.min(self.max_dim);
            while dim < min_w || dim < min_h {
                dim = (dim * 2).min(self.max_dim);
                if dim == self.max_dim {
                    break;
                }
            }
            self.width = dim;
            self.height = dim;
            self.pixels = vec![0u8; (dim as usize) * (dim as usize) * 4];
        }
    }

    fn grow(&mut self) -> bool {
        let new_w = (self.width * 2).min(self.max_dim);
        let new_h = (self.height * 2).min(self.max_dim);
        if new_w == self.width && new_h == self.height {
            return false;
        }
        let mut new_pixels = vec![0u8; (new_w as usize) * (new_h as usize) * 4];
        let old_stride = (self.width as usize) * 4;
        let new_stride = (new_w as usize) * 4;
        for y in 0..(self.height as usize) {
            let src = &self.pixels[y * old_stride..(y + 1) * old_stride];
            let dst = &mut new_pixels[y * new_stride..y * new_stride + old_stride];
            dst.copy_from_slice(src);
        }
        self.width = new_w;
        self.height = new_h;
        self.pixels = new_pixels;
        true
    }

    fn entry_matches(&self, entry: GlyphAtlasRect, w: u32, h: u32, is_rgba: bool, pixels: &[u8]) -> bool {
        if entry.width as u32 != w || entry.height as u32 != h || entry.is_rgba != is_rgba {
            return false;
        }
        let stride = (self.width as usize) * 4;
        let ix = entry.inner_x as usize;
        let iy = entry.inner_y as usize;
        if is_rgba {
            let row_bytes = (w as usize) * 4;
            for y in 0..(h as usize) {
                let atlas_off = (iy + y) * stride + ix * 4;
                let src_off = y * row_bytes;
                if self.pixels[atlas_off..atlas_off + row_bytes]
                    != pixels[src_off..src_off + row_bytes]
                {
                    return false;
                }
            }
        } else {
            let uw = w as usize;
            for y in 0..(h as usize) {
                let atlas_row = &self.pixels[(iy + y) * stride + ix * 4..];
                let src_row = &pixels[y * uw..(y + 1) * uw];
                for x in 0..uw {
                    if atlas_row[x * 4 + 3] != src_row[x] {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn try_alloc_slot(&mut self, slot_w: u32, slot_h: u32) -> Option<(u32, u32)> {
        // Best-fit existing shelf with matching height (within +4px slack) to avoid fragmentation.
        let mut best_idx: Option<usize> = None;
        let mut best_waste = u32::MAX;
        for (i, shelf) in self.shelves.iter().enumerate() {
            if shelf.height >= slot_h && shelf.next_x + slot_w <= self.width {
                let waste = shelf.height - slot_h;
                if waste <= 4 && waste < best_waste {
                    best_waste = waste;
                    best_idx = Some(i);
                    if waste == 0 {
                        break;
                    }
                }
            }
        }
        if let Some(i) = best_idx {
            let shelf = &mut self.shelves[i];
            let x = shelf.next_x;
            let y = shelf.y;
            shelf.next_x += slot_w;
            return Some((x, y));
        }

        // Open a new shelf if vertical space remains.
        if self.next_shelf_y + slot_h <= self.height && slot_w <= self.width {
            let y = self.next_shelf_y;
            self.next_shelf_y += slot_h;
            self.shelves.push(AtlasShelf {
                y,
                height: slot_h,
                next_x: slot_w,
            });
            return Some((0, y));
        }

        // Fallback: any shelf tall enough regardless of height waste.
        for shelf in &mut self.shelves {
            if shelf.height >= slot_h && shelf.next_x + slot_w <= self.width {
                let x = shelf.next_x;
                let y = shelf.y;
                shelf.next_x += slot_w;
                return Some((x, y));
            }
        }
        None
    }

    fn write_glyph_with_clamp_border(
        &mut self,
        slot_x: u32,
        slot_y: u32,
        w: u32,
        h: u32,
        is_rgba: bool,
        pixels: &[u8],
    ) {
        let stride = (self.width as usize) * 4;
        let ix = (slot_x + 1) as usize;
        let iy = (slot_y + 1) as usize;
        let uw = w as usize;
        let uh = h as usize;

        // 1. Write inner glyph pixels.
        if is_rgba {
            let row_bytes = uw * 4;
            for y in 0..uh {
                let src = &pixels[y * row_bytes..(y + 1) * row_bytes];
                let dst_off = (iy + y) * stride + ix * 4;
                self.pixels[dst_off..dst_off + row_bytes].copy_from_slice(src);
            }
        } else {
            for y in 0..uh {
                let src = &pixels[y * uw..(y + 1) * uw];
                let dst_off = (iy + y) * stride + ix * 4;
                let dst_row = &mut self.pixels[dst_off..dst_off + uw * 4];
                for x in 0..uw {
                    let o = x * 4;
                    dst_row[o] = 255;
                    dst_row[o + 1] = 255;
                    dst_row[o + 2] = 255;
                    dst_row[o + 3] = src[x];
                }
            }
        }

        // 2. Duplicate left & right 1px edges for all inner rows.
        for y in 0..uh {
            let row_off = (iy + y) * stride;
            let left_src = row_off + ix * 4;
            let left_dst = row_off + (ix - 1) * 4;
            let left_px = [
                self.pixels[left_src],
                self.pixels[left_src + 1],
                self.pixels[left_src + 2],
                self.pixels[left_src + 3],
            ];
            self.pixels[left_dst..left_dst + 4].copy_from_slice(&left_px);

            let right_src = row_off + (ix + uw - 1) * 4;
            let right_dst = row_off + (ix + uw) * 4;
            let right_px = [
                self.pixels[right_src],
                self.pixels[right_src + 1],
                self.pixels[right_src + 2],
                self.pixels[right_src + 3],
            ];
            self.pixels[right_dst..right_dst + 4].copy_from_slice(&right_px);
        }

        // 3. Duplicate top & bottom 1px rows (including corners, covering `(ix - 1)..=(ix + uw)`).
        let span_bytes = (uw + 2) * 4;
        let x_start_byte = (ix - 1) * 4;
        let top_src_start = iy * stride + x_start_byte;
        let top_dst_start = (iy - 1) * stride + x_start_byte;
        self.pixels
            .copy_within(top_src_start..top_src_start + span_bytes, top_dst_start);

        let bot_src_start = (iy + uh - 1) * stride + x_start_byte;
        let bot_dst_start = (iy + uh) * stride + x_start_byte;
        self.pixels
            .copy_within(bot_src_start..bot_src_start + span_bytes, bot_dst_start);
    }

    /// Look up or pack a glyph bitmap (`Alpha8` or `Rgba8`) into the atlas.
    ///
    /// Returns `Some((rect, grew))` where `grew` is `true` if the atlas dimensions doubled
    /// during this call (signaling callers to rescale previously emitted `tex_id == 1` UVs).
    pub fn get_or_insert(
        &mut self,
        w: u32,
        h: u32,
        is_rgba: bool,
        pixels: &[u8],
    ) -> Option<(GlyphAtlasRect, bool)> {
        if w == 0 || h == 0 {
            return None;
        }
        let expected = (w as usize)
            .saturating_mul(h as usize)
            .saturating_mul(if is_rgba { 4 } else { 1 });
        if pixels.len() < expected {
            return None;
        }
        let pix = &pixels[..expected];
        let hash = fnv1a_64_glyph(w, h, is_rgba, pix);

        if let Some(indices) = self.by_hash.get(&hash) {
            for &idx in indices {
                let entry = self.entries[idx];
                if self.entry_matches(entry, w, h, is_rgba, pix) {
                    return Some((entry, false));
                }
            }
        }

        // Reserve 1px clamp border on all 4 sides -> `(w + 2, h + 2)`.
        let slot_w = w.checked_add(2)?;
        let slot_h = h.checked_add(2)?;
        self.ensure_allocated(slot_w, slot_h);

        let mut grew = false;
        let (slot_x, slot_y) = loop {
            if let Some(pos) = self.try_alloc_slot(slot_w, slot_h) {
                break pos;
            }
            if !self.grow() {
                return None;
            }
            grew = true;
        };

        self.write_glyph_with_clamp_border(slot_x, slot_y, w, h, is_rgba, pix);
        let rect = GlyphAtlasRect {
            inner_x: (slot_x + 1) as u16,
            inner_y: (slot_y + 1) as u16,
            width: w as u16,
            height: h as u16,
            is_rgba,
        };
        let idx = self.entries.len();
        self.entries.push(rect);
        self.by_hash.entry(hash).or_default().push(idx);
        self.gen = self.gen.wrapping_add(1).max(1);
        Some((rect, grew))
    }

    /// Convert a [`GlyphAtlasRect`] + `local_uv` into normalized atlas UVs `[u0, v0, u1, v1]`.
    #[inline]
    pub fn atlas_uvs(&self, rect: GlyphAtlasRect, local_uv: [f32; 4]) -> [f32; 4] {
        let inv_w = 1.0_f32 / (self.width as f32);
        let inv_h = 1.0_f32 / (self.height as f32);
        let ix = rect.inner_x as f32;
        let iy = rect.inner_y as f32;
        let gw = rect.width as f32;
        let gh = rect.height as f32;
        [
            (ix + local_uv[0] * gw) * inv_w,
            (iy + local_uv[1] * gh) * inv_h,
            (ix + local_uv[2] * gw) * inv_w,
            (iy + local_uv[3] * gh) * inv_h,
        ]
    }
}

/// Inner texel placement of a packed small texture or sprite-sheet sub-rect inside
/// [`StaticAtlas`] (excluding its 1px clamped border).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticAtlasRect {
    pub inner_x: u16,
    pub inner_y: u16,
    pub src_x: u16,
    pub src_y: u16,
    pub width: u16,
    pub height: u16,
}

type StaticAtlasKey = (u32, u16, u16, u16, u16);

/// Dynamic shelf-packed RGBA8 static texture atlas (`tex_id = 2`).
///
/// Automatically batches:
/// - Every `WrapMode::Clamp` static texture with `width <= 128 && height <= 128` (icons,
///   button/switch/tab skins, 9-slice panels, movable-type single-char PNGs).
/// - Small integer-aligned sub-rects (`uv_w <= 128 && uv_h <= 128`) extracted from larger
///   sprite sheets (such as 2048×2048 CJK movable-type pages `textures/pyreact_ore/type/*.png`).
///
/// Uses lazy power-of-two allocation (`1024 -> 2048 -> 4096`) preserving existing packed items
/// in-place at `[0..old_w, 0..old_h]`, and writes a 1-texel clamped border around every item
/// (duplicating edge texels for whole textures, or copying the exact clamped source-sheet
/// neighbor texels for sub-rects) so both nearest and bilinear sampling match unpacked
/// rendering bit-for-bit (`max_delta == 0`).
#[derive(Debug, Clone)]
pub struct StaticAtlas {
    width: u32,
    height: u32,
    initial_dim: u32,
    max_dim: u32,
    pixels: Vec<u8>,
    gen: u32,
    shelves: Vec<AtlasShelf>,
    next_shelf_y: u32,
    entries: Vec<StaticAtlasRect>,
    by_key: HashMap<StaticAtlasKey, usize>,
}

impl Default for StaticAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl StaticAtlas {
    pub const INITIAL_DIM: u32 = 1024;
    pub const MAX_DIM: u32 = 4096;

    /// Create an empty lazy-allocated `StaticAtlas` (`1x1` transparent, `gen = 0`).
    pub fn new() -> Self {
        Self::with_initial_dim(Self::INITIAL_DIM, Self::MAX_DIM)
    }

    /// Create a `StaticAtlas` with custom initial and max power-of-two dimensions (for tests).
    pub fn with_initial_dim(initial_dim: u32, max_dim: u32) -> Self {
        let init_pow2 = initial_dim.max(16).next_power_of_two();
        let max_pow2 = max_dim.max(init_pow2).next_power_of_two();
        Self {
            width: 1,
            height: 1,
            initial_dim: init_pow2,
            max_dim: max_pow2,
            pixels: vec![0, 0, 0, 0],
            gen: 0,
            shelves: Vec::new(),
            next_shelf_y: 0,
            entries: Vec::new(),
            by_key: HashMap::new(),
        }
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn generation(&self) -> u32 {
        self.gen
    }

    #[inline]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    #[inline]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    fn ensure_allocated(&mut self, min_w: u32, min_h: u32) {
        if self.gen == 0 && self.width == 1 && self.height == 1 {
            let mut dim = self.initial_dim.min(self.max_dim);
            while dim < min_w || dim < min_h {
                dim = (dim * 2).min(self.max_dim);
                if dim == self.max_dim {
                    break;
                }
            }
            self.width = dim;
            self.height = dim;
            self.pixels = vec![0u8; (dim as usize) * (dim as usize) * 4];
        }
    }

    fn grow(&mut self) -> bool {
        let new_w = (self.width * 2).min(self.max_dim);
        let new_h = (self.height * 2).min(self.max_dim);
        if new_w == self.width && new_h == self.height {
            return false;
        }
        let mut new_pixels = vec![0u8; (new_w as usize) * (new_h as usize) * 4];
        let old_stride = (self.width as usize) * 4;
        let new_stride = (new_w as usize) * 4;
        for y in 0..(self.height as usize) {
            let src = &self.pixels[y * old_stride..(y + 1) * old_stride];
            let dst = &mut new_pixels[y * new_stride..y * new_stride + old_stride];
            dst.copy_from_slice(src);
        }
        self.width = new_w;
        self.height = new_h;
        self.pixels = new_pixels;
        true
    }

    fn try_alloc_slot(&mut self, slot_w: u32, slot_h: u32) -> Option<(u32, u32)> {
        let mut best_idx: Option<usize> = None;
        let mut best_waste = u32::MAX;
        for (i, shelf) in self.shelves.iter().enumerate() {
            if shelf.height >= slot_h && shelf.next_x + slot_w <= self.width {
                let waste = shelf.height - slot_h;
                if waste <= 4 && waste < best_waste {
                    best_waste = waste;
                    best_idx = Some(i);
                    if waste == 0 {
                        break;
                    }
                }
            }
        }
        if let Some(i) = best_idx {
            let shelf = &mut self.shelves[i];
            let x = shelf.next_x;
            let y = shelf.y;
            shelf.next_x += slot_w;
            return Some((x, y));
        }

        if self.next_shelf_y + slot_h <= self.height && slot_w <= self.width {
            let y = self.next_shelf_y;
            self.next_shelf_y += slot_h;
            self.shelves.push(AtlasShelf {
                y,
                height: slot_h,
                next_x: slot_w,
            });
            return Some((0, y));
        }

        for shelf in &mut self.shelves {
            if shelf.height >= slot_h && shelf.next_x + slot_w <= self.width {
                let x = shelf.next_x;
                let y = shelf.y;
                shelf.next_x += slot_w;
                return Some((x, y));
            }
        }
        None
    }

    fn write_region_with_border(
        &mut self,
        slot_x: u32,
        slot_y: u32,
        tex: &TextureImage,
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
    ) {
        let atlas_stride = (self.width as usize) * 4;
        let tex_stride = (tex.width as usize) * 4;
        let tw_max = (tex.width as i64) - 1;
        let th_max = (tex.height as i64) - 1;
        let ix = (slot_x + 1) as usize;
        let iy = (slot_y + 1) as usize;
        let sw = src_w as usize;
        let sx_i = src_x as i64;
        let sy_i = src_y as i64;
        let sx_l = (sx_i - 1).clamp(0, tw_max) as usize;
        let sx_r = (sx_i + (src_w as i64)).clamp(0, tw_max) as usize;
        let row_bytes = sw * 4;

        for dy in -1_i64..=(src_h as i64) {
            let sy = (sy_i + dy).clamp(0, th_max) as usize;
            let dst_y = ((iy as i64) + dy) as usize;
            let src_row_off = sy * tex_stride;
            let dst_row_off = dst_y * atlas_stride;

            // Inner span
            let s_in = src_row_off + (src_x as usize) * 4;
            let d_in = dst_row_off + ix * 4;
            self.pixels[d_in..d_in + row_bytes]
                .copy_from_slice(&tex.pixels[s_in..s_in + row_bytes]);

            // Left 1px border (clamped neighbor / edge duplicate)
            let s_l = src_row_off + sx_l * 4;
            let d_l = dst_row_off + (ix - 1) * 4;
            self.pixels[d_l..d_l + 4].copy_from_slice(&tex.pixels[s_l..s_l + 4]);

            // Right 1px border (clamped neighbor / edge duplicate)
            let s_r = src_row_off + sx_r * 4;
            let d_r = dst_row_off + (ix + sw) * 4;
            self.pixels[d_r..d_r + 4].copy_from_slice(&tex.pixels[s_r..s_r + 4]);
        }
    }

    /// Pack an entire small texture (`w <= 128 && h <= 128`) with a 1-texel clamp-duplicated border.
    #[inline]
    pub fn get_or_insert_texture(
        &mut self,
        tex_id: TextureId,
        tex: &TextureImage,
    ) -> Option<(StaticAtlasRect, bool)> {
        self.get_or_insert_region(tex_id, tex, 0, 0, tex.width, tex.height)
    }

    /// Look up or pack a rectangular region `(src_x, src_y, src_w, src_h)` of `tex` into the atlas.
    ///
    /// Returns `Some((rect, grew))` where `grew` is `true` if the atlas dimensions doubled during
    /// this insertion (signaling callers to rescale earlier `tex_id == TEX_ID_STATIC_ATLAS` UVs).
    pub fn get_or_insert_region(
        &mut self,
        tex_id: TextureId,
        tex: &TextureImage,
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
    ) -> Option<(StaticAtlasRect, bool)> {
        if src_w == 0
            || src_h == 0
            || src_w > STATIC_ATLAS_MAX_ITEM_DIM
            || src_h > STATIC_ATLAS_MAX_ITEM_DIM
            || src_x > u16::MAX as u32
            || src_y > u16::MAX as u32
        {
            return None;
        }
        if src_x.checked_add(src_w)? > tex.width || src_y.checked_add(src_h)? > tex.height {
            return None;
        }
        let expected_tex_bytes = (tex.width as usize)
            .saturating_mul(tex.height as usize)
            .saturating_mul(4);
        if tex.pixels.len() < expected_tex_bytes {
            return None;
        }

        let key: StaticAtlasKey = (
            tex_id.0,
            src_x as u16,
            src_y as u16,
            src_w as u16,
            src_h as u16,
        );
        if let Some(&idx) = self.by_key.get(&key) {
            return Some((self.entries[idx], false));
        }

        let slot_w = src_w.checked_add(2)?;
        let slot_h = src_h.checked_add(2)?;
        self.ensure_allocated(slot_w, slot_h);

        let mut grew = false;
        let (slot_x, slot_y) = loop {
            if let Some(pos) = self.try_alloc_slot(slot_w, slot_h) {
                break pos;
            }
            if !self.grow() {
                return None;
            }
            grew = true;
        };

        self.write_region_with_border(slot_x, slot_y, tex, src_x, src_y, src_w, src_h);
        let rect = StaticAtlasRect {
            inner_x: (slot_x + 1) as u16,
            inner_y: (slot_y + 1) as u16,
            src_x: src_x as u16,
            src_y: src_y as u16,
            width: src_w as u16,
            height: src_h as u16,
        };
        let idx = self.entries.len();
        self.entries.push(rect);
        self.by_key.insert(key, idx);
        self.gen = self.gen.wrapping_add(1).max(1);
        Some((rect, grew))
    }

    /// Remap normalized source-texture UVs `(u0, v0, u1, v1)` (on a texture of size `(tex_w, tex_h)`)
    /// into normalized `StaticAtlas` UVs for `rect`.
    #[inline]
    pub fn remap_uvs(
        &self,
        rect: StaticAtlasRect,
        tex_w: u32,
        tex_h: u32,
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
    ) -> [f32; 4] {
        let inv_aw = 1.0_f64 / (self.width as f64);
        let inv_ah = 1.0_f64 / (self.height as f64);
        let ix = rect.inner_x as f64;
        let iy = rect.inner_y as f64;
        let sx = rect.src_x as f64;
        let sy = rect.src_y as f64;
        let tw = tex_w as f64;
        let th = tex_h as f64;
        [
            ((ix + (u0 as f64) * tw - sx) * inv_aw) as f32,
            ((iy + (v0 as f64) * th - sy) * inv_ah) as f32,
            ((ix + (u1 as f64) * tw - sx) * inv_aw) as f32,
            ((iy + (v1 as f64) * th - sy) * inv_ah) as f32,
        ]
    }
}

#[inline]
fn exact_nonneg_u32(v: f32) -> Option<u32> {
    if !v.is_finite() || v < 0.0 {
        return None;
    }
    let r = v.round();
    if (v - r).abs() > 1e-4 {
        return None;
    }
    Some(r as u32)
}

/// Emit 0 or more [`GpuQuad`]s for a [`SpriteDrawCmd`], sharing exact snapping, 9-slice,
/// tiling, clipping, and scissor rules with `mcui-render`'s CPU rasterizer, and automatically
/// packing `WrapMode::Clamp` small textures (`<= 128×128`) and small integer sprite-sheet
/// sub-rects (`<= 128×128`) into [`StaticAtlas`] (`tex_id = 2`).
#[allow(clippy::too_many_arguments)]
pub fn emit_sprite_gpu_quads(
    cmd: &SpriteDrawCmd,
    batch_tint: [f32; 4],
    batch_alpha: f32,
    batch_scissor: Option<[f32; 4]>,
    textures: &TextureStore,
    gui_data: &GuiData,
    static_atlas: &mut StaticAtlas,
    out: &mut Vec<GpuQuad>,
) {
    let eff_color = [
        cmd.color[0] * batch_tint[0],
        cmd.color[1] * batch_tint[1],
        cmd.color[2] * batch_tint[2],
        cmd.color[3] * batch_tint[3] * batch_alpha,
    ];
    if eff_color[3] <= 0.0_f32
        || cmd.size[0] <= 0.0
        || cmd.size[1] <= 0.0
        || (cmd.clip_direction != ClipDirection::None && cmd.clip_ratio >= 1.0_f32)
    {
        return;
    }

    let Some(clip) = resolve_clip_bounds(
        gui_data.phys_w,
        gui_data.phys_h,
        gui_data,
        batch_scissor,
        cmd.scissor,
    ) else {
        return;
    };

    let tex = cmd.texture_id.and_then(|id| textures.get(id));
    let grayscale = cmd.material.is_grayscale();
    let bilinear = cmd.material.is_bilinear();

    // Skip fully transparent uniform textures (e.g. `transparent.png`).
    if let Some(t) = tex {
        if let Some([_, _, _, 0]) = t.uniform_rgba {
            return;
        }
    }

    let is_solid_white_tex = match (cmd.texture_id, tex) {
        (Some(_), Some(t)) => t.uniform_rgba == Some(WHITE_1X1_RGBA),
        _ => true,
    };

    let fallback_wire_tex_id = if is_solid_white_tex {
        TEX_ID_WHITE
    } else {
        let tid = cmd.texture_id.unwrap();
        let id_u32 = (TEX_ID_STATIC_BASE as u32).saturating_add(tid.0);
        if id_u32 > u16::MAX as u32 {
            return;
        }
        id_u32 as u16
    };

    let rgba = pack_rgba_u32(eff_color);
    if (rgba >> 24) == 0 {
        return;
    }

    let mut flags: u16 = 0;
    if bilinear && !is_solid_white_tex {
        flags |= QUAD_FLAG_BILINEAR;
    }
    if grayscale {
        flags |= QUAD_FLAG_GRAYSCALE;
    }

    let quads = expand_sprite_quads(cmd, tex, gui_data);
    if quads.is_empty() {
        return;
    }

    let gs = gui_data.gui_scale;
    let clip16 = clip_i32_to_i16(clip);

    // Determine whether this non-repeating Clamp sprite can be packed into `StaticAtlas`:
    //   - Case 1: whole small texture (`w <= 128 && h <= 128`) with all quad UVs inside `[0, 1]`
    //   - Case 2: small integer sub-rect (`uv_w <= 128 && uv_h <= 128`) of a larger sheet
    //             (e.g. 2048x2048 movable-type CJK pages) with all quad UVs inside that sub-rect
    let is_repeating = (flags & QUAD_FLAG_REPEAT_UV) != 0
        || cmd.tiled != TiledMode::None
        || matches!(cmd.nineslice, NineSliceMode::Bedrock { tiled: true, .. });

    let atlas_region: Option<(TextureId, &TextureImage, u32, u32, u32, u32)> =
        if !is_solid_white_tex && !is_repeating {
            if let (Some(tid), Some(t)) = (cmd.texture_id, tex) {
                if t.width > 0
                    && t.height > 0
                    && t.width <= STATIC_ATLAS_MAX_ITEM_DIM
                    && t.height <= STATIC_ATLAS_MAX_ITEM_DIM
                {
                    let all_in_unit = quads.iter().all(|q| {
                        let umin = q.u0.min(q.u1);
                        let umax = q.u0.max(q.u1);
                        let vmin = q.v0.min(q.v1);
                        let vmax = q.v0.max(q.v1);
                        umin >= -1e-5 && umax <= 1.0 + 1e-5 && vmin >= -1e-5 && vmax <= 1.0 + 1e-5
                    });
                    if all_in_unit {
                        Some((tid, t, 0, 0, t.width, t.height))
                    } else {
                        None
                    }
                } else if matches!(cmd.nineslice, NineSliceMode::None) {
                    cmd.uv_size.and_then(|[uw_f, uh_f]| {
                        let [ux_f, uy_f] = cmd.uv.unwrap_or([0.0, 0.0]);
                        let ux = exact_nonneg_u32(ux_f)?;
                        let uy = exact_nonneg_u32(uy_f)?;
                        let uw = exact_nonneg_u32(uw_f)?;
                        let uh = exact_nonneg_u32(uh_f)?;
                        if uw == 0
                            || uh == 0
                            || uw > STATIC_ATLAS_MAX_ITEM_DIM
                            || uh > STATIC_ATLAS_MAX_ITEM_DIM
                            || ux.checked_add(uw)? > t.width
                            || uy.checked_add(uh)? > t.height
                        {
                            return None;
                        }
                        let u_lo = (ux as f32) / (t.width as f32) - 1e-5;
                        let u_hi = ((ux + uw) as f32) / (t.width as f32) + 1e-5;
                        let v_lo = (uy as f32) / (t.height as f32) - 1e-5;
                        let v_hi = ((uy + uh) as f32) / (t.height as f32) + 1e-5;
                        let all_in_sub = quads.iter().all(|q| {
                            let umin = q.u0.min(q.u1);
                            let umax = q.u0.max(q.u1);
                            let vmin = q.v0.min(q.v1);
                            let vmax = q.v0.max(q.v1);
                            umin >= u_lo && umax <= u_hi && vmin >= v_lo && vmax <= v_hi
                        });
                        if all_in_sub {
                            Some((tid, t, ux, uy, uw, uh))
                        } else {
                            None
                        }
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

    // Lazily pack into `StaticAtlas` on the first visible (non-culled) quad so offscreen/clipped
    // sprites never allocate atlas slots or bump `static_atlas_gen`.
    let mut resolved_atlas_rect: Option<Option<StaticAtlasRect>> = None;

    for q in quads {
        let (x0, y0, x1, y1, mut u0, mut v0, mut u1, mut v1) = if q.rot.is_none() {
            let x0 = q.x * gs;
            let y0 = q.y * gs;
            let x1 = (q.x + q.w) * gs;
            let y1 = (q.y + q.h) * gs;
            if is_solid_white_tex {
                (x0, y0, x1, y1, 0.0_f32, 0.0_f32, 1.0_f32, 1.0_f32)
            } else {
                (x0, y0, x1, y1, q.u0, q.v0, q.u1, q.v1)
            }
        } else {
            let v = submitted_quad_phys_verts(&q, gui_data);
            let min_x = v[0].x.min(v[1].x).min(v[2].x).min(v[3].x);
            let max_x = v[0].x.max(v[1].x).max(v[2].x).max(v[3].x);
            let min_y = v[0].y.min(v[1].y).min(v[2].y).min(v[3].y);
            let max_y = v[0].y.max(v[1].y).max(v[2].y).max(v[3].y);
            if is_solid_white_tex {
                (min_x, min_y, max_x, max_y, 0.0_f32, 0.0_f32, 1.0_f32, 1.0_f32)
            } else {
                // Handle exact 180-degree rotation via flipped UVs; fallback to standard UVs otherwise.
                let angle_norm = cmd.rotate_angle_deg.rem_euclid(360.0);
                if (angle_norm - 180.0).abs() < 1e-3 {
                    (min_x, min_y, max_x, max_y, q.u1, q.v1, q.u0, q.v0)
                } else {
                    (min_x, min_y, max_x, max_y, q.u0, q.v0, q.u1, q.v1)
                }
            }
        };

        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        // Exact pixel-center coverage check against scissor clip (culls zero-pixel quads).
        let px_start = ((x0 - 0.5_f32).ceil() as i32).max(clip[0]);
        let px_end = ((x1 - 0.5_f32).ceil() as i32).min(clip[2]);
        let py_start = ((y0 - 0.5_f32).ceil() as i32).max(clip[1]);
        let py_end = ((y1 - 0.5_f32).ceil() as i32).min(clip[3]);
        if px_start >= px_end || py_start >= py_end {
            continue;
        }

        let mut wire_tex_id = fallback_wire_tex_id;
        if let Some((tid, t, rx, ry, rw, rh)) = atlas_region {
            let rect_opt = match resolved_atlas_rect {
                Some(r) => r,
                None => {
                    let prev_w = static_atlas.width();
                    let prev_h = static_atlas.height();
                    let inserted = static_atlas.get_or_insert_region(tid, t, rx, ry, rw, rh);
                    let r = if let Some((rect, grew)) = inserted {
                        if grew && prev_w > 0 && prev_h > 0 {
                            let sx = (prev_w as f32) / (static_atlas.width() as f32);
                            let sy = (prev_h as f32) / (static_atlas.height() as f32);
                            for prev_q in out.iter_mut() {
                                if prev_q.tex_id == TEX_ID_STATIC_ATLAS {
                                    prev_q.u0 *= sx;
                                    prev_q.u1 *= sx;
                                    prev_q.v0 *= sy;
                                    prev_q.v1 *= sy;
                                }
                            }
                        }
                        Some(rect)
                    } else {
                        None
                    };
                    resolved_atlas_rect = Some(r);
                    r
                }
            };
            if let Some(rect) = rect_opt {
                let [au0, av0, au1, av1] =
                    static_atlas.remap_uvs(rect, t.width, t.height, u0, v0, u1, v1);
                u0 = au0;
                v0 = av0;
                u1 = au1;
                v1 = av1;
                wire_tex_id = TEX_ID_STATIC_ATLAS;
            }
        }

        out.push(GpuQuad {
            x0,
            y0,
            x1,
            y1,
            u0,
            v0,
            u1,
            v1,
            clip_x0: clip16[0],
            clip_y0: clip16[1],
            clip_x1: clip16[2],
            clip_y1: clip16[3],
            rgba,
            tex_id: wire_tex_id,
            flags,
        });
    }
}

/// Emit solid fill + 1px border quads for a debug-tinted [`PlaceholderDrawCmd`].
pub fn emit_placeholder_gpu_quads(
    cmd: &PlaceholderDrawCmd,
    batch_scissor: Option<[f32; 4]>,
    gui_data: &GuiData,
    out: &mut Vec<GpuQuad>,
) {
    let Some(tint) = cmd.debug_tint else {
        return;
    };
    if cmd.size[0] <= 0.0 || cmd.size[1] <= 0.0 || tint[3] <= 0.0_f32 {
        return;
    }
    let Some(clip) = resolve_clip_bounds(
        gui_data.phys_w,
        gui_data.phys_h,
        gui_data,
        batch_scissor,
        cmd.scissor,
    ) else {
        return;
    };

    let gs = gui_data.gui_scale;
    let x0 = cmd.pos[0] * gs;
    let y0 = cmd.pos[1] * gs;
    let x1 = (cmd.pos[0] + cmd.size[0]) * gs;
    let y1 = (cmd.pos[1] + cmd.size[1]) * gs;

    let raw_px_start = ((x0 - 0.5_f32).ceil() as i32).max(0);
    let raw_px_end = ((x1 - 0.5_f32).ceil() as i32).min(gui_data.phys_w as i32);
    let raw_py_start = (y0 - 0.5_f32).ceil() as i32;
    let raw_py_end = (y1 - 0.5_f32).ceil() as i32;

    if raw_px_start.max(clip[0]) >= raw_px_end.min(clip[2])
        || raw_py_start.max(clip[1]) >= raw_py_end.min(clip[3])
    {
        return;
    }

    let clip16 = clip_i32_to_i16(clip);
    let fill_rgba = pack_rgba_u32(tint);
    let border_rgba = pack_rgba_u32([tint[0], tint[1], tint[2], (tint[3] * 2.0).min(1.0)]);

    let push_solid = |out: &mut Vec<GpuQuad>, bx0: i32, by0: i32, bx1: i32, by1: i32, rgba: u32| {
        if bx1 > bx0 && by1 > by0 && (rgba >> 24) != 0 {
            let cx0 = bx0.max(clip[0]);
            let cx1 = bx1.min(clip[2]);
            let cy0 = by0.max(clip[1]);
            let cy1 = by1.min(clip[3]);
            if cx1 > cx0 && cy1 > cy0 {
                out.push(GpuQuad {
                    x0: bx0 as f32,
                    y0: by0 as f32,
                    x1: bx1 as f32,
                    y1: by1 as f32,
                    u0: 0.0,
                    v0: 0.0,
                    u1: 1.0,
                    v1: 1.0,
                    clip_x0: clip16[0],
                    clip_y0: clip16[1],
                    clip_x1: clip16[2],
                    clip_y1: clip16[3],
                    rgba,
                    tex_id: TEX_ID_WHITE,
                    flags: 0,
                });
            }
        }
    };

    // Exact parity with `rasterize_placeholder`: 1px border with `border_tint`, interior with `tint`.
    push_solid(out, raw_px_start, raw_py_start, raw_px_end, raw_py_start + 1, border_rgba);
    if raw_py_end - raw_py_start > 1 {
        push_solid(out, raw_px_start, raw_py_end - 1, raw_px_end, raw_py_end, border_rgba);
    }
    if raw_py_end - raw_py_start > 2 {
        push_solid(out, raw_px_start, raw_py_start + 1, raw_px_start + 1, raw_py_end - 1, border_rgba);
        if raw_px_end - raw_px_start > 1 {
            push_solid(out, raw_px_end - 1, raw_py_start + 1, raw_px_end, raw_py_end - 1, border_rgba);
        }
        if raw_px_end - raw_px_start > 2 {
            push_solid(out, raw_px_start + 1, raw_py_start + 1, raw_px_end - 1, raw_py_end - 1, fill_rgba);
        }
    }
}

/// Emit a single [`GpuQuad`] for a glyph (packing into [`GlyphAtlas`] by slice reference,
/// zero `Vec<u8>` cloning) and automatically rescaling earlier `tex_id == 1` quads if the
/// atlas grows mid-frame.
#[allow(clippy::too_many_arguments)]
pub fn emit_glyph_gpu_quad(
    pos: [f32; 2],
    size: [f32; 2],
    eff_color: [f32; 4],
    glyph_w: u32,
    glyph_h: u32,
    is_rgba: bool,
    pixels: &[u8],
    bilinear: bool,
    local_uv: [f32; 4],
    batch_scissor: Option<[f32; 4]>,
    cmd_scissor: Option<[f32; 4]>,
    gui_data: &GuiData,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuQuad>,
) {
    if eff_color[3] <= 0.0_f32 || size[0] <= 0.0 || size[1] <= 0.0 || glyph_w == 0 || glyph_h == 0 {
        return;
    }
    let rgba = pack_rgba_u32(eff_color);
    if (rgba >> 24) == 0 {
        return;
    }
    let Some(clip) = resolve_clip_bounds(
        gui_data.phys_w,
        gui_data.phys_h,
        gui_data,
        batch_scissor,
        cmd_scissor,
    ) else {
        return;
    };

    let gs = gui_data.gui_scale;
    let x0 = pos[0] * gs;
    let y0 = pos[1] * gs;
    let x1 = (pos[0] + size[0]) * gs;
    let y1 = (pos[1] + size[1]) * gs;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let px_start = ((x0 - 0.5_f32).ceil() as i32).max(clip[0]);
    let px_end = ((x1 - 0.5_f32).ceil() as i32).min(clip[2]);
    let py_start = ((y0 - 0.5_f32).ceil() as i32).max(clip[1]);
    let py_end = ((y1 - 0.5_f32).ceil() as i32).min(clip[3]);
    if px_start >= px_end || py_start >= py_end {
        return;
    }

    let prev_w = atlas.width();
    let prev_h = atlas.height();
    let Some((rect, grew)) = atlas.get_or_insert(glyph_w, glyph_h, is_rgba, pixels) else {
        return;
    };
    if grew && prev_w > 0 && prev_h > 0 {
        let sx = (prev_w as f32) / (atlas.width() as f32);
        let sy = (prev_h as f32) / (atlas.height() as f32);
        for q in out.iter_mut() {
            if q.tex_id == TEX_ID_GLYPH_ATLAS {
                q.u0 *= sx;
                q.u1 *= sx;
                q.v0 *= sy;
                q.v1 *= sy;
            }
        }
    }

    let [u0, v0, u1, v1] = atlas.atlas_uvs(rect, local_uv);
    let clip16 = clip_i32_to_i16(clip);
    let flags = if bilinear { QUAD_FLAG_BILINEAR } else { 0 };

    out.push(GpuQuad {
        x0,
        y0,
        x1,
        y1,
        u0,
        v0,
        u1,
        v1,
        clip_x0: clip16[0],
        clip_y0: clip16[1],
        clip_x1: clip16[2],
        clip_y1: clip16[3],
        rgba,
        tex_id: TEX_ID_GLYPH_ATLAS,
        flags,
    });
}

/// Encode a slice of [`GpuQuad`]s into the exact `MUDL` v2 little-endian binary format
/// (`<4sIIIIII` 28-byte header + `quad_count * 48` quad bytes).
pub fn encode_mudl_quads(
    fb_w: u32,
    fb_h: u32,
    glyph_atlas_gen: u32,
    static_atlas_gen: u32,
    quads: &[GpuQuad],
    out_buf: &mut Vec<u8>,
) {
    let total_bytes = MUDL_HEADER_BYTES + quads.len() * MUDL_QUAD_BYTES;
    out_buf.clear();
    out_buf.reserve(total_bytes);

    out_buf.extend_from_slice(&MUDL_MAGIC);
    out_buf.extend_from_slice(&MUDL_VERSION.to_le_bytes());
    out_buf.extend_from_slice(&fb_w.to_le_bytes());
    out_buf.extend_from_slice(&fb_h.to_le_bytes());
    out_buf.extend_from_slice(&(quads.len() as u32).to_le_bytes());
    out_buf.extend_from_slice(&glyph_atlas_gen.to_le_bytes());
    out_buf.extend_from_slice(&static_atlas_gen.to_le_bytes());

    for q in quads {
        q.write_le(out_buf);
    }
}

/// Export an entire [`DisplayList`] into a binary `MUDL` v2 buffer.
///
/// Returns the number of exported quads.
pub fn export_display_list_to_mudl(
    display_list: &DisplayList,
    textures: &TextureStore,
    gui_data: &GuiData,
    glyph_atlas: &mut GlyphAtlas,
    static_atlas: &mut StaticAtlas,
    no_text: bool,
    out_buf: &mut Vec<u8>,
) -> u32 {
    let mut quads = Vec::new();
    for batch in &display_list.batches {
        if batch.is_empty() || batch.is_degenerate_scissor() || batch.alpha <= 0.0_f32 {
            continue;
        }
        // Queue 1: Sprites
        for cmd in &batch.sprites {
            emit_sprite_gpu_quads(
                cmd,
                batch.tint_color,
                batch.alpha,
                batch.scissor,
                textures,
                gui_data,
                static_atlas,
                &mut quads,
            );
        }
        // Queue 2: Placeholders
        for ph in &batch.placeholders {
            emit_placeholder_gpu_quads(ph, batch.scissor, gui_data, &mut quads);
        }
        // Queue 3: Glyphs
        if !no_text {
            for cmd in &batch.glyphs {
                emit_glyph_quad_cmd(
                    cmd,
                    batch.alpha,
                    batch.scissor,
                    gui_data,
                    glyph_atlas,
                    &mut quads,
                );
            }
        }
    }
    let count = quads.len() as u32;
    encode_mudl_quads(
        gui_data.phys_w,
        gui_data.phys_h,
        glyph_atlas.generation(),
        static_atlas.generation(),
        &quads,
        out_buf,
    );
    count
}

fn emit_glyph_quad_cmd(
    cmd: &GlyphQuadCmd,
    batch_alpha: f32,
    batch_scissor: Option<[f32; 4]>,
    gui_data: &GuiData,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuQuad>,
) {
    let eff_color = [
        cmd.color[0],
        cmd.color[1],
        cmd.color[2],
        cmd.color[3] * batch_alpha,
    ];
    emit_glyph_gpu_quad(
        cmd.pos,
        cmd.size,
        eff_color,
        cmd.glyph_w,
        cmd.glyph_h,
        cmd.is_rgba,
        &cmd.pixels,
        cmd.bilinear,
        cmd.local_uv,
        batch_scissor,
        cmd.scissor,
        gui_data,
        atlas,
        out,
    );
}

/// Decode a `MUDL` v2 binary buffer into `(MudlHeader, Vec<GpuQuad>)`.
pub fn decode_mudl_buffer(buf: &[u8]) -> Option<(MudlHeader, Vec<GpuQuad>)> {
    if buf.len() < MUDL_HEADER_BYTES || buf[0..4] != MUDL_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if version != MUDL_VERSION {
        return None;
    }
    let fb_w = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
    let fb_h = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
    let quad_count = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
    let glyph_atlas_gen = u32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]);
    let static_atlas_gen = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]);

    let expected_len =
        MUDL_HEADER_BYTES.checked_add((quad_count as usize).checked_mul(MUDL_QUAD_BYTES)?)?;
    if buf.len() != expected_len {
        return None;
    }

    let mut quads = Vec::with_capacity(quad_count as usize);
    let mut off = MUDL_HEADER_BYTES;
    for _ in 0..quad_count {
        quads.push(GpuQuad::read_le(&buf[off..off + MUDL_QUAD_BYTES])?);
        off += MUDL_QUAD_BYTES;
    }
    Some((
        MudlHeader {
            version,
            fb_w,
            fb_h,
            quad_count,
            glyph_atlas_gen,
            static_atlas_gen,
        },
        quads,
    ))
}

#[inline]
fn resolve_wrap_coord(i: i64, dim: u32, wrap: WrapMode) -> u32 {
    let d = dim as i64;
    match wrap {
        WrapMode::Clamp => i.clamp(0, d - 1) as u32,
        WrapMode::Repeat => i.rem_euclid(d) as u32,
    }
}

#[inline]
fn fetch_slice_rgba_f32(pixels: &[u8], w: u32, x: u32, y: u32) -> [f32; 4] {
    const INV_255: f32 = 1.0_f32 / 255.0_f32;
    let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
    [
        (pixels[idx] as f32) * INV_255,
        (pixels[idx + 1] as f32) * INV_255,
        (pixels[idx + 2] as f32) * INV_255,
        (pixels[idx + 3] as f32) * INV_255,
    ]
}

#[inline]
fn sample_slice_nearest(pixels: &[u8], w: u32, h: u32, u: f32, v: f32, wrap: WrapMode) -> [f32; 4] {
    let tx = (u * (w as f32)).floor() as i64;
    let ty = (v * (h as f32)).floor() as i64;
    let x = resolve_wrap_coord(tx, w, wrap);
    let y = resolve_wrap_coord(ty, h, wrap);
    fetch_slice_rgba_f32(pixels, w, x, y)
}

#[inline]
fn sample_slice_bilinear(pixels: &[u8], w: u32, h: u32, u: f32, v: f32, wrap: WrapMode) -> [f32; 4] {
    let tx = u * (w as f32) - 0.5_f32;
    let ty = v * (h as f32) - 0.5_f32;
    let x0_i = tx.floor() as i64;
    let y0_i = ty.floor() as i64;
    let fx = tx - (x0_i as f32);
    let fy = ty - (y0_i as f32);

    let x0 = resolve_wrap_coord(x0_i, w, wrap);
    let x1 = resolve_wrap_coord(x0_i + 1, w, wrap);
    let y0 = resolve_wrap_coord(y0_i, h, wrap);
    let y1 = resolve_wrap_coord(y0_i + 1, h, wrap);

    let c00 = fetch_slice_rgba_f32(pixels, w, x0, y0);
    let c10 = fetch_slice_rgba_f32(pixels, w, x1, y0);
    let c01 = fetch_slice_rgba_f32(pixels, w, x0, y1);
    let c11 = fetch_slice_rgba_f32(pixels, w, x1, y1);

    let w00 = (1.0_f32 - fx) * (1.0_f32 - fy);
    let w10 = fx * (1.0_f32 - fy);
    let w01 = (1.0_f32 - fx) * fy;
    let w11 = fx * fy;

    [
        c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11,
        c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11,
        c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11,
        c00[3] * w00 + c10[3] * w10 + c01[3] * w01 + c11[3] * w11,
    ]
}

/// Reference software rasterizer for a `MUDL` v2 binary buffer + texture lookup closure.
///
/// Mirrors the exact WebGL2 fragment/blend pipeline (`SRC_ALPHA, ONE_MINUS_SRC_ALPHA` for RGB;
/// `ONE, ONE_MINUS_SRC_ALPHA` for A) with zero texture-buffer cloning so tests can assert
/// pixel parity directly against [`crate::rasterizer::rasterize_into`].
pub fn rasterize_mudl_software<'a, F>(
    buf: &[u8],
    get_texture: F,
    bg_rgba: [u8; 4],
) -> Option<Framebuffer>
where
    F: Fn(u16) -> Option<(u32, u32, &'a [u8])>,
{
    let (hdr, quads) = decode_mudl_buffer(buf)?;
    let mut fb = Framebuffer::with_clear_color(hdr.fb_w, hdr.fb_h, bg_rgba);
    const INV_255: f32 = 1.0_f32 / 255.0_f32;

    for q in &quads {
        let w = q.x1 - q.x0;
        let h = q.y1 - q.y0;
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        let cx0 = (q.clip_x0 as i32).clamp(0, hdr.fb_w as i32);
        let cy0 = (q.clip_y0 as i32).clamp(0, hdr.fb_h as i32);
        let cx1 = (q.clip_x1 as i32).clamp(0, hdr.fb_w as i32);
        let cy1 = (q.clip_y1 as i32).clamp(0, hdr.fb_h as i32);
        let px_start = ((q.x0 - 0.5_f32).ceil() as i32).max(cx0);
        let px_end = ((q.x1 - 0.5_f32).ceil() as i32).min(cx1);
        let py_start = ((q.y0 - 0.5_f32).ceil() as i32).max(cy0);
        let py_end = ((q.y1 - 0.5_f32).ceil() as i32).min(cy1);
        if px_start >= px_end || py_start >= py_end {
            continue;
        }

        let tint = [
            ((q.rgba & 0xFF) as f32) * INV_255,
            (((q.rgba >> 8) & 0xFF) as f32) * INV_255,
            (((q.rgba >> 16) & 0xFF) as f32) * INV_255,
            (((q.rgba >> 24) & 0xFF) as f32) * INV_255,
        ];
        if tint[3] <= 0.0 {
            continue;
        }
        let bilinear = (q.flags & QUAD_FLAG_BILINEAR) != 0;
        let grayscale = (q.flags & QUAD_FLAG_GRAYSCALE) != 0;
        let wrap = if (q.flags & QUAD_FLAG_REPEAT_UV) != 0 {
            WrapMode::Repeat
        } else {
            WrapMode::Clamp
        };

        if q.tex_id == TEX_ID_WHITE {
            let src = apply_sprite_material_tint([1.0, 1.0, 1.0, 1.0], tint, grayscale);
            for py in py_start..py_end {
                for px in px_start..px_end {
                    fb.blend_pixel(px as u32, py as u32, src);
                }
            }
            continue;
        }

        let Some((tw, th, pixels)) = get_texture(q.tex_id) else {
            continue;
        };
        let expected = (tw as usize).saturating_mul(th as usize).saturating_mul(4);
        if tw == 0 || th == 0 || pixels.len() < expected {
            continue;
        }

        let x0_64 = q.x0 as f64;
        let y0_64 = q.y0 as f64;
        let w64 = (q.x1 as f64) - x0_64;
        let h64 = (q.y1 as f64) - y0_64;
        let u0_64 = q.u0 as f64;
        let v0_64 = q.v0 as f64;
        let du_64 = (q.u1 as f64) - u0_64;
        let dv_64 = (q.v1 as f64) - v0_64;

        for py in py_start..py_end {
            let ty = ((py as f64) + 0.5_f64 - y0_64) / h64;
            let v = (v0_64 + ty * dv_64) as f32;
            for px in px_start..px_end {
                let tx = ((px as f64) + 0.5_f64 - x0_64) / w64;
                let u = (u0_64 + tx * du_64) as f32;
                let diffuse = if bilinear {
                    sample_slice_bilinear(pixels, tw, th, u, v, wrap)
                } else {
                    sample_slice_nearest(pixels, tw, th, u, v, wrap)
                };
                let src = apply_sprite_material_tint(diffuse, tint, grayscale);
                fb.blend_pixel(px as u32, py as u32, src);
            }
        }
    }

    Some(fb)
}

/// Alias for [`rasterize_mudl_software`].
#[inline]
pub fn rasterize_mudl_reference<'a, F>(
    buf: &[u8],
    get_texture: F,
    bg_rgba: [u8; 4],
) -> Option<Framebuffer>
where
    F: Fn(u16) -> Option<(u32, u32, &'a [u8])>,
{
    rasterize_mudl_software(buf, get_texture, bg_rgba)
}
