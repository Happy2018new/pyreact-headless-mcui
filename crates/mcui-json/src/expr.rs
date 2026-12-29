//! JsonUI compile-time expression evaluator and recursive `$var` value substitution.
//!
//! Supports the complete Bedrock JsonUI expression language observed across vanilla,
//! `vanilla_netease`, `PyreactMC`, and `pyreact-ore-ui`:
//! - Logical: `not`, `and`, `or`
//! - Comparison: `=`, `==`, `!=`, `>`, `<`, `>=`, `<=` (binds tighter than `not`)
//! - Arithmetic & string concatenation: `+`, `-`, `*`, `/`
//! - Literals: `'single quoted'`, numbers, `true`/`false`, bare identifiers (`default`, `_suffix`, `button.`)
//! - Variables (`$var`) and runtime bindings (`#binding`, preserved intact for runtime evaluation)

use indexmap::IndexMap;
use serde_json::{Map, Number, Value};

use crate::JsonUiError;

const MAX_VAR_RESOLVE_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    LParen,
    RParen,
    Not,
    And,
    Or,
    Eq,
    Neq,
    Gt,
    Lt,
    Gte,
    Lte,
    Plus,
    Minus,
    Star,
    Slash,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Var(String),
    Binding(String),
    Ident(String),
}

#[derive(Debug, Clone)]
struct SpannedToken {
    token: Token,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone)]
enum ExprVal {
    Undefined,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Json(Value),
}

impl ExprVal {
    fn from_json(v: &Value) -> Self {
        match v {
            Value::Null => ExprVal::Undefined,
            Value::Bool(b) => ExprVal::Bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    ExprVal::Int(i)
                } else {
                    ExprVal::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            Value::String(s) => ExprVal::Str(s.clone()),
            other => ExprVal::Json(other.clone()),
        }
    }

    fn into_json(self) -> Option<Value> {
        match self {
            ExprVal::Undefined => None,
            ExprVal::Bool(b) => Some(Value::Bool(b)),
            ExprVal::Int(i) => Some(Value::Number(Number::from(i))),
            ExprVal::Float(f) => Number::from_f64(f).map(Value::Number),
            ExprVal::Str(s) => Some(Value::String(s)),
            ExprVal::Json(v) => Some(v),
        }
    }

    fn as_bool(&self) -> bool {
        match self {
            ExprVal::Undefined => false,
            ExprVal::Bool(b) => *b,
            ExprVal::Int(i) => *i != 0,
            ExprVal::Float(f) => *f != 0.0 && !f.is_nan(),
            ExprVal::Str(s) => !s.is_empty() && s != "false",
            ExprVal::Json(v) => value_is_truthy(v),
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            ExprVal::Int(i) => Some(*i as f64),
            ExprVal::Float(f) => Some(*f),
            ExprVal::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            ExprVal::Str(s) => s.trim().parse::<f64>().ok(),
            ExprVal::Undefined => Some(0.0),
            ExprVal::Json(Value::Number(n)) => n.as_f64(),
            ExprVal::Json(_) => None,
        }
    }

    fn as_concat_string(&self) -> String {
        match self {
            ExprVal::Undefined => String::new(),
            ExprVal::Bool(b) => b.to_string(),
            ExprVal::Int(i) => i.to_string(),
            ExprVal::Float(f) => f.to_string(),
            ExprVal::Str(s) => s.clone(),
            ExprVal::Json(v) => v.to_string(),
        }
    }

    fn equals(&self, other: &ExprVal) -> bool {
        match (self, other) {
            (ExprVal::Undefined, ExprVal::Undefined) => true,
            // Bedrock treats unset variables as empty string / false in comparisons.
            (ExprVal::Undefined, ExprVal::Str(s)) | (ExprVal::Str(s), ExprVal::Undefined) => {
                s.is_empty()
            }
            (ExprVal::Undefined, ExprVal::Bool(b)) | (ExprVal::Bool(b), ExprVal::Undefined) => !*b,
            (ExprVal::Bool(a), ExprVal::Bool(b)) => a == b,
            (ExprVal::Int(a), ExprVal::Int(b)) => a == b,
            (ExprVal::Int(a), ExprVal::Float(b)) => (*a as f64 - *b).abs() < 1e-9,
            (ExprVal::Float(a), ExprVal::Int(b)) => (*a - *b as f64).abs() < 1e-9,
            (ExprVal::Float(a), ExprVal::Float(b)) => (*a - *b).abs() < 1e-9,
            (ExprVal::Str(a), ExprVal::Str(b)) => a == b,
            (ExprVal::Json(a), ExprVal::Json(b)) => a == b,
            _ => false,
        }
    }
}

