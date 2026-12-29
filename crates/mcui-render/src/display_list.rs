//! Self-contained rendering display list matching Bedrock `ScreenView::_renderBatch` (`0x74a659c`),
//! `SpriteComponent` (`0x6f487b4`), `TextComponent` (`0x6f4c9f0`), and `flushText` (`0x8afbf5c`).

use serde::{Deserialize, Serialize};

use crate::gui_data::GuiData;
use crate::texture::TextureId;

/// Layer threshold separating base UI (`layer < 500`) from overlay portals
/// (Dropdown=500, Tooltip=520, Drawer=800, Modal=1000+, Toast=2000) for backdrop snapshot caching.
pub const OVERLAY_LAYER_THRESHOLD: i32 = 500;

/// Critical `+1.0f` GUI-unit vertical top inset applied in `UIRenderContext::flushText` (`0x8afc140`).
pub const FLUSH_TEXT_TOP_OFFSET: f32 = 1.0_f32;

/// Uniform shadow color multiplier `xmmword_2BD4D10` (`0x6ef9e18..0x6ef9e58`):
/// shadow pass tints every glyph by `(0.25, 0.25, 0.25, 1.0)`.
pub const TEXT_SHADOW_COLOR_TINT: [f32; 4] = [0.25_f32, 0.25_f32, 0.25_f32, 1.0_f32];

/// Base shadow offset vector `(0.65f, 0.65f)` (`0x3F266666`, `TextComponent + 0x158`).
pub const TEXT_SHADOW_OFFSET_BASE: [f32; 2] = [0.65_f32, 0.65_f32];

/// Unicode shadow offset multiplier `1.0 / 1.3 = 0.7692308f` (`0x6ef50d4..0x6ef51a0`).
pub const TEXT_SHADOW_UNICODE_MULT: f32 = 0.769_230_8_f32;

/// Compute the exact Bedrock text shadow RGBA color for a glyph's foreground color.
#[inline]
pub fn text_shadow_color(fg_color: [f32; 4]) -> [f32; 4] {
    [
        fg_color[0] * TEXT_SHADOW_COLOR_TINT[0],
        fg_color[1] * TEXT_SHADOW_COLOR_TINT[1],
        fg_color[2] * TEXT_SHADOW_COLOR_TINT[2],
        fg_color[3] * TEXT_SHADOW_COLOR_TINT[3],
    ]
}

/// Compute the exact Bedrock text shadow offset in font-space units (`0x6ef5038`).
///
/// - Pure ASCII: `(0.65, 0.65)`
/// - Non-ASCII Unicode: `(0.65 * 0.7692308, 0.65 * 0.7692308) ≈ (0.5, 0.5)`
#[inline]
pub fn text_shadow_offset(is_unicode: bool) -> [f32; 2] {
    let m = if is_unicode {
        TEXT_SHADOW_UNICODE_MULT
    } else {
        1.0_f32
    };
    [
        TEXT_SHADOW_OFFSET_BASE[0] * m,
        TEXT_SHADOW_OFFSET_BASE[1] * m,
    ]
}

/// Compute the exact `UIRenderContext::flushText` (`0x8afbf5c`) draw origin in font-local coords,
/// applying the `+1.0f` GUI-unit top inset and optional pixel-truncation snapping.
#[inline]
pub fn flush_text_draw_origin(
    rect_min: [f32; 2],
    total_scale: f32,
    should_snap_to_pixel: bool,
    gui_data: &GuiData,
) -> [f32; 2] {
    let scale = if total_scale.is_finite() && total_scale > 0.0 {
        total_scale
    } else {
        1.0_f32
    };
    let mut draw_x = rect_min[0] / scale;
    let mut draw_y = (rect_min[1] + FLUSH_TEXT_TOP_OFFSET) / scale;
    if should_snap_to_pixel {
        draw_x = gui_data.round_to_nearest_pixel(draw_x);
        draw_y = gui_data.round_to_nearest_pixel(draw_y);
    }
    [draw_x, draw_y]
}

/// Bedrock 2D UI sprite shader materials (`sub_6F3CB40`, indices 1..=4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SpriteMaterial {
    /// Material 1: `"ui_textured_and_glcolor_sprite"` (nearest, color).
    #[default]
    StandardNearest,
    /// Material 2: `"ui_textured_and_glcolor_bilinear_sprite"` (bilinear, color).
    StandardBilinear,
    /// Material 3: `"ui_grayscale"` (nearest, grayscale).
    GrayscaleNearest,
    /// Material 4: `"ui_grayscale_bilinear"` (bilinear, grayscale).
    GrayscaleBilinear,
}

