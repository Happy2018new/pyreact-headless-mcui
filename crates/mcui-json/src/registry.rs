//! JsonUI `UiRegistry`, namespace merging, inheritance flattening, variable scoping,
//! all 11 `"modifications"` operations, and screen/template instantiation engine.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::expr::{
    eval_bool_expr, eval_ignored, is_exact_var_ref, resolve_string, resolve_value,
    resolve_value_for_key,
};
use crate::jsonc::{parse_jsonc, parse_jsonc_file};
use crate::packs::{normalize_rel_path, ResourcePackStack};
use crate::JsonUiError;

/// Maximum depth allowed for `@parent` template inheritance chains.
pub const MAX_INHERITANCE_DEPTH: usize = 64;

/// Maximum depth allowed for nested control hierarchies during instantiation.
pub const MAX_CONTROL_DEPTH: usize = 128;

/// A raw template definition stored in `UiRegistry` under `(namespace, name)`.
#[derive(Debug, Clone)]
pub struct TemplateDef {
    /// Owning UI namespace (e.g. `"common"`, `"PyreactBase"`, `"OreUI"`).
    pub namespace: String,
    /// Local template name without `@parent` suffix.
    pub name: String,
    /// Optional raw inheritance target after `@` (e.g. `"common.button"`, `"checkbox_image"`, `"$base"`).
    pub parent: Option<String>,
    /// Preserved raw JSON object body of the template.
    pub body: Map<String, Value>,
}

/// A fully instantiated JsonUI control node with resolved variables, properties, and child tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedControl {
    /// Instantiated control name (e.g. `"scroll_mouse"`, `"display_text"`).
    pub name: String,
    /// Resolved control type (`"screen"`, `"panel"`, `"label"`, `"image"`, `"button"`, `"edit_box"`,
    /// `"slider"`, `"slider_box"`, `"scroll_view"`, `"stack_panel"`, `"grid"`, `"custom"`, etc.).
    pub control_type: String,
    /// Namespace of the most-derived template that produced this control.
    pub namespace: String,
    /// All resolved control properties (with `$var` and compile-time expressions evaluated,
    /// and runtime `#binding` expressions preserved intact).
    pub properties: IndexMap<String, Value>,
    /// Resolved variable scope visible at this control (for diagnostics / downstream factories).
    pub variables: IndexMap<String, Value>,
    /// Instantiated child controls in declaration/modification order (omitting `ignored` children).
    pub children: Vec<ResolvedControl>,
}

impl ResolvedControl {
    /// Returns a direct child by exact name.
    pub fn child(&self, name: &str) -> Option<&ResolvedControl> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Finds a descendant control by slash-separated path (leading `/` optional).
    ///
    /// Example: `"/variables_button_mappings_and_controls/safezone_screen_matrix/inner_matrix/safezone_screen_panel/root_screen_panel"`
    pub fn find_by_path(&self, path: &str) -> Option<&ResolvedControl> {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            return Some(self);
        }
        let mut cur = self;
        for seg in trimmed.split('/') {
            if seg.is_empty() {
                continue;
            }
            cur = cur.child(seg)?;
        }
        Some(cur)
    }

    /// Returns a resolved property by key.
    pub fn prop(&self, key: &str) -> Option<&Value> {
        self.properties.get(key)
    }

    /// Returns a resolved variable by `$name`.
    pub fn var(&self, key: &str) -> Option<&Value> {
        self.variables.get(key)
    }
}

/// Returns standard Bedrock / NetEase 3.11 built-in environment variables for PC (`touch = false`)
/// or Touch/Pocket (`touch = true`) instantiation.
pub fn default_env_vars(touch: bool) -> IndexMap<String, Value> {
    let mut env = IndexMap::new();
    env.insert("$touch".to_string(), json!(touch));
    env.insert("$mouse".to_string(), json!(!touch));
    env.insert("$desktop_screen".to_string(), json!(!touch));
    env.insert("$pocket_screen".to_string(), json!(touch));
    env.insert("$is_desktop".to_string(), json!(!touch));
    env.insert("$win10_edition".to_string(), json!(!touch));
    env.insert("$pocket_edition".to_string(), json!(touch));
    env.insert("$is_netease".to_string(), json!(true));
    env.insert("$is_holographic".to_string(), json!(false));
    env.insert("$education_edition".to_string(), json!(false));
    env.insert("$console_edition".to_string(), json!(false));
    env.insert("$is_pregame".to_string(), json!(false));
    env.insert("$trial".to_string(), json!(false));
    env.insert("$pre_release".to_string(), json!(false));
    env.insert("$top_vertical_safezone_size".to_string(), json!(["100%", 0]));
    env.insert(
        "$bottom_vertical_safezone_size".to_string(),
        json!(["100%", 0]),
    );
    env.insert(
        "$left_horizontal_safezone_size".to_string(),
        json!([0, "100%"]),
    );
    env.insert(
        "$right_horizontal_safezone_size".to_string(),
        json!([0, "100%"]),
    );
    env
}

/// Splits a raw template key `"local@parent"` into `(local, Some(parent))` or `(key, None)`.
fn split_template_key(key: &str) -> (&str, Option<&str>) {
    if let Some(pos) = key.find('@') {
        (&key[..pos], Some(&key[pos + 1..]))
    } else {
        (key, None)
    }
}

/// Splits a qualified template reference `"ns.template"` (or relative `"template"`)
/// into `(namespace, template_name)`.
fn split_qualified_ref<'a>(reference: &'a str, default_ns: &'a str) -> (&'a str, &'a str) {
    let stripped = reference.strip_prefix('@').unwrap_or(reference);
    if let Some(dot) = stripped.find('.') {
        (&stripped[..dot], &stripped[dot + 1..])
    } else {
        (default_ns, stripped)
    }
}

/// Extracts `(var_name, is_default)` from a `$var` or `$var|default` key.
fn parse_var_key(key: &str) -> Option<(&str, bool)> {
    if !key.starts_with('$') {
        return None;
    }
    if let Some(base) = key.strip_suffix("|default") {
        Some((base, true))
    } else {
        Some((key, false))
    }
}

#[derive(Debug, Clone)]
struct VarDef {
    value: Value,
    is_default: bool,
}

#[derive(Debug, Clone)]
struct ControlEntry {
    key: String,
    body: Map<String, Value>,
    source_ns: String,
}

