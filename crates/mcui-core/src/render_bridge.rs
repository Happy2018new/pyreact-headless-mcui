//! Bridges live `VisualTree`s into `mcui_render::DisplayList`, `ControlBbox`es,
//! `ExcludedRect`s, and zero-allocation binary `MUDL` GPU display lists in exact
//! Bedrock NetEase 3.11 paint order (`spec_04` §2–§6).

use std::collections::HashMap;

use mcui_font::{Color, FontEngine, GlyphPixels, PositionedGlyph, TextLayoutParams};
use mcui_json::{ResourcePackStack, TextureSidecar};
use mcui_render::{
    apply_clip, emit_glyph_gpu_quad, emit_placeholder_gpu_quads, emit_sprite_gpu_quads,
    encode_mudl_quads, normalize_texture_key, ClipDirection, ColdTextureAuditState, ControlBbox,
    DisplayList, GlyphAtlas, GlyphQuadCmd, GpuQuad, GuiData, NineSliceMode, PlaceholderDrawCmd,
    SpriteDrawCmd, SpriteMaterial, StaticAtlas, TextureId, TextureStore,
};
use serde::{Deserialize, Serialize};

use crate::control::{CachedTextLayout, ControlId, SpriteComponent, TextComponent, VisualTree};

/// Cached resolved texture lookup result.
#[derive(Debug, Clone)]
pub struct CachedTextureEntry {
    pub texture_id: TextureId,
    pub sidecar: Option<TextureSidecar>,
    pub dims: [u32; 2],
}

/// Texture lookup cache backed by `ResourcePackStack` and `TextureStore`.
#[derive(Debug, Default)]
pub struct TextureCache {
    by_logical_path: HashMap<String, Option<CachedTextureEntry>>,
}

impl TextureCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.by_logical_path.clear();
    }

    pub fn contains(&self, logical_path: &str) -> bool {
        self.by_logical_path.contains_key(logical_path)
    }

    pub fn insert_prewarmed(&mut self, logical_key: String, entry: CachedTextureEntry) {
        if !logical_key.ends_with(".png") {
            self.by_logical_path
                .insert(format!("{}.png", logical_key), Some(entry.clone()));
        }
        self.by_logical_path.insert(logical_key, Some(entry));
    }

    pub fn resolve_and_load(
        &mut self,
        logical_path: &str,
        packs: &ResourcePackStack,
        store: &mut TextureStore,
    ) -> Option<&CachedTextureEntry> {
        if logical_path.is_empty() {
            return None;
        }
        if !self.by_logical_path.contains_key(logical_path) {
            // Check normalized extensionless key first so prewarmed textures hit in 0 ms
            // regardless of leading slashes, backslashes, or `.png` suffixes.
            let norm = logical_path.replace('\\', "/");
            let trimmed = norm.trim_start_matches('/');
            let lower = trimmed.to_ascii_lowercase();
            let base = if lower.ends_with(".png")
                || lower.ends_with(".tga")
                || lower.ends_with(".jpg")
            {
                &trimmed[..trimmed.len() - 4]
            } else if lower.ends_with(".jpeg") {
                &trimmed[..trimmed.len() - 5]
            } else {
                trimmed
            };
            if let Some(existing) = self.by_logical_path.get(base).cloned() {
                self.by_logical_path
                    .insert(logical_path.to_string(), existing);
                return self.by_logical_path.get(logical_path).and_then(Option::as_ref);
            }

            let loaded = packs.resolve_texture(logical_path).and_then(|res| {
                let id = store.get_or_load(&res.image_path).ok()?;
                let dims = store
                    .get(id)
                    .map(|img| [img.width, img.height])
                    .unwrap_or([0, 0]);
                Some(CachedTextureEntry {
                    texture_id: id,
                    sidecar: res.sidecar,
                    dims,
                })
            });
            self.by_logical_path.insert(logical_path.to_string(), loaded);
        }
        self.by_logical_path.get(logical_path).and_then(Option::as_ref)
    }
}

/// Output summary from building a frame's `DisplayList`.
#[derive(Debug, Clone, Default)]
pub struct BuildDisplayListStats {
    pub sprite_cmds: usize,
    pub glyph_cmds: usize,
    pub placeholder_cmds: usize,
}

#[derive(Debug, Clone)]
struct CollectedItem {
    screen_idx: usize,
    effective_layer: i32,
    dfs_order: usize,
    control_id: ControlId,
    control_uid: u64,
    control_path: String,
    gpos: [f32; 2],
    size: [f32; 2],
    parent_prop_alpha: f32,
    scissor: Option<[f32; 4]>,
}

/// Lightweight `Copy` render item for zero-allocation binary `MUDL` export.
#[derive(Debug, Clone, Copy)]
struct ExportItem {
    effective_layer: i32,
    dfs_order: usize,
    control_id: ControlId,
    gpos: [f32; 2],
    size: [f32; 2],
    parent_prop_alpha: f32,
    scissor: Option<[f32; 4]>,
}

/// Intersect two logical `[x, y, w, h]` scissor rectangles.
#[inline]
fn intersect_rect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

/// Compute effective sprite alpha matching NetEase Bedrock 3.11 (`ScreenRenderBatch::_addSprite`
/// `0x14163e3aa` + `SpriteComponent::render` `0x1471a8aff`, `0x1471a8b91`, `0x14b9bccaa`):
/// - Culled if `ctrl_alpha * parent_prop_alpha < f32::EPSILON` (`1.1920929e-7`).
/// - NetEase `is_new_nine_slice` (`oldNineSlice`) fast-path (when `clip_direction == None` or
///   `clip_ratio == 0.0`) calls `sub_14B9BC330` and flushes directly with `ctrl_alpha`
///   (`owner->mAlpha`), ignoring `parent_prop_alpha` even when `ctrl_alpha == 1.0`.
///   (Note: in real NetEase 3.11, `sub_14B9BC330` also calls `flushImages` mid-batch, which can
///   overwrite alpha of earlier sprites sharing the exact same `(layer, texture, color, alpha, clip)`
///   batch; callers should keep `oldNineSlice` on a distinct layer/texture from regular sprites.)
/// - Standard sprites (and clipped `is_new_nine_slice` sprites) use `ctrl_alpha * parent_prop_alpha`.
#[inline]
fn sprite_effective_alpha(sp: &SpriteComponent, ctrl_alpha: f32, parent_prop_alpha: f32) -> f32 {
    let propagated_a = ctrl_alpha * parent_prop_alpha;
    if propagated_a < f32::EPSILON {
        return 0.0;
    }
    let base_a = if sp.is_new_nine_slice
        && (sp.clip_direction == ClipDirection::None || sp.clip_ratio == 0.0_f32)
    {
        ctrl_alpha
    } else {
        propagated_a
    };
    (sp.color[3] * base_a).clamp(0.0, 1.0)
}

