//! Arena-based `VisualTree` and `UiControl` tree with exact Bedrock NetEase 3.11
//! component data, ModSDK lock flags, path resolution, cloning, and subtree removal.

use indexmap::IndexMap;
use mcui_font::{FontSize, TextAlignment};
use mcui_json::{LangTable, ResolvedControl, UiRegistry};
use mcui_render::{ClipDirection, TiledMode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::animation::{AnimationComponent, SoundComponent, UiAnimation};
use crate::binding::{BindingEntry, DataBindingComponent};
use crate::layout::{
    parse_layout_pair, sanitize_f32, Anchor, Draggable, LayoutAxisExpr, LayoutAxisPair,
    LayoutComponent, LayoutExprTermType, Orientation, PriorityRule,
};
use crate::widgets::{
    sync_button_visuals, sync_slider_visuals, sync_toggle_visuals, ButtonComponent, ButtonMapping,
    DropdownComponent, FocusComponent, FocusContainerComponent, FocusNavMode, GestureComponent,
    InputComponent, ScrollViewComponent, SliderBoxComponent, SliderComponent, TextEditComponent,
    TextType, ToggleComponent,
};

/// Bedrock FNV-1a 32-bit string hash (`seed = 0x811c9dc5`, `prime = 0x01000193`).
#[inline]
pub fn fnv1a_32(s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in s.as_bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Stable index handle into [`VisualTree`]'s control arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ControlId(pub usize);

/// Attached `SpriteComponent` (`spec_04` §3.1).
#[derive(Debug, Clone)]
pub struct SpriteComponent {
    pub texture: String,
    pub zip_folder: String,
    pub uv: Option<[f32; 2]>,
    pub uv_size: Option<[f32; 2]>,
    pub color: [f32; 4],
    /// Native Bedrock `[left, top, right, bottom]` (`0x6fe0c14`).
    pub nineslice_size: [f32; 4],
    pub has_explicit_nineslice: bool,
    /// NetEase `is_new_nine_slice` / ModSDK `"oldNineSlice"` (`0x100cf014`).
    pub is_new_nine_slice: bool,
    pub nine_slice_top: f32,
    pub nine_slice_bottom: f32,
    pub nine_slice_left: f32,
    pub nine_slice_right: f32,
    pub clip_direction: ClipDirection,
    pub clip_ratio: f32,
    pub clip_pixelperfect: bool,
    pub pixel_perfect: bool,
    pub keep_ratio: bool,
    pub fill: bool,
    pub grayscale: bool,
    pub bilinear: bool,
    pub color_corrected: bool,
    pub tiled: TiledMode,
    pub tiled_scale: [f32; 2],
    pub rotate_angle: f32,
    pub rotate_pivot: [f32; 2],
    /// Cached loaded texture dimensions `(tex_w, tex_h)` for `flip_book` UV calculation.
    pub loaded_tex_dims: [u32; 2],
}

impl Default for SpriteComponent {
    fn default() -> Self {
        Self {
            texture: String::new(),
            zip_folder: String::new(),
            uv: None,
            uv_size: None,
            color: [1.0, 1.0, 1.0, 1.0],
            nineslice_size: [0.0; 4],
            has_explicit_nineslice: false,
            is_new_nine_slice: false,
            nine_slice_top: 0.0,
            nine_slice_bottom: 0.0,
            nine_slice_left: 0.0,
            nine_slice_right: 0.0,
            clip_direction: ClipDirection::None,
            clip_ratio: 0.0,
            clip_pixelperfect: true,
            pixel_perfect: true,
            keep_ratio: true, // Bedrock default bit 3 (`0x060D`, `0x6f47f14`)!
            fill: false,
            grayscale: false,
            bilinear: false,
            color_corrected: false,
            tiled: TiledMode::None,
            tiled_scale: [1.0, 1.0],
            rotate_angle: 0.0,
            rotate_pivot: [0.5, 0.5],
            loaded_tex_dims: [0, 0],
        }
    }
}

/// Cached input key & solved output size for `measure_text_control`.
#[derive(Debug, Clone, PartialEq)]
pub struct TextMeasureCacheEntry {
    pub avail_bits: [u32; 2],
    pub min_bits: [u32; 2],
    pub max_bits: [u32; 2],
    pub layout_default: [bool; 2],
    pub ctrl_size_bits: [u32; 2],
    pub lock_size: bool,
    pub language_uses_hyphens: bool,
    pub base_scale_bits: u32,
    pub line_padding_bits: u32,
    pub font_size: FontSize,
    pub auto_scale: bool,
    pub auto_expand: bool,
    pub hide_hyphen: bool,
    pub show_color_symbol: bool,
    pub track_caret: bool,
    pub out_size: [f32; 2],
}

/// Cached positioned glyph output from `FontEngine::layout_glyphs`.
#[derive(Debug)]
pub struct CachedTextLayout {
    pub rect_bits: [u32; 4],
    pub gui_scale_bits: u32,
    pub font_scale_bits: u32,
    pub line_padding_bits: u32,
    pub color_bits: [u32; 4],
    pub shadow_offset_bits: [u32; 2],
    pub font_size: FontSize,
    pub alignment: TextAlignment,
    pub shadow: bool,
    pub show_color_symbol: bool,
    pub font_type: String,
    pub backup_font_type: Option<String>,
    pub text_snapshot: String,
    pub glyphs: Vec<mcui_font::PositionedGlyph>,
}

/// Clone-resetting wrapper around `Option<CachedTextLayout>`.
#[derive(Debug, Default)]
pub struct TextLayoutCache(pub Option<CachedTextLayout>);

impl Clone for TextLayoutCache {
    fn clone(&self) -> Self {
        Self(None)
    }
}

/// Attached `TextComponent` (`spec_04` §6.1).
#[derive(Debug, Clone)]
pub struct TextComponent {
    pub raw_text: String,
    pub resolved_text: String,
    pub wrapped_text: String,
    /// Set when JSON `"text"` starts with `'#'` (e.g. `"#item_name"`).
    pub text_binding_key: Option<String>,
    pub font_type: String,
    pub backup_font_type: Option<String>,
    pub font_size: FontSize,
    pub font_scale_factor: f32,
    pub base_font_scale_factor: f32,
    pub line_padding: f32,
    pub alignment: TextAlignment,
    pub color: [f32; 4],
    pub locked_color: [f32; 4],
    pub locked_alpha: f32,
    pub shadow: bool,
    pub shadow_offset: [f32; 2],
    pub localize: bool,
    pub hide_hyphen: bool,
    pub auto_scale: bool,
    pub auto_expand: bool,
    pub show_color_symbol: bool,
    pub track_caret: bool,
    pub using_ellipses: bool,
    pub measured_size: [f32; 2],
    pub text_dirty: bool,
    pub measure_cache: Option<TextMeasureCacheEntry>,
    pub layout_cache: TextLayoutCache,
}

impl Default for TextComponent {
    fn default() -> Self {
        Self {
            raw_text: String::new(),
            resolved_text: String::new(),
            wrapped_text: String::new(),
            text_binding_key: None,
            font_type: "smooth".to_string(),
            backup_font_type: None,
            font_size: FontSize::Normal,
            font_scale_factor: 1.0,
            base_font_scale_factor: 1.0,
            line_padding: 0.0,
            alignment: TextAlignment::Left,
            color: [1.0, 1.0, 1.0, 1.0],
            locked_color: [1.0, 1.0, 1.0, 1.0],
            locked_alpha: 1.0,
            shadow: false,
            shadow_offset: [0.65, 0.65],
            localize: true,
            hide_hyphen: false,
            auto_scale: false,
            auto_expand: false,
            show_color_symbol: false,
            track_caret: false,
            using_ellipses: false,
            measured_size: [0.0, 0.0],
            text_dirty: true,
            measure_cache: None,
            layout_cache: TextLayoutCache(None),
        }
    }
}

/// Attached `StackPanelComponent` (`spec_01` §6).
#[derive(Debug, Clone)]
pub struct StackPanelComponent {
    pub orientation: Orientation,
    pub use_child_anchors: bool,
    pub use_priority: bool,
}

impl Default for StackPanelComponent {
    fn default() -> Self {
        Self {
            orientation: Orientation::Vertical,
            use_child_anchors: false,
            use_priority: false,
        }
    }
}

/// Attached `GridComponent` (`spec_01` §7.1).
#[derive(Debug, Clone)]
pub struct GridComponent {
    pub grid_dimensions: [i32; 2],
    pub default_grid_dimensions: [i32; 2],
    pub maximum_grid_items: i32,
    pub auto_expand: bool,
    pub grid_dimension_binding: String,
    pub collection_name: String,
    pub rescaling_type: Orientation,
    pub fill_direction: Orientation,
    pub grid_item_template: Option<ControlId>,
    pub grid_item_template_ref: String,
    pub template_base_name: String,
    pub recycled_controls: Vec<ControlId>,
    pub total_created_count: i32,
    pub rendered_range: [i32; 2],
    pub needs_refresh: bool,
}

impl Default for GridComponent {
    fn default() -> Self {
        Self {
            grid_dimensions: [0, 0],
            default_grid_dimensions: [0, 0],
            maximum_grid_items: 0,
            auto_expand: false,
            grid_dimension_binding: String::new(),
            collection_name: String::new(),
            rescaling_type: Orientation::None,
            fill_direction: Orientation::None,
            grid_item_template: None,
            grid_item_template_ref: String::new(),
            template_base_name: String::new(),
            recycled_controls: Vec::new(),
            total_created_count: 0,
            rendered_range: [0, 0],
            needs_refresh: true,
        }
    }
}

impl GridComponent {
    /// Exact `GridComponent::getGridItemCount` (`0x6fd2c90`).
    pub fn item_count(&self) -> i32 {
        match self.rescaling_type {
            Orientation::Horizontal | Orientation::Vertical => self.maximum_grid_items,
            Orientation::None => self.grid_dimensions[0].saturating_mul(self.grid_dimensions[1]),
        }
    }
}

/// Attached `GridItemComponent` (`spec_01` §7.4).
#[derive(Debug, Clone, Default)]
pub struct GridItemComponent {
    pub collection_index: i32,
    pub grid_position: [i32; 2],
}

/// Attached `CollectionComponent` (`spec_01` §7.4).
#[derive(Debug, Clone)]
pub struct CollectionComponent {
    pub collection_name: String,
    pub collection_index: i32,
    pub collection_length: i32,
}

impl Default for CollectionComponent {
    fn default() -> Self {
        Self {
            collection_name: String::new(),
            collection_index: -1,
            collection_length: 0,
        }
    }
}

/// Attached `FactoryComponent` (`spec_01` §8).
#[derive(Debug, Clone)]
pub struct FactoryComponent {
    pub name: String,
    pub control_name: String,
    pub control_ids: IndexMap<String, String>,
    pub factory_variables: IndexMap<String, Value>,
    pub control_template: Option<ControlId>,
    pub created_controls: Vec<ControlId>,
    pub insert_into_parent: bool,
    pub max_children_size: i32,
    pub insert_front: bool,
}

impl Default for FactoryComponent {
    fn default() -> Self {
        Self {
            name: String::new(),
            control_name: String::new(),
            control_ids: IndexMap::new(),
            factory_variables: IndexMap::new(),
            control_template: None,
            created_controls: Vec::new(),
            insert_into_parent: true,
            max_children_size: 0,
            insert_front: false,
        }
    }
}

/// Attached `CustomRenderComponent` (3D/item/paperdoll placeholders, excluded from pixel diff).
#[derive(Debug, Clone, Default)]
pub struct CustomRenderComponent {
    pub renderer: String,
    pub item_name: Option<String>,
    pub item_aux: i32,
    pub item_enchanted: bool,
    pub item_user_data: Option<Value>,
    pub paper_doll_type: Option<String>,
    pub paper_doll_params: Option<Value>,
}

/// Complete `UiControl` node (`spec_01` §1 & `spec_02` §0).
#[derive(Debug, Clone)]
pub struct UiControl {
    pub uid: u64,
    pub name: String,
    pub control_type: String,
    pub namespace: String,
    pub parent: Option<ControlId>,
    pub children: Vec<ControlId>,

    /// `+0x10`: ModSDK size lock (`set_size(..., resize_children=False)`).
    pub lock_size_by_modsdk: bool,
    /// `+0x11`: ModSDK position lock (`set_position(...)`).
    pub lock_pos_by_modsdk: bool,

    pub position: [f32; 2],
    pub size: [f32; 2],
    pub min_size_solved: [f32; 2],
    pub max_size_solved: [f32; 2],
    pub cached_global_pos: [f32; 2],
    pub pos_dirty: bool,

    /// `+0x38` visibility/enabled/state flags.
    pub visible_self: bool,
    pub visible_tree: bool,
    pub enabled_self: bool,
    pub enabled_tree: bool,
    pub hovered: bool,
    /// Bit `0x100` (`#text_edit_selected`).
    pub selected: bool,

    pub alpha: f32,
    pub propagate_alpha: bool,
    pub layer: i32,
    pub clips_children: bool,
    pub clip_offset: [f32; 2],
    pub allow_clipping: bool,
    pub enable_scissor_test: bool,

    pub property_bag: IndexMap<String, Value>,

    // Optional attached components
    pub layout: Option<LayoutComponent>,
    pub sprite: Option<SpriteComponent>,
    pub text: Option<TextComponent>,
    pub stack_panel: Option<StackPanelComponent>,
    pub grid: Option<GridComponent>,
    pub grid_item: Option<GridItemComponent>,
    pub collection: Option<CollectionComponent>,
    pub factory: Option<FactoryComponent>,
    pub input: Option<InputComponent>,
    pub button: Option<ButtonComponent>,
    pub gesture: Option<GestureComponent>,
    pub toggle: Option<ToggleComponent>,
    pub dropdown: Option<DropdownComponent>,
    pub slider: Option<SliderComponent>,
    pub slider_box: Option<SliderBoxComponent>,
    pub text_edit: Option<TextEditComponent>,
    pub scroll_view: Option<ScrollViewComponent>,
    pub focus: Option<FocusComponent>,
    pub focus_container: Option<FocusContainerComponent>,
    pub data_binding: Option<DataBindingComponent>,
    pub animation: Option<AnimationComponent>,
    pub sound: Option<SoundComponent>,
    pub custom_render: Option<CustomRenderComponent>,
}

impl UiControl {
    pub fn is_effectively_visible(&self) -> bool {
        self.visible_self && self.visible_tree
    }

    pub fn is_effectively_enabled(&self) -> bool {
        self.enabled_self && self.enabled_tree
    }
}

/// Arena-backed `VisualTree` with Bedrock dirty flags (`spec_01` §2.1) and
/// fine-grained incremental dirty tracking + component indices.
#[derive(Debug, Clone)]
pub struct VisualTree {
    pub screen_id: String,
    pub screen_def: String,
    pub visible: bool,
    pub is_hud: bool,
    pub render_only_when_topmost: bool,
    pub is_showing_menu: bool,

    pub root: ControlId,
    nodes: Vec<Option<UiControl>>,
    next_uid: u64,

    pub dirty_flags: u32,
    pub layout_vars_dirty: bool,
    pub bindings_dirty: bool,
    pub force_update: bool,
    pub force_layout_on_update: bool,
    pub last_layout_root_size: Option<[f32; 2]>,

    dirty_pos_roots: Vec<ControlId>,
    all_pos_dirty: bool,

    indices_dirty: bool,
    grid_controls: Vec<ControlId>,
    binding_controls: Vec<ControlId>,
    per_tick_binding_controls: Vec<ControlId>,
    scroll_view_controls: Vec<ControlId>,
    slider_controls: Vec<ControlId>,
    anim_controls: Vec<ControlId>,
    dropdown_controls: Vec<ControlId>,
    has_visible_view_binding: bool,
    has_alpha_view_binding: bool,
    has_enabled_view_binding: bool,
}

impl VisualTree {
    pub const DIRTY_TREE: u32 = 1;
    pub const DIRTY_FOCUS: u32 = 2;
    pub const DIRTY_LAYOUT: u32 = 4;
    pub const DIRTY_POST_LAYOUT: u32 = 8;
    pub const DIRTY_FACTORY_RESET: u32 = 16;
    pub const DIRTY_TRANSFORM: u32 = 32;
    pub const DIRTY_VISUAL: u32 = 64;
    pub const DIRTY_VISIBILITY: u32 = 128;

    /// Build a `VisualTree` from an instantiated `mcui_json::ResolvedControl`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_resolved(
        screen_id: String,
        screen_def: String,
        is_hud: bool,
        resolved: &ResolvedControl,
        lang: &LangTable,
        registry: Option<&UiRegistry>,
        env_vars: &IndexMap<String, Value>,
        default_font: &str,
        now_s: f64,
    ) -> Self {
        let render_only_when_topmost = resolved
            .properties
            .get("render_only_when_topmost")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let is_showing_menu = resolved
            .properties
            .get("is_showing_menu")
            .and_then(Value::as_bool)
            .unwrap_or(!is_hud);

        let mut tree = Self {
            screen_id,
            screen_def,
            visible: true,
            is_hud,
            render_only_when_topmost,
            is_showing_menu,
            root: ControlId(0),
            nodes: Vec::new(),
            next_uid: 1,
            dirty_flags: Self::DIRTY_TREE | Self::DIRTY_FOCUS | Self::DIRTY_LAYOUT,
            layout_vars_dirty: true,
            bindings_dirty: true,
            force_update: false,
            force_layout_on_update: false,
            last_layout_root_size: None,
            dirty_pos_roots: Vec::new(),
            all_pos_dirty: true,
            indices_dirty: true,
            grid_controls: Vec::new(),
            binding_controls: Vec::new(),
            per_tick_binding_controls: Vec::new(),
            scroll_view_controls: Vec::new(),
            slider_controls: Vec::new(),
            anim_controls: Vec::new(),
            dropdown_controls: Vec::new(),
            has_visible_view_binding: false,
            has_alpha_view_binding: false,
            has_enabled_view_binding: false,
        };

        let root_id = tree.build_node_recursive(
            None,
            resolved,
            true,
            true,
            true,
            lang,
            registry,
            env_vars,
            default_font,
            now_s,
        );
        tree.root = root_id;
        tree
    }

    /// Create a minimal blank `VisualTree` (useful for unit tests).
    pub fn new_empty(screen_id: &str, root_size: [f32; 2]) -> Self {
        let mut root = UiControl {
            uid: 1,
            name: "root".to_string(),
            control_type: "screen".to_string(),
            namespace: String::new(),
            parent: None,
            children: Vec::new(),
            lock_size_by_modsdk: false,
            lock_pos_by_modsdk: false,
            position: [0.0, 0.0],
            size: root_size,
            min_size_solved: [-32768.0, -32768.0],
            max_size_solved: [32767.0, 32767.0],
            cached_global_pos: [0.0, 0.0],
            pos_dirty: false,
            visible_self: true,
            visible_tree: true,
            enabled_self: true,
            enabled_tree: true,
            hovered: false,
            selected: false,
            alpha: 1.0,
            propagate_alpha: false,
            layer: 0,
            clips_children: false,
            clip_offset: [0.0, 0.0],
            allow_clipping: true,
            enable_scissor_test: false,
            property_bag: IndexMap::new(),
            layout: Some(LayoutComponent {
                size: LayoutAxisPair::pixels(root_size[0], root_size[1]),
                anchor_from: Anchor::TopLeft,
                anchor_to: Anchor::TopLeft,
                ..LayoutComponent::default()
            }),
            sprite: None,
            text: None,
            stack_panel: None,
            grid: None,
            grid_item: None,
            collection: None,
            factory: None,
            input: None,
            button: None,
            gesture: None,
            toggle: None,
            dropdown: None,
            slider: None,
            slider_box: None,
            text_edit: None,
            scroll_view: None,
            focus: None,
            focus_container: None,
            data_binding: None,
            animation: None,
            sound: None,
            custom_render: None,
        };
        root.pos_dirty = false;
        Self {
            screen_id: screen_id.to_string(),
            screen_def: String::new(),
            visible: true,
            is_hud: false,
            render_only_when_topmost: true,
            is_showing_menu: true,
            root: ControlId(0),
            nodes: vec![Some(root)],
            next_uid: 2,
            dirty_flags: Self::DIRTY_TREE | Self::DIRTY_LAYOUT,
            layout_vars_dirty: true,
            bindings_dirty: true,
            force_update: false,
            force_layout_on_update: false,
            last_layout_root_size: None,
            dirty_pos_roots: Vec::new(),
            all_pos_dirty: true,
            indices_dirty: true,
            grid_controls: Vec::new(),
            binding_controls: Vec::new(),
            per_tick_binding_controls: Vec::new(),
            scroll_view_controls: Vec::new(),
            slider_controls: Vec::new(),
            anim_controls: Vec::new(),
            dropdown_controls: Vec::new(),
            has_visible_view_binding: false,
            has_alpha_view_binding: false,
            has_enabled_view_binding: false,
        }
    }

    pub fn alloc_node(&mut self, mut ctrl: UiControl) -> ControlId {
        let id = ControlId(self.nodes.len());
        ctrl.uid = self.next_uid;
        self.next_uid += 1;
        self.nodes.push(Some(ctrl));
        id
    }

    /// Attach a `ResolvedControl` subtree onto `parent_id` using default settings.
    pub fn attach_resolved_control(
        &mut self,
        parent_id: ControlId,
        resolved: &ResolvedControl,
    ) -> ControlId {
        let (pvis, pen, pclip) = self
            .get(parent_id)
            .map(|p| (p.is_effectively_visible(), p.is_effectively_enabled(), p.allow_clipping))
            .unwrap_or((true, true, true));
        let empty_lang = LangTable::new();
        let empty_env = IndexMap::new();
        let cid = self.build_node_recursive(
            Some(parent_id),
            resolved,
            pvis,
            pen,
            pclip,
            &empty_lang,
            None,
            &empty_env,
            "smooth",
            0.0,
        );
        if let Some(p) = self.get_mut(parent_id) {
            p.children.push(cid);
        }
        self.mark_dirty(Self::DIRTY_TREE | Self::DIRTY_LAYOUT);
        cid
    }

    #[allow(clippy::too_many_arguments)]
    fn build_node_recursive(
        &mut self,
        parent: Option<ControlId>,
        resolved: &ResolvedControl,
        parent_visible: bool,
        parent_enabled: bool,
        parent_allow_clipping: bool,
        lang: &LangTable,
        registry: Option<&UiRegistry>,
        env_vars: &IndexMap<String, Value>,
        default_font: &str,
        now_s: f64,
    ) -> ControlId {
        let props = &resolved.properties;
        let ctype = resolved.control_type.as_str();

        let visible_self = props.get("visible").and_then(Value::as_bool).unwrap_or(true);
        let enabled_self = props.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let alpha = props.get("alpha").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        let propagate_alpha = props
            .get("propagate_alpha")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let layer = props.get("layer").and_then(Value::as_i64).unwrap_or(0) as i32;
        let clips_children = props
            .get("clips_children")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // Verified inheritance (`0x6f6dd60`): `allow_clipping` inherits from parent if omitted!
        let allow_clipping = props
            .get("allow_clipping")
            .and_then(Value::as_bool)
            .unwrap_or(parent_allow_clipping);
        let enable_scissor_test = props
            .get("enable_scissor_test")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let clip_offset = parse_f32_pair(props.get("clip_offset"), [0.0, 0.0]);

        let mut property_bag = IndexMap::new();
        if let Some(bag_obj) = props.get("property_bag").and_then(Value::as_object) {
            for (k, v) in bag_obj {
                property_bag.insert(k.clone(), v.clone());
            }
        }

        // LayoutComponent (attached to every UIControl)
        let mut layout = LayoutComponent::default();
        if let Some(off) = parse_layout_pair(props.get("offset")) {
            layout.offset = off;
        }
        if let Some(sz) = parse_layout_pair(props.get("size")) {
            layout.size = sz;
        }
        layout.min_size = parse_layout_pair(props.get("min_size"));
        layout.max_size = parse_layout_pair(props.get("max_size"));
        if let Some(af) = props.get("anchor_from").and_then(Value::as_str) {
            layout.anchor_from = Anchor::from_str_name(af);
        }
        if let Some(at) = props.get("anchor_to").and_then(Value::as_str) {
            layout.anchor_to = Anchor::from_str_name(at);
        }
        if let Some(dr) = props.get("draggable").and_then(Value::as_str) {
            layout.draggable = Draggable::from_str_name(dr);
        }
        layout.priority = props.get("priority").and_then(Value::as_i64).unwrap_or(0) as i32;
        if let Some(pr) = props.get("priority_rule").and_then(Value::as_str) {
            layout.priority_rule = PriorityRule::from_str_name(pr);
        }
        layout.contained = props.get("contained").and_then(Value::as_bool).unwrap_or(false);
        layout.follows_cursor = props
            .get("follows_cursor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        layout.follows_cursor_inside_parent = props
            .get("follows_cursor_inside_parent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        layout.inherit_max_sibling_width = props
            .get("inherit_max_sibling_width")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        layout.inherit_max_sibling_height = props
            .get("inherit_max_sibling_height")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // SpriteComponent
        let sprite = if ctype == "image" {
            Some(parse_sprite_component(props))
        } else {
            None
        };

        // TextComponent
        let text = if ctype == "label" {
            Some(parse_text_component(props, lang, default_font))
        } else {
            None
        };

        // StackPanelComponent
        let stack_panel = if ctype == "stack_panel" {
            Some(StackPanelComponent {
                orientation: props
                    .get("orientation")
                    .and_then(Value::as_str)
                    .map(|s| Orientation::from_str_name(s, Orientation::Vertical))
                    .unwrap_or(Orientation::Vertical),
                use_child_anchors: props
                    .get("use_child_anchors")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                use_priority: props
                    .get("use_priority")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        } else {
            None
        };

        // GridComponent
        let grid = if ctype == "grid" || ctype == "stack_grid" {
            let dims = parse_i32_pair(props.get("grid_dimensions"), [0, 0]);
            let auto_expand = props
                .get("auto_expand")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if auto_expand {
                layout.is_layout_proxy = true;
            }
            Some(GridComponent {
                grid_dimensions: dims,
                default_grid_dimensions: dims,
                maximum_grid_items: props
                    .get("maximum_grid_items")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
                auto_expand,
                grid_dimension_binding: props
                    .get("grid_dimension_binding")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                collection_name: props
                    .get("collection_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                rescaling_type: props
                    .get("grid_rescaling_type")
                    .and_then(Value::as_str)
                    .map(|s| Orientation::from_str_name(s, Orientation::None))
                    .unwrap_or(Orientation::None),
                fill_direction: props
                    .get("grid_fill_direction")
                    .and_then(Value::as_str)
                    .map(|s| Orientation::from_str_name(s, Orientation::None))
                    .unwrap_or(Orientation::None),
                grid_item_template: None,
                grid_item_template_ref: props
                    .get("grid_item_template")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                template_base_name: String::new(),
                recycled_controls: Vec::new(),
                total_created_count: 0,
                rendered_range: [0, 0],
                needs_refresh: true,
            })
        } else {
            None
        };

        // GridItemComponent (ONLY if parent has GridComponent, `0x6f7a6a8`!)
        let parent_has_grid = parent
            .and_then(|pid| self.get(pid))
            .is_some_and(|p| p.grid.is_some());
        let grid_item = if parent_has_grid {
            let gp = parse_i32_pair(props.get("grid_position"), [0, 0]);
            let cols = parent
                .and_then(|pid| self.get(pid))
                .and_then(|p| p.grid.as_ref())
                .map(|g| g.grid_dimensions[0])
                .unwrap_or(0);
            let coll_idx = props
                .get("collection_index")
                .and_then(Value::as_i64)
                .map(|v| v as i32)
                .unwrap_or_else(|| gp[0] + cols * gp[1]);
            Some(GridItemComponent {
                collection_index: coll_idx,
                grid_position: gp,
            })
        } else {
            None
        };

        // CollectionComponent
        let collection = if matches!(ctype, "collection_panel" | "stack_panel")
            || props.contains_key("collection_name")
        {
            Some(CollectionComponent {
                collection_name: props
                    .get("collection_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                collection_index: props
                    .get("collection_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1) as i32,
                collection_length: 0,
            })
        } else {
            None
        };

        // FactoryComponent
        let factory = props.get("factory").and_then(Value::as_object).map(|fobj| {
            let mut control_ids = IndexMap::new();
            if let Some(cids) = fobj.get("control_ids").and_then(Value::as_object) {
                for (k, v) in cids {
                    if let Some(s) = v.as_str() {
                        control_ids.insert(k.clone(), s.to_string());
                    }
                }
            }
            let mut factory_variables = IndexMap::new();
            if let Some(fvars) = fobj.get("factory_variables").and_then(Value::as_array) {
                for fv in fvars {
                    if let Some(vname) = fv.as_str() {
                        if let Some(val) = resolved.variables.get(vname) {
                            factory_variables.insert(vname.to_string(), val.clone());
                        }
                    }
                }
            }
            FactoryComponent {
                name: fobj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                control_name: fobj
                    .get("control_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                control_ids,
                factory_variables,
                control_template: None,
                created_controls: Vec::new(),
                insert_into_parent: false,
                max_children_size: fobj
                    .get("max_children_size")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
                insert_front: fobj
                    .get("insert_location")
                    .and_then(Value::as_str)
                    == Some("front"),
            }
        });

        // InputComponent
        let needs_input = matches!(
            ctype,
            "button"
                | "toggle"
                | "dropdown"
                | "slider"
                | "slider_box"
                | "edit_box"
                | "scroll_view"
                | "input_panel"
                | "screen"
        ) || props.contains_key("button_mappings")
            || props.contains_key("modal")
            || props.contains_key("always_listen_to_input");
        let input = if needs_input {
            Some(parse_input_component(props))
        } else {
            None
        };

        // ButtonComponent
        let button = if ctype == "button" {
            Some(ButtonComponent {
                default_control: prop_str(props, "default_control", "default"),
                hover_control: prop_str(props, "hover_control", "hover"),
                pressed_control: prop_str(props, "pressed_control", "pressed"),
                locked_control: prop_str(props, "locked_control", "locked"),
                pressed: false,
                hovered: false,
                consume_event: props
                    .get("consume_event")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                allow_hover_style: true,
                pointer_inside_while_pressed: false,
            })
        } else {
            None
        };

        // GestureComponent (`0x1471d0680` / `0x1471d2370` / `0x1471db580`, `spec_02_win311_delta` §1):
        // - `input_panel` (`case 8`): attached unconditionally (`is_handle_button_move_event` defaults false).
        // - `button` (`case 0`): attached ONLY if JSON explicitly sets `"is_handle_button_move_event": true`!
        // - Other controls: attached ONLY if JSON explicitly defines `gesture_tracking_button`.
        let json_handle_move = props
            .get("is_handle_button_move_event")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let gesture = if ctype == "input_panel"
            || (ctype == "button" && json_handle_move)
            || props.contains_key("gesture_tracking_button")
        {
            Some(GestureComponent {
                tracking: false,
                handle_button_move_event: json_handle_move,
                last_pos: [0.0, 0.0],
                tracking_button: prop_str(props, "gesture_tracking_button", ""),
            })
        } else {
            None
        };

        // ToggleComponent
        let toggle = if ctype == "toggle" || ctype == "dropdown" {
            let tname = prop_str(props, "toggle_name", "");
            let thash = fnv1a_32(&tname);
            let default_state = props
                .get("toggle_default_state")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            property_bag
                .entry("#toggle_state".to_string())
                .or_insert_with(|| json!(default_state));
            Some(ToggleComponent {
                checked_control: prop_str(props, "checked_control", "checked"),
                unchecked_control: prop_str(props, "unchecked_control", "unchecked"),
                checked_hover_control: prop_str(props, "checked_hover_control", "checked_hover"),
                unchecked_hover_control: prop_str(
                    props,
                    "unchecked_hover_control",
                    "unchecked_hover",
                ),
                checked_locked_control: prop_str(
                    props,
                    "checked_locked_control",
                    "checked_locked",
                ),
                checked_locked_hover_control: prop_str(
                    props,
                    "checked_locked_hover_control",
                    "checked_locked_hover",
                ),
                unchecked_locked_control: prop_str(
                    props,
                    "unchecked_locked_control",
                    "unchecked_locked",
                ),
                unchecked_locked_hover_control: prop_str(
                    props,
                    "unchecked_locked_hover_control",
                    "unchecked_locked_hover",
                ),
                checked: default_state,
                hovered: false,
                radio_toggle_group: props
                    .get("radio_toggle_group")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                toggle_default_state: default_state,
                enable_directional_toggling: props
                    .get("enable_directional_toggling")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                toggle_name: tname,
                toggle_name_hash: thash,
                toggle_group_forced_index: props
                    .get("toggle_group_forced_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1) as i32,
                toggle_group_default_selected: props
                    .get("toggle_group_default_selected")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
            })
        } else {
            None
        };

        // DropdownComponent
        let dropdown = if ctype == "dropdown" {
            Some(DropdownComponent {
                dropdown_name: prop_str(props, "dropdown_name", ""),
                dropdown_content_control: prop_str(props, "dropdown_content_control", ""),
                dropdown_area: prop_str(props, "dropdown_area", ""),
            })
        } else {
            None
        };

        // SliderComponent
        let slider = if ctype == "slider" {
            let steps = props
                .get("slider_steps")
                .and_then(Value::as_i64)
                .or_else(|| property_bag.get("#slider_steps").and_then(Value::as_i64))
                .unwrap_or(1)
                .max(1) as i32;
            let stepped = steps > 1;
            let init_val = property_bag
                .get("#slider_value")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32;
            let (norm, cur_step) = if stepped {
                let max_idx = (steps - 1).max(1);
                let st = (init_val as i32).clamp(0, max_idx);
                ((st as f32) / (max_idx as f32), st)
            } else {
                (init_val.clamp(0.0, 1.0), 0)
            };
            Some(SliderComponent {
                slider_name: prop_str(props, "slider_name", ""),
                slider_box_control: prop_str(props, "slider_box_control", "slider_box"),
                default_control: prop_str(props, "default_control", "slider_bar_default"),
                hover_control: prop_str(props, "hover_control", "slider_bar_hover"),
                progress_control: prop_str(props, "progress_control", "slider_progress"),
                progress_hover_control: prop_str(
                    props,
                    "progress_hover_control",
                    "slider_progress_hover",
                ),
                background_control: prop_str(props, "background_control", "slider_background"),
                background_hover_control: prop_str(
                    props,
                    "background_hover_control",
                    "slider_background_hover",
                ),
                dragging: false,
                drag_locked: false,
                drag_start_pos: [0.0, 0.0],
                slider_direction: if props.get("slider_direction").and_then(Value::as_str)
                    == Some("vertical")
                {
                    1
                } else {
                    0
                },
                slider_inverted: props
                    .get("slider_inverted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                normalized_value: norm,
                current_step: cur_step,
                slider_steps: steps,
                stepped,
                slider_speed: props
                    .get("slider_speed")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
                slider_timeout: props
                    .get("slider_timeout")
                    .and_then(Value::as_f64)
                    .unwrap_or(if stepped { 0.25 } else { 0.0 })
                    as f32,
                hovered: false,
                slider_select_on_hover: props
                    .get("slider_select_on_hover")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        } else {
            None
        };

        // SliderBoxComponent
        let slider_box = if ctype == "slider_box" {
            Some(SliderBoxComponent {
                default_control: prop_str(props, "default_control", "default"),
                hover_control: prop_str(props, "hover_control", "hover"),
                locked_control: prop_str(props, "locked_control", "locked"),
                indent_control: prop_str(props, "indent_control", "indent"),
                hovered: false,
                indented: false,
            })
        } else {
            None
        };

        // TextEditComponent
        let text_edit = if ctype == "edit_box" {
            Some(TextEditComponent {
                text_box_name: prop_str(props, "text_box_name", ""),
                text_control: prop_str(props, "text_control", "display_text"),
                place_holder_control: prop_str(props, "place_holder_control", "place_holder_control"),
                default_control: prop_str(props, "default_control", "default"),
                hover_control: prop_str(props, "hover_control", "hover"),
                pressed_control: prop_str(props, "pressed_control", "pressed"),
                locked_control: prop_str(props, "locked_control", "locked"),
                text: String::new(),
                max_length: props
                    .get("max_length")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32,
                constrain_to_rect: props
                    .get("constrain_to_rect")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                enabled_newline: props
                    .get("enabled_newline")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                text_type: props
                    .get("text_type")
                    .and_then(Value::as_str)
                    .map(TextType::from_str_name)
                    .unwrap_or(TextType::ExtendedAscii),
                can_be_deselected: props
                    .get("can_be_deselected")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                always_listening: props
                    .get("always_listening")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                selected: false,
                hovered: false,
                hover_text_color: None,
                saved_text_color: None,
            })
        } else {
            None
        };

        // ScrollViewComponent
        let scroll_view = if ctype == "scroll_view" {
            property_bag
                .entry("#scrollbar_hit_bottom".to_string())
                .or_insert_with(|| json!(false));
            property_bag
                .entry("#scrolled_to_end".to_string())
                .or_insert_with(|| json!(true));
            Some(ScrollViewComponent {
                scroll_view_port: prop_str(props, "scroll_view_port", "scrolling_view_port"),
                scroll_content: prop_str(props, "scroll_content", "scrolling_content"),
                scrollbar_track: prop_str(props, "scrollbar_track", "track"),
                scrollbar_box: prop_str(props, "scrollbar_box", "box"),
                scroll_box_and_track_panel: prop_str(
                    props,
                    "scroll_box_and_track_panel",
                    "bar_and_track",
                ),
                scroll_speed: props
                    .get("scroll_speed")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
                gesture_control_enabled: props
                    .get("gesture_control_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                always_handle_scrolling: props
                    .get("always_handle_scrolling")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                touch_mode: props
                    .get("touch_mode")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                allow_scroll_even_when_content_fits: props
                    .get("allow_scroll_even_when_content_fits")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                scrollbar_always_visible: props
                    .get("scrollbar_always_visible")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                can_scroll: props
                    .get("can_scroll")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                jump_to_bottom_on_update: props
                    .get("jump_to_bottom_on_update")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ..ScrollViewComponent::default()
            })
        } else {
            None
        };

        // FocusComponent & FocusContainerComponent
        let focus = if props.contains_key("focus_enabled")
            || props.contains_key("focus_identifier")
            || props.contains_key("default_focus_precedence")
            || matches!(ctype, "button" | "toggle" | "slider" | "edit_box" | "dropdown")
        {
            Some(FocusComponent {
                default_focus_precedence: props
                    .get("default_focus_precedence")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
                focus_enabled: props
                    .get("focus_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                focus_wrap_enabled: props
                    .get("focus_wrap_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                focus_magnet_enabled: props
                    .get("focus_magnet_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                focus_identifier: prop_str(props, "focus_identifier", ""),
                reset_on_focus_lost: props
                    .get("reset_on_focus_lost")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                focus_change: [
                    prop_str(props, "focus_change_up", ""),
                    prop_str(props, "focus_change_down", ""),
                    prop_str(props, "focus_change_left", ""),
                    prop_str(props, "focus_change_right", ""),
                ],
                focused: false,
            })
        } else {
            None
        };

        let focus_container = if props
            .get("focus_container")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            Some(FocusContainerComponent {
                nav_modes: [
                    FocusNavMode::from_str_name(&prop_str(props, "focus_navigation_mode_up", "")),
                    FocusNavMode::from_str_name(&prop_str(props, "focus_navigation_mode_down", "")),
                    FocusNavMode::from_str_name(&prop_str(props, "focus_navigation_mode_left", "")),
                    FocusNavMode::from_str_name(&prop_str(
                        props,
                        "focus_navigation_mode_right",
                        "",
                    )),
                ],
            })
        } else {
            None
        };

        // DataBindingComponent
        let has_grid = grid.is_some();
        let grid_dim_binding = grid.as_ref().map(|g| g.grid_dimension_binding.clone());
        let has_coll_or_fac = collection.is_some() || factory.is_some();
        let data_binding = if let Some(arr) = props.get("bindings").and_then(Value::as_array) {
            let mut db = DataBindingComponent::default();
            for item in arr {
                if let Some(entry) = BindingEntry::from_json(item) {
                    db.push_entry(
                        entry,
                        grid_dim_binding.as_deref(),
                        has_grid,
                        has_coll_or_fac,
                    );
                }
            }
            Some(db)
        } else if grid_item.is_some() {
            // Auto-attach DataBindingComponent on GridItem per `0x6f7a7bc`
            Some(DataBindingComponent::default())
        } else {
            None
        };

        // AnimationComponent
        let animation = parse_animation_component(
            props,
            alpha,
            registry,
            &resolved.namespace,
            env_vars,
        );

        // SoundComponent (forced allocation on button/dropdown/toggle/edit_box per `spec_03` §5.2)
        let force_sound = matches!(ctype, "button" | "dropdown" | "toggle" | "edit_box");
        let sound = SoundComponent::from_props(props, force_sound, now_s);

        // CustomRenderComponent
        let custom_render = if ctype == "custom" {
            Some(CustomRenderComponent {
                renderer: prop_str(props, "renderer", "custom"),
                ..CustomRenderComponent::default()
            })
        } else {
            None
        };

        let visible_tree = parent_visible;
        let enabled_tree = parent_enabled;

        let node = UiControl {
            uid: 0,
            name: resolved.name.clone(),
            control_type: resolved.control_type.clone(),
            namespace: resolved.namespace.clone(),
            parent,
            children: Vec::new(),
            lock_size_by_modsdk: false,
            lock_pos_by_modsdk: false,
            position: [0.0, 0.0],
            size: [0.0, 0.0],
            min_size_solved: [-32768.0, -32768.0],
            max_size_solved: [32767.0, 32767.0],
            cached_global_pos: [0.0, 0.0],
            pos_dirty: true,
            visible_self,
            visible_tree,
            enabled_self,
            enabled_tree,
            hovered: false,
            selected: false,
            alpha,
            propagate_alpha,
            layer,
            clips_children,
            clip_offset,
            allow_clipping,
            enable_scissor_test,
            property_bag,
            layout: Some(layout),
            sprite,
            text,
            stack_panel,
            grid,
            grid_item,
            collection,
            factory,
            input,
            button,
            gesture,
            toggle,
            dropdown,
            slider,
            slider_box,
            text_edit,
            scroll_view,
            focus,
            focus_container,
            data_binding,
            animation,
            sound,
            custom_render,
        };

        let my_id = self.alloc_node(node);
        let child_vis = visible_self && visible_tree;
        let child_en = enabled_self && enabled_tree;

        let mut child_ids = Vec::with_capacity(resolved.children.len());
        for ch in &resolved.children {
            let cid = self.build_node_recursive(
                Some(my_id),
                ch,
                child_vis,
                child_en,
                allow_clipping,
                lang,
                registry,
                env_vars,
                default_font,
                now_s,
            );
            child_ids.push(cid);
        }
        if let Some(n) = self.get_mut(my_id) {
            n.children = child_ids;
        }

        // Initial visual state synchronization for interactive controls
        if ctype == "button" {
            sync_button_visuals(self, my_id);
        } else if ctype == "toggle" || ctype == "dropdown" {
            sync_toggle_visuals(self, my_id);
        } else if ctype == "slider" {
            sync_slider_visuals(self, my_id);
        }

        my_id
    }

    #[inline]
    pub fn get(&self, id: ControlId) -> Option<&UiControl> {
        self.nodes.get(id.0)?.as_ref()
    }

    #[inline]
    pub fn get_mut(&mut self, id: ControlId) -> Option<&mut UiControl> {
        self.nodes.get_mut(id.0)?.as_mut()
    }

    pub fn mark_dirty(&mut self, bits: u32) {
        self.dirty_flags |= bits;
        if (bits & (Self::DIRTY_LAYOUT | Self::DIRTY_TREE)) != 0 {
            self.layout_vars_dirty = true;
        }
        if (bits & Self::DIRTY_TREE) != 0 {
            self.bindings_dirty = true;
            self.indices_dirty = true;
        }
    }

    pub fn mark_visual_dirty(&mut self) {
        self.dirty_flags |= Self::DIRTY_VISUAL;
    }

    pub fn mark_indices_dirty(&mut self) {
        self.indices_dirty = true;
    }

    /// True if any structural, focus, binding, or layout pass is pending.
    #[inline]
    pub fn needs_layout_or_binding_pass(&self) -> bool {
        (self.dirty_flags
            & (Self::DIRTY_TREE
                | Self::DIRTY_FOCUS
                | Self::DIRTY_LAYOUT
                | Self::DIRTY_POST_LAYOUT
                | Self::DIRTY_FACTORY_RESET))
            != 0
            || self.layout_vars_dirty
            || self.bindings_dirty
    }

    /// True if any subtree needs `cached_global_pos` refreshed.
    #[inline]
    pub fn has_dirty_positions(&self) -> bool {
        self.all_pos_dirty
            || !self.dirty_pos_roots.is_empty()
            || (self.dirty_flags & Self::DIRTY_TRANSFORM) != 0
    }

    pub fn is_dirty(&self) -> bool {
        self.needs_layout_or_binding_pass() || self.has_dirty_positions()
    }

    /// Lazily rebuild structural component indices in a single zero-clone DFS pass.
    pub fn ensure_indices(&mut self) {
        if !self.indices_dirty {
            return;
        }
        self.grid_controls.clear();
        self.binding_controls.clear();
        self.per_tick_binding_controls.clear();
        self.scroll_view_controls.clear();
        self.slider_controls.clear();
        self.anim_controls.clear();
        self.dropdown_controls.clear();
        self.has_visible_view_binding = false;
        self.has_alpha_view_binding = false;
        self.has_enabled_view_binding = false;

        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let Some(c) = self.nodes.get(id.0).and_then(Option::as_ref) else {
                continue;
            };
            if c.grid.is_some() {
                self.grid_controls.push(id);
            }
            if let Some(ref db) = c.data_binding {
                if !db.structural.is_empty()
                    || !db.non_structural.is_empty()
                    || !db.per_tick.is_empty()
                {
                    self.binding_controls.push(id);
                    if !db.per_tick.is_empty() {
                        self.per_tick_binding_controls.push(id);
                    }
                    for e in db
                        .structural
                        .iter()
                        .chain(db.non_structural.iter())
                        .chain(db.per_tick.iter())
                    {
                        if e.binding_type == crate::binding::BindingType::View {
                            let src = e.effective_source();
                            if src.contains("#visible") {
                                self.has_visible_view_binding = true;
                            }
                            if src.contains("#alpha") {
                                self.has_alpha_view_binding = true;
                            }
                            if src.contains("#enabled") {
                                self.has_enabled_view_binding = true;
                            }
                        }
                    }
                }
            }
            if c.scroll_view.is_some() {
                self.scroll_view_controls.push(id);
            }
            if c.slider.is_some() {
                self.slider_controls.push(id);
            }
            if c.animation.is_some() {
                self.anim_controls.push(id);
            }
            if c.dropdown.is_some() {
                self.dropdown_controls.push(id);
            }
            for &ch in c.children.iter().rev() {
                stack.push(ch);
            }
        }
        self.indices_dirty = false;
    }

    #[inline]
    pub fn grid_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.grid_controls.clone()
    }

    #[inline]
    pub fn binding_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.binding_controls.clone()
    }

    #[inline]
    pub fn per_tick_binding_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.per_tick_binding_controls.clone()
    }

    #[inline]
    pub fn scroll_view_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.scroll_view_controls.clone()
    }

    #[inline]
    pub fn slider_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.slider_controls.clone()
    }

    #[inline]
    pub fn anim_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.anim_controls.clone()
    }

    #[inline]
    pub fn dropdown_controls_cached(&mut self) -> Vec<ControlId> {
        self.ensure_indices();
        self.dropdown_controls.clone()
    }

    #[inline]
    pub fn has_any_bindings(&mut self) -> bool {
        self.ensure_indices();
        !self.binding_controls.is_empty()
    }

    #[inline]
    pub fn has_any_per_tick_bindings(&mut self) -> bool {
        self.ensure_indices();
        !self.per_tick_binding_controls.is_empty()
    }

    #[inline]
    pub fn has_alpha_view_bindings(&mut self) -> bool {
        self.ensure_indices();
        self.has_alpha_view_binding
    }

    #[inline]
    pub fn has_enabled_view_bindings(&mut self) -> bool {
        self.ensure_indices();
        self.has_enabled_view_binding
    }

    /// True if toggling `visible_self` on `id` can change layout of `id`'s parent or siblings
    /// (i.e. parent is a `StackPanel` or uses `%c` / `%cm` content sizing).
    pub fn parent_layout_depends_on_child_visibility(&self, id: ControlId) -> bool {
        let Some(parent_id) = self.get(id).and_then(|c| c.parent) else {
            return false;
        };
        let Some(parent) = self.get(parent_id) else {
            return false;
        };
        if parent.stack_panel.is_some() {
            return true;
        }
        if let Some(ref l) = parent.layout {
            if layout_pair_uses_children(&l.size)
                || layout_pair_uses_children(&l.offset)
                || l.min_size.as_ref().is_some_and(layout_pair_uses_children)
                || l.max_size.as_ref().is_some_and(layout_pair_uses_children)
            {
                return true;
            }
        }
        false
    }

    /// True if toggling visibility on `id` requires re-running `run_bind_data`.
    pub fn visibility_change_affects_bindings(&mut self, id: ControlId) -> bool {
        self.ensure_indices();
        if self.binding_controls.is_empty() {
            return false;
        }
        if self.has_visible_view_binding {
            return true;
        }
        for i in 0..self.binding_controls.len() {
            let bc = self.binding_controls[i];
            let relevant = self
                .get(bc)
                .and_then(|c| c.data_binding.as_ref())
                .is_some_and(|db| {
                    db.structural
                        .iter()
                        .chain(db.non_structural.iter())
                        .any(|e| match e.condition {
                            crate::binding::BindingCondition::Visible
                            | crate::binding::BindingCondition::VisibilityChanged => true,
                            crate::binding::BindingCondition::Once => !e.has_bound,
                            _ => false,
                        })
                });
            if relevant && self.is_descendant_or_self(bc, id) {
                return true;
            }
        }
        false
    }

    /// True if changing `size` on `id` could affect its own position, children, parent, or siblings.
    pub fn size_change_affects_layout(&self, id: ControlId) -> bool {
        if id == self.root {
            return true;
        }
        let Some(c) = self.get(id) else {
            return false;
        };
        if !c.children.is_empty()
            || c.text.is_some()
            || c.name == "scrolling_content"
            || c.name == "scrolling_view_port"
        {
            return true;
        }
        if let Some(ref l) = c.layout {
            if l.inherit_max_sibling_width || l.inherit_max_sibling_height {
                return true;
            }
            if !c.lock_pos_by_modsdk && l.anchor_to != Anchor::TopLeft {
                return true;
            }
            if layout_pair_uses_self(&l.size)
                || (!c.lock_pos_by_modsdk && layout_pair_uses_self(&l.offset))
            {
                return true;
            }
        }
        if let Some(pid) = c.parent {
            if let Some(p) = self.get(pid) {
                if p.stack_panel.is_some()
                    || p.grid.is_some()
                    || p.scroll_view.is_some()
                    || p.slider.is_some()
                {
                    return true;
                }
                if let Some(ref pl) = p.layout {
                    if layout_pair_uses_children(&pl.size)
                        || layout_pair_uses_children(&pl.offset)
                        || pl.min_size.as_ref().is_some_and(layout_pair_uses_children)
                        || pl.max_size.as_ref().is_some_and(layout_pair_uses_children)
                    {
                        return true;
                    }
                }
                for &sib in &p.children {
                    if sib == id {
                        continue;
                    }
                    if let Some(sl) = self.get(sib).and_then(|s| s.layout.as_ref()) {
                        if sl.inherit_max_sibling_width
                            || sl.inherit_max_sibling_height
                            || layout_pair_uses_siblings(&sl.size)
                            || layout_pair_uses_siblings(&sl.offset)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Resolve a control by absolute path (e.g. `"/root/panel/__pyr_1"` or `""` / `"/"` for root).
    pub fn get_by_path(&self, path: &str) -> Option<ControlId> {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            return Some(self.root);
        }
        let mut cur = self.root;
        for seg in trimmed.split('/') {
            if seg.is_empty() {
                continue;
            }
            let node = self.get(cur)?;
            // Allow matching root's own name as optional first segment if not a direct child
            let found = node
                .children
                .iter()
                .copied()
                .find(|&cid| self.get(cid).is_some_and(|c| c.name == seg));
            if let Some(next) = found {
                cur = next;
            } else if cur == self.root && node.name == seg {
                continue;
            } else {
                return None;
            }
        }
        Some(cur)
    }

    /// Return the canonical ModSDK path for `id` (e.g. `"/root/__pyr_3"`, `"/"` for root).
    pub fn get_path(&self, id: ControlId) -> String {
        let mut segs = Vec::new();
        let mut cur = id;
        while cur != self.root {
            let Some(c) = self.get(cur) else { break };
            segs.push(c.name.as_str());
            match c.parent {
                Some(p) => cur = p,
                None => break,
            }
        }
        if segs.is_empty() {
            return "/".to_string();
        }
        segs.reverse();
        let mut out = String::new();
        for s in segs {
            out.push('/');
            out.push_str(s);
        }
        out
    }

    /// Find first descendant matching `name` via pre-order DFS.
    pub fn find_descendant_by_name(&self, start: ControlId, name: &str) -> Option<ControlId> {
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            let Some(c) = self.get(id) else { continue };
            if id != start && c.name == name {
                return Some(id);
            }
            for &ch in c.children.iter().rev() {
                stack.push(ch);
            }
        }
        None
    }

    /// True if `node == ancestor` or `ancestor` is in `node`'s parent chain.
    pub fn is_descendant_or_self(&self, node: ControlId, ancestor: ControlId) -> bool {
        let mut cur = Some(node);
        while let Some(id) = cur {
            if id == ancestor {
                return true;
            }
            cur = self.get(id).and_then(|c| c.parent);
        }
        false
    }

    /// Pre-order DFS listing of all live nodes under `start`.
    pub fn dfs_preorder(&self, start: ControlId) -> Vec<ControlId> {
        let mut out = Vec::new();
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            let Some(c) = self.get(id) else { continue };
            out.push(id);
            for &ch in c.children.iter().rev() {
                stack.push(ch);
            }
        }
        out
    }

    /// Clone `template_id` subtree, attach to `parent_id`, rename root to `new_name` (`0x98bcdb0`).
    pub fn clone_subtree(
        &mut self,
        template_id: ControlId,
        parent_id: ControlId,
        new_name: &str,
    ) -> Option<ControlId> {
        if self.get(template_id).is_none() || self.get(parent_id).is_none() {
            return None;
        }
        let (pvis, pen) = self
            .get(parent_id)
            .map(|p| (p.is_effectively_visible(), p.is_effectively_enabled()))?;

        let new_root = self.clone_node_recursive(template_id, Some(parent_id), pvis, pen)?;
        if let Some(n) = self.get_mut(new_root) {
            n.name = new_name.to_string();
        }
        if let Some(p) = self.get_mut(parent_id) {
            p.children.push(new_root);
        }
        self.mark_dirty(Self::DIRTY_TREE | Self::DIRTY_LAYOUT);
        Some(new_root)
    }

    fn clone_node_recursive(
        &mut self,
        src_id: ControlId,
        new_parent: Option<ControlId>,
        parent_vis: bool,
        parent_en: bool,
    ) -> Option<ControlId> {
        let src = self.get(src_id)?.clone();
        let src_children = src.children.clone();
        let mut cloned = src;
        cloned.parent = new_parent;
        cloned.children.clear();
        cloned.visible_tree = parent_vis;
        cloned.enabled_tree = parent_en;
        cloned.pos_dirty = true;
        // Cloned control starts with clean ModSDK lock flags unless already set on template
        let new_id = self.alloc_node(cloned);

        let next_vis = parent_vis && self.get(new_id).is_some_and(|c| c.visible_self);
        let next_en = parent_en && self.get(new_id).is_some_and(|c| c.enabled_self);
        let mut new_children = Vec::with_capacity(src_children.len());
        for ch in src_children {
            if let Some(cid) = self.clone_node_recursive(ch, Some(new_id), next_vis, next_en) {
                new_children.push(cid);
            }
        }
        if let Some(n) = self.get_mut(new_id) {
            n.children = new_children;
        }
        Some(new_id)
    }

    /// Detach `id` from its parent and remove its entire subtree.
    pub fn remove_subtree(&mut self, id: ControlId) -> bool {
        if id == self.root {
            return false;
        }
        let Some(parent_id) = self.get(id).and_then(|c| c.parent) else {
            return false;
        };
        if let Some(p) = self.get_mut(parent_id) {
            p.children.retain(|&c| c != id);
        }
        let to_remove = self.dfs_preorder(id);
        for rid in to_remove {
            if let Some(slot) = self.nodes.get_mut(rid.0) {
                *slot = None;
            }
        }
        self.mark_dirty(Self::DIRTY_TREE | Self::DIRTY_LAYOUT);
        true
    }

    /// Set `visible_self` and propagate `visible_tree` down the subtree with early pruning
    /// and zero per-node `Vec` cloning.
    pub fn set_visible(&mut self, id: ControlId, visible: bool) -> bool {
        let (changed, eff) = match self.get_mut(id) {
            Some(c) => {
                let ch = c.visible_self != visible;
                c.visible_self = visible;
                (ch, c.visible_self && c.visible_tree)
            }
            None => return false,
        };
        if !changed {
            return false;
        }
        self.dirty_flags |= Self::DIRTY_VISIBILITY | Self::DIRTY_VISUAL;
        let mut stack: Vec<(ControlId, bool)> = Vec::new();
        if let Some(c) = self.get(id) {
            for &ch in &c.children {
                stack.push((ch, eff));
            }
        }
        while let Some((cid, parent_eff)) = stack.pop() {
            if let Some(c) = self.get_mut(cid) {
                if c.visible_tree == parent_eff {
                    continue;
                }
                let old_eff = c.visible_self && c.visible_tree;
                c.visible_tree = parent_eff;
                let new_eff = c.visible_self && parent_eff;
                if new_eff != old_eff {
                    for &ch in &c.children {
                        stack.push((ch, new_eff));
                    }
                }
            }
        }
        true
    }

    /// Set `enabled_self` and propagate `enabled_tree` down the subtree with early pruning
    /// and zero per-node `Vec` cloning.
    pub fn set_enabled(&mut self, id: ControlId, enabled: bool) -> bool {
        let (changed, eff) = match self.get_mut(id) {
            Some(c) => {
                let ch = c.enabled_self != enabled;
                c.enabled_self = enabled;
                (ch, c.enabled_self && c.enabled_tree)
            }
            None => return false,
        };
        if !changed {
            return false;
        }
        self.dirty_flags |= Self::DIRTY_VISUAL;
        let mut stack: Vec<(ControlId, bool)> = Vec::new();
        if let Some(c) = self.get(id) {
            for &ch in &c.children {
                stack.push((ch, eff));
            }
        }
        while let Some((cid, parent_eff)) = stack.pop() {
            if let Some(c) = self.get_mut(cid) {
                if c.enabled_tree == parent_eff {
                    continue;
                }
                let old_eff = c.enabled_self && c.enabled_tree;
                c.enabled_tree = parent_eff;
                let new_eff = c.enabled_self && parent_eff;
                if new_eff != old_eff {
                    for &ch in &c.children {
                        stack.push((ch, new_eff));
                    }
                }
            }
        }
        true
    }

    /// Layout-driven `UIControl::setPosition` (`0x6f6436c`): no-op if `lock_pos_by_modsdk`!
    pub fn set_position_from_layout(&mut self, id: ControlId, pos: [f32; 2]) {
        let pos = [sanitize_f32(pos[0]), sanitize_f32(pos[1])];
        let changed = match self.get_mut(id) {
            Some(c) => {
                if c.lock_pos_by_modsdk {
                    return;
                }
                if c.position[0] != pos[0] || c.position[1] != pos[1] {
                    c.position = pos;
                    true
                } else {
                    false
                }
            }
            None => return,
        };
        if changed {
            self.set_cached_position_dirty(id);
        }
    }

    /// ModSDK `SetPosition` (`0x98b729c`): unlocks, writes position, marks dirty, and sets `lock_pos_by_modsdk = true`!
    pub fn set_position_modsdk(&mut self, id: ControlId, pos: [f32; 2]) -> bool {
        let pos = [sanitize_f32(pos[0]), sanitize_f32(pos[1])];
        let (changed, parent_id) = match self.get_mut(id) {
            Some(c) => {
                c.lock_pos_by_modsdk = false;
                let ch = c.position[0] != pos[0] || c.position[1] != pos[1];
                c.position = pos;
                c.lock_pos_by_modsdk = true;
                (ch, c.parent)
            }
            None => return false,
        };
        if changed {
            self.set_cached_position_dirty(id);
            if parent_id
                .and_then(|pid| self.get(pid))
                .is_some_and(|p| p.stack_panel.is_some())
            {
                self.mark_dirty(Self::DIRTY_LAYOUT);
            }
        }
        true
    }

    /// ModSDK `SetSize` (`0x98a4f30`):
    /// - `resize_children == true`: writes pixel `LayoutSize`, does NOT set `lock_size_by_modsdk`;
    ///   marks `DIRTY_VISUAL` only for isolated leaf controls whose size cannot affect any other
    ///   control's layout, and `DIRTY_LAYOUT | DIRTY_VISUAL` otherwise.
    /// - `resize_children == false`: unlocks, writes `size`, sets `lock_size_by_modsdk = true`!
    pub fn set_size_modsdk(&mut self, id: ControlId, size: [f32; 2], resize_children: bool) -> bool {
        let size = [sanitize_f32(size[0]), sanitize_f32(size[1])];
        if resize_children {
            let (changed, can_bypass_layout) = {
                let Some(c) = self.get_mut(id) else {
                    return false;
                };
                let target_layout = LayoutAxisPair::pixels(size[0], size[1]);
                let mut changed = false;
                let mut has_bounds = false;
                if let Some(l) = &mut c.layout {
                    if l.size != target_layout {
                        l.size = target_layout;
                        changed = true;
                    }
                    has_bounds = l.min_size.is_some() || l.max_size.is_some();
                }
                if !c.lock_size_by_modsdk && c.size != size {
                    c.size = size;
                    changed = true;
                }
                let bypass = !c.lock_size_by_modsdk
                    && !has_bounds
                    && c.grid.is_none()
                    && c.scroll_view.is_none()
                    && c.slider.is_none()
                    && size[0] >= c.min_size_solved[0]
                    && size[0] <= c.max_size_solved[0]
                    && size[1] >= c.min_size_solved[1]
                    && size[1] <= c.max_size_solved[1];
                (changed, bypass)
            };
            if changed {
                if can_bypass_layout && !self.size_change_affects_layout(id) {
                    self.dirty_flags |= Self::DIRTY_VISUAL;
                } else {
                    self.mark_dirty(Self::DIRTY_LAYOUT | Self::DIRTY_VISUAL);
                }
            }
        } else {
            let size_changed = match self.get_mut(id) {
                Some(c) => {
                    c.lock_size_by_modsdk = false;
                    let ch = c.size != size;
                    c.size = size;
                    c.lock_size_by_modsdk = true;
                    ch
                }
                None => return false,
            };
            if size_changed {
                self.dirty_flags |= Self::DIRTY_VISUAL;
                if self.size_change_affects_layout(id) {
                    self.force_layout_on_update = true;
                }
            }
        }
        true
    }

    /// `UIControl::setCachedPositionDirty` (`0x6f643a8`): prunes already-dirty subtrees
    /// and records `id` for incremental global-position refresh with zero per-node cloning.
    pub fn set_cached_position_dirty(&mut self, id: ControlId) {
        self.dirty_flags |= Self::DIRTY_TRANSFORM | Self::DIRTY_VISUAL;
        let already_dirty = match self.get(id) {
            Some(c) => c.pos_dirty,
            None => return,
        };
        if !self.all_pos_dirty {
            if self.dirty_pos_roots.len() >= 64 {
                self.all_pos_dirty = true;
                self.dirty_pos_roots.clear();
            } else if !self.dirty_pos_roots.contains(&id) {
                self.dirty_pos_roots.push(id);
            }
        }
        if already_dirty {
            return;
        }
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(c) = self.get_mut(cur) {
                if c.pos_dirty {
                    continue;
                }
                c.pos_dirty = true;
                for &ch in &c.children {
                    stack.push(ch);
                }
            }
        }
    }

    /// Exact `UIControl::calculateGlobalPosition` (`0x6f64270`).
    pub fn calculate_global_position(&mut self, id: ControlId) -> [f32; 2] {
        let (dirty, pos, parent) = match self.get(id) {
            Some(c) => (c.pos_dirty, c.position, c.parent),
            None => return [0.0, 0.0],
        };
        if !dirty {
            return self.get(id).map(|c| c.cached_global_pos).unwrap_or([0.0, 0.0]);
        }
        let parent_global = match parent {
            Some(pid) => self.calculate_global_position(pid),
            None => [0.0, 0.0],
        };
        let gpos = [
            sanitize_f32(pos[0] + parent_global[0]),
            sanitize_f32(pos[1] + parent_global[1]),
        ];
        if let Some(c) = self.get_mut(id) {
            c.cached_global_pos = gpos;
            c.pos_dirty = false;
        }
        gpos
    }

    /// Incrementally refresh `cached_global_pos` ONLY for dirty subtrees (O(dirty subtree)).
    pub fn flush_dirty_global_positions(&mut self) {
        if self.all_pos_dirty {
            self.recompute_all_global_positions();
            return;
        }
        if self.dirty_pos_roots.is_empty() {
            self.dirty_flags &= !Self::DIRTY_TRANSFORM;
            return;
        }
        let roots = std::mem::take(&mut self.dirty_pos_roots);
        let mut stack: Vec<(ControlId, [f32; 2])> = Vec::with_capacity(64);
        for rid in roots {
            let Some(parent_id) = self.get(rid).map(|c| c.parent) else {
                continue;
            };
            let parent_pos = match parent_id {
                Some(pid) => self.calculate_global_position(pid),
                None => [0.0_f32, 0.0_f32],
            };
            stack.push((rid, parent_pos));
            while let Some((id, ppos)) = stack.pop() {
                if let Some(c) = self.get_mut(id) {
                    let gp = [
                        sanitize_f32(ppos[0] + c.position[0]),
                        sanitize_f32(ppos[1] + c.position[1]),
                    ];
                    c.cached_global_pos = gp;
                    c.pos_dirty = false;
                    for &ch in &c.children {
                        stack.push((ch, gp));
                    }
                }
            }
        }
        self.dirty_flags &= !Self::DIRTY_TRANSFORM;
    }

    /// Recompute `cached_global_pos` top-down across the whole tree in O(N) with zero per-node cloning.
    pub fn recompute_all_global_positions(&mut self) {
        let mut stack = vec![(self.root, [0.0_f32, 0.0_f32])];
        while let Some((id, parent_pos)) = stack.pop() {
            if let Some(c) = self.get_mut(id) {
                let gp = [
                    sanitize_f32(parent_pos[0] + c.position[0]),
                    sanitize_f32(parent_pos[1] + c.position[1]),
                ];
                c.cached_global_pos = gp;
                c.pos_dirty = false;
                for &ch in &c.children {
                    stack.push((ch, gp));
                }
            }
        }
        self.all_pos_dirty = false;
        self.dirty_pos_roots.clear();
        self.dirty_flags &= !Self::DIRTY_TRANSFORM;
    }
}

#[inline]
fn layout_axis_uses_children(expr: &LayoutAxisExpr) -> bool {
    expr.terms.iter().any(|t| {
        matches!(
            t.term_type,
            LayoutExprTermType::ChildrenSumWidth
                | LayoutExprTermType::ChildrenSumHeight
                | LayoutExprTermType::ChildrenMaxWidth
                | LayoutExprTermType::ChildrenMaxHeight
        )
    })
}

#[inline]
fn layout_pair_uses_children(pair: &LayoutAxisPair) -> bool {
    layout_axis_uses_children(&pair.x) || layout_axis_uses_children(&pair.y)
}

#[inline]
fn layout_axis_uses_self(expr: &LayoutAxisExpr) -> bool {
    expr.terms.iter().any(|t| {
        matches!(
            t.term_type,
            LayoutExprTermType::SelfWidth | LayoutExprTermType::SelfHeight
        )
    })
}

#[inline]
fn layout_pair_uses_self(pair: &LayoutAxisPair) -> bool {
    layout_axis_uses_self(&pair.x) || layout_axis_uses_self(&pair.y)
}

#[inline]
fn layout_axis_uses_siblings(expr: &LayoutAxisExpr) -> bool {
    expr.terms.iter().any(|t| {
        matches!(
            t.term_type,
            LayoutExprTermType::SiblingsMaxWidth | LayoutExprTermType::SiblingsMaxHeight
        )
    })
}

#[inline]
fn layout_pair_uses_siblings(pair: &LayoutAxisPair) -> bool {
    layout_axis_uses_siblings(&pair.x) || layout_axis_uses_siblings(&pair.y)
}

// ============================================================================
// Component JSON Property Parsers
// ============================================================================

fn prop_str(props: &IndexMap<String, Value>, key: &str, default: &str) -> String {
    props
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn parse_f32_pair(val: Option<&Value>, default: [f32; 2]) -> [f32; 2] {
    let Some(arr) = val.and_then(Value::as_array) else {
        return default;
    };
    if arr.len() < 2 {
        return default;
    }
    [
        arr[0].as_f64().unwrap_or(default[0] as f64) as f32,
        arr[1].as_f64().unwrap_or(default[1] as f64) as f32,
    ]
}

fn parse_i32_pair(val: Option<&Value>, default: [i32; 2]) -> [i32; 2] {
    let Some(arr) = val.and_then(Value::as_array) else {
        return default;
    };
    if arr.len() < 2 {
        return default;
    }
    [
        arr[0].as_i64().unwrap_or(default[0] as i64) as i32,
        arr[1].as_i64().unwrap_or(default[1] as i64) as i32,
    ]
}

fn parse_color4(val: Option<&Value>, default: [f32; 4]) -> [f32; 4] {
    let Some(arr) = val.and_then(Value::as_array) else {
        return default;
    };
    if arr.len() < 3 {
        return default;
    }
    [
        arr[0].as_f64().unwrap_or(default[0] as f64) as f32,
        arr[1].as_f64().unwrap_or(default[1] as f64) as f32,
        arr[2].as_f64().unwrap_or(default[2] as f64) as f32,
        arr.get(3)
            .and_then(Value::as_f64)
            .unwrap_or(default[3] as f64) as f32,
    ]
}

fn parse_sprite_component(props: &IndexMap<String, Value>) -> SpriteComponent {
    let mut sp = SpriteComponent::default();
    sp.texture = prop_str(props, "texture", "");
    sp.zip_folder = prop_str(props, "zip_folder", "");
    if let Some(arr) = props.get("uv").and_then(Value::as_array) {
        if arr.len() >= 2 {
            sp.uv = Some([
                arr[0].as_f64().unwrap_or(0.0) as f32,
                arr[1].as_f64().unwrap_or(0.0) as f32,
            ]);
        }
    }
    if let Some(arr) = props.get("uv_size").and_then(Value::as_array) {
        if arr.len() >= 2 {
            let w = arr[0].as_f64().unwrap_or(0.0) as f32;
            let h = arr[1].as_f64().unwrap_or(0.0) as f32;
            if w != 0.0 || h != 0.0 {
                sp.uv_size = Some([w, h]);
            }
        }
    }
    sp.color = parse_color4(props.get("color"), [1.0, 1.0, 1.0, 1.0]);

    // `nineslice_size`: scalar N -> [N,N,N,N] OR 4-array [L,T,R,B] (`0x6fe0c14`)
    match props.get("nineslice_size") {
        Some(Value::Number(n)) => {
            let v = n.as_f64().unwrap_or(0.0) as f32;
            sp.nineslice_size = [v, v, v, v];
            sp.has_explicit_nineslice = v != 0.0;
        }
        Some(Value::Array(arr)) if arr.len() == 4 => {
            sp.nineslice_size = [
                arr[0].as_f64().unwrap_or(0.0) as f32,
                arr[1].as_f64().unwrap_or(0.0) as f32,
                arr[2].as_f64().unwrap_or(0.0) as f32,
                arr[3].as_f64().unwrap_or(0.0) as f32,
            ];
            sp.has_explicit_nineslice = sp.nineslice_size.iter().any(|&v| v != 0.0);
        }
        _ => {}
    }

    // NetEase legacy nine-slice fields (including verified `"nine_slice_buttom"` typo fallback `0x6f72c64`!)
    sp.is_new_nine_slice = props
        .get("is_new_nine_slice")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    sp.nine_slice_top = (props
        .get("nine_slice_top")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as i32) as f32;
    let buttom_fallback = (props
        .get("nine_slice_buttom")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as i32) as f32;
    sp.nine_slice_bottom = props
        .get("nine_slice_bottom")
        .and_then(Value::as_f64)
        .map(|v| (v as i32) as f32)
        .unwrap_or(buttom_fallback);
    sp.nine_slice_left = (props
        .get("nine_slice_left")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as i32) as f32;
    sp.nine_slice_right = (props
        .get("nine_slice_right")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as i32) as f32;

    if let Some(cd) = props.get("clip_direction").and_then(Value::as_str) {
        sp.clip_direction = ClipDirection::from_str_name(cd);
    }
    sp.clip_ratio = props
        .get("clip_ratio")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    sp.clip_pixelperfect = props
        .get("clip_pixelperfect")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    sp.pixel_perfect = props
        .get("pixel_perfect")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    sp.keep_ratio = props
        .get("keep_ratio")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    sp.fill = props.get("fill").and_then(Value::as_bool).unwrap_or(false);
    sp.grayscale = props
        .get("grayscale")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    sp.bilinear = props
        .get("bilinear")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    sp.color_corrected = props
        .get("color_corrected")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    sp.tiled = match props.get("tiled") {
        Some(Value::Bool(true)) => TiledMode::Both,
        Some(Value::String(s)) => match s.as_str() {
            "x" => TiledMode::X,
            "y" => TiledMode::Y,
            "xy" | "yx" => TiledMode::Both,
            _ => TiledMode::None,
        },
        _ => TiledMode::None,
    };
    sp.tiled_scale = parse_f32_pair(props.get("tiled_scale"), [1.0, 1.0]);
    sp.rotate_angle = props
        .get("rotate_angle")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    sp.rotate_pivot = parse_f32_pair(props.get("rotate_pivot"), [0.5, 0.5]);
    sp
}

fn parse_text_component(
    props: &IndexMap<String, Value>,
    lang: &LangTable,
    default_font: &str,
) -> TextComponent {
    let mut tc = TextComponent::default();
    tc.localize = props
        .get("localize")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let raw = prop_str(props, "text", "");
    tc.raw_text = raw.clone();
    if raw.starts_with('#') {
        tc.text_binding_key = Some(raw);
        tc.resolved_text = String::new();
    } else if tc.localize && !raw.is_empty() {
        tc.resolved_text = lang
            .localize(&raw)
            .map(ToString::to_string)
            .unwrap_or(raw);
    } else {
        tc.resolved_text = raw;
    }

    tc.font_type = props
        .get("font_type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_font)
        .to_string();
    tc.backup_font_type = props
        .get("backup_font_type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    tc.font_size = props
        .get("font_size")
        .and_then(Value::as_str)
        .map(FontSize::from_str_name)
        .unwrap_or(FontSize::Normal);
    let fsf = props
        .get("font_scale_factor")
        .and_then(Value::as_f64)
        .unwrap_or(1.0) as f32;
    tc.font_scale_factor = fsf;
    tc.base_font_scale_factor = fsf;
    tc.line_padding = props
        .get("line_padding")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    tc.alignment = props
        .get("text_alignment")
        .and_then(Value::as_str)
        .map(TextAlignment::from_str_name)
        .unwrap_or(TextAlignment::Left);
    tc.color = parse_color4(props.get("color"), [1.0, 1.0, 1.0, 1.0]);
    tc.locked_color = parse_color4(props.get("locked_color"), tc.color);
    tc.locked_alpha = props
        .get("locked_alpha")
        .and_then(Value::as_f64)
        .unwrap_or(1.0) as f32;
    tc.shadow = props
        .get("shadow")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    tc.hide_hyphen = props
        .get("hide_hyphen")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    tc.auto_scale = props
        .get("auto_scale")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    tc.auto_expand = props
        .get("auto_expand")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    tc.show_color_symbol = props
        .get("show_color_symbol")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    tc.wrapped_text = tc.resolved_text.clone();
    tc
}

fn parse_input_component(props: &IndexMap<String, Value>) -> InputComponent {
    let mut ic = InputComponent::default();
    if let Some(arr) = props.get("button_mappings").and_then(Value::as_array) {
        for item in arr {
            if let Some(bm) = ButtonMapping::from_json(item) {
                ic.button_mappings.push(bm);
            }
        }
    }
    ic.always_handle_pointer = props
        .get("always_handle_pointer")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ic.always_handle_controller_direction = props
        .get("always_handle_controller_direction")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ic.always_listen_to_input = props
        .get("always_listen_to_input")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ic.modal = props.get("modal").and_then(Value::as_bool).unwrap_or(false);
    ic.inline_modal = props
        .get("inline_modal")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ic.hover_enabled = props
        .get("hover_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    ic.consume_hover_events = props
        .get("consume_hover_events")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    ic.prevent_touch_input = props
        .get("prevent_touch_input")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ic.is_swallow = props
        .get("swalllow_touch")
        .or_else(|| props.get("is_swallow"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ic
}

fn parse_animation_component(
    props: &IndexMap<String, Value>,
    owner_alpha: f32,
    registry: Option<&UiRegistry>,
    default_ns: &str,
    env_vars: &IndexMap<String, Value>,
) -> Option<AnimationComponent> {
    let mut anims = Vec::new();

    // Inline `"anims": ["@ns.anim", {...}]`
    if let Some(arr) = props.get("anims").and_then(Value::as_array) {
        for item in arr {
            if let Some(a) = resolve_anim_value(item, owner_alpha, registry, default_ns, env_vars) {
                anims.push(a);
            }
        }
    }

    // Animated property values (e.g., `"alpha": "@ns.fade"`, `"offset": "@ns.slide"`)
    for prop_key in ["alpha", "offset", "size", "uv", "color", "clip_ratio"] {
        if let Some(val) = props.get(prop_key) {
            let is_anim = val.as_str().is_some_and(|s| s.starts_with('@'))
                || val
                    .as_object()
                    .is_some_and(|o| o.contains_key("anim_type"));
            if is_anim {
                if let Some(a) =
                    resolve_anim_value(val, owner_alpha, registry, default_ns, env_vars)
                {
                    anims.push(a);
                }
            }
        }
    }

    if anims.is_empty() {
        return None;
    }

    Some(AnimationComponent {
        animations: anims,
        reset_event: props
            .get("animation_reset_name")
            .and_then(Value::as_str)
            .map(ToString::to_string),
    })
}

fn resolve_anim_value(
    val: &Value,
    owner_alpha: f32,
    registry: Option<&UiRegistry>,
    default_ns: &str,
    env_vars: &IndexMap<String, Value>,
) -> Option<UiAnimation> {
    if let Some(s) = val.as_str() {
        let trimmed = s.strip_prefix('@').unwrap_or(s);
        let (ns, tmpl) = if let Some((n, t)) = trimmed.split_once('.') {
            (n, t)
        } else {
            (default_ns, trimmed)
        };
        let reg = registry?;
        let resolved_props = reg.resolve_template_object(ns, tmpl, env_vars).ok()?;
        UiAnimation::from_props(
            tmpl,
            &resolved_props,
            owner_alpha,
            Some(reg),
            ns,
            env_vars,
            0,
        )
    } else if let Some(obj) = val.as_object() {
        let mut map = IndexMap::new();
        for (k, v) in obj {
            map.insert(k.clone(), v.clone());
        }
        let name = map
            .get("anim_type")
            .and_then(Value::as_str)
            .unwrap_or("inline");
        UiAnimation::from_props(name, &map, owner_alpha, registry, default_ns, env_vars, 0)
    } else {
        None
    }
}
