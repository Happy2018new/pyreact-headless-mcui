//! Comprehensive white-box verification tests for `mcui-render`.

use mcui_render::{
    compute_diff, compute_display_list_dirty_rect, decode_mudl_buffer, display_list_has_overlay,
    explain_pixel, export_display_list_to_mudl, find_overlay_batch_split, flush_text_draw_origin,
    rasterize, rasterize_batches_into, rasterize_into, rasterize_into_region,
    rasterize_mudl_reference, render_diff_montage, text_shadow_color, text_shadow_offset,
    ClipDirection, ControlBbox, DiffConfig, DisplayList, ExcludedRect, Framebuffer, GlyphAtlas,
    GlyphQuadCmd, GuiData, NineSliceMode, PixelHitKind, PlaceholderDrawCmd, RenderBatch,
    SpriteDrawCmd, SpriteMaterial, StaticAtlas, TextureId, TextureImage, TextureStore, TiledMode,
    WrapMode, GUI_SCALE_MOBILE_MIN, GUI_SCALE_TABLE, MUDL_HEADER_BYTES, MUDL_QUAD_BYTES,
    MUDL_VERSION, OVERLAY_LAYER_THRESHOLD, TEX_ID_GLYPH_ATLAS, TEX_ID_STATIC_ATLAS,
    TEX_ID_STATIC_BASE,
};

fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

/// Build a synthetic 9-slice texture (`w x h`) with distinct colors per region:
/// - TL corner: red     [255, 0, 0, 255]
/// - TR corner: green   [0, 255, 0, 255]
/// - BL corner: blue    [0, 0, 255, 255]
/// - BR corner: yellow  [255, 255, 0, 255]
/// - Top edge:  cyan    [0, 255, 255, 255]
/// - Bot edge:  magenta [255, 0, 255, 255]
/// - Left edge: orange  [255, 128, 0, 255]
/// - Right edge:purple  [128, 0, 255, 255]
/// - Center:    gray    [100, 100, 100, 255]
fn make_nineslice_texture(w: u32, h: u32, l: u32, t: u32, r: u32, b: u32) -> TextureImage {
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let col = if x < l {
                0
            } else if x >= w - r {
                2
            } else {
                1
            };
            let row = if y < t {
                0
            } else if y >= h - b {
                2
            } else {
                1
            };
            let rgba = match (row, col) {
                (0, 0) => [255, 0, 0, 255],
                (0, 1) => [0, 255, 255, 255],
                (0, 2) => [0, 255, 0, 255],
                (1, 0) => [255, 128, 0, 255],
                (1, 1) => [100, 100, 100, 255],
                (1, 2) => [128, 0, 255, 255],
                (2, 0) => [0, 0, 255, 255],
                (2, 1) => [255, 0, 255, 255],
                (2, 2) => [255, 255, 0, 255],
                _ => unreachable!(),
            };
            let idx = ((y * w + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    TextureImage::new(w, h, pixels, "synthetic/nineslice.png").unwrap()
}

/// Build a 4-quadrant color texture (TL=Red, TR=Green, BL=Blue, BR=White).
fn make_quadrant_texture(w: u32, h: u32) -> TextureImage {
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let hw = w / 2;
    let hh = h / 2;
    for y in 0..h {
        for x in 0..w {
            let rgba = match (x < hw, y < hh) {
                (true, true) => [255, 0, 0, 255],     // TL Red
                (false, true) => [0, 255, 0, 255],    // TR Green
                (true, false) => [0, 0, 255, 255],    // BL Blue
                (false, false) => [255, 255, 255, 255], // BR White
            };
            let idx = ((y * w + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    TextureImage::new(w, h, pixels, "synthetic/quadrant.png").unwrap()
}

// ============================================================================
// 1. GuiData scale table & asymmetric truncf/ceilf snapping
// ============================================================================

#[test]
fn test_gui_data_scale_table_and_snapping() {
    assert_eq!(GUI_SCALE_TABLE, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
    assert!(approx_eq(GUI_SCALE_MOBILE_MIN, 0.65, 1e-6));

    // Auto desktop scales (`0x6e90770`)
    let g720 = GuiData::auto_desktop(1280, 720, 0);
    assert_eq!(g720.gui_scale, 2.0);
    assert_eq!(g720.logical_w, 640.0);
    assert_eq!(g720.logical_h, 360.0);
    assert_eq!(GuiData::auto_desktop(1280, 720, -1).gui_scale, 1.0);
    assert_eq!(GuiData::auto_desktop(1280, 720, -99).gui_scale, 1.0);
    assert_eq!(GuiData::auto_desktop(1280, 720, 5).gui_scale, 2.0);

    let g1080 = GuiData::auto_desktop(1920, 1080, 0);
    assert_eq!(g1080.gui_scale, 4.0);
    assert_eq!(g1080.logical_w, 480.0);
    assert_eq!(g1080.logical_h, 270.0);
    assert_eq!(GuiData::auto_desktop(1920, 1080, -1).gui_scale, 3.0);
    assert_eq!(GuiData::auto_desktop(1920, 1080, -2).gui_scale, 2.0);
    assert_eq!(GuiData::auto_desktop(1920, 1080, -5).gui_scale, 2.0); // clamped to ceil(4 * 0.5) = 2

    let g4k = GuiData::auto_desktop(3840, 2160, 0);
    assert_eq!(g4k.gui_scale, 8.0);
    assert_eq!(GuiData::auto_desktop(3840, 2160, -10).gui_scale, 4.0);

    // Asymmetric truncf vs ceilf at gui_scale = 2.0, 3.0, 4.0 (positive AND negative!)
    for &scale in &[2.0_f32, 3.0_f32, 4.0_f32] {
        let g = GuiData::new(1280, 720, scale);
        let inv = 1.0_f32 / scale;
        assert!(approx_eq(g.inv_gui_scale, inv, 1e-7));
        assert!(approx_eq(g.to_phys_x(12.5), 12.5 * scale, 1e-6));

        // Positive fractional: 1.0 + 0.9 / scale -> trunc gives 1.0, ceil gives 1.0 + 1/scale
        let pos_v = 1.0_f32 + 0.9_f32 * inv;
        assert!(approx_eq(g.round_to_nearest_pixel(pos_v), 1.0, 1e-6));
        assert!(approx_eq(g.ceil_to_nearest_pixel(pos_v), 1.0 + inv, 1e-6));

        // Negative fractional: -(1.0 + 0.9 / scale):
        // scaled = -(scale + 0.9). Both trunc() and ceil() move toward zero -> -scale -> -1.0!
        let neg_v = -(1.0_f32 + 0.9_f32 * inv);
        assert!(approx_eq(g.round_to_nearest_pixel(neg_v), -1.0, 1e-6));
        assert!(approx_eq(g.ceil_to_nearest_pixel(neg_v), -1.0, 1e-6));

        // Exact integer pixel multiple: trunc == ceil == v
        let exact = 3.0_f32 + inv;
        assert!(approx_eq(g.round_to_nearest_pixel(exact), exact, 1e-6));
        assert!(approx_eq(g.ceil_to_nearest_pixel(exact), exact, 1e-6));
    }

    // Specific numeric check at gui_scale = 2.0
    let g2 = GuiData::new(640, 360, 2.0);
    assert_eq!(g2.round_to_nearest_pixel(1.75), 1.5); // 3.5 -> trunc 3 -> 1.5
    assert_eq!(g2.ceil_to_nearest_pixel(1.75), 2.0); // 3.5 -> ceil 4 -> 2.0
    assert_eq!(g2.round_to_nearest_pixel(-1.75), -1.5); // -3.5 -> trunc -3 -> -1.5 (toward zero!)
    assert_eq!(g2.ceil_to_nearest_pixel(-1.75), -1.5); // -3.5 -> ceil -3 -> -1.5
    assert_eq!(g2.round_to_nearest_pixel(-1.25), -1.0); // -2.5 -> trunc -2 -> -1.0

    // Scissor normalization & degenerate < 1.0 skip
    assert!(g2.scissor_to_phys_bounds([10.0, 10.0, 0.99, 20.0]).is_none());
    assert!(g2.scissor_to_phys_bounds([10.0, 10.0, 20.0, 0.5]).is_none());
    assert_eq!(
        g2.scissor_to_phys_bounds([10.0, 20.0, 30.0, 40.0]),
        Some([20, 40, 80, 120])
    );
}

// ============================================================================
// 2. Standard drawImage: nearest vs bilinear vs grayscale, alpha, scissor, PNG
// ============================================================================

#[test]
fn test_draw_image_materials_alpha_scissor_and_png() {
    let mut store = TextureStore::new();
    // 2x1 texture: left texel pure Red, right texel pure Blue
    let tex = TextureImage::new(
        2,
        1,
        vec![255, 0, 0, 255, 0, 0, 255, 255],
        "synthetic/rb_2x1.png",
    )
    .unwrap();
    // Verify wrap modes directly
    assert_eq!(tex.sample_nearest_wrapped(1.25, 0.5, WrapMode::Repeat), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(tex.sample_nearest_wrapped(1.25, 0.5, WrapMode::Clamp), [0.0, 0.0, 1.0, 1.0]);

    let tex_id = store.insert(tex);
    let gui = GuiData::new(40, 20, 1.0);

    // Stretch 2x1 texture onto 4x4 quads:
    // Pixel centers at x=0..4 -> u = 0.125, 0.375, 0.625, 0.875
    // Nearest:  [Red, Red, Blue, Blue]
    // Bilinear: u=0.375 => tx = 0.375*2 - 0.5 = 0.25 -> 75% Red + 25% Blue = [191, 0, 64]
    let mut dl = DisplayList::new();
    // Nearest at (0, 0)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 1,
        control_path: "/nearest".into(),
        pos: [0.0, 0.0],
        size: [4.0, 4.0],
        texture_id: Some(tex_id),
        material: SpriteMaterial::StandardNearest,
        ..Default::default()
    });
    // Bilinear at (6, 0)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 2,
        control_path: "/bilinear".into(),
        pos: [6.0, 0.0],
        size: [4.0, 4.0],
        texture_id: Some(tex_id),
        material: SpriteMaterial::StandardBilinear,
        ..Default::default()
    });
    // Grayscale Nearest at (12, 0): Red -> 0.3*255 = 76.5 -> 77; Blue -> 0.11*255 = 28.05 -> 28
    dl.push_sprite(SpriteDrawCmd {
        control_id: 3,
        control_path: "/gray_nearest".into(),
        pos: [12.0, 0.0],
        size: [4.0, 4.0],
        texture_id: Some(tex_id),
        material: SpriteMaterial::GrayscaleNearest,
        ..Default::default()
    });
    // Grayscale Bilinear at (18, 0)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 4,
        control_path: "/gray_bilinear".into(),
        pos: [18.0, 0.0],
        size: [4.0, 4.0],
        texture_id: Some(tex_id),
        material: SpriteMaterial::GrayscaleBilinear,
        ..Default::default()
    });
    // Alpha blending: opaque white base at (0, 8, 6x6), then 50% green overlay at (2, 10, 4x4)
    dl.push_sprite(SpriteDrawCmd::solid([1.0, 1.0, 1.0, 1.0], [0.0, 8.0], [6.0, 6.0]));
    dl.push_sprite(SpriteDrawCmd::solid([0.0, 1.0, 0.0, 0.5], [2.0, 10.0], [4.0, 4.0]));

    // Scissor clipping: red 10x10 at (24, 0) clipped to (26, 2, 4, 4)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 7,
        control_path: "/scissored".into(),
        pos: [24.0, 0.0],
        size: [10.0, 10.0],
        color: [1.0, 0.0, 0.0, 1.0],
        scissor: Some([26.0, 2.0, 4.0, 4.0]),
        ..Default::default()
    });

    // Degenerate scissor batch (< 1.0w): MUST be skipped completely (`0x74a6d18`)!
    let mut degen_batch = RenderBatch::new(Some([10.0, 10.0, 0.5, 8.0]));
    degen_batch
        .sprites
        .push(SpriteDrawCmd::solid([1.0, 1.0, 0.0, 1.0], [10.0, 10.0], [8.0, 8.0]));
    dl.push_batch(degen_batch);

    let fb = rasterize(&dl, &store, &gui);

    // Nearest checks
    assert_eq!(fb.get_pixel(0, 1), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(1, 1), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(2, 1), [0, 0, 255, 255]);
    assert_eq!(fb.get_pixel(3, 1), [0, 0, 255, 255]);

    // Bilinear checks (middle pixels blend 75/25 and 25/75!)
    assert_eq!(fb.get_pixel(6, 1), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(7, 1), [191, 0, 64, 255]);
    assert_eq!(fb.get_pixel(8, 1), [64, 0, 191, 255]);
    assert_eq!(fb.get_pixel(9, 1), [0, 0, 255, 255]);

    // Grayscale Nearest checks (Bedrock shader weights: 0.3*R + 0.59*G + 0.11*B)
    assert_eq!(fb.get_pixel(12, 1), [77, 77, 77, 255]); // 0.3 * 255 = 76.5 -> 77
    assert_eq!(fb.get_pixel(15, 1), [28, 28, 28, 255]); // 0.11 * 255 = 28.05 -> 28

    // Grayscale Bilinear check at pixel 19 (75% red + 25% blue -> luma = 0.75*0.3 + 0.25*0.11 = 0.2525 -> 64)
    let gb = fb.get_pixel(19, 1);
    assert_eq!(gb[0], gb[1]);
    assert_eq!(gb[1], gb[2]);
    assert!((gb[0] as i32 - 64).abs() <= 1);

    // Alpha blend: 50% green over white -> [128, 255, 128, 255]
    assert_eq!(fb.get_pixel(0, 8), [255, 255, 255, 255]);
    assert_eq!(fb.get_pixel(3, 11), [128, 255, 128, 255]);

    // Scissor: outside [26..30, 2..6] remains black, inside is red
    assert_eq!(fb.get_pixel(25, 3), [0, 0, 0, 255]);
    assert_eq!(fb.get_pixel(26, 2), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(29, 5), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(30, 5), [0, 0, 0, 255]);

    // Degenerate scissor batch was skipped
    assert_eq!(fb.get_pixel(10, 12), [0, 0, 0, 255]);

    // PNG roundtrip
    let png_bytes = fb.encode_png().unwrap();
    let decoded = Framebuffer::decode_png(&png_bytes).unwrap();
    assert_eq!(fb, decoded);
}

