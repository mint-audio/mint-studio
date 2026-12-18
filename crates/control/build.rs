//! Embeds every contract schema (`schemas/*.schema.json`) so registry params can `$ref` any contract by `$id`.

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let schemas = manifest.join("../../schemas");
    println!("cargo:rerun-if-changed={}", schemas.display());
    let mut names: Vec<String> = fs::read_dir(&schemas)
        .expect("schemas/ exists next to crates/")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".schema.json"))
        .collect();
    names.sort();
    let mut out = String::from("pub(crate) static CONTRACT_SCHEMAS: &[(&str, &str)] = &[\n");
    for name in &names {
        let path = schemas.join(name).canonicalize().expect("schema path resolves");
        println!("cargo:rerun-if-changed={}", path.display());
        out.push_str(&format!("    ({name:?}, include_str!({:?})),\n", path.display().to_string()));
    }
    out.push_str("];\n");
    let dest = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("contract_schemas.rs");
    fs::write(dest, out).expect("OUT_DIR is writable");
}
