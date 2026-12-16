//! The bridges against the example extensions in `tests/ext/`: `nobby`, a
//! runtime, and `colon`, a runner.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bridge::rpc::Rpc;
use harness::{Blocking, Brief, Harness, Role};
use runner::{Program, Runner, RunnerError, Start, Status, TerminalId};

fn example(path: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/ext")
        .join(path)
        .to_string_lossy()
        .into_owned()
}

fn nobby(flags: &[&str]) -> Vec<String> {
    let mut command = vec![example("runtime/nobby")];
    command.extend(flags.iter().map(|f| f.to_string()));
    command
}

fn colon(flags: &[&str]) -> Vec<String> {
    let mut command = vec![example("runner/colon")];
    command.extend(flags.iter().map(|f| f.to_string()));
    command
}

fn brief() -> Brief {
    Brief {
        role: Role::Author,
        issue: Some(harness::IssueId::new("watch", "12")),
        task: "Mend the clock on the Watch House.".into(),
        runtime: Some("nobby".into()),
        model: Some("hex".into()),
        effort: Some("high".into()),
        permission: "auto".into(),
        folder: None,
        session_id: None,
        compact_at: None,
        subagent_model: None,
        sandbox: None,
    }
}

#[test]
fn discover_gives_the_family_version_and_features() {
    let rpc = Rpc::new("nobby", "harness", 1, 0, nobby(&[]));
    let found = rpc.discover().expect("nobby discovers");
    assert_eq!(found.family, "harness");
    assert_eq!(found.protocol, "harness/1.0");
    assert!(found.features.is_empty());
}

#[test]
fn unknown_fields_and_features_are_ignored() {
    let nobby = bridge::harness::start("nobby", nobby(&["--extra"])).expect("starts");
    assert_eq!(nobby.features(), ["octarine"]);
    assert_eq!(nobby.takes().efforts, ["low", "high"]);
}

#[test]
fn a_major_version_the_build_lacks_is_refused_naming_both() {
    let refused = bridge::harness::start("nobby", nobby(&["--protocol", "harness/2.0"]))
        .err()
        .expect("refused");
    assert_eq!(
        refused,
        "extension nobby speaks harness/2.0; this build speaks harness/1"
    );
}

#[test]
fn an_extension_of_the_other_family_is_refused() {
    let refused = bridge::harness::start("colon", colon(&[]))
        .err()
        .expect("refused");
    assert!(
        refused.contains("extension colon is a runner extension speaking runner/1.3")
            && refused.contains("configured as a harness extension"),
        "{refused}"
    );
}

#[test]
fn the_runtime_makes_its_program_with_the_briefs_model_and_effort() {
    let current = format!("harness/1.{}", harness::wire::MINOR);
    let brief_for_run = harness::ScheduleBrief {
        task: "/lamps\nInspect the clock".into(),
        permission: "auto".into(),
        ..Default::default()
    };
    for (case, flags, accepted) in [
        (
            "one-shot",
            vec!["--scheduled", "--protocol", "harness/1.12"],
            false,
        ),
        (
            "transcript",
            vec!["--scheduled", "--protocol", "harness/1.13"],
            false,
        ),
        ("missing", vec!["--protocol", current.as_str()], false),
        (
            "offered",
            vec!["--scheduled", "--protocol", current.as_str()],
            true,
        ),
    ] {
        let adapter = bridge::harness::start("nobby", nobby(&flags)).unwrap();
        let reply = adapter.schedule_program(&brief_for_run);
        if accepted {
            assert_eq!(
                reply.unwrap().argv.last(),
                Some(&brief_for_run.task),
                "{case}"
            );
        } else {
            assert!(reply.unwrap_err().contains("schedule_program"), "{case}");
        }
    }
    let nobby = bridge::harness::start("nobby", nobby(&[])).expect("starts");
    assert_eq!(nobby.id(), "nobby");
    assert!(nobby.takes_session_id());
    let scheduled = harness::ScheduleBrief {
        task: "Inspect the clock".into(),
        ..Default::default()
    };
    assert!(
        nobby
            .schedule_program(&scheduled)
            .unwrap_err()
            .contains("schedule_program")
    );
    let program = nobby.try_program(&brief()).expect("a program");
    assert_eq!(
        program.argv,
        [
            "nobby-agent",
            "--model",
            "hex",
            "--effort",
            "high",
            "--permission",
            "auto",
            "Mend the clock on the Watch House."
        ]
    );
}

#[test]
fn a_runtimes_error_comes_back_with_its_reason() {
    let nobby = bridge::harness::start("nobby", nobby(&["--fail-program"])).expect("starts");
    let why = nobby.try_program(&brief()).expect_err("refused");
    assert_eq!(
        why,
        "extension nobby: program: nobby cannot find its agent today"
    );
    assert!(nobby.program(&brief()).argv.is_empty());
}

