//! Exact Bedrock NetEase 3.11 `UIAnimationController`, all 32 easing curves (`0..=31`),
//! all 9 `UIAnimation` subclasses (`0..=8`), NetEase custom property animations,
//! `SoundComponent`, and deterministic `SoundEventRecorder` (`spec_03`).

use std::sync::OnceLock;

use indexmap::IndexMap;
use mcui_json::UiRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::control::{fnv1a_32, ControlId, VisualTree};
use crate::layout::{parse_layout_pair, LayoutAxisExpr, LayoutAxisMode, LayoutAxisPair, Orientation};
use crate::widgets::EngineEvent;

/// Exact Bedrock fixed animation timestep: `1.0f / 60.0f` (`0x3C888889`).
pub const FIXED_ANIM_STEP_SEC: f32 = f32::from_bits(0x3C88_8889);
/// Exact nanosecond equivalent of `FIXED_ANIM_STEP_SEC` (`16_666_667` ns).
pub const FIXED_ANIM_STEP_NS: i64 = 16_666_667;
/// Maximum sub-steps per frame (`5 * FIXED_ANIM_STEP_NS`, `0x74a500c`).
pub const MAX_SUBSTEPS_PER_FRAME: i64 = 5;

/// 65536-entry sine LUT matching Bedrock `flt_14FC5134` (`spec_03` §3.1).
fn sin_lut_table() -> &'static [f32; 65536] {
    static LUT: OnceLock<Box<[f32; 65536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = vec![0.0_f32; 65536].into_boxed_slice();
        let two_pi = std::f64::consts::TAU;
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = ((i as f64) * two_pi / 65536.0_f64).sin() as f32;
        }
        table.try_into().expect("65536 len")
    })
}

const SIN_LUT_SCALE: f32 = f32::from_bits(0x4622_F983); // 65536.0 / (2*PI) = 10430.3779296875f

#[inline]
pub fn sin_lut(rad: f32) -> f32 {
    let idx = ((rad * SIN_LUT_SCALE) as i32 as u16) as usize;
    sin_lut_table()[idx]
}

#[inline]
pub fn cos_lut(rad: f32) -> f32 {
    let idx = (((rad * SIN_LUT_SCALE) + 16384.0_f32) as i32 as u16) as usize;
    sin_lut_table()[idx]
}

/// All 32 Bedrock easing curves (`0..=31`, `sub_13A16538` / `0x14701528`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum EasingType {
    #[default]
    Linear = 0,
    Spring = 1,
    InQuad = 2,
    OutQuad = 3,
    InOutQuad = 4,
    InCubic = 5,
    OutCubic = 6,
    InOutCubic = 7,
    InQuart = 8,
    OutQuart = 9,
    InOutQuart = 10,
    InQuint = 11,
    OutQuint = 12,
    InOutQuint = 13,
    InSine = 14,
    OutSine = 15,
    InOutSine = 16,
    InExpo = 17,
    OutExpo = 18,
    InOutExpo = 19,
    InCirc = 20,
    OutCirc = 21,
    InOutCirc = 22,
    InBounce = 23,
    OutBounce = 24,
    InOutBounce = 25,
    InBack = 26,
    OutBack = 27,
    InOutBack = 28,
    InElastic = 29,
    OutElastic = 30,
    InOutElastic = 31,
}

impl EasingType {
    pub const ALL: [Self; 32] = [
        Self::Linear,
        Self::Spring,
        Self::InQuad,
        Self::OutQuad,
        Self::InOutQuad,
        Self::InCubic,
        Self::OutCubic,
        Self::InOutCubic,
        Self::InQuart,
        Self::OutQuart,
        Self::InOutQuart,
        Self::InQuint,
        Self::OutQuint,
        Self::InOutQuint,
        Self::InSine,
        Self::OutSine,
        Self::InOutSine,
        Self::InExpo,
        Self::OutExpo,
        Self::InOutExpo,
        Self::InCirc,
        Self::OutCirc,
        Self::InOutCirc,
        Self::InBounce,
        Self::OutBounce,
        Self::InOutBounce,
        Self::InBack,
        Self::OutBack,
        Self::InOutBack,
        Self::InElastic,
        Self::OutElastic,
        Self::InOutElastic,
    ];

    /// Case-insensitive parser matching `sub_13A16538` (unknown falls back to `Linear`).
    pub fn from_str_name(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "linear" => Self::Linear,
            "spring" => Self::Spring,
            "in_quad" => Self::InQuad,
            "out_quad" => Self::OutQuad,
            "in_out_quad" => Self::InOutQuad,
            "in_cubic" => Self::InCubic,
            "out_cubic" => Self::OutCubic,
            "in_out_cubic" => Self::InOutCubic,
            "in_quart" => Self::InQuart,
            "out_quart" => Self::OutQuart,
            "in_out_quart" => Self::InOutQuart,
            "in_quint" => Self::InQuint,
            "out_quint" => Self::OutQuint,
            "in_out_quint" => Self::InOutQuint,
            "in_sine" => Self::InSine,
            "out_sine" => Self::OutSine,
            "in_out_sine" => Self::InOutSine,
            "in_expo" => Self::InExpo,
            "out_expo" => Self::OutExpo,
            "in_out_expo" => Self::InOutExpo,
            "in_circ" => Self::InCirc,
            "out_circ" => Self::OutCirc,
            "in_out_circ" => Self::InOutCirc,
            "in_bounce" => Self::InBounce,
            "out_bounce" => Self::OutBounce,
            "in_out_bounce" => Self::InOutBounce,
            "in_back" => Self::InBack,
            "out_back" => Self::OutBack,
            "in_out_back" => Self::InOutBack,
            "in_elastic" => Self::InElastic,
            "out_elastic" => Self::OutElastic,
            "in_out_elastic" => Self::InOutElastic,
            _ => Self::Linear,
        }
    }
}

