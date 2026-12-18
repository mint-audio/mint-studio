//! Model registry: built-in stem and analysis models plus `*.json` model plugins in the models directory (`<models>/*.json`
//! for stem models, `<models>/analysis/*.json` for analysis models); weights live in the models directory, verified by sha256.
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::SplitError;
use crate::types::{AnalysisModelMeta, ErrorCode, ModelFile, ModelMeta, Provider};

const BUILTIN: [&str; 3] = [
    include_str!("../models/htdemucs.json"),
    include_str!("../models/roformer.json"),
    include_str!("../models/roformer+htdemucs.json"),
];

const BUILTIN_ANALYSIS: [&str; 2] = [include_str!("../models/analysis/beat-this-small0.json"), include_str!("../models/analysis/keycnn.json")];

const VERIFIED_FILE: &str = "verified.json";
/// Subdirectory of the models directory with analysis model plugins.
const ANALYSIS_DIR: &str = "analysis";

pub struct Registry {
    models: BTreeMap<String, ModelMeta>,
    analysis: BTreeMap<String, AnalysisModelMeta>,
    dir: PathBuf,
}

/// A weight file whose sha256 was checked; remembered by size and mtime so verification is not repeated on every split.
#[derive(Serialize, Deserialize)]
struct Verified {
    name: String,
    sha256: String,
    size_bytes: u64,
    mtime_ns: u128,
}

impl Registry {
    /// Built-in models plus every valid `<dir>/*.json` (stem models) and `<dir>/analysis/*.json` (analysis models); the weights
    /// of both live in `dir`.
    pub fn open(dir: &Path) -> Result<Self, SplitError> {
        let mut models = BTreeMap::new();
        for meta in BUILTIN.iter().map(|text| parse::<ModelMeta>("built-in model", text)).chain(plugins(dir)?) {
            let meta = meta?;
            models.insert(meta.id.clone(), meta);
        }
        let mut analysis = BTreeMap::new();
        for meta in BUILTIN_ANALYSIS.iter().map(|text| parse::<AnalysisModelMeta>("built-in analysis model", text)).chain(plugins(&dir.join(ANALYSIS_DIR))?) {
            let meta = meta?;
            analysis.insert(meta.id.clone(), meta);
        }
        let registry = Self { models, analysis, dir: dir.to_path_buf() };
        for meta in registry.models.values() {
            registry.validate(meta)?;
        }
        for meta in registry.analysis.values() {
            registry.validate_analysis(meta)?;
        }
        Ok(registry)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.models.keys().map(String::as_str)
    }

    pub fn get(&self, id: &str) -> Result<&ModelMeta, SplitError> {
        self.models.get(id).ok_or_else(|| SplitError::new(ErrorCode::ModelMissing, format!("unknown model '{id}'")))
    }

    pub fn analysis_ids(&self) -> impl Iterator<Item = &str> {
        self.analysis.keys().map(String::as_str)
    }

    pub fn analysis(&self, id: &str) -> Result<&AnalysisModelMeta, SplitError> {
        self.analysis.get(id).ok_or_else(|| SplitError::new(ErrorCode::ModelMissing, format!("unknown analysis model '{id}'")))
    }

    /// Path of an analysis model's ONNX file after checking its size and sha256 (hashed once, then remembered), ready for
    /// [`crate::session::open`].
    pub fn verify_analysis(&self, id: &str) -> Result<PathBuf, SplitError> {
        let meta = self.analysis(id)?;
        self.verify_file(&meta.name, &meta.file)?;
        Ok(self.dir.join(&meta.file.name))
    }

    /// Single models in execution order: the model itself, or the stages of a pipeline.
    pub fn stages(&self, id: &str) -> Result<Vec<&ModelMeta>, SplitError> {
        let meta = self.get(id)?;
        match &meta.pipeline {
            None => Ok(vec![meta]),
            Some(stages) => stages.iter().map(|s| self.get(s)).collect(),
        }
    }

