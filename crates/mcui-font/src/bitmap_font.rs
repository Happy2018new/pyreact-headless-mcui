use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use image::RgbaImage;

use crate::asset_provider::FontAssetProvider;
use crate::error::{FontError, FontResult};
use crate::format_codes::{ascii_codepage_slot, is_pua_emoji};
use crate::glyph::{GlyphPixels, RasterizedGlyph};

/// `0.1 / 256.0` UV bleed inset for standard 16x16 bitmap glyph cells (`0x6ee4ad8`).
pub const BITMAP_UV_INSET: f32 = 0.000390625;

/// `15.8 / 256.0` UV span for standard 16x16 bitmap glyph cells (`0x6ee4ad8`).
pub const BITMAP_UV_SPAN: f32 = 0.06171875;

/// `15.99 / 256.0` UV span for PUA emoji cells `U+E000..=U+F8FF` (`0x6ee4e94`).
pub const PUA_UV_SPAN: f32 = 0.062460937;

/// Hardcoded space width in `BitmapFont` (`0x40800000 = 4.0f`, `0x6ee3068`, `0x6ee43dc`).
pub const BITMAP_SPACE_WIDTH: f32 = 4.0;

#[derive(Debug, Clone, Copy)]
struct UnicodeGlyphMetric {
    width: f32,
    left_offset: f32,
    is_blank: bool,
}

struct UnicodePage {
    image: RgbaImage,
    raw_cell_w: u32,
    raw_cell_h: u32,
    scaled_cell_w: u32,
    scaled_cell_h: u32,
    metrics: [UnicodeGlyphMetric; 256],
}

/// Exact Bedrock `BitmapFont` (`0x6ee2e50..0x6ee58f0`):
/// - ASCII/CP437 sheet (`default8.png` 128x128 or `ascii_sga.png` 128x128)
/// - Lazily-loaded Unicode pages (`glyph_XX.png`, 256x256 16x16 cells OR 512x512 `glyph_E0.png` 32x32 cells)
/// - Exact alpha `!= 0` column scanner, space = `4.0f`, left-bearing shift `s * (1 - left)`,
///   `0.1/256` UV bleed margin, PUA `U+E000..=U+F8FF` handling, `line_height = 10.0 * scale`,
///   `should_snap_to_pixel = true`.
pub struct BitmapFont {
    provider: Rc<dyn FontAssetProvider>,
    ascii_image: RgbaImage,
    ascii_cell_w: u32,
    ascii_cell_h: u32,
    ascii_widths: [f32; 256],
    ascii_has_ink: [bool; 256],
    glyph_prefix: Option<String>,
    build_scale: f32,
    force_unicode_default: bool,
    unicode_pages: RefCell<HashMap<u8, Option<UnicodePage>>>,
    glyph_cache: RefCell<HashMap<(u16, u8), Rc<RasterizedGlyph>>>,
}

impl BitmapFont {
    /// Load a `BitmapFont` from an asset provider.
    ///
    /// - `ascii_path`: e.g. `"font/default8.png"` or `"font/ascii_sga.png"`
    /// - `glyph_prefix`: e.g. `Some("font/glyph_")` for standard/unicode fonts, or `None` for `rune`
    /// - `build_scale`: normally `1.0` (`mScale > 0 ? mScale : 1.0f`, `0x6ee4394`)
    /// - `force_unicode_default`: `true` if the font always forces Unicode glyph sheets
    pub fn load(
        provider: Rc<dyn FontAssetProvider>,
        ascii_path: &str,
        glyph_prefix: Option<&str>,
        build_scale: f32,
        force_unicode_default: bool,
    ) -> FontResult<Self> {
        let bytes = provider
            .read_bytes(ascii_path)
            .ok_or_else(|| FontError::AssetNotFound(ascii_path.to_string()))?;
        let dyn_img = image::load_from_memory(&bytes).map_err(|source| FontError::ImageDecode {
            path: ascii_path.to_string(),
            source,
        })?;
        let ascii_image = dyn_img.to_rgba8();
        let (ascii_cell_w, ascii_cell_h, ascii_widths, ascii_has_ink) =
            scan_ascii_sheet(&ascii_image);

        let effective_scale = if build_scale > 0.0 { build_scale } else { 1.0 };

        Ok(Self {
            provider,
            ascii_image,
            ascii_cell_w,
            ascii_cell_h,
            ascii_widths,
            ascii_has_ink,
            glyph_prefix: glyph_prefix.map(ToOwned::to_owned),
            build_scale: effective_scale,
            force_unicode_default,
            unicode_pages: RefCell::new(HashMap::new()),
            glyph_cache: RefCell::new(HashMap::new()),
        })
    }

