use std::collections::HashMap;

/// Unicode Section Sign (`§`, `U+00A7`), prefix for Minecraft Bedrock formatting codes.
pub const SECTION_SIGN: char = '\u{00A7}';

/// Total number of `§` color codes in Bedrock Edition (`0..9`, `a..j`, `m`, `n`, `p`, `q`, `s..v`).
pub const COLOR_CODE_COUNT: usize = 28;

/// Shadow RGB multiplier (`xmmword_2BD4D10` at `0x6ef9e18`: `(0.25, 0.25, 0.25, 1.0)`).
pub const SHADOW_COLOR_MULTIPLIER: Color = Color::new(0.25, 0.25, 0.25, 1.0);

/// Default `TextComponent` / `UIRenderContext::drawText` shadow offset (`0x3F266666`).
pub const SHADOW_BASE_OFFSET: [f32; 2] = [0.65, 0.65];

/// Shadow offset multiplier for pure-ASCII strings (`0x6ef50d4`).
pub const SHADOW_SCALE_ASCII: f32 = 1.0;

/// Shadow offset multiplier for strings containing non-ASCII Unicode chars (`0x6ef51a0`: `1.0 / 1.3 = 0.5 / 0.65`).
pub const SHADOW_SCALE_UNICODE: f32 = 0.7692308;

/// Bold extra advance width ALWAYS added per visible character in `Font::getLineLength` (`0x6ef6cd8`).
pub const BOLD_MEASURE_ADVANCE: f32 = 1.0;

/// Bold double-draw horizontal offset & draw advance for ASCII glyphs (`0x6ef8480`).
pub const BOLD_DRAW_SHIFT_ASCII: f32 = 1.0;

/// Bold double-draw horizontal offset & draw advance for Unicode glyphs (`cp > 255 || force_unicode`, `0x6ef8480`).
pub const BOLD_DRAW_SHIFT_UNICODE: f32 = 0.5;

/// Italic X-shear magnitude in font-local units (`+1.0` top edge, `-1.0` bottom edge, `0x6ef8c5c`).
pub const ITALIC_SHEAR_X: f32 = 1.0;