/// Exact Bedrock control-level clip culling (`sub_749B2D0`, `0x749b2d0`).
#[inline]
fn is_culled_by_scissor(gpos: [f32; 2], size: [f32; 2], scissor: [f32; 4]) -> bool {
    if scissor[2] < 1.0_f32 || scissor[3] < 1.0_f32 {
        return true;
    }
    let clip_min_x = scissor[0].round() as i32;
    let clip_min_y = scissor[1].round() as i32;
    let clip_w = scissor[2].round() as i32;
    let clip_h = scissor[3].round() as i32;
    if clip_w * clip_h == 0 {
        return false;
    }
    let clip_max_x = clip_min_x + clip_w;
    let clip_max_y = clip_min_y + clip_h;

    let ctrl_min_x = gpos[0].round() as i32;
    let ctrl_min_y = gpos[1].round() as i32;
    let ctrl_max_x = ctrl_min_x + (size[0].round() as i32);
    let ctrl_max_y = ctrl_min_y + (size[1].round() as i32);

    ctrl_min_x > clip_max_x
        || ctrl_min_y > clip_max_y
        || clip_min_x > ctrl_max_x
        || clip_min_y > ctrl_max_y
}

fn logical_rect_to_phys_bbox(
    gpos: [f32; 2],
    size: [f32; 2],
    scissor: Option<[f32; 4]>,
    gui_data: &GuiData,
) -> Option<[u32; 4]> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let gs = gui_data.gui_scale;
    let mut x0 = ((gpos[0] * gs - 0.5_f32).ceil() as i32).clamp(0, gui_data.phys_w as i32);
    let mut y0 = ((gpos[1] * gs - 0.5_f32).ceil() as i32).clamp(0, gui_data.phys_h as i32);
    let mut x1 =
        (((gpos[0] + size[0]) * gs - 0.5_f32).ceil() as i32).clamp(0, gui_data.phys_w as i32);
    let mut y1 =
        (((gpos[1] + size[1]) * gs - 0.5_f32).ceil() as i32).clamp(0, gui_data.phys_h as i32);
    if let Some(sc) = scissor {
        let [sx0, sy0, sx1, sy1] = gui_data.scissor_to_phys_bounds(sc)?;
        x0 = x0.max(sx0);
        y0 = y0.max(sy0);
        x1 = x1.min(sx1);
        y1 = y1.min(sy1);
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

/// Resolve or refresh the cached `Vec<PositionedGlyph>` on a `TextComponent`.
fn layout_text_cached<'a>(
    tc: &'a mut TextComponent,
    rect: [f32; 4],
    base_color: Color,
    gui_scale: f32,
    fe: &FontEngine,
) -> &'a [PositionedGlyph] {
    let text_str = if !tc.wrapped_text.is_empty() {
        tc.wrapped_text.as_str()
    } else {
        tc.resolved_text.as_str()
    };
    let rect_bits = [
        rect[0].to_bits(),
        rect[1].to_bits(),
        rect[2].to_bits(),
        rect[3].to_bits(),
    ];
    let gui_scale_bits = gui_scale.to_bits();
    let font_scale_bits = tc.font_scale_factor.to_bits();
    let line_padding_bits = tc.line_padding.to_bits();
    let color_bits = [
        base_color.r.to_bits(),
        base_color.g.to_bits(),
        base_color.b.to_bits(),
        base_color.a.to_bits(),
    ];
    let shadow_offset_bits = [tc.shadow_offset[0].to_bits(), tc.shadow_offset[1].to_bits()];

    let cache_hit = tc.layout_cache.0.as_ref().is_some_and(|c| {
        c.rect_bits == rect_bits
            && c.gui_scale_bits == gui_scale_bits
            && c.font_scale_bits == font_scale_bits
            && c.line_padding_bits == line_padding_bits
            && c.color_bits == color_bits
            && c.shadow_offset_bits == shadow_offset_bits
            && c.font_size == tc.font_size
            && c.alignment == tc.alignment
            && c.shadow == tc.shadow
            && c.show_color_symbol == tc.show_color_symbol
            && c.font_type == tc.font_type
            && c.backup_font_type == tc.backup_font_type
            && c.text_snapshot == text_str
    });

    if !cache_hit {
        let params = TextLayoutParams {
            font_name: &tc.font_type,
            backup_font_name: tc.backup_font_type.as_deref(),
            text: text_str,
            rect,
            font_size: tc.font_size,
            font_scale_factor: tc.font_scale_factor,
            line_padding: tc.line_padding,
            alignment: tc.alignment,
            base_color,
            reset_color: Color::TRANSPARENT,
            shadow: tc.shadow,
            shadow_offset: tc.shadow_offset,
            show_color_symbol: tc.show_color_symbol,
            gui_scale,
        };
        let layout = fe.layout_glyphs(&params);
        tc.layout_cache.0 = Some(CachedTextLayout {
            rect_bits,
            gui_scale_bits,
            font_scale_bits,
            line_padding_bits,
            color_bits,
            shadow_offset_bits,
            font_size: tc.font_size,
            alignment: tc.alignment,
            shadow: tc.shadow,
            show_color_symbol: tc.show_color_symbol,
            font_type: tc.font_type.clone(),
            backup_font_type: tc.backup_font_type.clone(),
            text_snapshot: text_str.to_string(),
            glyphs: layout.glyphs,
        });
    }

    tc.layout_cache
        .0
        .as_ref()
        .map(|c| c.glyphs.as_slice())
        .unwrap_or(&[])
}

