//! Self-contained RGBA8 `TextureImage`, `TextureStore`, exact nearest/bilinear
//! sampling, and Bedrock `ui_grayscale` shader conversion.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use image::{ImageFormat, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::error::RenderError;

/// Opaque handle to a texture stored in [`TextureStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TextureId(pub u32);

/// Texture address wrap mode for normalized `[0, 1]` UV sampling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WrapMode {
    /// Clamp to `[0, dim - 1]` (default for Bedrock UI samplers).
    #[default]
    Clamp,
    /// Wrap modulo `dim` (Euclidean modulo, handles negative and >1.0 UVs).
    Repeat,
}

/// Exact Bedrock `ui_grayscale` / `ui_grayscale_bilinear` shader weights from
/// NetEase 3.11 `data/shaders/glsl/color_grayscale.fragment`:
/// ```glsl
/// float grayscale = (CURRENT_COLOR.r * diffuse.r * 0.3
///                  + CURRENT_COLOR.g * diffuse.g * 0.59
///                  + CURRENT_COLOR.b * diffuse.b * 0.11);
/// ```
pub const GRAYSCALE_WEIGHTS: [f32; 3] = [0.3_f32, 0.59_f32, 0.11_f32];

/// Apply Bedrock sprite tint (`CURRENT_COLOR * diffuse`) and optional grayscale shader.
#[inline]
pub fn apply_sprite_material_tint(
    diffuse: [f32; 4],
    tint: [f32; 4],
    grayscale: bool,
) -> [f32; 4] {
    let r = diffuse[0] * tint[0];
    let g = diffuse[1] * tint[1];
    let b = diffuse[2] * tint[2];
    let a = diffuse[3] * tint[3];
    if grayscale {
        let luma = (r * GRAYSCALE_WEIGHTS[0]
            + g * GRAYSCALE_WEIGHTS[1]
            + b * GRAYSCALE_WEIGHTS[2])
            .clamp(0.0_f32, 1.0_f32);
        [luma, luma, luma, a.clamp(0.0_f32, 1.0_f32)]
    } else {
        [
            r.clamp(0.0_f32, 1.0_f32),
            g.clamp(0.0_f32, 1.0_f32),
            b.clamp(0.0_f32, 1.0_f32),
            a.clamp(0.0_f32, 1.0_f32),
        ]
    }
}

/// Pure grayscale luminance of an RGBA color using Bedrock `ui_grayscale` weights.
#[inline]
pub fn rgb_to_grayscale_luma(r: f32, g: f32, b: f32) -> f32 {
    (r * GRAYSCALE_WEIGHTS[0] + g * GRAYSCALE_WEIGHTS[1] + b * GRAYSCALE_WEIGHTS[2])
        .clamp(0.0_f32, 1.0_f32)
}

#[inline]
fn resolve_texel_coord(i: i64, dim: u32, wrap: WrapMode) -> u32 {
    let d = dim as i64;
    match wrap {
        WrapMode::Clamp => i.clamp(0, d - 1) as u32,
        WrapMode::Repeat => i.rem_euclid(d) as u32,
    }
}

/// Detect whether every pixel in an RGBA8 buffer has the exact same color.
fn detect_uniform_rgba(pixels: &[u8]) -> Option<[u8; 4]> {
    if pixels.len() < 4 || (pixels.len() & 3) != 0 {
        return None;
    }
    let first = [pixels[0], pixels[1], pixels[2], pixels[3]];
    for chunk in pixels[4..].chunks_exact(4) {
        if chunk != first {
            return None;
        }
    }
    Some(first)
}

/// CPU-resident RGBA8 straight-alpha texture image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureImage {
    /// Width in texels.
    pub width: u32,
    /// Height in texels.
    pub height: u32,
    /// Row-major RGBA8 straight-alpha bytes (`width * height * 4`).
    pub pixels: Vec<u8>,
    /// Logical or filesystem source path (for diagnostics & `explain_pixel`).
    pub path: String,
    /// If every texel in `pixels` shares the exact same RGBA8 color (e.g. `white_bg`,
    /// `transparent`), stores that color so the rasterizer can take the solid-fill fast path.
    pub uniform_rgba: Option<[u8; 4]>,
}

