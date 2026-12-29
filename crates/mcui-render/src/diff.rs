//! Built-in anti-blindspot image diff engine and pure-Rust 1:1 / 4× zoom diagnostic montage renderer.
//!
//! Designed so a small localized UI defect (even a 1-pixel or single-button error in a 1280×720 frame)
//! is NEVER hidden behind a tiny whole-frame average:
//! - Global metrics (`MAE`, `RMSE`, `max_channel_delta`, `mismatch_pixels`, `mismatch_ratio`)
//! - Per-control bounding-box worst-case metrics sorted worst-first
//! - 4-connected BFS error cluster extraction (ignoring `excluded_masks`)
//! - Pure-Rust diagnostic PNG montage: `Reference | Headless | Amplified AbsDiff` overview strip +
//!   Top-K worst error clusters / controls rendered as 4× nearest-neighbor zoomed crops
//!   (`Ref 4x | Actual 4x | Diff 4x`) with crisp 1px dividers and built-in bitmap labels.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::display_list::ExcludedRect;
use crate::error::RenderError;
use crate::rasterizer::Framebuffer;

/// Physical bounding box of a UI control for per-control anti-blindspot diffing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlBbox {
    /// Control runtime ID.
    pub control_id: u64,
    /// Full UI tree path (e.g. `"/root/panel/play_button"`).
    pub control_path: String,
    /// Physical pixel rectangle `[x, y, w, h]`.
    pub rect_phys: [u32; 4],
}

/// Configuration knobs for [`compute_diff`] and [`render_diff_montage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffConfig {
    /// Pixels whose max channel absolute delta is strictly greater than `channel_threshold`
    /// count as mismatched (`max_ch_delta > channel_threshold`).
    pub channel_threshold: u8,
    /// Include the alpha channel in channel delta / MAE / RMSE calculations.
    pub include_alpha: bool,
    /// Maximum number of 4-connected error clusters kept in `DiffReport::clusters` (worst-first).
    pub max_clusters: usize,
    /// Maximum number of 8-connected mismatch components kept in `DiffReport::components`
    /// (sorted by `area` descending; default `32`).
    pub max_components: usize,
    /// Minimum pixel area for a connected component to be included in `DiffReport::components`
    /// (default `4`).
    pub min_component_area: u32,
    /// Number of worst clusters/controls rendered as 4× zoomed crop rows in the montage PNG.
    pub montage_top_k: usize,
    /// Integer nearest-neighbor zoom factor for crop panels (default `4`).
    pub montage_zoom: u32,
    /// Padding in physical pixels added around each cluster bbox before cropping (default `8`).
    pub montage_crop_pad: u32,
    /// Maximum source crop width/height in physical pixels per zoomed panel (default `64`).
    pub montage_max_crop_side: u32,
    /// Amplification multiplier for the visual abs-diff panel (default `4`).
    pub diff_amplification: u8,
    /// Optional cap on overview panel width (downscales overview strip cleanly if set;
    /// `None` renders overview panels at exact 1:1 resolution).
    pub overview_max_panel_width: Option<u32>,
}

impl Default for DiffConfig {
    fn default() -> Self {
        Self {
            channel_threshold: 2,
            include_alpha: true,
            max_clusters: 64,
            max_components: 32,
            min_component_area: 4,
            montage_top_k: 6,
            montage_zoom: 4,
            montage_crop_pad: 8,
            montage_max_crop_side: 64,
            diff_amplification: 4,
            overview_max_panel_width: None,
        }
    }
}

/// Whole-frame diff metrics over all non-excluded pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlobalDiffMetrics {
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    pub excluded_pixels: u64,
    pub evaluated_pixels: u64,
    /// Mean absolute channel error in `[0.0, 255.0]` channel units.
    pub mean_abs_error: f64,
    /// Normalized mean absolute channel error in `[0.0, 1.0]`.
    pub mean_abs_error_norm: f64,
    /// Root mean square channel error in `[0.0, 255.0]` channel units.
    pub rmse: f64,
    /// Maximum single-channel absolute delta across all evaluated pixels (`0..=255`).
    pub max_channel_delta: u8,
    /// Number of evaluated pixels with `max_ch_delta > threshold`.
    pub mismatch_pixels: u64,
    /// `mismatch_pixels / evaluated_pixels` (or `0.0` if `evaluated_pixels == 0`).
    pub mismatch_ratio: f64,
}

