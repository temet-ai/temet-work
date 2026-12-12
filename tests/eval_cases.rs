//! Eval cases through a running daemon, over a bare repository made here: a person asks
//! for a build, each case's tests run for real in `sh` in the case worktree, and the
//! person reads the cases back; a `watch` client sees none of it.

#![cfg(all(
    feature = "store",
    feature = "tracker",
    feature = "runner",
    feature = "codehost",
    feature = "runner-tmux"
))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use codehost::{Closer, MergedPull};
use store::Fake;
use temet_work::Keep;
use temet_work::config::Config;
use temet_work::daemon::{Daemon, Input, Views, now_ms};
use temet_work::socket::Pending;
use temet_work_core::ids::{AgentId, DecisionId, IssueId, ProjectId};
use temet_work_core::model::{Check, Decision, DecisionKind, Plan, Review};
use temet_work_core::settings::Target;
use temet_work_core::version::Guard;
use temet_work_core::{Command, Host, Object, ObjectKey, Peer, Reply, Request, World};
use tracker::{FakeTracker, TrackedIssue};

/// How long a reply may take on a machine busy with other builds.
const AT_ONCE: Duration = Duration::from_secs(10);

/// The most a whole build of a test's cases may take.
const WITHIN: Duration = Duration::from_secs(20);

/// How long to wait between two reads of where the cases stand.
const BETWEEN: Duration = Duration::from_millis(20);

/// The project and its name on the fake tracker and code host.
const ANKH: &str = "ankh";
const CITY_ANKH: &str = "city/ankh";

/// When the first pull request merged; each later one a second after.
const MERGED_MS: u64 = 1_795_168_800_000;

/// The test command every case of a project with one runs.
const CASE_TEST: &str = "sh tests/check.sh";

/// What `src/lib.sh` holds before any change.
const LIB: &str = "watch_house() { echo 'Pseudopolis Yard'; }\n";

/// A test that finds the word `vimes_counts` in `src/lib.sh`.
const VIMES_TEST: &str = "grep -q vimes_counts src/lib.sh\n";

/// What `src/lib.sh` holds once the Watch counts its coppers.
const COUNTED: &str = "watch_house() { echo 'Pseudopolis Yard'; }\n\
                       vimes_counts() { echo 'Carrot Detritus Nobby'; }\n";

/// A folder for one test's files, under cargo's folder for test files.
fn test_folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("eval-cases")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Process::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Sam Vimes")
        .env("GIT_AUTHOR_EMAIL", "vimes@example.com")
        .env("GIT_COMMITTER_NAME", "Sam Vimes")
        .env("GIT_COMMITTER_EMAIL", "vimes@example.com")
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// One merged change: the issue it closed (and the pull request's number,
/// the same), and the files its head writes.
#[derive(Clone, Copy)]
struct Change<'a> {
    key: &'a str,
    files: &'a [(&'a str, &'a str)],
}

/// A merged change's commits.
#[derive(Clone, Debug)]
struct Commits {
    base: String,
    head: String,
    merge: String,
    merged_ms: u64,
}

/// The project's repository: the bare origin the code host clones, the
/// checkout its work folder is a worktree of, and each change's commits.
struct Repo {
    origin: PathBuf,
    checkout: PathBuf,
    changes: BTreeMap<String, Commits>,
}

/// One commit of a `git fast-import` stream: `mark` on `branch`, after
/// `from`'s mark when it has one, writing `files` with `message`.
fn commit(
    stream: &mut String,
    mark: usize,
    branch: &str,
    from: Option<usize>,
    message: &str,
    files: &[(&str, &str)],
) {
    let at = MERGED_MS / 1_000 + mark as u64;
    stream.push_str(&format!(
        "commit {branch}\nmark :{mark}\n\
         committer Sam Vimes <vimes@example.com> {at} +0000\n\
         data {}\n{message}\n",
        message.len() + 1
    ));
    if let Some(from) = from {
        stream.push_str(&format!("from :{from}\n"));
    }
    for (path, text) in files {
        stream.push_str(&format!(
            "M 100644 inline {path}\ndata {}\n{text}\n",
            text.len()
        ));
    }
}