#[inline]
fn bounce_out_unit(x: f32) -> f32 {
    if x < 0.36363637_f32 {
        7.5625_f32 * x * x
    } else if x < 0.72727275_f32 {
        let u = x - 0.54545456_f32;
        7.5625_f32 * u * u + 0.75_f32
    } else if x < 0.90909094_f32 {
        let u = x - 0.8181818_f32;
        7.5625_f32 * u * u + 0.9375_f32
    } else {
        let u = x - 0.95454544_f32;
        7.5625_f32 * u * u + 0.984375_f32
    }
}

/// Evaluate any of the 32 exact Bedrock easing curves (`spec_03` §3.2).
pub fn eval_easing(easing: EasingType, a1: f32, a2: f32, t: f32) -> f32 {
    let d = a2 - a1;
    match easing {
        EasingType::Linear => a1 + d * t,
        EasingType::Spring => {
            let u = t.clamp(0.0_f32, 1.0_f32);
            let angle = (u * 3.1415927_f32) * (2.5_f32 * u * u * u + 0.2_f32);
            a1 + ((1.0_f32 - u) * 1.2_f32 + 1.0_f32)
                * d
                * (u + sin_lut(angle) * (1.0_f32 - u).powf(2.2_f32))
        }
        EasingType::InQuad => a1 + d * t * t,
        EasingType::OutQuad => a1 + (a1 - a2) * t * (t - 2.0_f32),
        EasingType::InOutQuad => {
            let u = 2.0_f32 * t;
            if u < 1.0_f32 {
                a1 + 0.5_f32 * d * u * u
            } else {
                a1 - 0.5_f32 * d * ((u - 1.0_f32) * (u - 3.0_f32) - 1.0_f32)
            }
        }
        EasingType::InCubic => a1 + d * t * t * t,
        EasingType::OutCubic => {
            let u = t - 1.0_f32;
            a1 + d * (u * u * u + 1.0_f32)
        }
        EasingType::InOutCubic => {
            let u = 2.0_f32 * t;
            if u < 1.0_f32 {
                a1 + 0.5_f32 * d * u * u * u
            } else {
                let w = u - 2.0_f32;
                a1 + 0.5_f32 * d * (w * w * w + 2.0_f32)
            }
        }
        EasingType::InQuart => a1 + d * t * t * t * t,
        EasingType::OutQuart => {
            let u = t - 1.0_f32;
            a1 + (a1 - a2) * (u * u * u * u - 1.0_f32)
        }
        EasingType::InOutQuart => {
            let u = 2.0_f32 * t;
            if u < 1.0_f32 {
                a1 + 0.5_f32 * d * u * u * u * u
            } else {
                let w = u - 2.0_f32;
                a1 - 0.5_f32 * d * (w * w * w * w - 2.0_f32)
            }
        }
        EasingType::InQuint => a1 + d * t * t * t * t * t,
        EasingType::OutQuint => {
            let u = t - 1.0_f32;
            a1 + d * (u * u * u * u * u + 1.0_f32)
        }
        EasingType::InOutQuint => {
            let u = 2.0_f32 * t;
            if u < 1.0_f32 {
                a1 + 0.5_f32 * d * u * u * u * u * u
            } else {
                let w = u - 2.0_f32;
                a1 + 0.5_f32 * d * (w * w * w * w * w + 2.0_f32)
            }
        }
        EasingType::InSine => a2 + (a1 - a2) * cos_lut(t * 1.5707964_f32),
        EasingType::OutSine => a1 + d * sin_lut(t * 1.5707964_f32),
        EasingType::InOutSine => {
            a1 + (a1 - a2) * 0.5_f32 * (cos_lut(t * 3.1415927_f32) - 1.0_f32)
        }
        EasingType::InExpo => a1 + d * (10.0_f32 * (t - 1.0_f32)).exp2(),
        EasingType::OutExpo => a1 + d * (1.0_f32 - (-10.0_f32 * t).exp2()),
        EasingType::InOutExpo => {
            if 2.0_f32 * t < 1.0_f32 {
                a1 + 0.5_f32 * d * (20.0_f32 * t - 10.0_f32).exp2()
            } else {
                a1 + 0.5_f32 * d * (2.0_f32 - (-20.0_f32 * t + 10.0_f32).exp2())
            }
        }
        EasingType::InCirc => a1 + (a1 - a2) * ((1.0_f32 - t * t).max(0.0).sqrt() - 1.0_f32),
        EasingType::OutCirc => {
            let u = t - 1.0_f32;
            a1 + d * (1.0_f32 - u * u).max(0.0).sqrt()
        }
        EasingType::InOutCirc => {
            let u = 2.0_f32 * t;
            if u < 1.0_f32 {
                a1 - 0.5_f32 * d * ((1.0_f32 - u * u).max(0.0).sqrt() - 1.0_f32)
            } else {
                let w = u - 2.0_f32;
                a1 + 0.5_f32 * d * ((1.0_f32 - w * w).max(0.0).sqrt() + 1.0_f32)
            }
        }
        EasingType::InBounce => a2 + (a1 - a2) * bounce_out_unit(1.0_f32 - t),
        EasingType::OutBounce => a1 + d * bounce_out_unit(t),
        EasingType::InOutBounce => {
            if t < 0.5_f32 {
                a1 + 0.5_f32 * d * (1.0_f32 - bounce_out_unit(1.0_f32 - 2.0_f32 * t))
            } else {
                a1 + 0.5_f32 * d * (1.0_f32 + bounce_out_unit(2.0_f32 * t - 1.0_f32))
            }
        }
        EasingType::InBack => a1 + d * t * t * (2.70158_f32 * t - 1.70158_f32),
        EasingType::OutBack => {
            let u = t - 1.0_f32;
            a1 + d * (u * u * (2.70158_f32 * u + 1.70158_f32) + 1.0_f32)
        }
        EasingType::InOutBack => {
            let u = 2.0_f32 * t;
            if u < 1.0_f32 {
                a1 + 0.5_f32 * d * u * u * (7.189819_f32 * t - 2.5949094_f32)
            } else {
                let w = u - 2.0_f32;
                a1 + 0.5_f32 * d * (w * w * (3.5949094_f32 * w + 2.5949094_f32) + 2.0_f32)
            }
        }
        EasingType::InElastic => {
            if t == 0.0_f32 {
                a1
            } else if t == 1.0_f32 {
                a2
            } else {
                let angle =
                    t * f32::from_bits(0x41A7_8D36) + f32::from_bits(0xC1B4_1E34);
                a1 + (a1 - a2) * (10.0_f32 * t - 10.0_f32).exp2() * sin_lut(angle)
            }
        }
        EasingType::OutElastic => {
            if t == 0.0_f32 {
                a1
            } else if t == 1.0_f32 {
                a2
            } else {
                let angle =
                    t * f32::from_bits(0x41A7_8D36) + f32::from_bits(0xBFC9_0FDC);
                a2 + d * (-10.0_f32 * t).exp2() * sin_lut(angle)
            }
        }
        EasingType::InOutElastic => {
            if t == 0.0_f32 {
                a1
            } else if 2.0_f32 * t == 2.0_f32 {
                a2
            } else {
                let angle =
                    t * f32::from_bits(0x4227_8D36) + f32::from_bits(0xC1B4_1E34);
                if 2.0_f32 * t < 1.0_f32 {
                    a1 - 0.5_f32 * d * (20.0_f32 * t - 10.0_f32).exp2() * sin_lut(angle)
                } else {
                    a2 + 0.5_f32 * d * (-20.0_f32 * t + 10.0_f32).exp2() * sin_lut(angle)
                }
            }
        }
    }
}