fn value_is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty() && s != "false",
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Checks if `s` is an exact single variable reference like `"$foo_bar"`.
pub(crate) fn is_exact_var_ref(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'$' {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

fn tokenize(input: &str) -> Result<Vec<SpannedToken>, String> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        match b {
            b'(' => {
                tokens.push(SpannedToken {
                    token: Token::LParen,
                    start,
                    end: i + 1,
                });
                i += 1;
            }
            b')' => {
                tokens.push(SpannedToken {
                    token: Token::RParen,
                    start,
                    end: i + 1,
                });
                i += 1;
            }
            b'+' => {
                tokens.push(SpannedToken {
                    token: Token::Plus,
                    start,
                    end: i + 1,
                });
                i += 1;
            }
            b'-' => {
                tokens.push(SpannedToken {
                    token: Token::Minus,
                    start,
                    end: i + 1,
                });
                i += 1;
            }
            b'*' => {
                tokens.push(SpannedToken {
                    token: Token::Star,
                    start,
                    end: i + 1,
                });
                i += 1;
            }
            b'/' => {
                tokens.push(SpannedToken {
                    token: Token::Slash,
                    start,
                    end: i + 1,
                });
                i += 1;
            }
            b'=' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    i += 2;
                } else {
                    i += 1;
                }
                tokens.push(SpannedToken {
                    token: Token::Eq,
                    start,
                    end: i,
                });
            }
            b'!' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    i += 2;
                    tokens.push(SpannedToken {
                        token: Token::Neq,
                        start,
                        end: i,
                    });
                } else {
                    i += 1;
                    tokens.push(SpannedToken {
                        token: Token::Not,
                        start,
                        end: i,
                    });
                }
            }
            b'>' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    i += 2;
                    tokens.push(SpannedToken {
                        token: Token::Gte,
                        start,
                        end: i,
                    });
                } else {
                    i += 1;
                    tokens.push(SpannedToken {
                        token: Token::Gt,
                        start,
                        end: i,
                    });
                }
            }
            b'<' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    i += 2;
                    tokens.push(SpannedToken {
                        token: Token::Lte,
                        start,
                        end: i,
                    });
                } else {
                    i += 1;
                    tokens.push(SpannedToken {
                        token: Token::Lt,
                        start,
                        end: i,
                    });
                }
            }
            b'\'' => {
                i += 1;
                let mut s = String::new();
                while i < len {
                    let sb = bytes[i];
                    if sb == b'\\' && i + 1 < len {
                        let next = bytes[i + 1];
                        match next {
                            b'\'' => s.push('\''),
                            b'\\' => s.push('\\'),
                            b'n' => s.push('\n'),
                            b'r' => s.push('\r'),
                            b't' => s.push('\t'),
                            other => {
                                s.push('\\');
                                s.push(other as char);
                            }
                        }
                        i += 2;
                    } else if sb == b'\'' {
                        i += 1;
                        break;
                    } else if sb < 0x80 {
                        s.push(sb as char);
                        i += 1;
                    } else {
                        let ch = input[i..].chars().next().unwrap();
                        s.push(ch);
                        i += ch.len_utf8();
                    }
                }
                tokens.push(SpannedToken {
                    token: Token::Str(s),
                    start,
                    end: i,
                });
            }
            b'$' => {
                i += 1;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if i == start + 1 {
                    return Err(format!("bare '$' at byte {}", start));
                }
                tokens.push(SpannedToken {
                    token: Token::Var(input[start..i].to_string()),
                    start,
                    end: i,
                });
            }
            b'#' => {
                i += 1;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                tokens.push(SpannedToken {
                    token: Token::Binding(input[start..i].to_string()),
                    start,
                    end: i,
                });
            }
            b'0'..=b'9' => {
                let mut is_float = false;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i < len && bytes[i] == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit() {
                    is_float = true;
                    i += 1;
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let slice = &input[start..i];
                let tok = if is_float {
                    let f = slice
                        .parse::<f64>()
                        .map_err(|_| format!("invalid float '{}'", slice))?;
                    Token::Float(f)
                } else {
                    let v = slice
                        .parse::<i64>()
                        .map_err(|_| format!("invalid int '{}'", slice))?;
                    Token::Int(v)
                };
                tokens.push(SpannedToken {
                    token: tok,
                    start,
                    end: i,
                });
            }
            _ if b.is_ascii_alphabetic() || b == b'_' || b == b'.' => {
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
                {
                    i += 1;
                }
                let word = &input[start..i];
                let tok = match word {
                    "not" => Token::Not,
                    "and" => Token::And,
                    "or" => Token::Or,
                    "true" => Token::Bool(true),
                    "false" => Token::Bool(false),
                    _ => Token::Ident(word.to_string()),
                };
                tokens.push(SpannedToken {
                    token: tok,
                    start,
                    end: i,
                });
            }
            _ => {
                return Err(format!("unexpected character '{}' at byte {}", b as char, start));
            }
        }
    }

    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
    vars: &'a IndexMap<String, Value>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [SpannedToken], vars: &'a IndexMap<String, Value>, depth: usize) -> Self {
        Self {
            tokens,
            pos: 0,
            vars,
            depth,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|t| &t.token)
    }

    fn advance(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos).map(|t| &t.token);
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_expr(&mut self) -> Result<ExprVal, String> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<ExprVal, String> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.advance();
            let rhs = self.parse_and()?;
            lhs = ExprVal::Bool(lhs.as_bool() || rhs.as_bool());
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<ExprVal, String> {
        let mut lhs = self.parse_not()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.advance();
            let rhs = self.parse_not()?;
            lhs = ExprVal::Bool(lhs.as_bool() && rhs.as_bool());
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> Result<ExprVal, String> {
        if matches!(self.peek(), Some(Token::Not)) {
            self.advance();
            let val = self.parse_not()?;
            return Ok(ExprVal::Bool(!val.as_bool()));
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<ExprVal, String> {
        let mut lhs = self.parse_additive()?;
        loop {
            let op = match self.peek() {
                Some(Token::Eq) => 0,
                Some(Token::Neq) => 1,
                Some(Token::Gt) => 2,
                Some(Token::Lt) => 3,
                Some(Token::Gte) => 4,
                Some(Token::Lte) => 5,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_additive()?;
            let res = match op {
                0 => lhs.equals(&rhs),
                1 => !lhs.equals(&rhs),
                2 => compare_ordered(&lhs, &rhs).map(|o| o.is_gt()).unwrap_or(false),
                3 => compare_ordered(&lhs, &rhs).map(|o| o.is_lt()).unwrap_or(false),
                4 => compare_ordered(&lhs, &rhs).map(|o| o.is_ge()).unwrap_or(false),
                5 => compare_ordered(&lhs, &rhs).map(|o| o.is_le()).unwrap_or(false),
                _ => unreachable!(),
            };
            lhs = ExprVal::Bool(res);
        }
        Ok(lhs)
    }

    fn parse_additive(&mut self) -> Result<ExprVal, String> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.advance();
                    let rhs = self.parse_multiplicative()?;
                    lhs = eval_add(lhs, rhs);
                }
                Some(Token::Minus) => {
                    self.advance();
                    let rhs = self.parse_multiplicative()?;
                    lhs = eval_sub(lhs, rhs);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<ExprVal, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.advance();
                    let rhs = self.parse_unary()?;
                    lhs = eval_mul(lhs, rhs);
                }
                Some(Token::Slash) => {
                    self.advance();
                    let rhs = self.parse_unary()?;
                    lhs = eval_div(lhs, rhs);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<ExprVal, String> {
        match self.peek() {
            Some(Token::Minus) => {
                self.advance();
                let v = self.parse_unary()?;
                match v {
                    ExprVal::Int(i) => Ok(ExprVal::Int(-i)),
                    ExprVal::Float(f) => Ok(ExprVal::Float(-f)),
                    other => Ok(ExprVal::Float(-other.as_f64().unwrap_or(0.0))),
                }
            }
            Some(Token::Plus) => {
                self.advance();
                self.parse_unary()
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<ExprVal, String> {
        match self.advance().cloned() {
            Some(Token::LParen) => {
                let inner = self.parse_expr()?;
                // Tolerate missing ')' at EOF (found in real vanilla Mojang files).
                if matches!(self.peek(), Some(Token::RParen)) {
                    self.advance();
                }
                Ok(inner)
            }
            Some(Token::Bool(b)) => Ok(ExprVal::Bool(b)),
            Some(Token::Int(i)) => Ok(ExprVal::Int(i)),
            Some(Token::Float(f)) => Ok(ExprVal::Float(f)),
            Some(Token::Str(s)) => Ok(ExprVal::Str(s)),
            Some(Token::Ident(s)) => Ok(ExprVal::Str(s)),
            Some(Token::Binding(b)) => Ok(ExprVal::Str(b)),
            Some(Token::Var(name)) => Ok(lookup_var_expr(&name, self.vars, self.depth + 1)),
            Some(other) => Err(format!("unexpected token {:?}", other)),
            None => Err("unexpected end of expression".to_string()),
        }
    }
}

fn compare_ordered(lhs: &ExprVal, rhs: &ExprVal) -> Option<std::cmp::Ordering> {
    if let (ExprVal::Str(a), ExprVal::Str(b)) = (lhs, rhs) {
        return Some(a.cmp(b));
    }
    let a = lhs.as_f64()?;
    let b = rhs.as_f64()?;
    a.partial_cmp(&b)
}

fn eval_add(lhs: ExprVal, rhs: ExprVal) -> ExprVal {
    match (&lhs, &rhs) {
        (ExprVal::Str(_), _) | (_, ExprVal::Str(_)) => {
            ExprVal::Str(format!("{}{}", lhs.as_concat_string(), rhs.as_concat_string()))
        }
        (ExprVal::Int(a), ExprVal::Int(b)) => ExprVal::Int(a.saturating_add(*b)),
        _ => {
            let a = lhs.as_f64().unwrap_or(0.0);
            let b = rhs.as_f64().unwrap_or(0.0);
            ExprVal::Float(a + b)
        }
    }
}

fn eval_sub(lhs: ExprVal, rhs: ExprVal) -> ExprVal {
    match (&lhs, &rhs) {
        (ExprVal::Int(a), ExprVal::Int(b)) => ExprVal::Int(a.saturating_sub(*b)),
        _ => {
            let a = lhs.as_f64().unwrap_or(0.0);
            let b = rhs.as_f64().unwrap_or(0.0);
            ExprVal::Float(a - b)
        }
    }
}

fn eval_mul(lhs: ExprVal, rhs: ExprVal) -> ExprVal {
    match (&lhs, &rhs) {
        (ExprVal::Int(a), ExprVal::Int(b)) => ExprVal::Int(a.saturating_mul(*b)),
        _ => {
            let a = lhs.as_f64().unwrap_or(0.0);
            let b = rhs.as_f64().unwrap_or(0.0);
            ExprVal::Float(a * b)
        }
    }
}

fn eval_div(lhs: ExprVal, rhs: ExprVal) -> ExprVal {
    let a = lhs.as_f64().unwrap_or(0.0);
    let b = rhs.as_f64().unwrap_or(0.0);
    if b.abs() < 1e-12 {
        ExprVal::Float(0.0)
    } else {
        ExprVal::Float(a / b)
    }
}

fn lookup_var_expr(name: &str, vars: &IndexMap<String, Value>, depth: usize) -> ExprVal {
    if depth > MAX_VAR_RESOLVE_DEPTH {
        return ExprVal::Undefined;
    }
    let Some(val) = vars.get(name) else {
        return ExprVal::Undefined;
    };
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if is_exact_var_ref(trimmed) {
                if trimmed == name {
                    return ExprVal::Undefined;
                }
                return lookup_var_expr(trimmed, vars, depth + 1);
            }
            if trimmed.starts_with('(') {
                if let Ok(tokens) = tokenize(trimmed) {
                    let has_binding = tokens
                        .iter()
                        .any(|t| matches!(t.token, Token::Binding(_)));
                    if !has_binding {
                        let mut parser = Parser::new(&tokens, vars, depth + 1);
                        if let Ok(res) = parser.parse_expr() {
                            return res;
                        }
                    }
                }
            }
            ExprVal::Str(s.clone())
        }
        other => ExprVal::from_json(other),
    }
}

/// Evaluates a JsonUI boolean expression (used for `"requires"` and `"ignored"`).
///
/// Undefined `$var` references evaluate to `false` (Bedrock default).
pub fn eval_bool_expr(expr: &str, vars: &IndexMap<String, Value>) -> bool {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "true" {
        return true;
    }
    if trimmed == "false" {
        return false;
    }
    if is_exact_var_ref(trimmed) {
        return lookup_var_expr(trimmed, vars, 0).as_bool();
    }
    let Ok(tokens) = tokenize(trimmed) else {
        return false;
    };
    if tokens.is_empty() {
        return false;
    }
    let mut parser = Parser::new(&tokens, vars, 0);
    match parser.parse_expr() {
        Ok(val) => val.as_bool(),
        Err(_) => false,
    }
}

/// Evaluates an `"ignored"` JSON value (`bool` or expression string).
pub fn eval_ignored(val: &Value, vars: &IndexMap<String, Value>) -> bool {
    match val {
        Value::Bool(b) => *b,
        Value::String(s) => eval_bool_expr(s, vars),
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        _ => false,
    }
}

/// Evaluates a JsonUI compile-time expression to a typed `serde_json::Value`.
pub fn eval_value_expr(expr: &str, vars: &IndexMap<String, Value>) -> Result<Value, JsonUiError> {
    let trimmed = expr.trim();
    let tokens = tokenize(trimmed).map_err(|message| JsonUiError::ExprError {
        expr: expr.to_string(),
        message,
    })?;
    if tokens.is_empty() {
        return Err(JsonUiError::ExprError {
            expr: expr.to_string(),
            message: "empty expression".to_string(),
        });
    }
    let mut parser = Parser::new(&tokens, vars, 0);
    let val = parser.parse_expr().map_err(|message| JsonUiError::ExprError {
        expr: expr.to_string(),
        message,
    })?;
    Ok(val.into_json().unwrap_or(Value::Null))
}

fn format_binding_substitution(val: &Value) -> String {
    match val {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if s.starts_with('#') || s.starts_with('(') {
                s.clone()
            } else {
                format!("'{}'", s)
            }
        }
        other => other.to_string(),
    }
}

fn substitute_vars_in_binding_expr(
    raw: &str,
    tokens: &[SpannedToken],
    vars: &IndexMap<String, Value>,
    depth: usize,
) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0;
    for st in tokens {
        if let Token::Var(ref name) = st.token {
            out.push_str(&raw[cursor..st.start]);
            let resolved = resolve_var_to_value(name, vars, depth + 1);
            match resolved {
                Some(v) => out.push_str(&format_binding_substitution(&v)),
                None => out.push_str(name),
            }
            cursor = st.end;
        }
    }
    out.push_str(&raw[cursor..]);
    out
}

fn resolve_var_to_value(
    name: &str,
    vars: &IndexMap<String, Value>,
    depth: usize,
) -> Option<Value> {
    if depth > MAX_VAR_RESOLVE_DEPTH {
        return None;
    }
    let raw = vars.get(name)?;
    Some(resolve_value_inner(None, raw, vars, depth + 1))
}

fn is_binding_expr_key(key: Option<&str>) -> bool {
    matches!(
        key,
        Some("binding_name") | Some("source_property_name") | Some("target_property_name")
    )
}

fn should_preserve_as_binding_expr(
    key: Option<&str>,
    tokens: &[SpannedToken],
    vars: &IndexMap<String, Value>,
    depth: usize,
) -> bool {
    // 1. Any literal unquoted `#binding` token means this is a runtime binding expression.
    if tokens
        .iter()
        .any(|t| matches!(t.token, Token::Binding(_)))
    {
        return true;
    }
    // 2. Inside a binding property (e.g. `"binding_name": "(not $slider_enabled_binding_name)"`),
    //    if there are logical/comparison ops and a referenced `$var` resolves to a `#binding` string,
    //    substitute `$var` into the expression string instead of collapsing at compile time!
    let has_logic_or_cmp = tokens.iter().any(|t| {
        matches!(
            t.token,
            Token::Not
                | Token::And
                | Token::Or
                | Token::Eq
                | Token::Neq
                | Token::Gt
                | Token::Lt
                | Token::Gte
                | Token::Lte
        )
    });
    if (is_binding_expr_key(key) || has_logic_or_cmp) && has_logic_or_cmp {
        for st in tokens {
            if let Token::Var(ref name) = st.token {
                if let Some(Value::String(s)) = resolve_var_to_value(name, vars, depth + 1) {
                    if s.starts_with('#') {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Resolves a string value against `vars`:
/// - Exact `"$foo"` -> returns the variable's typed JSON `Value` (or keeps `"$foo"` if undefined).
/// - Parenthesized compile-time expression `"($a + 1)"` -> evaluates to typed JSON `Value`.
/// - Runtime `#binding` expression `"(#a and not $touch)"` or `"(not $slider_enabled_binding_name)"` ->
///   substitutes `$var` tokens while leaving `#binding` expressions intact.
/// - Plain strings (e.g. `"100% - 8px"`, `"#item_name"`) -> returned unchanged.
pub fn resolve_string(s: &str, vars: &IndexMap<String, Value>) -> Value {
    resolve_string_inner(None, s, vars, 0)
}

fn resolve_string_inner(
    key: Option<&str>,
    s: &str,
    vars: &IndexMap<String, Value>,
    depth: usize,
) -> Value {
    if depth > MAX_VAR_RESOLVE_DEPTH {
        return Value::String(s.to_string());
    }
    let trimmed = s.trim();
    if is_exact_var_ref(trimmed) {
        return resolve_var_to_value(trimmed, vars, depth + 1)
            .unwrap_or_else(|| Value::String(s.to_string()));
    }

    if trimmed.starts_with('(') && trimmed.contains('$') {
        if let Ok(tokens) = tokenize(trimmed) {
            if !tokens.is_empty() {
                if should_preserve_as_binding_expr(key, &tokens, vars, depth) {
                    return Value::String(substitute_vars_in_binding_expr(
                        trimmed, &tokens, vars, depth,
                    ));
                }
                let mut parser = Parser::new(&tokens, vars, depth + 1);
                if let Ok(val) = parser.parse_expr() {
                    // Accept if parser consumed everything (ignoring extra trailing ')').
                    let all_consumed = tokens[parser.pos..]
                        .iter()
                        .all(|t| matches!(t.token, Token::RParen));
                    if all_consumed {
                        if let Some(jv) = val.into_json() {
                            return jv;
                        }
                    }
                }
            }
        }
    }

    Value::String(s.to_string())
}

/// Recursively resolves all `$var` references and compile-time expressions inside a JSON `Value`,
/// leaving runtime `#binding` expressions intact.
pub fn resolve_value(val: &Value, vars: &IndexMap<String, Value>) -> Value {
    resolve_value_inner(None, val, vars, 0)
}

/// Like `resolve_value`, with property-key awareness (e.g. `bindings`, `button_mappings`, `binding_name`).
pub fn resolve_value_for_key(key: &str, val: &Value, vars: &IndexMap<String, Value>) -> Value {
    resolve_value_inner(Some(key), val, vars, 0)
}

fn resolve_value_inner(
    key: Option<&str>,
    val: &Value,
    vars: &IndexMap<String, Value>,
    depth: usize,
) -> Value {
    if depth > MAX_VAR_RESOLVE_DEPTH {
        return val.clone();
    }
    match val {
        Value::String(s) => resolve_string_inner(key, s, vars, depth),
        Value::Array(arr) => {
            let filter_ignored = matches!(key, Some("button_mappings") | Some("bindings"));
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if filter_ignored {
                    if let Some(obj) = item.as_object() {
                        if let Some(ign) = obj.get("ignored") {
                            if eval_ignored(ign, vars) {
                                continue;
                            }
                        }
                    }
                }
                out.push(resolve_value_inner(None, item, vars, depth + 1));
            }
            Value::Array(out)
        }
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if k == "ignored" && key.is_none() {
                    // Keep resolved bool or skip? Inside nested objects like button_mappings,
                    // ignored items were already filtered above; omit the "ignored" key itself.
                    continue;
                }
                out.insert(k.clone(), resolve_value_inner(Some(k.as_str()), v, vars, depth + 1));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_vars() -> IndexMap<String, Value> {
        let mut m = IndexMap::new();
        m.insert("$touch".into(), json!(false));
        m.insert("$desktop_screen".into(), json!(true));
        m.insert("$slider_direction".into(), json!("horizontal"));
        m.insert("$baseLayer".into(), json!(10));
        m.insert("$panel_prefix".into(), json!("pack"));
        m.insert("$binding_name".into(), json!("visible"));
        m.insert("$slider_enabled_binding_name".into(), json!("#slider_enabled"));
        m.insert("$content_name".into(), json!(""));
        m.insert("$non_empty".into(), json!("hello"));
        m.insert("$color".into(), json!([1.0, 0.5, 0.25]));
        m.insert("$alias_color".into(), json!("$color"));
        m.insert("$negated_var".into(), json!("(not $touch)"));
        m
    }

    #[test]
    fn evaluates_boolean_and_comparison_expressions() {
        let vars = sample_vars();
        assert!(!eval_bool_expr("$touch", &vars));
        assert!(eval_bool_expr("(not $touch)", &vars));
        assert!(eval_bool_expr("($desktop_screen and not $touch)", &vars));
        assert!(eval_bool_expr("($touch or $desktop_screen)", &vars));
        assert!(eval_bool_expr("($slider_direction = 'horizontal')", &vars));
        assert!(!eval_bool_expr("($slider_direction = 'vertical')", &vars));
        assert!(eval_bool_expr("($slider_direction != 'vertical')", &vars));
        assert!(eval_bool_expr("($slider_direction = horizontal)", &vars));
        // `=` must bind tighter than `not`!
        assert!(!eval_bool_expr("(not $content_name = '')", &vars));
        assert!(eval_bool_expr("(not $non_empty = '')", &vars));
        // Undefined vars default to false / empty string.
        assert!(!eval_bool_expr("$undefined_flag", &vars));
        assert!(eval_bool_expr("(not $undefined_flag)", &vars));
        assert!(!eval_bool_expr("(not $undefined_str = '')", &vars));
        // Chained expression var.
        assert!(eval_bool_expr("$negated_var", &vars));
    }

    #[test]
    fn evaluates_arithmetic_and_string_concat() {
        let vars = sample_vars();
        assert_eq!(eval_value_expr("($baseLayer + 5)", &vars).unwrap(), json!(15));
        assert_eq!(eval_value_expr("($baseLayer +2)", &vars).unwrap(), json!(12));
        assert_eq!(eval_value_expr("($baseLayer - 3)", &vars).unwrap(), json!(7));
        assert_eq!(eval_value_expr("($baseLayer * 2)", &vars).unwrap(), json!(20));
        assert_eq!(eval_value_expr("($baseLayer / 4)", &vars).unwrap(), json!(2.5));
        assert!(eval_bool_expr("($baseLayer >= 10 and $baseLayer < 20)", &vars));
        assert_eq!(
            eval_value_expr("('#' + $panel_prefix + _ + $binding_name)", &vars).unwrap(),
            json!("#pack_visible")
        );
        // Tolerates Mojang's occasional missing closing paren.
        assert_eq!(
            eval_value_expr("('#' + $panel_prefix + '_0'", &vars).unwrap(),
            json!("#pack_0")
        );
    }

    #[test]
    fn resolves_typed_values_and_preserves_runtime_bindings() {
        let vars = sample_vars();
        assert_eq!(resolve_string("$alias_color", &vars), json!([1.0, 0.5, 0.25]));
        assert_eq!(resolve_string("$missing_var", &vars), json!("$missing_var"));
        assert_eq!(
            resolve_string("(not #text_edit_selected)", &vars),
            json!("(not #text_edit_selected)")
        );
        assert_eq!(
            resolve_string("(#scroll_bar_visible and not $touch)", &vars),
            json!("(#scroll_bar_visible and not false)")
        );
        assert_eq!(
            resolve_value_for_key(
                "binding_name",
                &json!("(not $slider_enabled_binding_name)"),
                &vars
            ),
            json!("(not #slider_enabled)")
        );
    }
}
