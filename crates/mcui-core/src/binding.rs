//! Bedrock NetEase 3.11 `DataBindingComponent`, 2-pass `_bindData`, per-tick `_updateBindings`,
//! and full binding expression evaluator (`spec_02` §8).

use indexmap::IndexMap;
use mcui_font::TextAlignment;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::control::{ControlId, VisualTree};
use crate::layout::{parse_layout_axis_value, parse_layout_pair};
use crate::widgets::FocusNavMode;

/// Bedrock `binding_type` enum (`0x7014334`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum BindingType {
    None = 0,
    #[default]
    Global = 1,
    Collection = 2,
    CollectionDetails = 3,
    View = 4,
}

impl BindingType {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "none" => Self::None,
            "global" => Self::Global,
            "collection" => Self::Collection,
            "collection_details" => Self::CollectionDetails,
            "view" => Self::View,
            _ => Self::Global,
        }
    }
}

/// Bedrock `binding_condition` enum (`0x7014008`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum BindingCondition {
    #[default]
    None = 0,
    Once = 1,
    Always = 2,
    AlwaysWhenVisible = 3,
    Visible = 4,
    VisibilityChanged = 5,
}

impl BindingCondition {
    pub fn from_str_name(s: &str) -> Self {
        match s {
            "once" => Self::Once,
            "always" => Self::Always,
            "always_when_visible" => Self::AlwaysWhenVisible,
            "visible" => Self::Visible,
            "visibility_changed" => Self::VisibilityChanged,
            _ => Self::None,
        }
    }

    pub fn is_per_tick(self) -> bool {
        matches!(self, Self::Always | Self::AlwaysWhenVisible)
    }
}

/// View binding source control resolution scope (`0x6f74a80..0x6f74c00`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum BindingScope {
    #[default]
    Global = 0,
    SelfScope = 1,
    Sibling = 2,
    Ancestor = 3,
}

/// Single parsed binding entry inside `DataBindingComponent`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingEntry {
    pub binding_type: BindingType,
    pub condition: BindingCondition,
    pub scope: BindingScope,
    pub binding_name: String,
    pub binding_name_override: String,
    pub binding_collection_name: String,
    pub binding_collection_prefix: String,
    pub source_control_name: String,
    pub source_property_name: String,
    pub target_property_name: String,
    pub has_bound: bool,
    pub prev_visible: Option<bool>,
}

impl BindingEntry {
    pub fn effective_target(&self) -> &str {
        if !self.target_property_name.is_empty() {
            &self.target_property_name
        } else if !self.binding_name_override.is_empty() {
            &self.binding_name_override
        } else {
            &self.binding_name
        }
    }

    pub fn effective_source(&self) -> &str {
        if !self.source_property_name.is_empty() {
            &self.source_property_name
        } else {
            &self.binding_name
        }
    }

    pub fn from_json(val: &Value) -> Option<Self> {
        let obj = val.as_object()?;
        let binding_type = obj
            .get("binding_type")
            .and_then(Value::as_str)
            .map(BindingType::from_str_name)
            .unwrap_or(BindingType::Global);
        let condition = obj
            .get("binding_condition")
            .and_then(Value::as_str)
            .map(BindingCondition::from_str_name)
            .unwrap_or(BindingCondition::None);

        let source_control_name = obj
            .get("source_control_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let resolve_sibling = obj
            .get("resolve_sibling_scope")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let resolve_ancestor = obj
            .get("resolve_ancestor_scope")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let scope = if source_control_name.is_empty() {
            BindingScope::SelfScope
        } else if resolve_sibling {
            BindingScope::Sibling
        } else if resolve_ancestor {
            BindingScope::Ancestor
        } else {
            BindingScope::Global
        };

        let binding_name = obj
            .get("binding_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let binding_name_override = obj
            .get("binding_name_override")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let binding_collection_name = obj
            .get("binding_collection_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let binding_collection_prefix = obj
            .get("binding_collection_prefix")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let source_property_name = obj
            .get("source_property_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let target_property_name = obj
            .get("target_property_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        Some(Self {
            binding_type,
            condition,
            scope,
            binding_name,
            binding_name_override,
            binding_collection_name,
            binding_collection_prefix,
            source_control_name,
            source_property_name,
            target_property_name,
            has_bound: false,
            prev_visible: None,
        })
    }
}

/// Attached `DataBindingComponent` with 3 buckets (`spec_02` §8.1).
#[derive(Debug, Clone, Default)]
pub struct DataBindingComponent {
    /// Pass 1 structural bindings (`#maximum_grid_items`, `grid_dimension_binding`, `#collection_length`).
    pub structural: Vec<BindingEntry>,
    /// Pass 2 non-structural bindings (`none`, `once`, `visible`, `visibility_changed`).
    pub non_structural: Vec<BindingEntry>,
    /// Per-tick continuous bindings (`always`, `always_when_visible`).
    pub per_tick: Vec<BindingEntry>,
}

impl DataBindingComponent {
    pub fn push_entry(
        &mut self,
        entry: BindingEntry,
        grid_dim_binding: Option<&str>,
        has_grid: bool,
        has_collection_or_factory: bool,
    ) {
        if entry.binding_type == BindingType::None {
            return;
        }
        if entry.condition.is_per_tick() {
            self.per_tick.push(entry);
            return;
        }
        let target = entry.effective_target();
        let is_structural = (has_grid
            && (target == "#maximum_grid_items"
                || target == "#grid_dimensions"
                || grid_dim_binding.is_some_and(|b| !b.is_empty() && b == target)))
            || (has_collection_or_factory && target == "#collection_length");
        if is_structural {
            self.structural.push(entry);
        } else {
            self.non_structural.push(entry);
        }
    }

    pub fn invalidate_once(&mut self) {
        for e in self
            .structural
            .iter_mut()
            .chain(self.non_structural.iter_mut())
            .chain(self.per_tick.iter_mut())
        {
            e.has_bound = false;
        }
    }
}

// ============================================================================
// Binding Expression Lexer & Evaluator (`spec_02` §8.3 + `!=`, `<=`, `>=`)
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum ExprVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f32),
    Str(String),
    Json(Value),
}

impl ExprVal {
    fn from_json(v: &Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Int(i)
                } else {
                    Self::Float(n.as_f64().unwrap_or(0.0) as f32)
                }
            }
            Value::String(s) => Self::Str(s.clone()),
            other => Self::Json(other.clone()),
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => json!(*b),
            Self::Int(i) => json!(*i),
            Self::Float(f) => json!(*f),
            Self::Str(s) => json!(s),
            Self::Json(v) => v.clone(),
        }
    }

    fn as_bool(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Int(i) => *i != 0,
            Self::Float(f) => *f != 0.0,
            Self::Str(s) => !s.is_empty() && s != "false" && s != "0",
            Self::Json(v) => match v {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
            },
        }
    }

    fn as_int(&self) -> i64 {
        match self {
            Self::Null => 0,
            Self::Bool(b) => i64::from(*b),
            Self::Int(i) => *i,
            Self::Float(f) => *f as i64,
            Self::Str(s) => s.trim().parse::<i64>().unwrap_or(0),
            Self::Json(v) => v.as_i64().unwrap_or(0),
        }
    }

    fn as_float(&self) -> f32 {
        match self {
            Self::Null => 0.0,
            Self::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Int(i) => *i as f32,
            Self::Float(f) => *f,
            Self::Str(s) => s.trim().parse::<f32>().unwrap_or(0.0),
            Self::Json(v) => v.as_f64().unwrap_or(0.0) as f32,
        }
    }

    fn as_string(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Bool(b) => {
                if *b {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            Self::Int(i) => i.to_string(),
            Self::Float(f) => f.to_string(),
            Self::Str(s) => s.clone(),
            Self::Json(v) => v.to_string(),
        }
    }

    fn is_str(&self) -> bool {
        matches!(self, Self::Str(_))
    }

    fn is_float(&self) -> bool {
        matches!(self, Self::Float(_))
    }

    fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    And,
    Or,
    Gt,
    Lt,
    Eq,
    Ne,
    Le,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Not,
}

