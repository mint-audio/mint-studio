//! Declares the app's own commands to Tauri's ACL, so the main window may call exactly those its capability grants
//! (`capabilities/default.json`). The list is read from `generate_handler!` in `src/lib.rs`.
fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    let lib = std::fs::read_to_string("src/lib.rs").expect("src/lib.rs");
    let start = lib.find("generate_handler![").expect("the handler list") + "generate_handler![".len();
    let end = start + lib[start..].find(']').expect("the handler list ends");
    let commands: Vec<&'static str> = lib[start..end]
        .split(',')
        .map(|item| item.trim().rsplit("::").next().unwrap_or_default().to_owned())
        .filter(|name| !name.is_empty())
        .map(|name| &*Box::leak(name.into_boxed_str()))
        .collect();
    let manifest = tauri_build::AppManifest::new().commands(Box::leak(commands.into_boxed_slice()));
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("the Tauri build step failed");
}