/// RGBA color in `[0.0, 1.0]` floating-point space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Color = Color::new(0.0, 0.0, 0.0, 1.0);
    pub const TRANSPARENT: Color = Color::new(0.0, 0.0, 0.0, 0.0);

    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn from_array(rgba: [f32; 4]) -> Self {
        Self {
            r: rgba[0],
            g: rgba[1],
            b: rgba[2],
            a: rgba[3],
        }
    }

    #[inline]
    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    #[inline]
    pub const fn with_alpha(self, a: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }

    /// Convert to 8-bit rounded RGBA `[u8; 4]`.
    #[inline]
    pub fn to_rgba8(self) -> [u8; 4] {
        [
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }

    /// Format RGB channels as uppercase `#RRGGBB` hex string.
    pub fn to_rgb_hex(self) -> String {
        let [r, g, b, _] = self.to_rgba8();
        format!("#{:02X}{:02X}{:02X}", r, g, b)
    }

    /// Returns true if all 4 channels are zero (used by `§r` reset-color fallback).
    #[inline]
    pub fn is_all_zero(self) -> bool {
        self.r == 0.0 && self.g == 0.0 && self.b == 0.0 && self.a == 0.0
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

/// Ordered 28 valid `§` color code suffixes (`0..27`).
pub const COLOR_CODE_CHARS: [char; COLOR_CODE_COUNT] = [
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i',
    'j', 'm', 'n', 'p', 'q', 's', 't', 'u', 'v',
];

/// Corresponding 28 `_global_variables.json` variable names read by `sub_700485C`.
pub const COLOR_GLOBAL_VAR_NAMES: [&str; COLOR_CODE_COUNT] = [
    "$0_color_format",
    "$1_color_format",
    "$2_color_format",
    "$3_color_format",
    "$4_color_format",
    "$5_color_format",
    "$6_color_format",
    "$7_color_format",
    "$8_color_format",
    "$9_color_format",
    "$a_color_format",
    "$b_color_format",
    "$c_color_format",
    "$d_color_format",
    "$e_color_format",
    "$f_color_format",
    "$coin_color",
    "$material_quartz_color",
    "$material_iron_color",
    "$material_netherite_color",
    "$material_redstone_color",
    "$material_copper_color",
    "$material_gold_color",
    "$material_emerald_color",
    "$material_diamond_color",
    "$material_lapis_color",
    "$material_amethyst_color",
    "$material_resin_color",
];

/// Exact compiled-in static defaults from `libminecraftpe.so` (`0xe63c014..0xe63c178`).
pub const COMPILED_DEFAULT_COLORS: [Color; COLOR_CODE_COUNT] = [
    Color::new(0.0, 0.0, 0.0, 1.0),                 // 0: §0 #000000
    Color::new(0.0, 0.0, 0.6666667, 1.0),           // 1: §1 #0000AA
    Color::new(0.0, 0.6666667, 0.0, 1.0),           // 2: §2 #00AA00
    Color::new(0.0, 0.6666667, 0.6666667, 1.0),     // 3: §3 #00AAAA
    Color::new(0.6666667, 0.0, 0.0, 1.0),           // 4: §4 #AA0000
    Color::new(0.6666667, 0.0, 0.6666667, 1.0),     // 5: §5 #AA00AA
    Color::new(1.0, 0.6666667, 0.0, 1.0),           // 6: §6 #FFAA00
    Color::new(0.6666667, 0.6666667, 0.6666667, 1.0), // 7: §7 #AAAAAA
    Color::new(0.3333333, 0.3333333, 0.3333333, 1.0), // 8: §8 #555555
    Color::new(0.3333333, 0.3333333, 1.0, 1.0),     // 9: §9 #5555FF
    Color::new(0.3333333, 1.0, 0.3333333, 1.0),     // 10: §a #55FF55
    Color::new(0.3333333, 1.0, 1.0, 1.0),           // 11: §b #55FFFF
    Color::new(1.0, 0.3333333, 0.3333333, 1.0),     // 12: §c #FF5555
    Color::new(1.0, 0.3333333, 1.0, 1.0),           // 13: §d #FF55FF
    Color::new(1.0, 1.0, 0.3333333, 1.0),           // 14: §e #FFFF55
    Color::new(1.0, 1.0, 1.0, 1.0),                 // 15: §f #FFFFFF
    Color::new(0.8705883, 0.8392158, 0.0196078, 1.0), // 16: §g #DED605
    Color::new(0.8901961, 0.8313726, 0.8196079, 1.0), // 17: §h #E3D4D1
    Color::new(0.8078432, 0.7921569, 0.7921569, 1.0), // 18: §i #CECACA
    Color::new(0.2666667, 0.2274510, 0.2313726, 1.0), // 19: §j #443A3B
    Color::new(0.5921569, 0.0862745, 0.0274510, 1.0), // 20: §m #971607
    Color::new(0.7058824, 0.4078432, 0.3019608, 1.0), // 21: §n #B4684D
    Color::new(0.8705883, 0.6941177, 0.1764706, 1.0), // 22: §p #DEB12D
    Color::new(0.0666667, 0.6274510, 0.2117647, 1.0), // 23: §q #11A036
    Color::new(0.1725490, 0.7294118, 0.6588235, 1.0), // 24: §s #2CBAA8
    Color::new(0.1294118, 0.2862745, 0.4823530, 1.0), // 25: §t #21497B
    Color::new(0.6039216, 0.3607843, 0.7764707, 1.0), // 26: §u #9A5CC6
    Color::new(0.9254903, 0.4470589, 0.0784314, 1.0), // 27: §v #EC7214
];

/// Exact NetEase 3.11.0.499929 runtime palette after applying `vanilla/ui/_global_variables.json`
/// (`§7 = #C6C6C6`, `§g = #F0CF17`, `§v = #EB7214`).
pub const NETEASE_311_COLORS: [Color; COLOR_CODE_COUNT] = [
    Color::new(0.0, 0.0, 0.0, 1.0),       // 0: §0 #000000
    Color::new(0.0, 0.0, 0.667, 1.0),     // 1: §1 #0000AA
    Color::new(0.0, 0.667, 0.0, 1.0),     // 2: §2 #00AA00
    Color::new(0.0, 0.667, 0.667, 1.0),   // 3: §3 #00AAAA
    Color::new(0.667, 0.0, 0.0, 1.0),     // 4: §4 #AA0000
    Color::new(0.667, 0.0, 0.667, 1.0),   // 5: §5 #AA00AA
    Color::new(1.0, 0.667, 0.0, 1.0),     // 6: §6 #FFAA00
    Color::new(0.776, 0.776, 0.776, 1.0), // 7: §7 #C6C6C6 (NetEase override)
    Color::new(0.333, 0.333, 0.333, 1.0), // 8: §8 #555555
    Color::new(0.333, 0.333, 1.0, 1.0),   // 9: §9 #5555FF
    Color::new(0.333, 1.0, 0.333, 1.0),   // 10: §a #55FF55
    Color::new(0.333, 1.0, 1.0, 1.0),     // 11: §b #55FFFF
    Color::new(1.0, 0.333, 0.333, 1.0),   // 12: §c #FF5555
    Color::new(1.0, 0.333, 1.0, 1.0),     // 13: §d #FF55FF
    Color::new(1.0, 1.0, 0.333, 1.0),     // 14: §e #FFFF55
    Color::new(1.0, 1.0, 1.0, 1.0),       // 15: §f #FFFFFF
    Color::new(0.94, 0.81, 0.09, 1.0),    // 16: §g #F0CF17 (NetEase override)
    Color::new(0.89, 0.831, 0.82, 1.0),   // 17: §h #E3D4D1
    Color::new(0.808, 0.792, 0.792, 1.0), // 18: §i #CECACA
    Color::new(0.267, 0.227, 0.231, 1.0), // 19: §j #443A3B
    Color::new(0.592, 0.086, 0.027, 1.0), // 20: §m #971607
    Color::new(0.706, 0.408, 0.302, 1.0), // 21: §n #B4684D
    Color::new(0.871, 0.694, 0.176, 1.0), // 22: §p #DEB12D
    Color::new(0.067, 0.627, 0.212, 1.0), // 23: §q #11A036
    Color::new(0.173, 0.729, 0.659, 1.0), // 24: §s #2CBAA8
    Color::new(0.129, 0.286, 0.482, 1.0), // 25: §t #21497B
    Color::new(0.604, 0.361, 0.776, 1.0), // 26: §u #9A5CC6
    Color::new(0.92, 0.447, 0.078, 1.0),  // 27: §v #EB7214 (NetEase override)
];

/// Runtime 28-entry `§` color palette (`xmmword_14E7F150`).
#[derive(Debug, Clone)]
pub struct SectionColorTable {
    colors: [Color; COLOR_CODE_COUNT],
}

impl Default for SectionColorTable {
    fn default() -> Self {
        Self::netease_311_defaults()
    }
}

impl SectionColorTable {
    /// Compiled-in binary static defaults (`0xe63c014`).
    pub const fn compiled_defaults() -> Self {
        Self {
            colors: COMPILED_DEFAULT_COLORS,
        }
    }

    /// NetEase 3.11.0.499929 defaults including `_global_variables.json` overrides
    /// (`§7 = #C6C6C6`, `§g = #F0CF17`, `§v = #EB7214`).
    pub const fn netease_311_defaults() -> Self {
        Self {
            colors: NETEASE_311_COLORS,
        }
    }

    /// Read-only view of all 28 RGBA color entries.
    pub fn colors(&self) -> &[Color; COLOR_CODE_COUNT] {
        &self.colors
    }

    /// Validate and map a `§` suffix char (`'0'..='9'`, `'a'..='v'` except `k, l, o, r`)
    /// to its index `0..28`. Matches `sub_E616C84` (`§m`/`§n` resolve to Material colors
    /// BEFORE any style switch!).
    #[inline]
    pub fn color_index(code: char) -> Option<usize> {
        let c = code.to_ascii_lowercase();
        match c {
            '0'..='9' => Some((c as u32 - '0' as u32) as usize),
            'a'..='j' => Some(10 + (c as u32 - 'a' as u32) as usize),
            'm' => Some(20),
            'n' => Some(21),
            'p' => Some(22),
            'q' => Some(23),
            's' => Some(24),
            't' => Some(25),
            'u' => Some(26),
            'v' => Some(27),
            _ => None,
        }
    }

    /// Look up the RGBA color for a `§` suffix character.
    #[inline]
    pub fn get(&self, code: char) -> Option<Color> {
        Self::color_index(code).map(|idx| self.colors[idx])
    }

    /// Apply runtime color overrides from a map of `_global_variables.json` variable names
    /// (e.g. `"$7_color_format" -> [0.776, 0.776, 0.776]`). Always forces `a = 1.0f`
    /// matching `sub_7006554`.
    pub fn apply_color_overrides(&mut self, overrides: &HashMap<String, [f32; 3]>) {
        for (idx, &var_name) in COLOR_GLOBAL_VAR_NAMES.iter().enumerate() {
            if let Some(&[r, g, b]) = overrides.get(var_name) {
                self.colors[idx] = Color::new(r, g, b, 1.0);
            }
        }
    }

    /// Parse a JSONC `_global_variables.json` document and apply any matching
    /// `$*_color_format` / `$coin_color` / `$material_*_color` entries.
    pub fn apply_color_overrides_from_jsonc(&mut self, jsonc: &str) -> Result<usize, serde_json::Error> {
        let stripped = crate::font_engine::strip_jsonc(jsonc);
        let root: serde_json::Value = serde_json::from_str(&stripped)?;
        let Some(obj) = root.as_object() else {
            return Ok(0);
        };
        let mut applied = 0usize;
        for (idx, &var_name) in COLOR_GLOBAL_VAR_NAMES.iter().enumerate() {
            if let Some(arr) = obj.get(var_name).and_then(|v| v.as_array()) {
                if arr.len() >= 3 {
                    if let (Some(r), Some(g), Some(b)) =
                        (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64())
                    {
                        self.colors[idx] = Color::new(r as f32, g as f32, b as f32, 1.0);
                        applied += 1;
                    }
                }
            }
        }
        Ok(applied)
    }
}

/// Active formatting state tracked across a rendered string.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FormatState {
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub obfuscated: bool,
}

impl FormatState {
    pub fn new(base_color: Color) -> Self {
        Self {
            color: base_color,
            bold: false,
            italic: false,
            obfuscated: false,
        }
    }

    /// Apply a `§` suffix character to this state according to Bedrock's exact rules:
    /// - Color codes (including `§m` redstone and `§n` copper!) replace RGB ONLY,
    ///   preserving `base_color.a`, and do NOT clear `bold`/`italic`/`obfuscated`.
    /// - `§k` enables obfuscated, `§l` enables bold, `§o` enables italic.
    /// - `§r` resets color to `reset_color` (or `base_color` if `reset_color` is all-zero)
    ///   and clears all style flags.
    pub fn apply_code(
        &mut self,
        code: char,
        palette: &SectionColorTable,
        base_color: Color,
        reset_color: Color,
    ) -> FormatCodeKind {
        // Material & standard color codes take strict precedence over style switch (`sub_E616C84`).
        if let Some(c) = palette.get(code) {
            self.color = Color::new(c.r, c.g, c.b, base_color.a);
            return FormatCodeKind::Color(self.color);
        }
        match code.to_ascii_lowercase() {
            'k' => {
                self.obfuscated = true;
                FormatCodeKind::Obfuscated
            }
            'l' => {
                self.bold = true;
                FormatCodeKind::Bold
            }
            'o' => {
                self.italic = true;
                FormatCodeKind::Italic
            }
            'r' => {
                self.color = if reset_color.is_all_zero() {
                    base_color
                } else {
                    reset_color
                };
                self.bold = false;
                self.italic = false;
                self.obfuscated = false;
                FormatCodeKind::Reset
            }
            _ => FormatCodeKind::Unknown,
        }
    }
}

/// Classification of a parsed `§<code>` escape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FormatCodeKind {
    Color(Color),
    Bold,
    Italic,
    Obfuscated,
    Reset,
    Unknown,
}