impl Op {
    fn precedence(self) -> u8 {
        match self {
            Self::And | Self::Or => 1,
            Self::Gt | Self::Lt | Self::Eq | Self::Ne | Self::Le | Self::Ge => 2,
            Self::Add | Self::Sub => 3,
            Self::Mul | Self::Div => 4,
            Self::Not => 5,
        }
    }

    fn is_unary_capable(self) -> bool {
        matches!(self, Self::Not | Self::Add | Self::Sub)
    }
}

#[derive(Debug, Clone)]
enum ExprToken {
    Val(ExprVal),
    BindingRef(String),
    Op(Op),
    Group(Vec<ExprToken>),
}

/// Re-lex a string result per Bedrock `sub_7006838` (`0x7009bb4`, e.g. `'1' + '2' -> 12`).
fn relex_str_result(s: String) -> ExprVal {
    if let Ok(i) = s.parse::<i64>() {
        return ExprVal::Int(i);
    }
    if let Ok(f) = s.parse::<f32>() {
        if f.is_finite() {
            return ExprVal::Float(f);
        }
    }
    if s == "true" {
        return ExprVal::Bool(true);
    }
    if s == "false" {
        return ExprVal::Bool(false);
    }
    ExprVal::Str(s)
}

fn classify_atom(raw: &str) -> ExprToken {
    match raw {
        "and" => return ExprToken::Op(Op::And),
        "or" => return ExprToken::Op(Op::Or),
        "not" => return ExprToken::Op(Op::Not),
        "true" => return ExprToken::Val(ExprVal::Bool(true)),
        "false" => return ExprToken::Val(ExprVal::Bool(false)),
        _ => {}
    }
    if raw.starts_with('#') {
        return ExprToken::BindingRef(raw.to_string());
    }
    if let Ok(i) = raw.parse::<i64>() {
        return ExprToken::Val(ExprVal::Int(i));
    }
    if let Ok(f) = raw.parse::<f32>() {
        if f.is_finite() {
            return ExprToken::Val(ExprVal::Float(f));
        }
    }
    ExprToken::Val(ExprVal::Str(raw.to_string()))
}

fn tokenize_binding_expr(src: &str) -> Vec<ExprToken> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    parse_token_slice(src, bytes, len, &mut i, false)
}

