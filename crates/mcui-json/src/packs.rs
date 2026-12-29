//! Resource pack stack, texture & 9-slice sidecar resolution, `.lang` localization table,
//! and `sound_definitions.json` registry.

use std::fs;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::jsonc::parse_jsonc_file;
use crate::JsonUiError;

/// Parsed Bedrock texture 9-slice / sizing sidecar (`<texture>.json`).
///
/// Side order for `nineslice_size` is Bedrock JSON standard: `[left, top, right, bottom]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextureSidecar {
    /// `[left, top, right, bottom]` in logical base pixels. Scalar `N` expands to `[N, N, N, N]`.
    pub nineslice_size: Option<[f32; 4]>,
    /// Reference `[width, height]` in logical pixels for HD texture scaling.
    pub base_size: Option<[f32; 2]>,
    /// Whether center/edge slices tile instead of stretching (default `false`).
    pub tiled: bool,
}

/// Resolved texture file along with its winning pack index and optional 9-slice sidecar.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTexture {
    /// Normalized logical texture path without extension (e.g. `"textures/ui/white_bg"`).
    pub logical_path: String,
    /// Full filesystem path to the winning `.png`/`.tga`/`.jpg` image.
    pub image_path: PathBuf,
    /// Index in `ResourcePackStack::packs()` where the image was found (`0` = highest priority).
    pub pack_index: usize,
    /// Parsed 9-slice sidecar if present (Aseprite `"frames"` JSON files are ignored -> `None`).
    pub sidecar: Option<TextureSidecar>,
    /// Filesystem path of the sidecar JSON if one was resolved and parsed.
    pub sidecar_path: Option<PathBuf>,
}

/// Parses a `TextureSidecar` from an already-parsed JSON `Value`.
///
/// Returns `None` for Aseprite spritesheet JSONs (those containing `"frames"`) or non-objects.
pub fn parse_texture_sidecar_value(val: &Value) -> Option<TextureSidecar> {
    let obj = val.as_object()?;
    if obj.contains_key("frames") {
        // Ignore Aseprite spritesheet metadata (e.g. `Wishlist_PDP_UI.json`).
        return None;
    }

    let nineslice_size = match obj.get("nineslice_size") {
        Some(Value::Number(n)) => {
            let v = n.as_f64()? as f32;
            Some([v, v, v, v])
        }
        Some(Value::Array(arr)) if arr.len() == 4 => {
            let l = arr[0].as_f64()? as f32;
            let t = arr[1].as_f64()? as f32;
            let r = arr[2].as_f64()? as f32;
            let b = arr[3].as_f64()? as f32;
            Some([l, t, r, b])
        }
        Some(Value::Array(arr)) if arr.len() == 1 => {
            let v = arr[0].as_f64()? as f32;
            Some([v, v, v, v])
        }
        _ => None,
    };

    let base_size = match obj.get("base_size") {
        Some(Value::Array(arr)) if arr.len() >= 2 => {
            let w = arr[0].as_f64()? as f32;
            let h = arr[1].as_f64()? as f32;
            Some([w, h])
        }
        _ => None,
    };

    let tiled = obj
        .get("tiled")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // If none of the known sidecar fields are present, treat as non-sidecar JSON.
    if nineslice_size.is_none() && base_size.is_none() && !tiled {
        return None;
    }

    Some(TextureSidecar {
        nineslice_size,
        base_size,
        tiled,
    })
}

/// Reads and parses a texture sidecar `.json` file from disk.
pub fn parse_texture_sidecar(path: &Path) -> Result<Option<TextureSidecar>, JsonUiError> {
    let val = parse_jsonc_file(path)?;
    Ok(parse_texture_sidecar_value(&val))
}

/// Normalizes a pack-relative asset path (forward slashes, no leading slash).
pub(crate) fn normalize_rel_path(rel_path: &str) -> String {
    let replaced = rel_path.replace('\\', "/");
    replaced.trim_start_matches('/').to_string()
}

/// Strips a trailing `.png`, `.tga`, `.jpg`, or `.jpeg` extension (case-insensitive).
fn strip_texture_extension(norm_path: &str) -> &str {
    let lower = norm_path.to_ascii_lowercase();
    for ext in [".png", ".tga", ".jpg", ".jpeg"] {
        if lower.ends_with(ext) {
            return &norm_path[..norm_path.len() - ext.len()];
        }
    }
    norm_path
}

