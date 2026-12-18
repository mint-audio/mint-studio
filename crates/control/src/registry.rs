//! The command registry: the embedded `registry.json`, typed, checked and with every `params` compiled.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::OnceLock;

use jsonschema::error::ValidationErrorKind;
use jsonschema::Validator;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::protocol::{ErrorBody, ErrorCode, Workspace};
use crate::schemas::{compile, contract_schemas, contracts, first_error};

const SHIPPED: &str = include_str!("../../../schemas/fixtures/control-registry/valid/registry.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Engine,
    Library,
    App,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Write,
}

/// A param naming a file or folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathParam {
    pub param: String,
    pub access: Access,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Primary,
    Shift,
    Alt,
}

/// A default key binding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub code: String,
    pub key: String,
    #[serde(default)]
    pub mods: Vec<Modifier>,
    #[serde(default)]
    pub params: Option<Value>,
}

/// A key of a pad grid keyboard map: it runs `clip.launch` on the pad at `row`, `column` (`pad_keymaps`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadKey {
    pub code: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<Modifier>,
    pub row: u8,
    pub column: u8,
}

/// The pad grid's keyboard maps, active while the pad grid has focus. `four`: row and column inside the 4×4 block
/// that holds the focused pad. `eight`: the pad itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadKeymaps {
    #[serde(rename = "4x4")]
    pub four: Vec<PadKey>,
    #[serde(rename = "8x8")]
    pub eight: Vec<PadKey>,
}

/// The command every pad key runs.
pub const PAD_KEY_COMMAND: &str = "clip.launch";

/// The `params` schema of a command, with its property names in document order.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamsSchema {
    pub schema: Value,
    pub order: Vec<String>,
}

impl ParamsSchema {
    pub fn required(&self) -> Vec<&str> {
        self.schema["required"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
    }

    /// Exactly-one groups: the `oneOf` branches that each require one property, e.g. `bpm | ratio`.
    pub fn one_of(&self) -> Vec<&str> {
        self.schema["oneOf"]
            .as_array()
            .map(|branches| branches.iter().filter_map(|b| b["required"].as_array()?.first()?.as_str()).collect())
            .unwrap_or_default()
    }
}

impl<'de> Deserialize<'de> for ParamsSchema {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Ordered(Vec<(String, Value)>);
        impl<'de> Deserialize<'de> for Ordered {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct V;
                impl<'de> Visitor<'de> for V {
                    type Value = Ordered;
                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("an object")
                    }
                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
                        let mut entries = Vec::new();
                        while let Some(entry) = map.next_entry::<String, Value>()? {
                            entries.push(entry);
                        }
                        Ok(Ordered(entries))
                    }
                }
                d.deserialize_map(V)
            }
        }
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ParamsSchema;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a params schema object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ParamsSchema, A::Error> {
                let mut schema = Map::new();
                let mut order = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    if key == "properties" {
                        let Ordered(entries) = map.next_value()?;
                        order = entries.iter().map(|(name, _)| name.clone()).collect();
                        schema.insert(key, Value::Object(entries.into_iter().collect()));
                    } else {
                        let value: Value = map.next_value()?;
                        schema.insert(key, value);
                    }
                }
                if schema.get("type").and_then(Value::as_str) != Some("object") {
                    return Err(de::Error::custom("params must be type: object"));
                }
                Ok(ParamsSchema { schema: Value::Object(schema), order })
            }
        }
        d.deserialize_map(V)
    }
}

impl Serialize for ParamsSchema {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.schema.serialize(s)
    }
}

/// One registry entry (`control-command`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub scope: Scope,
    pub effect: Effect,
    pub undoable: bool,
    pub headless: bool,
    pub heavy: bool,
    pub stops_music: bool,
    pub workspaces: Vec<Workspace>,
    pub params: ParamsSchema,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub momentary: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub job: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathParam>,
    pub calls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortcuts: Vec<Shortcut>,
    pub since: u32,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl CommandSpec {
    /// The namespace, the id's first segment.
    pub fn namespace(&self) -> &str {
        self.id.split('.').next().unwrap_or_default()
    }

    pub fn is_read(&self) -> bool {
        self.effect == Effect::Read
    }

    pub fn studio_only(&self) -> bool {
        self.workspaces == [Workspace::Studio]
    }
}

