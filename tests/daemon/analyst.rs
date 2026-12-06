//! What an analyst may read, through the command line against an in-process daemon: the
//! working set, not the holdout, its issues, its notes or its hidden tests.

use temet_work::socket;
use temet_work_core::eval::CaseSet;
use temet_work_core::ids::{AgentId, CaseId, IssueId};
use temet_work_core::launch::{PERSON_VAR, SECRET_VAR};
use temet_work_core::Event;

use super::*;

#[test]
fn an_analysts_request_for_a_holdout_case_is_refused() {
    let config = CONFIG.replace(
        "\"investigate\"]",
        "\"investigate\", \"analyse\"]",
    );
    let (mut host, starts) = host_from(
        world(),
        fake_runtimes(),
        &config,
        None,
        vec![tracked("city/ankh", "1", 1), tracked("city/ankh", "3", 3)],
    );
    host.advance(0).expect("advance");
    let cases = [
        ("w1", "1", CaseSet::Working),
        ("h1", "3", CaseSet::Holdout),
    ];
    for (case, issue, set) in cases {
        host.handle(
            1,
            Event::CaseFiled {
                case: CaseId::new(case),
                issue: IssueId::new("ankh", issue),
                set,
            },
        )
        .expect("a case");
    }
    host.handle(
        2,
        Event::AnalysisStarted {
            group: temet_work_core::ids::GroupId::new("watch"),
            agent: AgentId::new("analyst-1"),
            trigger: temet_work_core::eval::Trigger::Weekly,
            score_group: "review:v1:deep".into(),
            at_ms: 2,
        },
    )
    .expect("an analysis");
    host.advance(3).expect("advance");
    let token = secret(&starts, "analyst-1");
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("analyst-reads.sock");
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    let run = move |args: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"));
        command
            .args(args)
            .env("TEMET_WORK_SOCKET", &path)
            .env_remove("TEMET_WORK_DAEMON")
            .env("TEMET_WORK_AGENT", "analyst-1")
            .env(SECRET_VAR, &token)
            .env(PERSON_VAR, "");
        command.output().expect("runs")
    };
    let lines: [&[&str]; 8] = [
        &["cases", "h1"],
        &["cases", "--set", "holdout"],
        &["issue", "ankh#3"],
        &["notes", "ankh#3"],
        &["cases", "w1"],
        &["cases"],
        &["issue", "ankh#1"],
        &["variants"],
    ];
    let client = std::thread::spawn(move || lines.map(|line| run(line)));
    for _ in 0..lines.len() {
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a request");
        let reply = socket::answer(&mut host, 4, &pending.request, &pending.peer).expect("answer");
        pending.answer(reply);
    }
    let [case, list, issue, notes, working, set, readable, variants] =
        client.join().expect("client");
    let out = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).trim().to_string();
    let err = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).trim().to_string();
    for refused in [&case, &list, &issue, &notes] {
        assert_eq!(refused.status.code(), Some(1), "{}", out(refused));
        assert!(err(refused).contains("holdout"), "{}", err(refused));
    }
    for read in [&working, &set, &readable, &variants] {
        assert_eq!(read.status.code(), Some(0), "{}", err(read));
    }
    assert!(out(&working).contains("w1: working, from ankh#1"), "{}", out(&working));
    assert!(out(&set).contains("w1") && !out(&set).contains("h1"), "{}", out(&set));
}
