//! Bedrock NetEase 3.11 interactive widgets & input pipeline (`spec_02` §1–§7):
//! - `InputMode` (`Mouse` vs `Touch`), `InputComponent`, Z-order/modal/clip hit-testing, 500ms/10px double-press
//! - `ButtonComponent`, `GestureComponent`, NetEase Touch/Hover callback dicts
//! - `ToggleComponent` (8-state, radio groups) & `DropdownComponent`
//! - `SliderComponent` (1px axis lock, stepped/continuous, progress clip) & `SliderBoxComponent`
//! - `TextEditComponent` (bit 0x100, `#text_edit_selected`, placeholder swap, `_processChar`)
//! - `ScrollViewComponent` (wheel, thumb drag, track jump, 5px click suppression, spring/overscroll, 1/8px quantization)
//! - `FocusComponent` & `FocusContainerComponent`.

use std::collections::HashMap;

use mcui_font::{FontEngine, MeasureOptions};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::animation::{trigger_control_sound, SoundEventRecorder};
use crate::control::{ControlId, VisualTree};
use crate::layout::{Draggable, LayoutAxisExpr};

/// Engine-level input mode cleanly separating Mouse (hover-capable) vs Touch (touch-drag).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum InputMode {
    #[default]
    Mouse,
    Touch,
}

/// JSON-RPC event returned inside `"events"` (`docs/FFI_PROTOCOL.md` §3.E).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineEvent {
    pub kind: String,
    pub screen_id: String,
    pub control_path: String,
    pub payload: Value,
}

/// `button_mappings` entry (`28` bytes in Bedrock, `spec_02` §1.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonMapping {
    pub from_button_id: String,
    pub to_button_id: String,
    /// `0=global, 1=double_pressed, 2=pressed (default), 3=focused`.
    pub mapping_type: u8,
    /// `0=controller, 1=view, 2=global`.
    pub scope: u8,
    pub button_up_right_of_first_refusal: bool,
    pub handle_select: bool,
    pub handle_deselect: bool,
    pub consume_event: bool,
}

impl ButtonMapping {
    pub fn from_json(val: &Value) -> Option<Self> {
        let obj = val.as_object()?;
        let from_button_id = obj
            .get("from_button_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let to_button_id = obj
            .get("to_button_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mapping_type = match obj.get("mapping_type").and_then(Value::as_str) {
            Some("global") => 0,
            Some("double_pressed") => 1,
            Some("focused") => 3,
            _ => 2,
        };
        let scope = match obj.get("scope").and_then(Value::as_str) {
            Some("view") => 1,
            Some("global") => 2,
            _ => 0,
        };
        Some(Self {
            from_button_id,
            to_button_id,
            mapping_type,
            scope,
            button_up_right_of_first_refusal: obj
                .get("button_up_right_of_first_refusal")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            handle_select: obj
                .get("handle_select")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            handle_deselect: obj
                .get("handle_deselect")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            consume_event: obj
                .get("consume_event")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        })
    }
}

/// Per-button double-press tracker (`500ms`, `10.0px`, `0x6fd74ac`).
#[derive(Debug, Clone, Default)]
pub struct DoublePressState {
    pub state: u8,
    pub last_press_s: f64,
    pub last_pos: [f32; 2],
}

/// Attached `InputComponent` (`spec_02` §1.1).
#[derive(Debug, Clone)]
pub struct InputComponent {
    pub button_mappings: Vec<ButtonMapping>,
    pub always_handle_pointer: bool,
    pub always_handle_controller_direction: bool,
    pub always_listen_to_input: bool,
    pub modal: bool,
    pub inline_modal: bool,
    pub hover_enabled: bool,
    pub consume_hover_events: bool,
    pub prevent_touch_input: bool,
    pub enable_multi_touch: bool,
    pub is_swallow: bool,
    pub double_press: HashMap<i32, DoublePressState>,
}

impl Default for InputComponent {
    fn default() -> Self {
        Self {
            button_mappings: Vec::new(),
            always_handle_pointer: false,
            always_handle_controller_direction: false,
            always_listen_to_input: false,
            modal: false,
            inline_modal: false,
            hover_enabled: true,
            consume_hover_events: true,
            prevent_touch_input: false,
            enable_multi_touch: false,
            is_swallow: false,
            double_press: HashMap::new(),
        }
    }
}

impl InputComponent {
    /// Bedrock 500ms / 10.0px double-press state machine (`0x6fd74ac`).
    pub fn check_double_press(&mut self, button: i32, is_down: bool, now_s: f64, pos: [f32; 2]) -> bool {
        let entry = self.double_press.entry(button).or_default();
        if is_down {
            let dt_ns = ((now_s - entry.last_press_s) * 1e9) as i64;
            let dx = pos[0] - entry.last_pos[0];
            let dy = pos[1] - entry.last_pos[1];
            let dist = (dx * dx + dy * dy).sqrt();
            if entry.state != 0 && dt_ns >= 0 && dt_ns <= 499_999_999 && dist < 10.0_f32 {
                entry.state = 2;
                return true;
            }
            entry.state = 1;
            entry.last_press_s = now_s;
            entry.last_pos = pos;
            false
        } else if entry.state == 2 {
            entry.state = 0;
            true
        } else {
            false
        }
    }
}

/// Attached `ButtonComponent` (`spec_02` §2.1).
#[derive(Debug, Clone)]
pub struct ButtonComponent {
    pub default_control: String,
    pub hover_control: String,
    pub pressed_control: String,
    pub locked_control: String,
    pub pressed: bool,
    pub hovered: bool,
    pub consume_event: bool,
    pub allow_hover_style: bool,
    pub pointer_inside_while_pressed: bool,
}

impl Default for ButtonComponent {
    fn default() -> Self {
        Self {
            default_control: "default".to_string(),
            hover_control: "hover".to_string(),
            pressed_control: "pressed".to_string(),
            locked_control: "locked".to_string(),
            pressed: false,
            hovered: false,
            consume_event: true,
            allow_hover_style: true,
            pointer_inside_while_pressed: false,
        }
    }
}

/// Attached `GestureComponent` (`spec_02` §2.2).
#[derive(Debug, Clone, Default)]
pub struct GestureComponent {
    pub tracking: bool,
    pub handle_button_move_event: bool,
    pub last_pos: [f32; 2],
    pub tracking_button: String,
}

/// Attached `ToggleComponent` (`spec_02` §3.1).
#[derive(Debug, Clone)]
pub struct ToggleComponent {
    pub checked_control: String,
    pub unchecked_control: String,
    pub checked_hover_control: String,
    pub unchecked_hover_control: String,
    pub checked_locked_control: String,
    pub checked_locked_hover_control: String,
    pub unchecked_locked_control: String,
    pub unchecked_locked_hover_control: String,
    pub checked: bool,
    pub hovered: bool,
    pub radio_toggle_group: bool,
    pub toggle_default_state: bool,
    pub enable_directional_toggling: bool,
    pub toggle_name: String,
    pub toggle_name_hash: u32,
    pub toggle_group_forced_index: i32,
    pub toggle_group_default_selected: i32,
}

impl Default for ToggleComponent {
    fn default() -> Self {
        Self {
            checked_control: "checked".to_string(),
            unchecked_control: "unchecked".to_string(),
            checked_hover_control: "checked_hover".to_string(),
            unchecked_hover_control: "unchecked_hover".to_string(),
            checked_locked_control: "checked_locked".to_string(),
            checked_locked_hover_control: "checked_locked_hover".to_string(),
            unchecked_locked_control: "unchecked_locked".to_string(),
            unchecked_locked_hover_control: "unchecked_locked_hover".to_string(),
            checked: false,
            hovered: false,
            radio_toggle_group: false,
            toggle_default_state: false,
            enable_directional_toggling: false,
            toggle_name: String::new(),
            toggle_name_hash: 0,
            toggle_group_forced_index: -1,
            toggle_group_default_selected: 0,
        }
    }
}

/// Attached `DropdownComponent` (`spec_02` §3.2).
#[derive(Debug, Clone, Default)]
pub struct DropdownComponent {
    pub dropdown_name: String,
    pub dropdown_content_control: String,
    pub dropdown_area: String,
}

/// Attached `SliderComponent` (`spec_02` §4.1).
#[derive(Debug, Clone)]
pub struct SliderComponent {
    pub slider_name: String,
    pub slider_box_control: String,
    pub default_control: String,
    pub hover_control: String,
    pub progress_control: String,
    pub progress_hover_control: String,
    pub background_control: String,
    pub background_hover_control: String,
    pub dragging: bool,
    pub drag_locked: bool,
    pub drag_start_pos: [f32; 2],
    /// `0 = horizontal`, `1 = vertical`.
    pub slider_direction: u8,
    pub slider_inverted: bool,
    pub normalized_value: f32,
    pub current_step: i32,
    pub slider_steps: i32,
    pub stepped: bool,
    pub slider_speed: f32,
    pub slider_timeout: f32,
    pub hovered: bool,
    pub slider_select_on_hover: bool,
}

impl Default for SliderComponent {
    fn default() -> Self {
        Self {
            slider_name: String::new(),
            slider_box_control: "slider_box".to_string(),
            default_control: "slider_bar_default".to_string(),
            hover_control: "slider_bar_hover".to_string(),
            progress_control: "slider_progress".to_string(),
            progress_hover_control: "slider_progress_hover".to_string(),
            background_control: "slider_background".to_string(),
            background_hover_control: "slider_background_hover".to_string(),
            dragging: false,
            drag_locked: false,
            drag_start_pos: [0.0, 0.0],
            slider_direction: 0,
            slider_inverted: false,
            normalized_value: 0.0,
            current_step: 0,
            slider_steps: 1,
            stepped: false,
            slider_speed: 1.0,
            slider_timeout: 0.0,
            hovered: false,
            slider_select_on_hover: false,
        }
    }
}

impl SliderComponent {
    pub fn current_value(&self) -> f32 {
        if self.stepped {
            self.current_step as f32
        } else {
            self.normalized_value
        }
    }
}

/// Attached `SliderBoxComponent` (`spec_02` §4.3).
#[derive(Debug, Clone)]
pub struct SliderBoxComponent {
    pub default_control: String,
    pub hover_control: String,
    pub locked_control: String,
    pub indent_control: String,
    pub hovered: bool,
    pub indented: bool,
}

impl Default for SliderBoxComponent {
    fn default() -> Self {
        Self {
            default_control: "default".to_string(),
            hover_control: "hover".to_string(),
            locked_control: "locked".to_string(),
            indent_control: "indent".to_string(),
            hovered: false,
            indented: false,
        }
    }
}

/// Bedrock `text_type` enum (`TextEditComponent + 24`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum TextType {
    #[default]
    ExtendedAscii = 0,
    IdentifierChars = 1,
    NumberChars = 2,
}

impl TextType {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "IdentifierChars" => Self::IdentifierChars,
            "NumberChars" => Self::NumberChars,
            _ => Self::ExtendedAscii,
        }
    }

    pub fn allows_char(self, ch: char) -> bool {
        match self {
            Self::ExtendedAscii => !ch.is_control(),
            Self::IdentifierChars => ch.is_ascii_alphanumeric() || ch == '_',
            Self::NumberChars => ch.is_ascii_digit() || ch == '-' || ch == '.',
        }
    }
}

/// Attached `TextEditComponent` (`spec_02` §5).
#[derive(Debug, Clone)]
pub struct TextEditComponent {
    pub text_box_name: String,
    pub text_control: String,
    pub place_holder_control: String,
    pub default_control: String,
    pub hover_control: String,
    pub pressed_control: String,
    pub locked_control: String,
    pub text: String,
    pub max_length: u32,
    pub constrain_to_rect: bool,
    pub enabled_newline: bool,
    pub text_type: TextType,
    pub can_be_deselected: bool,
    pub always_listening: bool,
    pub selected: bool,
    pub hovered: bool,
    pub hover_text_color: Option<[f32; 4]>,
    pub saved_text_color: Option<[f32; 4]>,
}

impl Default for TextEditComponent {
    fn default() -> Self {
        Self {
            text_box_name: String::new(),
            text_control: "display_text".to_string(),
            place_holder_control: "place_holder_control".to_string(),
            default_control: "default".to_string(),
            hover_control: "hover".to_string(),
            pressed_control: "pressed".to_string(),
            locked_control: "locked".to_string(),
            text: String::new(),
            max_length: 0,
            constrain_to_rect: false,
            enabled_newline: false,
            text_type: TextType::ExtendedAscii,
            can_be_deselected: true,
            always_listening: false,
            selected: false,
            hovered: false,
            hover_text_color: None,
            saved_text_color: None,
        }
    }
}

/// Attached `ScrollViewComponent` (`spec_02` §6).
#[derive(Debug, Clone)]
pub struct ScrollViewComponent {
    pub scroll_view_port: String,
    pub scroll_content: String,
    pub scrollbar_track: String,
    pub scrollbar_box: String,
    pub scroll_box_and_track_panel: String,
    pub scroll_speed: f32,
    pub gesture_control_enabled: bool,
    pub always_handle_scrolling: bool,
    pub touch_mode: bool,
    pub allow_scroll_even_when_content_fits: bool,
    pub scrollbar_always_visible: bool,
    pub can_scroll: bool,
    pub jump_to_bottom_on_update: bool,
    pub scroll_pos: f32,
    pub physics_pos: f32,
    pub velocity: f32,
    pub touch_drag_target_delta: f32,
    pub total_drag_distance: f32,
    pub is_touch_dragging: bool,
    pub dragging_thumb: bool,
    pub inertia_active: bool,
    pub scrollbar_active: bool,
    pub last_pointer_pos: [f32; 2],
    pub cached_content_extent: f32,
    /// Click suppression distance threshold (`5.0f`, `0x6f3d670`).
    pub drag_threshold: f32,
}