/// Why a registry failed to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryError(pub String);

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegistryError {}

#[derive(Deserialize)]
struct RegistryFile {
    revision: u32,
    #[serde(default)]
    pad_keymaps: Option<PadKeymaps>,
    commands: Vec<CommandSpec>,
}

/// The loaded registry: typed entries, a lookup and a params validator per command, compiled when first needed.
pub struct Registry {
    revision: u32,
    pad_keymaps: Option<PadKeymaps>,
    commands: Vec<CommandSpec>,
    index: HashMap<String, usize>,
    validators: Vec<OnceLock<Validator>>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Registry").field("revision", &self.revision).field("commands", &self.commands.len()).finish()
    }
}

/// A `list` filter.
#[derive(Clone, Debug, Default)]
pub struct Filter<'a> {
    pub namespace: Option<&'a str>,
    /// Case-insensitive substring of the id or label.
    pub text: Option<&'a str>,
}

impl Registry {
    /// The shipped registry, parsed once. Its params validators compile on first use: compiling all of them costs
    /// seconds, which every `mint` invocation would pay. Its full check is [`Registry::load`] of
    /// [`Registry::shipped_text`], which the crate's tests run.
    pub fn shipped() -> &'static Registry {
        static SHIPPED_REGISTRY: OnceLock<Registry> = OnceLock::new();
        SHIPPED_REGISTRY.get_or_init(|| Registry::parse(SHIPPED, false).unwrap_or_else(|e| panic!("the shipped registry is invalid: {e}")))
    }

    /// The shipped registry's JSON text.
    pub fn shipped_text() -> &'static str {
        SHIPPED
    }

    /// Parses `text`, checks it against `control-registry` and the rules the schema cannot state, and compiles
    /// every `params` with every contract schema registered.
    pub fn load(text: &str) -> Result<Registry, RegistryError> {
        Registry::parse(text, true)
    }

    /// `strict`: also check `text` against `control-registry`, compile every `params` now and check the params
    /// bound to keys; otherwise only the structural rules, with validators compiled on first use.
    fn parse(text: &str, strict: bool) -> Result<Registry, RegistryError> {
        if strict {
            let value: Value = serde_json::from_str(text).map_err(|e| RegistryError(format!("not JSON: {e}")))?;
            if let Some((pointer, message)) = first_error(&contracts().registry, &value) {
                return Err(RegistryError(format!("control-registry at {pointer}: {message}")));
            }
        }
        let file: RegistryFile = serde_json::from_str(text).map_err(|e| RegistryError(e.to_string()))?;
        let mut index = HashMap::new();
        let mut keys = HashSet::new();
        let mut validators = Vec::with_capacity(file.commands.len());
        for (i, spec) in file.commands.iter().enumerate() {
            if index.insert(spec.id.clone(), i).is_some() {
                return Err(RegistryError(format!("duplicate id {}", spec.id)));
            }
            if spec.since > file.revision {
                return Err(RegistryError(format!("{} is since revision {} > {}", spec.id, spec.since, file.revision)));
            }
            for shortcut in &spec.shortcuts {
                let mut mods = shortcut.mods.clone();
                mods.sort_by_key(|m| *m as u8);
                if !keys.insert((shortcut.code.clone(), mods)) {
                    return Err(RegistryError(format!("{}: key {} is bound twice in the registry", spec.id, shortcut.key)));
                }
            }
            let properties = spec.params.schema["properties"].as_object();
            for path in &spec.paths {
                if !names_a_param(&spec.params.schema, &path.param) {
                    return Err(RegistryError(format!("{}: paths names {} which is not a param", spec.id, path.param)));
                }
            }
            for name in spec.params.required() {
                if !properties.is_some_and(|p| p.contains_key(name)) {
                    return Err(RegistryError(format!("{}: requires {name} which is not a param", spec.id)));
                }
            }
            if !strict {
                validators.push(OnceLock::new());
                continue;
            }
            let validator = compile(&spec.params.schema).map_err(|e| RegistryError(format!("{} params: {e}", spec.id)))?;
            for shortcut in &spec.shortcuts {
                let mut bound = shortcut.params.clone().unwrap_or_else(|| Value::Object(Map::new()));
                if spec.momentary {
                    // The key itself sends action: press on key down and release on key up.
                    if let Some(map) = bound.as_object_mut() {
                        map.entry("action").or_insert_with(|| Value::from("press"));
                    }
                }
                if !bound_params_fit(&validator, &bound) {
                    return Err(RegistryError(format!("{}: params bound to {} do not fit its params", spec.id, shortcut.key)));
                }
            }
            validators.push(OnceLock::from(validator));
        }
        if let Some(maps) = &file.pad_keymaps {
            check_pad_keymaps(maps, index.get(PAD_KEY_COMMAND).map(|&i| &file.commands[i]))?;
        }
        Ok(Registry { revision: file.revision, pad_keymaps: file.pad_keymaps, commands: file.commands, index, validators })
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// The pad grid's keyboard maps, if the registry has them (the shipped one does).
    pub fn pad_keymaps(&self) -> Option<&PadKeymaps> {
        self.pad_keymaps.as_ref()
    }

    pub fn commands(&self) -> &[CommandSpec] {
        &self.commands
    }

    pub fn get(&self, id: &str) -> Option<&CommandSpec> {
        self.index.get(id).map(|&i| &self.commands[i])
    }

    pub fn list(&self, filter: &Filter) -> Vec<&CommandSpec> {
        let text = filter.text.map(str::to_lowercase);
        self.commands
            .iter()
            .filter(|c| filter.namespace.is_none_or(|n| c.namespace() == n))
            .filter(|c| text.as_ref().is_none_or(|t| c.id.contains(t.as_str()) || c.label.to_lowercase().contains(t.as_str())))
            .collect()
    }

    /// Checks `params` against the command's schema; the error is `invalid_params` with the JSON pointer.
    pub fn validate_params(&self, id: &str, params: &Value) -> Result<(), ErrorBody> {
        let Some(&i) = self.index.get(id) else {
            return Err(ErrorBody::new(ErrorCode::UnknownCommand, format!("Unknown command {id}.")));
        };
        let validator = self.validators[i].get_or_init(|| {
            let spec = &self.commands[i];
            compile(&spec.params.schema).unwrap_or_else(|e| panic!("{} params do not compile: {e}", spec.id))
        });
        let Some(error) = validator.iter_errors(params).next() else { return Ok(()) };
        let pointer = error.instance_path.to_string();
        let message = match error.kind {
            ValidationErrorKind::OneOfNotValid => one_of_message(&self.commands[i].params.schema, &error.schema_path.to_string(), &error.instance),
            _ => None,
        }
        .unwrap_or_else(|| error.to_string());
        let at = if pointer.is_empty() { "params".to_owned() } else { pointer.clone() };
        Err(ErrorBody::new(ErrorCode::InvalidParams, format!("{id}: {at}: {message}")).with_param(pointer))
    }
}

