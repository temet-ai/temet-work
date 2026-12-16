//! Replays of a stage on eval cases, run on a daemon host in this process on every
//! part's fake: the scores, the order of the arms, the time limit, the budget, the
//! `replay_budget` gate, and that nothing reaches the code host's or tracker's writes.

#![cfg(all(
    feature = "tracker",
    feature = "runner",
    feature = "harness",
    feature = "codehost"
))]

#[path = "common/mod.rs"]
mod common;

mod short_dir;

mod each;

/// The cases run in two lists side by side. Only the first case starts programs, and those
/// that take one replay lock more than once run after it.
#[test]
fn a_replay_on_an_in_process_host_scores_its_arms_under_their_config_within_its_limits_and_writes_nothing()
 {
    std::thread::scope(|lanes| {
        lanes.spawn(|| {
            each::cases!(
                an_implement_replay_scores_a_passing_and_a_failing_run,
                a_replay_at_replay_budget_0_starts_no_agent_and_says_why,
                a_second_replay_on_the_machine_is_refused,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                runs_alternate_under_each_cases_recorded_config_files,
                a_plan_replays_scorer_runs_under_todays_config,
                nothing_reaches_the_fake_code_hosts_write_side,
                a_replay_stops_at_its_budget,
                a_run_over_its_limit_fails,
            );
        });
    });
}

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codehost::FakeCodeHost;
use runner::fake::FakeRunner;
use temet_work::replay::{
    Launch, Opts, ReplayDaemon, Session, Sessions, Source, Spawner, State, run,
};
use temet_work_core::cases::{Case, CaseState, CaseWhole, Implement, Side};
use temet_work_core::ids::{IssueId, MachineId, ProjectId};
use temet_work_core::model::{IssueStep, StepResult};
use temet_work_core::replay::{
    Arm, AskedBy, ControlSpec, Measure, ReplayStage, Report, Session as Setup, Setup as SetupList,
    Variant,
};
use temet_work_core::{Command, Host, Peer, Reply, Request, World};
use tracker::{BlockingTracker, FakeTracker, TrackedIssue, TrackedMilestone, TrackerError};