/// A repository whose main starts with [`LIB`], then takes each of `changes` in turn:
/// its head is a commit on main's tip, kept as `refs/pull/KEY/head`, and main moves on
/// by a squash of it. One `git fast-import` writes the history into the bare origin.
fn repo(dir: &Path, changes: &[Change]) -> Repo {
    let origin = dir.join("origin.git");
    let to = origin.to_string_lossy().into_owned();
    git(dir, &["init", "--quiet", "--bare", "-b", "main", &to]);
    let mut stream = String::new();
    commit(
        &mut stream,
        1,
        "refs/heads/main",
        None,
        "The watch house",
        &[("src/lib.sh", LIB)],
    );
    let mut marks = Vec::new();
    let mut tip = 1;
    for change in changes {
        let (head, merge) = (tip + 1, tip + 2);
        let message = format!("Change {}", change.key);
        let pull = format!("refs/pull/{}/head", change.key);
        commit(&mut stream, head, &pull, Some(tip), &message, change.files);
        let squash = format!("{message} (#{})", change.key);
        commit(
            &mut stream,
            merge,
            "refs/heads/main",
            Some(tip),
            &squash,
            change.files,
        );
        marks.push((change.key, tip, head, merge));
        tip = merge;
    }
    let exported = dir.join("marks");
    let mut import = Process::new("git")
        .arg("-C")
        .arg(&origin)
        .args(["fast-import", "--quiet"])
        .arg(format!("--export-marks={}", exported.display()))
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("git fast-import runs");
    std::io::Write::write_all(
        &mut import.stdin.take().expect("its input"),
        stream.as_bytes(),
    )
    .expect("the stream");
    assert!(import.wait().expect("it ends").success(), "git fast-import");
    let ids: BTreeMap<usize, String> = std::fs::read_to_string(&exported)
        .expect("the marks")
        .lines()
        .filter_map(|l| {
            let (mark, id) = l.split_once(' ')?;
            Some((mark.trim_start_matches(':').parse().ok()?, id.to_string()))
        })
        .collect();
    let out = marks
        .into_iter()
        .enumerate()
        .map(|(n, (key, base, head, merge))| {
            (
                key.to_string(),
                Commits {
                    base: ids[&base].clone(),
                    head: ids[&head].clone(),
                    merge: ids[&merge].clone(),
                    merged_ms: MERGED_MS + 1_000 * n as u64,
                },
            )
        })
        .collect();
    let checkout = dir.join("checkout");
    let into = checkout.to_string_lossy();
    git(dir, &["clone", "--quiet", &to, &into]);
    Repo {
        origin,
        checkout,
        changes: out,
    }
}

/// The text of issue `key` on the tracker.
fn body(key: &str) -> String {
    format!("Issue {key}: Sam Vimes wants the Watch's coppers counted at the Yard.")
}

/// The issue ankh#1, whose plan, review round and ruling the store holds.
fn one() -> IssueId {
    IssueId::new(ANKH, "1")
}

const DONE_WHEN: &str = "The Watch counts its coppers";
const POINT: &str = "Count Nobby Nobbs once, however often he answers";
const RULING: &str = "Vimes counted them himself";

