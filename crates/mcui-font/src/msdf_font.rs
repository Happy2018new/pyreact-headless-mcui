use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use image::RgbaImage;

use crate::asset_provider::FontAssetProvider;
use crate::error::{FontError, FontResult};
use crate::glyph::{GlyphPixels, RasterizedGlyph};

/// Exact `.fontdata` byte size: `4`-byte `u32_le` header + `256 * 4`-byte `f32_le` advances.
pub const MSDF_FONTDATA_LEN: usize = 4 + 256 * 4;

/// Distance field pixel range inside each `64x64` MSDF cell in `smooth_XX.png`
/// (empirically verified from `smooth_00.png` edge gradient `~30/255` per texel -> `px_range = 8.0`).
pub const MSDF_PX_RANGE: f32 = 8.0;

/// Cell size in font-local units matching NetEase 3.11 `OldSmoothFont` (`8.0` units inside `10.0` line height,
/// verified against real NetEase 3.11 renders of `"2048"`, `"Count: 0"`, and `"Arrow keys / WASD / Gamepad stick"`).
pub const MSDF_CELL_FONT_UNITS: f32 = 8.0;

/// Line height in font-local units matching `BitmapFont` (`10.0f`).
pub const MSDF_LINE_HEIGHT: f32 = 10.0;

/// Vertical alignment offset in font-local units (`0.0f`: verified to the single physical pixel on
/// real NetEase 3.11 `'2048'` at `y=143` and `'Count: 0'` at `y=379`).
pub const MSDF_Y_OFFSET: f32 = 0.0;

struct MsdfPageMetrics {
    header: u32,
    advances: [f32; 256],
}

/// Exact Bedrock `MsdfSmoothFont` (`vanilla/font/smooth/`, `OldSmoothFont` / `"font_type": "smooth"`):
/// - Parses `font/smooth/remapping.dat` (`31,232` consecutive `(u16_le src_cp, u16_le slot)` pairs)
/// - Lazily loads `smooth_XX.fontdata` (`u32_le header + 256 * f32_le` normalized advances)
/// - Lazily loads `smooth_XX.png` (`1024x1024` RGBA8, `16x16` grid of `64x64` MSDF cells)
/// - Decodes MSDF cell into smooth anti-aliased alpha via `sd = median(r, g, b)` +
///   screen-space `px_range` ramp `clamp((sd - 0.5) * screen_px_range + 0.5, 0.0, 1.0)`.
pub struct MsdfSmoothFont {
    provider: Rc<dyn FontAssetProvider>,
    file_prefix: String,
    remapping: HashMap<u16, u16>,
    cell_font_units: f32,
    px_range: f32,
    page_metrics: RefCell<HashMap<u8, Option<MsdfPageMetrics>>>,
    page_images: RefCell<HashMap<u8, Option<RgbaImage>>>,
    glyph_cache: RefCell<HashMap<(u16, u32), Rc<RasterizedGlyph>>>,
}

impl MsdfSmoothFont {
    /// Load an `MsdfSmoothFont` using the pack-relative prefix (e.g. `"font/smooth/smooth_"`).
    /// Automatically resolves `remapping.dat` in the same directory (`"font/smooth/remapping.dat"`).
    pub fn load(provider: Rc<dyn FontAssetProvider>, file_prefix: &str) -> FontResult<Self> {
        let remap_path = match file_prefix.rfind('/') {
            Some(pos) => format!("{}/remapping.dat", &file_prefix[..pos]),
            None => "remapping.dat".to_string(),
        };

        let remapping = if let Some(bytes) = provider.read_bytes(&remap_path) {
            parse_remapping_dat(&bytes, &remap_path)?
        } else {
            HashMap::new()
        };

        Ok(Self {
            provider,
            file_prefix: file_prefix.to_string(),
            remapping,
            cell_font_units: MSDF_CELL_FONT_UNITS,
            px_range: MSDF_PX_RANGE,
            page_metrics: RefCell::new(HashMap::new()),
            page_images: RefCell::new(HashMap::new()),
            glyph_cache: RefCell::new(HashMap::new()),
        })
    }

