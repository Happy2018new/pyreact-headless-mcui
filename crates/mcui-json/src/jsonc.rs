//! Industrial-strength JSONC (JSON with comments & trailing commas) stripper and parser.
//!
//! Handles real-world Bedrock / NetEase 3.11 UI JSON quirks:
//! - Leading UTF-8 BOM (`\u{FEFF}`)
//! - `//` single-line comments and `/* ... */` block comments (preserving line numbers)
//! - Trailing commas before `}` or `]` (even with interleaved comments/whitespace)
//! - String literals with backslash escapes (never mutating comments/commas inside strings)
//! - Non-standard string escapes (`\'` -> `'`) and raw ASCII control chars inside strings

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::JsonUiError;

/// Strips UTF-8 BOM, `//` and `/* ... */` comments, trailing commas before `}` or `]`,
/// and sanitizes non-standard string escapes / raw control characters inside JSON strings.
///
/// Newlines inside block comments are preserved so downstream `serde_json` line numbers
/// match the original JSONC source.
pub fn strip_jsonc(input: &str) -> String {
    let s = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let no_comments = strip_comments_and_sanitize_strings(s);
    strip_trailing_commas(&no_comments)
}

fn strip_comments_and_sanitize_strings(s: &str) -> String {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            // String literal: copy verbatim, sanitizing raw control chars & `\'`.
            out.push('"');
            i += 1;
            while i < len {
                let sb = bytes[i];
                if sb == b'\\' {
                    if i + 1 < len {
                        let next = bytes[i + 1];
                        match next {
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' | b'u' => {
                                out.push('\\');
                                out.push(next as char);
                                i += 2;
                            }
                            b'\'' => {
                                // Non-standard `\'` escape sometimes seen in hand-edited JSON.
                                out.push('\'');
                                i += 2;
                            }
                            _ => {
                                // Preserve unknown escape as literal escaped backslash + char.
                                out.push('\\');
                                out.push('\\');
                                i += 1;
                            }
                        }
                    } else {
                        out.push('\\');
                        i += 1;
                    }
                } else if sb == b'"' {
                    out.push('"');
                    i += 1;
                    break;
                } else if sb < 0x20 {
                    // Escape unescaped ASCII control characters inside strings.
                    match sb {
                        b'\n' => out.push_str("\\n"),
                        b'\r' => out.push_str("\\r"),
                        b'\t' => out.push_str("\\t"),
                        0x08 => out.push_str("\\b"),
                        0x0C => out.push_str("\\f"),
                        other => {
                            out.push_str(&format!("\\u{:04x}", other));
                        }
                    }
                    i += 1;
                } else if sb < 0x80 {
                    out.push(sb as char);
                    i += 1;
                } else {
                    // Copy full UTF-8 scalar cleanly.
                    let ch = s[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        } else if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            // Single-line comment: skip until `\n` (preserve `\n`).
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            // Block comment: skip until `*/`, preserving `\n` for line-number fidelity.
            i += 2;
            while i < len {
                if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
        } else if b < 0x80 {
            out.push(b as char);
            i += 1;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

fn strip_trailing_commas(s: &str) -> String {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            out.push('"');
            i += 1;
            while i < len {
                let sb = bytes[i];
                if sb == b'\\' && i + 1 < len {
                    out.push('\\');
                    let next = bytes[i + 1];
                    if next < 0x80 {
                        out.push(next as char);
                        i += 2;
                    } else {
                        let ch = s[i + 1..].chars().next().unwrap();
                        out.push(ch);
                        i += 1 + ch.len_utf8();
                    }
                } else if sb == b'"' {
                    out.push('"');
                    i += 1;
                    break;
                } else if sb < 0x80 {
                    out.push(sb as char);
                    i += 1;
                } else {
                    let ch = s[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        } else if b == b',' {
            // Look ahead past ASCII whitespace for `}` or `]`.
            let mut j = i + 1;
            while j < len && matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            if j < len && (bytes[j] == b'}' || bytes[j] == b']') {
                // Skip the trailing comma.
                i += 1;
            } else {
                out.push(',');
                i += 1;
            }
        } else if b < 0x80 {
            out.push(b as char);
            i += 1;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

/// Parses a JSONC string into a `serde_json::Value` (preserving object key order).
pub fn parse_jsonc(input: &str) -> Result<Value, JsonUiError> {
    parse_jsonc_named(input, "<memory>")
}

/// Parses a JSONC string with a custom source name for error reporting.
pub fn parse_jsonc_named(input: &str, source_name: &str) -> Result<Value, JsonUiError> {
    let cleaned = strip_jsonc(input);
    serde_json::from_str(&cleaned).map_err(|source| JsonUiError::JsonParse {
        source_name: source_name.to_string(),
        source,
    })
}

/// Reads and parses a JSONC file from disk into a `serde_json::Value`.
pub fn parse_jsonc_file(path: &Path) -> Result<Value, JsonUiError> {
    let bytes = fs::read(path).map_err(|source| JsonUiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let text = String::from_utf8_lossy(&bytes);
    parse_jsonc_named(&text, &path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_bom_comments_and_trailing_commas() {
        let src = "\u{FEFF}/* header\n * block */\n{\n  // line comment\n  \"a\": \"http://not/a/comment/*still*/\",\n  \"b\": [1, 2, /* inline */ 3, ],\n  \"c\": \"escaped \\\" // quote\",\n}\n";
        let val = parse_jsonc(src).expect("should parse JSONC");
        assert_eq!(val["a"], "http://not/a/comment/*still*/");
        assert_eq!(val["b"], serde_json::json!([1, 2, 3]));
        assert_eq!(val["c"], "escaped \" // quote");
    }

    #[test]
    fn handles_non_standard_string_escapes_and_raw_controls() {
        let src = "{\n  \"single\": \"it\\'s ok\",\n  \"tab\": \"a\tb\",\n  \"utf8\": \"中文测试\",\n}";
        let val = parse_jsonc(src).expect("should parse sanitized JSONC");
        assert_eq!(val["single"], "it's ok");
        assert_eq!(val["tab"], "a\tb");
        assert_eq!(val["utf8"], "中文测试");
    }

    #[test]
    fn preserves_object_key_order() {
        let src = r#"{ "z": 1, "a": 2, "m": 3 }"#;
        let val = parse_jsonc(src).unwrap();
        let keys: Vec<&str> = val
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, vec!["z", "a", "m"]);
    }
}