/// All 9 Bedrock `UIAnimation` subclass types (`0..=8`, `0x7010ff0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum AnimType {
    Alpha = 0,
    Clip = 1,
    Color = 2,
    FlipBook = 3,
    AsepriteFlipBook = 4,
    Offset = 5,
    Size = 6,
    Uv = 7,
    Wait = 8,
}

impl AnimType {
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s {
            "alpha" => Some(Self::Alpha),
            "clip" => Some(Self::Clip),
            "color" => Some(Self::Color),
            "flip_book" => Some(Self::FlipBook),
            "aseprite_flip_book" => Some(Self::AsepriteFlipBook),
            "offset" => Some(Self::Offset),
            "size" => Some(Self::Size),
            "uv" => Some(Self::Uv),
            "wait" => Some(Self::Wait),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Clip => "clip",
            Self::Color => "color",
            Self::FlipBook => "flip_book",
            Self::AsepriteFlipBook => "aseprite_flip_book",
            Self::Offset => "offset",
            Self::Size => "size",
            Self::Uv => "uv",
            Self::Wait => "wait",
        }
    }
}

/// Subclass payload for all 9 `UIAnimation` types (`spec_03` §2.4).
#[derive(Debug, Clone)]
pub enum AnimPayload {
    Alpha {
        from: f32,
        to: f32,
        scale_from_starting_alpha: bool,
        start_scale: f32,
    },
    Clip {
        from: f32,
        to: f32,
    },
    Color {
        from: [f32; 4],
        to: [f32; 4],
    },
    FlipBook {
        frame_timer: f32,
        curr_frame: f32,
        fps: f32,
        frame_count: i32,
        reversed: bool,
        reversible: bool,
        orientation: Orientation,
        looping: bool,
        more_row: bool,
        loop_flag: bool,
        flipbook_end_event_enabled: bool,
    },
    AsepriteFlipBook {
        timer: f32,
        /// `(duration_ms, uv_x, uv_y)` frames if loaded from Aseprite JSON.
        frames: Vec<(u32, f32, f32)>,
    },
    LayoutPair {
        is_size: bool,
        from: LayoutAxisPair,
        to: LayoutAxisPair,
    },
    Uv {
        from: [f32; 2],
        to: [f32; 2],
    },
    Wait,
}

/// Runtime instance of a `UIAnimation` clip (`spec_03` §2.3).
#[derive(Debug, Clone)]
pub struct UiAnimation {
    pub anim_type: AnimType,
    pub anim_name: String,
    pub property_name: String,
    pub elapsed: f32,
    pub duration: f32,
    pub easing: EasingType,
    /// `0` = playing, `1` = paused / waiting `play_event`, `2` = waiting rendered.
    pub play_state: i32,
    pub play_event: Option<String>,
    pub end_event: Option<String>,
    pub reset_event: Option<String>,
    pub next_name: String,
    pub destroy_at_end: String,
    pub resettable: bool,
    pub wait_until_rendered_to_play: bool,
    pub has_rendered: bool,
    pub payload: AnimPayload,
    pub next_anim: Option<Box<UiAnimation>>,
    /// Active inside `mActiveAnimations` (true while scheduled for ticking).
    pub is_active: bool,
}

fn harmonize_axis_pair(from: &mut LayoutAxisPair, to: &mut LayoutAxisPair) {
    harmonize_axis(&mut from.x, &mut to.x);
    harmonize_axis(&mut from.y, &mut to.y);
}

fn harmonize_axis(from: &mut LayoutAxisExpr, to: &mut LayoutAxisExpr) {
    if from.mode == LayoutAxisMode::Default && to.mode == LayoutAxisMode::Default {
        return;
    }
    from.mode = LayoutAxisMode::Custom;
    to.mode = LayoutAxisMode::Custom;
    let mut types = Vec::new();
    for t in from.terms.iter().chain(to.terms.iter()) {
        if !types.contains(&t.term_type) {
            types.push(t.term_type);
        }
    }
    let rebuild = |expr: &mut LayoutAxisExpr| {
        let mut new_terms = Vec::with_capacity(types.len());
        for &tt in &types {
            let sum: f32 = expr
                .terms
                .iter()
                .filter(|t| t.term_type == tt)
                .map(|t| t.signed_value())
                .sum();
            new_terms.push(crate::layout::LayoutExprTerm {
                term_type: tt,
                value: sum.abs(),
                subtract: sum < 0.0,
            });
        }
        expr.terms = new_terms;
    };
    rebuild(from);
    rebuild(to);
}

