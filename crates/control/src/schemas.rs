//! The contract schemas, embedded, and validators that resolve `$ref`s between them by `$id`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use jsonschema::{Draft, Resource, Validator};
use serde_json::{Map, Value};

include!(concat!(env!("OUT_DIR"), "/contract_schemas.rs"));

const ID_PREFIX: &str = "https://mint-studio.dev/schemas/";

/// Every contract schema keyed by its `$id`.
pub fn contract_schemas() -> &'static BTreeMap<String, Value> {
    static SCHEMAS: OnceLock<BTreeMap<String, Value>> = OnceLock::new();
    SCHEMAS.get_or_init(|| {
        CONTRACT_SCHEMAS
            .iter()
            .map(|(name, text)| {
                let schema: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("schemas/{name} is not JSON: {e}"));
                let id = schema["$id"].as_str().map(str::to_owned).unwrap_or_else(|| format!("{ID_PREFIX}{name}"));
                (id, schema)
            })
            .collect()
    })
}

/// A contract schema by file name, e.g. `control-request.schema.json`.
pub fn contract_schema(name: &str) -> &'static Value {
    contract_schemas().get(&format!("{ID_PREFIX}{name}")).unwrap_or_else(|| panic!("no contract schema {name}"))
}

/// Compiles `schema` (Draft 2020-12, formats checked) with every contract schema registered by `$id`.
pub fn compile(schema: &Value) -> Result<Validator, String> {
    let resources = contract_schemas().iter().map(|(id, doc)| {
        let resource = Resource::from_contents(doc.clone()).unwrap_or_else(|e| panic!("contract schema {id} is not a resource: {e}"));
        (id.clone(), resource)
    });
    jsonschema::options()
        .with_draft(Draft::Draft202012)
        .should_validate_formats(true)
        .with_resources(resources)
        .build(schema)
        .map_err(|e| e.to_string())
}

/// Validators of the control contract's own message schemas, compiled once.
pub(crate) struct Contracts {
    pub request: Validator,
    pub response: Validator,
    pub channel: Validator,
    pub port_file: Validator,
    pub inspect: Validator,
    pub registry: Validator,
}

pub(crate) fn contracts() -> &'static Contracts {
    static CONTRACTS: OnceLock<Contracts> = OnceLock::new();
    CONTRACTS.get_or_init(|| {
        let build = |name: &str| compile(contract_schema(name)).unwrap_or_else(|e| panic!("{name} does not compile: {e}"));
        Contracts {
            request: build("control-request.schema.json"),
            response: build("control-response.schema.json"),
            channel: build("control-channel.schema.json"),
            port_file: build("control-port-file.schema.json"),
            inspect: build("control-inspect.schema.json"),
            registry: build("control-registry.schema.json"),
        }
    })
}

/// The first validation error as `(JSON pointer, message)`.
pub(crate) fn first_error(validator: &Validator, instance: &Value) -> Option<(String, String)> {
    validator.iter_errors(instance).next().map(|e| (e.instance_path.to_string(), e.to_string()))
}

/// `schema` as one compound document: every contract it reaches by `$ref` is embedded under `$defs` by its
/// `$id`, so a client that cannot fetch `https://mint-studio.dev/schemas/…` still resolves every reference.
pub fn bundle(schema: &Value) -> Value {
    let mut reached = BTreeSet::new();
    let mut pending = Vec::new();
    collect_refs(schema, &mut pending);
    while let Some(id) = pending.pop() {
        if reached.insert(id.clone()) {
            if let Some(doc) = contract_schemas().get(&id) {
                collect_refs(doc, &mut pending);
            }
        }
    }
    let mut bundled = schema.clone();
    if reached.is_empty() {
        return bundled;
    }
    let Some(object) = bundled.as_object_mut() else { return bundled };
    let defs = object.entry("$defs").or_insert_with(|| Value::Object(Map::new()));
    if let Some(defs) = defs.as_object_mut() {
        for id in reached {
            if let Some(doc) = contract_schemas().get(&id) {
                let mut embedded = doc.clone();
                if let Some(e) = embedded.as_object_mut() {
                    e.remove("$schema");
                }
                defs.insert(id, embedded);
            }
        }
    }
    bundled
}

fn collect_refs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                if key == "$ref" {
                    if let Some(r) = v.as_str() {
                        let doc = r.split('#').next().unwrap_or_default();
                        if doc.starts_with(ID_PREFIX) {
                            out.push(doc.to_owned());
                        }
                    }
                } else {
                    collect_refs(v, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| collect_refs(v, out)),
        _ => {}
    }
}
