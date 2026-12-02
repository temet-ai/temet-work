//! Agents on two runners at once: the fake runner, as `herdr`, the build's
//! default, and the tmux runner over tmux emulated in memory. A `runner =
//! "tmux"` setting, globally in the machine file, for a project, or a person's
//! for one issue, starts that scope's agents in tmux sessions; each runner
//! moves and reaches only the agents it holds; and an agent whose tmux screen
//! cannot be read shows `unknown` in `status`, never `working`.

use std::sync::Arc;

use runner::{Runner, TerminalId};
use temet_work::socket::{Reply, answer};
use temet_work_core::settings::Target;
use tmux::emulated::Emulated;
use tmux::runner::Tmux;

use super::*;

/// A host with both runners, two issues of ankh and `config`.
struct Two {
    host: Host,
    herdr: FakeRunner,
    emulated: Emulated,
    tmux: Tmux,
}

/// [`CONFIG`] with the group refining two issues at once and `extra` added
/// after ankh's `path`, where a `[project.settings]` table goes.
fn config(global: &str, project: &str) -> String {
    let with_project = CONFIG.replace(
        "path = \"/srv/ankh\"\n",
        &format!("path = \"/srv/ankh\"\n{project}"),
    );
    format!("{global}\n{with_project}refining_at_once = 2\n")
}

fn two(name: &str, config: &str) -> Two {
    let mut trackers = tracker::Trackers::default();
    trackers.add(Box::new(FakeTracker {
        issues: vec![tracked("city/ankh", "1", 1), tracked("city/ankh", "2", 2)],
        ..FakeTracker::default()
    }));
    let herdr = FakeRunner::named("herdr").prints("-c", "done\n");
    let emulated = Emulated::default();
    let scripts = test_folder(&format!("tmux-{name}"));
    let _ = std::fs::remove_dir_all(&scripts);
    let tmux = Tmux::default()
        .shell(Arc::new(emulated.clone()))
        .scripts(&scripts)
        .seed(1)
        .by_hand();
    let mut runners = runner::Runners::default();
    runners.add(Box::new(herdr.clone()));
    runners.add(Box::new(tmux.clone()));
    let mut host = Host::new(
        world(),
        vec![
            Box::new(trackers),
            Box::new(runners),
            Box::new(fake_runtimes()),
            Box::new(codehost::CodeHosts::default().every(0)),
        ],
        Box::new(Memory::default()),
    );
    for event in Config::parse(config).expect("config").events(host.world()) {
        host.handle(0, event).expect("config event");
    }
    Two {
        host,
        herdr,
        emulated,
        tmux,
    }
}

/// The agent each runner was asked to start, by its `agent` label: the fake's
/// starts, and the tmux sessions with theirs.
fn started(t: &Two) -> (Vec<String>, Vec<(String, String)>) {
    let herdr = t
        .herdr
        .starts()
        .lock()
        .expect("starts")
        .iter()
        .filter_map(|s| s.labels.get("agent").cloned())
        .collect();
    let tmux = t
        .emulated
        .sessions()
        .into_iter()
        .map(|session| {
            let labels = t.emulated.labels(&session).unwrap_or_default();
            (session, labels.get("agent").cloned().unwrap_or_default())
        })
        .collect();
    (herdr, tmux)
}

fn status(t: &Two) -> String {
    temet_work_core::text::text(t.host.world(), t.host.problems())
}

#[test]
fn a_runner_set_to_tmux_globally_starts_every_agent_in_tmux() {
    let mut t = two("global", &config("[settings]\nrunner = \"tmux\"\n", ""));
    t.host.advance(0).expect("sync");
    let (herdr, tmux) = started(&t);
    assert_eq!(herdr, Vec::<String>::new());
    assert_eq!(
        tmux,
        vec![
            ("refiner-1-1".to_string(), "refiner-1".to_string()),
            ("refiner-2-2".to_string(), "refiner-2".to_string())
        ]
    );
}

#[test]
fn a_runner_set_to_tmux_for_the_project_starts_its_agents_in_tmux() {
    let mut t = two(
        "project",
        &config("", "\n[project.settings]\nrunner = \"tmux\"\n"),
    );
    t.host.advance(0).expect("sync");
    let (herdr, tmux) = started(&t);
    assert_eq!(herdr, Vec::<String>::new());
    assert_eq!(tmux.len(), 2, "{tmux:?}");
}

#[test]
fn with_no_runner_set_every_agent_starts_on_the_builds_default() {
    let mut t = two("default", &config("", ""));
    t.host.advance(0).expect("sync");
    let (herdr, tmux) = started(&t);
    assert_eq!(
        herdr,
        vec!["refiner-1".to_string(), "refiner-2".to_string()]
    );
    assert_eq!(tmux, vec![]);
}