/// One resolved visible character emitted by [`SectionCodeParser`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StyledChar {
    pub ch: char,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub obfuscated: bool,
    /// `true` when emitted from a `§` or its code suffix in `show_color_symbol` mode (50% alpha).
    pub is_format_symbol: bool,
}

/// Stateful Bedrock `§` format-code parser (`sub_6EF79F0`).
#[derive(Debug, Clone)]
pub struct SectionCodeParser {
    palette: SectionColorTable,
}

impl Default for SectionCodeParser {
    fn default() -> Self {
        Self::new(SectionColorTable::netease_311_defaults())
    }
}

impl SectionCodeParser {
    pub fn new(palette: SectionColorTable) -> Self {
        Self { palette }
    }

    pub fn palette(&self) -> &SectionColorTable {
        &self.palette
    }

    pub fn palette_mut(&mut self) -> &mut SectionColorTable {
        &mut self.palette
    }

    /// Parse `text` into a flat sequence of [`StyledChar`] items carrying exact
    /// color, bold, italic, and obfuscated attributes.
    pub fn parse(
        &self,
        text: &str,
        base_color: Color,
        reset_color: Color,
        show_color_symbol: bool,
    ) -> Vec<StyledChar> {
        let mut out = Vec::with_capacity(text.len());
        let mut state = FormatState::new(base_color);
        self.parse_with_state(
            text,
            base_color,
            reset_color,
            show_color_symbol,
            &mut state,
            &mut out,
        );
        out
    }