impl Default for ScrollViewComponent {
    fn default() -> Self {
        Self {
            scroll_view_port: "scrolling_view_port".to_string(),
            scroll_content: "scrolling_content".to_string(),
            scrollbar_track: "track".to_string(),
            scrollbar_box: "box".to_string(),
            scroll_box_and_track_panel: "bar_and_track".to_string(),
            scroll_speed: 1.0,
            gesture_control_enabled: false,
            always_handle_scrolling: false,
            touch_mode: false,
            allow_scroll_even_when_content_fits: true,
            scrollbar_always_visible: false,
            can_scroll: true,
            jump_to_bottom_on_update: false,
            scroll_pos: 0.0,
            physics_pos: 0.0,
            velocity: 0.0,
            touch_drag_target_delta: 0.0,
            total_drag_distance: 0.0,
            is_touch_dragging: false,
            dragging_thumb: false,
            inertia_active: false,
            scrollbar_active: false,
            last_pointer_pos: [0.0, 0.0],
            cached_content_extent: 0.0,
            drag_threshold: 5.0_f32,
        }
    }
}

/// `FocusContainerComponent` navigation mode (`0x6fcbf70`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum FocusNavMode {
    #[default]
    None = 0,
    Contained = 1,
    Stop = 2,
    Custom = 3,
}

impl FocusNavMode {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "contained" => Self::Contained,
            "stop" => Self::Stop,
            "custom" => Self::Custom,
            _ => Self::None,
        }
    }
}

/// Attached `FocusComponent` (`spec_02` §7.1).
#[derive(Debug, Clone)]
pub struct FocusComponent {
    pub default_focus_precedence: i32,
    pub focus_enabled: bool,
    pub focus_wrap_enabled: bool,
    pub focus_magnet_enabled: bool,
    pub focus_identifier: String,
    pub reset_on_focus_lost: bool,
    /// `[up, down, left, right]` explicit focus target identifiers.
    pub focus_change: [String; 4],
    pub focused: bool,
}

impl Default for FocusComponent {
    fn default() -> Self {
        Self {
            default_focus_precedence: 0,
            focus_enabled: false,
            focus_wrap_enabled: true,
            focus_magnet_enabled: false,
            focus_identifier: String::new(),
            reset_on_focus_lost: true,
            focus_change: [String::new(), String::new(), String::new(), String::new()],
            focused: false,
        }
    }
}

/// Attached `FocusContainerComponent` (`spec_02` §7.2).
#[derive(Debug, Clone, Default)]
pub struct FocusContainerComponent {
    /// `[up, down, left, right]` container nav modes.
    pub nav_modes: [FocusNavMode; 4],
}

/// Per-screen runtime pointer/keyboard interaction tracking state.
#[derive(Debug, Clone, Default)]
pub struct ScreenInputState {
    pub pointer_logical: [f32; 2],
    pub last_touch_down_logical: [f32; 2],
    pub pointer_down: bool,
    pub active_button: i32,
    pub hovered_controls: Vec<ControlId>,
    pub pressed_button: Option<ControlId>,
    pub active_slider: Option<ControlId>,
    pub active_scroll: Option<ControlId>,
    pub selected_text_edit: Option<ControlId>,
    pub focused_control: Option<ControlId>,
}

// ============================================================================
// Hit-Testing, Modal Search, Clipping Check (`spec_02` §1.3–§1.4)
// ============================================================================

/// Inclusive AABB check (`sub_6F40A64`).
#[inline]
pub fn point_in_control(tree: &mut VisualTree, id: ControlId, pos: [f32; 2]) -> bool {
    let gpos = tree.calculate_global_position(id);
    let Some(c) = tree.get(id) else {
        return false;
    };
    pos[0] >= gpos[0]
        && pos[0] <= gpos[0] + c.size[0]
        && pos[1] >= gpos[1]
        && pos[1] <= gpos[1] + c.size[1]
}

/// Exact Bedrock first-clipping-ancestor check (`0x6fd8804`):
/// walks upward to the FIRST ancestor with `clips_children == true`, tests AABB, and stops!
pub fn passes_clipping_ancestor(tree: &mut VisualTree, id: ControlId, pos: [f32; 2]) -> bool {
    let mut cur = tree.get(id).and_then(|c| c.parent);
    while let Some(anc) = cur {
        let clips = tree.get(anc).is_some_and(|c| c.clips_children);
        if clips {
            return point_in_control(tree, anc, pos);
        }
        cur = tree.get(anc).and_then(|c| c.parent);
    }
    true
}

/// Collect ALL interactive/input controls in descending cumulative `(effective_layer, dfs_order)`
/// matching Bedrock `ScreenView+104` (`0x74aba6c`).
///
/// Unlike [`collect_hit_order`], hidden subtrees are STILL traversed so controls with
/// `hover_enabled == false` (even inside hidden `OrePageCache` tabs or offscreen) still run
/// `InputComponent::handlePointerLocation` (`0x6fd7b20` else branch -> `consumed = false`)!
/// Returns `(ControlId, is_effectively_visible)`.
pub fn collect_hover_order(tree: &VisualTree) -> Vec<(ControlId, bool)> {
    let mut entries: Vec<(i32, usize, ControlId, bool, bool, bool, bool)> = Vec::new();
    let mut stack: Vec<(ControlId, i32, bool)> = vec![(tree.root, 0, true)];
    let mut dfs_idx = 0usize;

    while let Some((id, parent_layer, parent_visible)) = stack.pop() {
        let Some(c) = tree.get(id) else { continue };
        let eff_visible = parent_visible && c.visible_self;
        let eff_layer = parent_layer.saturating_add(c.layer);
        let is_modal = eff_visible && c.input.as_ref().is_some_and(|ic| ic.modal);
        let is_priority = c
            .input
            .as_ref()
            .is_some_and(|ic| ic.always_listen_to_input);
        let is_interactive = c.button.is_some()
            || c.toggle.is_some()
            || c.slider.is_some()
            || c.slider_box.is_some()
            || c.text_edit.is_some()
            || c.input.is_some();
        entries.push((
            eff_layer,
            dfs_idx,
            id,
            eff_visible,
            is_modal,
            is_priority,
            is_interactive,
        ));
        dfs_idx += 1;
        for &ch in c.children.iter().rev() {
            stack.push((ch, eff_layer, eff_visible));
        }
    }

    // Active visible modal (`0x7500d48`: strictly highest cumulative layer; ties keep earlier winner)
    let mut active_modal: Option<(i32, ControlId)> = None;
    for &(layer, _, id, _, is_modal, _, _) in &entries {
        if is_modal && active_modal.is_none_or(|(best_l, _)| layer > best_l) {
            active_modal = Some((layer, id));
        }
    }

    let mut filtered: Vec<(i32, usize, ControlId, bool)> = entries
        .into_iter()
        .filter(|&(_, _, id, _, _, is_priority, is_interactive)| {
            if !is_interactive {
                return false;
            }
            if is_priority {
                return true;
            }
            if let Some((_, modal_id)) = active_modal {
                tree.is_descendant_or_self(id, modal_id)
                    || tree
                        .get(id)
                        .and_then(|c| c.input.as_ref())
                        .is_some_and(|ic| ic.inline_modal)
            } else {
                true
            }
        })
        .map(|(l, idx, id, vis, _, _, _)| (l, idx, id, vis))
        .collect();

    filtered.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    filtered.into_iter().map(|(_, _, id, vis)| (id, vis)).collect()
}

