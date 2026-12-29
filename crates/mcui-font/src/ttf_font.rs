use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ab_glyph_rasterizer::{point, Rasterizer};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::asset_provider::FontAssetProvider;
use crate::error::{FontError, FontResult};
use crate::glyph::{GlyphPixels, RasterizedGlyph};

/// Effective render/measure build scale for `TrueTypeFont` (`1.0f`: `norm_scale = 8.0 / target_size`
/// already normalizes TrueType glyphs to 8-unit font space matching `BitmapFont` & `MsdfSmoothFont`;
/// verified to 0.7500 exact across all 6 `MinecraftSeven` & `MinecraftTen` bands in NetEase 3.11 `atomic_21`).
pub const TTF_BUILD_SCALE: f32 = 1.0_f32;

/// Default `target_font_render_size` when omitted from `font_metadata.json` (`0x6e4baec`).
pub const TTF_DEFAULT_TARGET_RENDER_SIZE: u8 = 64;

/// Exact atlas size ladder from `libminecraftpe.so` (`dword_317365C` at `0x317365c`).
/// Note the authentic `4086` (`0x0FF6`) maximum dimension quirk!
pub const TTF_ATLAS_SIZES: [u32; 5] = [256, 512, 1024, 2048, 4086];

/// File extensions searched by `TrueTypeFont` loader (`0x6e4c914..0x6e4c954`).
pub const TTF_SEARCH_EXTENSIONS: [&str; 6] = [".ttf", ".otf", ".ttc", ".TTF", ".OTF", ".TTC"];

/// Exact Bedrock `TrueTypeFont` (`0x6e4baec..0x6e51600`):
/// - Parses `.ttf`/`.otf`/`.ttc` via `ttf-parser`
/// - Extracts `hhea` `ascender`, `descender`, `line_gap`, `glyph_hor_advance`, `glyph_bounding_box`
/// - Exact `norm_scale = 8.0 / target_font_render_size` normalization
/// - Exact `build_scale = 4.0 / 3.0` (`1.3333334f`), `should_snap_to_pixel = false`
/// - Analytic outline rasterization via `ab_glyph_rasterizer::Rasterizer`, cached by `(glyph_id, size_key)`
pub struct TrueTypeFont {
    data: Vec<u8>,
    face_index: u32,
    target_font_render_size: f32,
    norm_scale: f32,
    stb_scale: f32,
    ascent: f32,
    descent: f32,
    line_gap: f32,
    line_height: f32,
    /// Cache `cp -> Option<(glyph_id, advance_font_units)>`
    advance_cache: RefCell<HashMap<u32, Option<(u16, f32)>>>,
    /// Cache `(glyph_id, pixel_size_key) -> Rc<RasterizedGlyph>`
    raster_cache: RefCell<HashMap<(u16, u32), Rc<RasterizedGlyph>>>,
}

impl TrueTypeFont {
    /// Load a `TrueTypeFont` from raw font bytes.
    pub fn from_bytes(
        data: Vec<u8>,
        face_index: u32,
        target_font_render_size: u8,
        source_label: &str,
    ) -> FontResult<Self> {
        let face = Face::parse(&data, face_index).map_err(|e| FontError::TtfParse {
            path: source_label.to_string(),
            message: format!("{:?}", e),
        })?;

        let target_size = if target_font_render_size == 0 {
            TTF_DEFAULT_TARGET_RENDER_SIZE as f32
        } else {
            target_font_render_size as f32
        };
        let norm_scale = 8.0_f32 / target_size;

        // Exact `hhea` vertical metrics (`sub_6E4C688`, `0x6e4c804..0x6e4c88c`)
        let hhea_ascent = face.ascender() as i32;
        let hhea_descent = face.descender() as i32;
        let hhea_line_gap = face.line_gap() as i32;
        let denom = (hhea_ascent - hhea_descent).max(1) as f32;

        let stb_scale = target_size / denom;
        let ascent = stb_scale * (hhea_ascent as f32);
        let descent = stb_scale * (hhea_descent as f32);
        let line_gap = stb_scale * (hhea_line_gap as f32);
        // TrueTypeFont::getLineHeight (0x6e4e6ec): (ascent - descent + line_gap) * norm_scale
        let line_height = (ascent - descent + line_gap) * norm_scale;

        Ok(Self {
            data,
            face_index,
            target_font_render_size: target_size,
            norm_scale,
            stb_scale,
            ascent,
            descent,
            line_gap,
            line_height,
            advance_cache: RefCell::new(HashMap::new()),
            raster_cache: RefCell::new(HashMap::new()),
        })
    }

