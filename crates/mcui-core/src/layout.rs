//! Exact Bedrock NetEase 3.11 layout engine:
//! - Size/offset expression parser (`0x6f7c250` + `0x70224a4`)
//! - Anchor/draggable/priority/orientation enums (`0x7010a14`, `0x7013570`, `0x7013858`, `0x7013d68`)
//! - All 11 `LayoutVarType`s (`0..=10`) and all 21 `LayoutRuleTerm`s (`0..=20`, `0x752ed50`)
//! - 2-phase topological wave solver (`LayoutVariables::solve`, `0x743f738` + `0x743f9a4`)
//! - Post-layout `inherit_max_sibling_width/height` override pass (`0x743da3c`)
//! - Double NaN/Inf -> `0.0f` sanitization & ModSDK lock guard (`!lock_size`, `!lock_pos`)
//! - `StackPanel`, `Grid` (uniform & rescaling + `mRecycledControls`), `Factory`, and `TextComponent` measure hook.

use std::collections::HashSet;

use indexmap::IndexMap;
use mcui_font::{FontEngine, MeasureOptions, UNLIMITED_MEASURE_BOUND};
use mcui_json::UiRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::control::{ControlId, VisualTree};

/// Default minimum bound for `LayoutVariable::evaluate` (`0x743dfbc`).
pub const DEFAULT_MIN_BOUND: f32 = -32768.0_f32;
/// Default maximum bound for `LayoutVariable::evaluate` (`0x743dfc0`).
pub const DEFAULT_MAX_BOUND: f32 = 32767.0_f32;
/// Division guard epsilon matching ARM64 `0x34000000` (`FLT_EPSILON`, `0x752ef64`).
pub const LAYOUT_EPSILON: f32 = f32::EPSILON;

/// Sanitize NaN / ±Infinity to `0.0f` (`0x752f140`, `0x743ad48`).
#[inline]
pub fn sanitize_f32(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0_f32
    }
}

/// Bedrock 9-point anchor enum (`sub_7010A14`, default = `Center = 4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum Anchor {
    TopLeft = 0,
    TopMiddle = 1,
    TopRight = 2,
    LeftMiddle = 3,
    #[default]
    Center = 4,
    RightMiddle = 5,
    BottomLeft = 6,
    BottomMiddle = 7,
    BottomRight = 8,
}

impl Anchor {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "top_left" => Self::TopLeft,
            "top_middle" => Self::TopMiddle,
            "top_right" => Self::TopRight,
            "left_middle" => Self::LeftMiddle,
            "center" => Self::Center,
            "right_middle" => Self::RightMiddle,
            "bottom_left" => Self::BottomLeft,
            "bottom_middle" => Self::BottomMiddle,
            "bottom_right" => Self::BottomRight,
            _ => Self::Center,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::TopMiddle => "top_middle",
            Self::TopRight => "top_right",
            Self::LeftMiddle => "left_middle",
            Self::Center => "center",
            Self::RightMiddle => "right_middle",
            Self::BottomLeft => "bottom_left",
            Self::BottomMiddle => "bottom_middle",
            Self::BottomRight => "bottom_right",
        }
    }

    /// Horizontal factor (`0.0`, `0.5`, `1.0`) matching bitmasks `0x49`/`0x92` (`0x7530a78`).
    #[inline]
    pub fn factor_x(self) -> f32 {
        let bit = 1u32 << (self as u32);
        if (bit & 0x49) != 0 {
            0.0
        } else if (bit & 0x92) != 0 {
            0.5
        } else {
            1.0
        }
    }

    /// Vertical factor (`0.0`, `0.5`, `1.0`) matching `0x7530ac4`.
    #[inline]
    pub fn factor_y(self) -> f32 {
        let v = self as u8;
        if v <= 2 {
            0.0
        } else if v <= 5 {
            0.5
        } else {
            1.0
        }
    }

    #[inline]
    pub fn factor(self, axis: usize) -> f32 {
        if axis == 0 {
            self.factor_x()
        } else {
            self.factor_y()
        }
    }
}

/// Bedrock `draggable` enum (`sub_7013570`, default = `NotDraggable = 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum Draggable {
    #[default]
    NotDraggable = 0,
    Horizontal = 1,
    Vertical = 2,
    Both = 3,
}

impl Draggable {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "horizontal" => Self::Horizontal,
            "vertical" => Self::Vertical,
            "both" => Self::Both,
            _ => Self::NotDraggable,
        }
    }
}

/// Bedrock `priority_rule` enum (`sub_7013858`, default = `Default = 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum PriorityRule {
    #[default]
    Default = 0,
    ShowWhenControlsAreHidden = 1,
}

impl PriorityRule {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "show_when_controls_are_hidden" => Self::ShowWhenControlsAreHidden,
            _ => Self::Default,
        }
    }
}

/// Bedrock `orientation` / `grid_rescaling_type` / `grid_fill_direction` enum (`0x7013d68`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum Orientation {
    Horizontal = 0,
    #[default]
    Vertical = 1,
    None = 2,
}

impl Orientation {
    pub fn from_str_name(s: &str, default: Self) -> Self {
        match s {
            "horizontal" => Self::Horizontal,
            "vertical" => Self::Vertical,
            "none" => Self::None,
            _ => default,
        }
    }
}

/// Axis mode parsed by `sub_70224A4` (`0x70224a4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum LayoutAxisMode {
    #[default]
    Default = 0,
    Custom = 1,
    Fill = 2,
    Invalid = 3,
}

/// Parsed single-axis term type (`sub_70224A4` suffix table `0..=10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum LayoutExprTermType {
    Pixel = 0,
    ParentWidth = 1,
    ParentHeight = 2,
    SelfWidth = 3,
    SelfHeight = 4,
    ChildrenSumWidth = 5,
    ChildrenSumHeight = 6,
    ChildrenMaxWidth = 7,
    ChildrenMaxHeight = 8,
    SiblingsMaxWidth = 9,
    SiblingsMaxHeight = 10,
}

/// Single parsed term inside a `LayoutAxisExpr`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutExprTerm {
    pub term_type: LayoutExprTermType,
    pub value: f32,
    /// `false` = Add (`+`), `true` = Subtract (`-`).
    pub subtract: bool,
}

impl LayoutExprTerm {
    #[inline]
    pub fn signed_value(self) -> f32 {
        if self.subtract {
            -self.value
        } else {
            self.value
        }
    }
}

/// Parsed single-axis size/offset expression.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LayoutAxisExpr {
    pub mode: LayoutAxisMode,
    pub terms: Vec<LayoutExprTerm>,
}

impl LayoutAxisExpr {
    pub fn default_mode() -> Self {
        Self {
            mode: LayoutAxisMode::Default,
            terms: Vec::new(),
        }
    }

    pub fn fill() -> Self {
        Self {
            mode: LayoutAxisMode::Fill,
            terms: Vec::new(),
        }
    }

    pub fn pixel(px: f32) -> Self {
        Self {
            mode: LayoutAxisMode::Custom,
            terms: vec![LayoutExprTerm {
                term_type: LayoutExprTermType::Pixel,
                value: px,
                subtract: false,
            }],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.mode == LayoutAxisMode::Default && self.terms.is_empty()
    }

    /// True if this axis uses `%c` or `%cm` or `default` (content-driven).
    pub fn is_default_mode(&self) -> bool {
        self.mode == LayoutAxisMode::Default
    }

    pub fn is_fill(&self) -> bool {
        self.mode == LayoutAxisMode::Fill
    }

    pub fn first_is_siblings_max(&self) -> bool {
        matches!(
            self.terms.first().map(|t| t.term_type),
            Some(LayoutExprTermType::SiblingsMaxWidth | LayoutExprTermType::SiblingsMaxHeight)
        )
    }

    pub fn format_debug(&self) -> String {
        match self.mode {
            LayoutAxisMode::Default => "default".to_string(),
            LayoutAxisMode::Fill => "fill".to_string(),
            LayoutAxisMode::Invalid => "invalid".to_string(),
            LayoutAxisMode::Custom => {
                if self.terms.is_empty() {
                    return "0px".to_string();
                }
                let mut out = String::new();
                for (i, t) in self.terms.iter().enumerate() {
                    if i > 0 {
                        out.push_str(if t.subtract { " - " } else { " + " });
                    } else if t.subtract {
                        out.push('-');
                    }
                    match t.term_type {
                        LayoutExprTermType::Pixel => out.push_str(&format!("{}px", t.value)),
                        LayoutExprTermType::ParentWidth | LayoutExprTermType::ParentHeight => {
                            out.push_str(&format!("{}%", t.value * 100.0))
                        }
                        LayoutExprTermType::SelfWidth => {
                            out.push_str(&format!("{}%x", t.value * 100.0))
                        }
                        LayoutExprTermType::SelfHeight => {
                            out.push_str(&format!("{}%y", t.value * 100.0))
                        }
                        LayoutExprTermType::ChildrenSumWidth
                        | LayoutExprTermType::ChildrenSumHeight => {
                            out.push_str(&format!("{}%c", t.value * 100.0))
                        }
                        LayoutExprTermType::ChildrenMaxWidth
                        | LayoutExprTermType::ChildrenMaxHeight => {
                            out.push_str(&format!("{}%cm", t.value * 100.0))
                        }
                        LayoutExprTermType::SiblingsMaxWidth
                        | LayoutExprTermType::SiblingsMaxHeight => {
                            out.push_str(&format!("{}%sm", t.value * 100.0))
                        }
                    }
                }
                out
            }
        }
    }
}

/// Pair of X/Y (or W/H) layout expressions.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LayoutAxisPair {
    pub x: LayoutAxisExpr,
    pub y: LayoutAxisExpr,
}

impl LayoutAxisPair {
    pub fn default_pair() -> Self {
        Self {
            x: LayoutAxisExpr::default_mode(),
            y: LayoutAxisExpr::default_mode(),
        }
    }

    pub fn pixels(x: f32, y: f32) -> Self {
        Self {
            x: LayoutAxisExpr::pixel(x),
            y: LayoutAxisExpr::pixel(y),
        }
    }

    pub fn axis(&self, axis: usize) -> &LayoutAxisExpr {
        if axis == 0 {
            &self.x
        } else {
            &self.y
        }
    }

    pub fn axis_mut(&mut self, axis: usize) -> &mut LayoutAxisExpr {
        if axis == 0 {
            &mut self.x
        } else {
            &mut self.y
        }
    }

    pub fn is_empty(&self) -> bool {
        self.x.is_empty() && self.y.is_empty()
    }
}