fn join_rel(root: &Path, norm_rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for seg in norm_rel.split('/') {
        if !seg.is_empty() && seg != "." {
            out.push(seg);
        }
    }
    out
}

/// Priority-ordered stack of resource pack roots (index `0` = highest priority),
/// plus optional standalone fallback directories (e.g. `data/fonts`).
#[derive(Debug, Clone, Default)]
pub struct ResourcePackStack {
    packs: Vec<PathBuf>,
    fallback_dirs: Vec<PathBuf>,
}

fn matches_exact_filename(candidate: &Path) -> bool {
    let Some(expected) = candidate.file_name() else {
        return false;
    };
    fs::canonicalize(candidate)
        .ok()
        .and_then(|canon| canon.file_name().map(|actual| actual == expected))
        .unwrap_or(true)
}

impl ResourcePackStack {
    /// Creates a new pack stack ordered from highest priority (`packs[0]`) to lowest.
    pub fn new(packs: Vec<PathBuf>) -> Self {
        Self {
            packs,
            fallback_dirs: Vec::new(),
        }
    }

    /// Creates a pack stack with standalone fallback directories (e.g. `data/fonts`).
    pub fn with_fallbacks(packs: Vec<PathBuf>, fallback_dirs: Vec<PathBuf>) -> Self {
        Self {
            packs,
            fallback_dirs,
        }
    }

    /// Standard NetEase 3.11 Windows resource pack stack:
    /// `[extra_mod_packs..., vanilla_netease, vanilla, vanilla_base]`
    /// with fallback font directories `[data/fonts, data/gui/dist/hbui/fonts]`.
    pub fn netease_3_11_default(
        game_data_root: impl AsRef<Path>,
        extra_mod_packs: Vec<PathBuf>,
    ) -> Self {
        let data_root = game_data_root.as_ref();
        let rp_root = data_root.join("resource_packs");

        let mut packs = extra_mod_packs;
        packs.push(rp_root.join("vanilla_netease"));
        packs.push(rp_root.join("vanilla"));
        packs.push(rp_root.join("vanilla_base"));

        let mut fallback_dirs = Vec::new();
        let fonts_dir = data_root.join("fonts");
        fallback_dirs.push(fonts_dir);
        let hbui_fonts = data_root.join("gui").join("dist").join("hbui").join("fonts");
        if hbui_fonts.is_dir() {
            fallback_dirs.push(hbui_fonts);
        }

        Self {
            packs,
            fallback_dirs,
        }
    }

    /// Returns the ordered pack roots (index 0 = highest priority).
    pub fn packs(&self) -> &[PathBuf] {
        &self.packs
    }

    /// Returns the standalone fallback directories.
    pub fn fallback_dirs(&self) -> &[PathBuf] {
        &self.fallback_dirs
    }

    /// Prepends a resource pack at the highest priority (index `0`).
    pub fn push_pack_top(&mut self, pack: PathBuf) {
        self.packs.insert(0, pack);
    }

    /// Appends a resource pack at the lowest priority.
    pub fn push_pack_bottom(&mut self, pack: PathBuf) {
        self.packs.push(pack);
    }

    /// Appends a fallback directory (searched after all resource packs).
    pub fn push_fallback_dir(&mut self, dir: PathBuf) {
        self.fallback_dirs.push(dir);
    }