/// Per-control worst-case error summary inside a control's physical bounding box.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlDiffStat {
    pub control_id: u64,
    pub control_path: String,
    /// Physical bbox `[x, y, w, h]`.
    pub rect_phys: [u32; 4],
    pub evaluated_pixels: u64,
    pub mismatch_pixels: u64,
    pub mismatch_ratio: f64,
    pub max_delta: u8,
    /// Mean absolute channel error inside this control's bbox (`0.0..=255.0`).
    pub mean_abs_error: f64,
    /// RMSE inside this control's bbox (`0.0..=255.0`).
    pub rmse: f64,
}

/// A 4-connected island of mismatched pixels (excluding `excluded_masks`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorCluster {
    /// Deterministic rank index (`0` = worst).
    pub id: usize,
    /// Tight physical bounding box `[x, y, w, h]`.
    pub bbox: [u32; 4],
    /// Number of mismatched pixels in this connected component.
    pub pixel_count: u64,
    /// Peak channel delta within this cluster.
    pub max_delta: u8,
    /// Mean per-pixel max channel delta within this cluster.
    pub mean_delta: f64,
    /// Deduplicated, sorted list of control paths overlapping `bbox`.
    pub overlapping_controls: Vec<String>,
}

/// An 8-connected component of mismatched non-excluded pixels (`max_channel_delta > threshold`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffComponent {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub area: u32,
    pub max_delta: u8,
    pub mean_delta: f32,
    pub control_path: Option<String>,
}

/// Full structured diff report returned by [`compute_diff`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffReport {
    pub global: GlobalDiffMetrics,
    /// Per-control stats sorted worst-first (`max_delta` desc, `mean_abs_error` desc).
    pub control_stats: Vec<ControlDiffStat>,
    /// 4-connected mismatch clusters sorted worst-first (`max_delta` desc, `pixel_count` desc).
    pub clusters: Vec<ErrorCluster>,
    /// 8-connected mismatch components (`area >= min_component_area`) sorted by `area` descending.
    pub components: Vec<DiffComponent>,
    /// Exclusion masks that were honored during evaluation.
    pub excluded_masks: Vec<ExcludedRect>,
    /// Mismatch threshold used (`max_ch_delta > threshold`).
    pub threshold: u8,
}

#[inline]
fn point_in_rect(px: u32, py: u32, r: [u32; 4]) -> bool {
    r[2] > 0
        && r[3] > 0
        && px >= r[0]
        && px < r[0].saturating_add(r[2])
        && py >= r[1]
        && py < r[1].saturating_add(r[3])
}

#[inline]
fn find_topmost_control(control_bboxes: &[ControlBbox], px: u32, py: u32) -> Option<String> {
    control_bboxes
        .iter()
        .rev()
        .find(|cb| point_in_rect(px, py, cb.rect_phys))
        .map(|cb| cb.control_path.clone())
}

#[inline]
fn rects_overlap(a: [u32; 4], b: [u32; 4]) -> bool {
    if a[2] == 0 || a[3] == 0 || b[2] == 0 || b[3] == 0 {
        return false;
    }
    let ax1 = a[0].saturating_add(a[2]);
    let ay1 = a[1].saturating_add(a[3]);
    let bx1 = b[0].saturating_add(b[2]);
    let by1 = b[1].saturating_add(b[3]);
    a[0] < bx1 && b[0] < ax1 && a[1] < by1 && b[1] < ay1
}

#[inline]
fn channel_deltas(a: &[u8], r: &[u8], include_alpha: bool) -> (u8, u32, u64) {
    let dr = a[0].abs_diff(r[0]);
    let dg = a[1].abs_diff(r[1]);
    let db = a[2].abs_diff(r[2]);
    if include_alpha {
        let da = a[3].abs_diff(r[3]);
        let max_d = dr.max(dg).max(db).max(da);
        let sum_abs = (dr as u32) + (dg as u32) + (db as u32) + (da as u32);
        let sum_sq = (dr as u64) * (dr as u64)
            + (dg as u64) * (dg as u64)
            + (db as u64) * (db as u64)
            + (da as u64) * (da as u64);
        (max_d, sum_abs, sum_sq)
    } else {
        let max_d = dr.max(dg).max(db);
        let sum_abs = (dr as u32) + (dg as u32) + (db as u32);
        let sum_sq =
            (dr as u64) * (dr as u64) + (dg as u64) * (dg as u64) + (db as u64) * (db as u64);
        (max_d, sum_abs, sum_sq)
    }
}

