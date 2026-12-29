use thiserror::Error;

/// Errors produced by `mcui-font` loading and parsing routines.
#[derive(Debug, Error)]
pub enum FontError {
    #[error("font asset not found: {0}")]
    AssetNotFound(String),

    #[error("failed to decode image `{path}`: {source}")]
    ImageDecode {
        path: String,
        #[source]
        source: image::ImageError,
    },

    #[error("failed to parse TrueType/OpenType face `{path}`: {message}")]
    TtfParse { path: String, message: String },

    #[error("invalid MSDF binary data `{path}`: {reason}")]
    MsdfFormat { path: String, reason: String },

    #[error("failed to parse font metadata JSON `{path}`: {source}")]
    MetadataJson {
        path: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("font not found in engine: {0}")]
    FontNotFound(String),
}

pub type FontResult<T> = Result<T, FontError>;
