use std::fs;
use std::path::PathBuf;

use mint_studio_app_lib::documents::{is_valid_name, DocumentError, Kind, Store};

fn store(case: &str) -> (Store, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("documents").join(case);
    let _ = fs::remove_dir_all(&root);
    (Store::new(root.clone()), root)
}

#[test]
fn write_then_read_round_trips_and_lists_sorted() {
    let (store, _) = store("round-trip");
    store.write(Kind::Profiles, "Stage", "{\"v\":1}").unwrap();
    store.write(Kind::Profiles, "Booth", "{\"v\":1}").unwrap();
    assert_eq!(store.read(Kind::Profiles, "Stage").unwrap().as_deref(), Some("{\"v\":1}"));
    assert_eq!(store.list(Kind::Profiles).unwrap(), vec!["Booth", "Stage"]);
}

#[test]
fn missing_documents_and_folders_are_not_errors() {
    let (store, _) = store("missing");
    assert_eq!(store.read(Kind::Themes, "Nope").unwrap(), None);
    assert!(store.list(Kind::Themes).unwrap().is_empty());
    store.remove(Kind::Themes, "Nope").unwrap();
}

#[test]
fn overwrite_replaces_and_leaves_no_partial_file() {
    let (store, root) = store("overwrite");
    store.write(Kind::Settings, "studio", "one").unwrap();
    store.write(Kind::Settings, "studio", "two").unwrap();
    assert_eq!(store.read(Kind::Settings, "studio").unwrap().as_deref(), Some("two"));
    let files: Vec<_> = fs::read_dir(root.join("settings")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(files, vec!["studio.json"]);
}

#[test]
fn kinds_do_not_share_documents_and_remove_deletes() {
    let (store, _) = store("kinds");
    store.write(Kind::Profiles, "Same", "p").unwrap();
    assert_eq!(store.read(Kind::Themes, "Same").unwrap(), None);
    store.remove(Kind::Profiles, "Same").unwrap();
    assert_eq!(store.read(Kind::Profiles, "Same").unwrap(), None);
}

#[test]
fn names_that_could_escape_the_folder_are_refused() {
    let (store, _) = store("escape");
    for name in ["../evil", "a/b", "a\\b", "", ".hidden", "trailing.", "trailing ", "CON:", &"x".repeat(65)] {
        assert!(!is_valid_name(name), "{name:?}");
        assert!(matches!(store.write(Kind::Profiles, name, "x"), Err(DocumentError::InvalidName(_))), "{name:?}");
        assert!(matches!(store.read(Kind::Profiles, name), Err(DocumentError::InvalidName(_))), "{name:?}");
    }
    assert!(is_valid_name("My Stage 2.v1-a_b"));
}