    /// Top-down search for a single file by pack-relative path.
    ///
    /// Searches `packs[0..N]` first, then `fallback_dirs`. For fallback directories,
    /// checks both `<dir>/<rel_path>` and (if `<rel_path>` starts with `font/` or `fonts/`)
    /// `<dir>/<stripped_subpath>` so `data/fonts/FZLTH_GBK.TTF` resolves cleanly.
    pub fn resolve_file(&self, rel_path: &str) -> Option<PathBuf> {
        let norm = normalize_rel_path(rel_path);
        for pack in &self.packs {
            let candidate = join_rel(pack, &norm);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for dir in &self.fallback_dirs {
            let candidate = join_rel(dir, &norm);
            if candidate.is_file() {
                return Some(candidate);
            }
            if let Some(sub) = norm
                .strip_prefix("fonts/")
                .or_else(|| norm.strip_prefix("font/"))
            {
                let sub_candidate = join_rel(dir, sub);
                if sub_candidate.is_file() {
                    return Some(sub_candidate);
                }
            }
        }
        None
    }

    /// Bottom-up search returning all matching files across packs (lowest priority first,
    /// highest priority last) — ideal for merging `_global_variables.json`, `_ui_defs.json`,
    /// `.lang`, and `sound_definitions.json`.
    pub fn resolve_all_files(&self, rel_path: &str) -> Vec<PathBuf> {
        let norm = normalize_rel_path(rel_path);
        let mut results = Vec::new();
        for pack in self.packs.iter().rev() {
            let candidate = join_rel(pack, &norm);
            if candidate.is_file() {
                results.push(candidate);
            }
        }
        results
    }

    /// Resolves a texture path top-down across the pack stack:
    /// 1. Strips `.png`/`.tga`/`.jpg`/`.jpeg` if present.
    /// 2. Probes `.png`, `.tga`, `.jpg` top-down per pack.
    /// 3. Resolves sibling `.json` sidecar (winning pack first, else fallback down the stack),
    ///    ignoring Aseprite `"frames"` files.
    pub fn resolve_texture(&self, tex_path: &str) -> Option<ResolvedTexture> {
        let norm = normalize_rel_path(tex_path);
        let base_rel = strip_texture_extension(&norm);
        if base_rel.is_empty() {
            return None;
        }

        let mut exact_winning: Option<(usize, PathBuf)> = None;
        let mut fallback_winning: Option<(usize, PathBuf)> = None;
        'outer: for (idx, pack) in self.packs.iter().enumerate() {
            for ext in [".png", ".tga", ".jpg"] {
                let candidate = join_rel(pack, &format!("{}{}", base_rel, ext));
                if candidate.is_file() {
                    if matches_exact_filename(&candidate) {
                        exact_winning = Some((idx, candidate));
                        break 'outer;
                    } else if fallback_winning.is_none() {
                        fallback_winning = Some((idx, candidate));
                    }
                }
            }
        }

        let image_is_exact = exact_winning.is_some();
        let (pack_index, image_path) = exact_winning.or(fallback_winning)?;

        // Probe sibling `.json` sidecar in winning pack first, then lower-priority packs.
        // Prefer exact filename casing (so `vanilla/textures/ui/white.png` never steals
        // `vanilla_base/textures/ui/White.json` on case-insensitive Windows NTFS).
        let sidecar_rel = format!("{}.json", base_rel);
        let mut sidecar: Option<TextureSidecar> = None;
        let mut sidecar_path: Option<PathBuf> = None;

        for pack in &self.packs[pack_index..] {
            let candidate = join_rel(pack, &sidecar_rel);
            if candidate.is_file() {
                if image_is_exact && !matches_exact_filename(&candidate) {
                    continue;
                }
                if let Ok(Some(parsed)) = parse_texture_sidecar(&candidate) {
                    sidecar = Some(parsed);
                    sidecar_path = Some(candidate);
                    break;
                }
            }
        }

        Some(ResolvedTexture {
            logical_path: base_rel.to_string(),
            image_path,
            pack_index,
            sidecar,
            sidecar_path,
        })
    }

    /// Loads localization strings for `locale` bottom-up, using `en_US` as base fallback
    /// when `locale != "en_US"`.
    pub fn load_lang(&self, locale: &str) -> LangTable {
        LangTable::load_from_stack(self, locale)
    }

    /// Loads default NetEase locale (`zh_CN`) with `en_US` fallback.
    pub fn load_lang_default(&self) -> LangTable {
        LangTable::load_from_stack(self, "zh_CN")
    }

    /// Loads and merges `sounds/sound_definitions.json` bottom-up across the pack stack.
    pub fn load_sounds(&self) -> SoundDefinitions {
        SoundDefinitions::load_from_stack(self)
    }
}

/// Localization string lookup table loaded from `texts/<locale>.lang` files.
#[derive(Debug, Clone, Default)]
pub struct LangTable {
    entries: IndexMap<String, String>,
}

