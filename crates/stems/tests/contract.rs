//! The serde types round-trip the repo fixtures, and what they write validates against the schemas.
use std::fs;
use std::path::PathBuf;

use jsonschema::{Resource, Validator};
use mint_studio_stems::types::{AnalysisModelMeta, BenchResult, CacheMeta, ErrorCode, Event, FirstRun, ModelMeta, PackManifest, ProvisionEvent, ProvisionStatus, Sources};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

fn schemas() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn validator(name: &str) -> Validator {
    let mut options = jsonschema::options();
    for other in ["stem-model", "stem-cache-meta", "stem-error-code", "stem-event", "stem-benchmark", "stem-sources", "stem-provision-status", "stem-analysis-model"] {
        let contents: Value = serde_json::from_str(&fs::read_to_string(schemas().join(format!("{other}.schema.json"))).unwrap()).unwrap();
        options = options.with_resource(format!("https://mint-studio.dev/schemas/{other}.schema.json"), Resource::from_contents(contents).unwrap());
    }
    let schema: Value = serde_json::from_str(&fs::read_to_string(schemas().join(format!("{name}.schema.json"))).unwrap()).unwrap();
    options.build(&schema).unwrap()
}

fn fixtures(name: &str, kind: &str) -> Vec<(String, Value)> {
    let dir = schemas().join("fixtures").join(name).join(kind);
    let mut found: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    found.sort();
    assert!(!found.is_empty(), "no fixtures in {}", dir.display());
    found.into_iter().map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap())).collect()
}

/// Valid fixtures parse, survive a second round trip unchanged, and the written JSON is schema-valid.
fn round_trips<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(schema: &str) {
    let validator = validator(schema);
    for (file, fixture) in fixtures(schema, "valid") {
        let typed: T = serde_json::from_value(fixture).unwrap_or_else(|e| panic!("{schema}/{file}: {e}"));
        let written = serde_json::to_value(&typed).unwrap();
        assert!(validator.is_valid(&written), "{schema}/{file}: written JSON is invalid: {written}");
        assert_eq!(serde_json::from_value::<T>(written).unwrap(), typed, "{schema}/{file}");
    }
}

#[test]
fn model_fixtures() {
    round_trips::<ModelMeta>("stem-model");
}

#[test]
fn analysis_model_fixtures() {
    round_trips::<AnalysisModelMeta>("stem-analysis-model");
}

#[test]
fn cache_meta_fixtures() {
    round_trips::<CacheMeta>("stem-cache-meta");
}

#[test]
fn benchmark_fixtures() {
    round_trips::<BenchResult>("stem-benchmark");
}

#[test]
fn event_fixtures() {
    round_trips::<Event>("stem-event");
}

#[test]
fn error_code_fixtures() {
    round_trips::<ErrorCode>("stem-error-code");
}

#[test]
fn sources_fixtures() {
    round_trips::<Sources>("stem-sources");
}

#[test]
fn runtime_pack_fixtures() {
    round_trips::<PackManifest>("stem-runtime-pack");
}

#[test]
fn provision_status_fixtures() {
    round_trips::<ProvisionStatus>("stem-provision-status");
}

#[test]
fn provision_event_fixtures() {
    round_trips::<ProvisionEvent>("stem-provision-event");
}

#[test]
fn first_run_fixtures() {
    round_trips::<FirstRun>("stem-first-run");
}

#[test]
fn built_in_models_match_the_schema() {
    let validator = validator("stem-model");
    for text in [include_str!("../models/htdemucs.json"), include_str!("../models/roformer.json"), include_str!("../models/roformer+htdemucs.json")] {
        let value: Value = serde_json::from_str(text).unwrap();
        assert!(validator.is_valid(&value), "{value}");
    }
}

#[test]
fn built_in_analysis_models_match_the_schema() {
    let validator = validator("stem-analysis-model");
    for text in [include_str!("../models/analysis/beat-this-small0.json"), include_str!("../models/analysis/keycnn.json")] {
        let value: Value = serde_json::from_str(text).unwrap();
        assert!(validator.is_valid(&value), "{value}");
    }
}