impl SpriteMaterial {
    /// Construct from Bedrock `SpriteComponent` `(grayscale, bilinear)` flag bits.
    #[inline]
    pub fn from_flags(grayscale: bool, bilinear: bool) -> Self {
        match (grayscale, bilinear) {
            (false, false) => Self::StandardNearest,
            (false, true) => Self::StandardBilinear,
            (true, false) => Self::GrayscaleNearest,
            (true, true) => Self::GrayscaleBilinear,
        }
    }

    /// True if bilinear filtering is enabled.
    #[inline]
    pub fn is_bilinear(self) -> bool {
        matches!(self, Self::StandardBilinear | Self::GrayscaleBilinear)
    }

    /// True if grayscale shader conversion is enabled.
    #[inline]
    pub fn is_grayscale(self) -> bool {
        matches!(self, Self::GrayscaleNearest | Self::GrayscaleBilinear)
    }

    /// Bedrock material index (`1..=4`, `sub_6F3CB40`).
    #[inline]
    pub fn material_index(self) -> u32 {
        match self {
            Self::StandardNearest => 1,
            Self::StandardBilinear => 2,
            Self::GrayscaleNearest => 3,
            Self::GrayscaleBilinear => 4,
        }
    }
}

/// Nine-slice rendering mode for a sprite control.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum NineSliceMode {
    /// Standard (non-nine-slice) sprite rendering.
    #[default]
    None,
    /// Native Bedrock `NinePatchLayer` (`0x8afd548` / `0x6fe0c14`).
    Bedrock {
        /// Border slices in `[left, top, right, bottom]` order (GUI units).
        slices_ltrb: [f32; 4],
        /// Optional `base_size` from texture `.json` sidecar (used to scale UV border widths).
        base_size: Option<[f32; 2]>,
        /// Optional sidecar `tiled` flag for edges/center.
        tiled: bool,
    },
    /// NetEase `is_new_nine_slice` / ModSDK `"oldNineSlice"` (`0x100cf014`).
    ///
    /// Note: Automatically falls back to the native `Bedrock` path when
    /// `clip_direction != ClipDirection::None && clip_ratio != 0.0` (`0x6f487b4`).
    NetEaseOld {
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
    },
}

/// Bedrock sprite `clip_direction` enum (`sub_70113C0`, `0..=5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum ClipDirection {
    #[default]
    None = 0,
    Left = 1,
    Right = 2,
    Up = 3,
    Down = 4,
    Center = 5,
}

impl ClipDirection {
    /// Parse from Bedrock integer code `0..=5`.
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Left,
            2 => Self::Right,
            3 => Self::Up,
            4 => Self::Down,
            5 => Self::Center,
            _ => Self::None,
        }
    }

    /// Parse from JSON UI string (`"left"`, `"right"`, `"up"`, `"down"`, `"center"`, `"none"`).
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            "center" => Self::Center,
            _ => Self::None,
        }
    }
}

/// Bedrock sprite `tiled` mode (`sub_6F6CA54`, `0..=3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum TiledMode {
    #[default]
    None = 0,
    X = 1,
    Y = 2,
    Both = 3,
}

impl TiledMode {
    /// Parse from Bedrock integer code (`0=false, 1="x", 2="y", 3=true/"xy"/"yx"`).
    #[inline]
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::X,
            2 => Self::Y,
            3 => Self::Both,
            _ => Self::None,
        }
    }
}

