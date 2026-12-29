use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde::Deserialize;

use crate::asset_provider::FontAssetProvider;
use crate::bitmap_font::BitmapFont;
use crate::error::{FontError, FontResult};
use crate::format_codes::{
    bold_draw_shift, is_thai_combining, shadow_color, shadow_offset, string_has_unicode, Color,
    FormatState, SectionCodeParser, SectionColorTable, BOLD_MEASURE_ADVANCE, ITALIC_SHEAR_X,
    SECTION_SIGN, SHADOW_BASE_OFFSET,
};
use crate::glyph::{round_to_nearest_pixel, PositionedGlyph, RasterizedGlyph, TextAlignment};
use crate::measure::{measure_text, FontSize, MeasureOptions, MeasuredText};
use crate::msdf_font::MsdfSmoothFont;
use crate::ttf_font::{TrueTypeFont, TTF_DEFAULT_TARGET_RENDER_SIZE};

/// Strip UTF-8 BOM, `//` line comments, `/* ... */` block comments, and trailing commas
/// before `}` or `]` from JSONC inputs (such as `font_metadata.json` and `_global_variables.json`).
pub fn strip_jsonc(input: &str) -> String {
    let s = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut no_comments = String::with_capacity(len);

    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while i < len {
        let b = bytes[i];
        if in_string {
            let ch = s[i..].chars().next().unwrap();
            no_comments.push(ch);
            i += ch.len_utf8();
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if b == b'"' {
            in_string = true;
            no_comments.push('"');
            i += 1;
            continue;
        }

        // Line comment `//`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    no_comments.push('\n');
                }
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            continue;
        }

        let ch = s[i..].chars().next().unwrap();
        no_comments.push(ch);
        i += ch.len_utf8();
    }

    // Second pass: remove trailing commas before `}` or `]` outside strings.
    let nb = no_comments.as_bytes();
    let nlen = nb.len();
    let mut out = String::with_capacity(nlen);
    let mut j = 0usize;
    in_string = false;
    escaped = false;

    while j < nlen {
        let b = nb[j];
        if in_string {
            let ch = no_comments[j..].chars().next().unwrap();
            out.push(ch);
            j += ch.len_utf8();
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            j += 1;
            continue;
        }

        if b == b',' {
            let mut k = j + 1;
            while k < nlen && matches!(nb[k], b' ' | b'\t' | b'\r' | b'\n') {
                k += 1;
            }
            if k < nlen && (nb[k] == b'}' || nb[k] == b']') {
                j += 1;
                continue;
            }
        }

        let ch = no_comments[j..].chars().next().unwrap();
        out.push(ch);
        j += ch.len_utf8();
    }

    out
}

/// Top-level schema of `font/font_metadata.json` (`vanilla_netease` / `vanilla`).
#[derive(Debug, Clone, Deserialize)]
pub struct FontMetadata {
    #[serde(default = "default_meta_version")]
    pub version: u32,
    #[serde(default)]
    pub fonts: Vec<FontDefinition>,
    #[serde(default)]
    pub font_aliases: Vec<FontAliasDefinition>,
}

fn default_meta_version() -> u32 {
    1
}

/// Single font entry inside `font_metadata.json["fonts"]`.
#[derive(Debug, Clone, Deserialize)]
pub struct FontDefinition {
    pub font_format: String,
    pub font_name: String,
    pub font_file: String,
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default)]
    pub target_font_render_size: Option<u8>,
    #[serde(default)]
    pub collection_index: Option<i32>,
    #[serde(default)]
    pub first_sheet_is_shared: Option<bool>,
    #[serde(default, rename = "lowPerformanceCompatible")]
    pub low_performance_compatible: Option<bool>,
    #[serde(default, rename = "isCocosFont")]
    pub is_cocos_font: Option<bool>,
    #[serde(default, rename = "isFallbackFont")]
    pub is_fallback_font: Option<bool>,
    #[serde(default, rename = "isLazyLoadCocosFont")]
    pub is_lazy_load_cocos_font: Option<bool>,
}

/// Inclusive Unicode codepoint range inside `font_aliases[*].fonts[*].font_ranges`.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub struct CodepointRange {
    pub first: u32,
    pub last: u32,
}

impl CodepointRange {
    #[inline]
    pub const fn contains(self, cp: u32) -> bool {
        cp >= self.first && cp <= self.last
    }
}

/// Single fallback reference inside `font_aliases[*].fonts`.
#[derive(Debug, Clone, Deserialize)]
pub struct FontAliasEntry {
    pub font_reference: String,
    #[serde(default)]
    pub font_scale: Option<f32>,
    #[serde(default)]
    pub font_ranges: Option<Vec<CodepointRange>>,
}

/// Font alias fallback chain inside `font_metadata.json["font_aliases"]`.
#[derive(Debug, Clone, Deserialize)]
pub struct FontAliasDefinition {
    pub alias: String,
    #[serde(default)]
    pub font_scale_factor: Option<f32>,
    #[serde(default)]
    pub font_scale_factor_override: Option<f32>,
    #[serde(default)]
    pub fonts: Vec<FontAliasEntry>,
}

impl FontMetadata {
    /// Parse `font_metadata.json` from JSONC text.
    pub fn parse_jsonc(jsonc: &str, path: &str) -> FontResult<Self> {
        let clean = strip_jsonc(jsonc);
        serde_json::from_str(&clean).map_err(|source| FontError::MetadataJson {
            path: path.to_string(),
            source,
        })
    }

