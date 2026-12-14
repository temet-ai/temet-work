//! What lands on a project's default branch: the commits since the last
//! report, each with the pull request that made it, reported
//! ([`Event::Landed`]) only once every lookup worked.

use super::*;
use read::{NewCommit, ProjectFile, ProjectFileAt, Range, Since};
use temet_work_core::{Claims, Stream};

const REPO: &str = "ankh-morpork/watch";
const P: &str = "1111111111111111111111111111111111111111";
const M: &str = "2222222222222222222222222222222222222222";
const R: &str = "3333333333333333333333333333333333333333";
const S: &str = "4444444444444444444444444444444444444444";

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

/// Project watch on code host "fake", its own file read at `read`, and what
/// landed reported up to `landed`.
fn world(read: Option<&str>, landed: Option<&str>) -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch(),
        tracker: "fake".into(),
        name: REPO.into(),
        code_host: None,
        repo: None,
    });
    if let Some(commit) = read {
        w.apply(&Event::ProjectFileRead {
            project: watch(),
            commit: commit.into(),
            text: None,
            briefs: BTreeMap::new(),
        });
    }
    if let Some(upto) = landed {
        w.apply(&Event::Landed {
            history: Vec::new(),
            baseline: Some(upto.into()),
            project: watch(),
            upto: upto.into(),
            commits: Vec::new(),
        });
    }
    w
}

/// The part with `host`, keeping copies in a folder no read reaches: the fake
/// gives no clone address, so each read fails at once without git.
fn part(host: FakeCodeHost) -> CodeHosts {
    let mut part = CodeHosts::default().copies("/watch/unused-copy");
    part.add(Box::new(host));
    part
}

/// Pull request 12 of watch, which closes issue 7.
fn twelve() -> PullOfCommit {
    PullOfCommit {
        number: "12".into(),
        text: "Watch rota\n\nCloses #7".into(),
    }
}

/// A fake whose lookup of M answers `m`.
fn fake(m: Result<Option<PullOfCommit>, CodeHostError>) -> FakeCodeHost {
    let host = FakeCodeHost::default();
    host.commit_pulls
        .lock()
        .expect("commit pulls")
        .insert(M.into(), m);
    host
}

/// What the part starts a read of watch's own file with at `now_ms`, from the
/// one read it starts.
fn started(part: &mut CodeHosts, w: &World, now_ms: u64) -> Since {
    let (mut work, _) = part.read_files(w, now_ms);
    assert_eq!(work.len(), 1, "one read of watch's own file");
    let read = work
        .remove(0)
        .wait()
        .downcast::<FileRead>()
        .expect("a file read");
    read.since
}

/// The commits that landed after P: M, then R, which reverts M.
fn reverted() -> Range {
    Range {
        upto: R.into(),
        commits: vec![
            NewCommit {
                files: Some(vec!["src/rota.rs".into()]),
                commit: M.into(),
                at_ms: 1_700_000_120_000,
                landed: true,
                reverts: Vec::new(),
            },
            NewCommit {
                files: Some(vec!["src/rota.rs".into()]),
                commit: R.into(),
                at_ms: 1_700_000_180_000,
                landed: true,
                reverts: vec![M.into()],
            },
        ],
        cut: false,
    }
}

/// A read of watch started with `since` that found `head`, `text` as its own
/// file there, and `landed`.
fn found(
    since: Since,
    head: &str,
    text: Option<&str>,
    landed: Option<Result<Range, String>>,
) -> FileRead {
    FileRead {
        observation: None,
        project: watch(),
        since,
        read: Ok(ProjectFileAt {
            push: None,
            commit: head.into(),
            file: Some(ProjectFile {
                text: text.map(String::from),
                briefs: BTreeMap::new(),
                flow_unread: None,
            }),
            landed,
        }),
    }
}

/// The report of [`reverted`], with M's pull request.
fn reported() -> Event {
    Event::Landed {
        history: Vec::new(),
        baseline: Some(R.into()),
        project: watch(),
        upto: R.into(),
        commits: vec![
            temet_work_core::model::LandedCommit {
                commit: M.into(),
                at_ms: 1_700_000_120_000,
                landed: true,
                pull: Some("12".into()),
                closes: vec![7],
                reverts: Vec::new(),
            },
            temet_work_core::model::LandedCommit {
                commit: R.into(),
                at_ms: 1_700_000_180_000,
                landed: true,
                pull: None,
                closes: Vec::new(),
                reverts: vec![M.into()],
            },
        ],
    }
}

