//! Error types for `mcui-render`.

use thiserror::Error;

/// Errors returned by image I/O, buffer construction, and diffing operations.
#[derive(Debug, Error)]
pub enum RenderError {
    /// Standard I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// PNG/TGA/JPEG decoding or encoding error from the `image` crate.
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),

    /// RGBA8 pixel buffer length did not match `width * height * 4`.
    #[error(
        "invalid RGBA8 buffer length: expected {expected} bytes for {width}x{height}, got {actual}"
    )]
    InvalidBufferLen {
        width: u32,
        height: u32,
        expected: usize,
        actual: usize,
    },

    /// Two framebuffers passed to diffing had different dimensions.
    #[error(
        "framebuffer dimension mismatch: actual {actual_w}x{actual_h} vs reference {ref_w}x{ref_h}"
    )]
    DimensionMismatch {
        actual_w: u32,
        actual_h: u32,
        ref_w: u32,
        ref_h: u32,
    },
}
