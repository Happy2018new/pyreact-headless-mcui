//! `UiEngine`: Master headless UI runtime orchestrator bridging `mcui-json`, `mcui-font`,
//! `mcui-render`, and all `mcui-core` subsystems (`VisualTree`, `LayoutManager`, `DataBinding`,
//! interactive widgets, `UIAnimationController`, `SoundEventRecorder`, and JSON-RPC dispatch).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use mcui_font::{FontAssetProvider, FontEngine, TextAlignment};
use mcui_json::{
    default_env_vars, parse_texture_sidecar, LangTable, ResourcePackStack, SoundDefinitions,
    TextureSidecar, UiRegistry,
};
use mcui_render::{
    compute_batches_dirty_rect, compute_diff, compute_display_list_dirty_rect,
    display_list_has_overlay, explain_pixel, find_overlay_batch_split, rasterize_batches_into,
    rasterize_batches_into_region, rasterize_into, rasterize_into_region, render_diff_montage,
    ClipDirection, ColdTextureAuditState, ControlBbox, DiffConfig, DisplayList, ExcludedRect,
    Framebuffer, GlyphAtlas, GpuQuad, GuiData, NineSliceMode, PixelHitKind, RenderBatch,
    StaticAtlas, TextureId, TextureImage, TextureStore, OVERLAY_LAYER_THRESHOLD,
    TEX_ID_GLYPH_ATLAS, TEX_ID_STATIC_ATLAS, TEX_ID_STATIC_BASE, TEX_ID_WHITE, WHITE_1X1_RGBA,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::animation::{
    AnimationComponent, SoundEventRecorder, UIAnimationController, UiAnimation,
};
use crate::binding::{run_bind_data, run_update_bindings};
use crate::control::{ControlId, VisualTree};
use crate::layout::{
    build_modsdk_full_axis, measure_text_control, process_layout, refresh_grid_items, Anchor,
    LayoutAxisExpr, LayoutAxisPair, DEFAULT_MAX_BOUND, DEFAULT_MIN_BOUND,
};
use crate::render_bridge::{
    build_display_list, collect_rendered_rects, export_screens_to_mudl, CachedTextureEntry,
    RenderedRectEntry, TextureCache,
};
use crate::widgets::{
    clear_all_hover_states, deselect_text_edit_and_emit, handle_key, handle_pointer_down,
    handle_pointer_move, handle_pointer_up, handle_wheel, hit_test_control,
    reset_button_visual_to_default, resolve_scroll_parts, scroll_view_axis,
    set_scroll_pos_internal, set_select_control, set_slider_value_internal, set_text_edit_content,
    set_toggle_state_internal, sync_scroll_view_layout, sync_slider_visuals, tick_scroll_views,
    EngineEvent, HitTestResult, InputMode, ScreenInputState,
};
use crate::CoreError;

/// Clean 15-line `FontAssetProvider` adapter over `mcui_json::ResourcePackStack`.
#[derive(Debug, Clone)]
pub struct PackStackFontProvider {
    stack: ResourcePackStack,
}

impl PackStackFontProvider {
    pub fn new(stack: ResourcePackStack) -> Self {
        Self { stack }
    }
}

impl FontAssetProvider for PackStackFontProvider {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        let path = self.stack.resolve_file(rel_path)?;
        fs::read(path).ok()
    }
}

/// Engine initialization configuration matching `docs/FFI_PROTOCOL.md` §2.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineConfig {
    #[serde(default)]
    pub game_data_root: Option<String>,
    #[serde(default)]
    pub extra_packs: Vec<String>,
    #[serde(default = "default_phys_w")]
    pub phys_width: u32,
    #[serde(default = "default_phys_h")]
    pub phys_height: u32,
    #[serde(default)]
    pub gui_scale: Option<f32>,
    #[serde(default = "default_locale")]
    pub locale: String,
    #[serde(default)]
    pub touch_mode: bool,
    #[serde(default)]
    pub platform: i32,
    /// `[top, right, bottom, left]` logical safe-area insets.
    #[serde(default)]
    pub safe_area_insets: [f32; 4],
}

fn default_phys_w() -> u32 {
    1280
}
fn default_phys_h() -> u32 {
    720
}
fn default_locale() -> String {
    "zh_CN".to_string()
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            game_data_root: None,
            extra_packs: Vec::new(),
            phys_width: 1280,
            phys_height: 720,
            gui_scale: None,
            locale: "zh_CN".to_string(),
            touch_mode: false,
            platform: 0,
            safe_area_insets: [0.0; 4],
        }
    }
}

/// One live screen instance inside `UiEngine`.
pub struct ScreenInstance {
    pub tree: VisualTree,
    pub anim_ctrl: UIAnimationController,
    pub input_state: ScreenInputState,
    pub bindings: IndexMap<String, Value>,
    pub is_push: bool,
}

/// Metadata and borrowed pixel pointer returned by [`UiEngine::render_rgba_fast`].
///
/// - `dirty == 0`: Frame identical to previous frame (`ptr` is null, `len == 0`).
/// - `dirty == 1`: Partial dirty rect `(rx, ry, rw, rh)` copied into `last_patch_rgba`.
/// - `dirty == 2`: Full frame `(0, 0, width, height)` pointing directly to `last_framebuffer.pixels`.
#[derive(Debug, Clone, Copy)]
pub struct FastFrameMeta {
    pub dirty: i32,
    pub width: u32,
    pub height: u32,
    pub rx: u32,
    pub ry: u32,
    pub rw: u32,
    pub rh: u32,
    pub ptr: *const u8,
    pub len: usize,
}

/// Metadata and borrowed payload pointer returned by [`UiEngine::render_rgba_tiles`].
///
/// - `mode == 0`: No pixel change since last sent frame (`ptr` is null, `len == 0`, `tile_count == 0`).
/// - `mode == 2`: Full frame RGBA `(0, 0, width, height)` pointing directly to `last_framebuffer.pixels`.
/// - `mode == 3`: Packed 64x64 tile-diff payload pointing to `tile_pack_buf`:
///   `[u32_be tile_count]` followed for each changed tile by
///   `[u16_be tx, u16_be ty, u16_be tw, u16_be th, u8[tw*th*4]]`.
#[derive(Debug, Clone, Copy)]
pub struct TileFrameMeta {
    pub mode: i32,
    pub dirty: i32,
    pub width: u32,
    pub height: u32,
    pub rx: u32,
    pub ry: u32,
    pub rw: u32,
    pub rh: u32,
    pub tile_count: u32,
    pub ptr: *const u8,
    pub len: usize,
}

#[inline]
fn norm_f32_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0_f32.to_bits()
    } else {
        v.to_bits()
    }
}

#[inline]
fn hash_f32<H: Hasher>(h: &mut H, v: f32) {
    norm_f32_bits(v).hash(h);
}

#[inline]
fn hash_f32_2<H: Hasher>(h: &mut H, a: [f32; 2]) {
    hash_f32(h, a[0]);
    hash_f32(h, a[1]);
}

#[inline]
fn hash_f32_4<H: Hasher>(h: &mut H, a: [f32; 4]) {
    hash_f32(h, a[0]);
    hash_f32(h, a[1]);
    hash_f32(h, a[2]);
    hash_f32(h, a[3]);
}

#[inline]
fn hash_opt_f32_2<H: Hasher>(h: &mut H, o: Option<[f32; 2]>) {
    match o {
        None => 0u8.hash(h),
        Some(v) => {
            1u8.hash(h);
            hash_f32_2(h, v);
        }
    }
}

#[inline]
fn hash_opt_f32_4<H: Hasher>(h: &mut H, o: Option<[f32; 4]>) {
    match o {
        None => 0u8.hash(h),
        Some(v) => {
            1u8.hash(h);
            hash_f32_4(h, v);
        }
    }
}

fn compute_batches_fingerprint(
    batches: &[RenderBatch],
    gui_data: &GuiData,
    bg_rgba: [u8; 4],
    draw_placeholders: bool,
) -> u64 {
    let mut h = DefaultHasher::new();
    gui_data.phys_w.hash(&mut h);
    gui_data.phys_h.hash(&mut h);
    hash_f32(&mut h, gui_data.gui_scale);
    bg_rgba.hash(&mut h);
    draw_placeholders.hash(&mut h);
    batches.len().hash(&mut h);
    for batch in batches {
        hash_opt_f32_4(&mut h, batch.scissor);
        hash_f32_4(&mut h, batch.tint_color);
        hash_f32(&mut h, batch.alpha);
        batch.sprites.len().hash(&mut h);
        for s in &batch.sprites {
            hash_f32_2(&mut h, s.pos);
            hash_f32_2(&mut h, s.size);
            s.texture_id.hash(&mut h);
            hash_opt_f32_2(&mut h, s.uv);
            hash_opt_f32_2(&mut h, s.uv_size);
            hash_f32_4(&mut h, s.color);
            s.material.hash(&mut h);
            match s.nineslice {
                NineSliceMode::None => 0u8.hash(&mut h),
                NineSliceMode::Bedrock {
                    slices_ltrb,
                    base_size,
                    tiled,
                } => {
                    1u8.hash(&mut h);
                    hash_f32_4(&mut h, slices_ltrb);
                    hash_opt_f32_2(&mut h, base_size);
                    tiled.hash(&mut h);
                }
                NineSliceMode::NetEaseOld {
                    top,
                    bottom,
                    left,
                    right,
                } => {
                    2u8.hash(&mut h);
                    hash_f32_4(&mut h, [top, bottom, left, right]);
                }
            }
            s.clip_direction.hash(&mut h);
            hash_f32(&mut h, s.clip_ratio);
            s.clip_pixelperfect.hash(&mut h);
            s.fill.hash(&mut h);
            s.keep_ratio.hash(&mut h);
            s.tiled.hash(&mut h);
            hash_f32_2(&mut h, s.tiled_scale);
            s.pixel_perfect.hash(&mut h);
            s.color_corrected.hash(&mut h);
            hash_f32(&mut h, s.rotate_angle_deg);
            hash_f32_2(&mut h, s.rotate_pivot);
            hash_opt_f32_4(&mut h, s.scissor);
        }
        batch.placeholders.len().hash(&mut h);
        for p in &batch.placeholders {
            hash_f32_2(&mut h, p.pos);
            hash_f32_2(&mut h, p.size);
            hash_opt_f32_4(&mut h, p.scissor);
            hash_opt_f32_4(&mut h, p.debug_tint);
        }
        batch.glyphs.len().hash(&mut h);
        for g in &batch.glyphs {
            hash_f32_2(&mut h, g.pos);
            hash_f32_2(&mut h, g.size);
            hash_f32(&mut h, g.italic_shear_px);
            hash_f32_4(&mut h, g.color);
            g.glyph_w.hash(&mut h);
            g.glyph_h.hash(&mut h);
            g.is_rgba.hash(&mut h);
            g.pixels.hash(&mut h);
            g.bilinear.hash(&mut h);
            hash_f32_4(&mut h, g.local_uv);
            hash_opt_f32_4(&mut h, g.scissor);
        }
    }
    h.finish()
}

fn compute_display_list_fingerprint(
    dl: &DisplayList,
    gui_data: &GuiData,
    bg_rgba: [u8; 4],
    draw_placeholders: bool,
) -> u64 {
    compute_batches_fingerprint(&dl.batches, gui_data, bg_rgba, draw_placeholders)
}

type RenderStateKey = (u32, u32, u32, [u8; 4], bool);

/// Master headless MCUI engine.
pub struct UiEngine {
    pub packs: ResourcePackStack,
    pub registry: UiRegistry,
    pub lang: LangTable,
    pub sound_defs: SoundDefinitions,
    pub font_engine: Option<FontEngine>,
    pub texture_cache: TextureCache,
    pub textures: TextureStore,

    pub gui_data: GuiData,
    pub touch_mode: bool,
    pub platform: i32,
    pub locale: String,
    pub safe_area_insets: [f32; 4],

    pub global_bindings: IndexMap<String, Value>,
    pub screens: IndexMap<String, ScreenInstance>,
    pub hud_order: Vec<String>,
    pub overlay_order: Vec<String>,
    pub push_stack: Vec<String>,

    pub frame_index: u64,
    pub sim_time_s: f64,
    pub sound_recorder: SoundEventRecorder,

    pub last_display_list: Option<DisplayList>,
    pub last_bboxes: Vec<ControlBbox>,
    pub last_framebuffer: Option<Framebuffer>,
    pub last_excluded_masks: Vec<ExcludedRect>,
    pub last_dl_fingerprint: Option<u64>,
    pub last_render_state: Option<RenderStateKey>,
    pub last_dl_has_overlay: bool,
    pub last_patch_rgba: Vec<u8>,
    /// Previous frame RGBA buffer sent via [`UiEngine::render_rgba_tiles`] for 64x64 tile diffing.
    pub last_sent_rgba: Vec<u8>,
    /// Reusable packed tile-diff output buffer for [`UiEngine::render_rgba_tiles`] (`mode == 3`).
    pub tile_pack_buf: Vec<u8>,
    fb_generation: u64,
    last_sent_fb_gen: u64,
    /// Cached `layer < 500` backdrop framebuffer snapshot for overlay animations
    /// (Drawer scrim+slide, Modal, Toast, Tooltip) so full-screen overlay ticks skip
    /// re-rasterizing the static underlying screen.
    pub backdrop_framebuffer: Option<Framebuffer>,
    pub backdrop_batches: Vec<RenderBatch>,
    pub backdrop_cache_key: Option<(RenderStateKey, u64)>,
    pub backdrop_cache_hits: u64,
    /// Dynamic shelf-packed RGBA8 glyph atlas (`tex_id = 1`) for binary `MUDL` v2 export.
    pub glyph_atlas: GlyphAtlas,
    /// Dynamic shelf-packed RGBA8 small-texture / movable-type atlas (`tex_id = 2`).
    pub static_atlas: StaticAtlas,
    /// Reusable quad staging buffer for zero-allocation `MUDL` v2 export.
    mudl_quads: Vec<GpuQuad>,
    /// Reusable binary `MUDL` v2 output buffer.
    pub last_mudl_buf: Vec<u8>,
    /// Default `no_text` toggle respected by `mcui_export_display_list`.
    pub no_text: bool,
    /// Optional cold-texture 1-frame blank simulation (`SpriteComponent::render 0x6f489d0`).
    pub cold_audit: ColdTextureAuditState,
    /// Latest pointer position in UI logical coordinates (for `gui.get_mouse_position` / `ActorMotion.GetMousePosition`).
    pub last_pointer_logical: [f32; 2],
    /// Latest pointer-down position in UI logical coordinates (for `clientApi.GetTouchPos`).
    pub last_touch_down_logical: [f32; 2],
    /// Pending events generated by direct C ABI calls (e.g. `mcui_set_select_control`) drained on `tick`/`update_screen`.
    pub pending_events: Vec<EngineEvent>,
}

/// Default UI texture subdirectories scanned by [`UiEngine::prewarm_textures`] when `dirs` is empty.
pub const DEFAULT_PREWARM_DIRS: &[&str] = &[
    "textures/pyreact_ore/skin",
    "textures/pyreact_ore/hbui",
    "textures/pyreact_ore/vanilla",
    "textures/pyreact_ore/cover",
    "textures/pyreact_ore/gradients",
    "textures/pyreact_ore/protocol_fallbacks",
    "textures/pyreact_ore/type",
    "textures/hbui",
    "textures/ui",
];

impl UiEngine {
    /// Construct a new `UiEngine` from an [`EngineConfig`].
    pub fn new(config: EngineConfig) -> Result<Self, CoreError> {
        let extra: Vec<PathBuf> = config.extra_packs.iter().map(PathBuf::from).collect();
        let packs = if let Some(ref root) = config.game_data_root {
            if !root.is_empty() {
                ResourcePackStack::netease_3_11_default(root, extra)
            } else {
                ResourcePackStack::new(extra)
            }
        } else {
            ResourcePackStack::new(extra)
        };

        let registry = UiRegistry::from_pack_stack(&packs)?;
        let lang = packs.load_lang(&config.locale);
        let sound_defs = packs.load_sounds();
        let mut font_engine = FontEngine::new(PackStackFontProvider::new(packs.clone())).ok();
        if let Some(fe) = font_engine.as_mut() {
            fe.set_locale(&config.locale);
        }

        let gui_data = compute_gui_data(
            config.phys_width,
            config.phys_height,
            config.gui_scale,
            config.platform,
        );

        let mut engine = Self {
            packs,
            registry,
            lang,
            sound_defs,
            font_engine,
            texture_cache: TextureCache::new(),
            textures: TextureStore::new(),
            gui_data,
            touch_mode: config.touch_mode,
            platform: config.platform,
            locale: config.locale,
            safe_area_insets: config.safe_area_insets,
            global_bindings: IndexMap::new(),
            screens: IndexMap::new(),
            hud_order: Vec::new(),
            overlay_order: Vec::new(),
            push_stack: Vec::new(),
            frame_index: 0,
            sim_time_s: 0.0,
            sound_recorder: SoundEventRecorder::default(),
            last_display_list: None,
            last_bboxes: Vec::new(),
            last_framebuffer: None,
            last_excluded_masks: Vec::new(),
            last_dl_fingerprint: None,
            last_render_state: None,
            last_dl_has_overlay: false,
            last_patch_rgba: Vec::new(),
            last_sent_rgba: Vec::new(),
            tile_pack_buf: Vec::new(),
            fb_generation: 0,
            last_sent_fb_gen: 0,
            backdrop_framebuffer: None,
            backdrop_batches: Vec::new(),
            backdrop_cache_key: None,
            backdrop_cache_hits: 0,
            glyph_atlas: GlyphAtlas::new(),
            static_atlas: StaticAtlas::new(),
            mudl_quads: Vec::new(),
            last_mudl_buf: Vec::new(),
            no_text: false,
            cold_audit: ColdTextureAuditState::new(),
            last_pointer_logical: [0.0, 0.0],
            last_touch_down_logical: [0.0, 0.0],
            pending_events: Vec::new(),
        };
        engine.sync_default_global_bindings();
        Ok(engine)
    }

    /// Construct a lightweight in-memory `UiEngine` (zero disk I/O) for unit tests.
    pub fn new_headless_empty(phys_w: u32, phys_h: u32, gui_scale: f32) -> Self {
        let mut engine = Self {
            packs: ResourcePackStack::default(),
            registry: UiRegistry::new(),
            lang: LangTable::new(),
            sound_defs: SoundDefinitions::new(),
            font_engine: None,
            texture_cache: TextureCache::new(),
            textures: TextureStore::new(),
            gui_data: GuiData::new(phys_w, phys_h, gui_scale),
            touch_mode: false,
            platform: 0,
            locale: "zh_CN".to_string(),
            safe_area_insets: [0.0; 4],
            global_bindings: IndexMap::new(),
            screens: IndexMap::new(),
            hud_order: Vec::new(),
            overlay_order: Vec::new(),
            push_stack: Vec::new(),
            frame_index: 0,
            sim_time_s: 0.0,
            sound_recorder: SoundEventRecorder::default(),
            last_display_list: None,
            last_bboxes: Vec::new(),
            last_framebuffer: None,
            last_excluded_masks: Vec::new(),
            last_dl_fingerprint: None,
            last_render_state: None,
            last_dl_has_overlay: false,
            last_patch_rgba: Vec::new(),
            last_sent_rgba: Vec::new(),
            tile_pack_buf: Vec::new(),
            fb_generation: 0,
            last_sent_fb_gen: 0,
            backdrop_framebuffer: None,
            backdrop_batches: Vec::new(),
            backdrop_cache_key: None,
            backdrop_cache_hits: 0,
            glyph_atlas: GlyphAtlas::new(),
            static_atlas: StaticAtlas::new(),
            mudl_quads: Vec::new(),
            last_mudl_buf: Vec::new(),
            no_text: false,
            cold_audit: ColdTextureAuditState::new(),
            last_pointer_logical: [0.0, 0.0],
            last_touch_down_logical: [0.0, 0.0],
            pending_events: Vec::new(),
        };
        engine.sync_default_global_bindings();
        engine
    }