    /// Convenience loader for `default8.png` + `glyph_XX.png` (`DefaultFont` / `UIFont` / `UnicodeFont`).
    pub fn load_default(
        provider: Rc<dyn FontAssetProvider>,
        force_unicode_default: bool,
    ) -> FontResult<Self> {
        Self::load(
            provider,
            "font/default8.png",
            Some("font/glyph_"),
            1.0,
            force_unicode_default,
        )
    }

    /// Convenience loader for `ascii_sga.png` (`RuneFont`, `"font_type": "rune"`).
    pub fn load_rune(provider: Rc<dyn FontAssetProvider>) -> FontResult<Self> {
        Self::load(provider, "font/ascii_sga.png", None, 1.0, false)
    }

    /// `BitmapFont::getLineHeight()` (`0x6ee43a8`): `build_scale * 10.0f`.
    #[inline]
    pub fn line_height(&self) -> f32 {
        self.build_scale * 10.0
    }

    /// `BitmapFont::buildScale()` (`0x6ee4394`): `mScale > 0 ? mScale : 1.0f`.
    #[inline]
    pub fn build_scale(&self) -> f32 {
        self.build_scale
    }

    /// `BitmapFont::shouldSnapToPixel()` (`0x6ee43cc`): always `true`.
    #[inline]
    pub const fn should_snap_to_pixel(&self) -> bool {
        true
    }

    /// Whether this font defaults to Unicode glyph pages (`mForceUnicode`).
    #[inline]
    pub fn force_unicode_default(&self) -> bool {
        self.force_unicode_default
    }

    /// Pixel dimensions of the loaded ASCII sheet (`default8.png` = `128x128`).
    pub fn ascii_dimensions(&self) -> (u32, u32) {
        (self.ascii_image.width(), self.ascii_image.height())
    }

    /// Pixel dimensions of a Unicode page (`glyph_XX.png`), loading it lazily if needed.
    pub fn unicode_page_dimensions(&self, page: u8) -> Option<(u32, u32)> {
        self.ensure_unicode_page(page);
        let pages = self.unicode_pages.borrow();
        pages
            .get(&page)
            .and_then(|opt| opt.as_ref())
            .map(|p| (p.image.width(), p.image.height()))
    }

    /// `BitmapFont::supportsChar(cp)` (`0x6ee3be0`).
    pub fn supports_char(&self, cp: u32) -> bool {
        if cp == 0x20 || cp == 0xA0 || cp == 0x00 || cp == b'\n' as u32 || cp == b'\r' as u32 {
            return true;
        }
        if is_pua_emoji(cp) {
            return self.unicode_slot_has_ink(cp);
        }
        if let Some(slot) = ascii_codepage_slot(cp) {
            if self.ascii_has_ink[slot as usize] {
                return true;
            }
        }
        if self.glyph_prefix.is_some() && cp <= 0xFFFF {
            return self.unicode_slot_has_ink(cp);
        }
        false
    }

    /// `BitmapFont::_getCharWidth(cp, force_unicode)` (`0x6ee415c`).
    /// Returns advance width in font-local units.
    pub fn char_width(&self, cp: u32, force_unicode: bool) -> f32 {
        let cp = normalize_space_cp(cp);
        if cp == 0x20 {
            return BITMAP_SPACE_WIDTH;
        }
        let use_unicode = self.should_use_unicode_sheet(cp, force_unicode);
        if !use_unicode {
            if let Some(slot) = ascii_codepage_slot(cp) {
                return self.ascii_widths[slot as usize];
            }
            if cp < 256 {
                return self.ascii_widths[cp as usize];
            }
        }
        if self.glyph_prefix.is_some() && cp <= 0xFFFF {
            let page = (cp >> 8) as u8;
            let slot = (cp & 0xFF) as usize;
            self.ensure_unicode_page(page);
            let pages = self.unicode_pages.borrow();
            if let Some(Some(p)) = pages.get(&page) {
                return p.metrics[slot].width;
            }
        }
        // Fallback when Unicode page is missing (e.g. Rune font or missing page)
        if cp < 256 {
            self.ascii_widths[cp as usize]
        } else {
            BITMAP_SPACE_WIDTH
        }
    }