fn events(outcome: Outcome) -> Vec<Event> {
    match outcome {
        Outcome::Done { events, .. } => events,
        other => panic!("not done: {other:?}"),
    }
}

#[test]
fn the_count_starts_at_the_head_and_is_reported_with_the_file_at_once() {
    let host = fake(Ok(Some(twelve())));
    let asked = Arc::clone(&host.commits_asked);
    let mut part = part(host);
    let w = world(None, None);
    assert_eq!(started(&mut part, &w, 0), Since::Start);
    let outcome = part.file_read(
        &w,
        found(
            Since::Start,
            P,
            None,
            Some(Ok(Range {
                upto: P.into(),
                commits: Vec::new(),
                cut: false,
            })),
        ),
        0,
    );
    assert_eq!(
        events(outcome),
        [
            Event::ProjectFileRead {
                project: watch(),
                commit: P.into(),
                text: None,
                briefs: BTreeMap::new(),
            },
            Event::Landed {
                history: Vec::new(),
                baseline: Some(P.into()),
                project: watch(),
                upto: P.into(),
                commits: Vec::new(),
            },
        ]
    );
    assert!(asked.lock().expect("asked").is_empty());
}

#[test]
fn a_range_is_reported_once_each_landed_commits_pull_request_is_known_and_the_file_does_not_wait() {
    let host = fake(Ok(Some(twelve())));
    let asked = Arc::clone(&host.commits_asked);
    let mut part = part(host);
    let mut w = world(Some(P), Some(P));
    let id = IssueId::new("watch", "7");
    w.apply(&Event::IssueSynced {
        issue: id.clone(),
        labels: Some(vec!["lamps".into()]),
        title: "Light the lamps".into(),
        milestone: None,
        depends_on: vec![],
        order: 7,
        from_outside: false,
        closed: false,
    });
    let mut old = w.clone();
    old.project_files.get_mut(&watch()).unwrap().history_from = None;
    let pulls = [(M.to_string(), Some(twelve()))].into();
    assert_eq!(landed_event(&old, watch(), reverted(), &pulls), reported());
    assert_eq!(started(&mut part, &w, 0), Since::After(P.into()));
    let text = "[review]\nrounds = 3\n";
    let Outcome::Later { events: now, work } = part.file_read(
        &w,
        found(Since::After(P.into()), R, Some(text), Some(Ok(reverted()))),
        0,
    ) else {
        panic!("the lookups run away from the loop");
    };
    assert_eq!(
        now,
        [Event::ProjectFileRead {
            project: watch(),
            commit: R.into(),
            text: Some(text.into()),
            briefs: BTreeMap::new(),
        }]
    );
    for e in &now {
        w.apply(e);
    }
    assert_eq!(w.project_files[&watch()].landed.as_deref(), Some(P));
    part.files.get_mut(&watch()).expect("watched").pushed = true;
    assert_eq!(started(&mut part, &w, 1), Since::Off);
    assert_eq!(
        events(part.file_read(
            &w,
            found(Since::Off, S, Some("[review]\nrounds = 4\n"), None),
            1
        )),
        [Event::ProjectFileRead {
            project: watch(),
            commit: S.into(),
            text: Some("[review]\nrounds = 4\n".into()),
            briefs: BTreeMap::new(),
        }]
    );
    let landed = events(part.settled(work.wait(), &w, 2));
    let mut expected = reported();
    let Event::Landed { history, .. } = &mut expected else {
        unreachable!()
    };
    let mut record = w.snapshot_merge(
        &w.issues[&id],
        &watch(),
        "12",
        "",
        Some(vec!["src/rota.rs".into()]),
    );
    record.commit = Some(M.into());
    record.at_ms = 1_700_000_120_000;
    history.push(record);
    assert_eq!(landed, [expected]);
    assert!(part.files[&watch()].owed, "a read is owed");
    assert_eq!(
        *asked.lock().expect("asked"),
        [
            (REPO.to_string(), M.to_string()),
            (REPO.to_string(), R.to_string())
        ]
    );
    for e in &landed {
        w.apply(e);
    }
    assert_eq!(
        w.merged(
            &watch(),
            &Default::default(),
            Some("lamps"),
            Some("src/rota.rs")
        )
        .len(),
        1
    );
    assert_eq!(w.project_files[&watch()].landed.as_deref(), Some(R));
    let every = w.source_number(&watch(), "sync_every") * 1000;
    assert!(part.read_files(&w, every).0.is_empty());
    assert_eq!(started(&mut part, &w, every + 1), Since::After(R.into()));
    assert_eq!(part.problem(), None);
}