    fn language_uses_hyphens(&self) -> bool {
        let loc = self.locale.to_ascii_lowercase();
        !(loc.starts_with("zh") || loc.starts_with("ja") || loc.starts_with("ko"))
    }

    pub(crate) fn sync_default_global_bindings(&mut self) {
        let [top, right, bottom, left] = self.safe_area_insets;
        self.global_bindings
            .insert("#safezone_outer_top".to_string(), json!(top > 0.0));
        self.global_bindings
            .insert("#safezone_outer_right".to_string(), json!(right > 0.0));
        self.global_bindings
            .insert("#safezone_outer_bottom".to_string(), json!(bottom > 0.0));
        self.global_bindings
            .insert("#safezone_outer_left".to_string(), json!(left > 0.0));
        self.global_bindings
            .insert("#safezone_inner_top".to_string(), json!(false));
        self.global_bindings
            .insert("#safezone_inner_right".to_string(), json!(false));
        self.global_bindings
            .insert("#safezone_inner_bottom".to_string(), json!(false));
        self.global_bindings
            .insert("#safezone_inner_left".to_string(), json!(false));
        self.global_bindings
            .entry("#is_using_gamepad".to_string())
            .or_insert_with(|| json!(false));
        self.global_bindings
            .entry("#is_container_screen".to_string())
            .or_insert_with(|| json!(false));
        self.global_bindings
            .entry("#slider_enabled".to_string())
            .or_insert_with(|| json!(true));
    }

    fn build_env_vars(&self, extra: Option<&IndexMap<String, Value>>) -> IndexMap<String, Value> {
        let mut env = default_env_vars(self.touch_mode);
        let [top, right, bottom, left] = self.safe_area_insets;
        env.insert(
            "$top_vertical_safezone_size".to_string(),
            json!(["100%", top]),
        );
        env.insert(
            "$bottom_vertical_safezone_size".to_string(),
            json!(["100%", bottom]),
        );
        env.insert(
            "$left_horizontal_safezone_size".to_string(),
            json!([left, "100%"]),
        );
        env.insert(
            "$right_horizontal_safezone_size".to_string(),
            json!([right, "100%"]),
        );
        if let Some(ex) = extra {
            for (k, v) in ex {
                env.insert(k.clone(), v.clone());
            }
        }
        env
    }

    fn logical_size(&self) -> [f32; 2] {
        [self.gui_data.logical_w, self.gui_data.logical_h]
    }

    fn input_mode(&self) -> InputMode {
        if self.touch_mode {
            InputMode::Touch
        } else {
            InputMode::Mouse
        }
    }