impl TextureImage {
    /// Create a validated `TextureImage` from raw RGBA8 bytes.
    pub fn new(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        path: impl Into<String>,
    ) -> Result<Self, RenderError> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if pixels.len() != expected {
            return Err(RenderError::InvalidBufferLen {
                width,
                height,
                expected,
                actual: pixels.len(),
            });
        }
        let uniform_rgba = detect_uniform_rgba(&pixels);
        Ok(Self {
            width,
            height,
            pixels,
            path: path.into(),
            uniform_rgba,
        })
    }

    /// Create a solid-color RGBA8 texture.
    pub fn solid(width: u32, height: u32, rgba: [u8; 4], path: impl Into<String>) -> Self {
        let count = (width as usize).saturating_mul(height as usize);
        let mut pixels = Vec::with_capacity(count * 4);
        for _ in 0..count {
            pixels.extend_from_slice(&rgba);
        }
        Self {
            width,
            height,
            pixels,
            path: path.into(),
            uniform_rgba: if count > 0 { Some(rgba) } else { None },
        }
    }

    /// Convert an `image::RgbaImage` into a `TextureImage`.
    pub fn from_rgba_image(img: RgbaImage, path: impl Into<String>) -> Self {
        let (width, height) = img.dimensions();
        let pixels = img.into_raw();
        let uniform_rgba = detect_uniform_rgba(&pixels);
        Self {
            width,
            height,
            pixels,
            path: path.into(),
            uniform_rgba,
        }
    }

    /// Load a `.png`, `.tga`, or `.jpg` image from disk into RGBA8.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, RenderError> {
        let p = path.as_ref();
        let img = image::open(p)?.into_rgba8();
        Ok(Self::from_rgba_image(img, p.to_string_lossy().into_owned()))
    }

    /// Decode a `.png`, `.tga`, or `.jpg` image from in-memory bytes into RGBA8.
    pub fn from_bytes(bytes: &[u8], path: impl Into<String>) -> Result<Self, RenderError> {
        let img = image::load_from_memory(bytes)?.into_rgba8();
        Ok(Self::from_rgba_image(img, path))
    }

    /// Fast-path PNG decoder from in-memory bytes (skips image format guessing and avoids RGBA8 clone).
    pub fn from_png_bytes(bytes: &[u8], path: impl Into<String>) -> Result<Self, RenderError> {
        let img = image::load_from_memory_with_format(bytes, ImageFormat::Png)?.into_rgba8();
        Ok(Self::from_rgba_image(img, path))
    }

    /// Fast-path PNG loader from disk via single `fs::read` + direct `ImageFormat::Png` decode.
    pub fn from_png_file(path: impl AsRef<Path>) -> Result<Self, RenderError> {
        let p = path.as_ref();
        let bytes = fs::read(p)?;
        Self::from_png_bytes(&bytes, p.to_string_lossy().into_owned())
    }

    /// Fetch RGBA8 texel at `(x, y)` (clamped if out of bounds; returns `[0,0,0,0]` if empty).
    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [0, 0, 0, 0];
        }
        let cx = x.min(self.width - 1) as usize;
        let cy = y.min(self.height - 1) as usize;
        let idx = (cy * (self.width as usize) + cx) * 4;
        [
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        ]
    }

    /// Fetch normalized `[0.0, 1.0]` RGBA texel at `(x, y)`.
    #[inline]
    pub fn pixel_f32(&self, x: u32, y: u32) -> [f32; 4] {
        const INV_255: f32 = 1.0_f32 / 255.0_f32;
        let p = self.pixel(x, y);
        [
            (p[0] as f32) * INV_255,
            (p[1] as f32) * INV_255,
            (p[2] as f32) * INV_255,
            (p[3] as f32) * INV_255,
        ]
    }

    /// Nearest-neighbor sample at normalized UV `(u, v)` with clamp addressing.
    #[inline]
    pub fn sample_nearest(&self, u: f32, v: f32) -> [f32; 4] {
        self.sample_nearest_wrapped(u, v, WrapMode::Clamp)
    }

    /// Nearest-neighbor sample at normalized UV `(u, v)` with configurable wrap mode.
    #[inline]
    pub fn sample_nearest_wrapped(&self, u: f32, v: f32, wrap: WrapMode) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let tx = (u * (self.width as f32)).floor() as i64;
        let ty = (v * (self.height as f32)).floor() as i64;
        let x = resolve_texel_coord(tx, self.width, wrap);
        let y = resolve_texel_coord(ty, self.height, wrap);
        self.pixel_f32(x, y)
    }

    /// Standard GPU half-texel-center bilinear sample at normalized UV `(u, v)` with clamp addressing.
    ///
    /// Uses `tx = u * w - 0.5`, `ty = v * h - 0.5`, interpolating over clamped `(x0, y0)..(x1, y1)`.
    #[inline]
    pub fn sample_bilinear(&self, u: f32, v: f32) -> [f32; 4] {
        self.sample_bilinear_wrapped(u, v, WrapMode::Clamp)
    }

    /// Standard GPU half-texel-center bilinear sample with configurable wrap mode.
    #[inline]
    pub fn sample_bilinear_wrapped(&self, u: f32, v: f32, wrap: WrapMode) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let tx = u * (self.width as f32) - 0.5_f32;
        let ty = v * (self.height as f32) - 0.5_f32;
        let x0_i = tx.floor() as i64;
        let y0_i = ty.floor() as i64;
        let fx = tx - (x0_i as f32);
        let fy = ty - (y0_i as f32);

        let x0 = resolve_texel_coord(x0_i, self.width, wrap);
        let x1 = resolve_texel_coord(x0_i + 1, self.width, wrap);
        let y0 = resolve_texel_coord(y0_i, self.height, wrap);
        let y1 = resolve_texel_coord(y0_i + 1, self.height, wrap);

        let c00 = self.pixel_f32(x0, y0);
        let c10 = self.pixel_f32(x1, y0);
        let c01 = self.pixel_f32(x0, y1);
        let c11 = self.pixel_f32(x1, y1);

        let w00 = (1.0_f32 - fx) * (1.0_f32 - fy);
        let w10 = fx * (1.0_f32 - fy);
        let w01 = (1.0_f32 - fx) * fy;
        let w11 = fx * fy;

        [
            c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11,
            c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11,
            c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11,
            c00[3] * w00 + c10[3] * w10 + c01[3] * w01 + c11[3] * w11,
        ]
    }
}