// ============================================================================
// 3. Native NinePatchLayer vs NetEase oldNineSlice (`0x100cf014`)
// ============================================================================

#[test]
fn test_nineslice_bedrock_vs_netease_old_and_clip_fallback() {
    let mut store = TextureStore::new();
    // 16x16 texture with 4px borders on all sides
    let tex_id = store.insert(make_nineslice_texture(16, 16, 4, 4, 4, 4));

    // At gui_scale = 2.0:
    // - Native Bedrock slices [4, 4, 4, 4] occupy 4 LOGICAL units = 8 PHYSICAL pixels!
    // - NetEase oldNineSlice (4, 4, 4, 4) scales by inv_gui_scale (0.5) => 2 LOGICAL units = 4 PHYSICAL pixels!
    let gui = GuiData::new(128, 64, 2.0);

    // 3a. Native Bedrock 9-slice at logical (0, 0), size (30, 20) -> phys (0..60, 0..40)
    let mut dl_bedrock = DisplayList::new();
    dl_bedrock.push_sprite(SpriteDrawCmd {
        control_id: 1,
        control_path: "/bedrock_ns".into(),
        pos: [0.0, 0.0],
        size: [30.0, 20.0],
        texture_id: Some(tex_id),
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [4.0, 4.0, 4.0, 4.0],
            base_size: None,
            tiled: false,
        },
        ..Default::default()
    });
    let fb_b = rasterize(&dl_bedrock, &store, &gui);
    // TL corner is 8x8 physical pixels [0..8, 0..8] -> RED
    assert_eq!(fb_b.get_pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(fb_b.get_pixel(7, 7), [255, 0, 0, 255]);
    // Top edge starts at phys x=8 -> CYAN
    assert_eq!(fb_b.get_pixel(8, 2), [0, 255, 255, 255]);
    // TR corner [52..60, 0..8] -> GREEN
    assert_eq!(fb_b.get_pixel(59, 0), [0, 255, 0, 255]);
    // Center [8..52, 8..32] -> GRAY
    assert_eq!(fb_b.get_pixel(30, 20), [100, 100, 100, 255]);
    // BL corner [0..8, 32..40] -> BLUE, BR corner [52..60, 32..40] -> YELLOW
    assert_eq!(fb_b.get_pixel(1, 39), [0, 0, 255, 255]);
    assert_eq!(fb_b.get_pixel(59, 39), [255, 255, 0, 255]);

    // 3b. Native Bedrock with `base_size = Some([8.0, 8.0])` (2x HD texture):
    // Logical border = 2.0 (4 phys px), UV border = 2 * (16 / 8) = 4 texels!
    let mut dl_hd = DisplayList::new();
    dl_hd.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [20.0, 20.0],
        texture_id: Some(tex_id),
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [2.0, 2.0, 2.0, 2.0],
            base_size: Some([8.0, 8.0]),
            tiled: false,
        },
        ..Default::default()
    });
    let fb_hd = rasterize(&dl_hd, &store, &gui);
    assert_eq!(fb_hd.get_pixel(3, 3), [255, 0, 0, 255]); // TL corner 4x4 phys px
    assert_eq!(fb_hd.get_pixel(4, 1), [0, 255, 255, 255]); // Top edge starts at phys x=4!
    assert_eq!(fb_hd.get_pixel(20, 20), [100, 100, 100, 255]); // Center

    // 3c. Degenerate collapse when size < L+R (size = [6, 6], slices = [4, 4, 4, 4]):
    // Collapses proportionally to 3 logical units (6 phys px) per corner, no overflow outside [0..12, 0..12]!
    let mut dl_collapse = DisplayList::new();
    dl_collapse.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [6.0, 6.0],
        texture_id: Some(tex_id),
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [4.0, 4.0, 4.0, 4.0],
            base_size: None,
            tiled: false,
        },
        ..Default::default()
    });
    let fb_col = rasterize(&dl_collapse, &store, &gui);
    assert_eq!(fb_col.get_pixel(0, 0), [255, 0, 0, 255]); // TL red
    assert_eq!(fb_col.get_pixel(11, 0), [0, 255, 0, 255]); // TR green
    assert_eq!(fb_col.get_pixel(0, 11), [0, 0, 255, 255]); // BL blue
    assert_eq!(fb_col.get_pixel(11, 11), [255, 255, 0, 255]); // BR yellow
    assert_eq!(fb_col.get_pixel(12, 0), [0, 0, 0, 255]); // Zero overflow outside bounds!

    // 3d. NetEase oldNineSlice (`0x100cf014`) at gui_scale = 2.0:
    // Borders = 4 * inv_gui_scale = 2 logical units = 4 PHYSICAL pixels!
    let mut dl_old = DisplayList::new();
    dl_old.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [30.0, 20.0],
        texture_id: Some(tex_id),
        nineslice: NineSliceMode::NetEaseOld {
            top: 4.0,
            bottom: 4.0,
            left: 4.0,
            right: 4.0,
        },
        ..Default::default()
    });
    let fb_old = rasterize(&dl_old, &store, &gui);
    // TL corner is 4x4 physical pixels [0..4, 0..4] (HALF of native Bedrock!)
    assert_eq!(fb_old.get_pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(fb_old.get_pixel(3, 3), [255, 0, 0, 255]);
    // At phys x=4, y=2 it is ALREADY the top edge (CYAN), NOT the corner!
    assert_eq!(fb_old.get_pixel(4, 2), [0, 255, 255, 255]);
    // Center at phys (30, 20) -> GRAY
    assert_eq!(fb_old.get_pixel(30, 20), [100, 100, 100, 255]);
    // BR corner [56..60, 36..40] -> YELLOW
    assert_eq!(fb_old.get_pixel(59, 39), [255, 255, 0, 255]);

    // 3e. NetEase oldNineSlice `0.5 * tex` clamping (left=20 > 8 -> clamped to 8 = 4 logical = 8 phys px)
    let mut dl_clamp = DisplayList::new();
    dl_clamp.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [30.0, 20.0],
        texture_id: Some(tex_id),
        nineslice: NineSliceMode::NetEaseOld {
            top: 4.0,
            bottom: 4.0,
            left: 20.0, // clamped to 8.0 in f64!
            right: 4.0,
        },
        ..Default::default()
    });
    let fb_cl = rasterize(&dl_clamp, &store, &gui);
    // Clamped left border = 8 phys px; UV [0..0.5] spans TL red [0..4] and top cyan [4..8]
    assert_eq!(fb_cl.get_pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(fb_cl.get_pixel(6, 0), [0, 255, 255, 255]);

    // 3f. NetEase oldNineSlice clip fallback (`0x6f487b4`):
    // When clip_direction != None && clip_ratio != 0.0, falls back to NATIVE Bedrock path
    // (where border is 4 logical = 8 physical pixels, NOT invGuiScale-scaled 4 phys pixels)!
    let mut dl_fallback = DisplayList::new();
    dl_fallback.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [30.0, 20.0],
        texture_id: Some(tex_id),
        nineslice: NineSliceMode::NetEaseOld {
            top: 4.0,
            bottom: 4.0,
            left: 4.0,
            right: 4.0,
        },
        clip_direction: ClipDirection::Left,
        clip_ratio: 0.5,
        clip_pixelperfect: false,
        ..Default::default()
    });
    let fb_fb = rasterize(&dl_fallback, &store, &gui);
    // Proof of fallback to native Bedrock path: phys (6, 6) is STILL inside the 8x8 TL red corner!
    assert_eq!(fb_fb.get_pixel(6, 6), [255, 0, 0, 255]);
    // Left half [0..30] is visible, right half [30..60] is clipped out!
    assert_eq!(fb_fb.get_pixel(25, 20), [100, 100, 100, 255]);
    assert_eq!(fb_fb.get_pixel(35, 20), [0, 0, 0, 255]);
}

// ============================================================================
// 4. All 6 clip_directions + clip_pixelperfect, fill, keep_ratio, tiled, rotate 90 CCW
// ============================================================================

