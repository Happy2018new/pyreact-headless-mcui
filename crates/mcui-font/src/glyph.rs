use std::rc::Rc;

use crate::format_codes::Color;

/// Pixel buffer produced for a single rasterized or extracted glyph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlyphPixels {
    /// Single-channel anti-aliased alpha coverage (`0..=255`), tinted by the
    /// vertex color during compositing. Length is `width * height`.
    Alpha8(Vec<u8>),
    /// Full RGBA8 pixel buffer (`4` bytes per pixel), used for multi-color
    /// emoji/emoticon glyphs (such as `glyph_E0.png`). Length is `width * height * 4`.
    Rgba8(Vec<u8>),
}

impl GlyphPixels {
    /// Returns `true` if the buffer has zero bytes or no pixel has non-zero alpha.
    pub fn is_empty_ink(&self) -> bool {
        match self {
            GlyphPixels::Alpha8(buf) => !buf.iter().any(|&a| a != 0),
            GlyphPixels::Rgba8(buf) => !buf.chunks_exact(4).any(|px| px[3] != 0),
        }
    }

    /// Count the number of pixels with non-zero alpha coverage.
    pub fn nonzero_alpha_count(&self) -> usize {
        match self {
            GlyphPixels::Alpha8(buf) => buf.iter().filter(|&&a| a != 0).count(),
            GlyphPixels::Rgba8(buf) => buf.chunks_exact(4).filter(|px| px[3] != 0).count(),
        }
    }

    /// Maximum alpha value (`0..=255`) present in this glyph bitmap.
    pub fn max_alpha(&self) -> u8 {
        match self {
            GlyphPixels::Alpha8(buf) => buf.iter().copied().max().unwrap_or(0),
            GlyphPixels::Rgba8(buf) => buf.chunks_exact(4).map(|px| px[3]).max().unwrap_or(0),
        }
    }
}

/// Extracted or rasterized glyph bitmap + font-space placement metrics.
///
/// All metric fields (`x_off`, `y_off`, `quad_w`, `quad_h`, `advance`) are in
/// **font-local units** (before multiplying by `total_scale = build_scale * effective_font_size`).
#[derive(Debug, Clone)]
pub struct RasterizedGlyph {
    /// Bitmap width in pixels.
    pub width: u32,
    /// Bitmap height in pixels.
    pub height: u32,
    /// Horizontal offset from cursor origin in font-local units.
    pub x_off: f32,
    /// Vertical offset from top of line box in font-local units.
    pub y_off: f32,
    /// Quad width in font-local units.
    pub quad_w: f32,
    /// Quad height in font-local units.
    pub quad_h: f32,
    /// Horizontal advance in font-local units.
    pub advance: f32,
    /// Optional normalized texture UV `[u0, v0, u1, v1]` in the source atlas sheet.
    pub uv: [f32; 4],
    /// Local UV sub-rect `[u0, v0, u1, v1]` within this extracted glyph bitmap
    /// (`[0.1/16, 0.1/16, 15.9/16, 15.9/16]` for standard `BitmapFont` cells per `0x6ee4ad8`,
    /// `[0.0, 0.0, 15.99/16, 15.99/16]` for PUA emoji cells per `0x6ee4e94`, `[0, 0, 1, 1]` otherwise).
    pub local_uv: [f32; 4],
    /// `true` for full-color glyphs (e.g. PUA emoticons `U+E000..=U+F8FF`) whose
    /// foreground vertex RGB is forced to white `(1.0, 1.0, 1.0)`.
    pub is_color: bool,
    /// Decoded pixel buffer ready for blitting by `mcui-render`.
    pub pixels: GlyphPixels,
}

impl RasterizedGlyph {
    /// Construct an invisible (zero-pixel) glyph that only carries an advance width (e.g. space).
    pub fn empty(advance: f32) -> Self {
        Self {
            width: 0,
            height: 0,
            x_off: 0.0,
            y_off: 0.0,
            quad_w: 0.0,
            quad_h: 0.0,
            advance,
            uv: [0.0; 4],
            local_uv: [0.0, 0.0, 1.0, 1.0],
            is_color: false,
            pixels: GlyphPixels::Alpha8(Vec::new()),
        }
    }
}

/// Horizontal text alignment enum matching `TextComponent + 0x144` (`0x7011f30`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum TextAlignment {
    #[default]
    Left = 0,
    Right = 1,
    Center = 2,
}

impl TextAlignment {
    /// Parse JsonUI `"text_alignment"` string (`"left"`, `"right"`, `"center"`).
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "right" => TextAlignment::Right,
            "center" => TextAlignment::Center,
            _ => TextAlignment::Left,
        }
    }
}

/// A single positioned glyph quad in GUI coordinates, emitted by `FontEngine::layout_glyphs`
/// and ready for `mcui-render` to rasterize directly.
///
/// Vertex winding (with italic shear applied to top/bottom X):
/// - `BL = (x - italic_shear_x,     y + h)`
/// - `BR = (x + w - italic_shear_x, y + h)`
/// - `TR = (x + w + italic_shear_x, y    )`
/// - `TL = (x + italic_shear_x,     y    )`
#[derive(Debug, Clone)]
pub struct PositionedGlyph {
    /// Top-left X coordinate in GUI units.
    pub x: f32,
    /// Top-left Y coordinate in GUI units.
    pub y: f32,
    /// Quad width in GUI units.
    pub w: f32,
    /// Quad height in GUI units.
    pub h: f32,
    /// Horizontal italic shear in GUI units (`+italic_shear_x` on top edge,
    /// `-italic_shear_x` on bottom edge; `0.0` when not italic).
    pub italic_shear_x: f32,
    /// Final RGBA tint color (already shadow-tinted on shadow pass, or white RGB for PUA color emoji).
    pub color: Color,
    /// `true` if this quad belongs to the drop-shadow pass.
    pub is_shadow: bool,
    /// Whether this glyph came from a pixel-snapped bitmap font (`nearest`) or smooth/TTF (`bilinear`).
    pub nearest_filter: bool,
    /// Unicode scalar value rendered by this quad.
    pub codepoint: u32,
    /// Cached bitmap + metrics for blitting.
    pub bitmap: Rc<RasterizedGlyph>,
}

/// Exact `GuiData::roundToNearestPixel` (`0x6e8acf4`, ARM64 `FRINTZ` truncation toward zero).
#[inline]
pub fn round_to_nearest_pixel(gui_scale: f32, inv_gui_scale: f32, v: f32) -> f32 {
    inv_gui_scale * (gui_scale * v).trunc()
}