    /// Returns the Unicode left-bearing shift (`s * (1.0 - left)`) for `cp`,
    /// or `0.0` when drawn from the ASCII sheet or when `left == 1`.
    pub fn char_left_offset(&self, cp: u32, force_unicode: bool) -> f32 {
        let cp = normalize_space_cp(cp);
        if cp == 0x20 || !self.should_use_unicode_sheet(cp, force_unicode) || cp > 0xFFFF {
            return 0.0;
        }
        let page = (cp >> 8) as u8;
        let slot = (cp & 0xFF) as usize;
        self.ensure_unicode_page(page);
        let pages = self.unicode_pages.borrow();
        if let Some(Some(p)) = pages.get(&page) {
            p.metrics[slot].left_offset
        } else {
            0.0
        }
    }

    /// Extract (and cache) the exact bitmap & quad metrics for `cp` matching `BitmapFont::buildChar` (`0x6ee4ad8`).
    ///
    /// Preserves full RGBA8 color data for multi-color PUA emoji glyphs (e.g. `glyph_E0.png`)
    /// and returns `Alpha8` for monochrome white-on-transparent glyphs (`default8.png`, `glyph_4E.png`).
    pub fn rasterize_glyph(&self, cp: u32, force_unicode: bool) -> Rc<RasterizedGlyph> {
        let cp = normalize_space_cp(cp);
        if cp == 0x20 {
            return Rc::new(RasterizedGlyph::empty(BITMAP_SPACE_WIDTH));
        }

        let use_unicode = self.should_use_unicode_sheet(cp, force_unicode);
        if !use_unicode {
            let slot = ascii_codepage_slot(cp).unwrap_or((cp & 0xFF) as u8);
            let cache_key = (0xFFFFu16, slot);
            if let Some(cached) = self.glyph_cache.borrow().get(&cache_key) {
                return Rc::clone(cached);
            }
            let glyph = Rc::new(self.extract_ascii_glyph(slot));
            self.glyph_cache
                .borrow_mut()
                .insert(cache_key, Rc::clone(&glyph));
            return glyph;
        }

        if self.glyph_prefix.is_some() && cp <= 0xFFFF {
            let page = (cp >> 8) as u8;
            let slot = (cp & 0xFF) as u8;
            let cache_key = (page as u16, slot);
            if let Some(cached) = self.glyph_cache.borrow().get(&cache_key) {
                return Rc::clone(cached);
            }
            self.ensure_unicode_page(page);
            let extracted = {
                let pages = self.unicode_pages.borrow();
                pages
                    .get(&page)
                    .and_then(|opt| opt.as_ref())
                    .map(|p| self.extract_unicode_glyph(p, page, slot))
            };
            if let Some(glyph) = extracted {
                let rc = Rc::new(glyph);
                self.glyph_cache
                    .borrow_mut()
                    .insert(cache_key, Rc::clone(&rc));
                return rc;
            }
        }

        // Missing Unicode page fallback
        Rc::new(RasterizedGlyph::empty(BITMAP_SPACE_WIDTH))
    }

    /// Pick a deterministic printable ASCII substitute character with matching advance width
    /// for `§k` obfuscated ASCII mode (`0x6ef8534`: only swaps when advance `<= 9.0f`).
    pub fn obfuscated_ascii_substitute(&self, original_cp: u32, seed: u32) -> u32 {
        let orig_w = self.char_width(original_cp, false);
        if orig_w > 9.0 {
            return original_cp;
        }
        let mut candidates = [0u8; 95];
        let mut count = 0usize;
        for slot in 0x21u8..=0x7Eu8 {
            if self.ascii_has_ink[slot as usize]
                && (self.ascii_widths[slot as usize] - orig_w).abs() < 1e-4
            {
                candidates[count] = slot;
                count += 1;
            }
        }
        if count == 0 {
            original_cp
        } else {
            candidates[(seed as usize) % count] as u32
        }
    }

    fn should_use_unicode_sheet(&self, cp: u32, force_unicode: bool) -> bool {
        if self.glyph_prefix.is_none() {
            return false;
        }
        if is_pua_emoji(cp) {
            return true;
        }
        if force_unicode || self.force_unicode_default {
            return true;
        }
        ascii_codepage_slot(cp).is_none()
    }

    fn unicode_slot_has_ink(&self, cp: u32) -> bool {
        if cp > 0xFFFF {
            return false;
        }
        let page = (cp >> 8) as u8;
        let slot = (cp & 0xFF) as usize;
        self.ensure_unicode_page(page);
        let pages = self.unicode_pages.borrow();
        pages
            .get(&page)
            .and_then(|opt| opt.as_ref())
            .map(|p| !p.metrics[slot].is_blank)
            .unwrap_or(false)
    }