#[test]
fn test_clip_directions_and_clip_pixelperfect() {
    let mut store = TextureStore::new();
    let tex_id = store.insert(make_quadrant_texture(10, 10));
    let gui = GuiData::new(20, 20, 1.0);

    // Helper to rasterize single clipped 10x10 sprite at (0, 0)
    let render_clip = |dir: ClipDirection, ratio: f32, pp: bool| -> Framebuffer {
        let mut dl = DisplayList::new();
        dl.push_sprite(SpriteDrawCmd {
            pos: [0.0, 0.0],
            size: [10.0, 10.0],
            texture_id: Some(tex_id),
            clip_direction: dir,
            clip_ratio: ratio,
            clip_pixelperfect: pp,
            ..Default::default()
        });
        rasterize(&dl, &store, &gui)
    };

    // None: full 10x10 visible
    let fb_none = render_clip(ClipDirection::None, 0.5, false);
    assert_eq!(fb_none.get_pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(fb_none.get_pixel(9, 9), [255, 255, 255, 255]);

    // Left (ratio 0.4 -> keeps left 6px: x=0..6)
    let fb_left = render_clip(ClipDirection::Left, 0.4, false);
    assert_eq!(fb_left.get_pixel(5, 0), [0, 255, 0, 255]);
    assert_eq!(fb_left.get_pixel(6, 0), [0, 0, 0, 255]);

    // Right (ratio 0.4 -> keeps right 6px: x=4..10)
    let fb_right = render_clip(ClipDirection::Right, 0.4, false);
    assert_eq!(fb_right.get_pixel(3, 0), [0, 0, 0, 255]);
    assert_eq!(fb_right.get_pixel(4, 0), [255, 0, 0, 255]);
    assert_eq!(fb_right.get_pixel(9, 0), [0, 255, 0, 255]);

    // Up (ratio 0.4 -> keeps top 6px: y=0..6)
    let fb_up = render_clip(ClipDirection::Up, 0.4, false);
    assert_eq!(fb_up.get_pixel(0, 5), [0, 0, 255, 255]);
    assert_eq!(fb_up.get_pixel(0, 6), [0, 0, 0, 255]);

    // Down (ratio 0.4 -> keeps bottom 6px: y=4..10)
    let fb_down = render_clip(ClipDirection::Down, 0.4, false);
    assert_eq!(fb_down.get_pixel(0, 3), [0, 0, 0, 255]);
    assert_eq!(fb_down.get_pixel(0, 4), [255, 0, 0, 255]);
    assert_eq!(fb_down.get_pixel(0, 9), [0, 0, 255, 255]);

    // Center (ratio 0.4 -> trims 2px off all 4 sides, keeps [2..8, 2..8])
    let fb_center = render_clip(ClipDirection::Center, 0.4, false);
    assert_eq!(fb_center.get_pixel(1, 5), [0, 0, 0, 255]);
    assert_eq!(fb_center.get_pixel(2, 2), [255, 0, 0, 255]);
    assert_eq!(fb_center.get_pixel(7, 7), [255, 255, 255, 255]);
    assert_eq!(fb_center.get_pixel(8, 5), [0, 0, 0, 255]);

    // clip_pixelperfect (`floor(0.25 * 10) / 10 = 0.2`):
    // - pp = true  -> removes 2px (keeps 8px: x=0..8)
    // - pp = false -> removes 2.5px -> size 7.5 -> ceilf = 8px, wait: on Right:
    //   pos.x = 2.5 -> truncf = 2.0, size = 7.5 -> ceilf = 8.0 vs on 10px scaled 20px dest:
    let gui_big = GuiData::new(40, 20, 1.0);
    let mut dl_pp_on = DisplayList::new();
    dl_pp_on.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [20.0, 10.0],
        texture_id: Some(tex_id),
        clip_direction: ClipDirection::Left,
        clip_ratio: 0.25,
        clip_pixelperfect: true, // floor(2.5)/10 = 0.2 -> width = 20 * 0.8 = 16px!
        ..Default::default()
    });
    let mut dl_pp_off = DisplayList::new();
    dl_pp_off.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [20.0, 10.0],
        texture_id: Some(tex_id),
        clip_direction: ClipDirection::Left,
        clip_ratio: 0.25,
        clip_pixelperfect: false, // exact 0.25 -> width = 20 * 0.75 = 15px!
        ..Default::default()
    });
    let fb_pp_on = rasterize(&dl_pp_on, &store, &gui_big);
    let fb_pp_off = rasterize(&dl_pp_off, &store, &gui_big);
    assert_eq!(fb_pp_on.get_pixel(15, 0), [0, 255, 0, 255]); // x=15 covered (width=16)
    assert_eq!(fb_pp_on.get_pixel(16, 0), [0, 0, 0, 255]);
    assert_eq!(fb_pp_off.get_pixel(14, 0), [0, 255, 0, 255]); // x=14 covered (width=15)
    assert_eq!(fb_pp_off.get_pixel(15, 0), [0, 0, 0, 255]); // x=15 clipped!
}

#[test]
fn test_fill_keep_ratio_tiled_and_rotate_90_ccw() {
    let mut store = TextureStore::new();
    // 4x12 vertical stripe texture: top 4px RED, middle 4px GREEN, bottom 4px BLUE
    let mut v_pixels = Vec::with_capacity(4 * 12 * 4);
    for y in 0..12 {
        let c = if y < 4 {
            [255, 0, 0, 255]
        } else if y < 8 {
            [0, 255, 0, 255]
        } else {
            [0, 0, 255, 255]
        };
        for _ in 0..4 {
            v_pixels.extend_from_slice(&c);
        }
    }
    let tall_tex = store.insert(TextureImage::new(4, 12, v_pixels, "synthetic/tall.png").unwrap());
    let gui = GuiData::new(40, 40, 1.0);

    // 4a. `fill` (`0x6f4acc0`): 4x12 texture in 12x12 square crops top & bottom 4px -> ALL GREEN!
    let mut dl_fill = DisplayList::new();
    dl_fill.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [12.0, 12.0],
        texture_id: Some(tall_tex),
        fill: true,
        keep_ratio: true, // fill MUST take precedence over keep_ratio!
        ..Default::default()
    });
    let fb_fill = rasterize(&dl_fill, &store, &gui);
    assert_eq!(fb_fill.get_pixel(0, 0), [0, 255, 0, 255]);
    assert_eq!(fb_fill.get_pixel(11, 11), [0, 255, 0, 255]);

    // 4b. `keep_ratio` (`0x6f4ae00`): 4x12 texture in 12x12 square letterboxes to x=[4..8], y=[0..12]
    let mut dl_kr = DisplayList::new();
    dl_kr.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [12.0, 12.0],
        texture_id: Some(tall_tex),
        keep_ratio: true,
        ..Default::default()
    });
    let fb_kr = rasterize(&dl_kr, &store, &gui);
    assert_eq!(fb_kr.get_pixel(3, 6), [0, 0, 0, 255]); // Left letterbox pillar
    assert_eq!(fb_kr.get_pixel(8, 6), [0, 0, 0, 255]); // Right letterbox pillar
    assert_eq!(fb_kr.get_pixel(5, 1), [255, 0, 0, 255]); // Top red
    assert_eq!(fb_kr.get_pixel(5, 6), [0, 255, 0, 255]); // Middle green
    assert_eq!(fb_kr.get_pixel(5, 10), [0, 0, 255, 255]); // Bottom blue

    // 4c. `tiled` (`Both`, `X`, `Y`) with 2x2 checkerboard texture (TL=Red, TR=Green, BL=Blue, BR=White)
    let tile_tex = store.insert(make_quadrant_texture(2, 2));
    // Tiled Both with tiled_scale [2.0, 2.0] => each tile is 4x4, repeated over 8x8 -> 2x2 tiles
    let mut dl_tiled = DisplayList::new();
    dl_tiled.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [8.0, 8.0],
        texture_id: Some(tile_tex),
        tiled: TiledMode::Both,
        tiled_scale: [2.0, 2.0],
        ..Default::default()
    });
    let fb_t = rasterize(&dl_tiled, &store, &gui);
    assert_eq!(fb_t.get_pixel(0, 0), [255, 0, 0, 255]); // Tile (0,0) TL
    assert_eq!(fb_t.get_pixel(4, 0), [255, 0, 0, 255]); // Tile (1,0) TL
    assert_eq!(fb_t.get_pixel(0, 4), [255, 0, 0, 255]); // Tile (0,1) TL
    assert_eq!(fb_t.get_pixel(7, 7), [255, 255, 255, 255]); // Tile (1,1) BR

    // Tiled X only: tiles horizontally by 2px, stretches vertically across 8px
    let mut dl_tx = DisplayList::new();
    dl_tx.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [6.0, 8.0],
        texture_id: Some(tile_tex),
        tiled: TiledMode::X,
        ..Default::default()
    });
    let fb_tx = rasterize(&dl_tx, &store, &gui);
    assert_eq!(fb_tx.get_pixel(0, 3), [255, 0, 0, 255]); // stretched top half
    assert_eq!(fb_tx.get_pixel(0, 4), [0, 0, 255, 255]); // stretched bottom half
    assert_eq!(fb_tx.get_pixel(2, 0), [255, 0, 0, 255]); // 2nd horizontal tile TL
    assert_eq!(fb_tx.get_pixel(5, 7), [255, 255, 255, 255]); // 3rd horizontal tile BR

    // Tiled Y only: stretches horizontally across 8px, tiles vertically by 2px
    let mut dl_ty = DisplayList::new();
    dl_ty.push_sprite(SpriteDrawCmd {
        pos: [0.0, 0.0],
        size: [8.0, 6.0],
        texture_id: Some(tile_tex),
        tiled: TiledMode::Y,
        ..Default::default()
    });
    let fb_ty = rasterize(&dl_ty, &store, &gui);
    assert_eq!(fb_ty.get_pixel(3, 0), [255, 0, 0, 255]); // stretched left half
    assert_eq!(fb_ty.get_pixel(4, 0), [0, 255, 0, 255]); // stretched right half
    assert_eq!(fb_ty.get_pixel(0, 2), [255, 0, 0, 255]); // 2nd vertical tile TL
    assert_eq!(fb_ty.get_pixel(7, 5), [255, 255, 255, 255]); // 3rd vertical tile BR

    // 4d. `rotate_angle = 90°` CCW (`0x6f48224`) around pivot (0.5, 0.5):
    // Original 10x10 quadrant at (10, 10): TL=Red, TR=Green, BL=Blue, BR=White.
    // After 90° CCW in Y-down screen space:
    //   TR (Green) -> Top-Left (10, 10)
    //   BR (White) -> Top-Right (19, 10)
    //   TL (Red)   -> Bottom-Left (10, 19)
    //   BL (Blue)  -> Bottom-Right (19, 19)
    let quad10 = store.insert(make_quadrant_texture(10, 10));
    let mut dl_rot = DisplayList::new();
    dl_rot.push_sprite(SpriteDrawCmd {
        pos: [10.0, 10.0],
        size: [10.0, 10.0],
        texture_id: Some(quad10),
        rotate_angle_deg: 90.0,
        rotate_pivot: [0.5, 0.5],
        ..Default::default()
    });
    let fb_rot = rasterize(&dl_rot, &store, &gui);
    assert_eq!(fb_rot.get_pixel(11, 11), [0, 255, 0, 255]); // Green moved from TR -> TL!
    assert_eq!(fb_rot.get_pixel(18, 11), [255, 255, 255, 255]); // White moved from BR -> TR!
    assert_eq!(fb_rot.get_pixel(11, 18), [255, 0, 0, 255]); // Red moved from TL -> BL!
    assert_eq!(fb_rot.get_pixel(18, 18), [0, 0, 255, 255]); // Blue moved from BL -> BR!
    assert_eq!(fb_rot.get_pixel(9, 15), [0, 0, 0, 255]); // Outside rotated box
}

// ============================================================================
// 5. GlyphQuadCmd with §o italic shear, alpha & RGBA emoji, and flushText helpers
// ============================================================================

#[test]
fn test_glyph_italic_shear_compositing_and_flush_text_helpers() {
    let gui = GuiData::new(32, 32, 1.0);
    let store = TextureStore::new();

    // Verify flushText helpers (`spec_04` §5.3 & §6.2)
    assert_eq!(text_shadow_color([1.0, 0.8, 0.4, 0.5]), [0.25, 0.2, 0.1, 0.5]);
    assert_eq!(text_shadow_offset(false), [0.65, 0.65]);
    let uni_off = text_shadow_offset(true);
    assert!(approx_eq(uni_off[0], 0.5, 1e-5));
    assert!(approx_eq(uni_off[1], 0.5, 1e-5));

    let g2 = GuiData::new(640, 360, 2.0);
    let orig = flush_text_draw_origin([10.0, 20.0], 1.0, true, &g2);
    assert_eq!(orig, [10.0, 21.0]); // +1.0f GUI-unit top inset!

    // Single-channel solid vertical bar (2x8) rendered with italic_shear_px = 2.0 at (10, 10, 4x8):
    // Top edge shifted right:  x in [12..16] at y=10
    // Bot edge shifted left:   x in [8..12]  at y=17
    let mut dl = DisplayList::new();
    // White background so we also verify alpha blending on semi-transparent glyph
    dl.push_sprite(SpriteDrawCmd::solid([1.0, 1.0, 1.0, 1.0], [0.0, 0.0], [32.0, 32.0]));
    dl.push_glyph(GlyphQuadCmd {
        control_id: 42,
        control_path: "/root/italic_label".into(),
        layer: 5,
        pos: [10.0, 10.0],
        size: [4.0, 8.0],
        italic_shear_px: 2.0,
        color: [1.0, 0.0, 0.0, 0.5], // 50% red over white -> [255, 128, 128, 255]
        glyph_w: 2,
        glyph_h: 8,
        is_rgba: false,
        pixels: vec![255u8; 16],
        bilinear: false,
        local_uv: [0.0, 0.0, 1.0, 1.0],
        scissor: None,
    });
    // Multi-color RGBA emoji quad at (22, 10, 4x4)
    dl.push_glyph(GlyphQuadCmd {
        control_id: 43,
        control_path: "/root/emoji".into(),
        layer: 6,
        pos: [22.0, 10.0],
        size: [4.0, 4.0],
        italic_shear_px: 0.0,
        color: [1.0, 1.0, 1.0, 1.0],
        glyph_w: 1,
        glyph_h: 1,
        is_rgba: true,
        pixels: vec![255, 200, 0, 255],
        bilinear: false,
        local_uv: [0.0, 0.0, 1.0, 1.0],
        scissor: None,
    });

    let fb = rasterize(&dl, &store, &gui);
    // At top row y=10: sheared right -> x=9 is white, x=14 is 50% red!
    assert_eq!(fb.get_pixel(9, 10), [255, 255, 255, 255]);
    assert_eq!(fb.get_pixel(14, 10), [255, 128, 128, 255]);
    // At bottom row y=17: sheared left -> x=9 is 50% red, x=14 is white!
    assert_eq!(fb.get_pixel(9, 17), [255, 128, 128, 255]);
    assert_eq!(fb.get_pixel(14, 17), [255, 255, 255, 255]);
    // RGBA emoji pixel
    assert_eq!(fb.get_pixel(23, 11), [255, 200, 0, 255]);
}