    /// Look up the NetEase fallback font name (`isFallbackFont == true`, e.g. `"FZLTHJW_1"`).
    pub fn fallback_font_name(&self) -> Option<&str> {
        self.fonts
            .iter()
            .find(|f| f.is_fallback_font == Some(true))
            .map(|f| f.font_name.as_str())
    }
}

/// Internal concrete font backend managed by [`FontEngine`].
pub enum ConcreteFont {
    Bitmap(BitmapFont),
    TrueType(TrueTypeFont),
    Msdf(MsdfSmoothFont),
}

impl ConcreteFont {
    #[inline]
    pub fn line_height(&self) -> f32 {
        match self {
            ConcreteFont::Bitmap(f) => f.line_height(),
            ConcreteFont::TrueType(f) => f.line_height(),
            ConcreteFont::Msdf(f) => f.line_height(),
        }
    }

    #[inline]
    pub fn build_scale(&self) -> f32 {
        match self {
            ConcreteFont::Bitmap(f) => f.build_scale(),
            ConcreteFont::TrueType(f) => f.build_scale(),
            ConcreteFont::Msdf(f) => f.build_scale(),
        }
    }

    /// Measurement scale used by `Font::getLineLength`: Bedrock `OldSmoothFont` (`MsdfSmoothFont`)
    /// scales measured line lengths by `4.0 / 3.0` while drawing quads at `1.0` (`8.0` units),
    /// verified across NetEase 3.11 `CounterDemo` (`Count: 0`), `fuzz_seed_1` (`lbl_008`),
    /// and `fuzz_seed_2` (`lbl_021`, `lbl_048`).
    #[inline]
    pub fn measure_build_scale(&self) -> f32 {
        match self {
            ConcreteFont::Msdf(_) => 4.0_f32 / 3.0_f32,
            _ => self.build_scale(),
        }
    }

    #[inline]
    pub fn should_snap_to_pixel(&self) -> bool {
        match self {
            ConcreteFont::Bitmap(f) => f.should_snap_to_pixel(),
            ConcreteFont::TrueType(f) => f.should_snap_to_pixel(),
            ConcreteFont::Msdf(f) => f.should_snap_to_pixel(),
        }
    }

    #[inline]
    pub fn is_nearest_filter(&self) -> bool {
        matches!(self, ConcreteFont::Bitmap(_))
    }

    #[inline]
    pub fn force_unicode_default(&self) -> bool {
        match self {
            ConcreteFont::Bitmap(f) => f.force_unicode_default(),
            ConcreteFont::TrueType(_) | ConcreteFont::Msdf(_) => false,
        }
    }

    pub fn supports_char(&self, cp: u32) -> bool {
        match self {
            ConcreteFont::Bitmap(f) => f.supports_char(cp),
            ConcreteFont::TrueType(f) => f.supports_char(cp),
            ConcreteFont::Msdf(f) => f.supports_char(cp),
        }
    }

    pub fn char_width(&self, cp: u32, force_unicode: bool) -> Option<f32> {
        match self {
            ConcreteFont::Bitmap(f) => Some(f.char_width(cp, force_unicode)),
            ConcreteFont::TrueType(f) => f.char_width(cp),
            ConcreteFont::Msdf(f) => f.char_width(cp),
        }
    }

    pub fn rasterize_glyph(
        &self,
        cp: u32,
        force_unicode: bool,
        px_per_font_unit: f32,
    ) -> Option<Rc<RasterizedGlyph>> {
        match self {
            ConcreteFont::Bitmap(f) => Some(f.rasterize_glyph(cp, force_unicode)),
            ConcreteFont::TrueType(f) => f.rasterize_glyph(cp, px_per_font_unit),
            ConcreteFont::Msdf(f) => f.rasterize_glyph(cp, px_per_font_unit),
        }
    }
}

/// Parameters for [`FontEngine::layout_glyphs`].
#[derive(Debug, Clone)]
pub struct TextLayoutParams<'a> {
    pub font_name: &'a str,
    pub backup_font_name: Option<&'a str>,
    pub text: &'a str,
    /// Destination bounds `[min_x, min_y, max_x, max_y]` in GUI units.
    pub rect: [f32; 4],
    pub font_size: FontSize,
    pub font_scale_factor: f32,
    pub line_padding: f32,
    pub alignment: TextAlignment,
    pub base_color: Color,
    /// Optional explicit reset color for `§r` (all-zero falls back to `base_color`).
    pub reset_color: Color,
    pub shadow: bool,
    /// Shadow offset in font-local units (defaults to `[0.65, 0.65]`).
    pub shadow_offset: [f32; 2],
    pub show_color_symbol: bool,
    /// Current `GuiData.mGuiScale` (`1.0..=8.0`), used for pixel snapping & glyph raster resolution.
    pub gui_scale: f32,
}

impl<'a> TextLayoutParams<'a> {
    pub fn new(font_name: &'a str, text: &'a str, rect: [f32; 4]) -> Self {
        Self {
            font_name,
            backup_font_name: None,
            text,
            rect,
            font_size: FontSize::Normal,
            font_scale_factor: 1.0,
            line_padding: 0.0,
            alignment: TextAlignment::Left,
            base_color: Color::WHITE,
            reset_color: Color::TRANSPARENT,
            shadow: false,
            shadow_offset: SHADOW_BASE_OFFSET,
            show_color_symbol: false,
            gui_scale: 1.0,
        }
    }
}