/// Tokenize a whitespace-stripped layout expression string per `sub_70224A4` (`0x70225b8`).
///
/// Delimiter tokens preserved: `"px"`, `"%"`, `"x"`, `"y"`, `"c"`, `"m"`, `"s"`, `"+"`, `"-"`.
fn tokenize_layout_expr(raw: &str) -> Vec<String> {
    let stripped: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = stripped.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;

    while i < len {
        // Two-char delimiter `"px"`
        if i + 1 < len && bytes[i] == b'p' && bytes[i + 1] == b'x' {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push("px".to_string());
            i += 2;
            continue;
        }

        let b = bytes[i];
        // Handle scientific notation sign like 1e-5 safely: only treat +/- as delimiter when
        // not directly after 'e'/'E' inside a number token.
        let is_exp_sign = (b == b'+' || b == b'-')
            && cur.ends_with(|c| c == 'e' || c == 'E')
            && cur.len() >= 2;
        if !is_exp_sign && matches!(b, b'%' | b'x' | b'y' | b'c' | b'm' | b's' | b'+' | b'-') {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push((b as char).to_string());
            i += 1;
            continue;
        }

        cur.push(b as char);
        i += 1;
    }

    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Exact Bedrock single-axis expression parser (`sub_70224A4`, `0x70224a4..0x7022de0`).
///
/// `axis`: `0` for X/Width (`axis_pct_type = 1`), `1` for Y/Height (`axis_pct_type = 2`).
pub fn parse_layout_axis_str(s: &str, axis: usize) -> LayoutAxisExpr {
    let trimmed = s.trim();
    if trimmed == "fill" {
        return LayoutAxisExpr::fill();
    }
    if trimmed == "default" || trimmed.is_empty() {
        return LayoutAxisExpr::default_mode();
    }

    // Bare numeric string without unit (e.g. "100" or "-4.5") — treat as pixels if it parses cleanly
    // when no unit delimiters are present.
    let tokens = tokenize_layout_expr(trimmed);
    let mut terms = Vec::new();
    let mut mode = LayoutAxisMode::Default;
    let mut subtract = false; // persistent op (`v93`: 0=Add, 1=Subtract)
    let mut num = 0.0_f32;
    let mut has_dangling_num = false;

    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        match tok {
            "+" => {
                subtract = false;
                i += 1;
            }
            "-" => {
                // Quirk at `0x7022908..0x7022918`: overwrites op = Subtract without toggling,
                // and op persists across subsequent terms until another '+' or '-'!
                subtract = true;
                i += 1;
            }
            "px" => {
                terms.push(LayoutExprTerm {
                    term_type: LayoutExprTermType::Pixel,
                    value: num,
                    subtract,
                });
                has_dangling_num = false;
                mode = LayoutAxisMode::Custom;
                i += 1;
            }
            "%" => {
                // Exact Bedrock `pct / 100.0f` division (differs by 1 ULP from `num * 0.01f`
                // on values like `30%` of `95px`: `28.500002` vs `28.499998`, verified on NetEase 3.11 `atomic_02`).
                let pct = num / 100.0_f32;
                let next1 = tokens.get(i + 1).map(String::as_str);
                let next2 = tokens.get(i + 2).map(String::as_str);
                let (term_type, advance) = match (next1, next2) {
                    (Some("x"), _) => (LayoutExprTermType::SelfWidth, 2),
                    (Some("y"), _) => (LayoutExprTermType::SelfHeight, 2),
                    (Some("c"), Some("m")) => (
                        if axis == 0 {
                            LayoutExprTermType::ChildrenMaxWidth
                        } else {
                            LayoutExprTermType::ChildrenMaxHeight
                        },
                        3,
                    ),
                    (Some("c"), _) => (
                        if axis == 0 {
                            LayoutExprTermType::ChildrenSumWidth
                        } else {
                            LayoutExprTermType::ChildrenSumHeight
                        },
                        2,
                    ),
                    (Some("s"), Some("m")) => (
                        if axis == 0 {
                            LayoutExprTermType::SiblingsMaxWidth
                        } else {
                            LayoutExprTermType::SiblingsMaxHeight
                        },
                        3,
                    ),
                    _ => (
                        if axis == 0 {
                            LayoutExprTermType::ParentWidth
                        } else {
                            LayoutExprTermType::ParentHeight
                        },
                        1,
                    ),
                };
                terms.push(LayoutExprTerm {
                    term_type,
                    value: pct,
                    subtract,
                });
                has_dangling_num = false;
                mode = LayoutAxisMode::Custom;
                i += advance;
            }
            "x" | "y" | "c" | "m" | "s" => {
                // Standalone unit letters not preceded by '%' are silently ignored (`0x7022748..0x7022900`).
                i += 1;
            }
            other => {
                if let Ok(parsed) = other.parse::<f32>() {
                    num = parsed;
                    has_dangling_num = true;
                }
                i += 1;
            }
        }
    }

    // Dangling number with no `%` or `px` is ignored per `0x7022d94`.
    let _ = has_dangling_num;

    LayoutAxisExpr { mode, terms }
}

/// Parse a JSON value (single axis element) per `sub_702318C` (`0x702318c`).
pub fn parse_layout_axis_value(val: &Value, axis: usize) -> LayoutAxisExpr {
    match val {
        Value::Number(n) => LayoutAxisExpr::pixel(n.as_f64().unwrap_or(0.0) as f32),
        Value::String(s) => parse_layout_axis_str(s, axis),
        _ => LayoutAxisExpr::default_mode(),
    }
}

/// Parse a 2-element JSON array `[x_expr, y_expr]` per `sub_7012998` + `sub_7023880`.
///
/// Returns `None` if value is missing, null, animation reference (`@anim` or `{"anim_type": ...}`),
/// or not an array of length >= 2.
pub fn parse_layout_pair(val: Option<&Value>) -> Option<LayoutAxisPair> {
    let v = val?;
    if let Some(s) = v.as_str() {
        if s.starts_with('@') {
            return None;
        }
    }
    if let Some(obj) = v.as_object() {
        if obj.contains_key("anim_type") {
            return None;
        }
    }
    let arr = v.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    Some(LayoutAxisPair {
        x: parse_layout_axis_value(&arr[0], 0),
        y: parse_layout_axis_value(&arr[1], 1),
    })
}

/// Build a 2-term ModSDK `SetFullSize`/`SetFullPosition` rule per `spec_03` §6.1 (`sub_98A91AC`).
pub fn build_modsdk_full_axis(
    axis: usize,
    follow_type: &str,
    relative_value: f32,
    absolute_value: f32,
    fit: bool,
) -> LayoutAxisExpr {
    if fit {
        return LayoutAxisExpr::default_mode();
    }
    let mut terms = Vec::new();
    let follow_term = match follow_type {
        "parent" => Some((
            if axis == 0 {
                LayoutExprTermType::ParentWidth
            } else {
                LayoutExprTermType::ParentHeight
            },
            relative_value,
        )),
        "children" => Some((
            if axis == 0 {
                LayoutExprTermType::ChildrenSumWidth
            } else {
                LayoutExprTermType::ChildrenSumHeight
            },
            relative_value,
        )),
        "maxChildren" => Some((
            if axis == 0 {
                LayoutExprTermType::ChildrenMaxWidth
            } else {
                LayoutExprTermType::ChildrenMaxHeight
            },
            1.0_f32, // enum 7 forces rel = 1.0 per spec_03 §6.1
        )),
        "maxSibling" => Some((
            if axis == 0 {
                LayoutExprTermType::SiblingsMaxWidth
            } else {
                LayoutExprTermType::SiblingsMaxHeight
            },
            1.0_f32, // enum 9 forces rel = 1.0
        )),
        "x" => Some((LayoutExprTermType::SelfWidth, relative_value)),
        "y" => Some((LayoutExprTermType::SelfHeight, relative_value)),
        _ => None,
    };

    if let Some((tt, rv)) = follow_term {
        if rv != 0.0 {
            terms.push(LayoutExprTerm {
                term_type: tt,
                value: rv.abs(),
                subtract: rv < 0.0,
            });
        }
    }
    if absolute_value != 0.0 || terms.is_empty() {
        terms.push(LayoutExprTerm {
            term_type: LayoutExprTermType::Pixel,
            value: absolute_value.abs(),
            subtract: absolute_value < 0.0,
        });
    }
    LayoutAxisExpr {
        mode: LayoutAxisMode::Custom,
        terms,
    }
}

/// All 11 Bedrock `LayoutVariable` types (`0..=10`, `0x6fda818`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum LayoutVarType {
    PositionX = 0,
    PositionY = 1,
    SizeX = 2,
    SizeY = 3,
    OffsetDeltaX = 4,
    OffsetDeltaY = 5,
    GridPositionX = 6,
    GridPositionY = 7,
    GridDimensionX = 8,
    GridDimensionY = 9,
    Priority = 10,
}

impl LayoutVarType {
    pub const COUNT: usize = 11;

    pub const ALL: [Self; 11] = [
        Self::PositionX,
        Self::PositionY,
        Self::SizeX,
        Self::SizeY,
        Self::OffsetDeltaX,
        Self::OffsetDeltaY,
        Self::GridPositionX,
        Self::GridPositionY,
        Self::GridDimensionX,
        Self::GridDimensionY,
        Self::Priority,
    ];
}

/// Reference to a specific `LayoutVariable` on a specific `UiControl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutVarRef {
    pub control: ControlId,
    pub var_type: LayoutVarType,
}

/// All 21 Bedrock `LayoutRuleTerm` types (`0..=20`, verified at `0x752ed50`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum LayoutRuleTermKind {
    ParentRelative = 0,
    SelfRelative = 1,
    ChildrenSum = 2,
    ChildrenMax = 3,
    GridTemplateSize = 4,
    ConstantPixel = 5,
    AnchorToSelf = 6,
    AnchorFromParent = 7,
    GridItemPosUniform = 8,
    GridItemPosRescaled = 9,
    GridItemSizeDefault = 10,
    StackPanelPrevSibling = 11,
    StackPanelFillParent = 12,
    StackPanelFillSubSib = 13,
    GridItemCenterGap = 14,
    GridPosFromIndex = 15,
    GridDimRescaling = 16,
    GridDimRescalingAlt = 17,
    OffsetDelta = 18,
    SiblingsMax = 19,
    StackPanelPriority = 20,
}

/// A single compiled term inside a `LayoutRule` (`sizeof = 48` in Bedrock).
#[derive(Debug, Clone)]
pub struct LayoutRuleTerm {
    pub kind: LayoutRuleTermKind,
    pub factor: f32,
    pub rescale_type: Orientation,
    pub dim_var_type: LayoutVarType,
    pub collection_index: i32,
    pub extra_control: Option<ControlId>,
    pub deps: Vec<LayoutVarRef>,
}

impl LayoutRuleTerm {
    pub fn constant(value: f32) -> Self {
        Self {
            kind: LayoutRuleTermKind::ConstantPixel,
            factor: value,
            rescale_type: Orientation::None,
            dim_var_type: LayoutVarType::SizeX,
            collection_index: 0,
            extra_control: None,
            deps: Vec::new(),
        }
    }

    pub fn simple(kind: LayoutRuleTermKind, factor: f32, deps: Vec<LayoutVarRef>) -> Self {
        Self {
            kind,
            factor,
            rescale_type: Orientation::None,
            dim_var_type: LayoutVarType::SizeX,
            collection_index: 0,
            extra_control: None,
            deps,
        }
    }
}

/// Compiled rule (sum of `LayoutRuleTerm`s).
#[derive(Debug, Clone, Default)]
pub struct LayoutRule {
    pub terms: Vec<LayoutRuleTerm>,
}

impl LayoutRule {
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// Compiled `LayoutVariable` state for one variable slot (`0..=10`).
#[derive(Debug, Clone)]
pub struct LayoutVariable {
    pub var_type: LayoutVarType,
    pub value: f32,
    pub min_val: f32,
    pub max_val: f32,
    pub rule: LayoutRule,
    pub min_rule: LayoutRule,
    pub max_rule: LayoutRule,
    pub satisfied: bool,
    pub is_override: bool,
}

impl LayoutVariable {
    pub fn new(var_type: LayoutVarType) -> Self {
        Self {
            var_type,
            value: 0.0,
            min_val: DEFAULT_MIN_BOUND,
            max_val: DEFAULT_MAX_BOUND,
            rule: LayoutRule::default(),
            min_rule: LayoutRule::default(),
            max_rule: LayoutRule::default(),
            satisfied: false,
            is_override: false,
        }
    }
}

/// Attached `LayoutComponent` (`0x6fd9134`, `0x6f7baa0`).
#[derive(Debug, Clone)]
pub struct LayoutComponent {
    pub offset: LayoutAxisPair,
    pub size: LayoutAxisPair,
    pub min_size: Option<LayoutAxisPair>,
    pub max_size: Option<LayoutAxisPair>,
    pub offset_delta: [f32; 2],
    pub anchor_from: Anchor,
    pub anchor_to: Anchor,
    pub draggable: Draggable,
    pub priority: i32,
    pub priority_rule: PriorityRule,
    pub contained: bool,
    pub follows_cursor: bool,
    pub follows_cursor_inside_parent: bool,
    pub inherit_max_sibling_width: bool,
    pub inherit_max_sibling_height: bool,
    pub visible_initialized: bool,
    pub delay_layout: bool,
    /// `true` on `auto_expand` grids (`LayoutProxyComponent`, `0x6f7a110`).
    pub is_layout_proxy: bool,
    pub variables: [Option<LayoutVariable>; LayoutVarType::COUNT],
}

impl Default for LayoutComponent {
    fn default() -> Self {
        Self {
            offset: LayoutAxisPair::default_pair(),
            size: LayoutAxisPair::default_pair(),
            min_size: None,
            max_size: None,
            offset_delta: [0.0, 0.0],
            anchor_from: Anchor::Center,
            anchor_to: Anchor::Center,
            draggable: Draggable::NotDraggable,
            priority: 0,
            priority_rule: PriorityRule::Default,
            contained: false,
            follows_cursor: false,
            follows_cursor_inside_parent: false,
            inherit_max_sibling_width: false,
            inherit_max_sibling_height: false,
            visible_initialized: true,
            delay_layout: false,
            is_layout_proxy: false,
            variables: std::array::from_fn(|_| None),
        }
    }
}

impl LayoutComponent {
    /// Set `offset_delta` with exact Bedrock `contained` clamping (`0x6fcde30`).
    ///
    /// If `contained` is true and parent exists:
    /// - Clamps to `[0.0, parent_size - self_size]`.
    /// - If `parent_size[axis] < self_size[axis]`, centers at `(parent_size - self_size) * 0.5`!
    pub fn set_offset_delta(
        &mut self,
        new_delta: [f32; 2],
        self_size: [f32; 2],
        parent_size: Option<[f32; 2]>,
    ) {
        let mut d = [sanitize_f32(new_delta[0]), sanitize_f32(new_delta[1])];
        if self.contained {
            if let Some(ps) = parent_size {
                for axis in 0..2 {
                    if ps[axis] < self_size[axis] {
                        d[axis] = (ps[axis] - self_size[axis]) * 0.5_f32;
                    } else {
                        let max_d = ps[axis] - self_size[axis];
                        d[axis] = d[axis].max(0.0_f32).min(max_d);
                    }
                }
            }
        }
        self.offset_delta = d;
        if let Some(v) = &mut self.variables[LayoutVarType::OffsetDeltaX as usize] {
            v.value = d[0];
        }
        if let Some(v) = &mut self.variables[LayoutVarType::OffsetDeltaY as usize] {
            v.value = d[1];
        }
    }