// ============================================================================
// 6. explain_pixel(x, y) exact layered control stack in paint order
// ============================================================================

#[test]
fn test_explain_pixel_layered_stack_and_scissor() {
    let mut store = TextureStore::new();
    let tex_id = store.insert(TextureImage::solid(4, 4, [200, 100, 50, 255], "textures/ui/btn"));
    let gui = GuiData::new(100, 100, 2.0); // logical 50x50

    let mut dl = DisplayList::new();
    // Batch 0 Queue 1: Background panel (0..50, 0..50)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 1,
        control_path: "/root/bg".into(),
        layer: 0,
        pos: [0.0, 0.0],
        size: [50.0, 50.0],
        color: [0.1, 0.1, 0.1, 1.0],
        ..Default::default()
    });
    // Batch 0 Queue 1: Button sprite (10..30, 10..30)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 2,
        control_path: "/root/panel/btn".into(),
        layer: 2,
        pos: [10.0, 10.0],
        size: [20.0, 20.0],
        texture_id: Some(tex_id),
        material: SpriteMaterial::StandardBilinear,
        ..Default::default()
    });
    // Batch 0 Queue 2: Placeholder ItemRenderer (15..25, 15..25)
    dl.push_placeholder(PlaceholderDrawCmd {
        control_id: 3,
        control_path: "/root/panel/btn/item".into(),
        layer: 3,
        renderer: "ItemRenderer".into(),
        pos: [15.0, 15.0],
        size: [10.0, 10.0],
        scissor: None,
        debug_tint: None,
    });
    // Batch 0 Queue 3: Label glyph (15..25, 15..25)
    dl.push_glyph(GlyphQuadCmd {
        control_id: 4,
        control_path: "/root/panel/btn/label".into(),
        layer: 4,
        pos: [15.0, 15.0],
        size: [10.0, 10.0],
        color: [1.0, 1.0, 1.0, 1.0],
        glyph_w: 1,
        glyph_h: 1,
        is_rgba: false,
        pixels: vec![255],
        ..Default::default()
    });
    // Batch 1: Scissored overlay sprite that only covers logical x=[0..10]
    dl.push_sprite(SpriteDrawCmd {
        control_id: 5,
        control_path: "/root/clipped_overlay".into(),
        layer: 10,
        pos: [0.0, 0.0],
        size: [50.0, 50.0],
        color: [1.0, 0.0, 0.0, 0.5],
        scissor: Some([0.0, 0.0, 10.0, 50.0]),
        ..Default::default()
    });

    // Query physical pixel (40, 40) == logical (20, 20): covered by bg -> btn -> item -> label,
    // NOT covered by clipped_overlay (whose scissor ends at logical x=10 == phys x=20)!
    let hits = explain_pixel(&dl, &store, &gui, 40, 40);
    assert_eq!(hits.len(), 4);
    assert_eq!(hits[0].control_path, "/root/bg");
    assert_eq!(hits[0].kind, PixelHitKind::Sprite);
    assert_eq!(hits[1].control_path, "/root/panel/btn");
    assert_eq!(hits[1].texture_path.as_deref(), Some("textures/ui/btn"));
    assert!(hits[1].bilinear);
    assert_eq!(hits[2].control_path, "/root/panel/btn/item");
    assert_eq!(hits[2].kind, PixelHitKind::Placeholder);
    assert_eq!(hits[2].renderer.as_deref(), Some("ItemRenderer"));
    assert_eq!(hits[3].control_path, "/root/panel/btn/label");
    assert_eq!(hits[3].kind, PixelHitKind::Glyph);

    // Query physical pixel (10, 10) == logical (5, 5): covered by bg + clipped_overlay!
    let hits_left = explain_pixel(&dl, &store, &gui, 10, 10);
    assert_eq!(hits_left.len(), 2);
    assert_eq!(hits_left[0].control_path, "/root/bg");
    assert_eq!(hits_left[1].control_path, "/root/clipped_overlay");

    // Verify collect_excluded_masks gathers placeholder physical rect [30, 30, 20, 20]
    let masks = dl.collect_excluded_masks(&gui);
    assert_eq!(masks.len(), 1);
    assert_eq!(masks[0].control_path, "/root/panel/btn/item");
    assert_eq!(masks[0].rect_phys, [30, 30, 20, 20]);
}

// ============================================================================
// 7. Anti-blindspot diff engine & 1:1 / 4x zoom montage PNG
// ============================================================================

#[test]
fn test_anti_blindspot_diff_and_montage_on_1280x720() {
    let w = 1280u32;
    let h = 720u32;
    let reference = Framebuffer::with_clear_color(w, h, [32, 48, 64, 255]);
    let mut actual = reference.clone();

    // Inject TWO defects in a 1280x720 (921,600 px) frame:
    // 1. A tiny 1-pixel defect inside "/root/hud/tiny_dot" at (420, 310) with delta = 223
    actual.set_pixel(420, 310, [255, 48, 64, 255]);
    // 2. A small 3x3 defect inside "/root/menu/play_btn" at (900..903, 500..503) with delta = 200
    for y in 500..503 {
        for x in 900..903 {
            actual.set_pixel(x, y, [32, 248, 64, 255]);
        }
    }
    // 3. A huge 40x40 mismatch inside an EXCLUDED 3D ItemRenderer region at (100..140, 100..140)
    for y in 100..140 {
        for x in 100..140 {
            actual.set_pixel(x, y, [255, 255, 255, 255]);
        }
    }

    let excluded_masks = vec![ExcludedRect {
        control_path: "/root/inv/slot_0/item_renderer".into(),
        renderer: "ItemRenderer".into(),
        rect_phys: [100, 100, 40, 40],
    }];

    let control_bboxes = vec![
        ControlBbox {
            control_id: 1,
            control_path: "/root/bg".into(),
            rect_phys: [0, 0, 1280, 720],
        },
        ControlBbox {
            control_id: 2,
            control_path: "/root/hud/tiny_dot".into(),
            rect_phys: [416, 306, 10, 10],
        },
        ControlBbox {
            control_id: 3,
            control_path: "/root/menu/play_btn".into(),
            rect_phys: [880, 480, 80, 40],
        },
        ControlBbox {
            control_id: 4,
            control_path: "/root/clean_panel".into(),
            rect_phys: [10, 10, 60, 60],
        },
        ControlBbox {
            control_id: 5,
            control_path: "/root/inv/slot_0/item_renderer".into(),
            rect_phys: [100, 100, 40, 40],
        },
    ];

    let cfg = DiffConfig {
        channel_threshold: 2,
        overview_max_panel_width: Some(320), // fast compact montage for test speed
        ..Default::default()
    };

    let report = compute_diff(&actual, &reference, &excluded_masks, &control_bboxes, &cfg).unwrap();

    // Global MAE is tiny (< 0.01 even in 0..255 channel units!) — illustrating why whole-frame
    // averages alone are blind to localized UI bugs!
    assert_eq!(report.global.excluded_pixels, 1600);
    assert_eq!(report.global.mismatch_pixels, 10); // 1px + 9px; excluded 1600px ignored!
    assert!(
        report.global.mean_abs_error < 0.01,
        "expected tiny global MAE < 0.01, got {}",
        report.global.mean_abs_error
    );
    assert_eq!(report.global.max_channel_delta, 223);

    // Anti-blindspot check #1: Per-control worst-case IMMEDIATELY flags "/root/hud/tiny_dot" FIRST
    // (highest max_delta = 223 and highest local MAE among max_delta=223 controls)!
    assert_eq!(report.control_stats[0].control_path, "/root/hud/tiny_dot");
    assert_eq!(report.control_stats[0].max_delta, 223);
    assert_eq!(report.control_stats[0].mismatch_pixels, 1);

    // Clean panel and excluded ItemRenderer both report 0 mismatches!
    let clean_stat = report
        .control_stats
        .iter()
        .find(|s| s.control_path == "/root/clean_panel")
        .unwrap();
    assert_eq!(clean_stat.max_delta, 0);
    assert_eq!(clean_stat.mismatch_pixels, 0);

    let item_stat = report
        .control_stats
        .iter()
        .find(|s| s.control_path == "/root/inv/slot_0/item_renderer")
        .unwrap();
    assert_eq!(item_stat.evaluated_pixels, 0);
    assert_eq!(item_stat.mismatch_pixels, 0);

    // Anti-blindspot check #2: 4-connected BFS extracts EXACTLY 2 clusters!
    assert_eq!(report.clusters.len(), 2);
    // Cluster 0: peak delta 223 at (420, 310, 1x1)
    assert_eq!(report.clusters[0].bbox, [420, 310, 1, 1]);
    assert_eq!(report.clusters[0].pixel_count, 1);
    assert_eq!(report.clusters[0].max_delta, 223);
    assert!(report.clusters[0]
        .overlapping_controls
        .contains(&"/root/hud/tiny_dot".to_string()));
    // Cluster 1: peak delta 200 at (900, 500, 3x3), 9 pixels
    assert_eq!(report.clusters[1].bbox, [900, 500, 3, 3]);
    assert_eq!(report.clusters[1].pixel_count, 9);
    assert_eq!(report.clusters[1].max_delta, 200);
    assert!(report.clusters[1]
        .overlapping_controls
        .contains(&"/root/menu/play_btn".to_string()));

    // Anti-blindspot check #3: Pure-Rust montage PNG renders overview + 4x zoom rows cleanly!
    let montage = render_diff_montage(&actual, &reference, &report, &cfg).unwrap();
    assert!(montage.width >= 3 * 320);
    assert!(montage.height > 180 + 2 * 4 * 17); // overview + 2 zoomed crop rows
    let png = montage.encode_png().unwrap();
    assert!(png.len() > 256);
    assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]); // valid PNG header

    // Also verify `rasterize_into` preserves custom background color
    let mut custom_fb = Framebuffer::with_clear_color(8, 8, [10, 20, 30, 255]);
    let empty_dl = DisplayList::new();
    rasterize_into(&empty_dl, &TextureStore::new(), &GuiData::new(8, 8, 1.0), &mut custom_fb);
    assert_eq!(custom_fb.get_pixel(4, 4), [10, 20, 30, 255]);
}

// ============================================================================
// 8. Additional edge cases: asymmetric drawImage snap, batch queue order,
//    tiled Bedrock 9-slice, tiled+clip, rotated/italic explain_pixel, file I/O
// ============================================================================