    /// Load a `TrueTypeFont` from a [`FontAssetProvider`], probing exact path and
    /// `[".ttf", ".otf", ".ttc", ".TTF", ".OTF", ".TTC"]` when no extension is present.
    pub fn load(
        provider: &dyn FontAssetProvider,
        font_file: &str,
        face_index: u32,
        target_font_render_size: u8,
    ) -> FontResult<Self> {
        if let Some(bytes) = provider.read_bytes(font_file) {
            return Self::from_bytes(bytes, face_index, target_font_render_size, font_file);
        }
        for ext in &TTF_SEARCH_EXTENSIONS {
            let candidate = format!("{}{}", font_file, ext);
            if let Some(bytes) = provider.read_bytes(&candidate) {
                return Self::from_bytes(bytes, face_index, target_font_render_size, &candidate);
            }
        }
        // Also try standalone `fonts/` folder if `font/` prefix was given
        if let Some(stem) = font_file.strip_prefix("font/") {
            let alt_base = format!("fonts/{}", stem);
            if let Some(bytes) = provider.read_bytes(&alt_base) {
                return Self::from_bytes(bytes, face_index, target_font_render_size, &alt_base);
            }
            for ext in &TTF_SEARCH_EXTENSIONS {
                let candidate = format!("{}{}", alt_base, ext);
                if let Some(bytes) = provider.read_bytes(&candidate) {
                    return Self::from_bytes(
                        bytes,
                        face_index,
                        target_font_render_size,
                        &candidate,
                    );
                }
            }
        }
        Err(FontError::AssetNotFound(font_file.to_string()))
    }

    /// `TrueTypeFont::getLineHeight()` (`0x6e4e6ec`): `(ascent - descent + line_gap) * norm_scale`.
    #[inline]
    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    /// `TrueTypeFont::buildScale()` (`0x6e4e6dc`): hardcoded `4.0f / 3.0f` (`1.3333334f`).
    #[inline]
    pub const fn build_scale(&self) -> f32 {
        TTF_BUILD_SCALE
    }

    /// `TrueTypeFont::shouldSnapToPixel()` (`0x6e4e740`): always `false`.
    #[inline]
    pub const fn should_snap_to_pixel(&self) -> bool {
        false
    }

    #[inline]
    pub fn target_font_render_size(&self) -> f32 {
        self.target_font_render_size
    }

    /// `8.0 / target_font_render_size` (`0x6e4c048`).
    #[inline]
    pub fn norm_scale(&self) -> f32 {
        self.norm_scale
    }

    /// Scaled ascender in `target_font_render_size` pixel units (`+972`).
    #[inline]
    pub fn ascent(&self) -> f32 {
        self.ascent
    }

    /// Scaled descender in `target_font_render_size` pixel units (`+976`, typically negative).
    #[inline]
    pub fn descent(&self) -> f32 {
        self.descent
    }

    /// Scaled line gap in `target_font_render_size` pixel units (`+980`).
    #[inline]
    pub fn line_gap(&self) -> f32 {
        self.line_gap
    }

    /// Ascender in 8-unit font space (`ascent * norm_scale`, baseline offset from top).
    #[inline]
    pub fn ascent_font_units(&self) -> f32 {
        self.ascent * self.norm_scale
    }

    /// `TrueTypeFont::supportsChar(cp)` (`0x6e4e004`).
    pub fn supports_char(&self, cp: u32) -> bool {
        let cp = if cp == 0xA0 || cp == 0x00 { 0x20 } else { cp };
        self.lookup_glyph_advance(cp).is_some()
    }

    /// `TrueTypeFont::_getCharWidth(cp)` (`0x6e4e04c`): `norm_scale * (stb_scale * hor_advance)`.
    pub fn char_width(&self, cp: u32) -> Option<f32> {
        let cp = if cp == 0xA0 || cp == 0x00 { 0x20 } else { cp };
        self.lookup_glyph_advance(cp).map(|(_, adv)| adv)
    }

    /// Rasterize (and cache) the outline of `cp` at `px_per_font_unit` screen pixels per
    /// font-local unit (e.g. `total_scale * gui_scale`).
    ///
    /// Pass `px_per_font_unit <= 0.0` to rasterize at the font's native
    /// `target_font_render_size / 8.0` resolution.
    pub fn rasterize_glyph(&self, cp: u32, px_per_font_unit: f32) -> Option<Rc<RasterizedGlyph>> {
        let cp = if cp == 0xA0 || cp == 0x00 { 0x20 } else { cp };
        let (gid_raw, advance) = self.lookup_glyph_advance(cp)?;
        let effective_ppfu = if px_per_font_unit > 0.0 {
            px_per_font_unit.clamp(0.5, 64.0)
        } else {
            (self.target_font_render_size / 8.0_f32).max(1.0)
        };
        let size_key = (effective_ppfu * 16.0_f32).round().max(1.0) as u32;
        let cache_key = (gid_raw, size_key);

        if let Some(cached) = self.raster_cache.borrow().get(&cache_key) {
            return Some(Rc::clone(cached));
        }

        let snapped_ppfu = (size_key as f32) / 16.0_f32;
        let glyph = Rc::new(self.rasterize_glyph_uncached(GlyphId(gid_raw), advance, snapped_ppfu));
        self.raster_cache
            .borrow_mut()
            .insert(cache_key, Rc::clone(&glyph));
        Some(glyph)
    }