    pub fn has_fill_on_axis(&self, axis: usize) -> bool {
        self.size.axis(axis).is_fill()
    }
}

/// Resolve the layout proxy ancestor (`sub_6F62960`) for parent-percentage `%` terms.
fn resolve_proxy_parent(tree: &VisualTree, id: ControlId) -> Option<ControlId> {
    let immediate = tree.get(id)?.parent?;
    let mut cur = Some(immediate);
    while let Some(anc) = cur {
        if let Some(c) = tree.get(anc) {
            if c.layout.as_ref().is_some_and(|l| l.is_layout_proxy) {
                return Some(anc);
            }
            cur = c.parent;
        } else {
            break;
        }
    }
    Some(immediate)
}

/// Add parsed `LayoutAxisExpr` terms into a `LayoutRule` (`LayoutRule::addTerms`, `0x752fef0..0x7530614`).
fn add_expr_terms(
    tree: &VisualTree,
    ctrl_id: ControlId,
    expr: &LayoutAxisExpr,
    out: &mut LayoutRule,
) {
    let is_rescaling_grid = tree
        .get(ctrl_id)
        .and_then(|c| c.grid.as_ref())
        .is_some_and(|g| g.rescaling_type != Orientation::None);

    for term in &expr.terms {
        let factor = term.signed_value();
        match term.term_type {
            LayoutExprTermType::Pixel => {
                out.terms.push(LayoutRuleTerm::constant(factor));
            }
            LayoutExprTermType::ParentWidth => {
                if let Some(p) = resolve_proxy_parent(tree, ctrl_id) {
                    out.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::ParentRelative,
                        factor,
                        vec![LayoutVarRef {
                            control: p,
                            var_type: LayoutVarType::SizeX,
                        }],
                    ));
                }
            }
            LayoutExprTermType::ParentHeight => {
                if let Some(p) = resolve_proxy_parent(tree, ctrl_id) {
                    out.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::ParentRelative,
                        factor,
                        vec![LayoutVarRef {
                            control: p,
                            var_type: LayoutVarType::SizeY,
                        }],
                    ));
                }
            }
            LayoutExprTermType::SelfWidth => {
                out.terms.push(LayoutRuleTerm::simple(
                    LayoutRuleTermKind::SelfRelative,
                    factor,
                    vec![LayoutVarRef {
                        control: ctrl_id,
                        var_type: LayoutVarType::SizeX,
                    }],
                ));
            }
            LayoutExprTermType::SelfHeight => {
                out.terms.push(LayoutRuleTerm::simple(
                    LayoutRuleTermKind::SelfRelative,
                    factor,
                    vec![LayoutVarRef {
                        control: ctrl_id,
                        var_type: LayoutVarType::SizeY,
                    }],
                ));
            }
            LayoutExprTermType::ChildrenSumWidth | LayoutExprTermType::ChildrenSumHeight => {
                if is_rescaling_grid {
                    continue;
                }
                let dep_vt = if term.term_type == LayoutExprTermType::ChildrenSumWidth {
                    LayoutVarType::SizeX
                } else {
                    LayoutVarType::SizeY
                };
                if let Some(c) = tree.get(ctrl_id) {
                    for &child in &c.children {
                        // Only visible children contribute to %c sum in Bedrock
                        if tree.get(child).is_some_and(|ch| ch.visible_self) {
                            out.terms.push(LayoutRuleTerm::simple(
                                LayoutRuleTermKind::ChildrenSum,
                                factor,
                                vec![LayoutVarRef {
                                    control: child,
                                    var_type: dep_vt,
                                }],
                            ));
                        }
                    }
                }
            }
            LayoutExprTermType::ChildrenMaxWidth | LayoutExprTermType::ChildrenMaxHeight => {
                let dep_vt = if term.term_type == LayoutExprTermType::ChildrenMaxWidth {
                    LayoutVarType::SizeX
                } else {
                    LayoutVarType::SizeY
                };
                if let Some(c) = tree.get(ctrl_id) {
                    let deps: Vec<LayoutVarRef> = c
                        .children
                        .iter()
                        .copied()
                        .filter(|&ch| tree.get(ch).is_some_and(|n| n.visible_self))
                        .map(|ch| LayoutVarRef {
                            control: ch,
                            var_type: dep_vt,
                        })
                        .collect();
                    // Note: term type 3 ignores factor per `0x75301f8`!
                    out.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::ChildrenMax,
                        0.0,
                        deps,
                    ));
                }
            }
            LayoutExprTermType::SiblingsMaxWidth | LayoutExprTermType::SiblingsMaxHeight => {
                let axis = if term.term_type == LayoutExprTermType::SiblingsMaxWidth {
                    0
                } else {
                    1
                };
                let dep_vt = if axis == 0 {
                    LayoutVarType::SizeX
                } else {
                    LayoutVarType::SizeY
                };
                if let Some(parent_id) = tree.get(ctrl_id).and_then(|c| c.parent) {
                    if let Some(parent) = tree.get(parent_id) {
                        let deps: Vec<LayoutVarRef> = parent
                            .children
                            .iter()
                            .copied()
                            .filter(|&sib| {
                                sib != ctrl_id
                                    && tree.get(sib).is_some_and(|s| {
                                        // Cycle prevention (`0x75304f4`): exclude siblings whose first term is %sm
                                        !s.layout
                                            .as_ref()
                                            .is_some_and(|l| l.size.axis(axis).first_is_siblings_max())
                                    })
                            })
                            .map(|sib| LayoutVarRef {
                                control: sib,
                                var_type: dep_vt,
                            })
                            .collect();
                        // Note: term type 19 ignores factor per `0x7530600`!
                        out.terms.push(LayoutRuleTerm::simple(
                            LayoutRuleTermKind::SiblingsMax,
                            0.0,
                            deps,
                        ));
                    }
                }
            }
        }
    }
}

/// Emit anchor term (`sub_7530A30`): omits term if `anchor.factor(axis) == 0.0`.
fn push_anchor_term(
    rule: &mut LayoutRule,
    target: ControlId,
    axis: usize,
    anchor: Anchor,
    kind: LayoutRuleTermKind,
    sign: f32,
) {
    let f = anchor.factor(axis);
    if f != 0.0_f32 {
        let dep_vt = if axis == 0 {
            LayoutVarType::SizeX
        } else {
            LayoutVarType::SizeY
        };
        rule.terms.push(LayoutRuleTerm::simple(
            kind,
            sign * f,
            vec![LayoutVarRef {
                control: target,
                var_type: dep_vt,
            }],
        ));
    }
}