    /// Number of entries parsed from `remapping.dat` (`31,232` in vanilla NetEase 3.11).
    pub fn remapping_len(&self) -> usize {
        self.remapping.len()
    }

    /// Map a Unicode scalar value to its remapped MSDF slot `(page << 8) | cell`.
    ///
    /// Codepoints present in `remapping.dat` (e.g. `'人' 0x4EBA -> 0x2100`) return the remapped slot;
    /// other BMP codepoints (`0x0000..=0xFFFF`, e.g. ASCII `'A' 0x0041`) map directly to themselves.
    #[inline]
    pub fn remap_codepoint(&self, cp: u32) -> Option<u16> {
        let cp = if cp == 0xA0 || cp == 0x00 { 0x20 } else { cp };
        if cp > 0xFFFF {
            return None;
        }
        let src = cp as u16;
        Some(self.remapping.get(&src).copied().unwrap_or(src))
    }

    /// Return the raw normalized advance width (`0.0..1.0`) stored in `smooth_XX.fontdata`
    /// (e.g. `' ' = 0.19089574`, `'A' = 0.469163`, `'人' = 0.90739846`).
    pub fn raw_advance(&self, cp: u32) -> Option<f32> {
        let slot = self.remap_codepoint(cp)?;
        let page = (slot >> 8) as u8;
        let cell = (slot & 0xFF) as usize;
        self.ensure_page_metrics(page);
        let metrics = self.page_metrics.borrow();
        metrics
            .get(&page)
            .and_then(|opt| opt.as_ref())
            .map(|m| m.advances[cell])
    }

    /// Return the `u32` header stored at bytes `0..4` of `smooth_XX.fontdata`.
    pub fn page_header(&self, page: u8) -> Option<u32> {
        self.ensure_page_metrics(page);
        self.page_metrics
            .borrow()
            .get(&page)
            .and_then(|opt| opt.as_ref())
            .map(|m| m.header)
    }

    /// Line height in font-local units (`10.0f`).
    #[inline]
    pub const fn line_height(&self) -> f32 {
        MSDF_LINE_HEIGHT
    }

    /// Build scale (`1.0f`).
    #[inline]
    pub const fn build_scale(&self) -> f32 {
        1.0
    }

    /// Smooth MSDF fonts do not snap glyph coordinates to integer pixels.
    #[inline]
    pub const fn should_snap_to_pixel(&self) -> bool {
        false
    }

    #[inline]
    pub fn cell_font_units(&self) -> f32 {
        self.cell_font_units
    }

    #[inline]
    pub fn set_cell_font_units(&mut self, units: f32) {
        if units > 0.0 {
            self.cell_font_units = units;
            self.glyph_cache.borrow_mut().clear();
        }
    }

    /// Returns `true` if `cp` resolves to an existing `smooth_XX.fontdata` page with positive advance.
    pub fn supports_char(&self, cp: u32) -> bool {
        if cp == b'\n' as u32 || cp == b'\r' as u32 {
            return true;
        }
        matches!(self.raw_advance(cp), Some(w) if w > 0.0)
    }

    /// Advance width in font-local units (`raw_advance * cell_font_units`).
    pub fn char_width(&self, cp: u32) -> Option<f32> {
        let raw = self.raw_advance(cp)?;
        if raw > 0.0 {
            Some(raw * self.cell_font_units)
        } else {
            None
        }
    }

