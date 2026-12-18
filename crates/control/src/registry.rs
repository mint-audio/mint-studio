//! The command registry: the embedded `registry.json`, typed, checked and with every `params` compiled.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::OnceLock;

use jsonschema::Validator;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::protocol::{ErrorBody, ErrorCode, Workspace};
use crate::schemas::{compile, contracts, first_error};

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
    commands: Vec<CommandSpec>,
}

/// The loaded registry: typed entries, a lookup and a compiled params validator per command.
pub struct Registry {
    revision: u32,
    commands: Vec<CommandSpec>,
    index: HashMap<String, usize>,
    validators: Vec<Validator>,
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
    /// The shipped registry, loaded and checked once.
    pub fn shipped() -> &'static Registry {
        static SHIPPED_REGISTRY: OnceLock<Registry> = OnceLock::new();
        SHIPPED_REGISTRY.get_or_init(|| Registry::load(SHIPPED).unwrap_or_else(|e| panic!("the shipped registry is invalid: {e}")))
    }

    /// Parses `text`, checks it against `control-registry` and the rules the schema cannot state, and compiles
    /// every `params` with every contract schema registered.
    pub fn load(text: &str) -> Result<Registry, RegistryError> {
        let value: Value = serde_json::from_str(text).map_err(|e| RegistryError(format!("not JSON: {e}")))?;
        if let Some((pointer, message)) = first_error(&contracts().registry, &value) {
            return Err(RegistryError(format!("control-registry at {pointer}: {message}")));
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
            validators.push(validator);
        }
        Ok(Registry { revision: file.revision, commands: file.commands, index, validators })
    }

    pub fn revision(&self) -> u32 {
        self.revision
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
        match first_error(&self.validators[i], params) {
            None => Ok(()),
            Some((pointer, message)) => {
                let at = if pointer.is_empty() { "params".to_owned() } else { pointer.clone() };
                Err(ErrorBody::new(ErrorCode::InvalidParams, format!("{id}: {at}: {message}")).with_param(pointer))
            }
        }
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