/// Build the `LayoutVariable` rules for a single control (`sub_6FDA818`, `sub_743C374`,
/// `sub_743BE5C`, `sub_743D080`, `sub_743BAA0`, `sub_743CAD8`) with zero cloning of
/// `LayoutComponent` or `children`.
fn build_control_variables(
    tree: &VisualTree,
    ctrl_id: ControlId,
    root_size: [f32; 2],
    unsatisfied: &mut Vec<LayoutVarRef>,
) -> Option<([Option<LayoutVariable>; LayoutVarType::COUNT], [Option<f32>; 2])> {
    let ctrl = tree.get(ctrl_id)?;
    let layout = ctrl.layout.as_ref()?;
    if layout.delay_layout {
        return None;
    }

    let is_root = ctrl_id == tree.root;
    let parent_id = ctrl.parent;
    let has_stack = ctrl.stack_panel.is_some();
    let stack_orient = ctrl.stack_panel.as_ref().map(|s| s.orientation);
    let stack_use_priority = ctrl.stack_panel.as_ref().is_some_and(|s| s.use_priority);
    let has_grid = ctrl.grid.is_some();
    let grid_info = ctrl.grid.as_ref().map(|g| {
        (
            g.grid_dimensions,
            g.rescaling_type,
            g.fill_direction,
            g.grid_item_template,
        )
    });
    let has_grid_item = ctrl.grid_item.is_some();
    let grid_item_info = ctrl
        .grid_item
        .as_ref()
        .map(|gi| (gi.collection_index, gi.grid_position));
    let has_text = ctrl.text.is_some();
    let text_measured = ctrl.text.as_ref().map(|t| t.measured_size);
    let ctrl_children = ctrl.children.as_slice();
    let lock_size = ctrl.lock_size_by_modsdk;
    let lock_pos = ctrl.lock_pos_by_modsdk;
    let cur_size = ctrl.size;
    let cur_pos = ctrl.position;

    let parent_stack = parent_id
        .and_then(|pid| tree.get(pid))
        .and_then(|p| p.stack_panel.as_ref())
        .map(|s| (s.orientation, s.use_child_anchors));
    let parent_grid = parent_id
        .and_then(|pid| tree.get(pid))
        .and_then(|p| p.grid.as_ref())
        .map(|g| (g.grid_dimensions, g.rescaling_type));

    let mut vars: [Option<LayoutVariable>; LayoutVarType::COUNT] = std::array::from_fn(|_| None);
    let mut immediate_size: [Option<f32>; 2] = [None, None];

    // 1. OffsetDeltaX (4) & OffsetDeltaY (5) — constant satisfied values
    for (axis, vt) in [
        (0usize, LayoutVarType::OffsetDeltaX),
        (1usize, LayoutVarType::OffsetDeltaY),
    ] {
        let mut v = LayoutVariable::new(vt);
        v.value = sanitize_f32(layout.offset_delta[axis]);
        v.satisfied = true;
        v.is_override = true;
        vars[vt as usize] = Some(v);
    }

    // 2. GridDimensionX (8) & GridDimensionY (9) if GridComponent present
    if let Some((dims, rescale, fill_dir, tmpl_id)) = grid_info {
        for (axis, vt) in [
            (0usize, LayoutVarType::GridDimensionX),
            (1usize, LayoutVarType::GridDimensionY),
        ] {
            let mut v = LayoutVariable::new(vt);
            if rescale == Orientation::None {
                v.value = dims[axis] as f32;
                v.satisfied = true;
                v.is_override = true;
            } else {
                let template_ref_ctrl = tmpl_id.or_else(|| ctrl_children.first().copied());
                let size_vt = if rescale == Orientation::Vertical {
                    LayoutVarType::SizeY
                } else {
                    LayoutVarType::SizeX
                };
                if let (Some(pid), Some(tctrl)) = (parent_id, template_ref_ctrl) {
                    let kind = if fill_dir != Orientation::None {
                        LayoutRuleTermKind::GridDimRescalingAlt
                    } else {
                        LayoutRuleTermKind::GridDimRescaling
                    };
                    v.rule.terms.push(LayoutRuleTerm {
                        kind,
                        factor: 1.0,
                        rescale_type: rescale,
                        dim_var_type: vt,
                        collection_index: 0,
                        extra_control: Some(ctrl_id),
                        deps: vec![
                            LayoutVarRef {
                                control: pid,
                                var_type: size_vt,
                            },
                            LayoutVarRef {
                                control: tctrl,
                                var_type: size_vt,
                            },
                        ],
                    });
                } else {
                    v.value = dims[axis].max(1) as f32;
                    v.satisfied = true;
                }
                unsatisfied.push(LayoutVarRef {
                    control: ctrl_id,
                    var_type: vt,
                });
            }
            vars[vt as usize] = Some(v);
        }
    }

    // 3. GridPositionX (6) & GridPositionY (7) if GridItemComponent present
    if has_grid_item {
        let (coll_idx, grid_pos) = grid_item_info.unwrap_or((0, [0, 0]));
        let parent_rescale = parent_grid.map(|(_, r)| r).unwrap_or(Orientation::None);
        for (axis, vt) in [
            (0usize, LayoutVarType::GridPositionX),
            (1usize, LayoutVarType::GridPositionY),
        ] {
            let mut v = LayoutVariable::new(vt);
            if parent_rescale == Orientation::None {
                v.value = grid_pos[axis] as f32;
                v.satisfied = true;
                v.is_override = true;
            } else if let Some(pid) = parent_id {
                let size_vt = if parent_rescale == Orientation::Vertical {
                    LayoutVarType::SizeY
                } else {
                    LayoutVarType::SizeX
                };
                v.rule.terms.push(LayoutRuleTerm {
                    kind: LayoutRuleTermKind::GridPosFromIndex,
                    factor: 1.0,
                    rescale_type: parent_rescale,
                    dim_var_type: vt,
                    collection_index: coll_idx,
                    extra_control: Some(pid),
                    deps: vec![
                        LayoutVarRef {
                            control: pid,
                            var_type: size_vt,
                        },
                        LayoutVarRef {
                            control: ctrl_id,
                            var_type: size_vt,
                        },
                    ],
                });
                unsatisfied.push(LayoutVarRef {
                    control: ctrl_id,
                    var_type: vt,
                });
            }
            vars[vt as usize] = Some(v);
        }
    }

    // 4. SizeX (2) & SizeY (3)
    for (axis, vt) in [
        (0usize, LayoutVarType::SizeX),
        (1usize, LayoutVarType::SizeY),
    ] {
        let mut v = LayoutVariable::new(vt);

        if is_root {
            v.value = sanitize_f32(root_size[axis]);
            v.satisfied = true;
            v.is_override = true;
            vars[vt as usize] = Some(v);
            continue;
        }

        if lock_size {
            // ModSDK size lock (`+0x10`): preserve exact locked size so dependents see it!
            v.value = sanitize_f32(cur_size[axis]);
            v.satisfied = true;
            v.is_override = true;
            vars[vt as usize] = Some(v);
            continue;
        }

        let size_expr = layout.size.axis(axis);

        // Build min / max rules if present (skipping [0, 0] zero-sentinel for max_size!)
        if let Some(ref min_pair) = layout.min_size {
            let me = min_pair.axis(axis);
            if !me.is_empty() && !is_zero_pixel_only(me) {
                add_expr_terms(tree, ctrl_id, me, &mut v.min_rule);
            }
        }
        if let Some(ref max_pair) = layout.max_size {
            let me = max_pair.axis(axis);
            if !me.is_empty() && !is_zero_pixel_only(me) {
                add_expr_terms(tree, ctrl_id, me, &mut v.max_rule);
            }
        }

        let in_stack_main = match parent_stack {
            Some((Orientation::Horizontal, _)) => axis == 0,
            Some((Orientation::Vertical, _)) => axis == 1,
            _ => false,
        };

        // Branch A: StackPanel child with `fill` on main axis (`sub_743BE5C`, `0x743bef0..0x743c02c`)
        if in_stack_main && size_expr.is_fill() {
            v.min_rule.terms.clear();
            v.min_rule.terms.push(LayoutRuleTerm::constant(0.0));
            if let Some(pid) = parent_id {
                v.rule.terms.push(LayoutRuleTerm {
                    kind: LayoutRuleTermKind::StackPanelFillParent,
                    factor: 1.0,
                    rescale_type: Orientation::None,
                    dim_var_type: vt,
                    collection_index: 0,
                    extra_control: Some(pid),
                    deps: vec![LayoutVarRef {
                        control: pid,
                        var_type: vt,
                    }],
                });
                if let Some(parent) = tree.get(pid) {
                    for &sib in &parent.children {
                        if sib == ctrl_id {
                            continue;
                        }
                        let sib_has_fill = tree
                            .get(sib)
                            .and_then(|s| s.layout.as_ref())
                            .is_some_and(|l| l.has_fill_on_axis(axis));
                        if !sib_has_fill {
                            v.rule.terms.push(LayoutRuleTerm {
                                kind: LayoutRuleTermKind::StackPanelFillSubSib,
                                factor: -1.0,
                                rescale_type: Orientation::None,
                                dim_var_type: vt,
                                collection_index: 0,
                                extra_control: Some(pid),
                                deps: vec![LayoutVarRef {
                                    control: sib,
                                    var_type: vt,
                                }],
                            });
                        }
                    }
                }
            }
        }
        // Branch B: Rescaling Grid own size (`sub_743CAD8`, term type 4)
        else if has_grid
            && grid_info.is_some_and(|(_, r, _, _)| r != Orientation::None)
            && (size_expr.is_default_mode()
                || size_expr.terms.iter().any(|t| {
                    matches!(
                        t.term_type,
                        LayoutExprTermType::ChildrenSumWidth
                            | LayoutExprTermType::ChildrenSumHeight
                    )
                }))
        {
            let (_, _, _, tmpl_id) = grid_info.unwrap();
            let mut factor = if size_expr.is_default_mode() {
                1.0_f32
            } else {
                0.0_f32
            };
            for t in &size_expr.terms {
                if matches!(
                    t.term_type,
                    LayoutExprTermType::ChildrenSumWidth | LayoutExprTermType::ChildrenSumHeight
                ) {
                    factor += t.signed_value();
                }
            }
            let dim_vt = if axis == 0 {
                LayoutVarType::GridDimensionX
            } else {
                LayoutVarType::GridDimensionY
            };
            if factor > 0.0 {
                if let Some(tctrl) = tmpl_id.or_else(|| ctrl_children.first().copied()) {
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::GridTemplateSize,
                        factor,
                        vec![
                            LayoutVarRef {
                                control: ctrl_id,
                                var_type: dim_vt,
                            },
                            LayoutVarRef {
                                control: tctrl,
                                var_type: vt,
                            },
                        ],
                    ));
                }
            }
        }
        // Branch C: StackPanel own size on main axis with `default` -> `100%c` (`sub_743D080`)
        else if has_stack
            && size_expr.is_default_mode()
            && ((stack_orient == Some(Orientation::Horizontal) && axis == 0)
                || (stack_orient == Some(Orientation::Vertical) && axis == 1))
        {
            for &child in ctrl_children {
                if tree.get(child).is_some_and(|ch| ch.visible_self) {
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::ChildrenSum,
                        1.0,
                        vec![LayoutVarRef {
                            control: child,
                            var_type: vt,
                        }],
                    ));
                }
            }
        }
        // Branch D: Grid item with default/empty size -> `parent.Size / parent.GridDim` (term 10)
        else if has_grid_item && size_expr.is_empty() {
            if let Some(pid) = parent_id {
                let dim_vt = if axis == 0 {
                    LayoutVarType::GridDimensionX
                } else {
                    LayoutVarType::GridDimensionY
                };
                v.rule.terms.push(LayoutRuleTerm::simple(
                    LayoutRuleTermKind::GridItemSizeDefault,
                    1.0,
                    vec![
                        LayoutVarRef {
                            control: pid,
                            var_type: dim_vt,
                        },
                        LayoutVarRef {
                            control: pid,
                            var_type: vt,
                        },
                    ],
                ));
            }
        }
        // Branch E: TextComponent with `default` size -> uses measured text size
        else if has_text && size_expr.is_default_mode() {
            let m = text_measured.unwrap_or([0.0, 0.0]);
            v.rule.terms.push(LayoutRuleTerm::constant(m[axis]));
        }
        // Branch F: Explicit custom expression
        else if !size_expr.is_empty() && !size_expr.is_fill() {
            let inherit_sib = (axis == 0 && layout.inherit_max_sibling_width)
                || (axis == 1 && layout.inherit_max_sibling_height);
            if !has_text
                && !inherit_sib
                && v.min_rule.is_empty()
                && v.max_rule.is_empty()
                && size_expr.mode == LayoutAxisMode::Custom
                && size_expr.terms.len() == 1
                && size_expr.terms[0].term_type == LayoutExprTermType::Pixel
            {
                let raw = sanitize_f32(size_expr.terms[0].signed_value());
                let mut clamped = if raw <= DEFAULT_MIN_BOUND {
                    DEFAULT_MIN_BOUND
                } else {
                    raw
                };
                if raw > DEFAULT_MAX_BOUND {
                    clamped = DEFAULT_MAX_BOUND;
                }
                clamped = sanitize_f32(clamped);
                v.value = clamped;
                v.satisfied = true;
                v.is_override = true;
                immediate_size[axis] = Some(clamped);
                vars[vt as usize] = Some(v);
                continue;
            }
            add_expr_terms(tree, ctrl_id, size_expr, &mut v.rule);
        }
        // Branch G: Standard `default` (or non-stack `fill`) -> `100%` of parent (`sub_743C374`)
        else if let Some(p) = resolve_proxy_parent(tree, ctrl_id) {
            v.rule.terms.push(LayoutRuleTerm::simple(
                LayoutRuleTermKind::ParentRelative,
                1.0,
                vec![LayoutVarRef {
                    control: p,
                    var_type: vt,
                }],
            ));
        }

        unsatisfied.push(LayoutVarRef {
            control: ctrl_id,
            var_type: vt,
        });
        vars[vt as usize] = Some(v);
    }

    // 5. PositionX (0) & PositionY (1)
    for (axis, vt) in [
        (0usize, LayoutVarType::PositionX),
        (1usize, LayoutVarType::PositionY),
    ] {
        let mut v = LayoutVariable::new(vt);

        if is_root {
            v.value = 0.0;
            v.satisfied = true;
            v.is_override = true;
            vars[vt as usize] = Some(v);
            continue;
        }

        if lock_pos {
            // ModSDK position lock (`+0x11`): preserve exact locked position!
            v.value = sanitize_f32(cur_pos[axis]);
            v.satisfied = true;
            v.is_override = true;
            vars[vt as usize] = Some(v);
            continue;
        }

        // Branch A: Child of StackPanel (`sub_743BE5C`)
        if let (Some(pid), Some((orient, use_child_anchors))) = (parent_id, parent_stack) {
            if orient != Orientation::None {
                let is_main = (orient == Orientation::Horizontal && axis == 0)
                    || (orient == Orientation::Vertical && axis == 1);
                let child_idx = tree
                    .get(pid)
                    .and_then(|p| p.children.iter().position(|&c| c == ctrl_id))
                    .unwrap_or(0);

                if is_main && child_idx > 0 {
                    let prev_sib = tree.get(pid).unwrap().children[child_idx - 1];
                    let size_vt = if axis == 0 {
                        LayoutVarType::SizeX
                    } else {
                        LayoutVarType::SizeY
                    };
                    // Term 11: prev.pos (always included) + prev.size (0 if !prev.visible)
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::StackPanelPrevSibling,
                        1.0,
                        vec![LayoutVarRef {
                            control: prev_sib,
                            var_type: vt,
                        }],
                    ));
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::StackPanelPrevSibling,
                        1.0,
                        vec![LayoutVarRef {
                            control: prev_sib,
                            var_type: size_vt,
                        }],
                    ));
                } else if !use_child_anchors {
                    v.rule.terms.push(LayoutRuleTerm::constant(0.0));
                } else {
                    // `use_child_anchors == true`: cross uses parent, main uses self (`0x743c190`)
                    let from_target = if is_main { ctrl_id } else { pid };
                    push_anchor_term(
                        &mut v.rule,
                        from_target,
                        axis,
                        layout.anchor_from,
                        LayoutRuleTermKind::AnchorFromParent,
                        1.0,
                    );
                    push_anchor_term(
                        &mut v.rule,
                        ctrl_id,
                        axis,
                        layout.anchor_to,
                        LayoutRuleTermKind::AnchorToSelf,
                        -1.0,
                    );
                }

                unsatisfied.push(LayoutVarRef {
                    control: ctrl_id,
                    var_type: vt,
                });
                vars[vt as usize] = Some(v);
                continue;
            }
        }

        // Branch B: Grid item positioning (`0x7530dd4`)
        if has_grid_item {
            if let (Some(pid), Some((_, rescale))) = (parent_id, parent_grid) {
                let size_vt = if axis == 0 {
                    LayoutVarType::SizeX
                } else {
                    LayoutVarType::SizeY
                };
                let gp_vt = if axis == 0 {
                    LayoutVarType::GridPositionX
                } else {
                    LayoutVarType::GridPositionY
                };
                let gd_vt = if axis == 0 {
                    LayoutVarType::GridDimensionX
                } else {
                    LayoutVarType::GridDimensionY
                };
                let is_rescaled_axis = (axis == 0 && rescale == Orientation::Horizontal)
                    || (axis == 1 && rescale == Orientation::Vertical);

                if is_rescaled_axis {
                    // Term 9: item.Size * item.GridPos + Term 14: 0.5 * fmod(parent.Size, item.Size)
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::GridItemPosRescaled,
                        1.0,
                        vec![
                            LayoutVarRef {
                                control: ctrl_id,
                                var_type: size_vt,
                            },
                            LayoutVarRef {
                                control: ctrl_id,
                                var_type: gp_vt,
                            },
                        ],
                    ));
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::GridItemCenterGap,
                        1.0,
                        vec![
                            LayoutVarRef {
                                control: pid,
                                var_type: size_vt,
                            },
                            LayoutVarRef {
                                control: ctrl_id,
                                var_type: size_vt,
                            },
                        ],
                    ));
                } else {
                    // Term 8: (parent.Size * item.GridPos) / parent.GridDim
                    v.rule.terms.push(LayoutRuleTerm::simple(
                        LayoutRuleTermKind::GridItemPosUniform,
                        1.0,
                        vec![
                            LayoutVarRef {
                                control: pid,
                                var_type: gd_vt,
                            },
                            LayoutVarRef {
                                control: pid,
                                var_type: size_vt,
                            },
                            LayoutVarRef {
                                control: ctrl_id,
                                var_type: gp_vt,
                            },
                        ],
                    ));
                }

                unsatisfied.push(LayoutVarRef {
                    control: ctrl_id,
                    var_type: vt,
                });
                vars[vt as usize] = Some(v);
                continue;
            }
        }

        // Branch C: Standard anchored positioning (`0x743c458..0x743c598`)
        if let Some(pid) = parent_id {
            push_anchor_term(
                &mut v.rule,
                pid,
                axis,
                layout.anchor_from,
                LayoutRuleTermKind::AnchorFromParent,
                1.0,
            );
        }
        push_anchor_term(
            &mut v.rule,
            ctrl_id,
            axis,
            layout.anchor_to,
            LayoutRuleTermKind::AnchorToSelf,
            -1.0,
        );
        let off_expr = layout.offset.axis(axis);
        if !off_expr.is_empty() {
            add_expr_terms(tree, ctrl_id, off_expr, &mut v.rule);
        }
        let delta_vt = if axis == 0 {
            LayoutVarType::OffsetDeltaX
        } else {
            LayoutVarType::OffsetDeltaY
        };
        v.rule.terms.push(LayoutRuleTerm::simple(
            LayoutRuleTermKind::OffsetDelta,
            1.0,
            vec![LayoutVarRef {
                control: ctrl_id,
                var_type: delta_vt,
            }],
        ));

        unsatisfied.push(LayoutVarRef {
            control: ctrl_id,
            var_type: vt,
        });
        vars[vt as usize] = Some(v);
    }

    // 6. Priority (10) on StackPanel with `use_priority == true`
    if has_stack && stack_use_priority {
        let orient = stack_orient.unwrap_or(Orientation::Vertical);
        let size_vt = if orient == Orientation::Horizontal {
            LayoutVarType::SizeX
        } else {
            LayoutVarType::SizeY
        };
        let mut v = LayoutVariable::new(LayoutVarType::Priority);
        let mut deps = Vec::with_capacity(ctrl_children.len() + 1);
        deps.push(LayoutVarRef {
            control: ctrl_id,
            var_type: size_vt,
        });
        for &ch in ctrl_children {
            deps.push(LayoutVarRef {
                control: ch,
                var_type: size_vt,
            });
        }
        v.rule.terms.push(LayoutRuleTerm {
            kind: LayoutRuleTermKind::StackPanelPriority,
            factor: 0.0,
            rescale_type: orient,
            dim_var_type: size_vt,
            collection_index: 0,
            extra_control: Some(ctrl_id),
            deps,
        });
        unsatisfied.push(LayoutVarRef {
            control: ctrl_id,
            var_type: LayoutVarType::Priority,
        });
        vars[LayoutVarType::Priority as usize] = Some(v);
    }

    Some((vars, immediate_size))
}