    fn ensure_unicode_page(&self, page: u8) {
        if self.unicode_pages.borrow().contains_key(&page) {
            return;
        }
        let Some(prefix) = self.glyph_prefix.as_deref() else {
            return;
        };
        let path = format!("{}{:02X}.png", prefix, page);
        let loaded = self.provider.read_bytes(&path).and_then(|bytes| {
            let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
            Some(scan_unicode_page(img, page, self.build_scale))
        });
        self.unicode_pages.borrow_mut().insert(page, loaded);
    }

    fn extract_ascii_glyph(&self, slot: u8) -> RasterizedGlyph {
        let col = (slot & 0x0F) as u32;
        let row = ((slot >> 4) & 0x0F) as u32;
        let u0 = (16 * col) as f32 / 256.0 + BITMAP_UV_INSET;
        let v0 = (16 * row) as f32 / 256.0 + BITMAP_UV_INSET;
        let uv = [u0, v0, u0 + BITMAP_UV_SPAN, v0 + BITMAP_UV_SPAN];
        let pixels = extract_cell_pixels(
            &self.ascii_image,
            col * self.ascii_cell_w,
            row * self.ascii_cell_h,
            self.ascii_cell_w,
            self.ascii_cell_h,
            false,
        );
        let is_color = matches!(pixels, GlyphPixels::Rgba8(_));
        RasterizedGlyph {
            width: self.ascii_cell_w,
            height: self.ascii_cell_h,
            x_off: 0.0,
            y_off: 0.0,
            quad_w: 8.0,
            quad_h: 8.0,
            advance: self.ascii_widths[slot as usize],
            uv,
            local_uv: [0.1 / 16.0, 0.1 / 16.0, 15.9 / 16.0, 15.9 / 16.0],
            is_color,
            pixels,
        }
    }

    fn extract_unicode_glyph(&self, page_data: &UnicodePage, page: u8, slot: u8) -> RasterizedGlyph {
        let col = (slot & 0x0F) as u32;
        let row = ((slot >> 4) & 0x0F) as u32;
        let metric = page_data.metrics[slot as usize];
        let is_pua = (0xE0..=0xF8).contains(&page);

        if is_pua {
            let u0 = (16 * col) as f32 / 256.0;
            let v0 = (16 * row) as f32 / 256.0;
            let uv = [u0, v0, u0 + PUA_UV_SPAN, v0 + PUA_UV_SPAN];
            let quad_size = page_data.scaled_cell_w as f32;
            let y_off = ((quad_size - 4.0) - 4.0 * self.build_scale) * -0.5;
            let pixels = extract_cell_pixels(
                &page_data.image,
                col * page_data.raw_cell_w,
                row * page_data.raw_cell_h,
                page_data.raw_cell_w,
                page_data.raw_cell_h,
                true,
            );
            RasterizedGlyph {
                width: page_data.raw_cell_w,
                height: page_data.raw_cell_h,
                x_off: metric.left_offset,
                y_off,
                quad_w: quad_size,
                quad_h: page_data.scaled_cell_h as f32,
                advance: metric.width,
                uv,
                local_uv: [0.0, 0.0, 15.99 / 16.0, 15.99 / 16.0],
                is_color: true,
                pixels,
            }
        } else {
            let u0 = (16 * col) as f32 / 256.0 + BITMAP_UV_INSET;
            let v0 = (16 * row) as f32 / 256.0 + BITMAP_UV_INSET;
            let uv = [u0, v0, u0 + BITMAP_UV_SPAN, v0 + BITMAP_UV_SPAN];
            let pixels = extract_cell_pixels(
                &page_data.image,
                col * page_data.raw_cell_w,
                row * page_data.raw_cell_h,
                page_data.raw_cell_w,
                page_data.raw_cell_h,
                false,
            );
            let is_color = matches!(pixels, GlyphPixels::Rgba8(_));
            RasterizedGlyph {
                width: page_data.raw_cell_w,
                height: page_data.raw_cell_h,
                x_off: metric.left_offset,
                y_off: 0.0,
                quad_w: 8.0,
                quad_h: 8.0,
                advance: metric.width,
                uv,
                local_uv: [0.1 / 16.0, 0.1 / 16.0, 15.9 / 16.0, 15.9 / 16.0],
                is_color,
                pixels,
            }
        }
    }
}

#[inline]
fn normalize_space_cp(cp: u32) -> u32 {
    if cp == 0xA0 || cp == 0x00 {
        0x20
    } else {
        cp
    }
}