fn build_exclusion_mask(width: u32, height: u32, excluded_masks: &[ExcludedRect]) -> Vec<u8> {
    let total = (width as usize).saturating_mul(height as usize);
    let mut mask = vec![0u8; total];
    let w_usize = width as usize;
    for rect in excluded_masks {
        let x0 = rect.x0().min(width);
        let y0 = rect.y0().min(height);
        let x1 = rect.x1().min(width);
        let y1 = rect.y1().min(height);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        for y in y0..y1 {
            let row = (y as usize) * w_usize;
            for x in x0..x1 {
                mask[row + (x as usize)] = 1;
            }
        }
    }
    mask
}

/// Compute global metrics, per-control worst-case bbox metrics, and 4-connected BFS error clusters.
pub fn compute_diff(
    actual: &Framebuffer,
    reference: &Framebuffer,
    excluded_masks: &[ExcludedRect],
    control_bboxes: &[ControlBbox],
    config: &DiffConfig,
) -> Result<DiffReport, RenderError> {
    if actual.width != reference.width || actual.height != reference.height {
        return Err(RenderError::DimensionMismatch {
            actual_w: actual.width,
            actual_h: actual.height,
            ref_w: reference.width,
            ref_h: reference.height,
        });
    }

    let w = actual.width;
    let h = actual.height;
    let total_usize = (w as usize).saturating_mul(h as usize);
    let channels_per_pixel: f64 = if config.include_alpha { 4.0 } else { 3.0 };

    let excluded = build_exclusion_mask(w, h, excluded_masks);
    let mut max_deltas = vec![0u8; total_usize];

    let mut excluded_pixels: u64 = 0;
    let mut evaluated_pixels: u64 = 0;
    let mut mismatch_pixels: u64 = 0;
    let mut max_channel_delta: u8 = 0;
    let mut global_sum_abs: u64 = 0;
    let mut global_sum_sq: u64 = 0;

    for idx in 0..total_usize {
        if excluded[idx] != 0 {
            excluded_pixels += 1;
            continue;
        }
        let off = idx * 4;
        let (max_d, sum_abs, sum_sq) = channel_deltas(
            &actual.pixels[off..off + 4],
            &reference.pixels[off..off + 4],
            config.include_alpha,
        );
        max_deltas[idx] = max_d;
        evaluated_pixels += 1;
        global_sum_abs += sum_abs as u64;
        global_sum_sq += sum_sq;
        if max_d > max_channel_delta {
            max_channel_delta = max_d;
        }
        if max_d > config.channel_threshold {
            mismatch_pixels += 1;
        }
    }

    let (mean_abs_error, rmse, mismatch_ratio) = if evaluated_pixels > 0 {
        let denom = (evaluated_pixels as f64) * channels_per_pixel;
        (
            (global_sum_abs as f64) / denom,
            ((global_sum_sq as f64) / denom).sqrt(),
            (mismatch_pixels as f64) / (evaluated_pixels as f64),
        )
    } else {
        (0.0, 0.0, 0.0)
    };

    let global = GlobalDiffMetrics {
        width: w,
        height: h,
        total_pixels: total_usize as u64,
        excluded_pixels,
        evaluated_pixels,
        mean_abs_error,
        mean_abs_error_norm: mean_abs_error / 255.0,
        rmse,
        max_channel_delta,
        mismatch_pixels,
        mismatch_ratio,
    };

    // Per-control worst-case bbox metrics
    let w_usize = w as usize;
    let mut control_stats = Vec::with_capacity(control_bboxes.len());
    for cb in control_bboxes {
        let x0 = cb.rect_phys[0].min(w);
        let y0 = cb.rect_phys[1].min(h);
        let x1 = cb.rect_phys[0].saturating_add(cb.rect_phys[2]).min(w);
        let y1 = cb.rect_phys[1].saturating_add(cb.rect_phys[3]).min(h);

        let mut c_eval: u64 = 0;
        let mut c_mis: u64 = 0;
        let mut c_max: u8 = 0;
        let mut c_sum_abs: u64 = 0;
        let mut c_sum_sq: u64 = 0;

        if x1 > x0 && y1 > y0 {
            for y in y0..y1 {
                let row = (y as usize) * w_usize;
                for x in x0..x1 {
                    let idx = row + (x as usize);
                    if excluded[idx] != 0 {
                        continue;
                    }
                    let off = idx * 4;
                    let (max_d, sum_abs, sum_sq) = channel_deltas(
                        &actual.pixels[off..off + 4],
                        &reference.pixels[off..off + 4],
                        config.include_alpha,
                    );
                    c_eval += 1;
                    c_sum_abs += sum_abs as u64;
                    c_sum_sq += sum_sq;
                    if max_d > c_max {
                        c_max = max_d;
                    }
                    if max_d > config.channel_threshold {
                        c_mis += 1;
                    }
                }
            }
        }

        let (c_mae, c_rmse, c_ratio) = if c_eval > 0 {
            let denom = (c_eval as f64) * channels_per_pixel;
            (
                (c_sum_abs as f64) / denom,
                ((c_sum_sq as f64) / denom).sqrt(),
                (c_mis as f64) / (c_eval as f64),
            )
        } else {
            (0.0, 0.0, 0.0)
        };

        control_stats.push(ControlDiffStat {
            control_id: cb.control_id,
            control_path: cb.control_path.clone(),
            rect_phys: cb.rect_phys,
            evaluated_pixels: c_eval,
            mismatch_pixels: c_mis,
            mismatch_ratio: c_ratio,
            max_delta: c_max,
            mean_abs_error: c_mae,
            rmse: c_rmse,
        });
    }

    // Sort worst-first: max_delta desc, mean_abs_error desc, mismatch_pixels desc, path asc.
    control_stats.sort_by(|a, b| {
        b.max_delta
            .cmp(&a.max_delta)
            .then_with(|| b.mean_abs_error.total_cmp(&a.mean_abs_error))
            .then_with(|| b.mismatch_pixels.cmp(&a.mismatch_pixels))
            .then_with(|| a.control_path.cmp(&b.control_path))
    });

    // 4-connected BFS error cluster extraction
    let mut visited = vec![0u8; total_usize];
    let mut queue: VecDeque<(u32, u32)> = VecDeque::new();
    let mut clusters: Vec<ErrorCluster> = Vec::new();

    for sy in 0..h {
        let srow = (sy as usize) * w_usize;
        for sx in 0..w {
            let sidx = srow + (sx as usize);
            if visited[sidx] != 0
                || excluded[sidx] != 0
                || max_deltas[sidx] <= config.channel_threshold
            {
                continue;
            }

            visited[sidx] = 1;
            queue.clear();
            queue.push_back((sx, sy));

            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut count: u64 = 0;
            let mut peak_d: u8 = 0;
            let mut sum_d: u64 = 0;

            while let Some((x, y)) = queue.pop_front() {
                let idx = (y as usize) * w_usize + (x as usize);
                let d = max_deltas[idx];
                count += 1;
                sum_d += d as u64;
                if d > peak_d {
                    peak_d = d;
                }
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }

                // 4-connected neighbors: left, right, up, down
                if x > 0 {
                    let nx = x - 1;
                    let nidx = idx - 1;
                    if visited[nidx] == 0
                        && excluded[nidx] == 0
                        && max_deltas[nidx] > config.channel_threshold
                    {
                        visited[nidx] = 1;
                        queue.push_back((nx, y));
                    }
                }
                if x + 1 < w {
                    let nx = x + 1;
                    let nidx = idx + 1;
                    if visited[nidx] == 0
                        && excluded[nidx] == 0
                        && max_deltas[nidx] > config.channel_threshold
                    {
                        visited[nidx] = 1;
                        queue.push_back((nx, y));
                    }
                }
                if y > 0 {
                    let ny = y - 1;
                    let nidx = idx - w_usize;
                    if visited[nidx] == 0
                        && excluded[nidx] == 0
                        && max_deltas[nidx] > config.channel_threshold
                    {
                        visited[nidx] = 1;
                        queue.push_back((x, ny));
                    }
                }
                if y + 1 < h {
                    let ny = y + 1;
                    let nidx = idx + w_usize;
                    if visited[nidx] == 0
                        && excluded[nidx] == 0
                        && max_deltas[nidx] > config.channel_threshold
                    {
                        visited[nidx] = 1;
                        queue.push_back((x, ny));
                    }
                }
            }

            let bbox = [min_x, min_y, max_x - min_x + 1, max_y - min_y + 1];
            let mut overlapping: Vec<String> = control_bboxes
                .iter()
                .filter(|cb| rects_overlap(bbox, cb.rect_phys))
                .map(|cb| cb.control_path.clone())
                .collect();
            overlapping.sort();
            overlapping.dedup();

            clusters.push(ErrorCluster {
                id: 0,
                bbox,
                pixel_count: count,
                max_delta: peak_d,
                mean_delta: (sum_d as f64) / (count as f64),
                overlapping_controls: overlapping,
            });
        }
    }

    // Sort clusters worst-first: max_delta desc, pixel_count desc, mean_delta desc, bbox asc.
    clusters.sort_by(|a, b| {
        b.max_delta
            .cmp(&a.max_delta)
            .then_with(|| b.pixel_count.cmp(&a.pixel_count))
            .then_with(|| b.mean_delta.total_cmp(&a.mean_delta))
            .then_with(|| a.bbox.cmp(&b.bbox))
    });
    if config.max_clusters > 0 && clusters.len() > config.max_clusters {
        clusters.truncate(config.max_clusters);
    }
    for (i, c) in clusters.iter_mut().enumerate() {
        c.id = i;
    }

    // Fast 8-connected component clustering over all mismatched non-excluded pixels.
    let mut visited8 = vec![0u8; total_usize];
    let mut stack8: Vec<(u32, u32)> = Vec::new();
    let mut components: Vec<DiffComponent> = Vec::new();

    for sy in 0..h {
        let srow = (sy as usize) * w_usize;
        for sx in 0..w {
            let sidx = srow + (sx as usize);
            if visited8[sidx] != 0
                || excluded[sidx] != 0
                || max_deltas[sidx] <= config.channel_threshold
            {
                continue;
            }

            visited8[sidx] = 1;
            stack8.clear();
            stack8.push((sx, sy));

            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut area: u32 = 0;
            let mut peak_d: u8 = 0;
            let mut sum_d: u64 = 0;

            while let Some((x, y)) = stack8.pop() {
                let idx = (y as usize) * w_usize + (x as usize);
                let d = max_deltas[idx];
                area = area.saturating_add(1);
                sum_d += d as u64;
                if d > peak_d {
                    peak_d = d;
                }
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }

                let y_lo = y.saturating_sub(1);
                let y_hi = (y + 1).min(h - 1);
                let x_lo = x.saturating_sub(1);
                let x_hi = (x + 1).min(w - 1);
                for ny in y_lo..=y_hi {
                    let nrow = (ny as usize) * w_usize;
                    for nx in x_lo..=x_hi {
                        if nx == x && ny == y {
                            continue;
                        }
                        let nidx = nrow + (nx as usize);
                        if visited8[nidx] == 0
                            && excluded[nidx] == 0
                            && max_deltas[nidx] > config.channel_threshold
                        {
                            visited8[nidx] = 1;
                            stack8.push((nx, ny));
                        }
                    }
                }
            }

            if area < config.min_component_area {
                continue;
            }
            let comp_w = max_x - min_x + 1;
            let comp_h = max_y - min_y + 1;
            let cx = min_x + comp_w / 2;
            let cy = min_y + comp_h / 2;
            let control_path = find_topmost_control(control_bboxes, cx, cy)
                .or_else(|| find_topmost_control(control_bboxes, sx, sy));

            components.push(DiffComponent {
                x: min_x,
                y: min_y,
                w: comp_w,
                h: comp_h,
                area,
                max_delta: peak_d,
                mean_delta: ((sum_d as f64) / (area as f64)) as f32,
                control_path,
            });
        }
    }

    components.sort_by(|a, b| {
        b.area
            .cmp(&a.area)
            .then_with(|| b.max_delta.cmp(&a.max_delta))
            .then_with(|| a.y.cmp(&b.y))
            .then_with(|| a.x.cmp(&b.x))
    });
    if config.max_components > 0 && components.len() > config.max_components {
        components.truncate(config.max_components);
    }

    Ok(DiffReport {
        global,
        control_stats,
        clusters,
        components,
        excluded_masks: excluded_masks.to_vec(),
        threshold: config.channel_threshold,
    })
}