    /// Parse `text` continuing from an existing [`FormatState`] (useful across pre-split lines).
    pub fn parse_with_state(
        &self,
        text: &str,
        base_color: Color,
        reset_color: Color,
        show_color_symbol: bool,
        state: &mut FormatState,
        out: &mut Vec<StyledChar>,
    ) {
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if ch == SECTION_SIGN {
                if let Some(code) = chars.next() {
                    if show_color_symbol {
                        let sym_color = Color::new(
                            state.color.r,
                            state.color.g,
                            state.color.b,
                            base_color.a * 0.5,
                        );
                        out.push(StyledChar {
                            ch: SECTION_SIGN,
                            color: sym_color,
                            bold: state.bold,
                            italic: state.italic,
                            obfuscated: false,
                            is_format_symbol: true,
                        });
                        out.push(StyledChar {
                            ch: code,
                            color: sym_color,
                            bold: state.bold,
                            italic: state.italic,
                            obfuscated: false,
                            is_format_symbol: true,
                        });
                    }
                    state.apply_code(code, &self.palette, base_color, reset_color);
                } else if show_color_symbol {
                    let sym_color = Color::new(
                        state.color.r,
                        state.color.g,
                        state.color.b,
                        base_color.a * 0.5,
                    );
                    out.push(StyledChar {
                        ch: SECTION_SIGN,
                        color: sym_color,
                        bold: state.bold,
                        italic: state.italic,
                        obfuscated: false,
                        is_format_symbol: true,
                    });
                }
                continue;
            }
            out.push(StyledChar {
                ch,
                color: state.color,
                bold: state.bold,
                italic: state.italic,
                obfuscated: state.obfuscated,
                is_format_symbol: false,
            });
        }
    }
}

