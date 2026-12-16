//! Warm sessions through the command line, the socket, Claude Code's harness and the runner
//! part, on a runner that starts nothing.

use super::*;
use temet_work::socket;
use temet_work_core::ids::ProjectId;
use temet_work_core::version::Version;
use temet_work_core::warm::State;
use temet_work_core::{Event, Peer, Reply, View};

const MINUTE: u64 = 60_000;
const START: u64 = 1_000 * MINUTE;

fn claude() -> harness::Harnesses {
    let mut runtimes = harness::Harnesses::default();
    runtimes.add_checked(
        Box::new(claude::harness::Claude),
        claude::harness::readiness(),
    );
    runtimes.add_warm(Box::new(claude::harness::Claude));
    runtimes
}

/// Sends `line` as a person types it, keeping each command that reaches the daemon.
fn say(host: &mut Host, now: u64, line: &str, sent: &mut Vec<Command>) -> Reply {
    let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
    let request = temet_work::cli::request(&words, None, |_| panic!("no files")).expect(line);
    socket::send_prepared(&request, |request| {
        sent.push(request.command.clone());
        socket::answer(host, now, request, &Peer::Person)
    })
    .expect("the host goes on")
}

fn line(host: &Host) -> temet_work_core::warm::Line {
    let mut view = View::new(host.world(), &Default::default());
    let lines = view.projects.remove(0).warm;
    lines
        .into_iter()
        .find(|l| l.stage == "plan")
        .expect("a line")
}

/// What the runner was asked to start for the stage plan, with whether it was an agent.
fn plans(starts: &Starts) -> Vec<(bool, String)> {
    let starts = starts.lock().unwrap();
    let plan = starts.iter().filter(|s| {
        let role = s.labels.get("role").map(String::as_str);
        role == Some("refiner") || s.labels.contains_key("warm")
    });
    plan.map(|s| (s.labels.contains_key("agent"), s.program.argv.join(" ")))
        .collect()
}

#[test]
fn the_warm_command_and_a_stages_start_go_through_the_real_claude_harness() {
    let config = on_claude().replace(
        "path = \"/srv/ankh\"\n",
        "path = \"/srv/ankh\"\n[project.settings]\nwarm = true\nwarm_life = 30\n",
    );
    let (mut host, starts) = host_from(
        World {
            readers: Some("/srv/readers".into()),
            ..world()
        },
        claude(),
        &config.replace(
            "\"refine\", \"author\", \"review\", \"arbitrate\", \"investigate\"",
            "\"refine\"",
        ),
        None,
        vec![],
    );
    host.handle(START, Event::IssueFlowsEnabled).unwrap();
    for at in 0..3 {
        host.advance(START + at).unwrap();
    }
    assert_eq!(line(&host).state, State::Ready);
    assert_eq!(line(&host).cold_at_ms, Some(START + 30 * MINUTE));
    let [(false, warm)] = &plans(&starts)[..] else {
        panic!("one warm session: {:?}", plans(&starts));
    };
    assert!(warm.contains("--tools Read,Glob,Grep"), "{warm}");
    let id = host
        .world()
        .warm
        .values()
        .next()
        .unwrap()
        .session
        .clone()
        .unwrap()
        .id;

    let synced = |key: &str| Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: "Mend the clock".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    };
    host.handle(START + 5, synced("12")).unwrap();
    host.advance(START + 6).unwrap();
    let (agent, fork) = plans(&starts).pop().unwrap();
    assert!(agent);
    let begins = format!("claude --resume {id} --fork-session --system-prompt-snapshot off ");
    assert!(fork.starts_with(&begins), "{fork}");
    for own in [
        "--permission-mode auto",
        "--model opus",
        "--effort high",
        "--session-id ",
    ] {
        assert!(fork.contains(own), "{own} in {fork}");
    }
    assert!(
        !fork.contains("dontAsk") && !fork.contains("--safe-mode"),
        "{fork}"
    );
    let agents: Vec<_> = host.world().agents.values().collect();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].forked_from.as_ref(), Some(&id));
    assert_ne!(agents[0].session_id.as_ref(), Some(&id));

    let version = line(&host).version;
    let at = START + 10;
    let mut sent = Vec::new();
    let reply = say(&mut host, at, "warm ankh plan --expect 0", &mut sent);
    let Reply::Refused { conflict, .. } = reply else {
        panic!("{reply:?}");
    };
    assert_eq!(
        conflict.map(|c| c.current),
        Some(Version::Revision(version))
    );
    assert_eq!(sent.len(), 1, "a version given is sent as it is");
    let mut sent = Vec::new();
    let reply = say(&mut host, at, "warm ankh plan", &mut sent);
    let Reply::Applied { version: next, .. } = &reply else {
        panic!("{reply:?}");
    };
    assert_eq!(*next, Version::Revision(version + 1));
    assert!(
        matches!(
            sent.as_slice(),
            [Command::Version { .. }, Command::Warm { .. }]
        ),
        "{sent:?}"
    );
    for more in 1..4 {
        host.advance(at + more).unwrap();
    }
    assert_eq!(plans(&starts).iter().filter(|(agent, _)| !agent).count(), 2);
    assert_eq!(line(&host).state, State::Ready);

    let mut sent = Vec::new();
    say(&mut host, at + 5, "warm ankh --off", &mut sent);
    assert!(
        matches!(
            sent.as_slice(),
            [Command::Version { .. }, Command::Set { .. }]
        ),
        "{sent:?}"
    );
    assert!(!host.world().warms(&ProjectId::new("ankh")));
    let refused = say(&mut host, at + 6, "warm ankh plan --force", &mut Vec::new());
    assert!(
        matches!(&refused, Reply::Refused { why, .. } if why.contains("keeps no warm")),
        "{refused:?}"
    );
    host.handle(at + 7, synced("13")).unwrap();
    host.advance(at + 8).unwrap();
    assert_eq!(plans(&starts).iter().filter(|(agent, _)| !agent).count(), 2);
}