/// Compute visual amplified abs-diff pixel at `(x, y)` (with magenta tint on excluded mask pixels).
#[inline]
fn diff_visual_pixel(
    actual: &Framebuffer,
    reference: &Framebuffer,
    excluded: &[u8],
    x: u32,
    y: u32,
    amp: u8,
) -> [u8; 4] {
    let idx = (y as usize) * (actual.width as usize) + (x as usize);
    let a = actual.get_pixel(x, y);
    let r = reference.get_pixel(x, y);
    if excluded[idx] != 0 {
        // Distinct magenta-tinted diagnostic fill for excluded 3D/custom regions
        let luma = ((r[0] as u16 * 30 + r[1] as u16 * 59 + r[2] as u16 * 11) / 200) as u8;
        return [180u8.saturating_add(luma / 2), luma / 2, 180u8.saturating_add(luma / 2), 255];
    }
    let m = (amp.max(1)) as u16;
    let dr = ((a[0].abs_diff(r[0]) as u16) * m).min(255) as u8;
    let dg = ((a[1].abs_diff(r[1]) as u16) * m).min(255) as u8;
    let db = ((a[2].abs_diff(r[2]) as u16) * m).min(255) as u8;
    let da = ((a[3].abs_diff(r[3]) as u16) * m).min(255) as u8;
    // If RGB matched identically but alpha differed, tint blue+red so alpha bugs stay visible.
    if dr == 0 && dg == 0 && db == 0 && da > 0 {
        [da, 0, da, 255]
    } else {
        [dr, dg, db, 255]
    }
}