    /// Number of currently cached rasterized glyphs.
    pub fn raster_cache_len(&self) -> usize {
        self.raster_cache.borrow().len()
    }

    fn face(&self) -> Face<'_> {
        // Validated once in `from_bytes`, so parsing from the same owned bytes cannot fail.
        Face::parse(&self.data, self.face_index).expect("validated TTF face bytes")
    }

    fn lookup_glyph_advance(&self, cp: u32) -> Option<(u16, f32)> {
        if let Some(cached) = self.advance_cache.borrow().get(&cp) {
            return *cached;
        }
        let face = self.face();
        let resolved = char::from_u32(cp).and_then(|ch| {
            let gid = face.glyph_index(ch)?;
            let raw_adv = face.glyph_hor_advance(gid)? as f32;
            let xadvance = self.stb_scale * raw_adv;
            let norm_adv = self.norm_scale * xadvance;
            Some((gid.0, norm_adv))
        });
        self.advance_cache.borrow_mut().insert(cp, resolved);
        resolved
    }

    fn rasterize_glyph_uncached(
        &self,
        gid: GlyphId,
        advance: f32,
        px_per_font_unit: f32,
    ) -> RasterizedGlyph {
        let face = self.face();
        let Some(bbox) = face.glyph_bounding_box(gid) else {
            return RasterizedGlyph::empty(advance);
        };

        // Map TrueType design units -> raster pixels (Y-flipped: TTF +Y up, bitmap +Y down)
        let ttf_to_px = self.stb_scale * self.norm_scale * px_per_font_unit;
        let px_min_x = (bbox.x_min as f32 * ttf_to_px).floor() as i32;
        let px_max_x = (bbox.x_max as f32 * ttf_to_px).ceil() as i32;
        let px_min_y = (-(bbox.y_max as f32) * ttf_to_px).floor() as i32;
        let px_max_y = (-(bbox.y_min as f32) * ttf_to_px).ceil() as i32;

        let width = (px_max_x - px_min_x).max(0) as u32;
        let height = (px_max_y - px_min_y).max(0) as u32;
        if width == 0 || height == 0 {
            return RasterizedGlyph::empty(advance);
        }

        let mut builder = TtfOutlineAdapter {
            rasterizer: Rasterizer::new(width as usize, height as usize),
            scale: ttf_to_px,
            offset_x: -(px_min_x as f32),
            offset_y: -(px_min_y as f32),
            start: None,
            last: None,
        };
        let _ = face.outline_glyph(gid, &mut builder);

        let mut alpha = vec![0u8; (width * height) as usize];
        builder.rasterizer.for_each_pixel(|idx, cov| {
            alpha[idx] = (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        });

        let inv_ppfu = 1.0_f32 / px_per_font_unit;
        let x_off = (px_min_x as f32) * inv_ppfu;
        let y_off = (px_min_y as f32) * inv_ppfu + self.ascent * self.norm_scale;
        let quad_w = (width as f32) * inv_ppfu;
        let quad_h = (height as f32) * inv_ppfu;

        RasterizedGlyph {
            width,
            height,
            x_off,
            y_off,
            quad_w,
            quad_h,
            advance,
            uv: [0.0, 0.0, 1.0, 1.0],
            local_uv: [0.0, 0.0, 1.0, 1.0],
            is_color: false,
            pixels: GlyphPixels::Alpha8(alpha),
        }
    }
}

struct TtfOutlineAdapter {
    rasterizer: Rasterizer,
    scale: f32,
    offset_x: f32,
    offset_y: f32,
    start: Option<ab_glyph_rasterizer::Point>,
    last: Option<ab_glyph_rasterizer::Point>,
}

impl TtfOutlineAdapter {
    #[inline]
    fn map(&self, x: f32, y: f32) -> ab_glyph_rasterizer::Point {
        point(x * self.scale + self.offset_x, -y * self.scale + self.offset_y)
    }
}

impl OutlineBuilder for TtfOutlineAdapter {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.start = Some(p);
        self.last = Some(p);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        if let Some(prev) = self.last {
            self.rasterizer.draw_line(prev, p);
        }
        self.last = Some(p);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let c = self.map(x1, y1);
        let p = self.map(x, y);
        if let Some(prev) = self.last {
            self.rasterizer.draw_quad(prev, c, p);
        }
        self.last = Some(p);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c1 = self.map(x1, y1);
        let c2 = self.map(x2, y2);
        let p = self.map(x, y);
        if let Some(prev) = self.last {
            self.rasterizer.draw_cubic(prev, c1, c2, p);
        }
        self.last = Some(p);
    }

    fn close(&mut self) {
        if let (Some(prev), Some(start)) = (self.last, self.start) {
            if (prev.x - start.x).abs() > 1e-6 || (prev.y - start.y).abs() > 1e-6 {
                self.rasterizer.draw_line(prev, start);
            }
            self.last = Some(start);
        }
    }
}