fn ease_layout_pair(
    from: &LayoutAxisPair,
    to: &LayoutAxisPair,
    easing: EasingType,
    t: f32,
) -> LayoutAxisPair {
    let ease_axis = |fa: &LayoutAxisExpr, ta: &LayoutAxisExpr| -> LayoutAxisExpr {
        let len = fa.terms.len().min(ta.terms.len());
        let mut terms = Vec::with_capacity(len);
        for i in 0..len {
            let v = eval_easing(easing, fa.terms[i].signed_value(), ta.terms[i].signed_value(), t);
            terms.push(crate::layout::LayoutExprTerm {
                term_type: fa.terms[i].term_type,
                value: v.abs(),
                subtract: v < 0.0,
            });
        }
        LayoutAxisExpr {
            mode: if terms.is_empty() {
                LayoutAxisMode::Default
            } else {
                LayoutAxisMode::Custom
            },
            terms,
        }
    };
    LayoutAxisPair {
        x: ease_axis(&from.x, &to.x),
        y: ease_axis(&from.y, &to.y),
    }
}

fn parse_color4(v: Option<&Value>, default: [f32; 4]) -> [f32; 4] {
    let Some(arr) = v.and_then(Value::as_array) else {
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

fn parse_vec2(v: Option<&Value>, default: [f32; 2]) -> [f32; 2] {
    let Some(arr) = v.and_then(Value::as_array) else {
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

impl UiAnimation {
    /// Parse a `UIAnimation` from a resolved property map (following `next` chain up to depth 16).
    pub fn from_props(
        anim_name: &str,
        props: &IndexMap<String, Value>,
        owner_alpha: f32,
        registry: Option<&UiRegistry>,
        default_ns: &str,
        env_vars: &IndexMap<String, Value>,
        depth: usize,
    ) -> Option<Self> {
        let anim_type = props
            .get("anim_type")
            .and_then(Value::as_str)
            .and_then(AnimType::from_str_name)?;

        let duration = props
            .get("duration")
            .and_then(Value::as_f64)
            .unwrap_or(1.0) as f32;
        let easing = props
            .get("easing")
            .and_then(Value::as_str)
            .map(EasingType::from_str_name)
            .unwrap_or(EasingType::Linear);
        let play_event = props
            .get("play_event")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let end_event = props
            .get("end_event")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let reset_event = props
            .get("reset_event")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let next_name = props
            .get("next")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let destroy_at_end = props
            .get("destroy_at_end")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let resettable = props
            .get("resettable")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let wait_until_rendered = props
            .get("wait_until_rendered_to_play")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let play_state = if play_event.is_some() {
            1
        } else if wait_until_rendered {
            2
        } else {
            0
        };

        let payload = match anim_type {
            AnimType::Alpha => {
                let from = props.get("from").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let to = props.get("to").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let scale_from_start = props
                    .get("scale_from_starting_alpha")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                AnimPayload::Alpha {
                    from,
                    to,
                    scale_from_starting_alpha: scale_from_start,
                    start_scale: if scale_from_start { owner_alpha } else { 1.0 },
                }
            }
            AnimType::Clip => AnimPayload::Clip {
                from: props.get("from").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                to: props.get("to").and_then(Value::as_f64).unwrap_or(1.0) as f32,
            },
            AnimType::Color => AnimPayload::Color {
                from: parse_color4(props.get("from"), [1.0, 1.0, 1.0, 1.0]),
                to: parse_color4(props.get("to"), [1.0, 1.0, 1.0, 1.0]),
            },
            AnimType::FlipBook => AnimPayload::FlipBook {
                frame_timer: 0.0,
                curr_frame: props
                    .get("initial_frame")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32,
                fps: props.get("fps").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                frame_count: props
                    .get("frame_count")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    .max(1) as i32,
                reversed: props
                    .get("reversed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reversible: props
                    .get("reversible")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                orientation: props
                    .get("orientation")
                    .and_then(Value::as_str)
                    .map(|s| Orientation::from_str_name(s, Orientation::Vertical))
                    .unwrap_or(Orientation::Vertical),
                looping: props
                    .get("looping")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                more_row: props
                    .get("more_row")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                loop_flag: props
                    .get("loop")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                flipbook_end_event_enabled: false,
            },
            AnimType::AsepriteFlipBook => AnimPayload::AsepriteFlipBook {
                timer: 0.0,
                frames: Vec::new(),
            },
            AnimType::Offset | AnimType::Size => {
                let mut from = parse_layout_pair(props.get("from")).unwrap_or_default();
                let mut to = parse_layout_pair(props.get("to")).unwrap_or_default();
                harmonize_axis_pair(&mut from, &mut to);
                AnimPayload::LayoutPair {
                    is_size: anim_type == AnimType::Size,
                    from,
                    to,
                }
            }
            AnimType::Uv => AnimPayload::Uv {
                from: parse_vec2(props.get("from"), [0.0, 0.0]),
                to: parse_vec2(props.get("to"), [0.0, 0.0]),
            },
            AnimType::Wait => AnimPayload::Wait,
        };

        // Resolve `next` chain if non-empty & non-self-recursive
        let next_anim = if !next_name.is_empty() && depth < 16 {
            let trimmed = next_name.strip_prefix('@').unwrap_or(&next_name);
            let (ns, tmpl) = if let Some((n, t)) = trimmed.split_once('.') {
                (n, t)
            } else {
                (default_ns, trimmed)
            };
            if tmpl == anim_name && ns == default_ns {
                None
            } else if let Some(reg) = registry {
                reg.resolve_template_object(ns, tmpl, env_vars)
                    .ok()
                    .and_then(|next_props| {
                        Self::from_props(
                            tmpl,
                            &next_props,
                            owner_alpha,
                            Some(reg),
                            ns,
                            env_vars,
                            depth + 1,
                        )
                    })
                    .map(Box::new)
            } else {
                None
            }
        } else {
            None
        };

        Some(Self {
            anim_type,
            anim_name: anim_name.to_string(),
            property_name: anim_type.as_str().to_string(),
            elapsed: 0.0,
            duration,
            easing,
            play_state,
            play_event,
            end_event,
            reset_event,
            next_name,
            destroy_at_end,
            resettable,
            wait_until_rendered_to_play: wait_until_rendered,
            has_rendered: false,
            payload,
            next_anim,
            is_active: true,
        })
    }

    /// Tick this animation clip by `dt` seconds. Returns `(still_running, mutated_layout)`.
    pub fn tick(&mut self, tree: &mut VisualTree, ctrl_id: ControlId, dt: f32) -> (bool, bool) {
        match &mut self.payload {
            AnimPayload::Alpha {
                from,
                to,
                start_scale,
                ..
            } => {
                self.elapsed += dt;
                let dur = self.duration.max(0.01_f32);
                let t = (self.elapsed / dur).clamp(0.0_f32, 1.0_f32);
                let val = *start_scale * eval_easing(self.easing, *from, *to, t);
                if let Some(c) = tree.get_mut(ctrl_id) {
                    c.alpha = val;
                }
                (t < 1.0_f32, false)
            }
            AnimPayload::Clip { from, to } => {
                if tree.get(ctrl_id).and_then(|c| c.sprite.as_ref()).is_none() {
                    return (false, false);
                }
                self.elapsed += dt;
                let dur = self.duration.max(0.01_f32);
                let t = (self.elapsed / dur).clamp(0.0_f32, 1.0_f32);
                let val = eval_easing(self.easing, *from, *to, t);
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.clip_ratio = val;
                }
                (t < 1.0_f32, false)
            }
            AnimPayload::Color { from, to } => {
                if tree.get(ctrl_id).and_then(|c| c.sprite.as_ref()).is_none() {
                    return (false, false);
                }
                self.elapsed += dt;
                let dur = self.duration.max(0.01_f32);
                let t = (self.elapsed / dur).clamp(0.0_f32, 1.0_f32);
                let c = [
                    eval_easing(self.easing, from[0], to[0], t),
                    eval_easing(self.easing, from[1], to[1], t),
                    eval_easing(self.easing, from[2], to[2], t),
                    eval_easing(self.easing, from[3], to[3], t),
                ];
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|n| n.sprite.as_mut()) {
                    sp.color = c;
                }
                (t < 1.0_f32, false)
            }
            AnimPayload::FlipBook {
                frame_timer,
                curr_frame,
                fps,
                frame_count,
                reversed,
                reversible,
                orientation,
                looping,
                more_row,
                loop_flag,
                ..
            } => {
                let tex_dims = match tree.get(ctrl_id).and_then(|c| c.sprite.as_ref()) {
                    Some(sp) => sp.loaded_tex_dims,
                    None => return (false, false),
                };
                if *curr_frame + 1.0_f32 >= (*frame_count as f32) && !*looping {
                    if self.resettable {
                        self.play_state = 1;
                        return (true, false);
                    }
                    return (false, false);
                }
                let interval = 1.0_f32 / fps.max(0.1_f32);
                *frame_timer += dt;
                // Single `if` (NOT `while`, max 1 frame/substep per `0x6f5bef4`!)
                if *frame_timer >= interval {
                    *frame_timer -= interval;
                    *curr_frame += 1.0_f32;
                }
                if *curr_frame >= (*frame_count as f32) {
                    *curr_frame = 0.0_f32;
                    if *reversible {
                        *reversed = !*reversed;
                    }
                    if !*loop_flag {
                        tree.set_visible(ctrl_id, false);
                    }
                }
                let (tw, th) = (tex_dims[0] as f32, tex_dims[1] as f32);
                if tw > 0.0 && th > 0.0 && *frame_count >= 1 {
                    let idx = if *reversed {
                        (*frame_count as f32) - 1.0_f32 - *curr_frame
                    } else {
                        *curr_frame
                    };
                    let step = if *orientation != Orientation::Horizontal {
                        th / (*frame_count as f32)
                    } else {
                        tw / (*frame_count as f32)
                    };
                    let off = idx * step;
                    let uv = if *more_row {
                        [0.0_f32, off * th / tw]
                    } else if *orientation != Orientation::Horizontal {
                        [0.0_f32, off]
                    } else {
                        [off, 0.0_f32]
                    };
                    if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                        sp.uv = Some(uv);
                    }
                }
                (true, false)
            }
            AnimPayload::AsepriteFlipBook { timer, frames } => {
                if tree.get(ctrl_id).and_then(|c| c.sprite.as_ref()).is_none() {
                    return (false, false);
                }
                *timer += dt;
                if !frames.is_empty() {
                    let total_ms: u32 = frames.iter().map(|f| f.0.max(1)).sum();
                    if total_ms > 0 {
                        let ms = ((*timer * 1000.0_f32) as u32) % total_ms;
                        let mut acc = 0u32;
                        for &(dur_ms, u, v) in frames.iter() {
                            acc += dur_ms.max(1);
                            if ms < acc {
                                if let Some(sp) =
                                    tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut())
                                {
                                    sp.uv = Some([u, v]);
                                }
                                break;
                            }
                        }
                    }
                }
                (true, false)
            }
            AnimPayload::LayoutPair { is_size, from, to } => {
                if tree.get(ctrl_id).and_then(|c| c.layout.as_ref()).is_none() {
                    return (false, false);
                }
                self.elapsed += dt;
                let dur = self.duration.max(0.01_f32);
                let t = (self.elapsed / dur).clamp(0.0_f32, 1.0_f32);
                let current = ease_layout_pair(from, to, self.easing, t);
                if let Some(l) = tree.get_mut(ctrl_id).and_then(|c| c.layout.as_mut()) {
                    if *is_size {
                        l.size = current;
                    } else {
                        l.offset = current;
                    }
                }
                tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                (t < 1.0_f32, true)
            }
            AnimPayload::Uv { from, to } => {
                if tree.get(ctrl_id).and_then(|c| c.sprite.as_ref()).is_none() {
                    return (false, false);
                }
                self.elapsed += dt;
                let dur = self.duration.max(0.01_f32);
                let t = (self.elapsed / dur).clamp(0.0_f32, 1.0_f32);
                let uv = [
                    eval_easing(self.easing, from[0], to[0], t),
                    eval_easing(self.easing, from[1], to[1], t),
                ];
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.uv = Some(uv);
                }
                (t < 1.0_f32, false)
            }
            AnimPayload::Wait => {
                self.elapsed += dt;
                let scaler = tree
                    .get(ctrl_id)
                    .and_then(|c| c.property_bag.get("wait_duration_scaler"))
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32;
                let dur = (self.duration * scaler).max(0.01_f32);
                let t = (self.elapsed / dur).clamp(0.0_f32, 1.0_f32);
                (t < 1.0_f32, false)
            }
        }
    }

    /// Reset animation state matching `spec_03` §2.3 & §2.4 (including verified quirks!).
    pub fn reset(&mut self, tree: &mut VisualTree, ctrl_id: ControlId) {
        self.play_state = if self.play_event.is_some() {
            1
        } else if self.wait_until_rendered_to_play {
            if self.has_rendered {
                0
            } else {
                2
            }
        } else {
            0
        };
        self.elapsed = 0.0;
        self.is_active = true;

        match &mut self.payload {
            AnimPayload::Alpha { from, .. } => {
                // Quirk (`0x6f5b4e4`): writes `from` directly, ignoring `start_scale`!
                if let Some(c) = tree.get_mut(ctrl_id) {
                    c.alpha = *from;
                }
            }
            AnimPayload::Clip { from, .. } => {
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.clip_ratio = *from;
                }
            }
            AnimPayload::Color { from, .. } => {
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.color = *from;
                }
            }
            AnimPayload::FlipBook {
                frame_timer,
                curr_frame,
                ..
            } => {
                // Quirk (`0x6f5c290`): zeros frame_timer & curr_frame (ignores initial_frame)
                *frame_timer = 0.0;
                *curr_frame = 0.0;
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.uv = Some([0.0, 0.0]);
                }
            }
            AnimPayload::AsepriteFlipBook { .. } => {
                // Quirk (`0x6f5c6c8`): resets UV to (0,0) but does NOT zero `timer`!
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.uv = Some([0.0, 0.0]);
                }
            }
            AnimPayload::LayoutPair { is_size, from, .. } => {
                if let Some(l) = tree.get_mut(ctrl_id).and_then(|c| c.layout.as_mut()) {
                    if *is_size {
                        l.size = from.clone();
                    } else {
                        l.offset = from.clone();
                    }
                }
                tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
            }
            AnimPayload::Uv { from, .. } => {
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.uv = Some(*from);
                }
            }
            AnimPayload::Wait => {}
        }
    }
}