/// The rules of `pad_keymaps` the schema cannot state: `clip.launch` exists and is momentary, and within each map
/// every `code`+`mods` pair and every pad appears once.
fn check_pad_keymaps(maps: &PadKeymaps, launch: Option<&CommandSpec>) -> Result<(), RegistryError> {
    if !launch.is_some_and(|spec| spec.momentary) {
        return Err(RegistryError(format!("pad_keymaps needs a momentary {PAD_KEY_COMMAND}")));
    }
    for (name, keys) in [("4x4", &maps.four), ("8x8", &maps.eight)] {
        let mut bound = HashSet::new();
        let mut pads = HashSet::new();
        for key in keys {
            let mut mods = key.mods.clone();
            mods.sort_by_key(|m| *m as u8);
            if !bound.insert((key.code.clone(), mods)) {
                return Err(RegistryError(format!("pad_keymaps {name}: key {} is bound twice", key.key)));
            }
            if !pads.insert((key.row, key.column)) {
                return Err(RegistryError(format!("pad_keymaps {name}: row {} column {} has two keys", key.row, key.column)));
            }
        }
    }
    Ok(())
}

/// A `oneOf` failure as the shapes it accepts, e.g. `10.0 is none of the accepted forms: {frame: integer},
/// {beat: number}, {ms: number}`. `schema_path` walks `root` (through `$ref`s into the contract schemas) to the
/// `oneOf`; `None` when it does not lead there.
fn one_of_message(root: &Value, schema_path: &str, instance: &Value) -> Option<String> {
    let mut document = root;
    let mut at = root;
    let mut holder = root;
    for segment in schema_path.split('/').filter(|s| !s.is_empty()) {
        let segment = segment.replace("~1", "/").replace("~0", "~");
        if segment == "$ref" {
            (document, at) = resolve(document, at["$ref"].as_str()?)?;
        } else {
            holder = at;
            at = match at {
                Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
                _ => at.get(&segment)?,
            };
        }
    }
    let forms: Vec<String> = at.as_array()?.iter().map(|branch| form(document, branch, holder)).collect::<Option<_>>()?;
    Some(format!("{instance} is none of the accepted forms: {}", forms.join(", ")))
}