/// Exact ASCII sheet column scanner from `sub_6EE3068` (`0x6ee3068`).
fn scan_ascii_sheet(img: &RgbaImage) -> (u32, u32, [f32; 256], [bool; 256]) {
    let cell_w = (img.width() >> 4).max(1);
    let cell_h = (img.height() >> 4).max(1);
    let scale = 8.0_f32 / (cell_w as f32);
    let mut widths = [1.0_f32; 256];
    let mut has_ink = [false; 256];

    for i in 0..256usize {
        if i == 32 {
            widths[i] = BITMAP_SPACE_WIDTH;
            has_ink[i] = false;
            continue;
        }
        let col = (i & 0x0F) as u32;
        let row = ((i >> 4) & 0x0F) as u32;
        let x0 = col * cell_w;
        let y0 = row * cell_h;

        let mut last_col = 0u32;
        'col_loop: for x in (0..cell_w).rev() {
            for y in 0..cell_h {
                if img.get_pixel(x0 + x, y0 + y).0[3] != 0 {
                    last_col = x + 1;
                    break 'col_loop;
                }
            }
        }
        has_ink[i] = last_col > 0;
        widths[i] = scale * (last_col as f32) + 1.0_f32;
    }

    (cell_w, cell_h, widths, has_ink)
}

/// Exact Unicode sheet column scanner from `sub_6EE43DC` (`0x6ee43dc`).
fn scan_unicode_page(image: RgbaImage, page: u8, build_scale: f32) -> UnicodePage {
    let raw_cell_w = (image.width() >> 4).max(1);
    let raw_cell_h = (image.height() >> 4).max(1);
    let scaled_cell_w = ((raw_cell_w as f32 * build_scale) as u32).max(1);
    let scaled_cell_h = ((raw_cell_h as f32 * build_scale) as u32).max(1);
    let scan_w = raw_cell_w.min(scaled_cell_w);
    let scan_h = raw_cell_h.min(scaled_cell_h);
    let is_pua = (0xE0..=0xF8).contains(&page);
    let s = if is_pua {
        1.0_f32
    } else {
        8.0_f32 / (scaled_cell_w as f32)
    };

    let mut metrics = [UnicodeGlyphMetric {
        width: BITMAP_SPACE_WIDTH,
        left_offset: 0.0,
        is_blank: true,
    }; 256];

    for slot in 0..256usize {
        let cp = ((page as u32) << 8) | (slot as u32);
        if cp == 32 || cp == 0 {
            metrics[slot] = UnicodeGlyphMetric {
                width: BITMAP_SPACE_WIDTH,
                left_offset: 0.0,
                is_blank: true,
            };
            continue;
        }
        let col = (slot & 0x0F) as u32;
        let row = ((slot >> 4) & 0x0F) as u32;
        let x0 = col * raw_cell_w;
        let y0 = row * raw_cell_h;

        let mut left = scan_w;
        let mut right = 0u32;
        for x in 0..scan_w {
            for y in 0..scan_h {
                if image.get_pixel(x0 + x, y0 + y).0[3] != 0 {
                    if x < left {
                        left = x;
                    }
                    if x + 1 > right {
                        right = x + 1;
                    }
                }
            }
        }

        if right == 0 {
            metrics[slot] = UnicodeGlyphMetric {
                width: BITMAP_SPACE_WIDTH,
                left_offset: 0.0,
                is_blank: true,
            };
        } else {
            let width = s * ((right - left) as f32) + 1.0_f32;
            let left_offset = if left == 1 {
                0.0_f32
            } else {
                s * (1.0_f32 - left as f32)
            };
            metrics[slot] = UnicodeGlyphMetric {
                width,
                left_offset,
                is_blank: false,
            };
        }
    }

    UnicodePage {
        image,
        raw_cell_w,
        raw_cell_h,
        scaled_cell_w,
        scaled_cell_h,
        metrics,
    }
}

/// Extract a single cell from an RGBA8 font sheet.
/// Returns `GlyphPixels::Rgba8` when `force_rgba` is set (e.g. PUA emoji) or when
/// any non-transparent pixel has non-white RGB channels; otherwise returns `GlyphPixels::Alpha8`.
fn extract_cell_pixels(
    img: &RgbaImage,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    force_rgba: bool,
) -> GlyphPixels {
    let mut has_color = force_rgba;
    if !has_color {
        'check: for y in 0..h {
            for x in 0..w {
                let p = img.get_pixel(x0 + x, y0 + y).0;
                if p[3] != 0 && (p[0] != 255 || p[1] != 255 || p[2] != 255) {
                    has_color = true;
                    break 'check;
                }
            }
        }
    }

    if has_color {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&img.get_pixel(x0 + x, y0 + y).0);
            }
        }
        GlyphPixels::Rgba8(rgba)
    } else {
        let mut alpha = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                alpha.push(img.get_pixel(x0 + x, y0 + y).0[3]);
            }
        }
        GlyphPixels::Alpha8(alpha)
    }
}
