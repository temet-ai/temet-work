//! The runtime, runner and tracker contracts through the subprocess bridge, against
//! the example extensions in `tests/ext/`, with every line they exchange checked
//! against the family's committed schema.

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

fn colon(flags: &[&str]) -> bridge::runner::Bridged {
    bridge::runner::start("colon", example("runner/colon", flags)).expect("colon starts")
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

/// `clacks` on its own copy of `watch.json`, held in memory.
fn clacks(flags: &[&str]) -> bridge::tracker::Bridged {
    bridge::tracker::start("clacks", example("tracker/clacks", flags), None).expect("clacks starts")
}

/// The tracker contract's project and the issue it may change.
struct NightWatch;

impl temet_work_conformance::tracker::Harness for NightWatch {
    fn project(&self) -> String {
        "night-watch".into()
    }

    fn writable_issue(&self) -> Option<String> {
        Some("2".into())
    }

    fn edits_comments(&self) -> Option<bool> {
        Some(true)
    }
}

#[test]
fn the_example_tracker_passes_the_tracker_contract_through_the_bridge() {
    use temet_work_core::work::block_on;
    use tracker::Tracker;
    let older = clacks(&["--protocol", "tracker/1.9"]);
    older.rpc().record();
    for error in [
        block_on(older.add_labels("night-watch", "2", &[])).unwrap_err(),
        block_on(older.unblock("night-watch", "2", "1")).unwrap_err(),
        block_on(older.plan_block("night-watch", "2", "1")).unwrap_err(),
    ] {
        assert!(matches!(error, tracker::TrackerError::NotOffered(_)));
    }
    assert!(older.rpc().recorded().is_empty());
    let unguarded = clacks(&["--protocol", "tracker/1.10"]);
    let document = block_on(unguarded.plan_issue("night-watch", "2")).expect("issue 2");
    unguarded.rpc().record();
    let edit = tracker::LineEdit {
        add: vec!["Related: #1".into()],
        reject_existing: vec!["Related: #1".into()],
        ..Default::default()
    };
    assert!(matches!(
        block_on(unguarded.edit_lines("night-watch", "2", &document, &edit)),
        Err(tracker::TrackerError::NotOffered(_))
    ));
    assert!(unguarded.rpc().recorded().is_empty());
    let unedited = clacks(&["--protocol", "tracker/1.11"]);
    unedited.rpc().record();
    assert_eq!(
        temet_work_conformance::tracker::check_comments(&unedited, "night-watch", "2"),
        Ok(false)
    );
    assert!(unedited.rpc().recorded().is_empty());
    let unlabelled = clacks(&["--protocol", "tracker/1.12"]);
    unlabelled.rpc().record();
    let mut draft = tracker::Draft {
        title: "Oil the gate".into(),
        body: String::new(),
        labels: vec!["lamps".into()],
        milestone: None,
    };
    assert!(matches!(
        block_on(unlabelled.open("night-watch", &draft)),
        Err(tracker::TrackerError::NotOffered(_))
    ));
    assert!(unlabelled.rpc().recorded().is_empty());
    draft.labels.clear();
    block_on(unlabelled.open("night-watch", &draft)).expect("a plain issue is still filed");
    assert_eq!(unlabelled.rpc().recorded().len(), 1);
    let tracker = clacks(&[]);
    assert_eq!(
        temet_work_conformance::check_changes(
            ::tracker::Tracker::changes(&tracker),
            Default::default()
        ),
        Ok(())
    );
    assert_eq!(
        temet_work_conformance::tracker::check(&tracker, &NightWatch),
        Ok(())
    );
}

#[test]
fn a_tracker_that_lists_no_milestones_fails_the_contract_naming_its_step() {
    assert_eq!(
        temet_work_conformance::tracker::check(&clacks(&["--drop-milestones"]), &NightWatch),
        Err("a project with open milestones lists them".into())
    );
}

#[test]
fn the_example_runtime_passes_the_runtime_contract_through_the_bridge() {
    use harness::{Failure, Harness, Process};
    let old = nobby(&[]);
    assert_eq!(temet_work_conformance::harness::check(&old), Ok(()));
    old.rpc().record();
    assert_eq!(
        old.one_shot("imp", "Wind it", &Process),
        Err(Failure::NotOffered)
    );
    assert!(old.rpc().recorded().is_empty());
    for (protocol, features) in [("harness/1.11", "one_shot:imp"), ("harness/1.12", "other")] {
        let script = format!(
            r#"
import json, sys
for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    if method == "discover":
        result = dict(family="harness", protocol="{protocol}", features=["{features}"])
    elif method == "harness.takes":
        result = dict(models=[], efforts=[], permissions=[])
    elif method == "harness.takes_session_id":
        result = False
    else:
        assert method == "harness.one_shot"
        result = "unexpected call"
    print(json.dumps(dict(jsonrpc="2.0", id=request["id"], result=result)), flush=True)
"#
        );
        let unoffered =
            bridge::harness::start("watch", vec!["python3".into(), "-c".into(), script]).unwrap();
        assert_eq!(unoffered.small_model(), None, "{protocol} {features}");
        unoffered.rpc().record();
        assert_eq!(
            unoffered.one_shot("imp", "private", &Process),
            Err(Failure::NotOffered)
        );
        assert!(unoffered.rpc().recorded().is_empty());
    }
    let script = r#"
import json, sys
for line in sys.stdin:
    request = json.loads(line)
    params = request["params"]
    method = request["method"]
    if method == "discover":
        result = dict(family="harness", protocol="harness/1.12", features=["one_shot:imp"])
    elif method == "harness.takes":
        result = dict(models=[], efforts=[], permissions=[])
    elif method == "harness.takes_session_id":
        result = False
    else:
        assert method == "harness.one_shot"
        result = params["model"] + " says " + params["prompt"]
    print(json.dumps(dict(jsonrpc="2.0", id=request["id"], result=result)), flush=True)
"#;
    let offered =
        bridge::harness::start("watch", vec!["python3".into(), "-c".into(), script.into()])
            .unwrap();
    assert_eq!(offered.small_model(), Some("imp"));
    offered.rpc().record();
    assert_eq!(
        offered.one_shot("golem", "Wind it", &Process),
        Ok("golem says Wind it".into())
    );
    let calls = offered.rpc().recorded();
    assert_eq!(calls.len(), 1);
    assert!(against_schema("harness", &calls).is_empty());
}

#[test]
fn the_example_runner_passes_the_runner_contract_through_the_bridge() {
    assert_eq!(check_colon(&colon(&[])), Ok(()));
    for protocol in ["runner/1.0", "runner/1.2"] {
        let older = colon(&["--protocol", protocol]);
        older.rpc().record();
        assert_eq!(check_colon(&older), Ok(()), "{protocol}");
        let before = older.rpc().recorded().len();
        assert!(before > 10, "{protocol}: the calls are recorded");
        assert!(
            matches!(
                runner::Runner::status(&older, &runner::TerminalId("colon-99".into())),
                Err(runner::RunnerError::NotBuilt(_))
            ),
            "{protocol}"
        );
        assert_eq!(older.rpc().recorded().len(), before, "{protocol}: no call");
    }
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
    let replies = [
        json!({"signed_in":true}),
        json!({"signed_in":true,"plugins":[]}),
        json!({"signed_in":true,"plugins":["guild@watch"]}),
    ];
    let probes = replies.map(|result| json!({"method":"signed_in","params":{},"result":result}));
    assert_eq!(against_schema("harness", &probes), Vec::<String>::new());
    for probe in probes {
        let reply: harness::SignIn = serde_json::from_value(probe["result"].clone()).unwrap();
        assert_eq!(serde_json::to_value(reply).unwrap(), probe["result"]);
    }
    let nobby = nobby(&[]);
    nobby.rpc().record();
    assert_eq!(temet_work_conformance::harness::check(&nobby), Ok(()));
    let _ = harness::Harness::has_session(&nobby, Path::new("/watch"), "vetinari");
    let colon = colon(&[]);
    colon.rpc().record();
    assert_eq!(check_colon(&colon), Ok(()));
    let cat = runner::Start {
        program: runner::Program {
            argv: vec!["cat".into()],
            env: Vec::new(),
        },
        cwd: "/".into(),
        ..runner::Start::default()
    };
    let terminal = runner::Runner::start(&colon, &cat).expect("a terminal");
    let seen = runner::Runner::status(&colon, &terminal).expect("a status");
    assert_eq!((seen.status, seen.turns), (runner::Status::Unknown, None));
    assert_eq!(runner::Runner::stop(&colon, &terminal), Ok(()));
    let clacks = clacks(&[]);
    clacks.rpc().record();
    assert_eq!(
        temet_work_conformance::tracker::check(&clacks, &NightWatch),
        Ok(())
    );
    let (runtime, runner, tracker) = (
        nobby.rpc().recorded(),
        colon.rpc().recorded(),
        clacks.rpc().recorded(),
    );
    assert!(
        runtime.len() > 3 && runner.len() > 10 && tracker.len() > 10,
        "the calls are recorded"
    );
    assert!(
        tracker.iter().any(|c| c.get("error").is_some()),
        "a refused call's data is checked too"
    );
    let mut found = against_schema("harness", &runtime);
    found.extend(against_schema("runner", &runner));
    found.extend(against_schema("tracker", &tracker));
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