#[test]
fn test_asymmetric_draw_image_snap_and_batch_queue_order() {
    // At gui_scale = 2.0:
    // pos = 1.75 -> trunc(3.5)/2 = 1.5 -> phys x0 = 3
    // size = 4.25 -> ceil(8.5)/2 = 4.5 -> phys w = 9 -> covers phys x in [3..12)
    let gui = GuiData::new(32, 32, 2.0);
    let store = TextureStore::new();
    let mut dl = DisplayList::new();
    dl.push_sprite(SpriteDrawCmd::solid(
        [1.0, 0.0, 0.0, 1.0],
        [1.75, 1.75],
        [4.25, 4.25],
    ));
    let fb = rasterize(&dl, &store, &gui);
    assert_eq!(fb.get_pixel(2, 3), [0, 0, 0, 255]);
    assert_eq!(fb.get_pixel(3, 3), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(11, 11), [255, 0, 0, 255]);
    assert_eq!(fb.get_pixel(12, 11), [0, 0, 0, 255]);

    // Single RenderBatch queue order: Queue 1 (Red sprite) -> Queue 2 (Green placeholder) -> Queue 3 (Blue glyph)
    let mut batch = RenderBatch::new(None);
    batch.tint_color = [1.0, 1.0, 1.0, 1.0];
    batch.alpha = 1.0;
    batch
        .sprites
        .push(SpriteDrawCmd::solid([1.0, 0.0, 0.0, 1.0], [0.0, 0.0], [10.0, 10.0]));
    batch.placeholders.push(PlaceholderDrawCmd {
        control_id: 10,
        control_path: "/ph".into(),
        renderer: "PaperDoll".into(),
        pos: [2.0, 2.0],
        size: [6.0, 6.0],
        debug_tint: Some([0.0, 1.0, 0.0, 1.0]),
        ..Default::default()
    });
    batch.glyphs.push(GlyphQuadCmd {
        control_id: 11,
        control_path: "/txt".into(),
        pos: [4.0, 4.0],
        size: [2.0, 2.0],
        color: [0.0, 0.0, 1.0, 1.0],
        glyph_w: 1,
        glyph_h: 1,
        is_rgba: false,
        pixels: vec![255],
        ..Default::default()
    });
    let mut dl_q = DisplayList::new();
    dl_q.push_batch(batch);
    let fb_q = rasterize(&dl_q, &store, &GuiData::new(20, 20, 1.0));
    assert_eq!(fb_q.get_pixel(1, 1), [255, 0, 0, 255]); // Sprite only
    assert_eq!(fb_q.get_pixel(3, 3), [0, 255, 0, 255]); // Placeholder over sprite
    assert_eq!(fb_q.get_pixel(5, 5), [0, 0, 255, 255]); // Glyph over placeholder
}

#[test]
fn test_tiled_bedrock_nineslice_and_rotated_italic_explain_pixel() {
    let mut store = TextureStore::new();
    // 6x6 texture with 1px border (red) and 4x4 center (2x2 pattern)
    let mut px = vec![0u8; 6 * 6 * 4];
    for y in 0..6 {
        for x in 0..6 {
            let rgba = if x == 0 || x == 5 || y == 0 || y == 5 {
                [255, 0, 0, 255]
            } else if x < 3 && y < 3 {
                [0, 255, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            let idx = (y * 6 + x) * 4;
            px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    let tid = store.insert(TextureImage::new(6, 6, px, "synthetic/tiled_ns.png").unwrap());
    let gui = GuiData::new(32, 32, 1.0);

    // Tiled Bedrock 9-slice: size 10x10 -> 1px border + 8x8 center = 2x2 tiles of 4x4 center!
    let mut dl = DisplayList::new();
    dl.push_sprite(SpriteDrawCmd {
        control_id: 1,
        control_path: "/tiled_ns".into(),
        pos: [0.0, 0.0],
        size: [10.0, 10.0],
        texture_id: Some(tid),
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [1.0, 1.0, 1.0, 1.0],
            base_size: None,
            tiled: true,
        },
        ..Default::default()
    });
    let fb = rasterize(&dl, &store, &gui);
    assert_eq!(fb.get_pixel(0, 0), [255, 0, 0, 255]); // border
    assert_eq!(fb.get_pixel(1, 1), [0, 255, 0, 255]); // tile (0,0) green TL
    assert_eq!(fb.get_pixel(5, 1), [0, 255, 0, 255]); // tile (1,0) green TL!
    assert_eq!(fb.get_pixel(1, 5), [0, 255, 0, 255]); // tile (0,1) green TL!
    assert_eq!(fb.get_pixel(8, 8), [0, 0, 255, 255]); // tile (1,1) blue BR!

    // explain_pixel on rotated sprite (20x4 rotated 90 deg CCW -> becomes 4x20 vertical bar)
    let mut dl_e = DisplayList::new();
    dl_e.push_sprite(SpriteDrawCmd {
        control_id: 77,
        control_path: "/rot_bar".into(),
        pos: [6.0, 14.0],
        size: [20.0, 4.0], // center = (16, 16); after 90 CCW -> x in [14..18], y in [6..26]
        color: [1.0, 1.0, 0.0, 1.0],
        rotate_angle_deg: 90.0,
        rotate_pivot: [0.5, 0.5],
        ..Default::default()
    });
    dl_e.push_glyph(GlyphQuadCmd {
        control_id: 88,
        control_path: "/italic_g".into(),
        pos: [10.0, 10.0],
        size: [4.0, 8.0],
        italic_shear_px: 2.0,
        color: [0.0, 1.0, 1.0, 1.0],
        glyph_w: 1,
        glyph_h: 1,
        is_rgba: false,
        pixels: vec![255],
        ..Default::default()
    });
    // Pixel (16, 8) is inside rotated vertical bar, NOT inside original unrotated horizontal bar!
    let hits_rot = explain_pixel(&dl_e, &store, &gui, 16, 8);
    assert_eq!(hits_rot.len(), 1);
    assert_eq!(hits_rot[0].control_path, "/rot_bar");
    // Pixel (8, 16) was inside original unrotated bar, now OUTSIDE rotated bar!
    assert!(explain_pixel(&dl_e, &store, &gui, 8, 16).is_empty());
    // Pixel (14, 10) hits sheared top of italic glyph!
    let hits_it = explain_pixel(&dl_e, &store, &gui, 14, 10);
    assert!(hits_it.iter().any(|h| h.control_path == "/italic_g"));
    // Pixel (9, 10) misses sheared top of italic glyph!
    assert!(!explain_pixel(&dl_e, &store, &gui, 9, 10)
        .iter()
        .any(|h| h.control_path == "/italic_g"));
}

#[test]
fn test_diff_exact_1to1_montage_zero_error_and_alpha_flag() {
    let reference = Framebuffer::with_clear_color(32, 24, [40, 80, 120, 255]);
    let mut actual = reference.clone();
    // Zero-defect report & 1:1 montage
    let cfg_default = DiffConfig::default();
    let rep_clean = compute_diff(&actual, &reference, &[], &[], &cfg_default).unwrap();
    assert_eq!(rep_clean.global.mismatch_pixels, 0);
    assert!(rep_clean.clusters.is_empty());
    let montage_clean = render_diff_montage(&actual, &reference, &rep_clean, &cfg_default).unwrap();
    assert!(montage_clean.width >= 3 * 32);
    assert!(montage_clean.height >= 24);

    // Alpha-only defect at (10, 10)
    actual.set_pixel(10, 10, [40, 80, 120, 100]);
    let rep_rgba = compute_diff(&actual, &reference, &[], &[], &cfg_default).unwrap();
    assert_eq!(rep_rgba.global.mismatch_pixels, 1);
    assert_eq!(rep_rgba.global.max_channel_delta, 155);

    let cfg_rgb = DiffConfig {
        include_alpha: false,
        ..Default::default()
    };
    let rep_rgb = compute_diff(&actual, &reference, &[], &[], &cfg_rgb).unwrap();
    assert_eq!(rep_rgb.global.mismatch_pixels, 0);

    // Scissor normalization clamping (`0x8b00f28`)
    let g = GuiData::new(200, 100, 2.0); // gui_size = 100 x 50
    let (orig, sz) = g.normalize_scissor([-10.0, 25.0, 60.0, 100.0]);
    assert!(approx_eq(orig[0], 0.0, 1e-6));
    assert!(approx_eq(orig[1], 0.5, 1e-6));
    assert!(approx_eq(sz[0], 0.5, 1e-6));
    assert!(approx_eq(sz[1], 0.5, 1e-6));

    // Disk PNG save/load + TextureStore::get_or_load roundtrip
    let tmp_path = std::env::temp_dir().join("mcui_render_unit_test_tmp.png");
    actual.save_png(&tmp_path).unwrap();
    let loaded_fb = Framebuffer::load_png(&tmp_path).unwrap();
    assert_eq!(loaded_fb, actual);

    let mut store = TextureStore::new();
    let id1 = store.get_or_load(&tmp_path).unwrap();
    let id2 = store.get_or_load(&tmp_path).unwrap();
    assert_eq!(id1, id2);
    assert_eq!(store.get(id1).unwrap().width, 32);
    let _ = std::fs::remove_file(&tmp_path);
}

#[test]
fn test_diff_8_connected_components_synthetic_rectangles() {
    let w = 128u32;
    let h = 96u32;
    let reference = Framebuffer::with_clear_color(w, h, [20, 30, 40, 255]);
    let mut actual = reference.clone();

    // Block A: 4x4 mismatch at (10..14, 20..24), delta = 100
    for y in 20..24 {
        for x in 10..14 {
            actual.set_pixel(x, y, [120, 30, 40, 255]);
        }
    }
    // Block B: 4x4 mismatch at (70..74, 50..54), delta = 200
    for y in 50..54 {
        for x in 70..74 {
            actual.set_pixel(x, y, [20, 230, 40, 255]);
        }
    }
    // Tiny 2x1 noise (< min_component_area=4): must be filtered out of `components`!
    actual.set_pixel(100, 10, [255, 30, 40, 255]);
    actual.set_pixel(101, 10, [255, 30, 40, 255]);

    // Diagonal 5-pixel chain at (40,40)..(44,44): proves true 8-connectivity (area=5, 5x5 bbox)!
    for k in 0..5u32 {
        actual.set_pixel(40 + k, 40 + k, [20, 30, 140, 255]);
    }

    // Excluded 6x6 block at (80..86, 10..16): must be ignored!
    for y in 10..16 {
        for x in 80..86 {
            actual.set_pixel(x, y, [255, 255, 255, 255]);
        }
    }
    let excluded = vec![ExcludedRect {
        control_path: "/root/excluded_3d".into(),
        renderer: "ItemRenderer".into(),
        rect_phys: [80, 10, 6, 6],
    }];

    // Topmost control matching: /root/bg is below /root/panel/btn_b
    let bboxes = vec![
        ControlBbox {
            control_id: 1,
            control_path: "/root/bg".into(),
            rect_phys: [0, 0, w, h],
        },
        ControlBbox {
            control_id: 2,
            control_path: "/root/panel/btn_a".into(),
            rect_phys: [8, 18, 10, 10],
        },
        ControlBbox {
            control_id: 3,
            control_path: "/root/panel/btn_b".into(),
            rect_phys: [68, 48, 12, 12],
        },
    ];

    let cfg = DiffConfig {
        channel_threshold: 0,
        ..Default::default()
    };
    let report = compute_diff(&actual, &reference, &excluded, &bboxes, &cfg).unwrap();

    // Expect 3 components sorted by area desc, then max_delta desc:
    // 1. Block B (area=16, max_delta=200) at (70, 50, 4, 4) -> /root/panel/btn_b
    // 2. Block A (area=16, max_delta=100) at (10, 20, 4, 4) -> /root/panel/btn_a
    // 3. Diagonal chain (area=5, max_delta=100) at (40, 40, 5, 5) -> /root/bg
    assert_eq!(report.components.len(), 3);

    let c0 = &report.components[0];
    assert_eq!((c0.x, c0.y, c0.w, c0.h, c0.area), (70, 50, 4, 4, 16));
    assert_eq!(c0.max_delta, 200);
    assert!((c0.mean_delta - 200.0).abs() < 1e-4);
    assert_eq!(c0.control_path.as_deref(), Some("/root/panel/btn_b"));

    let c1 = &report.components[1];
    assert_eq!((c1.x, c1.y, c1.w, c1.h, c1.area), (10, 20, 4, 4, 16));
    assert_eq!(c1.max_delta, 100);
    assert!((c1.mean_delta - 100.0).abs() < 1e-4);
    assert_eq!(c1.control_path.as_deref(), Some("/root/panel/btn_a"));

    let c2 = &report.components[2];
    assert_eq!((c2.x, c2.y, c2.w, c2.h, c2.area), (40, 40, 5, 5, 5));
    assert_eq!(c2.max_delta, 100);
    assert_eq!(c2.control_path.as_deref(), Some("/root/bg"));
}

#[test]
fn test_dirty_rect_region_rasterize_bit_exact_with_full() {
    let mut store = TextureStore::new();
    let tex_id = store.insert(make_nineslice_texture(16, 16, 4, 4, 4, 4));
    let gui = GuiData::new(256, 160, 2.0);
    let bg = [18, 22, 26, 255];

    let build_dl = |moved_x: f32, tint: [f32; 4], show_overlay: bool| {
        let mut dl = DisplayList::new();
        // Background panel
        dl.push_sprite(SpriteDrawCmd::solid([0.1, 0.15, 0.2, 1.0], [0.0, 0.0], [128.0, 80.0]));
        // Nine-slice sprite
        dl.push_sprite(SpriteDrawCmd {
            control_id: 2,
            control_path: "/ns".into(),
            pos: [moved_x, 10.0],
            size: [30.0, 24.0],
            texture_id: Some(tex_id),
            color: tint,
            nineslice: NineSliceMode::Bedrock {
                slices_ltrb: [4.0, 4.0, 4.0, 4.0],
                base_size: None,
                tiled: false,
            },
            ..Default::default()
        });
        // Semi-transparent rotated overlay intersecting /ns
        if show_overlay {
            dl.push_sprite(SpriteDrawCmd {
                control_id: 3,
                control_path: "/rot".into(),
                pos: [24.0, 14.0],
                size: [20.0, 14.0],
                color: [1.0, 0.8, 0.1, 0.45],
                rotate_angle_deg: 25.0,
                rotate_pivot: [0.5, 0.5],
                ..Default::default()
            });
        }
        // Italic glyph on top
        dl.push_glyph(GlyphQuadCmd {
            control_id: 4,
            control_path: "/lbl".into(),
            pos: [20.0, 16.0],
            size: [6.0, 10.0],
            italic_shear_px: 1.5,
            color: [1.0, 1.0, 1.0, 0.9],
            glyph_w: 2,
            glyph_h: 2,
            is_rgba: false,
            pixels: vec![255, 180, 120, 255],
            bilinear: true,
            ..Default::default()
        });
        dl
    };

    let dl0 = build_dl(12.0, [1.0, 1.0, 1.0, 1.0], true);
    let mut fb_inc = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl0, &store, &gui, &mut fb_inc);

    // Unchanged display list -> dirty rect is None
    assert_eq!(compute_display_list_dirty_rect(&dl0, &dl0, &store, &gui), None);

    // Mutate position, tint, and remove overlay -> incremental region rasterization MUST match full 0 LSB!
    let dl1 = build_dl(22.0, [0.8, 0.9, 1.0, 0.85], false);
    let dirty = compute_display_list_dirty_rect(&dl0, &dl1, &store, &gui).expect("expected dirty rect");
    assert!(dirty[2] < gui.phys_w && dirty[3] < gui.phys_h);
    fb_inc.clear_region(dirty[0], dirty[1], dirty[2], dirty[3], bg);
    rasterize_into_region(&dl1, &store, &gui, &mut fb_inc, dirty);

    let mut fb_full = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl1, &store, &gui, &mut fb_full);

    assert_eq!(fb_inc.pixels, fb_full.pixels);
}

#[test]
fn test_uniform_texture_fast_path_and_overlay_layer_split() {
    let mut store = TextureStore::new();
    let white_id = store.insert(TextureImage::solid(4, 4, [255, 255, 255, 255], "ui/white_bg"));
    let trans_id = store.insert(TextureImage::solid(4, 4, [0, 0, 0, 0], "ui/transparent"));
    assert_eq!(store.get(white_id).unwrap().uniform_rgba, Some([255, 255, 255, 255]));
    assert_eq!(store.get(trans_id).unwrap().uniform_rgba, Some([0, 0, 0, 0]));

    let non_uniform = make_quadrant_texture(4, 4);
    assert_eq!(non_uniform.uniform_rgba, None);
    let quad_id = store.insert(non_uniform);

    let gui = GuiData::new(200, 120, 2.0);
    let bg = [49, 50, 51, 255];

    let mut dl = DisplayList::new();
    // Base UI (layer < 500)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 1,
        control_path: "/base_bg".into(),
        layer: 4,
        pos: [0.0, 0.0],
        size: [100.0, 60.0],
        texture_id: Some(quad_id),
        ..Default::default()
    });
    dl.push_sprite(SpriteDrawCmd {
        control_id: 2,
        control_path: "/base_card".into(),
        layer: 16,
        pos: [10.0, 10.0],
        size: [40.0, 30.0],
        texture_id: Some(white_id),
        color: [0.25, 0.5, 0.75, 0.8],
        ..Default::default()
    });
    // Overlay UI (layer >= 500): scrim + transparent shield + drawer box
    dl.push_sprite(SpriteDrawCmd {
        control_id: 3,
        control_path: "/drawer_scrim".into(),
        layer: 802,
        pos: [0.0, 0.0],
        size: [100.0, 60.0],
        texture_id: Some(white_id),
        color: [0.0, 0.0, 0.0, 0.7],
        ..Default::default()
    });
    dl.push_sprite(SpriteDrawCmd {
        control_id: 4,
        control_path: "/touch_shield".into(),
        layer: 805,
        pos: [0.0, 0.0],
        size: [60.0, 60.0],
        texture_id: Some(trans_id),
        color: [1.0, 1.0, 1.0, 1.0],
        ..Default::default()
    });
    dl.push_sprite(SpriteDrawCmd {
        control_id: 5,
        control_path: "/drawer_box".into(),
        layer: 806,
        pos: [60.0, 0.0],
        size: [40.0, 60.0],
        texture_id: Some(white_id),
        color: [0.19, 0.2, 0.21, 1.0],
        ..Default::default()
    });

    assert!(display_list_has_overlay(&dl, OVERLAY_LAYER_THRESHOLD));
    let split = find_overlay_batch_split(&dl.batches, OVERLAY_LAYER_THRESHOLD)
        .expect("expected clean layer < 500 / >= 500 split");
    assert!(split > 0 && split < dl.batches.len());

    // Split rasterize MUST match full rasterize bit-for-bit!
    let mut fb_full = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl, &store, &gui, &mut fb_full);

    let mut fb_split = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_batches_into(&dl.batches[..split], &store, &gui, &mut fb_split);
    rasterize_batches_into(&dl.batches[split..], &store, &gui, &mut fb_split);

    assert_eq!(fb_full.pixels, fb_split.pixels);

    // Interleaved low layer after high layer MUST return None (safe fallback)
    let mut dl_interleaved = dl.clone();
    dl_interleaved.push_sprite(SpriteDrawCmd {
        control_id: 6,
        control_path: "/late_low".into(),
        layer: 10,
        pos: [0.0, 0.0],
        size: [10.0, 10.0],
        ..Default::default()
    });
    assert_eq!(
        find_overlay_batch_split(&dl_interleaved.batches, OVERLAY_LAYER_THRESHOLD),
        None
    );

    // Verify integer Q16 alpha blend matches float reference within <= 1 LSB across alphas
    for &alpha in &[0.0_f32, 0.12, 0.35, 0.5, 0.7, 0.88, 1.0] {
        let mut dl_a = DisplayList::new();
        dl_a.push_sprite(SpriteDrawCmd::solid([0.3, 0.6, 0.9, 1.0], [0.0, 0.0], [10.0, 10.0]));
        dl_a.push_sprite(SpriteDrawCmd::solid([0.2, 0.1, 0.8, alpha], [0.0, 0.0], [10.0, 10.0]));
        let fb_a = rasterize(&dl_a, &store, &GuiData::new(10, 10, 1.0));
        let got = fb_a.get_pixel(5, 5);
        let mut fb_ref = Framebuffer::new(10, 10);
        fb_ref.blend_pixel(5, 5, [0.3, 0.6, 0.9, 1.0]);
        fb_ref.blend_pixel(5, 5, [0.2, 0.1, 0.8, alpha]);
        let exp = fb_ref.get_pixel(5, 5);
        for c in 0..4 {
            assert!(
                (got[c] as i32 - exp[c] as i32).abs() <= 1,
                "alpha={} ch={} got={} exp={}",
                alpha,
                c,
                got[c],
                exp[c]
            );
        }
        if alpha == 0.0 || alpha == 0.5 || alpha == 1.0 {
            assert_eq!(got, exp, "alpha={} must be bit-exact", alpha);
        }
    }
}