/// Draw command for a 2D UI sprite (`SpriteComponent`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpriteDrawCmd {
    /// Unique runtime control identifier.
    pub control_id: u64,
    /// Full UI tree path (e.g. `"/root/panel/button/bg"`).
    pub control_path: String,
    /// Control z-layer index (for diagnostics/sorting).
    pub layer: i32,
    /// Logical top-left position `[x, y]` in GUI coordinates.
    pub pos: [f32; 2],
    /// Logical size `[w, h]` in GUI coordinates.
    pub size: [f32; 2],
    /// Texture handle in [`crate::texture::TextureStore`]; `None` draws a solid 1×1 white texel.
    pub texture_id: Option<TextureId>,
    /// Optional pixel-space UV origin `[u, v]` (defaults to `[0.0, 0.0]`).
    pub uv: Option<[f32; 2]>,
    /// Optional pixel-space UV extent `[uw, uh]` (defaults to full texture dimensions).
    pub uv_size: Option<[f32; 2]>,
    /// RGBA tint color with propagated alpha already baked into `color[3]`.
    pub color: [f32; 4],
    /// Sprite material selecting nearest/bilinear and standard/grayscale.
    pub material: SpriteMaterial,
    /// Nine-slice configuration.
    pub nineslice: NineSliceMode,
    /// Partial clip direction (`clip_direction`).
    pub clip_direction: ClipDirection,
    /// Partial clip fraction in `[0.0, 1.0]` (`clip_ratio`).
    pub clip_ratio: f32,
    /// Snap clip region to integer source texels (`clip_pixelperfect`, default `true`).
    pub clip_pixelperfect: bool,
    /// Aspect-fill center UV cropping (`fill`, takes precedence over `keep_ratio`).
    pub fill: bool,
    /// Aspect-fit letterboxing (`keep_ratio`).
    pub keep_ratio: bool,
    /// Tiled repetition mode (`tiled`).
    pub tiled: TiledMode,
    /// Per-axis tile scale multiplier (`tiled_scale`, default `[1.0, 1.0]`).
    pub tiled_scale: [f32; 2],
    /// Bedrock `pixel_perfect` flag (default `true`).
    pub pixel_perfect: bool,
    /// Bedrock `color_corrected` flag (default `false`).
    pub color_corrected: bool,
    /// Screen-space CCW rotation angle in degrees (`rotate_angle`, `0x6f48224`).
    pub rotate_angle_deg: f32,
    /// Normalized pivot `[0..1, 0..1]` within `[pos, pos + size]` (`rotate_pivot`, default `[0.5, 0.5]`).
    pub rotate_pivot: [f32; 2],
    /// Optional per-command scissor rect `[x, y, w, h]` in logical GUI coordinates.
    pub scissor: Option<[f32; 4]>,
}

impl Default for SpriteDrawCmd {
    fn default() -> Self {
        Self {
            control_id: 0,
            control_path: String::new(),
            layer: 0,
            pos: [0.0, 0.0],
            size: [0.0, 0.0],
            texture_id: None,
            uv: None,
            uv_size: None,
            color: [1.0, 1.0, 1.0, 1.0],
            material: SpriteMaterial::StandardNearest,
            nineslice: NineSliceMode::None,
            clip_direction: ClipDirection::None,
            clip_ratio: 0.0,
            clip_pixelperfect: true,
            fill: false,
            keep_ratio: false,
            tiled: TiledMode::None,
            tiled_scale: [1.0, 1.0],
            pixel_perfect: true,
            color_corrected: false,
            rotate_angle_deg: 0.0,
            rotate_pivot: [0.5, 0.5],
            scissor: None,
        }
    }
}

impl SpriteDrawCmd {
    /// Convenience constructor for a textured sprite at `(pos, size)` with sensible defaults.
    pub fn textured(texture_id: TextureId, pos: [f32; 2], size: [f32; 2]) -> Self {
        Self {
            texture_id: Some(texture_id),
            pos,
            size,
            ..Self::default()
        }
    }

    /// Convenience constructor for a solid-color rectangle (no texture needed).
    pub fn solid(color: [f32; 4], pos: [f32; 2], size: [f32; 2]) -> Self {
        Self {
            texture_id: None,
            pos,
            size,
            color,
            ..Self::default()
        }
    }
}

/// Draw command for a single pre-rasterized text glyph quad (shadow or foreground pass).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlyphQuadCmd {
    /// Owning label/text control ID.
    pub control_id: u64,
    /// Full UI tree path of the owning text control.
    pub control_path: String,
    /// Control z-layer index.
    pub layer: i32,
    /// Logical top-left position `[x, y]` in GUI coordinates.
    pub pos: [f32; 2],
    /// Logical quad size `[w, h]` in GUI coordinates.
    pub size: [f32; 2],
    /// Horizontal italic shear in logical GUI units (`±1.0f` in font units scaled by `total_scale`).
    ///
    /// Top vertices shift `+italic_shear_px` (right), bottom vertices shift `-italic_shear_px` (left).
    pub italic_shear_px: f32,
    /// RGBA vertex/tint color.
    pub color: [f32; 4],
    /// Glyph bitmap width in texels.
    pub glyph_w: u32,
    /// Glyph bitmap height in texels.
    pub glyph_h: u32,
    /// `true` for 4-byte RGBA8 (multi-color emoji / `BitmapFont`),
    /// `false` for 1-byte alpha coverage (`TrueTypeFont` / `MsdfSmoothFont`).
    pub is_rgba: bool,
    /// Tightly packed pixel buffer (`glyph_w * glyph_h * (4 if is_rgba else 1)` bytes).
    pub pixels: Vec<u8>,
    /// Enable bilinear filtering (`true` for smooth/TTF, `false` for crisp bitmap glyphs).
    pub bilinear: bool,
    /// Local UV sub-rect `[u0, v0, u1, v1]` inside the glyph bitmap (default `[0.0, 0.0, 1.0, 1.0]`).
    #[serde(default = "default_unit_uv")]
    pub local_uv: [f32; 4],
    /// Optional per-command scissor rect `[x, y, w, h]` in logical GUI coordinates.
    pub scissor: Option<[f32; 4]>,
}