/// Attached `AnimationComponent` (`spec_03` §2.1).
#[derive(Debug, Clone, Default)]
pub struct AnimationComponent {
    pub animations: Vec<UiAnimation>,
    pub reset_event: Option<String>,
}

impl AnimationComponent {
    /// Play animation matching `name_or_prop` (or `"all"`).
    ///
    /// Preserves verified NetEase quirk (`spec_03` §4.3): does NOT reset `elapsed`!
    pub fn play(&mut self, name_or_prop: &str) -> bool {
        let mut matched = false;
        for anim in &mut self.animations {
            if name_or_prop == "all"
                || anim.anim_name == name_or_prop
                || anim.property_name == name_or_prop
            {
                anim.play_state = 0;
                anim.is_active = true;
                matched = true;
            }
        }
        matched
    }

    /// Pause animation matching `name_or_prop` (or `"all"`), keeping `elapsed`.
    pub fn pause(&mut self, name_or_prop: &str) -> bool {
        let mut matched = false;
        for anim in &mut self.animations {
            if name_or_prop == "all"
                || anim.anim_name == name_or_prop
                || anim.property_name == name_or_prop
            {
                anim.play_state = 1;
                matched = true;
            }
        }
        matched
    }

    /// Stop animation matching `name_or_prop` (or `"all"`): sets `play_state = 1`,
    /// resets `elapsed = 0.0`, and snaps to `from` via `tick(0.0)` if `resettable` (`0x6f5eaac`).
    pub fn stop(
        tree: &mut VisualTree,
        ctrl_id: ControlId,
        name_or_prop: &str,
    ) -> bool {
        let mut anims = match tree
            .get_mut(ctrl_id)
            .and_then(|c| c.animation.as_mut())
            .map(|ac| std::mem::take(&mut ac.animations))
        {
            Some(a) => a,
            None => return false,
        };
        let mut matched = false;
        for anim in &mut anims {
            if name_or_prop == "all"
                || anim.anim_name == name_or_prop
                || anim.property_name == name_or_prop
            {
                anim.play_state = 1;
                anim.elapsed = 0.0;
                if anim.resettable {
                    let _ = anim.tick(tree, ctrl_id, 0.0);
                }
                matched = true;
            }
        }
        if let Some(ac) = tree.get_mut(ctrl_id).and_then(|c| c.animation.as_mut()) {
            ac.animations = anims;
        }
        matched
    }