/// Complete positioned text layout returned by [`FontEngine::layout_glyphs`].
#[derive(Debug, Clone)]
pub struct TextLayout {
    /// Active resolved font name (primary or switched backup).
    pub active_font: String,
    /// Effective total scale (`build_scale * font_scale_factor * font_size.multiplier()`).
    pub total_scale: f32,
    /// Whether the string triggered Unicode mode.
    pub force_unicode: bool,
    /// Ordered glyph quads (all shadow quads first, then all foreground quads).
    pub glyphs: Vec<PositionedGlyph>,
}

/// Unified Bedrock/NetEase font repository, alias resolver, formatting engine,
/// glyph layout generator, and UI text measurement host.
pub struct FontEngine {
    provider: Rc<dyn FontAssetProvider>,
    metadata: Option<FontMetadata>,
    font_defs: HashMap<String, FontDefinition>,
    aliases: HashMap<String, FontAliasDefinition>,
    fallback_font_name: Option<String>,
    parser: SectionCodeParser,
    /// Mirrors Bedrock global `byte_14CF4C78`: forces `UnicodeFont` (`glyph_XX.png`) on `BitmapFont`
    /// and unicode shadow offset (`0.7692308f`) in CJK locales (`zh_CN`, `ja_JP`, `ko_KR`).
    global_force_unicode: bool,
    /// When true (CJK locales), `"font_type": "smooth"` resolves to `SmoothFontWithHangulFallback`
    /// (routing CJK `U+4E00..U+9FFF` through `UnicodeFont` `glyph_XX.png` and ASCII through `OldSmoothFont`).
    use_cjk_smooth_alias: bool,
    /// Lazily loaded concrete fonts keyed by canonical font name.
    fonts: RefCell<HashMap<String, Option<Rc<ConcreteFont>>>>,
}

