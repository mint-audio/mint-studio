//! docs/control.md's registry table is generated from registry.json; this fails when they disagree.

use std::fs;
use std::path::PathBuf;

use mint_studio_control::{CommandSpec, Effect, Registry};

const HEADER: &str = "| `id` | Label | Params | Scope | Flags | Keys |";

fn flags(spec: &CommandSpec) -> String {
    let mut f = String::from(if spec.effect == Effect::Read { "r" } else { "w" });
    for (on, c) in [(spec.undoable, 'u'), (spec.headless, 'h'), (spec.heavy, 'H'), (spec.job, 'j'), (spec.stops_music, 's'), (spec.studio_only(), 'S')] {
        if on {
            f.push(c);
        }
    }
    f
}

fn params(spec: &CommandSpec) -> String {
    let required = spec.params.required();
    let mut out = spec.params.order.iter().map(|n| if required.contains(&n.as_str()) { n.clone() } else { format!("{n}?") }).collect::<Vec<_>>().join(", ");
    if out.is_empty() {
        out = "–".into();
    }
    let one_of = spec.params.one_of();
    if !one_of.is_empty() {
        out.push_str(&format!(" (one of {})", one_of.join(" \\| ")));
    }
    out
}

fn row(spec: &CommandSpec) -> String {
    let keys = spec.shortcuts.iter().map(|s| s.key.as_str()).collect::<Vec<_>>().join(" · ");
    let scope = serde_json::to_value(spec.scope).unwrap();
    format!("| `{}` | {} | {} | {} | {} | {} |", spec.id, spec.label, params(spec), scope.as_str().unwrap(), flags(spec), keys)
}

#[test]
fn docs_registry_table_equals_registry_json() {
    let registry = Registry::shipped();
    let doc = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/control.md")).unwrap();
    let heading = format!("## Registry (initial, revision {})", registry.revision());
    assert!(doc.contains(&heading), "docs/control.md has no \"{heading}\" section");
    let lines: Vec<&str> = doc.lines().collect();
    let start = lines.iter().position(|l| *l == HEADER).expect("the registry table header") + 2;
    let documented: Vec<&str> = lines[start..].iter().take_while(|l| l.starts_with('|')).copied().collect();
    let generated: Vec<String> = registry.commands().iter().map(row).collect();
    let mismatches: Vec<String> = generated
        .iter()
        .zip(documented.iter().copied().chain(std::iter::repeat("<missing>")))
        .filter(|(g, d)| g.as_str() != *d)
        .map(|(g, d)| format!("registry: {g}\n    docs: {d}"))
        .collect();
    assert!(mismatches.is_empty() && generated.len() == documented.len(),
        "docs/control.md's registry table differs from registry.json ({} rows vs {}); regenerate these rows:\n{}",
        generated.len(), documented.len(), mismatches.join("\n"));
}
