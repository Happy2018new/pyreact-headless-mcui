//! Real-asset integration tests for `mcui-json` against NetEase 3.11 Windows data,
//! `PyreactMC`, and `pyreact-ore-ui`.
//!
//! All tests cleanly no-op if `D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data`
//! is not present on the machine.

use std::fs;
use std::path::{Path, PathBuf};

use mcui_json::{
    default_env_vars, parse_jsonc_file, parse_texture_sidecar, ResourcePackStack, UiRegistry,
};
use serde_json::json;

const NETEASE_DATA_ROOT: &str = r"D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data";
const PYREACT_BASE_JSON: &str = r"d:\Happy2018newの个人文件\GitHub\PyreactMC\jsonui\PyreactBase.json";
const ORE_UI_PACK_ROOT: &str = r"d:\Happy2018newの个人文件\GitHub\pyreact-ore-ui\resource_pack";

fn collect_json_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_json_files_recursive(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
            out.push(path);
        }
    }
}

#[test]
fn parses_all_real_ui_json_files_with_zero_errors() {
    let data_root = Path::new(NETEASE_DATA_ROOT);
    if !data_root.is_dir() {
        return;
    }

    let rp_root = data_root.join("resource_packs");
    let mut files = Vec::new();
    for pack_name in ["vanilla_base", "vanilla", "vanilla_netease"] {
        collect_json_files_recursive(&rp_root.join(pack_name).join("ui"), &mut files);
    }

    let pyreact_base = Path::new(PYREACT_BASE_JSON);
    if pyreact_base.is_file() {
        files.push(pyreact_base.to_path_buf());
    }

    let ore_ui_dir = Path::new(ORE_UI_PACK_ROOT).join("ui");
    if ore_ui_dir.is_dir() {
        collect_json_files_recursive(&ore_ui_dir, &mut files);
    }

    assert!(
        files.len() >= 310,
        "expected >= 310 UI JSON files across all packs, found {}",
        files.len()
    );

    let mut errors = Vec::new();
    for path in &files {
        if let Err(err) = parse_jsonc_file(path) {
            errors.push(format!("{}: {}", path.display(), err));
        }
    }
    assert!(
        errors.is_empty(),
        "failed to parse {} UI JSON files:\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn parses_all_344_vanilla_texture_sidecars() {
    let data_root = Path::new(NETEASE_DATA_ROOT);
    if !data_root.is_dir() {
        return;
    }

    let tex_ui_dir = data_root
        .join("resource_packs")
        .join("vanilla")
        .join("textures")
        .join("ui");
    let mut sidecar_files = Vec::new();
    for entry in fs::read_dir(&tex_ui_dir).expect("read vanilla/textures/ui").flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            sidecar_files.push(path);
        }
    }
    assert_eq!(sidecar_files.len(), 344, "expected 344 vanilla texture sidecars");

    let mut parsed_count = 0usize;
    let mut aseprite_ignored = 0usize;
    for path in &sidecar_files {
        match parse_texture_sidecar(path) {
            Ok(Some(_)) => parsed_count += 1,
            Ok(None) => aseprite_ignored += 1,
            Err(err) => panic!("failed to parse sidecar {}: {}", path.display(), err),
        }
    }
    assert_eq!(parsed_count, 340, "expected 340 real sidecars");
    assert_eq!(aseprite_ignored, 4, "expected 4 ignored Aseprite spritesheet jsons");

    // Verify specific sidecars from spec_05 Section 3.3.
    let btn = parse_texture_sidecar(&tex_ui_dir.join("button_borderless_light.json"))
        .unwrap()
        .expect("button_borderless_light sidecar");
    assert_eq!(btn.nineslice_size, Some([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(btn.base_size, Some([4.0, 4.0]));
    assert!(!btn.tiled);

    let indent = parse_texture_sidecar(&tex_ui_dir.join("background_indent_no_top.json"))
        .unwrap()
        .expect("background_indent_no_top sidecar");
    assert_eq!(indent.nineslice_size, Some([1.0, 0.0, 1.0, 1.0]));
    assert_eq!(indent.base_size, Some([3.0, 2.0]));
    assert!(!indent.tiled);

    let crease = parse_texture_sidecar(&tex_ui_dir.join("book_pagecrease_left.json"))
        .unwrap()
        .expect("book_pagecrease_left sidecar");
    assert_eq!(crease.nineslice_size, Some([7.0, 7.0, 7.0, 7.0]));
    assert_eq!(crease.base_size, Some([110.0, 14.0]));
    assert!(crease.tiled);

    // Verify ResourcePackStack texture, lang, and sound resolution.
    let ore_pack = Path::new(ORE_UI_PACK_ROOT);
    let extra = if ore_pack.is_dir() {
        vec![ore_pack.to_path_buf()]
    } else {
        vec![]
    };
    let stack = ResourcePackStack::netease_3_11_default(data_root, extra);

    let white_bg = stack
        .resolve_texture("textures/ui/white_bg")
        .expect("white_bg should resolve");
    assert!(white_bg.image_path.is_file());

    let btn_tex = stack
        .resolve_texture("textures/ui/button_borderless_light.png")
        .expect("button_borderless_light should resolve");
    assert_eq!(btn_tex.logical_path, "textures/ui/button_borderless_light");
    assert_eq!(
        btn_tex.sidecar.as_ref().and_then(|s| s.nineslice_size),
        Some([1.0, 1.0, 1.0, 1.0])
    );

    let lang = stack.load_lang_default();
    assert!(lang.len() > 12000, "expected >12000 zh_CN lang keys, got {}", lang.len());
    assert_eq!(lang.localize("accessibility.button.tts.title"), Some("按钮"));

    let sounds = stack.load_sounds();
    assert!(sounds.contains("random.click"));
    let click = sounds.get("random.click").unwrap();
    assert!((click.default_volume - 0.2).abs() < 1e-6);
    if ore_pack.is_dir() {
        assert!(sounds.contains("pyreact_ore.note_bass"));
    }
}

#[test]
fn instantiates_pyreact_safe_area_probe_paths() {
    let data_root = Path::new(NETEASE_DATA_ROOT);
    let pyreact_base = Path::new(PYREACT_BASE_JSON);
    if !data_root.is_dir() || !pyreact_base.is_file() {
        return;
    }

    let stack = ResourcePackStack::netease_3_11_default(data_root, vec![]);
    let mut reg = UiRegistry::from_pack_stack(&stack).expect("load vanilla packs");
    reg.load_ui_file(pyreact_base).expect("load PyreactBase.json");

    let env = default_env_vars(false);
    let probe = reg
        .instantiate_screen("PyreactBase.safeAreaProbe", &env)
        .expect("instantiate safeAreaProbe");

    assert_eq!(probe.control_type, "screen");

    let full_ctrl = probe
        .find_by_path("/variables_button_mappings_and_controls")
        .expect("must have /variables_button_mappings_and_controls");
    assert_eq!(full_ctrl.control_type, "input_panel");

    let safe_root = probe
        .find_by_path(
            "/variables_button_mappings_and_controls/safezone_screen_matrix/inner_matrix/safezone_screen_panel/root_screen_panel",
        )
        .expect("must resolve exact SafeAreaProbeScreen safezone root_screen_panel path");
    assert_eq!(safe_root.control_type, "panel");
    assert_eq!(safe_root.prop("size"), Some(&json!(["100%", "100%"])));
}

#[test]
fn instantiates_navigator_screen_with_ore_ui_templates_pc_and_touch() {
    let data_root = Path::new(NETEASE_DATA_ROOT);
    let ore_pack = Path::new(ORE_UI_PACK_ROOT);
    if !data_root.is_dir() || !ore_pack.is_dir() {
        return;
    }

    let stack = ResourcePackStack::netease_3_11_default(data_root, vec![ore_pack.to_path_buf()]);
    let reg = UiRegistry::from_pack_stack(&stack).expect("load pack stack with pyreact-ore-ui");

    // ---------------- PC mode ($touch = false) ----------------
    let screen_pc = reg
        .instantiate_screen("PyreactBase.navigatorScreen00", &default_env_vars(false))
        .expect("instantiate navigatorScreen00 in PC mode");
    assert_eq!(screen_pc.control_type, "screen");

    let root_pc = screen_pc.find_by_path("/root").expect("must have /root");
    let expected_templates = [
        // 10 PyreactBase templates (9 primitives + measure_lbl)
        "panel_tmpl",
        "label_tmpl",
        "image_tmpl",
        "button_tmpl",
        "input_tmpl",
        "slider_tmpl",
        "item_tmpl",
        "paper_doll_tmpl",
        "scroll_tmpl",
        "measure_lbl",
        // 20 OreUI templates
        "ore_glyph_tmpl",
        "ore_pixel_glyph_tmpl",
        "ore_smooth_glyph_tmpl",
        "ore_smooth_image_tmpl",
        "ore_field_text_tmpl",
        "ore_clip_panel_tmpl",
        "ore_pressable_tmpl",
        "ore_nav_unsel_tmpl",
        "ore_nav_sel_tmpl",
        "ore_scroll_tmpl",
        "ore_scroll_mouse_tmpl",
        "ore_scroll_touch_tmpl",
        "ore_slider_tmpl",
        "ore_step_tmpl",
        "ore_input_tmpl",
        "ore_search_input_tmpl",
        "ore_multiline_input_tmpl",
        "ore_readonly_input_tmpl",
        "ore_readonly_search_input_tmpl",
        "ore_readonly_multiline_input_tmpl",
    ];
    assert!(
        root_pc.children.len() >= expected_templates.len(),
        "expected at least {} templates under /root, found {}",
        expected_templates.len(),
        root_pc.children.len()
    );
    for tmpl_name in expected_templates {
        assert!(
            root_pc.child(tmpl_name).is_some(),
            "missing template '/root/{}'",
            tmpl_name
        );
    }

    // scroll_tmpl in PC mode: has scroll_mouse/scroll_view/.../scrolling_content, omits scroll_touch.
    let scroll_pc = root_pc.child("scroll_tmpl").unwrap();
    assert!(
        scroll_pc.child("scroll_touch").is_none(),
        "PC mode scroll_tmpl must omit scroll_touch"
    );
    let scroll_content_pc = scroll_pc
        .find_by_path(
            "/scroll_mouse/scroll_view/stack_panel/background_and_viewport/scrolling_view_port/scrolling_content",
        )
        .expect("PC mode scroll_tmpl must have scroll_mouse/.../scrolling_content");
    assert_eq!(scroll_content_pc.control_type, "panel");
    assert_eq!(scroll_content_pc.prop("size"), Some(&json!(["100%", "100%c"])));

    // ore_scroll_mouse_tmpl and ore_scroll_touch_tmpl override controls cleanly.
    let ore_scroll_mouse = root_pc.child("ore_scroll_mouse_tmpl").unwrap();
    assert!(ore_scroll_mouse.child("scroll_mouse").is_some());
    assert!(ore_scroll_mouse.child("scroll_touch").is_none());
    let ore_scroll_touch = root_pc.child("ore_scroll_touch_tmpl").unwrap();
    assert!(ore_scroll_touch.child("scroll_touch").is_some());
    assert!(ore_scroll_touch.child("scroll_mouse").is_none());

    // ore_input_tmpl: supports both legacy direct edit_box and Stage 13 R4 decoupled
    // visual panel + ore_native_receiver (edit_box).
    let ore_input = root_pc.child("ore_input_tmpl").unwrap();
    if ore_input.control_type == "edit_box" {
        let display_text = ore_input
            .find_by_path("/centering_panel/clipper_panel/display_text")
            .expect("legacy ore_input_tmpl must have centering_panel/clipper_panel/display_text");
        assert_eq!(display_text.control_type, "label");
        assert_eq!(
            display_text.prop("alpha").and_then(|v| v.as_f64()),
            Some(0.0)
        );
        assert!(
            matches!(
                display_text.prop("locked_alpha").and_then(|v| v.as_f64()),
                Some(0.0) | Some(1.0)
            ),
            "unexpected locked_alpha on ore_input_tmpl/display_text: {:?}",
            display_text.prop("locked_alpha")
        );
        for state in ["default", "hover", "pressed", "locked"] {
            let sc = ore_input
                .child(state)
                .unwrap_or_else(|| panic!("ore_input_tmpl missing '{}'", state));
            assert_eq!(sc.control_type, "image");
        }
    } else {
        assert_eq!(ore_input.control_type, "panel");
        for state in ["default", "focused", "locked"] {
            let sc = ore_input
                .child(state)
                .unwrap_or_else(|| panic!("Stage 13 ore_input_tmpl missing '{}'", state));
            assert_eq!(sc.control_type, "image");
        }
        assert!(
            ore_input
                .find_by_path("/centering_panel/clipper_panel/text_layer")
                .is_some(),
            "Stage 13 ore_input_tmpl must have centering_panel/clipper_panel/text_layer"
        );
        let receiver = ore_input
            .child("ore_native_receiver")
            .expect("Stage 13 ore_input_tmpl must have ore_native_receiver");
        assert_eq!(receiver.control_type, "edit_box");
        if let Some(display_text) =
            receiver.find_by_path("/centering_panel/clipper_panel/display_text")
        {
            assert_eq!(display_text.control_type, "label");
            assert_eq!(
                display_text.prop("alpha").and_then(|v| v.as_f64()),
                Some(0.0)
            );
        }
    }

    // ore_slider_tmpl: slider_box (16x16), slider_bar_default, slider_bar_hover.
    let ore_slider = root_pc.child("ore_slider_tmpl").unwrap();
    assert_eq!(ore_slider.control_type, "slider");
    let slider_box = ore_slider
        .child("slider_box")
        .expect("ore_slider_tmpl must have slider_box");
    assert_eq!(slider_box.control_type, "slider_box");
    assert_eq!(slider_box.prop("size"), Some(&json!([16, 16])));
    assert!(slider_box.child("default").is_some());
    assert!(slider_box.child("hover").is_some());
    assert!(slider_box.child("indent").is_some());
    assert!(slider_box.child("locked").is_some());
    assert!(ore_slider.child("slider_bar_default").is_some());
    assert!(ore_slider.child("slider_bar_hover").is_some());

    // ore_nav_sel_tmpl: default/{top_bevel, mid_fill, bot_bevel} + content.
    let ore_nav_sel = root_pc.child("ore_nav_sel_tmpl").unwrap();
    assert_eq!(ore_nav_sel.control_type, "button");
    let nav_default = ore_nav_sel
        .child("default")
        .expect("ore_nav_sel_tmpl must have default");
    assert_eq!(nav_default.control_type, "panel");
    assert!(ore_nav_sel.find_by_path("/default/top_bevel").is_some());
    assert!(ore_nav_sel.find_by_path("/default/mid_fill").is_some());
    assert!(ore_nav_sel.find_by_path("/default/bot_bevel").is_some());
    assert!(ore_nav_sel.child("content").is_some());

    // ---------------- Touch mode ($touch = true) ----------------
    let screen_touch = reg
        .instantiate_screen("PyreactBase.navigatorScreen00", &default_env_vars(true))
        .expect("instantiate navigatorScreen00 in Touch mode");
    let scroll_touch = screen_touch
        .find_by_path("/root/scroll_tmpl")
        .expect("must have /root/scroll_tmpl in Touch mode");
    assert!(
        scroll_touch.child("scroll_mouse").is_none(),
        "Touch mode scroll_tmpl must omit scroll_mouse"
    );
    let scroll_content_touch = scroll_touch
        .find_by_path(
            "/scroll_touch/scroll_view/panel/background_and_viewport/scrolling_view_port/scrolling_content",
        )
        .expect("Touch mode scroll_tmpl must have scroll_touch/.../scrolling_content");
    assert_eq!(scroll_content_touch.control_type, "panel");
    assert_eq!(
        scroll_content_touch.prop("size"),
        Some(&json!(["100%", "100%c"]))
    );

    // Even in Touch mode, ore_scroll_mouse_tmpl MUST still have scroll_mouse and omit scroll_touch.
    let ore_scroll_mouse_t = screen_touch
        .find_by_path("/root/ore_scroll_mouse_tmpl")
        .unwrap();
    assert!(ore_scroll_mouse_t.child("scroll_mouse").is_some());
    assert!(ore_scroll_mouse_t.child("scroll_touch").is_none());

    // Verify PyreactBase.input (input_tmpl) dynamic control name ($text_edit_text_control -> display_text)
    // and dynamic background templates ($text_background_default -> PyreactBase.edit_box_background_default).
    let py_input = root_pc.child("input_tmpl").unwrap();
    assert_eq!(py_input.control_type, "edit_box");
    assert_eq!(
        py_input.prop("text_box_name"),
        Some(&json!("%PyreactBase.message_text_edit_box0"))
    );
    let py_dt = py_input
        .find_by_path("/centering_panel/clipper_panel/display_text")
        .expect("PyreactBase.input must resolve $text_edit_text_control -> display_text");
    assert_eq!(py_dt.control_type, "label");
    let py_bg = py_input
        .child("default")
        .expect("PyreactBase.input must have default background");
    assert_eq!(py_bg.control_type, "image");
    assert_eq!(
        py_bg.prop("texture"),
        Some(&json!("textures/ui/edit_box_indent"))
    );

    // Verify ore_scroll_tmpl mouse thumb & track resolved cleanly.
    let ore_scroll_thumb = root_pc
        .find_by_path(
            "/ore_scroll_tmpl/scroll_mouse/scroll_view/stack_panel/bar_and_track/stack_panel/panel/centered_panel/scroll_box/box/mouse_box",
        )
        .expect("ore_scroll_tmpl must resolve OreUI.scroll_thumb_default on mouse_box");
    assert_eq!(ore_scroll_thumb.control_type, "image");
    assert_eq!(
        ore_scroll_thumb.prop("texture"),
        Some(&json!("textures/pyreact_ore/skin/scroll_thumb_default"))
    );
    assert_eq!(
        ore_scroll_thumb.prop("nineslice_size"),
        Some(&json!([2, 2, 2, 5]))
    );

    // Verify ore_field_text_tmpl exists cleanly (Stage 13 R4 keeps movable-type always visible).
    let ore_field_text = root_pc.child("ore_field_text_tmpl").unwrap();
    assert_eq!(ore_field_text.control_type, "panel");

    // Verify slider button_mappings filtered out vertical-only mappings when horizontal.
    let slider_bms = ore_slider
        .prop("button_mappings")
        .and_then(|v| v.as_array())
        .expect("ore_slider button_mappings");
    assert!(slider_bms
        .iter()
        .any(|m| m.get("from_button_id") == Some(&json!("button.menu_left"))));
    assert!(!slider_bms
        .iter()
        .any(|m| m.get("from_button_id") == Some(&json!("button.menu_up"))));

    // Verify slider_box/locked/transparent_grey preserved `(not #slider_enabled)` binding!
    let locked_grey = ore_slider
        .find_by_path("/slider_box/locked/transparent_grey")
        .expect("slider_box/locked/transparent_grey");
    let lg_bindings = locked_grey.prop("bindings").unwrap().as_array().unwrap();
    assert_eq!(lg_bindings[0]["binding_name"], "(not #slider_enabled)");
}

#[test]
fn resolves_fonts_animations_and_vanilla_screens() {
    let data_root = Path::new(NETEASE_DATA_ROOT);
    if !data_root.is_dir() {
        return;
    }

    let stack = ResourcePackStack::netease_3_11_default(data_root, vec![]);

    // Font resolution across vanilla_netease, vanilla, and fallback data/fonts.
    let meta = stack
        .resolve_file("font/font_metadata.json")
        .expect("font_metadata.json");
    assert!(
        meta.to_string_lossy().contains("vanilla_netease"),
        "vanilla_netease font_metadata.json must win priority over vanilla"
    );
    assert!(stack.resolve_file("font/default8.png").is_some());
    assert!(stack.resolve_file("font/FZLTHJW_1.ttf").is_some());
    assert!(stack.resolve_file("fonts/FZLTH_GBK.TTF").is_some());

    let reg = UiRegistry::from_pack_stack(&stack).expect("load vanilla packs");

    // Resolve animation template object.
    let anim = reg
        .resolve_template_object("common", "anim_scrollbar_box_fadeout", &default_env_vars(false))
        .expect("resolve anim_scrollbar_box_fadeout");
    assert_eq!(anim.get("anim_type"), Some(&json!("alpha")));
    assert_eq!(anim.get("easing"), Some(&json!("in_sine")));

    // Stress-test instantiating major vanilla screens in both PC and Touch modes.
    for screen_def in ["start.start_screen", "hud.hud_screen", "pause.pause_screen"] {
        for touch in [false, true] {
            let ctrl = reg
                .instantiate_screen(screen_def, &default_env_vars(touch))
                .unwrap_or_else(|e| panic!("failed {} (touch={}): {}", screen_def, touch, e));
            assert_eq!(ctrl.control_type, "screen");
            assert!(!ctrl.children.is_empty());
        }
    }
}