    /// Remove animation(s) matching `name_or_prop` (or `"all"`).
    pub fn remove(&mut self, name_or_prop: &str) -> bool {
        let before = self.animations.len();
        if name_or_prop == "all" {
            self.animations.clear();
        } else {
            self.animations.retain(|a| {
                a.anim_name != name_or_prop && a.property_name != name_or_prop
            });
        }
        self.animations.len() != before
    }

    /// Reset all resettable animations on control (`reset_animation`, `0x98d4ec0`).
    pub fn reset_all(tree: &mut VisualTree, ctrl_id: ControlId) {
        let mut anims = match tree
            .get_mut(ctrl_id)
            .and_then(|c| c.animation.as_mut())
            .map(|ac| std::mem::take(&mut ac.animations))
        {
            Some(a) => a,
            None => return,
        };
        for anim in &mut anims {
            if anim.resettable {
                anim.reset(tree, ctrl_id);
            }
        }
        if let Some(ac) = tree.get_mut(ctrl_id).and_then(|c| c.animation.as_mut()) {
            ac.animations = anims;
        }
    }

    /// Trigger named `play_event` / `reset_event` on all animations across a tree.
    pub fn dispatch_anim_event(tree: &mut VisualTree, event_name: &str) {
        let order = tree.anim_controls_cached();
        if order.is_empty() {
            return;
        }
        for id in order {
            let mut anims = match tree
                .get_mut(id)
                .and_then(|c| c.animation.as_mut())
                .map(|ac| std::mem::take(&mut ac.animations))
            {
                Some(a) => a,
                None => continue,
            };
            for anim in &mut anims {
                if anim.reset_event.as_deref() == Some(event_name) && anim.resettable {
                    anim.reset(tree, id);
                }
                if anim.play_event.as_deref() == Some(event_name) {
                    anim.play_state = 0;
                    anim.is_active = true;
                }
            }
            if let Some(ac) = tree.get_mut(id).and_then(|c| c.animation.as_mut()) {
                ac.animations = anims;
            }
        }
    }
}