#[test]
fn a_line_that_is_not_json_rpc_is_skipped_and_the_next_answer_still_arrives() {
    let nobby = bridge::harness::start("nobby", nobby(&["--noise"])).expect("starts");
    assert!(nobby.try_program(&brief()).is_ok());
}

#[test]
fn a_child_that_exits_is_started_again_on_the_next_call() {
    let nobby = bridge::harness::start("nobby", nobby(&["--exit-after", "3"])).expect("starts");
    let deadline = Instant::now() + Duration::from_secs(5);
    while nobby.rpc().running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!nobby.rpc().running(), "nobby exited");
    assert_eq!(nobby.rpc().exits(), 1);
    assert!(nobby.try_program(&brief()).is_ok());
    assert!(nobby.rpc().running());
}

/// Each example exits at the end of its input, as the contract asks: the
/// daemon's end, however it ends, closes its children's input.
#[test]
fn a_child_exits_when_its_input_closes() {
    for command in [nobby(&[]), colon(&[])] {
        let mut child = std::process::Command::new(&command[0])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("the example starts");
        drop(child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut exited = None;
        while exited.is_none() && Instant::now() < deadline {
            exited = child.try_wait().expect("try_wait");
            std::thread::sleep(Duration::from_millis(10));
        }
        if exited.is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        assert!(
            exited.is_some_and(|s| s.success()),
            "{} exits at the end of its input",
            command[0]
        );
    }
}

fn start(item: &str) -> Start {
    Start {
        program: Program {
            argv: vec!["cat".into()],
            env: Vec::new(),
        },
        cwd: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        labels: [("item".to_string(), item.to_string())].into(),
        machine: None,
    }
}

#[test]
fn a_runner_error_comes_back_as_the_runner_error() {
    let colon = bridge::runner::start("colon", colon(&[])).expect("starts");
    let t = TerminalId("colon-99".into());
    assert_eq!(
        colon.send(&t, "Ook.", false),
        Err(RunnerError::Unknown(t.clone()))
    );
    let program = Program {
        argv: vec!["false".into()],
        env: Vec::new(),
    };
    assert_eq!(
        colon.exec(None, &program),
        Err(RunnerError::Other("false exited 1".into()))
    );
}

#[test]
fn the_feed_brings_a_terminals_updates_once_the_runner_is_followed() {
    let colon = bridge::runner::start("colon", colon(&[])).expect("starts");
    let feed = colon.feed();
    assert!(!feed.following(), "nothing is followed before follow");
    colon.follow().expect("follows");
    assert!(feed.following());
    assert_eq!(feed.listed(), Some(Vec::new()), "the first list is whole");
    let t = colon.start(&start("watch#12")).expect("a terminal");
    colon.poll();
    let updates = feed.updates();
    assert!(
        updates.iter().any(
            |u| u.terminal == t && u.labels.get("item").map(String::as_str) == Some("watch#12")
        ),
        "{updates:?}"
    );
    colon.stop(&t).expect("stopped");
    colon.poll();
    assert_eq!(feed.latest(&t), Some(Status::Gone));
}

/// Waits up to 5 s for `colon`'s program to stop running.
fn until_stopped(colon: &bridge::runner::Bridged) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while colon.rpc().running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!colon.rpc().running(), "colon exited");
}

#[test]
fn a_terminal_started_just_before_its_program_exits_is_lost_and_the_poll_starts_nothing() {
    let colon = bridge::runner::start("colon", colon(&["--exit-after", "2"])).expect("starts");
    let t = colon.start(&start("watch#14")).expect("a terminal");
    until_stopped(&colon);
    let feed = colon.feed();
    colon.poll();
    colon.poll();
    let lost: Vec<_> = feed
        .updates()
        .into_iter()
        .filter(|u| u.terminal == t && u.status == Status::Lost)
        .collect();
    assert_eq!(lost.len(), 1, "the terminal is lost once");
    assert!(!colon.rpc().running(), "a poll does not start the program");
    assert_eq!(colon.rpc().exits(), 1);
    assert!(!feed.following());
    assert!(
        feed.problem().is_some_and(|p| p.contains("not running")),
        "{:?}",
        feed.problem()
    );
    colon.follow().expect("follow starts it again");
}

/// The terminals reported lost so far, by `feed`.
fn lost(feed: &std::sync::Arc<dyn runner::Feed>) -> Vec<TerminalId> {
    feed.updates()
        .into_iter()
        .filter(|u| u.status == Status::Lost)
        .map(|u| u.terminal)
        .collect()
}