fn parse_token_slice(
    src: &str,
    bytes: &[u8],
    len: usize,
    i: &mut usize,
    stop_on_rparen: bool,
) -> Vec<ExprToken> {
    let mut out = Vec::new();
    while *i < len {
        let b = bytes[*i];
        if b.is_ascii_whitespace() {
            *i += 1;
            continue;
        }
        if stop_on_rparen && b == b')' {
            *i += 1;
            break;
        }
        if b == b'(' {
            *i += 1;
            let inner = parse_token_slice(src, bytes, len, i, true);
            out.push(ExprToken::Group(inner));
            continue;
        }
        if b == b'\'' || b == b'"' {
            let quote = b;
            *i += 1;
            let start = *i;
            while *i < len && bytes[*i] != quote {
                *i += 1;
            }
            let s = src[start..*i].to_string();
            if *i < len {
                *i += 1;
            }
            out.push(ExprToken::Val(ExprVal::Str(s)));
            continue;
        }
        // 2-char operators: !=, <=, >=
        if *i + 1 < len {
            match (b, bytes[*i + 1]) {
                (b'!', b'=') => {
                    *i += 2;
                    out.push(ExprToken::Op(Op::Ne));
                    continue;
                }
                (b'<', b'=') => {
                    *i += 2;
                    out.push(ExprToken::Op(Op::Le));
                    continue;
                }
                (b'>', b'=') => {
                    *i += 2;
                    out.push(ExprToken::Op(Op::Ge));
                    continue;
                }
                _ => {}
            }
        }
        // Single-char operators
        match b {
            b'>' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Gt));
                continue;
            }
            b'<' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Lt));
                continue;
            }
            b'=' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Eq));
                continue;
            }
            b'+' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Add));
                continue;
            }
            b'-' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Sub));
                continue;
            }
            b'*' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Mul));
                continue;
            }
            b'/' => {
                *i += 1;
                out.push(ExprToken::Op(Op::Div));
                continue;
            }
            _ => {}
        }

        // Atom (identifier, keyword, #binding, number)
        let start = *i;
        while *i < len {
            let c = bytes[*i];
            if c.is_ascii_whitespace()
                || matches!(
                    c,
                    b'(' | b')'
                        | b'\''
                        | b'"'
                        | b'>'
                        | b'<'
                        | b'='
                        | b'+'
                        | b'-'
                        | b'*'
                        | b'/'
                        | b'!'
                )
            {
                break;
            }
            *i += 1;
        }
        let atom = &src[start..*i];
        if !atom.is_empty() {
            out.push(classify_atom(atom));
        }
    }
    out
}

fn apply_binary(op: Op, l: ExprVal, r: ExprVal) -> ExprVal {
    match op {
        Op::And => ExprVal::Bool(l.as_bool() && r.as_bool()),
        Op::Or => ExprVal::Bool(l.as_bool() || r.as_bool()),
        Op::Gt => {
            if l.is_str() && r.is_str() {
                ExprVal::Bool(l.as_string() > r.as_string())
            } else if l.is_str() || r.is_str() {
                ExprVal::Bool(l.as_bool() && !r.as_bool())
            } else {
                ExprVal::Bool(l.as_float() > r.as_float())
            }
        }
        Op::Lt => {
            if l.is_str() && r.is_str() {
                ExprVal::Bool(l.as_string() < r.as_string())
            } else if l.is_str() || r.is_str() {
                ExprVal::Bool(!l.as_bool() && r.as_bool())
            } else {
                ExprVal::Bool(l.as_float() < r.as_float())
            }
        }
        Op::Eq => {
            if l.is_str() && r.is_str() {
                ExprVal::Bool(l.as_string() == r.as_string())
            } else if l.is_str() || r.is_str() {
                // `0x70091a4`: one str & one non-str (e.g. Null = '') -> `!as_bool(L) && !as_bool(R)`
                ExprVal::Bool(!l.as_bool() && !r.as_bool())
            } else if l.is_bool() || r.is_bool() {
                ExprVal::Bool(l.as_bool() == r.as_bool())
            } else {
                ExprVal::Bool(l.as_float() == r.as_float())
            }
        }
        Op::Ne => {
            let eq = apply_binary(Op::Eq, l, r).as_bool();
            ExprVal::Bool(!eq)
        }
        Op::Le => {
            let gt = apply_binary(Op::Gt, l, r).as_bool();
            ExprVal::Bool(!gt)
        }
        Op::Ge => {
            let lt = apply_binary(Op::Lt, l, r).as_bool();
            ExprVal::Bool(!lt)
        }
        Op::Add => {
            if l.is_str() || r.is_str() {
                let mut combined = l.as_string();
                combined.push_str(&r.as_string());
                relex_str_result(combined)
            } else if l.is_float() || r.is_float() {
                ExprVal::Float(l.as_float() + r.as_float())
            } else {
                ExprVal::Int(l.as_int().saturating_add(r.as_int()))
            }
        }
        Op::Sub => {
            if l.is_str() && r.is_str() {
                let needle = r.as_string();
                let res = if needle.is_empty() {
                    l.as_string()
                } else {
                    l.as_string().replace(&needle, "")
                };
                relex_str_result(res)
            } else if !l.is_str() && r.is_str() {
                l
            } else if l.is_float() || r.is_float() {
                ExprVal::Float(l.as_float() - r.as_float())
            } else {
                ExprVal::Int(l.as_int().saturating_sub(r.as_int()))
            }
        }
        Op::Mul => {
            if l.is_str() && r.is_str() {
                let ls = l.as_string();
                if let Some(mid) = ls.strip_prefix("%.").and_then(|s| s.strip_suffix('s')) {
                    if let Ok(n) = mid.parse::<usize>() {
                        let rs = r.as_string();
                        let truncated: String = rs.bytes().take(n).map(|b| b as char).collect();
                        return relex_str_result(truncated);
                    }
                }
                ExprVal::Str(ls)
            } else if !l.is_str() && r.is_str() {
                l
            } else if l.is_float() || r.is_float() {
                ExprVal::Float(l.as_float() * r.as_float())
            } else {
                ExprVal::Int(l.as_int().saturating_mul(r.as_int()))
            }
        }
        Op::Div => {
            if l.is_str() && r.is_str() {
                let ls = l.as_string();
                let needle = r.as_string();
                if needle.is_empty() {
                    ExprVal::Int(0)
                } else {
                    ExprVal::Int(ls.matches(&needle).count() as i64)
                }
            } else if !l.is_str() && r.is_str() {
                if l.is_float() {
                    ExprVal::Float(0.0)
                } else {
                    ExprVal::Int(0)
                }
            } else {
                let rf = r.as_float();
                if rf == 0.0 {
                    // `0x70096e0`: divide by zero returns L unchanged!
                    l
                } else if l.is_float() || r.is_float() {
                    ExprVal::Float(l.as_float() / rf)
                } else {
                    let ri = r.as_int();
                    if ri == 0 {
                        l
                    } else {
                        ExprVal::Int(l.as_int() / ri)
                    }
                }
            }
        }
        Op::Not => ExprVal::Bool(!r.as_bool()),
    }
}