fn is_zero_pixel_only(expr: &LayoutAxisExpr) -> bool {
    expr.mode == LayoutAxisMode::Custom
        && expr.terms.len() == 1
        && expr.terms[0].term_type == LayoutExprTermType::Pixel
        && expr.terms[0].value == 0.0_f32
}

fn is_var_satisfied(tree: &VisualTree, vr: LayoutVarRef) -> bool {
    tree.get(vr.control)
        .and_then(|c| c.layout.as_ref())
        .and_then(|l| l.variables[vr.var_type as usize].as_ref())
        .is_none_or(|v| v.satisfied)
}

fn read_var_value(tree: &VisualTree, vr: LayoutVarRef) -> Option<f32> {
    tree.get(vr.control)
        .and_then(|c| c.layout.as_ref())
        .and_then(|l| l.variables[vr.var_type as usize].as_ref())
        .map(|v| v.value)
}

fn is_rule_satisfied(tree: &VisualTree, rule: &LayoutRule) -> bool {
    rule.terms
        .iter()
        .all(|t| t.deps.iter().all(|&d| is_var_satisfied(tree, d)))
}

/// Count visible siblings with `fill` on `axis` (`sub_752DD80`).
fn count_visible_fill_siblings(
    tree: &VisualTree,
    parent_id: ControlId,
    self_id: ControlId,
    axis: usize,
) -> usize {
    let mut count = 1usize; // self always counts as 1
    if let Some(parent) = tree.get(parent_id) {
        for &sib in &parent.children {
            if sib == self_id {
                continue;
            }
            if let Some(s) = tree.get(sib) {
                if s.visible_self
                    && s.layout
                        .as_ref()
                        .is_some_and(|l| l.visible_initialized && l.has_fill_on_axis(axis))
                {
                    count += 1;
                }
            }
        }
    }
    count
}

/// Evaluate a single `LayoutRuleTerm` (all 21 types `0..=20`, `0x752ed50`).
fn eval_rule_term(
    tree: &mut VisualTree,
    owner_id: ControlId,
    var_type: LayoutVarType,
    term: &LayoutRuleTerm,
) -> f32 {
    let raw = match term.kind {
        LayoutRuleTermKind::ParentRelative
        | LayoutRuleTermKind::SelfRelative
        | LayoutRuleTermKind::ChildrenSum
        | LayoutRuleTermKind::GridTemplateSize
        | LayoutRuleTermKind::AnchorToSelf
        | LayoutRuleTermKind::AnchorFromParent
        | LayoutRuleTermKind::GridItemPosRescaled
        | LayoutRuleTermKind::OffsetDelta => {
            if term.deps.is_empty() {
                0.0_f32
            } else {
                let mut prod = term.factor;
                for &d in &term.deps {
                    if let Some(v) = read_var_value(tree, d) {
                        prod *= v;
                    } else {
                        return 0.0_f32;
                    }
                }
                prod
            }
        }
        LayoutRuleTermKind::ConstantPixel => term.factor,
        LayoutRuleTermKind::ChildrenMax | LayoutRuleTermKind::SiblingsMax => {
            // Types 3 & 19 ignore `factor` (`0x75301f8`, `0x7530600`)!
            let mut m = 0.0_f32;
            for &d in &term.deps {
                if let Some(v) = read_var_value(tree, d) {
                    if v > m {
                        m = v;
                    }
                }
            }
            m
        }
        LayoutRuleTermKind::GridItemPosUniform => {
            // Deps: [parent.GridDim, parent.Size, item.GridPos] (`sub_752DEE0`)
            if term.deps.len() != 3 {
                0.0_f32
            } else {
                let gd = read_var_value(tree, term.deps[0]).unwrap_or(0.0);
                let ps = read_var_value(tree, term.deps[1]).unwrap_or(0.0);
                let gp = read_var_value(tree, term.deps[2]).unwrap_or(0.0);
                if gd.abs() < LAYOUT_EPSILON {
                    0.0_f32
                } else {
                    (ps * gp) / gd
                }
            }
        }
        LayoutRuleTermKind::GridItemSizeDefault => {
            // Deps: [parent.GridDim, parent.Size] (`0x752ef1c`)
            if term.deps.len() != 2 {
                0.0_f32
            } else {
                let gd = read_var_value(tree, term.deps[0]).unwrap_or(0.0);
                let ps = read_var_value(tree, term.deps[1]).unwrap_or(0.0);
                if gd.abs() < LAYOUT_EPSILON {
                    0.0_f32
                } else {
                    ps / gd
                }
            }
        }
        LayoutRuleTermKind::StackPanelPrevSibling => {
            // Term 11 (`0x752ee70`): Size deps multiply by 0.0 if prevSibling invisible; Position deps always 1.0!
            if let Some(&d) = term.deps.first() {
                let val = read_var_value(tree, d).unwrap_or(0.0);
                let vis_mult = if matches!(d.var_type, LayoutVarType::SizeX | LayoutVarType::SizeY)
                    && !tree.get(d.control).is_some_and(|c| c.visible_self)
                {
                    0.0_f32
                } else {
                    1.0_f32
                };
                term.factor * val * vis_mult
            } else {
                0.0_f32
            }
        }
        LayoutRuleTermKind::StackPanelFillParent => {
            // Term 12 (`0x752f1a0`)
            let axis = if var_type == LayoutVarType::SizeX { 0 } else { 1 };
            let pid = term
                .extra_control
                .or_else(|| tree.get(owner_id).and_then(|c| c.parent));
            let n = pid
                .map(|p| count_visible_fill_siblings(tree, p, owner_id, axis))
                .unwrap_or(1);
            let parent_sz = term
                .deps
                .first()
                .and_then(|&d| read_var_value(tree, d))
                .unwrap_or(0.0);
            term.factor * parent_sz / (n as f32)
        }
        LayoutRuleTermKind::StackPanelFillSubSib => {
            // Term 13 (`0x752f22c`)
            let axis = if var_type == LayoutVarType::SizeX { 0 } else { 1 };
            if let Some(&d) = term.deps.first() {
                if !tree.get(d.control).is_some_and(|c| c.visible_self) {
                    return 0.0_f32;
                }
                let pid = term
                    .extra_control
                    .or_else(|| tree.get(owner_id).and_then(|c| c.parent));
                let n = pid
                    .map(|p| count_visible_fill_siblings(tree, p, owner_id, axis))
                    .unwrap_or(1);
                let sib_sz = read_var_value(tree, d).unwrap_or(0.0);
                term.factor * sib_sz / (n as f32)
            } else {
                0.0_f32
            }
        }
        LayoutRuleTermKind::GridItemCenterGap => {
            // Term 14 (`0x752efe4`): fmodf(parent.Size, item.Size) * 0.5f
            if term.deps.len() != 2 {
                0.0_f32
            } else {
                let ps = read_var_value(tree, term.deps[0]).unwrap_or(0.0);
                let isz = read_var_value(tree, term.deps[1]).unwrap_or(0.0);
                if isz.abs() < LAYOUT_EPSILON {
                    0.0_f32
                } else {
                    (ps % isz) * 0.5_f32
                }
            }
        }
        LayoutRuleTermKind::GridPosFromIndex => {
            // Term 15 (`sub_752E918`)
            if term.deps.len() != 2 {
                0.0_f32
            } else {
                let ps = read_var_value(tree, term.deps[0]).unwrap_or(0.0);
                let isz = read_var_value(tree, term.deps[1]).unwrap_or(0.0);
                if isz.abs() < LAYOUT_EPSILON {
                    return 0.0_f32;
                }
                let child_count = term
                    .extra_control
                    .and_then(|p| tree.get(p))
                    .map(|p| p.children.len() as f32)
                    .unwrap_or(1.0);
                let stride = if term.rescale_type == Orientation::Vertical {
                    let fit = (ps / isz).floor().max(1.0);
                    (child_count / fit).ceil().max(1.0) as i32
                } else {
                    ((ps / isz).trunc() as i32).max(1)
                };
                let idx = term.collection_index.max(0);
                if term.dim_var_type == LayoutVarType::GridPositionX {
                    (idx % stride) as f32
                } else {
                    (idx / stride) as f32
                }
            }
        }
        LayoutRuleTermKind::GridDimRescaling => {
            // Term 16 (`sub_752EAAC`)
            if term.deps.len() != 2 {
                1.0_f32
            } else {
                let ps = read_var_value(tree, term.deps[0]).unwrap_or(0.0);
                let ts = read_var_value(tree, term.deps[1]).unwrap_or(0.0);
                if ts.abs() < LAYOUT_EPSILON {
                    return 1.0_f32;
                }
                let n = term
                    .extra_control
                    .and_then(|g| tree.get(g))
                    .map(|c| {
                        c.grid
                            .as_ref()
                            .map(|g| g.item_count() as f32)
                            .unwrap_or(c.children.len() as f32)
                    })
                    .unwrap_or(0.0);
                let ratio = ps / ts;
                if term.rescale_type == Orientation::Vertical {
                    let fit = ratio.floor().max(1.0);
                    if term.dim_var_type == LayoutVarType::GridDimensionY {
                        fit.ceil()
                    } else {
                        (n / fit).ceil().max(1.0)
                    }
                } else {
                    let cols = (ratio.trunc() as i32).max(1) as f32;
                    if term.dim_var_type != LayoutVarType::GridDimensionY {
                        cols
                    } else {
                        (n / cols).max(1.0).ceil()
                    }
                }
            }
        }
        LayoutRuleTermKind::GridDimRescalingAlt => {
            // Term 17 (`sub_752EC70`)
            if term.deps.len() != 2 {
                1.0_f32
            } else {
                let ps = read_var_value(tree, term.deps[0]).unwrap_or(0.0);
                let ts = read_var_value(tree, term.deps[1]).unwrap_or(0.0);
                if ts.abs() < LAYOUT_EPSILON {
                    return 1.0_f32;
                }
                let match_axis = (term.rescale_type == Orientation::Vertical
                    && term.dim_var_type == LayoutVarType::GridDimensionY)
                    || (term.rescale_type == Orientation::Horizontal
                        && term.dim_var_type == LayoutVarType::GridDimensionX);
                if match_axis {
                    (ps / ts).floor().max(1.0)
                } else {
                    1.0_f32
                }
            }
        }
        LayoutRuleTermKind::StackPanelPriority => {
            // Term 20 (`sub_752DF90`): side-effect overflow hiding
            apply_stack_panel_priority(tree, owner_id, term.rescale_type);
            0.0_f32
        }
    };
    sanitize_f32(raw)
}