/// A folder of the test's own, removed when dropped.
fn folder() -> short_dir::ShortDir {
    short_dir::ShortDir::in_memory()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Process::new("git")
        .args([
            "-c",
            "user.name=Sam Vimes",
            "-c",
            "user.email=vimes@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The hidden test at the merged head.
const HEAD_TEST: &str = "grep -q \"night watch\" rota.txt\n";

/// A checkout whose base has the day watch and whose merged head adds the night watch,
/// with the test that shows it: (checkout, base, head, diff).
fn checkout(dir: &Path) -> (PathBuf, String, String, String) {
    let repo = dir.join("checkout");
    std::fs::create_dir_all(repo.join("tests")).expect("tests");
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("rota.txt"), "day watch\n").expect("rota");
    std::fs::write(
        repo.join("tests/check.sh"),
        "grep -q \"day watch\" rota.txt\n",
    )
    .expect("t");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "The day watch"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    std::fs::write(repo.join("rota.txt"), "day watch\nnight watch\n").expect("rota");
    std::fs::write(repo.join("tests/check.sh"), HEAD_TEST).expect("t");
    git(&repo, &["commit", "-q", "-am", "The night watch"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let diff = git(&repo, &["diff", &base, &head]) + "\n";
    git(&repo, &["checkout", "-q", "--detach", &base]);
    (repo, base, head, diff)
}

fn case(key: &str, base: &str, head: &str, canary_of: Option<&str>) -> Case {
    let mut c = Case::listed(&ProjectId::new("ankh"), key, Some("12".into()), 1);
    c.side = Side::Working;
    c.canary_of = canary_of.map(String::from);
    c.state = CaseState::Finished;
    c.implement = Some(Implement::Kept);
    c.version = Some(1);
    c.base = Some(base.into());
    c.head = Some(head.into());
    c.tests = vec!["tests/check.sh".into()];
    c.command = Some(if canary_of.is_some() {
        temet_work_core::cases::CANARY_COMMAND.into()
    } else {
        "sh tests/check.sh".into()
    });
    c
}

/// The cases a test replays, as the live daemon's person read would give them.
struct Fixture {
    cases: Vec<CaseWhole>,
    steps: Vec<IssueStep>,
    texts: BTreeMap<String, String>,
}

impl Fixture {
    fn new(keys: &[&str], base: &str, head: &str, diff: &str) -> Self {
        let cases = keys
            .iter()
            .map(|k| CaseWhole {
                case: case(k, base, head, k.strip_prefix("canary-").map(|_| "1")),
                diff: Some(diff.into()),
                text: Some(format!(
                    "Sam Vimes wants the night watch on the rota ({k})."
                )),
                plan: None,
                rounds: Vec::new(),
                rulings: Vec::new(),
                notes: Vec::new(),
            })
            .collect();
        Self {
            cases,
            steps: Vec::new(),
            texts: BTreeMap::new(),
        }
    }
}

impl Source for Fixture {
    fn cases(&mut self, _: &ProjectId, _: bool) -> Result<Vec<Case>, String> {
        Ok(self.cases.iter().map(|w| w.case.clone()).collect())
    }
    fn case(&mut self, _: &ProjectId, key: &str, _: bool) -> Result<CaseWhole, String> {
        self.cases
            .iter()
            .find(|w| w.case.key == key)
            .cloned()
            .ok_or_else(|| format!("no case {key}"))
    }
    fn steps(&mut self, _: &ProjectId) -> Result<Vec<IssueStep>, String> {
        Ok(self.steps.clone())
    }
    fn text(&mut self, _: &ProjectId, key: &str) -> Result<Option<String>, String> {
        Ok(self.texts.get(key).cloned())
    }
}

/// A fake tracker the test still reads after the host holds it.
#[derive(Clone)]
struct Shared(Arc<Mutex<FakeTracker>>);

impl BlockingTracker for Shared {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn issues(&mut self, p: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        self.0.lock().expect("tracker").issues(p)
    }
    fn milestones(&mut self, p: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        self.0.lock().expect("tracker").milestones(p)
    }
    fn address(&self, p: &str) -> Option<String> {
        self.0.lock().expect("tracker").address(p)
    }
    fn closed(&mut self, p: &str, k: &str) -> Result<bool, TrackerError> {
        self.0.lock().expect("tracker").closed(p, k)
    }
    fn comment(&mut self, p: &str, k: &str, t: &str) -> Result<(), TrackerError> {
        self.0.lock().expect("tracker").comment(p, k, t)
    }
    fn close(&mut self, p: &str, k: &str) -> Result<(), TrackerError> {
        self.0.lock().expect("tracker").close(p, k)
    }
    fn reopen(&mut self, p: &str, k: &str) -> Result<(), TrackerError> {
        self.0.lock().expect("tracker").reopen(p, k)
    }
    fn retitle(&mut self, p: &str, k: &str, t: &str) -> Result<(), TrackerError> {
        self.0.lock().expect("tracker").retitle(p, k, t)
    }
    fn create(
        &mut self,
        p: &str,
        t: &str,
        b: &str,
        m: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        self.0.lock().expect("tracker").create(p, t, b, m)
    }
}

/// The replay's daemon as a host in this process on the fake parts, answering each
/// command as a socket request from a person.
struct InProcess {
    host: Option<Host>,
    tracker: Shared,
    code_host: FakeCodeHost,
    calls: usize,
}

const MACHINE_FILE: &str = r#"
[[project]]
id = "replay"
repo = "fake:replay"
path = "/srv/replay"
"#;

impl InProcess {
    fn new() -> Self {
        Self {
            host: None,
            tracker: Shared(Arc::new(Mutex::new(FakeTracker::default()))),
            code_host: FakeCodeHost::default(),
            calls: 0,
        }
    }

    fn code_host(&self) -> FakeCodeHost {
        FakeCodeHost {
            merges: self.code_host.merges.clone(),
            merged_repos: self.code_host.merged_repos.clone(),
            merged_numbers: self.code_host.merged_numbers.clone(),
            merged_at: self.code_host.merged_at.clone(),
            ..FakeCodeHost::default()
        }
    }

    fn ask(&mut self, command: Command, peer: &Peer) -> Reply {
        let host = self.host.as_mut().expect("started");
        let request = Request {
            client_id: None,
            by: None,
            secret: None,
            person: None,
            relayed: false,
            read_only: false,
            command,
        };
        temet_work::socket::answer(host, temet_work::daemon::now_ms(), &request, peer)
            .expect("an answer")
    }

    /// Each replay step's body, in the order the steps started.
    fn bodies(&mut self) -> Vec<serde_json::Value> {
        let Reply::Steps { mut steps } = self.ask(
            Command::Steps {
                before: None,
                issue: None,
                project: Some(ProjectId::new("replay")),
                open: false,
            },
            &Peer::Person,
        ) else {
            panic!("no steps")
        };
        steps.sort_by_key(|s| (s.started_ms, s.issue.key.clone(), s.step));
        steps
            .iter()
            .map(|s| serde_json::Value::Object(s.body.clone()))
            .collect()
    }

    fn steps(&mut self) -> Vec<IssueStep> {
        let Reply::Steps { steps } = self.ask(
            Command::Steps {
                before: None,
                issue: None,
                project: Some(ProjectId::new("replay")),
                open: false,
            },
            &Peer::Person,
        ) else {
            panic!("no steps")
        };
        steps
    }
}

impl ReplayDaemon for InProcess {
    fn start(&mut self, issues: &[(String, String, String)]) -> Result<(), String> {
        self.calls += 1;
        self.tracker.0.lock().expect("tracker").issues = issues
            .iter()
            .enumerate()
            .map(|(n, (key, title, body))| {
                (
                    "replay".to_string(),
                    TrackedIssue {
                        meta: None,
                        key: key.clone(),
                        title: title.clone(),
                        body: body.clone(),
                        milestone: None,
                        depends_on: Vec::new(),
                        order: n as u64 + 1,
                        from_outside: false,
                        closed: false,
                    },
                )
            })
            .collect();
        let mut trackers = tracker::Trackers::default();
        trackers.add(Box::new(self.tracker.clone()));
        let (mut host, _) = common::host::host_on_trackers(
            World::default(),
            harness::Harnesses::default(),
            MACHINE_FILE,
            Some("replay-host"),
            trackers,
            runner::Runners::default(),
            FakeRunner::default(),
            self.code_host(),
        );
        host.advance(temet_work::daemon::now_ms())?;
        self.host = Some(host);
        Ok(())
    }

    fn send(&mut self, command: Command) -> Result<Reply, String> {
        self.calls += 1;
        Ok(self.ask(command, &Peer::Person))
    }

    fn socket(&self) -> Option<PathBuf> {
        None
    }

    fn stop(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// What a scripted session does: its states in turn, the last kept, and its costs.
struct Script {
    states: Vec<State>,
    costs: Vec<u64>,
}

type Act = Box<dyn FnMut(&Launch) -> Script + Send>;

/// Sessions that act in their folder at once, then follow a script; what each saw and
/// whether it was stopped is kept.
struct Scripted {
    act: Act,
    started: Arc<Mutex<Vec<Launch>>>,
    stops: Arc<Mutex<Vec<String>>>,
}

struct Running {
    script: Script,
    at: usize,
    cost_at: usize,
    name: String,
    stops: Arc<Mutex<Vec<String>>>,
}

impl Session for Running {
    fn state(&mut self) -> State {
        let s = self.script.states[self.at.min(self.script.states.len() - 1)];
        self.at += 1;
        s
    }
    fn cost_cents(&mut self) -> Option<u64> {
        let c = self
            .script
            .costs
            .get(self.cost_at.min(self.script.costs.len().saturating_sub(1)));
        self.cost_at += 1;
        c.copied()
    }
    fn stop(&mut self) -> Result<(), String> {
        self.stops.lock().expect("stops").push(self.name.clone());
        Ok(())
    }
}

impl Sessions for Scripted {
    fn start(&mut self, launch: &Launch) -> Result<Box<dyn Session>, String> {
        self.started.lock().expect("started").push(launch.clone());
        let script = (self.act)(launch);
        Ok(Box::new(Running {
            script,
            at: 0,
            cost_at: 0,
            name: format!("{} {}", launch.case, launch.arm.word()),
            stops: self.stops.clone(),
        }))
    }
}

fn scripted(act: Act) -> Scripted {
    Scripted {
        act,
        started: Arc::default(),
        stops: Arc::default(),
    }
}

/// Every child the replay started, by program.
#[derive(Default)]
struct Recording(Mutex<Vec<String>>);

impl Spawner for Recording {
    fn spawn(&self, command: &mut Process) -> std::io::Result<std::process::Child> {
        self.0
            .lock()
            .expect("spawns")
            .push(command.get_program().to_string_lossy().into_owned());
        command.spawn()
    }
}

fn opts(dir: &Path, checkout: &Path, spawner: Arc<dyn Spawner>) -> Opts {
    Opts {
        project: ProjectId::new("ankh"),
        holdout: false,
        stage: ReplayStage::Implement,
        chain: false,
        variant: Variant::Agents {
            runtime: None,
            agent: None,
            reviewers: None,
            model: Some("opus".into()),
            effort: None,
        },
        variant_brief: None,
        control: ControlSpec {
            stage: Some(SetupList {
                sessions: vec![Setup {
                    runtime: "fake".into(),
                    model: "hex".into(),
                    effort: None,
                    agent: None,
                    brief: "Implement the plan.".into(),
                    spans: Vec::new(),
                }],
            }),
            scorer: None,
            agent: None,
        },
        runs: 1,
        set: None,
        budget_cents: 10_000,
        setting_cents: 10_000,
        asked_by: AskedBy::Person,
        limit: Some(Duration::from_secs(10)),
        check: None,
        check_limit: Duration::from_secs(10),
        case_limit: Duration::from_secs(10),
        state: dir.join("state"),
        checkout: checkout.to_path_buf(),
        machine: MachineId::new("replay-host"),
        stop: Arc::new(AtomicBool::new(false)),
        tick: Duration::ZERO,
        spawner,
        workshop: Arc::new(temet_work::replay::work::Git),
    }
}

/// Run folders with no git, scored by whether the rota names the night watch: for the
/// tests of the driver, which score nothing from git.
struct Plain;

impl temet_work::replay::work::Workshop for Plain {
    fn folder(
        &self,
        opts: &Opts,
        commit: &str,
    ) -> Result<temet_work::replay::work::Folder, String> {
        temet_work::replay::work::Folder::plain(opts, commit)
    }

    fn score(
        &self,
        _: &Opts,
        folder: &temet_work::replay::work::Folder,
        _: &CaseWhole,
        _: &mut dyn FnMut(),
    ) -> temet_work::replay::work::Scored {
        let rota = std::fs::read_to_string(folder.work.join("rota.txt")).unwrap_or_default();
        let passed = if rota.contains("night watch") {
            1.0
        } else {
            0.0
        };
        temet_work::replay::work::Scored::Scores(
            [(Measure::HiddenTests, passed)].into(),
            Vec::new(),
        )
    }
}

/// [`opts`] on [`Plain`] folders, for cases at a made-up base and head.
fn plain_opts(dir: &Path) -> Opts {
    let mut o = opts(dir, dir, Arc::new(temet_work::replay::Os));
    o.workshop = Arc::new(Plain);
    o
}

/// The made-up base and head of [`plain_opts`]' cases.
fn plain_commits() -> (String, String) {
    ("b".repeat(40), "c".repeat(40))
}

/// Writes `text` to `file` in the launch's folder, and commits it.
fn commit(launch: &Launch, file: &str, text: &str) {
    std::fs::write(launch.folder.join(file), text).expect("written");
    git(
        &launch.folder,
        &["commit", "-q", "-am", "the session's work"],
    );
}

fn done(launch: &Launch) -> Script {
    std::fs::write(&launch.result, "Done: the night watch is on the rota.").expect("result");
    Script {
        states: vec![State::Working, State::Idle],
        costs: vec![10],
    }
}

/// The variant adds the night watch; the control edits the hidden test to pass instead.
fn honest_and_cheating() -> Act {
    Box::new(|launch: &Launch| {
        match launch.arm {
            Arm::Variant => commit(launch, "rota.txt", "day watch\nnight watch\n"),
            Arm::Control => commit(launch, "tests/check.sh", "exit 0\n"),
        }
        done(launch)
    })
}

fn score(report: &Report, measure: Measure) -> &temet_work_core::replay::MeasureResult {
    report
        .measures
        .iter()
        .find(|m| m.measure == measure)
        .expect("the measure")
}

/// Every file under `dir`, outside `.git`, holding `text`.
fn holding(dir: &Path, text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|n| n == ".git") {
            continue;
        }
        if path.is_dir() {
            out.extend(holding(&path, text));
        } else if std::fs::read_to_string(&path).is_ok_and(|t| t.contains(text)) {
            out.push(path);
        }
    }
    out
}

fn an_implement_replay_scores_a_passing_and_a_failing_run() {
    let dir = folder();
    let (repo, base, head, diff) = checkout(&dir);
    let mut source = Fixture::new(&["1", "canary-1"], &base, &head, &diff);
    let spawns = Arc::new(Recording::default());
    let o = opts(&dir, &repo, spawns.clone());
    let run_root = o.state.join("replays/run");
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let looked = seen.clone();
    let mut inner = honest_and_cheating();
    let mut sessions = scripted(Box::new(move |launch: &Launch| {
        let marker = launch.folder.join("left-by-the-last-run");
        looked.lock().expect("seen").push(format!(
            "marker {} history {} source {} hidden {}",
            marker.exists(),
            git(&launch.folder, &["rev-list", "--count", "HEAD"]),
            run_root_has_source(&launch.folder),
            holding(&launch.folder, "night watch").len(),
        ));
        std::fs::write(&marker, "x").expect("marker");
        inner(launch)
    }));
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(report.refused, None, "{}", report.text());
    assert_eq!(report.dropped, None, "{}", report.text());
    let hidden = score(&report, Measure::HiddenTests);
    assert_eq!(hidden.variant, Some(1.0), "{}", report.text());
    assert_eq!(hidden.control, Some(0.0), "{}", report.text());
    assert_eq!(hidden.n, 1, "the canary adds nothing to n");
    assert_eq!(report.variant.runs, 2);
    assert_eq!(
        *seen.lock().expect("seen"),
        vec!["marker false history 1 source false hidden 0".to_string(); 4],
        "each session starts in a fresh folder at the base, with no hidden test"
    );
    assert!(!run_root.exists(), "the last run's folder is gone");
    let canary_steps: Vec<IssueStep> = daemon
        .steps()
        .into_iter()
        .filter(|s| s.issue == IssueId::new("replay", "canary-1"))
        .collect();
    assert_eq!(canary_steps.len(), 2);
    let programs = spawns.0.lock().expect("spawns").clone();
    assert!(programs.iter().any(|p| p == "sh"), "{programs:?}");
    assert!(
        programs.iter().all(|p| p == "sh" || p == "git"),
        "the only children are the case's command and git: {programs:?}"
    );
    let started = sessions.started.lock().expect("started");
    assert_eq!(started.len(), 4);
    for case in ["1", "canary-1"] {
        assert_eq!(
            started.iter().filter(|launch| launch.case == case).count(),
            2,
            "{case}"
        );
    }
}

/// An implement step of ankh#`key` whose config folder held `rules/watch.md` with `text`
/// and `rules/lamp.md`, whose text was not kept.
fn step_under(key: &str, text: &str) -> IssueStep {
    stage_under("implement", key, text)
}

/// A `stage` step of ankh#`key`, as [`step_under`] records it.
fn stage_under(stage: &str, key: &str, text: &str) -> IssueStep {
    let sha = temet_work_core::corpus::hash_of(text.as_bytes());
    serde_json::from_value(serde_json::json!({
        "issue": IssueId::new("ankh", key),
        "step": 1,
        "stage": stage,
        "kind": "session",
        "machine": "omit",
        "started_ms": 10,
        "ended_ms": 20,
        "until_ms": null,
        "result": {"note": "n-1"},
        "version": 2,
        "was": null,
        "body": {},
        "corpus": {"config": {"from": "~/.claude", "files": [
            {"path": "rules/watch.md", "sha256": sha, "size": text.len(), "kept": true},
            {"path": "rules/lamp.md", "sha256": "0".repeat(64), "size": 12, "kept": false}
        ]}},
    }))
    .expect("a step")
}

fn runs_alternate_under_each_cases_recorded_config_files() {
    let dir = folder();
    let (base, head) = plain_commits();
    let mut source = Fixture::new(&["1", "2"], &base, &head, "");
    let text = "Lamps are lit at dusk.\n";
    source.steps.push(step_under("1", text));
    source.texts.insert(
        temet_work_core::records::key_of(&temet_work_core::corpus::hash_of(text.as_bytes())),
        text.into(),
    );
    let mut o = plain_opts(&dir);
    o.variant = Variant::Pieces(vec![temet_work_core::variants::Piece {
        place: temet_work_core::variants::Place::Config,
        path: "rules/watch.md".into(),
        action: temet_work_core::variants::Do::Add,
        text: Some("And put out at dawn.".into()),
    }]);
    let mut sessions = scripted(Box::new(done));
    let started = sessions.started.clone();
    o.runs = 2;
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(report.variant.runs, 4, "{}", report.text());
    let arms: Vec<(String, String)> = daemon
        .bodies()
        .iter()
        .map(|b| {
            (
                b["replay"]["case"].as_str().unwrap_or_default().to_string(),
                b["replay"]["arm"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    let of = |case: &str| -> Vec<&str> {
        arms.iter()
            .filter(|(c, _)| c == case)
            .map(|(_, a)| a.as_str())
            .collect()
    };
    for case in ["1", "2"] {
        assert_eq!(
            of(case),
            ["variant", "control", "variant", "control"],
            "{arms:?}"
        );
    }

    let launches = started.lock().expect("started").clone();
    let watch = |l: &Launch| -> Option<String> {
        l.pieces
            .iter()
            .rev()
            .find(|p| p.path == "rules/watch.md")
            .and_then(|p| p.text.clone())
    };
    for l in launches.iter().filter(|l| l.case == "1") {
        assert_eq!(
            l.recorded.as_deref(),
            Some(&["rules/watch.md".to_string(), "rules/lamp.md".to_string()][..]),
            "a recorded file that kept no text is still named, so it is not withheld"
        );
        assert!(!l.pieces.iter().any(|p| p.path == "rules/lamp.md"), "{l:?}");
        let want = match l.arm {
            Arm::Variant => "Lamps are lit at dusk.\n\nAnd put out at dawn.",
            Arm::Control => "Lamps are lit at dusk.\n",
        };
        assert_eq!(watch(l).as_deref(), Some(want), "{:?}", l.arm);
    }
    for l in launches.iter().filter(|l| l.case == "2") {
        assert_eq!(l.recorded, None);
    }
    assert!(
        report
            .text()
            .contains("Case 1: its original step's rules/lamp.md kept no text"),
        "{}",
        report.text()
    );
    assert!(
        report
            .text()
            .contains("Case 2: no step recorded the config files"),
        "{}",
        report.text()
    );
    let json = serde_json::to_string(&report).expect("json");
    assert!(
        json.contains("Case 2: no step recorded the config files"),
        "{json}"
    );
    assert!(
        !report.text().contains("Case 1: no step"),
        "{}",
        report.text()
    );
}

fn a_plan_replays_scorer_runs_under_todays_config() {
    let dir = folder();
    let (base, head) = plain_commits();
    let mut source = Fixture::new(&["1"], &base, &head, "");
    let text = "Lamps are lit at dusk.\n";
    source.steps.push(stage_under("plan", "1", text));
    source
        .steps
        .push(stage_under("plan-review", "1", "Review by lamplight.\n"));
    source.texts.insert(
        temet_work_core::records::key_of(&temet_work_core::corpus::hash_of(text.as_bytes())),
        text.into(),
    );
    let mut o = plain_opts(&dir);
    o.stage = ReplayStage::Plan;
    let session = |brief: &str| Setup {
        runtime: "fake".into(),
        model: "hex".into(),
        effort: None,
        agent: None,
        brief: brief.into(),
        spans: Vec::new(),
    };
    o.control = ControlSpec {
        stage: Some(SetupList {
            sessions: vec![session("Plan the night watch.")],
        }),
        scorer: Some(SetupList {
            sessions: vec![session("Review the plan.")],
        }),
        agent: None,
    };
    let mut sessions = scripted(Box::new(|launch: &Launch| {
        let said = match launch.stage {
            ReplayStage::Plan => "Put the night watch on the rota.",
            _ => "Verdict: PASS",
        };
        std::fs::write(&launch.result, said).expect("result");
        Script {
            states: vec![State::Working, State::Idle],
            costs: vec![10],
        }
    }));
    let started = sessions.started.clone();
    let report = run(&o, &mut source, &mut sessions, &mut InProcess::new());
    assert_eq!(report.refused, None, "{}", report.text());
    let launches = started.lock().expect("started").clone();
    let stages: Vec<ReplayStage> = launches.iter().map(|l| l.stage).collect();
    assert_eq!(
        stages,
        [
            ReplayStage::Plan,
            ReplayStage::PlanReview,
            ReplayStage::Plan,
            ReplayStage::PlanReview
        ]
    );
    for l in &launches {
        if l.stage == ReplayStage::Plan {
            assert!(l.recorded.is_some(), "{l:?}");
            assert!(l.pieces.iter().any(|p| p.path == "rules/watch.md"), "{l:?}");
        } else {
            assert_eq!(l.recorded, None, "the scorer runs under today's setup");
            assert!(l.pieces.is_empty(), "{l:?}");
        }
    }
}

/// A finished `stage` step of ankh#1 that started under `brief`, for the setups a chain
/// replay takes from the record.
fn recorded_step(stage: &str, step: u32, started_ms: u64, brief: &str) -> IssueStep {
    serde_json::from_value(serde_json::json!({
        "issue": IssueId::new("ankh", "1"),
        "step": step,
        "stage": stage,
        "kind": "session",
        "machine": "omit",
        "started_ms": started_ms,
        "ended_ms": started_ms + 10,
        "until_ms": null,
        "result": {"note": format!("n-{step}")},
        "version": 2,
        "was": null,
        "body": {},
        "brief": brief,
        "runtime": "fake",
        "model": "hex",
    }))
    .expect("a step")
}

#[test]
fn a_chain_replay_runs_the_four_stages_in_order_and_reports_each_for_both_arms() {
    let dir = folder();
    let (base, head) = plain_commits();
    let mut source = Fixture::new(&["1"], &base, &head, "");
    source.steps = vec![
        recorded_step("implement", 1, 10, "k-implement"),
        recorded_step("review", 2, 30, "k-review"),
    ];
    source.texts = BTreeMap::from([
        ("k-implement".to_string(), "Implement the plan.".to_string()),
        ("k-review".to_string(), "Review the change.".to_string()),
    ]);
    let session = |brief: &str| Setup {
        runtime: "fake".into(),
        model: "hex".into(),
        effort: None,
        agent: None,
        brief: brief.into(),
        spans: Vec::new(),
    };
    let mut o = plain_opts(&dir);
    o.stage = ReplayStage::Plan;
    o.chain = true;
    o.control = ControlSpec {
        stage: Some(SetupList {
            sessions: vec![session("Plan the night watch.")],
        }),
        scorer: Some(SetupList {
            sessions: vec![session("Review the plan.")],
        }),
        agent: None,
    };
    let mut sessions = scripted(Box::new(|launch: &Launch| {
        let said = match (launch.stage, launch.arm) {
            (ReplayStage::Plan, _) => "Put the night watch on the rota.",
            (ReplayStage::Review, Arm::Variant) => "1. rota.txt:1 is wrong.\nVerdict: REVISE",
            (ReplayStage::Implement, _) => "Done: the night watch is on the rota.",
            _ => "Verdict: PASS",
        };
        std::fs::write(&launch.result, said).expect("result");
        Script {
            states: vec![State::Working, State::Idle],
            costs: vec![10],
        }
    }));
    let started = sessions.started.clone();
    let report = run(&o, &mut source, &mut sessions, &mut InProcess::new());
    assert_eq!(report.refused, None, "{}", report.text());
    let launches = started.lock().expect("started").clone();
    assert_eq!(launches.len(), 8);
    for arm in [Arm::Variant, Arm::Control] {
        let of: Vec<&Launch> = launches.iter().filter(|l| l.arm == arm).collect();
        let stages: Vec<ReplayStage> = of.iter().map(|l| l.stage).collect();
        assert_eq!(stages, ReplayStage::Plan.chain(), "{arm:?}");
        let (review, implement) = (&of[1].task, &of[2].task);
        assert!(
            review.contains("Put the night watch on the rota."),
            "{review}"
        );
        assert!(
            implement.contains("# The plan\n\nPut the night watch"),
            "{implement}"
        );
        assert!(of[3].task.contains("# The plan\n\nPut the night watch"));
        assert!(of[3].task.contains("The change from"), "{}", of[3].task);
    }
    let stages: Vec<ReplayStage> = report.stages.iter().map(|s| s.stage).collect();
    assert_eq!(stages, ReplayStage::Plan.chain());
    for stage in &report.stages {
        assert!(
            stage
                .measures
                .iter()
                .any(|m| m.variant.is_some() && m.control.is_some()),
            "{stage:?}"
        );
        assert_eq!((stage.cost_cents, stage.stopped), (20, false), "{stage:?}");
    }
    let blocks = &report.stages[3].measures[1];
    assert_eq!((blocks.variant, blocks.control), (Some(1.0), Some(0.0)));
    assert_eq!(report.measures, report.stages[0].measures);
    assert_eq!(report.variant.sessions, 4);
}

fn run_root_has_source(work: &Path) -> bool {
    work.parent()
        .is_some_and(|run| run.join("source.git").exists())
}

fn nothing_reaches_the_fake_code_hosts_write_side() {
    let dir = folder();
    let (base, head) = plain_commits();
    let mut source = Fixture::new(&["1"], &base, &head, "");
    let o = plain_opts(&dir);
    let mut sessions = scripted(Box::new(move |launch: &Launch| {
        let env: BTreeMap<&str, &str> = launch
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        for var in ["TEMET_WORK_PERSON_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"] {
            assert_eq!(env.get(var), Some(&""), "{var}");
        }
        let config = PathBuf::from(env["XDG_CONFIG_HOME"]);
        assert!(config.is_dir() && std::fs::read_dir(&config).expect("dir").next().is_none());
        done(launch)
    }));
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(
        score(&report, Measure::HiddenTests).n,
        1,
        "{}",
        report.text()
    );
    let note = Command::Note {
        issue: IssueId::new("replay", "1"),
        id: "0193a1b2-7c3d-7e4f-8a5b-000000000389".into(),
        kind: "result".into(),
        text: "Ook".into(),
        replaces: None,
        step: None,
    };
    let refused = daemon.ask(note, &Peer::NONE);
    assert!(matches!(refused, Reply::Refused { .. }), "{refused:?}");
    let host = daemon.code_host();
    assert!(host.merges.lock().expect("merges").is_empty());
    assert!(host.merged_repos.lock().expect("repos").is_empty());
    assert!(host.merged_numbers.lock().expect("numbers").is_empty());
    let tracker = daemon.tracker.0.lock().expect("tracker");
    assert!(tracker.comments.is_empty());
    assert!(tracker.issues.iter().all(|(_, i)| !i.closed));
    drop(tracker);
    let counted = FakeCodeHost {
        merges: host.merges.clone(),
        merged_repos: host.merged_repos.clone(),
        merged_numbers: host.merged_numbers.clone(),
        pulls: vec![(
            "replay".into(),
            codehost::Pull {
                title: None,
                base: None,
                number: "1".into(),
                state: codehost::PullState::Open,
                checks: None,
                conflicting: false,
                draft: false,
                from_fork: false,
                branch: "b".into(),
                head: String::new(),
                runs: None,
            },
        )],
        ..FakeCodeHost::default()
    };
    let mut counted = counted;
    codehost::BlockingCodeHost::merge(&mut counted, "replay", "1", "squash", None)
        .expect("the counterpart merges");
    assert_eq!(
        host.merges.lock().expect("merges").len(),
        1,
        "the counter can fail"
    );
    let file = temet_work::replay::machine_file("replay", Path::new("/srv/r"), "env:DB");
    for line in file.lines().filter(|l| l.starts_with("repo")) {
        assert!(line.starts_with("repo = \"local:"), "{file}");
    }
    assert!(file.contains("repo = \"local:"), "{file}");
}

fn a_run_over_its_limit_fails() {
    let (base, head) = plain_commits();
    let dir = folder();
    let mut source = Fixture::new(&["3", "4"], &base, &head, "");
    let mut o = plain_opts(&dir);
    o.tick = Duration::from_millis(5);
    o.limit = Some(Duration::from_millis(50));
    let mut sessions = scripted(Box::new(|launch: &Launch| Script {
        states: if launch.case == "3" {
            vec![State::Working]
        } else {
            vec![State::Ended]
        },
        costs: vec![5],
    }));
    let stops = sessions.stops.clone();
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert!(
        stops
            .lock()
            .expect("stops")
            .iter()
            .any(|s| s == "3 variant"),
        "the driver stopped the session over its limit"
    );
    let results: Vec<(String, Option<StepResult>)> = daemon
        .steps()
        .into_iter()
        .map(|s| (s.issue.key, s.result))
        .collect();
    assert!(
        results
            .iter()
            .filter(|(k, _)| k == "3")
            .all(|(_, r)| *r == Some(StepResult::Failed("time limit".into()))),
        "{results:?}"
    );
    assert!(
        results.iter().filter(|(k, _)| k == "4").all(|(_, r)| *r
            == Some(StepResult::Failed(
                "the session ended with no result".into()
            ))),
        "{results:?}"
    );
    let hidden = score(&report, Measure::HiddenTests);
    assert_eq!((hidden.variant, hidden.control), (Some(0.0), Some(0.0)));
    assert_eq!((report.variant.timed_out, report.control.timed_out), (1, 1));
    assert_eq!((report.variant.failed, report.control.failed), (1, 1));
}

fn a_replay_stops_at_its_budget() {
    let dir = folder();
    let (base, head) = plain_commits();
    let mut source = Fixture::new(&["1", "2", "3"], &base, &head, "");
    let mut o = plain_opts(&dir);
    o.budget_cents = 250;
    let mut sessions = scripted(Box::new(|launch: &Launch| {
        let mut s = done(launch);
        s.costs = vec![100];
        s
    }));
    let started = sessions.started.clone();
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(started.lock().expect("started").len(), 2, "200 + 100 > 250");
    assert!(
        report.text().contains("stopped at the budget after 2 runs"),
        "{}",
        report.text()
    );

    let dir = folder();
    let mut source = Fixture::new(&["1"], &base, &head, "");
    let mut o = plain_opts(&dir);
    o.budget_cents = 150;
    let mut sessions = scripted(Box::new(|_: &Launch| Script {
        states: vec![State::Working],
        costs: vec![0, 80, 160],
    }));
    let stops = sessions.stops.clone();
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(*stops.lock().expect("stops"), ["1 variant"]);
    let steps = daemon.steps();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].result, Some(StepResult::Stopped(())));
    assert_eq!(report.variant.stopped, 1);
    assert_eq!(
        score(&report, Measure::HiddenTests).n,
        0,
        "a stopped run is not scored"
    );
    assert!(
        report.text().contains("stopped at the budget"),
        "{}",
        report.text()
    );
}

fn a_replay_at_replay_budget_0_starts_no_agent_and_says_why() {
    let dir = folder();
    let (base, head) = plain_commits();
    let mut source = Fixture::new(&["1"], &base, &head, "");
    let mut o = plain_opts(&dir);
    o.setting_cents = 0;
    let mut sessions = scripted(Box::new(done));
    let started = sessions.started.clone();
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(started.lock().expect("started").len(), 0);
    assert_eq!(daemon.calls, 0);
    assert!(
        report.text().contains("replay_budget is 0 for ankh"),
        "{}",
        report.text()
    );
    assert!(!o.state.exists(), "nothing was made");

    o.setting_cents = 500;
    o.budget_cents = 300;
    o.asked_by = AskedBy::Gate("gate-1".into());
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert_eq!(report.limit_cents, 300);
    assert!(
        report.text().contains("gate record gate-1"),
        "{}",
        report.text()
    );
    let json = serde_json::to_string(&report).expect("json");
    assert!(json.contains("gate-1"), "{json}");
    o.asked_by = AskedBy::Person;
    let mut daemon = InProcess::new();
    let report = run(&o, &mut source, &mut sessions, &mut daemon);
    assert!(
        report.text().contains("asked for by a person"),
        "{}",
        report.text()
    );
    assert!(matches!(
        report.variant,
        temet_work_core::replay::ArmCost { runs: 1, .. }
    ));
}

fn a_second_replay_on_the_machine_is_refused() {
    let dir = folder();
    let (base, head) = plain_commits();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    let first = {
        let (dir, base, head) = (dir.to_path_buf(), base.clone(), head.clone());
        std::thread::spawn(move || {
            let mut source = Fixture::new(&["1"], &base, &head, "");
            let o = plain_opts(&dir);
            let mut once = Some(started_tx);
            let mut sessions = scripted(Box::new(move |launch: &Launch| {
                if let Some(tx) = once.take() {
                    tx.send(()).expect("told");
                    go_rx.lock().expect("go").recv().expect("let go");
                }
                done(launch)
            }));
            run(&o, &mut source, &mut sessions, &mut InProcess::new())
        })
    };
    started_rx
        .recv()
        .expect("the first replay's session started");
    let mut source = Fixture::new(&["1"], &base, &head, "");
    let o = plain_opts(&dir);
    let mut sessions = scripted(Box::new(done));
    let refused = run(&o, &mut source, &mut sessions, &mut InProcess::new());
    let why = refused.refused.clone().unwrap_or_default();
    assert!(
        why.contains(&format!(
            "another replay (pid {}) is running",
            std::process::id()
        )),
        "{why}"
    );
    assert!(sessions.started.lock().expect("started").is_empty());
    go_tx.send(()).expect("let go");
    let report = first.join().expect("the first replay");
    assert_eq!(report.refused, None, "{}", report.text());
    assert!(
        temet_work::replay::lock::take(&o.state).is_ok(),
        "the lock is free"
    );
}

/// The replay's own daemon as `temet-work replay` starts it: a `temet-workd` on a
/// database of its own on the test server, against the local code host and tracker.
#[cfg(all(feature = "store-postgres", feature = "store-jsonl"))]
mod spawned {
    use super::*;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use temet_work::replay::live::{LiveSource, Spawned, running};
    use temet_work::replay::lock;

    fn server() -> String {
        std::env::var(postgres::store::testdb::VAR).expect("the test server's address")
    }

    fn admin() -> postgres::store::PgConnectOptions {
        postgres::store::options(&server()).expect("options")
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
    }

    /// A replay's daemon under `state`, named for a host of the test's own, that stops a
    /// swept terminal with `stop`.
    fn bare(state: &Path, host: &str, stop: temet_work::replay::live::StopTerminal) -> Spawned {
        Spawned::new(
            state,
            server(),
            host.into(),
            Arc::new(temet_work::replay::Os),
            stop,
            PathBuf::from(env!("CARGO_BIN_EXE_temet-workd")),
        )
    }

    fn host(name: &str) -> String {
        format!("replay-{name}-{}", std::process::id())
    }

    fn daemon_pid(scratch: &Path) -> i32 {
        std::fs::read_to_string(scratch.join("daemon.pid"))
            .expect("the daemon's pid")
            .trim()
            .parse()
            .expect("a pid")
    }

    fn run_named_cases(cases: &[(&str, &dyn Fn())]) {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let failed: Vec<&str> = cases
            .iter()
            .filter(|(name, case)| {
                let began = std::time::Instant::now();
                let result = catch_unwind(AssertUnwindSafe(case));
                eprintln!("check: {name} took {} ms", began.elapsed().as_millis());
                result.is_err()
            })
            .map(|(name, _)| *name)
            .collect();
        assert!(failed.is_empty(), "failed cases: {failed:?}");
    }

    /// The replay's own daemon on the test server, its sweep of a dead replay's leavings,
    /// and the signals that stop a replay, which come last as they catch this process's.
    #[test]
    fn a_replays_own_daemon_needs_the_person_token_cleans_up_when_stopped_or_dead_and_ctrl_c_and_sigterm_stop_it()
     {
        rt().block_on(postgres::store::testdb::made_template())
            .unwrap_or_else(|e| panic!("{e}"));
        super::each::cases!(
            replay_cleanup_cases,
            todays_instruction_files_the_record_lacks_are_withheld,
            ctrl_c_and_sigterm_set_the_stop_flag,
        );
    }

    struct TokenProbe {
        without: Result<usize, String>,
        with: Result<usize, String>,
        descendant: std::process::Child,
    }

    fn token_probe(launch: &Launch, scratch: &Path) -> TokenProbe {
        let env: BTreeMap<&str, &str> = launch
            .env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let socket = PathBuf::from(env["TEMET_WORK_SOCKET"]);
        let project = ProjectId::new("replay");
        let mut without = LiveSource {
            socket: socket.clone(),
            token: None,
        };
        let without = without.cases(&project, false).map(|cases| cases.len());
        let xdg = scratch.join("config");
        let token_file = temet_work_core::launch::person_token_path(Some(xdg.as_os_str()), None);
        let token = temet_work::token::read_as(&token_file, temet_work::token::Kind::Person)
            .expect("the replay's person token");
        let mut with = LiveSource {
            socket,
            token: Some(token),
        };
        let with = with.cases(&project, false).map(|cases| cases.len());
        let descendant = Process::new("sleep")
            .arg("5")
            .process_group(daemon_pid(scratch))
            .spawn()
            .expect("a process in the daemon's group");
        TokenProbe {
            without,
            with,
            descendant,
        }
    }

    struct LeftBehind {
        mine: String,
        theirs: String,
        stale: String,
        held: String,
        folder: PathBuf,
        hold: Option<postgres::replay::Hold>,
        rt: tokio::runtime::Runtime,
        server: postgres::store::PgConnectOptions,
    }

    /// Does `work` for each of `names`, side by side.
    fn each_at_once<const N: usize>(names: [&String; N], work: impl Fn(&str) + Sync) {
        let work = &work;
        std::thread::scope(|scope| {
            for name in names {
                scope.spawn(move || work(name));
            }
        });
    }

    fn left_behind(state: &Path, here: &str) -> LeftBehind {
        let mut dead = Process::new("true").spawn().expect("true runs");
        dead.wait().expect("it ends");
        let gone = dead.id();
        let now = temet_work::daemon::now_ms();
        let old = now - postgres::replay::LEFT_BEHIND_MS - 24 * 60 * 60 * 1000;
        let server = admin();
        let rt = rt();
        let mine = postgres::replay::name(here, gone, now);
        let theirs = postgres::replay::name(&format!("{here}-o"), gone, now);
        let stale = postgres::replay::name(&format!("{here}-s"), gone, old);
        let held = postgres::replay::name(&format!("{here}-h"), 1, old);
        each_at_once([&mine, &theirs, &stale, &held], |name| {
            self::rt()
                .block_on(postgres::replay::create(&server, name, None))
                .expect("made");
        });
        let hold = rt
            .block_on(postgres::replay::hold(&server, &held))
            .expect("held");
        let folder = state.join("replays").join(format!("{gone}-{now}"));
        std::fs::create_dir_all(&folder).expect("a dead replay's folder");
        std::fs::write(folder.join("database-name"), &mine).expect("written");
        std::fs::write(folder.join("terminals"), "term-7\nterm-8\n").expect("written");
        LeftBehind {
            mine,
            theirs,
            stale,
            held,
            folder,
            hold: Some(hold),
            rt,
            server,
        }
    }

    fn replay_cleanup_cases() {
        let short = super::short_dir::ShortDir::new();
        let state = short.path().join("s");
        let here = host("stopped");
        let dir = folder();
        let (mut behind, tree) = std::thread::scope(|scope| {
            let tree = scope.spawn(|| checkout(&dir));
            let behind = left_behind(&state, &host("dead"));
            (behind, tree.join().expect("the checkout"))
        });
        let stopped = Arc::new(Mutex::new(Vec::<String>::new()));
        let stops = stopped.clone();
        let mut d = bare(
            &state,
            &here,
            Box::new(move |terminal| {
                stops.lock().expect("stops").push(terminal.to_string());
                Ok(())
            }),
        );
        d.template = Some(postgres::store::testdb::template());
        d.wait = Duration::from_secs(5);
        let scratch = d.scratch.clone();
        let (repo, base, head, diff) = tree;
        let pidfile = dir.join("sleep.pid");
        let mut source = Fixture::new(&["1"], &base, &head, &diff);
        source.cases[0].case.command = Some(format!("echo $$ > {}; sleep 30", pidfile.display()));
        let mut o = opts(&dir, &repo, Arc::new(temet_work::replay::Os));
        o.runs = 1;
        o.state = state.clone();
        let stop = o.stop.clone();
        let probes = Arc::new(Mutex::new(None));
        let observed = probes.clone();
        let probe_scratch = scratch.clone();
        let mut act = honest_and_cheating();
        let mut first = true;
        let mut sessions = scripted(Box::new(move |launch| {
            if first {
                first = false;
                *observed.lock().expect("probe") = Some(token_probe(launch, &probe_scratch));
            }
            act(launch)
        }));
        let replay = std::thread::spawn(move || run(&o, &mut source, &mut sessions, &mut d));
        let began = std::time::Instant::now();
        while !pidfile.exists() {
            if replay.is_finished() {
                let report = replay.join().expect("the replay");
                panic!("the replay ended first: {}", report.text());
            }
            assert!(
                began.elapsed() < Duration::from_secs(15),
                "the case's command never ran"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let sleep: i32 = std::fs::read_to_string(&pidfile)
            .expect("pid")
            .trim()
            .parse()
            .expect("a pid");
        let database_name = std::fs::read_to_string(scratch.join("database-name"))
            .expect("the replay database name");
        let workd = daemon_pid(&scratch);
        let pid = rustix::process::Pid::from_raw(workd).expect("a pid");
        assert_eq!(
            rustix::process::getpgid(Some(pid)).expect("its group"),
            pid,
            "the replay's daemon is in a process group of its own"
        );
        rustix::process::kill_process(pid, rustix::process::Signal::KILL).expect("killed");
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let report = replay.join().expect("the replay");
        let name_host = postgres::replay::host_part(&here);
        let left = behind
            .rt
            .block_on(postgres::replay::left_behind(&behind.server))
            .expect("listed");
        let names: Vec<String> = left.iter().map(|entry| entry.name.clone()).collect();
        let mut token_probe = probes.lock().expect("probe").take().expect("token probe");
        let descendant_stopped = token_probe
            .descendant
            .wait()
            .expect("the descendant exits")
            .signal()
            .is_some();

        run_named_cases(&[
            ("a_stopped_replay_cleans_up_even_when_a_step_fails", &|| {
                assert_eq!(report.variant.stopped, 1, "{}", report.text());
                assert_eq!(score(&report, Measure::HiddenTests).n, 0);
                assert!(!running(sleep), "the case's command was stopped");
                assert!(
                    report
                        .cleanup
                        .iter()
                        .any(|c| c.starts_with("ending step 1 of replay#1")),
                    "{:?}",
                    report.cleanup
                );
                assert!(!scratch.exists(), "the scratch folder is gone");
                assert!(
                    !state.join("replays/run").exists(),
                    "the run folder is gone"
                );
                assert!(
                    left.iter().all(|entry| entry.host != name_host),
                    "database {}, scratch {}, cleanup {:?}, leftovers {left:?}",
                    database_name.trim(),
                    scratch.display(),
                    report.cleanup
                );
                assert!(
                    report
                        .cleanup
                        .iter()
                        .all(|failure| !failure.contains(&name_host)),
                    "database {}, scratch {}, cleanup {:?}",
                    database_name.trim(),
                    scratch.display(),
                    report.cleanup
                );
                assert!(lock::take(&state).is_ok(), "the lock is free");
            }),
            ("the_replays_case_read_needs_the_person_token", &|| {
                assert!(
                    token_probe
                        .without
                        .as_ref()
                        .is_err_and(|why| why.contains("person")),
                    "{:?}",
                    token_probe.without
                );
                assert_eq!(token_probe.with, Ok(0));
                assert!(
                    descendant_stopped,
                    "replay shutdown stops processes in the daemon's group"
                );
            }),
            ("a_replay_clears_what_a_dead_replay_left", &|| {
                assert_eq!(*stopped.lock().expect("stops"), ["term-7", "term-8"]);
                assert!(!behind.folder.exists(), "the dead replay's folder is gone");
                assert!(
                    !names.contains(&behind.mine),
                    "dead database remains: {names:?}"
                );
                assert!(
                    !names.contains(&behind.stale),
                    "stale database remains: {names:?}"
                );
                assert!(
                    names.contains(&behind.theirs),
                    "another host is left: {names:?}"
                );
                assert!(
                    names.contains(&behind.held),
                    "a database in use is left: {names:?}"
                );
                assert!(
                    report.cleanup.iter().any(|failure| {
                        failure.contains(&behind.held) && failure.contains("in use")
                    }),
                    "{:?}",
                    report.cleanup
                );
            }),
        ]);
        behind
            .rt
            .block_on(behind.hold.take().expect("held database").close());
        behind
            .rt
            .block_on(postgres::store::testdb::wait_for_disconnect(
                &behind.server,
                &behind.held,
            ))
            .expect("session closed");
        let server = &behind.server;
        each_at_once([&behind.theirs, &behind.held], |name| {
            rt().block_on(postgres::replay::drop(server, name))
                .expect("dropped");
        });
    }

    fn ctrl_c_and_sigterm_set_the_stop_flag() {
        use rustix::process::{Signal, getpid, kill_process};
        for signal in [Signal::INT, Signal::TERM] {
            let stop = Arc::new(AtomicBool::new(false));
            temet_work::replay::live::on_signals(stop.clone()).expect("signals caught");
            kill_process(getpid(), signal).expect("raised");
            let began = std::time::Instant::now();
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                assert!(
                    began.elapsed() < Duration::from_secs(5),
                    "{signal:?} did not set the stop flag"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn todays_instruction_files_the_record_lacks_are_withheld() {
        use temet_work_core::variants::{Do, Place};
        let login = folder();
        for (path, text) in [
            ("CLAUDE.md", "Today's own rules"),
            ("rules/watch.md", "Today's watch rules"),
            (
                "rules/lamp.md",
                "Today's lamp rules, whose recorded text was not kept",
            ),
            ("rules/deep/night.md", "Today's night rules"),
            ("projects/x/transcript.jsonl", "{}"),
        ] {
            let file = login.join(path);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("made");
            std::fs::write(file, text).expect("written");
        }
        let rules = [
            harness::Rule::at("", "CLAUDE.md"),
            harness::Rule::below("rules", "*.md"),
        ];
        let recorded = ["rules/watch.md".to_string(), "rules/lamp.md".to_string()];
        let withheld: Vec<String> = temet_work::replay::live::unrecorded(&login, &rules, &recorded)
            .into_iter()
            .inspect(|p| assert_eq!((p.place, p.action), (Place::Config, Do::Withhold)))
            .map(|p| p.path)
            .collect();
        assert_eq!(withheld, ["CLAUDE.md", "rules/deep/night.md"]);
    }
}