impl ControlEntry {
    fn from_json(val: &Value, source_ns: &str) -> Option<Self> {
        let obj = val.as_object()?;
        let (k, v) = obj.iter().next()?;
        let body = v.as_object().cloned().unwrap_or_default();
        Some(Self {
            key: k.clone(),
            body,
            source_ns: source_ns.to_string(),
        })
    }

    fn to_json(&self) -> Value {
        let mut outer = Map::with_capacity(1);
        outer.insert(self.key.clone(), Value::Object(self.body.clone()));
        Value::Object(outer)
    }

    fn local_name(&self) -> &str {
        split_template_key(&self.key).0
    }
}

/// Registry of global UI variables and namespace template definitions loaded from resource packs.
#[derive(Debug, Clone, Default)]
pub struct UiRegistry {
    global_vars: IndexMap<String, Value>,
    namespaces: IndexMap<String, IndexMap<String, TemplateDef>>,
    loaded_files: Vec<PathBuf>,
}

impl UiRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads `_global_variables.json` and all `_ui_defs.json` UI files bottom-up across `stack`.
    ///
    /// Follows real Bedrock pack-loading semantics:
    /// 1. Merges `ui/_global_variables.json` from lowest to highest pack priority.
    /// 2. Collects the deduplicated union of `ui_defs` paths from all `ui/_ui_defs.json` files
    ///    bottom-up.
    /// 3. For each pack from lowest to highest priority, loads every listed UI file that exists
    ///    in that pack (skipping files declared in another pack's `_ui_defs.json` that don't
    ///    exist on disk in this pack, e.g. `vanilla_netease/ui/gameplay_common.json`).
    pub fn from_pack_stack(stack: &ResourcePackStack) -> Result<Self, JsonUiError> {
        let mut reg = Self::new();

        // 1. Load global variables bottom-up.
        for gv_path in stack.resolve_all_files("ui/_global_variables.json") {
            reg.load_global_variables_file(&gv_path)?;
        }

        // 2. Collect deduplicated union of ui_defs bottom-up.
        let mut ui_def_paths: IndexSet<String> = IndexSet::new();
        for defs_path in stack.resolve_all_files("ui/_ui_defs.json") {
            let val = parse_jsonc_file(&defs_path)?;
            if let Some(arr) = val.get("ui_defs").and_then(Value::as_array) {
                for item in arr {
                    if let Some(rel) = item.as_str() {
                        ui_def_paths.insert(normalize_rel_path(rel));
                    }
                }
            }
        }

        // 3. Load matching files from each pack bottom-up (lowest priority -> highest priority).
        for pack in stack.packs().iter().rev() {
            for rel in &ui_def_paths {
                let mut candidate = pack.clone();
                for seg in rel.split('/') {
                    if !seg.is_empty() && seg != "." {
                        candidate.push(seg);
                    }
                }
                if candidate.is_file() {
                    reg.load_ui_file(&candidate)?;
                }
            }
        }

        Ok(reg)
    }

    /// Parses and merges global variables from a JSONC string.
    pub fn load_global_variables_str(&mut self, jsonc: &str) -> Result<(), JsonUiError> {
        let val = parse_jsonc(jsonc)?;
        self.merge_global_variables(&val);
        Ok(())
    }

    /// Reads and merges global variables from a JSONC file on disk.
    pub fn load_global_variables_file(&mut self, path: &Path) -> Result<(), JsonUiError> {
        let val = parse_jsonc_file(path)?;
        self.merge_global_variables(&val);
        self.loaded_files.push(path.to_path_buf());
        Ok(())
    }

    fn merge_global_variables(&mut self, val: &Value) {
        if let Some(obj) = val.as_object() {
            for (k, v) in obj {
                if let Some((var_name, is_default)) = parse_var_key(k) {
                    if is_default && self.global_vars.contains_key(var_name) {
                        continue;
                    }
                    self.global_vars.insert(var_name.to_string(), v.clone());
                }
            }
        }
    }

    /// Parses and merges a UI JSONC definition string into the registry.
    /// Returns the file's `"namespace"` if declared.
    pub fn load_ui_str(&mut self, jsonc: &str) -> Result<Option<String>, JsonUiError> {
        let val = parse_jsonc(jsonc)?;
        Ok(self.load_ui_value(&val))
    }

    /// Reads, parses, and merges a UI JSONC file from disk into the registry.
    /// Returns the file's `"namespace"` if declared.
    pub fn load_ui_file(&mut self, path: &Path) -> Result<Option<String>, JsonUiError> {
        let val = parse_jsonc_file(path)?;
        let ns = self.load_ui_value(&val);
        self.loaded_files.push(path.to_path_buf());
        Ok(ns)
    }

    fn load_ui_value(&mut self, val: &Value) -> Option<String> {
        let obj = val.as_object()?;
        let ns = obj.get("namespace").and_then(Value::as_str)?.to_string();
        let ns_table = self.namespaces.entry(ns.clone()).or_default();

        for (raw_key, raw_val) in obj {
            if raw_key == "namespace" {
                continue;
            }
            let Some(body) = raw_val.as_object() else {
                continue;
            };
            let (name, parent) = split_template_key(raw_key);
            let new_def = TemplateDef {
                namespace: ns.clone(),
                name: name.to_string(),
                parent: parent.map(ToString::to_string),
                body: body.clone(),
            };

            // Cross-pack overlay semantics:
            // - If the higher-priority definition specifies `@parent` or `"type"` (full redefinition,
            //   as in `vanilla_netease/ui/ui_common.json` and `pyreact-ore-ui/ui/PyreactBase.json`),
            //   replace the lower pack's definition cleanly.
            // - If it has NO `@parent` and NO `"type"` and an existing definition already exists
            //   (classic Bedrock resource-pack patch overlay), merge/patch onto the existing def!
            if let Some(existing) = ns_table.get_mut(name) {
                if new_def.parent.is_some() || new_def.body.contains_key("type") {
                    *existing = new_def;
                } else {
                    merge_overlay_body(&mut existing.body, &new_def.body);
                }
            } else {
                ns_table.insert(name.to_string(), new_def);
            }
        }

        Some(ns)
    }

    pub fn global_vars(&self) -> &IndexMap<String, Value> {
        &self.global_vars
    }

    pub fn namespaces(&self) -> &IndexMap<String, IndexMap<String, TemplateDef>> {
        &self.namespaces
    }

    pub fn loaded_files(&self) -> &[PathBuf] {
        &self.loaded_files
    }

    pub fn has_namespace(&self, ns: &str) -> bool {
        self.namespaces.contains_key(ns)
    }

    pub fn get_template(&self, ns: &str, name: &str) -> Option<&TemplateDef> {
        self.namespaces.get(ns)?.get(name)
    }

    /// Resolves a non-control template object (such as an animation definition like
    /// `common.anim_scrollbar_box_fadeout`) with inheritance flattening and variable resolution.
    pub fn resolve_template_object(
        &self,
        ns: &str,
        name: &str,
        env_vars: &IndexMap<String, Value>,
    ) -> Result<IndexMap<String, Value>, JsonUiError> {
        let mut base_vars = self.global_vars.clone();
        for (k, v) in env_vars {
            base_vars.insert(k.clone(), v.clone());
        }
        let flat = self.flatten_inheritance(Some((ns, name)), None, &base_vars, true)?;
        let scope = build_scope(&base_vars, &flat.var_defs, &flat.variables_blocks);
        let mut out = IndexMap::new();
        for (k, v) in &flat.props {
            out.insert(k.clone(), resolve_value_for_key(k, v, &scope));
        }
        Ok(out)
    }

    /// Instantiates a screen definition `"namespace.screen_template"` (e.g. `"PyreactBase.safeAreaProbe"`
    /// or `"PyreactBase.navigatorScreen00"`) with `global_vars` + `env_vars`.
    pub fn instantiate_screen(
        &self,
        screen_def: &str,
        env_vars: &IndexMap<String, Value>,
    ) -> Result<ResolvedControl, JsonUiError> {
        let stripped = screen_def.strip_prefix('@').unwrap_or(screen_def);
        let Some((ns, tmpl)) = stripped.split_once('.') else {
            return Err(JsonUiError::InvalidScreenDef(screen_def.to_string()));
        };
        if ns.is_empty() || tmpl.is_empty() {
            return Err(JsonUiError::InvalidScreenDef(screen_def.to_string()));
        }

        let mut merged_vars = self.global_vars.clone();
        for (k, v) in env_vars {
            merged_vars.insert(k.clone(), v.clone());
        }

        match self.instantiate_control_internal(
            Some((ns, tmpl)),
            None,
            tmpl,
            &merged_vars,
            true,
            0,
        )? {
            Some(ctrl) => Ok(ctrl),
            None => Err(JsonUiError::RootTemplateIgnored {
                namespace: ns.to_string(),
                template: tmpl.to_string(),
            }),
        }
    }

    /// Instantiates a template `ns.template` with control name `name` and `inherited_vars`
    /// (falling back to `global_vars` for variables not already in `inherited_vars`).
    ///
    /// Returns `Ok(None)` if the template evaluates `"ignored"` to `true`.
    pub fn instantiate_template(
        &self,
        ns: &str,
        template: &str,
        name: &str,
        inherited_vars: &IndexMap<String, Value>,
    ) -> Result<Option<ResolvedControl>, JsonUiError> {
        let mut merged_vars = self.global_vars.clone();
        for (k, v) in inherited_vars {
            merged_vars.insert(k.clone(), v.clone());
        }
        self.instantiate_control_internal(
            Some((ns, template)),
            None,
            name,
            &merged_vars,
            true,
            0,
        )
    }

    fn instantiate_control_internal(
        &self,
        template_ref: Option<(&str, &str)>,
        inline_layer: Option<(&Map<String, Value>, &str)>,
        control_name: &str,
        inherited_vars: &IndexMap<String, Value>,
        strict_root: bool,
        control_depth: usize,
    ) -> Result<Option<ResolvedControl>, JsonUiError> {
        if control_depth > MAX_CONTROL_DEPTH {
            return Err(JsonUiError::DepthLimitExceeded(control_name.to_string()));
        }

        let flat = self.flatten_inheritance(template_ref, inline_layer, inherited_vars, strict_root)?;

        // Compute effective variable scope for this control.
        let scope = build_scope(inherited_vars, &flat.var_defs, &flat.variables_blocks);

        // Evaluate `ignored` after `variables` blocks so conditional vars can drive `ignored`.
        if let Some(ref ign) = flat.ignored {
            if eval_ignored(ign, &scope) {
                return Ok(None);
            }
        }

        // Resolve properties (separating `type` into `control_type`).
        let mut control_type = String::from("panel");
        let mut properties = IndexMap::with_capacity(flat.props.len());
        for (k, v) in &flat.props {
            let resolved = resolve_value_for_key(k, v, &scope);
            if k == "type" {
                if let Some(t) = resolved.as_str() {
                    control_type = t.to_string();
                }
            } else {
                properties.insert(k.clone(), resolved);
            }
        }

        // Instantiate child controls in order, skipping any that evaluate `ignored` -> true
        // or empty/unresolved optional dynamic template slots.
        let mut children = Vec::with_capacity(flat.controls.len());
        for entry in &flat.controls {
            if let Some(child) = self.instantiate_child_entry(entry, &scope, control_depth + 1)? {
                children.push(child);
            }
        }

        Ok(Some(ResolvedControl {
            name: control_name.to_string(),
            control_type,
            namespace: flat.namespace,
            properties,
            variables: scope,
            children,
        }))
    }

    fn instantiate_child_entry(
        &self,
        entry: &ControlEntry,
        parent_scope: &IndexMap<String, Value>,
        control_depth: usize,
    ) -> Result<Option<ResolvedControl>, JsonUiError> {
        // Handle dynamic full-key variable references like `{"$button_layout": {}}` where
        // `$button_layout` expands to `"ok_button@ns.tmpl"`.
        let effective_key = if !entry.key.contains('@') && is_exact_var_ref(entry.key.trim()) {
            match resolve_string(entry.key.trim(), parent_scope) {
                Value::String(s) if !s.is_empty() && !is_exact_var_ref(s.trim()) => s,
                _ => {
                    // Unresolved optional full-key variable slot -> omit if no inline `type`.
                    if !entry.body.contains_key("type") {
                        return Ok(None);
                    }
                    entry.key.clone()
                }
            }
        } else {
            entry.key.clone()
        };

        let (raw_name, raw_tmpl_opt) = split_template_key(&effective_key);

        // Resolve dynamic control name (e.g. `"$scroll_view_name"`, `"$text_edit_text_control"`).
        let resolved_name = match resolve_string(raw_name, parent_scope) {
            Value::String(s) if !s.is_empty() => s,
            other if !other.is_null() => value_to_name(&other),
            _ => raw_name.to_string(),
        };

        if let Some(raw_tmpl) = raw_tmpl_opt {
            // Resolve dynamic template name (e.g. `"$screen_content"`, `"$scrolling_content"`).
            let resolved_tmpl = match resolve_string(raw_tmpl, parent_scope) {
                Value::String(s) => s,
                _ => raw_tmpl.to_string(),
            };
            let trimmed_tmpl = resolved_tmpl.trim().strip_prefix('@').unwrap_or(resolved_tmpl.trim());

            // Empty or unresolved `$var` dynamic template slot: omit cleanly if no inline `type`.
            if trimmed_tmpl.is_empty() || is_exact_var_ref(trimmed_tmpl) {
                if entry.body.contains_key("type") {
                    return self.instantiate_control_internal(
                        None,
                        Some((&entry.body, &entry.source_ns)),
                        &resolved_name,
                        parent_scope,
                        false,
                        control_depth,
                    );
                }
                return Ok(None);
            }

            let (target_ns, target_name) = split_qualified_ref(trimmed_tmpl, &entry.source_ns);
            if self.get_template(target_ns, target_name).is_none() {
                // Missing optional child template: if inline body has `type`, instantiate inline;
                // otherwise omit cleanly (matching Bedrock behavior for optional/missing child defs).
                if entry.body.contains_key("type") {
                    return self.instantiate_control_internal(
                        None,
                        Some((&entry.body, &entry.source_ns)),
                        &resolved_name,
                        parent_scope,
                        false,
                        control_depth,
                    );
                }
                return Ok(None);
            }

            self.instantiate_control_internal(
                Some((target_ns, target_name)),
                Some((&entry.body, &entry.source_ns)),
                &resolved_name,
                parent_scope,
                false,
                control_depth,
            )
        } else {
            self.instantiate_control_internal(
                None,
                Some((&entry.body, &entry.source_ns)),
                &resolved_name,
                parent_scope,
                false,
                control_depth,
            )
        }
    }

    fn flatten_inheritance(
        &self,
        template_ref: Option<(&str, &str)>,
        inline_layer: Option<(&Map<String, Value>, &str)>,
        inherited_vars: &IndexMap<String, Value>,
        strict_root: bool,
    ) -> Result<FlattenedControl, JsonUiError> {
        let mut chain: Vec<(&Map<String, Value>, String)> = Vec::new();
        let mut visited: HashSet<(String, String)> = HashSet::new();

        if let Some((start_ns, start_name)) = template_ref {
            let mut cur_ns = start_ns.to_string();
            let mut cur_name = start_name.to_string();
            let mut depth = 0usize;

            loop {
                if depth > MAX_INHERITANCE_DEPTH {
                    return Err(JsonUiError::DepthLimitExceeded(format!(
                        "{}.{}",
                        cur_ns, cur_name
                    )));
                }
                if !visited.insert((cur_ns.clone(), cur_name.clone())) {
                    return Err(JsonUiError::DepthLimitExceeded(format!(
                        "{}.{}",
                        cur_ns, cur_name
                    )));
                }

                let Some(def) = self.get_template(&cur_ns, &cur_name) else {
                    if depth == 0 && strict_root {
                        return Err(JsonUiError::TemplateNotFound {
                            namespace: cur_ns,
                            template: cur_name,
                        });
                    }
                    break;
                };

                chain.push((&def.body, def.namespace.clone()));

                let Some(ref raw_parent) = def.parent else {
                    break;
                };
                let resolved_parent = match resolve_string(raw_parent, inherited_vars) {
                    Value::String(s) => s,
                    _ => raw_parent.clone(),
                };
                let trimmed = resolved_parent.trim();
                if trimmed.is_empty() || is_exact_var_ref(trimmed) {
                    break;
                }
                let (pns, pname) = split_qualified_ref(trimmed, &def.namespace);
                cur_ns = pns.to_string();
                cur_name = pname.to_string();
                depth += 1;
            }
        }

        // Order base -> most-derived, then append inline override layer if present.
        chain.reverse();
        if let Some((body, ns)) = inline_layer {
            chain.push((body, ns.to_string()));
        }

        let mut flat = FlattenedControl {
            namespace: chain
                .last()
                .map(|(_, ns)| ns.clone())
                .unwrap_or_default(),
            props: IndexMap::new(),
            var_defs: IndexMap::new(),
            variables_blocks: Vec::new(),
            controls: Vec::new(),
            ignored: None,
        };

        for (body, layer_ns) in chain {
            apply_layer_to_flat(&mut flat, body, &layer_ns);
        }

        Ok(flat)
    }
}