/// The plan, a review round that blocked with a point, and an arbiter's
/// ruling recorded for ankh#1, as the store keeps them.
fn recorded() -> Vec<(ObjectKey, Object)> {
    let plan = Plan {
        checks: vec![Check::new(DONE_WHEN, "tests/check.sh")],
        repos: Vec::new(),
        settings: BTreeMap::new(),
        bug_test: None,
    };
    let round: Review = serde_json::from_value(serde_json::json!({
        "round": 1,
        "reviewer": "reviewer-1",
        "approve": false,
        "points": [POINT],
    }))
    .expect("a round");
    let ruling = Decision {
        id: DecisionId(901),
        issue: one(),
        by: AgentId::new("arbiter-1"),
        kind: DecisionKind::Ruling { approve: true },
        question: "merge?".into(),
        options: vec!["merge".into(), "send back".into()],
        chosen: 0,
        reason: RULING.into(),
        overturned_to: None,
        overturn_reason: String::new(),
        cost: None,
        point: None,
        outcome: None,
        ran_as: None,
    };
    vec![
        (ObjectKey::Plan(one()), Object::Plan(plan)),
        (ObjectKey::Round(one(), 1), Object::Round(round)),
        (ObjectKey::Decision(ruling.id), Object::Decision(ruling)),
    ]
}

/// A daemon over the store's fake, on a thread of its own.
struct Running {
    inbox: tokio::sync::mpsc::Sender<Input>,
    views: Views,
    closers: codehost::Closers,
}

/// A daemon for the closed issues and merged pull requests in the checkout.
fn start(dir: &Path, repo: &Repo) -> Running {
    let issues = repo
        .changes
        .keys()
        .map(String::as_str)
        .chain(["5"])
        .enumerate()
        .map(|(n, key)| {
            (
                CITY_ANKH.to_string(),
                TrackedIssue {
                    meta: None,
                    key: key.into(),
                    title: "Count the coppers".into(),
                    body: body(key),
                    milestone: None,
                    depends_on: vec![],
                    order: n as u64 + 1,
                    from_outside: false,
                    closed: true,
                },
            )
        })
        .collect();
    let mut trackers = tracker::Trackers::default();
    trackers.add(Box::new(FakeTracker {
        issues,
        ..FakeTracker::default()
    }));

    let fake_host = codehost::FakeCodeHost::default();
    let mut clones = BTreeMap::new();
    clones.insert(
        CITY_ANKH.to_string(),
        repo.origin.to_string_lossy().into_owned(),
    );
    let closers: Vec<Closer> = repo
        .changes
        .iter()
        .map(|(key, c)| Closer {
            issue: key.clone(),
            pull: key.clone(),
            merged_ms: c.merged_ms,
        })
        .collect();
    fake_host
        .closers
        .lock()
        .expect("closers")
        .insert(CITY_ANKH.into(), Ok(closers));
    for (key, c) in &repo.changes {
        fake_host.merged_pulls.lock().expect("merged").insert(
            (CITY_ANKH.into(), key.clone()),
            Ok(MergedPull {
                head: c.head.clone(),
                merge: c.merge.clone(),
                merged_ms: c.merged_ms,
            }),
        );
    }
    let fake_host = codehost::FakeCodeHost {
        clones,
        ..fake_host
    };
    let closers = fake_host.closers.clone();
    let mut code_hosts = codehost::CodeHosts::default().copies(dir.join("copies"));
    code_hosts.add(Box::new(fake_host));

    let scripts = dir.join("scripts");
    let socket = format!("temet-work-eval-cases-{}", std::process::id());
    let tmux = tmux::runner::Tmux::default()
        .socket(&socket)
        .scripts(&scripts)
        .by_hand();
    let mut runners = runner::Runners::default();
    runners.add(Box::new(tmux));

    let file = format!(
        "[[project]]\nid = \"{ANKH}\"\nrepo = \"fake:{CITY_ANKH}\"\npath = \"{}\"\n\n\
         [project.settings]\nrunner = \"tmux\"\n",
        repo.checkout.display()
    );
    let mut world = World {
        worktrees: Some(dir.join("worktrees")),
        ..World::default()
    };
    for event in Config::parse(&file).expect("config").events(&world) {
        world.apply_at(1, &event);
    }
    let mut held = world.objects();
    held.objects.extend(recorded());
    let fake = Fake::holding(held);
    let host = Host::new(
        world,
        vec![Box::new(trackers), Box::new(runners), Box::new(code_hosts)],
    );
    let mut daemon = Daemon::new(host, Keep::store(Arc::new(fake)), now_ms);
    daemon.view_every(0);
    let inbox = daemon.inbox();
    let views = daemon.views();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
    Running {
        inbox,
        views,
        closers,
    }
}