    /// Decode (and cache) the MSDF glyph cell for `cp` into a crisp anti-aliased `Alpha8` bitmap
    /// at `px_per_font_unit` screen pixels per font-local unit.
    ///
    /// Pass `px_per_font_unit <= 0.0` to decode at native `64x64` cell resolution.
    pub fn rasterize_glyph(&self, cp: u32, px_per_font_unit: f32) -> Option<Rc<RasterizedGlyph>> {
        let slot = self.remap_codepoint(cp)?;
        let raw_adv = self.raw_advance(cp)?;
        if raw_adv <= 0.0 {
            return None;
        }
        let advance = raw_adv * self.cell_font_units;

        // Space has advance but no ink
        if cp == 0x20 || cp == 0xA0 || cp == 0x00 {
            return Some(Rc::new(RasterizedGlyph::empty(advance)));
        }

        let out_dim = if px_per_font_unit > 0.0 {
            (self.cell_font_units * px_per_font_unit)
                .ceil()
                .clamp(4.0, 256.0) as u32
        } else {
            64
        };

        let cache_key = (slot, out_dim);
        if let Some(cached) = self.glyph_cache.borrow().get(&cache_key) {
            return Some(Rc::clone(cached));
        }

        let page = (slot >> 8) as u8;
        let cell = (slot & 0xFF) as u8;
        self.ensure_page_image(page);

        let decoded = {
            let images = self.page_images.borrow();
            let img = images.get(&page).and_then(|opt| opt.as_ref())?;
            decode_msdf_cell(
                img,
                cell,
                out_dim,
                self.px_range,
                self.cell_font_units,
                advance,
            )
        };

        let rc = Rc::new(decoded);
        self.glyph_cache
            .borrow_mut()
            .insert(cache_key, Rc::clone(&rc));
        Some(rc)
    }

    fn ensure_page_metrics(&self, page: u8) {
        if self.page_metrics.borrow().contains_key(&page) {
            return;
        }
        let path = format!("{}{:02X}.fontdata", self.file_prefix, page);
        let parsed = self
            .provider
            .read_bytes(&path)
            .and_then(|bytes| parse_fontdata(&bytes).ok());
        self.page_metrics.borrow_mut().insert(page, parsed);
    }

    fn ensure_page_image(&self, page: u8) {
        if self.page_images.borrow().contains_key(&page) {
            return;
        }
        let path = format!("{}{:02X}.png", self.file_prefix, page);
        let loaded = self
            .provider
            .read_bytes(&path)
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .map(|img| img.to_rgba8());
        self.page_images.borrow_mut().insert(page, loaded);
    }
}

/// Parse `font/smooth/remapping.dat`: consecutive `(u16_le src_cp, u16_le remapped_slot)` pairs.
pub fn parse_remapping_dat(bytes: &[u8], path: &str) -> FontResult<HashMap<u16, u16>> {
    if bytes.len() % 4 != 0 {
        return Err(FontError::MsdfFormat {
            path: path.to_string(),
            reason: format!(
                "remapping.dat byte length {} is not a multiple of 4",
                bytes.len()
            ),
        });
    }
    let count = bytes.len() / 4;
    let mut map = HashMap::with_capacity(count);
    for chunk in bytes.chunks_exact(4) {
        let src = u16::from_le_bytes([chunk[0], chunk[1]]);
        let dst = u16::from_le_bytes([chunk[2], chunk[3]]);
        map.insert(src, dst);
    }
    Ok(map)
}

/// Parse `smooth_XX.fontdata`: `u32_le header` + `256 * f32_le` normalized advance widths.
fn parse_fontdata(bytes: &[u8]) -> FontResult<MsdfPageMetrics> {
    if bytes.len() < MSDF_FONTDATA_LEN {
        return Err(FontError::MsdfFormat {
            path: "smooth_XX.fontdata".to_string(),
            reason: format!(
                "expected at least {} bytes, got {}",
                MSDF_FONTDATA_LEN,
                bytes.len()
            ),
        });
    }
    let header = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let mut advances = [0.0_f32; 256];
    for (i, slot) in advances.iter_mut().enumerate() {
        let off = 4 + i * 4;
        *slot = f32::from_le_bytes([
            bytes[off],
            bytes[off + 1],
            bytes[off + 2],
            bytes[off + 3],
        ]);
    }
    Ok(MsdfPageMetrics { header, advances })
}

/// Standard 3-channel MSDF median (`max(min(r, g), min(max(r, g), b))`).
#[inline]
pub fn msdf_median(r: f32, g: f32, b: f32) -> f32 {
    r.min(g).max(r.max(g).min(b))
}