/// `reference` from `document`: `#…` inside it, else a contract schema by `$id` and its fragment.
fn resolve<'a>(document: &'a Value, reference: &str) -> Option<(&'a Value, &'a Value)> {
    let (id, fragment) = reference.split_once('#').unwrap_or((reference, ""));
    let document = if id.is_empty() { document } else { contract_schemas().get(id)? };
    Some((document, document.pointer(fragment)?))
}

/// One `oneOf` branch in a line: `{name: type, …}` for an object of required members (declared in the branch or
/// in `holder`, the schema with the `oneOf`), the constant or the type.
fn form(document: &Value, branch: &Value, holder: &Value) -> Option<String> {
    let outer = document;
    let (document, branch) = match branch["$ref"].as_str() {
        Some(reference) => resolve(document, reference)?,
        None => (document, branch),
    };
    if let Some(required) = branch["required"].as_array() {
        let members: Vec<String> = required
            .iter()
            .filter_map(Value::as_str)
            .map(|name| match branch["properties"].get(name) {
                Some(declared) => (name, type_name(document, declared)),
                None => (name, type_name(outer, &holder["properties"][name])),
            })
            .map(|(name, kind)| match kind {
                Some(kind) => format!("{name}: {kind}"),
                None => name.to_owned(),
            })
            .collect();
        return Some(format!("{{{}}}", members.join(", ")));
    }
    if let Some(constant) = branch.get("const") {
        return Some(constant.to_string());
    }
    type_name(document, branch)
}

fn type_name(document: &Value, schema: &Value) -> Option<String> {
    let schema = match schema["$ref"].as_str() {
        Some(reference) => resolve(document, reference)?.1,
        None => schema,
    };
    match &schema["type"] {
        Value::String(kind) => Some(kind.clone()),
        Value::Array(kinds) => Some(kinds.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | ")),
        _ => schema.get("const").or_else(|| schema.get("enum")).map(Value::to_string),
    }
}

/// Whether `param` (`name`, `name/field`, `name/*`…) walks the params schema's own `properties` and `items` to a
/// declared member.
fn names_a_param(schema: &Value, param: &str) -> bool {
    let mut at = schema;
    for segment in param.split('/') {
        let next = if segment == "*" { at.get("items") } else { at.get("properties").and_then(|p| p.get(segment)) };
        match next {
            Some(next) => at = next,
            None => return false,
        }
    }
    true
}

/// Bound key params may hold `{"$from": …}` placeholders the UI fills; those stand for any valid value, so only
/// the fixed ones are checked: a placeholder-free binding must validate, one with placeholders must not fail on
/// a fixed value.
fn bound_params_fit(validator: &Validator, bound: &Value) -> bool {
    let Some(map) = bound.as_object() else { return false };
    if !map.values().any(|v| v.get("$from").is_some()) {
        return validator.is_valid(bound);
    }
    let placeholders: Vec<String> =
        map.iter().filter(|(_, v)| v.get("$from").is_some()).map(|(k, _)| format!("/{k}")).collect();
    validator.iter_errors(bound).all(|e| {
        let path = e.instance_path.to_string();
        placeholders.iter().any(|p| path.starts_with(p.as_str()))
    })
}
