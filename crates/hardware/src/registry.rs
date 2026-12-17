//! The set of known mappings: precedence, shadowing and choosing one for a port.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::catalog::Catalog;
use crate::mapping::{LoadError, Mapping};

/// Ties on `priority` go to the user's folder over shipped mappings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Shipped,
    User,
}

#[derive(Clone, Debug)]
pub struct LoadedMapping {
    pub mapping: Arc<Mapping>,
    pub origin: Origin,
    pub file: Option<PathBuf>,
}

#[derive(Debug)]
pub struct LoadFailure {
    pub file: PathBuf,
    pub errors: Vec<LoadError>,
}

/// Loads every `*.json` in `dir`; files that fail validation are reported and skipped whole.
pub fn load_dir(dir: &Path, origin: Origin, catalog: &Catalog) -> std::io::Result<(Vec<LoadedMapping>, Vec<LoadFailure>)> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    let (mut loaded, mut failed) = (Vec::new(), Vec::new());
    for file in files {
        let text = fs::read_to_string(&file)?;
        match Mapping::load(&text, catalog) {
            Ok(mapping) => loaded.push(LoadedMapping { mapping: Arc::new(mapping), origin, file: Some(file) }),
            Err(errors) => failed.push(LoadFailure { file, errors }),
        }
    }
    Ok((loaded, failed))
}

fn version_key(version: &str) -> (Vec<u64>, bool, String) {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let numbers = core.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    let pre = version.split_once('-').map(|(_, p)| p.split('+').next().unwrap_or("").to_string());
    (numbers, pre.is_none(), pre.unwrap_or_default())
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    version_key(a).cmp(&version_key(b))
}

/// One mapping per `id`: the higher version wins; at equal versions the user's copy does.
pub struct Registry {
    mappings: Vec<LoadedMapping>,
    shadowed: Vec<LoadedMapping>,
}

impl Registry {
    pub fn new(all: Vec<LoadedMapping>) -> Self {
        let mut mappings: Vec<LoadedMapping> = Vec::new();
        let mut shadowed = Vec::new();
        for candidate in all {
            match mappings.iter().position(|m| m.mapping.id == candidate.mapping.id) {
                None => mappings.push(candidate),
                Some(i) => {
                    let wins = compare_versions(&candidate.mapping.version, &mappings[i].mapping.version).then(candidate.origin.cmp(&mappings[i].origin)) == Ordering::Greater;
                    if wins {
                        shadowed.push(std::mem::replace(&mut mappings[i], candidate));
                    } else {
                        shadowed.push(candidate);
                    }
                }
            }
        }
        Self { mappings, shadowed }
    }

    pub fn mappings(&self) -> &[LoadedMapping] {
        &self.mappings
    }

    pub fn shadowed(&self) -> &[LoadedMapping] {
        &self.shadowed
    }

    /// The mapping for an input port name: a pin wins, otherwise highest priority, then user over
    /// shipped, then the later version.
    pub fn choose(&self, port_name: &str, pin: Option<&str>) -> Option<&LoadedMapping> {
        if let Some(pinned) = pin.and_then(|id| self.mappings.iter().find(|m| m.mapping.id == id)) {
            return Some(pinned);
        }
        self.mappings.iter().filter(|m| m.mapping.matcher.input.is_match(port_name)).max_by(|a, b| {
            a.mapping
                .matcher
                .priority
                .cmp(&b.mapping.matcher.priority)
                .then(a.origin.cmp(&b.origin))
                .then_with(|| compare_versions(&a.mapping.version, &b.mapping.version))
                .then_with(|| b.mapping.id.cmp(&a.mapping.id))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order_numerically_and_prereleases_sort_first() {
        assert_eq!(compare_versions("1.10.0", "1.9.0"), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0-beta", "1.0.0"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0+a", "1.0.0+b"), Ordering::Equal);
    }
}