/// Draw a 1px solid rectangle outline `[x, y, w, h]` clipped to the framebuffer.
fn draw_rect_outline(fb: &mut Framebuffer, x: u32, y: u32, w: u32, h: u32, rgba: [u8; 4]) {
    if w == 0 || h == 0 || fb.width == 0 || fb.height == 0 {
        return;
    }
    let x1 = x.saturating_add(w - 1).min(fb.width - 1);
    let y1 = y.saturating_add(h - 1).min(fb.height - 1);
    let x0 = x.min(fb.width - 1);
    let y0 = y.min(fb.height - 1);
    for px in x0..=x1 {
        fb.set_pixel(px, y0, rgba);
        fb.set_pixel(px, y1, rgba);
    }
    for py in y0..=y1 {
        fb.set_pixel(x0, py, rgba);
        fb.set_pixel(x1, py, rgba);
    }
}

/// Minimal deterministic 5×7 ASCII bitmap glyph rows for montage captions (zero external deps).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        _ => [0x00; 7],
    }
}

fn draw_label(fb: &mut Framebuffer, mut x: u32, y: u32, text: &str, rgba: [u8; 4]) {
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (bits & (1 << (4 - rx))) != 0 {
                    fb.set_pixel(x + rx, y + (ry as u32), rgba);
                }
            }
        }
        x = x.saturating_add(6);
        if x >= fb.width {
            break;
        }
    }
}