/// Build a complete `DisplayList` and per-control `ControlBbox` list from ordered visible screens.
#[allow(clippy::too_many_arguments)]
pub fn build_display_list(
    screens: &mut [&mut VisualTree],
    packs: &ResourcePackStack,
    texture_cache: &mut TextureCache,
    textures: &mut TextureStore,
    font_engine: Option<&FontEngine>,
    gui_data: &GuiData,
    draw_placeholders: bool,
    mut cold_audit: Option<&mut ColdTextureAuditState>,
) -> (DisplayList, Vec<ControlBbox>, BuildDisplayListStats) {
    let mut display_list = DisplayList::new();
    let mut bboxes = Vec::new();
    let mut stats = BuildDisplayListStats::default();

    if let Some(audit) = cold_audit.as_deref_mut() {
        audit.begin_frame();
    }

    for (screen_idx, tree) in screens.iter_mut().enumerate() {
        if !tree.visible {
            continue;
        }
        tree.flush_dirty_global_positions();

        let mut items: Vec<CollectedItem> = Vec::new();
        let mut dfs_order = 0usize;

        // Iterative pre-order DFS propagating (layer, propagated_alpha, scissor)
        struct Frame {
            id: ControlId,
            parent_layer: i32,
            parent_prop_alpha: f32,
            inherited_scissor: Option<[f32; 4]>,
        }

        let mut stack = vec![Frame {
            id: tree.root,
            parent_layer: 0,
            parent_prop_alpha: 1.0_f32,
            inherited_scissor: None,
        }];

        while let Some(frame) = stack.pop() {
            let Some(c) = tree.get(frame.id) else {
                continue;
            };
            if !c.visible_self {
                continue;
            }
            let eff_layer = frame.parent_layer.saturating_add(c.layer);
            let eff_scissor = if c.allow_clipping {
                frame.inherited_scissor
            } else {
                None
            };
            let gpos = c.cached_global_pos;
            let size = c.size;
            let ctrl_path = tree.get_path(frame.id);

            if let Some(rect_phys) = logical_rect_to_phys_bbox(gpos, size, eff_scissor, gui_data) {
                bboxes.push(ControlBbox {
                    control_id: c.uid,
                    control_path: ctrl_path.clone(),
                    rect_phys,
                });
            }

            let is_renderable =
                c.sprite.is_some() || c.text.is_some() || c.custom_render.is_some();
            if is_renderable {
                items.push(CollectedItem {
                    screen_idx,
                    effective_layer: eff_layer,
                    dfs_order,
                    control_id: frame.id,
                    control_uid: c.uid,
                    control_path: ctrl_path,
                    gpos,
                    size,
                    parent_prop_alpha: frame.parent_prop_alpha,
                    scissor: eff_scissor,
                });
            }
            dfs_order += 1;

            let child_prop_alpha = if c.propagate_alpha {
                frame.parent_prop_alpha * c.alpha
            } else {
                frame.parent_prop_alpha
            };
            let child_scissor = if c.clips_children {
                let my_clip = [
                    gpos[0] + c.clip_offset[0],
                    gpos[1] + c.clip_offset[1],
                    size[0],
                    size[1],
                ];
                match eff_scissor {
                    Some(prev) => Some(intersect_rect(prev, my_clip)),
                    None => Some(my_clip),
                }
            } else {
                eff_scissor
            };

            for &ch in c.children.iter().rev() {
                stack.push(Frame {
                    id: ch,
                    parent_layer: eff_layer,
                    parent_prop_alpha: child_prop_alpha,
                    inherited_scissor: child_scissor,
                });
            }
        }

        // Exact Bedrock paint order: ascending `(effective_layer, dfs_order)`
        items.sort_by(|a, b| {
            a.screen_idx
                .cmp(&b.screen_idx)
                .then_with(|| a.effective_layer.cmp(&b.effective_layer))
                .then_with(|| a.dfs_order.cmp(&b.dfs_order))
        });

        for item in items {
            if let Some(sc) = item.scissor {
                if is_culled_by_scissor(item.gpos, item.size, sc) {
                    continue;
                }
            }

            // 1. SpriteComponent
            let sprite_opt = tree
                .get(item.control_id)
                .and_then(|c| c.sprite.clone().map(|sp| (sp, c.alpha)));
            if let Some((sp, ctrl_alpha)) = sprite_opt {
                let eff_alpha = sprite_effective_alpha(&sp, ctrl_alpha, item.parent_prop_alpha);
                if eff_alpha > 0.0 && item.size[0] > 0.0 && item.size[1] > 0.0 {
                    let cached = texture_cache
                        .resolve_and_load(&sp.texture, packs, textures)
                        .cloned();

                    // Update cached texture dimensions on SpriteComponent for flip_book
                    if let Some(ref entry) = cached {
                        if let Some(s_mut) = tree
                            .get_mut(item.control_id)
                            .and_then(|c| c.sprite.as_mut())
                        {
                            s_mut.loaded_tex_dims = entry.dims;
                        }
                    }

                    // If texture string is non-empty and missing on disk, allow `white_bg` fallback to solid white;
                    // skip truly missing non-white textures (preventing unintended solid boxes).
                    let (tex_id, skip_missing) = match (&cached, sp.texture.as_str()) {
                        (Some(e), _) => (Some(e.texture_id), false),
                        (None, "") => (None, false),
                        (None, p) if p.ends_with("white_bg") || p.ends_with("White") => {
                            (None, false)
                        }
                        (None, _) => (None, true),
                    };

                    if !skip_missing {
                        let clipped_out = sp.clip_direction != ClipDirection::None
                            && sp.clip_ratio >= 1.0_f32;
                        let cold_skipped = if !clipped_out && !sp.texture.is_empty() {
                            if let Some(audit) = cold_audit.as_deref_mut() {
                                !audit.check_sprite_texture(&sp.texture)
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if cold_skipped {
                            continue;
                        }

                        let sidecar = cached.as_ref().and_then(|e| e.sidecar.as_ref());
                        let nineslice = if sp.is_new_nine_slice {
                            NineSliceMode::NetEaseOld {
                                top: sp.nine_slice_top,
                                bottom: sp.nine_slice_bottom,
                                left: sp.nine_slice_left,
                                right: sp.nine_slice_right,
                            }
                        } else if sp.has_explicit_nineslice {
                            NineSliceMode::Bedrock {
                                slices_ltrb: sp.nineslice_size,
                                base_size: sidecar.and_then(|s| s.base_size),
                                tiled: sidecar.is_some_and(|s| s.tiled),
                            }
                        } else if let Some(sc) = sidecar {
                            if let Some(slices) = sc.nineslice_size {
                                NineSliceMode::Bedrock {
                                    slices_ltrb: slices,
                                    base_size: sc.base_size,
                                    tiled: sc.tiled,
                                }
                            } else {
                                NineSliceMode::None
                            }
                        } else {
                            NineSliceMode::None
                        };

                        let cmd = SpriteDrawCmd {
                            control_id: item.control_uid,
                            control_path: item.control_path.clone(),
                            layer: item.effective_layer,
                            pos: item.gpos,
                            size: item.size,
                            texture_id: tex_id,
                            uv: sp.uv,
                            uv_size: sp.uv_size,
                            color: [sp.color[0], sp.color[1], sp.color[2], eff_alpha],
                            material: SpriteMaterial::from_flags(sp.grayscale, sp.bilinear),
                            nineslice,
                            clip_direction: sp.clip_direction,
                            clip_ratio: sp.clip_ratio,
                            clip_pixelperfect: sp.clip_pixelperfect,
                            fill: sp.fill,
                            keep_ratio: sp.keep_ratio,
                            tiled: sp.tiled,
                            tiled_scale: sp.tiled_scale,
                            pixel_perfect: sp.pixel_perfect,
                            color_corrected: sp.color_corrected,
                            rotate_angle_deg: sp.rotate_angle,
                            rotate_pivot: sp.rotate_pivot,
                            scissor: item.scissor,
                        };
                        display_list.push_sprite(cmd);
                        stats.sprite_cmds += 1;
                    }
                }
            }

            // 2. CustomRenderComponent (`ItemRenderer`, `PaperDoll`, etc.)
            let custom_opt = tree
                .get(item.control_id)
                .and_then(|c| c.custom_render.as_ref().map(|cr| cr.renderer.clone()));
            if let Some(renderer) = custom_opt {
                if item.size[0] > 0.0 && item.size[1] > 0.0 {
                    let ph = PlaceholderDrawCmd {
                        control_id: item.control_uid,
                        control_path: item.control_path.clone(),
                        layer: item.effective_layer,
                        renderer,
                        pos: item.gpos,
                        size: item.size,
                        scissor: item.scissor,
                        debug_tint: if draw_placeholders {
                            Some([0.2, 0.75, 0.95, 0.35])
                        } else {
                            None
                        },
                    };
                    display_list.push_placeholder(ph);
                    stats.placeholder_cmds += 1;
                }
            }

            // 3. TextComponent (`spec_04` §6.2)
            if let Some(fe) = font_engine {
                if let Some(c) = tree.get_mut(item.control_id) {
                    let ctrl_alpha = c.alpha;
                    let is_enabled = c.is_effectively_enabled();
                    if let Some(tc) = c.text.as_mut() {
                        let has_text = !tc.wrapped_text.is_empty() || !tc.resolved_text.is_empty();
                        if has_text {
                            let base_color = if is_enabled {
                                Color::new(
                                    tc.color[0],
                                    tc.color[1],
                                    tc.color[2],
                                    (tc.color[3] * ctrl_alpha * item.parent_prop_alpha)
                                        .clamp(0.0, 1.0),
                                )
                            } else {
                                Color::new(
                                    tc.locked_color[0],
                                    tc.locked_color[1],
                                    tc.locked_color[2],
                                    (tc.locked_color[3]
                                        * tc.locked_alpha
                                        * item.parent_prop_alpha)
                                        .clamp(0.0, 1.0),
                                )
                            };

                            if base_color.a > 0.0 {
                                let rect = [
                                    item.gpos[0],
                                    item.gpos[1],
                                    item.gpos[0] + item.size[0],
                                    item.gpos[1] + item.size[1],
                                ];
                                let glyphs = layout_text_cached(
                                    tc,
                                    rect,
                                    base_color,
                                    gui_data.gui_scale,
                                    fe,
                                );
                                for pg in glyphs {
                                    if pg.bitmap.width == 0 || pg.bitmap.height == 0 {
                                        continue;
                                    }
                                    let (is_rgba, pixels) = match &pg.bitmap.pixels {
                                        GlyphPixels::Alpha8(v) => (false, v.clone()),
                                        GlyphPixels::Rgba8(v) => (true, v.clone()),
                                    };
                                    let cmd = GlyphQuadCmd {
                                        control_id: item.control_uid,
                                        control_path: item.control_path.clone(),
                                        layer: item.effective_layer,
                                        pos: [pg.x, pg.y],
                                        size: [pg.w, pg.h],
                                        italic_shear_px: pg.italic_shear_x,
                                        color: [pg.color.r, pg.color.g, pg.color.b, pg.color.a],
                                        glyph_w: pg.bitmap.width,
                                        glyph_h: pg.bitmap.height,
                                        is_rgba,
                                        pixels,
                                        bilinear: !pg.nearest_filter,
                                        local_uv: pg.bitmap.local_uv,
                                        scissor: item.scissor,
                                    };
                                    display_list.push_glyph(cmd);
                                    stats.glyph_cmds += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(audit) = cold_audit.as_deref_mut() {
        audit.end_frame();
    }

    (display_list, bboxes, stats)
}

/// One visible rendered draw-command rect in logical GUI units for Algorithm A5
/// ("所见即所点" hitbox parity).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedRectEntry {
    pub path: String,
    pub kind: String,
    pub rect: [f32; 4],
    pub clip: Option<[f32; 4]>,
    pub texture: String,
    pub alpha: f32,
    pub layer: i32,
}

#[inline]
fn is_transparent_texture_key(norm: &str) -> bool {
    norm == "transparent" || norm.ends_with("/transparent")
}

#[inline]
fn rect_has_visible_clip_intersection(rect: [f32; 4], clip: Option<[f32; 4]>) -> bool {
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        return false;
    }
    let Some(sc) = clip else {
        return true;
    };
    let inter = intersect_rect(rect, sc);
    inter[2] > 0.0 && inter[3] > 0.0
}

/// Walk the exact visible rendered draw commands (post-layout, post-visibility, post-clipping,
/// `alpha > 0.0005`, skipping empty/transparent images) and return logical-GUI-unit rects.
pub fn collect_rendered_rects(
    screens: &mut [&mut VisualTree],
    packs: &ResourcePackStack,
    texture_cache: &mut TextureCache,
    textures: &mut TextureStore,
) -> Vec<RenderedRectEntry> {
    const MIN_VISIBLE_ALPHA: f32 = 0.0005_f32;
    let mut out = Vec::new();

    for (screen_idx, tree) in screens.iter_mut().enumerate() {
        if !tree.visible {
            continue;
        }
        tree.flush_dirty_global_positions();

        let mut items: Vec<CollectedItem> = Vec::new();
        let mut dfs_order = 0usize;

        struct Frame {
            id: ControlId,
            parent_layer: i32,
            parent_prop_alpha: f32,
            inherited_scissor: Option<[f32; 4]>,
        }

        let mut stack = vec![Frame {
            id: tree.root,
            parent_layer: 0,
            parent_prop_alpha: 1.0_f32,
            inherited_scissor: None,
        }];

        while let Some(frame) = stack.pop() {
            let Some(c) = tree.get(frame.id) else {
                continue;
            };
            if !c.visible_self {
                continue;
            }
            let eff_layer = frame.parent_layer.saturating_add(c.layer);
            let eff_scissor = if c.allow_clipping {
                frame.inherited_scissor
            } else {
                None
            };
            let gpos = c.cached_global_pos;
            let size = c.size;

            let is_renderable =
                c.sprite.is_some() || c.text.is_some() || c.custom_render.is_some();
            if is_renderable {
                items.push(CollectedItem {
                    screen_idx,
                    effective_layer: eff_layer,
                    dfs_order,
                    control_id: frame.id,
                    control_uid: c.uid,
                    control_path: tree.get_path(frame.id),
                    gpos,
                    size,
                    parent_prop_alpha: frame.parent_prop_alpha,
                    scissor: eff_scissor,
                });
            }
            dfs_order += 1;

            let child_prop_alpha = if c.propagate_alpha {
                frame.parent_prop_alpha * c.alpha
            } else {
                frame.parent_prop_alpha
            };
            let child_scissor = if c.clips_children {
                let my_clip = [
                    gpos[0] + c.clip_offset[0],
                    gpos[1] + c.clip_offset[1],
                    size[0],
                    size[1],
                ];
                match eff_scissor {
                    Some(prev) => Some(intersect_rect(prev, my_clip)),
                    None => Some(my_clip),
                }
            } else {
                eff_scissor
            };

            for &ch in c.children.iter().rev() {
                stack.push(Frame {
                    id: ch,
                    parent_layer: eff_layer,
                    parent_prop_alpha: child_prop_alpha,
                    inherited_scissor: child_scissor,
                });
            }
        }

        items.sort_by(|a, b| {
            a.screen_idx
                .cmp(&b.screen_idx)
                .then_with(|| a.effective_layer.cmp(&b.effective_layer))
                .then_with(|| a.dfs_order.cmp(&b.dfs_order))
        });

        for item in items {
            if let Some(sc) = item.scissor {
                if is_culled_by_scissor(item.gpos, item.size, sc) {
                    continue;
                }
            }

            // 1. SpriteComponent
            let sprite_opt = tree
                .get(item.control_id)
                .and_then(|c| c.sprite.clone().map(|sp| (sp, c.alpha)));
            if let Some((sp, ctrl_alpha)) = sprite_opt {
                let eff_alpha = sprite_effective_alpha(&sp, ctrl_alpha, item.parent_prop_alpha);
                let clipped_out =
                    sp.clip_direction != ClipDirection::None && sp.clip_ratio >= 1.0_f32;
                if !clipped_out
                    && eff_alpha > MIN_VISIBLE_ALPHA
                    && item.size[0] > 0.0
                    && item.size[1] > 0.0
                {
                    let norm_tex = normalize_texture_key(&sp.texture);
                    if !is_transparent_texture_key(&norm_tex) {
                        let cached = texture_cache
                            .resolve_and_load(&sp.texture, packs, textures)
                            .cloned();
                        let skip_missing = match (&cached, sp.texture.as_str()) {
                            (Some(_), _) => false,
                            (None, "") => false,
                            (None, p) if p.ends_with("white_bg") || p.ends_with("White") => false,
                            (None, _) => true,
                        };
                        let is_uniform_transparent = cached
                            .as_ref()
                            .and_then(|e| textures.get(e.texture_id))
                            .is_some_and(|img| matches!(img.uniform_rgba, Some([_, _, _, 0])));
                        if !skip_missing && !is_uniform_transparent {
                            let mut pos = item.gpos;
                            let mut size = item.size;
                            if sp.clip_direction != ClipDirection::None && sp.clip_ratio > 0.0_f32 {
                                let mut uv = sp.uv.unwrap_or([0.0, 0.0]);
                                let mut uv_sz = sp.uv_size.unwrap_or_else(|| {
                                    cached
                                        .as_ref()
                                        .map(|e| [e.dims[0].max(1) as f32, e.dims[1].max(1) as f32])
                                        .unwrap_or([1.0, 1.0])
                                });
                                apply_clip(
                                    sp.clip_direction,
                                    sp.clip_ratio,
                                    false,
                                    &mut pos,
                                    &mut size,
                                    &mut uv,
                                    &mut uv_sz,
                                );
                            }
                            let rect = [pos[0], pos[1], size[0], size[1]];
                            if rect_has_visible_clip_intersection(rect, item.scissor) {
                                out.push(RenderedRectEntry {
                                    path: item.control_path.clone(),
                                    kind: "sprite".to_string(),
                                    rect,
                                    clip: item.scissor,
                                    texture: norm_tex,
                                    alpha: eff_alpha,
                                    layer: item.effective_layer,
                                });
                            }
                        }
                    }
                }
            }

            // 2. CustomRenderComponent
            let custom_info = tree
                .get(item.control_id)
                .and_then(|c| c.custom_render.as_ref().map(|_| c.alpha));
            if let Some(ctrl_alpha) = custom_info {
                let eff_alpha = (ctrl_alpha * item.parent_prop_alpha).clamp(0.0, 1.0);
                let rect = [item.gpos[0], item.gpos[1], item.size[0], item.size[1]];
                if eff_alpha > MIN_VISIBLE_ALPHA
                    && rect_has_visible_clip_intersection(rect, item.scissor)
                {
                    out.push(RenderedRectEntry {
                        path: item.control_path.clone(),
                        kind: "custom".to_string(),
                        rect,
                        clip: item.scissor,
                        texture: String::new(),
                        alpha: eff_alpha,
                        layer: item.effective_layer,
                    });
                }
            }

            // 3. TextComponent
            let text_info = tree.get(item.control_id).and_then(|c| {
                let tc = c.text.as_ref()?;
                let txt = if !tc.wrapped_text.is_empty() {
                    tc.wrapped_text.as_str()
                } else {
                    tc.resolved_text.as_str()
                };
                if txt.trim().is_empty() {
                    return None;
                }
                let eff_alpha = if c.is_effectively_enabled() {
                    (tc.color[3] * c.alpha * item.parent_prop_alpha).clamp(0.0, 1.0)
                } else {
                    (tc.locked_color[3] * tc.locked_alpha * item.parent_prop_alpha).clamp(0.0, 1.0)
                };
                Some(eff_alpha)
            });
            if let Some(eff_alpha) = text_info {
                let rect = [item.gpos[0], item.gpos[1], item.size[0], item.size[1]];
                if eff_alpha > MIN_VISIBLE_ALPHA
                    && rect_has_visible_clip_intersection(rect, item.scissor)
                {
                    out.push(RenderedRectEntry {
                        path: item.control_path.clone(),
                        kind: "text".to_string(),
                        rect,
                        clip: item.scissor,
                        texture: String::new(),
                        alpha: eff_alpha,
                        layer: item.effective_layer,
                    });
                }
            }
        }
    }

    out
}

/// Fast zero-allocation direct export from live visible `VisualTree`s into a binary `MUDL` v2
/// GPU display list buffer (skipping `control_path` strings, `ControlBbox`es, `SpriteComponent`
/// clones, `TextComponent` clones, and `GlyphPixels` clones while sharing exact `mcui-render` math).
#[allow(clippy::too_many_arguments)]
pub fn export_screens_to_mudl(
    screens: &mut [&mut VisualTree],
    packs: &ResourcePackStack,
    texture_cache: &mut TextureCache,
    textures: &mut TextureStore,
    font_engine: Option<&FontEngine>,
    gui_data: &GuiData,
    glyph_atlas: &mut GlyphAtlas,
    static_atlas: &mut StaticAtlas,
    draw_placeholders: bool,
    no_text: bool,
    mut cold_audit: Option<&mut ColdTextureAuditState>,
    scratch_quads: &mut Vec<GpuQuad>,
    out_buf: &mut Vec<u8>,
) -> u32 {
    scratch_quads.clear();
    if let Some(audit) = cold_audit.as_deref_mut() {
        audit.begin_frame();
    }

    let mut items: Vec<ExportItem> = Vec::with_capacity(512);
    struct Frame {
        id: ControlId,
        parent_layer: i32,
        parent_prop_alpha: f32,
        inherited_scissor: Option<[f32; 4]>,
    }
    let mut stack: Vec<Frame> = Vec::with_capacity(128);

    for tree in screens.iter_mut() {
        if !tree.visible {
            continue;
        }
        tree.flush_dirty_global_positions();

        items.clear();
        stack.clear();
        let mut dfs_order = 0usize;

        stack.push(Frame {
            id: tree.root,
            parent_layer: 0,
            parent_prop_alpha: 1.0_f32,
            inherited_scissor: None,
        });

        while let Some(frame) = stack.pop() {
            let Some(c) = tree.get(frame.id) else {
                continue;
            };
            if !c.visible_self {
                continue;
            }
            let eff_layer = frame.parent_layer.saturating_add(c.layer);
            let eff_scissor = if c.allow_clipping {
                frame.inherited_scissor
            } else {
                None
            };
            let gpos = c.cached_global_pos;
            let size = c.size;

            let is_renderable = c.sprite.is_some()
                || (!no_text && c.text.is_some())
                || (draw_placeholders && c.custom_render.is_some());
            if is_renderable {
                items.push(ExportItem {
                    effective_layer: eff_layer,
                    dfs_order,
                    control_id: frame.id,
                    gpos,
                    size,
                    parent_prop_alpha: frame.parent_prop_alpha,
                    scissor: eff_scissor,
                });
            }
            dfs_order += 1;

            let child_prop_alpha = if c.propagate_alpha {
                frame.parent_prop_alpha * c.alpha
            } else {
                frame.parent_prop_alpha
            };
            let child_scissor = if c.clips_children {
                let my_clip = [
                    gpos[0] + c.clip_offset[0],
                    gpos[1] + c.clip_offset[1],
                    size[0],
                    size[1],
                ];
                match eff_scissor {
                    Some(prev) => Some(intersect_rect(prev, my_clip)),
                    None => Some(my_clip),
                }
            } else {
                eff_scissor
            };

            for &ch in c.children.iter().rev() {
                stack.push(Frame {
                    id: ch,
                    parent_layer: eff_layer,
                    parent_prop_alpha: child_prop_alpha,
                    inherited_scissor: child_scissor,
                });
            }
        }

        items.sort_by(|a, b| {
            a.effective_layer
                .cmp(&b.effective_layer)
                .then_with(|| a.dfs_order.cmp(&b.dfs_order))
        });

        for item in &items {
            if let Some(sc) = item.scissor {
                if is_culled_by_scissor(item.gpos, item.size, sc) {
                    continue;
                }
            }

            // 1. SpriteComponent (zero-clone borrow)
            let mut loaded_dims_update: Option<[u32; 2]> = None;
            if let Some(c) = tree.get(item.control_id) {
                if let Some(sp) = c.sprite.as_ref() {
                    let eff_alpha = sprite_effective_alpha(sp, c.alpha, item.parent_prop_alpha);
                    if eff_alpha > 0.0 && item.size[0] > 0.0 && item.size[1] > 0.0 {
                        let cached = texture_cache.resolve_and_load(&sp.texture, packs, textures);
                        if let Some(entry) = cached {
                            if sp.loaded_tex_dims != entry.dims {
                                loaded_dims_update = Some(entry.dims);
                            }
                        }

                        let (tex_id, skip_missing) = match (cached, sp.texture.as_str()) {
                            (Some(e), _) => (Some(e.texture_id), false),
                            (None, "") => (None, false),
                            (None, p) if p.ends_with("white_bg") || p.ends_with("White") => {
                                (None, false)
                            }
                            (None, _) => (None, true),
                        };

                        if !skip_missing {
                            let clipped_out = sp.clip_direction != ClipDirection::None
                                && sp.clip_ratio >= 1.0_f32;
                            let cold_skipped = if !clipped_out && !sp.texture.is_empty() {
                                if let Some(audit) = cold_audit.as_deref_mut() {
                                    !audit.check_sprite_texture(&sp.texture)
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            if !cold_skipped {
                                let sidecar = cached.and_then(|e| e.sidecar.as_ref());
                                let nineslice = if sp.is_new_nine_slice {
                                    NineSliceMode::NetEaseOld {
                                        top: sp.nine_slice_top,
                                        bottom: sp.nine_slice_bottom,
                                        left: sp.nine_slice_left,
                                        right: sp.nine_slice_right,
                                    }
                                } else if sp.has_explicit_nineslice {
                                    NineSliceMode::Bedrock {
                                        slices_ltrb: sp.nineslice_size,
                                        base_size: sidecar.and_then(|s| s.base_size),
                                        tiled: sidecar.is_some_and(|s| s.tiled),
                                    }
                                } else if let Some(sc) = sidecar {
                                    if let Some(slices) = sc.nineslice_size {
                                        NineSliceMode::Bedrock {
                                            slices_ltrb: slices,
                                            base_size: sc.base_size,
                                            tiled: sc.tiled,
                                        }
                                    } else {
                                        NineSliceMode::None
                                    }
                                } else {
                                    NineSliceMode::None
                                };

                                let cmd = SpriteDrawCmd {
                                    control_id: c.uid,
                                    control_path: String::new(),
                                    layer: item.effective_layer,
                                    pos: item.gpos,
                                    size: item.size,
                                    texture_id: tex_id,
                                    uv: sp.uv,
                                    uv_size: sp.uv_size,
                                    color: [sp.color[0], sp.color[1], sp.color[2], eff_alpha],
                                    material: SpriteMaterial::from_flags(sp.grayscale, sp.bilinear),
                                    nineslice,
                                    clip_direction: sp.clip_direction,
                                    clip_ratio: sp.clip_ratio,
                                    clip_pixelperfect: sp.clip_pixelperfect,
                                    fill: sp.fill,
                                    keep_ratio: sp.keep_ratio,
                                    tiled: sp.tiled,
                                    tiled_scale: sp.tiled_scale,
                                    pixel_perfect: sp.pixel_perfect,
                                    color_corrected: sp.color_corrected,
                                    rotate_angle_deg: sp.rotate_angle,
                                    rotate_pivot: sp.rotate_pivot,
                                    scissor: item.scissor,
                                };
                                emit_sprite_gpu_quads(
                                    &cmd,
                                    [1.0, 1.0, 1.0, 1.0],
                                    1.0,
                                    item.scissor,
                                    textures,
                                    gui_data,
                                    static_atlas,
                                    scratch_quads,
                                );
                            }
                        }
                    }
                }
            }
            if let Some(dims) = loaded_dims_update {
                if let Some(sp) = tree
                    .get_mut(item.control_id)
                    .and_then(|c| c.sprite.as_mut())
                {
                    sp.loaded_tex_dims = dims;
                }
            }

            // 2. CustomRenderComponent placeholder
            if draw_placeholders {
                let has_custom = tree
                    .get(item.control_id)
                    .is_some_and(|c| c.custom_render.is_some());
                if has_custom && item.size[0] > 0.0 && item.size[1] > 0.0 {
                    let ph = PlaceholderDrawCmd {
                        control_id: 0,
                        control_path: String::new(),
                        layer: item.effective_layer,
                        renderer: String::new(),
                        pos: item.gpos,
                        size: item.size,
                        scissor: item.scissor,
                        debug_tint: Some([0.2, 0.75, 0.95, 0.35]),
                    };
                    emit_placeholder_gpu_quads(&ph, item.scissor, gui_data, scratch_quads);
                }
            }

            // 3. TextComponent (cached layout + zero-clone glyph pixel reference into GlyphAtlas)
            if !no_text {
                if let Some(fe) = font_engine {
                    if let Some(c) = tree.get_mut(item.control_id) {
                        let ctrl_alpha = c.alpha;
                        let is_enabled = c.is_effectively_enabled();
                        if let Some(tc) = c.text.as_mut() {
                            let has_text =
                                !tc.wrapped_text.is_empty() || !tc.resolved_text.is_empty();
                            if has_text {
                                let base_color = if is_enabled {
                                    Color::new(
                                        tc.color[0],
                                        tc.color[1],
                                        tc.color[2],
                                        (tc.color[3] * ctrl_alpha * item.parent_prop_alpha)
                                            .clamp(0.0, 1.0),
                                    )
                                } else {
                                    Color::new(
                                        tc.locked_color[0],
                                        tc.locked_color[1],
                                        tc.locked_color[2],
                                        (tc.locked_color[3]
                                            * tc.locked_alpha
                                            * item.parent_prop_alpha)
                                            .clamp(0.0, 1.0),
                                    )
                                };

                                if base_color.a > 0.0 {
                                    let rect = [
                                        item.gpos[0],
                                        item.gpos[1],
                                        item.gpos[0] + item.size[0],
                                        item.gpos[1] + item.size[1],
                                    ];
                                    let glyphs = layout_text_cached(
                                        tc,
                                        rect,
                                        base_color,
                                        gui_data.gui_scale,
                                        fe,
                                    );
                                    for pg in glyphs {
                                        if pg.bitmap.width == 0 || pg.bitmap.height == 0 {
                                            continue;
                                        }
                                        let (is_rgba, pix_slice): (bool, &[u8]) =
                                            match &pg.bitmap.pixels {
                                                GlyphPixels::Alpha8(v) => (false, v.as_slice()),
                                                GlyphPixels::Rgba8(v) => (true, v.as_slice()),
                                            };
                                        emit_glyph_gpu_quad(
                                            [pg.x, pg.y],
                                            [pg.w, pg.h],
                                            [pg.color.r, pg.color.g, pg.color.b, pg.color.a],
                                            pg.bitmap.width,
                                            pg.bitmap.height,
                                            is_rgba,
                                            pix_slice,
                                            !pg.nearest_filter,
                                            pg.bitmap.local_uv,
                                            item.scissor,
                                            item.scissor,
                                            gui_data,
                                            glyph_atlas,
                                            scratch_quads,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(audit) = cold_audit.as_deref_mut() {
        audit.end_frame();
    }

    let count = scratch_quads.len() as u32;
    encode_mudl_quads(
        gui_data.phys_w,
        gui_data.phys_h,
        glyph_atlas.generation(),
        static_atlas.generation(),
        scratch_quads,
        out_buf,
    );
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{SpriteComponent, VisualTree};
    use mcui_json::ResourcePackStack;
    use mcui_render::{ClipDirection, TextureStore};

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn sprite_effective_alpha_matches_netease_311_rules() {
        let mut reg = SpriteComponent::default();
        reg.color = [1.0, 1.0, 1.0, 1.0];
        assert!(approx(sprite_effective_alpha(&reg, 1.0, 1.0), 1.0));
        assert!(approx(sprite_effective_alpha(&reg, 1.0, 0.35), 0.35));
        assert!(approx(sprite_effective_alpha(&reg, 0.8, 0.35), 0.28));
        assert!(approx(sprite_effective_alpha(&reg, 0.35, 1.0), 0.35));
        assert!(approx(sprite_effective_alpha(&reg, 1.0, 0.0), 0.0));

        // NetEase oldNineSlice (`is_new_nine_slice`) ignores `parent_prop_alpha` when unclipped,
        // EVEN when `ctrl_alpha == 1.0`, unless `ctrl_alpha * parent_prop_alpha < f32::EPSILON`.
        let mut old9 = SpriteComponent::default();
        old9.color = [1.0, 1.0, 1.0, 1.0];
        old9.is_new_nine_slice = true;
        assert!(approx(sprite_effective_alpha(&old9, 1.0, 0.35), 1.0));
        assert!(approx(sprite_effective_alpha(&old9, 0.8, 0.35), 0.8));
        assert!(approx(sprite_effective_alpha(&old9, 0.35, 1.0), 0.35));
        assert!(approx(sprite_effective_alpha(&old9, 1.0, 0.0), 0.0));

        // When sprite clip ratio is active, `SpriteComponent::render` falls through to vanilla
        // nine-slice path (`0x1471a8c96`), which respects `parent_prop_alpha`.
        old9.clip_direction = ClipDirection::Left;
        old9.clip_ratio = 0.25;
        assert!(approx(sprite_effective_alpha(&old9, 1.0, 0.35), 0.35));
        assert!(approx(sprite_effective_alpha(&old9, 0.8, 0.35), 0.28));
    }

    #[test]
    fn visual_tree_property_propagation_collect_rendered_rects() {
        let mut tree = VisualTree::new_empty("test_screen", [640.0, 360.0]);
        let root = tree.root;
        let proto = tree.get(root).unwrap().clone();

        let add_panel = |tree: &mut VisualTree,
                         parent: ControlId,
                         name: &str,
                         prop_alpha: bool,
                         alpha: f32,
                         visible: bool|
         -> ControlId {
            let mut c = proto.clone();
            c.name = name.to_string();
            c.control_type = "panel".to_string();
            c.parent = Some(parent);
            c.children.clear();
            c.propagate_alpha = prop_alpha;
            c.alpha = alpha;
            c.visible_self = visible;
            c.size = [100.0, 40.0];
            c.cached_global_pos = [0.0, 0.0];
            let id = tree.alloc_node(c);
            tree.get_mut(parent).unwrap().children.push(id);
            id
        };
        let add_img = |tree: &mut VisualTree,
                       parent: ControlId,
                       name: &str,
                       alpha: f32,
                       old9: bool|
         -> ControlId {
            let mut c = proto.clone();
            c.name = name.to_string();
            c.control_type = "image".to_string();
            c.parent = Some(parent);
            c.children.clear();
            c.alpha = alpha;
            c.size = [20.0, 20.0];
            c.cached_global_pos = [0.0, 0.0];
            let mut sp = SpriteComponent::default();
            sp.texture = "textures/ui/white_bg".to_string();
            sp.is_new_nine_slice = old9;
            c.sprite = Some(sp);
            let id = tree.alloc_node(c);
            tree.get_mut(parent).unwrap().children.push(id);
            id
        };

        // P1: propagate_alpha=false panel (alpha=0.35) -> child img stays 1.0
        let p1 = add_panel(&mut tree, root, "p1", false, 0.35, true);
        add_img(&mut tree, p1, "p1_img", 1.0, false);

        // P2: propagate_alpha=true panel (alpha=0.35) -> regular img (0.35), old9 (1.0),
        //     grandchild inside propagate_alpha=false intermediate panel (still 0.35!)
        let p2 = add_panel(&mut tree, root, "p2", true, 0.35, true);
        add_img(&mut tree, p2, "p2_img", 1.0, false);
        add_img(&mut tree, p2, "p2_old9", 1.0, true);
        let p2_mid = add_panel(&mut tree, p2, "p2_mid", false, 1.0, true);
        add_img(&mut tree, p2_mid, "p2_grand", 0.8, false);

        // P4: invisible panel hides child
        let p4 = add_panel(&mut tree, root, "p4", false, 1.0, false);
        add_img(&mut tree, p4, "p4_img", 1.0, false);

        let packs = ResourcePackStack::new(Vec::new());
        let mut tex_cache = TextureCache::new();
        let mut tex_store = TextureStore::new();
        let rects = collect_rendered_rects(&mut [&mut tree], &packs, &mut tex_cache, &mut tex_store);
        let by_path: HashMap<&str, f32> = rects
            .iter()
            .map(|r| (r.path.as_str(), r.alpha))
            .collect();

        assert!(approx(by_path["/p1/p1_img"], 1.0));
        assert!(approx(by_path["/p2/p2_img"], 0.35));
        assert!(approx(by_path["/p2/p2_old9"], 1.0));
        assert!(approx(by_path["/p2/p2_mid/p2_grand"], 0.28));
        assert!(!by_path.contains_key("/p4/p4_img"));
    }
}