/// A person's `command`, which must be done.
fn person(t: &mut Two, command: Command) {
    let request = Request {
        by: None,
        secret: None,
        relayed: false,
        command,
    };
    let reply = answer(&mut t.host, 0, &request, &Peer::Unchecked).expect("answer");
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
}

/// Two issues, with a person's `runner = "tmux"` for ankh#2 only, set while
/// the daemon is held after the first sync, before any agent starts.
fn one_each(name: &str) -> Two {
    let mut t = two(name, &config("", ""));
    person(&mut t, Command::Hold);
    t.host.advance(0).expect("sync");
    person(
        &mut t,
        Command::Set {
            target: Target::parse("ankh#2"),
            role: None,
            key: "runner".into(),
            value: "tmux".into(),
        },
    );
    person(&mut t, Command::Resume);
    t.host.advance(0).expect("start");
    t
}

#[test]
fn a_person_setting_runner_tmux_for_one_issue_starts_only_its_agents_in_tmux() {
    let t = one_each("task");
    let (herdr, tmux) = started(&t);
    assert_eq!(herdr, vec!["refiner-1".to_string()]);
    assert_eq!(
        tmux,
        vec![("refiner-2-1".to_string(), "refiner-2".to_string())]
    );
    let labels = t.emulated.labels("refiner-2-1").expect("labels");
    assert_eq!(labels.get("issue").map(String::as_str), Some("ankh#2"));
}

#[test]
fn two_issues_run_at_once_one_on_herdr_and_one_on_tmux() {
    let mut t = one_each("both");
    let (one, two) = (AgentId::new("refiner-1"), AgentId::new("refiner-2"));
    let live = |t: &Two| {
        t.host
            .world()
            .agents
            .values()
            .filter(|a| a.state != temet_work_core::model::AgentState::Ended)
            .count()
    };
    assert_eq!(live(&t), 2, "both refiners run at once");
    let state = |t: &Two, a: &AgentId| t.host.world().agents[a].state.clone();
    let t1 = TerminalId("t1".into());

    // Each runner moves only its own agent.
    t.emulated
        .set_screen("refiner-2-1", "✢ Thinking… (2s)\n  esc to interrupt\n");
    t.tmux.poll_now();
    t.host.advance(1_000).expect("poll");
    assert!(matches!(
        state(&t, &two),
        temet_work_core::model::AgentState::Working { .. }
    ));
    assert_eq!(state(&t, &one), temet_work_core::model::AgentState::Idle);
    t.herdr.work(&t1);
    t.emulated.set_screen("refiner-2-1", "❯ \n");
    t.tmux.poll_now();
    t.host.advance(2_000).expect("poll");
    assert!(matches!(
        state(&t, &one),
        temet_work_core::model::AgentState::Working { .. }
    ));
    assert_eq!(state(&t, &two), temet_work_core::model::AgentState::Idle);
    t.herdr.unblock(&t1);
    t.host.advance(3_000).expect("poll");

    // Both have worked and sit idle: each is reminded through its own runner.
    let at = 3_000 + 10 * 60_000;
    t.tmux.poll_now();
    t.host.advance(at).expect("reminders");
    let on_tmux = t.emulated.screen("refiner-2-1").unwrap_or_default();
    assert!(on_tmux.contains("plan ankh#2"), "{on_tmux}");
    assert!(!on_tmux.contains("plan ankh#1"), "{on_tmux}");
    let on_herdr = t.herdr.screen(&t1).expect("screen");
    assert!(on_herdr.contains("plan ankh#1"), "{on_herdr}");
    assert!(!on_herdr.contains("plan ankh#2"), "{on_herdr}");
}

#[test]
fn an_unreadable_tmux_screen_shows_unknown_in_status() {
    let mut t = two("unknown", &config("[settings]\nrunner = \"tmux\"\n", ""));
    t.host.advance(0).expect("sync");
    t.emulated
        .set_screen("refiner-1-1", "✢ Thinking… (2s)\n  esc to interrupt\n");
    t.tmux.poll_now();
    t.host.advance(1_000).expect("poll");
    assert!(
        status(&t).contains("refiner-1 on ankh#1: working"),
        "{}",
        status(&t)
    );
    t.emulated
        .set_screen("refiner-1-1", "▝▜██████▀ half drawn\n");
    t.tmux.poll_now();
    t.host.advance(2_000).expect("poll");
    let text = status(&t);
    assert!(text.contains("refiner-1 on ankh#1: unknown"), "{text}");
    assert!(!text.contains("refiner-1 on ankh#1: working"), "{text}");
}