struct FlattenedControl {
    namespace: String,
    props: IndexMap<String, Value>,
    var_defs: IndexMap<String, VarDef>,
    variables_blocks: Vec<Map<String, Value>>,
    controls: Vec<ControlEntry>,
    ignored: Option<Value>,
}

/// Applies one inheritance layer (from base to derived) onto `flat`.
///
/// NOTE on `"controls"` in `@` inheritance:
/// Verified across Mojang's official vanilla JSON UI (`online_safety_screen.json`,
/// `trade_screen.json`, `command_block_screen.json`, `general_section.json`, `ui_common.json`)
/// AND `pyreact-ore-ui/resource_pack/ui/OreUI.json` (`scroll_mouse_only`, `scroll_touch_only`,
/// `input`, `navigation_selected`): when a derived control explicitly specifies `"controls": [...]`,
/// it REPLACES the base control's `"controls"` array. Incremental mutations on inherited arrays
/// use `"modifications"` (all 11 Bedrock operations are applied right below!).
fn apply_layer_to_flat(flat: &mut FlattenedControl, body: &Map<String, Value>, layer_ns: &str) {
    for (k, v) in body {
        if let Some((var_name, is_default)) = parse_var_key(k) {
            flat.var_defs.insert(
                var_name.to_string(),
                VarDef {
                    value: v.clone(),
                    is_default,
                },
            );
        } else if k == "ignored" {
            flat.ignored = Some(v.clone());
        } else if k == "controls" {
            if let Some(arr) = v.as_array() {
                flat.controls = arr
                    .iter()
                    .filter_map(|item| ControlEntry::from_json(item, layer_ns))
                    .collect();
            }
        } else if k == "variables" {
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(obj) = item.as_object() {
                        flat.variables_blocks.push(obj.clone());
                    }
                }
            }
        } else if k == "modifications" {
            // Applied after this layer's own base properties are set (below).
            continue;
        } else if k == "property_bag" {
            if let (Some(Value::Object(existing)), Some(new_obj)) =
                (flat.props.get_mut("property_bag"), v.as_object())
            {
                for (pk, pv) in new_obj {
                    existing.insert(pk.clone(), pv.clone());
                }
            } else {
                flat.props.insert(k.clone(), v.clone());
            }
        } else {
            flat.props.insert(k.clone(), v.clone());
        }
    }

    if let Some(mods) = body.get("modifications").and_then(Value::as_array) {
        for m in mods {
            if let Some(mod_obj) = m.as_object() {
                apply_modification(flat, mod_obj, layer_ns);
            }
        }
    }
}