impl LangTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads `en_US` (if `locale != "en_US"`) bottom-up, then overlays `<locale>` bottom-up.
    pub fn load_from_stack(stack: &ResourcePackStack, locale: &str) -> Self {
        let mut table = Self::new();
        if locale != "en_US" {
            for path in stack.resolve_all_files("texts/en_US.lang") {
                let _ = table.load_file(&path);
            }
        }
        let target_rel = format!("texts/{}.lang", locale);
        for path in stack.resolve_all_files(&target_rel) {
            let _ = table.load_file(&path);
        }
        table
    }

    /// Parses `.lang` content (`key=value`), ignoring `#` comment lines, stripping `\t#...`
    /// inline comments, and preserving `\n` escapes and significant whitespace in values.
    pub fn parse_str(&mut self, content: &str) {
        let s = content.strip_prefix('\u{FEFF}').unwrap_or(content);
        for raw_line in s.lines() {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let trimmed_start = line.trim_start();
            if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
                continue;
            }
            if let Some(eq_pos) = line.find('=') {
                let key = line[..eq_pos].trim();
                if key.is_empty() {
                    continue;
                }
                let mut val = &line[eq_pos + 1..];
                if let Some(comment_pos) = val.find("\t#") {
                    val = &val[..comment_pos];
                }
                self.entries.insert(key.to_string(), val.to_string());
            }
        }
    }

    /// Reads and merges a `.lang` file from disk.
    pub fn load_file(&mut self, path: &Path) -> Result<(), JsonUiError> {
        let bytes = fs::read(path).map_err(|source| JsonUiError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let text = String::from_utf8_lossy(&bytes);
        self.parse_str(&text);
        Ok(())
    }

    /// Looks up a localization key.
    pub fn localize(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &IndexMap<String, String> {
        &self.entries
    }
}

/// A single sound file variant inside a Bedrock `sound_definitions.json` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundVariant {
    pub name: String,
    pub volume: f32,
    pub pitch: f32,
    pub stream: bool,
    pub weight: f32,
}

/// Parsed definition for a named sound key (e.g. `"random.click"` or `"pyreact_ore.click_0"`).
#[derive(Debug, Clone, PartialEq)]
pub struct SoundDefinition {
    pub key: String,
    pub category: Option<String>,
    pub default_volume: f32,
    pub default_pitch: f32,
    pub sounds: Vec<SoundVariant>,
}

/// Merged registry of Bedrock sound definitions from `sounds/sound_definitions.json`.
#[derive(Debug, Clone, Default)]
pub struct SoundDefinitions {
    definitions: IndexMap<String, SoundDefinition>,
}

fn extract_pitch(val: Option<&Value>, fallback: f32) -> f32 {
    match val {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(fallback as f64) as f32,
        Some(Value::Array(arr)) if !arr.is_empty() => {
            arr[0].as_f64().unwrap_or(fallback as f64) as f32
        }
        _ => fallback,
    }
}