    /// Providers verified for every stage.
    pub fn providers(&self, id: &str) -> Result<Vec<Provider>, SplitError> {
        let stages = self.stages(id)?;
        Ok(Provider::ALL
            .into_iter()
            .filter(|p| stages.iter().all(|m| m.providers.as_ref().is_some_and(|list| list.contains(p))))
            .collect())
    }

    /// Hash of the weights, or of the concatenated stage hashes for a pipeline.
    pub fn sha256(&self, id: &str) -> Result<String, SplitError> {
        let meta = self.get(id)?;
        match &meta.file {
            Some(file) => Ok(file.sha256.clone()),
            None => {
                let joined: String = self.stages(id)?.iter().filter_map(|m| m.file.as_ref()).map(|f| f.sha256.as_str()).collect();
                Ok(hex(&Sha256::digest(joined.as_bytes())))
            }
        }
    }

    pub fn weights_path(&self, meta: &ModelMeta) -> Result<PathBuf, SplitError> {
        let file = meta.file.as_ref().ok_or_else(|| SplitError::new(ErrorCode::ModelIncompatible, format!("'{}' has no weights file", meta.id)))?;
        Ok(self.dir.join(&file.name))
    }

    /// Checks size and sha256 of every stage's weights before first use.
    pub fn verify(&self, id: &str) -> Result<(), SplitError> {
        for meta in self.stages(id)? {
            let file = meta.file.as_ref().ok_or_else(|| SplitError::new(ErrorCode::ModelIncompatible, format!("'{}' has no weights file", meta.id)))?;
            self.verify_file(&meta.name, file)?;
        }
        Ok(())
    }

    /// `name` is the model's display name, used in the message when its weights are not installed.
    fn verify_file(&self, name: &str, file: &ModelFile) -> Result<(), SplitError> {
        let path = self.dir.join(&file.name);
        match self.check(file) {
            FileCheck::Missing => Err(SplitError::new(ErrorCode::ModelMissing, format!("{name} is not installed; run `mint stems setup` to install it"))),
            FileCheck::WrongSize(len) => Err(SplitError::new(ErrorCode::ModelVerificationFailed, format!("{} is {len} bytes, expected {}", file.name, file.size_bytes))),
            FileCheck::Verified => Ok(()),
            FileCheck::Unchecked => {
                let actual = hash_file(&path).map_err(|e| SplitError::new(ErrorCode::ModelMissing, format!("{}: {e}", path.display())))?;
                if actual != file.sha256 {
                    return Err(SplitError::new(ErrorCode::ModelVerificationFailed, format!("{} has sha256 {actual}, expected {}", file.name, file.sha256)));
                }
                self.record_verified(file);
                Ok(())
            }
        }
    }

    /// State of a weights file in the models directory, without hashing.
    pub(crate) fn check(&self, file: &ModelFile) -> FileCheck {
        let Ok(stat) = fs::metadata(self.dir.join(&file.name)) else { return FileCheck::Missing };
        if stat.len() != file.size_bytes {
            return FileCheck::WrongSize(stat.len());
        }
        if self.remembered(&file.name, &file.sha256, stat.len(), mtime_ns(&stat)) {
            FileCheck::Verified
        } else {
            FileCheck::Unchecked
        }
    }

