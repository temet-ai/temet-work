//! Antigravity CLI agents the daemon starts side by side in one folder: each one's
//! status line and usage read, run as the built `temet-work` with what the daemon
//! gave them, name that agent's own conversation.

use std::process::{Command as Process, Output, Stdio};

use super::*;

pub(super) fn each_agy_agent_of_a_folder_is_read_by_its_own_launch() {
    let mut runtimes = harness::Harnesses::default();
    runtimes.add(Box::new(agy::harness::Agy));
    let on_agy = CONFIG.replace(
        "runtime = \"fake\"\nmodel = \"hex\"",
        "runtime = \"agy\"\nmodel = \"claude-sonnet-5-5\"",
    );
    let mut empty = world();
    empty.readers = Some("/srv/temet-work/readers".into());
    let (mut host, starts) = host_from(
        empty,
        runtimes,
        &format!("{on_agy}refining_at_once = 2\n"),
        None,
        vec![tracked("city/ankh", "1", 1), tracked("city/ankh", "2", 2)],
    );
    host.advance(0).expect("sync");
    host.advance(1).expect("usage programs");
    let scratch = socket_folder();
    let temet_work = |program: &[String], env: &[(String, String)], input: &str| -> Output {
        std::fs::write(scratch.path().join("input"), input).expect("input");
        Process::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(&program[1..])
            .env_remove("TEMET_WORK_STATUSLINE")
            .envs(env.iter().cloned())
            .env("HOME", scratch.path())
            .env("XDG_STATE_HOME", scratch.path())
            .stdin(std::fs::File::open(scratch.path().join("input")).expect("input"))
            .stderr(Stdio::inherit())
            .output()
            .expect("runs")
    };
    let started = starts.lock().expect("starts").clone();
    let [first, second] = started.as_slice() else {
        panic!("two refiners: {started:?}");
    };
    assert_eq!(first.cwd, second.cwd, "one readers' folder");
    let statusline = ["temet-work", "statusline", "agy"].map(String::from);
    let conversations = [
        (second, "2c5f39cb-3ab2-42e3-994a-1127e4ddb538"),
        (first, "1b4e28ba-2fa1-41d2-883f-0016d3cca427"),
    ];
    for (start, id) in conversations {
        let line = serde_json::json!({"cwd": start.cwd, "conversation_id": id}).to_string();
        let shown = temet_work(&statusline, &start.program.env, &line);
        assert!(shown.status.success(), "{shown:?}");
    }
    for (start, id) in conversations {
        let agent = AgentId::new(start.labels["agent"].clone());
        let read = &host.world().usage_programs[&agent];
        let found = temet_work(&read.argv, &read.env, "");
        let found = String::from_utf8(found.stdout).expect("utf-8");
        let line = serde_json::json!({"session_id": id}).to_string() + "\n";
        assert_eq!(found, line, "{read:?} of {start:?}");
    }
}
