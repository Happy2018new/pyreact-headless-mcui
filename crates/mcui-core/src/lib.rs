//! `mcui-core`: Complete headless Bedrock NetEase 3.11 UI core runtime —
//! `UiControl`, `VisualTree`, `LayoutManager`, `StackPanel`/`Grid`/`Factory`,
//! `DataBindingComponent`, Interactive Widgets, `UIAnimationController` (32 easings),
//! `SoundComponent`, `DisplayList` bridge, and `UiEngine` JSON-RPC orchestrator.

pub mod animation;
pub mod binding;
pub mod control;
pub mod engine;
pub mod layout;
pub mod render_bridge;
pub mod widgets;

use thiserror::Error;

pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Unified error type for `mcui-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("JSON UI error: {0}")]
    JsonUi(#[from] mcui_json::JsonUiError),

    #[error("render error: {0}")]
    Render(#[from] mcui_render::RenderError),

    #[error("screen not found: '{0}'")]
    ScreenNotFound(String),

    #[error("control not found: '{0}'")]
    ControlNotFound(String),

    #[error("unknown RPC op: '{0}'")]
    UnknownOp(String),

    #[error("invalid argument: {0}")]
    InvalidArg(String),
}

pub use animation::{
    eval_easing, AnimPayload, AnimType, AnimationComponent, EasingType, SoundComponent, SoundEntry,
    SoundEventRecorder, SoundLogEntry, UIAnimationController, UiAnimation, FIXED_ANIM_STEP_SEC,
};
pub use binding::{
    apply_bound_property, eval_binding_expr, run_bind_data, run_update_bindings, BindingCondition,
    BindingEntry, BindingScope, BindingType, DataBindingComponent,
};
pub use control::{
    fnv1a_32, CachedTextLayout, CollectionComponent, ControlId, CustomRenderComponent,
    FactoryComponent, GridComponent, GridItemComponent, SpriteComponent, StackPanelComponent,
    TextComponent, TextLayoutCache, TextMeasureCacheEntry, UiControl, VisualTree,
};
pub use engine::{
    EngineConfig, FastFrameMeta, PackStackFontProvider, ScreenInstance, TileFrameMeta, UiEngine,
    DEFAULT_PREWARM_DIRS,
};
pub use layout::{
    build_modsdk_full_axis, factory_create_control, factory_destroy_all_controls,
    factory_destroy_control, measure_text_control, parse_layout_axis_str, parse_layout_pair,
    process_layout, refresh_grid_items, sanitize_f32, Anchor, Draggable, LayoutAxisExpr,
    LayoutAxisMode, LayoutAxisPair, LayoutComponent, LayoutExprTerm, LayoutExprTermType,
    LayoutRule, LayoutRuleTerm, LayoutRuleTermKind, LayoutVarRef, LayoutVarType, LayoutVariable,
    Orientation, PriorityRule,
};
pub use render_bridge::{
    build_display_list, collect_rendered_rects, export_screens_to_mudl, BuildDisplayListStats,
    RenderedRectEntry, TextureCache,
};
pub use widgets::{
    clear_all_hover_states, collect_hover_order, deselect_text_edit_and_emit, hit_test_control,
    set_select_control, ButtonComponent, ButtonMapping, DropdownComponent, EngineEvent,
    FocusComponent, FocusContainerComponent, FocusNavMode, GestureComponent, HitTestResult,
    InputComponent, InputMode, ScreenInputState, ScrollViewComponent, SliderBoxComponent,
    SliderComponent, TextEditComponent, TextType, ToggleComponent,
};

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;
    use serde_json::json;

    use super::*;

    fn engine_with_ui(ui_json: &str, screen_def: &str) -> UiEngine {
        let mut eng = UiEngine::new_headless_empty(640, 360, 2.0);
        eng.registry.load_ui_str(ui_json).expect("load ui json");
        eng.create_screen("main", screen_def, false, true, None)
            .expect("create screen");
        eng
    }

    // -------------------------------------------------------------------------
    // 1. Layout expression parser + Anchors + 2-phase solver + ModSDK locks
    // -------------------------------------------------------------------------

    #[test]
    fn test_layout_expr_parser_all_units_and_quirks() {
        let e1 = parse_layout_axis_str("100% - 4px", 0);
        assert_eq!(e1.mode, LayoutAxisMode::Custom);
        assert_eq!(e1.terms.len(), 2);
        assert_eq!(e1.terms[0].term_type, LayoutExprTermType::ParentWidth);
        assert!((e1.terms[0].signed_value() - 1.0).abs() < 1e-6);
        assert_eq!(e1.terms[1].term_type, LayoutExprTermType::Pixel);
        assert!((e1.terms[1].signed_value() + 4.0).abs() < 1e-6);

        let e2 = parse_layout_axis_str("100%c + 8px", 1);
        assert_eq!(e2.terms[0].term_type, LayoutExprTermType::ChildrenSumHeight);
        assert!((e2.terms[1].signed_value() - 8.0).abs() < 1e-6);

        let e3 = parse_layout_axis_str("100%cm", 0);
        assert_eq!(e3.terms[0].term_type, LayoutExprTermType::ChildrenMaxWidth);

        let e4 = parse_layout_axis_str("100%sm", 1);
        assert_eq!(e4.terms[0].term_type, LayoutExprTermType::SiblingsMaxHeight);

        let e5 = parse_layout_axis_str("50%x + 25%y", 0);
        assert_eq!(e5.terms[0].term_type, LayoutExprTermType::SelfWidth);
        assert_eq!(e5.terms[1].term_type, LayoutExprTermType::SelfHeight);

        assert_eq!(parse_layout_axis_str("fill", 0).mode, LayoutAxisMode::Fill);
        assert_eq!(
            parse_layout_axis_str("default", 0).mode,
            LayoutAxisMode::Default
        );
    }

    #[test]
    fn test_anchors_cross_axis_and_2phase_inherit_max_sibling() {
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "box_a": {
                            "type": "panel",
                            "size": [40, "50%x"],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 5]
                        }
                    },
                    {
                        "box_b": {
                            "type": "panel",
                            "size": [120, 30],
                            "anchor_from": "bottom_right",
                            "anchor_to": "bottom_right",
                            "offset": [-10, -20]
                        }
                    },
                    {
                        "box_c": {
                            "type": "panel",
                            "size": [20, 10],
                            "inherit_max_sibling_width": true,
                            "anchor_from": "center",
                            "anchor_to": "center"
                        }
                    },
                    {
                        "box_sm": {
                            "type": "panel",
                            "size": ["100%sm", "100%sm"],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    }
                ]
            }
        }"#;
        // Viewport 640x360 @ 2x => logical 320x180
        let mut eng = engine_with_ui(ui, "test.scr");
        assert_eq!(eng.fast_get_size("main", "/box_a"), Some([40.0, 20.0]));
        assert_eq!(
            eng.fast_get_global_position("main", "/box_a"),
            Some([10.0, 5.0])
        );
        // bottom_right: (320 - 120 - 10, 180 - 30 - 20) = (190, 130)
        assert_eq!(
            eng.fast_get_global_position("main", "/box_b"),
            Some([190.0, 130.0])
        );
        // Phase 2 post-layout override: box_c inherits max sibling width (120.0) and re-centers!
        assert_eq!(eng.fast_get_size("main", "/box_c"), Some([120.0, 10.0]));
        assert_eq!(
            eng.fast_get_global_position("main", "/box_c"),
            Some([100.0, 85.0])
        );
        // %sm resolves to max sibling (120, 30)
        assert_eq!(eng.fast_get_size("main", "/box_sm"), Some([120.0, 30.0]));
    }

    #[test]
    fn test_contained_centering_and_modsdk_locks() {
        let mut lc = LayoutComponent {
            contained: true,
            ..LayoutComponent::default()
        };
        // Parent larger than self -> clamps [0, parent - self]
        lc.set_offset_delta([150.0, -20.0], [40.0, 30.0], Some([100.0, 80.0]));
        assert_eq!(lc.offset_delta, [60.0, 0.0]);
        // Parent smaller than self -> centers at (parent - self) * 0.5!
        lc.set_offset_delta([50.0, 50.0], [120.0, 90.0], Some([100.0, 80.0]));
        assert_eq!(lc.offset_delta, [-10.0, -5.0]);

        // Verify ModSDK locks (`set_size(..., resize_children=false)` & `set_position`) survive relayout!
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    { "child": { "type": "panel", "size": ["100%", "100%"] } }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");
        assert!(eng.fast_set_size("main", "/child", 77.0, 33.0, false));
        assert!(eng.fast_set_position("main", "/child", 12.0, 14.0));
        eng.update_visual_tree("main", true);
        assert_eq!(eng.fast_get_size("main", "/child"), Some([77.0, 33.0]));
        assert_eq!(
            eng.fast_get_global_position("main", "/child"),
            Some([12.0, 14.0])
        );
    }

    // -------------------------------------------------------------------------
    // 2. StackPanel (fill, %c, priority overflow), Grid, and Factory
    // -------------------------------------------------------------------------

    #[test]
    fn test_stack_panel_fill_and_priority_overflow() {
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "row": {
                            "type": "stack_panel",
                            "orientation": "horizontal",
                            "size": [200, 40],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                { "fixed": { "type": "panel", "size": [50, 40] } },
                                { "flex1": { "type": "panel", "size": ["fill", 40] } },
                                { "hidden": { "type": "panel", "size": [100, 40], "visible": false } },
                                { "flex2": { "type": "panel", "size": ["fill", 40] } }
                            ]
                        }
                    },
                    {
                        "prio_row": {
                            "type": "stack_panel",
                            "orientation": "horizontal",
                            "use_priority": true,
                            "size": [100, 20],
                            "controls": [
                                { "p0": { "type": "panel", "size": [60, 20], "priority": 0 } },
                                { "p2": { "type": "panel", "size": [50, 20], "priority": 2 } },
                                { "p1": { "type": "panel", "size": [30, 20], "priority": 1 } },
                                { "more": { "type": "panel", "size": [10, 20], "priority_rule": "show_when_controls_are_hidden" } }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");
        // Remaining width = 200 - 50 = 150 shared equally by 2 visible fills => 75 each!
        assert_eq!(eng.fast_get_size("main", "/row/flex1"), Some([75.0, 40.0]));
        assert_eq!(eng.fast_get_size("main", "/row/flex2"), Some([75.0, 40.0]));
        assert_eq!(
            eng.fast_get_global_position("main", "/row/flex1"),
            Some([50.0, 0.0])
        );
        // hidden sibling contributes 0 to flex2's X offset!
        assert_eq!(
            eng.fast_get_global_position("main", "/row/flex2"),
            Some([125.0, 0.0])
        );

        // Priority overflow: avail=100 -> p0 (60, prio 0) kept, p1 (30, prio 1) kept (rem 10),
        // p2 (50, prio 2) hidden, `more` indicator shown!
        let scr = eng.screens.get("main").unwrap();
        assert!(scr.tree.get(scr.tree.get_by_path("/prio_row/p0").unwrap()).unwrap().visible_self);
        assert!(scr.tree.get(scr.tree.get_by_path("/prio_row/p1").unwrap()).unwrap().visible_self);
        assert!(!scr.tree.get(scr.tree.get_by_path("/prio_row/p2").unwrap()).unwrap().visible_self);
        assert!(scr.tree.get(scr.tree.get_by_path("/prio_row/more").unwrap()).unwrap().visible_self);
    }

    #[test]
    fn test_grid_uniform_recycle_and_factory_pruning() {
        let ui = r#"{
            "namespace": "test",
            "item_tmpl": { "type": "panel", "size": [20, 20] },
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "g": {
                            "type": "grid",
                            "size": [100, 60],
                            "grid_dimensions": [2, 2],
                            "grid_item_template": "test.item_tmpl",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "fac": {
                            "type": "panel",
                            "factory": {
                                "name": "toast_factory",
                                "control_ids": { "toast": "test.item_tmpl" },
                                "max_children_size": 2,
                                "insert_location": "back"
                            }
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");
        // Grid created 2x2 = 4 children positioned at (0,0), (50,0), (0,30), (50,30)
        let children_names: Vec<String> = eng
            .handle_rpc_value(&json!({"op": "get_children_names", "screen_id": "main", "path": "/g"}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(children_names.len(), 4);
        assert_eq!(
            eng.fast_get_global_position("main", &format!("/g/{}", children_names[3])),
            Some([50.0, 30.0])
        );

        // Shrink to 1x2 -> 2 items recycled into `recycled_controls`!
        eng.handle_rpc_value(&json!({
            "op": "set_grid_dimension", "screen_id": "main", "path": "/g", "dims": [1, 2]
        }))
        .unwrap();
        {
            let scr = eng.screens.get("main").unwrap();
            let gid = scr.tree.get_by_path("/g").unwrap();
            assert_eq!(scr.tree.get(gid).unwrap().children.len(), 2);
            assert_eq!(scr.tree.get(gid).unwrap().grid.as_ref().unwrap().recycled_controls.len(), 2);
        }

        // Factory create 3 items with max_children_size=2 -> oldest pruned!
        let env = IndexMap::new();
        for i in 0..3 {
            let mut bag = IndexMap::new();
            bag.insert("control_id".to_string(), json!("toast"));
            bag.insert("name".to_string(), json!(format!("t{}", i)));
            let scr = eng.screens.get_mut("main").unwrap();
            let fid = scr.tree.get_by_path("/fac").unwrap();
            factory_create_control(&mut scr.tree, fid, &bag, Some(&eng.registry), &env);
        }
        let fac_names = eng
            .handle_rpc_value(&json!({"op": "get_children_names", "screen_id": "main", "path": "/fac"}))
            .unwrap();
        assert_eq!(fac_names, json!(["t1", "t2"]));
        {
            let scr = eng.screens.get_mut("main").unwrap();
            let fid = scr.tree.get_by_path("/fac").unwrap();
            factory_destroy_all_controls(&mut scr.tree, fid);
            assert!(scr.tree.get(fid).unwrap().children.is_empty());
        }
    }

    // -------------------------------------------------------------------------
    // 3. DataBindingComponent & Expression Evaluator (OreUI.json patterns!)
    // -------------------------------------------------------------------------

    #[test]
    fn test_binding_expression_evaluator_all_operators() {
        let mut bag = IndexMap::new();
        bag.insert("#text_edit_selected".to_string(), json!(false));
        bag.insert("#item_name".to_string(), json!(""));
        bag.insert("#count".to_string(), json!(5));
        let lookup = |k: &str| bag.get(k).cloned();

        assert_eq!(eval_binding_expr("(not #text_edit_selected)", lookup), json!(true));
        assert_eq!(eval_binding_expr("(#item_name = '')", lookup), json!(true));
        assert_eq!(eval_binding_expr("(#count != 3)", lookup), json!(true));
        assert_eq!(eval_binding_expr("(#count >= 5 and #count <= 10)", lookup), json!(true));
        assert_eq!(eval_binding_expr("(#count > 10 or #count < 6)", lookup), json!(true));
        assert_eq!(eval_binding_expr("(1 + 2 * 3)", lookup), json!(7));
        // Bedrock string operators (`spec_02` §8.3):
        assert_eq!(eval_binding_expr("('1' + '2')", lookup), json!(12)); // re-lexed!
        assert_eq!(eval_binding_expr("('a_b_c' - '_')", lookup), json!("abc"));
        assert_eq!(eval_binding_expr("('%.3s' * 'abcdef')", lookup), json!("abc"));
        assert_eq!(eval_binding_expr("('ababa' / 'ab')", lookup), json!(2));
        assert_eq!(eval_binding_expr("(10 / 0)", lookup), json!(10)); // div-by-zero returns L
    }

    #[test]
    fn test_view_binding_oreui_text_edit_pattern() {
        let ui = r##"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "edit": {
                            "type": "edit_box",
                            "size": [100, 20],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                {
                                    "display_text": {
                                        "type": "label",
                                        "bindings": [
                                            {
                                                "binding_type": "view",
                                                "source_property_name": "(not #text_edit_selected)",
                                                "target_property_name": "#enabled"
                                            }
                                        ]
                                    }
                                },
                                {
                                    "field_text": {
                                        "type": "panel",
                                        "bindings": [
                                            {
                                                "binding_type": "view",
                                                "source_control_name": "display_text",
                                                "resolve_sibling_scope": true,
                                                "source_property_name": "(not #text_edit_selected)",
                                                "target_property_name": "#visible"
                                            }
                                        ]
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"##;
        let mut eng = engine_with_ui(ui, "test.scr");
        // Initially unfocused: display_text enabled=true, field_text visible=true
        assert!(eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/edit/display_text").unwrap()).unwrap().enabled_self);
        assert!(eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/edit/field_text").unwrap()).unwrap().visible_self);

        // Click edit_box (logical 10,10 => phys 20,20 @ 2x) -> selected!
        eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 20.0, "phys_y": 20.0, "button": 0})).unwrap();
        assert!(!eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/edit/display_text").unwrap()).unwrap().enabled_self);
        assert!(!eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/edit/field_text").unwrap()).unwrap().visible_self);

        // Type "hi" + Enter -> edit_changed + edit_finished + deselect!
        let ev1 = eng.handle_rpc_value(&json!({"op": "inject_key", "key_code": 0, "is_down": true, "text": "hi"})).unwrap();
        assert_eq!(ev1["events"].as_array().unwrap().len(), 2);
        assert_eq!(eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit"})).unwrap(), json!("hi"));
        let ev2 = eng.handle_rpc_value(&json!({"op": "inject_key", "key_code": 13, "is_down": true})).unwrap();
        assert_eq!(ev2["events"][0]["kind"], json!("edit_finished"));
    }

    // -------------------------------------------------------------------------
    // 4. Interactive Widgets: Button, Toggle, Slider, ScrollView, SoundLog
    // -------------------------------------------------------------------------

    #[test]
    fn test_button_toggle_radio_slider_scrollview_and_soundlog() {
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "btn": {
                            "type": "button",
                            "size": [40, 20],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "sound_name": "random.click",
                            "controls": [
                                { "default": { "type": "image", "size": ["100%", "100%"] } },
                                { "hover": { "type": "image", "size": ["100%", "100%"] } },
                                { "pressed": { "type": "image", "size": ["100%", "100%"] } }
                            ]
                        }
                    },
                    {
                        "r1": {
                            "type": "toggle",
                            "size": [20, 20],
                            "offset": [50, 0],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "radio_toggle_group": true,
                            "toggle_name": "grp",
                            "toggle_default_state": true
                        }
                    },
                    {
                        "r2": {
                            "type": "toggle",
                            "size": [20, 20],
                            "offset": [80, 0],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "radio_toggle_group": true,
                            "toggle_name": "grp"
                        }
                    },
                    {
                        "sld": {
                            "type": "slider",
                            "size": [100, 10],
                            "offset": [0, 30],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "slider_steps": 5,
                            "controls": [
                                { "slider_progress": { "type": "image", "size": ["100%", "100%"], "clip_direction": "left" } },
                                { "slider_box": { "type": "slider_box", "size": [10, 16] } }
                            ]
                        }
                    },
                    {
                        "sv": {
                            "type": "scroll_view",
                            "size": [100, 50],
                            "offset": [0, 60],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "scroll_speed": 10.0,
                            "controls": [
                                {
                                    "scrolling_view_port": {
                                        "type": "panel",
                                        "size": [100, 50],
                                        "clips_children": true,
                                        "controls": [
                                            { "scrolling_content": { "type": "panel", "size": [100, 250] } }
                                        ]
                                    }
                                },
                                { "track": { "type": "panel", "size": [6, 50] } },
                                { "box": { "type": "panel", "size": [6, 10], "draggable": "vertical" } }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");

        // Hover & Click btn (logical 10,10 => phys 20,20 @ 2x)
        let hov = eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 20.0, "phys_y": 20.0})).unwrap();
        assert_eq!(hov["events"][0]["kind"], json!("button_hover_in"));
        let dn = eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 20.0, "phys_y": 20.0, "button": 0})).unwrap();
        assert_eq!(dn["events"][0]["kind"], json!("button_touch_down"));
        let up = eng.handle_rpc_value(&json!({"op": "inject_pointer_up", "phys_x": 20.0, "phys_y": 20.0, "button": 0})).unwrap();
        assert_eq!(up["events"][0]["kind"], json!("button_touch_up"));

        // SoundLog captured native `random.click`!
        let sounds = eng.handle_rpc_value(&json!({"op": "get_sound_log", "clear": true})).unwrap();
        assert_eq!(sounds.as_array().unwrap().len(), 1);
        assert_eq!(sounds[0]["sound_name"], json!("random.click"));

        // set_ui_sound_cancel suppresses further native sound!
        eng.handle_rpc_value(&json!({"op": "set_ui_sound_cancel", "screen_id": "main", "path": "/btn"})).unwrap();
        eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 20.0, "phys_y": 20.0, "button": 0})).unwrap();
        eng.handle_rpc_value(&json!({"op": "inject_pointer_up", "phys_x": 20.0, "phys_y": 20.0, "button": 0})).unwrap();
        assert_eq!(eng.handle_rpc_value(&json!({"op": "get_sound_log", "clear": true})).unwrap().as_array().unwrap().len(), 0);

        // Radio toggle r2 click switches r1 -> false, r2 -> true!
        eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 180.0, "phys_y": 20.0, "button": 0})).unwrap();
        assert_eq!(eng.handle_rpc_value(&json!({"op": "get_toggle_state", "screen_id": "main", "path": "/r1"})).unwrap(), json!(false));
        assert_eq!(eng.handle_rpc_value(&json!({"op": "get_toggle_state", "screen_id": "main", "path": "/r2"})).unwrap(), json!(true));

        // Slider value = 2 of 5 steps => norm = 0.5 => progress clip_ratio = 0.5
        eng.handle_rpc_value(&json!({"op": "set_slider_value", "screen_id": "main", "path": "/sld", "value": 2.0})).unwrap();
        assert_eq!(eng.handle_rpc_value(&json!({"op": "get_slider_value", "screen_id": "main", "path": "/sld"})).unwrap(), json!(2.0));
        let clip_r = eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/sld/slider_progress").unwrap()).unwrap().sprite.as_ref().unwrap().clip_ratio;
        assert!((clip_r - 0.5).abs() < 1e-5);

        // ScrollView wheel + 1/8px quantization
        eng.handle_rpc_value(&json!({"op": "inject_wheel", "phys_x": 50.0, "phys_y": 150.0, "delta_y": -2.0})).unwrap();
        assert_eq!(eng.handle_rpc_value(&json!({"op": "get_scroll_pos", "screen_id": "main", "path": "/sv"})).unwrap(), json!(20.0));
        eng.handle_rpc_value(&json!({"op": "set_scroll_pos", "screen_id": "main", "path": "/sv", "pos": 10.3})).unwrap();
        let content_y = eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/sv/scrolling_view_port/scrolling_content").unwrap()).unwrap().position[1];
        // trunc(10.3 * 8) / 8 = 82 / 8 = 10.25 => content_y = -10.25!
        assert!((content_y + 10.25).abs() < 1e-5);
    }

    // -------------------------------------------------------------------------
    // 5. Animations: All 32 Easings, Chaining, NetEase Elapsed Retention Quirk
    // -------------------------------------------------------------------------

    #[test]
    fn test_all_32_easings_endpoints_and_monotonic_sanity() {
        for easing in EasingType::ALL {
            let v0 = eval_easing(easing, 10.0, 20.0, 0.0);
            let vm = eval_easing(easing, 10.0, 20.0, 0.5);
            let v1 = eval_easing(easing, 10.0, 20.0, 1.0);
            assert!(v0.is_finite() && vm.is_finite() && v1.is_finite(), "non-finite for {:?}", easing);
            // Exact Bedrock expo quirk: InExpo(0) = 1/1024, OutExpo(1) = 1 - 1/1024
            if !matches!(easing, EasingType::InExpo | EasingType::InOutExpo) {
                assert!((v0 - 10.0).abs() < 1e-3, "start mismatch for {:?}: {}", easing, v0);
            }
            if !matches!(easing, EasingType::OutExpo | EasingType::InOutExpo) {
                assert!((v1 - 20.0).abs() < 1e-3, "end mismatch for {:?}: {}", easing, v1);
            }
        }
        assert_eq!(EasingType::from_str_name("IN_OUT_ELASTIC"), EasingType::InOutElastic);
        assert_eq!(EasingType::from_str_name("unknown_xyz"), EasingType::Linear);
    }

    #[test]
    fn test_netease_property_anim_and_elapsed_retention_quirk() {
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    { "box": { "type": "image", "size": [40, 40], "alpha": 1.0 } }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");
        eng.handle_rpc_value(&json!({
            "op": "register_ui_animations",
            "json_str": r#"{"namespace": "myanim", "fade": {"anim_type": "alpha", "from": 0.0, "to": 1.0, "duration": 0.1, "easing": "linear"}}"#,
            "overwrite": true
        }))
        .unwrap();
        eng.handle_rpc_value(&json!({
            "op": "add_property_anim", "screen_id": "main", "path": "/box", "anim_name": "myanim.fade"
        }))
        .unwrap();
        eng.handle_rpc_value(&json!({
            "op": "play_property_anim", "screen_id": "main", "path": "/box", "anim_name": "fade"
        }))
        .unwrap();

        // Advance 7 frames of 1/60s (~0.116s > 0.1s) -> completes and fires anim_clip_finished!
        let mut finished_count = 0;
        for _ in 0..7 {
            let evs = eng.tick(1.0 / 60.0);
            finished_count += evs.iter().filter(|e| e.kind == "anim_clip_finished").count();
        }
        assert_eq!(finished_count, 1);
        assert!((eng.handle_rpc_value(&json!({"op": "get_alpha", "screen_id": "main", "path": "/box"})).unwrap().as_f64().unwrap() - 1.0).abs() < 1e-4);

        // Verified NetEase Quirk (§4.3): calling `play` without `stop` retains elapsed >= duration
        // so it finishes immediately on the next single 1/60s tick!
        eng.handle_rpc_value(&json!({
            "op": "play_property_anim", "screen_id": "main", "path": "/box", "anim_name": "fade"
        }))
        .unwrap();
        let evs_replay = eng.tick(1.0 / 60.0);
        assert_eq!(evs_replay.iter().filter(|e| e.kind == "anim_clip_finished").count(), 1);

        // Calling `stop` resets elapsed=0 and snaps alpha back to `from` (0.0)!
        eng.handle_rpc_value(&json!({
            "op": "stop_property_anim", "screen_id": "main", "path": "/box", "anim_name": "fade"
        }))
        .unwrap();
        assert!((eng.handle_rpc_value(&json!({"op": "get_alpha", "screen_id": "main", "path": "/box"})).unwrap().as_f64().unwrap() - 0.0).abs() < 1e-4);
    }

    // -------------------------------------------------------------------------
    // 6. Render, originNineSlice swap, explain_pixel, explain_layout, diff_png
    // -------------------------------------------------------------------------

    #[test]
    fn test_origin_nineslice_swap_render_and_explain_pixel() {
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "bg": {
                            "type": "image",
                            "texture": "",
                            "color": [0.2, 0.6, 0.9, 1.0],
                            "keep_ratio": false,
                            "size": [100, 50],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 10]
                        }
                    },
                    {
                        "ns_box": {
                            "type": "image",
                            "texture": "",
                            "color": [1.0, 0.0, 0.0, 1.0],
                            "size": [40, 40],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [120, 10]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");
        // Verify ModSDK originNineSlice swaps (L=2, R=3, T=4, B=5) -> [L=2, T=4, R=3, B=5]!
        eng.handle_rpc_value(&json!({
            "op": "set_image_adaption_type",
            "screen_id": "main",
            "path": "/ns_box",
            "adaption_type": "originNineSlice",
            "nine_slice_data": [2.0, 3.0, 4.0, 5.0]
        }))
        .unwrap();
        let sp = eng.screens.get("main").unwrap().tree.get(eng.screens.get("main").unwrap().tree.get_by_path("/ns_box").unwrap()).unwrap().sprite.as_ref().unwrap();
        assert_eq!(sp.nineslice_size, [2.0, 4.0, 3.0, 5.0]);

        // Render and verify explain_pixel at phys (30, 30) (logical 15, 15 inside /bg [10..110, 10..60])
        let tmp_png = std::env::temp_dir().join("mcui_core_unit_test_render.png");
        let tmp_str = tmp_png.to_string_lossy().into_owned();
        let r = eng
            .handle_rpc_value(&json!({"op": "render_png", "out_path": tmp_str}))
            .unwrap();
        assert_eq!(r["width"], json!(640));
        assert_eq!(r["height"], json!(360));
        assert_eq!(r["sprite_cmds"], json!(2));

        let hits = eng
            .handle_rpc_value(&json!({"op": "explain_pixel", "phys_x": 30, "phys_y": 30}))
            .unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["control_path"], json!("/bg"));

        let layout = eng
            .handle_rpc_value(&json!({"op": "explain_layout", "screen_id": "main", "path": "/bg"}))
            .unwrap();
        assert_eq!(layout["solved_size"], json!([100.0, 50.0]));

        // Self-diff should report 0 mismatch pixels!
        let diff = eng
            .handle_rpc_value(&json!({"op": "diff_png", "ref_png_path": tmp_str}))
            .unwrap();
        assert_eq!(diff["global"]["mismatch_pixels"], json!(0));
        let _ = std::fs::remove_file(&tmp_png);
    }

    #[test]
    fn test_touch_mode_no_hover_modal_blocking_clip_hittest_and_double_press() {
        let ui = r#"{
            "namespace": "test",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "behind_btn": {
                            "type": "button",
                            "size": [100, 100],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "layer": 1
                        }
                    },
                    {
                        "modal_panel": {
                            "type": "input_panel",
                            "modal": true,
                            "size": [100, 100],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "layer": 10,
                            "controls": [
                                {
                                    "clip_box": {
                                        "type": "panel",
                                        "size": [40, 40],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left",
                                        "clips_children": true,
                                        "controls": [
                                            {
                                                "front_btn": {
                                                    "type": "button",
                                                    "size": [80, 40],
                                                    "anchor_from": "top_left",
                                                    "anchor_to": "top_left"
                                                }
                                            }
                                        ]
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");

        // Touch mode emits NO passive hover events
        eng.touch_mode = true;
        let mov = eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 20.0, "phys_y": 20.0})).unwrap();
        assert!(mov["events"].as_array().unwrap().is_empty());

        // Click outside clip_box (logical 60, 20 => phys 120, 40):
        // front_btn is clipped out AND behind_btn is blocked by modal_panel!
        let dn_clipped = eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 120.0, "phys_y": 40.0, "button": 0})).unwrap();
        assert!(dn_clipped["events"].as_array().unwrap().is_empty());

        // Click inside clip_box (logical 20, 20 => phys 40, 40) hits front_btn
        let dn_ok = eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 40.0, "phys_y": 40.0, "button": 0})).unwrap();
        assert_eq!(dn_ok["events"][0]["control_path"], json!("/modal_panel/clip_box/front_btn"));

        // Verify 500ms / 10px double-press state machine
        let mut ic = InputComponent::default();
        assert!(!ic.check_double_press(0, true, 1.0, [10.0, 10.0]));
        assert!(!ic.check_double_press(0, false, 1.05, [10.0, 10.0]));
        assert!(ic.check_double_press(0, true, 1.2, [15.0, 12.0])); // <500ms & <10px!
        assert!(ic.check_double_press(0, false, 1.25, [15.0, 12.0])); // release matches too!
        assert!(!ic.check_double_press(0, true, 2.0, [15.0, 12.0])); // >500ms resets
    }

    #[test]
    fn test_anim_chain_overflow_and_destroy_at_end() {
        let ui = r#"{
            "namespace": "test",
            "step2": {
                "anim_type": "alpha",
                "from": 0.5,
                "to": 1.0,
                "duration": 0.05,
                "destroy_at_end": "ephemeral"
            },
            "step1": {
                "anim_type": "wait",
                "duration": 0.02,
                "next": "@test.step2"
            },
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "ephemeral": {
                            "type": "panel",
                            "size": [20, 20],
                            "anims": ["@test.step1"]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "test.scr");
        assert_eq!(eng.handle_rpc_value(&json!({"op": "has_control", "screen_id": "main", "path": "/ephemeral"})).unwrap(), json!(true));
        // Advance 6 frames (0.10s > 0.02 + 0.05 = 0.07s) -> step1 chains into step2 -> destroy_at_end removes /ephemeral!
        for _ in 0..6 {
            eng.tick(1.0 / 60.0);
        }
        assert_eq!(eng.handle_rpc_value(&json!({"op": "has_control", "screen_id": "main", "path": "/ephemeral"})).unwrap(), json!(false));
    }

    #[test]
    fn test_safe_area_insets_layout_computation() {
        let ui = r##"{
            "namespace": "test",
            "probe": {
                "type": "screen",
                "controls": [
                    {
                        "outer_matrix": {
                            "type": "stack_panel",
                            "orientation": "horizontal",
                            "size": ["100%", "100%"],
                            "controls": [
                                {
                                    "outer_left": {
                                        "type": "panel",
                                        "size": "$left_horizontal_safezone_size",
                                        "bindings": [{ "binding_name": "#safezone_outer_left", "binding_name_override": "#visible" }]
                                    }
                                },
                                {
                                    "inner_matrix": {
                                        "type": "stack_panel",
                                        "orientation": "vertical",
                                        "size": ["fill", "100%"],
                                        "controls": [
                                            {
                                                "outer_top": {
                                                    "type": "panel",
                                                    "size": "$top_vertical_safezone_size",
                                                    "bindings": [{ "binding_name": "#safezone_outer_top", "binding_name_override": "#visible" }]
                                                }
                                            },
                                            {
                                                "safe_panel": {
                                                    "type": "panel",
                                                    "size": ["100%", "fill"]
                                                }
                                            },
                                            {
                                                "outer_bottom": {
                                                    "type": "panel",
                                                    "size": "$bottom_vertical_safezone_size",
                                                    "bindings": [{ "binding_name": "#safezone_outer_bottom", "binding_name_override": "#visible" }]
                                                }
                                            }
                                        ]
                                    }
                                },
                                {
                                    "outer_right": {
                                        "type": "panel",
                                        "size": "$right_horizontal_safezone_size",
                                        "bindings": [{ "binding_name": "#safezone_outer_right", "binding_name_override": "#visible" }]
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"##;
        // 640x360 @ 2x => 320x180 logical; safe insets = [top=10, right=12, bottom=8, left=16]
        let mut eng = UiEngine::new_headless_empty(640, 360, 2.0);
        eng.safe_area_insets = [10.0, 12.0, 8.0, 16.0];
        eng.sync_default_global_bindings();
        eng.registry.load_ui_str(ui).unwrap();
        eng.create_screen("probe", "test.probe", true, false, None).unwrap();

        assert_eq!(
            eng.fast_get_global_position("probe", "/outer_matrix/inner_matrix/safe_panel"),
            Some([16.0, 10.0])
        );
        assert_eq!(
            eng.fast_get_size("probe", "/outer_matrix/inner_matrix/safe_panel"),
            Some([320.0 - 16.0 - 12.0, 180.0 - 10.0 - 8.0])
        );
    }

    #[test]
    fn test_dirty_rect_rasterize_bit_exact() {
        let ui = r#"{
            "namespace": "dirtytest",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "backdrop": {
                            "type": "image",
                            "texture": "",
                            "color": [0.12, 0.14, 0.18, 1.0],
                            "size": ["100%", "100%"],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "layer": 0
                        }
                    },
                    {
                        "static_left": {
                            "type": "image",
                            "texture": "",
                            "color": [0.3, 0.5, 0.7, 1.0],
                            "size": [60, 140],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [8, 20],
                            "layer": 1
                        }
                    },
                    {
                        "clip_host": {
                            "type": "panel",
                            "size": [120, 80],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [100, 30],
                            "clips_children": true,
                            "layer": 2,
                            "controls": [
                                {
                                    "card": {
                                        "type": "image",
                                        "texture": "",
                                        "color": [0.9, 0.2, 0.2, 0.75],
                                        "size": [40, 28],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left",
                                        "offset": [10, 12],
                                        "layer": 1
                                    }
                                },
                                {
                                    "badge": {
                                        "type": "image",
                                        "texture": "",
                                        "color": [0.2, 0.9, 0.3, 0.6],
                                        "size": [24, 16],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left",
                                        "offset": [30, 20],
                                        "layer": 2
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let bg = [16, 18, 20, 255];
        let mut eng = engine_with_ui(ui, "dirtytest.scr");

        // Initial full render
        let m0 = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m0.dirty, 2);
        assert_eq!((m0.rx, m0.ry, m0.rw, m0.rh), (0, 0, 640, 360));

        // Unchanged frame -> dirty=0 immediately
        let m_idle = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m_idle.dirty, 0);
        assert_eq!(m_idle.len, 0);

        let verify_step = |eng: &mut UiEngine, label: &str| {
            let m_dirty = eng.render_rgba_fast(false, bg, false);
            assert_eq!(m_dirty.dirty, 1, "{}: expected partial dirty=1", label);
            assert!(
                (m_dirty.rw as u64) * (m_dirty.rh as u64) * 100 < 640u64 * 360u64 * 70,
                "{}: dirty rect should be < 70% of screen",
                label
            );
            let patch = eng.last_patch_rgba.clone();
            let fb_dirty = eng.last_framebuffer.clone().unwrap();

            let m_full = eng.render_rgba_fast(false, bg, true);
            assert_eq!(m_full.dirty, 2);
            let fb_full = eng.last_framebuffer.clone().unwrap();

            let diff_bytes = fb_dirty
                .pixels
                .iter()
                .zip(fb_full.pixels.iter())
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                diff_bytes, 0,
                "{}: dirty-rect framebuffer must have 0 differing bytes vs force_full",
                label
            );

            // Also verify extracted patch bytes match exact sub-rect of full framebuffer.
            let mut expected_patch = Vec::with_capacity(patch.len());
            let stride = (fb_full.width as usize) * 4;
            let x_off = (m_dirty.rx as usize) * 4;
            let row_bytes = (m_dirty.rw as usize) * 4;
            for y in m_dirty.ry..(m_dirty.ry + m_dirty.rh) {
                let start = (y as usize) * stride + x_off;
                expected_patch.extend_from_slice(&fb_full.pixels[start..start + row_bytes]);
            }
            assert_eq!(
                patch, expected_patch,
                "{}: extracted patch must be bit-exact with full framebuffer sub-rect",
                label
            );
        };

        // 1. Mutate color of semi-transparent /clip_host/card
        eng.handle_rpc_value(&json!({
            "op": "set_sprite_color",
            "screen_id": "main",
            "path": "/clip_host/card",
            "color": [0.1, 0.7, 0.95]
        }))
        .unwrap();
        verify_step(&mut eng, "color mutation");

        // 2. Mutate position of /clip_host/card (overlapping /badge AND crossing clip edge)
        assert!(eng.fast_set_position("main", "/clip_host/card", 92.0, 22.0));
        verify_step(&mut eng, "position mutation");

        // 3. Mutate visibility of /clip_host/badge (hide then re-show)
        assert!(eng.fast_set_visible("main", "/clip_host/badge", false, true));
        verify_step(&mut eng, "hide badge");

        assert!(eng.fast_set_visible("main", "/clip_host/badge", true, true));
        verify_step(&mut eng, "show badge");

        // Also check fast_get_position and fast_get_visible helpers
        assert_eq!(eng.fast_get_position("main", "/clip_host/card"), Some([92.0, 22.0]));
        assert_eq!(eng.fast_get_visible("main", "/clip_host/badge"), Some(true));
    }

    #[test]
    fn test_diff_png_rpc_returns_connected_components() {
        let ui = r#"{
            "namespace": "difftest",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "panel_a": {
                            "type": "image",
                            "texture": "",
                            "color": [0.2, 0.2, 0.2, 1.0],
                            "size": [40, 40],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 10]
                        }
                    },
                    {
                        "panel_b": {
                            "type": "image",
                            "texture": "",
                            "color": [0.2, 0.2, 0.2, 1.0],
                            "size": [40, 40],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [100, 10]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "difftest.scr");
        let tmp_ref = std::env::temp_dir().join("mcui_core_diff_comp_ref.png");
        let tmp_ref_str = tmp_ref.to_string_lossy().into_owned();
        eng.handle_rpc_value(&json!({"op": "render_png", "out_path": tmp_ref_str}))
            .unwrap();

        // Mutate only /panel_b color and re-render via render_rgba_fast
        eng.handle_rpc_value(&json!({
            "op": "set_sprite_color",
            "screen_id": "main",
            "path": "/panel_b",
            "color": [0.9, 0.1, 0.1]
        }))
        .unwrap();
        let meta = eng.render_rgba_fast(false, [0, 0, 0, 255], false);
        assert_eq!(meta.dirty, 1);

        let diff = eng
            .handle_rpc_value(&json!({
                "op": "diff_png",
                "ref_png_path": tmp_ref_str,
                "threshold": 0
            }))
            .unwrap();
        let comps = diff["components"].as_array().expect("components array");
        assert_eq!(comps.len(), 1);
        assert_eq!(comps[0]["x"], json!(200));
        assert_eq!(comps[0]["y"], json!(20));
        assert_eq!(comps[0]["w"], json!(80));
        assert_eq!(comps[0]["h"], json!(80));
        assert_eq!(comps[0]["area"], json!(6400));
        assert_eq!(comps[0]["control_path"], json!("/panel_b"));
        let _ = std::fs::remove_file(&tmp_ref);
    }

    #[test]
    fn test_render_rgba_fast_overlay_backdrop_snapshot_cache() {
        let ui = r#"{
            "namespace": "ovl",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "base_bg": {
                            "type": "image",
                            "texture": "",
                            "color": [0.15, 0.25, 0.35, 1.0],
                            "size": [320, 180],
                            "layer": 4,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "base_card": {
                            "type": "image",
                            "texture": "",
                            "color": [0.8, 0.3, 0.2, 1.0],
                            "size": [100, 80],
                            "layer": 16,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [20, 30]
                        }
                    },
                    {
                        "drawer_scrim": {
                            "type": "image",
                            "texture": "",
                            "color": [0.0, 0.0, 0.0, 1.0],
                            "alpha": 0.0,
                            "visible": false,
                            "size": [320, 180],
                            "layer": 802,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "drawer_box": {
                            "type": "image",
                            "texture": "",
                            "color": [0.22, 0.23, 0.24, 1.0],
                            "visible": false,
                            "size": [120, 180],
                            "layer": 806,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [320, 0]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "ovl.scr");
        let bg = [16, 18, 20, 255];

        let assert_matches_full = |e: &mut UiEngine, label: &str| {
            let actual = e.last_framebuffer.as_ref().unwrap().pixels.clone();
            let (dl, _, _, _) = e.build_current_display_list(false);
            let mut ref_fb = mcui_render::Framebuffer::with_clear_color(e.gui_data.phys_w, e.gui_data.phys_h, bg);
            mcui_render::rasterize_into(&dl, &e.textures, &e.gui_data, &mut ref_fb);
            assert_eq!(actual, ref_fb.pixels, "mismatch at step: {}", label);
        };

        // Frame 0: idle screen without overlays -> full render
        let m0 = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m0.dirty, 2);
        assert_eq!(eng.backdrop_cache_hits, 0);
        assert_matches_full(&mut eng, "frame 0 idle");

        // Open drawer: Frame 1 promotes Frame 0 framebuffer into backdrop snapshot (hit #1!)
        assert!(eng.fast_set_visible("main", "/drawer_scrim", true, false));
        assert!(eng.fast_set_visible("main", "/drawer_box", true, false));
        assert!(eng.fast_set_alpha("main", "/drawer_scrim", 0.2));
        assert!(eng.fast_set_position("main", "/drawer_box", 280.0, 0.0));
        let m1 = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m1.dirty, 2);
        assert_eq!(eng.backdrop_cache_hits, 1);
        assert_matches_full(&mut eng, "drawer frame 1");

        // Frames 2..4: animate scrim alpha & drawer slide -> every frame hits backdrop cache!
        for (idx, (alpha, x)) in [(0.45_f32, 240.0_f32), (0.65, 210.0), (0.70, 200.0)]
            .into_iter()
            .enumerate()
        {
            assert!(eng.fast_set_alpha("main", "/drawer_scrim", alpha));
            assert!(eng.fast_set_position("main", "/drawer_box", x, 0.0));
            let m = eng.render_rgba_fast(false, bg, false);
            assert_eq!(m.dirty, 2);
            assert_eq!(eng.backdrop_cache_hits, (idx as u64) + 2);
            assert_matches_full(&mut eng, &format!("drawer anim {}", idx));
        }

        // Mutate a backdrop (layer < 500) control while overlay is open -> cache misses & rebuilds accurately!
        let hits_before_bg_change = eng.backdrop_cache_hits;
        assert!(eng.fast_set_sprite_color("main", "/base_card", 0.1, 0.9, 0.1));
        assert!(eng.fast_set_alpha("main", "/drawer_scrim", 0.5));
        let m_bg = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m_bg.dirty, 2);
        assert_eq!(eng.backdrop_cache_hits, hits_before_bg_change);
        assert_matches_full(&mut eng, "backdrop mutated under overlay");

        // Next overlay tick hits the newly rebuilt backdrop snapshot!
        assert!(eng.fast_set_alpha("main", "/drawer_scrim", 0.3));
        let m_after = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m_after.dirty, 2);
        assert_eq!(eng.backdrop_cache_hits, hits_before_bg_change + 1);
        assert_matches_full(&mut eng, "next tick after rebuild");

        // Close drawer completely -> zero-rasterization memcpy from backdrop snapshot!
        assert!(eng.fast_set_visible("main", "/drawer_scrim", false, false));
        assert!(eng.fast_set_visible("main", "/drawer_box", false, false));
        let m_close = eng.render_rgba_fast(false, bg, false);
        assert_eq!(m_close.dirty, 2);
        assert_eq!(eng.backdrop_cache_hits, hits_before_bg_change + 2);
        assert_matches_full(&mut eng, "drawer closed");
    }

    #[test]
    fn test_render_rgba_tiles_bit_exact_and_thresholds() {
        let ui = r#"{
            "namespace": "tiletest",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "bg": {
                            "type": "image",
                            "texture": "",
                            "color": [0.12, 0.14, 0.16, 1.0],
                            "keep_ratio": false,
                            "size": [320, 180],
                            "layer": 1,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "card": {
                            "type": "image",
                            "texture": "",
                            "color": [0.85, 0.25, 0.2, 1.0],
                            "keep_ratio": false,
                            "size": [40, 30],
                            "layer": 10,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 10]
                        }
                    },
                    {
                        "bottom_badge": {
                            "type": "image",
                            "texture": "",
                            "color": [0.2, 0.75, 0.35, 1.0],
                            "keep_ratio": false,
                            "size": [30, 18],
                            "layer": 12,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [280, 162]
                        }
                    },
                    {
                        "scrim": {
                            "type": "image",
                            "texture": "",
                            "color": [0.0, 0.0, 0.0, 1.0],
                            "keep_ratio": false,
                            "alpha": 0.5,
                            "visible": false,
                            "size": [320, 180],
                            "layer": 802,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "drawer": {
                            "type": "image",
                            "texture": "",
                            "color": [0.22, 0.23, 0.25, 1.0],
                            "keep_ratio": false,
                            "visible": false,
                            "size": [80, 180],
                            "layer": 806,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [240, 0]
                        }
                    }
                ]
            }
        }"#;
        let bg = [16, 18, 20, 255];
        let mut eng = engine_with_ui(ui, "tiletest.scr");

        let apply_tiles = |canvas: &mut [u8], w: u32, payload: &[u8], expected_count: u32| {
            let n = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
            assert_eq!(n, expected_count);
            let mut off = 4usize;
            for _ in 0..n {
                let tx = u16::from_be_bytes([payload[off], payload[off + 1]]) as usize;
                let ty = u16::from_be_bytes([payload[off + 2], payload[off + 3]]) as usize;
                let tw = u16::from_be_bytes([payload[off + 4], payload[off + 5]]) as usize;
                let th = u16::from_be_bytes([payload[off + 6], payload[off + 7]]) as usize;
                off += 8;
                let row_bytes = tw * 4;
                for row in 0..th {
                    let dst = ((ty + row) * (w as usize) + tx) * 4;
                    canvas[dst..dst + row_bytes].copy_from_slice(&payload[off..off + row_bytes]);
                    off += row_bytes;
                }
            }
            assert_eq!(off, payload.len());
        };

        // 1. Initial frame -> mode=2 (full frame)
        let m0 = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m0.mode, 2);
        assert_eq!(m0.tile_count, 0);
        assert_eq!((m0.width, m0.height), (640, 360));
        assert_eq!(m0.len, 640 * 360 * 4);
        let mut canvas = unsafe { std::slice::from_raw_parts(m0.ptr, m0.len) }.to_vec();

        // 2. Unchanged frame -> mode=0 (0 bytes)
        let m_idle = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m_idle.mode, 0);
        assert_eq!(m_idle.tile_count, 0);
        assert_eq!(m_idle.len, 0);
        assert!(m_idle.ptr.is_null());

        // 3. Small mutation (including bottom edge non-64-aligned tile y=320..360 -> th=40) -> mode=3
        assert!(eng.fast_set_position("main", "/card", 60.0, 24.0));
        assert!(eng.fast_set_sprite_color("main", "/bottom_badge", 0.95, 0.8, 0.1));
        let m1 = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m1.mode, 3);
        assert!(m1.tile_count >= 2);
        assert!(m1.len < 640 * 360 * 4);
        let payload1 = unsafe { std::slice::from_raw_parts(m1.ptr, m1.len) }.to_vec();
        apply_tiles(&mut canvas, m1.width, &payload1, m1.tile_count);

        let ref1 = eng.render_rgba_fast(false, bg, true);
        let ref1_bytes = unsafe { std::slice::from_raw_parts(ref1.ptr, ref1.len) }.to_vec();
        assert_eq!(canvas, ref1_bytes, "mode=3 tile apply must be bit-exact vs force_full");

        // 4. Overlay scrim + drawer slide -> exercises backdrop snapshot cache AND emits mode=3 tiles!
        let hits_before = eng.backdrop_cache_hits;
        assert!(eng.fast_set_visible("main", "/scrim", true, false));
        assert!(eng.fast_set_visible("main", "/drawer", true, false));
        assert!(eng.fast_set_position("main", "/drawer", 280.0, 0.0));
        // Frame with full-screen scrim appearing changes 100% of pixels -> mode=2 full frame
        let m_open = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m_open.mode, 2);
        canvas = unsafe { std::slice::from_raw_parts(m_open.ptr, m_open.len) }.to_vec();

        // Next drawer slide tick at constant scrim alpha: hits backdrop snapshot cache AND
        // only the drawer strip changes -> mode=3 tile-diff with small payload!
        assert!(eng.fast_set_position("main", "/drawer", 240.0, 0.0));
        let m_drw2 = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m_drw2.mode, 3);
        assert!(m_drw2.len < (640 * 360 * 4) / 2);
        assert!(eng.backdrop_cache_hits > hits_before, "backdrop snapshot cache must stay active");
        let payload_d2 = unsafe { std::slice::from_raw_parts(m_drw2.ptr, m_drw2.len) }.to_vec();
        apply_tiles(&mut canvas, m_drw2.width, &payload_d2, m_drw2.tile_count);

        let ref_drw2 = eng.render_rgba_fast(false, bg, true);
        let ref_drw2_bytes = unsafe { std::slice::from_raw_parts(ref_drw2.ptr, ref_drw2.len) }.to_vec();
        assert_eq!(canvas, ref_drw2_bytes, "overlay drawer tile apply must be bit-exact");

        // Close overlay so step 5 tests >75% fallback cleanly on base layer
        assert!(eng.fast_set_visible("main", "/scrim", false, false));
        assert!(eng.fast_set_visible("main", "/drawer", false, false));
        let m_close = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m_close.mode, 2);

        // 5. >75% screen pixel change (change full-screen /bg color) -> falls back to mode=2!
        assert!(eng.fast_set_sprite_color("main", "/bg", 0.4, 0.5, 0.6));
        let m_big = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m_big.mode, 2);
        assert_eq!(m_big.tile_count, 0);
        assert_eq!(m_big.len, 640 * 360 * 4);
        canvas = unsafe { std::slice::from_raw_parts(m_big.ptr, m_big.len) }.to_vec();

        // 6. force_full=true -> always mode=2 even when unchanged
        let m_force = eng.render_rgba_tiles(false, bg, true);
        assert_eq!(m_force.mode, 2);
        assert_eq!(m_force.len, 640 * 360 * 4);
        assert_eq!(canvas, unsafe { std::slice::from_raw_parts(m_force.ptr, m_force.len) });

        // 7. Resize clears last_sent_rgba -> mode=2 at new dimensions
        eng.handle_rpc_value(&json!({
            "op": "set_viewport", "phys_width": 320, "phys_height": 180, "gui_scale": 1.0
        }))
        .unwrap();
        assert!(eng.last_sent_rgba.is_empty());
        let m_res = eng.render_rgba_tiles(false, bg, false);
        assert_eq!(m_res.mode, 2);
        assert_eq!((m_res.width, m_res.height, m_res.len), (320, 180, 320 * 180 * 4));
    }

    #[test]
    fn test_invisible_slider_sensor_preserves_hidden_children_and_emits_events() {
        let ui = r#"{
            "namespace": "slidertest",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "cont_sensor": {
                            "type": "slider",
                            "slider_name": "cont_sensor",
                            "size": [100, 16],
                            "offset": [20, 20],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "slider_steps": 1,
                            "controls": [
                                {
                                    "slider_box": {
                                        "type": "slider_box",
                                        "size": [16, 16],
                                        "visible": false,
                                        "controls": [
                                            { "default": { "type": "image", "texture": "", "color": [1.0, 0.0, 0.0, 1.0], "size": [16, 16] } },
                                            { "hover": { "type": "image", "texture": "", "color": [0.0, 1.0, 0.0, 1.0], "size": [16, 16] } },
                                            { "indent": { "type": "image", "texture": "", "color": [0.0, 0.0, 1.0, 1.0], "size": [16, 16] } },
                                            { "locked": { "type": "image", "texture": "", "color": [0.5, 0.5, 0.5, 1.0], "size": [16, 16] } }
                                        ]
                                    }
                                },
                                {
                                    "slider_bar_default": {
                                        "type": "panel",
                                        "size": ["100%", 6],
                                        "controls": [
                                            { "slider_background": { "type": "image", "texture": "", "color": [0.3, 0.3, 0.3, 1.0], "size": ["100%", 6], "visible": false } },
                                            { "slider_progress": { "type": "image", "texture": "", "color": [0.2, 0.8, 0.2, 1.0], "size": ["100%", 6], "clip_direction": "left", "visible": false } }
                                        ]
                                    }
                                },
                                {
                                    "slider_bar_hover": {
                                        "type": "panel",
                                        "size": ["100%", 6],
                                        "visible": false,
                                        "controls": [
                                            { "slider_background_hover": { "type": "image", "texture": "", "color": [0.4, 0.4, 0.4, 1.0], "size": ["100%", 6], "visible": false } },
                                            { "slider_progress_hover": { "type": "image", "texture": "", "color": [0.3, 0.9, 0.3, 1.0], "size": ["100%", 6], "clip_direction": "left", "visible": false } }
                                        ]
                                    }
                                }
                            ]
                        }
                    },
                    {
                        "step_sensor": {
                            "type": "slider",
                            "slider_name": "step_sensor",
                            "size": [100, 16],
                            "offset": [20, 60],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "slider_steps": 5,
                            "controls": [
                                {
                                    "slider_box": {
                                        "type": "slider_box",
                                        "size": [12, 16],
                                        "visible": false
                                    }
                                },
                                {
                                    "slider_bar_default": {
                                        "type": "panel",
                                        "size": ["100%", 6],
                                        "visible": false,
                                        "controls": [
                                            { "slider_progress": { "type": "image", "texture": "", "color": [0.9, 0.2, 0.2, 1.0], "size": ["100%", 6], "visible": false } }
                                        ]
                                    }
                                },
                                {
                                    "slider_bar_hover": {
                                        "type": "panel",
                                        "size": ["100%", 6],
                                        "visible": false,
                                        "controls": [
                                            { "slider_progress_hover": { "type": "image", "texture": "", "color": [0.9, 0.5, 0.2, 1.0], "size": ["100%", 6], "visible": false } }
                                        ]
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "slidertest.scr");

        let assert_hidden = |eng: &UiEngine, stage: &str| {
            let tree = &eng.screens.get("main").unwrap().tree;
            for p in [
                "/cont_sensor/slider_box",
                "/cont_sensor/slider_bar_default/slider_background",
                "/cont_sensor/slider_bar_default/slider_progress",
                "/cont_sensor/slider_bar_hover/slider_background_hover",
                "/cont_sensor/slider_bar_hover/slider_progress_hover",
                "/step_sensor/slider_box",
                "/step_sensor/slider_bar_default",
                "/step_sensor/slider_bar_default/slider_progress",
                "/step_sensor/slider_bar_hover",
                "/step_sensor/slider_bar_hover/slider_progress_hover",
            ] {
                let id = tree.get_by_path(p).unwrap_or_else(|| panic!("missing {}", p));
                let c = tree.get(id).unwrap();
                assert!(!c.visible_self, "{}: {} visible_self flipped to true!", stage, p);
                assert!(
                    !c.is_effectively_visible(),
                    "{}: {} became effectively visible!",
                    stage,
                    p
                );
            }
            // slider_box children must also remain effectively invisible
            let box_def = tree.get_by_path("/cont_sensor/slider_box/default").unwrap();
            assert!(!tree.get(box_def).unwrap().is_effectively_visible(), "{}: slider_box/default visible!", stage);
        };

        assert_hidden(&eng, "initial");

        // 1. Continuous sensor (logical x in [20..120], y in [20..36]; phys @ 2x: x in [40..240], y in [40..72])
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 80.0, "phys_y": 56.0})).unwrap();
        assert_hidden(&eng, "cont hover_in");

        // mouse_down at logical x=40: real Bedrock 0x6f4501c sets mDragging=true WITHOUT emitting SliderChanged!
        let dn = eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 80.0, "phys_y": 56.0, "button": 0})).unwrap();
        assert_eq!(dn["events"], json!([]));
        assert_hidden(&eng, "cont mouse_down");

        // drag to logical x=95 (>1px main axis) => norm = 0.75
        let mv = eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 190.0, "phys_y": 56.0})).unwrap();
        assert_eq!(mv["events"][0]["kind"], json!("slider_changed"));
        assert!((mv["events"][0]["payload"]["value"].as_f64().unwrap() - 0.75).abs() < 1e-4);
        assert_hidden(&eng, "cont drag");

        // mouse_up at logical x=110 => norm = 0.90
        let up = eng.handle_rpc_value(&json!({"op": "inject_pointer_up", "phys_x": 220.0, "phys_y": 56.0, "button": 0})).unwrap();
        assert_eq!(up["events"][0]["kind"], json!("slider_finished"));
        assert!((up["events"][0]["payload"]["value"].as_f64().unwrap() - 0.9).abs() < 1e-4);
        assert_hidden(&eng, "cont mouse_up");

        // SetSliderValue via fast helper + RPC
        assert!(eng.fast_set_slider_value("main", "/cont_sensor", 0.35));
        assert!((eng.fast_get_slider_value("main", "/cont_sensor").unwrap() - 0.35).abs() < 1e-5);
        assert_hidden(&eng, "cont SetSliderValue");

        // 2. Stepped sensor (5 steps => indices 0..=4; logical x in [20..120], y in [60..76]; phys y=136)
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 90.0, "phys_y": 136.0})).unwrap();
        assert_hidden(&eng, "step hover_in");

        // mouse_down at logical x=45: no premature SliderChanged on mouse_down
        let s_dn = eng.handle_rpc_value(&json!({"op": "inject_pointer_down", "phys_x": 90.0, "phys_y": 136.0, "button": 0})).unwrap();
        assert_eq!(s_dn["events"], json!([]));
        assert_hidden(&eng, "step mouse_down");

        // drag to logical x=95 => norm=0.75 => step 3
        let s_mv = eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 190.0, "phys_y": 136.0})).unwrap();
        assert_eq!(s_mv["events"][0]["kind"], json!("slider_changed"));
        assert_eq!(s_mv["events"][0]["payload"]["value"], json!(3.0));
        assert_hidden(&eng, "step drag");

        // mouse_up at logical x=120 => norm=1.0 => step 4
        let s_up = eng.handle_rpc_value(&json!({"op": "inject_pointer_up", "phys_x": 240.0, "phys_y": 136.0, "button": 0})).unwrap();
        assert_eq!(s_up["events"][0]["kind"], json!("slider_finished"));
        assert_eq!(s_up["events"][0]["payload"]["value"], json!(4.0));
        assert_hidden(&eng, "step mouse_up");

        // Hover leave + SetSliderValue
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 0.0, "phys_y": 0.0})).unwrap();
        assert!(eng.fast_set_slider_value("main", "/step_sensor", 2.0));
        assert_eq!(eng.fast_get_slider_value("main", "/step_sensor"), Some(2.0));
        assert_hidden(&eng, "step hover_out + SetSliderValue");

        // Rendering the screen with only invisible slider sensors must produce 0 non-bg pixels!
        let bg = [11u8, 22, 33, 255];
        let meta = eng.render_rgba_fast(false, bg, true);
        let pixels = unsafe { std::slice::from_raw_parts(meta.ptr, meta.len) };
        assert!(
            pixels.chunks_exact(4).all(|px| px == bg),
            "invisible slider sensors must render 0 visible pixels"
        );
    }

    #[test]
    fn test_vanilla_toast_screen_snackbar_and_popup_rendering() {
        let data_root = std::path::Path::new(
            r"D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data",
        );
        if !data_root.is_dir() {
            return;
        }

        let cfg = EngineConfig {
            game_data_root: Some(data_root.to_string_lossy().into_owned()),
            phys_width: 1280,
            phys_height: 720,
            gui_scale: Some(2.0),
            ..EngineConfig::default()
        };
        let mut eng = UiEngine::new(cfg).expect("init engine with vanilla packs");

        // Verify `textures/ui/White` resolves to exact-case `vanilla_base/textures/ui/White.png` (2x2)
        // with its `White.json` sidecar instead of NTFS-colliding with `vanilla/textures/ui/white.png`.
        let white_res = eng
            .packs
            .resolve_texture("textures/ui/White")
            .expect("resolve textures/ui/White");
        assert_eq!(
            white_res.image_path.file_name().and_then(|s| s.to_str()),
            Some("White.png")
        );
        assert!(white_res.sidecar.is_some());

        let probe_ui = r#"{
            "namespace": "toast_probe",
            "snackbar_scr": {
                "type": "screen",
                "controls": [
                    {
                        "sb@toast_screen.snackbar": {
                            "$offset_anims": [],
                            "$alpha_anims": [],
                            "$background_alpha_anims": [],
                            "anchor_from": "bottom_middle",
                            "anchor_to": "bottom_middle",
                            "offset": [0, -24]
                        }
                    }
                ]
            },
            "popup_scr": {
                "type": "screen",
                "controls": [
                    {
                        "pp@toast_screen.popup": {
                            "$popup_size": [160, 26],
                            "$offset_anims": [],
                            "$alpha_anims": [],
                            "$toast_anchor_from": "top_middle",
                            "$toast_anchor_to": "top_middle",
                            "$toast_offset": [0, 10]
                        }
                    }
                ]
            }
        }"#;
        eng.registry.load_ui_str(probe_ui).expect("load toast probe ui");
        eng.global_bindings
            .insert("#toast_title".to_string(), json!("Copied to clipboard!"));
        eng.global_bindings
            .insert("#toast_subtitle".to_string(), json!("Achievement unlocked"));
        eng.global_bindings
            .insert("#toast_subtitle_visible".to_string(), json!(true));
        eng.global_bindings
            .insert("#text_padding_visible".to_string(), json!(false));
        eng.global_bindings
            .insert("#button_visible".to_string(), json!(false));
        eng.global_bindings
            .insert("#is_achievement".to_string(), json!(false));
        eng.global_bindings
            .insert("#toast_font_type".to_string(), json!("smooth"));

        let bg = [20u8, 20, 20, 255];

        // 1. Instantiate and render `toast_screen.snackbar`
        eng.create_screen("sb", "toast_probe.snackbar_scr", false, true, None)
            .expect("create snackbar screen");
        let sb_bg_sz = eng
            .fast_get_size("sb", "/sb/body/background")
            .expect("snackbar background size");
        assert!(sb_bg_sz[0] > 50.0 && (sb_bg_sz[1] - 12.0).abs() < 1e-4);

        let m_sb = eng.render_rgba_fast(false, bg, true);
        let px_sb = unsafe { std::slice::from_raw_parts(m_sb.ptr, m_sb.len) };
        let mut charcoal_px = 0usize;
        let mut shadow_px = 0usize;
        let mut glyph_px = 0usize;
        for px in px_sb.chunks_exact(4) {
            if px == [31, 31, 31, 255] {
                charcoal_px += 1;
            } else if px == [0, 0, 0, 255] {
                shadow_px += 1;
            } else if px[0] > 35 && px[1] > 35 && px[2] > 35 {
                glyph_px += 1;
            }
        }
        assert!(
            charcoal_px > 2500,
            "snackbar charcoal [31,31,31] background must fill interior, got {} px",
            charcoal_px
        );
        assert!(
            shadow_px >= 600,
            "snackbar bottom+right [0,0,0] drop shadow must render, got {} px",
            shadow_px
        );
        assert!(
            glyph_px >= 400,
            "snackbar antialiased white title text glyphs must render, got {} px",
            glyph_px
        );

        // 2. Instantiate and render `toast_screen.popup`
        eng.remove_screen("sb");
        eng.create_screen("pp", "toast_probe.popup_scr", false, true, None)
            .expect("create popup screen");
        assert_eq!(eng.fast_get_size("pp", "/pp"), Some([160.0, 26.0]));

        let m_pp = eng.render_rgba_fast(false, bg, true);
        let px_pp = unsafe { std::slice::from_raw_parts(m_pp.ptr, m_pp.len) };
        let mut pp_fill_px = 0usize;
        let mut pp_border_px = 0usize;
        let mut pp_white_px = 0usize;
        for px in px_pp.chunks_exact(4) {
            if px == [33, 33, 33, 255] {
                pp_fill_px += 1;
            } else if px == [85, 85, 85, 255] {
                pp_border_px += 1;
            } else if px == [255, 255, 255, 255] {
                pp_white_px += 1;
            }
        }
        assert!(pp_fill_px > 10_000, "popup greyBorder fill pixels: {}", pp_fill_px);
        assert!(pp_border_px > 2_000, "popup greyBorder bevel pixels: {}", pp_border_px);
        assert!(pp_white_px > 200, "popup title white text pixels: {}", pp_white_px);
    }

    #[test]
    fn test_incremental_update_screen_2500_nodes_parity_and_perf() {
        use std::time::Instant;

        // Build a realistic 2,500-node 1920x1080 (@3x => logical 640x360) OreUI-like screen:
        // - `page_cache`: non-stack absolute container holding `tab_a` (900 nodes, visible)
        //   and `tab_b` (900 nodes, hidden)
        // - `sidebar_stack`: StackPanel (200 nodes) to verify stack visibility STILL triggers layout
        // - `veil` (layer 799) + `drawer` (layer 800, 100 nodes)
        // - `header` (~400 nodes)
        let mut eng = UiEngine::new_headless_empty(1920, 1080, 3.0);
        let ui = r#"{
            "namespace": "bench",
            "card": {
                "type": "panel",
                "size": [120, 24],
                "anchor_from": "top_left",
                "anchor_to": "top_left",
                "controls": [
                    { "bg": { "type": "image", "texture": "", "color": [0.18, 0.2, 0.24, 1.0], "keep_ratio": false, "size": ["100%", "100%"], "anchor_from": "top_left", "anchor_to": "top_left" } },
                    { "accent": { "type": "image", "texture": "", "color": [0.3, 0.7, 0.4, 1.0], "keep_ratio": false, "size": [4, "100%"], "anchor_from": "top_left", "anchor_to": "top_left" } },
                    { "icon": { "type": "image", "texture": "", "color": [0.9, 0.9, 0.9, 1.0], "keep_ratio": false, "size": [12, 12], "offset": [8, 6], "anchor_from": "top_left", "anchor_to": "top_left" } },
                    { "lbl": { "type": "label", "text": "Item", "size": [80, 12], "offset": [24, 6], "anchor_from": "top_left", "anchor_to": "top_left" } }
                ]
            },
            "scr": {
                "type": "screen",
                "controls": [
                    { "tmpl@bench.card": { "visible": false } },
                    { "header": { "type": "panel", "size": [640, 32], "anchor_from": "top_left", "anchor_to": "top_left" } },
                    {
                        "page_cache": {
                            "type": "panel",
                            "size": [520, 328],
                            "offset": [120, 32],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                { "tab_a": { "type": "panel", "size": ["100%", "100%"], "visible": true, "anchor_from": "top_left", "anchor_to": "top_left" } },
                                { "tab_b": { "type": "panel", "size": ["100%", "100%"], "visible": false, "anchor_from": "top_left", "anchor_to": "top_left" } }
                            ]
                        }
                    },
                    {
                        "sidebar_stack": {
                            "type": "stack_panel",
                            "orientation": "vertical",
                            "size": [120, 328],
                            "offset": [0, 32],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    { "veil": { "type": "image", "texture": "", "color": [0.0, 0.0, 0.0, 1.0], "alpha": 0.4, "keep_ratio": false, "size": [640, 360], "layer": 799, "anchor_from": "top_left", "anchor_to": "top_left" } },
                    { "drawer": { "type": "panel", "size": [180, 360], "offset": [460, 0], "layer": 800, "anchor_from": "top_left", "anchor_to": "top_left" } }
                ]
            }
        }"#;
        eng.registry.load_ui_str(ui).expect("load bench ui");
        eng.create_screen("main", "bench.scr", false, true, None)
            .expect("create bench screen");

        // Clone cards to reach ~2,510 live controls (each card = 5 nodes):
        // 180 cards in tab_a (900), 180 in tab_b (900), 40 in sidebar_stack (200),
        // 20 in drawer (100), 80 in header (400) => 500 cards * 5 + 12 = 2,512 nodes!
        for i in 0..180 {
            let name = format!("c{}", i);
            assert!(eng.fast_clone_control("main", "/tmpl", "/page_cache/tab_a", &name, false, false));
            let p = format!("/page_cache/tab_a/{}", name);
            eng.fast_set_visible("main", &p, true, false);
            eng.fast_set_position("main", &p, ((i % 4) * 126) as f32, ((i / 4) * 28) as f32);
        }
        for i in 0..180 {
            let name = format!("c{}", i);
            assert!(eng.fast_clone_control("main", "/tmpl", "/page_cache/tab_b", &name, false, false));
            let p = format!("/page_cache/tab_b/{}", name);
            eng.fast_set_visible("main", &p, true, false);
            eng.fast_set_position("main", &p, ((i % 4) * 126) as f32, ((i / 4) * 28) as f32);
        }
        for i in 0..40 {
            let name = format!("s{}", i);
            assert!(eng.fast_clone_control("main", "/tmpl", "/sidebar_stack", &name, false, false));
            let p = format!("/sidebar_stack/{}", name);
            eng.fast_set_visible("main", &p, true, false);
        }
        for i in 0..20 {
            let name = format!("d{}", i);
            assert!(eng.fast_clone_control("main", "/tmpl", "/drawer", &name, false, false));
            let p = format!("/drawer/{}", name);
            eng.fast_set_visible("main", &p, true, false);
            eng.fast_set_position("main", &p, 10.0, (i * 28) as f32);
        }
        for i in 0..80 {
            let name = format!("h{}", i);
            assert!(eng.fast_clone_control("main", "/tmpl", "/header", &name, false, false));
            let p = format!("/header/{}", name);
            eng.fast_set_visible("main", &p, true, false);
            eng.fast_set_position("main", &p, ((i % 8) * 78) as f32, 4.0);
        }
        eng.fast_update_screen("main", true);

        let total_nodes = eng
            .screens
            .get("main")
            .unwrap()
            .tree
            .dfs_preorder(eng.screens.get("main").unwrap().tree.root)
            .len();
        assert!(total_nodes >= 2500, "expected >= 2500 nodes, got {}", total_nodes);

        // Helper: snapshot EVERY node's geometry + visibility for bit-exact parity vs full relayout!
        let snapshot_tree = |engine: &UiEngine| -> Vec<(usize, [f32; 2], [f32; 2], [f32; 2], bool, bool, f32)> {
            let tree = &engine.screens.get("main").unwrap().tree;
            tree.dfs_preorder(tree.root)
                .into_iter()
                .map(|id| {
                    let c = tree.get(id).unwrap();
                    (id.0, c.position, c.size, c.cached_global_pos, c.visible_self, c.visible_tree, c.alpha)
                })
                .collect()
        };

        let force_full_relayout = |engine: &mut UiEngine| {
            let rs = [engine.gui_data.logical_w, engine.gui_data.logical_h];
            let scr = engine.screens.get_mut("main").unwrap();
            process_layout(&mut scr.tree, rs, engine.font_engine.as_ref(), false);
        };

        // (a) Single-node SetPosition (Drawer slide animation) + UpdateScreen(True)
        let pos_iters = 100usize;
        let t0 = Instant::now();
        for i in 0..pos_iters {
            let x = 460.0 + ((i % 20) as f32) * 4.5;
            assert!(eng.fast_set_position("main", "/drawer", x, 0.0));
            assert!(eng.fast_update_screen("main", true));
        }
        let pos_avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / (pos_iters as f64);
        let inc_after_pos = snapshot_tree(&eng);
        force_full_relayout(&mut eng);
        let full_after_pos = snapshot_tree(&eng);
        assert_eq!(inc_after_pos, full_after_pos, "SetPosition incremental != full relayout!");

        // (b) Single-node SetAlpha (Veil fade animation) + UpdateScreen(True)
        let alpha_iters = 100usize;
        let t1 = Instant::now();
        for i in 0..alpha_iters {
            let a = (i as f32) / (alpha_iters as f32);
            assert!(eng.fast_set_alpha("main", "/veil", a));
            assert!(eng.fast_update_screen("main", true));
        }
        let alpha_avg_ms = t1.elapsed().as_secs_f64() * 1000.0 / (alpha_iters as f64);
        let inc_after_alpha = snapshot_tree(&eng);
        force_full_relayout(&mut eng);
        let full_after_alpha = snapshot_tree(&eng);
        assert_eq!(inc_after_alpha, full_after_alpha, "SetAlpha incremental != full relayout!");

        // (c) Warm Tab switch (SetVisible(False, True) + SetVisible(True, True) on two 900-node panels)
        let tab_iters = 50usize;
        let t2 = Instant::now();
        for i in 0..tab_iters {
            let show_a = (i % 2) == 1;
            assert!(eng.fast_set_visible("main", "/page_cache/tab_a", show_a, true));
            assert!(eng.fast_set_visible("main", "/page_cache/tab_b", !show_a, true));
        }
        let tab_avg_ms = t2.elapsed().as_secs_f64() * 1000.0 / (tab_iters as f64);
        let inc_after_tab = snapshot_tree(&eng);
        force_full_relayout(&mut eng);
        let full_after_tab = snapshot_tree(&eng);
        assert_eq!(inc_after_tab, full_after_tab, "Warm Tab SetVisible incremental != full relayout!");

        // (d) StackPanel child visibility toggle MUST still recompute sibling positions!
        let s1_y_before = eng.fast_get_global_position("main", "/sidebar_stack/s1").unwrap()[1];
        assert!(eng.fast_set_visible("main", "/sidebar_stack/s0", false, true));
        let s1_y_after = eng.fast_get_global_position("main", "/sidebar_stack/s1").unwrap()[1];
        assert!(
            (s1_y_before - s1_y_after - 24.0).abs() < 1e-4,
            "StackPanel sibling must shift up by 24px when s0 hidden: before={} after={}",
            s1_y_before,
            s1_y_after
        );
        let inc_after_stack = snapshot_tree(&eng);
        force_full_relayout(&mut eng);
        let full_after_stack = snapshot_tree(&eng);
        assert_eq!(inc_after_stack, full_after_stack, "StackPanel SetVisible != full relayout!");

        // (e) DisplayList export timing on 2,512-node 1920x1080 screen
        let _warmup = eng.export_display_list(false, false).len();
        let exp_iters = 50usize;
        let t3 = Instant::now();
        let mut last_bytes = 0usize;
        for _ in 0..exp_iters {
            last_bytes = eng.export_display_list(false, false).len();
        }
        let exp_avg_ms = t3.elapsed().as_secs_f64() * 1000.0 / (exp_iters as f64);
        let (hdr, _) = mcui_render::decode_mudl_buffer(&eng.last_mudl_buf).unwrap();
        assert!(
            hdr.quad_count > 100
                && last_bytes == mcui_render::MUDL_HEADER_BYTES + (hdr.quad_count as usize) * 48
        );

        eprintln!(
            "[2500-node 1920x1080 bench] nodes={} quads={} mudl_bytes={} | pos={:.4}ms alpha={:.4}ms warm_tab={:.4}ms export={:.4}ms",
            total_nodes, hdr.quad_count, last_bytes, pos_avg_ms, alpha_avg_ms, tab_avg_ms, exp_avg_ms
        );

        #[cfg(not(debug_assertions))]
        {
            assert!(pos_avg_ms < 0.3, "SetPosition update_screen too slow: {:.4}ms", pos_avg_ms);
            assert!(alpha_avg_ms < 0.3, "SetAlpha update_screen too slow: {:.4}ms", alpha_avg_ms);
            assert!(tab_avg_ms < 0.3, "Warm Tab SetVisible too slow: {:.4}ms", tab_avg_ms);
            assert!(exp_avg_ms < 0.5, "export_display_list too slow: {:.4}ms", exp_avg_ms);
        }
    }

    #[test]
    fn test_engine_mudl_parity_with_real_fonts_ascii_cjk_and_shadow() {
        let data_root = std::path::Path::new(
            r"D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data",
        );
        if !data_root.is_dir() {
            return;
        }

        let cfg = EngineConfig {
            game_data_root: Some(data_root.to_string_lossy().into_owned()),
            phys_width: 640,
            phys_height: 360,
            gui_scale: Some(2.0),
            locale: "zh_CN".to_string(),
            ..EngineConfig::default()
        };
        let mut eng = UiEngine::new(cfg).expect("init engine with real fonts");

        let ui = r#"{
            "namespace": "mudl_parity",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "bg": {
                            "type": "image",
                            "texture": "textures/ui/White",
                            "color": [0.15, 0.18, 0.22, 1.0],
                            "keep_ratio": false,
                            "size": [320, 180],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "card": {
                            "type": "image",
                            "texture": "textures/ui/greyBorder",
                            "size": [220, 100],
                            "offset": [20, 20],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "gray_card": {
                            "type": "image",
                            "texture": "textures/ui/greyBorder",
                            "grayscale": true,
                            "size": [60, 40],
                            "offset": [250, 20],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "clip_bar": {
                            "type": "image",
                            "texture": "textures/ui/White",
                            "color": [0.2, 0.85, 0.35, 1.0],
                            "keep_ratio": false,
                            "clip_direction": "left",
                            "clip_ratio": 0.4,
                            "size": [180, 10],
                            "offset": [40, 130],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "clip_panel": {
                            "type": "panel",
                            "size": [190, 70],
                            "offset": [30, 35],
                            "clips_children": true,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                {
                                    "title": {
                                        "type": "label",
                                        "text": "Hello OreUI 200FPS!",
                                        "font_type": "smooth",
                                        "color": [1.0, 1.0, 1.0, 1.0],
                                        "shadow": true,
                                        "size": [180, 18],
                                        "offset": [4, 4],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left"
                                    }
                                },
                                {
                                    "cjk_lbl": {
                                        "type": "label",
                                        "text": "中文渲染对齐验证 12345",
                                        "font_type": "smooth",
                                        "color": [0.95, 0.85, 0.35, 1.0],
                                        "shadow": true,
                                        "size": [220, 20],
                                        "offset": [4, 28],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left"
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"#;
        eng.registry.load_ui_str(ui).expect("load parity ui");
        eng.create_screen("main", "mudl_parity.scr", false, true, None)
            .expect("create parity screen");

        let bg = [12u8, 14, 18, 255];
        let fast_meta = eng.render_rgba_fast(false, bg, true);
        let ref_pixels =
            unsafe { std::slice::from_raw_parts(fast_meta.ptr, fast_meta.len) }.to_vec();

        let mudl_bytes = eng.export_display_list(false, false).to_vec();
        let (hdr, quads) = mcui_render::decode_mudl_buffer(&mudl_bytes).expect("decode MUDL");
        assert_eq!(hdr.version, mcui_render::MUDL_VERSION);
        assert!(hdr.glyph_atlas_gen > 0, "expected real glyphs packed into glyph atlas");
        assert!(hdr.static_atlas_gen > 0, "expected small greyBorder packed into StaticAtlas");
        assert!(quads.iter().any(|q| q.tex_id == mcui_render::TEX_ID_GLYPH_ATLAS));
        assert!(quads.iter().any(|q| q.tex_id == mcui_render::TEX_ID_STATIC_ATLAS));

        let mudl_fb = mcui_render::rasterize_mudl_reference(
            &mudl_bytes,
            |tid| eng.get_texture_rgba(tid as u32).map(|(w, h, _, px)| (w, h, px)),
            bg,
        )
        .expect("rasterize MUDL");

        let mut max_delta = 0i32;
        let mut mismatch_gt1 = 0usize;
        for (a, b) in mudl_fb.pixels.iter().zip(ref_pixels.iter()) {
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
            "Real font (ASCII+CJK+shadow) + 9-slice + clip + scissor MUDL parity mismatch (>1 LSB): {} channels, max_delta={}",
            mismatch_gt1, max_delta
        );
    }

    #[test]
    fn test_resize_preserves_textures_atlases_and_updates_layout() {
        let mut eng = UiEngine::new_headless_empty(640, 360, 2.0);
        // Seed a small 16x16 texture into TextureStore & TextureCache
        let mut px = vec![0u8; 16 * 16 * 4];
        for y in 0..16u32 {
            for x in 0..16u32 {
                let idx = ((y * 16 + x) * 4) as usize;
                px[idx..idx + 4].copy_from_slice(&[(x * 15) as u8, (y * 15) as u8, 200, 255]);
            }
        }
        let img = mcui_render::TextureImage::new(16, 16, px, "textures/ui/resize_icon").unwrap();
        let tid = eng
            .textures
            .insert_with_key("textures/ui/resize_icon", img);
        eng.texture_cache.insert_prewarmed(
            "textures/ui/resize_icon".to_string(),
            crate::render_bridge::CachedTextureEntry {
                texture_id: tid,
                sidecar: None,
                dims: [16, 16],
            },
        );

        let ui = r#"{
            "namespace": "rsz",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "full_bg": {
                            "type": "panel",
                            "size": ["100%", "100%"],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                {
                                    "icon": {
                                        "type": "image",
                                        "texture": "textures/ui/resize_icon",
                                        "size": [16, 16],
                                        "anchor_from": "bottom_right",
                                        "anchor_to": "bottom_right",
                                        "offset": [-4, -4]
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"#;
        eng.registry.load_ui_str(ui).expect("load resize ui");
        eng.create_screen("main", "rsz.scr", false, true, None)
            .expect("create screen");

        // Initial export populates StaticAtlas & software framebuffer cache
        assert_eq!(eng.fast_get_size("main", "/full_bg"), Some([320.0, 180.0]));
        assert_eq!(
            eng.fast_get_global_position("main", "/full_bg/icon"),
            Some([300.0, 160.0])
        );
        let mudl_before = eng.export_display_list(false, false).to_vec();
        let (hdr_before, _) = mcui_render::decode_mudl_buffer(&mudl_before).unwrap();
        assert_eq!((hdr_before.fb_w, hdr_before.fb_h), (640, 360));
        assert_eq!(hdr_before.static_atlas_gen, 1);
        let _ = eng.render_rgba_fast(false, [0, 0, 0, 255], false);
        assert!(eng.last_framebuffer.is_some());

        let tex_count_before = eng.textures.len();
        let static_gen_before = eng.static_atlas.generation();
        let glyph_gen_before = eng.glyph_atlas.generation();

        // Invalid dimensions rejected
        assert!(!eng.resize(0, 720, Some(2.0)));
        assert!(!eng.resize(1280, 0, Some(2.0)));

        // Valid in-place resize -> updates GuiData, clears FB cache, runs layout, PRESERVES textures & atlases!
        assert!(eng.resize(1280, 720, Some(4.0)));
        assert_eq!(eng.gui_data.phys_w, 1280);
        assert_eq!(eng.gui_data.phys_h, 720);
        assert_eq!(eng.gui_data.gui_scale, 4.0);
        assert_eq!(eng.gui_data.logical_w, 320.0);
        assert_eq!(eng.gui_data.logical_h, 180.0);
        assert!(eng.last_framebuffer.is_none());

        // Resize again to different logical dimensions (1500x900 @ 3x => 500x300)
        assert!(eng.resize(1500, 900, Some(3.0)));
        assert_eq!(eng.fast_get_size("main", "/full_bg"), Some([500.0, 300.0]));
        assert_eq!(
            eng.fast_get_global_position("main", "/full_bg/icon"),
            Some([480.0, 280.0])
        );

        // Textures & atlases MUST be untouched!
        assert_eq!(eng.textures.len(), tex_count_before);
        assert_eq!(eng.textures.id_by_key("textures/ui/resize_icon"), Some(tid));
        assert_eq!(eng.static_atlas.generation(), static_gen_before);
        assert_eq!(eng.glyph_atlas.generation(), glyph_gen_before);

        // Re-export after resize produces new fb dimensions while reusing StaticAtlas without repacking!
        let mudl_after = eng.export_display_list(false, false).to_vec();
        let (hdr_after, _) = mcui_render::decode_mudl_buffer(&mudl_after).unwrap();
        assert_eq!((hdr_after.fb_w, hdr_after.fb_h), (1500, 900));
        assert_eq!(hdr_after.static_atlas_gen, static_gen_before);
    }

    #[test]
    fn test_prewarm_textures_parallel_hits_memory_and_parses_sidecar() {
        let tmp_root = std::env::temp_dir().join("mcui_core_prewarm_test_pack");
        let _ = std::fs::remove_dir_all(&tmp_root);
        let skin_dir = tmp_root.join("textures").join("pyreact_ore").join("skin");
        let ui_dir = tmp_root.join("textures").join("ui");
        std::fs::create_dir_all(&skin_dir).unwrap();
        std::fs::create_dir_all(&ui_dir).unwrap();

        // Write 12 small PNGs + 1 9-slice JSON sidecar
        for i in 0..12u8 {
            let fb = mcui_render::Framebuffer::with_clear_color(
                16,
                16,
                [i.wrapping_mul(20), 120, 240u8.saturating_sub(i * 15), 255],
            );
            fb.save_png(skin_dir.join(format!("icon_{:02}.png", i)))
                .unwrap();
        }
        std::fs::write(
            skin_dir.join("icon_00.json"),
            r#"{"nineslice_size": [3, 4, 3, 4], "base_size": [16, 16]}"#,
        )
        .unwrap();
        mcui_render::Framebuffer::with_clear_color(4, 4, [255, 255, 255, 255])
            .save_png(ui_dir.join("white_bg.png"))
            .unwrap();

        let cfg = EngineConfig {
            extra_packs: vec![tmp_root.to_string_lossy().into_owned()],
            phys_width: 320,
            phys_height: 180,
            gui_scale: Some(2.0),
            ..EngineConfig::default()
        };
        let mut eng = UiEngine::new(cfg).expect("init engine");

        let n = eng.prewarm_textures(&["textures/pyreact_ore", "textures/ui"]);
        assert_eq!(n, 13);
        // Second call is idempotent (0 newly decoded)
        assert_eq!(eng.prewarm_textures(&["textures/pyreact_ore", "textures/ui"]), 0);

        // Verify normalized logical resource keys hit TextureStore & TextureCache in RAM
        let id0 = eng
            .textures
            .id_by_key("textures/pyreact_ore/skin/icon_00")
            .expect("normalized logical key registered");
        assert_eq!(
            eng.textures
                .id_by_key("textures/pyreact_ore/skin/icon_00.png"),
            Some(id0)
        );
        // Even if the file is removed from disk, get_or_load & TextureCache still hit memory!
        let _ = std::fs::remove_dir_all(&tmp_root);

        let entry = eng
            .texture_cache
            .resolve_and_load(
                "textures/pyreact_ore/skin/icon_00",
                &eng.packs,
                &mut eng.textures,
            )
            .expect("must hit prewarmed TextureCache in RAM");
        assert_eq!(entry.texture_id, id0);
        assert_eq!(entry.dims, [16, 16]);
        let sc = entry.sidecar.as_ref().expect("9-slice sidecar parsed in parallel");
        assert_eq!(sc.nineslice_size, Some([3.0, 4.0, 3.0, 4.0]));
        assert_eq!(sc.base_size, Some([16.0, 16.0]));

        // `.png` suffix form also hits RAM with zero disk access
        let entry_ext = eng
            .texture_cache
            .resolve_and_load(
                "textures/pyreact_ore/skin/icon_05.png",
                &eng.packs,
                &mut eng.textures,
            )
            .expect(".png key must hit prewarmed cache");
        assert_eq!(entry_ext.dims, [16, 16]);
    }

    #[test]
    fn test_hot_path_sprite_adaption_and_leaf_set_size_avoid_dirty_layout() {
        let ui = r#"{
            "namespace": "hotpath",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "box": {
                            "type": "panel",
                            "size": [100, 40],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                {
                                    "thumb": {
                                        "type": "image",
                                        "texture": "textures/ui/a",
                                        "size": [16, 16],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left"
                                    }
                                },
                                {
                                    "parent_box": {
                                        "type": "panel",
                                        "size": [60, 20],
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left",
                                        "controls": [
                                            {
                                                "child_pct": {
                                                    "type": "image",
                                                    "texture": "",
                                                    "size": ["50%", "100%"],
                                                    "anchor_from": "top_left",
                                                    "anchor_to": "top_left"
                                                }
                                            }
                                        ]
                                    }
                                }
                            ]
                        }
                    },
                    {
                        "stk": {
                            "type": "stack_panel",
                            "orientation": "vertical",
                            "size": [100, 100],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "controls": [
                                { "s0": { "type": "image", "texture": "", "size": [100, 20] } },
                                { "s1": { "type": "image", "texture": "", "size": [100, 20] } }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "hotpath.scr");
        assert!(!eng.screens.get("main").unwrap().tree.needs_layout_or_binding_pass());

        // 1. SetSprite & SetImageAdaptionType mark ONLY DIRTY_VISUAL, NEVER DIRTY_LAYOUT!
        assert!(eng.fast_set_sprite("main", "/box/thumb", "textures/ui/b"));
        {
            let tree = &eng.screens.get("main").unwrap().tree;
            assert_eq!(tree.dirty_flags & VisualTree::DIRTY_LAYOUT, 0);
            assert!(!tree.needs_layout_or_binding_pass());
            assert_ne!(tree.dirty_flags & VisualTree::DIRTY_VISUAL, 0);
        }
        assert!(eng.fast_set_image_adaption_type(
            "main",
            "/box/thumb",
            "originNineSlice",
            Some([2.0, 2.0, 3.0, 3.0])
        ));
        {
            let tree = &eng.screens.get("main").unwrap().tree;
            assert_eq!(tree.dirty_flags & VisualTree::DIRTY_LAYOUT, 0);
            assert!(!tree.needs_layout_or_binding_pass());
            let id = tree.get_by_path("/box/thumb").unwrap();
            let sp = tree.get(id).unwrap().sprite.as_ref().unwrap();
            assert_eq!(sp.nineslice_size, [2.0, 3.0, 2.0, 3.0]); // ModSDK (L,R,T,B) -> Bedrock [L,T,R,B]
        }

        // 2. Isolated leaf image SetSize(..., true) skips DIRTY_LAYOUT and updates size immediately!
        assert!(eng.fast_set_position("main", "/box/thumb", 3.0, 0.0));
        assert!(eng.fast_set_size("main", "/box/thumb", 20.0, 16.0, true));
        {
            let tree = &eng.screens.get("main").unwrap().tree;
            assert_eq!(tree.dirty_flags & VisualTree::DIRTY_LAYOUT, 0);
            assert!(!tree.needs_layout_or_binding_pass());
        }
        assert_eq!(eng.fast_get_size("main", "/box/thumb"), Some([20.0, 16.0]));

        // 3. Container with % children SetSize(..., true) MUST STILL mark DIRTY_LAYOUT & resize child!
        assert!(eng.fast_set_size("main", "/box/parent_box", 80.0, 24.0, true));
        {
            let tree = &eng.screens.get("main").unwrap().tree;
            assert_ne!(tree.dirty_flags & VisualTree::DIRTY_LAYOUT, 0);
        }
        eng.update_visual_tree("main", false);
        assert_eq!(eng.fast_get_size("main", "/box/parent_box/child_pct"), Some([40.0, 24.0]));

        // 4. StackPanel child SetSize(..., true) MUST STILL mark DIRTY_LAYOUT & shift next sibling!
        assert_eq!(eng.fast_get_position("main", "/stk/s1"), Some([0.0, 20.0]));
        assert!(eng.fast_set_size("main", "/stk/s0", 100.0, 35.0, true));
        {
            let tree = &eng.screens.get("main").unwrap().tree;
            assert_ne!(tree.dirty_flags & VisualTree::DIRTY_LAYOUT, 0);
        }
        eng.update_visual_tree("main", false);
        assert_eq!(eng.fast_get_position("main", "/stk/s1"), Some([0.0, 35.0]));
    }

    #[test]
    fn test_slider_pointer_down_no_emit_and_pointer_up_commit_gate() {
        let ui = r#"{
            "namespace": "sld_re",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "slider": {
                            "type": "slider",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [20, 20],
                            "size": [100, 16],
                            "slider_name": "vol",
                            "slider_direction": "horizontal"
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "sld_re.scr");
        assert!(eng.fast_set_slider_value("main", "/slider", 0.5));

        // 1. pointer_down at logical (40, 28) [phys (80, 56)] MUST NOT emit slider_changed or change value!
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 80.0, "phys_y": 56.0}))
            .unwrap();
        let dn = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_down", "phys_x": 80.0, "phys_y": 56.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(dn["events"], json!([]));
        assert!((eng.fast_get_slider_value("main", "/slider").unwrap() - 0.5).abs() < 1e-5);

        // 2. Normal click release while hovered -> commits slider_finished at norm = (40-20)/100 = 0.2
        let up = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 80.0, "phys_y": 56.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up["events"].as_array().unwrap().len(), 1);
        assert_eq!(up["events"][0]["kind"], json!("slider_finished"));
        assert!((up["events"][0]["payload"]["value"].as_f64().unwrap() - 0.2).abs() < 1e-4);

        // 3. Orthogonal cross-axis drag > 1px aborts drag without emitting slider_changed/slider_finished
        let dn2 = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_down", "phys_x": 140.0, "phys_y": 56.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(dn2["events"], json!([]));
        let mv_abort = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 140.0, "phys_y": 62.0}))
            .unwrap();
        assert_eq!(mv_abort["events"], json!([]));
        let up_abort = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 140.0, "phys_y": 62.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_abort["events"], json!([]));
        assert!((eng.fast_get_slider_value("main", "/slider").unwrap() - 0.2).abs() < 1e-4);

        // 4. Release when !hovered && !drag_locked (press at top edge y=20, move 0.5px outside to y=19.5)
        //    MUST NOT commit (`0x6f450ec`: `if (mHovered || mDragLocked)`).
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 180.0, "phys_y": 40.0}))
            .unwrap();
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 180.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 180.0, "phys_y": 39.0}))
            .unwrap();
        let up_no_commit = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 180.0, "phys_y": 39.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_no_commit["events"], json!([]));
        assert!((eng.fast_get_slider_value("main", "/slider").unwrap() - 0.2).abs() < 1e-4);

        // 5. Main-axis drag > 1px locks drag (`drag_locked = true`), continues outside rect, and commits on up!
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 100.0, "phys_y": 56.0}))
            .unwrap();
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 100.0, "phys_y": 56.0, "button": 0}),
        )
        .unwrap();
        let mv_lock = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 160.0, "phys_y": 56.0}))
            .unwrap();
        assert_eq!(mv_lock["events"][0]["kind"], json!("slider_changed"));
        assert!((mv_lock["events"][0]["payload"]["value"].as_f64().unwrap() - 0.6).abs() < 1e-4);
        let up_outside = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 300.0, "phys_y": 150.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_outside["events"][0]["kind"], json!("slider_finished"));
        assert!((up_outside["events"][0]["payload"]["value"].as_f64().unwrap() - 1.0).abs() < 1e-4);

        // 6. Touch mode tap (no prior hover move) commits and leaves hovered=false after up
        eng.handle_rpc_value(
            &json!({"op": "set_viewport", "phys_width": 640, "phys_height": 360, "gui_scale": 2.0, "touch_mode": true}),
        )
        .unwrap();
        let t_dn = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_down", "phys_x": 140.0, "phys_y": 56.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(t_dn["events"], json!([]));
        let t_up = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 140.0, "phys_y": 56.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(t_up["events"][0]["kind"], json!("slider_finished"));
        assert!((t_up["events"][0]["payload"]["value"].as_f64().unwrap() - 0.5).abs() < 1e-4);
        let sid = eng.screens.get("main").unwrap().tree.get_by_path("/slider").unwrap();
        assert!(!eng.screens.get("main").unwrap().tree.get(sid).unwrap().slider.as_ref().unwrap().hovered);
    }

    #[test]
    fn test_button_gesture_touch_move_outside_rect_and_hover_restore() {
        // Strict Windows 3.11 parity (`spec_02_win311_delta` §1–§2):
        // - `btn`: normal button WITHOUT `"is_handle_button_move_event": true` -> NO GestureComponent!
        // - `gbtn`: button WITH `"is_handle_button_move_event": true` -> owns GestureComponent!
        let ui = r#"{
            "namespace": "btn_re",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "btn": {
                            "type": "button",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 10],
                            "size": [40, 20],
                            "controls": [
                                { "default": { "type": "image", "texture": "", "size": ["100%", "100%"] } },
                                { "hover": { "type": "image", "texture": "", "size": ["100%", "100%"] } },
                                { "pressed": { "type": "image", "texture": "", "size": ["100%", "100%"] } }
                            ]
                        }
                    },
                    {
                        "gbtn": {
                            "type": "button",
                            "is_handle_button_move_event": true,
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [60, 10],
                            "size": [40, 20],
                            "controls": [
                                { "default": { "type": "image", "texture": "", "size": ["100%", "100%"] } },
                                { "hover": { "type": "image", "texture": "", "size": ["100%", "100%"] } },
                                { "pressed": { "type": "image", "texture": "", "size": ["100%", "100%"] } }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "btn_re.scr");

        // 1. Normal button (`btn`): NO GestureComponent (`0x1471d2370`), so
        //    `set_handle_button_move_event` returns `false` (`0x14b597c20`)!
        assert_eq!(
            eng.handle_rpc_value(&json!({
                "op": "set_handle_button_move_event",
                "screen_id": "main",
                "path": "/btn",
                "enabled": true
            }))
            .unwrap(),
            json!(false)
        );

        // Press `btn`, drag OUT while held, drag BACK IN while held, then release INSIDE:
        // - Drag OUT: `0x147989fc0` clears `mPressed = 0` -> skin pops UP to `/default`,
        //   AND emits ZERO `button_touch_move_out` (only `button_hover_out`)!
        // - Drag BACK IN while held: `0x147989fc0` sets `mHovered = 1` WITHOUT restoring
        //   `mPressed = 1` -> skin stays RAISED `/hover` (NEVER `/pressed`!), ZERO `button_touch_move_in`!
        // - Release INSIDE: `0x14754e8d0` emits `button_touch_up` (NOT cancel) and keeps `/hover`!
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 40.0, "phys_y": 40.0}))
            .unwrap();
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 40.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        assert_eq!(eng.fast_get_visible("main", "/btn/pressed"), Some(true));

        let drag_out = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 240.0, "phys_y": 160.0}))
            .unwrap();
        let out_evs = drag_out["events"].as_array().unwrap();
        assert!(!out_evs.iter().any(|e| e["kind"] == "button_touch_move_out"));
        assert!(!out_evs.iter().any(|e| e["kind"] == "button_touch_move"));
        assert!(out_evs.iter().any(|e| e["kind"] == "button_hover_out"));
        assert_eq!(eng.fast_get_visible("main", "/btn/default"), Some(true));
        assert_eq!(eng.fast_get_visible("main", "/btn/pressed"), Some(false));

        let drag_back = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 40.0, "phys_y": 40.0}))
            .unwrap();
        let back_evs = drag_back["events"].as_array().unwrap();
        assert!(!back_evs.iter().any(|e| e["kind"] == "button_touch_move_in"));
        assert!(back_evs.iter().any(|e| e["kind"] == "button_hover_in"));
        assert_eq!(eng.fast_get_visible("main", "/btn/hover"), Some(true));
        assert_eq!(eng.fast_get_visible("main", "/btn/pressed"), Some(false));

        let up_back = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 40.0, "phys_y": 40.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_back["events"][0]["kind"], json!("button_touch_up"));
        assert_eq!(eng.fast_get_visible("main", "/btn/hover"), Some(true));

        // 2. Gesture-enabled button (`gbtn`, `"is_handle_button_move_event": true`):
        //    In PC Mouse mode (`0x147549250` + `0x1475499b0`):
        //    - Passive hover enter emits BOTH `button_hover_in` AND `button_touch_move_in` (`Case 6`)!
        //    - Dragging while held emits ZERO `button_touch_move` (`TouchEvent=4` double-blocked in PC Mouse)!
        //    - Dragging OUT emits `button_touch_move_out` ONCE (no duplicate from hover pass)!
        let hover_g = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 150.0, "phys_y": 40.0}))
            .unwrap();
        let hg_evs = hover_g["events"].as_array().unwrap();
        assert!(hg_evs.iter().any(|e| e["kind"] == "button_hover_in" && e["control_path"] == "/gbtn"));
        assert_eq!(
            hg_evs
                .iter()
                .filter(|e| e["kind"] == "button_touch_move_in" && e["control_path"] == "/gbtn")
                .count(),
            1
        );

        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 150.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        let pc_drag = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 240.0, "phys_y": 160.0}))
            .unwrap();
        let pc_evs = pc_drag["events"].as_array().unwrap();
        assert!(
            !pc_evs.iter().any(|e| e["kind"] == "button_touch_move"),
            "PC Mouse mode MUST NEVER emit button_touch_move(4) (`0x147549250` + `0x1475499b0`)"
        );
        assert_eq!(
            pc_evs
                .iter()
                .filter(|e| e["kind"] == "button_touch_move_out" && e["control_path"] == "/gbtn")
                .count(),
            1
        );
        let pc_up_out = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 240.0, "phys_y": 160.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(pc_up_out["events"][0]["kind"], json!("button_touch_cancel"));

        // 3. Touch mode (`touch_mode: true`):
        //    - `gbtn` DOES emit `button_touch_move(4)` even outside rect (threshold > 0.001 logical)!
        //    - `btn` (no GestureComponent) STILL emits ZERO `button_touch_move(4)` & ZERO `move_out`!
        //    - Releasing inside `btn` returns to `/default` (no sticky hover in Touch mode)!
        eng.handle_rpc_value(
            &json!({"op": "set_viewport", "phys_width": 640, "phys_height": 360, "gui_scale": 2.0, "touch_mode": true}),
        )
        .unwrap();

        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 150.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        // Sub-threshold move (<= 0.001 logical) MUST NOT emit button_touch_move
        let mv_tiny = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_move", "phys_x": 150.001, "phys_y": 40.0}),
            )
            .unwrap();
        assert!(
            !mv_tiny["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "button_touch_move")
        );
        // Move far outside rect (logical 120.0, 80.0 => phys 240.0, 160.0) in Touch mode:
        // emits `button_touch_move_out` AND `button_touch_move` (`TouchEvent=4`, `ButtonState=1`)!
        let mv_out = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 240.0, "phys_y": 160.0}))
            .unwrap();
        let evs = mv_out["events"].as_array().unwrap();
        assert!(evs.iter().any(|e| e["kind"] == "button_touch_move_out"));
        let move_ev = evs
            .iter()
            .find(|e| e["kind"] == "button_touch_move")
            .expect("Touch mode button_touch_move must fire outside rect while tracking");
        assert_eq!(move_ev["payload"]["TouchEvent"], json!(4));
        assert_eq!(move_ev["payload"]["ButtonState"], json!(1));
        assert!((move_ev["payload"]["TouchPosX"].as_f64().unwrap() - 120.0).abs() < 1e-4);
        assert!((move_ev["payload"]["TouchPosY"].as_f64().unwrap() - 80.0).abs() < 1e-4);

        let mv_out2 = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 260.0, "phys_y": 170.0}))
            .unwrap();
        let move_ev2 = mv_out2["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "button_touch_move")
            .expect("second outside Touch button_touch_move");
        assert!((move_ev2["payload"]["TouchPosX"].as_f64().unwrap() - 130.0).abs() < 1e-4);
        assert!((move_ev2["payload"]["TouchPosY"].as_f64().unwrap() - 85.0).abs() < 1e-4);

        let up_cancel = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 260.0, "phys_y": 170.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_cancel["events"][0]["kind"], json!("button_touch_cancel"));
        assert_eq!(eng.fast_get_visible("main", "/gbtn/default"), Some(true));

        // Normal `btn` in Touch mode: drag out clears pressed to `/default` with zero move events; tap returns `/default`
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 40.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        let btn_t_out = eng
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 240.0, "phys_y": 160.0}))
            .unwrap();
        assert_eq!(btn_t_out["events"], json!([]));
        assert_eq!(eng.fast_get_visible("main", "/btn/default"), Some(true));
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_up", "phys_x": 240.0, "phys_y": 160.0, "button": 0}),
        )
        .unwrap();

        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 40.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        let up_touch = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 40.0, "phys_y": 40.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_touch["events"][0]["kind"], json!("button_touch_up"));
        assert_eq!(eng.fast_get_visible("main", "/btn/default"), Some(true));
        assert_eq!(eng.fast_get_visible("main", "/btn/hover"), Some(false));
    }

    #[test]
    fn test_scrollview_touch_drag_5px_suppression_and_text_edit_clear() {
        let ui = r#"{
            "namespace": "sv_te_re",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "sv": {
                            "type": "scroll_view",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 10],
                            "size": [100, 60],
                            "touch_mode": true,
                            "scroll_view_port": "vp",
                            "scroll_content": "content",
                            "controls": [
                                {
                                    "vp": {
                                        "type": "panel",
                                        "size": [100, 60],
                                        "clips_children": true,
                                        "controls": [
                                            {
                                                "content": {
                                                    "type": "panel",
                                                    "size": [100, 200],
                                                    "anchor_from": "top_left",
                                                    "anchor_to": "top_left",
                                                    "controls": [
                                                        {
                                                            "item_btn": {
                                                                "type": "button",
                                                                "size": [80, 24],
                                                                "offset": [10, 10],
                                                                "anchor_from": "top_left",
                                                                "anchor_to": "top_left"
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        ]
                                    }
                                }
                            ]
                        }
                    },
                    {
                        "edit": {
                            "type": "edit_box",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [130, 10],
                            "size": [100, 20],
                            "text_control": "lbl",
                            "controls": [
                                { "lbl": { "type": "label", "size": ["100%", "100%"], "text": "" } }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "sv_te_re.scr");

        // 1. Touch drag > 5px starting on child button inside ScrollView -> cancels click (`button_touch_cancel`)
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 60.0, "phys_y": 60.0, "button": 0}),
        )
        .unwrap();
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 60.0, "phys_y": 40.0}))
            .unwrap();
        let up_drag = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 60.0, "phys_y": 40.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_drag["events"][0]["kind"], json!("button_touch_cancel"));

        // 2. Small tap <= 5px on child button -> fires `button_touch_up`
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 60.0, "phys_y": 60.0, "button": 0}),
        )
        .unwrap();
        eng.handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 60.0, "phys_y": 56.0}))
            .unwrap();
        let up_tap = eng
            .handle_rpc_value(
                &json!({"op": "inject_pointer_up", "phys_x": 60.0, "phys_y": 56.0, "button": 0}),
            )
            .unwrap();
        assert_eq!(up_tap["events"][0]["kind"], json!("button_touch_up"));

        // 3. TextEdit: typing then clearing updates `wrapped_text` (no stale rendered text!)
        eng.handle_rpc_value(
            &json!({"op": "inject_pointer_down", "phys_x": 300.0, "phys_y": 40.0, "button": 0}),
        )
        .unwrap();
        eng.handle_rpc_value(&json!({"op": "inject_key", "key_code": 65, "is_down": true, "text": "ab"}))
            .unwrap();
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit"}))
                .unwrap(),
            json!("ab")
        );
        eng.handle_rpc_value(
            &json!({"op": "set_edit_text", "screen_id": "main", "path": "/edit", "text": ""}),
        )
        .unwrap();
        let lbl_id = eng
            .screens
            .get("main")
            .unwrap()
            .tree
            .get_by_path("/edit/lbl")
            .unwrap();
        let tc = eng
            .screens
            .get("main")
            .unwrap()
            .tree
            .get(lbl_id)
            .unwrap()
            .text
            .as_ref()
            .unwrap();
        assert_eq!(tc.resolved_text, "");
        assert_eq!(tc.wrapped_text, "");
    }

    #[test]
    fn test_cold_texture_audit_skips_frame0_and_warms_frame1() {
        let tmp_pack = std::env::temp_dir().join("mcui_core_cold_audit_pack");
        let _ = std::fs::remove_dir_all(&tmp_pack);
        let skin_dir = tmp_pack.join("textures").join("pyreact_ore").join("skin");
        std::fs::create_dir_all(&skin_dir).unwrap();
        mcui_render::Framebuffer::with_clear_color(16, 16, [240, 30, 30, 255])
            .save_png(skin_dir.join("card.png"))
            .unwrap();
        mcui_render::Framebuffer::with_clear_color(16, 16, [30, 220, 60, 255])
            .save_png(skin_dir.join("hover_pre.png"))
            .unwrap();

        let mut eng = UiEngine::new(EngineConfig {
            extra_packs: vec![tmp_pack.to_string_lossy().into_owned()],
            phys_width: 160,
            phys_height: 90,
            gui_scale: Some(2.0),
            ..EngineConfig::default()
        })
        .expect("init engine");

        // Prewarming PNG decode cache MUST NOT bypass cold_texture_audit!
        assert_eq!(eng.prewarm_textures(&["textures/pyreact_ore/skin"]), 2);

        let ui = r#"{
            "namespace": "cold",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "card": {
                            "type": "image",
                            "texture": "textures/pyreact_ore/skin/card.png",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [4, 4],
                            "size": [20, 20]
                        }
                    },
                    {
                        "preloader": {
                            "type": "image",
                            "texture": "textures/pyreact_ore/skin/hover_pre",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [0, 0],
                            "size": [1, 1],
                            "alpha": 0.002
                        }
                    }
                ]
            }
        }"#;
        eng.registry.load_ui_str(ui).unwrap();
        eng.create_screen("main", "cold.scr", false, true, None)
            .unwrap();

        // Enable cold-texture audit
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "set_cold_texture_audit", "enabled": true}))
                .unwrap(),
            json!(true)
        );
        let bg = [10u8, 12, 14, 255];

        // Frame 0: both textures are cold -> skipped in framebuffer AND recorded in cold_misses!
        let f0 = eng.render_rgba_fast(false, bg, false);
        let px0 = unsafe { std::slice::from_raw_parts(f0.ptr, f0.len) };
        assert!(
            px0.chunks_exact(4).all(|px| px == bg),
            "Frame 0 must skip cold sprite (1-frame blank simulation)"
        );
        let misses0 = eng.take_cold_misses();
        assert_eq!(
            misses0,
            vec![
                "textures/pyreact_ore/skin/card".to_string(),
                "textures/pyreact_ore/skin/hover_pre".to_string(),
            ]
        );
        assert_eq!(eng.get_warm_textures(), vec![
            "textures/pyreact_ore/skin/card".to_string(),
            "textures/pyreact_ore/skin/hover_pre".to_string(),
        ]);

        // Frame 1: both textures are now warm -> card renders red pixels & 0 new cold misses!
        let f1 = eng.render_rgba_fast(false, bg, false);
        assert!(f1.dirty > 0);
        let fb1 = eng.last_framebuffer.as_ref().unwrap();
        // Sample inside card rect (logical 14, 14 -> phys 28, 28)
        let off = ((28 * fb1.width + 28) * 4) as usize;
        assert_eq!(&fb1.pixels[off..off + 4], &[240, 30, 30, 255]);
        assert!(eng.take_cold_misses().is_empty());

        // Also verify export_display_list respects cold_texture_audit after reset_warm_textures!
        eng.reset_warm_textures();
        assert!(eng.get_warm_textures().is_empty());
        let mudl0 = eng.export_display_list(false, true).to_vec();
        let (hdr0, _) = mcui_render::decode_mudl_buffer(&mudl0).unwrap();
        assert_eq!(hdr0.quad_count, 0, "MUDL Frame 0 must skip cold sprites");
        assert_eq!(eng.take_cold_misses().len(), 2);

        let mudl1 = eng.export_display_list(false, true).to_vec();
        let (hdr1, _) = mcui_render::decode_mudl_buffer(&mudl1).unwrap();
        assert!(hdr1.quad_count >= 1, "MUDL Frame 1 must emit warmed sprite");
        assert!(eng.take_cold_misses().is_empty());

        let _ = std::fs::remove_dir_all(&tmp_pack);
    }

    #[test]
    fn test_hit_test_and_get_rendered_rects() {
        let tmp_pack = std::env::temp_dir().join("mcui_core_a5_audit_pack");
        let _ = std::fs::remove_dir_all(&tmp_pack);
        let skin_dir = tmp_pack.join("textures").join("pyreact_ore").join("skin");
        std::fs::create_dir_all(&skin_dir).unwrap();
        mcui_render::Framebuffer::with_clear_color(4, 4, [255, 255, 255, 255])
            .save_png(skin_dir.join("btn_bg.png"))
            .unwrap();
        mcui_render::Framebuffer::with_clear_color(4, 4, [0, 0, 0, 0])
            .save_png(skin_dir.join("transparent.png"))
            .unwrap();

        let mut eng = UiEngine::new(EngineConfig {
            extra_packs: vec![tmp_pack.to_string_lossy().into_owned()],
            phys_width: 640,
            phys_height: 360,
            gui_scale: Some(2.0),
            ..EngineConfig::default()
        })
        .expect("init engine");

        let ui = r#"{
            "namespace": "a5",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "back_btn": {
                            "type": "button",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 10],
                            "size": [80, 30],
                            "layer": 1,
                            "controls": [
                                { "bg": { "type": "image", "texture": "textures/pyreact_ore/skin/btn_bg", "size": ["100%", "100%"] } },
                                { "trans": { "type": "image", "texture": "textures/pyreact_ore/skin/transparent", "size": ["100%", "100%"] } },
                                { "zero_a": { "type": "image", "texture": "textures/pyreact_ore/skin/btn_bg", "size": ["100%", "100%"], "alpha": 0.0 } }
                            ]
                        }
                    },
                    {
                        "front_btn": {
                            "type": "button",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [50, 10],
                            "size": [80, 30],
                            "layer": 5,
                            "controls": [
                                { "bg": { "type": "image", "texture": "textures/pyreact_ore/skin/btn_bg", "size": ["100%", "100%"] } }
                            ]
                        }
                    },
                    {
                        "clip_box": {
                            "type": "panel",
                            "anchor_from": "top_left",
                            "anchor_to": "top_left",
                            "offset": [10, 60],
                            "size": [40, 20],
                            "clips_children": true,
                            "controls": [
                                {
                                    "clipped_btn": {
                                        "type": "button",
                                        "anchor_from": "top_left",
                                        "anchor_to": "top_left",
                                        "offset": [0, 0],
                                        "size": [80, 20],
                                        "controls": [
                                            { "bg": { "type": "image", "texture": "textures/pyreact_ore/skin/btn_bg", "size": ["100%", "100%"] } }
                                        ]
                                    }
                                }
                            ]
                        }
                    }
                ]
            }
        }"#;
        eng.registry.load_ui_str(ui).unwrap();
        eng.create_screen("main", "a5.scr", false, true, None)
            .unwrap();

        // 1. hit_test on empty background -> null
        let miss = eng
            .handle_rpc_value(&json!({"op": "hit_test", "x": 300.0, "y": 170.0}))
            .unwrap();
        assert!(miss.is_null());

        // 2. hit_test on overlap region (logical 60, 20) -> front_btn wins, all_hits shows occlusion!
        let overlap = eng
            .handle_rpc_value(&json!({"op": "hit_test", "x": 60.0, "y": 20.0}))
            .unwrap();
        assert_eq!(overlap["path"], json!("/front_btn"));
        assert_eq!(overlap["kind"], json!("button"));
        assert_eq!(overlap["rect"], json!([50.0, 10.0, 80.0, 30.0]));
        assert_eq!(overlap["enabled"], json!(true));
        assert_eq!(overlap["swallow"], json!(true));
        assert_eq!(overlap["layer"], json!(5));
        assert_eq!(overlap["all_hits"], json!(["/front_btn", "/back_btn"]));

        // 3. hit_test respects clipping ancestor: inside clip (30, 70) hits, outside clip (70, 70) misses!
        let in_clip = eng
            .handle_rpc_value(&json!({"op": "hit_test", "x": 30.0, "y": 70.0}))
            .unwrap();
        assert_eq!(in_clip["path"], json!("/clip_box/clipped_btn"));
        let out_clip = eng
            .handle_rpc_value(&json!({"op": "hit_test", "x": 70.0, "y": 70.0}))
            .unwrap();
        assert!(out_clip.is_null());

        // 4. get_rendered_rects skips transparent & zero-alpha sprites and includes exact clip rect!
        let rects = eng
            .handle_rpc_value(&json!({"op": "get_rendered_rects"}))
            .unwrap();
        let arr = rects.as_array().unwrap();
        let paths: Vec<&str> = arr
            .iter()
            .filter_map(|r| r["path"].as_str())
            .collect();
        assert!(paths.contains(&"/back_btn/bg"));
        assert!(paths.contains(&"/front_btn/bg"));
        assert!(paths.contains(&"/clip_box/clipped_btn/bg"));
        assert!(!paths.contains(&"/back_btn/trans"));
        assert!(!paths.contains(&"/back_btn/zero_a"));

        let clipped_entry = arr
            .iter()
            .find(|r| r["path"] == "/clip_box/clipped_btn/bg")
            .unwrap();
        assert_eq!(clipped_entry["rect"], json!([10.0, 60.0, 80.0, 20.0]));
        assert_eq!(clipped_entry["clip"], json!([10.0, 60.0, 40.0, 20.0]));
        assert_eq!(clipped_entry["texture"], json!("textures/pyreact_ore/skin/btn_bg"));

        let _ = std::fs::remove_dir_all(&tmp_pack);
    }

    #[test]
    fn test_r3_cpp_0x6fd7b20_hover_penetration_parity() {
        // Exact 1:1 reproduction of NetEase 3.11 / Bedrock C++ `0x74aba6c` + `0x6fd7b20`:
        // High-z Modal button (layer=1308) + middle-z `slider_box` (layer=16, `hover_enabled: false`,
        // even inside a HIDDEN inactive tab & offscreen!) + low-z background button (layer=10).
        // Case 1: `slider_box` has `hover_enabled: false` -> wipes `consumed` back to false ->
        //         BOTH modal button AND background button enter hover!
        // Case 2: Remove `hover_enabled: false` (keep `hover_enabled: true`, `consume_hover_events: false`) ->
        //         ONLY modal button is hovered; background button hover count is 0!
        let make_ui = |slider_box_hover_enabled: bool| -> String {
            format!(
                r#"{{
                    "namespace": "r3",
                    "scr": {{
                        "type": "screen",
                        "controls": [
                            {{
                                "bg_btn": {{
                                    "type": "button",
                                    "anchor_from": "top_left",
                                    "anchor_to": "top_left",
                                    "offset": [10, 10],
                                    "size": [120, 40],
                                    "layer": 10
                                }}
                            }},
                            {{
                                "hidden_tab": {{
                                    "type": "panel",
                                    "visible": false,
                                    "anchor_from": "top_left",
                                    "anchor_to": "top_left",
                                    "offset": [-500, -500],
                                    "size": [100, 20],
                                    "layer": 12,
                                    "controls": [
                                        {{
                                            "slider_box": {{
                                                "type": "slider_box",
                                                "size": [16, 16],
                                                "layer": 4,
                                                "hover_enabled": {},
                                                "consume_hover_events": false
                                            }}
                                        }}
                                    ]
                                }}
                            }},
                            {{
                                "modal_btn": {{
                                    "type": "button",
                                    "anchor_from": "top_left",
                                    "anchor_to": "top_left",
                                    "offset": [10, 10],
                                    "size": [120, 40],
                                    "layer": 1308
                                }}
                            }}
                        ]
                    }}
                }}"#,
                slider_box_hover_enabled
            )
        };

        // Case 1: `hover_enabled: false` on hidden offscreen `slider_box` (layer 12+4=16) ->
        //         wipes consumed between modal_btn (1308) and bg_btn (10)!
        let mut eng_bug = engine_with_ui(&make_ui(false), "r3.scr");
        let mv_bug = eng_bug
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 60.0, "phys_y": 50.0}))
            .unwrap();
        let evs_bug = mv_bug["events"].as_array().unwrap();
        let hovered_paths_bug: Vec<&str> = evs_bug
            .iter()
            .filter(|e| e["kind"] == "button_hover_in")
            .filter_map(|e| e["control_path"].as_str())
            .collect();
        assert!(
            hovered_paths_bug.contains(&"/modal_btn"),
            "modal_btn must be hovered: {:?}",
            hovered_paths_bug
        );
        assert!(
            hovered_paths_bug.contains(&"/bg_btn"),
            "bg_btn MUST ALSO be hovered due to 0x6fd7b20 hover_enabled=false wipe: {:?}",
            hovered_paths_bug
        );

        // Case 2: `hover_enabled: true` + `consume_hover_events: false` on `slider_box` ->
        //         consumed stays true -> ONLY modal_btn hovered, bg_btn hover count == 0!
        let mut eng_fix = engine_with_ui(&make_ui(true), "r3.scr");
        let mv_fix = eng_fix
            .handle_rpc_value(&json!({"op": "inject_pointer_move", "phys_x": 60.0, "phys_y": 50.0}))
            .unwrap();
        let evs_fix = mv_fix["events"].as_array().unwrap();
        let hovered_paths_fix: Vec<&str> = evs_fix
            .iter()
            .filter(|e| e["kind"] == "button_hover_in")
            .filter_map(|e| e["control_path"].as_str())
            .collect();
        assert_eq!(hovered_paths_fix, vec!["/modal_btn"]);
        assert_eq!(
            hovered_paths_fix.iter().filter(|&&p| p == "/bg_btn").count(),
            0
        );
    }

    #[test]
    fn test_r4_set_select_control_utf8_backspace_and_edit_finished() {
        let ui = r##"{
            "namespace": "r4",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "no_focus_edit": {
                            "type": "edit_box",
                            "focus_enabled": false,
                            "text_box_name": "%r4.box_nofocus",
                            "size": [100, 20],
                            "controls": [
                                { "display_text": { "type": "label", "size": ["100%", "100%"] } }
                            ]
                        }
                    },
                    {
                        "edit_a": {
                            "type": "edit_box",
                            "focus_enabled": true,
                            "max_length": 16,
                            "text_box_name": "%r4.box_a",
                            "offset": [-10000, -10000],
                            "size": [1, 1],
                            "controls": [
                                { "display_text": { "type": "label", "size": ["100%", "100%"] } }
                            ]
                        }
                    },
                    {
                        "edit_multi": {
                            "type": "edit_box",
                            "focus_enabled": true,
                            "enabled_newline": true,
                            "text_box_name": "%r4.box_multi",
                            "offset": [-10000, -10000],
                            "size": [1, 1],
                            "controls": [
                                { "display_text": { "type": "label", "size": ["100%", "100%"] } }
                            ]
                        }
                    }
                ]
            }
        }"##;
        let mut eng = engine_with_ui(ui, "r4.scr");

        // 1. SetSelectControl on focus_enabled=false MUST fail (return selected=false)
        let r_fail = eng
            .handle_rpc_value(&json!({
                "op": "set_select_control",
                "screen_id": "main",
                "path": "/no_focus_edit",
                "enable": true
            }))
            .unwrap();
        assert_eq!(r_fail["selected"], json!(false));

        // 2. SetSelectControl(true) on offscreen edit_a (focus_enabled=true) succeeds & sets #text_edit_selected!
        let r_sel = eng
            .handle_rpc_value(&json!({
                "op": "set_select_control",
                "screen_id": "main",
                "path": "/edit_a",
                "enable": true
            }))
            .unwrap();
        assert_eq!(r_sel["selected"], json!(true));
        assert_eq!(r_sel["events"], json!([]));
        let bag_dt = eng
            .handle_rpc_value(&json!({"op": "get_property_bag", "screen_id": "main", "path": "/edit_a/display_text"}))
            .unwrap();
        assert_eq!(bag_dt["#text_edit_selected"], json!(true));

        // 3. Multi-byte UTF-8 guard pool (U+FDD0, U+200B, CJK, emoji) roundtrip + Backspace pops 1 full char!
        let seed = "\u{fdd0}\u{200b}中";
        eng.handle_rpc_value(&json!({
            "op": "set_edit_text", "screen_id": "main", "path": "/edit_a", "text": seed
        }))
        .unwrap();
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit_a"})).unwrap(),
            json!(seed)
        );
        // Append multi-char IME + emoji string
        let ev_ime = eng
            .handle_rpc_value(&json!({"op": "inject_key", "key_code": 0, "is_down": true, "text": "文😀"}))
            .unwrap();
        assert_eq!(ev_ime["events"].as_array().unwrap().len(), 2);
        assert_eq!(ev_ime["events"][1]["kind"], json!("edit_changed"));
        assert_eq!(ev_ime["events"][1]["payload"]["Finish"], json!(false));
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit_a"})).unwrap(),
            json!("\u{fdd0}\u{200b}中文😀")
        );

        // Backspace (key_code=8) pops 4-byte emoji cleanly -> leaves "\u{fdd0}\u{200b}中文"
        let ev_bs1 = eng
            .handle_rpc_value(&json!({"op": "inject_key", "key_code": 8, "is_down": true}))
            .unwrap();
        assert_eq!(ev_bs1["events"][0]["kind"], json!("edit_changed"));
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit_a"})).unwrap(),
            json!("\u{fdd0}\u{200b}中文")
        );

        // text="\b" pops 3-byte CJK '文' cleanly -> leaves "\u{fdd0}\u{200b}中"
        let ev_bs2 = eng
            .handle_rpc_value(&json!({"op": "inject_key", "key_code": 0, "is_down": true, "text": "\x08"}))
            .unwrap();
        assert_eq!(ev_bs2["events"][0]["kind"], json!("edit_changed"));
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit_a"})).unwrap(),
            json!("\u{fdd0}\u{200b}中")
        );

        // Empty text="" MUST NOT swallow key_code=8!
        eng.handle_rpc_value(&json!({"op": "inject_key", "key_code": 8, "is_down": true, "text": ""}))
            .unwrap();
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit_a"})).unwrap(),
            json!("\u{fdd0}\u{200b}")
        );

        // 4. Selecting edit_multi while edit_a is selected emits edit_finished for edit_a!
        let r_switch = eng
            .handle_rpc_value(&json!({
                "op": "set_select_control",
                "screen_id": "main",
                "path": "/edit_multi",
                "enable": true
            }))
            .unwrap();
        assert_eq!(r_switch["selected"], json!(true));
        let sw_evs = r_switch["events"].as_array().unwrap();
        assert_eq!(sw_evs.len(), 1);
        assert_eq!(sw_evs[0]["kind"], json!("edit_finished"));
        assert_eq!(sw_evs[0]["control_path"], json!("/edit_a"));
        assert_eq!(sw_evs[0]["payload"]["Finish"], json!(false));
        assert_eq!(sw_evs[0]["payload"]["Mode"], json!("Cancel"));

        // 5. enabled_newline=true: Enter appends '\n' & keeps selected; Escape deselects & emits edit_finished!
        let ev_nl = eng
            .handle_rpc_value(&json!({"op": "inject_key", "key_code": 13, "is_down": true}))
            .unwrap();
        assert_eq!(ev_nl["events"][0]["kind"], json!("edit_changed"));
        assert_eq!(
            eng.handle_rpc_value(&json!({"op": "get_edit_text", "screen_id": "main", "path": "/edit_multi"})).unwrap(),
            json!("\n")
        );
        let ev_esc = eng
            .handle_rpc_value(&json!({"op": "inject_key", "key_code": 27, "is_down": true}))
            .unwrap();
        assert_eq!(ev_esc["events"][0]["kind"], json!("edit_finished"));
        assert_eq!(ev_esc["events"][0]["control_path"], json!("/edit_multi"));
        assert_eq!(ev_esc["events"][0]["payload"]["Finish"], json!(false));
        assert_eq!(ev_esc["events"][0]["payload"]["Mode"], json!("Cancel"));

        // 6. SetSelectControl(true) on single-line /edit_a + Enter submits with Finish=true, Mode="Finished"
        eng.handle_rpc_value(&json!({
            "op": "set_select_control", "screen_id": "main", "path": "/edit_a", "enable": true
        }))
        .unwrap();
        let ev_enter = eng
            .handle_rpc_value(&json!({"op": "inject_key", "key_code": 13, "is_down": true}))
            .unwrap();
        assert_eq!(ev_enter["events"][0]["kind"], json!("edit_finished"));
        assert_eq!(ev_enter["events"][0]["control_path"], json!("/edit_a"));
        assert_eq!(ev_enter["events"][0]["payload"]["Finish"], json!(true));
        assert_eq!(ev_enter["events"][0]["payload"]["Mode"], json!("Finished"));

        // 7. SetSelectControl(true) then SetSelectControl(false) emits edit_finished (Finish=false) and clears #text_edit_selected!
        eng.handle_rpc_value(&json!({
            "op": "set_select_control", "screen_id": "main", "path": "/edit_a", "enable": true
        }))
        .unwrap();
        let r_desel = eng
            .handle_rpc_value(&json!({
                "op": "set_select_control", "screen_id": "main", "path": "/edit_a", "enable": false
            }))
            .unwrap();
        assert_eq!(r_desel["selected"], json!(true));
        assert_eq!(r_desel["events"][0]["kind"], json!("edit_finished"));
        assert_eq!(r_desel["events"][0]["control_path"], json!("/edit_a"));
        assert_eq!(r_desel["events"][0]["payload"]["Finish"], json!(false));
        assert_eq!(r_desel["events"][0]["payload"]["Mode"], json!("Cancel"));
        let bag_dt2 = eng
            .handle_rpc_value(&json!({"op": "get_property_bag", "screen_id": "main", "path": "/edit_a/display_text"}))
            .unwrap();
        assert_eq!(bag_dt2["#text_edit_selected"], json!(false));
    }

    #[test]
    fn test_r4_text_component_zero_alpha_renders_zero_pixels() {
        let ui = r#"{
            "namespace": "zero_a",
            "scr": {
                "type": "screen",
                "controls": [
                    {
                        "lbl_zero": {
                            "type": "label",
                            "text": "Invisible Text 123",
                            "alpha": 0.0,
                            "size": [100, 20],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    },
                    {
                        "lbl_locked_zero": {
                            "type": "label",
                            "text": "Locked Invisible 456",
                            "enabled": false,
                            "alpha": 1.0,
                            "locked_alpha": 0.0,
                            "size": [100, 20],
                            "offset": [0, 30],
                            "anchor_from": "top_left",
                            "anchor_to": "top_left"
                        }
                    }
                ]
            }
        }"#;
        let mut eng = engine_with_ui(ui, "zero_a.scr");
        // Even with track_caret = true on both labels, alpha<=0 / locked_alpha<=0 must emit 0 glyph cmds & 0 pixels!
        {
            let scr = eng.screens.get_mut("main").unwrap();
            for p in ["/lbl_zero", "/lbl_locked_zero"] {
                let id = scr.tree.get_by_path(p).unwrap();
                if let Some(tc) = scr.tree.get_mut(id).and_then(|c| c.text.as_mut()) {
                    tc.track_caret = true;
                }
            }
        }
        let bg = [17u8, 19, 23, 255];
        let (_dl, _bboxes, sprite_cmds, glyph_cmds) = eng.build_current_display_list(false);
        assert_eq!(sprite_cmds, 0);
        assert_eq!(glyph_cmds, 0);

        let f = eng.render_rgba_fast(false, bg, true);
        let px = unsafe { std::slice::from_raw_parts(f.ptr, f.len) };
        assert!(
            px.chunks_exact(4).all(|c| c == bg),
            "TextComponent with alpha<=0 or locked_alpha<=0 MUST render strictly zero pixels"
        );

        let mudl = eng.export_display_list(false, false).to_vec();
        let (hdr, quads) = mcui_render::decode_mudl_buffer(&mudl).unwrap();
        assert_eq!(hdr.quad_count, 0);
        assert!(quads.is_empty());
    }
}