fn eval_tokens<F>(tokens: &[ExprToken], lookup: &F) -> ExprVal
where
    F: Fn(&str) -> Option<Value>,
{
    if tokens.is_empty() {
        return ExprVal::Null;
    }

    let mut values: Vec<ExprVal> = Vec::new();
    let mut ops: Vec<(Op, bool)> = Vec::new(); // (op, is_unary)
    let mut expect_operand = true;

    let reduce_top = |values: &mut Vec<ExprVal>, ops: &mut Vec<(Op, bool)>| {
        if let Some((op, is_unary)) = ops.pop() {
            if is_unary {
                let rhs = values.pop().unwrap_or(ExprVal::Null);
                let res = match op {
                    Op::Not => ExprVal::Bool(!rhs.as_bool()),
                    Op::Sub => {
                        if rhs.is_float() {
                            ExprVal::Float(-rhs.as_float())
                        } else {
                            ExprVal::Int(-rhs.as_int())
                        }
                    }
                    Op::Add => {
                        if rhs.is_float() {
                            ExprVal::Float(rhs.as_float())
                        } else {
                            ExprVal::Int(rhs.as_int())
                        }
                    }
                    _ => rhs,
                };
                values.push(res);
            } else {
                let rhs = values.pop().unwrap_or(ExprVal::Null);
                let lhs = values.pop().unwrap_or(ExprVal::Null);
                values.push(apply_binary(op, lhs, rhs));
            }
        }
    };

    for tok in tokens {
        match tok {
            ExprToken::Val(v) => {
                values.push(v.clone());
                expect_operand = false;
            }
            ExprToken::BindingRef(name) => {
                let v = lookup(name)
                    .map(|jv| ExprVal::from_json(&jv))
                    .unwrap_or(ExprVal::Null);
                values.push(v);
                expect_operand = false;
            }
            ExprToken::Group(inner) => {
                values.push(eval_tokens(inner, lookup));
                expect_operand = false;
            }
            ExprToken::Op(op) => {
                if expect_operand && op.is_unary_capable() {
                    ops.push((*op, true));
                } else {
                    while let Some(&(top_op, top_unary)) = ops.last() {
                        if top_unary || top_op.precedence() >= op.precedence() {
                            reduce_top(&mut values, &mut ops);
                        } else {
                            break;
                        }
                    }
                    ops.push((*op, false));
                    expect_operand = true;
                }
            }
        }
    }

    while !ops.is_empty() {
        reduce_top(&mut values, &mut ops);
    }
    values.pop().unwrap_or(ExprVal::Null)
}

/// Evaluate a Bedrock binding expression string (`"#prop"`, `"(not #text_edit_selected)"`,
/// `"(#item_name = '')"`, `"(1 + 2 * 3)"`, etc.) against a property lookup closure.
pub fn eval_binding_expr<F>(expr: &str, lookup: F) -> Value
where
    F: Fn(&str) -> Option<Value>,
{
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Value::Null;
    }
    if trimmed.starts_with('#') && !trimmed.contains(char::is_whitespace) {
        return lookup(trimmed).unwrap_or(Value::Null);
    }
    let tokens = tokenize_binding_expr(trimmed);
    eval_tokens(&tokens, &lookup).to_json()
}

/// Collect all `#binding_ref` identifiers referenced in `expr`.
fn collect_binding_refs(tokens: &[ExprToken], out: &mut Vec<String>) {
    for t in tokens {
        match t {
            ExprToken::BindingRef(s) => out.push(s.clone()),
            ExprToken::Group(inner) => collect_binding_refs(inner, out),
            _ => {}
        }
    }
}

/// Read a property from a control's `property_bag` augmented with live widget state.
fn read_control_binding_prop(tree: &VisualTree, id: ControlId, key: &str) -> Option<Value> {
    let c = tree.get(id)?;
    if let Some(v) = c.property_bag.get(key) {
        return Some(v.clone());
    }
    match key {
        "#visible" => Some(json!(c.visible_self)),
        "#enabled" => Some(json!(c.enabled_self && c.enabled_tree)),
        "#alpha" => Some(json!(c.alpha)),
        "#text_edit_selected" => Some(json!(c.selected)),
        "#toggle_state" => c.toggle.as_ref().map(|t| json!(t.checked)),
        "#slider_value" => c.slider.as_ref().map(|s| json!(s.current_value())),
        "#slider_steps" => c.slider.as_ref().map(|s| json!(s.slider_steps)),
        "#item_name" => c.text.as_ref().map(|t| json!(t.resolved_text)),
        "#text" => c.text.as_ref().map(|t| json!(t.resolved_text)),
        _ => None,
    }
}

/// Resolve `source_control_name` according to `BindingScope` (`0x6f74a80`).
fn resolve_source_control(
    tree: &VisualTree,
    owner_id: ControlId,
    scope: BindingScope,
    source_name: &str,
) -> Option<ControlId> {
    match scope {
        BindingScope::SelfScope => Some(owner_id),
        BindingScope::Sibling => {
            let pid = tree.get(owner_id)?.parent?;
            let parent = tree.get(pid)?;
            for &sib in &parent.children {
                if tree.get(sib).is_some_and(|s| s.name == source_name) {
                    return Some(sib);
                }
            }
            None
        }
        BindingScope::Ancestor => {
            let mut cur = tree.get(owner_id)?.parent;
            while let Some(anc) = cur {
                if let Some(c) = tree.get(anc) {
                    if c.name == source_name {
                        return Some(anc);
                    }
                    cur = c.parent;
                } else {
                    break;
                }
            }
            None
        }
        BindingScope::Global => {
            if let Some(found) = tree.find_descendant_by_name(owner_id, source_name) {
                return Some(found);
            }
            tree.find_descendant_by_name(tree.root, source_name)
        }
    }
}

