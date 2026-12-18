//! The control registry as the mapping loader sees it (`docs/control.md`, Registry): which command
//! ids exist, which a mapping may bind, and their `params` schemas.

use std::collections::HashMap;
use std::sync::OnceLock;

use jsonschema::{Registry, Validator};
use serde::Deserialize;
use serde_json::Value;

const SHIPPED_REGISTRY: &str = include_str!("../../../schemas/fixtures/control-registry/valid/registry.json");

/// Every contract schema the shipped registry's `params` refer to, directly or through another schema.
const SHIPPED_SCHEMAS: [&str; 18] = [
    include_str!("../../../schemas/automix-arrangement.schema.json"),
    include_str!("../../../schemas/control-command.schema.json"),
    include_str!("../../../schemas/control-request.schema.json"),
    include_str!("../../../schemas/engine-cache-ref.schema.json"),
    include_str!("../../../schemas/engine-clip-ref.schema.json"),
    include_str!("../../../schemas/engine-command.schema.json"),
    include_str!("../../../schemas/library-crates.schema.json"),
    include_str!("../../../schemas/library-cues.schema.json"),
    include_str!("../../../schemas/library-edit-list.schema.json"),
    include_str!("../../../schemas/library-grid.schema.json"),
    include_str!("../../../schemas/library-query.schema.json"),
    include_str!("../../../schemas/library-rule.schema.json"),
    include_str!("../../../schemas/library-set.schema.json"),
    include_str!("../../../schemas/library-track.schema.json"),
    include_str!("../../../schemas/stem-analysis-model.schema.json"),
    include_str!("../../../schemas/stem-model.schema.json"),
    include_str!("../../../schemas/stem-provision-status.schema.json"),
    include_str!("../../../schemas/stem-sources.schema.json"),
];

#[derive(Deserialize)]
struct RawRegistry {
    commands: Vec<RawCommand>,
}

#[derive(Deserialize)]
struct RawCommand {
    id: String,
    effect: String,
    #[serde(default)]
    heavy: bool,
    #[serde(default)]
    job: bool,
    #[serde(default)]
    momentary: bool,
    paths: Option<Vec<Value>>,
    workspaces: Vec<String>,
    params: Value,
}

/// One registry entry, reduced to what binding it needs.
#[derive(Debug)]
pub struct CommandSpec {
    pub id: String,
    pub read: bool,
    pub job: bool,
    pub heavy: bool,
    pub paths: bool,
    /// Press sends `action: "press"`, release `"release"`.
    pub momentary: bool,
    /// Offered in the Booth workspace; without it a bound command does nothing while Booth is active.
    pub booth: bool,
    params: Value,
    validator: OnceLock<Result<Validator, String>>,
}

/// A numeric param an encoder can drive (`delta.param`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumericParam {
    pub integer: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// The running command registry plus the contract schemas its `params` refer to.
pub struct Commands {
    specs: HashMap<String, CommandSpec>,
    schemas: HashMap<String, Value>,
    registry: Registry<'static>,
}

impl std::fmt::Debug for Commands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Commands").field("commands", &self.specs.len()).finish()
    }
}

impl Commands {
    /// Parses a `control-registry` document; `schemas` are the contract schemas (each with its `$id`)
    /// that its `params` refer to.
    pub fn from_json(registry: &str, schemas: &[&str]) -> Result<Self, String> {
        let raw: RawRegistry = serde_json::from_str(registry).map_err(|e| format!("registry: {e}"))?;
        let mut by_id = HashMap::new();
        for text in schemas {
            let doc: Value = serde_json::from_str(text).map_err(|e| format!("schema: {e}"))?;
            let id = doc["$id"].as_str().ok_or("a contract schema has no $id")?.to_string();
            by_id.insert(id, doc);
        }
        let mut builder = Registry::new();
        for (id, doc) in &by_id {
            builder = builder.add(id, doc.clone()).map_err(|e| format!("schema {id}: {e}"))?;
        }
        let registry = builder.prepare().map_err(|e| format!("schemas: {e}"))?;
        let specs = raw
            .commands
            .into_iter()
            .map(|c| {
                let spec = CommandSpec {
                    id: c.id.clone(),
                    read: c.effect == "read",
                    job: c.job,
                    heavy: c.heavy,
                    paths: c.paths.is_some_and(|p| !p.is_empty()),
                    momentary: c.momentary,
                    booth: c.workspaces.iter().any(|w| w == "booth"),
                    params: c.params,
                    validator: OnceLock::new(),
                };
                (c.id, spec)
            })
            .collect();
        Ok(Self { specs, schemas: by_id, registry })
    }

