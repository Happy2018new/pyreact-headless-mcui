use crate::font_engine::FontEngine;
use crate::format_codes::SECTION_SIGN;

/// Exact `font_size` multiplier table from `libminecraftpe.so` (`flt_2BD45F0` at `0x2bd45f0`).
pub const FONT_SIZE_MULTIPLIERS: [f32; 4] = [
    0.5, // 0 = "small"
    1.0, // 1 = "normal" (default)
    2.0, // 2 = "large"
    4.0, // 3 = "extra_large"
];

/// Unlimited dimension sentinel (`0x46FFFE00 = 32767.0f`, `sub_6F4ECC8`).
pub const UNLIMITED_MEASURE_BOUND: f32 = 32767.0;

/// JsonUI `"font_size"` enum (`TextComponent + 0x138`, parser `0x7013a80`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum FontSize {
    Small = 0,
    #[default]
    Normal = 1,
    Large = 2,
    ExtraLarge = 3,
}

impl FontSize {
    /// Multiplier applied to `font_scale_factor` (`[0.5, 1.0, 2.0, 4.0]`).
    #[inline]
    pub const fn multiplier(self) -> f32 {
        FONT_SIZE_MULTIPLIERS[self as usize]
    }

    /// Parse JsonUI `"font_size"` string (`"small"`, `"normal"`, `"large"`, `"extra_large"`).
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "small" => FontSize::Small,
            "large" => FontSize::Large,
            "extra_large" => FontSize::ExtraLarge,
            _ => FontSize::Normal,
        }
    }
}

/// Configuration for [`measure_text`] (`MinecraftUIMeasureStrategy::measureText`, `0x8af8cbc`).
#[derive(Debug, Clone)]
pub struct MeasureOptions {
    pub font_size: FontSize,
    pub font_scale_factor: f32,
    pub line_padding: f32,
    /// Available maximum width in GUI units (`<= 0.0` is treated as `32767.0` unlimited).
    pub max_width: f32,
    /// Available maximum height in GUI units (`<= 0.0` is treated as `32767.0` unlimited).
    pub max_height: f32,
    /// When `true`, measures `§` and its code char as visible characters (`TextEdit` mode).
    pub show_color_symbol: bool,
    /// JsonUI `"hide_hyphen"` (`TextComponent` flag bit 4).
    pub hide_hyphen: bool,
    /// Mirrors `I18n::getCurrentLanguage()->shouldUseHyphens()` (`false` for CJK locales, `true` for Western).
    pub language_uses_hyphens: bool,
    /// Mirrors `caretData.shouldTrackCaret`: suppresses `"..."` ellipsis truncation in active edit boxes.
    pub track_caret: bool,
    /// JsonUI `"auto_scale"` (`TextComponent + 718`): runs binary search over `[0.0, 10.0]` with `0.01` tol.
    pub auto_scale: bool,
    /// Optional `"backup_font_type"` for automatic glyph-support fallback switching (`0x6f4d96c`).
    pub backup_font_name: Option<String>,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            font_size: FontSize::Normal,
            font_scale_factor: 1.0,
            line_padding: 0.0,
            max_width: UNLIMITED_MEASURE_BOUND,
            max_height: UNLIMITED_MEASURE_BOUND,
            show_color_symbol: false,
            hide_hyphen: false,
            language_uses_hyphens: false,
            track_caret: false,
            auto_scale: false,
            backup_font_name: None,
        }
    }
}

/// Output returned by [`measure_text`] (`MinecraftUIMeasureStrategy::measureText`, `0x8af8cbc`).
#[derive(Debug, Clone, PartialEq)]
pub struct MeasuredText {
    /// Maximum measured line width in GUI units.
    pub width: f32,
    /// Total measured height in GUI units (`max(cur_y, line_step)`).
    pub height: f32,
    /// Wrapped/truncated text joined by `'\n'`.
    pub text: String,
    /// Individual wrapped/truncated lines (without trailing `'\n'`).
    pub lines: Vec<String>,
    /// `true` iff vertical overflow triggered truncation / `"..."` ellipsis (`#using_ellipses`).
    pub ellipsis_triggered: bool,
    /// Effective font scale (`font_scale_factor * font_size.multiplier()`), updated when `auto_scale` runs.
    pub effective_font_scale: f32,
}

