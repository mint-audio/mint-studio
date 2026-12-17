use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use jsonschema::{Draft, Validator};
use serde::Deserialize;
use serde_json::Value;

const SCHEMA: &str = include_str!("../../../schemas/plugin-manifest.schema.json");

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("cannot read {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("manifest is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("manifest does not match the plugin manifest schema: {}", .0.join("; "))]
    Schema(Vec<String>),
    #[error("{0}")]
    Semantic(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExtensionPoint {
    Source,
    Mapping,
    Effect,
    Panel,
    Theme,
    Analyzer,
    StemModel,
    ExportTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "transport", rename_all = "lowercase")]
pub enum Entry {
    Stdio { command: Vec<String> },
    Http { url: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingType {
    String,
    Url,
    Boolean,
    Number,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Setting {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: SettingType,
    pub label: String,
    #[serde(default)]
    pub required: bool,
    pub default: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FolderGrant {
    UserSelected,
    PluginData,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PermissionRequest {
    #[serde(default)]
    pub network: Vec<String>,
    #[serde(default)]
    pub folders: Vec<FolderGrant>,
    #[serde(default)]
    pub keychain: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SourceAuth {
    OidcPkce {
        #[serde(default)]
        configurable: Vec<String>,
        scopes: Vec<String>,
    },
    Token {
        #[serde(default)]
        configurable: Vec<String>,
    },
    Folder {
        #[serde(default)]
        multiple: bool,
    },
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SourceSection {
    pub capabilities: Vec<String>,
    pub auth: SourceAuth,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub name: String,
    pub api_version: String,
    pub description: Option<String>,
    pub extension_points: Vec<ExtensionPoint>,
    pub entry: Option<Entry>,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub permissions: PermissionRequest,
    pub source: Option<SourceSection>,
}

fn validator() -> &'static Validator {
    static VALIDATOR: OnceLock<Validator> = OnceLock::new();
    VALIDATOR.get_or_init(|| {
        let schema: Value = serde_json::from_str(SCHEMA).expect("embedded manifest schema is JSON");
        jsonschema::options()
            .with_draft(Draft::Draft202012)
            .should_validate_formats(true)
            .build(&schema)
            .expect("embedded manifest schema compiles")
    })
}

/// The `{key}` name inside a permission or configurable template, if it is one.
pub(crate) fn template_key(entry: &str) -> Option<&str> {
    entry.strip_prefix('{')?.strip_suffix('}')
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
        let value: Value = serde_json::from_str(text)?;
        let errors: Vec<String> = validator()
            .iter_errors(&value)
            .map(|e| format!("{}: {e}", e.instance_path))
            .collect();
        if !errors.is_empty() {
            return Err(ManifestError::Schema(errors));
        }
        let manifest: Manifest = serde_json::from_value(value)?;
        manifest.check_templates()?;
        Ok(manifest)
    }

    pub fn load(dir: &Path) -> Result<Manifest, ManifestError> {
        let path = dir.join("manifest.json");
        let text = std::fs::read_to_string(&path).map_err(|source| ManifestError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Manifest::parse(&text)
    }

    /// `{key}` templates must name a declared setting; JSON Schema cannot check this.
    fn check_templates(&self) -> Result<(), ManifestError> {
        let keys: BTreeSet<&str> = self.settings.iter().map(|s| s.key.as_str()).collect();
        let configurable = match self.source.as_ref().map(|s| &s.auth) {
            Some(SourceAuth::OidcPkce { configurable, .. } | SourceAuth::Token { configurable }) => configurable.as_slice(),
            _ => &[],
        };
        let templates = self.permissions.network.iter().filter_map(|n| template_key(n));
        for key in templates.chain(configurable.iter().map(String::as_str)) {
            if !keys.contains(key) {
                return Err(ManifestError::Semantic(format!("`{key}` is used as a template but is not a declared setting")));
            }
        }
        Ok(())
    }
}