impl Running {
    /// Sends a person's `command`; its reply comes on the receiver.
    fn send(&self, command: Command) -> Receiver<Reply> {
        let request = Request {
            client_id: None,
            by: None,
            secret: None,
            relayed: false,
            person: None,
            command,
        };
        let (pending, reply) = Pending::new(request, Peer::Person);
        self.inbox
            .blocking_send(Input::Request(Box::new(pending)))
            .expect("the loop takes it");
        reply
    }

    /// A person's `command`, which must be done: its text.
    fn done(&self, command: Command) -> String {
        match self.send(command).recv_timeout(AT_ONCE).expect("a reply") {
            Reply::Done { text } => text,
            other => panic!("not done: {other:?}"),
        }
    }

    fn setting(&self, command: Command) {
        let reply = self
            .send(command)
            .recv_timeout(AT_ONCE)
            .expect("a settings reply");
        assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
    }

    /// Asks for ankh's cases to be built.
    fn build(&self) {
        let text = self.done(Command::BuildCases {
            project: ProjectId::new(ANKH),
        });
        assert!(text.starts_with("building the cases of ankh"), "{text}");
    }

    /// `cases ankh --holdout`.
    fn list(&self) -> String {
        self.done(Command::Cases {
            project: ProjectId::new(ANKH),
            holdout: true,
            case: None,
            json: false,
        })
    }

    /// `cases ankh --holdout --case KEY`.
    fn case(&self, key: &str) -> String {
        self.done(Command::Cases {
            project: ProjectId::new(ANKH),
            holdout: true,
            case: Some(key.into()),
            json: false,
        })
    }

    /// Waits, within [`WITHIN`], until `n` cases are listed and every one is
    /// finished, giving `follower` what it heard meanwhile; the list then.
    fn built(&self, n: usize, mut follower: Option<&mut Follower>) -> String {
        let began = Instant::now();
        let all = format!("{n} listed, {n} finished");
        loop {
            if let Some(f) = follower.as_deref_mut() {
                f.drain();
            }
            let text = self.list();
            if text.contains(&all) {
                return text;
            }
            assert!(
                began.elapsed() < WITHIN,
                "the cases were not built within {WITHIN:?}:\n{text}"
            );
            std::thread::sleep(BETWEEN);
        }
    }
}

/// The line `cases` prints for case `key`.
fn line_of<'a>(list: &'a str, key: &str) -> &'a str {
    let start = format!("{key} [");
    list.lines()
        .find(|l| l.starts_with(&start))
        .unwrap_or_else(|| panic!("case {key} is not listed:\n{list}"))
}

/// The change that closes issue 1: `src/lib.sh` gains `vimes_counts`, and
/// `tests/check.sh` looks for it.
const COUNT: Change = Change {
    key: "1",
    files: &[("src/lib.sh", COUNTED), ("tests/check.sh", VIMES_TEST)],
};