    fn merged_bindings_for(&self, screen_id: &str) -> IndexMap<String, Value> {
        let mut out = self.global_bindings.clone();
        if let Some(scr) = self.screens.get(screen_id) {
            for (k, v) in &scr.bindings {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }

    /// Active topmost interactive screen id (push stack top -> overlay top -> hud top).
    pub fn top_input_screen_id(&self) -> Option<String> {
        for sid in self.push_stack.iter().rev() {
            if self.screens.get(sid).is_some_and(|s| s.tree.visible) {
                return Some(sid.clone());
            }
        }
        for sid in self.overlay_order.iter().rev() {
            if self.screens.get(sid).is_some_and(|s| s.tree.visible) {
                return Some(sid.clone());
            }
        }
        for sid in self.hud_order.iter().rev() {
            if self.screens.get(sid).is_some_and(|s| s.tree.visible) {
                return Some(sid.clone());
            }
        }
        None
    }

    /// Ordered screen IDs visible for rendering (`HUD` -> `overlay` -> visible `push_stack`).
    fn render_screen_order(&self) -> Vec<String> {
        let mut out = Vec::new();
        let vis_push: Vec<&String> = self
            .push_stack
            .iter()
            .filter(|sid| self.screens.get(*sid).is_some_and(|s| s.tree.visible))
            .collect();
        let menu_covers_hud = vis_push.iter().any(|sid| {
            self.screens
                .get(*sid)
                .is_some_and(|s| s.tree.is_showing_menu && s.tree.render_only_when_topmost)
        });
        if !menu_covers_hud {
            for sid in &self.hud_order {
                if self.screens.get(sid).is_some_and(|s| s.tree.visible) {
                    out.push(sid.clone());
                }
            }
        }
        for sid in &self.overlay_order {
            if self.screens.get(sid).is_some_and(|s| s.tree.visible) {
                out.push(sid.clone());
            }
        }
        // Push stack: find topmost visible screen with `render_only_when_topmost == true`
        if !vis_push.is_empty() {
            let mut start_idx = 0usize;
            for (i, sid) in vis_push.iter().enumerate() {
                if self
                    .screens
                    .get(*sid)
                    .is_some_and(|s| s.tree.render_only_when_topmost)
                {
                    start_idx = i;
                }
            }
            for sid in &vis_push[start_idx..] {
                out.push((*sid).clone());
            }
        }
        out
    }

    /// Apply current `safe_area_insets` to existing screens' `outer_top/right/bottom/left` controls.
    fn apply_safe_area_to_screens(&mut self) {
        let [top, right, bottom, left] = self.safe_area_insets;
        let ids: Vec<String> = self.screens.keys().cloned().collect();
        for sid in ids {
            if let Some(scr) = self.screens.get_mut(&sid) {
                let mut touched = false;
                for (name, axis, px) in [
                    ("outer_top", 1usize, top),
                    ("outer_bottom", 1usize, bottom),
                    ("outer_left", 0usize, left),
                    ("outer_right", 0usize, right),
                ] {
                    if let Some(cid) = scr.tree.find_descendant_by_name(scr.tree.root, name) {
                        if let Some(l) = scr.tree.get_mut(cid).and_then(|c| c.layout.as_mut()) {
                            *l.size.axis_mut(axis) = LayoutAxisExpr::pixel(px);
                            touched = true;
                        }
                        scr.tree.set_visible(cid, px > 0.0);
                    }
                }
                if touched {
                    scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                    scr.tree.bindings_dirty = true;
                }
            }
        }
    }

    /// Execute `ScreenView::_updateVisualTree` incremental dirty-aware convergence loop (`spec_01` §2.2).
    pub fn update_visual_tree(&mut self, screen_id: &str, force: bool) {
        let root_size = self.logical_size();
        let use_hyphens = self.language_uses_hyphens();

        let needs_work = {
            let Some(scr) = self.screens.get_mut(screen_id) else {
                return;
            };
            if force {
                if scr.tree.force_layout_on_update {
                    scr.tree.force_layout_on_update = false;
                    scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                if scr.tree.last_layout_root_size != Some(root_size) {
                    scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
            }
            if !scr.tree.needs_layout_or_binding_pass() {
                if scr.tree.has_dirty_positions() {
                    scr.tree.flush_dirty_global_positions();
                }
                scr.tree.dirty_flags &=
                    !(VisualTree::DIRTY_TRANSFORM | VisualTree::DIRTY_VISIBILITY);
                scr.tree.force_update = false;
                return;
            }
            true
        };
        let _ = needs_work;

        let mut bindings_cache: Option<IndexMap<String, Value>> = None;
        let mut env_vars_cache: Option<IndexMap<String, Value>> = None;

        // Fixed-point convergence loop (max 8 passes to prevent cycle oscillation)
        for _ in 0..8 {
            let (dirty_flags, bindings_dirty) = match self.screens.get(screen_id) {
                Some(scr) => {
                    if !scr.tree.needs_layout_or_binding_pass() {
                        break;
                    }
                    (scr.tree.dirty_flags, scr.tree.bindings_dirty)
                }
                None => return,
            };

            if (dirty_flags & VisualTree::DIRTY_TREE) != 0 {
                let grids_needing_refresh: Vec<ControlId> = {
                    let scr = self.screens.get_mut(screen_id).unwrap();
                    scr.tree.dirty_flags &= !VisualTree::DIRTY_TREE;
                    let grids = scr.tree.grid_controls_cached();
                    grids
                        .into_iter()
                        .filter(|&id| {
                            scr.tree
                                .get(id)
                                .and_then(|c| c.grid.as_ref())
                                .is_some_and(|g| g.needs_refresh)
                        })
                        .collect()
                };
                if !grids_needing_refresh.is_empty() {
                    let env_vars = env_vars_cache.get_or_insert_with(|| self.build_env_vars(None));
                    let scr = self.screens.get_mut(screen_id).unwrap();
                    for id in grids_needing_refresh {
                        refresh_grid_items(&mut scr.tree, id, Some(&self.registry), env_vars);
                    }
                }
            }

            if (dirty_flags & VisualTree::DIRTY_FOCUS) != 0 {
                if let Some(scr) = self.screens.get_mut(screen_id) {
                    scr.tree.dirty_flags &= !VisualTree::DIRTY_FOCUS;
                }
            }

            if bindings_dirty {
                let has_bindings = self
                    .screens
                    .get_mut(screen_id)
                    .is_some_and(|s| s.tree.has_any_bindings());
                if !has_bindings {
                    if let Some(scr) = self.screens.get_mut(screen_id) {
                        scr.tree.bindings_dirty = false;
                    }
                } else {
                    let bindings =
                        bindings_cache.get_or_insert_with(|| self.merged_bindings_for(screen_id));
                    let scr = self.screens.get_mut(screen_id).unwrap();
                    let structural = run_bind_data(&mut scr.tree, bindings);
                    if structural {
                        continue;
                    }
                    scr.tree.bindings_dirty = false;
                }
            }

            let run_layout = {
                let scr = self.screens.get(screen_id).unwrap();
                (scr.tree.dirty_flags & VisualTree::DIRTY_LAYOUT) != 0
                    || scr.tree.layout_vars_dirty
            };
            if run_layout {
                let scr = self.screens.get_mut(screen_id).unwrap();
                process_layout(
                    &mut scr.tree,
                    root_size,
                    self.font_engine.as_ref(),
                    use_hyphens,
                );
                scr.tree.dirty_flags &= !VisualTree::DIRTY_LAYOUT;
                scr.tree.layout_vars_dirty = false;
                scr.tree.dirty_flags |= VisualTree::DIRTY_POST_LAYOUT;
            }

            let run_post = self
                .screens
                .get(screen_id)
                .is_some_and(|s| (s.tree.dirty_flags & VisualTree::DIRTY_POST_LAYOUT) != 0);
            if run_post {
                let scr = self.screens.get_mut(screen_id).unwrap();
                scr.tree.dirty_flags &= !VisualTree::DIRTY_POST_LAYOUT;
                // Sync ScrollViews & Sliders post-layout (`ScreenEvent(12)`!) via O(K) cached indices
                let scroll_views = scr.tree.scroll_view_controls_cached();
                for id in scroll_views {
                    sync_scroll_view_layout(&mut scr.tree, id);
                }
                let sliders = scr.tree.slider_controls_cached();
                for id in sliders {
                    sync_slider_visuals(&mut scr.tree, id);
                }
            }

            if let Some(scr) = self.screens.get_mut(screen_id) {
                scr.tree.dirty_flags &= !VisualTree::DIRTY_FACTORY_RESET;
            }
        }

        if let Some(scr) = self.screens.get_mut(screen_id) {
            if scr.tree.has_dirty_positions() {
                scr.tree.flush_dirty_global_positions();
            }
            scr.tree.dirty_flags &= !(VisualTree::DIRTY_TREE
                | VisualTree::DIRTY_FOCUS
                | VisualTree::DIRTY_LAYOUT
                | VisualTree::DIRTY_POST_LAYOUT
                | VisualTree::DIRTY_FACTORY_RESET
                | VisualTree::DIRTY_TRANSFORM
                | VisualTree::DIRTY_VISIBILITY);
            scr.tree.layout_vars_dirty = false;
            scr.tree.bindings_dirty = false;
            scr.tree.force_update = false;
        }
    }

    /// Create and instantiate a screen from `screen_def` (e.g. `"PyreactBase.navigatorScreen00"`).
    pub fn create_screen(
        &mut self,
        screen_id: &str,
        screen_def: &str,
        is_hud: bool,
        push: bool,
        extra_env: Option<&IndexMap<String, Value>>,
    ) -> Result<[f32; 2], CoreError> {
        let env = self.build_env_vars(extra_env);
        let resolved = self.registry.instantiate_screen(screen_def, &env)?;
        let tree = VisualTree::from_resolved(
            screen_id.to_string(),
            screen_def.to_string(),
            is_hud,
            &resolved,
            &self.lang,
            Some(&self.registry),
            &env,
            "smooth",
            self.sim_time_s,
        );
        self.remove_screen(screen_id);
        self.screens.insert(
            screen_id.to_string(),
            ScreenInstance {
                tree,
                anim_ctrl: UIAnimationController::default(),
                input_state: ScreenInputState::default(),
                bindings: IndexMap::new(),
                is_push: push,
            },
        );
        if push {
            self.push_stack.push(screen_id.to_string());
        } else if is_hud {
            self.hud_order.push(screen_id.to_string());
        } else {
            self.overlay_order.push(screen_id.to_string());
        }
        self.update_visual_tree(screen_id, true);
        let root_size = self
            .screens
            .get(screen_id)
            .and_then(|s| s.tree.get(s.tree.root))
            .map(|r| r.size)
            .unwrap_or_else(|| self.logical_size());
        Ok(root_size)
    }

    pub fn pop_screen(&mut self, screen_id: Option<&str>) -> Option<String> {
        let target = if let Some(sid) = screen_id {
            if self.push_stack.iter().any(|s| s == sid) {
                Some(sid.to_string())
            } else {
                None
            }
        } else {
            self.push_stack.last().cloned()
        };
        if let Some(ref sid) = target {
            self.remove_screen(sid);
        }
        target
    }

    pub fn remove_screen(&mut self, screen_id: &str) -> bool {
        let existed = self.screens.shift_remove(screen_id).is_some();
        self.push_stack.retain(|s| s != screen_id);
        self.hud_order.retain(|s| s != screen_id);
        self.overlay_order.retain(|s| s != screen_id);
        existed
    }

    /// Advance all active screens by `dt` seconds: fixed `1/60s` animations, variable-dt ScrollView
    /// physics, per-tick continuous bindings (`always`/`always_when_visible`), and dirty convergence.
    pub fn tick(&mut self, dt: f32) -> Vec<EngineEvent> {
        self.frame_index += 1;
        if dt > 0.0 && dt.is_finite() {
            self.sim_time_s += dt as f64;
        }
        let mut events = std::mem::take(&mut self.pending_events);
        let screen_ids: Vec<String> = self.screens.keys().cloned().collect();

        for sid in &screen_ids {
            let needs_per_tick = {
                let Some(scr) = self.screens.get_mut(sid) else {
                    continue;
                };
                if !scr.tree.visible {
                    continue;
                }
                scr.anim_ctrl.tick(&mut scr.tree, sid, dt, &mut events);
                tick_scroll_views(&mut scr.tree, dt);
                scr.tree.has_any_per_tick_bindings()
            };
            if needs_per_tick {
                let bindings = self.merged_bindings_for(sid);
                if let Some(scr) = self.screens.get_mut(sid) {
                    run_update_bindings(&mut scr.tree, &bindings);
                }
            }
            self.update_visual_tree(sid, false);
        }
        events
    }

    /// Build a fresh `DisplayList` across all currently visible screens.
    pub fn build_current_display_list(
        &mut self,
        draw_placeholders: bool,
    ) -> (DisplayList, Vec<ControlBbox>, usize, usize) {
        let order = self.render_screen_order();
        for sid in &order {
            self.update_visual_tree(sid, false);
        }

        // Collect raw mutable pointers safely (unique keys guaranteed by `order`)
        let mut screen_ptrs: Vec<*mut VisualTree> = Vec::with_capacity(order.len());
        for sid in &order {
            if let Some(scr) = self.screens.get_mut(sid) {
                screen_ptrs.push(&mut scr.tree as *mut VisualTree);
            }
        }
        let mut screen_refs: Vec<&mut VisualTree> = screen_ptrs
            .into_iter()
            .map(|p| unsafe { &mut *p })
            .collect();

        let cold_opt = if self.cold_audit.enabled {
            Some(&mut self.cold_audit)
        } else {
            None
        };
        let (dl, bboxes, stats) = build_display_list(
            &mut screen_refs,
            &self.packs,
            &mut self.texture_cache,
            &mut self.textures,
            self.font_engine.as_ref(),
            &self.gui_data,
            draw_placeholders,
            cold_opt,
        );
        (dl, bboxes, stats.sprite_cmds, stats.glyph_cmds)
    }

    fn invalidate_render_caches(&mut self) {
        self.last_display_list = None;
        self.last_dl_fingerprint = None;
        self.last_render_state = None;
        self.last_dl_has_overlay = false;
        self.last_sent_rgba.clear();
        self.last_sent_fb_gen = 0;
        self.backdrop_batches.clear();
        self.backdrop_cache_key = None;
    }

    /// Enable or disable cold-texture 1-frame blank simulation (`0x6f489d0`).
    pub fn set_cold_texture_audit(&mut self, enabled: bool) {
        if self.cold_audit.enabled != enabled {
            self.cold_audit.enabled = enabled;
            self.invalidate_render_caches();
        }
    }

    /// Reset all warm textures and pending cold misses for cold-texture auditing.
    pub fn reset_warm_textures(&mut self) {
        self.cold_audit.reset();
        self.invalidate_render_caches();
    }

    /// Take and clear deduplicated cold texture misses observed so far (insertion order).
    pub fn take_cold_misses(&mut self) -> Vec<String> {
        self.cold_audit.take_cold_misses()
    }

    /// Return sorted list of texture paths currently warmed in the cold-texture audit set.
    pub fn get_warm_textures(&self) -> Vec<String> {
        self.cold_audit.warm_textures_sorted()
    }

    /// Pure hit-test query in logical GUI units matching [`handle_pointer_down`].
    pub fn hit_test(
        &mut self,
        logical_pos: [f32; 2],
        screen_id: Option<&str>,
    ) -> Result<Option<HitTestResult>, CoreError> {
        let target_sid = match screen_id {
            Some(sid) => {
                if !self.screens.contains_key(sid) {
                    return Err(CoreError::ScreenNotFound(sid.to_string()));
                }
                sid.to_string()
            }
            None => match self.top_input_screen_id() {
                Some(sid) => sid,
                None => return Ok(None),
            },
        };
        self.update_visual_tree(&target_sid, false);
        let mode = self.input_mode();
        let res = self
            .screens
            .get_mut(&target_sid)
            .and_then(|scr| hit_test_control(&mut scr.tree, mode, logical_pos));
        Ok(res)
    }

    /// Return exact visible rendered bounding rects in logical GUI units (post-layout,
    /// post-visibility, post-clipping, `alpha > 0.0005`, skipping transparent images).
    pub fn get_rendered_rects(
        &mut self,
        screen_id: Option<&str>,
    ) -> Result<Vec<RenderedRectEntry>, CoreError> {
        let order = match screen_id {
            Some(sid) => {
                if !self.screens.contains_key(sid) {
                    return Err(CoreError::ScreenNotFound(sid.to_string()));
                }
                vec![sid.to_string()]
            }
            None => self.render_screen_order(),
        };
        for sid in &order {
            self.update_visual_tree(sid, false);
        }
        let mut screen_ptrs: Vec<*mut VisualTree> = Vec::with_capacity(order.len());
        for sid in &order {
            if let Some(scr) = self.screens.get_mut(sid) {
                screen_ptrs.push(&mut scr.tree as *mut VisualTree);
            }
        }
        let mut screen_refs: Vec<&mut VisualTree> = screen_ptrs
            .into_iter()
            .map(|p| unsafe { &mut *p })
            .collect();
        Ok(collect_rendered_rects(
            &mut screen_refs,
            &self.packs,
            &mut self.texture_cache,
            &mut self.textures,
        ))
    }

    /// Parallel-decode and cache all `.png` files under requested texture subdirectories
    /// across `self.packs` (in priority order, higher-priority packs winning on duplicate keys)
    /// using `rayon`.
    ///
    /// Registers every decoded image into BOTH `self.textures` (under normalized logical key,
    /// `<logical_key>.png`, and exact disk path) and `self.texture_cache` (with parsed sibling
    /// 9-slice `.json` sidecar) so later `resolve_and_load` / `get_or_load` calls hit RAM in 0 ms.
    ///
    /// When `dirs` is empty, scans [`DEFAULT_PREWARM_DIRS`]. Returns the count of newly decoded
    /// textures.
    pub fn prewarm_textures(&mut self, dirs: &[&str]) -> usize {
        let effective_dirs: &[&str] = if dirs.is_empty() {
            DEFAULT_PREWARM_DIRS
        } else {
            dirs
        };

        let packs = self.packs.packs();
        if packs.is_empty() {
            return 0;
        }

        // Collect winning `(logical_key, disk_path, file_size, pack_index, sidecar_path)` across the pack stack.
        let mut seen_keys: HashSet<String> = HashSet::new();
        let mut candidates: Vec<(String, PathBuf, u64, usize, Option<PathBuf>)> = Vec::new();
        let mut json_sidecars_by_key: HashSet<String> = HashSet::new();

        for &raw_dir in effective_dirs {
            let norm = raw_dir.replace('\\', "/");
            let norm = norm.trim_matches('/');
            if norm.is_empty() {
                continue;
            }
            let mut matched_any_dir = false;
            for (pack_idx, pack_root) in packs.iter().enumerate() {
                let mut sub_dir = pack_root.clone();
                for seg in norm.split('/') {
                    if !seg.is_empty() && seg != "." {
                        sub_dir.push(seg);
                    }
                }
                if sub_dir.is_dir() {
                    matched_any_dir = true;
                    let mut found_pngs: Vec<(String, PathBuf, u64)> = Vec::new();
                    let mut found_jsons: HashSet<String> = HashSet::new();
                    collect_pack_pngs_and_jsons(pack_root, &sub_dir, &mut found_pngs, &mut found_jsons);
                    found_pngs.sort_by(|a, b| a.0.cmp(&b.0));
                    for jkey in &found_jsons {
                        json_sidecars_by_key.insert(jkey.clone());
                    }
                    for (logical_key, disk_path, file_len) in found_pngs {
                        if seen_keys.insert(logical_key.clone()) {
                            let same_pack_json = if found_jsons.contains(&logical_key) {
                                Some(disk_path.with_extension("json"))
                            } else {
                                None
                            };
                            candidates.push((logical_key, disk_path, file_len, pack_idx, same_pack_json));
                        }
                    }
                }
            }
            if !matched_any_dir {
                if let Some(res) = self.packs.resolve_texture(norm) {
                    if seen_keys.insert(res.logical_path.clone()) {
                        let file_len = fs::metadata(&res.image_path).map(|m| m.len()).unwrap_or(0);
                        candidates.push((
                            res.logical_path,
                            res.image_path,
                            file_len,
                            res.pack_index,
                            res.sidecar_path,
                        ));
                    }
                }
            }
        }

        // Filter out keys already present in TextureCache or TextureStore.
        let mut to_decode: Vec<(usize, u64, String, PathBuf, String, usize, Option<PathBuf>)> =
            Vec::new();
        for (logical_key, disk_path, file_len, pack_idx, same_pack_json) in candidates {
            if self.texture_cache.contains(&logical_key) {
                continue;
            }
            let disk_str = disk_path.to_string_lossy().into_owned();
            if let Some(existing_id) = self
                .textures
                .id_by_key(&logical_key)
                .or_else(|| self.textures.id_by_key(&disk_str))
            {
                self.textures.alias_key(logical_key.clone(), existing_id);
                self.textures.alias_key(disk_str, existing_id);
                if !logical_key.ends_with(".png") {
                    self.textures
                        .alias_key(format!("{}.png", logical_key), existing_id);
                }
                let dims = self
                    .textures
                    .get(existing_id)
                    .map(|img| [img.width, img.height])
                    .unwrap_or([0, 0]);
                let sidecar = resolve_sidecar_fast(
                    packs,
                    pack_idx,
                    &logical_key,
                    same_pack_json.as_deref(),
                    &json_sidecars_by_key,
                );
                self.texture_cache.insert_prewarmed(
                    logical_key,
                    CachedTextureEntry {
                        texture_id: existing_id,
                        sidecar,
                        dims,
                    },
                );
                continue;
            }
            let orig_idx = to_decode.len();
            to_decode.push((
                orig_idx,
                file_len,
                logical_key,
                disk_path,
                disk_str,
                pack_idx,
                same_pack_json,
            ));
        }

        if to_decode.is_empty() {
            return 0;
        }

        // Longest-Processing-Time-First scheduling: decode largest PNGs first so all CPU cores
        // stay saturated and no huge 4K PNG sits alone on 1 core at the tail!
        to_decode.sort_by(|a, b| b.1.cmp(&a.1));

        let mut decoded: Vec<(usize, String, String, TextureImage, Option<TextureSidecar>)> =
            to_decode
                .into_par_iter()
                .filter_map(
                    |(orig_idx, _, logical_key, disk_path, disk_str, pack_idx, same_pack_json)| {
                        let bytes = fs::read(&disk_path).ok()?;
                        let is_png = disk_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
                        let img = if is_png {
                            TextureImage::from_png_bytes(&bytes, disk_str.clone()).ok()?
                        } else {
                            TextureImage::from_bytes(&bytes, disk_str.clone()).ok()?
                        };
                        let sidecar = resolve_sidecar_fast(
                            packs,
                            pack_idx,
                            &logical_key,
                            same_pack_json.as_deref(),
                            &json_sidecars_by_key,
                        );
                        Some((orig_idx, logical_key, disk_str, img, sidecar))
                    },
                )
                .collect();

        // Restore deterministic insertion order so TextureId assignments are 100% reproducible.
        decoded.sort_by_key(|(orig_idx, _, _, _, _)| *orig_idx);

        let count = decoded.len();
        for (_, logical_key, disk_str, img, sidecar) in decoded {
            let dims = [img.width, img.height];
            let id = self.textures.insert_with_key(logical_key.clone(), img);
            self.textures.alias_key(disk_str, id);
            if !logical_key.ends_with(".png") {
                self.textures.alias_key(format!("{}.png", logical_key), id);
            }
            self.texture_cache.insert_prewarmed(
                logical_key,
                CachedTextureEntry {
                    texture_id: id,
                    sidecar,
                    dims,
                },
            );
        }

        count
    }

    /// Resize the viewport in-place without destroying `TextureStore`, `TextureCache`,
    /// `FontEngine`, `GlyphAtlas`, or `StaticAtlas`.
    ///
    /// Updates `GuiData`, invalidates display list & software framebuffer caches, marks all
    /// live screens dirty, and runs layout convergence immediately.
    pub fn resize(&mut self, phys_w: u32, phys_h: u32, gui_scale: Option<f32>) -> bool {
        if phys_w == 0 || phys_h == 0 {
            return false;
        }
        self.gui_data = compute_gui_data(phys_w, phys_h, gui_scale, self.platform);
        self.last_display_list = None;
        self.last_framebuffer = None;
        self.last_dl_fingerprint = None;
        self.last_render_state = None;
        self.last_dl_has_overlay = false;
        self.last_sent_rgba.clear();
        self.last_sent_fb_gen = 0;
        self.backdrop_framebuffer = None;
        self.backdrop_batches.clear();
        self.backdrop_cache_key = None;
        self.sync_default_global_bindings();
        self.apply_safe_area_to_screens();
        let sids: Vec<String> = self.screens.keys().cloned().collect();
        for sid in sids {
            if let Some(scr) = self.screens.get_mut(&sid) {
                scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                scr.tree.bindings_dirty = true;
            }
            self.update_visual_tree(&sid, true);
        }
        true
    }

    /// Export the current visible screen stack directly into the binary `MUDL` v2 quad list
    /// stored in `self.last_mudl_buf` (zero CPU framebuffer rasterization, zero steady-state alloc).
    pub fn export_display_list(&mut self, draw_placeholders: bool, no_text: bool) -> &[u8] {
        let order = self.render_screen_order();
        for sid in &order {
            self.update_visual_tree(sid, false);
        }

        let mut screen_ptrs: Vec<*mut VisualTree> = Vec::with_capacity(order.len());
        for sid in &order {
            if let Some(scr) = self.screens.get_mut(sid) {
                screen_ptrs.push(&mut scr.tree as *mut VisualTree);
            }
        }
        let mut screen_refs: Vec<&mut VisualTree> = screen_ptrs
            .into_iter()
            .map(|p| unsafe { &mut *p })
            .collect();

        let cold_opt = if self.cold_audit.enabled {
            Some(&mut self.cold_audit)
        } else {
            None
        };
        export_screens_to_mudl(
            &mut screen_refs,
            &self.packs,
            &mut self.texture_cache,
            &mut self.textures,
            self.font_engine.as_ref(),
            &self.gui_data,
            &mut self.glyph_atlas,
            &mut self.static_atlas,
            draw_placeholders,
            no_text,
            cold_opt,
            &mut self.mudl_quads,
            &mut self.last_mudl_buf,
        );
        &self.last_mudl_buf
    }

    /// Fetch raw RGBA8 texture pixels `(width, height, generation, &[u8])` from the persistent
    /// texture registry:
    /// - `tex_id == 0`: static `1x1` opaque white (`gen = 1`)
    /// - `tex_id == 1`: dynamic RGBA8 glyph atlas (`gen = glyph_atlas.generation()`)
    /// - `tex_id == 2`: dynamic RGBA8 static small-texture/movable-type atlas (`gen = static_atlas.generation()`)
    /// - `tex_id >= 3`: large/repeating static texture at `TextureId(tex_id - 3)` (`gen = 1`)
    pub fn get_texture_rgba(&self, tex_id: u32) -> Option<(u32, u32, u32, &[u8])> {
        if tex_id == TEX_ID_WHITE as u32 {
            return Some((1, 1, 1, &WHITE_1X1_RGBA));
        }
        if tex_id == TEX_ID_GLYPH_ATLAS as u32 {
            return Some((
                self.glyph_atlas.width(),
                self.glyph_atlas.height(),
                self.glyph_atlas.generation(),
                self.glyph_atlas.pixels(),
            ));
        }
        if tex_id == TEX_ID_STATIC_ATLAS as u32 {
            return Some((
                self.static_atlas.width(),
                self.static_atlas.height(),
                self.static_atlas.generation(),
                self.static_atlas.pixels(),
            ));
        }
        let idx = tex_id.checked_sub(TEX_ID_STATIC_BASE as u32)?;
        let tex = self.textures.get(TextureId(idx))?;
        Some((tex.width, tex.height, 1, &tex.pixels))
    }

    /// Render the current visible screen stack into a PNG file on disk.
    pub fn render_png(
        &mut self,
        out_path: &str,
        draw_placeholders: bool,
        bg_rgba: [u8; 4],
    ) -> Result<Value, CoreError> {
        let (dl, bboxes, sprite_cmds, glyph_cmds) =
            self.build_current_display_list(draw_placeholders);
        let excluded = dl.collect_excluded_masks(&self.gui_data);
        let mut fb = Framebuffer::with_clear_color(
            self.gui_data.phys_w,
            self.gui_data.phys_h,
            bg_rgba,
        );
        rasterize_into(&dl, &self.textures, &self.gui_data, &mut fb);

        let p = Path::new(out_path);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        fb.save_png(p)?;

        let width = fb.width;
        let height = fb.height;
        let fp = compute_display_list_fingerprint(&dl, &self.gui_data, bg_rgba, draw_placeholders);
        let has_overlay = display_list_has_overlay(&dl, OVERLAY_LAYER_THRESHOLD);
        self.last_display_list = Some(dl);
        self.last_bboxes = bboxes;
        self.last_framebuffer = Some(fb);
        self.fb_generation = self.fb_generation.wrapping_add(1);
        self.last_excluded_masks = excluded.clone();
        self.last_dl_fingerprint = Some(fp);
        self.last_render_state = Some((
            width,
            height,
            norm_f32_bits(self.gui_data.gui_scale),
            bg_rgba,
            draw_placeholders,
        ));
        self.last_dl_has_overlay = has_overlay;

        Ok(json!({
            "width": width,
            "height": height,
            "sprite_cmds": sprite_cmds,
            "glyph_cmds": glyph_cmds,
            "excluded_masks": excluded,
        }))
    }

    fn save_backdrop_snapshot(&mut self, key: (RenderStateKey, u64), batches: &[RenderBatch]) {
        let Some(src_fb) = self.last_framebuffer.as_ref() else {
            return;
        };
        let w = src_fb.width;
        let h = src_fb.height;
        let len = src_fb.pixels.len();
        let reuse = self
            .backdrop_framebuffer
            .as_ref()
            .is_some_and(|bf| bf.width == w && bf.height == h && bf.pixels.len() == len);
        if reuse {
            self.backdrop_framebuffer
                .as_mut()
                .unwrap()
                .pixels
                .copy_from_slice(&src_fb.pixels);
        } else {
            self.backdrop_framebuffer = Some(Framebuffer {
                width: w,
                height: h,
                pixels: src_fb.pixels.clone(),
            });
        }
        self.backdrop_batches = batches.to_vec();
        self.backdrop_cache_key = Some(key);
    }

    /// Fast in-memory RGBA render with command-level dirty-rect scissor rasterization
    /// AND layer-split (`layer < 500` vs `layer >= 500`) backdrop snapshot caching.
    pub fn render_rgba_fast(
        &mut self,
        draw_placeholders: bool,
        bg_rgba: [u8; 4],
        force_full: bool,
    ) -> FastFrameMeta {
        let (dl, bboxes, _, _) = self.build_current_display_list(draw_placeholders);
        let cold_miss_this_frame =
            self.cold_audit.enabled && self.cold_audit.last_frame_had_cold_miss;
        if cold_miss_this_frame {
            self.backdrop_cache_key = None;
        }
        let w = self.gui_data.phys_w;
        let h = self.gui_data.phys_h;
        let excluded = dl.collect_excluded_masks(&self.gui_data);
        let cur_state: RenderStateKey = (
            w,
            h,
            norm_f32_bits(self.gui_data.gui_scale),
            bg_rgba,
            draw_placeholders,
        );

        let expected_bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        let reuse_fb = w > 0
            && h > 0
            && self
                .last_framebuffer
                .as_ref()
                .is_some_and(|fb| fb.width == w && fb.height == h && fb.pixels.len() == expected_bytes);
        let can_incremental = !force_full
            && reuse_fb
            && self.last_render_state == Some(cur_state)
            && self.last_display_list.is_some();

        let mut dirty_rect_candidate: Option<[u32; 4]> = None;
        if can_incremental {
            let dirty_opt = compute_display_list_dirty_rect(
                self.last_display_list.as_ref().unwrap(),
                &dl,
                &self.textures,
                &self.gui_data,
            );
            match dirty_opt {
                None => {
                    let batches_same = self
                        .last_display_list
                        .as_ref()
                        .is_some_and(|old| old.batches == dl.batches);
                    if !batches_same || self.last_dl_fingerprint.is_none() {
                        self.last_dl_fingerprint = Some(compute_display_list_fingerprint(
                            &dl,
                            &self.gui_data,
                            bg_rgba,
                            draw_placeholders,
                        ));
                        self.last_dl_has_overlay =
                            display_list_has_overlay(&dl, OVERLAY_LAYER_THRESHOLD);
                    }
                    self.last_display_list = Some(dl);
                    self.last_bboxes = bboxes;
                    self.last_excluded_masks = excluded;
                    return FastFrameMeta {
                        dirty: 0,
                        width: w,
                        height: h,
                        rx: 0,
                        ry: 0,
                        rw: 0,
                        rh: 0,
                        ptr: std::ptr::null(),
                        len: 0,
                    };
                }
                Some(rect @ [rx, ry, rw, rh]) => {
                    let rect_area = (rw as u64).saturating_mul(rh as u64);
                    let full_area = (w as u64).saturating_mul(h as u64);
                    // Small local change (<= 35% screen area): dirty-rect scissor wins over
                    // full-frame memcpy + overlay pass.
                    if rect_area.saturating_mul(100) <= full_area.saturating_mul(35) {
                        return self.finish_dirty_rect_render(
                            dl,
                            bboxes,
                            excluded,
                            cur_state,
                            bg_rgba,
                            draw_placeholders,
                            [rx, ry, rw, rh],
                        );
                    }
                    dirty_rect_candidate = Some(rect);
                }
            }
        }

        if force_full {
            self.backdrop_cache_key = None;
        }

        // Layer-split backdrop snapshot cache (`layer < 500` vs `layer >= 500`):
        // Ideal for full-screen scrim fade / Drawer slide / Modal / Toast animations where
        // the underlying base UI is 100% static across animation ticks.
        let overlay_split = if w > 0 && h > 0 {
            find_overlay_batch_split(&dl.batches, OVERLAY_LAYER_THRESHOLD)
        } else {
            None
        };

        if let Some(split_idx) = overlay_split {
            let backdrop_slice = &dl.batches[..split_idx];
            let overlay_slice = &dl.batches[split_idx..];
            let backdrop_fp = compute_batches_fingerprint(
                backdrop_slice,
                &self.gui_data,
                bg_rgba,
                draw_placeholders,
            );
            let target_key = (cur_state, backdrop_fp);
            let has_valid_backdrop_buf = self.backdrop_framebuffer.as_ref().is_some_and(|bf| {
                bf.width == w && bf.height == h && bf.pixels.len() == expected_bytes
            });
            let exact_cache_hit =
                !force_full && has_valid_backdrop_buf && self.backdrop_cache_key == Some(target_key);

            if exact_cache_hit {
                self.backdrop_cache_hits += 1;
                if reuse_fb {
                    let dst = &mut self.last_framebuffer.as_mut().unwrap().pixels;
                    let src = &self.backdrop_framebuffer.as_ref().unwrap().pixels;
                    dst.copy_from_slice(src);
                } else {
                    let src = self.backdrop_framebuffer.as_ref().unwrap();
                    self.last_framebuffer = Some(Framebuffer {
                        width: w,
                        height: h,
                        pixels: src.pixels.clone(),
                    });
                }
                let fb = self.last_framebuffer.as_mut().unwrap();
                rasterize_batches_into(overlay_slice, &self.textures, &self.gui_data, fb);
            } else if !force_full
                && reuse_fb
                && !self.last_dl_has_overlay
                && self.last_render_state == Some(cur_state)
                && self.last_dl_fingerprint == Some(backdrop_fp)
            {
                // Previous frame had NO overlay and its exact rendered pixels ARE the backdrop!
                // Promote `last_framebuffer` into `backdrop_framebuffer` and render overlay only.
                self.backdrop_cache_hits += 1;
                self.save_backdrop_snapshot(target_key, backdrop_slice);
                let fb = self.last_framebuffer.as_mut().unwrap();
                rasterize_batches_into(overlay_slice, &self.textures, &self.gui_data, fb);
            } else {
                // Check whether we can incrementally patch an existing backdrop buffer
                // (e.g., only a small header button lost hover when opening/closing a drawer!)
                let full_area = (w as u64).saturating_mul(h as u64);
                let mut patched_incrementally = false;

                // Case 1: existing `backdrop_framebuffer` has the same render state & only a small
                // sub-rect of `layer < 500` changed (e.g. hover cleared on Social button on Close!).
                if !force_full
                    && has_valid_backdrop_buf
                    && self
                        .backdrop_cache_key
                        .is_some_and(|(st, _)| st == cur_state)
                    && !self.backdrop_batches.is_empty()
                {
                    match compute_batches_dirty_rect(
                        &self.backdrop_batches,
                        backdrop_slice,
                        &self.textures,
                        &self.gui_data,
                    ) {
                        None => {
                            self.backdrop_batches = backdrop_slice.to_vec();
                            self.backdrop_cache_key = Some(target_key);
                            if reuse_fb {
                                let dst = &mut self.last_framebuffer.as_mut().unwrap().pixels;
                                let src = &self.backdrop_framebuffer.as_ref().unwrap().pixels;
                                dst.copy_from_slice(src);
                            } else {
                                let src = self.backdrop_framebuffer.as_ref().unwrap();
                                self.last_framebuffer = Some(Framebuffer {
                                    width: w,
                                    height: h,
                                    pixels: src.pixels.clone(),
                                });
                            }
                            let fb = self.last_framebuffer.as_mut().unwrap();
                            rasterize_batches_into(overlay_slice, &self.textures, &self.gui_data, fb);
                            patched_incrementally = true;
                        }
                        Some(bg_dirty @ [rx, ry, rw, rh]) => {
                            let area = (rw as u64).saturating_mul(rh as u64);
                            if area.saturating_mul(100) <= full_area.saturating_mul(35) {
                                let bf = self.backdrop_framebuffer.as_mut().unwrap();
                                bf.clear_region(rx, ry, rw, rh, bg_rgba);
                                rasterize_batches_into_region(
                                    backdrop_slice,
                                    &self.textures,
                                    &self.gui_data,
                                    bf,
                                    bg_dirty,
                                );
                                self.backdrop_batches = backdrop_slice.to_vec();
                                self.backdrop_cache_key = Some(target_key);
                                if reuse_fb {
                                    let dst = &mut self.last_framebuffer.as_mut().unwrap().pixels;
                                    let src = &self.backdrop_framebuffer.as_ref().unwrap().pixels;
                                    dst.copy_from_slice(src);
                                } else {
                                    let src = self.backdrop_framebuffer.as_ref().unwrap();
                                    self.last_framebuffer = Some(Framebuffer {
                                        width: w,
                                        height: h,
                                        pixels: src.pixels.clone(),
                                    });
                                }
                                let fb = self.last_framebuffer.as_mut().unwrap();
                                rasterize_batches_into(
                                    overlay_slice,
                                    &self.textures,
                                    &self.gui_data,
                                    fb,
                                );
                                patched_incrementally = true;
                            }
                        }
                    }
                }

                // Case 2: previous frame had NO overlay (`last_framebuffer` holds old backdrop)
                // and only a small sub-rect changed on Frame 1 of overlay open!
                if !patched_incrementally
                    && !force_full
                    && reuse_fb
                    && !self.last_dl_has_overlay
                    && self.last_render_state == Some(cur_state)
                    && self.last_display_list.is_some()
                {
                    let bg_dirty_opt = compute_batches_dirty_rect(
                        &self.last_display_list.as_ref().unwrap().batches,
                        backdrop_slice,
                        &self.textures,
                        &self.gui_data,
                    );
                    match bg_dirty_opt {
                        None => {
                            self.save_backdrop_snapshot(target_key, backdrop_slice);
                            let fb = self.last_framebuffer.as_mut().unwrap();
                            rasterize_batches_into(
                                overlay_slice,
                                &self.textures,
                                &self.gui_data,
                                fb,
                            );
                            patched_incrementally = true;
                        }
                        Some(bg_dirty @ [rx, ry, rw, rh]) => {
                            let area = (rw as u64).saturating_mul(rh as u64);
                            if area.saturating_mul(100) <= full_area.saturating_mul(35) {
                                let fb = self.last_framebuffer.as_mut().unwrap();
                                fb.clear_region(rx, ry, rw, rh, bg_rgba);
                                rasterize_batches_into_region(
                                    backdrop_slice,
                                    &self.textures,
                                    &self.gui_data,
                                    fb,
                                    bg_dirty,
                                );
                                self.save_backdrop_snapshot(target_key, backdrop_slice);
                                let fb = self.last_framebuffer.as_mut().unwrap();
                                rasterize_batches_into(
                                    overlay_slice,
                                    &self.textures,
                                    &self.gui_data,
                                    fb,
                                );
                                patched_incrementally = true;
                            }
                        }
                    }
                }

                if !patched_incrementally {
                    // Cold rebuild: render static backdrop prefix -> snapshot -> render overlay suffix.
                    if reuse_fb {
                        let fb = self.last_framebuffer.as_mut().unwrap();
                        fb.clear(bg_rgba);
                        rasterize_batches_into(backdrop_slice, &self.textures, &self.gui_data, fb);
                    } else {
                        let mut fb = Framebuffer::with_clear_color(w, h, bg_rgba);
                        rasterize_batches_into(
                            backdrop_slice,
                            &self.textures,
                            &self.gui_data,
                            &mut fb,
                        );
                        self.last_framebuffer = Some(fb);
                    }
                    self.save_backdrop_snapshot(target_key, backdrop_slice);
                    let fb = self.last_framebuffer.as_mut().unwrap();
                    rasterize_batches_into(overlay_slice, &self.textures, &self.gui_data, fb);
                }
            }

            let fp =
                compute_display_list_fingerprint(&dl, &self.gui_data, bg_rgba, draw_placeholders);
            self.last_display_list = Some(dl);
            self.last_bboxes = bboxes;
            self.last_excluded_masks = excluded;
            self.last_dl_fingerprint = Some(fp);
            self.last_render_state = Some(cur_state);
            self.last_dl_has_overlay = true;
            self.fb_generation = self.fb_generation.wrapping_add(1);
            let pixels = &self.last_framebuffer.as_ref().unwrap().pixels;
            let ptr = if pixels.is_empty() {
                std::ptr::null()
            } else {
                pixels.as_ptr()
            };
            return FastFrameMeta {
                dirty: 2,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: w,
                rh: h,
                ptr,
                len: pixels.len(),
            };
        }

        // Overlay just closed (`has_overlay == false`): if the entire frame matches the cached
        // backdrop snapshot, memcpy directly with zero rasterization!
        let dl_has_overlay = display_list_has_overlay(&dl, OVERLAY_LAYER_THRESHOLD);
        let fp = compute_display_list_fingerprint(&dl, &self.gui_data, bg_rgba, draw_placeholders);
        if !force_full
            && !dl_has_overlay
            && w > 0
            && h > 0
            && self.backdrop_cache_key == Some((cur_state, fp))
            && self.backdrop_framebuffer.as_ref().is_some_and(|bf| {
                bf.width == w && bf.height == h && bf.pixels.len() == expected_bytes
            })
        {
            self.backdrop_cache_hits += 1;
            if reuse_fb {
                let dst = &mut self.last_framebuffer.as_mut().unwrap().pixels;
                let src = &self.backdrop_framebuffer.as_ref().unwrap().pixels;
                dst.copy_from_slice(src);
            } else {
                let src = self.backdrop_framebuffer.as_ref().unwrap();
                self.last_framebuffer = Some(Framebuffer {
                    width: w,
                    height: h,
                    pixels: src.pixels.clone(),
                });
            }
            self.last_display_list = Some(dl);
            self.last_bboxes = bboxes;
            self.last_excluded_masks = excluded;
            self.last_dl_fingerprint = Some(fp);
            self.last_render_state = Some(cur_state);
            self.last_dl_has_overlay = false;
            self.fb_generation = self.fb_generation.wrapping_add(1);
            let pixels = &self.last_framebuffer.as_ref().unwrap().pixels;
            let ptr = if pixels.is_empty() {
                std::ptr::null()
            } else {
                pixels.as_ptr()
            };
            return FastFrameMeta {
                dirty: 2,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: w,
                rh: h,
                ptr,
                len: pixels.len(),
            };
        }

        // Non-overlay medium dirty rect (35% < area < 70%): keep dirty-rect scissor path.
        if let Some([rx, ry, rw, rh]) = dirty_rect_candidate {
            let rect_area = (rw as u64).saturating_mul(rh as u64);
            let full_area = (w as u64).saturating_mul(h as u64);
            if rect_area.saturating_mul(100) < full_area.saturating_mul(70) {
                return self.finish_dirty_rect_render(
                    dl,
                    bboxes,
                    excluded,
                    cur_state,
                    bg_rgba,
                    draw_placeholders,
                    [rx, ry, rw, rh],
                );
            }
        }

        // Full parallel band rasterization (reuse existing framebuffer allocation when size matches).
        if reuse_fb {
            let fb = self.last_framebuffer.as_mut().unwrap();
            fb.clear(bg_rgba);
            rasterize_into(&dl, &self.textures, &self.gui_data, fb);
        } else {
            let mut fb = Framebuffer::with_clear_color(w, h, bg_rgba);
            rasterize_into(&dl, &self.textures, &self.gui_data, &mut fb);
            self.last_framebuffer = Some(fb);
        }

        self.last_display_list = Some(dl);
        self.last_bboxes = bboxes;
        self.last_excluded_masks = excluded;
        self.last_dl_fingerprint = Some(fp);
        self.last_render_state = Some(cur_state);
        self.last_dl_has_overlay = dl_has_overlay;
        self.fb_generation = self.fb_generation.wrapping_add(1);
        let pixels = &self.last_framebuffer.as_ref().unwrap().pixels;
        let ptr = if pixels.is_empty() {
            std::ptr::null()
        } else {
            pixels.as_ptr()
        };
        FastFrameMeta {
            dirty: 2,
            width: w,
            height: h,
            rx: 0,
            ry: 0,
            rw: w,
            rh: h,
            ptr,
            len: pixels.len(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_dirty_rect_render(
        &mut self,
        dl: DisplayList,
        bboxes: Vec<ControlBbox>,
        excluded: Vec<ExcludedRect>,
        cur_state: RenderStateKey,
        bg_rgba: [u8; 4],
        draw_placeholders: bool,
        rect: [u32; 4],
    ) -> FastFrameMeta {
        let w = cur_state.0;
        let h = cur_state.1;
        let [rx, ry, rw, rh] = rect;
        let fb = self.last_framebuffer.as_mut().unwrap();
        fb.clear_region(rx, ry, rw, rh, bg_rgba);
        rasterize_into_region(&dl, &self.textures, &self.gui_data, fb, rect);

        let patch_row_bytes = (rw as usize) * 4;
        let total_bytes = patch_row_bytes * (rh as usize);
        self.last_patch_rgba.clear();
        self.last_patch_rgba.reserve(total_bytes);
        let src_row_bytes = (w as usize) * 4;
        let x_off = (rx as usize) * 4;
        for y in ry..(ry + rh) {
            let start = (y as usize) * src_row_bytes + x_off;
            self.last_patch_rgba
                .extend_from_slice(&fb.pixels[start..start + patch_row_bytes]);
        }

        let fp = compute_display_list_fingerprint(&dl, &self.gui_data, bg_rgba, draw_placeholders);
        let has_overlay = display_list_has_overlay(&dl, OVERLAY_LAYER_THRESHOLD);
        self.last_display_list = Some(dl);
        self.last_bboxes = bboxes;
        self.last_excluded_masks = excluded;
        self.last_dl_fingerprint = Some(fp);
        self.last_render_state = Some(cur_state);
        self.last_dl_has_overlay = has_overlay;
        self.fb_generation = self.fb_generation.wrapping_add(1);

        let ptr = if self.last_patch_rgba.is_empty() {
            std::ptr::null()
        } else {
            self.last_patch_rgba.as_ptr()
        };
        FastFrameMeta {
            dirty: 1,
            width: w,
            height: h,
            rx,
            ry,
            rw,
            rh,
            ptr,
            len: self.last_patch_rgba.len(),
        }
    }

    /// Fast in-memory RGBA render with 64x64 tile-diff delta encoding over `last_sent_rgba`.
    ///
    /// Runs the exact same fast rasterizer as [`UiEngine::render_rgba_fast`] (preserving both
    /// dirty-rect scissor rasterization and the `layer < 500` backdrop snapshot cache), then
    /// compares 64x64 tiles inside the dirty bounding rect against `last_sent_rgba`:
    /// - `mode == 0`: No pixel change (0 bytes).
    /// - `mode == 2`: Full RGBA frame (on first frame, resize, `force_full`, or >75% tile pixels changed).
    /// - `mode == 3`: Packed tile-diff buffer (`[u32_be count] + [u16_be tx, ty, tw, th, u8[tw*th*4]]*`).
    pub fn render_rgba_tiles(
        &mut self,
        draw_placeholders: bool,
        bg_rgba: [u8; 4],
        force_full: bool,
    ) -> TileFrameMeta {
        const TILE_SIZE: u32 = 64;

        let was_in_sync =
            !force_full && !self.last_sent_rgba.is_empty() && self.last_sent_fb_gen == self.fb_generation;
        if force_full {
            self.last_sent_rgba.clear();
            self.last_sent_fb_gen = 0;
        }

        let fast = self.render_rgba_fast(draw_placeholders, bg_rgba, force_full);
        let w = fast.width;
        let h = fast.height;
        if w == 0 || h == 0 {
            self.last_sent_rgba.clear();
            self.last_sent_fb_gen = self.fb_generation;
            return TileFrameMeta {
                mode: 0,
                dirty: 0,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: 0,
                rh: 0,
                tile_count: 0,
                ptr: std::ptr::null(),
                len: 0,
            };
        }

        if fast.dirty == 0 && was_in_sync {
            return TileFrameMeta {
                mode: 0,
                dirty: 0,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: 0,
                rh: 0,
                tile_count: 0,
                ptr: std::ptr::null(),
                len: 0,
            };
        }

        let Some(cur_len) = self.last_framebuffer.as_ref().map(|fb| fb.pixels.len()) else {
            return TileFrameMeta {
                mode: 0,
                dirty: 0,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: 0,
                rh: 0,
                tile_count: 0,
                ptr: std::ptr::null(),
                len: 0,
            };
        };

        if force_full
            || self.last_sent_rgba.len() != cur_len
            || w > u16::MAX as u32
            || h > u16::MAX as u32
        {
            let cur = &self.last_framebuffer.as_ref().unwrap().pixels;
            self.last_sent_rgba.resize(cur.len(), 0);
            self.last_sent_rgba.copy_from_slice(cur);
            self.last_sent_fb_gen = self.fb_generation;
            let ptr = if cur.is_empty() {
                std::ptr::null()
            } else {
                cur.as_ptr()
            };
            return TileFrameMeta {
                mode: 2,
                dirty: if fast.dirty == 0 { 2 } else { fast.dirty },
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: w,
                rh: h,
                tile_count: 0,
                ptr,
                len: cur.len(),
            };
        }

        let (scan_x, scan_y, scan_w, scan_h) = if was_in_sync && fast.dirty == 1 {
            (fast.rx, fast.ry, fast.rw, fast.rh)
        } else {
            (0, 0, w, h)
        };
        let x0 = scan_x.min(w) & !(TILE_SIZE - 1);
        let y0 = scan_y.min(h) & !(TILE_SIZE - 1);
        let x1 = scan_x.saturating_add(scan_w).min(w);
        let y1 = scan_y.saturating_add(scan_h).min(h);

        let stride = (w as usize) * 4;
        let total_pixels = (w as u64).saturating_mul(h as u64);
        let max_tile_pixels = total_pixels.saturating_mul(3); // compared against changed * 4 (> 75%)

        self.tile_pack_buf.clear();

        let mut changed_tile_pixels: u64 = 0;
        let mut fallback_full = false;
        let mut dirty_tiles: Vec<(u32, u32, u32, u32)> = Vec::new();

        {
            let cur = &self.last_framebuffer.as_ref().unwrap().pixels;
            let prev = &self.last_sent_rgba;

            // Pass 1 (read-only scan): detect dirty tiles and bail immediately on >75%
            // without copying a single byte into `tile_pack_buf` or `last_sent_rgba`.
            let mut ty = y0;
            'rows: while ty < y1 {
                let th = (h - ty).min(TILE_SIZE);
                let mut tx = x0;
                while tx < x1 {
                    let tw = (w - tx).min(TILE_SIZE);
                    let row_bytes = (tw as usize) * 4;
                    let x_byte_off = (tx as usize) * 4;

                    let mut differs = false;
                    for y in ty..(ty + th) {
                        let off = (y as usize) * stride + x_byte_off;
                        if cur[off..off + row_bytes] != prev[off..off + row_bytes] {
                            differs = true;
                            break;
                        }
                    }

                    if differs {
                        changed_tile_pixels += (tw as u64).saturating_mul(th as u64);
                        if changed_tile_pixels.saturating_mul(4) > max_tile_pixels {
                            fallback_full = true;
                            break 'rows;
                        }
                        dirty_tiles.push((tx, ty, tw, th));
                    }

                    tx += TILE_SIZE;
                }
                ty += TILE_SIZE;
            }
        }

        let changed_tiles = dirty_tiles.len() as u32;
        if !fallback_full && changed_tiles > 0 {
            let cur = &self.last_framebuffer.as_ref().unwrap().pixels;
            let prev = &mut self.last_sent_rgba;
            let pack = &mut self.tile_pack_buf;
            pack.reserve(4 + (changed_tiles as usize) * 8 + (changed_tile_pixels as usize) * 4);
            pack.extend_from_slice(&changed_tiles.to_be_bytes());
            for (tx, ty, tw, th) in dirty_tiles {
                let row_bytes = (tw as usize) * 4;
                let x_byte_off = (tx as usize) * 4;
                pack.extend_from_slice(&(tx as u16).to_be_bytes());
                pack.extend_from_slice(&(ty as u16).to_be_bytes());
                pack.extend_from_slice(&(tw as u16).to_be_bytes());
                pack.extend_from_slice(&(th as u16).to_be_bytes());
                for y in ty..(ty + th) {
                    let off = (y as usize) * stride + x_byte_off;
                    let end = off + row_bytes;
                    let src_row = &cur[off..end];
                    pack.extend_from_slice(src_row);
                    prev[off..end].copy_from_slice(src_row);
                }
            }
        }

        if fallback_full {
            let cur = &self.last_framebuffer.as_ref().unwrap().pixels;
            self.last_sent_rgba.copy_from_slice(cur);
            self.last_sent_fb_gen = self.fb_generation;
            let ptr = if cur.is_empty() {
                std::ptr::null()
            } else {
                cur.as_ptr()
            };
            return TileFrameMeta {
                mode: 2,
                dirty: fast.dirty,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: w,
                rh: h,
                tile_count: 0,
                ptr,
                len: cur.len(),
            };
        }

        self.last_sent_fb_gen = self.fb_generation;

        if changed_tiles == 0 {
            self.tile_pack_buf.clear();
            return TileFrameMeta {
                mode: 0,
                dirty: 0,
                width: w,
                height: h,
                rx: 0,
                ry: 0,
                rw: 0,
                rh: 0,
                tile_count: 0,
                ptr: std::ptr::null(),
                len: 0,
            };
        }

        self.tile_pack_buf[0..4].copy_from_slice(&changed_tiles.to_be_bytes());
        TileFrameMeta {
            mode: 3,
            dirty: fast.dirty,
            width: w,
            height: h,
            rx: fast.rx,
            ry: fast.ry,
            rw: fast.rw,
            rh: fast.rh,
            tile_count: changed_tiles,
            ptr: self.tile_pack_buf.as_ptr(),
            len: self.tile_pack_buf.len(),
        }
    }

    // ========================================================================
    // Fast Hot-Path Helpers (for Zero-JSON C ABI `mcui_*`)
    // ========================================================================

    pub fn fast_control_exists(&self, screen_id: &str, path: &str) -> bool {
        self.screens
            .get(screen_id)
            .is_some_and(|s| s.tree.get_by_path(path).is_some())
    }

    pub fn fast_get_child_by_name(
        &self,
        screen_id: &str,
        parent_path: &str,
        child_name: &str,
    ) -> bool {
        let Some(scr) = self.screens.get(screen_id) else {
            return false;
        };
        let Some(pid) = scr.tree.get_by_path(parent_path) else {
            return false;
        };
        let Some(parent) = scr.tree.get(pid) else {
            return false;
        };
        parent
            .children
            .iter()
            .any(|&cid| scr.tree.get(cid).is_some_and(|c| c.name == child_name))
    }

    pub fn fast_get_control_type(&self, screen_id: &str, path: &str) -> Option<&str> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id).map(|c| c.control_type.as_str())
    }

    pub fn fast_clone_control(
        &mut self,
        screen_id: &str,
        template_path: &str,
        parent_path: &str,
        new_name: &str,
        sync_refresh: bool,
        force_update: bool,
    ) -> bool {
        let ok = {
            let Some(scr) = self.screens.get_mut(screen_id) else {
                return false;
            };
            let (Some(tid), Some(pid)) = (
                scr.tree.get_by_path(template_path),
                scr.tree.get_by_path(parent_path),
            ) else {
                return false;
            };
            scr.tree.clone_subtree(tid, pid, new_name).is_some()
        };
        if ok && (sync_refresh || force_update) {
            self.update_visual_tree(screen_id, force_update);
        }
        ok
    }

    pub fn fast_remove_control(&mut self, screen_id: &str, path: &str) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                Some(s.tree.remove_subtree(id))
            })
            .unwrap_or(false)
    }

    pub fn fast_remove_child(
        &mut self,
        screen_id: &str,
        parent_path: &str,
        child_name: &str,
    ) -> bool {
        let Some(scr) = self.screens.get_mut(screen_id) else {
            return false;
        };
        let Some(pid) = scr.tree.get_by_path(parent_path) else {
            return false;
        };
        let child_id = scr.tree.get(pid).and_then(|p| {
            p.children
                .iter()
                .copied()
                .find(|&cid| scr.tree.get(cid).is_some_and(|c| c.name == child_name))
        });
        match child_id {
            Some(cid) => scr.tree.remove_subtree(cid),
            None => false,
        }
    }

    pub fn fast_update_screen(&mut self, screen_id: &str, force_update: bool) -> bool {
        if !self.screens.contains_key(screen_id) {
            return false;
        }
        self.update_visual_tree(screen_id, force_update);
        true
    }

    pub fn fast_set_position(&mut self, screen_id: &str, path: &str, x: f32, y: f32) -> bool {
        let Some(scr) = self.screens.get_mut(screen_id) else {
            return false;
        };
        let Some(id) = scr.tree.get_by_path(path) else {
            return false;
        };
        scr.tree.set_position_modsdk(id, [x, y])
    }

    pub fn fast_set_size(
        &mut self,
        screen_id: &str,
        path: &str,
        w: f32,
        h: f32,
        resize_children: bool,
    ) -> bool {
        let Some(scr) = self.screens.get_mut(screen_id) else {
            return false;
        };
        let Some(id) = scr.tree.get_by_path(path) else {
            return false;
        };
        scr.tree.set_size_modsdk(id, [w, h], resize_children)
    }

    pub fn fast_set_alpha(&mut self, screen_id: &str, path: &str, alpha: f32) -> bool {
        let Some(scr) = self.screens.get_mut(screen_id) else {
            return false;
        };
        let Some(id) = scr.tree.get_by_path(path) else {
            return false;
        };
        let changed = match scr.tree.get_mut(id) {
            Some(c) => {
                let ch = c.alpha != alpha;
                c.alpha = alpha;
                ch
            }
            None => return false,
        };
        if changed {
            scr.tree.mark_visual_dirty();
            if !scr.tree.bindings_dirty && scr.tree.has_alpha_view_bindings() {
                scr.tree.bindings_dirty = true;
            }
        }
        true
    }

    pub fn fast_get_alpha(&self, screen_id: &str, path: &str) -> Option<f32> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id).map(|c| c.alpha)
    }

    pub fn fast_set_visible(
        &mut self,
        screen_id: &str,
        path: &str,
        visible: bool,
        force_update: bool,
    ) -> bool {
        let changed = {
            let Some(scr) = self.screens.get_mut(screen_id) else {
                return false;
            };
            let Some(id) = scr.tree.get_by_path(path) else {
                return false;
            };
            let ch = scr.tree.set_visible(id, visible);
            if ch {
                if (scr.tree.dirty_flags & VisualTree::DIRTY_LAYOUT) == 0
                    && scr.tree.parent_layout_depends_on_child_visibility(id)
                {
                    scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                if !scr.tree.bindings_dirty && scr.tree.visibility_change_affects_bindings(id) {
                    scr.tree.bindings_dirty = true;
                }
            }
            ch
        };
        // Verified `set_visible_new` (`0x98a8670`): synchronously flush any actually-dirty passes
        // when visibility changed & force_update, WITHOUT forcing full relayout/bindings on
        // cached absolute-positioned panels!
        if changed && force_update {
            self.update_visual_tree(screen_id, false);
        }
        true
    }

    pub fn fast_set_layer(
        &mut self,
        screen_id: &str,
        path: &str,
        layer: i32,
        sync_refresh: bool,
        force_update: bool,
    ) -> bool {
        let Some(changed) = self.screens.get_mut(screen_id).and_then(|s| {
            let id = s.tree.get_by_path(path)?;
            let c = s.tree.get_mut(id)?;
            let ch = c.layer != layer;
            c.layer = layer;
            if ch {
                s.tree.mark_visual_dirty();
            }
            Some(ch)
        }) else {
            return false;
        };
        if changed && (sync_refresh || force_update) {
            self.update_visual_tree(screen_id, false);
        }
        true
    }

    pub fn fast_get_layer(&self, screen_id: &str, path: &str) -> Option<i32> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id).map(|c| c.layer)
    }

    pub fn fast_get_size(&mut self, screen_id: &str, path: &str) -> Option<[f32; 2]> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id).map(|c| c.size)
    }

    pub fn fast_get_position(&self, screen_id: &str, path: &str) -> Option<[f32; 2]> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id).map(|c| c.position)
    }

    pub fn fast_get_visible(&self, screen_id: &str, path: &str) -> Option<bool> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id).map(|c| c.visible_self)
    }

    pub fn fast_get_global_position(&mut self, screen_id: &str, path: &str) -> Option<[f32; 2]> {
        let scr = self.screens.get_mut(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        Some(scr.tree.calculate_global_position(id))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fast_set_full_size(
        &mut self,
        screen_id: &str,
        path: &str,
        axis_str: &str,
        follow_type: &str,
        rel: f32,
        abs_v: f32,
        fit: bool,
    ) -> bool {
        let axis = if axis_str == "y" { 1 } else { 0 };
        // Quirk #3 (`spec_03` §6.1): does NOT clear `lock_size_by_modsdk`!
        let expr = build_modsdk_full_axis(axis, follow_type, rel, abs_v, fit);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let l = s.tree.get_mut(id)?.layout.as_mut()?;
                let slot = l.size.axis_mut(axis);
                if *slot != expr {
                    *slot = expr;
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_full_position(
        &mut self,
        screen_id: &str,
        path: &str,
        axis_str: &str,
        follow_type: &str,
        rel: f32,
        abs_v: f32,
    ) -> bool {
        let axis = if axis_str == "y" { 1 } else { 0 };
        // Quirk #3b (`spec_03` §6.1): does NOT clear `lock_pos_by_modsdk`!
        let expr = build_modsdk_full_axis(axis, follow_type, rel, abs_v, false);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let l = s.tree.get_mut(id)?.layout.as_mut()?;
                let slot = l.offset.axis_mut(axis);
                if *slot != expr {
                    *slot = expr;
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_max_size(&mut self, screen_id: &str, path: &str, w: f32, h: f32) -> bool {
        let sz = [w, h];
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let c = s.tree.get_mut(id)?;
                let (new_layout_max, new_solved) = if sz[0] <= 0.0 && sz[1] <= 0.0 {
                    (None, [DEFAULT_MAX_BOUND, DEFAULT_MAX_BOUND])
                } else {
                    (
                        Some(LayoutAxisPair::pixels(sz[0], sz[1])),
                        [
                            if sz[0] > 0.0 { sz[0] } else { DEFAULT_MAX_BOUND },
                            if sz[1] > 0.0 { sz[1] } else { DEFAULT_MAX_BOUND },
                        ],
                    )
                };
                let mut changed = c.max_size_solved != new_solved;
                if let Some(l) = &mut c.layout {
                    if l.max_size != new_layout_max {
                        l.max_size = new_layout_max;
                        changed = true;
                    }
                }
                c.max_size_solved = new_solved;
                if changed {
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_min_size(&mut self, screen_id: &str, path: &str, w: f32, h: f32) -> bool {
        let sz = [w, h];
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let c = s.tree.get_mut(id)?;
                let (new_layout_min, new_solved) = if sz[0] <= 0.0 && sz[1] <= 0.0 {
                    (None, [DEFAULT_MIN_BOUND, DEFAULT_MIN_BOUND])
                } else {
                    (Some(LayoutAxisPair::pixels(sz[0], sz[1])), sz)
                };
                let mut changed = c.min_size_solved != new_solved;
                if let Some(l) = &mut c.layout {
                    if l.min_size != new_layout_min {
                        l.min_size = new_layout_min;
                        changed = true;
                    }
                }
                c.min_size_solved = new_solved;
                if changed {
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_anchor_from(&mut self, screen_id: &str, path: &str, anchor_str: &str) -> bool {
        let anchor = Anchor::from_str_name(anchor_str);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let l = s.tree.get_mut(id)?.layout.as_mut()?;
                if l.anchor_from != anchor {
                    l.anchor_from = anchor;
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_anchor_to(&mut self, screen_id: &str, path: &str, anchor_str: &str) -> bool {
        let anchor = Anchor::from_str_name(anchor_str);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let l = s.tree.get_mut(id)?.layout.as_mut()?;
                if l.anchor_to != anchor {
                    l.anchor_to = anchor;
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_clip_children(&mut self, screen_id: &str, path: &str, clips: bool) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let c = s.tree.get_mut(id)?;
                if c.clips_children != clips {
                    c.clips_children = clips;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_clip_offset(&mut self, screen_id: &str, path: &str, x: f32, y: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let c = s.tree.get_mut(id)?;
                if c.clip_offset != [x, y] {
                    c.clip_offset = [x, y];
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_touch_enable(&mut self, screen_id: &str, path: &str, enabled: bool) -> bool {
        let mut evs = Vec::new();
        let ok = self
            .screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let ch = s.tree.set_enabled(id, enabled);
                if ch && !s.tree.bindings_dirty && s.tree.has_enabled_view_bindings() {
                    s.tree.bindings_dirty = true;
                }
                let is_btn = s.tree.get(id).is_some_and(|c| c.button.is_some());
                let is_edit = s.tree.get(id).is_some_and(|c| c.text_edit.is_some());
                if is_btn {
                    // Spec 05 §2.2 & `_button.py`: `SetTouchEnable` resets visual state to `/default`!
                    reset_button_visual_to_default(&mut s.tree, id);
                }
                if is_edit && !enabled {
                    deselect_text_edit_and_emit(&mut s.tree, id, screen_id, &mut evs);
                    if s.input_state.selected_text_edit == Some(id) {
                        s.input_state.selected_text_edit = None;
                    }
                }
                Some(true)
            })
            .unwrap_or(false);
        self.pending_events.extend(evs);
        ok
    }

    pub fn fast_set_sprite(&mut self, screen_id: &str, path: &str, texture: &str) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.texture != texture {
                    sp.texture.clear();
                    sp.texture.push_str(texture);
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_sprite_color(
        &mut self,
        screen_id: &str,
        path: &str,
        r: f32,
        g: f32,
        b: f32,
    ) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.color[0] != r || sp.color[1] != g || sp.color[2] != b {
                    sp.color[0] = r;
                    sp.color[1] = g;
                    sp.color[2] = b;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_sprite_uv(&mut self, screen_id: &str, path: &str, u: f32, v: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.uv != Some([u, v]) {
                    sp.uv = Some([u, v]);
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_sprite_uv_size(
        &mut self,
        screen_id: &str,
        path: &str,
        uw: f32,
        vh: f32,
    ) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                let next = if uw == 0.0 && vh == 0.0 {
                    None
                } else {
                    Some([uw, vh])
                };
                if sp.uv_size != next {
                    sp.uv_size = next;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_sprite_gray(&mut self, screen_id: &str, path: &str, gray: bool) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.grayscale != gray {
                    sp.grayscale = gray;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_sprite_clip_ratio(&mut self, screen_id: &str, path: &str, ratio: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.clip_ratio != ratio {
                    sp.clip_ratio = ratio;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_clip_direction(
        &mut self,
        screen_id: &str,
        path: &str,
        direction: &str,
    ) -> bool {
        let dir = ClipDirection::from_str_name(direction);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.clip_direction != dir {
                    sp.clip_direction = dir;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_rotate_sprite(&mut self, screen_id: &str, path: &str, delta_deg: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if delta_deg != 0.0 {
                    sp.rotate_angle += delta_deg;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_rotate_angle(&mut self, screen_id: &str, path: &str, angle_deg: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.rotate_angle != angle_deg {
                    sp.rotate_angle = angle_deg;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_rotate_pivot(&mut self, screen_id: &str, path: &str, px: f32, py: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                if sp.rotate_pivot != [px, py] {
                    sp.rotate_pivot = [px, py];
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_image_adaption_type(
        &mut self,
        screen_id: &str,
        path: &str,
        mode: &str,
        nine_slice_lrtb: Option<[f32; 4]>,
    ) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let sp = s.tree.get_mut(id)?.sprite.as_mut()?;
                let changed = match mode {
                    "normal" => {
                        let ch = !sp.keep_ratio
                            || sp.fill
                            || sp.is_new_nine_slice
                            || sp.nineslice_size != [0.0; 4]
                            || sp.has_explicit_nineslice;
                        sp.keep_ratio = true;
                        sp.fill = false;
                        sp.is_new_nine_slice = false;
                        sp.nineslice_size = [0.0; 4];
                        sp.has_explicit_nineslice = false;
                        ch
                    }
                    "filled" => {
                        let ch = sp.keep_ratio
                            || !sp.fill
                            || sp.is_new_nine_slice
                            || sp.nineslice_size != [0.0; 4]
                            || sp.has_explicit_nineslice;
                        sp.keep_ratio = false;
                        sp.fill = true;
                        sp.is_new_nine_slice = false;
                        sp.nineslice_size = [0.0; 4];
                        sp.has_explicit_nineslice = false;
                        ch
                    }
                    "oldNineSlice" => {
                        // ModSDK order (L, R, T, B) truncated to i32 (`0x98b6f40`)
                        let [l, r, t, b] = nine_slice_lrtb.unwrap_or([0.0; 4]);
                        let nl = (l as i32) as f32;
                        let nr = (r as i32) as f32;
                        let nt = (t as i32) as f32;
                        let nb = (b as i32) as f32;
                        let ch = sp.keep_ratio
                            || sp.fill
                            || !sp.is_new_nine_slice
                            || sp.nine_slice_left != nl
                            || sp.nine_slice_right != nr
                            || sp.nine_slice_top != nt
                            || sp.nine_slice_bottom != nb
                            || sp.has_explicit_nineslice;
                        sp.keep_ratio = false;
                        sp.fill = false;
                        sp.is_new_nine_slice = true;
                        sp.nine_slice_left = nl;
                        sp.nine_slice_right = nr;
                        sp.nine_slice_top = nt;
                        sp.nine_slice_bottom = nb;
                        sp.has_explicit_nineslice = false;
                        ch
                    }
                    "originNineSlice" => {
                        // Quirk #4 (`0x98b7038`): SWAPS ModSDK `(L, R, T, B)` into Bedrock `[L, T, R, B]`!
                        let [l, r, t, b] = nine_slice_lrtb.unwrap_or([0.0; 4]);
                        let next_ns = [l, t, r, b];
                        let next_explicit = next_ns.iter().any(|&v| v != 0.0);
                        let ch = sp.keep_ratio
                            || sp.fill
                            || sp.is_new_nine_slice
                            || sp.nineslice_size != next_ns
                            || sp.has_explicit_nineslice != next_explicit;
                        sp.keep_ratio = false;
                        sp.fill = false;
                        sp.is_new_nine_slice = false;
                        sp.nineslice_size = next_ns;
                        sp.has_explicit_nineslice = next_explicit;
                        ch
                    }
                    _ => return Some(false),
                };
                if changed {
                    // Sprite adaption only changes rendering/9-slice geometry, NEVER layout!
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_text(
        &mut self,
        screen_id: &str,
        path: &str,
        text: &str,
        sync_size: bool,
    ) -> Option<[f32; 2]> {
        let use_hyphens = self.language_uses_hyphens();
        let scr = self.screens.get_mut(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        let mut text_changed = false;
        if let Some(tc) = scr.tree.get_mut(id).and_then(|c| c.text.as_mut()) {
            if tc.raw_text != text || tc.resolved_text != text || tc.wrapped_text != text {
                tc.raw_text.clear();
                tc.raw_text.push_str(text);
                tc.resolved_text.clear();
                tc.resolved_text.push_str(text);
                tc.wrapped_text.clear();
                tc.wrapped_text.push_str(text);
                tc.text_dirty = true;
                text_changed = true;
            }
        }
        // Quirk #5 (`spec_03` §6.1): `sync_size=True` synchronously measures & updates size!
        if sync_size {
            let prev_size = scr.tree.get(id).map(|c| c.size).unwrap_or([0.0, 0.0]);
            if let Some(ref fe) = self.font_engine {
                if let Some(sz) = measure_text_control(&mut scr.tree, id, fe, use_hyphens) {
                    scr.tree.mark_visual_dirty();
                    if sz != prev_size && scr.tree.size_change_affects_layout(id) {
                        scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                    }
                    return Some(sz);
                }
            } else if let Some(c) = scr.tree.get_mut(id) {
                let w = (text.chars().count() as f32) * 6.0;
                let h = if text.is_empty() { 0.0 } else { 10.0 };
                c.size = [w, h];
                scr.tree.mark_visual_dirty();
                if [w, h] != prev_size && scr.tree.size_change_affects_layout(id) {
                    scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                return Some([w, h]);
            }
        } else if text_changed {
            scr.tree.mark_dirty(VisualTree::DIRTY_LAYOUT | VisualTree::DIRTY_VISUAL);
        }
        scr.tree.get(id).map(|c| c.size)
    }

    pub fn fast_set_text_color(
        &mut self,
        screen_id: &str,
        path: &str,
        r: f32,
        g: f32,
        b: f32,
    ) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let tc = s.tree.get_mut(id)?.text.as_mut()?;
                if tc.color[0] != r || tc.color[1] != g || tc.color[2] != b {
                    tc.color[0] = r;
                    tc.color[1] = g;
                    tc.color[2] = b;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_text_font_size(&mut self, screen_id: &str, path: &str, scale: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let tc = s.tree.get_mut(id)?.text.as_mut()?;
                if tc.font_scale_factor != scale || tc.base_font_scale_factor != scale {
                    tc.font_scale_factor = scale;
                    tc.base_font_scale_factor = scale;
                    tc.text_dirty = true;
                    s.tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_text_line_padding(
        &mut self,
        screen_id: &str,
        path: &str,
        padding: f32,
    ) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let tc = s.tree.get_mut(id)?.text.as_mut()?;
                if tc.line_padding != padding {
                    tc.line_padding = padding;
                    tc.text_dirty = true;
                    s.tree
                        .mark_dirty(VisualTree::DIRTY_LAYOUT | VisualTree::DIRTY_VISUAL);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_text_alignment(
        &mut self,
        screen_id: &str,
        path: &str,
        alignment: &str,
    ) -> bool {
        let align = TextAlignment::from_str_name(alignment);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let tc = s.tree.get_mut(id)?.text.as_mut()?;
                if tc.alignment != align {
                    tc.alignment = align;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_text_shadow(&mut self, screen_id: &str, path: &str, enabled: bool) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let tc = s.tree.get_mut(id)?.text.as_mut()?;
                if tc.shadow != enabled {
                    tc.shadow = enabled;
                    s.tree.mark_visual_dirty();
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_text_font(&mut self, screen_id: &str, path: &str, font_type: &str) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let tc = s.tree.get_mut(id)?.text.as_mut()?;
                if tc.font_type != font_type {
                    tc.font_type.clear();
                    tc.font_type.push_str(font_type);
                    tc.text_dirty = true;
                    s.tree
                        .mark_dirty(VisualTree::DIRTY_LAYOUT | VisualTree::DIRTY_VISUAL);
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_add_touch_event_params(
        &mut self,
        screen_id: &str,
        path: &str,
        is_swallow: bool,
    ) -> bool {
        let is_touch_mode = self.input_mode() == InputMode::Touch;
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let c = s.tree.get_mut(id)?;
                let ic = c.input.get_or_insert_with(Default::default);
                ic.is_swallow = is_swallow;
                // Real NetEase 3.11 `AddTouchEventHandler` (`0x14b581aa0`): sets `enable_multi_touch`
                // via `device_input_mgr.check_is_not_touch_mode()` -> ONLY enabled in Touch mode.
                ic.enable_multi_touch = is_touch_mode;
                Some(true)
            })
            .unwrap_or(false)
    }

    /// Enable or disable `GestureComponent::handle_button_move_event` (`0x14b597c20`).
    /// Strictly matches Windows 3.11 `gui.set_handle_button_move_event`: returns `false`
    /// if the control does NOT already own a `GestureComponent` (NEVER lazily creates one!).
    pub fn fast_set_handle_button_move_event(
        &mut self,
        screen_id: &str,
        path: &str,
        enabled: bool,
    ) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let is_pressed = s.input_state.pressed_button == Some(id);
                let last_pos = s.input_state.pointer_logical;
                let c = s.tree.get_mut(id)?;
                let g = c.gesture.as_mut()?;
                g.handle_button_move_event = enabled;
                if is_pressed && enabled {
                    g.tracking = true;
                    g.last_pos = last_pos;
                }
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_set_slider_value(&mut self, screen_id: &str, path: &str, value: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                set_slider_value_internal(&mut s.tree, id, value);
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_get_slider_value(&self, screen_id: &str, path: &str) -> Option<f32> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id)?.slider.as_ref().map(|sl| sl.current_value())
    }

    pub fn fast_set_scroll_pos(&mut self, screen_id: &str, path: &str, pos: f32) -> bool {
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                set_scroll_pos_internal(&mut s.tree, id, pos);
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_get_scroll_pos(&self, screen_id: &str, path: &str) -> Option<f32> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id)?.scroll_view.as_ref().map(|sv| sv.scroll_pos)
    }

    pub fn fast_set_scroll_percent(&mut self, screen_id: &str, path: &str, percent: f32) -> bool {
        let pct = percent.clamp(0.0, 100.0);
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                let axis = scroll_view_axis(&s.tree, id);
                let (vp, content, _, _, _) = resolve_scroll_parts(&s.tree, id);
                let vp_ext = vp
                    .and_then(|i| s.tree.get(i))
                    .map(|c| c.size[axis])
                    .unwrap_or(0.0);
                let c_ext = content
                    .and_then(|i| s.tree.get(i))
                    .map(|c| c.size[axis])
                    .unwrap_or(0.0);
                let max_scroll = (c_ext - vp_ext).max(0.0);
                set_scroll_pos_internal(&mut s.tree, id, max_scroll * (pct / 100.0));
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_get_scroll_percent(&self, screen_id: &str, path: &str) -> Option<f32> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        let sv = scr.tree.get(id)?.scroll_view.as_ref()?;
        let axis = scroll_view_axis(&scr.tree, id);
        let (vp, content, _, _, _) = resolve_scroll_parts(&scr.tree, id);
        let vp_ext = vp
            .and_then(|i| scr.tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or(0.0);
        let c_ext = content
            .and_then(|i| scr.tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or(0.0);
        let max_scroll = (c_ext - vp_ext).max(0.0);
        if max_scroll <= 0.0 {
            Some(0.0_f32)
        } else {
            Some((sv.scroll_pos / max_scroll * 100.0).clamp(0.0, 100.0))
        }
    }

    pub fn fast_set_toggle_state(&mut self, screen_id: &str, path: &str, checked: bool) -> bool {
        let mut evs = Vec::new();
        self.screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                set_toggle_state_internal(&mut s.tree, id, checked, screen_id, &mut evs);
                Some(true)
            })
            .unwrap_or(false)
    }

    pub fn fast_get_toggle_state(&self, screen_id: &str, path: &str) -> Option<bool> {
        let scr = self.screens.get(screen_id)?;
        let id = scr.tree.get_by_path(path)?;
        scr.tree.get(id)?.toggle.as_ref().map(|t| t.checked)
    }

    /// Official NetEase ModSDK `ScreenNode.SetSelectControl(component_path, enable)`:
    /// selects or deselects a `TextEditComponent`, updates visual tree bindings, and returns
    /// `(ok, events)` (containing `edit_finished` when a selected edit box was deselected).
    pub fn set_select_control(
        &mut self,
        screen_id: &str,
        path: &str,
        enable: bool,
    ) -> (bool, Vec<EngineEvent>) {
        let mut events = Vec::new();
        let ok = self
            .screens
            .get_mut(screen_id)
            .and_then(|s| {
                let id = s.tree.get_by_path(path)?;
                Some(set_select_control(
                    &mut s.tree,
                    &mut s.input_state,
                    screen_id,
                    id,
                    enable,
                    &mut events,
                ))
            })
            .unwrap_or(false);
        if ok {
            self.update_visual_tree(screen_id, false);
        }
        (ok, events)
    }

    /// Fast direct C ABI entry for `mcui_set_select_control` (queues any `edit_finished` events
    /// into `pending_events` so the next `tick` or `update_screen` dispatches them).
    pub fn fast_set_select_control(&mut self, screen_id: &str, path: &str, enable: bool) -> bool {
        let (ok, events) = self.set_select_control(screen_id, path, enable);
        self.pending_events.extend(events);
        ok
    }

    // ========================================================================
    // Universal JSON-RPC Dispatcher (`docs/FFI_PROTOCOL.md` §3)
    // ========================================================================

    pub fn handle_rpc_json(&mut self, req_json: &str) -> String {
        let parsed: Result<Value, _> = serde_json::from_str(req_json);
        let resp = match parsed {
            Ok(req) => match self.handle_rpc_value(&req) {
                Ok(data) => json!({ "ok": true, "data": data }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            },
            Err(e) => json!({ "ok": false, "error": format!("Invalid JSON request: {}", e) }),
        };
        resp.to_string()
    }

    pub fn handle_rpc_value(&mut self, req: &Value) -> Result<Value, CoreError> {
        let op = req
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::InvalidArg("missing 'op' field".to_string()))?;

        match op {
            // ---- A. Viewport & Screen Stack ----
            "set_viewport" => {
                let pw = req_u32(req, "phys_width")?;
                let ph = req_u32(req, "phys_height")?;
                let gs = req.get("gui_scale").and_then(Value::as_f64).map(|v| v as f32);
                if let Some(tm) = req.get("touch_mode").and_then(Value::as_bool) {
                    let prev_tm = self.touch_mode;
                    self.touch_mode = tm;
                    if tm && !prev_tm {
                        for scr in self.screens.values_mut() {
                            clear_all_hover_states(&mut scr.tree, &mut scr.input_state);
                        }
                    }
                }
                if let Some(arr) = req.get("safe_area_insets").and_then(Value::as_array) {
                    if arr.len() >= 4 {
                        self.safe_area_insets = [
                            arr[0].as_f64().unwrap_or(0.0) as f32,
                            arr[1].as_f64().unwrap_or(0.0) as f32,
                            arr[2].as_f64().unwrap_or(0.0) as f32,
                            arr[3].as_f64().unwrap_or(0.0) as f32,
                        ];
                    }
                }
                self.resize(pw, ph, gs);
                Ok(json!({
                    "phys_size": [self.gui_data.phys_w, self.gui_data.phys_h],
                    "logical_size": [self.gui_data.logical_w, self.gui_data.logical_h],
                    "gui_scale": self.gui_data.gui_scale,
                    "inv_gui_scale": self.gui_data.inv_gui_scale,
                }))
            }
            "resize" => {
                let pw = req_u32(req, "phys_width")?;
                let ph = req_u32(req, "phys_height")?;
                let gs = req.get("gui_scale").and_then(Value::as_f64).map(|v| v as f32);
                if !self.resize(pw, ph, gs) {
                    return Err(CoreError::InvalidArg(
                        "phys_width and phys_height must be > 0".to_string(),
                    ));
                }
                Ok(json!({
                    "phys_size": [self.gui_data.phys_w, self.gui_data.phys_h],
                    "logical_size": [self.gui_data.logical_w, self.gui_data.logical_h],
                    "gui_scale": self.gui_data.gui_scale,
                    "inv_gui_scale": self.gui_data.inv_gui_scale,
                }))
            }
            "prewarm_textures" => {
                let dirs_owned: Vec<String> = req
                    .get("dirs")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let dir_refs: Vec<&str> = dirs_owned.iter().map(String::as_str).collect();
                let count = self.prewarm_textures(&dir_refs);
                Ok(json!(count))
            }
            "get_screen_info" => Ok(json!({
                "phys_size": [self.gui_data.phys_w, self.gui_data.phys_h],
                "logical_size": [self.gui_data.logical_w, self.gui_data.logical_h],
                "gui_scale": self.gui_data.gui_scale,
                "inv_gui_scale": self.gui_data.inv_gui_scale,
                "touch_mode": self.touch_mode,
                "platform": self.platform,
            })),
            "get_mouse_position" => Ok(json!([
                self.last_pointer_logical[0],
                self.last_pointer_logical[1]
            ])),
            "get_touch_pos" => Ok(json!([
                self.last_touch_down_logical[0],
                self.last_touch_down_logical[1]
            ])),
            "create_screen" => {
                let sid = req_str(req, "screen_id")?;
                let sdef = req_str(req, "screen_def")?;
                let is_hud = req.get("is_hud").and_then(Value::as_bool).unwrap_or(false);
                let push = req.get("push").and_then(Value::as_bool).unwrap_or(!is_hud);
                let extra_env = req.get("env_vars").and_then(Value::as_object).map(|m| {
                    let mut idx = IndexMap::new();
                    for (k, v) in m {
                        idx.insert(k.clone(), v.clone());
                    }
                    idx
                });
                let root_sz = self.create_screen(sid, sdef, is_hud, push, extra_env.as_ref())?;
                Ok(json!({ "screen_id": sid, "root_size": root_sz }))
            }
            "pop_screen" => {
                let sid = req.get("screen_id").and_then(Value::as_str);
                let popped = self.pop_screen(sid);
                Ok(json!({ "popped": popped }))
            }
            "remove_screen" => {
                let sid = req_str(req, "screen_id")?;
                Ok(json!({ "removed": self.remove_screen(sid) }))
            }
            "set_screen_visible" => {
                let sid = req_str(req, "screen_id")?;
                let vis = req_bool(req, "visible")?;
                if let Some(scr) = self.screens.get_mut(sid) {
                    scr.tree.visible = vis;
                    Ok(json!(true))
                } else {
                    Ok(json!(false))
                }
            }
            "update_screen" => {
                let sid = req_str(req, "screen_id")?;
                let force = req
                    .get("force_update")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                self.update_visual_tree(sid, force);
                let events = std::mem::take(&mut self.pending_events);
                Ok(json!({ "events": events }))
            }
            "tick" => {
                let dt = req
                    .get("dt")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0 / 60.0) as f32;
                let events = self.tick(dt);
                Ok(json!({ "events": events }))
            }
            "set_global_bindings" => {
                let sid = req.get("screen_id").and_then(Value::as_str);
                let bindings = req
                    .get("bindings")
                    .and_then(Value::as_object)
                    .ok_or_else(|| CoreError::InvalidArg("missing 'bindings' object".to_string()))?;
                if let Some(screen_id) = sid {
                    if let Some(scr) = self.screens.get_mut(screen_id) {
                        for (k, v) in bindings {
                            scr.bindings.insert(k.clone(), v.clone());
                        }
                        scr.tree.bindings_dirty = true;
                    }
                } else {
                    for (k, v) in bindings {
                        self.global_bindings.insert(k.clone(), v.clone());
                    }
                    for scr in self.screens.values_mut() {
                        scr.tree.bindings_dirty = true;
                    }
                }
                Ok(json!(true))
            }

            // ---- B. Control Tree & Geometry ----
            "has_control" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_control_exists(sid, path)))
            }
            "get_control_type" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ctype = self.fast_get_control_type(sid, path).map(ToString::to_string);
                Ok(json!(ctype))
            }
            "get_children_names" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let names: Vec<String> = self
                    .screens
                    .get(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let ctrl = s.tree.get(id)?;
                        Some(
                            ctrl.children
                                .iter()
                                .filter_map(|&cid| s.tree.get(cid).map(|c| c.name.clone()))
                                .collect(),
                        )
                    })
                    .unwrap_or_default();
                Ok(json!(names))
            }
            "get_all_children_path" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let paths: Vec<String> = self
                    .screens
                    .get(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let mut out = Vec::new();
                        for cid in s.tree.dfs_preorder(id) {
                            if cid != id {
                                out.push(s.tree.get_path(cid));
                            }
                        }
                        Some(out)
                    })
                    .unwrap_or_default();
                Ok(json!(paths))
            }
            "clone_control" => {
                let sid = req_str(req, "screen_id")?;
                let tmpl_path = req_str(req, "template_path")?;
                let parent_path = req_str(req, "parent_path")?;
                let new_name = req_str(req, "new_name")?;
                let sync_refresh = req
                    .get("sync_refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let force_update = req
                    .get("force_update")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Ok(json!(self.fast_clone_control(
                    sid,
                    tmpl_path,
                    parent_path,
                    new_name,
                    sync_refresh,
                    force_update
                )))
            }
            "remove_control" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_remove_control(sid, path)))
            }
            "set_visible" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let visible = req_bool(req, "visible")?;
                let force_update = req
                    .get("force_update")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Ok(json!(self.fast_set_visible(sid, path, visible, force_update)))
            }
            "get_visible" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let vis = self.fast_get_visible(sid, path).unwrap_or(false);
                Ok(json!(vis))
            }
            "set_layer" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let layer = req_i32(req, "layer")?;
                let sync_refresh = req
                    .get("sync_refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let force_update = req
                    .get("force_update")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Ok(json!(self.fast_set_layer(
                    sid,
                    path,
                    layer,
                    sync_refresh,
                    force_update
                )))
            }
            "get_layer" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_get_layer(sid, path).unwrap_or(0)))
            }
            "set_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let sz = req_vec2(req, "size")?;
                let rc = req
                    .get("resize_children")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                Ok(json!(self.fast_set_size(sid, path, sz[0], sz[1], rc)))
            }
            "get_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let sz = self.fast_get_size(sid, path).unwrap_or([0.0, 0.0]);
                Ok(json!(sz))
            }
            "set_full_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let axis = req_str(req, "axis")?;
                let follow = req
                    .get("follow_type")
                    .and_then(Value::as_str)
                    .unwrap_or("none");
                let rel = req
                    .get("relative_value")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32;
                let abs_v = req
                    .get("absolute_value")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32;
                let fit = req.get("fit").and_then(Value::as_bool).unwrap_or(false);
                Ok(json!(self.fast_set_full_size(
                    sid, path, axis, follow, rel, abs_v, fit
                )))
            }
            "set_max_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let sz = req_vec2(req, "size")?;
                Ok(json!(self.fast_set_max_size(sid, path, sz[0], sz[1])))
            }
            "set_min_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let sz = req_vec2(req, "size")?;
                Ok(json!(self.fast_set_min_size(sid, path, sz[0], sz[1])))
            }
            "set_position" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pos = req_vec2(req, "pos")?;
                Ok(json!(self.fast_set_position(sid, path, pos[0], pos[1])))
            }
            "get_position" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pos = self.fast_get_position(sid, path).unwrap_or([0.0, 0.0]);
                Ok(json!(pos))
            }
            "set_full_position" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let axis = req_str(req, "axis")?;
                let follow = req
                    .get("follow_type")
                    .and_then(Value::as_str)
                    .unwrap_or("none");
                let rel = req
                    .get("relative_value")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32;
                let abs_v = req
                    .get("absolute_value")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32;
                Ok(json!(self.fast_set_full_position(
                    sid, path, axis, follow, rel, abs_v
                )))
            }
            "get_global_position" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let gp = self.fast_get_global_position(sid, path).unwrap_or([0.0, 0.0]);
                Ok(json!(gp))
            }
            "set_anchor_from" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anchor = req_str(req, "anchor")?;
                Ok(json!(self.fast_set_anchor_from(sid, path, anchor)))
            }
            "set_anchor_to" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anchor = req_str(req, "anchor")?;
                Ok(json!(self.fast_set_anchor_to(sid, path, anchor)))
            }
            "set_clip_children" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let clips = req_bool(req, "clips")?;
                Ok(json!(self.fast_set_clip_children(sid, path, clips)))
            }
            "get_clips_children" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let clips = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .map(|c| c.clips_children)
                    .unwrap_or(false);
                Ok(json!(clips))
            }
            "set_clip_offset" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let off = req_vec2(req, "offset")?;
                Ok(json!(self.fast_set_clip_offset(sid, path, off[0], off[1])))
            }
            "get_clip_offset" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let off = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .map(|c| c.clip_offset)
                    .unwrap_or([0.0, 0.0]);
                Ok(json!([off[0], off[1]]))
            }
            "get_rotate_angle" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let angle = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.sprite.as_ref())
                    .map(|sp| sp.rotate_angle)
                    .unwrap_or(0.0);
                Ok(json!(angle))
            }
            "get_rotate_pivot" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pivot = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.sprite.as_ref())
                    .map(|sp| sp.rotate_pivot)
                    .unwrap_or([0.5, 0.5]);
                Ok(json!([pivot[0], pivot[1]]))
            }
            "set_ignore_button_hover_style" => {
                let sid = req_str(req, "screen_id")?;
                let ignore = req_bool(req, "ignore")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .map(|s| {
                        let ids = s.tree.dfs_preorder(s.tree.root);
                        for id in ids {
                            if let Some(b) = s.tree.get_mut(id).and_then(|c| c.button.as_mut()) {
                                b.allow_hover_style = !ignore;
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "get_input_modal" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let modal = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.input.as_ref())
                    .map(|ic| ic.modal)
                    .unwrap_or(false);
                Ok(json!(modal))
            }
            "set_input_modal" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let modal = req_bool(req, "modal")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        c.input.get_or_insert_with(Default::default).modal = modal;
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "get_input_swallow" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let swallow = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.input.as_ref())
                    .map(|ic| ic.is_swallow)
                    .unwrap_or(false);
                Ok(json!(swallow))
            }
            "set_input_swallow" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let swallow = req_bool(req, "swallow")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        c.input.get_or_insert_with(Default::default).is_swallow = swallow;
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "get_offset_delta" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let delta = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.property_bag.get("#offset_delta"))
                    .and_then(Value::as_array)
                    .filter(|a| a.len() >= 2)
                    .map(|a| {
                        [
                            a[0].as_f64().unwrap_or(0.0) as f32,
                            a[1].as_f64().unwrap_or(0.0) as f32,
                        ]
                    })
                    .unwrap_or([0.0, 0.0]);
                Ok(json!([delta[0], delta[1]]))
            }
            "set_offset_delta" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let delta = req_vec2(req, "delta")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        c.property_bag
                            .insert("#offset_delta".to_string(), json!([delta[0], delta[1]]));
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "reset_drag" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        c.property_bag
                            .insert("#offset_delta".to_string(), json!([0.0, 0.0]));
                        if let Some(g) = c.gesture.as_mut() {
                            g.tracking = false;
                        }
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "set_alpha" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let alpha = req_f32(req, "alpha")?;
                Ok(json!(self.fast_set_alpha(sid, path, alpha)))
            }
            "get_alpha" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_get_alpha(sid, path).unwrap_or(1.0)))
            }
            "set_touch_enable" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let enabled = req_bool(req, "enabled")?;
                Ok(json!(self.fast_set_touch_enable(sid, path, enabled)))
            }
            "get_property_bag" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let bag = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .map(|c| {
                        let mut m = serde_json::Map::new();
                        for (k, v) in &c.property_bag {
                            m.insert(k.clone(), v.clone());
                        }
                        Value::Object(m)
                    })
                    .unwrap_or_else(|| json!({}));
                Ok(bag)
            }
            "set_property_bag" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let bag = req
                    .get("bag")
                    .and_then(Value::as_object)
                    .ok_or_else(|| CoreError::InvalidArg("missing 'bag' object".to_string()))?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        for (k, v) in bag {
                            c.property_bag.insert(k.clone(), v.clone());
                        }
                        // Sync slider steps/value when set via PropertyBag (PyreactMC Slider contract!)
                        if let Some(steps) = bag.get("#slider_steps").and_then(Value::as_i64) {
                            if let Some(sl) = &mut c.slider {
                                sl.slider_steps = steps.max(1) as i32;
                                sl.stepped = sl.slider_steps > 1;
                            }
                        }
                        if let Some(sv) = bag.get("#slider_value").and_then(Value::as_f64) {
                            set_slider_value_internal(&mut s.tree, id, sv as f32);
                        }
                        s.tree.bindings_dirty = true;
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }

            // ---- C. Typed Control Ops ----
            "set_text" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let text = req.get("text").and_then(Value::as_str).unwrap_or("");
                let sync_size = req
                    .get("sync_size")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let out_size = self
                    .fast_set_text(sid, path, text, sync_size)
                    .unwrap_or([0.0, 0.0]);
                Ok(json!({ "size": out_size }))
            }
            "get_text" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let t = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.text.as_ref())
                    .map(|tc| tc.resolved_text.clone())
                    .unwrap_or_default();
                Ok(json!(t))
            }
            "set_text_color" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let col = req_rgb3(req, "color")?;
                Ok(json!(self.fast_set_text_color(
                    sid, path, col[0], col[1], col[2]
                )))
            }
            "set_text_font_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let scale = req_f32(req, "scale")?;
                Ok(json!(self.fast_set_text_font_size(sid, path, scale)))
            }
            "set_text_line_padding" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pad = req_f32(req, "padding")?;
                Ok(json!(self.fast_set_text_line_padding(sid, path, pad)))
            }
            "set_text_alignment" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let align = req_str(req, "alignment")?;
                Ok(json!(self.fast_set_text_alignment(sid, path, align)))
            }
            "set_text_shadow" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let en = req_bool(req, "enabled")?;
                Ok(json!(self.fast_set_text_shadow(sid, path, en)))
            }
            "set_text_font" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ftype = req_str(req, "font_type")?;
                Ok(json!(self.fast_set_text_font(sid, path, ftype)))
            }
            "set_sprite" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let tex = req_str(req, "texture")?;
                Ok(json!(self.fast_set_sprite(sid, path, tex)))
            }
            "set_sprite_color" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let col = req_rgb3(req, "color")?;
                Ok(json!(self.fast_set_sprite_color(
                    sid, path, col[0], col[1], col[2]
                )))
            }
            "set_sprite_uv" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let uv = req_vec2(req, "uv")?;
                Ok(json!(self.fast_set_sprite_uv(sid, path, uv[0], uv[1])))
            }
            "set_sprite_uv_size" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let uvs = req_vec2(req, "uv_size")?;
                Ok(json!(self.fast_set_sprite_uv_size(
                    sid, path, uvs[0], uvs[1]
                )))
            }
            "set_rotate_pivot" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pv = req_vec2(req, "pivot")?;
                Ok(json!(self.fast_set_rotate_pivot(sid, path, pv[0], pv[1])))
            }
            "rotate_sprite" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let delta = req_f32(req, "delta_deg")?;
                Ok(json!(self.fast_rotate_sprite(sid, path, delta)))
            }
            "set_rotate_angle" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let angle = req_f32(req, "angle_deg")?;
                Ok(json!(self.fast_set_rotate_angle(sid, path, angle)))
            }
            "set_sprite_gray" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let gray = req_bool(req, "gray")?;
                Ok(json!(self.fast_set_sprite_gray(sid, path, gray)))
            }
            "set_sprite_clip_ratio" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ratio = req_f32(req, "ratio")?;
                Ok(json!(self.fast_set_sprite_clip_ratio(sid, path, ratio)))
            }
            "set_clip_direction" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let dir = req_str(req, "direction")?;
                Ok(json!(self.fast_set_clip_direction(sid, path, dir)))
            }
            "set_image_adaption_type" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let mode = req_str(req, "adaption_type")?;
                let ns = req
                    .get("nine_slice_data")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() >= 4)
                    .map(|a| {
                        [
                            a[0].as_f64().unwrap_or(0.0) as f32, // L
                            a[1].as_f64().unwrap_or(0.0) as f32, // R
                            a[2].as_f64().unwrap_or(0.0) as f32, // T
                            a[3].as_f64().unwrap_or(0.0) as f32, // B
                        ]
                    });
                Ok(json!(self.fast_set_image_adaption_type(sid, path, mode, ns)))
            }
            "add_touch_event_params" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let is_swallow = req
                    .get("is_swallow")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                Ok(json!(self.fast_add_touch_event_params(
                    sid, path, is_swallow
                )))
            }
            "set_handle_button_move_event" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let enabled = req
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                Ok(json!(self.fast_set_handle_button_move_event(
                    sid, path, enabled
                )))
            }
            "set_toggle_state" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let checked = req_bool(req, "checked")?;
                Ok(json!(self.fast_set_toggle_state(sid, path, checked)))
            }
            "get_toggle_state" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_get_toggle_state(sid, path).unwrap_or(false)))
            }
            "set_slider_value" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let val = req_f32(req, "value")?;
                Ok(json!(self.fast_set_slider_value(sid, path, val)))
            }
            "get_slider_value" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_get_slider_value(sid, path).unwrap_or(0.0)))
            }
            "set_edit_text" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let text = req.get("text").and_then(Value::as_str).unwrap_or("");
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        set_text_edit_content(&mut s.tree, id, text);
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "get_edit_text" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let t = self
                    .screens
                    .get(sid)
                    .and_then(|s| s.tree.get_by_path(path).and_then(|id| s.tree.get(id)))
                    .and_then(|c| c.text_edit.as_ref())
                    .map(|te| te.text.clone())
                    .unwrap_or_default();
                Ok(json!(t))
            }
            "set_edit_max_length" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ml = req_u32(req, "max_length")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        s.tree.get_mut(id)?.text_edit.as_mut()?.max_length = ml;
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "set_select_control" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let enable = req_bool(req, "enable")?;
                let (ok, events) = self.set_select_control(sid, path, enable);
                Ok(json!({ "selected": ok, "events": events }))
            }
            "set_scroll_pos" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pos = req_f32(req, "pos")?;
                Ok(json!(self.fast_set_scroll_pos(sid, path, pos)))
            }
            "get_scroll_pos" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_get_scroll_pos(sid, path).unwrap_or(0.0)))
            }
            "set_scroll_percent" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let pct = req_f32(req, "percent")?;
                Ok(json!(self.fast_set_scroll_percent(sid, path, pct)))
            }
            "get_scroll_percent" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                Ok(json!(self.fast_get_scroll_percent(sid, path).unwrap_or(0.0)))
            }
            "get_scroll_content_path" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let content_path = self.screens.get(sid).and_then(|s| {
                    let id = s.tree.get_by_path(path)?;
                    let (_, content, _, _, _) = resolve_scroll_parts(&s.tree, id);
                    content.map(|cid| s.tree.get_path(cid))
                });
                Ok(json!(content_path))
            }
            "set_grid_dimension" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let dims = req
                    .get("dims")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() >= 2)
                    .ok_or_else(|| CoreError::InvalidArg("missing 'dims' [cols, rows]".to_string()))?;
                let cols = dims[0].as_i64().unwrap_or(0) as i32;
                let rows = dims[1].as_i64().unwrap_or(0) as i32;
                let env = self.build_env_vars(None);
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let g = s.tree.get_mut(id)?.grid.as_mut()?;
                        g.grid_dimensions = [cols, rows];
                        g.needs_refresh = true;
                        refresh_grid_items(&mut s.tree, id, Some(&self.registry), &env);
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "set_stack_grid_item_count" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let count = req_u32(req, "count")? as i32;
                let env = self.build_env_vars(None);
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let g = s.tree.get_mut(id)?.grid.as_mut()?;
                        g.maximum_grid_items = count;
                        if g.rescaling_type == crate::layout::Orientation::None {
                            let cols = g.grid_dimensions[0].max(1);
                            let rows = (count + cols - 1) / cols;
                            g.grid_dimensions = [cols, rows];
                        }
                        g.needs_refresh = true;
                        refresh_grid_items(&mut s.tree, id, Some(&self.registry), &env);
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "get_grid_item_path" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let x = req.get("x").and_then(Value::as_i64).unwrap_or(-1) as i32;
                let y = req.get("y").and_then(Value::as_i64).unwrap_or(-1) as i32;
                let found = self.screens.get(sid).and_then(|s| {
                    let id = s.tree.get_by_path(path)?;
                    let ctrl = s.tree.get(id)?;
                    let g = ctrl.grid.as_ref()?;
                    if x < 0 || y < 0 {
                        return None;
                    }
                    // 1. Prefer exact `GridItemComponent::grid_position` match.
                    for &cid in &ctrl.children {
                        if let Some(ch) = s.tree.get(cid) {
                            if ch
                                .grid_item
                                .as_ref()
                                .is_some_and(|gi| gi.grid_position == [x, y])
                            {
                                return Some(s.tree.get_path(cid));
                            }
                        }
                    }
                    // 2. Fallback to row-major indexing using real column count `grid_dimensions[0]`.
                    let cols = g.grid_dimensions[0].max(1);
                    if x >= cols {
                        return None;
                    }
                    let idx = (y as usize).checked_mul(cols as usize)?.checked_add(x as usize)?;
                    let cid = *ctrl.children.get(idx)?;
                    Some(s.tree.get_path(cid))
                });
                Ok(json!(found))
            }
            "set_stack_orientation" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let orient_str = req_str(req, "orientation")?;
                let orient = match orient_str.to_ascii_lowercase().as_str() {
                    "horizontal" => crate::layout::Orientation::Horizontal,
                    "vertical" => crate::layout::Orientation::Vertical,
                    "none" => crate::layout::Orientation::None,
                    other => {
                        return Err(CoreError::InvalidArg(format!(
                            "unknown stack orientation '{other}'"
                        )));
                    }
                };
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let sp = s.tree.get_mut(id)?.stack_panel.as_mut()?;
                        if sp.orientation != orient {
                            sp.orientation = orient;
                            s.tree.dirty_flags |= VisualTree::DIRTY_LAYOUT;
                            s.tree.layout_vars_dirty = true;
                        }
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "get_stack_orientation" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let orient = self
                    .screens
                    .get(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let sp = s.tree.get(id)?.stack_panel.as_ref()?;
                        Some(match sp.orientation {
                            crate::layout::Orientation::Horizontal => "horizontal",
                            crate::layout::Orientation::Vertical => "vertical",
                            crate::layout::Orientation::None => "none",
                        })
                    })
                    .unwrap_or("vertical");
                Ok(json!(orient))
            }
            "set_custom_item" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let item_name = req_str(req, "item_name")?;
                let aux = req.get("aux").and_then(Value::as_i64).unwrap_or(0) as i32;
                let ench = req
                    .get("is_enchanted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let user_data = req.get("user_data").cloned();
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        let cr = c.custom_render.get_or_insert_with(|| {
                            crate::control::CustomRenderComponent {
                                renderer: "inventory_item_renderer".to_string(),
                                ..Default::default()
                            }
                        });
                        cr.item_name = Some(item_name.to_string());
                        cr.item_aux = aux;
                        cr.item_enchanted = ench;
                        cr.item_user_data = user_data;
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "set_custom_paper_doll" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let rtype = req_str(req, "render_type")?;
                let params = req.get("params").cloned();
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        let cr = c.custom_render.get_or_insert_with(|| {
                            crate::control::CustomRenderComponent {
                                renderer: "netease_paper_doll_renderer".to_string(),
                                ..Default::default()
                            }
                        });
                        cr.paper_doll_type = Some(rtype.to_string());
                        cr.paper_doll_params = params;
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }

            // ---- D. Animations & Sounds ----
            "register_ui_animations" => {
                let json_str = req_str(req, "json_str")?;
                let overwrite = req
                    .get("overwrite")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let val = mcui_json::parse_jsonc(json_str)?;
                let Some(obj) = val.as_object() else {
                    return Ok(json!(false));
                };
                let Some(ns) = obj.get("namespace").and_then(Value::as_str) else {
                    return Ok(json!(false));
                };
                if !overwrite {
                    for k in obj.keys() {
                        if k != "namespace" {
                            let local = k.split('@').next().unwrap_or(k);
                            if self.registry.get_template(ns, local).is_some() {
                                return Ok(json!(false));
                            }
                        }
                    }
                }
                self.registry.load_ui_str(json_str)?;
                Ok(json!(true))
            }
            "add_property_anim" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anim_name = req_str(req, "anim_name")?;
                let env = self.build_env_vars(None);
                let trimmed = anim_name.strip_prefix('@').unwrap_or(anim_name);
                let (ns, tmpl) = trimmed
                    .split_once('.')
                    .unwrap_or(("common", trimmed));
                let resolved_props = match self.registry.resolve_template_object(ns, tmpl, &env) {
                    Ok(p) => p,
                    Err(_) => return Ok(json!(false)),
                };
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let owner_alpha = s.tree.get(id)?.alpha;
                        let mut anim = UiAnimation::from_props(
                            tmpl,
                            &resolved_props,
                            owner_alpha,
                            Some(&self.registry),
                            ns,
                            &env,
                            0,
                        )?;
                        anim.play_state = 1; // paused until play_property_anim
                        let ac = s.tree.get_mut(id)?.animation.get_or_insert_with(Default::default);
                        ac.animations.push(anim);
                        s.tree.mark_indices_dirty();
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "play_property_anim" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anim_name = req_str(req, "anim_name")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        Some(s.tree.get_mut(id)?.animation.as_mut()?.play(anim_name))
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "pause_property_anim" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anim_name = req_str(req, "anim_name")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        Some(s.tree.get_mut(id)?.animation.as_mut()?.pause(anim_name))
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "stop_property_anim" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anim_name = req_str(req, "anim_name")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        Some(AnimationComponent::stop(&mut s.tree, id, anim_name))
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "remove_property_anim" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let anim_name = req_str(req, "anim_name")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        Some(s.tree.get_mut(id)?.animation.as_mut()?.remove(anim_name))
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "reset_animation" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        AnimationComponent::reset_all(&mut s.tree, id);
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "set_ui_sound_cancel" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                let ok = self
                    .screens
                    .get_mut(sid)
                    .and_then(|s| {
                        let id = s.tree.get_by_path(path)?;
                        let c = s.tree.get_mut(id)?;
                        if let Some(sc) = &mut c.sound {
                            sc.cancelled = true;
                        }
                        Some(true)
                    })
                    .unwrap_or(false);
                Ok(json!(ok))
            }
            "record_custom_sound" => {
                let name = req_str(req, "name")?;
                let volume = req.get("volume").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let pitch = req.get("pitch").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let _loop_flag = req.get("loop").and_then(Value::as_bool).unwrap_or(false);
                let exists = self.sound_defs.contains(name);
                let handle = self.sound_recorder.record_custom(
                    self.frame_index,
                    self.sim_time_s,
                    name,
                    volume,
                    pitch,
                    exists,
                );
                Ok(json!(handle))
            }
            "get_sound_log" => {
                let clear = req.get("clear").and_then(Value::as_bool).unwrap_or(false);
                let entries = self.sound_recorder.take_or_clone(clear);
                Ok(json!(entries))
            }

            // ---- E. Input Injection ----
            "inject_pointer_move" => {
                let px = req_f32(req, "phys_x")?;
                let py = req_f32(req, "phys_y")?;
                let lpos = [
                    px * self.gui_data.inv_gui_scale,
                    py * self.gui_data.inv_gui_scale,
                ];
                self.last_pointer_logical = lpos;
                let mut events = Vec::new();
                let mode = self.input_mode();
                if let Some(sid) = self.top_input_screen_id() {
                    if let Some(scr) = self.screens.get_mut(&sid) {
                        handle_pointer_move(
                            &mut scr.tree,
                            &mut scr.input_state,
                            mode,
                            &sid,
                            lpos,
                            &mut events,
                        );
                    }
                }
                Ok(json!({ "events": events }))
            }
            "inject_pointer_down" => {
                let px = req_f32(req, "phys_x")?;
                let py = req_f32(req, "phys_y")?;
                let button = req.get("button").and_then(Value::as_i64).unwrap_or(0) as i32;
                let lpos = [
                    px * self.gui_data.inv_gui_scale,
                    py * self.gui_data.inv_gui_scale,
                ];
                self.last_pointer_logical = lpos;
                self.last_touch_down_logical = lpos;
                let mut events = Vec::new();
                let mode = self.input_mode();
                let frame = self.frame_index;
                let now_s = self.sim_time_s;
                if let Some(sid) = self.top_input_screen_id() {
                    if let Some(scr) = self.screens.get_mut(&sid) {
                        handle_pointer_down(
                            &mut scr.tree,
                            &mut scr.input_state,
                            mode,
                            &sid,
                            lpos,
                            button,
                            frame,
                            now_s,
                            &mut self.sound_recorder,
                            &mut events,
                        );
                    }
                    self.update_visual_tree(&sid, false);
                }
                Ok(json!({ "events": events }))
            }
            "inject_pointer_up" => {
                let px = req_f32(req, "phys_x")?;
                let py = req_f32(req, "phys_y")?;
                let button = req.get("button").and_then(Value::as_i64).unwrap_or(0) as i32;
                let lpos = [
                    px * self.gui_data.inv_gui_scale,
                    py * self.gui_data.inv_gui_scale,
                ];
                self.last_pointer_logical = lpos;
                let mut events = Vec::new();
                let mode = self.input_mode();
                let now_s = self.sim_time_s;
                if let Some(sid) = self.top_input_screen_id() {
                    if let Some(scr) = self.screens.get_mut(&sid) {
                        handle_pointer_up(
                            &mut scr.tree,
                            &mut scr.input_state,
                            mode,
                            &sid,
                            lpos,
                            button,
                            now_s,
                            &mut events,
                        );
                    }
                    self.update_visual_tree(&sid, false);
                }
                Ok(json!({ "events": events }))
            }
            "inject_wheel" => {
                let px = req_f32(req, "phys_x")?;
                let py = req_f32(req, "phys_y")?;
                let dy = req_f32(req, "delta_y")?;
                let lpos = [
                    px * self.gui_data.inv_gui_scale,
                    py * self.gui_data.inv_gui_scale,
                ];
                if let Some(sid) = self.top_input_screen_id() {
                    if let Some(scr) = self.screens.get_mut(&sid) {
                        handle_wheel(&mut scr.tree, lpos, dy);
                    }
                }
                Ok(json!({ "events": [] }))
            }
            "inject_key" => {
                let key_code = req_i32(req, "key_code")?;
                let is_down = req_bool(req, "is_down")?;
                let text = req.get("text").and_then(Value::as_str);
                let mut events = Vec::new();
                if let Some(sid) = self.top_input_screen_id() {
                    if let Some(scr) = self.screens.get_mut(&sid) {
                        handle_key(
                            &mut scr.tree,
                            &mut scr.input_state,
                            &sid,
                            key_code,
                            is_down,
                            text,
                            self.font_engine.as_ref(),
                            &mut events,
                        );
                    }
                    self.update_visual_tree(&sid, false);
                }
                Ok(json!({ "events": events }))
            }

            // ---- F. Rendering, Introspection & Diff ----
            "render_png" => {
                let out_path = req_str(req, "out_path")?;
                let draw_ph = req
                    .get("draw_placeholders")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let bg_rgba = req
                    .get("bg_rgba")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() >= 4)
                    .map(|a| {
                        [
                            a[0].as_u64().unwrap_or(0).min(255) as u8,
                            a[1].as_u64().unwrap_or(0).min(255) as u8,
                            a[2].as_u64().unwrap_or(0).min(255) as u8,
                            a[3].as_u64().unwrap_or(255).min(255) as u8,
                        ]
                    })
                    .unwrap_or([0, 0, 0, 255]);
                self.render_png(out_path, draw_ph, bg_rgba)
            }
            "dump_tree" => {
                let sid = req_str(req, "screen_id")?;
                self.update_visual_tree(sid, false);
                let scr = self
                    .screens
                    .get_mut(sid)
                    .ok_or_else(|| CoreError::ScreenNotFound(sid.to_string()))?;
                scr.tree.recompute_all_global_positions();
                Ok(dump_control_json(&scr.tree, scr.tree.root))
            }
            "explain_pixel" => {
                let px = req_u32(req, "phys_x")?;
                let py = req_u32(req, "phys_y")?;
                if self.last_display_list.is_none() {
                    let (dl, bboxes, _, _) = self.build_current_display_list(false);
                    self.last_display_list = Some(dl);
                    self.last_bboxes = bboxes;
                }
                let hits = explain_pixel(
                    self.last_display_list.as_ref().unwrap(),
                    &self.textures,
                    &self.gui_data,
                    px,
                    py,
                );
                let formatted: Vec<Value> = hits
                    .into_iter()
                    .map(|h| {
                        let kind_str = match h.kind {
                            PixelHitKind::Sprite => "sprite",
                            PixelHitKind::Glyph => "glyph",
                            PixelHitKind::Placeholder => "placeholder",
                        };
                        let tex_or_text = h
                            .texture_path
                            .or(h.renderer)
                            .unwrap_or_default();
                        json!({
                            "control_path": h.control_path,
                            "kind": kind_str,
                            "layer": h.layer,
                            "rect_logical": h.rect_logical,
                            "texture_or_text": tex_or_text,
                            "color": h.color,
                            "sampled_rgba": h.sampled_rgba,
                            "nineslice": h.nineslice,
                            "bilinear": h.bilinear,
                        })
                    })
                    .collect();
                Ok(json!(formatted))
            }
            "explain_layout" => {
                let sid = req_str(req, "screen_id")?;
                let path = req_str(req, "path")?;
                self.update_visual_tree(sid, false);
                let scr = self
                    .screens
                    .get_mut(sid)
                    .ok_or_else(|| CoreError::ScreenNotFound(sid.to_string()))?;
                let id = scr
                    .tree
                    .get_by_path(path)
                    .ok_or_else(|| CoreError::ControlNotFound(path.to_string()))?;
                let gpos = scr.tree.calculate_global_position(id);
                let c = scr.tree.get(id).unwrap();
                let l = c.layout.as_ref();
                Ok(json!({
                    "anchor_from": l.map(|x| x.anchor_from.as_str()).unwrap_or("center"),
                    "anchor_to": l.map(|x| x.anchor_to.as_str()).unwrap_or("center"),
                    "offset": l.map(|x| [x.offset.x.format_debug(), x.offset.y.format_debug()]),
                    "size_spec": l.map(|x| [x.size.x.format_debug(), x.size.y.format_debug()]),
                    "min_size": c.min_size_solved,
                    "max_size": c.max_size_solved,
                    "solved_pos": c.position,
                    "solved_size": c.size,
                    "global_pos": gpos,
                    "lock_size": c.lock_size_by_modsdk,
                    "lock_pos": c.lock_pos_by_modsdk,
                }))
            }
            "set_cold_texture_audit" => {
                let enabled = req_bool(req, "enabled")?;
                self.set_cold_texture_audit(enabled);
                Ok(json!(enabled))
            }
            "reset_warm_textures" => {
                self.reset_warm_textures();
                Ok(json!(true))
            }
            "take_cold_misses" => Ok(json!(self.take_cold_misses())),
            "get_warm_textures" => Ok(json!(self.get_warm_textures())),
            "hit_test" => {
                let sid = req.get("screen_id").and_then(Value::as_str);
                let is_physical = req
                    .get("is_physical")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let lpos = if let (Some(x), Some(y)) = (
                    req.get("x").and_then(Value::as_f64),
                    req.get("y").and_then(Value::as_f64),
                ) {
                    if is_physical {
                        [
                            (x as f32) * self.gui_data.inv_gui_scale,
                            (y as f32) * self.gui_data.inv_gui_scale,
                        ]
                    } else {
                        [x as f32, y as f32]
                    }
                } else {
                    let px = req_f32(req, "phys_x")?;
                    let py = req_f32(req, "phys_y")?;
                    [
                        px * self.gui_data.inv_gui_scale,
                        py * self.gui_data.inv_gui_scale,
                    ]
                };
                let hit = self.hit_test(lpos, sid)?;
                Ok(json!(hit))
            }
            "get_rendered_rects" => {
                let sid = req.get("screen_id").and_then(Value::as_str);
                let rects = self.get_rendered_rects(sid)?;
                Ok(json!(rects))
            }
            "diff_png" => {
                let ref_path = req_str(req, "ref_png_path")?;
                let actual_path = req.get("actual_png_path").and_then(Value::as_str);
                let montage_out = req.get("montage_out_path").and_then(Value::as_str);
                let threshold = req.get("threshold").and_then(Value::as_u64).unwrap_or(2) as u8;
                let max_clusters = req
                    .get("max_clusters")
                    .and_then(Value::as_u64)
                    .unwrap_or(6) as usize;
                let max_components = req
                    .get("max_components")
                    .and_then(Value::as_u64)
                    .unwrap_or(32) as usize;
                let min_component_area = req
                    .get("min_component_area")
                    .and_then(Value::as_u64)
                    .unwrap_or(4) as u32;
                let use_excluded = req
                    .get("use_excluded_masks")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);

                let ref_fb = Framebuffer::load_png(ref_path)?;
                let actual_fb = if let Some(ap) = actual_path {
                    Framebuffer::load_png(ap)?
                } else if let Some(ref fb) = self.last_framebuffer {
                    fb.clone()
                } else {
                    return Err(CoreError::InvalidArg(
                        "no actual_png_path supplied and no framebuffer has been rendered yet"
                            .to_string(),
                    ));
                };

                let explicit_masks: Option<Vec<ExcludedRect>> = req
                    .get("excluded_masks")
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let explicit_bboxes: Option<Vec<ControlBbox>> = req
                    .get("control_bboxes")
                    .and_then(|v| serde_json::from_value(v.clone()).ok());

                let excluded = if !use_excluded {
                    &[][..]
                } else if let Some(ref m) = explicit_masks {
                    m.as_slice()
                } else {
                    self.last_excluded_masks.as_slice()
                };
                let bboxes = match explicit_bboxes {
                    Some(ref b) => b.as_slice(),
                    None => self.last_bboxes.as_slice(),
                };
                let cfg = DiffConfig {
                    channel_threshold: threshold,
                    max_clusters,
                    max_components,
                    min_component_area,
                    montage_top_k: max_clusters,
                    ..DiffConfig::default()
                };
                let report = compute_diff(&actual_fb, &ref_fb, excluded, bboxes, &cfg)?;

                let saved_montage = if let Some(mpath) = montage_out {
                    let montage_fb = render_diff_montage(&actual_fb, &ref_fb, &report, &cfg)?;
                    let p = Path::new(mpath);
                    if let Some(parent) = p.parent() {
                        if !parent.as_os_str().is_empty() {
                            let _ = fs::create_dir_all(parent);
                        }
                    }
                    montage_fb.save_png(p)?;
                    Some(mpath.to_string())
                } else {
                    None
                };

                Ok(json!({
                    "global": report.global,
                    "worst_controls": report.control_stats,
                    "clusters": report.clusters,
                    "components": report.components,
                    "excluded_masks": report.excluded_masks,
                    "threshold": report.threshold,
                    "montage_path": saved_montage,
                }))
            }
            other => Err(CoreError::UnknownOp(other.to_string())),
        }
    }
}