struct CropRoi {
    label: String,
    focus_bbox: [u32; 4],
    crop_x0: u32,
    crop_y0: u32,
    crop_w: u32,
    crop_h: u32,
}

fn compute_crop_roi(
    frame_w: u32,
    frame_h: u32,
    bbox: [u32; 4],
    label: String,
    pad: u32,
    max_side: u32,
) -> Option<CropRoi> {
    if frame_w == 0 || frame_h == 0 || bbox[2] == 0 || bbox[3] == 0 {
        return None;
    }
    let cap = max_side.max(4);
    let desired_w = bbox[2].saturating_add(pad.saturating_mul(2)).min(cap).min(frame_w);
    let desired_h = bbox[3].saturating_add(pad.saturating_mul(2)).min(cap).min(frame_h);

    let cx = bbox[0].saturating_add(bbox[2] / 2);
    let cy = bbox[1].saturating_add(bbox[3] / 2);

    let half_w = desired_w / 2;
    let half_h = desired_h / 2;
    let mut x0 = cx.saturating_sub(half_w);
    let mut y0 = cy.saturating_sub(half_h);
    if x0 + desired_w > frame_w {
        x0 = frame_w.saturating_sub(desired_w);
    }
    if y0 + desired_h > frame_h {
        y0 = frame_h.saturating_sub(desired_h);
    }

    Some(CropRoi {
        label,
        focus_bbox: bbox,
        crop_x0: x0,
        crop_y0: y0,
        crop_w: desired_w.max(1),
        crop_h: desired_h.max(1),
    })
}