/// Arena-backed texture store mapping [`TextureId`] and lookup keys to [`TextureImage`]s.
#[derive(Debug, Default, Clone)]
pub struct TextureStore {
    textures: Vec<TextureImage>,
    by_key: HashMap<String, TextureId>,
}

impl TextureStore {
    /// Create an empty `TextureStore`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a `TextureImage` and return its new `TextureId`.
    ///
    /// If `image.path` is non-empty, it is also indexed for key lookup.
    pub fn insert(&mut self, image: TextureImage) -> TextureId {
        let id = TextureId(self.textures.len() as u32);
        if !image.path.is_empty() {
            self.by_key.insert(image.path.clone(), id);
        }
        self.textures.push(image);
        id
    }

    /// Insert a `TextureImage` indexed under an explicit logical key (e.g. `"textures/ui/white"`).
    ///
    /// If `key` already exists in the store, replaces the underlying image in-place and returns
    /// the existing `TextureId`.
    pub fn insert_with_key(&mut self, key: impl Into<String>, image: TextureImage) -> TextureId {
        let key = key.into();
        if let Some(&existing) = self.by_key.get(&key) {
            self.textures[existing.0 as usize] = image;
            return existing;
        }
        let id = TextureId(self.textures.len() as u32);
        self.by_key.insert(key, id);
        self.textures.push(image);
        id
    }

    /// Register an additional lookup key aliasing an existing [`TextureId`].
    pub fn alias_key(&mut self, key: impl Into<String>, id: TextureId) {
        if (id.0 as usize) < self.textures.len() {
            self.by_key.insert(key.into(), id);
        }
    }