/// Find collection index for `BindingType::Collection` by walking ancestors.
fn find_collection_index(tree: &VisualTree, start_id: ControlId, coll_name: &str) -> Option<i32> {
    let mut cur = Some(start_id);
    while let Some(id) = cur {
        let Some(c) = tree.get(id) else { break };
        if let Some(gi) = &c.grid_item {
            if gi.collection_index >= 0 {
                if coll_name.is_empty() {
                    return Some(gi.collection_index);
                }
                let parent_matches = c
                    .parent
                    .and_then(|p| tree.get(p))
                    .and_then(|p| p.grid.as_ref())
                    .is_some_and(|g| g.collection_name == coll_name);
                if parent_matches {
                    return Some(gi.collection_index);
                }
            }
        }
        if let Some(cc) = &c.collection {
            if (coll_name.is_empty() || cc.collection_name == coll_name) && cc.collection_index >= 0
            {
                return Some(cc.collection_index);
            }
        }
        if let Some(idx) = c.property_bag.get("#collection_index").and_then(Value::as_i64) {
            return Some(idx as i32);
        }
        cur = c.parent;
    }
    None
}

/// Apply an evaluated bound property value to `ctrl` (`DataBindingComponent::_applyBoundProperty`, `0x6fc83ec`).
///
/// Returns `true` if a structural mutation occurred (e.g. grid dims / collection length changed).
pub fn apply_bound_property(
    tree: &mut VisualTree,
    ctrl_id: ControlId,
    target_prop: &str,
    val: &Value,
) -> bool {
    if target_prop.is_empty() {
        return false;
    }
    if let Some(c) = tree.get_mut(ctrl_id) {
        c.property_bag.insert(target_prop.to_string(), val.clone());
    } else {
        return false;
    }

    // Check dynamic `GridComponent::grid_dimension_binding` first
    let matches_grid_dim_binding = tree
        .get(ctrl_id)
        .and_then(|c| c.grid.as_ref())
        .is_some_and(|g| !g.grid_dimension_binding.is_empty() && g.grid_dimension_binding == target_prop);
    if matches_grid_dim_binding {
        if let Some(arr) = val.as_array() {
            if arr.len() >= 2 {
                let cols = arr[0].as_i64().unwrap_or(0) as i32;
                let rows = arr[1].as_i64().unwrap_or(0) as i32;
                if let Some(g) = tree.get_mut(ctrl_id).and_then(|c| c.grid.as_mut()) {
                    if g.grid_dimensions != [cols, rows] {
                        g.grid_dimensions = [cols, rows];
                        g.needs_refresh = true;
                        tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
                        return true;
                    }
                }
            }
        }
        return false;
    }

    match target_prop {
        "#visible" => {
            let vis = value_to_bool(val, true);
            if tree.get(ctrl_id).is_some_and(|c| c.visible_self != vis) {
                tree.set_visible(ctrl_id, vis);
                tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
            }
        }
        "#enabled" => {
            let en = value_to_bool(val, true);
            if tree.get(ctrl_id).is_some_and(|c| c.enabled_self != en) {
                tree.set_enabled(ctrl_id, en);
            }
        }
        "#alpha" => {
            let a = val.as_f64().unwrap_or(1.0) as f32;
            if let Some(c) = tree.get_mut(ctrl_id) {
                c.alpha = a;
            }
        }
        "#color" => {
            if let Some(arr) = val.as_array() {
                if arr.len() >= 3 {
                    let r = arr[0].as_f64().unwrap_or(1.0) as f32;
                    let g = arr[1].as_f64().unwrap_or(1.0) as f32;
                    let b = arr[2].as_f64().unwrap_or(1.0) as f32;
                    let a = arr.get(3).and_then(Value::as_f64).unwrap_or(1.0) as f32;
                    if let Some(c) = tree.get_mut(ctrl_id) {
                        if let Some(sp) = &mut c.sprite {
                            sp.color = [r, g, b, a];
                        }
                        if let Some(tc) = &mut c.text {
                            tc.color = [r, g, b, a];
                        }
                    }
                }
            }
        }
        "#offset" => {
            if let Some(pair) = parse_layout_pair(Some(val)) {
                if let Some(l) = tree.get_mut(ctrl_id).and_then(|c| c.layout.as_mut()) {
                    l.offset = pair;
                }
                tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
            }
        }
        "#size_binding_x" => {
            let expr = parse_layout_axis_value(val, 0);
            if let Some(l) = tree.get_mut(ctrl_id).and_then(|c| c.layout.as_mut()) {
                l.size.x = expr;
            }
            tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
        }
        "#size_binding_y" => {
            let expr = parse_layout_axis_value(val, 1);
            if let Some(l) = tree.get_mut(ctrl_id).and_then(|c| c.layout.as_mut()) {
                l.size.y = expr;
            }
            tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
        }
        "#priority" => {
            let p = val.as_i64().unwrap_or(0) as i32;
            if let Some(l) = tree.get_mut(ctrl_id).and_then(|c| c.layout.as_mut()) {
                l.priority = p;
            }
            tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
        }
        "#texture" => {
            if let Some(s) = val.as_str() {
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.texture = s.to_string();
                }
            }
        }
        "#uv" => {
            if let Some(arr) = val.as_array() {
                if arr.len() >= 2 {
                    let u = arr[0].as_f64().unwrap_or(0.0) as f32;
                    let v = arr[1].as_f64().unwrap_or(0.0) as f32;
                    if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                        sp.uv = Some([u, v]);
                    }
                }
            }
        }
        "#uv_size" => {
            if let Some(arr) = val.as_array() {
                if arr.len() >= 2 {
                    let w = arr[0].as_f64().unwrap_or(0.0) as f32;
                    let h = arr[1].as_f64().unwrap_or(0.0) as f32;
                    if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                        sp.uv_size = Some([w, h]);
                    }
                }
            }
        }
        "#nineslice_size" => {
            let ns = match val {
                Value::Number(n) => {
                    let v = n.as_f64().unwrap_or(0.0) as f32;
                    Some([v, v, v, v])
                }
                Value::Array(arr) if arr.len() == 4 => Some([
                    arr[0].as_f64().unwrap_or(0.0) as f32,
                    arr[1].as_f64().unwrap_or(0.0) as f32,
                    arr[2].as_f64().unwrap_or(0.0) as f32,
                    arr[3].as_f64().unwrap_or(0.0) as f32,
                ]),
                _ => None,
            };
            if let Some(slices) = ns {
                if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                    sp.nineslice_size = slices;
                    sp.has_explicit_nineslice = slices.iter().any(|&v| v != 0.0);
                }
            }
        }
        "#clip_ratio" => {
            let r = val.as_f64().unwrap_or(0.0) as f32;
            if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                sp.clip_ratio = r;
            }
        }
        "#bilinear" => {
            let b = value_to_bool(val, false);
            if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                sp.bilinear = b;
            }
        }
        "#grayscale" => {
            let g = value_to_bool(val, false);
            if let Some(sp) = tree.get_mut(ctrl_id).and_then(|c| c.sprite.as_mut()) {
                sp.grayscale = g;
            }
        }
        "#text" => {
            if let Some(s) = val.as_str() {
                if let Some(tc) = tree.get_mut(ctrl_id).and_then(|c| c.text.as_mut()) {
                    if tc.resolved_text != s {
                        tc.raw_text = s.to_string();
                        tc.resolved_text = s.to_string();
                        tc.text_dirty = true;
                        tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                    }
                }
            }
        }
        "#font_type" => {
            if let Some(s) = val.as_str() {
                if let Some(tc) = tree.get_mut(ctrl_id).and_then(|c| c.text.as_mut()) {
                    tc.font_type = s.to_string();
                    tc.text_dirty = true;
                }
            }
        }
        "#font_scale_factor" => {
            let f = val.as_f64().unwrap_or(1.0) as f32;
            if let Some(tc) = tree.get_mut(ctrl_id).and_then(|c| c.text.as_mut()) {
                tc.font_scale_factor = f;
                tc.base_font_scale_factor = f;
                tc.text_dirty = true;
            }
        }
        "#text_alignment" => {
            if let Some(s) = val.as_str() {
                if let Some(tc) = tree.get_mut(ctrl_id).and_then(|c| c.text.as_mut()) {
                    tc.alignment = TextAlignment::from_str_name(s);
                }
            }
        }
        "#maximum_grid_items" => {
            let n = val.as_i64().unwrap_or(0) as i32;
            if let Some(g) = tree.get_mut(ctrl_id).and_then(|c| c.grid.as_mut()) {
                if g.maximum_grid_items != n {
                    g.maximum_grid_items = n;
                    g.needs_refresh = true;
                    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
                    return true;
                }
            }
        }
        "#grid_dimensions" => {
            if let Some(arr) = val.as_array() {
                if arr.len() >= 2 {
                    let cols = arr[0].as_i64().unwrap_or(0) as i32;
                    let rows = arr[1].as_i64().unwrap_or(0) as i32;
                    if let Some(g) = tree.get_mut(ctrl_id).and_then(|c| c.grid.as_mut()) {
                        if g.grid_dimensions != [cols, rows] {
                            g.grid_dimensions = [cols, rows];
                            g.needs_refresh = true;
                            tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
                            return true;
                        }
                    }
                }
            }
        }
        "#collection_length" => {
            let len = match val {
                Value::Number(n) => n.as_i64().unwrap_or(0) as i32,
                Value::Array(a) => a.len() as i32,
                _ => 0,
            };
            if let Some(cc) = tree.get_mut(ctrl_id).and_then(|c| c.collection.as_mut()) {
                if cc.collection_length != len {
                    cc.collection_length = len;
                    tree.mark_dirty(VisualTree::DIRTY_TREE | VisualTree::DIRTY_LAYOUT);
                    return true;
                }
            }
        }
        "#toggle_state" => {
            let checked = value_to_bool(val, false);
            if let Some(t) = tree.get_mut(ctrl_id).and_then(|c| c.toggle.as_mut()) {
                if t.checked != checked {
                    t.checked = checked;
                    crate::widgets::sync_toggle_visuals(tree, ctrl_id);
                }
            }
        }
        "#toggle_group_forced_index" => {
            let idx = val.as_i64().unwrap_or(-1) as i32;
            if let Some(t) = tree.get_mut(ctrl_id).and_then(|c| c.toggle.as_mut()) {
                t.toggle_group_forced_index = idx;
            }
        }
        "#slider_value" => {
            let sv = val.as_f64().unwrap_or(0.0) as f32;
            crate::widgets::set_slider_value_internal(tree, ctrl_id, sv);
        }
        "#slider_steps" => {
            let steps = val.as_i64().unwrap_or(1).max(1) as i32;
            if let Some(s) = tree.get_mut(ctrl_id).and_then(|c| c.slider.as_mut()) {
                s.slider_steps = steps;
                s.stepped = steps > 1;
            }
        }
        "#slider_timeout" => {
            let t = val.as_f64().unwrap_or(0.0) as f32;
            if let Some(s) = tree.get_mut(ctrl_id).and_then(|c| c.slider.as_mut()) {
                s.slider_timeout = t;
            }
        }
        "#can_be_deselected" => {
            let b = value_to_bool(val, true);
            if let Some(te) = tree.get_mut(ctrl_id).and_then(|c| c.text_edit.as_mut()) {
                te.can_be_deselected = b;
            }
        }
        "#gesture_control_enabled" => {
            let b = value_to_bool(val, false);
            if let Some(sv) = tree.get_mut(ctrl_id).and_then(|c| c.scroll_view.as_mut()) {
                sv.gesture_control_enabled = b;
            }
        }
        "#can_scroll" => {
            let b = value_to_bool(val, true);
            if let Some(sv) = tree.get_mut(ctrl_id).and_then(|c| c.scroll_view.as_mut()) {
                sv.can_scroll = b;
            }
        }
        "#modal" => {
            let b = value_to_bool(val, false);
            if let Some(ic) = tree.get_mut(ctrl_id).and_then(|c| c.input.as_mut()) {
                ic.modal = b;
            }
        }
        "#always_handle_controller_direction" => {
            let b = value_to_bool(val, false);
            if let Some(ic) = tree.get_mut(ctrl_id).and_then(|c| c.input.as_mut()) {
                ic.always_handle_controller_direction = b;
            }
        }
        "#focus_enabled" => {
            let b = value_to_bool(val, false);
            if let Some(fc) = tree.get_mut(ctrl_id).and_then(|c| c.focus.as_mut()) {
                fc.focus_enabled = b;
            }
        }
        "#focus_wrap_enabled" => {
            let b = value_to_bool(val, true);
            if let Some(fc) = tree.get_mut(ctrl_id).and_then(|c| c.focus.as_mut()) {
                fc.focus_wrap_enabled = b;
            }
        }
        "#default_focus_precedence" => {
            let p = val.as_i64().unwrap_or(0) as i32;
            if let Some(fc) = tree.get_mut(ctrl_id).and_then(|c| c.focus.as_mut()) {
                fc.default_focus_precedence = p;
            }
        }
        "#focus_identifier" => {
            if let Some(s) = val.as_str() {
                if let Some(fc) = tree.get_mut(ctrl_id).and_then(|c| c.focus.as_mut()) {
                    fc.focus_identifier = s.to_string();
                }
            }
        }
        "#focus_change_up" => set_focus_dir(tree, ctrl_id, 0, val),
        "#focus_change_down" => set_focus_dir(tree, ctrl_id, 1, val),
        "#focus_change_left" => set_focus_dir(tree, ctrl_id, 2, val),
        "#focus_change_right" => set_focus_dir(tree, ctrl_id, 3, val),
        "#focus_navigation_mode_up" => set_focus_nav_mode(tree, ctrl_id, 0, val),
        "#focus_navigation_mode_down" => set_focus_nav_mode(tree, ctrl_id, 1, val),
        "#focus_navigation_mode_left" => set_focus_nav_mode(tree, ctrl_id, 2, val),
        "#focus_navigation_mode_right" => set_focus_nav_mode(tree, ctrl_id, 3, val),
        _ => {}
    }

    // Also handle TextComponent whose `text` property starts with `#` (e.g. `"text": "#item_name"`)
    if let Some(s) = val.as_str() {
        let matches_text_prop = tree
            .get(ctrl_id)
            .and_then(|c| c.text.as_ref())
            .is_some_and(|tc| tc.text_binding_key.as_deref() == Some(target_prop));
        if matches_text_prop {
            if let Some(tc) = tree.get_mut(ctrl_id).and_then(|c| c.text.as_mut()) {
                if tc.resolved_text != s {
                    tc.resolved_text = s.to_string();
                    tc.text_dirty = true;
                    tree.mark_dirty(VisualTree::DIRTY_LAYOUT);
                }
            }
        }
    }

    false
}