#[test]
fn a_failed_lookup_reports_nothing_and_the_next_read_lists_the_range_again() {
    let host = fake(Err(CodeHostError::Other("the clacks are down".into())));
    let pulls = Arc::clone(&host.commit_pulls);
    let mut part = part(host);
    let w = world(Some(R), Some(P));
    assert_eq!(started(&mut part, &w, 0), Since::After(P.into()));
    let at_head = FileRead {
        observation: None,
        project: watch(),
        since: Since::After(P.into()),
        read: Ok(ProjectFileAt {
            push: None,
            commit: R.into(),
            file: None,
            landed: Some(Ok(reverted())),
        }),
    };
    let Outcome::Later { events: now, work } = part.file_read(&w, at_head, 0) else {
        panic!("the lookups run away from the loop");
    };
    assert!(now.is_empty());
    assert_eq!(
        events(part.settled(work.wait(), &w, 1)),
        Vec::<Event>::new()
    );
    assert_eq!(
        part.problem().as_deref(),
        Some(
            "watch: the pull requests of the commits that landed on its default branch could \
             not be read: commit 222222222222: the clacks are down"
        )
    );
    let every = w.source_number(&watch(), "sync_every") * 1000;
    assert!(part.read_files(&w, every - 1).0.is_empty());
    assert_eq!(started(&mut part, &w, every), Since::After(P.into()));
    pulls
        .lock()
        .expect("commit pulls")
        .insert(M.into(), Ok(Some(twelve())));
    let Outcome::Later { work, .. } = part.file_read(
        &w,
        found(Since::After(P.into()), R, None, Some(Ok(reverted()))),
        every,
    ) else {
        panic!("the lookups run away from the loop");
    };
    assert_eq!(events(part.settled(work.wait(), &w, every)), [reported()]);
    assert_eq!(part.problem(), None);
    assert_eq!(
        events(part.file_read(
            &w,
            found(
                Since::After(R.into()),
                S,
                None,
                Some(Err("git could not list the commits".into()))
            ),
            every + 1
        )),
        [Event::ProjectFileRead {
            project: watch(),
            commit: S.into(),
            text: None,
            briefs: BTreeMap::new(),
        }]
    );
    assert!(
        part.problem()
            .is_some_and(|p| p.ends_with("could not be read: git could not list the commits")),
        "{:?}",
        part.problem()
    );
}

#[test]
fn a_daemon_that_does_not_write_the_projects_stream_lists_nothing() {
    let mut part = part(fake(Ok(Some(twelve()))));
    let mut w = world(Some(P), Some(P));
    w.claims = Some(Claims {
        daemon: "lancre".into(),
        others: [(Stream::Project(watch()), "ankh".to_string())].into(),
        ..Claims::default()
    });
    assert_eq!(started(&mut part, &w, 0), Since::Off);
}

/// A repository of its own under `dir`, whose stage file is committed as `put` leaves it.
struct Stages(std::path::PathBuf);

impl Stages {
    fn new(dir: &std::path::Path) -> Self {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).expect("a folder");
        let origin = Self(dir.join("origin"));
        std::fs::create_dir_all(origin.0.join(".temet")).expect("a folder");
        origin.git(&["init", "--quiet", "--initial-branch=main"]);
        origin
    }

    fn git(&self, args: &[&str]) -> String {
        let ran = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Sam Vimes",
                "-c",
                "user.email=vimes@example.com",
            ])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("git");
        assert!(ran.status.success(), "{args:?}: {ran:?}");
        String::from_utf8_lossy(&ran.stdout).trim().to_string()
    }

    fn commit(&self, put: impl FnOnce(&std::path::Path)) -> String {
        put(&self.0.join(temet_work_core::flow::FILE));
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "stages"]);
        self.git(&["rev-parse", "HEAD"])
    }
}