    /// Parallel-decode `(logical_key, disk_path)` pairs via `rayon` and register each decoded
    /// [`TextureImage`] under `logical_key`, `logical_key + ".png"` (when applicable), and the
    /// exact `disk_path` string so subsequent `get_or_load` / `id_by_key` calls hit memory in 0 ms.
    ///
    /// Returns `(logical_key, TextureId, [width, height], newly_decoded)` in deterministic input order.
    pub fn prewarm_paths_parallel(
        &mut self,
        entries: &[(String, PathBuf)],
    ) -> Vec<(String, TextureId, [u32; 2], bool)> {
        let mut results: Vec<(String, TextureId, [u32; 2], bool)> = Vec::new();
        let mut to_decode: Vec<(String, PathBuf, String)> = Vec::new();
        let mut seen_logical: HashSet<String> = HashSet::new();

        for (logical_key, disk_path) in entries {
            if !seen_logical.insert(logical_key.clone()) {
                continue;
            }
            let disk_str = disk_path.to_string_lossy().into_owned();
            if let Some(id) = self
                .by_key
                .get(logical_key)
                .copied()
                .or_else(|| self.by_key.get(&disk_str).copied())
            {
                self.alias_key(logical_key.clone(), id);
                self.alias_key(disk_str, id);
                if !logical_key.ends_with(".png") {
                    self.alias_key(format!("{}.png", logical_key), id);
                }
                let dims = self
                    .get(id)
                    .map(|img| [img.width, img.height])
                    .unwrap_or([0, 0]);
                results.push((logical_key.clone(), id, dims, false));
            } else {
                to_decode.push((logical_key.clone(), disk_path.clone(), disk_str));
            }
        }

        let mut decoded: Vec<(usize, String, String, TextureImage)> = {
            // Schedule largest files first (LPT) so rayon never stalls on huge tail PNGs.
            let mut work: Vec<(usize, u64, String, PathBuf, String)> = to_decode
                .into_iter()
                .enumerate()
                .map(|(orig_idx, (logical_key, disk_path, disk_str))| {
                    let sz = fs::metadata(&disk_path).map(|m| m.len()).unwrap_or(0);
                    (orig_idx, sz, logical_key, disk_path, disk_str)
                })
                .collect();
            work.sort_by(|a, b| b.1.cmp(&a.1));
            work.into_par_iter()
                .filter_map(|(orig_idx, _, logical_key, disk_path, disk_str)| {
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
                    Some((orig_idx, logical_key, disk_str, img))
                })
                .collect()
        };
        decoded.sort_by_key(|(orig_idx, _, _, _)| *orig_idx);

        for (_, logical_key, disk_str, img) in decoded {
            let dims = [img.width, img.height];
            let id = self.insert_with_key(logical_key.clone(), img);
            self.alias_key(disk_str, id);
            if !logical_key.ends_with(".png") {
                self.alias_key(format!("{}.png", logical_key), id);
            }
            results.push((logical_key, id, dims, true));
        }

        results
    }

    /// Recursively collect and parallel-decode all `.png` files under `root_dir/<dir>` for
    /// each subdirectory in `dirs`, registering each image under its normalized extensionless
    /// logical resource key (e.g. `"textures/pyreact_ore/skin/btn_dark_default"`), `.png` key,
    /// and filesystem path.
    ///
    /// Returns the number of newly decoded textures.
    pub fn prewarm_textures(&mut self, root_dir: &Path, dirs: &[&str]) -> usize {
        let mut entries: Vec<(String, PathBuf)> = Vec::new();
        for &dir in dirs {
            let norm_dir = dir.replace('\\', "/");
            let norm_dir = norm_dir.trim_matches('/');
            if norm_dir.is_empty() {
                continue;
            }
            let mut full_dir = root_dir.to_path_buf();
            for seg in norm_dir.split('/') {
                if !seg.is_empty() && seg != "." {
                    full_dir.push(seg);
                }
            }
            if !full_dir.is_dir() {
                continue;
            }
            collect_pngs_under_root(root_dir, &full_dir, &mut entries);
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        self.prewarm_paths_parallel(&entries)
            .into_iter()
            .filter(|(_, _, _, newly)| *newly)
            .count()
    }

    /// Load a texture from disk if not already cached by its path string.
    pub fn get_or_load(&mut self, path: impl AsRef<Path>) -> Result<TextureId, RenderError> {
        let p = path.as_ref();
        let key = p.to_string_lossy().into_owned();
        if let Some(&id) = self.by_key.get(&key) {
            return Ok(id);
        }
        let img = TextureImage::from_file(p)?;
        Ok(self.insert_with_key(key, img))
    }

    /// Lookup a texture by `TextureId`.
    #[inline]
    pub fn get(&self, id: TextureId) -> Option<&TextureImage> {
        self.textures.get(id.0 as usize)
    }

    /// Lookup a `TextureId` by logical/path key.
    #[inline]
    pub fn id_by_key(&self, key: &str) -> Option<TextureId> {
        self.by_key.get(key).copied()
    }

    /// Lookup both `TextureId` and `&TextureImage` by key.
    #[inline]
    pub fn get_by_key(&self, key: &str) -> Option<(TextureId, &TextureImage)> {
        let id = self.id_by_key(key)?;
        Some((id, self.get(id)?))
    }

    /// Total number of stored textures.
    #[inline]
    pub fn len(&self) -> usize {
        self.textures.len()
    }

    /// Returns true if no textures are stored.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }

    /// Remove all textures from the store.
    pub fn clear(&mut self) {
        self.textures.clear();
        self.by_key.clear();
    }
}

/// Normalize a sprite texture path consistently: convert backslashes to forward slashes,
/// strip leading slashes, and strip common image extensions (`.png`, `.tga`, `.jpg`, `.jpeg`).
pub fn normalize_texture_key(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_start_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    let stripped = if lower.ends_with(".png") || lower.ends_with(".tga") || lower.ends_with(".jpg")
    {
        &trimmed[..trimmed.len() - 4]
    } else if lower.ends_with(".jpeg") {
        &trimmed[..trimmed.len() - 5]
    } else {
        trimmed
    };
    stripped.to_string()
}

/// Cold-texture audit state simulating NetEase Bedrock `SpriteComponent::render` (`0x6f489d0`):
/// when `enabled == true`, the first frame a sprite texture is rendered skips drawing that sprite
/// (recording it in `cold_misses`), then promotes it into `warm_textures` at the end of the frame
/// so subsequent frames render it normally.
#[derive(Debug, Default, Clone)]
pub struct ColdTextureAuditState {
    pub enabled: bool,
    pub warm_textures: HashSet<String>,
    pub cold_misses: Vec<String>,
    cold_misses_seen: HashSet<String>,
    frame_misses: HashSet<String>,
    pub last_frame_had_cold_miss: bool,
}

impl ColdTextureAuditState {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn begin_frame(&mut self) {
        self.frame_misses.clear();
        self.last_frame_had_cold_miss = false;
    }