#[test]
fn a_program_that_exits_during_a_poll_is_not_started_again_and_its_terminals_are_lost() {
    let colon = bridge::runner::start("colon", colon(&["--exit-after", "3"])).expect("starts");
    let t = colon.start(&start("watch#15")).expect("a terminal");
    let feed = colon.feed();
    colon.poll();
    assert_eq!(
        colon.rpc().generation(),
        1,
        "the poll started no second program"
    );
    assert!(!feed.following());
    until_stopped(&colon);
    colon.poll();
    assert_eq!(lost(&feed), [t], "the terminal is lost once");
    assert_eq!(colon.rpc().generation(), 1);
}

#[test]
fn a_terminal_of_a_program_started_since_is_not_lost_with_the_old_ones() {
    let colon = bridge::runner::start("colon", colon(&["--exit-after", "2"])).expect("starts");
    let old = colon.start(&start("watch#16")).expect("a terminal");
    until_stopped(&colon);
    let new = colon
        .start(&start("watch#17"))
        .expect("a terminal of a new program");
    assert_eq!(colon.rpc().generation(), 2);
    let feed = colon.feed();
    colon.poll();
    assert_eq!(
        lost(&feed),
        [old],
        "only the old program's terminal is lost"
    );
    until_stopped(&colon);
    colon.poll();
    assert_eq!(
        lost(&feed),
        [new],
        "the new one is lost when its program exits"
    );
}

#[test]
fn a_terminal_started_while_a_poll_waits_for_the_list_is_kept() {
    let colon = bridge::runner::start(
        "colon",
        colon(&["--hold-listed", "300", "--exit-after", "6"]),
    )
    .expect("starts");
    let feed = colon.feed();
    let polled = colon.clone();
    let polling = std::thread::spawn(move || polled.poll());
    std::thread::sleep(Duration::from_millis(100));
    let t = colon.start(&start("watch#18")).expect("a terminal");
    polling.join().expect("the poll ends");
    until_stopped(&colon);
    colon.poll();
    assert!(
        lost(&feed).contains(&t),
        "the terminal is lost with its program"
    );
}

#[test]
fn a_program_run_to_its_end_does_not_read_the_runners_input() {
    let colon = bridge::runner::start("colon", colon(&[])).expect("starts");
    let cat = Program {
        argv: vec!["cat".into()],
        env: Vec::new(),
    };
    assert_eq!(
        colon.exec_within(None, &cat, Duration::from_secs(5)),
        Ok(String::new()),
        "cat reads nothing and ends"
    );
    let t = TerminalId("colon-99".into());
    assert_eq!(
        colon.send(&t, "Ook.", false),
        Err(RunnerError::Unknown(t.clone())),
        "the next call is still answered"
    );
}

#[test]
fn a_runner_child_that_exits_reports_its_terminals_lost() {
    let colon = bridge::runner::start("colon", colon(&["--exit-after", "6"])).expect("starts");
    let t = colon.start(&start("watch#13")).expect("a terminal");
    colon.poll();
    let deadline = Instant::now() + Duration::from_secs(5);
    while colon.rpc().running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    colon.poll();
    let feed = colon.feed();
    let lost: Vec<_> = feed
        .updates()
        .into_iter()
        .filter(|u| u.terminal == t && u.status == Status::Lost)
        .collect();
    assert_eq!(lost.len(), 1, "the terminal is lost once");
    assert_eq!(
        lost[0].labels.get("item").map(String::as_str),
        Some("watch#13")
    );
}

#[test]
fn a_runtimes_call_about_a_folder_runs_there_when_it_has_a_manifest() {
    use bridge::manifest::{Entry, Manifest};
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = Entry {
        family: "runtime".into(),
        ..Entry::default()
    };
    let launch = Manifest::read(&folder.join("../../../tests/ext/runtime"))
        .and_then(|m| m.granted(&entry, &[]))
        .expect("granted");
    let nobby = bridge::harness::start("nobby", launch).expect("starts");
    nobby.rpc().record();
    let shared = nobby.rpc().clone();
    let at = folder.display().to_string();
    assert_eq!(
        nobby.trust_program(&folder).expect("a program").argv,
        ["nobby-trust", at.as_str()]
    );
    assert!(shared.running() && shared.generation() == 1);
    assert_eq!(nobby.rpc().recorded().len(), 1, "a placed call is recorded");
    assert!(
        nobby
            .trust_program(std::path::Path::new("/nonexistent/watch"))
            .is_some(),
        "a folder on another machine is asked about all the same"
    );
    assert_eq!(
        nobby.read_only().trust(&folder, &folder),
        Err(
            "extension nobby: harness.trust is in its acts, the calls that change something, and \
             this run is read only"
                .into()
        )
    );
}