/// One repository checks the change kept as a case and every refusal for implement.
#[test]
fn merged_changes_keep_only_cases_whose_tests_fail_before_and_pass_after_and_watch_sees_none() {
    let dir = test_folder("kept");
    let changes = [COUNT, MIXED[0], MIXED[1], MIXED[2]];
    let repo = repo(&dir, &changes);
    let daemon = start(&dir, &repo);
    daemon.setting(Command::Set {
        guard: Guard::FORCE,
        target: Target::parse(ANKH),
        role: None,
        key: "case_test".into(),
        value: CASE_TEST.into(),
    });
    let mut follower = Follower::of(&daemon);
    daemon.build();
    let list = daemon.built(4, Some(&mut follower));
    assert!(line_of(&list, "1").contains("kept for implement"), "{list}");
    assert!(
        list.contains("4 listed, 4 finished, 1 kept for implement, 0 not finished"),
        "{list}"
    );
    for (key, standing) in [
        ("2", "refused for implement: passes at the base commit"),
        (
            "3",
            "refused for implement: the change adds or changes no test file",
        ),
        ("4", "refused for implement: fails at the merged commit"),
    ] {
        let line = line_of(&list, key);
        assert!(line.contains(standing), "{key}: {line}");
        assert!(line.contains("uses: plan"), "{key}: {line}");
        assert!(line.ends_with("text: now"), "{key}: {line}");
    }
    let four = daemon.case("4");
    assert!(four.contains("run at the base: failed\n"), "{four}");
    assert!(four.contains("run at the head: failed\n"), "{four}");
    follower.drain();
    sees_no_case(&follower, &repo);

    let whole = daemon.case("1");
    let commits = &repo.changes["1"];
    let has = |s: &str| assert!(whole.contains(s), "no {s:?} in:\n{whole}");
    has("kept for implement");
    has(&format!("base: {}\n", commits.base));
    has(&format!("head: {}\n", commits.head));
    has(&format!("merge: {}\n", commits.merge));
    has("tests: tests/check.sh\n");
    has(&format!("command: {CASE_TEST}\n"));
    has("run at the base: failed\n");
    has("run at the head: passed\n");
    has("text from: now\n");
    has(&format!("--- text\n{}\n", body("1")));
    has(&format!("--- plan\n1. {DONE_WHEN}\n"));
    has(&format!("--- review points\nround 1: block\n  - {POINT}\n"));
    has(&format!("--- rulings\napprove: merge?: {RULING}\n"));
    has("--- diff\n");
    has("+vimes_counts() { echo 'Carrot Detritus Nobby'; }");
    has("+grep -q vimes_counts src/lib.sh");

    let data = |case: Option<&str>| {
        let command = Command::Cases {
            project: ProjectId::new(ANKH),
            holdout: true,
            case: case.map(String::from),
            json: true,
        };
        daemon.send(command).recv_timeout(AT_ONCE).expect("a reply")
    };
    let Reply::Done { text } = data(None) else {
        panic!("not the cases")
    };
    let cases: Vec<temet_work_core::cases::Case> = serde_json::from_str(&text).expect("data");
    assert!(cases.iter().any(|c| c.key == "1" && c.kept()), "{cases:?}");
    let Reply::Done { text } = data(Some("1")) else {
        panic!("not the case")
    };
    let case: temet_work_core::cases::CaseWhole = serde_json::from_str(&text).expect("data");
    assert_eq!(case.case.base.as_deref(), Some(commits.base.as_str()));
    assert!(
        case.diff
            .as_deref()
            .is_some_and(|d| d.contains("+grep -q vimes_counts"))
    );
    without_test_command(&daemon, &repo);
}

/// Changes refused for implement: one whose test passes at the base, one with no test
/// file, and one whose test fails at its head. Each changes main from the last.
const MIXED: [Change; 3] = [
    Change {
        key: "2",
        files: &[("tests/check.sh", "grep -q watch_house src/lib.sh\n")],
    },
    Change {
        key: "3",
        files: &[(
            "src/lib.sh",
            "watch_house() { echo 'Pseudopolis Yard'; }\n\
             vimes_counts() { echo 'Carrot Detritus Nobby Angua'; }\n",
        )],
    },
    Change {
        key: "4",
        files: &[
            ("tests/check.sh", "grep -q colon_counts src/lib.sh\n"),
            (
                "src/lib.sh",
                "watch_house() { echo 'Pseudopolis Yard'; }\n\
                 vimes_counts() { echo 'Carrot Detritus Nobby Angua Cheery'; }\n",
            ),
        ],
    },
];