/// Render a pure-Rust diagnostic diff montage PNG as a [`Framebuffer`]:
///
/// - **Top overview strip**: `Reference | Headless | Amplified AbsDiff (xN + magenta mask tint)`
///   with highlighted cluster boxes.
/// - **Bottom zoom rows**: Top-K worst error clusters (or worst mismatching controls) rendered as
///   `zoom`× (default `4`×) nearest-neighbor crops side-by-side (`Ref 4x | Actual 4x | Diff 4x`)
///   with crisp 1px border dividers and bitmap headers.
pub fn render_diff_montage(
    actual: &Framebuffer,
    reference: &Framebuffer,
    report: &DiffReport,
    config: &DiffConfig,
) -> Result<Framebuffer, RenderError> {
    if actual.width != reference.width || actual.height != reference.height {
        return Err(RenderError::DimensionMismatch {
            actual_w: actual.width,
            actual_h: actual.height,
            ref_w: reference.width,
            ref_h: reference.height,
        });
    }

    let w = actual.width;
    let h = actual.height;
    if w == 0 || h == 0 {
        return Ok(Framebuffer::new(1, 1));
    }

    let excluded = build_exclusion_mask(w, h, &report.excluded_masks);
    let zoom = config.montage_zoom.max(1);
    let amp = config.diff_amplification.max(1);

    // Overview panel dimensions (1:1 by default, or uniformly scaled down if configured).
    let (ov_w, ov_h) = match config.overview_max_panel_width {
        Some(max_w) if max_w > 0 && w > max_w => {
            let new_h = ((h as u64) * (max_w as u64) / (w as u64)).max(1) as u32;
            (max_w, new_h)
        }
        _ => (w, h),
    };

    // Select Top-K ROIs: worst error clusters first, supplemented by worst mismatching controls.
    let mut rois: Vec<CropRoi> = Vec::new();
    for cluster in report.clusters.iter().take(config.montage_top_k) {
        let label = format!(
            "#{} D:{} PX:{} ({},{})",
            cluster.id, cluster.max_delta, cluster.pixel_count, cluster.bbox[0], cluster.bbox[1]
        );
        if let Some(roi) = compute_crop_roi(
            w,
            h,
            cluster.bbox,
            label,
            config.montage_crop_pad,
            config.montage_max_crop_side,
        ) {
            rois.push(roi);
        }
    }
    if rois.len() < config.montage_top_k {
        for stat in &report.control_stats {
            if rois.len() >= config.montage_top_k {
                break;
            }
            if stat.max_delta <= report.threshold {
                break;
            }
            let already_covered = rois.iter().any(|r| rects_overlap(r.focus_bbox, stat.rect_phys));
            if already_covered {
                continue;
            }
            let label = format!("CTRL D:{} PX:{}", stat.max_delta, stat.mismatch_pixels);
            if let Some(roi) = compute_crop_roi(
                w,
                h,
                stat.rect_phys,
                label,
                config.montage_crop_pad,
                config.montage_max_crop_side,
            ) {
                rois.push(roi);
            }
        }
    }

    const PAD: u32 = 4;
    const HEADER_H: u32 = 12;
    const BORDER: u32 = 1;
    const BG: [u8; 4] = [24, 24, 28, 255];
    const DIVIDER: [u8; 4] = [110, 110, 120, 255];
    const TEXT_COL: [u8; 4] = [235, 235, 240, 255];
    const HIGHLIGHT: [u8; 4] = [0, 255, 255, 255];

    let overview_row_w = PAD + (ov_w + 2 * BORDER) * 3 + PAD * 2 + PAD;
    let max_crop_row_w = rois
        .iter()
        .map(|r| PAD + (r.crop_w * zoom + 2 * BORDER) * 3 + PAD * 2 + PAD)
        .max()
        .unwrap_or(0);
    let out_w = overview_row_w.max(max_crop_row_w).max(64);

    let mut out_h = PAD + HEADER_H + (ov_h + 2 * BORDER) + PAD;
    for r in &rois {
        out_h += HEADER_H + (r.crop_h * zoom + 2 * BORDER) + PAD;
    }

    let mut out = Framebuffer::with_clear_color(out_w, out_h, BG);

    // 1. Render Top Overview Strip: Reference | Headless | Amplified AbsDiff
    let ov_y = PAD + HEADER_H;
    let ov_panel_stride = ov_w + 2 * BORDER + PAD;
    let ov_x0 = PAD;
    let ov_x1 = ov_x0 + ov_panel_stride;
    let ov_x2 = ov_x1 + ov_panel_stride;

    draw_label(&mut out, ov_x0, PAD + 2, "REF", TEXT_COL);
    draw_label(&mut out, ov_x1, PAD + 2, "HEADLESS", TEXT_COL);
    draw_label(
        &mut out,
        ov_x2,
        PAD + 2,
        &format!("DIFF X{}", amp),
        TEXT_COL,
    );

    draw_rect_outline(&mut out, ov_x0, ov_y, ov_w + 2 * BORDER, ov_h + 2 * BORDER, DIVIDER);
    draw_rect_outline(&mut out, ov_x1, ov_y, ov_w + 2 * BORDER, ov_h + 2 * BORDER, DIVIDER);
    draw_rect_outline(&mut out, ov_x2, ov_y, ov_w + 2 * BORDER, ov_h + 2 * BORDER, DIVIDER);

    for py in 0..ov_h {
        let sy = ((py as u64) * (h as u64) / (ov_h as u64)) as u32;
        for px in 0..ov_w {
            let sx = ((px as u64) * (w as u64) / (ov_w as u64)) as u32;
            let ref_px = reference.get_pixel(sx, sy);
            let act_px = actual.get_pixel(sx, sy);
            let diff_px = diff_visual_pixel(actual, reference, &excluded, sx, sy, amp);

            out.set_pixel(ov_x0 + BORDER + px, ov_y + BORDER + py, ref_px);
            out.set_pixel(ov_x1 + BORDER + px, ov_y + BORDER + py, act_px);
            out.set_pixel(ov_x2 + BORDER + px, ov_y + BORDER + py, diff_px);
        }
    }

    // Outline Top-K clusters on the Overview Diff panel so tiny defects jump out immediately.
    for roi in &rois {
        let bx = ((roi.focus_bbox[0] as u64) * (ov_w as u64) / (w as u64)) as u32;
        let by = ((roi.focus_bbox[1] as u64) * (ov_h as u64) / (h as u64)) as u32;
        let bw = (((roi.focus_bbox[2] as u64) * (ov_w as u64) / (w as u64)).max(1)) as u32;
        let bh = (((roi.focus_bbox[3] as u64) * (ov_h as u64) / (h as u64)).max(1)) as u32;
        let ox = ov_x2 + BORDER + bx.saturating_sub(1);
        let oy = ov_y + BORDER + by.saturating_sub(1);
        let ow = (bw + 2).min(ov_w.saturating_sub(bx.saturating_sub(1)));
        let oh = (bh + 2).min(ov_h.saturating_sub(by.saturating_sub(1)));
        draw_rect_outline(&mut out, ox, oy, ow, oh, HIGHLIGHT);
    }

    // 2. Render Bottom Top-K 4× Nearest-Neighbor Zoomed Crop Rows
    let mut cur_y = ov_y + ov_h + 2 * BORDER + PAD;
    for roi in &rois {
        let zw = roi.crop_w * zoom;
        let zh = roi.crop_h * zoom;
        let panel_stride = zw + 2 * BORDER + PAD;
        let x0 = PAD;
        let x1 = x0 + panel_stride;
        let x2 = x1 + panel_stride;

        draw_label(&mut out, x0, cur_y + 2, &roi.label, TEXT_COL);
        draw_label(&mut out, x1, cur_y + 2, &format!("ACTUAL {}X", zoom), TEXT_COL);
        draw_label(&mut out, x2, cur_y + 2, &format!("DIFF {}X", zoom), TEXT_COL);

        let py_base = cur_y + HEADER_H;
        draw_rect_outline(&mut out, x0, py_base, zw + 2 * BORDER, zh + 2 * BORDER, DIVIDER);
        draw_rect_outline(&mut out, x1, py_base, zw + 2 * BORDER, zh + 2 * BORDER, DIVIDER);
        draw_rect_outline(&mut out, x2, py_base, zw + 2 * BORDER, zh + 2 * BORDER, DIVIDER);

        for cy in 0..roi.crop_h {
            let sy = roi.crop_y0 + cy;
            for cx in 0..roi.crop_w {
                let sx = roi.crop_x0 + cx;
                let ref_px = reference.get_pixel(sx, sy);
                let act_px = actual.get_pixel(sx, sy);
                let diff_px = diff_visual_pixel(actual, reference, &excluded, sx, sy, amp);

                for zy in 0..zoom {
                    let dy = py_base + BORDER + cy * zoom + zy;
                    for zx in 0..zoom {
                        let dx_off = cx * zoom + zx;
                        out.set_pixel(x0 + BORDER + dx_off, dy, ref_px);
                        out.set_pixel(x1 + BORDER + dx_off, dy, act_px);
                        out.set_pixel(x2 + BORDER + dx_off, dy, diff_px);
                    }
                }
            }
        }

        // Subtle 1px focus box inside Diff Zoom panel highlighting the exact cluster bbox.
        let rel_x0 = roi.focus_bbox[0].saturating_sub(roi.crop_x0);
        let rel_y0 = roi.focus_bbox[1].saturating_sub(roi.crop_y0);
        let rel_x1 = (roi.focus_bbox[0].saturating_add(roi.focus_bbox[2]))
            .saturating_sub(roi.crop_x0)
            .min(roi.crop_w);
        let rel_y1 = (roi.focus_bbox[1].saturating_add(roi.focus_bbox[3]))
            .saturating_sub(roi.crop_y0)
            .min(roi.crop_h);
        if rel_x1 > rel_x0 && rel_y1 > rel_y0 {
            draw_rect_outline(
                &mut out,
                x2 + BORDER + rel_x0 * zoom,
                py_base + BORDER + rel_y0 * zoom,
                (rel_x1 - rel_x0) * zoom,
                (rel_y1 - rel_y0) * zoom,
                HIGHLIGHT,
            );
        }

        cur_y = py_base + zh + 2 * BORDER + PAD;
    }

    Ok(out)
}