    /// Remembers that the file in place has the expected sha256 (the caller just hashed it).
    pub(crate) fn record_verified(&self, file: &ModelFile) {
        if let Ok(stat) = fs::metadata(self.dir.join(&file.name)) {
            self.remember(Verified { name: file.name.clone(), sha256: file.sha256.clone(), size_bytes: stat.len(), mtime_ns: mtime_ns(&stat) });
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn remembered(&self, name: &str, sha256: &str, size: u64, mtime_ns: u128) -> bool {
        self.read_verified().iter().any(|v| v.name == name && v.sha256 == sha256 && v.size_bytes == size && v.mtime_ns == mtime_ns)
    }

    fn remember(&self, entry: Verified) {
        let mut all = self.read_verified();
        all.retain(|v| v.name != entry.name);
        all.push(entry);
        if let Ok(text) = serde_json::to_string_pretty(&all) {
            // Best effort: without the memo the next run just hashes again.
            let _ = fs::write(self.dir.join(VERIFIED_FILE), text);
        }
    }

    fn read_verified(&self) -> Vec<Verified> {
        fs::read_to_string(self.dir.join(VERIFIED_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn validate(&self, meta: &ModelMeta) -> Result<(), SplitError> {
        let bad = |why: &str| Err(SplitError::new(ErrorCode::ModelIncompatible, format!("model '{}': {why}", meta.id)));
        if !id_ok(&meta.id) {
            return bad("invalid id");
        }
        if meta.schema_version != 1 {
            return bad("unsupported schema_version");
        }
        match (&meta.pipeline, &meta.file) {
            (Some(stages), None) => {
                if stages.len() < 2 || stages.iter().any(|s| s == &meta.id || !self.models.contains_key(s) || self.models[s].pipeline.is_some()) {
                    return bad("pipeline must list at least two known single models");
                }
            }
            (None, Some(file)) => {
                let complete = meta.sample_rate.is_some() && meta.chunk_samples.is_some() && meta.providers.is_some() && meta.min_vram_mb.is_some() && meta.min_ram_mb.is_some();
                if !complete || !matches!(meta.default_hop_percent, Some(50 | 75 | 100)) {
                    return bad("single model needs sample_rate, chunk_samples, default_hop_percent (50, 75 or 100), providers, min_vram_mb and min_ram_mb");
                }
                if !sha256_ok(&file.sha256) {
                    return bad("file.sha256 must be 64 lowercase hex characters");
                }
            }
            _ => return bad("exactly one of file and pipeline is required"),
        }
        Ok(())
    }

    /// Analysis weights share the models directory with stem weights, so a file name may only be reused for the same file.
    fn validate_analysis(&self, meta: &AnalysisModelMeta) -> Result<(), SplitError> {
        let bad = |why: &str| Err(SplitError::new(ErrorCode::ModelIncompatible, format!("analysis model '{}': {why}", meta.id)));
        if !id_ok(&meta.id) {
            return bad("invalid id");
        }
        if meta.schema_version != 1 {
            return bad("unsupported schema_version");
        }
        let name = &meta.file.name;
        let name_ok = name.len() > ".onnx".len() && name.ends_with(".onnx") && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if !name_ok {
            return bad("file.name must be a plain [A-Za-z0-9._-] file name ending in .onnx");
        }
        if !sha256_ok(&meta.file.sha256) {
            return bad("file.sha256 must be 64 lowercase hex characters");
        }
        if meta.providers.is_empty() {
            return bad("providers must list at least one provider");
        }
        let others = self.models.values().filter_map(|m| m.file.as_ref()).chain(self.analysis.values().filter(|a| a.id != meta.id).map(|a| &a.file));
        if others.into_iter().any(|f| f.name == *name && f.sha256 != meta.file.sha256) {
            return bad("file.name is used by another model with different weights");
        }
        Ok(())
    }
}

/// The `*.json` files of `dir`, except the verification memo; a missing directory has none.
fn plugins<T: serde::de::DeserializeOwned>(dir: &Path) -> Result<Vec<Result<T, SplitError>>, SplitError> {
    let Ok(entries) = fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|e| e == "json") && path.file_name().is_some_and(|n| n != VERIFIED_FILE) {
            let what = path.display().to_string();
            let text = fs::read_to_string(&path).map_err(|e| invalid(&what, e))?;
            out.push(parse(&what, &text));
        }
    }
    Ok(out)
}

fn parse<T: serde::de::DeserializeOwned>(what: &str, text: &str) -> Result<T, SplitError> {
    serde_json::from_str(text).map_err(|e| invalid(what, e))
}

fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+._-".contains(c))
}

fn sha256_ok(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

pub(crate) enum FileCheck {
    Missing,
    WrongSize(u64),
    Unchecked,
    Verified,
}

fn mtime_ns(stat: &fs::Metadata) -> u128 {
    stat.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
}

fn invalid(what: &str, error: impl std::fmt::Display) -> SplitError {
    SplitError::new(ErrorCode::ModelIncompatible, format!("{what}: {error}"))
}

pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