/// Per-screen fixed-timestep animation clock (`ScreenView::update`, `0x74a4f6c`).
#[derive(Debug, Clone, Default)]
pub struct UIAnimationController {
    pub accum_ns: i64,
}

impl UIAnimationController {
    /// Advance all fixed-timestep `AnimationComponent`s in `tree` by `dt` seconds
    /// using exact `1/60s` sub-steps (clamped to max 5 sub-steps/frame).
    pub fn tick(
        &mut self,
        tree: &mut VisualTree,
        screen_id: &str,
        dt: f32,
        events: &mut Vec<EngineEvent>,
    ) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        let raw_delta_ns = (dt as f64 * 1e9_f64) as i64;
        let max_frame_ns = FIXED_ANIM_STEP_NS * MAX_SUBSTEPS_PER_FRAME;
        let clamped_ns = raw_delta_ns.min(max_frame_ns);
        self.accum_ns += clamped_ns;

        // Per `0x6f5fc50`: UIAnimations ONLY advance on full 1/60s sub-steps!
        while self.accum_ns >= FIXED_ANIM_STEP_NS {
            self.accum_ns -= FIXED_ANIM_STEP_NS;
            self.step_once(tree, screen_id, FIXED_ANIM_STEP_SEC, events);
        }
    }

    fn step_once(
        &mut self,
        tree: &mut VisualTree,
        screen_id: &str,
        step_dt: f32,
        events: &mut Vec<EngineEvent>,
    ) {
        let order = tree.anim_controls_cached();
        if order.is_empty() {
            return;
        }
        let mut trigger_events: Vec<String> = Vec::new();
        let mut destroy_targets: Vec<(ControlId, String)> = Vec::new();

        for ctrl_id in order {
            if tree.get(ctrl_id).is_none() {
                continue;
            }
            let mut anims = match tree
                .get_mut(ctrl_id)
                .and_then(|c| c.animation.as_mut())
                .map(|ac| std::mem::take(&mut ac.animations))
            {
                Some(a) if !a.is_empty() => a,
                _ => continue,
            };

            let ctrl_path = tree.get_path(ctrl_id);
            let mut spawned: Vec<(UiAnimation, f32)> = Vec::new();

            for anim in &mut anims {
                if !anim.is_active || anim.play_state != 0 {
                    continue;
                }
                let (still_running, _mutated) = anim.tick(tree, ctrl_id, step_dt);
                if !still_running {
                    // Preserve `anim.elapsed` (verified NetEase quirk §4.3) and deactivate!
                    anim.is_active = false;
                    events.push(EngineEvent {
                        kind: "anim_clip_finished".to_string(),
                        screen_id: screen_id.to_string(),
                        control_path: ctrl_path.clone(),
                        payload: json!({
                            "anim_name": anim.anim_name,
                            "property_name": anim.property_name,
                        }),
                    });

                    if !anim.destroy_at_end.is_empty() {
                        if let Some(ref end_ev) = anim.end_event {
                            trigger_events.push(end_ev.clone());
                        }
                        destroy_targets.push((ctrl_id, anim.destroy_at_end.clone()));
                        break;
                    }

                    if let Some(mut next_box) = anim.next_anim.take() {
                        // Overflow dt forwarding (`0x6f60080..0x6f60090`)
                        let old_dur = anim.duration.max(0.01_f32);
                        let overflow = (anim.elapsed - old_dur).max(0.0_f32);
                        next_box.elapsed = 0.0;
                        next_box.is_active = true;
                        spawned.push((*next_box, overflow));
                    } else if let Some(ref end_ev) = anim.end_event {
                        trigger_events.push(end_ev.clone());
                    }
                }
            }

            // Process chained `next` clips with overflow dt in the same sub-step!
            while let Some((mut next_anim, overflow_dt)) = spawned.pop() {
                if next_anim.play_state == 0 && overflow_dt > 0.0_f32 {
                    let (running, _) = next_anim.tick(tree, ctrl_id, overflow_dt);
                    if !running {
                        next_anim.is_active = false;
                        events.push(EngineEvent {
                            kind: "anim_clip_finished".to_string(),
                            screen_id: screen_id.to_string(),
                            control_path: ctrl_path.clone(),
                            payload: json!({
                                "anim_name": next_anim.anim_name,
                                "property_name": next_anim.property_name,
                            }),
                        });
                        if !next_anim.destroy_at_end.is_empty() {
                            destroy_targets.push((ctrl_id, next_anim.destroy_at_end.clone()));
                        } else if let Some(mut chained) = next_anim.next_anim.take() {
                            let od = next_anim.duration.max(0.01_f32);
                            let ov = (next_anim.elapsed - od).max(0.0_f32);
                            chained.elapsed = 0.0;
                            chained.is_active = true;
                            spawned.push((*chained, ov));
                        } else if let Some(ref end_ev) = next_anim.end_event {
                            trigger_events.push(end_ev.clone());
                        }
                    }
                }
                anims.push(next_anim);
            }

            if let Some(ac) = tree.get_mut(ctrl_id).and_then(|c| c.animation.as_mut()) {
                ac.animations = anims;
            }
        }

        // Apply `destroy_at_end` walking self/ancestors (`sub_6F6089C`)
        for (start_id, target_name) in destroy_targets {
            let mut cur = Some(start_id);
            while let Some(id) = cur {
                let matches = tree.get(id).is_some_and(|c| c.name == target_name);
                if matches {
                    tree.remove_subtree(id);
                    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
                    break;
                }
                cur = tree.get(id).and_then(|c| c.parent);
            }
        }

        // Dispatch any emitted `end_event`s to matching `play_event`/`reset_event` listeners
        for ev in trigger_events {
            AnimationComponent::dispatch_anim_event(tree, &ev);
        }
    }
}