fn collect_pack_pngs_and_jsons(
    pack_root: &Path,
    cur_dir: &Path,
    out_pngs: &mut Vec<(String, PathBuf, u64)>,
    out_jsons: &mut HashSet<String>,
) {
    let Ok(rd) = fs::read_dir(cur_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            collect_pack_pngs_and_jsons(pack_root, &path, out_pngs, out_jsons);
        } else if ft.is_file() {
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if ext.eq_ignore_ascii_case("png") {
                if let Ok(rel) = path.strip_prefix(pack_root) {
                    let norm = rel.to_string_lossy().replace('\\', "/");
                    let trimmed = norm.trim_start_matches('/');
                    let logical_key = trimmed[..trimmed.len().saturating_sub(4)].to_string();
                    if !logical_key.is_empty() {
                        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                        out_pngs.push((logical_key, path, len));
                    }
                }
            } else if ext.eq_ignore_ascii_case("json") {
                if let Ok(rel) = path.strip_prefix(pack_root) {
                    let norm = rel.to_string_lossy().replace('\\', "/");
                    let trimmed = norm.trim_start_matches('/');
                    let logical_key = trimmed[..trimmed.len().saturating_sub(5)].to_string();
                    if !logical_key.is_empty() {
                        out_jsons.insert(logical_key);
                    }
                }
            }
        }
    }
}