/// Collect visible interactive controls ordered descending by cumulative `(effective_layer, dfs_order)`
/// (`0x74b0890` tie-break: later DFS wins on same layer), filtered by active `modal` (`0x74af014`).
pub fn collect_hit_order(tree: &VisualTree) -> Vec<ControlId> {
    collect_hit_order_with_layers(tree)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// Like [`collect_hit_order`], also returning each control's cumulative `effective_layer`.
pub fn collect_hit_order_with_layers(tree: &VisualTree) -> Vec<(ControlId, i32)> {
    let mut entries: Vec<(i32, usize, ControlId, bool, bool)> = Vec::new();
    let mut stack: Vec<(ControlId, i32)> = vec![(tree.root, 0)];
    let mut dfs_idx = 0usize;

    // Pre-order DFS accumulating cumulative layer
    while let Some((id, parent_layer)) = stack.pop() {
        let Some(c) = tree.get(id) else { continue };
        if !c.visible_self {
            continue;
        }
        let eff_layer = parent_layer.saturating_add(c.layer);
        let is_modal = c.input.as_ref().is_some_and(|ic| ic.modal);
        let is_priority = c
            .input
            .as_ref()
            .is_some_and(|ic| ic.always_listen_to_input);
        entries.push((eff_layer, dfs_idx, id, is_modal, is_priority));
        dfs_idx += 1;
        for &ch in c.children.iter().rev() {
            stack.push((ch, eff_layer));
        }
    }

    // Find active modal (`0x7500d48`: strictly highest cumulative layer; ties keep earlier winner)
    let mut active_modal: Option<(i32, ControlId)> = None;
    for &(layer, _, id, is_modal, _) in &entries {
        if is_modal {
            if active_modal.is_none_or(|(best_l, _)| layer > best_l) {
                active_modal = Some((layer, id));
            }
        }
    }

    let filtered: Vec<(i32, usize, ControlId)> = entries
        .into_iter()
        .filter(|&(_, _, id, _, is_priority)| {
            if is_priority {
                return true;
            }
            if let Some((_, modal_id)) = active_modal {
                tree.is_descendant_or_self(id, modal_id)
                    || tree
                        .get(id)
                        .and_then(|c| c.input.as_ref())
                        .is_some_and(|ic| ic.inline_modal)
            } else {
                true
            }
        })
        .map(|(l, idx, id, _, _)| (l, idx, id))
        .collect();

    // Sort descending by `(effective_layer, dfs_idx)` so higher layer and later DFS come FIRST!
    let mut sorted = filtered;
    sorted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    sorted.into_iter().map(|(layer, _, id)| (id, layer)).collect()
}

// ============================================================================
// Button, Toggle, Dropdown, Slider, TextEdit, ScrollView Helpers
// ============================================================================

/// Update `ButtonComponent` child visibility (`_updateVisuals`, `0x6fc451c`).
///
/// Precedence: `locked` (fallback to `default`) -> `pressed` -> `hover` -> `default`.
pub fn sync_button_visuals(tree: &mut VisualTree, btn_id: ControlId) {
    let (def_n, hov_n, prs_n, lck_n, pressed, hovered, locked) = {
        let Some(c) = tree.get(btn_id) else { return };
        let Some(b) = c.button.as_ref() else { return };
        (
            b.default_control.clone(),
            b.hover_control.clone(),
            b.pressed_control.clone(),
            b.locked_control.clone(),
            b.pressed,
            b.hovered,
            !(c.enabled_self && c.enabled_tree),
        )
    };

    let def_id = resolve_named_descendant(tree, btn_id, &def_n);
    let hov_id = resolve_named_descendant(tree, btn_id, &hov_n);
    let prs_id = resolve_named_descendant(tree, btn_id, &prs_n);
    let lck_id = resolve_named_descendant(tree, btn_id, &lck_n);

    let active = if locked {
        lck_id.or(def_id)
    } else if pressed {
        prs_id.or(def_id)
    } else if hovered {
        hov_id.or(def_id)
    } else {
        def_id
    };

    for cid in [def_id, hov_id, prs_id, lck_id].into_iter().flatten() {
        tree.set_visible(cid, Some(cid) == active);
    }
}

/// Reset button visual state specifically to `/default` (NetEase `SetTouchEnable` quirk, `spec_05` §2.2).
pub fn reset_button_visual_to_default(tree: &mut VisualTree, btn_id: ControlId) {
    let (def_n, hov_n, prs_n, lck_n) = {
        let Some(c) = tree.get(btn_id) else { return };
        let Some(b) = c.button.as_ref() else { return };
        (
            b.default_control.clone(),
            b.hover_control.clone(),
            b.pressed_control.clone(),
            b.locked_control.clone(),
        )
    };
    if let Some(b) = tree.get_mut(btn_id).and_then(|c| c.button.as_mut()) {
        b.pressed = false;
        b.hovered = false;
        b.pointer_inside_while_pressed = false;
    }
    let def_id = resolve_named_descendant(tree, btn_id, &def_n);
    let hov_id = resolve_named_descendant(tree, btn_id, &hov_n);
    let prs_id = resolve_named_descendant(tree, btn_id, &prs_n);
    let lck_id = resolve_named_descendant(tree, btn_id, &lck_n);
    for cid in [def_id, hov_id, prs_id, lck_id].into_iter().flatten() {
        tree.set_visible(cid, Some(cid) == def_id);
    }
}

/// Update `ToggleComponent` 8-state child visibility with NO fallback (`0x6f577d0`).
pub fn sync_toggle_visuals(tree: &mut VisualTree, id: ControlId) {
    let (names, checked, hovered, locked) = {
        let Some(c) = tree.get(id) else { return };
        let Some(t) = c.toggle.as_ref() else { return };
        (
            [
                t.unchecked_control.clone(),
                t.checked_control.clone(),
                t.unchecked_hover_control.clone(),
                t.checked_hover_control.clone(),
                t.unchecked_locked_control.clone(),
                t.checked_locked_control.clone(),
                t.unchecked_locked_hover_control.clone(),
                t.checked_locked_hover_control.clone(),
            ],
            t.checked,
            t.hovered,
            !(c.enabled_self && c.enabled_tree),
        )
    };

    let target_idx = (usize::from(locked) << 2) | (usize::from(hovered) << 1) | usize::from(checked);
    let ids: [Option<ControlId>; 8] =
        std::array::from_fn(|i| resolve_named_descendant(tree, id, &names[i]));
    let active = ids[target_idx];
    for cid in ids.into_iter().flatten() {
        tree.set_visible(cid, Some(cid) == active);
    }
}

/// Set toggle checked state, handle radio groups & dropdown positioning, emit `toggle_changed`.
pub fn set_toggle_state_internal(
    tree: &mut VisualTree,
    id: ControlId,
    checked: bool,
    screen_id: &str,
    events: &mut Vec<EngineEvent>,
) {
    let (radio, tname, thash, prev) = {
        let Some(t) = tree.get(id).and_then(|c| c.toggle.as_ref()) else {
            return;
        };
        (t.radio_toggle_group, t.toggle_name.clone(), t.toggle_name_hash, t.checked)
    };

    if radio && prev && !checked {
        return; // Clicking already-checked radio toggle does not uncheck (`spec_02` §3.1)
    }

    if let Some(c) = tree.get_mut(id) {
        if let Some(t) = &mut c.toggle {
            t.checked = checked;
        }
        c.property_bag
            .insert("#toggle_state".to_string(), json!(checked));
    }
    sync_toggle_visuals(tree, id);

    // Radio group: uncheck all sibling toggles sharing `toggle_name_hash` (`0x6f585a4`)
    if radio && checked {
        let all_ids = tree.dfs_preorder(tree.root);
        for other in all_ids {
            if other == id {
                continue;
            }
            let same_group = tree.get(other).and_then(|c| c.toggle.as_ref()).is_some_and(|t| {
                t.radio_toggle_group
                    && t.checked
                    && ((thash != 0 && t.toggle_name_hash == thash)
                        || (!tname.is_empty() && t.toggle_name == tname))
            });
            if same_group {
                if let Some(oc) = tree.get_mut(other) {
                    if let Some(ot) = &mut oc.toggle {
                        ot.checked = false;
                    }
                    oc.property_bag
                        .insert("#toggle_state".to_string(), json!(false));
                }
                sync_toggle_visuals(tree, other);
            }
        }
    }

    // Sibling DropdownComponent positioning (`0x6fcd788` -> `0x6fcd828`)
    update_dropdown_on_toggle(tree, id, checked);

    let path = tree.get_path(id);
    events.push(EngineEvent {
        kind: "toggle_changed".to_string(),
        screen_id: screen_id.to_string(),
        control_path: path,
        payload: json!({
            "state": checked,
            "toggle_name": tname,
            "binding_name": tname,
        }),
    });
    tree.bindings_dirty = true;
}

/// Update `DropdownComponent` content visibility & Y position (`0x6fcd828`).
fn update_dropdown_on_toggle(tree: &mut VisualTree, id: ControlId, opened: bool) {
    let (content_name, area_name) = match tree.get(id).and_then(|c| c.dropdown.as_ref()) {
        Some(d) => (d.dropdown_content_control.clone(), d.dropdown_area.clone()),
        None => return,
    };
    let content_id = resolve_named_descendant(tree, id, &content_name)
        .or_else(|| tree.find_descendant_by_name(tree.root, &content_name));
    if let Some(cid) = content_id {
        tree.set_visible(cid, opened);
        if opened {
            let area_id = resolve_named_descendant(tree, id, &area_name)
                .or_else(|| tree.find_descendant_by_name(tree.root, &area_name));
            if let Some(aid) = area_id {
                let owner_y = tree.calculate_global_position(id)[1];
                let content_h = tree.get(cid).map(|c| c.size[1]).unwrap_or(0.0);
                let area_y = tree.calculate_global_position(aid)[1];
                let area_h = tree.get(aid).map(|c| c.size[1]).unwrap_or(0.0);
                let target_y = if content_h >= area_h {
                    area_y + (area_h - content_h) * 0.5_f32
                } else if owner_y + content_h > area_y + area_h {
                    (area_y + area_h - content_h).max(area_y)
                } else {
                    owner_y.max(area_y)
                };
                if let Some(l) = tree.get_mut(cid).and_then(|c| c.layout.as_mut()) {
                    l.offset.y = LayoutAxisExpr::pixel(target_y - owner_y);
                    l.offset_delta[1] = 0.0;
                }
                tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
            }
        }
    }
}

/// Set slider value (`0x6f45dcc` / `spec_03` §6.1 Quirk #7) and sync progress clip & thumb offset.
pub fn set_slider_value_internal(tree: &mut VisualTree, id: ControlId, value: f32) {
    let (dragging, stepped, steps, size) = {
        let Some(c) = tree.get(id) else { return };
        let Some(s) = c.slider.as_ref() else { return };
        (s.dragging, s.stepped, s.slider_steps, c.size)
    };
    if dragging {
        return; // No-op while actively dragging (`spec_03` §6.1 Quirk #7)
    }

    let (norm, step_out, prop_val) = if stepped {
        if size[0] == 0.0 && size[1] == 0.0 {
            let max_idx = (steps - 1).max(1);
            let step = (value as i32).clamp(0, max_idx);
            let n = (step as f32) / (max_idx as f32);
            (n, step, step as f32)
        } else {
            let max_idx = (steps - 1).max(1);
            let step = (value as i32).clamp(0, max_idx);
            let n = (step as f32) / (max_idx as f32);
            (n, step, step as f32)
        }
    } else {
        let n = value.clamp(0.0_f32, 1.0_f32);
        (n, 0, n)
    };

    if let Some(c) = tree.get_mut(id) {
        if let Some(s) = &mut c.slider {
            s.normalized_value = norm;
            s.current_step = step_out;
        }
        c.property_bag
            .insert("#slider_value".to_string(), json!(prop_val));
    }
    sync_slider_visuals(tree, id);
}

/// Sync slider progress clip (`1.0 - norm`), thumb box position (`0x6f44584`), and hover bar swap.
pub fn sync_slider_visuals(tree: &mut VisualTree, id: ControlId) {
    let (
        norm,
        dir,
        inverted,
        hovered,
        dragging,
        track_size,
        box_n,
        def_n,
        hov_n,
        prog_n,
        prog_hov_n,
        bg_n,
        bg_hov_n,
    ) = {
        let Some(c) = tree.get(id) else { return };
        let Some(s) = c.slider.as_ref() else { return };
        (
            s.normalized_value,
            s.slider_direction,
            s.slider_inverted,
            s.hovered,
            s.dragging,
            c.size,
            s.slider_box_control.clone(),
            s.default_control.clone(),
            s.hover_control.clone(),
            s.progress_control.clone(),
            s.progress_hover_control.clone(),
            s.background_control.clone(),
            s.background_hover_control.clone(),
        )
    };

    // Progress clip_ratio = 1.0 - normalized_value (`0x6f46d54`).
    // Intentionally never modifies visibility on `slider_progress` / `slider_progress_hover`
    // so invisible slider sensors keep their visual children hidden across input & SetSliderValue.
    let clip_ratio = (1.0_f32 - norm).clamp(0.0_f32, 1.0_f32);
    for pn in [&prog_n, &prog_hov_n] {
        if let Some(pid) = resolve_named_descendant(tree, id, pn) {
            if let Some(sp) = tree.get_mut(pid).and_then(|c| c.sprite.as_mut()) {
                sp.clip_ratio = clip_ratio;
            }
        }
    }

    // Hover bar swap — preserve explicitly-hidden sensor bars (if both bars are already
    // `visible == false`, never force either back to `visible == true`).
    let def_id = resolve_named_descendant(tree, id, &def_n);
    let hov_id = resolve_named_descendant(tree, id, &hov_n);
    if let (Some(did), Some(hid)) = (def_id, hov_id) {
        let any_vis = tree.get(did).is_some_and(|c| c.visible_self)
            || tree.get(hid).is_some_and(|c| c.visible_self);
        if any_vis {
            tree.set_visible(did, !hovered && !dragging);
            tree.set_visible(hid, hovered || dragging);
        }
    } else {
        let bg_id = resolve_named_descendant(tree, id, &bg_n);
        let bgh_id = resolve_named_descendant(tree, id, &bg_hov_n);
        let any_bg_vis = bg_id.is_some_and(|bid| tree.get(bid).is_some_and(|c| c.visible_self))
            || bgh_id.is_some_and(|bid| tree.get(bid).is_some_and(|c| c.visible_self));
        if any_bg_vis {
            if let Some(bg) = bg_id {
                tree.set_visible(bg, !hovered);
            }
            if let Some(bgh) = bgh_id {
                tree.set_visible(bgh, hovered);
            }
        }
    }

    // Position `slider_box_control` centered at `(inverted ? 1 - norm : norm) * track_size` (`0x6f44584`).
    // Never alters `slider_box`'s own `visible_self` (and skips child-state visibility swaps when hidden).
    if let Some(box_id) = resolve_named_descendant(tree, id, &box_n) {
        let axis = if dir == 1 { 1usize } else { 0usize };
        let t = if inverted { 1.0_f32 - norm } else { norm };
        let thumb_sz = tree.get(box_id).map(|c| c.size).unwrap_or([0.0, 0.0]);
        let mut pos = tree.get(box_id).map(|c| c.position).unwrap_or([0.0, 0.0]);
        pos[axis] = t * track_size[axis] - thumb_sz[axis] * 0.5_f32;
        if axis == 0 {
            pos[1] = (track_size[1] - thumb_sz[1]) * 0.5_f32;
        } else {
            pos[0] = (track_size[0] - thumb_sz[0]) * 0.5_f32;
        }
        if let Some(l) = tree.get_mut(box_id).and_then(|c| c.layout.as_mut()) {
            l.offset.x = LayoutAxisExpr::pixel(pos[0]);
            l.offset.y = LayoutAxisExpr::pixel(pos[1]);
        }
        tree.set_position_from_layout(box_id, pos);
        if let Some(sb) = tree.get_mut(box_id).and_then(|c| c.slider_box.as_mut()) {
            sb.hovered = hovered;
            sb.indented = dragging;
        }
        if tree.get(box_id).is_some_and(|c| c.visible_self) {
            sync_slider_box_visuals(tree, box_id);
        }
    }
}

fn sync_slider_box_visuals(tree: &mut VisualTree, box_id: ControlId) {
    let (def_n, hov_n, lck_n, ind_n, hovered, indented, locked) = {
        let Some(c) = tree.get(box_id) else { return };
        let Some(sb) = c.slider_box.as_ref() else { return };
        (
            sb.default_control.clone(),
            sb.hover_control.clone(),
            sb.locked_control.clone(),
            sb.indent_control.clone(),
            sb.hovered,
            sb.indented,
            !(c.enabled_self && c.enabled_tree),
        )
    };
    let def_id = resolve_named_descendant(tree, box_id, &def_n);
    let hov_id = resolve_named_descendant(tree, box_id, &hov_n);
    let lck_id = resolve_named_descendant(tree, box_id, &lck_n);
    let ind_id = resolve_named_descendant(tree, box_id, &ind_n);
    let state_ids = [def_id, hov_id, lck_id, ind_id];
    let any_state_vis = state_ids
        .into_iter()
        .flatten()
        .any(|cid| tree.get(cid).is_some_and(|c| c.visible_self));
    if !any_state_vis {
        return;
    }
    let active = if locked {
        lck_id.or(def_id)
    } else if indented {
        ind_id.or(hov_id).or(def_id)
    } else if hovered {
        hov_id.or(def_id)
    } else {
        def_id
    };
    for cid in state_ids.into_iter().flatten() {
        tree.set_visible(cid, Some(cid) == active);
    }
}

/// Handle slider pointer movement (`_handleSliderMove`, `0x6f4629c`).
fn update_slider_from_pointer(
    tree: &mut VisualTree,
    id: ControlId,
    pointer_logical: [f32; 2],
    screen_id: &str,
    finished: bool,
    events: &mut Vec<EngineEvent>,
) {
    let gpos = tree.calculate_global_position(id);
    let (track_size, dir, inverted, stepped, steps, sname) = {
        let Some(c) = tree.get(id) else { return };
        let Some(s) = c.slider.as_ref() else { return };
        (
            c.size,
            s.slider_direction,
            s.slider_inverted,
            s.stepped,
            s.slider_steps,
            s.slider_name.clone(),
        )
    };
    let axis = if dir == 1 { 1usize } else { 0usize };
    let tsize = track_size[axis].max(1e-4_f32);
    let tpos = gpos[axis];
    let clamped = pointer_logical[axis].clamp(tpos, tpos + tsize);
    let offset = clamped - (tpos + tsize * 0.5_f32);
    let mut norm = (offset / tsize) + 0.5_f32;
    if inverted {
        norm = 1.0_f32 - norm;
    }

    let (final_norm, step_out, emitted_val) = if stepped {
        let max_idx = (steps - 1).max(1) as f32;
        let step = (norm * max_idx + 0.5_f32).floor().clamp(0.0, max_idx) as i32;
        ((step as f32) / max_idx, step, step as f32)
    } else {
        let n = norm.clamp(0.0_f32, 1.0_f32);
        (n, 0, n)
    };

    if let Some(c) = tree.get_mut(id) {
        if let Some(s) = &mut c.slider {
            s.normalized_value = final_norm;
            s.current_step = step_out;
        }
        c.property_bag
            .insert("#slider_value".to_string(), json!(emitted_val));
    }
    sync_slider_visuals(tree, id);

    let path = tree.get_path(id);
    events.push(EngineEvent {
        kind: if finished {
            "slider_finished".to_string()
        } else {
            "slider_changed".to_string()
        },
        screen_id: screen_id.to_string(),
        control_path: path,
        payload: json!({
            "value": emitted_val,
            "is_finish": finished,
            "binding_name": sname,
        }),
    });
}

/// Set TextEdit content & sync `text_control` (`display_text`), `#item_name`, and placeholder visibility.
pub fn set_text_edit_content(tree: &mut VisualTree, id: ControlId, text: &str) {
    let (max_len, text_ctrl_name, ph_ctrl_name, selected) = {
        let Some(te) = tree.get(id).and_then(|c| c.text_edit.as_ref()) else {
            return;
        };
        (
            te.max_length,
            te.text_control.clone(),
            te.place_holder_control.clone(),
            te.selected,
        )
    };
    let clamped: String = if max_len > 0 {
        text.chars().take(max_len as usize).collect()
    } else {
        text.to_string()
    };

    if let Some(c) = tree.get_mut(id) {
        if let Some(te) = &mut c.text_edit {
            te.text = clamped.clone();
        }
        c.property_bag
            .insert("#item_name".to_string(), json!(clamped));
    }
    if let Some(tc_id) = resolve_named_descendant(tree, id, &text_ctrl_name) {
        if let Some(c) = tree.get_mut(tc_id) {
            if let Some(tc) = &mut c.text {
                tc.raw_text = clamped.clone();
                tc.resolved_text = clamped.clone();
                tc.wrapped_text = clamped.clone();
                tc.text_dirty = true;
                tc.measure_cache = None;
                tc.layout_cache = Default::default();
            }
            c.property_bag
                .insert("#item_name".to_string(), json!(clamped));
        }
    }
    if let Some(ph_id) = resolve_named_descendant(tree, id, &ph_ctrl_name) {
        let show_ph = !selected && clamped.is_empty();
        tree.set_visible(ph_id, show_ph);
    }
    tree.bindings_dirty = true;
    tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
}

/// Select or deselect a `TextEditComponent` (`0x6f525a4`, `0x6f52020`).
pub fn set_text_edit_selected(tree: &mut VisualTree, id: ControlId, selected: bool) {
    let (can_deselect, text_ctrl_name, ph_ctrl_name, def_n, hov_n, prs_n, lck_n, text_empty, hovered) = {
        let Some(c) = tree.get(id) else { return };
        let Some(te) = c.text_edit.as_ref() else { return };
        (
            te.can_be_deselected,
            te.text_control.clone(),
            te.place_holder_control.clone(),
            te.default_control.clone(),
            te.hover_control.clone(),
            te.pressed_control.clone(),
            te.locked_control.clone(),
            te.text.is_empty(),
            te.hovered,
        )
    };
    if !selected && !can_deselect {
        return;
    }

    if let Some(c) = tree.get_mut(id) {
        c.selected = selected;
        if let Some(te) = &mut c.text_edit {
            te.selected = selected;
        }
        c.property_bag
            .insert("#text_edit_selected".to_string(), json!(selected));
    }
    // Sync `#text_edit_selected` onto `display_text` so OreUI's sibling view bindings evaluate accurately!
    if let Some(tc_id) = resolve_named_descendant(tree, id, &text_ctrl_name) {
        if let Some(c) = tree.get_mut(tc_id) {
            c.selected = selected;
            c.property_bag
                .insert("#text_edit_selected".to_string(), json!(selected));
            if let Some(tc) = &mut c.text {
                tc.track_caret = selected;
            }
        }
        tree.set_visible(tc_id, true);
    }
    if let Some(ph_id) = resolve_named_descendant(tree, id, &ph_ctrl_name) {
        tree.set_visible(ph_id, !selected && text_empty);
    }

    let locked = !tree
        .get(id)
        .is_some_and(|c| c.enabled_self && c.enabled_tree);
    let def_id = resolve_named_descendant(tree, id, &def_n);
    let hov_id = resolve_named_descendant(tree, id, &hov_n);
    let prs_id = resolve_named_descendant(tree, id, &prs_n);
    let lck_id = resolve_named_descendant(tree, id, &lck_n);
    let active = if locked {
        lck_id.or(def_id)
    } else if selected {
        prs_id.or(hov_id).or(def_id)
    } else if hovered {
        hov_id.or(def_id)
    } else {
        def_id
    };
    for cid in [def_id, hov_id, prs_id, lck_id].into_iter().flatten() {
        tree.set_visible(cid, Some(cid) == active);
    }
    tree.bindings_dirty = true;
}

/// Deselect a currently selected `TextEditComponent` and emit `edit_finished` (`BF_EditFinished`)
/// if it actually transitioned from selected -> unselected.
pub fn deselect_text_edit_and_emit(
    tree: &mut VisualTree,
    id: ControlId,
    screen_id: &str,
    events: &mut Vec<EngineEvent>,
) -> bool {
    let Some((was_selected, cur_text, tb_name)) = tree.get(id).and_then(|c| {
        let te = c.text_edit.as_ref()?;
        Some((c.selected || te.selected, te.text.clone(), te.text_box_name.clone()))
    }) else {
        return false;
    };
    set_text_edit_selected(tree, id, false);
    let now_selected = tree
        .get(id)
        .is_some_and(|c| c.selected || c.text_edit.as_ref().is_some_and(|te| te.selected));
    if was_selected && !now_selected {
        let path = tree.get_path(id);
        events.push(EngineEvent {
            kind: "edit_finished".to_string(),
            screen_id: screen_id.to_string(),
            control_path: path,
            payload: json!({
                "text": cur_text,
                "Text": cur_text,
                "Finish": false,
                "Mode": "Cancel",
                "CollectionIndex": 0,
                "binding_name": tb_name,
            }),
        });
        return true;
    }
    false
}

/// Official NetEase ModSDK `ScreenNode.SetSelectControl(component_path, enable)` implementation.
///
/// - `enable == true`: requires target `TextEditComponent` to exist, be effectively enabled, and
///   have `focus_enabled == true`. Deselects any different currently-selected `TextEditComponent`
///   (emitting `edit_finished`), selects target (`mSelected = true`, `#text_edit_selected = true`),
///   and updates `input_state.selected_text_edit`.
/// - `enable == false`: if target is currently selected, deselects it, clears
///   `input_state.selected_text_edit`, and emits `edit_finished` (`BF_EditFinished`).
pub fn set_select_control(
    tree: &mut VisualTree,
    input_state: &mut ScreenInputState,
    screen_id: &str,
    id: ControlId,
    enable: bool,
    events: &mut Vec<EngineEvent>,
) -> bool {
    let Some((has_edit, enabled, focus_enabled)) = tree.get(id).map(|c| {
        (
            c.text_edit.is_some(),
            c.enabled_self && c.enabled_tree,
            c.focus.as_ref().is_some_and(|f| f.focus_enabled),
        )
    }) else {
        return false;
    };
    if !has_edit {
        return false;
    }

    if enable {
        if !enabled || !focus_enabled {
            return false;
        }
        if let Some(old_id) = input_state.selected_text_edit {
            if old_id != id {
                deselect_text_edit_and_emit(tree, old_id, screen_id, events);
            }
        }
        set_text_edit_selected(tree, id, true);
        input_state.selected_text_edit = Some(id);
        true
    } else {
        let is_selected = input_state.selected_text_edit == Some(id)
            || tree
                .get(id)
                .is_some_and(|c| c.selected || c.text_edit.as_ref().is_some_and(|te| te.selected));
        if is_selected {
            deselect_text_edit_and_emit(tree, id, screen_id, events);
            if tree.get(id).is_none_or(|c| !c.selected)
                && input_state.selected_text_edit == Some(id)
            {
                input_state.selected_text_edit = None;
            }
        }
        true
    }
}

/// Process a character typed into a `TextEditComponent` (`_processChar`, `0x6f53414`).
pub fn process_text_edit_char(
    tree: &mut VisualTree,
    id: ControlId,
    ch: char,
    screen_id: &str,
    font_engine: Option<&FontEngine>,
    events: &mut Vec<EngineEvent>,
) -> bool {
    let (enabled, enabled_newline, max_len, text_type, constrain, cur_text, tb_name, tc_name) = {
        let Some(c) = tree.get(id) else { return false };
        let Some(te) = c.text_edit.as_ref() else {
            return false;
        };
        (
            c.enabled_self && c.enabled_tree,
            te.enabled_newline,
            te.max_length,
            te.text_type,
            te.constrain_to_rect,
            te.text.clone(),
            te.text_box_name.clone(),
            te.text_control.clone(),
        )
    };
    if !enabled {
        return false;
    }

    let path = tree.get_path(id);

    // Return / Enter (`\n` or `\r`)
    if ch == '\n' || ch == '\r' {
        if !enabled_newline {
            set_text_edit_selected(tree, id, false);
            events.push(EngineEvent {
                kind: "edit_finished".to_string(),
                screen_id: screen_id.to_string(),
                control_path: path,
                payload: json!({
                    "text": cur_text,
                    "Text": cur_text,
                    "Finish": true,
                    "Mode": "Finished",
                    "CollectionIndex": 0,
                    "binding_name": tb_name,
                }),
            });
            return true;
        }
    }

    let mut next_text = cur_text.clone();
    if ch == '\x08' {
        // Backspace: pop 1 UTF-8 codepoint
        next_text.pop();
    } else if ch == '\n' || ch == '\r' {
        next_text.push('\n');
    } else if text_type.allows_char(ch) {
        next_text.push(ch);
    } else {
        return false;
    }

    // `_canFitText` (`0x6f531c8`): max_length & constrain_to_rect
    if max_len > 0 && next_text.chars().count() > max_len as usize {
        return false;
    }
    if constrain {
        if let (Some(fe), Some(tc_id)) = (font_engine, resolve_named_descendant(tree, id, &tc_name)) {
            if let Some(c) = tree.get(tc_id) {
                if let Some(tc) = &c.text {
                    if c.size[0] > 0.0 && c.size[1] > 0.0 {
                        let m = fe.measure_text(
                            &tc.font_type,
                            &next_text,
                            &MeasureOptions {
                                font_size: tc.font_size,
                                font_scale_factor: tc.font_scale_factor,
                                line_padding: tc.line_padding,
                                max_width: c.size[0],
                                max_height: c.size[1],
                                track_caret: true,
                                ..MeasureOptions::default()
                            },
                        );
                        if m.height > c.size[1] + 0.5_f32 {
                            return false;
                        }
                    }
                }
            }
        }
    }

    set_text_edit_content(tree, id, &next_text);
    events.push(EngineEvent {
        kind: "edit_changed".to_string(),
        screen_id: screen_id.to_string(),
        control_path: path,
        payload: json!({
            "text": next_text,
            "Text": next_text,
            "Finish": false,
            "Mode": "Changed",
            "CollectionIndex": 0,
            "binding_name": tb_name,
        }),
    });
    true
}

/// Detect scroll axis from `scrollbar_box`'s `LayoutComponent::draggable` (`0x6fda444`).
/// Returns `0` for horizontal, `1` for vertical (default).
pub fn scroll_view_axis(tree: &VisualTree, sv_id: ControlId) -> usize {
    let box_name = tree
        .get(sv_id)
        .and_then(|c| c.scroll_view.as_ref())
        .map(|sv| sv.scrollbar_box.as_str())
        .unwrap_or("box");
    let drag = resolve_named_descendant(tree, sv_id, box_name)
        .and_then(|bid| tree.get(bid))
        .and_then(|c| c.layout.as_ref())
        .map(|l| l.draggable)
        .unwrap_or(Draggable::Vertical);
    if drag == Draggable::Horizontal {
        0
    } else {
        1
    }
}

/// Resolve `(viewport_id, content_id, track_id, box_id, panel_id)` for a `ScrollViewComponent`.
pub fn resolve_scroll_parts(
    tree: &VisualTree,
    sv_id: ControlId,
) -> (
    Option<ControlId>,
    Option<ControlId>,
    Option<ControlId>,
    Option<ControlId>,
    Option<ControlId>,
) {
    let Some(sv) = tree.get(sv_id).and_then(|c| c.scroll_view.as_ref()) else {
        return (None, None, None, None, None);
    };
    let vp = resolve_named_descendant(tree, sv_id, &sv.scroll_view_port);
    let content = resolve_named_descendant(tree, sv_id, &sv.scroll_content);
    let track = resolve_named_descendant(tree, sv_id, &sv.scrollbar_track);
    let sbox = resolve_named_descendant(tree, sv_id, &sv.scrollbar_box);
    let panel = resolve_named_descendant(tree, sv_id, &sv.scroll_box_and_track_panel);
    (vp, content, track, sbox, panel)
}

/// Synchronize scroll view content offset (with exact 1/8px quantization `0x6f40e64`),
/// thumb min 10% sizing (`0x6f3e918`), thumb offset, and PropertyBag bindings!
pub fn sync_scroll_view_layout(tree: &mut VisualTree, sv_id: ControlId) {
    let axis = scroll_view_axis(tree, sv_id);
    let (vp_id, content_id, track_id, box_id, panel_id) = resolve_scroll_parts(tree, sv_id);
    let vp_extent = vp_id
        .and_then(|i| tree.get(i))
        .map(|c| c.size[axis])
        .unwrap_or_else(|| tree.get(sv_id).map(|c| c.size[axis]).unwrap_or(0.0));
    let content_extent = content_id
        .and_then(|i| tree.get(i))
        .map(|c| c.size[axis])
        .unwrap_or(0.0);
    let track_extent = track_id
        .and_then(|i| tree.get(i))
        .map(|c| c.size[axis])
        .unwrap_or(vp_extent);

    let max_scroll = (content_extent - vp_extent).max(0.0_f32);

    // Check `#force_scroll_to_end` (`0x6f40e64`)
    let force_end = tree
        .get(sv_id)
        .and_then(|c| c.property_bag.get("#force_scroll_to_end"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if force_end {
        if let Some(c) = tree.get_mut(sv_id) {
            c.property_bag
                .insert("#force_scroll_to_end".to_string(), json!(false));
            if let Some(sv) = &mut c.scroll_view {
                sv.scroll_pos = max_scroll;
                sv.physics_pos = max_scroll;
            }
        }
    }

    let (scroll_pos, always_vis, is_dragging) = match tree.get_mut(sv_id).and_then(|c| c.scroll_view.as_mut()) {
        Some(sv) => {
            sv.cached_content_extent = content_extent;
            if sv.jump_to_bottom_on_update {
                sv.scroll_pos = max_scroll;
                sv.physics_pos = max_scroll;
            }
            if !sv.is_touch_dragging && !sv.inertia_active {
                sv.scroll_pos = sv.scroll_pos.clamp(0.0_f32, max_scroll);
                sv.physics_pos = sv.scroll_pos;
            }
            (sv.scroll_pos, sv.scrollbar_always_visible, sv.is_touch_dragging)
        }
        None => return,
    };

    // Exact 1/8px quantization (`vcvts_n_s32_f32(pos, 3)`, `0x6f40e64`)
    let quantized_pos = ((scroll_pos * 8.0_f32).trunc() as i32 as f32) / 8.0_f32;

    if let Some(cid) = content_id {
        let mut pos = tree.get(cid).map(|c| c.position).unwrap_or([0.0, 0.0]);
        pos[axis] = -quantized_pos;
        if let Some(l) = tree.get_mut(cid).and_then(|c| c.layout.as_mut()) {
            if axis == 0 {
                l.offset.x = LayoutAxisExpr::pixel(-quantized_pos);
            } else {
                l.offset.y = LayoutAxisExpr::pixel(-quantized_pos);
            }
        }
        tree.set_position_from_layout(cid, pos);
    }

    // Thumb sizing (`0x6f3e918`, min 10% of track!)
    let ratio = if content_extent <= 0.0_f32 {
        1.0_f32
    } else {
        (vp_extent / content_extent).clamp(0.1_f32, 1.0_f32)
    };
    let bar_visible = ratio < 1.0_f32 || always_vis;
    if let Some(pid) = panel_id {
        if !bar_visible && !always_vis {
            tree.set_visible(pid, false);
        } else {
            tree.set_visible(pid, true);
        }
    }

    let thumb_size = (track_extent * ratio).max(0.0_f32);
    if let Some(bid) = box_id {
        if let Some(bc) = tree.get_mut(bid) {
            if !bc.lock_size_by_modsdk {
                bc.size[axis] = thumb_size;
            }
        }
        let pos_ratio = if max_scroll <= 0.5_f32 {
            if is_dragging {
                0.0_f32
            } else {
                1.0_f32
            }
        } else {
            (quantized_pos / max_scroll).clamp(0.0_f32, 1.0_f32)
        };
        let thumb_offset = (track_extent - thumb_size).max(0.0_f32) * pos_ratio;
        let mut bpos = tree.get(bid).map(|c| c.position).unwrap_or([0.0, 0.0]);
        bpos[axis] = thumb_offset;
        tree.set_position_from_layout(bid, bpos);
    }

    let hit_bottom = ratio >= 1.0_f32 || quantized_pos >= max_scroll;
    let scrolled_to_end = scroll_pos >= max_scroll;
    if let Some(c) = tree.get_mut(sv_id) {
        c.property_bag
            .insert("#scroll_bar_visible".to_string(), json!(bar_visible));
        c.property_bag
            .insert("#scrollbar_hit_bottom".to_string(), json!(hit_bottom));
        c.property_bag
            .insert("#scrolled_to_end".to_string(), json!(scrolled_to_end));
    }
}

/// Set scroll position (clamped `[0, max_scroll]`) and sync content/thumb.
pub fn set_scroll_pos_internal(tree: &mut VisualTree, sv_id: ControlId, pos: f32) {
    let axis = scroll_view_axis(tree, sv_id);
    let (vp_id, content_id, _, _, _) = resolve_scroll_parts(tree, sv_id);
    let vp_extent = vp_id
        .and_then(|i| tree.get(i))
        .map(|c| c.size[axis])
        .unwrap_or_else(|| tree.get(sv_id).map(|c| c.size[axis]).unwrap_or(0.0));
    let content_extent = content_id
        .and_then(|i| tree.get(i))
        .map(|c| c.size[axis])
        .unwrap_or(0.0);
    let max_scroll = (content_extent - vp_extent).max(0.0_f32);
    let clamped = pos.clamp(0.0_f32, max_scroll);
    if let Some(sv) = tree.get_mut(sv_id).and_then(|c| c.scroll_view.as_mut()) {
        sv.scroll_pos = clamped;
        sv.physics_pos = clamped;
        sv.velocity = 0.0;
        sv.inertia_active = false;
    }
    sync_scroll_view_layout(tree, sv_id);
}

/// Variable-dt ScrollView spring/inertia/overscroll physics step (`0x6f41460`).
pub fn tick_scroll_views(tree: &mut VisualTree, dt: f32) {
    if dt <= 0.0 || !dt.is_finite() {
        return;
    }
    let dt_clamped = dt.min(0.25_f32);
    let order = tree.scroll_view_controls_cached();
    if order.is_empty() {
        return;
    }

    for id in order {
        let active = tree
            .get(id)
            .and_then(|c| c.scroll_view.as_ref())
            .is_some_and(|sv| sv.is_touch_dragging || sv.inertia_active);
        if !active {
            continue;
        }
        let axis = scroll_view_axis(tree, id);
        let (vp_id, content_id, _, _, _) = resolve_scroll_parts(tree, id);
        let vp_extent = vp_id
            .and_then(|i| tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or_else(|| tree.get(id).map(|c| c.size[axis]).unwrap_or(0.0));
        let content_extent = content_id
            .and_then(|i| tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or(0.0);
        let max_scroll = (content_extent - vp_extent).max(0.0_f32);
        let overscroll = (vp_extent * 0.25_f32).max(0.0_f32);

        if let Some(sv) = tree.get_mut(id).and_then(|c| c.scroll_view.as_mut()) {
            let mut rem = dt_clamped;
            while rem > 1e-6_f32 {
                let step = rem.min(0.01_f32);
                rem -= step;

                if sv.is_touch_dragging {
                    // Critically damped spring k=1000, c=63.245552 toward target
                    let target = sv.physics_pos + sv.touch_drag_target_delta;
                    let disp = target - sv.physics_pos;
                    let acc = 1000.0_f32 * disp - 63.245552_f32 * sv.velocity;
                    sv.velocity = (sv.velocity + acc * step).clamp(-2000.0_f32, 2000.0_f32);
                    sv.physics_pos = (sv.physics_pos + sv.velocity * step)
                        .clamp(-overscroll, max_scroll + overscroll);
                    sv.touch_drag_target_delta *= (1.0_f32 - step * 20.0_f32).max(0.0);
                } else if sv.physics_pos < 0.0_f32 || sv.physics_pos > max_scroll {
                    // Overscroll return spring k=300, c=34.641018
                    let boundary = sv.physics_pos.clamp(0.0_f32, max_scroll);
                    let disp = boundary - sv.physics_pos;
                    let acc = 300.0_f32 * disp - 34.641018_f32 * sv.velocity;
                    sv.velocity = (sv.velocity + acc * step).clamp(-2000.0_f32, 2000.0_f32);
                    sv.physics_pos = (sv.physics_pos + sv.velocity * step)
                        .clamp(-overscroll, max_scroll + overscroll);
                    if disp.abs() < 0.05_f32 && sv.velocity.abs() < 1.0_f32 {
                        sv.physics_pos = boundary;
                        sv.velocity = 0.0;
                        sv.inertia_active = false;
                        break;
                    }
                } else {
                    // Friction deceleration 200.0 px/s^2
                    let decel = 200.0_f32 * step;
                    if sv.velocity.abs() <= decel {
                        sv.velocity = 0.0;
                        sv.inertia_active = false;
                        break;
                    }
                    sv.velocity -= sv.velocity.signum() * decel;
                    sv.physics_pos = (sv.physics_pos + sv.velocity * step)
                        .clamp(-overscroll, max_scroll + overscroll);
                }
            }
            sv.scroll_pos = sv.physics_pos;
        }
        sync_scroll_view_layout(tree, id);
    }
}

/// Helper: resolve a descendant control by exact `name` (direct child first, then subtree DFS).
pub fn resolve_named_descendant(
    tree: &VisualTree,
    owner: ControlId,
    name: &str,
) -> Option<ControlId> {
    if name.is_empty() {
        return None;
    }
    if let Some(c) = tree.get(owner) {
        for &ch in &c.children {
            if tree.get(ch).is_some_and(|n| n.name == name) {
                return Some(ch);
            }
        }
    }
    tree.find_descendant_by_name(owner, name)
}

/// Build NetEase Touch event callback dict (`0x990267c`, `spec_02` §2.3).
fn build_touch_payload(
    tree: &VisualTree,
    ctrl_id: ControlId,
    button_state: i32,
    touch_event: i32,
    pos: [f32; 2],
) -> Value {
    let path = tree.get_path(ctrl_id);
    let bag = tree.get(ctrl_id).map(|c| &c.property_bag);
    let coll_name = bag
        .and_then(|b| b.get("#collection_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let coll_idx = bag
        .and_then(|b| b.get("#collection_index"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    json!({
        "#collection_name": coll_name,
        "#collection_index": coll_idx,
        "ButtonState": button_state,
        "ButtonStateNew": button_state,
        "TouchEvent": touch_event,
        "PrevButtonDownID": "-1",
        "TouchPosX": pos[0],
        "TouchPosY": pos[1],
        "TouchId": 0,
        "ButtonPath": path,
    })
}

/// Build NetEase Hover event callback dict (`0x99036d0`, `spec_02` §2.3).
fn build_hover_payload(tree: &VisualTree, ctrl_id: ControlId, is_hover_in: bool, pos: [f32; 2]) -> Value {
    let path = tree.get_path(ctrl_id);
    if is_hover_in {
        json!({
            "isHoverIn": true,
            "PrevButtonDownID": "-1",
            "TouchPosX": pos[0],
            "TouchPosY": pos[1],
            "ButtonPath": path,
        })
    } else {
        // TouchPosX / TouchPosY omitted when isHoverIn == false (`0x990396c`)!
        json!({
            "isHoverIn": false,
            "PrevButtonDownID": "-1",
            "ButtonPath": path,
        })
    }
}

// ============================================================================
// Top-Level Input Injection Handlers (`ScreenView` input pipeline)
// ============================================================================

/// Inject pointer move (`logical_pos` in GUI units).
pub fn handle_pointer_move(
    tree: &mut VisualTree,
    input_state: &mut ScreenInputState,
    input_mode: InputMode,
    screen_id: &str,
    logical_pos: [f32; 2],
    events: &mut Vec<EngineEvent>,
) {
    let prev_pos = input_state.pointer_logical;
    input_state.pointer_logical = logical_pos;
    let delta = [logical_pos[0] - prev_pos[0], logical_pos[1] - prev_pos[1]];

    // 1. Active slider drag (`0x6f44da4`: 1.0px main-axis drag lock / orthogonal cancel)
    if let Some(sid) = input_state.active_slider {
        if let Some(c) = tree.get(sid) {
            if let Some(s) = &c.slider {
                let axis = if s.slider_direction == 1 { 1 } else { 0 };
                let cross = 1 - axis;
                let total_main = (logical_pos[axis] - s.drag_start_pos[axis]).abs();
                let total_cross = (logical_pos[cross] - s.drag_start_pos[cross]).abs();
                let mut locked = s.drag_locked;
                let mut aborted = false;
                if !locked {
                    if total_cross > 1.0_f32 {
                        aborted = true;
                    } else if total_main > 1.0_f32 {
                        locked = true;
                    }
                }
                if aborted {
                    if let Some(sl) = tree.get_mut(sid).and_then(|x| x.slider.as_mut()) {
                        sl.dragging = false;
                        sl.drag_locked = false;
                    }
                    sync_slider_visuals(tree, sid);
                    input_state.active_slider = None;
                } else if locked {
                    if let Some(sl) = tree.get_mut(sid).and_then(|x| x.slider.as_mut()) {
                        sl.drag_locked = true;
                    }
                    update_slider_from_pointer(tree, sid, logical_pos, screen_id, false, events);
                    return;
                }
            }
        }
    }

    // 2. Active scroll view drag (`0x6f3f56c`)
    if let Some(sv_id) = input_state.active_scroll {
        let axis = scroll_view_axis(tree, sv_id);
        let (vp_id, content_id, track_id, _, _) = resolve_scroll_parts(tree, sv_id);
        let vp_ext = vp_id
            .and_then(|i| tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or_else(|| tree.get(sv_id).map(|c| c.size[axis]).unwrap_or(0.0));
        let content_ext = content_id
            .and_then(|i| tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or(0.0);
        let track_ext = track_id
            .and_then(|i| tree.get(i))
            .map(|c| c.size[axis])
            .unwrap_or(1.0)
            .max(1.0);

        let mut handled_thumb = false;
        let mut new_thumb_pos = 0.0_f32;
        if let Some(sv) = tree.get_mut(sv_id).and_then(|c| c.scroll_view.as_mut()) {
            if sv.can_scroll
                && (content_ext > vp_ext || sv.allow_scroll_even_when_content_fits)
            {
                if sv.dragging_thumb {
                    new_thumb_pos = sv.scroll_pos + (delta[axis] * content_ext) / track_ext;
                    handled_thumb = true;
                } else if sv.is_touch_dragging
                    && (sv.touch_mode
                        || sv.gesture_control_enabled
                        || input_mode == InputMode::Touch)
                {
                    sv.touch_drag_target_delta -= delta[axis];
                    sv.total_drag_distance += delta[axis].abs();
                }
            }
        }
        if handled_thumb {
            set_scroll_pos_internal(tree, sv_id, new_thumb_pos);
            return;
        }
    }

    // 3. Active pressed button move / move-in / move-out tracking
    //    Strict Windows 3.11 semantics (`spec_02_win311_delta` §2.1–§2.2):
    //    - `ButtonComponent::receive` (`0x147989fc0`) Event 6 (Hover): dragging OUT while held
    //      clears `mPressed = 0` (skin pops UP to `/default`); dragging BACK IN sets `mHovered = 1`
    //      in Mouse mode while leaving `mPressed = 0` (skin stays RAISED `/hover`, NEVER `/pressed`!).
    //    - `GestureComponent::receive` (`0x147549250`) Case 6 (Hover): `TouchMoveIn(5)` /
    //      `TouchMoveOut(6)` ONLY fire when the control actually owns a `GestureComponent` with
    //      `handle_button_move_event == true`!
    //    - `GestureComponent::receive` (`0x147549250`) Case 7 + `checkMultiTouch` (`0x1475499b0`):
    //      `TouchMove(4)` is DOUBLE-BLOCKED in PC Mouse mode (`enable_multi_touch == 0` AND
    //      `currentTouchId == -1`); it ONLY fires in `InputMode::Touch` when `GestureComponent`
    //      has `tracking && handle_button_move_event` and `|dx| > 0.001 || |dy| > 0.001`.
    let mut gesture_hover_emitted_for: Option<ControlId> = None;
    if let Some(btn_id) = input_state.pressed_button {
        let inside = point_in_control(tree, btn_id, logical_pos)
            && passes_clipping_ancestor(tree, btn_id, logical_pos);
        let prev_inside = tree
            .get(btn_id)
            .and_then(|c| c.button.as_ref())
            .is_some_and(|b| b.pointer_inside_while_pressed);
        let path = tree.get_path(btn_id);

        if inside != prev_inside {
            let has_gesture_move = tree
                .get(btn_id)
                .and_then(|c| c.gesture.as_ref())
                .is_some_and(|g| g.handle_button_move_event);
            if let Some(c) = tree.get_mut(btn_id) {
                let hover_vis = inside && input_mode == InputMode::Mouse;
                c.hovered = hover_vis;
                if let Some(b) = c.button.as_mut() {
                    b.pointer_inside_while_pressed = inside;
                    if !inside {
                        b.pressed = false;
                        b.hovered = false;
                    } else {
                        // Never restore `b.pressed = true` on drag-back-in (`0x147989fc0`)!
                        b.hovered = hover_vis && b.allow_hover_style;
                    }
                }
            }
            sync_button_visuals(tree, btn_id);
            if has_gesture_move {
                gesture_hover_emitted_for = Some(btn_id);
                events.push(EngineEvent {
                    kind: if inside {
                        "button_touch_move_in".to_string()
                    } else {
                        "button_touch_move_out".to_string()
                    },
                    screen_id: screen_id.to_string(),
                    control_path: path.clone(),
                    payload: build_touch_payload(
                        tree,
                        btn_id,
                        if inside { 5 } else { 6 },
                        if inside { 5 } else { 6 },
                        logical_pos,
                    ),
                });
            }
        }
        // GestureComponent::receive (`0x147549250` Case 7): update delta bag while tracking,
        // and emit `TouchMove` (`TouchEvent=4`, `ButtonState=1`) ONLY in `InputMode::Touch`!
        let gesture_state = tree.get(btn_id).and_then(|c| {
            let g = c.gesture.as_ref()?;
            if !g.tracking {
                return None;
            }
            let dx = logical_pos[0] - g.last_pos[0];
            let dy = logical_pos[1] - g.last_pos[1];
            Some((g.handle_button_move_event, dx, dy))
        });
        if let Some((handle_move, dx, dy)) = gesture_state {
            if let Some(c) = tree.get_mut(btn_id) {
                c.property_bag
                    .insert("#gesture_mouse_delta_x".to_string(), json!(delta[0]));
                c.property_bag
                    .insert("#gesture_mouse_delta_y".to_string(), json!(delta[1]));
                c.property_bag
                    .insert("#gesture_delta_source".to_string(), json!(7));
            }
            if input_mode == InputMode::Touch
                && handle_move
                && (dx.abs() > 0.001_f32 || dy.abs() > 0.001_f32)
            {
                if let Some(g) = tree.get_mut(btn_id).and_then(|c| c.gesture.as_mut()) {
                    g.last_pos = logical_pos;
                }
                events.push(EngineEvent {
                    kind: "button_touch_move".to_string(),
                    screen_id: screen_id.to_string(),
                    control_path: path,
                    payload: build_touch_payload(tree, btn_id, 1, 4, logical_pos),
                });
            }
        }
    }

    // 4. Hover update (Mouse mode ONLY unless pressed; Touch has no passive hover!)
    //    Exact 1:1 NetEase 3.11 / Bedrock C++ parity (`0x74aba6c` + `0x6fd7b20`):
    //    - `ScreenView::handlePointerLocation` (`0x74aba6c`) walks ALL input controls in
    //      `ScreenView+104` (including hidden/offscreen/clipped controls!) descending by
    //      cumulative `mZOrder = sum(layer)` with a running `consumed` flag (`v28`) and
    //      NEVER breaks early.
    //    - `InputComponent::handlePointerLocation` (`0x6fd7b20`):
    //      if `hover_enabled == false`, unconditionally wipes `consumed = false` BEFORE
    //      checking visibility, clipping, or point containment!
    if input_mode == InputMode::Mouse {
        let hover_order = collect_hover_order(tree);
        let mut new_hovered = Vec::new();
        let mut consumed = false;
        for (id, eff_visible) in hover_order {
            let (hover_enabled, consume_hover, enabled, focus_enabled) = match tree.get(id) {
                Some(c) => {
                    let he = c.input.as_ref().is_none_or(|ic| ic.hover_enabled);
                    let ch = c.input.as_ref().is_none_or(|ic| ic.consume_hover_events);
                    let fe = c.focus.as_ref().is_some_and(|f| f.focus_enabled);
                    (he, ch, c.enabled_self && c.enabled_tree, fe)
                }
                None => continue,
            };
            if !hover_enabled {
                consumed = false;
                continue;
            }
            if eff_visible
                && point_in_control(tree, id, logical_pos)
                && passes_clipping_ancestor(tree, id, logical_pos)
            {
                if !consumed {
                    if enabled || focus_enabled {
                        new_hovered.push(id);
                    }
                    if consume_hover {
                        consumed = true;
                    }
                }
            }
        }

        // Hover exits
        let old_hovered = std::mem::take(&mut input_state.hovered_controls);
        for &old_id in &old_hovered {
            if !new_hovered.contains(&old_id) {
                set_control_hover(
                    tree,
                    old_id,
                    false,
                    screen_id,
                    logical_pos,
                    gesture_hover_emitted_for,
                    events,
                );
            }
        }
        // Hover enters
        for &new_id in &new_hovered {
            if !old_hovered.contains(&new_id) {
                set_control_hover(
                    tree,
                    new_id,
                    true,
                    screen_id,
                    logical_pos,
                    gesture_hover_emitted_for,
                    events,
                );
            }
        }
        input_state.hovered_controls = new_hovered;
    }
}

fn set_control_hover(
    tree: &mut VisualTree,
    id: ControlId,
    hovered: bool,
    screen_id: &str,
    pos: [f32; 2],
    skip_gesture_hover: Option<ControlId>,
    events: &mut Vec<EngineEvent>,
) {
    let Some(c) = tree.get_mut(id) else { return };
    c.hovered = hovered;
    let is_btn = c.button.is_some();
    let is_toggle = c.toggle.is_some();
    let is_slider = c.slider.is_some();
    let is_edit = c.text_edit.is_some();
    let has_gesture_move = c
        .gesture
        .as_ref()
        .is_some_and(|g| g.handle_button_move_event);
    let allow_hover = c.button.as_ref().is_none_or(|b| b.allow_hover_style);
    if let Some(b) = &mut c.button {
        if allow_hover {
            b.hovered = hovered;
        }
        if !hovered && b.pressed {
            b.pressed = false;
        }
    }
    if let Some(t) = &mut c.toggle {
        t.hovered = hovered;
    }
    if let Some(s) = &mut c.slider {
        s.hovered = hovered;
    }
    if let Some(te) = &mut c.text_edit {
        te.hovered = hovered;
    }

    if is_btn {
        let unlocked = tree
            .get(id)
            .is_some_and(|x| x.enabled_self && x.enabled_tree);
        if unlocked && allow_hover {
            sync_button_visuals(tree, id);
        }
        let path = tree.get_path(id);
        events.push(EngineEvent {
            kind: if hovered {
                "button_hover_in".to_string()
            } else {
                "button_hover_out".to_string()
            },
            screen_id: screen_id.to_string(),
            control_path: path.clone(),
            payload: build_hover_payload(tree, id, hovered, pos),
        });
        // `0x147549250` Case 6: `GestureComponent` with `handle_button_move_event == true`
        // also emits `TouchMoveIn(5)` / `TouchMoveOut(6)` on Hover transitions (even before press)!
        if has_gesture_move && skip_gesture_hover != Some(id) {
            events.push(EngineEvent {
                kind: if hovered {
                    "button_touch_move_in".to_string()
                } else {
                    "button_touch_move_out".to_string()
                },
                screen_id: screen_id.to_string(),
                control_path: path,
                payload: build_touch_payload(
                    tree,
                    id,
                    if hovered { 5 } else { 6 },
                    if hovered { 5 } else { 6 },
                    pos,
                ),
            });
        }
    } else if has_gesture_move && skip_gesture_hover != Some(id) {
        let path = tree.get_path(id);
        events.push(EngineEvent {
            kind: if hovered {
                "button_touch_move_in".to_string()
            } else {
                "button_touch_move_out".to_string()
            },
            screen_id: screen_id.to_string(),
            control_path: path,
            payload: build_touch_payload(
                tree,
                id,
                if hovered { 5 } else { 6 },
                if hovered { 5 } else { 6 },
                pos,
            ),
        });
    }
    if is_toggle {
        sync_toggle_visuals(tree, id);
    }
    if is_slider {
        sync_slider_visuals(tree, id);
    }
    if is_edit {
        let sel = tree.get(id).is_some_and(|x| x.selected);
        if !sel {
            set_text_edit_selected(tree, id, false);
        }
    }
}

/// Inject pointer down (`logical_pos` in GUI units, `button == 0` for left/touch).
pub fn handle_pointer_down(
    tree: &mut VisualTree,
    input_state: &mut ScreenInputState,
    input_mode: InputMode,
    screen_id: &str,
    logical_pos: [f32; 2],
    button: i32,
    frame: u64,
    now_s: f64,
    sound_recorder: &mut SoundEventRecorder,
    events: &mut Vec<EngineEvent>,
) {
    input_state.pointer_logical = logical_pos;
    input_state.last_touch_down_logical = logical_pos;
    input_state.pointer_down = true;
    input_state.active_button = button;

    let hit_order = collect_hit_order(tree);

    // Track if click landed outside currently selected TextEdit -> deselect it
    let prev_edit = input_state.selected_text_edit;
    let mut hit_same_edit = false;

    // Also close any open Dropdown whose toggle/content was NOT hit (O(dropdowns) cached index)
    let open_dropdowns: Vec<ControlId> = tree
        .dropdown_controls_cached()
        .into_iter()
        .filter(|&id| {
            tree.get(id)
                .is_some_and(|c| c.toggle.as_ref().is_some_and(|t| t.checked))
        })
        .collect();

    for id in hit_order {
        if !point_in_control(tree, id, logical_pos)
            || !passes_clipping_ancestor(tree, id, logical_pos)
        {
            continue;
        }

        let (enabled, has_btn, has_toggle, has_slider, has_edit, has_scroll, is_swallow) = {
            let Some(c) = tree.get(id) else { continue };
            (
                c.enabled_self && c.enabled_tree,
                c.button.is_some(),
                c.toggle.is_some(),
                c.slider.is_some(),
                c.text_edit.is_some(),
                c.scroll_view.is_some(),
                c.input.as_ref().is_some_and(|ic| ic.is_swallow),
            )
        };

        // Check double-press state
        if let Some(ic) = tree.get_mut(id).and_then(|c| c.input.as_mut()) {
            let _ = ic.check_double_press(button, true, now_s, logical_pos);
        }

        // ScrollView: check direct thumb drag, track jump, or touch drag (`0x6f3efcc`)
        if has_scroll && enabled {
            let can_scroll = tree
                .get(id)
                .and_then(|c| c.scroll_view.as_ref())
                .is_some_and(|sv| sv.can_scroll);
            if can_scroll {
                let (_, _, track_id, box_id, _) = resolve_scroll_parts(tree, id);
                let hit_thumb = box_id.is_some_and(|b| point_in_control(tree, b, logical_pos));
                let hit_track = track_id.is_some_and(|t| point_in_control(tree, t, logical_pos));
                if hit_thumb {
                    if let Some(sv) = tree.get_mut(id).and_then(|c| c.scroll_view.as_mut()) {
                        sv.dragging_thumb = true;
                        sv.scrollbar_active = true;
                        sv.last_pointer_pos = logical_pos;
                    }
                    input_state.active_scroll = Some(id);
                    break;
                } else if hit_track {
                    // Track click jump (`0x6f3f1e8`)
                    let axis = scroll_view_axis(tree, id);
                    let tid = track_id.unwrap();
                    let tpos = tree.calculate_global_position(tid)[axis];
                    let tsize = tree.get(tid).map(|c| c.size[axis]).unwrap_or(0.0);
                    let (vp_id, content_id, _, _, _) = resolve_scroll_parts(tree, id);
                    let vp_ext = vp_id
                        .and_then(|i| tree.get(i))
                        .map(|c| c.size[axis])
                        .unwrap_or(0.0);
                    let content_ext = content_id
                        .and_then(|i| tree.get(i))
                        .map(|c| c.size[axis])
                        .unwrap_or(0.0);
                    let ratio = if tsize <= 0.5_f32 {
                        1.0_f32
                    } else {
                        (logical_pos[axis] - tpos) / tsize
                    };
                    let target = content_ext * ratio - vp_ext * 0.5_f32;
                    set_scroll_pos_internal(tree, id, target);
                    break;
                } else if input_mode == InputMode::Touch
                    || tree
                        .get(id)
                        .and_then(|c| c.scroll_view.as_ref())
                        .is_some_and(|sv| sv.touch_mode || sv.gesture_control_enabled)
                {
                    // Touch drag starts AND returns Ignore so child buttons can still see press (`0x6f3efcc`)
                    if let Some(sv) = tree.get_mut(id).and_then(|c| c.scroll_view.as_mut()) {
                        sv.is_touch_dragging = true;
                        sv.inertia_active = false;
                        sv.velocity = 0.0;
                        sv.touch_drag_target_delta = 0.0;
                        sv.total_drag_distance = 0.0;
                        sv.last_pointer_pos = logical_pos;
                    }
                    input_state.active_scroll = Some(id);
                    continue;
                }
            }
        }

        // Slider press (`0x6f4501c`): ONLY set `mDragging = true`, `mDragLocked = false`,
        // `drag_start_pos`, and `active_slider` — NEVER update value or emit `SliderChanged`
        // on `mouse_down`!
        if has_slider {
            if !enabled {
                break;
            }
            if let Some(c) = tree.get_mut(id) {
                c.hovered = true;
                if let Some(s) = c.slider.as_mut() {
                    s.dragging = true;
                    s.drag_locked = false;
                    s.drag_start_pos = logical_pos;
                    s.hovered = true;
                }
            }
            input_state.active_slider = Some(id);
            sync_slider_visuals(tree, id);
            trigger_control_sound(tree, id, None, frame, now_s, sound_recorder);
            break;
        }

        // TextEdit press
        if has_edit {
            if !enabled {
                break;
            }
            hit_same_edit = prev_edit == Some(id);
            if let Some(old) = prev_edit {
                if old != id {
                    deselect_text_edit_and_emit(tree, old, screen_id, events);
                }
            }
            set_text_edit_selected(tree, id, true);
            input_state.selected_text_edit = Some(id);
            trigger_control_sound(tree, id, None, frame, now_s, sound_recorder);
            break;
        }

        // Toggle press
        if has_toggle {
            if !enabled {
                break;
            }
            let cur = tree
                .get(id)
                .and_then(|c| c.toggle.as_ref())
                .is_some_and(|t| t.checked);
            set_toggle_state_internal(tree, id, !cur, screen_id, events);
            trigger_control_sound(tree, id, None, frame, now_s, sound_recorder);
            break;
        }

        // Button press
        if has_btn {
            if !enabled {
                // Locked button consumes event without changing pressed state (`0x6fc4e60`)!
                break;
            }
            let consume = tree
                .get(id)
                .and_then(|c| c.button.as_ref())
                .is_none_or(|b| b.consume_event)
                || is_swallow;
            if let Some(b) = tree.get_mut(id).and_then(|c| c.button.as_mut()) {
                b.pressed = true;
                b.pointer_inside_while_pressed = true;
            }
            if let Some(g) = tree.get_mut(id).and_then(|c| c.gesture.as_mut()) {
                g.tracking = true;
                g.last_pos = logical_pos;
            }
            sync_button_visuals(tree, id);
            input_state.pressed_button = Some(id);

            // If this button sits inside a scrollable ancestor in Touch / gesture mode,
            // also arm the ancestor ScrollView so dragging > 5px along its scroll axis
            // scrolls and cancels the click (`0x6f3efcc`), matching the hit-order path above.
            if input_state.active_scroll.is_none() {
                let mut anc = tree.get(id).and_then(|c| c.parent);
                while let Some(aid) = anc {
                    let can_touch_scroll = tree.get(aid).is_some_and(|ac| {
                        ac.is_effectively_visible()
                            && ac.is_effectively_enabled()
                            && ac.scroll_view.as_ref().is_some_and(|sv| {
                                sv.can_scroll
                                    && (input_mode == InputMode::Touch
                                        || sv.touch_mode
                                        || sv.gesture_control_enabled)
                            })
                    });
                    if can_touch_scroll
                        && point_in_control(tree, aid, logical_pos)
                        && passes_clipping_ancestor(tree, aid, logical_pos)
                    {
                        if let Some(sv) = tree.get_mut(aid).and_then(|c| c.scroll_view.as_mut()) {
                            sv.is_touch_dragging = true;
                            sv.inertia_active = false;
                            sv.velocity = 0.0;
                            sv.touch_drag_target_delta = 0.0;
                            sv.total_drag_distance = 0.0;
                            sv.last_pointer_pos = logical_pos;
                        }
                        input_state.active_scroll = Some(aid);
                        break;
                    }
                    anc = tree.get(aid).and_then(|c| c.parent);
                }
            }

            trigger_control_sound(tree, id, Some("button.menu_select"), frame, now_s, sound_recorder);

            let path = tree.get_path(id);
            events.push(EngineEvent {
                kind: "button_touch_down".to_string(),
                screen_id: screen_id.to_string(),
                control_path: path,
                payload: build_touch_payload(tree, id, 1, 1, logical_pos),
            });
            if consume {
                break;
            }
        }

        if is_swallow {
            break;
        }
    }

    if let Some(old_edit) = prev_edit {
        if !hit_same_edit && input_state.selected_text_edit == Some(old_edit) {
            deselect_text_edit_and_emit(tree, old_edit, screen_id, events);
            if tree.get(old_edit).is_none_or(|c| !c.selected) {
                input_state.selected_text_edit = None;
            }
        }
    }

    // Outside-click dismiss for open Dropdowns
    for dd_id in open_dropdowns {
        let content_name = tree
            .get(dd_id)
            .and_then(|c| c.dropdown.as_ref())
            .map(|d| d.dropdown_content_control.clone())
            .unwrap_or_default();
        let content_id = resolve_named_descendant(tree, dd_id, &content_name)
            .or_else(|| tree.find_descendant_by_name(tree.root, &content_name));
        let in_toggle = point_in_control(tree, dd_id, logical_pos);
        let in_content = content_id.is_some_and(|cid| point_in_control(tree, cid, logical_pos));
        if !in_toggle && !in_content {
            set_toggle_state_internal(tree, dd_id, false, screen_id, events);
        }
    }
}

/// Inject pointer up (`logical_pos` in GUI units).
pub fn handle_pointer_up(
    tree: &mut VisualTree,
    input_state: &mut ScreenInputState,
    input_mode: InputMode,
    screen_id: &str,
    logical_pos: [f32; 2],
    button: i32,
    now_s: f64,
    events: &mut Vec<EngineEvent>,
) {
    input_state.pointer_logical = logical_pos;
    input_state.pointer_down = false;

    // 1. Finish active slider drag (`0x6f450ec`: commit iff `mHovered || mDragLocked`!)
    if let Some(sid) = input_state.active_slider.take() {
        let should_commit = tree
            .get(sid)
            .and_then(|c| c.slider.as_ref())
            .is_some_and(|s| s.hovered || s.drag_locked);
        let still_hovered = input_mode == InputMode::Mouse
            && point_in_control(tree, sid, logical_pos)
            && passes_clipping_ancestor(tree, sid, logical_pos);
        if let Some(c) = tree.get_mut(sid) {
            c.hovered = still_hovered;
            if let Some(s) = c.slider.as_mut() {
                s.dragging = false;
                s.drag_locked = false;
                s.hovered = still_hovered;
            }
        }
        if still_hovered {
            if !input_state.hovered_controls.contains(&sid) {
                input_state.hovered_controls.push(sid);
            }
        } else {
            input_state.hovered_controls.retain(|&id| id != sid);
        }
        if should_commit {
            update_slider_from_pointer(tree, sid, logical_pos, screen_id, true, events);
        } else {
            sync_slider_visuals(tree, sid);
        }
    }

    // 2. Finish active scroll view drag (5.0px click suppression rule `0x6f3f138`!)
    let mut suppress_button_click = false;
    if let Some(sv_id) = input_state.active_scroll.take() {
        if let Some(sv) = tree.get_mut(sv_id).and_then(|c| c.scroll_view.as_mut()) {
            if sv.is_touch_dragging && sv.total_drag_distance > sv.drag_threshold {
                suppress_button_click = true;
            }
            if sv.is_touch_dragging {
                sv.inertia_active = true;
            }
            sv.is_touch_dragging = false;
            sv.dragging_thumb = false;
            sv.scrollbar_active = false;
        }
    }

    // 3. Finish active pressed button (`0x6fc4e60`: restore hover on PC mode, clear on Touch mode!)
    if let Some(btn_id) = input_state.pressed_button.take() {
        if let Some(ic) = tree.get_mut(btn_id).and_then(|c| c.input.as_mut()) {
            let _ = ic.check_double_press(button, false, now_s, logical_pos);
        }
        let pointer_in_btn = point_in_control(tree, btn_id, logical_pos)
            && passes_clipping_ancestor(tree, btn_id, logical_pos);
        let inside = !suppress_button_click && pointer_in_btn;
        let still_hovered = input_mode == InputMode::Mouse && pointer_in_btn;
        if let Some(c) = tree.get_mut(btn_id) {
            c.hovered = still_hovered;
            if let Some(b) = c.button.as_mut() {
                b.pressed = false;
                b.pointer_inside_while_pressed = false;
                b.hovered = still_hovered && b.allow_hover_style;
            }
            if let Some(g) = c.gesture.as_mut() {
                g.tracking = false;
            }
            c.property_bag
                .insert("#gesture_mouse_delta_x".to_string(), json!(0.0));
            c.property_bag
                .insert("#gesture_mouse_delta_y".to_string(), json!(0.0));
            c.property_bag
                .insert("#gesture_delta_source".to_string(), json!(1));
        }
        if still_hovered {
            if !input_state.hovered_controls.contains(&btn_id) {
                input_state.hovered_controls.push(btn_id);
            }
        } else {
            input_state.hovered_controls.retain(|&id| id != btn_id);
        }
        sync_button_visuals(tree, btn_id);

        let path = tree.get_path(btn_id);
        if inside {
            events.push(EngineEvent {
                kind: "button_touch_up".to_string(),
                screen_id: screen_id.to_string(),
                control_path: path,
                payload: build_touch_payload(tree, btn_id, 0, 0, logical_pos),
            });
        } else {
            events.push(EngineEvent {
                kind: "button_touch_cancel".to_string(),
                screen_id: screen_id.to_string(),
                control_path: path,
                payload: build_touch_payload(tree, btn_id, 2, 3, logical_pos),
            });
        }
    }
}

/// Inject mouse wheel scroll (`ScrollRequest`, `0x6f3ff88`).
pub fn handle_wheel(tree: &mut VisualTree, logical_pos: [f32; 2], delta_y: f32) {
    let hit_order = collect_hit_order(tree);
    for id in hit_order {
        let sv_info = tree.get(id).and_then(|c| {
            if !(c.enabled_self && c.enabled_tree) {
                return None;
            }
            let sv = c.scroll_view.as_ref()?;
            Some((
                sv.can_scroll,
                sv.always_handle_scrolling,
                sv.scroll_speed,
                sv.scroll_pos,
            ))
        });
        let Some((can_scroll, always_handle, speed, cur_pos)) = sv_info else {
            continue;
        };
        if !can_scroll {
            continue;
        }
        if always_handle
            || (point_in_control(tree, id, logical_pos)
                && passes_clipping_ancestor(tree, id, logical_pos))
        {
            let next_pos = cur_pos - delta_y * speed;
            set_scroll_pos_internal(tree, id, next_pos);
            break;
        }
    }
}

/// Result of [`hit_test_control`] mirroring the exact `collect_hit_order` + `point_in_control` +
/// `passes_clipping_ancestor` dispatch loop of [`handle_pointer_down`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HitTestResult {
    pub path: String,
    pub kind: String,
    pub rect: [f32; 4],
    pub enabled: bool,
    pub swallow: bool,
    pub layer: i32,
    pub all_hits: Vec<String>,
}

/// Clear all active hover visuals on a screen (e.g. `InputModeChanged` to Touch, `0x6fc4e60`).
pub fn clear_all_hover_states(tree: &mut VisualTree, input_state: &mut ScreenInputState) {
    let prev = std::mem::take(&mut input_state.hovered_controls);
    for id in prev {
        let (is_btn, is_toggle, is_slider, is_edit) = match tree.get_mut(id) {
            Some(c) => {
                c.hovered = false;
                if let Some(b) = &mut c.button {
                    b.hovered = false;
                }
                if let Some(t) = &mut c.toggle {
                    t.hovered = false;
                }
                if let Some(s) = &mut c.slider {
                    s.hovered = false;
                }
                if let Some(te) = &mut c.text_edit {
                    te.hovered = false;
                }
                (
                    c.button.is_some(),
                    c.toggle.is_some(),
                    c.slider.is_some(),
                    c.text_edit.is_some(),
                )
            }
            None => continue,
        };
        if is_btn {
            sync_button_visuals(tree, id);
        }
        if is_toggle {
            sync_toggle_visuals(tree, id);
        }
        if is_slider {
            sync_slider_visuals(tree, id);
        }
        if is_edit {
            let sel = tree.get(id).is_some_and(|x| x.selected);
            if !sel {
                set_text_edit_selected(tree, id, false);
            }
        }
    }
}

/// Pure hit-test query matching [`handle_pointer_down`] (`collect_hit_order` + `point_in_control`
/// + `passes_clipping_ancestor`). Returns the FIRST blocking/interactive hit along with `all_hits`
/// in top-to-bottom order, or `None` if nothing interactive/swallowing was hit.
pub fn hit_test_control(
    tree: &mut VisualTree,
    input_mode: InputMode,
    logical_pos: [f32; 2],
) -> Option<HitTestResult> {
    let hit_order = collect_hit_order_with_layers(tree);
    let mut first: Option<(String, String, [f32; 4], bool, bool, i32)> = None;
    let mut all_hits: Vec<String> = Vec::new();

    for (id, eff_layer) in hit_order {
        if !point_in_control(tree, id, logical_pos)
            || !passes_clipping_ancestor(tree, id, logical_pos)
        {
            continue;
        }

        let (
            enabled,
            has_btn,
            has_toggle,
            has_dropdown,
            has_slider,
            has_edit,
            has_scroll,
            can_scroll,
            scroll_gesture,
            is_swallow,
            btn_consume,
            ctype,
            size,
        ) = {
            let Some(c) = tree.get(id) else { continue };
            (
                c.enabled_self && c.enabled_tree,
                c.button.is_some(),
                c.toggle.is_some(),
                c.dropdown.is_some(),
                c.slider.is_some(),
                c.text_edit.is_some(),
                c.scroll_view.is_some(),
                c.scroll_view.as_ref().is_some_and(|sv| sv.can_scroll),
                c.scroll_view
                    .as_ref()
                    .is_some_and(|sv| sv.touch_mode || sv.gesture_control_enabled),
                c.input.as_ref().is_some_and(|ic| ic.is_swallow),
                c.button.as_ref().is_none_or(|b| b.consume_event),
                c.control_type.clone(),
                c.size,
            )
        };

        let mut hit_kind: Option<String> = None;
        let mut swallow = is_swallow;

        if has_scroll {
            let (_, _, track_id, box_id, _) = resolve_scroll_parts(tree, id);
            let hit_thumb = box_id.is_some_and(|b| point_in_control(tree, b, logical_pos));
            let hit_track = track_id.is_some_and(|t| point_in_control(tree, t, logical_pos));
            if enabled && can_scroll && (hit_thumb || hit_track) {
                hit_kind = Some("scroll_view".to_string());
                swallow = true;
            } else if is_swallow {
                hit_kind = Some("scroll_view".to_string());
                swallow = true;
            } else if enabled
                && can_scroll
                && (input_mode == InputMode::Touch || scroll_gesture)
            {
                hit_kind = Some("scroll_view".to_string());
                swallow = false;
            }
        }

        if hit_kind.is_none() {
            if has_slider {
                hit_kind = Some("slider".to_string());
                swallow = true;
            } else if has_edit {
                hit_kind = Some("edit_box".to_string());
                swallow = true;
            } else if has_toggle {
                hit_kind = Some(if has_dropdown {
                    "dropdown".to_string()
                } else {
                    "toggle".to_string()
                });
                swallow = true;
            } else if has_btn {
                hit_kind = Some("button".to_string());
                swallow = !enabled || btn_consume || is_swallow;
            } else if is_swallow {
                hit_kind = Some(ctype);
                swallow = true;
            }
        }

        if let Some(kind) = hit_kind {
            let path = tree.get_path(id);
            if first.is_none() {
                let gpos = tree.calculate_global_position(id);
                first = Some((
                    path.clone(),
                    kind,
                    [gpos[0], gpos[1], size[0], size[1]],
                    enabled,
                    swallow,
                    eff_layer,
                ));
            }
            all_hits.push(path);
        }
    }

    first.map(|(path, kind, rect, enabled, swallow, layer)| HitTestResult {
        path,
        kind,
        rect,
        enabled,
        swallow,
        layer,
        all_hits,
    })
}

/// Inject keyboard event (`key_code`, `is_down`, optional `text`) for TextEdit & Focus navigation.
pub fn handle_key(
    tree: &mut VisualTree,
    input_state: &mut ScreenInputState,
    screen_id: &str,
    key_code: i32,
    is_down: bool,
    text: Option<&str>,
    font_engine: Option<&FontEngine>,
    events: &mut Vec<EngineEvent>,
) {
    if !is_down {
        return;
    }

    // 1. Find selected TextEdit (or auto-select `always_listening` visible TextEdit, `0x74a3d90`)
    let mut edit_id = input_state.selected_text_edit;
    if edit_id.is_none_or(|id| tree.get(id).is_none()) {
        edit_id = tree.dfs_preorder(tree.root).into_iter().find(|&id| {
            tree.get(id).is_some_and(|c| {
                c.is_effectively_visible()
                    && c.text_edit.as_ref().is_some_and(|te| te.always_listening)
            })
        });
        if let Some(eid) = edit_id {
            set_text_edit_selected(tree, eid, true);
            input_state.selected_text_edit = Some(eid);
        }
    }

    if let Some(eid) = edit_id {
        if let Some(t) = text.filter(|s| !s.is_empty()) {
            let is_multi_char = t.chars().nth(1).is_some();
            let enabled_newline = tree
                .get(eid)
                .and_then(|c| c.text_edit.as_ref())
                .is_some_and(|te| te.enabled_newline);
            let mut chars = t.chars().peekable();
            while let Some(ch) = chars.next() {
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                // Multi-char paste into a single-line box skips embedded newlines instead of
                // deselecting mid-paste; single `"\r"` / `"\n"` submits & emits `edit_finished`.
                if is_multi_char && !enabled_newline && (ch == '\r' || ch == '\n') {
                    continue;
                }
                process_text_edit_char(tree, eid, ch, screen_id, font_engine, events);
                if tree.get(eid).is_none_or(|c| !c.selected) {
                    input_state.selected_text_edit = None;
                    break;
                }
            }
            return;
        }
        match key_code {
            8 => {
                // Backspace: pop 1 full UTF-8 char
                process_text_edit_char(tree, eid, '\x08', screen_id, font_engine, events);
                return;
            }
            13 => {
                // Enter: append '\n' if enabled_newline else deselect + edit_finished
                process_text_edit_char(tree, eid, '\n', screen_id, font_engine, events);
                if tree.get(eid).is_none_or(|c| !c.selected) {
                    input_state.selected_text_edit = None;
                }
                return;
            }
            27 => {
                // Escape: deselect edit box + emit edit_finished (`BF_EditFinished`)
                deselect_text_edit_and_emit(tree, eid, screen_id, events);
                if tree.get(eid).is_none_or(|c| !c.selected) {
                    input_state.selected_text_edit = None;
                }
                return;
            }
            _ => return,
        }
    }

    // 2. Focus movement via Tab (9) or Arrow keys (37=Left, 38=Up, 39=Right, 40=Down)
    if matches!(key_code, 9 | 37 | 38 | 39 | 40) {
        move_focus(tree, input_state, key_code);
    }
}

/// Basic focus acquisition & Tab/Arrow directional movement (`FocusManager`, `spec_02` §7.3).
pub fn move_focus(tree: &mut VisualTree, input_state: &mut ScreenInputState, key_code: i32) {
    let screen_w = tree.get(tree.root).map(|r| r.size[0]).unwrap_or(1000.0);
    let mut focusables: Vec<(ControlId, i32, [f32; 2])> = Vec::new();
    for id in tree.dfs_preorder(tree.root) {
        let ok = tree.get(id).is_some_and(|c| {
            c.is_effectively_visible()
                && c.enabled_self
                && c.enabled_tree
                && c.focus.as_ref().is_some_and(|f| f.focus_enabled)
        });
        if ok {
            let gpos = tree.calculate_global_position(id);
            let sz = tree.get(id).map(|c| c.size).unwrap_or([0.0, 0.0]);
            let prec = tree
                .get(id)
                .and_then(|c| c.focus.as_ref())
                .map(|f| f.default_focus_precedence)
                .unwrap_or(0);
            focusables.push((id, prec, [gpos[0] + sz[0] * 0.5, gpos[1] + sz[1] * 0.5]));
        }
    }
    if focusables.is_empty() {
        return;
    }

    let next_id = if let Some(cur) = input_state.focused_control {
        if key_code == 9 {
            // Tab cycles reading order
            let pos = focusables.iter().position(|&(id, _, _)| id == cur).unwrap_or(0);
            focusables[(pos + 1) % focusables.len()].0
        } else {
            // Directional nearest neighbor in requested half-plane
            let cur_center = focusables
                .iter()
                .find(|&&(id, _, _)| id == cur)
                .map(|&(_, _, c)| c)
                .unwrap_or([0.0, 0.0]);
            focusables
                .iter()
                .filter(|&&(id, _, c)| {
                    if id == cur {
                        return false;
                    }
                    let dx = c[0] - cur_center[0];
                    let dy = c[1] - cur_center[1];
                    match key_code {
                        37 => dx < -0.5, // Left
                        38 => dy < -0.5, // Up
                        39 => dx > 0.5,  // Right
                        40 => dy > 0.5,  // Down
                        _ => false,
                    }
                })
                .min_by(|&&(_, _, a), &&(_, _, b)| {
                    let da = (a[0] - cur_center[0]).powi(2) + (a[1] - cur_center[1]).powi(2);
                    let db = (b[0] - cur_center[0]).powi(2) + (b[1] - cur_center[1]).powi(2);
                    da.total_cmp(&db)
                })
                .map(|&(id, _, _)| id)
                .unwrap_or(cur)
        }
    } else {
        // Default focus selection (`0x7515434`): max precedence, tie-break `x + screen_w * y`
        let max_prec = focusables.iter().map(|&(_, p, _)| p).max().unwrap_or(0).max(0);
        focusables
            .iter()
            .filter(|&&(_, p, _)| p == max_prec)
            .min_by(|&&(_, _, a), &&(_, _, b)| {
                let ka = a[0] + screen_w * a[1];
                let kb = b[0] + screen_w * b[1];
                ka.total_cmp(&kb)
            })
            .map(|&(id, _, _)| id)
            .unwrap_or(focusables[0].0)
    };

    if let Some(old) = input_state.focused_control {
        if let Some(f) = tree.get_mut(old).and_then(|c| c.focus.as_mut()) {
            f.focused = false;
        }
    }
    if let Some(f) = tree.get_mut(next_id).and_then(|c| c.focus.as_mut()) {
        f.focused = true;
    }
    input_state.focused_control = Some(next_id);
}