#[test]
fn test_bedrock_nineslice_zero_center_uv_fills_interior() {
    // Matches vanilla `White.json` / `Black.json` / `control_white.json`:
    // 2x2 solid texture with `nineslice_size: 1`, `base_size: [2, 2]` (uv_cw == 0, uv_ch == 0).
    let mut store = TextureStore::new();
    let white_id = store.insert(TextureImage::solid(2, 2, [255, 255, 255, 255], "ui/White"));
    let gui = GuiData::new(160, 40, 2.0);
    let bg = [20, 20, 20, 255];

    let mut dl = DisplayList::new();
    dl.push_sprite(SpriteDrawCmd {
        control_id: 1,
        control_path: "/snackbar_bg".into(),
        layer: 0,
        pos: [5.0, 4.0],
        size: [69.0, 12.0],
        texture_id: Some(white_id),
        color: [0.12, 0.12, 0.12, 1.0],
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [1.0, 1.0, 1.0, 1.0],
            base_size: Some([2.0, 2.0]),
            tiled: false,
        },
        ..Default::default()
    });

    let mut fb = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl, &store, &gui, &mut fb);

    // Physical rect: x in [10..148), y in [8..32) => 138 * 24 = 3312 charcoal pixels [31,31,31,255]
    let mut filled = 0usize;
    for y in 8..32 {
        for x in 10..148 {
            assert_eq!(fb.get_pixel(x, y), [31, 31, 31, 255], "hole at ({}, {})", x, y);
            filled += 1;
        }
    }
    assert_eq!(filled, 138 * 24);
}