fn resolve_sidecar_fast(
    packs: &[PathBuf],
    start_pack_idx: usize,
    logical_key: &str,
    same_pack_json: Option<&Path>,
    known_json_keys: &HashSet<String>,
) -> Option<TextureSidecar> {
    if let Some(p) = same_pack_json {
        if let Ok(Some(parsed)) = parse_texture_sidecar(p) {
            return Some(parsed);
        }
    }
    // Only probe lower-priority packs when a `.json` with this logical key was observed
    // (or when multiple packs are stacked and the key wasn't walked across lower packs).
    if packs.len() <= start_pack_idx + 1 || !known_json_keys.contains(logical_key) {
        return None;
    }
    let sidecar_rel = format!("{}.json", logical_key);
    for pack in packs.get(start_pack_idx + 1..)? {
        let mut candidate = pack.clone();
        for seg in sidecar_rel.split('/') {
            if !seg.is_empty() && seg != "." {
                candidate.push(seg);
            }
        }
        if candidate.is_file() {
            if let Ok(Some(parsed)) = parse_texture_sidecar(&candidate) {
                return Some(parsed);
            }
        }
    }
    None
}

fn compute_gui_data(phys_w: u32, phys_h: u32, gui_scale: Option<f32>, platform: i32) -> GuiData {
    match gui_scale {
        Some(s) if s.is_finite() && s > 0.0 => GuiData::new(phys_w, phys_h, s),
        _ => {
            if platform == 0 {
                GuiData::auto_desktop(phys_w, phys_h, 0)
            } else {
                GuiData::auto_mobile(phys_w, phys_h, 326.0, 0)
            }
        }
    }
}