/// Remove all `§<code>` formatting sequences from `text`.
pub fn strip_format_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == SECTION_SIGN {
            let _ = chars.next();
        } else {
            out.push(ch);
        }
    }
    out
}

/// Exact Thai combining-mark predicate verified at `0x6ef6c4c`, `0x6ef6d48`, `0x6ef81e8`.
///
/// Matches the exact 16 codepoints in `U+0E31..=U+0E4E` using bitmask `0x3FC0_03F9`:
/// `U+0E31`, `U+0E34..=U+0E3A` (7), and `U+0E47..=U+0E4E` (8).
/// These marks contribute `0.0` width in `getLineLength` and overlay the preceding base glyph.
#[inline]
pub const fn is_thai_combining(cp: u32) -> bool {
    let d = cp.wrapping_sub(0x0E31);
    d <= 0x1D && ((1u32 << d) & 0x3FC0_03F9) != 0
}

/// Returns `true` if `cp` is in Minecraft's Private Use Area emoji/emoticon range (`U+E000..=U+F8FF`).
#[inline]
pub const fn is_pua_emoji(cp: u32) -> bool {
    cp >= 0xE000 && cp <= 0xF8FF
}

/// Bedrock `default8.png` CP437 / Latin-extended remap characters (`qword_14CF4C60..qword_14CF4C68`).
///
/// Characters present in this table map directly to slots `0x00..=0xFF` in `default8.png`
/// and do NOT force a string into Unicode sheet mode (`0x6ef6b84`).
pub const ASCII_CODEPAGE_TABLE: [char; 256] = [
    // 0x00..0x1F (extended Latin glyphs stored in control-code rows of default8.png)
    'À', 'Á', 'Â', 'È', 'Ê', 'Ë', 'Í', 'Ó', 'Ô', 'Õ', 'Ú', 'ß', 'ã', 'õ', 'ğ', 'İ',
    'ı', 'Œ', 'œ', 'Ş', 'ş', 'Ŵ', 'ŵ', 'ž', 'ȇ', '\0', '\0', '\0', '\0', '\0', '\0', '\0',
    // 0x20..0x7F (standard printable ASCII)
    ' ', '!', '"', '#', '$', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/',
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':', ';', '<', '=', '>', '?',
    '@', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O',
    'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '[', '\\', ']', '^', '_',
    '`', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o',
    'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', '{', '|', '}', '~', '\0',
    // 0x80..0xFF (CP437 accented & box-drawing slots in default8.png)
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', 'ø', '£', 'Ø', '×', 'ƒ',
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '®', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
    'α', 'β', 'Γ', 'π', 'Σ', 'σ', 'μ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', '∅', '∈', '∩',
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\0',
];