fn without_test_command(daemon: &Running, repo: &Repo) {
    daemon.setting(Command::Unset {
        guard: Guard::FORCE,
        target: Target::parse(ANKH),
        role: None,
        key: "case_test".into(),
    });
    daemon.closers.lock().expect("closers").insert(
        CITY_ANKH.into(),
        Ok(vec![Closer {
            issue: "5".into(),
            pull: "2".into(),
            merged_ms: repo.changes["2"].merged_ms,
        }]),
    );
    daemon.build();
    let list = daemon.built(repo.changes.len() + 1, None);
    let line = line_of(&list, "5");
    assert!(
        line.contains("refused for implement: no case_test setting names the test command"),
        "{line}"
    );
    let five = daemon.case("5");
    assert!(five.contains("command: none\n"), "{five}");
    assert!(!five.contains("run at the base"), "{five}");
}

/// What a `watch` client hears: its first view, then each view and news line
/// the daemon builds after.
struct Follower {
    views: tokio::sync::watch::Receiver<Option<Arc<str>>>,
    news: tokio::sync::broadcast::Receiver<Arc<str>>,
    lines: Vec<String>,
}

impl Follower {
    /// Follows `daemon` as a `watch` client does: subscribed before its
    /// request reaches the loop, whose reply is its first view.
    fn of(daemon: &Running) -> Self {
        let (views, news) = (daemon.views.follow(), daemon.views.news());
        let first = daemon
            .send(Command::Watch)
            .recv_timeout(AT_ONCE)
            .expect("the first view");
        assert!(matches!(first, Reply::View { .. }), "{first:?}");
        Self {
            views,
            news,
            lines: vec![serde_json::to_string(&first).expect("json")],
        }
    }

    /// Takes in what came since the last time.
    fn drain(&mut self) {
        while let Ok(line) = self.news.try_recv() {
            self.lines.push(line.to_string());
        }
        if self.views.has_changed().unwrap_or(false)
            && let Some(view) = self.views.borrow_and_update().clone()
        {
            self.lines.push(view.to_string());
        }
    }
}

/// Whether `v` holds, anywhere, an object that is case `key`: it carries that
/// key with a case's own fields.
fn names_case(v: &serde_json::Value, key: &str) -> bool {
    match v {
        serde_json::Value::Object(o) => {
            let case_like = o.get("key").and_then(serde_json::Value::as_str) == Some(key)
                && ["side", "tests", "base", "head", "pull_ref", "canary_of"]
                    .iter()
                    .any(|f| o.contains_key(*f));
            case_like || o.values().any(|x| names_case(x, key))
        }
        serde_json::Value::Array(a) => a.iter().any(|x| names_case(x, key)),
        _ => false,
    }
}

/// Asserts that nothing `follower` heard names case 1 of `repo`, its canary, its commits,
/// its diff, its text or the case worktree.
fn sees_no_case(follower: &Follower, repo: &Repo) {
    let commits = &repo.changes["1"];
    assert!(follower.lines.len() > 1, "views came: {:?}", follower.lines);
    for line in &follower.lines {
        for (what, id) in [
            ("base", &commits.base),
            ("head", &commits.head),
            ("merge", &commits.merge),
        ] {
            assert!(!line.contains(id.as_str()), "the {what} commit in: {line}");
        }
        assert!(!line.contains("vimes_counts"), "the diff in: {line}");
        assert!(!line.contains(&body("1")), "the text in: {line}");
        assert!(!line.contains("cases-ankh"), "the case worktree in: {line}");
        let v: serde_json::Value = serde_json::from_str(line).expect("json");
        assert!(!names_case(&v, "1"), "case 1 in: {line}");
        assert!(!names_case(&v, "canary-1"), "its canary in: {line}");
        if let Some(view) = v.get("view") {
            assert!(view.get("cases").is_none(), "a cases key in: {line}");
            assert!(view.get("case_projects").is_none(), "{line}");
        }
    }
}