fn dump_control_json(tree: &VisualTree, id: ControlId) -> Value {
    let Some(c) = tree.get(id) else {
        return Value::Null;
    };
    let children: Vec<Value> = c
        .children
        .iter()
        .map(|&cid| dump_control_json(tree, cid))
        .collect();
    let mut obj = serde_json::Map::new();
    obj.insert("path".to_string(), json!(tree.get_path(id)));
    obj.insert("name".to_string(), json!(c.name));
    obj.insert("type".to_string(), json!(c.control_type));
    obj.insert("pos".to_string(), json!(c.position));
    obj.insert("global_pos".to_string(), json!(c.cached_global_pos));
    obj.insert("size".to_string(), json!(c.size));
    obj.insert("visible".to_string(), json!(c.visible_self));
    obj.insert("visible_tree".to_string(), json!(c.is_effectively_visible()));
    obj.insert("enabled".to_string(), json!(c.is_effectively_enabled()));
    obj.insert("alpha".to_string(), json!(c.alpha));
    obj.insert("layer".to_string(), json!(c.layer));
    obj.insert("clips_children".to_string(), json!(c.clips_children));
    obj.insert("lock_size".to_string(), json!(c.lock_size_by_modsdk));
    obj.insert("lock_pos".to_string(), json!(c.lock_pos_by_modsdk));
    if let Some(ref tc) = c.text {
        obj.insert("text".to_string(), json!(tc.resolved_text));
    }
    if let Some(ref sp) = c.sprite {
        obj.insert("texture".to_string(), json!(sp.texture));
    }
    obj.insert("children".to_string(), Value::Array(children));
    Value::Object(obj)
}

