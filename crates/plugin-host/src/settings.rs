use std::collections::BTreeMap;

use serde_json::Value;
use url::Url;

use crate::manifest::{Manifest, Setting, SettingType};

/// User-chosen values for a plugin's declared `settings`, keyed by setting key.
pub type Settings = BTreeMap<String, Value>;

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("`{0}` is not a setting of this plugin")]
    Unknown(String),
    #[error("setting `{key}` must be {expected}")]
    WrongType { key: String, expected: &'static str },
}

fn check(setting: &Setting, value: &Value) -> Result<(), SettingsError> {
    let (ok, expected) = match setting.kind {
        SettingType::String => (value.is_string(), "a string"),
        SettingType::Url => (value.as_str().is_some_and(|s| Url::parse(s).is_ok()), "a URL"),
        SettingType::Boolean => (value.is_boolean(), "true or false"),
        SettingType::Number => (value.is_number(), "a number"),
    };
    if ok {
        Ok(())
    } else {
        Err(SettingsError::WrongType { key: setting.key.clone(), expected })
    }
}

/// Checks supplied values against the manifest and fills in declared defaults.
pub fn resolve(manifest: &Manifest, mut supplied: Settings) -> Result<Settings, SettingsError> {
    for (key, value) in &supplied {
        let setting = manifest.settings.iter().find(|s| &s.key == key).ok_or_else(|| SettingsError::Unknown(key.clone()))?;
        check(setting, value)?;
    }
    for setting in &manifest.settings {
        if let (false, Some(default)) = (supplied.contains_key(&setting.key), &setting.default) {
            supplied.insert(setting.key.clone(), default.clone());
        }
    }
    Ok(supplied)
}

/// The first required setting that has no value.
pub fn missing_required<'a>(manifest: &'a Manifest, settings: &Settings) -> Option<&'a str> {
    manifest.settings.iter().find(|s| s.required && !settings.contains_key(&s.key)).map(|s| s.key.as_str())
}