/// Decode a single `cell` from a `16x16` MSDF atlas sheet into an `out_dim x out_dim`
/// smooth anti-aliased `Alpha8` [`RasterizedGlyph`].
fn decode_msdf_cell(
    atlas: &RgbaImage,
    cell: u8,
    out_dim: u32,
    px_range: f32,
    cell_font_units: f32,
    advance: f32,
) -> RasterizedGlyph {
    let cell_w = (atlas.width() >> 4).max(1);
    let cell_h = (atlas.height() >> 4).max(1);
    let col = (cell & 0x0F) as u32;
    let row = ((cell >> 4) & 0x0F) as u32;
    let base_x = (col * cell_w) as f32;
    let base_y = (row * cell_h) as f32;

    // Screen-space distance range: clamp >= 1.0 to preserve crisp edges at small sizes
    let screen_px_range = (px_range * (out_dim as f32 / cell_w as f32)).max(1.0);

    let mut alpha = vec![0u8; (out_dim * out_dim) as usize];
    let inv_out = 1.0_f32 / (out_dim as f32);
    let cw_f = cell_w as f32;
    let ch_f = cell_h as f32;
    let max_lx = (cell_w - 1) as f32;
    let max_ly = (cell_h - 1) as f32;

    for oy in 0..out_dim {
        // Sample at texel center, clamped strictly inside the cell to prevent neighbor bleed
        let ly = (((oy as f32 + 0.5) * inv_out) * ch_f - 0.5).clamp(0.0, max_ly);
        let y0 = ly.floor() as u32;
        let y1 = (y0 + 1).min(cell_h - 1);
        let fy = ly - (y0 as f32);
        let ay0 = (base_y as u32) + y0;
        let ay1 = (base_y as u32) + y1;

        for ox in 0..out_dim {
            let lx = (((ox as f32 + 0.5) * inv_out) * cw_f - 0.5).clamp(0.0, max_lx);
            let x0 = lx.floor() as u32;
            let x1 = (x0 + 1).min(cell_w - 1);
            let fx = lx - (x0 as f32);
            let ax0 = (base_x as u32) + x0;
            let ax1 = (base_x as u32) + x1;

            let p00 = atlas.get_pixel(ax0, ay0).0;
            let p10 = atlas.get_pixel(ax1, ay0).0;
            let p01 = atlas.get_pixel(ax0, ay1).0;
            let p11 = atlas.get_pixel(ax1, ay1).0;

            let r = bilerp_u8(p00[0], p10[0], p01[0], p11[0], fx, fy) * (1.0 / 255.0);
            let g = bilerp_u8(p00[1], p10[1], p01[1], p11[1], fx, fy) * (1.0 / 255.0);
            let b = bilerp_u8(p00[2], p10[2], p01[2], p11[2], fx, fy) * (1.0 / 255.0);

            let sd = msdf_median(r, g, b);
            let cov = ((sd - 0.5) * screen_px_range + 0.5).clamp(0.0, 1.0);
            alpha[(oy * out_dim + ox) as usize] = (cov * 255.0 + 0.5) as u8;
        }
    }

    let u0 = (col as f32) / 16.0;
    let v0 = (row as f32) / 16.0;
    let uv = [u0, v0, u0 + 1.0 / 16.0, v0 + 1.0 / 16.0];

    RasterizedGlyph {
        width: out_dim,
        height: out_dim,
        x_off: 0.0,
        y_off: MSDF_Y_OFFSET,
        quad_w: cell_font_units,
        quad_h: cell_font_units,
        advance,
        uv,
        local_uv: [0.0, 0.0, 1.0, 1.0],
        is_color: false,
        pixels: GlyphPixels::Alpha8(alpha),
    }
}

#[inline]
fn bilerp_u8(c00: u8, c10: u8, c01: u8, c11: u8, fx: f32, fy: f32) -> f32 {
    let top = (c00 as f32) + ((c10 as f32) - (c00 as f32)) * fx;
    let bot = (c01 as f32) + ((c11 as f32) - (c01 as f32)) * fx;
    top + (bot - top) * fy
}
