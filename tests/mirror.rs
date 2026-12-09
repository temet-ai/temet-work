//! A repository's state and a client's writes through the daemon's socket
//! answers, with the mirror part on its fake service.

#![cfg(feature = "mirror")]

mod each;
use std::sync::Arc;

use mirror::fake::FakeMirror;
use mirror::{Mirror, Mirrors};
use temet_work::socket;
use temet_work_core::write::{Progress, Write, Written};
use temet_work_core::{Command, Host, Peer, Reply, Request, World};

const REPO: &str = "ankh-morpork/watch";

fn host() -> (Host, Arc<FakeMirror>) {
    let fake = Arc::new(FakeMirror::default());
    let mut part = Mirrors::default();
    part.add(fake.clone() as Arc<dyn Mirror>);
    let host = Host::new(World::default(), vec![Box::new(part)]);
    (host, fake)
}

fn ask(host: &mut Host, now_ms: u64, command: Command) -> Reply {
    socket::answer(host, now_ms, &Request::new(None, command), &Peer::Person).expect("answer")
}

fn kettle() -> Command {
    Command::Write {
        repo: REPO.into(),
        id: "omit-1796201000000-4211".into(),
        write: Write::Issue {
            title: "The Watch needs a new kettle".into(),
            body: "Nobby broke it.".into(),
            labels: Vec::new(),
            milestone: None,
        },
    }
}

fn a_write_is_pending_at_once_then_done_once_and_the_state_holds_it() {
    let (mut host, fake) = host();
    host.advance(1_000).expect("first call");
    let reply = ask(&mut host, 2_000, kettle());
    assert_eq!(
        serde_json::to_string(&reply).expect("json"),
        r#"{"reply":"write","id":"omit-1796201000000-4211","state":"pending"}"#
    );
    assert!(matches!(
        ask(&mut host, 2_001, kettle()),
        Reply::Write {
            progress: Progress::Pending,
            ..
        }
    ));
    host.advance(2_002).expect("the write runs");
    assert_eq!(fake.made().len(), 1);
    let again = ask(&mut host, 2_003, kettle());
    assert_eq!(
        serde_json::to_string(&again).expect("json"),
        r#"{"reply":"write","id":"omit-1796201000000-4211","state":"done","kind":"issue","issue":1,"url":"https://example.com/ankh-morpork/watch/issues/1"}"#
    );
    host.advance(2_004).expect("nothing more");
    assert_eq!(fake.made().len(), 1);
    let Reply::Repo { state } = ask(&mut host, 2_005, Command::Repo { repo: REPO.into() }) else {
        panic!("no state");
    };
    assert_eq!(state["issues"][0]["number"], 1);
    assert_eq!(state["pending"][0]["state"], "done");
    assert_eq!(state["pending"][0]["issue"], 1);
    assert!(matches!(
        host.world().writes["omit-1796201000000-4211"].progress,
        Progress::Done {
            done: Written::Issue { issue: 1, .. }
        }
    ));
}

fn a_bad_repository_or_id_is_refused() {
    let (mut host, _) = host();
    assert!(matches!(
        ask(
            &mut host,
            1,
            Command::Repo {
                repo: "watch".into()
            }
        ),
        Reply::Refused { .. }
    ));
    let Command::Write { write, .. } = kettle() else {
        unreachable!()
    };
    let bad = Command::Write {
        repo: REPO.into(),
        id: "no spaces".into(),
        write,
    };
    assert!(matches!(ask(&mut host, 2, bad), Reply::Refused { .. }));
}

fn a_pull_request_page_comes_back_as_a_pull_reply_and_a_bad_commit_is_refused() {
    let (mut host, fake) = host();
    let pull = |sha: &str| Command::Pull {
        repo: REPO.into(),
        number: 12,
        sha: sha.into(),
    };
    let reply = ask(&mut host, 1, pull("c0ffee1"));
    let line = serde_json::to_string(&reply).expect("json");
    assert!(line.starts_with(r#"{"reply":"pull","pull":{"#), "{line}");
    let Reply::Pull { pull: page } = reply else {
        panic!("no page: {reply:?}");
    };
    assert_eq!(page["number"], 12);
    assert_eq!(page["files"][0]["filename"], "src/bell.rs");
    assert_eq!(fake.pulls(), 1);
    assert!(matches!(
        ask(&mut host, 2, pull("main")),
        Reply::Refused { .. }
    ));
    let elsewhere = Command::Pull {
        repo: "watch".into(),
        number: 12,
        sha: "c0ffee1".into(),
    };
    assert!(matches!(
        ask(&mut host, 3, elsewhere),
        Reply::Refused { .. }
    ));
    assert_eq!(fake.pulls(), 1, "a refused ask reaches no service");
}

/// With every part of the build, `repo` reaches the mirror part, not a part
/// that reads code; in the sandbox GitHub's service calls nothing and says so.
#[cfg(all(feature = "codehost", feature = "mirror-github"))]
fn with_every_part_repo_reaches_the_mirror() {
    let mut host = Host::new(World::default(), temet_work::parts());
    let reply = ask(&mut host, 1, Command::Repo { repo: REPO.into() });
    let Reply::Refused { why } = reply else {
        panic!("not refused in the sandbox: {reply:?}");
    };
    assert!(why.contains("TEMET_WORK_SANDBOX"), "{why}");
}

#[test]
fn the_mirror_part_writes_and_reads_through_its_service() {
    each::cases!(
        a_write_is_pending_at_once_then_done_once_and_the_state_holds_it,
        a_bad_repository_or_id_is_refused,
        a_pull_request_page_comes_back_as_a_pull_reply_and_a_bad_commit_is_refused,
        #[cfg(all(feature = "codehost", feature = "mirror-github"))]
        with_every_part_repo_reaches_the_mirror,
    );
}