fn default_unit_uv() -> [f32; 4] {
    [0.0, 0.0, 1.0, 1.0]
}

impl Default for GlyphQuadCmd {
    fn default() -> Self {
        Self {
            control_id: 0,
            control_path: String::new(),
            layer: 0,
            pos: [0.0, 0.0],
            size: [0.0, 0.0],
            italic_shear_px: 0.0,
            color: [1.0, 1.0, 1.0, 1.0],
            glyph_w: 0,
            glyph_h: 0,
            is_rgba: false,
            pixels: Vec::new(),
            bilinear: false,
            local_uv: default_unit_uv(),
            scissor: None,
        }
    }
}

/// Physical pixel rectangle excluded from pixel-parity diffing (3D/custom renderers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedRect {
    /// UI control path owning the excluded region.
    pub control_path: String,
    /// Custom renderer identifier (e.g. `"ItemRenderer"`, `"PaperDoll"`, `"Panorama"`).
    pub renderer: String,
    /// Physical pixel rectangle `[x, y, w, h]`.
    pub rect_phys: [u32; 4],
}

impl ExcludedRect {
    /// Inclusive left X coordinate in physical pixels.
    #[inline]
    pub fn x0(&self) -> u32 {
        self.rect_phys[0]
    }

    /// Inclusive top Y coordinate in physical pixels.
    #[inline]
    pub fn y0(&self) -> u32 {
        self.rect_phys[1]
    }

    /// Exclusive right X coordinate in physical pixels.
    #[inline]
    pub fn x1(&self) -> u32 {
        self.rect_phys[0].saturating_add(self.rect_phys[2])
    }

    /// Exclusive bottom Y coordinate in physical pixels.
    #[inline]
    pub fn y1(&self) -> u32 {
        self.rect_phys[1].saturating_add(self.rect_phys[3])
    }

    /// Returns true if physical pixel `(x, y)` lies inside this excluded rect.
    #[inline]
    pub fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x0() && x < self.x1() && y >= self.y0() && y < self.y1()
    }
}

/// Draw command for an excluded 3D/custom renderer control (`ItemRenderer`, `PaperDoll`, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaceholderDrawCmd {
    /// Owning control ID.
    pub control_id: u64,
    /// Full UI tree path.
    pub control_path: String,
    /// Control z-layer index.
    pub layer: i32,
    /// Custom renderer type name (e.g. `"ItemRenderer"`, `"PaperDoll"`).
    pub renderer: String,
    /// Logical top-left position `[x, y]` in GUI coordinates.
    pub pos: [f32; 2],
    /// Logical size `[w, h]` in GUI coordinates.
    pub size: [f32; 2],
    /// Optional per-command scissor rect `[x, y, w, h]` in logical GUI coordinates.
    pub scissor: Option<[f32; 4]>,
    /// Optional subtle debug fill tint; `None` renders transparently (parity mode).
    pub debug_tint: Option<[f32; 4]>,
}

impl Default for PlaceholderDrawCmd {
    fn default() -> Self {
        Self {
            control_id: 0,
            control_path: String::new(),
            layer: 0,
            renderer: String::new(),
            pos: [0.0, 0.0],
            size: [0.0, 0.0],
            scissor: None,
            debug_tint: None,
        }
    }
}

