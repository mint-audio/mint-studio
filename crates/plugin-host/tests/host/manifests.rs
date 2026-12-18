use std::path::Path;

use mint_studio_plugin_host::manifest::{Manifest, ManifestError};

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

#[test]
fn panels_list_their_workspaces_and_default_to_studio() {
    use mint_studio_plugin_host::manifest::{Dock, Workspace};
    let file = fixtures("valid").into_iter().find(|f| f.ends_with("panel-workspaces.json")).unwrap();
    let manifest = Manifest::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
    let panels = manifest.panel.expect("panel section").panels;
    let (clock, notes, tags) = (&panels[0], &panels[1], &panels[2]);
    assert_eq!(clock.default_dock, Some(Dock::Right));
    assert!(clock.allows(Workspace::Studio) && clock.is_booth_capable());
    assert_eq!(notes.workspaces, [Workspace::Booth]);
    assert!(!notes.allows(Workspace::Studio), "a Booth-only panel is not placed in Studio");
    assert_eq!(tags.workspaces, [Workspace::Studio], "absent means studio only");
    assert!(!tags.is_booth_capable());
}

#[test]
fn only_a_folder_source_may_offer_locate() {
    let file = fixtures("valid").into_iter().find(|f| f.ends_with("mint-source.json")).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    manifest["source"]["capabilities"].as_array_mut().unwrap().push("locate".into());
    let error = Manifest::parse(&manifest.to_string()).unwrap_err();
    assert!(matches!(&error, ManifestError::Schema(errors) if errors.iter().any(|e| e.starts_with("/source/auth/kind"))), "{error}");
    let mut folder_source = manifest.clone();
    folder_source["source"]["auth"] = serde_json::json!({ "kind": "folder" });
    assert!(Manifest::parse(&folder_source.to_string()).is_ok(), "a folder source may offer locate");
    manifest["source"]["capabilities"].as_array_mut().unwrap().pop();
    manifest["source"]["capabilities"].as_array_mut().unwrap().push("index".into());
    assert!(Manifest::parse(&manifest.to_string()).is_ok(), "any source may offer index");
}