/// Exact `MinecraftUIMeasureStrategy::measureText` (`0x8af8cbc`) + `TextComponent` `auto_scale`
/// binary search (`0x6f4dc3c..0x6f4e0ec`).
pub fn measure_text(
    engine: &FontEngine,
    font_name: &str,
    text: &str,
    options: &MeasureOptions,
) -> MeasuredText {
    let active_font = engine.resolve_active_font(
        font_name,
        options.backup_font_name.as_deref(),
        text,
    );

    let max_w = if options.max_width > 0.0 {
        options.max_width
    } else {
        UNLIMITED_MEASURE_BOUND
    };
    let max_h = if options.max_height > 0.0 {
        options.max_height
    } else {
        UNLIMITED_MEASURE_BOUND
    };

    if options.auto_scale {
        return measure_with_auto_scale(engine, active_font, text, max_w, max_h, options);
    }

    let effective_font_size = options.font_scale_factor * options.font_size.multiplier();
    measure_text_single_pass(
        engine,
        active_font,
        text,
        max_w,
        max_h,
        effective_font_size,
        options,
    )
}

/// Exact `TextComponent::calculateUpdatedTextSize` `auto_scale` binary search (`0x6f4dc3c..0x6f4e0ec`).
fn measure_with_auto_scale(
    engine: &FontEngine,
    font_name: &str,
    text: &str,
    max_w: f32,
    max_h: f32,
    options: &MeasureOptions,
) -> MeasuredText {
    let font_size_mult = options.font_size.multiplier();
    let mut lo = 0.0_f32;
    let mut hi = 10.0_f32;

    // Exact double-precision termination: `(double)(hi - lo) > 0.01`
    while ((hi - lo) as f64) > 0.01_f64 {
        let mid = lo + (hi - lo) * 0.5_f32;
        let m = measure_text_single_pass(
            engine,
            font_name,
            text,
            max_w,
            max_h,
            mid * font_size_mult,
            options,
        );
        let overflows = m.text.is_empty()
            || m.ellipsis_triggered
            || (max_w - m.width) <= f32::EPSILON
            || (max_h - m.height) <= f32::EPSILON;
        if overflows {
            hi = mid;
        } else {
            lo = mid;
        }
    }

    let best_scale_factor = lo.max(0.0_f32);
    measure_text_single_pass(
        engine,
        font_name,
        text,
        max_w,
        max_h,
        best_scale_factor * font_size_mult,
        options,
    )
}

