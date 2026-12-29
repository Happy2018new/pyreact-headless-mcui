//! `mcui-render`: Exact Bedrock NetEase 3.11 `GuiData` snapping, `DisplayList`,
//! deterministic CPU rasterizer, PNG I/O, `explain_pixel(x, y)`, and anti-blindspot
//! diff & 1:1 / 4× zoom montage engine.
//!
//! This crate is intentionally self-contained with zero dependencies on `mcui-json` or
//! `mcui-font`.

pub mod diff;
pub mod display_list;
pub mod error;
pub mod gui_data;
pub mod rasterizer;
pub mod texture;

pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use diff::{
    compute_diff, render_diff_montage, ControlBbox, ControlDiffStat, DiffComponent, DiffConfig,
    DiffReport, ErrorCluster, GlobalDiffMetrics,
};
pub use display_list::{
    flush_text_draw_origin, text_shadow_color, text_shadow_offset, ClipDirection, DisplayList,
    ExcludedRect, GlyphQuadCmd, NineSliceMode, PlaceholderDrawCmd, RenderBatch, SpriteDrawCmd,
    SpriteMaterial, TiledMode, FLUSH_TEXT_TOP_OFFSET, OVERLAY_LAYER_THRESHOLD,
    TEXT_SHADOW_COLOR_TINT, TEXT_SHADOW_OFFSET_BASE, TEXT_SHADOW_UNICODE_MULT,
};
pub use error::RenderError;
pub use gui_data::{
    ceil_to_nearest_pixel_raw, floor_to_i32, round_to_nearest_pixel_raw, GuiData,
    GUI_SCALE_MOBILE_MIN, GUI_SCALE_TABLE,
};
pub use rasterizer::{
    apply_clip, apply_fill, apply_keep_ratio, compute_batches_dirty_rect,
    compute_display_list_dirty_rect, compute_rotate_matrix, display_list_has_overlay,
    explain_pixel, find_overlay_batch_split, rasterize, rasterize_batches_into,
    rasterize_batches_into_region, rasterize_into, rasterize_into_region, Framebuffer, PixelHit,
    PixelHitKind,
};
pub use texture::{
    apply_sprite_material_tint, rgb_to_grayscale_luma, TextureId, TextureImage, TextureStore,
    WrapMode, GRAYSCALE_WEIGHTS,
};