/// Exact `StackPanel` priority overflow hiding (`sub_752DF90`).
fn apply_stack_panel_priority(tree: &mut VisualTree, panel_id: ControlId, orient: Orientation) {
    let axis = if orient == Orientation::Horizontal { 0 } else { 1 };
    let (avail, panel_name, children) = match tree.get(panel_id) {
        Some(c) => (c.size[axis], c.name.clone(), c.children.clone()),
        None => return,
    };
    if avail <= 0.0_f32 {
        return;
    }

    // First pass: check if default-rule children exceed `avail`.
    let mut sum = 0.0_f32;
    let mut first_overflow_idx: Option<usize> = None;
    for (idx, &ch) in children.iter().enumerate() {
        let Some(c) = tree.get(ch) else { continue };
        let prule = c
            .layout
            .as_ref()
            .map(|l| l.priority_rule)
            .unwrap_or(PriorityRule::Default);
        if prule == PriorityRule::Default {
            sum += c.size[axis];
            if first_overflow_idx.is_none() && sum > avail {
                first_overflow_idx = Some(idx);
            }
        }
    }

    if first_overflow_idx.is_none() {
        // Nothing overflows: show default-rule children, hide overflow indicators
        for &ch in &children {
            let prule = tree
                .get(ch)
                .and_then(|c| c.layout.as_ref())
                .map(|l| l.priority_rule)
                .unwrap_or(PriorityRule::Default);
            tree.set_visible(ch, prule == PriorityRule::Default);
        }
        return;
    }

    // Overflow occurred: sort by ascending `mPriority` (0 < 1 < 2...)
    let mut sorted: Vec<(i32, usize, ControlId, PriorityRule, f32)> = children
        .iter()
        .enumerate()
        .filter_map(|(i, &ch)| {
            let c = tree.get(ch)?;
            let l = c.layout.as_ref();
            let prio = l.map(|x| x.priority).unwrap_or(0);
            let rule = l.map(|x| x.priority_rule).unwrap_or(PriorityRule::Default);
            Some((prio, i, ch, rule, c.size[axis]))
        })
        .collect();
    sorted.sort_by_key(|&(prio, idx, _, _, _)| (prio, idx));

    // Reserve space for `show_when_controls_are_hidden` overflow indicators once overflow is known
    // (verified on NetEase 3.11 `atomic_06_stack_panel_anchors_priority`).
    let indicator_reserve: f32 = sorted
        .iter()
        .filter(|&&(_, _, _, rule, _)| rule == PriorityRule::ShowWhenControlsAreHidden)
        .map(|&(_, _, _, _, sz)| sz)
        .sum();
    let mut remaining = avail - indicator_reserve;
    let mut any_hidden = false;
    for (prio, _, ch, rule, sz) in sorted {
        if rule == PriorityRule::ShowWhenControlsAreHidden {
            continue;
        }
        let next_rem = remaining - sz;
        if next_rem < 0.0_f32 && prio >= 1 {
            tree.set_visible(ch, false);
            any_hidden = true;
        } else {
            tree.set_visible(ch, true);
            remaining = next_rem;
        }
    }
    for &ch in &children {
        let rule = tree
            .get(ch)
            .and_then(|c| c.layout.as_ref())
            .map(|l| l.priority_rule)
            .unwrap_or(PriorityRule::Default);
        if rule == PriorityRule::ShowWhenControlsAreHidden {
            tree.set_visible(ch, any_hidden);
        }
    }

    if let (Some(idx), Some(panel)) = (first_overflow_idx, tree.get_mut(panel_id)) {
        panel.property_bag.insert(
            format!("{}_first_hidden_child_index", panel_name),
            json!(idx as i64),
        );
    }
}

fn eval_rule(
    tree: &mut VisualTree,
    owner_id: ControlId,
    var_type: LayoutVarType,
    rule: &LayoutRule,
) -> f32 {
    let mut total = 0.0_f32;
    for term in &rule.terms {
        total += eval_rule_term(tree, owner_id, var_type, term);
    }
    sanitize_f32(total)
}

/// Commit a solved `LayoutVariable` back onto `UiControl` (`sub_743AD14`, with ModSDK lock guard & NaN sanitization).
fn commit_variable(
    tree: &mut VisualTree,
    ctrl_id: ControlId,
    var_type: LayoutVarType,
    val: f32,
    min_val: f32,
    max_val: f32,
) {
    let v = sanitize_f32(val);
    let mn = sanitize_f32(min_val);
    let mx = sanitize_f32(max_val);

    match var_type {
        LayoutVarType::PositionX => {
            if let Some(cur) = tree.get(ctrl_id).map(|c| c.position) {
                tree.set_position_from_layout(ctrl_id, [v, cur[1]]);
            }
        }
        LayoutVarType::PositionY => {
            if let Some(cur) = tree.get(ctrl_id).map(|c| c.position) {
                tree.set_position_from_layout(ctrl_id, [cur[0], v]);
            }
        }
        LayoutVarType::SizeX => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if !c.lock_size_by_modsdk {
                    c.size[0] = v;
                }
                c.min_size_solved[0] = mn;
                c.max_size_solved[0] = mx;
            }
        }
        LayoutVarType::SizeY => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if !c.lock_size_by_modsdk {
                    c.size[1] = v;
                }
                c.min_size_solved[1] = mn;
                c.max_size_solved[1] = mx;
            }
        }
        LayoutVarType::OffsetDeltaX => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if let Some(l) = &mut c.layout {
                    l.offset_delta[0] = v;
                }
            }
        }
        LayoutVarType::OffsetDeltaY => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if let Some(l) = &mut c.layout {
                    l.offset_delta[1] = v;
                }
            }
        }
        LayoutVarType::GridPositionX => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if let Some(gi) = &mut c.grid_item {
                    gi.grid_position[0] = v as i32;
                }
            }
        }
        LayoutVarType::GridPositionY => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if let Some(gi) = &mut c.grid_item {
                    gi.grid_position[1] = v as i32;
                }
            }
        }
        LayoutVarType::GridDimensionX => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if let Some(g) = &mut c.grid {
                    g.grid_dimensions[0] = v as i32;
                }
            }
        }
        LayoutVarType::GridDimensionY => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if let Some(g) = &mut c.grid {
                    g.grid_dimensions[1] = v as i32;
                }
            }
        }
        LayoutVarType::Priority => {}
    }
}

/// Evaluate one `LayoutVariable` (`LayoutVariable::evaluate`, `0x743df28`) with zero cloning.
fn evaluate_variable(tree: &mut VisualTree, vr: LayoutVarRef) {
    let Some(mut var) = tree
        .get_mut(vr.control)
        .and_then(|c| c.layout.as_mut())
        .and_then(|l| l.variables[vr.var_type as usize].take())
    else {
        return;
    };

    let val = eval_rule(tree, vr.control, vr.var_type, &var.rule);
    let min_val = if !var.min_rule.is_empty() {
        eval_rule(tree, vr.control, vr.var_type, &var.min_rule)
    } else {
        DEFAULT_MIN_BOUND
    };
    let max_val = if !var.max_rule.is_empty() {
        eval_rule(tree, vr.control, vr.var_type, &var.max_rule)
    } else {
        DEFAULT_MAX_BOUND
    };

    // Exact clamp semantics from `0x743dfd4..0x743dfdc`
    let mut clamped = if val <= min_val { min_val } else { val };
    if val > max_val {
        clamped = max_val;
    }
    clamped = sanitize_f32(clamped);

    var.value = clamped;
    var.min_val = min_val;
    var.max_val = max_val;
    var.satisfied = true;

    if let Some(c) = tree.get_mut(vr.control) {
        if let Some(l) = &mut c.layout {
            l.variables[vr.var_type as usize] = Some(var);
        }
    }
    commit_variable(tree, vr.control, vr.var_type, clamped, min_val, max_val);
}

