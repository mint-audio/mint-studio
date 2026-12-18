use std::collections::HashMap;
use std::sync::Arc;

use serde::Deserialize;

use crate::commands::Commands;
use crate::value::ControlValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlType {
    Bool,
    Float,
    Int,
    Enum,
    Trigger,
    Relative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Ro,
    Wo,
    Rw,
}

impl Access {
    pub fn writable(self) -> bool {
        self != Self::Ro
    }

    pub fn readable(self) -> bool {
        self != Self::Wo
    }
}

#[derive(Clone, Debug)]
pub struct Control {
    pub ty: ControlType,
    pub access: Access,
    pub range: Option<(f64, f64)>,
    pub values: Vec<String>,
    pub default: Option<ControlValue>,
}

#[derive(Deserialize)]
struct RawCatalog {
    placeholders: HashMap<String, RawPlaceholder>,
    controls: Vec<RawControl>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum RawPlaceholder {
    Integer { min: i64, max: i64 },
    Enum { values: Vec<String> },
}

#[derive(Deserialize)]
struct RawControl {
    path: String,
    #[serde(rename = "type")]
    ty: ControlType,
    access: Access,
    range: Option<[f64; 2]>,
    values: Option<Vec<String>>,
    default: Option<serde_json::Value>,
}

/// What the loader validates a mapping against: the engine's control path catalog with every
/// placeholder expanded to concrete paths, and the control registry's commands.
pub struct Catalog {
    controls: HashMap<String, Control>,
    entries: usize,
    commands: Arc<Commands>,
}

impl Catalog {
    /// Parses the machine-readable catalog (`engine-control-paths.schema.json`), with the shipped
    /// command registry ([`Commands::shipped`]); [`Catalog::with_commands`] swaps in another.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let raw: RawCatalog = serde_json::from_str(text).map_err(|e| format!("catalog: {e}"))?;
        let mut controls = HashMap::new();
        for entry in &raw.controls {
            let control = Control {
                ty: entry.ty,
                access: entry.access,
                range: entry.range.map(|r| (r[0], r[1])),
                values: entry.values.clone().unwrap_or_default(),
                default: entry.default.as_ref().and_then(ControlValue::from_json),
            };
            for path in expand(&entry.path, &raw.placeholders)? {
                controls.insert(path, control.clone());
            }
        }
        Ok(Self { controls, entries: raw.controls.len(), commands: Arc::new(Commands::shipped()?) })
    }

    /// Validates command bindings against `commands` (the running registry) instead.
    pub fn with_commands(self, commands: Arc<Commands>) -> Self {
        Self { commands, ..self }
    }

    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    pub fn get(&self, path: &str) -> Option<&Control> {
        self.controls.get(path)
    }

    /// Number of catalog entries (templates).
    pub fn entry_count(&self) -> usize {
        self.entries
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.controls.keys().map(String::as_str)
    }
}

fn expand(template: &str, placeholders: &HashMap<String, RawPlaceholder>) -> Result<Vec<String>, String> {
    let mut paths = vec![String::new()];
    for (i, segment) in template.split('.').enumerate() {
        let options: Vec<String> = match segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            None => vec![segment.to_string()],
            Some(name) => match placeholders.get(name) {
                Some(RawPlaceholder::Integer { min, max }) => (*min..=*max).map(|n| n.to_string()).collect(),
                Some(RawPlaceholder::Enum { values }) => values.clone(),
                None => return Err(format!("catalog: unknown placeholder {{{name}}} in {template}")),
            },
        };
        paths = paths
            .iter()
            .flat_map(|prefix| {
                options.iter().map(move |o| if i == 0 { o.clone() } else { format!("{prefix}.{o}") })
            })
            .collect();
    }
    Ok(paths)
}