impl FontEngine {
    /// Initialize a [`FontEngine`] from a [`FontAssetProvider`].
    ///
    /// - Parses `font/font_metadata.json` from the highest-priority pack (`vanilla_netease`
    ///   overrides `vanilla` automatically when using `DirStackFontProvider`).
    /// - Applies runtime `§` color overrides from `ui/_global_variables.json` if present
    ///   (falling back to compiled-in NetEase 3.11 defaults).
    /// - Concrete font files (`.png`, `.ttf`, `.fontdata`, `remapping.dat`) are loaded lazily
    ///   on first use.
    pub fn new<P: FontAssetProvider + 'static>(provider: P) -> FontResult<Self> {
        Self::from_rc(Rc::new(provider))
    }

    /// Initialize a [`FontEngine`] sharing an existing `Rc<dyn FontAssetProvider>`.
    pub fn from_rc(provider: Rc<dyn FontAssetProvider>) -> FontResult<Self> {
        let mut metadata = None;
        let mut font_defs = HashMap::new();
        let mut aliases = HashMap::new();
        let mut fallback_font_name = None;

        if let Some(bytes) = provider.read_bytes("font/font_metadata.json") {
            let text = String::from_utf8_lossy(&bytes);
            let meta = FontMetadata::parse_jsonc(&text, "font/font_metadata.json")?;
            fallback_font_name = meta.fallback_font_name().map(ToOwned::to_owned);
            for def in &meta.fonts {
                font_defs.insert(def.font_name.clone(), def.clone());
            }
            for alias in &meta.font_aliases {
                aliases.insert(alias.alias.clone(), alias.clone());
            }
            metadata = Some(meta);
        }

        let mut color_table = SectionColorTable::netease_311_defaults();
        if let Some(bytes) = provider.read_bytes("ui/_global_variables.json") {
            let text = String::from_utf8_lossy(&bytes);
            let _ = color_table.apply_color_overrides_from_jsonc(&text);
        }

        Ok(Self {
            provider,
            metadata,
            font_defs,
            aliases,
            fallback_font_name,
            parser: SectionCodeParser::new(color_table),
            global_force_unicode: false,
            use_cjk_smooth_alias: false,
            fonts: RefCell::new(HashMap::new()),
        })
    }

    /// Configure locale-specific NetEase 3.11 font routing (`zh_*`, `ja_*`, `ko_*` enable
    /// Bedrock global `force_unicode` `byte_14CF4C78` and `SmoothFontWithHangulFallback`).
    pub fn set_locale(&mut self, locale: &str) {
        let loc = locale.to_ascii_lowercase();
        let is_cjk = loc.starts_with("zh") || loc.starts_with("ja") || loc.starts_with("ko");
        self.global_force_unicode = is_cjk;
        self.use_cjk_smooth_alias = is_cjk;
    }

    /// Explicitly toggle Bedrock's global `force_unicode` flag (`byte_14CF4C78`).
    pub fn set_global_force_unicode(&mut self, enabled: bool) {
        self.global_force_unicode = enabled;
    }

    /// Whether global `force_unicode` (`byte_14CF4C78`) is enabled.
    pub fn global_force_unicode(&self) -> bool {
        self.global_force_unicode
    }

    /// Access the parsed `font_metadata.json`, if loaded.
    pub fn metadata(&self) -> Option<&FontMetadata> {
        self.metadata.as_ref()
    }

    /// Access the NetEase fallback font name (`isFallbackFont == true`, e.g. `"FZLTHJW_1"`).
    pub fn fallback_font_name(&self) -> Option<&str> {
        self.fallback_font_name.as_deref()
    }

    /// Access the active 28-entry `§` color palette.
    pub fn color_table(&self) -> &SectionColorTable {
        self.parser.palette()
    }

    /// Mutably access the 28-entry `§` color palette (e.g. to apply runtime `_global_variables.json` overrides).
    pub fn color_table_mut(&mut self) -> &mut SectionColorTable {
        self.parser.palette_mut()
    }

    /// Register a pre-built [`ConcreteFont`] directly under `name` (useful for tests or custom fonts).
    pub fn register_font<S: Into<String>>(&self, name: S, font: ConcreteFont) {
        self.fonts
            .borrow_mut()
            .insert(name.into(), Some(Rc::new(font)));
    }

    /// Map JsonUI `"font_type"` strings (`"default"`, `"unicode"`, `"smooth"`, `"rune"`,
    /// `"MinecraftSeven"`, `"MinecraftTen"`, etc.) to their canonical repository/alias name.
    pub fn canonical_font_name<'a>(&self, font_type: &'a str) -> &'a str {
        match font_type {
            "" | "default" => {
                if self.aliases.contains_key("UIFont") {
                    "UIFont"
                } else {
                    "DefaultFont"
                }
            }
            "unicode" => "UnicodeFont",
            "smooth" => {
                if self.aliases.contains_key("SmoothFontLatin") {
                    "SmoothFontLatin"
                } else if self.font_defs.contains_key("OldSmoothFont") {
                    "OldSmoothFont"
                } else {
                    "UnicodeFont"
                }
            }
            "rune" => "RuneFont",
            other => other,
        }
    }

    /// Obtain the primary concrete font backing `font_name` (used for `line_height`,
    /// `build_scale`, `should_snap_to_pixel`).
    pub fn primary_concrete_font(&self, font_name: &str) -> Option<Rc<ConcreteFont>> {
        let canonical = self.canonical_font_name(font_name);
        self.resolve_primary_recursive(canonical, 0)
            .or_else(|| self.load_concrete("default8"))
    }

    /// Line height in font-local units for `font_name`.
    pub fn line_height(&self, font_name: &str) -> f32 {
        self.primary_concrete_font(font_name)
            .map(|f| f.line_height())
            .unwrap_or(10.0)
    }

    /// Build scale (`1.0` for Bitmap/MSDF, `4.0/3.0` for TrueType) for `font_name`.
    pub fn build_scale(&self, font_name: &str) -> f32 {
        self.primary_concrete_font(font_name)
            .map(|f| f.build_scale())
            .unwrap_or(1.0)
    }

    /// `shouldSnapToPixel()` (`true` for BitmapFont, `false` for TrueType/MSDF) for `font_name`.
    pub fn should_snap_to_pixel(&self, font_name: &str) -> bool {
        self.primary_concrete_font(font_name)
            .map(|f| f.should_snap_to_pixel())
            .unwrap_or(true)
    }

    /// Exact alias-level scale factor override (e.g. `SmoothSmall` `font_scale_factor`).
    pub fn alias_scale_factor(&self, font_name: &str) -> f32 {
        let canonical = self.canonical_font_name(font_name);
        self.aliases
            .get(canonical)
            .and_then(|a| a.font_scale_factor_override.or(a.font_scale_factor))
            .unwrap_or(1.0)
    }

    /// Strict glyph availability check (`Font::supportsChar`, `0x6ee3be0` / `0x6e4e004`).
    /// Does NOT include the global fallback font, so `backup_font_type` switching works faithfully.
    pub fn supports_char(&self, font_name: &str, cp: u32) -> bool {
        if cp == b'\n' as u32 || cp == b'\r' as u32 || cp == 0x20 || cp == 0xA0 || cp == 0x00 {
            return true;
        }
        if is_thai_combining(cp) {
            return true;
        }
        let canonical = self.canonical_font_name(font_name);
        self.resolve_char_strict(canonical, cp, 0).is_some()
    }

    /// `Font::supportsString` (`0x6ef6ed4`): returns `true` iff every visible non-`§` codepoint
    /// in `text` is supported by `font_name`.
    pub fn supports_string(&self, font_name: &str, text: &str) -> bool {
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if ch == SECTION_SIGN {
                let _ = chars.next();
                continue;
            }
            if !self.supports_char(font_name, ch as u32) {
                return false;
            }
        }
        true
    }

    /// Resolve active font with `backup_font_type` switching (`spec_04` Sections 4.4 & 6.3, `0x6f4d96c`):
    /// - In CJK locales (`use_cjk_smooth_alias == true`), `"smooth"` (`SmoothFontLatin`) falls back
    ///   for the ENTIRE string to `"UnicodeFont"` (the default `backup_font_type` per `spec_04` §4.4)
    ///   whenever `text` contains any non-ASCII Unicode codepoint (verified pixel-for-pixel on
    ///   NetEase 3.11 `atomic_20_text_smooth_msdf` lines 0–4 and `CounterDemo`).
    /// - Otherwise, if `primary` lacks any glyph in `text` AND `backup` supports the entire string,
    ///   returns `backup`; else returns `primary`.
    pub fn resolve_active_font<'a>(
        &self,
        primary: &'a str,
        backup: Option<&'a str>,
        text: &str,
    ) -> &'a str {
        if self.use_cjk_smooth_alias
            && matches!(primary, "smooth" | "SmoothFontLatin")
            && string_has_unicode(text)
        {
            return match backup {
                Some(b) if !b.is_empty() && self.supports_string(b, text) => b,
                _ => "UnicodeFont",
            };
        }
        if let Some(backup_name) = backup {
            if !backup_name.is_empty()
                && !self.supports_string(primary, text)
                && self.supports_string(backup_name, text)
            {
                return backup_name;
            }
        } else if !matches!(primary, "" | "default" | "unicode" | "UnicodeFont" | "UIFont" | "DefaultFont" | "rune" | "RuneFont")
            && !self.supports_string(primary, text)
            && self.supports_string("UnicodeFont", text)
        {
            // Default `backup_font_type = "UnicodeFont"` (`spec_04` §4.4): switches TTF aliases
            // like `MinecraftSeven` / `MinecraftTen` to `UnicodeFont` when `text` has unsupported CJK glyphs.
            return "UnicodeFont";
        }
        primary
    }

    /// Measure a single character's advance width in font-local units (with fallback chain).
    pub fn char_width(&self, font_name: &str, cp: u32, force_unicode: bool) -> f32 {
        let cp = if cp == 0xA0 || cp == 0x00 { 0x20 } else { cp };
        let canonical = self.canonical_font_name(font_name);
        if let Some((font, entry_scale)) = self.resolve_char_with_fallback(canonical, cp) {
            if let Some(w) = font.char_width(cp, force_unicode) {
                return w * entry_scale;
            }
        }
        4.0
    }

    /// Exact `Font::getLineLength(text, show_color_symbol, effective_font_scale)` (`0x6ef6aa8`):
    /// - Accumulates float width across codepoints, tracking `max_w` across `'\n'`.
    /// - Skips Thai combining marks (`0.0` width).
    /// - Under `§l` (bold), ALWAYS adds **`+1.0f`** per visible glyph with `char_w > 0.0`
    ///   (regardless of ASCII vs Unicode!).
    /// - Color codes do NOT clear bold; only `§r` does.
    /// - Returns `max((max_w * total_scale).ceil() as i32, (cur_w * total_scale).ceil() as i32) as f32`
    ///   where `total_scale = effective_font_scale * build_scale`.
    pub fn get_line_length(
        &self,
        font_name: &str,
        text: &str,
        effective_font_scale: f32,
        show_color_symbol: bool,
    ) -> f32 {
        self.get_line_length_i32(font_name, text, effective_font_scale, show_color_symbol) as f32
    }

    /// Integer-ceiled form of [`Self::get_line_length`] matching ARM64 `FCVTPS` at `0x6ef6e38`.
    pub fn get_line_length_i32(
        &self,
        font_name: &str,
        text: &str,
        effective_font_scale: f32,
        show_color_symbol: bool,
    ) -> i32 {
        self.get_line_length_i32_with_state(
            font_name,
            text,
            effective_font_scale,
            show_color_symbol,
            false,
            false,
        )
    }

    fn get_line_length_i32_with_state(
        &self,
        font_name: &str,
        text: &str,
        effective_font_scale: f32,
        show_color_symbol: bool,
        initial_bold: bool,
        force_unicode_override: bool,
    ) -> i32 {
        if text.is_empty() || effective_font_scale <= 0.0 {
            return 0;
        }
        let font_name = self.resolve_active_font(font_name, None, text);
        let primary = self.primary_concrete_font(font_name);
        let build_scale = primary
            .as_ref()
            .map(|f| f.measure_build_scale())
            .unwrap_or(1.0);
        let force_unicode = force_unicode_override
            || self.global_force_unicode
            || string_has_unicode(text)
            || primary
                .as_ref()
                .map(|f| f.force_unicode_default())
                .unwrap_or(false);
        let total_scale =
            effective_font_scale * self.alias_scale_factor(font_name) * build_scale;

        let mut max_w = 0.0_f32;
        let mut cur_w = 0.0_f32;
        let mut bold = initial_bold;

        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if ch == '\n' {
                if cur_w > max_w {
                    max_w = cur_w;
                }
                cur_w = 0.0;
                continue;
            }
            if ch == '\r' {
                continue;
            }
            if ch == SECTION_SIGN {
                if let Some(code) = chars.next() {
                    if show_color_symbol {
                        let w1 = self.char_width(font_name, SECTION_SIGN as u32, force_unicode);
                        cur_w += w1;
                        if w1 > 0.0 && bold {
                            cur_w += BOLD_MEASURE_ADVANCE;
                        }
                        let w2 = self.char_width(font_name, code as u32, force_unicode);
                        cur_w += w2;
                        if w2 > 0.0 && bold {
                            cur_w += BOLD_MEASURE_ADVANCE;
                        }
                    }
                    match code.to_ascii_lowercase() {
                        'l' => bold = true,
                        'r' => bold = false,
                        _ => {}
                    }
                } else if show_color_symbol {
                    let w1 = self.char_width(font_name, SECTION_SIGN as u32, force_unicode);
                    cur_w += w1;
                    if w1 > 0.0 && bold {
                        cur_w += BOLD_MEASURE_ADVANCE;
                    }
                }
                continue;
            }

            let cp = ch as u32;
            if is_thai_combining(cp) {
                continue;
            }
            let w = self.char_width(font_name, cp, force_unicode);
            cur_w += w;
            if w > 0.0 && bold {
                cur_w += BOLD_MEASURE_ADVANCE;
            }
        }

        let a = (max_w * total_scale).ceil() as i32;
        let b = (cur_w * total_scale).ceil() as i32;
        a.max(b)
    }

    /// Measure, word-wrap, and optionally truncate/auto-scale text using exact
    /// `MinecraftUIMeasureStrategy::measureText` (`0x8af8cbc`).
    pub fn measure_text(
        &self,
        font_name: &str,
        text: &str,
        options: &MeasureOptions,
    ) -> MeasuredText {
        measure_text(self, font_name, text, options)
    }

    /// Lay out every shadow & foreground glyph quad in GUI coordinates, ready for `mcui-render`:
    /// - Resolves `backup_font_type` switching
    /// - Applies `flushText`'s `+1.0f` GUI-unit top inset (`0x8afc140`)
    /// - Snaps origin via `truncf` when `should_snap_to_pixel()` is true
    /// - Computes `left`/`center`/`right` per-line offsets (`0x8afce0c`, `0x8afc398`)
    /// - Applies `line_padding * 0.5f` vertical start offset (`0x6ef7c40`)
    /// - Emits shadow pass FIRST (`(0.25, 0.25, 0.25, 1.0)` tint at `shadow_offset * (1.0 | 0.7692308)`)
    /// - Emits bold double-draw at `+1.0f` (ASCII) / `+0.5f` (Unicode) (`0x6ef8480`)
    /// - Emits italic `±1.0f * total_scale` X-shear (`0x6ef8c5c`)
    /// - Overlays Thai combining marks without net advance (`0x6ef81e8`)
    pub fn layout_glyphs(&self, params: &TextLayoutParams<'_>) -> TextLayout {
        let active_name =
            self.resolve_active_font(params.font_name, params.backup_font_name, params.text);
        let canonical = self.canonical_font_name(active_name);
        let primary = self.primary_concrete_font(active_name);
        let build_scale = primary.as_ref().map(|f| f.build_scale()).unwrap_or(1.0);
        let line_height = primary.as_ref().map(|f| f.line_height()).unwrap_or(10.0);
        let snap = primary
            .as_ref()
            .map(|f| f.should_snap_to_pixel())
            .unwrap_or(true);
        let effective_font_size = params.font_scale_factor * params.font_size.multiplier();
        let total_scale =
            effective_font_size * self.alias_scale_factor(active_name) * build_scale;

        let has_unicode = string_has_unicode(params.text);
        let force_unicode = has_unicode
            || self.global_force_unicode
            || primary
                .as_ref()
                .map(|f| f.force_unicode_default())
                .unwrap_or(false);

        if params.base_color.a <= 0.0 || total_scale <= 0.0 || params.text.is_empty() {
            return TextLayout {
                active_font: active_name.to_string(),
                total_scale,
                force_unicode,
                glyphs: Vec::new(),
            };
        }

        let gui_scale = params.gui_scale.max(0.25);
        let inv_gui_scale = 1.0_f32 / gui_scale;
        let px_per_font_unit = total_scale * gui_scale;

        // `UIRenderContext::flushText` (`0x8afc140`): +1.0f GUI-unit top inset, then snap in
        // font-local coords (`0x8afc168`, verified exact across all 33 NetEase 3.11 screens).
        let mut draw_x = params.rect[0] / total_scale;
        let mut draw_y = (params.rect[1] + 1.0_f32) / total_scale;
        if snap {
            draw_x = round_to_nearest_pixel(gui_scale, inv_gui_scale, draw_x);
            draw_y = round_to_nearest_pixel(gui_scale, inv_gui_scale, draw_y);
        }

        // `sub_8AFCE0C`: box horizontal offset for right/center alignment
        let box_w = params.rect[2] - params.rect[0];
        let box_offset = match params.alignment {
            TextAlignment::Left => 0.0,
            TextAlignment::Right => {
                round_to_nearest_pixel(gui_scale, inv_gui_scale, box_w / total_scale)
            }
            TextAlignment::Center => {
                round_to_nearest_pixel(gui_scale, inv_gui_scale, box_w / (2.0 * total_scale))
            }
        };

        let sh_off = shadow_offset(params.shadow_offset, has_unicode || self.global_force_unicode);
        let lines: Vec<&str> = params.text.split('\n').collect();

        let mut shadow_quads = Vec::new();
        let mut fg_quads = Vec::new();
        let mut state = FormatState::new(params.base_color);
        let mut styled_line = Vec::new();
        let mut obf_seed = 0x9E37_79B9u32;

        for (line_idx, line_str) in lines.iter().enumerate() {
            let line_start_bold = state.bold;
            styled_line.clear();
            self.parser.parse_with_state(
                line_str,
                params.base_color,
                params.reset_color,
                params.show_color_symbol,
                &mut state,
                &mut styled_line,
            );

            let line_off = match params.alignment {
                TextAlignment::Left => 0.0,
                TextAlignment::Right => {
                    let lw = self.get_line_length_i32_with_state(
                        active_name,
                        line_str,
                        effective_font_size,
                        params.show_color_symbol,
                        line_start_bold,
                        force_unicode,
                    ) as f32;
                    round_to_nearest_pixel(gui_scale, inv_gui_scale, lw / total_scale)
                }
                TextAlignment::Center => {
                    let lw = self.get_line_length_i32_with_state(
                        active_name,
                        line_str,
                        effective_font_size,
                        params.show_color_symbol,
                        line_start_bold,
                        force_unicode,
                    ) as f32;
                    round_to_nearest_pixel(gui_scale, inv_gui_scale, lw / (2.0 * total_scale))
                }
            };

            let mut cursor_x = (box_offset - line_off) + draw_x;
            let cursor_y = ((params.line_padding + line_height) * (line_idx as f32))
                + draw_y
                + params.line_padding * 0.5;

            for sc in &styled_line {
                if sc.ch == '\r' {
                    continue;
                }
                let raw_cp = sc.ch as u32;
                let cp = if raw_cp == 0xA0 || raw_cp == 0x00 {
                    0x20
                } else {
                    raw_cp
                };

                // Obfuscated substitution (`0x6ef83dc` / `0x6ef8534`) preserves original advance width
                let (render_cp, orig_advance_override) = if sc.obfuscated && cp != 0x20 {
                    obf_seed = obf_seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    if force_unicode {
                        let orig_w = self.char_width(active_name, cp, force_unicode);
                        ('.' as u32, Some(orig_w))
                    } else if let Some((font, _)) = self.resolve_char_with_fallback(canonical, cp) {
                        let sub_cp = match font.as_ref() {
                            ConcreteFont::Bitmap(bf) => bf.obfuscated_ascii_substitute(cp, obf_seed),
                            _ => cp,
                        };
                        let orig_w = self.char_width(active_name, cp, force_unicode);
                        (sub_cp, Some(orig_w))
                    } else {
                        (cp, None)
                    }
                } else {
                    (cp, None)
                };

                let Some((font, entry_scale)) =
                    self.resolve_char_with_fallback(canonical, render_cp)
                else {
                    continue;
                };
                let Some(glyph) =
                    font.rasterize_glyph(render_cp, force_unicode, px_per_font_unit * entry_scale)
                else {
                    continue;
                };

                let adv = orig_advance_override.unwrap_or(glyph.advance * entry_scale);

                // Thai combining mark (`0x6ef81e8`): back up cursor by char width before drawing
                // so it overlays the preceding base glyph with zero net advance.
                if is_thai_combining(cp) {
                    cursor_x -= adv;
                }

                let italic_shear_gui = if sc.italic {
                    ITALIC_SHEAR_X * total_scale * entry_scale
                } else {
                    0.0
                };
                let fg_color = if glyph.is_color {
                    Color::new(1.0, 1.0, 1.0, sc.color.a)
                } else {
                    sc.color
                };
                let sh_color = shadow_color(fg_color);
                let nearest_filter = font.is_nearest_filter();

                let draw_passes: usize = if sc.bold && !is_thai_combining(cp) && cp != 0x20 {
                    2
                } else {
                    1
                };
                let b_shift = bold_draw_shift(cp, force_unicode);

                if glyph.width > 0 && glyph.height > 0 {
                    let qw_gui = glyph.quad_w * entry_scale * total_scale;
                    let qh_gui = glyph.quad_h * entry_scale * total_scale;
                    for pass in 0..draw_passes {
                        let pass_shift = if pass == 1 { b_shift } else { 0.0 };
                        let gx = cursor_x + pass_shift + glyph.x_off * entry_scale;
                        let gy = cursor_y + glyph.y_off * entry_scale;

                        if params.shadow {
                            shadow_quads.push(PositionedGlyph {
                                x: (gx + sh_off[0]) * total_scale,
                                y: (gy + sh_off[1]) * total_scale,
                                w: qw_gui,
                                h: qh_gui,
                                italic_shear_x: italic_shear_gui,
                                color: sh_color,
                                is_shadow: true,
                                nearest_filter,
                                codepoint: render_cp,
                                bitmap: Rc::clone(&glyph),
                            });
                        }

                        fg_quads.push(PositionedGlyph {
                            x: gx * total_scale,
                            y: gy * total_scale,
                            w: qw_gui,
                            h: qh_gui,
                            italic_shear_x: italic_shear_gui,
                            color: fg_color,
                            is_shadow: false,
                            nearest_filter,
                            codepoint: render_cp,
                            bitmap: Rc::clone(&glyph),
                        });
                    }
                }

                // Advance cursor: in `_drawText` (`0x6ef8480`), bold adds `bold_shift`
                // (`+1.0f` ASCII / `+0.5f` Unicode) to the cursor advance!
                if !is_thai_combining(cp) {
                    cursor_x += adv;
                    if sc.bold && adv > 0.0 {
                        cursor_x += b_shift;
                    }
                } else {
                    // Restore cursor back to end of previous base glyph
                    cursor_x += adv;
                }
            }
        }

        // Shadow pass strictly precedes foreground pass (`0x6ef9e18`).
        shadow_quads.extend(fg_quads);

        TextLayout {
            active_font: active_name.to_string(),
            total_scale,
            force_unicode,
            glyphs: shadow_quads,
        }
    }

    fn resolve_primary_recursive(&self, name: &str, depth: usize) -> Option<Rc<ConcreteFont>> {
        if depth > 8 {
            return None;
        }
        if let Some(alias) = self.aliases.get(name) {
            // Prefer the last unranged entry (matches MinecraftSeven, MinecraftTen, SmoothFontLatin, UIFont)
            for entry in alias.fonts.iter().rev() {
                let is_unranged = entry
                    .font_ranges
                    .as_ref()
                    .map(|r| r.is_empty())
                    .unwrap_or(true);
                if is_unranged {
                    if let Some(f) = self.resolve_primary_recursive(&entry.font_reference, depth + 1)
                    {
                        return Some(f);
                    }
                }
            }
            for entry in &alias.fonts {
                if let Some(f) = self.resolve_primary_recursive(&entry.font_reference, depth + 1) {
                    return Some(f);
                }
            }
            return None;
        }
        self.load_concrete(name)
    }

    /// Resolve a codepoint strictly within `name` (alias chain or direct font),
    /// respecting the 256-char / later-entry override rule without global fallback.
    fn resolve_char_strict(
        &self,
        name: &str,
        cp: u32,
        depth: usize,
    ) -> Option<(Rc<ConcreteFont>, f32)> {
        if depth > 8 {
            return None;
        }
        if let Some(alias) = self.aliases.get(name) {
            // Pass 1: explicitly ranged entries take priority over unranged base entries
            // (matches `SmoothFontWithHangulFallback`, `MinecraftSeven`, `MinecraftTen`, `SmoothFontLatin`).
            for entry in alias.fonts.iter().rev() {
                let Some(ranges) = &entry.font_ranges else {
                    continue;
                };
                if ranges.is_empty() || !ranges.iter().any(|r| r.contains(cp)) {
                    continue;
                }
                if let Some((font, sub_scale)) =
                    self.resolve_char_strict(&entry.font_reference, cp, depth + 1)
                {
                    let scale = sub_scale * entry.font_scale.unwrap_or(1.0);
                    return Some((font, scale));
                }
            }
            // Pass 2: unranged entries (later entry overrides earlier).
            for entry in alias.fonts.iter().rev() {
                if let Some(ranges) = &entry.font_ranges {
                    if !ranges.is_empty() {
                        continue;
                    }
                }
                if let Some((font, sub_scale)) =
                    self.resolve_char_strict(&entry.font_reference, cp, depth + 1)
                {
                    let scale = sub_scale * entry.font_scale.unwrap_or(1.0);
                    return Some((font, scale));
                }
            }
            return None;
        }

        let font = self.load_concrete(name)?;
        if font.supports_char(cp) {
            Some((font, 1.0))
        } else {
            None
        }
    }

    /// Resolve a codepoint using `name`, then NetEase `isFallbackFont` (`FZLTHJW_1`),
    /// then `UnicodeFont`/`default8` as last-resort fallback so glyphs never vanish.
    fn resolve_char_with_fallback(
        &self,
        canonical_name: &str,
        cp: u32,
    ) -> Option<(Rc<ConcreteFont>, f32)> {
        if let Some(hit) = self.resolve_char_strict(canonical_name, cp, 0) {
            return Some(hit);
        }
        if let Some(fb) = self.fallback_font_name.as_deref() {
            if fb != canonical_name {
                if let Some(hit) = self.resolve_char_strict(fb, cp, 0) {
                    return Some(hit);
                }
            }
        }
        if canonical_name != "default8" && canonical_name != "UnicodeFont" {
            if let Some(f) = self.load_concrete("default8") {
                if f.supports_char(cp) {
                    return Some((f, 1.0));
                }
            }
        }
        self.resolve_primary_recursive(canonical_name, 0)
            .or_else(|| self.load_concrete("default8"))
            .map(|f| (f, 1.0))
    }

    fn load_concrete(&self, name: &str) -> Option<Rc<ConcreteFont>> {
        if let Some(cached) = self.fonts.borrow().get(name) {
            return cached.clone();
        }

        let loaded: Option<Rc<ConcreteFont>> = match name {
            "default8" | "DefaultFont" | "UIFont" | "UnicodeFont" => {
                BitmapFont::load_default(Rc::clone(&self.provider), false)
                    .ok()
                    .map(|f| Rc::new(ConcreteFont::Bitmap(f)))
            }
            "RuneFont" | "rune" => BitmapFont::load_rune(Rc::clone(&self.provider))
                .ok()
                .map(|f| Rc::new(ConcreteFont::Bitmap(f))),
            _ => {
                if let Some(def) = self.font_defs.get(name) {
                    self.load_from_definition(def)
                } else {
                    None
                }
            }
        };

        self.fonts
            .borrow_mut()
            .insert(name.to_string(), loaded.clone());
        loaded
    }

    fn load_from_definition(&self, def: &FontDefinition) -> Option<Rc<ConcreteFont>> {
        match def.font_format.to_ascii_lowercase().as_str() {
            "ttf" | "otf" | "ttc" => {
                let face_idx = def.collection_index.unwrap_or(0).max(0) as u32;
                let render_size = def
                    .target_font_render_size
                    .unwrap_or(TTF_DEFAULT_TARGET_RENDER_SIZE);
                TrueTypeFont::load(self.provider.as_ref(), &def.font_file, face_idx, render_size)
                    .ok()
                    .map(|f| Rc::new(ConcreteFont::TrueType(f)))
            }
            "msdf" => MsdfSmoothFont::load(Rc::clone(&self.provider), &def.font_file)
                .ok()
                .map(|f| Rc::new(ConcreteFont::Msdf(f))),
            "bitmap" => BitmapFont::load(
                Rc::clone(&self.provider),
                &def.font_file,
                Some("font/glyph_"),
                1.0,
                false,
            )
            .ok()
            .map(|f| Rc::new(ConcreteFont::Bitmap(f))),
            _ => None,
        }
    }
}
