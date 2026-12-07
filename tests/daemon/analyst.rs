//! The analyst through the command line, on the daemon with every part's fake: it reads
//! the working set's cases and issues and is refused the holdout's and the scorers'
//! source, while a person still reads the holdout.

use temet_work::socket;
use temet_work_core::cases::{Case, Side};
use temet_work_core::ids::{GroupId, ProjectId};
use temet_work_core::model::Role;

use super::*;

/// A key of ankh whose case falls on `side`, other than `not`.
fn key_on(side: Side, not: &[&str]) -> String {
    let ankh = ProjectId::new("ankh");
    (1..500)
        .map(|n| n.to_string())
        .find(|k| temet_work_core::cases::side(&ankh, k) == side && !not.contains(&k.as_str()))
        .expect("a key on that side")
}

#[test]
fn an_analysts_request_for_a_holdout_case_is_refused() {
    let ankh = ProjectId::new("ankh");
    let working = key_on(Side::Working, &[]);
    let holdout = key_on(Side::Holdout, &[]);
    let mut w = world();
    for key in [&working, &holdout] {
        let mut c = Case::listed(&ankh, key, None, 0);
        c.tests = vec![format!("tests/case_{key}.rs")];
        w.cases.insert((ankh.clone(), key.clone()), c);
    }
    let config = format!(
        "{}\n[settings]\nanalyst_budget = 500\n",
        CONFIG.replace("\"investigate\"]", "\"investigate\", \"analyse\"]")
    );
    let (mut host, starts) = host_from(
        w,
        fake_runtimes(),
        &config,
        None,
        vec![
            tracked("city/ankh", &working, 1),
            tracked("city/ankh", &holdout, 2),
        ],
    );
    host.advance(0).expect("advance");
    host.handle(
        0,
        temet_work_core::Event::AnalysisStarted {
            group: GroupId::new("watch"),
            agent: AgentId::new("analyst-1"),
            trigger: temet_work_core::offering::Trigger::Weekly,
            score_group: "author|none|fake/hex/high".into(),
            at_ms: 0,
        },
    )
    .expect("logged");
    host.advance(1).expect("advance");
    let analyst = &host.world().agents[&AgentId::new("analyst-1")];
    assert_eq!(analyst.role, Role::Analyst);
    let token = secret(&starts, "analyst-1");

    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("analyst-holdout.sock");
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    let run = move |args: Vec<String>, analyst: Option<&str>| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"));
        command
            .args(&args)
            .env("TEMET_WORK_SOCKET", &path)
            .env_remove("TEMET_WORK_DAEMON");
        match analyst {
            Some(secret) => command
                .env("TEMET_WORK_AGENT", "analyst-1")
                .env(SECRET_VAR, secret)
                .env(PERSON_VAR, ""),
            None => command
                .env_remove("TEMET_WORK_AGENT")
                .env_remove(SECRET_VAR)
                .env(PERSON_VAR, PERSON),
        };
        (args.join(" "), command.output().expect("runs"))
    };
    let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
    let refused = [
        format!("cases ankh --case {holdout}"),
        "cases ankh --holdout".to_string(),
        format!("issue ankh#{holdout}"),
        format!("notes ankh#{holdout}"),
        format!("steps ankh#{holdout}"),
        "show ankh crates/core/src/scores.rs".to_string(),
        format!("show ankh tests/case_{holdout}.rs"),
    ];
    let answered = [
        format!("cases ankh --case {working}"),
        format!("issue ankh#{working}"),
        "cases ankh".to_string(),
    ];
    let sent = refused.len() + answered.len() + 1;
    let client = {
        let (refused, answered) = (refused.clone(), answered.clone());
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for line in refused.iter().chain(&answered) {
                out.push(run(words(line), Some(&token)));
            }
            out.push(run(words("cases ankh --holdout"), None));
            out
        })
    };
    for _ in 0..sent {
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a request");
        let reply = socket::answer(&mut host, 2, &pending.request, &pending.peer).expect("answer");
        pending.answer(reply);
    }
    let out = client.join().expect("client");
    let text = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).trim().to_string();
    let err = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).trim().to_string();
    let (by_analyst, by_person) = out.split_at(sent - 1);
    let (were_refused, were_answered) = by_analyst.split_at(refused.len());
    for (line, o) in were_refused {
        assert_eq!(o.status.code(), Some(1), "{line}: {}", text(o));
        assert!(
            err(o).contains("analyst-1 is the analyst, which may not read"),
            "{line}: {}",
            err(o)
        );
    }
    for (line, o) in were_answered {
        assert_eq!(o.status.code(), Some(0), "{line}: {}", err(o));
    }
    let (_, list) = &were_answered[2];
    assert!(
        text(list).contains(&format!("{working} [working]")),
        "{}",
        text(list)
    );
    assert!(
        !text(list).contains(&format!("{holdout} [")),
        "{}",
        text(list)
    );
    let (line, person) = &by_person[0];
    assert_eq!(person.status.code(), Some(0), "{line}: {}", err(person));
    assert!(
        text(person).contains(&format!("{holdout} [holdout]")),
        "{}",
        text(person)
    );
}