fn set_focus_dir(tree: &mut VisualTree, id: ControlId, dir: usize, val: &Value) {
    if let Some(s) = val.as_str() {
        if let Some(fc) = tree.get_mut(id).and_then(|c| c.focus.as_mut()) {
            fc.focus_change[dir] = s.to_string();
        }
    }
}

fn set_focus_nav_mode(tree: &mut VisualTree, id: ControlId, dir: usize, val: &Value) {
    if let Some(s) = val.as_str() {
        if let Some(fc) = tree.get_mut(id).and_then(|c| c.focus_container.as_mut()) {
            fc.nav_modes[dir] = FocusNavMode::from_str_name(s);
        }
    }
}

fn value_to_bool(val: &Value, default: bool) -> bool {
    match val {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty() && s != "false" && s != "0",
        Value::Null => default,
        _ => default,
    }
}

/// Evaluate & apply one binding entry if its condition passes.
fn eval_and_apply_entry(
    tree: &mut VisualTree,
    ctrl_id: ControlId,
    entry: &mut BindingEntry,
    global_bindings: &IndexMap<String, Value>,
) -> bool {
    let is_vis = tree.get(ctrl_id).is_some_and(|c| c.is_effectively_visible());

    // Gate on `binding_condition` (`0x6fc7f78`)
    match entry.condition {
        BindingCondition::None | BindingCondition::Always => {}
        BindingCondition::Once => {
            if entry.has_bound {
                return false;
            }
            if !entry.binding_collection_name.is_empty()
                && find_collection_index(tree, ctrl_id, &entry.binding_collection_name).is_none()
            {
                return false;
            }
        }
        BindingCondition::Visible | BindingCondition::AlwaysWhenVisible => {
            if !is_vis {
                return false;
            }
        }
        BindingCondition::VisibilityChanged => {
            if entry.prev_visible == Some(is_vis) {
                return false;
            }
            entry.prev_visible = Some(is_vis);
        }
    }

    let evaluated: Option<Value> = match entry.binding_type {
        BindingType::None => None,
        BindingType::CollectionDetails => {
            if let Some(c) = tree.get_mut(ctrl_id) {
                if !entry.binding_collection_name.is_empty() {
                    c.property_bag.insert(
                        "#collection_name".to_string(),
                        json!(entry.binding_collection_name),
                    );
                }
                if !entry.binding_collection_prefix.is_empty() {
                    c.property_bag.insert(
                        "#collection_prefix".to_string(),
                        json!(entry.binding_collection_prefix),
                    );
                }
            }
            None
        }
        BindingType::Global => {
            let src = entry.effective_source();
            let target = entry.effective_target();
            if src.is_empty() {
                None
            } else if src.starts_with('#') && !src.contains(char::is_whitespace) {
                global_bindings.get(src).cloned().or_else(|| {
                    // Unbound Bedrock global `#visible` bool bindings (e.g. `#is_container_screen`)
                    // default to `false` in `ScreenController::bindBool`!
                    if target == "#visible" {
                        Some(json!(false))
                    } else {
                        None
                    }
                })
            } else {
                let toks = tokenize_binding_expr(src);
                let mut refs = Vec::new();
                collect_binding_refs(&toks, &mut refs);
                // Apply if all referenced `#keys` exist OR if targeting `#visible` (missing bools default false).
                if target == "#visible" || refs.iter().all(|r| global_bindings.contains_key(r)) {
                    Some(eval_tokens(&toks, &|k| global_bindings.get(k).cloned()).to_json())
                } else {
                    None
                }
            }
        }
        BindingType::Collection => {
            let coll_idx = find_collection_index(tree, ctrl_id, &entry.binding_collection_name);
            let Some(idx) = coll_idx else {
                return false;
            };
            let src = entry.effective_source();
            let scoped_key = format!("{}:{}:{}", entry.binding_collection_name, idx, src);
            global_bindings
                .get(&scoped_key)
                .or_else(|| global_bindings.get(src))
                .cloned()
        }
        BindingType::View => {
            let src_ctrl =
                resolve_source_control(tree, ctrl_id, entry.scope, &entry.source_control_name);
            let Some(scid) = src_ctrl else {
                return false;
            };
            let src = entry.effective_source();
            if src.is_empty() {
                None
            } else {
                let val = eval_binding_expr(src, |k| read_control_binding_prop(tree, scid, k));
                Some(val)
            }
        }
    };

    if entry.condition == BindingCondition::Once {
        entry.has_bound = true;
    }

    if let Some(val) = evaluated {
        let target = entry.effective_target().to_string();
        return apply_bound_property(tree, ctrl_id, &target, &val);
    }
    false
}