// ============================================================================
// SoundComponent & SoundEventRecorder (`spec_03` §5)
// ============================================================================

/// Single sound entry inside `SoundComponent` (`64` bytes in Bedrock, `0x6f47ca4`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoundEntry {
    pub sound_name: String,
    pub volume: f32,
    pub pitch: f32,
    pub min_seconds_between_plays: f32,
    pub last_played_s: f64,
    pub button_name: Option<String>,
    pub button_hash: u32,
}

/// Attached `SoundComponent` (`spec_03` §5.1–§5.3).
#[derive(Debug, Clone, Default)]
pub struct SoundComponent {
    pub sounds: Vec<SoundEntry>,
    pub cancelled: bool,
}

impl SoundComponent {
    pub fn from_props(props: &IndexMap<String, Value>, force_alloc: bool, now_s: f64) -> Option<Self> {
        let has_sounds_key = props.contains_key("sounds");
        let top_name = props
            .get("sound_name")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !force_alloc && !has_sounds_key && top_name.is_empty() {
            return None;
        }
        let mut sounds = Vec::new();
        // Dual playback (`0x6f7f688..0x6f7f8dc`): top-level `sound_name` + `"sounds"` array both fire!
        if !top_name.is_empty() {
            let vol = props
                .get("sound_volume")
                .and_then(Value::as_f64)
                .unwrap_or(1.0) as f32;
            let pitch = props
                .get("sound_pitch")
                .and_then(Value::as_f64)
                .unwrap_or(1.0) as f32;
            sounds.push(SoundEntry {
                sound_name: top_name.to_string(),
                volume: vol,
                pitch,
                min_seconds_between_plays: 0.0,
                last_played_s: -1e9,
                button_name: None,
                button_hash: 0,
            });
        }
        if let Some(arr) = props.get("sounds").and_then(Value::as_array) {
            for item in arr {
                let Some(obj) = item.as_object() else { continue };
                let sname = obj
                    .get("sound_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if sname.is_empty() {
                    continue;
                }
                let vol = obj.get("sound_volume").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let pitch = obj.get("sound_pitch").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let min_s = obj
                    .get("min_seconds_between_plays")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32;
                let btn = obj
                    .get("button_name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let btn_hash = btn.as_deref().map(fnv1a_32).unwrap_or(0);
                sounds.push(SoundEntry {
                    sound_name: sname,
                    volume: vol,
                    pitch,
                    min_seconds_between_plays: min_s,
                    // Initialized to creation time per `0x6f47d70` when min_s > 0
                    last_played_s: if min_s > 0.0 { now_s } else { -1e9 },
                    button_name: btn,
                    button_hash: btn_hash,
                });
            }
        }
        Some(Self {
            sounds,
            cancelled: false,
        })
    }
}

/// Recorded sound log entry matching `docs/FFI_PROTOCOL.md` §3.D (`get_sound_log`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundLogEntry {
    pub frame: u64,
    pub time_s: f64,
    pub control_path: String,
    pub sound_name: String,
    pub volume: f32,
    pub pitch: f32,
    pub source: String,
}

/// Deterministic audio event recorder for both native UI sounds & ModSDK `PlayCustomUIMusic`.
#[derive(Debug, Clone, Default)]
pub struct SoundEventRecorder {
    pub entries: Vec<SoundLogEntry>,
    pub next_handle: u64,
}

impl SoundEventRecorder {
    pub fn record_native(
        &mut self,
        frame: u64,
        time_s: f64,
        control_path: &str,
        sound_name: &str,
        volume: f32,
        pitch: f32,
    ) {
        if sound_name.is_empty() || volume <= 0.0 {
            return;
        }
        self.entries.push(SoundLogEntry {
            frame,
            time_s,
            control_path: control_path.to_string(),
            sound_name: sound_name.to_string(),
            volume,
            pitch,
            source: "native_ui".to_string(),
        });
    }

    pub fn record_custom(
        &mut self,
        frame: u64,
        time_s: f64,
        sound_name: &str,
        volume: f32,
        pitch: f32,
        exists_in_defs: bool,
    ) -> String {
        if !exists_in_defs && !sound_name.starts_with("random.") && !sound_name.starts_with("ui.") {
            return "-2".to_string();
        }
        self.next_handle += 1;
        self.entries.push(SoundLogEntry {
            frame,
            time_s,
            control_path: String::new(),
            sound_name: sound_name.to_string(),
            volume,
            pitch,
            source: "modsdk_custom".to_string(),
        });
        self.next_handle.to_string()
    }

    pub fn take_or_clone(&mut self, clear: bool) -> Vec<SoundLogEntry> {
        if clear {
            std::mem::take(&mut self.entries)
        } else {
            self.entries.clone()
        }
    }
}

/// Trigger `SoundComponent` playback on button down (`0x6f47de4`).
pub fn trigger_control_sound(
    tree: &mut VisualTree,
    ctrl_id: ControlId,
    button_id: Option<&str>,
    frame: u64,
    now_s: f64,
    recorder: &mut SoundEventRecorder,
) {
    let is_enabled = tree
        .get(ctrl_id)
        .is_some_and(|c| c.enabled_self && c.enabled_tree);
    if !is_enabled {
        return;
    }
    let path = tree.get_path(ctrl_id);
    let btn_hash = button_id.map(fnv1a_32);
    if let Some(sc) = tree.get_mut(ctrl_id).and_then(|c| c.sound.as_mut()) {
        if sc.cancelled {
            return;
        }
        for entry in &mut sc.sounds {
            if let Some(ref bname) = entry.button_name {
                let matches = button_id == Some(bname.as_str())
                    || btn_hash == Some(entry.button_hash);
                if !matches {
                    continue;
                }
            }
            if now_s - entry.last_played_s >= (entry.min_seconds_between_plays as f64) {
                entry.last_played_s = now_s;
                recorder.record_native(
                    frame,
                    now_s,
                    &path,
                    &entry.sound_name,
                    entry.volume,
                    entry.pitch,
                );
            }
        }
    }
}