    /// Audit a sprite's `raw_path`. Returns `true` if the sprite should be rendered on this frame,
    /// or `false` if it was cold and must be skipped for 1 frame (`0x6f489d0` simulation).
    pub fn check_sprite_texture(&mut self, raw_path: &str) -> bool {
        if !self.enabled {
            return true;
        }
        let norm = normalize_texture_key(raw_path);
        if norm.is_empty() || norm.starts_with("font/glyph_") {
            return true;
        }
        if self.warm_textures.contains(&norm) {
            return true;
        }
        self.last_frame_had_cold_miss = true;
        self.frame_misses.insert(norm.clone());
        if self.cold_misses_seen.insert(norm.clone()) {
            self.cold_misses.push(norm);
        }
        false
    }

    /// Promote all textures first seen during this frame into `warm_textures` so the next frame
    /// renders them normally.
    #[inline]
    pub fn end_frame(&mut self) {
        if !self.frame_misses.is_empty() {
            for k in self.frame_misses.drain() {
                self.warm_textures.insert(k);
            }
        }
    }

    /// Clear all warmed textures and recorded misses.
    pub fn reset(&mut self) {
        self.warm_textures.clear();
        self.cold_misses.clear();
        self.cold_misses_seen.clear();
        self.frame_misses.clear();
        self.last_frame_had_cold_miss = false;
    }

    /// Drain and return the deduplicated insertion-order list of recorded cold misses.
    pub fn take_cold_misses(&mut self) -> Vec<String> {
        self.cold_misses_seen.clear();
        std::mem::take(&mut self.cold_misses)
    }

    /// Return a deterministically sorted list of all warm texture keys.
    pub fn warm_textures_sorted(&self) -> Vec<String> {
        let mut out: Vec<String> = self.warm_textures.iter().cloned().collect();
        out.sort();
        out
    }
}

fn collect_pngs_under_root(root_dir: &Path, cur_dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(cur_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            collect_pngs_under_root(root_dir, &path, out);
        } else if ft.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            if let Ok(rel) = path.strip_prefix(root_dir) {
                let rel_norm = rel.to_string_lossy().replace('\\', "/");
                let logical_key = rel_norm
                    .trim_start_matches('/')
                    .strip_suffix(".png")
                    .or_else(|| rel_norm.trim_start_matches('/').strip_suffix(".PNG"))
                    .unwrap_or_else(|| rel_norm.trim_start_matches('/'))
                    .to_string();
                if !logical_key.is_empty() {
                    out.push((logical_key, path));
                }
            }
        }
    }
}