/// Execute Bedrock 2-pass `_bindData` (`0x74a1a58`):
/// - Pass 1: structural bindings (`+40`) — stops & returns `true` if tree structure changed!
/// - Pass 2: non-structural bindings (`+16`) — runs only when Pass 1 produced no structural dirtiness.
pub fn run_bind_data(
    tree: &mut VisualTree,
    global_bindings: &IndexMap<String, Value>,
) -> bool {
    let order = tree.binding_controls_cached();
    if order.is_empty() {
        return false;
    }

    // Pass 1: structural bindings
    let mut structural_dirty = false;
    for &id in &order {
        let mut entries = match tree
            .get_mut(id)
            .and_then(|c| c.data_binding.as_mut())
            .filter(|db| !db.structural.is_empty())
        {
            Some(db) => std::mem::take(&mut db.structural),
            None => continue,
        };
        for e in &mut entries {
            if eval_and_apply_entry(tree, id, e, global_bindings) {
                structural_dirty = true;
            }
        }
        if let Some(db) = tree.get_mut(id).and_then(|c| c.data_binding.as_mut()) {
            db.structural = entries;
        }
    }
    if structural_dirty {
        return true;
    }

    // Pass 2: non-structural bindings (global/collection first, then view so view bindings see updated bags!)
    for pass in 0..2 {
        for &id in &order {
            let mut entries = match tree
                .get_mut(id)
                .and_then(|c| c.data_binding.as_mut())
                .filter(|db| !db.non_structural.is_empty())
            {
                Some(db) => std::mem::take(&mut db.non_structural),
                None => continue,
            };
            for e in &mut entries {
                let is_view = e.binding_type == BindingType::View;
                if (pass == 0 && !is_view) || (pass == 1 && is_view) {
                    eval_and_apply_entry(tree, id, e, global_bindings);
                }
            }
            if let Some(db) = tree.get_mut(id).and_then(|c| c.data_binding.as_mut()) {
                db.non_structural = entries;
            }
        }
    }

    false
}

/// Execute per-tick continuous bindings (`always` / `always_when_visible`, `ScreenView::_updateBindings` `0x74a4c28`).
pub fn run_update_bindings(tree: &mut VisualTree, global_bindings: &IndexMap<String, Value>) {
    let order = tree.per_tick_binding_controls_cached();
    if order.is_empty() {
        return;
    }
    for &id in &order {
        let mut entries = match tree
            .get_mut(id)
            .and_then(|c| c.data_binding.as_mut())
            .filter(|db| !db.per_tick.is_empty())
        {
            Some(db) => std::mem::take(&mut db.per_tick),
            None => continue,
        };
        for e in &mut entries {
            eval_and_apply_entry(tree, id, e, global_bindings);
        }
        if let Some(db) = tree.get_mut(id).and_then(|c| c.data_binding.as_mut()) {
            db.per_tick = entries;
        }
    }
}