impl PlaceholderDrawCmd {
    /// Convert this placeholder's logical bounds into a physical [`ExcludedRect`]
    /// clamped to `[0..phys_w, 0..phys_h]` and its effective scissor.
    pub fn to_excluded_rect(
        &self,
        gui_data: &GuiData,
        batch_scissor: Option<[f32; 4]>,
    ) -> Option<ExcludedRect> {
        let mut x0 = ((self.pos[0] * gui_data.gui_scale - 0.5).ceil() as i32)
            .clamp(0, gui_data.phys_w as i32);
        let mut y0 = ((self.pos[1] * gui_data.gui_scale - 0.5).ceil() as i32)
            .clamp(0, gui_data.phys_h as i32);
        let mut x1 = (((self.pos[0] + self.size[0]) * gui_data.gui_scale - 0.5).ceil() as i32)
            .clamp(0, gui_data.phys_w as i32);
        let mut y1 = (((self.pos[1] + self.size[1]) * gui_data.gui_scale - 0.5).ceil() as i32)
            .clamp(0, gui_data.phys_h as i32);

        for sc in [batch_scissor, self.scissor].into_iter().flatten() {
            let [sx0, sy0, sx1, sy1] = gui_data.scissor_to_phys_bounds(sc)?;
            x0 = x0.max(sx0);
            y0 = y0.max(sy0);
            x1 = x1.min(sx1);
            y1 = y1.min(sy1);
        }

        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(ExcludedRect {
            control_path: self.control_path.clone(),
            renderer: self.renderer.clone(),
            rect_phys: [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32],
        })
    }
}

/// Ordered render batch corresponding to Bedrock `RenderBatch` (`0x74a659c`).
///
/// Within each batch, commands execute in exact Bedrock queue order:
/// 1. `sprites` (Queue 1)
/// 2. `placeholders` (Queue 2 — `CustomRenderComponent`)
/// 3. `glyphs` (Queue 3 — `TextComponent`)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderBatch {
    /// Batch-level logical scissor rect `[x, y, w, h]`.
    ///
    /// Per `0x74a6d18`, if `Some([_, _, w, h])` has `w < 1.0 || h < 1.0`, the entire batch is skipped.
    pub scissor: Option<[f32; 4]>,
    /// Batch-level color tint multiplied into sprites (default white `[1, 1, 1, 1]`).
    pub tint_color: [f32; 4],
    /// Batch propagated alpha (default `1.0`).
    pub alpha: f32,
    /// Queue 1: Sprite draw commands.
    pub sprites: Vec<SpriteDrawCmd>,
    /// Queue 2: Custom/3D placeholder commands.
    pub placeholders: Vec<PlaceholderDrawCmd>,
    /// Queue 3: Text glyph draw commands.
    pub glyphs: Vec<GlyphQuadCmd>,
}

impl Default for RenderBatch {
    fn default() -> Self {
        Self {
            scissor: None,
            tint_color: [1.0, 1.0, 1.0, 1.0],
            alpha: 1.0,
            sprites: Vec::new(),
            placeholders: Vec::new(),
            glyphs: Vec::new(),
        }
    }
}

impl RenderBatch {
    /// Create an empty batch with optional logical scissor `[x, y, w, h]`.
    pub fn new(scissor: Option<[f32; 4]>) -> Self {
        Self {
            scissor,
            ..Self::default()
        }
    }

    /// True if all 3 queues are empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.sprites.is_empty() && self.placeholders.is_empty() && self.glyphs.is_empty()
    }

    /// True if this batch has a degenerate scissor (`w < 1.0f || h < 1.0f`) that skips all queues
    /// per `ScreenView::_renderBatch` (`0x74a6d18..0x74a6d30`).
    #[inline]
    pub fn is_degenerate_scissor(&self) -> bool {
        matches!(self.scissor, Some([_, _, w, h]) if w < 1.0_f32 || h < 1.0_f32)
    }
}

/// Complete frame display list ready for deterministic CPU rasterization and `explain_pixel`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayList {
    /// Ordered render batches.
    pub batches: Vec<RenderBatch>,
    /// Explicit physical exclusion rects (supplemented automatically by `PlaceholderDrawCmd`s).
    pub excluded_masks: Vec<ExcludedRect>,
}

impl DisplayList {
    /// Create an empty `DisplayList`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push a pre-built `RenderBatch`.
    pub fn push_batch(&mut self, batch: RenderBatch) {
        self.batches.push(batch);
    }

    /// Push an explicit `ExcludedRect`.
    pub fn push_excluded_mask(&mut self, rect: ExcludedRect) {
        self.excluded_masks.push(rect);
    }