fn measure_text_single_pass(
    engine: &FontEngine,
    font_name: &str,
    text: &str,
    max_w: f32,
    max_h: f32,
    effective_font_size: f32,
    options: &MeasureOptions,
) -> MeasuredText {
    let build_scale = engine.build_scale(font_name);
    let line_height = engine.line_height(font_name);
    let alias_scale = engine.alias_scale_factor(font_name);
    let eff_scale = effective_font_size * alias_scale;

    if eff_scale <= 0.0 {
        return MeasuredText {
            width: 0.0,
            height: 0.0,
            text: String::new(),
            lines: Vec::new(),
            ellipsis_triggered: false,
            effective_font_scale: effective_font_size,
        };
    }

    // Exact line height metrics (`0x8af8da4..0x8af8e44`):
    // glyphBoxH = font.buildScale() * 4.0f + 4.0f
    let glyph_box_h = build_scale * 4.0_f32 + 4.0_f32;
    let first_line_min_h = (options.line_padding + glyph_box_h) * eff_scale;
    let line_step = (options.line_padding + line_height) * (eff_scale * build_scale);
    let line_check_h = first_line_min_h.min(line_step);
    let mut cur_y = (first_line_min_h - line_step).max(0.0_f32);

    // Measure helper matching `Font::getLineLength`
    let measure_w = |s: &str| -> f32 {
        engine.get_line_length(font_name, s, effective_font_size, options.show_color_symbol)
    };

    // Too-small box early out (`0x8af8e84`): `spaceW > maxW || firstLineMinH > maxH`
    let space_w = measure_w(" ");
    if space_w > max_w || first_line_min_h > max_h {
        return MeasuredText {
            width: max_w,
            height: max_h,
            text: String::new(),
            lines: Vec::new(),
            ellipsis_triggered: true,
            effective_font_scale: effective_font_size,
        };
    }

    if text.is_empty() {
        return MeasuredText {
            width: 0.0,
            height: cur_y.max(line_step),
            text: String::new(),
            lines: Vec::new(),
            ellipsis_triggered: false,
            effective_font_scale: effective_font_size,
        };
    }

    let tokens = tokenize_words(text);
    let mut lines: Vec<String> = Vec::new();
    let mut cur_line = String::new();
    let mut tok_idx = 0usize;
    let mut overflowed = false;

    // Exact wrapping loop (`0x8af9014..0x8af987c`)
    while tok_idx < tokens.len() {
        if cur_y + line_check_h > max_h {
            overflowed = true;
            break;
        }

        let token = tokens[tok_idx];
        tok_idx += 1;

        if token == "\n" {
            // Explicit newline (`0x8af97ec`)
            let mut finished = std::mem::take(&mut cur_line);
            finished.push('\n');
            lines.push(finished);
            cur_y += line_step;
            continue;
        }

        // Test `cur_line + token`
        let prev_len = cur_line.len();
        cur_line.push_str(token);
        let cand_w = measure_w(&cur_line);

        if cand_w <= max_w {
            continue;
        }

        // Revert candidate append
        cur_line.truncate(prev_len);

        let token_w = measure_w(token);
        if token_w > max_w {
            // Single token itself exceeds `max_w` -> UTF-8 codepoint splitter (`sub_8AFAE9C`)
            let mut remaining = token;
            while !remaining.is_empty() {
                if cur_y + line_check_h > max_h {
                    overflowed = true;
                    break;
                }

                // Hyphen decision (`0x8afaf04`): `!hide_hyphen && language_uses_hyphens`
                // and only on non-CJK spans (CJK always wraps char-by-char without hyphens).
                let use_hyphen = !options.hide_hyphen
                    && options.language_uses_hyphens
                    && !contains_cjk_char(remaining);
                let hyphen_w = if use_hyphen { measure_w("-") } else { 0.0 };

                let split_byte = find_longest_fitting_prefix(
                    &cur_line,
                    remaining,
                    max_w,
                    hyphen_w,
                    &measure_w,
                );

                if split_byte == remaining.len() {
                    // Remaining tail fits on `cur_line` without splitting!
                    cur_line.push_str(remaining);
                    break;
                }

                if split_byte == 0 {
                    if !cur_line.is_empty() {
                        // Flush existing `cur_line` and retry `remaining` on a fresh line
                        strip_single_trailing_space(&mut cur_line);
                        cur_line.push('\n');
                        lines.push(std::mem::take(&mut cur_line));
                        cur_y += line_step;
                        if cur_y + line_check_h > max_h {
                            overflowed = true;
                            break;
                        }
                        continue;
                    }
                    // Even 1 codepoint overflows an empty line (e.g. wide CJK char > max_w >= space_w):
                    // consume 1 codepoint (or `§x` pair) so progress is guaranteed.
                    let force_end = next_atomic_char_end(remaining, 0);
                    cur_line.push_str(&remaining[..force_end]);
                    remaining = &remaining[force_end..];
                } else {
                    cur_line.push_str(&remaining[..split_byte]);
                    remaining = &remaining[split_byte..];
                    if !remaining.is_empty() && use_hyphen {
                        cur_line.push('-');
                    }
                }

                // Emit split line (`0x8af92b4`)
                strip_single_trailing_space(&mut cur_line);
                cur_line.push('\n');
                lines.push(std::mem::take(&mut cur_line));
                cur_y += line_step;

                if remaining == " " {
                    remaining = "";
                }

                // If more text remains (in `remaining` or subsequent tokens) and no vertical room:
                if (!remaining.is_empty() || tok_idx < tokens.len()) && (cur_y + line_step > max_h)
                {
                    overflowed = true;
                    break;
                }
            }

            if overflowed {
                break;
            }
        } else {
            // Token fits on a fresh line (`0x8af9514..0x8af9720`)
            strip_single_trailing_space(&mut cur_line);
            cur_line.push('\n');
            lines.push(std::mem::take(&mut cur_line));
            cur_y += line_step;

            if token == " " {
                // Drop leading space on wrapped line; also skip immediately following '\n' (`0x8af9720`)
                if tok_idx < tokens.len() && tokens[tok_idx] == "\n" {
                    tok_idx += 1;
                }
            } else if cur_y + line_check_h <= max_h {
                cur_line.push_str(token);
            } else {
                // Token cannot fit vertically -> overflow & ellipsis!
                overflowed = true;
                break;
            }
        }
    }

    // Flush final in-progress line if we didn't overflow
    if !overflowed && !cur_line.is_empty() {
        if cur_y + line_check_h <= max_h {
            lines.push(std::mem::take(&mut cur_line));
            cur_y += line_step;
        } else {
            overflowed = true;
        }
    }

    // Vertical overflow & `"..."` ellipsis truncation (`0x8af8ec0..0x8af9a80` -> `sub_8AFAB44`)
    let mut ellipsis_triggered = false;
    if overflowed {
        ellipsis_triggered = true;
        if lines.is_empty() {
            return MeasuredText {
                width: 0.0,
                height: cur_y.max(line_step),
                text: String::new(),
                lines: Vec::new(),
                ellipsis_triggered: true,
                effective_font_scale: effective_font_size,
            };
        }

        if let Some(mut last_line) = lines.pop() {
            if !options.track_caret {
                let ellipsis_w = measure_w("...");
                if ellipsis_w > max_w {
                    last_line.clear();
                } else {
                    if last_line.ends_with('\n') {
                        last_line.pop();
                    }
                    last_line.push_str("...");
                    while measure_w(&last_line) > max_w {
                        let base_len = last_line.len().saturating_sub(3);
                        last_line.truncate(base_len);
                        if last_line.is_empty() {
                            break;
                        }
                        // Pop one UTF-8 codepoint (`sub_EAE3610` / `sub_EAE360C`)
                        last_line.pop();
                        // Avoid leaving a dangling `§` format prefix
                        if last_line.ends_with(SECTION_SIGN) {
                            last_line.pop();
                        }
                        last_line.push_str("...");
                    }
                    // If loop broke on empty `last_line`, check whether `"..."` alone fits
                    if last_line.is_empty() && ellipsis_w <= max_w {
                        last_line.push_str("...");
                    }
                }
            }
            if !last_line.is_empty() {
                lines.push(last_line);
            }
        }
    }

    // Build clean `lines` (without trailing '\n') and concatenated `text` (`0x8af98b8..0x8af9bf4`)
    let mut clean_lines = Vec::with_capacity(lines.len());
    let mut full_text = String::with_capacity(text.len() + 8);
    let mut out_width = 0.0_f32;

    for (idx, line) in lines.iter().enumerate() {
        let stripped = line.strip_suffix('\n').unwrap_or(line.as_str());
        let lw = measure_w(stripped);
        if lw > out_width {
            out_width = lw;
        }
        clean_lines.push(stripped.to_string());
        full_text.push_str(stripped);
        if idx + 1 < lines.len() || line.ends_with('\n') && idx + 1 == lines.len() && text.ends_with('\n') {
            full_text.push('\n');
        }
    }

    let out_height = cur_y.max(line_step);

    MeasuredText {
        width: out_width,
        height: out_height,
        text: full_text,
        lines: clean_lines,
        ellipsis_triggered,
        effective_font_scale: effective_font_size,
    }
}

