//! Every service in this repository is run against the contract of each family
//! it serves: a new service, or a service that comes to serve one more
//! family, fails here until its run is added to `tests/<family>.rs`.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// The families with a contract here.
const FAMILIES: [&str; 4] = ["tracker", "codehost", "runner", "harness"];

/// The services whose only run of a family's contract is live, in
/// `tests/live.rs`, as (service, family), each with the reason.
const LIVE_ONLY: [(&str, &str); 1] = [
    // herdr's stand-in cores answer one or two methods each and cannot show a
    // program's output on a screen or stop at a prompt, which the contract
    // needs.
    ("herdr", "runner"),
];

/// The services whose runs of each of their families' contracts are in a file of
/// their own, with the file: the subprocess bridge, run against the example
/// extensions with each line it exchanges checked against the schema.
const OWN_FILE: [(&str, &str); 1] = [("bridge", "bridge.rs")];

#[test]
fn every_service_runs_the_contract_of_each_family_it_serves() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(&root)
        .output()
        .expect("cargo metadata runs");
    let meta: Value = serde_json::from_slice(&out.stdout).expect("cargo metadata is JSON");
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let read = |file: &str| std::fs::read_to_string(tests.join(file)).unwrap_or_default();
    let mut found = Vec::new();
    let mut pairs = 0;
    for package in meta["packages"].as_array().into_iter().flatten() {
        let manifest = package["manifest_path"].as_str().unwrap_or_default();
        if !manifest.contains("/crates/services/") {
            continue;
        }
        let name = package["name"].as_str().unwrap_or_default();
        let defaults = package["features"]["default"].as_array();
        for family in defaults
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|f| FAMILIES.contains(f))
        {
            pairs += 1;
            let file = if LIVE_ONLY.contains(&(name, family)) {
                "live.rs".to_string()
            } else if let Some((_, own)) = OWN_FILE.iter().find(|(s, _)| *s == name) {
                own.to_string()
            } else {
                format!("{family}.rs")
            };
            if !read(&file).contains(&format!("{name}::{family}::")) {
                found.push(format!(
                    "{name} serves {family}, and tests/{file} does not run it (names no \
                     {name}::{family}::)"
                ));
            }
        }
    }
    assert!(pairs > 4, "the services were read from cargo metadata");
    assert!(
        found.is_empty(),
        "every service runs the contract of each family it serves:\n{}",
        found.join("\n")
    );
}
