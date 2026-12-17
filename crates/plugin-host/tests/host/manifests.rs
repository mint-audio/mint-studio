use std::path::Path;

use mint_studio_plugin_host::manifest::Manifest;

fn fixtures(kind: &str) -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fixtures/plugin-manifest").join(kind);
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty());
    files
}

#[test]
fn every_valid_fixture_loads() {
    for file in fixtures("valid") {
        let text = std::fs::read_to_string(&file).unwrap();
        Manifest::parse(&text).unwrap_or_else(|e| panic!("{} should be valid: {e}", file.display()));
    }
}

#[test]
fn every_invalid_fixture_is_rejected() {
    for file in fixtures("invalid") {
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(Manifest::parse(&text).is_err(), "{} should be rejected", file.display());
    }
}

#[test]
fn a_template_must_name_a_declared_setting() {
    let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(fixtures("valid").iter().find(|f| f.ends_with("mint-source.json")).unwrap()).unwrap()).unwrap();
    manifest["permissions"]["network"] = serde_json::json!(["{undeclared}"]);
    let error = Manifest::parse(&manifest.to_string()).unwrap_err();
    assert!(error.to_string().contains("undeclared"), "{error}");
}