#[derive(Debug, Clone)]
struct PostLayoutOverride {
    vr: LayoutVarRef,
    computed_val: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VarWaveState {
    Missing,
    AlreadySatisfied,
    ReadyToEval,
    NotReady,
}

#[inline]
fn inspect_var_wave_state(tree: &VisualTree, vr: LayoutVarRef) -> VarWaveState {
    let Some(v) = tree
        .get(vr.control)
        .and_then(|c| c.layout.as_ref())
        .and_then(|l| l.variables[vr.var_type as usize].as_ref())
    else {
        return VarWaveState::Missing;
    };
    if v.satisfied {
        return VarWaveState::AlreadySatisfied;
    }
    if is_rule_satisfied(tree, &v.min_rule)
        && is_rule_satisfied(tree, &v.max_rule)
        && is_rule_satisfied(tree, &v.rule)
    {
        VarWaveState::ReadyToEval
    } else {
        VarWaveState::NotReady
    }
}

/// Run one wave-relaxation pass (`sub_743F9A4`) with compacting worklist and zero `LayoutRule` cloning.
fn solve_wave(
    tree: &mut VisualTree,
    unsatisfied: &[LayoutVarRef],
    phase: u8,
    overrides: &mut Vec<PostLayoutOverride>,
) {
    if unsatisfied.is_empty() {
        return;
    }
    let mut pending: Vec<LayoutVarRef> = unsatisfied.to_vec();
    let mut next_pending: Vec<LayoutVarRef> = Vec::with_capacity(pending.len());

    loop {
        next_pending.clear();
        for &vr in &pending {
            match inspect_var_wave_state(tree, vr) {
                VarWaveState::Missing => {}
                VarWaveState::AlreadySatisfied => {
                    if phase == 1 {
                        maybe_register_override(tree, vr, overrides);
                    }
                }
                VarWaveState::ReadyToEval => {
                    evaluate_variable(tree, vr);
                    if phase == 1 {
                        maybe_register_override(tree, vr, overrides);
                    }
                }
                VarWaveState::NotReady => {
                    next_pending.push(vr);
                }
            }
        }

        if next_pending.is_empty() || next_pending.len() >= pending.len() {
            break;
        }
        std::mem::swap(&mut pending, &mut next_pending);
    }
}

/// Register `inherit_max_sibling_width` / `inherit_max_sibling_height` override (`sub_743DA3C`).
fn maybe_register_override(
    tree: &VisualTree,
    vr: LayoutVarRef,
    overrides: &mut Vec<PostLayoutOverride>,
) {
    let Some(c) = tree.get(vr.control) else {
        return;
    };
    let Some(l) = c.layout.as_ref() else {
        return;
    };
    let should = (vr.var_type == LayoutVarType::SizeX && l.inherit_max_sibling_width)
        || (vr.var_type == LayoutVarType::SizeY && l.inherit_max_sibling_height);
    if should && !overrides.iter().any(|o| o.vr == vr) {
        overrides.push(PostLayoutOverride {
            vr,
            computed_val: 0.0,
        });
    }
}

/// Measure a single `TextComponent` (`TextComponent::calculateUpdatedTextSize`, `0x6f4d550`).
pub fn measure_text_control(
    tree: &mut VisualTree,
    ctrl_id: ControlId,
    font_engine: &FontEngine,
    language_uses_hyphens: bool,
) -> Option<[f32; 2]> {
    let (
        text_str,
        font_type,
        backup_font,
        font_size,
        base_scale,
        line_padding,
        hide_hyphen,
        auto_scale,
        auto_expand,
        show_color_symbol,
        track_caret,
        ctrl_size,
        min_solved,
        max_solved,
        layout_size_default,
        layout_min_opt,
        layout_max_opt,
        prev_measured,
        lock_size,
    ) = {
        let c = tree.get(ctrl_id)?;
        let tc = c.text.as_ref()?;
        let layout_default = c
            .layout
            .as_ref()
            .map(|l| [l.size.x.is_default_mode(), l.size.y.is_default_mode()])
            .unwrap_or([true, true]);
        let lmin = c.layout.as_ref().and_then(|l| l.min_size.as_ref()).map(|p| {
            [
                extract_static_px(&p.x),
                extract_static_px(&p.y),
            ]
        });
        let lmax = c.layout.as_ref().and_then(|l| l.max_size.as_ref()).map(|p| {
            [
                extract_static_px(&p.x),
                extract_static_px(&p.y),
            ]
        });
        (
            tc.resolved_text.clone(),
            tc.font_type.clone(),
            tc.backup_font_type.clone(),
            tc.font_size,
            tc.base_font_scale_factor,
            tc.line_padding,
            tc.hide_hyphen,
            tc.auto_scale,
            tc.auto_expand,
            tc.show_color_symbol,
            tc.track_caret,
            c.size,
            c.min_size_solved,
            c.max_size_solved,
            layout_default,
            lmin,
            lmax,
            tc.measured_size,
            c.lock_size_by_modsdk,
        )
    };

    // Determine available bounds per `sub_6F4ECC8` (`0x6f4ecc8`).
    let mut avail = ctrl_size;
    if layout_size_default[0] && layout_size_default[1] {
        avail = [UNLIMITED_MEASURE_BOUND, UNLIMITED_MEASURE_BOUND];
    } else if layout_size_default[0] && avail[1] > LAYOUT_EPSILON {
        avail[0] = UNLIMITED_MEASURE_BOUND;
    } else if layout_size_default[1] && avail[0] > LAYOUT_EPSILON {
        avail[1] = UNLIMITED_MEASURE_BOUND;
    }

    // Clamp to max_size (honoring ModSDK SetMaxSize & layout max_size, ignoring <= 0)
    for axis in 0..2 {
        let mut mx = if max_solved[axis] > LAYOUT_EPSILON && max_solved[axis] < DEFAULT_MAX_BOUND {
            max_solved[axis]
        } else {
            0.0
        };
        if let Some(lm) = layout_max_opt {
            if lm[axis] > LAYOUT_EPSILON {
                mx = if mx > LAYOUT_EPSILON {
                    mx.min(lm[axis])
                } else {
                    lm[axis]
                };
            }
        }
        if mx > LAYOUT_EPSILON {
            avail[axis] = avail[axis].min(mx);
        }
        let mut mn = if min_solved[axis] > LAYOUT_EPSILON {
            min_solved[axis]
        } else {
            0.0
        };
        if let Some(lm) = layout_min_opt {
            if lm[axis] > LAYOUT_EPSILON {
                mn = mn.max(lm[axis]);
            }
        }
        if mn > LAYOUT_EPSILON {
            avail[axis] = avail[axis].max(mn);
        }
    }

    if avail[0] < LAYOUT_EPSILON && avail[1] < LAYOUT_EPSILON {
        return Some(prev_measured);
    }

    let min_bits = [
        layout_min_opt.map(|m| m[0].to_bits()).unwrap_or(0),
        layout_min_opt.map(|m| m[1].to_bits()).unwrap_or(0),
    ];
    let max_bits = [
        layout_max_opt.map(|m| m[0].to_bits()).unwrap_or(0),
        layout_max_opt.map(|m| m[1].to_bits()).unwrap_or(0),
    ];
    let cache_probe = crate::control::TextMeasureCacheEntry {
        avail_bits: [avail[0].to_bits(), avail[1].to_bits()],
        min_bits,
        max_bits,
        layout_default: layout_size_default,
        ctrl_size_bits: [ctrl_size[0].to_bits(), ctrl_size[1].to_bits()],
        lock_size,
        language_uses_hyphens,
        base_scale_bits: base_scale.to_bits(),
        line_padding_bits: line_padding.to_bits(),
        font_size,
        auto_scale,
        auto_expand,
        hide_hyphen,
        show_color_symbol,
        track_caret,
        out_size: [0.0, 0.0],
    };

    if let Some(cached_out) = tree.get(ctrl_id).and_then(|c| c.text.as_ref()).and_then(|tc| {
        if tc.text_dirty {
            return None;
        }
        let mc = tc.measure_cache.as_ref()?;
        if mc.avail_bits == cache_probe.avail_bits
            && mc.min_bits == cache_probe.min_bits
            && mc.max_bits == cache_probe.max_bits
            && mc.layout_default == cache_probe.layout_default
            && mc.ctrl_size_bits == cache_probe.ctrl_size_bits
            && mc.lock_size == cache_probe.lock_size
            && mc.language_uses_hyphens == cache_probe.language_uses_hyphens
            && mc.base_scale_bits == cache_probe.base_scale_bits
            && mc.line_padding_bits == cache_probe.line_padding_bits
            && mc.font_size == cache_probe.font_size
            && mc.auto_scale == cache_probe.auto_scale
            && mc.auto_expand == cache_probe.auto_expand
            && mc.hide_hyphen == cache_probe.hide_hyphen
            && mc.show_color_symbol == cache_probe.show_color_symbol
            && mc.track_caret == cache_probe.track_caret
        {
            Some(mc.out_size)
        } else {
            None
        }
    }) {
        if !lock_size {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if layout_size_default[0] || auto_scale {
                    c.size[0] = cached_out[0];
                }
                if layout_size_default[1] || auto_scale || auto_expand {
                    c.size[1] = cached_out[1];
                }
            }
        }
        return Some(cached_out);
    }

    let opts = MeasureOptions {
        font_size,
        font_scale_factor: base_scale,
        line_padding,
        max_width: avail[0],
        max_height: avail[1],
        show_color_symbol,
        hide_hyphen,
        language_uses_hyphens,
        track_caret,
        auto_scale,
        backup_font_name: backup_font,
    };

    let measured = font_engine.measure_text(&font_type, &text_str, &opts);

    let mut out_w = if auto_scale {
        measured.width
    } else if auto_expand {
        ctrl_size[0]
    } else if layout_size_default[0] {
        measured.width
    } else {
        ctrl_size[0]
    };
    let mut out_h = if auto_scale || auto_expand || layout_size_default[1] {
        measured.height
    } else {
        ctrl_size[1]
    };

    // Clamp up to min_size
    if let Some(lm) = layout_min_opt {
        if lm[0] > LAYOUT_EPSILON {
            out_w = out_w.max(lm[0]);
        }
        if lm[1] > LAYOUT_EPSILON {
            out_h = out_h.max(lm[1]);
        }
    }

    if let Some(c) = tree.get_mut(ctrl_id) {
        if let Some(tc) = &mut c.text {
            tc.wrapped_text = measured.text;
            tc.measured_size = [measured.width, measured.height];
            if auto_scale {
                let mult = font_size.multiplier();
                tc.font_scale_factor = if mult > 0.0 {
                    measured.effective_font_scale / mult
                } else {
                    measured.effective_font_scale
                };
            }
            tc.using_ellipses = measured.ellipsis_triggered;
            tc.text_dirty = false;
            let mut entry = cache_probe;
            entry.out_size = [out_w, out_h];
            tc.measure_cache = Some(entry);
        }
        if !lock_size {
            if layout_size_default[0] || auto_scale {
                c.size[0] = out_w;
            }
            if layout_size_default[1] || auto_scale || auto_expand {
                c.size[1] = out_h;
            }
        }
        if (out_h - prev_measured[1]).abs() > LAYOUT_EPSILON {
            c.property_bag
                .insert("newline_refresh".to_string(), json!(true));
        }
        if measured.ellipsis_triggered {
            c.property_bag
                .insert("#using_ellipses".to_string(), json!(true));
        }
    }

    Some([out_w, out_h])
}

fn extract_static_px(expr: &LayoutAxisExpr) -> f32 {
    if expr.mode == LayoutAxisMode::Custom
        && expr.terms.len() == 1
        && expr.terms[0].term_type == LayoutExprTermType::Pixel
    {
        expr.terms[0].signed_value()
    } else {
        0.0
    }
}

