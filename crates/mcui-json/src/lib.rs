//! `mcui-json`: Resource pack stack, JSONC parser, JsonUI compile-time expression evaluator,
//! and template inheritance & variable resolution engine.

pub mod expr;
pub mod jsonc;
pub mod packs;
pub mod registry;

use std::path::PathBuf;
use thiserror::Error;

pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Unified error type for `mcui-json`.
#[derive(Debug, Error)]
pub enum JsonUiError {
    #[error("I/O error reading '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON parse error in '{source_name}': {source}")]
    JsonParse {
        source_name: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("invalid screen definition '{0}' (expected 'namespace.template')")]
    InvalidScreenDef(String),

    #[error("UI template not found: '{namespace}.{template}'")]
    TemplateNotFound { namespace: String, template: String },

    #[error("UI template '{namespace}.{template}' was ignored at root")]
    RootTemplateIgnored { namespace: String, template: String },

    #[error("inheritance or control depth limit exceeded at '{0}' (possible cycle)")]
    DepthLimitExceeded(String),

    #[error("expression evaluation error in '{expr}': {message}")]
    ExprError { expr: String, message: String },
}

pub use expr::{
    eval_bool_expr, eval_ignored, eval_value_expr, resolve_string, resolve_value,
    resolve_value_for_key,
};
pub use jsonc::{parse_jsonc, parse_jsonc_file, strip_jsonc};
pub use packs::{
    parse_texture_sidecar, parse_texture_sidecar_value, LangTable, ResolvedTexture,
    ResourcePackStack, SoundDefinition, SoundDefinitions, SoundVariant, TextureSidecar,
};
pub use registry::{
    default_env_vars, ResolvedControl, TemplateDef, UiRegistry, MAX_CONTROL_DEPTH,
    MAX_INHERITANCE_DEPTH,
};