impl SoundDefinitions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads `sounds/sound_definitions.json` bottom-up across the pack stack.
    pub fn load_from_stack(stack: &ResourcePackStack) -> Self {
        let mut defs = Self::new();
        for path in stack.resolve_all_files("sounds/sound_definitions.json") {
            let _ = defs.load_file(&path);
        }
        defs
    }

    /// Merges definitions from a parsed `sound_definitions.json` `Value`.
    pub fn parse_value(&mut self, val: &Value) {
        let Some(root_obj) = val.as_object() else {
            return;
        };
        let defs_obj = root_obj
            .get("sound_definitions")
            .and_then(Value::as_object)
            .unwrap_or(root_obj);

        for (key, entry_val) in defs_obj {
            if key == "format_version" {
                continue;
            }
            let Some(entry) = entry_val.as_object() else {
                continue;
            };
            let category = entry
                .get("category")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let def_pitch = extract_pitch(entry.get("pitch"), 1.0);
            let def_volume = entry
                .get("volume")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .unwrap_or(1.0);

            let mut variants = Vec::new();
            if let Some(arr) = entry.get("sounds").and_then(Value::as_array) {
                for item in arr {
                    match item {
                        Value::String(name) => {
                            variants.push(SoundVariant {
                                name: name.clone(),
                                volume: def_volume,
                                pitch: def_pitch,
                                stream: false,
                                weight: 1.0,
                            });
                        }
                        Value::Object(sobj) => {
                            let name = sobj
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let volume = sobj
                                .get("volume")
                                .and_then(Value::as_f64)
                                .map(|v| v as f32)
                                .unwrap_or(def_volume);
                            let pitch = extract_pitch(sobj.get("pitch"), def_pitch);
                            let stream = sobj
                                .get("stream")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let weight = sobj
                                .get("weight")
                                .and_then(Value::as_f64)
                                .map(|v| v as f32)
                                .unwrap_or(1.0);
                            variants.push(SoundVariant {
                                name,
                                volume,
                                pitch,
                                stream,
                                weight,
                            });
                        }
                        _ => {}
                    }
                }
            }

            let default_volume = variants
                .first()
                .map(|v| v.volume)
                .unwrap_or(def_volume);
            let default_pitch = variants
                .first()
                .map(|v| v.pitch)
                .unwrap_or(def_pitch);

            self.definitions.insert(
                key.clone(),
                SoundDefinition {
                    key: key.clone(),
                    category,
                    default_volume,
                    default_pitch,
                    sounds: variants,
                },
            );
        }
    }

    /// Reads and merges a `sound_definitions.json` file from disk.
    pub fn load_file(&mut self, path: &Path) -> Result<(), JsonUiError> {
        let val = parse_jsonc_file(path)?;
        self.parse_value(&val);
        Ok(())
    }

    /// Returns whether a sound definition key exists.
    pub fn contains(&self, key: &str) -> bool {
        self.definitions.contains_key(key)
    }

    /// Looks up a sound definition by key.
    pub fn get(&self, key: &str) -> Option<&SoundDefinition> {
        self.definitions.get(key)
    }

    pub fn len(&self) -> usize {
        self.definitions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }

    pub fn definitions(&self) -> &IndexMap<String, SoundDefinition> {
        &self.definitions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_sidecar_variants_and_ignores_aseprite() {
        let scalar = parse_texture_sidecar_value(&json!({
            "nineslice_size": 1,
            "base_size": [4, 4]
        }))
        .unwrap();
        assert_eq!(scalar.nineslice_size, Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(scalar.base_size, Some([4.0, 4.0]));
        assert!(!scalar.tiled);

        let array = parse_texture_sidecar_value(&json!({
            "nineslice_size": [1, 0, 1, 1],
            "base_size": [3, 2]
        }))
        .unwrap();
        assert_eq!(array.nineslice_size, Some([1.0, 0.0, 1.0, 1.0]));
        assert_eq!(array.base_size, Some([3.0, 2.0]));
        assert!(!array.tiled);

        let tiled = parse_texture_sidecar_value(&json!({
            "nineslice_size": 7,
            "base_size": [110, 14],
            "tiled": true
        }))
        .unwrap();
        assert_eq!(tiled.nineslice_size, Some([7.0, 7.0, 7.0, 7.0]));
        assert!(tiled.tiled);

        let aseprite = parse_texture_sidecar_value(&json!({
            "frames": [{"frame": {"x": 0, "y": 0}}],
            "meta": {"app": "aseprite"}
        }));
        assert!(aseprite.is_none());
    }

    #[test]
    fn parses_lang_table_with_bom_comments_and_escapes() {
        let mut lang = LangTable::new();
        lang.parse_str(
            "\u{FEFF}# comment line\n\
             ## another comment\n\
             menu.play=开始游戏\t# inline comment\r\n\
             multi.line=Line 1\\nLine 2\n\
             lead.space= %s 已应用\n",
        );
        assert_eq!(lang.localize("menu.play"), Some("开始游戏"));
        assert_eq!(lang.localize("multi.line"), Some("Line 1\\nLine 2"));
        assert_eq!(lang.localize("lead.space"), Some(" %s 已应用"));
        assert_eq!(lang.localize("missing.key"), None);
    }

    #[test]
    fn parses_sound_definitions() {
        let mut sd = SoundDefinitions::new();
        sd.parse_value(&json!({
            "format_version": "1.14.0",
            "sound_definitions": {
                "random.click": {
                    "category": "ui",
                    "sounds": [
                        {"name": "sounds/random/click", "volume": 0.2, "pitch": 1.1}
                    ]
                },
                "simple.beep": {
                    "category": "ui",
                    "sounds": ["sounds/beep"]
                }
            }
        }));
        assert!(sd.contains("random.click"));
        let click = sd.get("random.click").unwrap();
        assert_eq!(click.category.as_deref(), Some("ui"));
        assert!((click.default_volume - 0.2).abs() < 1e-6);
        assert!((click.default_pitch - 1.1).abs() < 1e-6);
        assert_eq!(click.sounds.len(), 1);

        let beep = sd.get("simple.beep").unwrap();
        assert!((beep.default_volume - 1.0).abs() < 1e-6);
        assert!((beep.default_pitch - 1.0).abs() < 1e-6);
    }
}