    /// Push a `SpriteDrawCmd`, appending to the last batch if its scissor matches,
    /// its overlay layer side (`layer >= OVERLAY_LAYER_THRESHOLD`) matches, and
    /// no placeholders or glyphs have been queued yet (preserving strict paint order).
    pub fn push_sprite(&mut self, cmd: SpriteDrawCmd) {
        let is_overlay = cmd.layer >= OVERLAY_LAYER_THRESHOLD;
        let can_append = self.batches.last().is_some_and(|b| {
            b.scissor == cmd.scissor
                && b.tint_color == [1.0, 1.0, 1.0, 1.0]
                && b.alpha == 1.0
                && b.placeholders.is_empty()
                && b.glyphs.is_empty()
                && b.sprites
                    .last()
                    .is_none_or(|prev| (prev.layer >= OVERLAY_LAYER_THRESHOLD) == is_overlay)
        });
        if can_append {
            self.batches.last_mut().unwrap().sprites.push(cmd);
        } else {
            let mut batch = RenderBatch::new(cmd.scissor);
            batch.sprites.push(cmd);
            self.batches.push(batch);
        }
    }

    /// Push a `PlaceholderDrawCmd`, preserving strict paint order with respect to glyphs,
    /// scissors, and the overlay layer split boundary.
    pub fn push_placeholder(&mut self, cmd: PlaceholderDrawCmd) {
        let is_overlay = cmd.layer >= OVERLAY_LAYER_THRESHOLD;
        let can_append = self.batches.last().is_some_and(|b| {
            let batch_overlay_ok = b
                .placeholders
                .last()
                .map(|p| (p.layer >= OVERLAY_LAYER_THRESHOLD) == is_overlay)
                .or_else(|| {
                    b.sprites
                        .last()
                        .map(|s| (s.layer >= OVERLAY_LAYER_THRESHOLD) == is_overlay)
                })
                .unwrap_or(true);
            b.scissor == cmd.scissor
                && b.tint_color == [1.0, 1.0, 1.0, 1.0]
                && b.alpha == 1.0
                && b.glyphs.is_empty()
                && batch_overlay_ok
        });
        if can_append {
            self.batches.last_mut().unwrap().placeholders.push(cmd);
        } else {
            let mut batch = RenderBatch::new(cmd.scissor);
            batch.placeholders.push(cmd);
            self.batches.push(batch);
        }
    }

    /// Push a `GlyphQuadCmd`, appending to the last batch if its scissor and overlay side match.
    pub fn push_glyph(&mut self, cmd: GlyphQuadCmd) {
        let is_overlay = cmd.layer >= OVERLAY_LAYER_THRESHOLD;
        let can_append = self.batches.last().is_some_and(|b| {
            let batch_overlay_ok = b
                .glyphs
                .last()
                .map(|g| (g.layer >= OVERLAY_LAYER_THRESHOLD) == is_overlay)
                .or_else(|| {
                    b.placeholders
                        .last()
                        .map(|p| (p.layer >= OVERLAY_LAYER_THRESHOLD) == is_overlay)
                })
                .or_else(|| {
                    b.sprites
                        .last()
                        .map(|s| (s.layer >= OVERLAY_LAYER_THRESHOLD) == is_overlay)
                })
                .unwrap_or(true);
            b.scissor == cmd.scissor
                && b.tint_color == [1.0, 1.0, 1.0, 1.0]
                && b.alpha == 1.0
                && batch_overlay_ok
        });
        if can_append {
            self.batches.last_mut().unwrap().glyphs.push(cmd);
        } else {
            let mut batch = RenderBatch::new(cmd.scissor);
            batch.glyphs.push(cmd);
            self.batches.push(batch);
        }
    }

    /// Collect all physical [`ExcludedRect`]s from explicit `excluded_masks` AND all
    /// `PlaceholderDrawCmd`s in non-degenerate batches.
    pub fn collect_excluded_masks(&self, gui_data: &GuiData) -> Vec<ExcludedRect> {
        let mut out = self.excluded_masks.clone();
        for batch in &self.batches {
            if batch.is_degenerate_scissor() {
                continue;
            }
            for ph in &batch.placeholders {
                if let Some(rect) = ph.to_excluded_rect(gui_data, batch.scissor) {
                    out.push(rect);
                }
            }
        }
        out
    }

    /// Clear all batches and exclusion masks.
    pub fn clear(&mut self) {
        self.batches.clear();
        self.excluded_masks.clear();
    }
}