/// Look up a Unicode scalar value in the `default8.png` 256-slot ASCII/CP437 table.
#[inline]
pub fn ascii_codepage_slot(cp: u32) -> Option<u8> {
    if cp >= 0x20 && cp < 0x7F {
        return Some(cp as u8);
    }
    if cp == 0xA0 || cp == 0x00 {
        return Some(b' ');
    }
    let ch = char::from_u32(cp)?;
    for (idx, &entry) in ASCII_CODEPAGE_TABLE.iter().enumerate() {
        if entry == ch && entry != '\0' {
            return Some(idx as u8);
        }
    }
    None
}

/// Exact non-ASCII/Unicode codepoint predicate (`0x6ef6b84`, `spec_04` Section 4.2):
/// Returns `true` iff `cp != 160 (NBSP) && cp >= 128 && !(0xE000..=0xF8FF)` and `cp` is
/// NOT in the `default8.png` ASCII/CP437 remap table.
#[inline]
pub fn is_non_ascii_unicode_char(cp: u32) -> bool {
    if cp < 128 || cp == 160 || is_pua_emoji(cp) {
        return false;
    }
    ascii_codepage_slot(cp).is_none()
}

/// Returns `true` if any visible codepoint in `text` (skipping `§<code>` escapes)
/// triggers Unicode mode (`force_unicode = true`, shadow scale `0.7692308`, bold shift `0.5`).
pub fn string_has_unicode(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == SECTION_SIGN {
            let _ = chars.next();
            continue;
        }
        if is_non_ascii_unicode_char(ch as u32) {
            return true;
        }
    }
    false
}

/// Compute the drop-shadow RGBA color for a foreground color (`0x6ef9e18`):
/// `(r * 0.25, g * 0.25, b * 0.25, a * 1.0)`.
#[inline]
pub fn shadow_color(fg: Color) -> Color {
    Color::new(
        fg.r * SHADOW_COLOR_MULTIPLIER.r,
        fg.g * SHADOW_COLOR_MULTIPLIER.g,
        fg.b * SHADOW_COLOR_MULTIPLIER.b,
        fg.a * SHADOW_COLOR_MULTIPLIER.a,
    )
}

/// Compute the effective shadow offset in font-local units (`0x6ef5038`):
/// `base_offset * (0.7692308 if has_unicode else 1.0)`.
/// For default `base_offset = [0.65, 0.65]`, this produces `[0.65, 0.65]` (ASCII)
/// and `[0.5, 0.5]` (Unicode).
#[inline]
pub fn shadow_offset(base_offset: [f32; 2], has_unicode: bool) -> [f32; 2] {
    let m = if has_unicode {
        SHADOW_SCALE_UNICODE
    } else {
        SHADOW_SCALE_ASCII
    };
    [base_offset[0] * m, base_offset[1] * m]
}

/// Compute the exact horizontal shift & extra draw advance for `§l` bold (`0x6ef8480`):
/// `+0.5f` for Unicode glyphs (`cp > 255 || force_unicode`), `+1.0f` for ASCII glyphs.
#[inline]
pub const fn bold_draw_shift(cp: u32, force_unicode: bool) -> f32 {
    if cp > 255 || force_unicode {
        BOLD_DRAW_SHIFT_UNICODE
    } else {
        BOLD_DRAW_SHIFT_ASCII
    }
}