/// Exact space/`\n` word tokenizer (`sub_8AFA9D0`, `0x8afa9d0`):
/// - Single byte `' '` (`0x20`) or `'\n'` (`0x0A`) becomes a 1-byte token.
/// - Otherwise maximal contiguous span up to the next `' '` or `'\n'`.
pub fn tokenize_words(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut pos = 0usize;

    while pos < len {
        let b = bytes[pos];
        if b == b' ' || b == b'\n' {
            tokens.push(&text[pos..pos + 1]);
            pos += 1;
        } else {
            let start = pos;
            pos += 1;
            while pos < len && bytes[pos] != b' ' && bytes[pos] != b'\n' {
                pos += 1;
            }
            tokens.push(&text[start..pos]);
        }
    }
    tokens
}

/// Find the longest UTF-8 codepoint prefix of `remaining` such that:
/// - If the entire `remaining` fits in `max_w` when appended to `cur_line`, returns `remaining.len()`.
/// - Otherwise returns the longest byte offset `b < remaining.len()` (never splitting a `§x` pair)
///   such that `measure_w(cur_line + remaining[..b]) + hyphen_w <= max_w`.
fn find_longest_fitting_prefix<F>(
    cur_line: &str,
    remaining: &str,
    max_w: f32,
    hyphen_w: f32,
    measure_w: &F,
) -> usize
where
    F: Fn(&str) -> f32,
{
    let mut probe = String::with_capacity(cur_line.len() + remaining.len());
    probe.push_str(cur_line);
    probe.push_str(remaining);
    if measure_w(&probe) <= max_w {
        return remaining.len();
    }

    let mut best = 0usize;
    let mut pos = 0usize;
    probe.truncate(cur_line.len());

    while pos < remaining.len() {
        let next = next_atomic_char_end(remaining, pos);
        probe.push_str(&remaining[pos..next]);
        let w = measure_w(&probe);
        if w + hyphen_w <= max_w {
            best = next;
            pos = next;
        } else {
            break;
        }
    }
    best
}

/// Advance one UTF-8 codepoint (or a 2-codepoint `§<code>` sequence so format tags aren't torn apart).
fn next_atomic_char_end(s: &str, start: usize) -> usize {
    let mut iter = s[start..].chars();
    let Some(first) = iter.next() else {
        return start;
    };
    let mut end = start + first.len_utf8();
    if first == SECTION_SIGN {
        if let Some(code) = iter.next() {
            end += code.len_utf8();
        }
    }
    end
}

#[inline]
fn strip_single_trailing_space(s: &mut String) {
    if s.ends_with(' ') {
        s.pop();
    }
}

#[inline]
fn is_cjk_codepoint(cp: u32) -> bool {
    matches!(
        cp,
        0x2E80..=0x2FFF
            | 0x3000..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
    )
}

fn contains_cjk_char(s: &str) -> bool {
    s.chars().any(|c| is_cjk_codepoint(c as u32))
}