// ============================================================================
// JSON Request Argument Extractors
// ============================================================================

fn req_str<'a>(req: &'a Value, key: &str) -> Result<&'a str, CoreError> {
    req.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing string field '{}'", key)))
}

fn req_bool(req: &Value, key: &str) -> Result<bool, CoreError> {
    req.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing bool field '{}'", key)))
}

fn req_i32(req: &Value, key: &str) -> Result<i32, CoreError> {
    req.get(key)
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing i32 field '{}'", key)))
}

fn req_u32(req: &Value, key: &str) -> Result<u32, CoreError> {
    req.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing u32 field '{}'", key)))
}

fn req_f32(req: &Value, key: &str) -> Result<f32, CoreError> {
    req.get(key)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing f32 field '{}'", key)))
}

fn req_vec2(req: &Value, key: &str) -> Result<[f32; 2], CoreError> {
    let arr = req
        .get(key)
        .and_then(Value::as_array)
        .filter(|a| a.len() >= 2)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing [f32; 2] field '{}'", key)))?;
    Ok([
        arr[0].as_f64().unwrap_or(0.0) as f32,
        arr[1].as_f64().unwrap_or(0.0) as f32,
    ])
}

fn req_rgb3(req: &Value, key: &str) -> Result<[f32; 3], CoreError> {
    let arr = req
        .get(key)
        .and_then(Value::as_array)
        .filter(|a| a.len() >= 3)
        .ok_or_else(|| CoreError::InvalidArg(format!("missing [f32; 3] field '{}'", key)))?;
    Ok([
        arr[0].as_f64().unwrap_or(1.0) as f32,
        arr[1].as_f64().unwrap_or(1.0) as f32,
        arr[2].as_f64().unwrap_or(1.0) as f32,
    ])
}
