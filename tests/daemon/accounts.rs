//! Accounts kept in separate config folders, through the daemon on the fake
//! runner with the real Claude Code and Codex harnesses: an agent starts under
//! the first listed account that is not limited, with that account's folder in
//! the runtime's variable, and its folder is trusted in that account's files;
//! with no `account` set an agent starts as before.

use std::collections::BTreeMap;

use runner::fake::Call;
use temet_work_core::Event;
use temet_work_core::ids::MachineId;
use temet_work_core::model::{Account, AgentAccount, Limit};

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

/// A world in which `limited`, an account of `runtime` on this machine, is at
/// its usage limit for the whole test.
fn world_limiting(limited: Option<(&str, &str)>) -> World {
    let mut w = world();
    // The readers' folder the daemon gives at start, so the refiner runs in
    // one and its folder is trusted first.
    w.readers = Some("/srv/temet-work/readers".into());
    if let Some((runtime, name)) = limited {
        w.limits.insert(
            Account {
                runtime: runtime.into(),
                machine: MachineId::new("local"),
                name: Some(name.into()),
            },
            Limit {
                resets_ms: u64::MAX / 4,
                opens_ms: u64::MAX / 4,
            },
        );
    }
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

#[test]
fn a_claude_agent_starts_under_the_first_listed_account_that_is_not_limited() {
    let file = config("claude", "opus", "account = [\"work\", \"home\"]");
    let free = refiner_on(&file, world_limiting(None));
    assert_eq!(
        free.env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
        Some(WORK)
    );
    let limited = refiner_on(&file, world_limiting(Some(("claude", "work"))));
    assert_eq!(
        limited.env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
        Some(HOME)
    );
    assert_eq!(
        limited.account,
        Some(AgentAccount {
            name: "home".into(),
            folder: HOME.into()
        })
    );
    // The folder is trusted in that account's files before each agent
    // starts: the refiner's and the investigator's, in the readers' folder.
    assert!(!limited.execs.is_empty());
    for trust in &limited.execs {
        assert!(trust.argv.iter().any(|a| a == "claude"), "{:?}", trust.argv);
        assert_eq!(var(trust, "CLAUDE_CONFIG_DIR"), Some(HOME));
    }
}

#[test]
fn a_codex_agent_starts_under_its_runtimes_own_list_and_is_trusted_in_that_folder() {
    let file = config(
        "codex",
        "gpt-5-codex",
        "\"account.codex\" = [\"night\", \"day\"]",
    );
    let started = refiner_on(&file, world_limiting(Some(("codex", "night"))));
    assert_eq!(started.env.get("CODEX_HOME").map(String::as_str), Some(DAY));
    assert_eq!(started.account.map(|a| a.name), Some("day".into()));
    assert!(!started.execs.is_empty());
    for trust in &started.execs {
        assert!(trust.argv.iter().any(|a| a == "codex"), "{:?}", trust.argv);
        assert_eq!(var(trust, "CODEX_HOME"), Some(DAY));
    }
}

#[test]
fn with_no_account_set_agents_start_on_the_daemons_own_sign_in() {
    let own = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|v| !v.is_empty());
    let claude = refiner_on(&config("claude", "opus", ""), world_limiting(None));
    assert_eq!(claude.account, None);
    assert_eq!(claude.env.get("CLAUDE_CONFIG_DIR").cloned(), own);
    assert!(!claude.execs.is_empty());
    for trust in &claude.execs {
        assert_eq!(var(trust, "CLAUDE_CONFIG_DIR").map(String::from), own);
    }
    // Codex's own config.toml is the person's: nothing trusts a folder there.
    let codex = refiner_on(&config("codex", "gpt-5-codex", ""), world_limiting(None));
    assert_eq!(codex.account, None);
    assert!(!codex.env.contains_key("CODEX_HOME"));
    assert!(codex.execs.is_empty(), "{:?}", codex.execs);
}