/// Complete `LayoutManager::processLayout` (`0x752d630`) + 2-phase `LayoutVariables::solve` (`0x743f738`).
pub fn process_layout(
    tree: &mut VisualTree,
    root_size: [f32; 2],
    font_engine: Option<&FontEngine>,
    language_uses_hyphens: bool,
) {
    // 1. Synchronize root control size to viewport size (`0x752d704..0x752d734`)
    let root_id = tree.root;
    if let Some(r) = tree.get_mut(root_id) {
        r.size = [sanitize_f32(root_size[0]), sanitize_f32(root_size[1])];
        r.position = [0.0, 0.0];
        r.cached_global_pos = [0.0, 0.0];
        r.pos_dirty = false;
    }

    let order = tree.dfs_preorder(root_id);

    // 2. Pre-layout TextComponent measurement for default-sized labels so `%c` parents see
    //    exact text bounds during Phase 1!
    if let Some(fe) = font_engine {
        for &id in &order {
            let needs_pre = tree.get(id).is_some_and(|c| {
                c.text.is_some()
                    && c.layout.as_ref().is_some_and(|l| {
                        l.size.x.is_default_mode() || l.size.y.is_default_mode()
                    })
            });
            if needs_pre {
                measure_text_control(tree, id, fe, language_uses_hyphens);
            }
        }
    }

    // 3. Build LayoutVariables for all controls in tree (zero LayoutComponent/children cloning)
    let mut unsatisfied = Vec::with_capacity(order.len());
    for &id in &order {
        if let Some((vars, immediate_size)) =
            build_control_variables(tree, id, root_size, &mut unsatisfied)
        {
            if let Some(c) = tree.get_mut(id) {
                if let Some(v) = immediate_size[0] {
                    c.size[0] = v;
                    c.min_size_solved[0] = DEFAULT_MIN_BOUND;
                    c.max_size_solved[0] = DEFAULT_MAX_BOUND;
                }
                if let Some(v) = immediate_size[1] {
                    c.size[1] = v;
                    c.min_size_solved[1] = DEFAULT_MIN_BOUND;
                    c.max_size_solved[1] = DEFAULT_MAX_BOUND;
                }
                if let Some(l) = &mut c.layout {
                    l.variables = vars;
                }
            }
        }
    }

    // 4. Phase 1: Topological wave relaxation (`0x743f778`)
    let mut overrides = Vec::new();
    solve_wave(tree, &unsatisfied, 1, &mut overrides);

    // 5. Post-layout TextComponent pass for bounded/wrapping/auto_scale/auto_expand labels
    let mut text_resized = false;
    if let Some(fe) = font_engine {
        for &id in &order {
            let has_text = tree.get(id).is_some_and(|c| c.text.is_some());
            if has_text {
                let prev = tree.get(id).map(|c| c.size).unwrap_or([0.0, 0.0]);
                if measure_text_control(tree, id, fe, language_uses_hyphens).is_some() {
                    let after = tree.get(id).map(|c| c.size).unwrap_or([0.0, 0.0]);
                    if (after[0] - prev[0]).abs() > 0.001 || (after[1] - prev[1]).abs() > 0.001 {
                        text_resized = true;
                        // Update solved LayoutVariable value so Phase 2 dependents see it
                        if let Some(c) = tree.get_mut(id) {
                            if let Some(l) = &mut c.layout {
                                if let Some(vx) = &mut l.variables[LayoutVarType::SizeX as usize] {
                                    vx.value = c.size[0];
                                    vx.satisfied = true;
                                }
                                if let Some(vy) = &mut l.variables[LayoutVarType::SizeY as usize] {
                                    vy.value = c.size[1];
                                    vy.satisfied = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 6. Post-layout override pass (`inherit_max_sibling_width/height`, `0x743f7a8..0x743f890`)
    if !overrides.is_empty() || text_resized {
        // Compute max across ALL siblings (including invisible, per `0x743f1a0..0x743f228`!)
        for ov in &mut overrides {
            let mut max_v = read_var_value(tree, ov.vr).unwrap_or(0.0);
            if let Some(pid) = tree.get(ov.vr.control).and_then(|c| c.parent) {
                if let Some(parent) = tree.get(pid) {
                    for &sib in &parent.children {
                        if let Some(sv) = read_var_value(
                            tree,
                            LayoutVarRef {
                                control: sib,
                                var_type: ov.vr.var_type,
                            },
                        ) {
                            if sv > max_v {
                                max_v = sv;
                            }
                        }
                    }
                }
            }
            ov.computed_val = sanitize_f32(max_v);
        }

        // Write overridden values directly & commit
        let mut overridden_set: HashSet<LayoutVarRef> = HashSet::new();
        for ov in &overrides {
            overridden_set.insert(ov.vr);
            if let Some(c) = tree.get_mut(ov.vr.control) {
                if let Some(l) = &mut c.layout {
                    if let Some(v) = &mut l.variables[ov.vr.var_type as usize] {
                        v.value = ov.computed_val;
                        v.min_val = ov.computed_val;
                        v.max_val = ov.computed_val;
                        v.satisfied = true;
                    }
                }
            }
            commit_variable(
                tree,
                ov.vr.control,
                ov.vr.var_type,
                ov.computed_val,
                ov.computed_val,
                ov.computed_val,
            );
        }

        // Phase 2: invalidate dependents of overridden/text-resized variables and re-solve!
        let mut phase2_unsat = Vec::new();
        for &vr in &unsatisfied {
            if overridden_set.contains(&vr) {
                continue;
            }
            let is_override = tree
                .get(vr.control)
                .and_then(|c| c.layout.as_ref())
                .and_then(|l| l.variables[vr.var_type as usize].as_ref())
                .is_some_and(|v| v.is_override);
            if is_override {
                continue;
            }
            if let Some(c) = tree.get_mut(vr.control) {
                if let Some(l) = &mut c.layout {
                    if let Some(v) = &mut l.variables[vr.var_type as usize] {
                        // Preserve measured text size on text controls
                        let keep_text = c.text.is_some()
                            && matches!(vr.var_type, LayoutVarType::SizeX | LayoutVarType::SizeY)
                            && l.size
                                .axis(if vr.var_type == LayoutVarType::SizeX {
                                    0
                                } else {
                                    1
                                })
                                .is_default_mode();
                        if !keep_text {
                            v.satisfied = false;
                            phase2_unsat.push(vr);
                        }
                    }
                }
            }
        }
        let mut dummy = Vec::new();
        solve_wave(tree, &phase2_unsat, 2, &mut dummy);
    }

    // 7. Recompute all cached global positions cleanly and record solved viewport size.
    tree.recompute_all_global_positions();
    tree.last_layout_root_size = Some(root_size);
}

/// Synchronize `GridComponent` items (`refreshGridItems`, `0x6fd2e28`), cloning or recycling
/// into `mRecycledControls` and assigning `collection_index` & `grid_position`.
pub fn refresh_grid_items(
    tree: &mut VisualTree,
    grid_id: ControlId,
    registry: Option<&UiRegistry>,
    env_vars: &IndexMap<String, Value>,
) {
    let (item_count, cols, template_ctrl, template_ref, base_name) = {
        let Some(c) = tree.get(grid_id) else { return };
        let Some(g) = c.grid.as_ref() else { return };
        (
            g.item_count().max(0) as usize,
            g.grid_dimensions[0].max(1),
            g.grid_item_template,
            g.grid_item_template_ref.clone(),
            g.template_base_name.clone(),
        )
    };

    // If grid has no explicit template control or ref, just assign indices/grid_positions to existing children.
    if template_ctrl.is_none() && template_ref.is_empty() {
        let children = tree
            .get(grid_id)
            .map(|c| c.children.clone())
            .unwrap_or_default();
        for (idx, &ch) in children.iter().enumerate() {
            let col = (idx as i32) % cols;
            let row = (idx as i32) / cols;
            if let Some(node) = tree.get_mut(ch) {
                let gi = node.grid_item.get_or_insert_with(Default::default);
                gi.collection_index = idx as i32;
                gi.grid_position = [col, row];
                node.property_bag
                    .insert("#collection_index".to_string(), json!(idx as i64));
            }
        }
        if let Some(c) = tree.get_mut(grid_id) {
            c.property_bag
                .insert("#grid_number_size".to_string(), json!(children.len() as i64));
            if let Some(g) = &mut c.grid {
                g.needs_refresh = false;
            }
        }
        return;
    }

    // Recycle excess children into `mRecycledControls`
    let cur_len = tree.get(grid_id).map(|c| c.children.len()).unwrap_or(0);
    if cur_len > item_count {
        let excess: Vec<ControlId> = tree
            .get_mut(grid_id)
            .unwrap()
            .children
            .drain(item_count..)
            .collect();
        for ex in excess {
            if let Some(n) = tree.get_mut(ex) {
                n.parent = None;
                if let Some(gi) = &mut n.grid_item {
                    gi.collection_index = -1;
                }
            }
            if let Some(g) = tree.get_mut(grid_id).and_then(|c| c.grid.as_mut()) {
                g.recycled_controls.push(ex);
            }
        }
    }

    // Pop recycled or clone template up to `item_count`
    while tree.get(grid_id).map(|c| c.children.len()).unwrap_or(0) < item_count {
        let idx = tree.get(grid_id).map(|c| c.children.len()).unwrap_or(0);
        let recycled = tree
            .get_mut(grid_id)
            .and_then(|c| c.grid.as_mut())
            .and_then(|g| g.recycled_controls.pop());

        let new_id = if let Some(rid) = recycled {
            if let Some(n) = tree.get_mut(rid) {
                n.parent = Some(grid_id);
                if let Some(l) = &mut n.layout {
                    l.delay_layout = false;
                }
            }
            if let Some(parent) = tree.get_mut(grid_id) {
                parent.children.push(rid);
            }
            Some(rid)
        } else if let Some(tmpl_id) = template_ctrl {
            let seq = {
                let g = tree.get_mut(grid_id).unwrap().grid.as_mut().unwrap();
                let s = g.total_created_count;
                g.total_created_count += 1;
                s
            };
            let name = if base_name.is_empty() {
                format!("grid_item_{}", seq)
            } else {
                format!("{}{}", base_name, seq)
            };
            tree.clone_subtree(tmpl_id, grid_id, &name)
        } else if let (Some(reg), Some((ns, tmpl))) = (registry, template_ref.split_once('.')) {
            let seq = {
                let g = tree.get_mut(grid_id).unwrap().grid.as_mut().unwrap();
                let s = g.total_created_count;
                g.total_created_count += 1;
                s
            };
            let name = format!("{}{}", tmpl, seq);
            if let Ok(Some(resolved)) = reg.instantiate_template(ns, tmpl, &name, env_vars) {
                Some(tree.attach_resolved_control(grid_id, &resolved))
            } else {
                break;
            }
        } else {
            break;
        };

        if let Some(cid) = new_id {
            let col = (idx as i32) % cols;
            let row = (idx as i32) / cols;
            if let Some(n) = tree.get_mut(cid) {
                let gi = n.grid_item.get_or_insert_with(Default::default);
                gi.collection_index = idx as i32;
                gi.grid_position = [col, row];
                n.property_bag
                    .insert("#collection_index".to_string(), json!(idx as i64));
            }
        } else {
            break;
        }
    }

    // Reassign grid positions & indices on all live children
    let children = tree
        .get(grid_id)
        .map(|c| c.children.clone())
        .unwrap_or_default();
    for (idx, &ch) in children.iter().enumerate() {
        let col = (idx as i32) % cols;
        let row = (idx as i32) / cols;
        if let Some(node) = tree.get_mut(ch) {
            let gi = node.grid_item.get_or_insert_with(Default::default);
            gi.collection_index = idx as i32;
            gi.grid_position = [col, row];
            node.property_bag
                .insert("#collection_index".to_string(), json!(idx as i64));
        }
    }

    if let Some(c) = tree.get_mut(grid_id) {
        c.property_bag
            .insert("#grid_number_size".to_string(), json!(item_count as i64));
        if let Some(g) = &mut c.grid {
            g.needs_refresh = false;
            g.rendered_range = [0, item_count as i32];
        }
    }
    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
}

/// Create a control via `FactoryComponent` (`0x6fc5d8c`) with exclusive replacement & max-children pruning.
pub fn factory_create_control(
    tree: &mut VisualTree,
    factory_id: ControlId,
    bag: &IndexMap<String, Value>,
    registry: Option<&UiRegistry>,
    env_vars: &IndexMap<String, Value>,
) -> Option<ControlId> {
    let exclusive = bag
        .get("exclusive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let inst_name = bag
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if exclusive && !inst_name.is_empty() {
        factory_destroy_control(tree, factory_id, &inst_name);
    }

    let (
        target_parent,
        insert_front,
        max_children,
        control_template,
        control_name_ref,
        control_ids,
        factory_vars,
    ) = {
        let c = tree.get(factory_id)?;
        let f = c.factory.as_ref()?;
        let parent = if f.insert_into_parent {
            c.parent.unwrap_or(factory_id)
        } else {
            factory_id
        };
        (
            parent,
            f.insert_front,
            f.max_children_size,
            f.control_template,
            f.control_name.clone(),
            f.control_ids.clone(),
            f.factory_variables.clone(),
        )
    };

    let created = if let Some(tmpl_id) = control_template {
        let name = if inst_name.is_empty() {
            "factory_item".to_string()
        } else {
            inst_name.clone()
        };
        tree.clone_subtree(tmpl_id, target_parent, &name)
    } else {
        let ref_str = if !control_name_ref.is_empty() {
            Some(control_name_ref)
        } else {
            bag.get("control_id")
                .and_then(Value::as_str)
                .and_then(|cid| control_ids.get(cid).cloned())
        };
        let ref_s = ref_str?;
        let reg = registry?;
        let (ns, tmpl) = ref_s.strip_prefix('@').unwrap_or(&ref_s).split_once('.')?;
        let mut vars = env_vars.clone();
        for (k, v) in &factory_vars {
            vars.insert(k.clone(), v.clone());
        }
        for (k, v) in bag {
            if k.starts_with('$') {
                vars.insert(k.clone(), v.clone());
            }
        }
        let name = if inst_name.is_empty() {
            tmpl.to_string()
        } else {
            inst_name.clone()
        };
        let resolved = reg.instantiate_template(ns, tmpl, &name, &vars).ok()??;
        Some(tree.attach_resolved_control(target_parent, &resolved))
    }?;

    // If `insert_location == "front"`, move newly attached child to index 0
    if insert_front {
        if let Some(p) = tree.get_mut(target_parent) {
            if let Some(pos) = p.children.iter().position(|&c| c == created) {
                p.children.remove(pos);
                p.children.insert(0, created);
            }
        }
    }

    // Propagate property bag across created subtree (`0x6fc63d4`)
    let sub = tree.dfs_preorder(created);
    for id in sub {
        if let Some(n) = tree.get_mut(id) {
            for (k, v) in bag {
                n.property_bag.insert(k.clone(), v.clone());
            }
        }
    }

    // Track in `created_controls` and prune `max_children_size` (`sub_6FCEA68`)
    if let Some(f) = tree.get_mut(factory_id).and_then(|c| c.factory.as_mut()) {
        f.created_controls.push(created);
    }
    if max_children > 0 {
        loop {
            let len = tree
                .get(target_parent)
                .map(|p| p.children.len())
                .unwrap_or(0);
            if len <= max_children as usize {
                break;
            }
            let victim = if insert_front {
                tree.get(target_parent).and_then(|p| p.children.last().copied())
            } else {
                tree.get(target_parent).and_then(|p| p.children.first().copied())
            };
            if let Some(v) = victim {
                tree.remove_subtree(v);
            } else {
                break;
            }
        }
    }

    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT | VisualTree::DIRTY_FACTORY_RESET);
    Some(created)
}

/// Destroy all factory-created controls matching `name` (`0x6fce78c`).
pub fn factory_destroy_control(tree: &mut VisualTree, factory_id: ControlId, name: &str) {
    let created = tree
        .get(factory_id)
        .and_then(|c| c.factory.as_ref())
        .map(|f| f.created_controls.clone())
        .unwrap_or_default();
    let mut kept = Vec::new();
    for id in created {
        let matches = tree.get(id).is_some_and(|c| c.name == name);
        if matches {
            tree.remove_subtree(id);
        } else if tree.get(id).is_some() {
            kept.push(id);
        }
    }
    if let Some(f) = tree.get_mut(factory_id).and_then(|c| c.factory.as_mut()) {
        f.created_controls = kept;
    }
    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
}

/// Destroy all factory-created controls (`0x6fcedec`).
pub fn factory_destroy_all_controls(tree: &mut VisualTree, factory_id: ControlId) {
    let created = tree
        .get_mut(factory_id)
        .and_then(|c| c.factory.as_mut())
        .map(|f| std::mem::take(&mut f.created_controls))
        .unwrap_or_default();
    for id in created {
        tree.remove_subtree(id);
    }
    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
}