    /// The registry shipped with this build (`schemas/fixtures/control-registry/valid/registry.json`).
    pub fn shipped() -> Result<Self, String> {
        Self::from_json(SHIPPED_REGISTRY, &SHIPPED_SCHEMAS)
    }

    pub fn get(&self, id: &str) -> Option<&CommandSpec> {
        self.specs.get(id)
    }

    pub fn len(&self) -> usize {
        self.specs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// Validates fixed `params` against the command's schema. Params named in `from` (bound with
    /// `$from`) count as present and valid. Each error is a pointer inside `params` and a reason.
    pub fn validate_params(&self, spec: &CommandSpec, params: &Value, from: &[String]) -> Vec<(String, String)> {
        let validator = spec.validator.get_or_init(|| {
            jsonschema::options().with_registry(&self.registry).build(&spec.params).map_err(|e| e.to_string())
        });
        let validator = match validator {
            Ok(v) => v,
            Err(e) => return vec![(String::new(), format!("the registry's params schema for {} does not compile: {e}", spec.id))],
        };
        validator
            .iter_errors(params)
            .map(|e| (e.instance_path().to_string(), e.to_string()))
            .filter(|(pointer, _)| !from.iter().any(|f| pointer == &format!("/{f}") || pointer.starts_with(&format!("/{f}/"))))
            .collect()
    }

    /// The schema of param `name` when it is a number or an integer, with its bounds.
    pub fn numeric_param(&self, spec: &CommandSpec, name: &str) -> Option<NumericParam> {
        let schema = self.resolve(spec.params.get("properties")?.get(name)?, 0)?;
        let integer = match schema.get("type")?.as_str()? {
            "integer" => true,
            "number" => false,
            _ => return None,
        };
        Some(NumericParam { integer, min: schema.get("minimum").and_then(Value::as_f64), max: schema.get("maximum").and_then(Value::as_f64) })
    }

    /// Follows `$ref`s to other contract schemas (`<$id>#<pointer>`).
    fn resolve<'a>(&'a self, schema: &'a Value, depth: usize) -> Option<&'a Value> {
        let Some(reference) = schema.get("$ref").and_then(Value::as_str) else { return Some(schema) };
        if depth > 8 {
            return None;
        }
        let (doc, pointer) = reference.split_once('#').unwrap_or((reference, ""));
        self.resolve(self.schemas.get(doc)?.pointer(pointer)?, depth + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shipped_registry_loads_and_validates_params() {
        let commands = Commands::shipped().unwrap();
        assert!(commands.len() > 100);
        let roll = commands.get("deck.loop.roll").unwrap();
        assert!(roll.momentary && roll.booth && !roll.read);
        assert!(commands.validate_params(roll, &json!({"deck": 1, "beats": 0.25, "action": "press"}), &[]).is_empty());
        let errors = commands.validate_params(roll, &json!({"deck": 9, "beats": 0.25, "action": "press"}), &[]);
        assert!(errors.iter().any(|(p, _)| p == "/deck"), "{errors:?}");
        let from = commands.validate_params(roll, &json!({"deck": {"$from": "mapping.focus"}, "beats": 0.25, "action": "press"}), &["deck".into()]);
        assert!(from.is_empty(), "{from:?}");
        let scroll = commands.get("view.browse.scroll").unwrap();
        assert_eq!(commands.numeric_param(scroll, "rows"), Some(NumericParam { integer: true, min: Some(-100.0), max: Some(100.0) }));
        assert_eq!(commands.numeric_param(roll, "deck"), Some(NumericParam { integer: true, min: Some(1.0), max: Some(4.0) }), "followed the engine $ref");
    }
}
