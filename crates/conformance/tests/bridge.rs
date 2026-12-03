//! The runtime and runner contracts through the subprocess bridge, against the
//! example extensions in `tests/ext/`: `nobby`, a runtime, and `colon`, a
//! runner. Every line the bridge and an example exchange is checked against
//! the family's committed schema, `schema/<family>/v<major>.json`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use temet_work_conformance::runner::Plain;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example(path: &str, flags: &[&str]) -> Vec<String> {
    let mut command = vec![root().join("tests/ext").join(path).display().to_string()];
    command.extend(flags.iter().map(|f| f.to_string()));
    command
}

fn nobby(flags: &[&str]) -> bridge::harness::Bridged {
    bridge::harness::start("nobby", example("runtime/nobby", flags)).expect("nobby starts")
}

fn colon() -> bridge::runner::Bridged {
    bridge::runner::start("colon", example("runner/colon", &[])).expect("colon starts")
}

/// Runs the runner contract on `colon`, settling with one poll.
fn check_colon(colon: &bridge::runner::Bridged) -> Result<(), String> {
    let polled = colon.clone();
    let mut plain = Plain {
        folder: root(),
        settle: move || polled.poll(),
    };
    temet_work_conformance::runner::check(colon, &mut plain)
}

#[test]
fn the_example_runtime_passes_the_runtime_contract_through_the_bridge() {
    assert_eq!(temet_work_conformance::harness::check(&nobby(&[])), Ok(()));
}

#[test]
fn the_example_runner_passes_the_runner_contract_through_the_bridge() {
    assert_eq!(check_colon(&colon()), Ok(()));
}

#[test]
fn a_broken_runtime_fails_the_contract_naming_its_step() {
    assert_eq!(
        temet_work_conformance::harness::check(&nobby(&["--drop-model"])),
        Err("the brief's model reaches the program".into())
    );
}

/// The part of `doc` at `part` (`request`, `reply` or `error`) as a schema of
/// its own, with the document's definitions.
fn part(doc: &Value, part: &str) -> jsonschema::Validator {
    let mut schema = doc[part].clone();
    schema["$schema"] = doc["$schema"].clone();
    schema["$defs"] = doc["$defs"].clone();
    jsonschema::validator_for(&schema).expect("the committed schema compiles")
}

/// Each recorded call of `calls` that `family`'s committed schema does not
/// take, in words.
fn against_schema(family: &str, calls: &[Value]) -> Vec<String> {
    let path = root().join(format!("schema/{family}/v1.json"));
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the schema")).expect("JSON");
    let (request, reply, error) = (
        part(&doc, "request"),
        part(&doc, "reply"),
        part(&doc, "error"),
    );
    let mut found = Vec::new();
    for call in calls {
        let method = call["method"].as_str().expect("a method");
        if method == "discover" {
            continue;
        }
        let params = &call["params"];
        let none = params.as_object().is_some_and(|p| p.is_empty());
        let sent_ok = request.is_valid(&json!({ "method": method, "params": params }))
            || (none && request.is_valid(&json!({ "method": method })));
        if !sent_ok {
            found.push(format!(
                "{family}.{method} sent params the schema does not take: {params}"
            ));
        }
        if let Some(result) = call.get("result") {
            let ok = reply.is_valid(&json!({ "method": method, "result": result }))
                || (result.is_null() && reply.is_valid(&json!({ "method": method })));
            if !ok {
                found.push(format!(
                    "{family}.{method} answered what the schema does not take: {result}"
                ));
            }
        }
        if let Some(data) = call.get("error")
            && !error.is_valid(data)
        {
            found.push(format!(
                "{family}.{method} failed with data the schema does not take: {data}"
            ));
        }
    }
    found
}

#[test]
fn every_line_on_the_wire_matches_the_committed_schema() {
    let nobby = nobby(&[]);
    nobby.rpc().record();
    assert_eq!(temet_work_conformance::harness::check(&nobby), Ok(()));
    // A call the runtime refuses, so an error's data is checked too.
    let _ = harness::Harness::has_session(&nobby, Path::new("/watch"), "vetinari");
    let colon = colon();
    colon.rpc().record();
    assert_eq!(check_colon(&colon), Ok(()));
    let (runtime, runner) = (nobby.rpc().recorded(), colon.rpc().recorded());
    assert!(
        runtime.len() > 3 && runner.len() > 10,
        "the calls are recorded"
    );
    let mut found = against_schema("harness", &runtime);
    found.extend(against_schema("runner", &runner));
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn a_line_the_schema_does_not_take_is_found() {
    let wrong = [json!({
        "method": "program",
        "params": { "brief": { "task": "Mend the clock" } },
        "result": { "argv": "nobby-agent" },
    })];
    let found = against_schema("harness", &wrong);
    assert_eq!(found.len(), 2, "{found:?}");
}
