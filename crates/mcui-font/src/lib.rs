//! `mcui-font`: Exact Bedrock/NetEase 3.11 font engine, `BitmapFont`, `TrueTypeFont`,
//! `MsdfSmoothFont`, 28-entry `§` color/style parser, glyph layout, and `MinecraftUIMeasureStrategy`.

pub mod asset_provider;
pub mod bitmap_font;
pub mod error;
pub mod font_engine;
pub mod format_codes;
pub mod glyph;
pub mod measure;
pub mod msdf_font;
pub mod ttf_font;

pub use asset_provider::{DirStackFontProvider, FontAssetProvider, MemoryFontProvider};
pub use bitmap_font::{
    BitmapFont, BITMAP_SPACE_WIDTH, BITMAP_UV_INSET, BITMAP_UV_SPAN, PUA_UV_SPAN,
};
pub use error::{FontError, FontResult};
pub use font_engine::{
    strip_jsonc, CodepointRange, ConcreteFont, FontAliasDefinition, FontAliasEntry, FontDefinition,
    FontEngine, FontMetadata, TextLayout, TextLayoutParams,
};
pub use format_codes::{
    ascii_codepage_slot, bold_draw_shift, is_non_ascii_unicode_char, is_pua_emoji,
    is_thai_combining, shadow_color, shadow_offset, string_has_unicode, strip_format_codes, Color,
    FormatCodeKind, FormatState, SectionCodeParser, SectionColorTable, StyledChar,
    ASCII_CODEPAGE_TABLE, BOLD_DRAW_SHIFT_ASCII, BOLD_DRAW_SHIFT_UNICODE, BOLD_MEASURE_ADVANCE,
    COLOR_CODE_CHARS, COLOR_CODE_COUNT, COLOR_GLOBAL_VAR_NAMES, COMPILED_DEFAULT_COLORS,
    ITALIC_SHEAR_X, NETEASE_311_COLORS, SECTION_SIGN, SHADOW_BASE_OFFSET, SHADOW_COLOR_MULTIPLIER,
    SHADOW_SCALE_ASCII, SHADOW_SCALE_UNICODE,
};
pub use glyph::{
    round_to_nearest_pixel, GlyphPixels, PositionedGlyph, RasterizedGlyph, TextAlignment,
};
pub use measure::{
    measure_text, tokenize_words, FontSize, MeasureOptions, MeasuredText, FONT_SIZE_MULTIPLIERS,
    UNLIMITED_MEASURE_BOUND,
};
pub use msdf_font::{
    msdf_median, parse_remapping_dat, MsdfSmoothFont, MSDF_CELL_FONT_UNITS, MSDF_FONTDATA_LEN,
    MSDF_LINE_HEIGHT, MSDF_PX_RANGE, MSDF_Y_OFFSET,
};
pub use ttf_font::{
    TrueTypeFont, TTF_ATLAS_SIZES, TTF_BUILD_SCALE, TTF_DEFAULT_TARGET_RENDER_SIZE,
    TTF_SEARCH_EXTENSIONS,
};

pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use super::*;

    const NETEASE_DATA_DIR: &str = r"D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data";

    fn netease_provider_if_present() -> Option<DirStackFontProvider> {
        let dir = Path::new(NETEASE_DATA_DIR);
        if dir.join("resource_packs").join("vanilla").is_dir() {
            Some(DirStackFontProvider::from_netease_data_dir(dir, &[]))
        } else {
            None
        }
    }

    // -------------------------------------------------------------------------
    // 1. Format codes: 28 § colors, overrides, bold/italic/reset, Thai, shadow
    // -------------------------------------------------------------------------

    #[test]
    fn test_28_section_colors_compiled_and_netease_overrides() {
        let compiled = SectionColorTable::compiled_defaults();
        let netease = SectionColorTable::netease_311_defaults();

        assert_eq!(COLOR_CODE_CHARS.len(), 28);
        assert_eq!(COLOR_GLOBAL_VAR_NAMES.len(), 28);

        // Verify all 28 valid codes resolve to unique sequential indices 0..28
        for (expected_idx, &ch) in COLOR_CODE_CHARS.iter().enumerate() {
            assert_eq!(SectionColorTable::color_index(ch), Some(expected_idx));
            assert!(compiled.get(ch).is_some());
            assert!(netease.get(ch).is_some());
        }

        // Verify excluded style codes k, l, o, r are NOT colors
        for &style_ch in &['k', 'l', 'o', 'r', 'K', 'L', 'O', 'R', 'z', 'x'] {
            assert_eq!(SectionColorTable::color_index(style_ch), None);
        }

        // Verify exact compiled defaults vs NetEase 3.11 overrides (§7, §g, §v)
        assert_eq!(compiled.get('7').unwrap().to_rgb_hex(), "#AAAAAA");
        assert_eq!(netease.get('7').unwrap().to_rgb_hex(), "#C6C6C6");

        assert_eq!(compiled.get('g').unwrap().to_rgb_hex(), "#DED605");
        assert_eq!(netease.get('g').unwrap().to_rgb_hex(), "#F0CF17");

        assert_eq!(compiled.get('v').unwrap().to_rgb_hex(), "#EC7214");
        assert_eq!(netease.get('v').unwrap().to_rgb_hex(), "#EB7214");

        // Spot check all remaining 25 hex values match spec_04 Section 5.1
        let expected_hex: &[(char, &str)] = &[
            ('0', "#000000"),
            ('1', "#0000AA"),
            ('2', "#00AA00"),
            ('3', "#00AAAA"),
            ('4', "#AA0000"),
            ('5', "#AA00AA"),
            ('6', "#FFAA00"),
            ('7', "#C6C6C6"),
            ('8', "#555555"),
            ('9', "#5555FF"),
            ('a', "#55FF55"),
            ('b', "#55FFFF"),
            ('c', "#FF5555"),
            ('d', "#FF55FF"),
            ('e', "#FFFF55"),
            ('f', "#FFFFFF"),
            ('g', "#F0CF17"),
            ('h', "#E3D4D1"),
            ('i', "#CECACA"),
            ('j', "#443A3B"),
            ('m', "#971607"),
            ('n', "#B4684D"),
            ('p', "#DEB12D"),
            ('q', "#11A036"),
            ('s', "#2CBAA8"),
            ('t', "#21497B"),
            ('u', "#9A5CC6"),
            ('v', "#EB7214"),
        ];
        for &(code, hex) in expected_hex {
            assert_eq!(
                netease.get(code).unwrap().to_rgb_hex(),
                hex,
                "mismatch for §{}",
                code
            );
        }

        // Verify runtime apply_color_overrides works and forces a = 1.0
        let mut custom = SectionColorTable::compiled_defaults();
        let mut map = HashMap::new();
        map.insert("$7_color_format".to_string(), [0.776, 0.776, 0.776]);
        map.insert("$coin_color".to_string(), [0.94, 0.81, 0.09]);
        map.insert("$material_resin_color".to_string(), [0.92, 0.447, 0.078]);
        custom.apply_color_overrides(&map);
        assert_eq!(custom.get('7').unwrap().to_rgb_hex(), "#C6C6C6");
        assert_eq!(custom.get('g').unwrap().to_rgb_hex(), "#F0CF17");
        assert_eq!(custom.get('v').unwrap().to_rgb_hex(), "#EB7214");
        assert_eq!(custom.get('7').unwrap().a, 1.0);
    }

    #[test]
    fn test_section_parser_bedrock_precedence_and_state() {
        let parser = SectionCodeParser::default();
        let base = Color::new(0.8, 0.8, 0.8, 0.5);

        // Bedrock rule: color codes preserve base_color.a and do NOT clear bold/italic;
        // §m / §n are Material colors (Redstone / Copper), NOT strikethrough/underline!
        let parsed = parser.parse("§l§o§mA§nB§rC", base, Color::TRANSPARENT, false);
        assert_eq!(parsed.len(), 3);

        // 'A': bold=true, italic=true, Redstone #971607, alpha preserved = 0.5
        assert_eq!(parsed[0].ch, 'A');
        assert!(parsed[0].bold);
        assert!(parsed[0].italic);
        assert_eq!(parsed[0].color.to_rgb_hex(), "#971607");
        assert!((parsed[0].color.a - 0.5).abs() < 1e-6);

        // 'B': bold & italic STILL true after §n, Copper #B4684D, alpha preserved = 0.5
        assert_eq!(parsed[1].ch, 'B');
        assert!(parsed[1].bold);
        assert!(parsed[1].italic);
        assert_eq!(parsed[1].color.to_rgb_hex(), "#B4684D");
        assert!((parsed[1].color.a - 0.5).abs() < 1e-6);

        // 'C': §r resets color to base and clears bold & italic
        assert_eq!(parsed[2].ch, 'C');
        assert!(!parsed[2].bold);
        assert!(!parsed[2].italic);
        assert_eq!(parsed[2].color, base);

        // show_color_symbol emits § and code at 50% of base alpha while applying effect
        let shown = parser.parse("§cX", base, Color::TRANSPARENT, true);
        assert_eq!(shown.len(), 3);
        assert_eq!(shown[0].ch, SECTION_SIGN);
        assert!(shown[0].is_format_symbol);
        assert!((shown[0].color.a - 0.25).abs() < 1e-6);
        assert_eq!(shown[1].ch, 'c');
        assert!(shown[1].is_format_symbol);
        assert_eq!(shown[2].ch, 'X');
        assert_eq!(shown[2].color.to_rgb_hex(), "#FF5555");
    }

    #[test]
    fn test_thai_combining_bitmask_and_shadow_bold_offsets() {
        // Exact 16 Thai combining codepoints in U+0E31..=U+0E4E via mask 0x3FC003F9
        let mut matched = Vec::new();
        for cp in 0x0E00u32..=0x0E7Fu32 {
            if is_thai_combining(cp) {
                matched.push(cp);
            }
        }
        let expected: Vec<u32> = [0x0E31]
            .into_iter()
            .chain(0x0E34..=0x0E3A)
            .chain(0x0E47..=0x0E4E)
            .collect();
        assert_eq!(matched, expected);
        assert_eq!(matched.len(), 16);
        // U+0E32 (SARA AA) and U+0E33 (SARA AM) must NOT match
        assert!(!is_thai_combining(0x0E32));
        assert!(!is_thai_combining(0x0E33));

        // Shadow color & offset ASCII vs Unicode
        let sc = shadow_color(Color::new(1.0, 0.8, 0.4, 0.6));
        assert!((sc.r - 0.25).abs() < 1e-6);
        assert!((sc.g - 0.20).abs() < 1e-6);
        assert!((sc.b - 0.10).abs() < 1e-6);
        assert!((sc.a - 0.60).abs() < 1e-6);

        let off_ascii = shadow_offset(SHADOW_BASE_OFFSET, false);
        assert!((off_ascii[0] - 0.65).abs() < 1e-6);
        assert!((off_ascii[1] - 0.65).abs() < 1e-6);

        let off_unicode = shadow_offset(SHADOW_BASE_OFFSET, true);
        assert!((off_unicode[0] - 0.65 * 0.7692308).abs() < 1e-6);
        assert!((off_unicode[0] - 0.5).abs() < 1e-5);
        assert!((off_unicode[1] - 0.5).abs() < 1e-5);

        // Bold draw shift: +1.0 ASCII vs +0.5 Unicode
        assert_eq!(bold_draw_shift('A' as u32, false), 1.0);
        assert_eq!(bold_draw_shift('A' as u32, true), 0.5);
        assert_eq!(bold_draw_shift('人' as u32, false), 0.5);
        assert_eq!(BOLD_MEASURE_ADVANCE, 1.0);

        // Non-ASCII predicate
        assert!(!string_has_unicode("Hello World 123!"));
        assert!(!string_has_unicode("§l§cHello\u{00A0}\u{E000}"));
        assert!(string_has_unicode("Hello 你好"));
        assert!(string_has_unicode("ก\u{0E31}"));
    }

    #[test]
    fn test_strip_jsonc_handles_comments_strings_and_trailing_commas() {
        let raw = "\u{FEFF}// header comment\n{\n  \"url\": \"https://example.com//not-a-comment/*x*/\", // inline\n  /* multi\n     line */\n  \"arr\": [1, 2, 3,],\n}\n";
        let clean = strip_jsonc(raw);
        let val: serde_json::Value = serde_json::from_str(&clean).expect("valid JSON");
        assert_eq!(val["url"], "https://example.com//not-a-comment/*x*/");
        assert_eq!(val["arr"], serde_json::json!([1, 2, 3]));
    }

    #[test]
    fn test_thai_combining_zero_width_and_bold_measure_vs_draw() {
        // Synthetic 128x128 bitmap font with 5px wide 'A' and 1px wide 'i'
        let mut img = image::RgbaImage::new(128, 128);
        // 'A' (65 = row 4, col 1 -> x=8..16, y=32..40): fill 5 columns -> width = 5 + 1 = 6.0
        for y in 0..7 {
            for x in 0..5 {
                img.put_pixel(8 + x, 32 + y, image::Rgba([255, 255, 255, 255]));
            }
        }
        // 'i' (105 = row 6, col 9 -> x=72..80, y=48..56): fill 1 column -> width = 1 + 1 = 2.0
        for y in 0..7 {
            img.put_pixel(72, 48 + y, image::Rgba([255, 255, 255, 255]));
        }
        let mut png_bytes = Vec::new();
        {
            let mut cursor = std::io::Cursor::new(&mut png_bytes);
            img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        }
        let mut mem = MemoryFontProvider::new();
        mem.insert("font/default8.png", png_bytes);
        let engine = FontEngine::new(mem).unwrap();

        assert_eq!(engine.get_line_length("default", "A", 1.0, false), 6.0);
        assert_eq!(engine.get_line_length("default", "i", 1.0, false), 2.0);
        assert_eq!(engine.get_line_length("default", " ", 1.0, false), 4.0);

        // Thai combining mark U+0E31 adds 0 width
        let w_plain = engine.get_line_length("default", "Ai", 1.0, false);
        let w_thai = engine.get_line_length("default", "A\u{0E31}i", 1.0, false);
        assert_eq!(w_plain, 8.0);
        assert_eq!(w_thai, 8.0);

        // §l bold adds +1.0 per visible char in getLineLength
        assert_eq!(engine.get_line_length("default", "§lAi", 1.0, false), 10.0);

        // Bold layout emits 2 quads per visible glyph (4 quads total for "§lAi"),
        // with +1.0 shift on ASCII, plus shadow doubles to 8 quads (4 shadow first, 4 fg second)
        let mut params = TextLayoutParams::new("default", "§lAi", [0.0, 0.0, 100.0, 20.0]);
        params.shadow = true;
        let layout = engine.layout_glyphs(&params);
        assert_eq!(layout.glyphs.len(), 8);
        assert!(layout.glyphs[0..4].iter().all(|g| g.is_shadow));
        assert!(layout.glyphs[4..8].iter().all(|g| !g.is_shadow));
        // Second bold pass of 'A' is at x = 0.0 + 1.0 = 1.0; 'i' starts at x = 6.0 + 1.0 = 7.0
        assert!((layout.glyphs[4].x - 0.0).abs() < 1e-5);
        assert!((layout.glyphs[5].x - 1.0).abs() < 1e-5);
        assert!((layout.glyphs[6].x - 7.0).abs() < 1e-5);
        assert!((layout.glyphs[7].x - 8.0).abs() < 1e-5);
        // flushText +1.0 top offset on foreground Y
        assert!((layout.glyphs[4].y - 1.0).abs() < 1e-5);
        // ASCII shadow offset = +0.65
        assert!((layout.glyphs[0].x - 0.65).abs() < 1e-5);
        assert!((layout.glyphs[0].y - 1.65).abs() < 1e-5);
    }

    // -------------------------------------------------------------------------
    // 2. Real-asset tests: BitmapFont (default8.png, glyph_4E.png, glyph_E0.png)
    // -------------------------------------------------------------------------

    #[test]
    fn test_real_bitmap_font_ascii_cjk_and_pua_emoji() {
        let Some(provider) = netease_provider_if_present() else {
            return;
        };
        let rc: Rc<dyn FontAssetProvider> = Rc::new(provider);
        let bf = BitmapFont::load_default(Rc::clone(&rc), false).expect("load default8.png");

        assert_eq!(bf.ascii_dimensions(), (128, 128));
        assert_eq!(bf.line_height(), 10.0);
        assert_eq!(bf.build_scale(), 1.0);
        assert!(bf.should_snap_to_pixel());

        // Exact ASCII widths verified against default8.png
        assert_eq!(bf.char_width('A' as u32, false), 6.0);
        assert_eq!(bf.char_width(' ' as u32, false), 4.0);
        assert_eq!(bf.char_width('i' as u32, false), 2.0);
        assert_eq!(bf.char_width('l' as u32, false), 3.0);

        let g_a = bf.rasterize_glyph('A' as u32, false);
        assert_eq!((g_a.width, g_a.height), (8, 8));
        assert!(!g_a.pixels.is_empty_ink());
        assert!(!g_a.is_color);

        // Exact CJK widths from glyph_4E.png, glyph_4F.png, glyph_59.png (256x256, 16x16 cells)
        assert_eq!(bf.unicode_page_dimensions(0x4E), Some((256, 256)));
        assert_eq!(bf.unicode_page_dimensions(0x4F), Some((256, 256)));
        assert_eq!(bf.char_width('人' as u32, true), 8.5);
        assert_eq!(bf.char_left_offset('人' as u32, true), 0.5);
        assert_eq!(bf.char_width('习' as u32, true), 7.0); // U+4E60 has left=1 -> left_offset=0.0
        assert_eq!(bf.char_left_offset('习' as u32, true), 0.0);
        assert_eq!(bf.char_width('你' as u32, true), 8.5); // U+4F60 in glyph_4F.png
        assert_eq!(bf.char_left_offset('你' as u32, true), 0.5);
        assert_eq!(bf.char_width('好' as u32, true), 8.5); // U+597D in glyph_59.png

        let g_ren = bf.rasterize_glyph('人' as u32, true);
        assert_eq!((g_ren.width, g_ren.height), (16, 16));
        assert!(!g_ren.pixels.is_empty_ink());
        assert_eq!(g_ren.x_off, 0.5);
        assert_eq!(g_ren.quad_w, 8.0);
        assert_eq!(g_ren.quad_h, 8.0);

        // Exact PUA emoticon from glyph_E0.png (512x512, 32x32 cells, multi-color RGBA8!)
        assert_eq!(bf.unicode_page_dimensions(0xE0), Some((512, 512)));
        let g_emoji = bf.rasterize_glyph(0xE000, false);
        assert_eq!((g_emoji.width, g_emoji.height), (32, 32));
        assert_eq!(g_emoji.advance, 15.0);
        assert_eq!(g_emoji.x_off, -8.0);
        assert!(g_emoji.is_color);
        assert!(matches!(g_emoji.pixels, GlyphPixels::Rgba8(_)));
        assert!(!g_emoji.pixels.is_empty_ink());

        // Rune font (ascii_sga.png)
        let rune = BitmapFont::load_rune(rc).expect("load ascii_sga.png");
        assert_eq!(rune.ascii_dimensions(), (128, 128));
        assert!(rune.char_width('A' as u32, false) > 1.0);
    }

    // -------------------------------------------------------------------------
    // 3. Real-asset tests: MsdfSmoothFont (remapping.dat, smooth_00, smooth_21)
    // -------------------------------------------------------------------------

    #[test]
    fn test_real_msdf_smooth_font_remapping_fontdata_and_decode() {
        let Some(provider) = netease_provider_if_present() else {
            return;
        };
        let rc: Rc<dyn FontAssetProvider> = Rc::new(provider);
        let msdf = MsdfSmoothFont::load(rc, "font/smooth/smooth_").expect("load MsdfSmoothFont");

        // Exact remapping.dat count & entries
        assert_eq!(msdf.remapping_len(), 31_232);
        assert_eq!(msdf.remap_codepoint('A' as u32), Some(0x0041));
        assert_eq!(msdf.remap_codepoint('人' as u32), Some(0x2100));
        assert_eq!(msdf.remap_codepoint('一' as u32), Some(0x2101));
        assert_eq!(msdf.remap_codepoint('你' as u32), Some(0x4310));
        assert_eq!(msdf.remap_codepoint('好' as u32), Some(0x21B3));

        // Exact smooth_00.fontdata advances
        assert_eq!(msdf.page_header(0x00), Some(0));
        let adv_space = msdf.raw_advance(' ' as u32).expect("space advance");
        let adv_a = msdf.raw_advance('A' as u32).expect("'A' advance");
        let adv_ren = msdf.raw_advance('人' as u32).expect("'人' advance");
        assert!((adv_space - 0.19089574).abs() < 1e-6, "got {}", adv_space);
        assert!((adv_a - 0.469163).abs() < 1e-6, "got {}", adv_a);
        assert!((adv_ren - 0.90739846).abs() < 1e-6, "got {}", adv_ren);

        // Decode MSDF cell for 'A' (smooth_00.png) and '人' (smooth_21.png) at 3.2px/unit (ceil(8.0*3.2)=26) & native 64px
        let g_a = msdf.rasterize_glyph('A' as u32, 3.2).expect("rasterize A");
        assert_eq!((g_a.width, g_a.height), (26, 26));
        assert!(g_a.pixels.max_alpha() >= 250);
        let a_ink = g_a.pixels.nonzero_alpha_count();
        assert!(a_ink > 25 && a_ink < 600, "unexpected 'A' ink count {}", a_ink);

        let g_ren = msdf.rasterize_glyph('人' as u32, 0.0).expect("rasterize 人");
        assert_eq!((g_ren.width, g_ren.height), (64, 64));
        assert!(g_ren.pixels.max_alpha() >= 250);
        let ren_ink = g_ren.pixels.nonzero_alpha_count();
        assert!(
            ren_ink > 200 && ren_ink < 2500,
            "unexpected '人' ink count {}",
            ren_ink
        );

        // PUA emoji is NOT in smooth_*.fontdata (delegated to UnicodeFont via SmoothFontLatin alias)
        assert!(!msdf.supports_char(0xE000));
    }

    // -------------------------------------------------------------------------
    // 4. Real-asset tests: FontEngine + font_metadata.json + TTFs + measure_text
    // -------------------------------------------------------------------------

    #[test]
    fn test_real_font_engine_metadata_ttfs_and_measure_text() {
        let Some(provider) = netease_provider_if_present() else {
            return;
        };
        let engine = FontEngine::new(provider).expect("create FontEngine");

        // Verify vanilla_netease/font/font_metadata.json loaded (including NetEase fallback FZLTHJW_1)
        let meta = engine.metadata().expect("font_metadata.json loaded");
        assert_eq!(meta.version, 1);
        assert_eq!(engine.fallback_font_name(), Some("FZLTHJW_1"));
        // NetEase 3.11 overrides applied from real vanilla/ui/_global_variables.json
        assert_eq!(engine.color_table().get('7').unwrap().to_rgb_hex(), "#C6C6C6");
        assert_eq!(engine.color_table().get('g').unwrap().to_rgb_hex(), "#F0CF17");
        assert_eq!(engine.color_table().get('v').unwrap().to_rgb_hex(), "#EB7214");

        // Verify TrueTypeFont: FZLTHJW_1 & MinecraftSeven (target_font_render_size=20)
        assert_eq!(engine.build_scale("FZLTHJW_1"), TTF_BUILD_SCALE);
        assert!(!engine.should_snap_to_pixel("FZLTHJW_1"));
        assert!(engine.supports_string("FZLTHJW_1", "你好世界 Hello 123"));

        assert_eq!(engine.build_scale("MinecraftSeven"), TTF_BUILD_SCALE);
        assert!(!engine.should_snap_to_pixel("MinecraftSeven"));
        assert!(engine.supports_string("MinecraftSeven", "Hello World 123"));
        // MinecraftSeven lacks CJK -> backup_font_type switches to FZLTHJW_1!
        assert!(!engine.supports_string("MinecraftSeven", "你好"));
        assert_eq!(
            engine.resolve_active_font("MinecraftSeven", Some("FZLTHJW_1"), "你好"),
            "FZLTHJW_1"
        );

        // Verify TTF rasterization produces crisp non-empty alpha bitmaps
        let mut fzl_params =
            TextLayoutParams::new("FZLTHJW_1", "你好A", [10.0, 20.0, 200.0, 60.0]);
        fzl_params.gui_scale = 2.0;
        let fzl_layout = engine.layout_glyphs(&fzl_params);
        assert_eq!(fzl_layout.glyphs.len(), 3);
        for g in &fzl_layout.glyphs {
            assert!(g.bitmap.width > 0 && g.bitmap.height > 0);
            assert!(g.bitmap.pixels.max_alpha() >= 200);
        }

        // Verify SmoothFontLatin ("smooth") mixes MSDF + UnicodeFont PUA emoticon
        let smooth_layout = engine.layout_glyphs(&TextLayoutParams::new(
            "smooth",
            "Hi 人 \u{E000}",
            [0.0, 0.0, 200.0, 40.0],
        ));
        // 'H', 'i', '人', U+E000 (spaces emit no quad)
        assert_eq!(smooth_layout.glyphs.len(), 4);
        assert!(!smooth_layout.glyphs[0].bitmap.is_color);
        assert!(!smooth_layout.glyphs[2].bitmap.is_color);
        assert!(smooth_layout.glyphs[3].bitmap.is_color);

        // Measure English single-line & wrapped
        let en_single = engine.measure_text(
            "MinecraftSeven",
            "Hello Minecraft World",
            &MeasureOptions::default(),
        );
        assert_eq!(en_single.lines.len(), 1);
        assert!(!en_single.ellipsis_triggered);
        assert!(en_single.width > 60.0 && en_single.height >= 8.0 - 1e-4);

        let en_wrap = engine.measure_text(
            "MinecraftSeven",
            "Hello Minecraft World",
            &MeasureOptions {
                max_width: en_single.width * 0.55,
                max_height: 100.0,
                ..MeasureOptions::default()
            },
        );
        assert!(en_wrap.lines.len() >= 2, "expected wrap: {:?}", en_wrap.lines);
        assert!(en_wrap.width <= en_single.width * 0.55 + 1.0);
        assert!(!en_wrap.ellipsis_triggered);

        // Measure mixed CJK + ASCII wrapping on smooth font (PyreactBase.label default!)
        let cjk_text = "欢迎来到PyreactMC无头渲染引擎测试界面";
        let cjk_wrap = engine.measure_text(
            "smooth",
            cjk_text,
            &MeasureOptions {
                max_width: 60.0,
                max_height: 100.0,
                ..MeasureOptions::default()
            },
        );
        assert!(
            cjk_wrap.lines.len() >= 3,
            "expected multi-line CJK wrap, got {:?}",
            cjk_wrap.lines
        );
        assert!(cjk_wrap.width <= 60.0);
        assert!(!cjk_wrap.ellipsis_triggered);

        // Verify explicit '\n' multiline + line_padding increases height linearly
        let m_pad0 = engine.measure_text(
            "smooth",
            "第一行\n第二行\n第三行",
            &MeasureOptions {
                line_padding: 0.0,
                ..MeasureOptions::default()
            },
        );
        let m_pad4 = engine.measure_text(
            "smooth",
            "第一行\n第二行\n第三行",
            &MeasureOptions {
                line_padding: 4.0,
                ..MeasureOptions::default()
            },
        );
        assert_eq!(m_pad0.lines.len(), 3);
        assert_eq!(m_pad4.lines.len(), 3);
        assert!((m_pad0.height - 30.0).abs() < 1e-4);
        assert!((m_pad4.height - 42.0).abs() < 1e-4);

        // Verify "..." ellipsis truncation when vertical height clips lines
        let ellip = engine.measure_text(
            "smooth",
            "第一行内容非常长会被截断\n第二行内容溢出不可见\n第三行溢出",
            &MeasureOptions {
                max_width: 50.0,
                max_height: 12.0, // fits only 1 line (line_step = 10.0)
                ..MeasureOptions::default()
            },
        );
        assert!(ellip.ellipsis_triggered);
        assert_eq!(ellip.lines.len(), 1);
        assert!(
            ellip.lines[0].ends_with("..."),
            "expected trailing ellipsis, got {:?}",
            ellip.lines[0]
        );
        assert!(ellip.width <= 50.0);

        // Caret mode suppresses "..." ellipsis
        let caret = engine.measure_text(
            "smooth",
            "第一行内容非常长\n第二行内容",
            &MeasureOptions {
                max_width: 50.0,
                max_height: 12.0,
                track_caret: true,
                ..MeasureOptions::default()
            },
        );
        assert!(caret.ellipsis_triggered);
        assert!(!caret.lines[0].ends_with("..."));

        // Verify auto_scale binary search shrinks font_scale to fit box cleanly
        let scaled = engine.measure_text(
            "FZLTHJW_1",
            "自动缩放标题文本 AutoScale",
            &MeasureOptions {
                max_width: 80.0,
                max_height: 14.0,
                auto_scale: true,
                ..MeasureOptions::default()
            },
        );
        assert!(!scaled.ellipsis_triggered);
        assert!(scaled.width <= 80.0);
        assert!(scaled.height <= 14.0);
        assert!(scaled.effective_font_scale > 0.1 && scaled.effective_font_scale < 2.0);
    }

    #[test]
    fn test_western_hyphenation_and_font_size_multipliers() {
        assert_eq!(FontSize::Small.multiplier(), 0.5);
        assert_eq!(FontSize::Normal.multiplier(), 1.0);
        assert_eq!(FontSize::Large.multiplier(), 2.0);
        assert_eq!(FontSize::ExtraLarge.multiplier(), 4.0);
        assert_eq!(FontSize::from_str_name("extra_large"), FontSize::ExtraLarge);

        // Build tiny synthetic 6px-per-glyph ASCII font for deterministic hyphenation test
        let mut img = image::RgbaImage::new(128, 128);
        for slot in 0x21u32..=0x7Eu32 {
            let col = slot & 0xF;
            let row = (slot >> 4) & 0xF;
            for y in 0..7 {
                for x in 0..5 {
                    img.put_pixel(col * 8 + x, row * 8 + y, image::Rgba([255, 255, 255, 255]));
                }
            }
        }
        let mut png_bytes = Vec::new();
        {
            let mut cursor = std::io::Cursor::new(&mut png_bytes);
            img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        }
        let mut mem = MemoryFontProvider::new();
        mem.insert("font/default8.png", png_bytes);
        let engine = FontEngine::new(mem).unwrap();

        // With language_uses_hyphens = true and hide_hyphen = false: "Supercalifragilistic" splits with '-'
        let with_hyph = engine.measure_text(
            "default",
            "Supercalifragilistic",
            &MeasureOptions {
                max_width: 36.0, // 6 chars max (6px each) -> 5 chars + '-'
                max_height: 100.0,
                language_uses_hyphens: true,
                hide_hyphen: false,
                ..MeasureOptions::default()
            },
        );
        assert!(with_hyph.lines.len() >= 3);
        assert!(with_hyph.lines[0].ends_with('-'));

        // With hide_hyphen = true: no '-' appended
        let no_hyph = engine.measure_text(
            "default",
            "Supercalifragilistic",
            &MeasureOptions {
                max_width: 36.0,
                max_height: 100.0,
                language_uses_hyphens: true,
                hide_hyphen: true,
                ..MeasureOptions::default()
            },
        );
        assert!(!no_hyph.lines[0].ends_with('-'));
        assert_eq!(no_hyph.lines[0], "Superc");

        // Ellipsis returns empty string when "..." itself exceeds max_width
        let tiny_ellip = engine.measure_text(
            "default",
            "Hello World",
            &MeasureOptions {
                max_width: 12.0, // space (4) fits, "..." (18) does NOT fit
                max_height: 12.0,
                ..MeasureOptions::default()
            },
        );
        assert!(tiny_ellip.ellipsis_triggered);
        assert!(tiny_ellip.text.is_empty());

        // Path traversal guard in DirStackFontProvider
        let prov = DirStackFontProvider::new(vec![PathBuf::from(".")]);
        assert!(prov.resolve_path("../Cargo.toml").is_none());
    }

    #[test]
    fn test_alignment_italic_and_unicode_bold_vs_measure() {
        let Some(provider) = netease_provider_if_present() else {
            return;
        };
        let engine = FontEngine::new(provider).expect("create FontEngine");

        // Horizontal alignment: Left vs Center vs Right on "AB" (width = 12.0 in default8)
        let mut p_left = TextLayoutParams::new("default", "AB", [0.0, 0.0, 100.0, 20.0]);
        p_left.alignment = TextAlignment::Left;
        let l_left = engine.layout_glyphs(&p_left);

        let mut p_center = TextLayoutParams::new("default", "AB", [0.0, 0.0, 100.0, 20.0]);
        p_center.alignment = TextAlignment::Center;
        let l_center = engine.layout_glyphs(&p_center);

        let mut p_right = TextLayoutParams::new("default", "AB", [0.0, 0.0, 100.0, 20.0]);
        p_right.alignment = TextAlignment::Right;
        let l_right = engine.layout_glyphs(&p_right);

        assert!((l_left.glyphs[0].x - 0.0).abs() < 1e-5);
        // Center: box_off = trunc(100 / 2) = 50, line_off = trunc(12 / 2) = 6 -> 44.0
        assert!((l_center.glyphs[0].x - 44.0).abs() < 1e-5);
        // Right: box_off = 100, line_off = 12 -> 88.0
        assert!((l_right.glyphs[0].x - 88.0).abs() < 1e-5);

        // Italic shear = 1.0 * total_scale (at Large = 2.0 -> italic_shear_x = 2.0)
        let mut p_italic = TextLayoutParams::new("default", "§oA", [0.0, 0.0, 100.0, 20.0]);
        p_italic.font_size = FontSize::Large;
        let l_italic = engine.layout_glyphs(&p_italic);
        assert_eq!(l_italic.glyphs.len(), 1);
        assert!((l_italic.glyphs[0].italic_shear_x - 2.0).abs() < 1e-5);

        // Unicode bold quirk:
        // - getLineLength adds +1.0 per visible char ('人' = 8.5 -> 2*'人' = 17.0, bold = 19.0)
        // - layout_glyphs draws second pass at +0.5f and advances by char_w + 0.5f!
        assert_eq!(engine.get_line_length("default", "人人", 1.0, false), 17.0);
        assert_eq!(engine.get_line_length("default", "§l人人", 1.0, false), 19.0);
        let mut p_ubold = TextLayoutParams::new("default", "§l人人", [0.0, 0.0, 100.0, 20.0]);
        p_ubold.shadow = true;
        let l_ubold = engine.layout_glyphs(&p_ubold);
        assert!(l_ubold.force_unicode);
        // 2 chars * 2 bold passes * (shadow + fg) = 8 quads
        assert_eq!(l_ubold.glyphs.len(), 8);
        // Foreground quads start at index 4; '人' has x_off = +0.5
        let fg0_x = l_ubold.glyphs[4].x; // 0.0 + 0.5 = 0.5
        let fg1_x = l_ubold.glyphs[5].x; // 0.0 + 0.5 (bold) + 0.5 (x_off) = 1.0
        let fg2_x = l_ubold.glyphs[6].x; // (8.5 + 0.5) + 0.5 = 9.5
        assert!((fg1_x - fg0_x - 0.5).abs() < 1e-5);
        assert!((fg2_x - fg0_x - 9.0).abs() < 1e-5);
        // Unicode shadow offset = 0.65 * 0.7692308 = 0.5
        assert!((l_ubold.glyphs[0].x - fg0_x - 0.65 * 0.7692308).abs() < 1e-5);
        assert!((l_ubold.glyphs[0].y - l_ubold.glyphs[4].y - 0.65 * 0.7692308).abs() < 1e-5);
    }

    #[test]
    fn test_real_ttf_direct_hhea_metrics_and_caching() {
        let Some(provider) = netease_provider_if_present() else {
            return;
        };
        let seven =
            TrueTypeFont::load(&provider, "font/minecraft-seven", 0, 20).expect("load seven.ttf");
        assert!((seven.norm_scale() - 8.0 / 20.0).abs() < 1e-6);
        assert_eq!(seven.build_scale(), TTF_BUILD_SCALE);
        assert!(!seven.should_snap_to_pixel());
        assert!(seven.line_height() >= 8.0 - 1e-4);
        assert!(seven.ascent() > 0.0);

        let g1 = seven.rasterize_glyph('M' as u32, 4.0).expect("rasterize M");
        let g2 = seven.rasterize_glyph('M' as u32, 4.0).expect("cached M");
        assert!(Rc::ptr_eq(&g1, &g2));
        assert_eq!(seven.raster_cache_len(), 1);
        assert!(g1.width > 0 && g1.height > 0);
        assert!(g1.pixels.max_alpha() >= 200);

        let fzl = TrueTypeFont::load(&provider, "font/FZLTHJW_1", 0, 64).expect("load FZLTHJW_1");
        assert!((fzl.norm_scale() - 8.0 / 64.0).abs() < 1e-6);
        assert!(fzl.supports_char('中' as u32));
        let g_cn = fzl.rasterize_glyph('中' as u32, 4.0).expect("rasterize 中");
        assert!(g_cn.width > 0 && g_cn.height > 0);
        assert!(g_cn.pixels.nonzero_alpha_count() > 30);
    }
}
