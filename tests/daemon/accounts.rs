//! Accounts kept in separate config folders, through the daemon on the fake runner:
//! an agent starts under the first listed account, with that account's folder in the
//! runtime's variable and trusted in its files.

use std::collections::BTreeMap;

use runner::fake::Call;
use temet_work_core::Event;
use temet_work_core::model::AgentAccount;

use super::*;

const WORK: &str = "/home/vimes/.claude-work";
const HOME: &str = "/home/vimes/.claude-home";
const NIGHT: &str = "/home/vimes/.codex-night";
const DAY: &str = "/home/vimes/.codex-day";

/// The machine file: the group's agent on `runtime` with `model`, two Claude
/// Code accounts and two Codex accounts, and `settings` as its
/// `[settings]` table.
fn config(runtime: &str, model: &str, settings: &str) -> String {
    let file = CONFIG.replace(
        "runtime = \"fake\"\nmodel = \"hex\"",
        &format!("runtime = \"{runtime}\"\nmodel = \"{model}\""),
    );
    format!(
        "{file}
[[account]]
id = \"work\"
runtime = \"claude\"
folder = \"{WORK}\"

[[account]]
id = \"home\"
runtime = \"claude\"
folder = \"{HOME}\"

[[account]]
id = \"night\"
runtime = \"codex\"
folder = \"{NIGHT}\"

[[account]]
id = \"day\"
runtime = \"codex\"
folder = \"{DAY}\"

[settings]
{settings}
"
    )
}

/// The test world, with a folder for the readers.
fn with_readers() -> World {
    let mut w = world();
    w.readers = Some("/srv/temet-work/readers".into());
    w
}

struct Started {
    /// The refiner's start, as the runner was given it.
    env: BTreeMap<String, String>,
    /// The account its `AgentAccount` logged.
    account: Option<AgentAccount>,
    /// The programs run before any agent started, as the trust step's.
    execs: Vec<runner::Program>,
}

/// The daemon on `file` and `world` takes ankh#1 for refining: the refiner's
/// start and what ran first.
fn refiner_on(file: &str, world: World) -> Started {
    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("accounts-home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("home");
    let mut runtimes = harness::Harnesses::default().with_home(&home);
    runtimes.add(Box::new(claude::harness::Claude));
    runtimes.add(Box::new(codex::harness::Codex));
    let fake = fake_runner();
    let calls = fake.calls();
    let (mut host, starts) = host_running(
        world,
        runtimes,
        file,
        None,
        Box::new(FakeTracker {
            issues: vec![tracked("city/ankh", "1", 1)],
            ..FakeTracker::default()
        }),
        runner::Runners::default(),
        fake,
    );
    host.advance(0).expect("advance");
    let account = host
        .logged()
        .iter()
        .any(|(_, e)| matches!(e, Event::AgentStarted { agent, .. } if agent.0 == "refiner-1"));
    assert!(account, "the refiner started");
    let account = host.logged().iter().find_map(|(_, e)| match e {
        Event::AgentAccount { agent, account } if agent.0 == "refiner-1" => Some(account.clone()),
        _ => None,
    });
    let starts = starts.lock().expect("starts");
    let refiner = starts
        .iter()
        .find(|s| s.labels.get("role").map(String::as_str) == Some("refiner"))
        .expect("the refiner's start");
    let execs = calls
        .lock()
        .expect("calls")
        .iter()
        .filter_map(|c| match c {
            Call::Exec { program, .. } => Some(program.clone()),
            _ => None,
        })
        .filter(|p| p.argv.iter().any(|a| a == "trust-folder"))
        .collect();
    Started {
        env: refiner.program.env.iter().cloned().collect(),
        account,
        execs,
    }
}

fn var<'a>(program: &'a runner::Program, name: &str) -> Option<&'a str> {
    program
        .env
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

pub(super) fn a_claude_agent_starts_under_the_first_listed_account() {
    let file = config("claude", "opus", "account = [\"work\", \"home\"]");
    let work = refiner_on(&file, with_readers());
    assert_eq!(
        work.env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
        Some(WORK)
    );
    let file = config("claude", "opus", "account = [\"home\", \"work\"]");
    let home = refiner_on(&file, with_readers());
    assert_eq!(
        home.env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
        Some(HOME)
    );
    assert_eq!(
        home.account,
        Some(AgentAccount {
            name: "home".into(),
            folder: HOME.into()
        })
    );
    assert!(!home.execs.is_empty());
    for trust in &home.execs {
        assert!(trust.argv.iter().any(|a| a == "claude"), "{:?}", trust.argv);
        assert_eq!(var(trust, "CLAUDE_CONFIG_DIR"), Some(HOME));
    }
}

pub(super) fn a_codex_agent_starts_under_its_runtimes_own_list_and_is_trusted_in_that_folder() {
    let file = config(
        "codex",
        "gpt-5-codex",
        "\"account.codex\" = [\"day\", \"night\"]",
    );
    let started = refiner_on(&file, with_readers());
    assert_eq!(started.env.get("CODEX_HOME").map(String::as_str), Some(DAY));
    assert_eq!(started.account.map(|a| a.name), Some("day".into()));
    assert!(!started.execs.is_empty());
    for trust in &started.execs {
        assert!(trust.argv.iter().any(|a| a == "codex"), "{:?}", trust.argv);
        assert_eq!(var(trust, "CODEX_HOME"), Some(DAY));
    }
}

pub(super) fn with_no_account_set_agents_start_on_the_daemons_own_sign_in() {
    let own = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|v| !v.is_empty());
    let claude = refiner_on(&config("claude", "opus", ""), with_readers());
    assert_eq!(claude.account, None);
    assert_eq!(claude.env.get("CLAUDE_CONFIG_DIR").cloned(), own);
    assert!(!claude.execs.is_empty());
    for trust in &claude.execs {
        assert_eq!(var(trust, "CLAUDE_CONFIG_DIR").map(String::from), own);
    }
    let codex = refiner_on(&config("codex", "gpt-5-codex", ""), with_readers());
    assert_eq!(codex.account, None);
    assert!(!codex.env.contains_key("CODEX_HOME"));
    assert!(!codex.execs.is_empty());
    for trust in &codex.execs {
        assert!(trust.argv.iter().any(|a| a == "codex"), "{:?}", trust.argv);
        assert_eq!(var(trust, "CODEX_HOME"), None);
    }
}
