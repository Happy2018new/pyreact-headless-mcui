//! Self-contained RGBA8 `TextureImage`, `TextureStore`, exact nearest/bilinear
//! sampling, and Bedrock `ui_grayscale` shader conversion.

use std::collections::HashMap;
use std::path::Path;

use image::RgbaImage;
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
        let img = image::open(p)?.to_rgba8();
        Ok(Self::from_rgba_image(img, p.to_string_lossy().into_owned()))
    }

    /// Decode a `.png`, `.tga`, or `.jpg` image from in-memory bytes into RGBA8.
    pub fn from_bytes(bytes: &[u8], path: impl Into<String>) -> Result<Self, RenderError> {
        let img = image::load_from_memory(bytes)?.to_rgba8();
        Ok(Self::from_rgba_image(img, path))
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