#[test]
fn test_mudl_display_list_software_parity_all_features() {
    let mut store = TextureStore::new();
    // 1. 16x16 colorful 9-slice + UV sub-rect texture (4px borders, gradient interior)
    let mut tex_px = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let rgba = if x < 4 || x >= 12 || y < 4 || y >= 12 {
                [220, 180, 60, 255]
            } else {
                [(40 + x * 12) as u8, (60 + y * 10) as u8, 200, 255]
            };
            let idx = ((y * 16 + x) * 4) as usize;
            tex_px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    let tex_ns = store.insert(TextureImage::new(16, 16, tex_px, "synthetic/ns_panel.png").unwrap());

    // 2. 8x8 tile pattern texture with semi-transparent pixels
    let mut tile_px = vec![0u8; 8 * 8 * 4];
    for y in 0..8u32 {
        for x in 0..8u32 {
            let rgba = if (x + y) % 2 == 0 {
                [90, 200, 120, 255]
            } else {
                [30, 80, 180, 180]
            };
            let idx = ((y * 8 + x) * 4) as usize;
            tile_px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    let tex_tile = store.insert(TextureImage::new(8, 8, tile_px, "synthetic/tile.png").unwrap());

    let gui = GuiData::new(320, 240, 2.0); // logical 160x120
    let bg = [18, 22, 28, 255];
    let mut dl = DisplayList::new();

    // Solid opaque + translucent rects
    dl.push_sprite(SpriteDrawCmd::solid([0.2, 0.3, 0.4, 1.0], [2.25, 2.75], [30.25, 18.5]));
    dl.push_sprite(SpriteDrawCmd::solid([1.0, 0.0, 0.5, 0.5], [10.0, 8.0], [25.0, 16.0]));

    // Bedrock 9-slice sprite (nearest)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 2,
        pos: [40.0, 4.0],
        size: [44.0, 24.0],
        texture_id: Some(tex_ns),
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [4.0, 4.0, 4.0, 4.0],
            base_size: None,
            tiled: false,
        },
        ..Default::default()
    });

    // NetEaseOld 9-slice sprite (unclipped)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 3,
        pos: [90.0, 4.0],
        size: [36.0, 24.0],
        texture_id: Some(tex_ns),
        nineslice: NineSliceMode::NetEaseOld {
            top: 4.0,
            bottom: 4.0,
            left: 4.0,
            right: 4.0,
        },
        ..Default::default()
    });

    // UV sub-rect + bilinear + grayscale
    dl.push_sprite(SpriteDrawCmd {
        control_id: 4,
        pos: [4.0, 34.0],
        size: [28.0, 20.0],
        texture_id: Some(tex_ns),
        uv: Some([2.0, 2.0]),
        uv_size: Some([12.0, 12.0]),
        color: [0.9, 0.8, 1.0, 0.85],
        material: SpriteMaterial::GrayscaleBilinear,
        ..Default::default()
    });

    // Clipped progress bars (Left & Right)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 5,
        pos: [38.0, 34.0],
        size: [40.0, 10.0],
        texture_id: Some(tex_tile),
        clip_direction: ClipDirection::Left,
        clip_ratio: 0.35,
        clip_pixelperfect: true,
        ..Default::default()
    });
    dl.push_sprite(SpriteDrawCmd {
        control_id: 6,
        pos: [38.0, 48.0],
        size: [40.0, 10.0],
        texture_id: Some(tex_tile),
        clip_direction: ClipDirection::Right,
        clip_ratio: 0.4,
        clip_pixelperfect: false,
        ..Default::default()
    });

    // Tiled sprite inside scissor rect
    dl.push_sprite(SpriteDrawCmd {
        control_id: 7,
        pos: [86.0, 34.0],
        size: [32.0, 24.0],
        texture_id: Some(tex_tile),
        tiled: TiledMode::Both,
        tiled_scale: [1.0, 1.0],
        scissor: Some([90.0, 38.0, 20.0, 16.0]),
        ..Default::default()
    });

    // Degenerate / invisible / completely clipped-out quads (must be culled!)
    dl.push_sprite(SpriteDrawCmd::solid([1.0, 1.0, 1.0, 0.0], [0.0, 0.0], [50.0, 50.0]));
    dl.push_sprite(SpriteDrawCmd {
        control_id: 8,
        pos: [140.0, 100.0],
        size: [10.0, 10.0],
        color: [1.0, 0.0, 0.0, 1.0],
        scissor: Some([0.0, 0.0, 20.0, 20.0]),
        ..Default::default()
    });

    // Alpha8 smooth/TTF glyph (shadow + foreground) with bilinear filtering
    let mut alpha_glyph = vec![0u8; 8 * 10];
    for y in 0..10usize {
        for x in 0..8usize {
            let edge = x == 0 || x == 7 || y == 0 || y == 9;
            let stroke = x == 1 || x == 6 || y == 4 || y == 1;
            alpha_glyph[y * 8 + x] = if stroke {
                255
            } else if edge {
                96
            } else {
                0
            };
        }
    }
    let fg_col = [1.0, 0.9, 0.2, 1.0];
    let sh_col = text_shadow_color(fg_col);
    let sh_off = text_shadow_offset(false);
    dl.push_glyph(GlyphQuadCmd {
        control_id: 20,
        pos: [10.0 + sh_off[0], 70.0 + sh_off[1]],
        size: [12.0, 16.0],
        color: sh_col,
        glyph_w: 8,
        glyph_h: 10,
        is_rgba: false,
        pixels: alpha_glyph.clone(),
        bilinear: true,
        local_uv: [0.0, 0.0, 1.0, 1.0],
        scissor: None,
        ..Default::default()
    });
    dl.push_glyph(GlyphQuadCmd {
        control_id: 20,
        pos: [10.0, 70.0],
        size: [12.0, 16.0],
        color: fg_col,
        glyph_w: 8,
        glyph_h: 10,
        is_rgba: false,
        pixels: alpha_glyph,
        bilinear: true,
        local_uv: [0.0, 0.0, 1.0, 1.0],
        scissor: None,
        ..Default::default()
    });

    // Rgba8 color emoji/bitmap glyph with Bedrock BitmapFont local_uv inset + nearest
    let mut emoji_px = vec![0u8; 8 * 8 * 4];
    for y in 0..8usize {
        for x in 0..8usize {
            let rgba = if x >= 1 && x <= 6 && y >= 1 && y <= 6 {
                [255, (x * 35) as u8, (y * 35) as u8, 255]
            } else {
                [0, 0, 0, 0]
            };
            let idx = (y * 8 + x) * 4;
            emoji_px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    dl.push_glyph(GlyphQuadCmd {
        control_id: 21,
        pos: [34.0, 70.0],
        size: [16.0, 16.0],
        color: [1.0, 1.0, 1.0, 1.0],
        glyph_w: 8,
        glyph_h: 8,
        is_rgba: true,
        pixels: emoji_px,
        bilinear: false,
        local_uv: [0.1 / 16.0, 0.1 / 16.0, 15.9 / 16.0, 15.9 / 16.0],
        scissor: Some([30.0, 68.0, 22.0, 20.0]),
        ..Default::default()
    });

    // Reference CPU rasterization
    let mut ref_fb = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl, &store, &gui, &mut ref_fb);

    // Export binary MUDL v2 + software rasterize via texture registry (with StaticAtlas!)
    let mut glyph_atlas = GlyphAtlas::new();
    let mut static_atlas = StaticAtlas::new();
    let mut mudl_buf = Vec::new();
    let qcount = export_display_list_to_mudl(
        &dl,
        &store,
        &gui,
        &mut glyph_atlas,
        &mut static_atlas,
        false,
        &mut mudl_buf,
    );
    assert!(qcount > 10);
    assert_eq!(mudl_buf.len(), MUDL_HEADER_BYTES + (qcount as usize) * MUDL_QUAD_BYTES);
    let (hdr, quads) = decode_mudl_buffer(&mudl_buf).expect("decode MUDL");
    assert_eq!(hdr.version, MUDL_VERSION);
    assert_eq!((hdr.fb_w, hdr.fb_h, hdr.quad_count), (320, 240, qcount));
    assert_eq!(hdr.glyph_atlas_gen, glyph_atlas.generation());
    assert_eq!(hdr.static_atlas_gen, static_atlas.generation());
    assert_eq!(glyph_atlas.glyph_count(), 2); // shadow + fg share the exact same Alpha8 glyph!
    assert_eq!(static_atlas.entry_count(), 2); // tex_ns (16x16) + tex_tile (8x8 clamp clipped)
    assert_eq!(quads.len(), qcount as usize);

    let mudl_fb = rasterize_mudl_reference(
        &mudl_buf,
        |tid| {
            if tid == TEX_ID_GLYPH_ATLAS {
                Some((glyph_atlas.width(), glyph_atlas.height(), glyph_atlas.pixels()))
            } else if tid == TEX_ID_STATIC_ATLAS {
                Some((static_atlas.width(), static_atlas.height(), static_atlas.pixels()))
            } else if tid >= TEX_ID_STATIC_BASE {
                let t = store.get(TextureId((tid - TEX_ID_STATIC_BASE) as u32))?;
                Some((t.width, t.height, t.pixels.as_slice()))
            } else {
                None
            }
        },
        bg,
    )
    .expect("software rasterize MUDL");

    // Verify near-zero / zero pixel difference (<= 1 LSB from RGBA8 color quantization & Q16 blend)
    let mut max_delta = 0i32;
    let mut mismatch_gt1 = 0usize;
    for (a, b) in mudl_fb.pixels.iter().zip(ref_fb.pixels.iter()) {
        let d = (*a as i32 - *b as i32).abs();
        if d > max_delta {
            max_delta = d;
        }
        if d > 1 {
            mismatch_gt1 += 1;
        }
    }
    assert_eq!(
        mismatch_gt1, 0,
        "MUDL software parity mismatch (>1 LSB): {} channels, max_delta={}",
        mismatch_gt1, max_delta
    );
    assert!(max_delta <= 1, "max channel delta too large: {}", max_delta);

    // Re-exporting identical frame must NOT bump glyph_atlas_gen or static_atlas_gen!
    let g_gen_before = glyph_atlas.generation();
    let s_gen_before = static_atlas.generation();
    export_display_list_to_mudl(
        &dl,
        &store,
        &gui,
        &mut glyph_atlas,
        &mut static_atlas,
        false,
        &mut mudl_buf,
    );
    assert_eq!(glyph_atlas.generation(), g_gen_before);
    assert_eq!(static_atlas.generation(), s_gen_before);

    // `no_text = true` must omit all `tex_id == 1` glyph quads!
    export_display_list_to_mudl(
        &dl,
        &store,
        &gui,
        &mut glyph_atlas,
        &mut static_atlas,
        true,
        &mut mudl_buf,
    );
    let (_, quads_no_text) = decode_mudl_buffer(&mudl_buf).unwrap();
    assert!(quads_no_text.iter().all(|q| q.tex_id != TEX_ID_GLYPH_ATLAS));
}

#[test]
fn test_mudl_glyph_atlas_growth_uv_rescaling_bit_exact() {
    let gui = GuiData::new(256, 64, 1.0);
    let store = TextureStore::new();
    let bg = [10, 12, 16, 255];
    let mut dl = DisplayList::new();

    // 20 distinct 12x12 glyphs packed into a tiny initial 32x32 atlas -> forces 32 -> 64 -> 128 growth mid-frame!
    for i in 0..20u32 {
        let mut pix = vec![0u8; 12 * 12];
        for y in 0..12u32 {
            for x in 0..12u32 {
                pix[(y * 12 + x) as usize] = if ((x + y + i) % 3) == 0 { 255 } else { (i * 11) as u8 };
            }
        }
        dl.push_glyph(GlyphQuadCmd {
            control_id: i as u64,
            pos: [(i * 12) as f32, 8.0],
            size: [12.0, 12.0],
            color: [1.0, 1.0, 1.0, 1.0],
            glyph_w: 12,
            glyph_h: 12,
            is_rgba: false,
            pixels: pix,
            bilinear: true,
            local_uv: [0.0, 0.0, 1.0, 1.0],
            ..Default::default()
        });
    }

    let mut ref_fb = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl, &store, &gui, &mut ref_fb);

    let mut glyph_atlas = GlyphAtlas::with_initial_dim(32, 256);
    let mut static_atlas = StaticAtlas::new();
    let mut mudl_buf = Vec::new();
    let qcount = export_display_list_to_mudl(
        &dl,
        &store,
        &gui,
        &mut glyph_atlas,
        &mut static_atlas,
        false,
        &mut mudl_buf,
    );
    assert_eq!(qcount, 20);
    assert!(glyph_atlas.width() >= 128, "expected atlas growth >= 128, got {}", glyph_atlas.width());
    assert_eq!(glyph_atlas.generation(), 20);
    assert_eq!(static_atlas.generation(), 0);

    let mudl_fb = rasterize_mudl_reference(
        &mudl_buf,
        |tid| {
            if tid == TEX_ID_GLYPH_ATLAS {
                Some((glyph_atlas.width(), glyph_atlas.height(), glyph_atlas.pixels()))
            } else {
                None
            }
        },
        bg,
    )
    .unwrap();

    assert_eq!(
        mudl_fb.pixels, ref_fb.pixels,
        "mid-frame GlyphAtlas growth UV rescaling must be 100% bit-exact!"
    );
}