/// Merges a cross-pack partial overlay (a higher-priority pack patching an existing template
/// without `@parent` and without `"type"`) onto an existing template body.
///
/// Here `"controls"` merges in-place by control name (before `@`) or appends if new,
/// and `"modifications"` / `"variables"` append in order.
fn merge_overlay_body(target: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (k, v) in patch {
        if k == "controls" {
            if let Some(patch_arr) = v.as_array() {
                let target_arr = target
                    .entry("controls".to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Some(arr) = target_arr.as_array_mut() {
                    merge_controls_array_in_place(arr, patch_arr);
                }
            }
        } else if k == "modifications" || k == "variables" {
            if let Some(patch_arr) = v.as_array() {
                let target_arr = target
                    .entry(k.clone())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Some(arr) = target_arr.as_array_mut() {
                    arr.extend(patch_arr.iter().cloned());
                }
            }
        } else if k == "property_bag" {
            if let (Some(Value::Object(existing)), Some(new_obj)) =
                (target.get_mut("property_bag"), v.as_object())
            {
                for (pk, pv) in new_obj {
                    existing.insert(pk.clone(), pv.clone());
                }
            } else {
                target.insert(k.clone(), v.clone());
            }
        } else {
            target.insert(k.clone(), v.clone());
        }
    }
}

/// Merges child controls into a parent controls array preserving order:
/// child controls with matching local name (before `@`) override in-place, else append.
fn merge_controls_array_in_place(parent_arr: &mut Vec<Value>, child_arr: &[Value]) {
    for child_item in child_arr {
        let Some(child_name) = control_item_local_name(child_item) else {
            parent_arr.push(child_item.clone());
            continue;
        };
        if let Some(pos) = parent_arr
            .iter()
            .position(|p| control_item_local_name(p) == Some(child_name))
        {
            parent_arr[pos] = child_item.clone();
        } else {
            parent_arr.push(child_item.clone());
        }
    }
}

fn control_item_local_name(item: &Value) -> Option<&str> {
    let obj = item.as_object()?;
    let key = obj.keys().next()?;
    Some(split_template_key(key).0)
}

/// Builds the resolved variable scope for a control:
/// 1. Starts from `inherited_vars`.
/// 2. Applies `var_defs`: `$foo|default` only sets `$foo` if NOT in `inherited_vars`;
///    plain `$foo` always sets/overrides `$foo` (resolving self-references like
///    `"$slider_box_size": "$slider_box_size"` against `inherited_vars` first!).
/// 3. Evaluates `"variables": [{ "requires": "...", ... }]` blocks in order.
/// 4. Resolves chained `$var` / compile-time expressions within the resulting scope.
fn build_scope(
    inherited_vars: &IndexMap<String, Value>,
    var_defs: &IndexMap<String, VarDef>,
    variables_blocks: &[Map<String, Value>],
) -> IndexMap<String, Value> {
    let mut scope = inherited_vars.clone();

    for (var_name, def) in var_defs {
        if def.is_default && inherited_vars.contains_key(var_name) {
            continue;
        }
        let val = resolve_self_ref(var_name, &def.value, inherited_vars);
        scope.insert(var_name.clone(), val);
    }

    for block in variables_blocks {
        let req_ok = match block.get("requires") {
            Some(Value::String(expr)) => eval_bool_expr(expr, &scope),
            Some(Value::Bool(b)) => *b,
            None => true,
            _ => false,
        };
        if !req_ok {
            continue;
        }
        let pre_block = scope.clone();
        for (k, v) in block {
            if k == "requires" {
                continue;
            }
            if let Some((var_name, is_default)) = parse_var_key(k) {
                if is_default && pre_block.contains_key(var_name) {
                    continue;
                }
                let val = resolve_self_ref(var_name, v, &pre_block);
                scope.insert(var_name.to_string(), val);
            }
        }
    }

    // Resolve variable-to-variable chains in the finalized scope so descendants see concrete values.
    let snapshot = scope.clone();
    for (k, v) in scope.iter_mut() {
        let resolved = resolve_value(v, &snapshot);
        // Avoid replacing a valid self-name with an undefined cycle.
        if resolved != Value::String(k.clone()) {
            *v = resolved;
        }
    }

    scope
}

/// Resolves direct self-references (e.g. `"$slider_box_size": "$slider_box_size"` or
/// `"$layer": "($layer + 1)"`) against `prev_scope` before writing into `scope`.
fn resolve_self_ref(
    var_name: &str,
    raw_val: &Value,
    prev_scope: &IndexMap<String, Value>,
) -> Value {
    if let Value::String(s) = raw_val {
        let trimmed = s.trim();
        if trimmed == var_name {
            if let Some(prev) = prev_scope.get(var_name) {
                return prev.clone();
            }
        } else if trimmed.starts_with('(') && trimmed.contains(var_name) {
            return resolve_string(trimmed, prev_scope);
        }
    }
    raw_val.clone()
}

fn value_to_name(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Bedrock JSON UI `"modifications"` Engine (All 11 Operations)
// ---------------------------------------------------------------------------

fn apply_modification(
    flat: &mut FlattenedControl,
    mod_obj: &Map<String, Value>,
    layer_ns: &str,
) {
    let array_name = mod_obj
        .get("array_name")
        .and_then(Value::as_str)
        .unwrap_or("controls");
    let operation = match mod_obj.get("operation").and_then(Value::as_str) {
        Some(op) => op,
        None => return,
    };

    match array_name {
        "controls" => apply_mod_on_controls(&mut flat.controls, operation, mod_obj, layer_ns),
        "variables" => {
            let mut vals: Vec<Value> = flat
                .variables_blocks
                .iter()
                .cloned()
                .map(Value::Object)
                .collect();
            apply_mod_on_json_array(&mut vals, operation, mod_obj, false);
            flat.variables_blocks = vals
                .into_iter()
                .filter_map(|v| match v {
                    Value::Object(m) => Some(m),
                    _ => None,
                })
                .collect();
        }
        "bindings" | "button_mappings" => {
            let entry = flat
                .props
                .entry(array_name.to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = entry.as_array_mut() {
                apply_mod_on_json_array(arr, operation, mod_obj, false);
            }
        }
        other => {
            let entry = flat
                .props
                .entry(other.to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = entry.as_array_mut() {
                apply_mod_on_json_array(arr, operation, mod_obj, false);
            }
        }
    }
}

fn extract_mod_values(mod_obj: &Map<String, Value>) -> Vec<Value> {
    match mod_obj.get("value") {
        Some(Value::Array(arr)) => arr.clone(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    }
}

fn json_subset_matches(haystack: &Value, needle: &Value) -> bool {
    match (haystack, needle) {
        (Value::Object(h), Value::Object(n)) => n
            .iter()
            .all(|(k, nv)| h.get(k).map(|hv| json_subset_matches(hv, nv)).unwrap_or(false)),
        _ => haystack == needle,
    }
}

fn control_entry_matches_name(entry: &ControlEntry, target_name: &str) -> bool {
    let target_local = split_template_key(target_name).0;
    entry.key == target_name || entry.local_name() == target_name || entry.local_name() == target_local
}

fn find_control_primary(controls: &[ControlEntry], mod_obj: &Map<String, Value>) -> Option<usize> {
    if let Some(name) = mod_obj.get("control_name").and_then(Value::as_str) {
        return controls
            .iter()
            .position(|c| control_entry_matches_name(c, name));
    }
    if let Some(where_val) = mod_obj.get("where") {
        return controls
            .iter()
            .position(|c| match_control_where(c, where_val));
    }
    None
}

fn find_control_secondary(controls: &[ControlEntry], mod_obj: &Map<String, Value>) -> Option<usize> {
    if let Some(name) = mod_obj.get("target_control_name").and_then(Value::as_str) {
        return controls
            .iter()
            .position(|c| control_entry_matches_name(c, name));
    }
    if let Some(target) = mod_obj.get("target") {
        if let Some(name) = target.as_str() {
            return controls
                .iter()
                .position(|c| control_entry_matches_name(c, name));
        }
        return controls
            .iter()
            .position(|c| match_control_where(c, target));
    }
    None
}

fn match_control_where(entry: &ControlEntry, where_val: &Value) -> bool {
    if let Some(name) = where_val.as_str() {
        return control_entry_matches_name(entry, name);
    }
    let full_json = entry.to_json();
    if json_subset_matches(&full_json, where_val) {
        return true;
    }
    // Also allow matching properties directly inside the control's body or by local name key.
    if let Some(wobj) = where_val.as_object() {
        if wobj.len() == 1 {
            if let Some((wk, wv)) = wobj.iter().next() {
                if control_entry_matches_name(entry, wk)
                    && json_subset_matches(&Value::Object(entry.body.clone()), wv)
                {
                    return true;
                }
            }
        }
        if json_subset_matches(&Value::Object(entry.body.clone()), where_val) {
            return true;
        }
    }
    false
}

fn apply_mod_on_controls(
    controls: &mut Vec<ControlEntry>,
    operation: &str,
    mod_obj: &Map<String, Value>,
    layer_ns: &str,
) {
    let parse_items = || -> Vec<ControlEntry> {
        extract_mod_values(mod_obj)
            .iter()
            .filter_map(|v| ControlEntry::from_json(v, layer_ns))
            .collect()
    };

    match operation {
        "insert_front" => {
            let items = parse_items();
            controls.splice(0..0, items);
        }
        "insert_back" => {
            controls.extend(parse_items());
        }
        "insert_after" => {
            if let Some(idx) = find_control_primary(controls, mod_obj) {
                let items = parse_items();
                controls.splice((idx + 1)..(idx + 1), items);
            }
        }
        "insert_before" => {
            if let Some(idx) = find_control_primary(controls, mod_obj) {
                let items = parse_items();
                controls.splice(idx..idx, items);
            }
        }
        "replace" => {
            if let Some(idx) = find_control_primary(controls, mod_obj) {
                let items = parse_items();
                controls.splice(idx..=idx, items);
            }
        }
        "remove" => {
            if let Some(idx) = find_control_primary(controls, mod_obj) {
                controls.remove(idx);
            }
        }
        "move_front" => {
            if let Some(idx) = find_control_primary(controls, mod_obj)
                .or_else(|| find_control_secondary(controls, mod_obj))
            {
                let item = controls.remove(idx);
                controls.insert(0, item);
            }
        }
        "move_back" => {
            if let Some(idx) = find_control_primary(controls, mod_obj)
                .or_else(|| find_control_secondary(controls, mod_obj))
            {
                let item = controls.remove(idx);
                controls.push(item);
            }
        }
        "move_after" => {
            // Moves `target` to sit immediately after `where`/`control_name`.
            if let (Some(anchor_idx), Some(src_idx)) = (
                find_control_primary(controls, mod_obj),
                find_control_secondary(controls, mod_obj),
            ) {
                if anchor_idx != src_idx {
                    let item = controls.remove(src_idx);
                    let insert_idx = if src_idx < anchor_idx {
                        anchor_idx
                    } else {
                        anchor_idx + 1
                    };
                    controls.insert(insert_idx, item);
                }
            }
        }
        "move_before" => {
            // Moves `target` to sit immediately before `where`/`control_name`.
            if let (Some(anchor_idx), Some(src_idx)) = (
                find_control_primary(controls, mod_obj),
                find_control_secondary(controls, mod_obj),
            ) {
                if anchor_idx != src_idx {
                    let item = controls.remove(src_idx);
                    let insert_idx = if src_idx < anchor_idx {
                        anchor_idx - 1
                    } else {
                        anchor_idx
                    };
                    controls.insert(insert_idx, item);
                }
            }
        }
        "swap" => {
            if let (Some(a), Some(b)) = (
                find_control_primary(controls, mod_obj),
                find_control_secondary(controls, mod_obj),
            ) {
                if a != b {
                    controls.swap(a, b);
                }
            }
        }
        _ => {}
    }
}

fn find_json_primary(arr: &[Value], mod_obj: &Map<String, Value>, is_controls: bool) -> Option<usize> {
    if is_controls {
        if let Some(name) = mod_obj.get("control_name").and_then(Value::as_str) {
            return arr
                .iter()
                .position(|v| control_item_local_name(v) == Some(split_template_key(name).0));
        }
    }
    if let Some(where_val) = mod_obj.get("where") {
        return arr.iter().position(|v| json_subset_matches(v, where_val));
    }
    if let Some(name) = mod_obj.get("control_name").and_then(Value::as_str) {
        return arr
            .iter()
            .position(|v| v.as_str() == Some(name) || control_item_local_name(v) == Some(name));
    }
    None
}

fn find_json_secondary(
    arr: &[Value],
    mod_obj: &Map<String, Value>,
    is_controls: bool,
) -> Option<usize> {
    if is_controls {
        if let Some(name) = mod_obj.get("target_control_name").and_then(Value::as_str) {
            return arr
                .iter()
                .position(|v| control_item_local_name(v) == Some(split_template_key(name).0));
        }
    }
    if let Some(target) = mod_obj.get("target") {
        return arr.iter().position(|v| json_subset_matches(v, target));
    }
    None
}

fn apply_mod_on_json_array(
    arr: &mut Vec<Value>,
    operation: &str,
    mod_obj: &Map<String, Value>,
    is_controls: bool,
) {
    match operation {
        "insert_front" => {
            let items = extract_mod_values(mod_obj);
            arr.splice(0..0, items);
        }
        "insert_back" => {
            arr.extend(extract_mod_values(mod_obj));
        }
        "insert_after" => {
            if let Some(idx) = find_json_primary(arr, mod_obj, is_controls) {
                let items = extract_mod_values(mod_obj);
                arr.splice((idx + 1)..(idx + 1), items);
            }
        }
        "insert_before" => {
            if let Some(idx) = find_json_primary(arr, mod_obj, is_controls) {
                let items = extract_mod_values(mod_obj);
                arr.splice(idx..idx, items);
            }
        }
        "replace" => {
            if let Some(idx) = find_json_primary(arr, mod_obj, is_controls) {
                let items = extract_mod_values(mod_obj);
                arr.splice(idx..=idx, items);
            }
        }
        "remove" => {
            if let Some(idx) = find_json_primary(arr, mod_obj, is_controls) {
                arr.remove(idx);
            }
        }
        "move_front" => {
            if let Some(idx) = find_json_primary(arr, mod_obj, is_controls)
                .or_else(|| find_json_secondary(arr, mod_obj, is_controls))
            {
                let item = arr.remove(idx);
                arr.insert(0, item);
            }
        }
        "move_back" => {
            if let Some(idx) = find_json_primary(arr, mod_obj, is_controls)
                .or_else(|| find_json_secondary(arr, mod_obj, is_controls))
            {
                let item = arr.remove(idx);
                arr.push(item);
            }
        }
        "move_after" => {
            if let (Some(anchor_idx), Some(src_idx)) = (
                find_json_primary(arr, mod_obj, is_controls),
                find_json_secondary(arr, mod_obj, is_controls),
            ) {
                if anchor_idx != src_idx {
                    let item = arr.remove(src_idx);
                    let insert_idx = if src_idx < anchor_idx {
                        anchor_idx
                    } else {
                        anchor_idx + 1
                    };
                    arr.insert(insert_idx, item);
                }
            }
        }
        "move_before" => {
            if let (Some(anchor_idx), Some(src_idx)) = (
                find_json_primary(arr, mod_obj, is_controls),
                find_json_secondary(arr, mod_obj, is_controls),
            ) {
                if anchor_idx != src_idx {
                    let item = arr.remove(src_idx);
                    let insert_idx = if src_idx < anchor_idx {
                        anchor_idx - 1
                    } else {
                        anchor_idx
                    };
                    arr.insert(insert_idx, item);
                }
            }
        }
        "swap" => {
            if let (Some(a), Some(b)) = (
                find_json_primary(arr, mod_obj, is_controls),
                find_json_secondary(arr, mod_obj, is_controls),
            ) {
                if a != b {
                    arr.swap(a, b);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_inheritance_var_scoping_defaults_and_variables_blocks() {
        let mut reg = UiRegistry::new();
        reg.load_global_variables_str(r#"{ "$global_color": [0.2, 0.3, 0.4] }"#)
            .unwrap();
        reg.load_ui_str(
            r#"{
                "namespace": "base",
                "widget": {
                    "type": "panel",
                    "$label_text|default": "base_default",
                    "$color|default": "$global_color",
                    "$forced": "from_base",
                    "variables": [
                        { "requires": "$touch", "$pad": [10, 10] },
                        { "requires": "(not $touch)", "$pad": [2, 2] }
                    ],
                    "size": "$pad",
                    "controls": [
                        {
                            "lbl": {
                                "type": "label",
                                "text": "$label_text",
                                "color": "$color"
                            }
                        },
                        {
                            "touch_only": {
                                "type": "panel",
                                "ignored": "(not $touch)"
                            }
                        }
                    ]
                }
            }"#,
        )
        .unwrap();
        reg.load_ui_str(
            r#"{
                "namespace": "app",
                "screen": {
                    "type": "screen",
                    "$label_text": "from_ancestor",
                    "controls": [
                        {
                            "w1@base.widget": {
                                "$forced": "from_child"
                            }
                        },
                        {
                            "w2@base.widget": {
                                "$label_text": "override_child"
                            }
                        }
                    ]
                }
            }"#,
        )
        .unwrap();

        let pc = reg
            .instantiate_screen("app.screen", &default_env_vars(false))
            .unwrap();
        let w1 = pc.find_by_path("/w1").unwrap();
        assert_eq!(w1.prop("size"), Some(&json!([2, 2])));
        assert_eq!(w1.var("$forced"), Some(&json!("from_child")));
        assert!(w1.child("touch_only").is_none());
        let lbl1 = w1.child("lbl").unwrap();
        assert_eq!(lbl1.prop("text"), Some(&json!("from_ancestor")));
        assert_eq!(lbl1.prop("color"), Some(&json!([0.2, 0.3, 0.4])));

        let lbl2 = pc.find_by_path("/w2/lbl").unwrap();
        assert_eq!(lbl2.prop("text"), Some(&json!("override_child")));

        let touch = reg
            .instantiate_screen("app.screen", &default_env_vars(true))
            .unwrap();
        let w1_t = touch.find_by_path("/w1").unwrap();
        assert_eq!(w1_t.prop("size"), Some(&json!([10, 10])));
        assert!(w1_t.child("touch_only").is_some());
    }

    #[test]
    fn tests_all_11_modification_operations() {
        let mut reg = UiRegistry::new();
        reg.load_ui_str(
            r##"{
                "namespace": "m",
                "base": {
                    "type": "panel",
                    "controls": [
                        { "a": { "type": "panel" } },
                        { "b": { "type": "panel" } },
                        { "c": { "type": "panel" } }
                    ],
                    "bindings": [
                        { "binding_name": "#b1" },
                        { "binding_name": "#b2" }
                    ],
                    "button_mappings": [
                        { "from_button_id": "btn.1" },
                        { "from_button_id": "btn.2" }
                    ],
                    "variables": [
                        { "requires": "true", "$v": 1 }
                    ]
                },
                "derived@m.base": {
                    "layer": "$v",
                    "modifications": [
                        { "array_name": "controls", "operation": "insert_front", "value": [{ "front": { "type": "panel" } }] },
                        { "array_name": "controls", "operation": "insert_back", "value": [{ "back": { "type": "panel" } }] },
                        { "array_name": "controls", "operation": "insert_after", "control_name": "a", "value": [{ "after_a": { "type": "panel" } }] },
                        { "array_name": "controls", "operation": "insert_before", "control_name": "c", "value": [{ "before_c": { "type": "panel" } }] },
                        { "array_name": "controls", "operation": "remove", "control_name": "b" },
                        { "array_name": "controls", "operation": "replace", "control_name": "after_a", "value": [{ "a_plus": { "type": "label" } }] },
                        { "array_name": "controls", "operation": "move_front", "control_name": "back" },
                        { "array_name": "controls", "operation": "move_back", "control_name": "front" },
                        { "array_name": "controls", "operation": "move_after", "control_name": "c", "target": "a_plus" },
                        { "array_name": "controls", "operation": "move_before", "control_name": "a", "target": "before_c" },
                        { "array_name": "controls", "operation": "swap", "control_name": "back", "target": "front" },
                        {
                            "array_name": "bindings",
                            "operation": "swap",
                            "where": { "binding_name": "#b1" },
                            "target": { "binding_name": "#b2" }
                        },
                        {
                            "array_name": "button_mappings",
                            "operation": "insert_back",
                            "value": { "from_button_id": "btn.3" }
                        },
                        {
                            "array_name": "variables",
                            "operation": "insert_back",
                            "value": { "requires": "true", "$v": 42 }
                        }
                    ]
                }
            }"##,
        )
        .unwrap();

        let ctrl = reg
            .instantiate_screen("m.derived", &IndexMap::new())
            .unwrap();
        let names: Vec<&str> = ctrl.children.iter().map(|c| c.name.as_str()).collect();
        // Trace:
        // initial:     [a, b, c]
        // insert_front:[front, a, b, c]
        // insert_back: [front, a, b, c, back]
        // insert_after a: [front, a, after_a, b, c, back]
        // insert_before c:[front, a, after_a, b, before_c, c, back]
        // remove b:    [front, a, after_a, before_c, c, back]
        // replace after_a -> a_plus: [front, a, a_plus, before_c, c, back]
        // move_front back:  [back, front, a, a_plus, before_c, c]
        // move_back front:  [back, a, a_plus, before_c, c, front]
        // move_after c target a_plus: [back, a, before_c, c, a_plus, front]
        // move_before a target before_c: [back, before_c, a, c, a_plus, front]
        // swap back, front: [front, before_c, a, c, a_plus, back]
        assert_eq!(names, vec!["front", "before_c", "a", "c", "a_plus", "back"]);
        assert_eq!(ctrl.child("a_plus").unwrap().control_type, "label");

        let bindings = ctrl.prop("bindings").unwrap().as_array().unwrap();
        assert_eq!(bindings[0]["binding_name"], "#b2");
        assert_eq!(bindings[1]["binding_name"], "#b1");

        let bms = ctrl.prop("button_mappings").unwrap().as_array().unwrap();
        assert_eq!(bms.len(), 3);
        assert_eq!(bms[2]["from_button_id"], "btn.3");

        assert_eq!(ctrl.prop("layer"), Some(&json!(42)));
    }

    #[test]
    fn detects_inheritance_cycles() {
        let mut reg = UiRegistry::new();
        reg.load_ui_str(
            r#"{
                "namespace": "cyc",
                "a@cyc.b": { "type": "panel" },
                "b@cyc.a": { "type": "panel" }
            }"#,
        )
        .unwrap();
        let err = reg.instantiate_screen("cyc.a", &IndexMap::new()).unwrap_err();
        assert!(matches!(err, JsonUiError::DepthLimitExceeded(_)));
    }

    #[test]
    fn cross_pack_partial_overlay_merges_controls_and_modifications() {
        let mut reg = UiRegistry::new();
        reg.load_ui_str(
            r#"{
                "namespace": "hud",
                "root": {
                    "type": "panel",
                    "controls": [
                        { "bar": { "type": "panel", "layer": 1 } },
                        { "chat": { "type": "panel", "layer": 2 } }
                    ]
                }
            }"#,
        )
        .unwrap();
        // Higher pack partial overlay (no `@` and no `type`) overrides `bar` in place and appends `mini`.
        reg.load_ui_str(
            r#"{
                "namespace": "hud",
                "root": {
                    "controls": [
                        { "bar": { "type": "panel", "layer": 99 } },
                        { "mini": { "type": "image", "texture": "textures/ui/white_bg" } }
                    ]
                }
            }"#,
        )
        .unwrap();
        let ctrl = reg.instantiate_screen("hud.root", &IndexMap::new()).unwrap();
        let names: Vec<&str> = ctrl.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["bar", "chat", "mini"]);
        assert_eq!(ctrl.child("bar").unwrap().prop("layer"), Some(&json!(99)));
    }
}
