//! `mcui-render`: Exact Bedrock NetEase 3.11 `GuiData` snapping, `DisplayList`,
//! deterministic CPU rasterizer, PNG I/O, `explain_pixel(x, y)`, and anti-blindspot
//! diff & 1:1 / 4× zoom montage engine.
//!
//! This crate is intentionally self-contained with zero dependencies on `mcui-json` or
//! `mcui-font`.

pub mod diff;
pub mod display_list;
pub mod display_list_export;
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
pub use display_list_export::{
    decode_mudl_buffer, emit_glyph_gpu_quad, emit_placeholder_gpu_quads, emit_sprite_gpu_quads,
    encode_mudl_quads, export_display_list_to_mudl, pack_rgba_u32, rasterize_mudl_reference,
    rasterize_mudl_software, GlyphAtlas, GlyphAtlasRect, GpuQuad, MudlHeader, StaticAtlas,
    StaticAtlasRect, MUDL_HEADER_BYTES, MUDL_MAGIC, MUDL_QUAD_BYTES, MUDL_VERSION,
    QUAD_FLAG_BILINEAR, QUAD_FLAG_GRAYSCALE, QUAD_FLAG_REPEAT_UV, STATIC_ATLAS_MAX_ITEM_DIM,
    TEX_ID_GLYPH_ATLAS, TEX_ID_STATIC_ATLAS, TEX_ID_STATIC_BASE, TEX_ID_WHITE, WHITE_1X1_RGBA,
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
    apply_sprite_material_tint, normalize_texture_key, rgb_to_grayscale_luma,
    ColdTextureAuditState, TextureId, TextureImage, TextureStore, WrapMode, GRAYSCALE_WEIGHTS,
};