#[test]
fn test_mudl_v2_static_atlas_zero_pixel_delta_and_draw_call_reduction() {
    let mut store = TextureStore::new();

    // 1. Small 16x16 9-slice skin texture (<= 128x128 -> packed into StaticAtlas!)
    let mut ns_px = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let rgba = if x < 3 || x >= 13 || y < 3 || y >= 13 {
                [230, 175, 45, 255]
            } else {
                [(30 + x * 10) as u8, (40 + y * 10) as u8, 190, 255]
            };
            let idx = ((y * 16 + x) * 4) as usize;
            ns_px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    let tid_ns = store.insert(TextureImage::new(16, 16, ns_px, "textures/pyreact_ore/skin/btn").unwrap());

    // 2. 24 distinct small 16x16 CJK / icon textures (<= 128x128 -> ALL packed into StaticAtlas!)
    let mut cjk_ids = Vec::new();
    for i in 0..24u32 {
        let mut px = vec![0u8; 16 * 16 * 4];
        for y in 0..16u32 {
            for x in 0..16u32 {
                let stroke = ((x + i) % 5 == 0) || ((y + i * 2) % 6 == 0);
                let rgba = if stroke {
                    [255, (180 + (i * 3) % 75) as u8, (100 + (i * 5) % 155) as u8, 255]
                } else {
                    [20, 30, 40, 0]
                };
                let idx = ((y * 16 + x) * 4) as usize;
                px[idx..idx + 4].copy_from_slice(&rgba);
            }
        }
        cjk_ids.push(
            store.insert(
                TextureImage::new(16, 16, px, format!("textures/pyreact_ore/type/ch_{:02}", i))
                    .unwrap(),
            ),
        );
    }

    // 3. Large 256x256 movable-type CJK sprite sheet (> 128px):
    //    - Small 32x32 sub-UV glyphs -> packed into StaticAtlas (tex_id = 2) with exact neighbor border!
    //    - Whole 256x256 draw -> NOT packed, stays TEX_ID_STATIC_BASE + tid_large.0 (>= 3)!
    let mut big_px = vec![0u8; 256 * 256 * 4];
    for y in 0..256u32 {
        for x in 0..256u32 {
            let cell_x = x % 32;
            let cell_y = y % 32;
            let border = cell_x == 0 || cell_y == 0;
            let rgba = if border {
                [15, 25, 35, 128]
            } else {
                [((x * 3) & 255) as u8, ((y * 5) & 255) as u8, (((x + y) * 2) & 255) as u8, 255]
            };
            let idx = ((y * 256 + x) * 4) as usize;
            big_px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    let tid_large = store.insert(TextureImage::new(256, 256, big_px, "textures/pyreact_ore/type/cjk_sheet").unwrap());

    // 4. Small 16x16 tiled/repeating texture -> MUST NOT be packed into StaticAtlas!
    let mut rep_px = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let rgba = if (x / 4 + y / 4) % 2 == 0 {
                [100, 210, 130, 255]
            } else {
                [40, 80, 160, 255]
            };
            let idx = ((y * 16 + x) * 4) as usize;
            rep_px[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    let tid_tiled = store.insert(TextureImage::new(16, 16, rep_px, "textures/ui/tiled_bg").unwrap());

    let gui = GuiData::new(480, 280, 2.0); // logical 240x140
    let bg = [14, 18, 24, 255];
    let mut dl = DisplayList::new();

    // Large unpacked full-texture backdrop (> 128px)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 1,
        pos: [2.0, 2.0],
        size: [64.0, 64.0],
        texture_id: Some(tid_large),
        color: [1.0, 1.0, 1.0, 1.0],
        ..Default::default()
    });

    // Tiled small texture (must stay unpacked at TEX_ID_STATIC_BASE + tid_tiled.0)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 2,
        pos: [70.0, 2.0],
        size: [48.0, 32.0],
        texture_id: Some(tid_tiled),
        tiled: TiledMode::Both,
        tiled_scale: [1.0, 1.0],
        color: [1.0, 1.0, 1.0, 1.0],
        ..Default::default()
    });

    // 9-slice Bedrock + NetEaseOld + sub-UV bilinear + grayscale + clipped (all StaticAtlas!)
    dl.push_sprite(SpriteDrawCmd {
        control_id: 3,
        pos: [122.0, 2.0],
        size: [52.0, 28.0],
        texture_id: Some(tid_ns),
        color: [1.0, 1.0, 1.0, 1.0],
        nineslice: NineSliceMode::Bedrock {
            slices_ltrb: [3.0, 3.0, 3.0, 3.0],
            base_size: None,
            tiled: false,
        },
        ..Default::default()
    });
    dl.push_sprite(SpriteDrawCmd {
        control_id: 4,
        pos: [178.0, 2.0],
        size: [50.0, 28.0],
        texture_id: Some(tid_ns),
        color: [1.0, 1.0, 1.0, 1.0],
        material: SpriteMaterial::GrayscaleBilinear,
        nineslice: NineSliceMode::NetEaseOld {
            top: 3.0,
            bottom: 3.0,
            left: 3.0,
            right: 3.0,
        },
        ..Default::default()
    });
    dl.push_sprite(SpriteDrawCmd {
        control_id: 5,
        pos: [70.0, 38.0],
        size: [48.0, 24.0],
        texture_id: Some(tid_ns),
        uv: Some([2.0, 2.0]),
        uv_size: Some([12.0, 12.0]),
        clip_direction: ClipDirection::Left,
        clip_ratio: 0.25,
        clip_pixelperfect: false,
        color: [1.0, 1.0, 1.0, 1.0],
        material: SpriteMaterial::from_flags(false, true),
        ..Default::default()
    });

    // 24 distinct small CJK PNGs in a row -> ALL batch into ONE tex_id = 2 draw run!
    for (i, &cid) in cjk_ids.iter().enumerate() {
        let col = (i % 12) as f32;
        let row = (i / 12) as f32;
        dl.push_sprite(SpriteDrawCmd {
            control_id: 100 + i as u64,
            pos: [2.0 + col * 18.0, 68.0 + row * 12.0],
            size: [16.0, 8.0],
            texture_id: Some(cid),
            color: [1.0, 1.0, 1.0, 1.0],
            material: SpriteMaterial::from_flags(false, i % 2 == 0),
            ..Default::default()
        });
    }

    // 6 movable-type sub-UV glyphs extracted from the 256x256 sheet (both nearest & bilinear!)
    for i in 0..6u32 {
        dl.push_sprite(SpriteDrawCmd {
            control_id: 200 + i as u64,
            pos: [2.0 + (i as f32) * 34.0, 96.0],
            size: [32.0, 32.0],
            texture_id: Some(tid_large),
            uv: Some([(i * 32) as f32, 32.0]),
            uv_size: Some([32.0, 32.0]),
            color: [1.0, 1.0, 1.0, 1.0],
            material: SpriteMaterial::from_flags(false, i % 2 == 0),
            ..Default::default()
        });
    }

    // GlyphAtlas text glyph
    let alpha_glyph = vec![255u8; 8 * 8];
    dl.push_glyph(GlyphQuadCmd {
        control_id: 300,
        pos: [212.0, 96.0],
        size: [12.0, 12.0],
        color: [1.0, 1.0, 1.0, 1.0],
        glyph_w: 8,
        glyph_h: 8,
        is_rgba: false,
        pixels: alpha_glyph,
        bilinear: true,
        local_uv: [0.0, 0.0, 1.0, 1.0],
        ..Default::default()
    });

    // Reference CPU soft rasterization
    let mut ref_fb = Framebuffer::with_clear_color(gui.phys_w, gui.phys_h, bg);
    rasterize_into(&dl, &store, &gui, &mut ref_fb);

    // Use a small initial StaticAtlas (64x64 -> grows to 128 -> 256 mid-frame!) to prove growth parity too!
    let mut glyph_atlas = GlyphAtlas::new();
    let mut static_atlas = StaticAtlas::with_initial_dim(64, 512);
    let mut mudl_buf = Vec::new();
    let qcount = export_display_list_to_mudl(
        &dl,
        &store,
        &gui,
        &mut glyph_atlas,
        &mut static_atlas,
        false,
        &mut mudl_buf,
    );
    assert!(qcount > 40);
    assert!(static_atlas.width() >= 128, "expected StaticAtlas mid-frame growth");

    let (hdr, quads) = decode_mudl_buffer(&mudl_buf).expect("decode MUDL v2");
    assert_eq!(hdr.version, 2);
    assert_eq!(mudl_buf.len(), 28 + (hdr.quad_count as usize) * 48);
    assert_eq!(hdr.glyph_atlas_gen, glyph_atlas.generation());
    assert_eq!(hdr.static_atlas_gen, static_atlas.generation());

    // Assert exact texture routing:
    // - Large full texture stays unpacked at TEX_ID_STATIC_BASE + tid_large.0
    assert!(quads.iter().any(|q| q.tex_id == TEX_ID_STATIC_BASE + tid_large.0 as u16));
    // - Tiled small texture stays unpacked at TEX_ID_STATIC_BASE + tid_tiled.0
    assert!(quads.iter().any(|q| q.tex_id == TEX_ID_STATIC_BASE + tid_tiled.0 as u16));
    // - None of the 24 small CJK PNGs or 9-slice skin leak as individual unpacked tex_ids!
    for &cid in &cjk_ids {
        assert!(!quads.iter().any(|q| q.tex_id == TEX_ID_STATIC_BASE + cid.0 as u16));
    }
    assert!(!quads.iter().any(|q| q.tex_id == TEX_ID_STATIC_BASE + tid_ns.0 as u16));
    // - GlyphAtlas present at tex_id == 1, StaticAtlas present at tex_id == 2
    assert!(quads.iter().any(|q| q.tex_id == TEX_ID_GLYPH_ATLAS));
    assert!(quads.iter().any(|q| q.tex_id == TEX_ID_STATIC_ATLAS));

    // Verify DrawCall count reduction on the 24 CJK textures (all share tex_id = 2!)
    let unique_tex_ids: std::collections::HashSet<u16> = quads.iter().map(|q| q.tex_id).collect();
    assert_eq!(
        unique_tex_ids.len(),
        4,
        "28 distinct textures collapsed to 4 GPU textures (GlyphAtlas + StaticAtlas + large + tiled)"
    );

    // Reference software rasterizer MUST produce ZERO pixel difference (max_delta == 0)!
    let mudl_fb = rasterize_mudl_reference(
        &mudl_buf,
        |tid| {
            if tid == TEX_ID_GLYPH_ATLAS {
                Some((glyph_atlas.width(), glyph_atlas.height(), glyph_atlas.pixels()))
            } else if tid == TEX_ID_STATIC_ATLAS {
                Some((static_atlas.width(), static_atlas.height(), static_atlas.pixels()))
            } else if tid >= TEX_ID_STATIC_BASE {
                let t = store.get(TextureId((tid - TEX_ID_STATIC_BASE) as u32))?;
                Some((t.width, t.height, t.pixels.as_slice()))
            } else {
                None
            }
        },
        bg,
    )
    .expect("rasterize MUDL v2");

    let mut max_delta = 0i32;
    let mut diff_px = 0usize;
    for (idx, (a, b)) in mudl_fb.pixels.chunks_exact(4).zip(ref_fb.pixels.chunks_exact(4)).enumerate() {
        let d = (a[0] as i32 - b[0] as i32)
            .abs()
            .max((a[1] as i32 - b[1] as i32).abs())
            .max((a[2] as i32 - b[2] as i32).abs())
            .max((a[3] as i32 - b[3] as i32).abs());
        if d > max_delta {
            max_delta = d;
        }
        if d > 0 {
            diff_px += 1;
            if diff_px <= 5 {
                let x = idx % (gui.phys_w as usize);
                let y = idx / (gui.phys_w as usize);
                eprintln!("diff at ({},{}): mudl={:?} ref={:?}", x, y, a, b);
            }
        }
    }
    assert_eq!(
        max_delta, 0,
        "MUDL v2 StaticAtlas parity must have max_delta == 0 (got {}, diff_px={})",
        max_delta, diff_px
    );
}

#[test]
fn test_texture_store_prewarm_textures_parallel_rayon() {
    let tmp_root = std::env::temp_dir().join("mcui_render_prewarm_test");
    let _ = std::fs::remove_dir_all(&tmp_root);
    let sub = tmp_root.join("textures").join("ui");
    std::fs::create_dir_all(&sub).unwrap();
    for i in 0..8u8 {
        Framebuffer::with_clear_color(8, 8, [i * 30, 50, 200, 255])
            .save_png(sub.join(format!("t{}.png", i)))
            .unwrap();
    }

    let mut store = TextureStore::new();
    let n = store.prewarm_textures(&tmp_root, &["textures/ui"]);
    assert_eq!(n, 8);
    assert_eq!(store.prewarm_textures(&tmp_root, &["textures/ui"]), 0);
    let id = store.id_by_key("textures/ui/t3").expect("logical key");
    assert_eq!(store.get(id).unwrap().pixel(0, 0), [90, 50, 200, 255]);

    // Exact disk path also hits RAM even after directory deletion!
    let disk_p = sub.join("t3.png");
    let _ = std::fs::remove_dir_all(&tmp_root);
    assert_eq!(store.get_or_load(&disk_p).unwrap(), id);
}