#[test]
fn flow_file_read_outcomes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/tmp")
        .join(format!("flow-outcomes-{}", std::process::id()));
    let origin = Stages::new(&dir);
    let flow = "[[stage]]\nname = \"plan\"\n";
    let copies = Arc::new(Copies::new(dir.join("copies")));
    let read = |again: bool, last: Option<&str>| {
        let before = copies.ran.lock().unwrap().len();
        let at = read::project_file(
            Arc::clone(&copies),
            read::Repo {
                project: watch(),
                name: REPO.into(),
                host: "fake".into(),
                url: origin.0.to_string_lossy().into_owned(),
            },
            last.map(String::from),
            again,
            Since::Off,
            50,
        )
        .expect("the repository is there");
        let ran = copies.ran.lock().unwrap()[before..]
            .iter()
            .filter(|args| args.iter().any(|a| a == "ls-tree" || a == "cat-file"))
            .count();
        let found = at.file.map(|f| {
            (
                f.briefs.get(temet_work_core::flow::FILE).cloned(),
                f.flow_unread,
            )
        });
        (at.commit, found, ran)
    };
    let none = origin.commit(|_| ());
    assert_eq!(read(false, None), (none, Some((None, None)), 2));
    let text = origin.commit(|at| std::fs::write(at, flow).unwrap());
    assert_eq!(
        read(false, None),
        (text.clone(), Some((Some(flow.into()), None)), 3),
        "a probe for each file and a read of the one there is"
    );
    assert_eq!(read(false, Some(&text)), (text.clone(), None, 0));
    let unread = |why: &str| Some((None, Some(why.to_string())));
    let bytes = origin.commit(|at| std::fs::write(at, [0xff, 0xfe, b'x']).unwrap());
    assert_eq!(
        read(false, Some(&text)),
        (bytes.clone(), unread("it is not UTF-8 text"), 3)
    );
    let folder = origin.commit(|at| {
        std::fs::remove_file(at).unwrap();
        std::fs::create_dir(at).unwrap();
        std::fs::write(at.join("plan"), "x").unwrap();
    });
    assert_eq!(
        read(false, Some(&bytes)),
        (folder.clone(), unread("it is not a file"), 2)
    );
    assert_eq!(
        read(true, Some(&folder)),
        (folder.clone(), unread("it is not a file"), 2),
        "the same head is read again when asked"
    );
    std::fs::remove_dir_all(&dir).unwrap();

    let mut part = part(FakeCodeHost::default());
    let mut w = world(Some(P), None);
    let outcome = |flow: Option<&str>, unread: Option<&str>| {
        let mut read = found(Since::Off, P, None, None);
        if let Ok(at) = &mut read.read
            && let Some(file) = &mut at.file
        {
            file.flow_unread = unread.map(String::from);
            file.briefs
                .extend(flow.map(|f| (temet_work_core::flow::FILE.to_string(), f.to_string())));
        }
        read
    };
    let every = w.source_number(&watch(), "sync_every") * 1000;
    let mut settle = |w: &mut World, read: FileRead, at: u64| {
        part.read_files(w, at);
        let Outcome::Done { events, .. } = part.file_read(w, read, at) else {
            panic!("nothing landed");
        };
        for e in &events {
            w.apply(e);
        }
        let retry = part.files[&watch()].retry;
        (events.len(), retry, part.problem())
    };
    let why = "git could not read it";
    let unread = |w: &World| w.project_files[&watch()].flow_unread.clone();
    let mut at = 0;
    assert_eq!(
        settle(&mut w, outcome(None, Some(why)), at),
        (2, Some((1, every)), None)
    );
    assert_eq!(unread(&w).as_deref(), Some(why));
    at += every;
    let (events, retry, _) = settle(&mut w, outcome(None, Some(why)), at);
    assert_eq!((events, retry.unwrap().0), (0, 2), "said once, tried later");
    at = retry.unwrap().1;
    let mut lost = outcome(None, None);
    lost.read = Err("cannot reach the clacks".into());
    let (events, retry, problem) = settle(&mut w, lost, at);
    assert_eq!(events, 0);
    assert!(problem.is_some(), "the read that failed is a problem");
    assert_eq!(
        unread(&w).as_deref(),
        Some(why),
        "which says nothing of the file"
    );
    at = retry.unwrap().1;
    assert_eq!(
        settle(&mut w, outcome(Some(flow), None), at),
        (1, None, None),
        "the same head, read at last"
    );
    assert_eq!(unread(&w), None);
    assert_eq!(settle(&mut w, outcome(Some(flow), None), at).0, 0);
}
