//! Scores of issues and steps read from what happened to them, from histories
//! logged as the loop and a client log them. `alpha` stands in for a runtime
//! whose efforts run from low to max.

use crate::command::Commands as _;

use std::collections::BTreeMap;

use super::*;
use crate::command::Command;
use crate::corpus::{Corpus, CorpusFile, Half, Side, Subject};
use crate::event::Verdict;
use crate::ids::{DecisionId, FolderId, GroupId, MachineId};
use crate::model::{
    AgentSpec, AgentState, Check, Correction, Decision, Note, NoteKind, Plan, SessionFeedback,
};
use crate::settings::{Choice, Scope, Takes, Value};

const MIN: u64 = 60_000;
const DAY: u64 = 86_400_000;
/// 1 Dec 2026, 00:00 UTC.
const T0: u64 = 1_796_083_200_000;

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn sto_lat() -> ProjectId {
    ProjectId::new("sto-lat")
}

fn a() -> IssueId {
    IssueId::new("ankh", "44")
}

fn b() -> IssueId {
    IssueId::new("sto-lat", "7")
}

fn c() -> IssueId {
    IssueId::new("ankh", "45")
}

fn watch() -> GroupId {
    GroupId::new("watch")
}

fn spec(id: &str, model: &str, effort: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: "alpha".into(),
        model: model.into(),
        effort: Some(effort.into()),
        escalate_to: None,
    }
}

/// A build whose `alpha` runtime takes the efforts low to max.
fn catalog() -> BTreeMap<String, Choice> {
    [(
        "runtime".to_string(),
        Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into()],
            default: Some("alpha".into()),
            takes: [(
                "alpha".to_string(),
                Takes {
                    models: vec!["sonnet".into(), "opus".into()],
                    efforts: ["low", "medium", "high", "xhigh", "max"]
                        .map(String::from)
                        .to_vec(),
                    permissions: Vec::new(),
                },
            )]
            .into(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        },
    )]
    .into()
}

/// A log being written: a world that turns commands into events, and every
/// event with its time.
struct Log {
    w: World,
    at: u64,
    events: Vec<(u64, Event)>,
    decisions: u64,
    heads: BTreeMap<ProjectId, String>,
}

impl Log {
    fn new() -> Self {
        Self {
            w: World {
                catalog: catalog(),
                ..World::default()
            },
            at: T0,
            events: Vec::new(),
            decisions: 0,
            heads: BTreeMap::new(),
        }
    }

    /// Logs `event` a minute after the last one.
    fn log(&mut self, event: Event) {
        self.at += MIN;
        self.w.apply_at(self.at, &event);
        self.events.push((self.at, event));
    }

    fn command(&mut self, by: &str, command: &Command) {
        let events = self
            .w
            .events(Some(&AgentId::new(by)), command)
            .expect("accepted");
        for e in events {
            self.log(e);
        }
    }

    /// The projects and the group, and each project's first report of what
    /// landed, which marks where its commits are counted from.
    fn setup(&mut self) {
        self.setup_before_counting();
        self.start_counting(&ankh());
        self.start_counting(&sto_lat());
    }

    /// The first report of what landed on `project`'s default branch, with no
    /// commits: what landed before it is not reported.
    fn start_counting(&mut self, project: &ProjectId) {
        self.log(Event::Landed {
            history: Vec::new(),
            baseline: None,
            project: project.clone(),
            upto: "p-0".into(),
            commits: Vec::new(),
        });
    }

    /// The projects and the group, before either project's commits are
    /// reported.
    fn setup_before_counting(&mut self) {
        let author = AgentSpec {
            escalate_to: Some(Box::new(spec("deep", "opus", "high"))),
            ..spec("coder", "sonnet", "low")
        };
        for event in [
            Event::ProjectAdded {
                project: ankh(),
                tracker: "t".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::ProjectAdded {
                project: sto_lat(),
                tracker: "t".into(),
                name: "city/sto-lat".into(),
                code_host: None,
                repo: None,
            },
            Event::FolderAdded {
                folder: FolderId::new("yard"),
                project: ankh(),
                machine: MachineId::new("morpork"),
                path: "/srv/yard".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: watch(),
                name: "Night watch".into(),
                projects: vec![ankh()],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: [
                    (Role::Author, author),
                    (Role::Reviewer, spec("vimes", "sonnet", "high")),
                    (Role::Arbiter, spec("vetinari", "sonnet", "high")),
                ]
                .into(),
            },
            Event::SettingSet {
                scope: Scope::Project(ankh()),
                role: None,
                key: "review_rounds".into(),
                value: Value::Number(2),
                by: "file".into(),
            },
        ] {
            self.log(event);
        }
    }

    fn synced(&mut self, issue: &IssueId, closed: bool) {
        self.log(Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: issue.key.parse().unwrap_or(1),
            from_outside: false,
            closed,
        });
    }

    fn start(&mut self, issue: &IssueId, id: &str, role: Role, effort: &str) {
        self.log(Event::AgentStarted {
            agent: AgentId::new(id),
            group: watch(),
            role,
            issue: Some(issue.clone()),
            machine: MachineId::new("morpork"),
            folder: (role == Role::Author).then(|| FolderId::new("yard")),
            fresh: None,
            secret_digest: None,
            runtime: Some("alpha".into()),
            model: Some("sonnet".into()),
            session_id: None,
            effort: Some(effort.into()),
            brief: Some(format!("brief-{}", role.name())),
            base: None,
            issue_text: None,
        });
    }

    fn end(&mut self, id: &str, tokens: Option<(u64, u64)>) {
        if let Some((tokens, cents)) = tokens {
            self.log(Event::AgentUsed {
                agent: AgentId::new(id),
                tokens,
                cost_cents: Some(cents),
                requests: None,
            });
        }
        self.log(Event::AgentChanged {
            agent: AgentId::new(id),
            state: AgentState::Ended,
            lost: false,
        });
    }

    fn planned(&mut self, issue: &IssueId) {
        self.start(
            issue,
            &format!("refiner-{}", issue.key),
            Role::Refiner,
            "high",
        );
        let plan = Command::Plan {
            issue: issue.clone(),
            plan: Plan {
                checks: vec![Check::new("the clock strikes thirteen", "listening")],
                repos: Vec::new(),
                settings: BTreeMap::new(),
                ..Default::default()
            },
        };
        self.command(&format!("refiner-{}", issue.key), &plan);
    }

    fn ready(&mut self, issue: &IssueId, pull: &str) -> u8 {
        self.log(Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(pull.into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        self.w.issues[issue].round
    }

    fn verdict(&mut self, issue: &IssueId, approve: bool) {
        let round = self.w.issues[issue].round;
        let verdict = if approve {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: vec!["the clock still strikes twelve".into()],
            }
        };
        self.log(Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue.clone(),
            round,
            verdict,
            failed: None,
            open: None,
        });
    }

    fn checks(&mut self, issue: &IssueId, passed: bool) {
        self.log(Event::ChecksFinished {
            issue: issue.clone(),
            passed,
            failing: Vec::new(),
            on_main: Vec::new(),
        });
    }

    fn rule(&mut self, issue: &IssueId, by: &str, approve: bool) -> DecisionId {
        self.decisions += 1;
        let id = DecisionId(self.decisions);
        self.log(Event::DecisionMade {
            decision: Decision {
                id,
                issue: issue.clone(),
                by: AgentId::new(by),
                kind: DecisionKind::Ruling { approve },
                question: "Is the clock mended?".into(),
                options: vec!["merge".into(), "fix first".into()],
                chosen: if approve { 0 } else { 1 },
                reason: "it strikes thirteen".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        id
    }

    fn landed(&mut self, project: &ProjectId, commits: Vec<LandedCommit>) {
        let upto = commits.last().map(|c| c.commit.clone()).unwrap_or_default();
        self.log(Event::Landed {
            history: Vec::new(),
            baseline: None,
            project: project.clone(),
            upto,
            commits,
        });
    }

    /// A client's step, started and ended with `result` a few minutes later.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        issue: &IssueId,
        n: u32,
        stage: &str,
        kind: StepKind,
        again: bool,
        text: Option<&str>,
        corpus: Option<Corpus>,
    ) {
        let mut step = IssueStep {
            issue: issue.clone(),
            step: n,
            stage: stage.into(),
            seat: None,
            kind,
            machine: MachineId::new("morpork"),
            started_ms: self.at + MIN,
            ended_ms: None,
            until_ms: Some(self.at + 60 * MIN),
            result: None,
            version: 1,
            again,
            was: None,
            body: serde_json::Map::new(),
            brief: Some(format!("brief-{stage}")),
            runtime: Some("alpha".into()),
            model: Some("sonnet".into()),
            effort: Some("high".into()),
            session: Some(format!("session-{n}")),
            base: None,
            issue_text: None,
            corpus,
            feedback: None,
            by_loop: None,
            outcome_sent: None,
            agent: None,
            base_given: false,
        };
        self.log(Event::StepStarted { step: step.clone() });
        let id = format!("note-{}-{n}", issue.key);
        if let Some(text) = text {
            self.log(Event::NoteWritten {
                note: Note {
                    id: id.clone(),
                    issue: issue.clone(),
                    kind: NoteKind::Result,
                    by: None,
                    stage: None,
                    round: None,
                    step: Some(n),
                    session: None,
                    heads: self.heads.clone(),
                    replaces: None,
                    at: 0,
                    at_ms: 0,
                    text: text.into(),
                },
            });
        }
        step.ended_ms = Some(self.at + MIN);
        step.version = 2;
        step.result = Some(match text {
            Some(_) => StepResult::Note(id),
            None => StepResult::Lost(()),
        });
        if text.is_some() {
            self.log(Event::StepEnded { step });
        } else {
            self.log(Event::StepLost { step });
        }
    }

    fn feedback(&mut self, issue: &IssueId, step: u32, read: SessionRead, corrections: usize) {
        self.log(Event::StepFeedback {
            issue: issue.clone(),
            step,
            feedback: SessionFeedback {
                read,
                why: None,
                read_ms: self.at,
                judged: false,
                corrections: (0..corrections)
                    .map(|n| Correction {
                        turn: format!("turn-{n}"),
                        prompt: "no, the other clock".into(),
                        evidence: None,
                    })
                    .collect(),
                verdicts: Vec::new(),
                lessons: Vec::new(),
                arm: Some("mod".into()),
                ..Default::default()
            },
        });
    }

    fn scorer(&self) -> Scorer {
        let mut s = Scorer::new(catalog());
        for (at, e) in &self.events {
            assert!(s.apply(*at, e).is_empty(), "the scorer passes no effect on");
        }
        s
    }
}

fn commit(
    id: &str,
    at_ms: u64,
    pull: Option<&str>,
    closes: &[u64],
    reverts: &[&str],
) -> LandedCommit {
    LandedCommit {
        commit: id.into(),
        at_ms,
        landed: true,
        pull: pull.map(Into::into),
        closes: closes.to_vec(),
        reverts: reverts.iter().map(ToString::to_string).collect(),
    }
}

fn corpus(bytes: u64) -> Corpus {
    Corpus {
        config: Some(Half {
            from: "/home/vimes/.config".into(),
            files: vec![CorpusFile {
                path: "AGENTS.md".into(),
                sha256: format!("{bytes:064x}"),
                size: bytes,
                kept: false,
            }],
            why: None,
        }),
        work: None,
    }
}

/// Issue A: a loop issue merged and then reverted, whose author escalates
/// twice. Its merge commit is `m-44`, reverted by `r-44` three days on.
fn issue_a(log: &mut Log) {
    let a = a();
    log.synced(&a, false);
    log.planned(&a);
    log.start(&a, "author-1", Role::Author, "low");
    log.log(Event::CorpusRead {
        subject: Subject::Agent {
            agent: AgentId::new("author-1"),
        },
        side: Side::Config,
        half: corpus(400).config.expect("a config half"),
    });
    log.ready(&a, "7");
    log.start(&a, "reviewer-1", Role::Reviewer, "high");
    log.verdict(&a, false);
    log.ready(&a, "7");
    log.verdict(&a, false);
    log.checks(&a, true);
    assert_eq!(log.w.issues[&a].stage, Stage::Arbitration { round: 2 });
    log.start(&a, "arbiter-1", Role::Arbiter, "high");
    let ruling = log.rule(&a, "arbiter-1", true);
    assert_eq!(log.w.issues[&a].stage, Stage::Merging);
    log.log(Event::DecisionOverturned {
        decision: ruling,
        to: 1,
        reason: "the hands are stuck".into(),
        by: "person".into(),
    });
    assert_eq!(log.w.issues[&a].escalations.len(), 1, "low to medium");
    log.end("author-1", Some((120_000, 90)));
    log.start(&a, "author-2", Role::Author, "medium");
    log.ready(&a, "7");
    log.checks(&a, false);
    assert_eq!(log.w.issues[&a].escalations.len(), 2, "medium to high");
    log.end("author-2", Some((80_000, 60)));
    log.start(&a, "author-3", Role::Author, "high");
    log.ready(&a, "7");
    log.verdict(&a, true);
    log.checks(&a, true);
    log.log(Event::Merged {
        snapshot: None,
        commit: None,
        issue: a.clone(),
        repo: None,
    });
    assert_eq!(log.w.issues[&a].stage, Stage::Done);
    for done in ["author-3", "reviewer-1", "arbiter-1", "refiner-44"] {
        log.end(done, None);
    }
    let m_at = log.at;
    log.landed(&ankh(), vec![commit("m-44", m_at, Some("7"), &[], &[])]);
    log.landed(
        &ankh(),
        vec![commit("r-44", m_at + 3 * DAY, None, &[], &["m-44"])],
    );
}

/// Issue B: run by a client's steps only, merged by a pull request that
/// closes it.
fn issue_b(log: &mut Log) {
    use StepKind::{Command as Cmd, Session as S};
    let b = b();
    log.synced(&b, false);
    log.step(&b, 1, "plan", S, false, Some("# Plan for the clock"), None);
    log.step(
        &b,
        2,
        "plan-review",
        S,
        false,
        Some("Verdict: REVISE\n\nNo bells."),
        None,
    );
    log.step(
        &b,
        3,
        "plan-review",
        S,
        false,
        Some("\n  Verdict: PASS\n"),
        None,
    );
    log.step(&b, 4, "plan", S, false, None, None);
    log.step(&b, 5, "plan", S, false, Some("# Plan, with bells"), None);
    log.step(&b, 6, "plan-review", S, false, Some("Verdict: PASS"), None);
    log.step(&b, 7, "plan-review", S, false, Some("Verdict: PASS"), None);
    log.step(
        &b,
        8,
        "implement",
        S,
        false,
        Some("Opened pull request 21."),
        Some(corpus(4000)),
    );
    log.feedback(&b, 8, SessionRead::Found, 2);
    log.step(&b, 9, "review", S, false, Some("Verdict: PASS"), None);
    log.step(&b, 10, "implement", S, false, Some("Pushed again."), None);
    log.step(&b, 11, "review", S, false, Some("Verdict: REVISE"), None);
    log.step(&b, 12, "review", S, false, Some("Ruling: APPROVE"), None);
    log.step(
        &b,
        13,
        "implement",
        S,
        true,
        Some("Fixed both points.\n\nVerdict: REVISE, as the review said, is answered."),
        None,
    );
    log.step(&b, 14, "review", S, false, Some("Verdict: REVISE"), None);
    log.step(&b, 15, "review", S, false, Some("Ruling: APPROVE"), None);
    log.step(&b, 16, "merge", Cmd, false, Some("merged"), None);
    let at = log.at;
    log.landed(&sto_lat(), vec![commit("m-7", at, Some("21"), &[7], &[])]);
    log.synced(&b, true);
}

/// Issue C: a loop issue a person moved once, closed in the tracker with no
/// merge.
fn issue_c(log: &mut Log) {
    let c = c();
    log.synced(&c, false);
    log.planned(&c);
    assert_eq!(log.w.issues[&c].stage, Stage::Working);
    log.start(&c, "author-c1", Role::Author, "low");
    log.ready(&c, "8");
    log.start(&c, "reviewer-c1", Role::Reviewer, "high");
    log.verdict(&c, false);
    log.log(Event::Moved {
        issue: c.clone(),
        stage: Stage::Ready,
    });
    log.end("author-c1", None);
    log.end("reviewer-c1", None);
    log.start(&c, "author-c2", Role::Author, "low");
    log.ready(&c, "8");
    log.start(&c, "reviewer-c2", Role::Reviewer, "high");
    log.verdict(&c, true);
    log.checks(&c, false);
    log.synced(&c, true);
    assert_eq!(log.w.issues[&c].stage, Stage::Done);
}

fn three_issues() -> Log {
    let mut log = Log::new();
    log.setup();
    issue_a(&mut log);
    issue_b(&mut log);
    issue_c(&mut log);
    log
}

fn issue_of<'a>(issues: &'a [IssueScore], id: &IssueId) -> &'a IssueScore {
    issues.iter().find(|i| i.issue == *id).expect("scored")
}

fn agent<'a>(steps: &'a [StepScore], id: &str) -> &'a StepScore {
    steps
        .iter()
        .find(|s| s.step == StepKey::Agent(AgentId::new(id)))
        .expect("scored")
}

fn step<'a>(steps: &'a [StepScore], issue: &IssueId, n: u32) -> &'a StepScore {
    steps
        .iter()
        .find(|s| s.issue == *issue && s.step == StepKey::Step(n))
        .expect("scored")
}

fn judged(pass: bool, outcome: Option<Outcome>, reverted: bool) -> Judged {
    Judged {
        pass,
        outcome,
        reverted: Some(reverted),
    }
}

/// (accepted_first, rounds_after, ci_failures).
fn work(s: &StepScore) -> (Option<bool>, Option<u32>, Option<u32>) {
    assert_eq!(s.kind, Kind::Work, "{s:?}");
    (s.accepted_first, s.rounds_after, s.ci_failures)
}

fn first_ms(log: &Log, issue: &IssueId) -> u64 {
    log.events
        .iter()
        .find(|(_, e)| matches!(e, Event::IssueSynced { issue: i, .. } if i == issue))
        .map(|(at, _)| *at)
        .expect("synced")
}

#[test]
fn three_issues_score_as_their_history_says() {
    let mut log = three_issues();
    let at = log
        .events
        .iter()
        .position(|(_, e)| matches!(e,Event::AgentStarted{agent,..} if agent.0=="author-1"))
        .unwrap();
    let when = log.events[at].0;
    for _ in 0..2 {
        log.events.insert(
            at + 1,
            (
                when,
                Event::AgentRefusal {
                    agent: AgentId::new("author-1"),
                },
            ),
        );
    }
    let mut scored = log.scorer();
    let (issues, steps) = scored.score();
    let world = &mut scored.world;
    for id in [a(), b()] {
        world.issues.get_mut(&id).unwrap().stage = Stage::Ready;
    }
    let counts = client_rounds(world);
    assert_eq!(
        counts[&b()],
        [("plan-review".into(), 2), ("review".into(), 3)].into()
    );
    assert_eq!(world.work_health()[&b()].rounds, counts[&b()]);

    let ia = issue_of(&issues, &a());
    let a_done = log
        .events
        .iter()
        .find(|(_, e)| matches!(e, Event::Merged { .. }))
        .map(|(at, _)| *at)
        .unwrap();
    assert_eq!(
        (ia.merged, ia.reverted, ia.workflow.as_str(), ia.done),
        (Some(true), Some(true), "loop", true)
    );
    assert_eq!(ia.rounds, [("review".to_string(), 3)].into());
    assert_eq!(
        (
            ia.ci_failures,
            ia.escalations,
            ia.overturns,
            ia.moves,
            ia.again
        ),
        (1, 2, 1, 0, 0)
    );
    assert_eq!(ia.corrections, None);
    assert_eq!(ia.first_ms, first_ms(&log, &a()));
    assert_eq!(ia.wall_ms, Some(a_done - ia.first_ms));
    assert_eq!((ia.tokens, ia.cost_cents), (Some(200_000), Some(150)));
    assert_eq!(ia.corpus_tokens, vec![100]);
    assert_eq!(
        ia.steps,
        [
            ("arbiter".to_string(), 1),
            ("author".to_string(), 3),
            ("refiner".to_string(), 1),
            ("reviewer".to_string(), 1),
        ]
        .into()
    );
    assert_eq!(agent(&steps, "author-1").refusals, 2);
    assert_eq!(agent(&steps, "author-2").refusals, 0);
    let refiner = agent(&steps, "refiner-44");
    assert_eq!(work(refiner), (None, Some(3), Some(0)));
    assert_eq!(refiner.brief.as_deref(), Some("brief-refiner"));
    assert_eq!(refiner.agent, "alpha/sonnet/high");
    assert_eq!(
        work(agent(&steps, "author-1")),
        (Some(false), Some(3), Some(0))
    );
    assert_eq!(agent(&steps, "author-1").agent, "alpha/sonnet/low");
    assert_eq!(agent(&steps, "author-1").corpus_tokens, Some(100));
    assert_eq!(work(agent(&steps, "author-2")), (None, Some(1), Some(1)));
    assert_eq!(agent(&steps, "author-2").agent, "alpha/sonnet/medium");
    assert_eq!(
        work(agent(&steps, "author-3")),
        (Some(true), Some(1), Some(0))
    );
    let reviewer = agent(&steps, "reviewer-1");
    assert_eq!(reviewer.kind, Kind::Review);
    assert_eq!(
        reviewer.verdicts,
        vec![
            judged(false, Some(Outcome::BorneOut), false),
            judged(false, Some(Outcome::BorneOut), false),
            judged(true, Some(Outcome::Merged), true),
        ]
    );
    let arbiter = agent(&steps, "arbiter-1");
    assert_eq!(arbiter.kind, Kind::Arbiter);
    assert_eq!(
        arbiter.rulings,
        vec![judged(true, Some(Outcome::Overturned), false)]
    );

    let ib = issue_of(&issues, &b());
    assert_eq!(
        ib.workflow,
        "plan -> plan-review -> implement -> review -> merge"
    );
    assert_eq!(
        (ib.merged, ib.reverted, ib.done),
        (Some(true), Some(false), true)
    );
    assert_eq!(
        ib.steps,
        [
            ("implement".to_string(), 3),
            ("merge".to_string(), 1),
            ("plan".to_string(), 3),
            ("plan-review".to_string(), 4),
            ("review".to_string(), 5),
        ]
        .into()
    );
    assert_eq!(ib.lost, 1);
    assert_eq!(
        ib.rounds,
        [("plan-review".to_string(), 2), ("review".to_string(), 3)].into()
    );
    assert_eq!(
        (
            ib.ci_failures,
            ib.escalations,
            ib.overturns,
            ib.moves,
            ib.again
        ),
        (1, 0, 1, 0, 1)
    );
    assert_eq!(ib.corrections, Some(2));
    assert_eq!(ib.corpus_tokens, vec![1000]);
    assert_eq!((ib.tokens, ib.cost_cents), (None, None));
    assert_eq!(ib.first_ms, first_ms(&log, &b()));
    let b_closed = log
        .events
        .iter()
        .rfind(
            |(_, e)| matches!(e, Event::IssueSynced { issue, closed: true, .. } if *issue == b()),
        )
        .map(|(at, _)| *at)
        .unwrap();
    assert_eq!(ib.wall_ms, Some(b_closed - ib.first_ms));
    let id = b();
    let s = |n| step(&steps, &id, n);
    assert_eq!(work(s(1)), (Some(false), Some(5), Some(0)));
    assert_eq!(work(s(4)), (None, Some(4), Some(0)));
    assert_eq!(work(s(5)), (Some(true), Some(4), Some(0)));
    assert_eq!(work(s(8)), (Some(true), Some(3), Some(1)));
    assert_eq!(work(s(10)), (Some(false), Some(2), Some(0)));
    assert_eq!(
        work(s(13)),
        (Some(false), Some(1), Some(0)),
        "a verdict quoted below the first line does not make a review"
    );
    assert_eq!(s(16).kind, Kind::Command);
    assert_eq!(s(12).kind, Kind::Arbiter);
    let verdict = |n| s(n).verdicts.clone();
    assert_eq!(
        verdict(2),
        vec![judged(false, Some(Outcome::BorneOut), false)]
    );
    assert_eq!(
        verdict(3),
        vec![judged(true, Some(Outcome::SentBack), false)]
    );
    assert_eq!(verdict(6), vec![judged(true, Some(Outcome::Merged), false)]);
    assert_eq!(verdict(7), vec![judged(true, Some(Outcome::Merged), false)]);
    assert_eq!(
        verdict(9),
        vec![judged(true, Some(Outcome::SentBack), false)]
    );
    assert_eq!(
        verdict(11),
        vec![judged(false, Some(Outcome::Overruled), false)]
    );
    assert_eq!(
        verdict(14),
        vec![judged(false, Some(Outcome::Overruled), false)]
    );
    assert_eq!(
        s(12).rulings,
        vec![judged(true, Some(Outcome::Overturned), false)]
    );
    assert_eq!(
        s(15).rulings,
        vec![judged(true, Some(Outcome::Kept), false)]
    );
    assert_eq!(s(8).corrections, Some(2));
    assert_eq!(s(8).lessons.as_deref(), Some("mod"));
    assert_eq!(s(8).corpus_tokens, Some(1000));
    assert_eq!(s(9).corrections, None);
    assert_eq!(s(8).agent, "alpha/sonnet/high");
    assert_eq!(s(8).brief.as_deref(), Some("brief-implement"));

    let ic = issue_of(&issues, &c());
    assert_eq!(
        (ic.merged, ic.reverted, ic.done),
        (Some(false), Some(false), true)
    );
    assert_eq!((ic.moves, ic.ci_failures), (1, 1));
    assert_eq!(ic.rounds, [("review".to_string(), 2)].into());
    let c_closed = log.events.last().map(|(at, _)| *at).unwrap();
    assert_eq!(ic.wall_ms, Some(c_closed - ic.first_ms));
    assert_eq!(work(agent(&steps, "refiner-45")), (None, Some(2), Some(0)));
    assert_eq!(
        work(agent(&steps, "author-c1")),
        (Some(false), Some(2), Some(0))
    );
    assert_eq!(
        work(agent(&steps, "author-c2")),
        (Some(true), Some(1), Some(1))
    );
    assert_eq!(
        agent(&steps, "reviewer-c1").verdicts,
        vec![judged(false, None, false)],
        "a move leaves the block unsettled"
    );
    assert_eq!(
        agent(&steps, "reviewer-c2").verdicts,
        vec![judged(true, Some(Outcome::SentBack), false)]
    );
}

#[test]
fn scoring_starts_no_agent_and_every_issue_and_step_measure_is_present() {
    let log = three_issues();
    let scorer = log.scorer();
    assert!(
        scorer.dropped_starts() > 0,
        "the private world asked for agents, which the scorer dropped"
    );

    let log = three_issues();
    let (issues, steps) = log.scorer().score();
    let scores = group(&issues, &steps, By::Stage, None);
    let names = |groups: &[Group]| -> Vec<&'static str> {
        let mut n: Vec<&'static str> = groups
            .iter()
            .flat_map(|g| g.measures.iter().map(|m| m.name))
            .collect();
        n.sort_unstable();
        n.dedup();
        n
    };
    let mut want_issue = vec![
        "merged",
        "reverted",
        "rounds",
        "ci_failures",
        "escalations",
        "overturns",
        "moves",
        "again",
        "corrections",
        "wall_hours",
        "tokens",
        "cost_cents",
        "repeated_points",
        "settled_points",
        "unchanged_rulings",
    ];
    want_issue.sort_unstable();
    assert_eq!(names(&scores.issues), want_issue);
    let mut want_step = vec![
        "accepted_first",
        "rounds_after",
        "ci_failures",
        "borne_out",
        "sent_back",
        "reverted",
        "overturned",
        "corrections",
        "corpus_tokens",
        "repeated_points",
        "settled_points",
        "unchanged_rulings",
        "tokens",
    ];
    want_step.sort_unstable();
    assert_eq!(names(&scores.steps), want_step);
    let text = text(&scores);
    assert!(
        text.starts_with("scores by stage\nissues:\n  all  n=3"),
        "{text}"
    );
    assert!(text.contains("\n  implement  n=3"), "{text}");
}

/// A work step with brief `brief`, accepted first or not, and `rounds`
/// review rounds after it.
fn scored(brief: &str, accepted: bool, rounds: u32) -> StepScore {
    StepScore {
        refusals: 0,
        issue: b(),
        project: sto_lat(),
        step: StepKey::Step(rounds),
        stage: "implement".into(),
        kind: Kind::Work,
        brief: Some(brief.into()),
        agent: agent_key(Some("alpha"), Some("sonnet"), None),
        lessons: Some("control".into()),
        corpus: Some(corpus_key(&corpus(u64::from(rounds)))),
        corpus_tokens: Some(10),
        workflow: "plan -> implement".into(),
        started_ms: T0,
        accepted_first: Some(accepted),
        rounds_after: Some(rounds),
        ci_failures: Some(0),
        verdicts: Vec::new(),
        rulings: Vec::new(),
        corrections: None,
        pieces: Vec::new(),
        repeated_points: None,
        settled_points: None,
        unchanged_rulings: None,
        tokens: None,
        rewrites: None,
        waited_ms: None,
    }
}

fn five() -> Vec<StepScore> {
    vec![
        scored("b1", true, 1),
        scored("b1", true, 2),
        scored("b1", false, 3),
        scored("b2", true, 1),
        scored("b2", false, 1),
    ]
}

fn measure<'a>(g: &'a Group, name: &str) -> &'a Measure {
    g.measures.iter().find(|m| m.name == name).expect(name)
}

fn close(got: (f64, Option<(f64, f64)>), want: (f64, f64, f64)) {
    let (v, i) = got;
    let (lo, hi) = i.expect("an interval");
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    assert_eq!((r(v), r(lo), r(hi)), want);
}

#[test]
fn steps_group_by_brief_version_and_by_every_key_including_corpus() {
    let scores = group(&[], &five(), By::Brief, None);
    let keys: Vec<(&str, usize)> = scores
        .steps
        .iter()
        .map(|g| (g.key.as_str(), g.count))
        .collect();
    assert_eq!(keys, [("b1", 3), ("b2", 2)]);
    let b1 = measure(&scores.steps[0], "accepted_first");
    assert_eq!(b1.n, 3);
    close((b1.value, b1.interval), (0.667, 0.208, 0.939));
    let b2 = measure(&scores.steps[1], "accepted_first");
    close((b2.value, b2.interval), (0.5, 0.095, 0.905));
    let rounds = measure(&scores.steps[0], "rounds_after");
    close((rounds.value, rounds.interval), (2.0, 0.868, 3.132));
    assert_eq!(
        mean_interval(&[4.0]),
        Some((4.0, None)),
        "no interval for one"
    );
    assert_eq!(
        mean_interval(&[0.0, 0.0, 3.0])
            .and_then(|m| m.1)
            .map(|i| i.0),
        Some(0.0),
        "floored at 0"
    );
    let text = text(&scores);
    assert!(
        text.contains("  b1  n=3  accepted_first 0.667 [0.208, 0.939] (n=3)  rounds_after 2.000 [0.868, 3.132] (n=3)"),
        "{text}"
    );

    let steps = five();
    let keys = |by: By| -> Vec<String> {
        group(&[], &steps, by, None)
            .steps
            .into_iter()
            .map(|g| g.key)
            .collect()
    };
    assert_eq!(keys(By::Agent), ["alpha/sonnet/-"]);
    assert_eq!(keys(By::Stage), ["implement"]);
    assert_eq!(keys(By::Workflow), ["plan -> implement"]);
    assert_eq!(keys(By::Project), ["sto-lat"]);
    assert_eq!(keys(By::Lessons), ["control"]);
    let corpus = keys(By::Corpus);
    assert_eq!(corpus.len(), 3, "three manifests: {corpus:?}");
    assert!(corpus.iter().all(|k| k.len() == 12), "{corpus:?}");
    assert_eq!(agent_key(Some("alpha"), Some("opus"), None), "alpha/opus/-");
    assert_eq!(agent_key(None, None, None), "none");
    for by in By::ALL {
        assert_eq!(By::parse(by.name()), Ok(by));
    }
    assert!(By::parse("seat").is_err());
    assert_eq!(By::default(), By::Stage);
}

/// A log holding issue sto-lat#7, a merge commit `m` for it at `T0`, and
/// the reports `then`.
fn reverted(then: &[(u64, &str, &str)]) -> bool {
    let mut log = Log::new();
    log.setup();
    log.synced(&b(), false);
    log.landed(&sto_lat(), vec![commit("m", T0, Some("30"), &[7], &[])]);
    for (at, id, reverts) in then {
        log.landed(&sto_lat(), vec![commit(id, *at, None, &[], &[reverts])]);
    }
    let issues = log.scorer().issues();
    let b = issue_of(&issues, &b());
    assert_eq!(b.merged, Some(true));
    b.reverted.expect("its merge commit is known")
}

#[test]
fn a_merge_reverted_within_14_days_reads_reverted_and_both_are_unknown_before_the_first_landed() {
    assert!(reverted(&[(T0 + 13 * DAY, "r", "m")]));
    assert!(!reverted(&[(T0 + 15 * DAY, "r", "m")]));
    assert!(!reverted(&[(T0 + DAY, "r", "other")]), "another commit");
    assert!(
        !reverted(&[(T0 + 15 * DAY, "r", "m"), (T0 + 13 * DAY, "r", "m")]),
        "the same revert counts once, at its first report"
    );
    let mut log = Log::new();
    log.setup();
    log.synced(&a(), false);
    log.planned(&a());
    log.start(&a(), "author-1", Role::Author, "low");
    log.ready(&a(), "12");
    log.landed(&ankh(), vec![commit("m-12", T0, Some("12"), &[], &[])]);
    log.landed(
        &ankh(),
        vec![commit("r-12", T0 + DAY, None, &[], &["m-12"])],
    );
    let issues = log.scorer().issues();
    let a_score = issue_of(&issues, &a());
    assert_eq!((a_score.merged, a_score.reverted), (Some(true), Some(true)));

    let mut log = Log::new();
    log.setup_before_counting();
    log.synced(&b(), false);
    log.step(
        &b(),
        1,
        "implement",
        StepKind::Session,
        false,
        Some("Opened pull request 21."),
        None,
    );
    log.step(
        &b(),
        2,
        "review",
        StepKind::Session,
        false,
        Some("Verdict: PASS"),
        None,
    );
    log.synced(&b(), true);
    log.synced(&a(), false);
    log.planned(&a());
    log.start(&a(), "author-1", Role::Author, "low");
    log.ready(&a(), "12");
    log.start(&a(), "reviewer-1", Role::Reviewer, "high");
    log.verdict(&a(), true);
    log.checks(&a(), true);
    log.log(Event::Merged {
        snapshot: None,
        commit: None,
        issue: a(),
        repo: None,
    });
    assert_eq!(log.w.issues[&a()].stage, Stage::Done);
    log.synced(&c(), false);
    log.synced(&c(), true);
    log.start_counting(&ankh());
    log.start_counting(&sto_lat());
    let d = IssueId::new("sto-lat", "8");
    log.synced(&d, false);
    log.synced(&d, true);

    let (issues, steps) = log.scorer().score();
    let known = |id: &IssueId| {
        let i = issue_of(&issues, id);
        assert!(i.done, "{id} is done");
        (i.merged, i.reverted)
    };
    assert_eq!(known(&b()), (None, None), "steps only, done before");
    assert_eq!(known(&a()), (Some(true), None), "loop-merged before");
    assert_eq!(known(&c()), (None, None), "closed before, not loop-merged");
    assert_eq!(known(&d), (Some(false), Some(false)), "closed after");
    assert_eq!(
        step(&steps, &b(), 2).verdicts,
        vec![judged(true, None, false)],
        "a pass on a change whose merge is unknown settles nothing"
    );
    assert_eq!(
        agent(&steps, "reviewer-1")
            .verdicts
            .iter()
            .map(|v| v.reverted)
            .collect::<Vec<_>>(),
        vec![None],
        "a pass on a loop merge before counting: its revert is unknown"
    );

    let scores = group(&issues, &steps, By::Project, None);
    let rates = |key: &str| -> Vec<(&'static str, usize, f64)> {
        let g = scores.issues.iter().find(|g| g.key == key).expect(key);
        g.measures
            .iter()
            .filter(|m| matches!(m.name, "merged" | "reverted"))
            .map(|m| (m.name, m.n, m.value))
            .collect()
    };
    assert_eq!(
        rates("ankh"),
        [("merged", 1, 1.0)],
        "C is left out of merged and A of reverted"
    );
    assert_eq!(
        rates("sto-lat"),
        [("merged", 1, 0.0)],
        "B is left out of merged; nothing merged has a revert rate"
    );
    let step_rates = scores
        .steps
        .iter()
        .flat_map(|g| &g.measures)
        .filter(|m| m.name == "reverted")
        .count();
    assert_eq!(step_rates, 0, "no merged pass has a known revert");
}

#[test]
fn a_steps_corrections_come_from_its_feedback() {
    let mut log = Log::new();
    log.setup();
    log.synced(&b(), false);
    log.step(
        &b(),
        1,
        "implement",
        StepKind::Session,
        false,
        Some("Done."),
        None,
    );
    log.feedback(&b(), 1, SessionRead::Found, 2);
    log.step(
        &b(),
        2,
        "implement",
        StepKind::Session,
        true,
        Some("Done again."),
        None,
    );
    log.feedback(&b(), 2, SessionRead::Missing, 0);
    log.synced(&a(), false);
    log.planned(&a());
    let first = log.scorer().score();
    let (issues, steps) = &first;
    assert_eq!(step(steps, &b(), 1).corrections, Some(2));
    assert_eq!(step(steps, &b(), 1).lessons.as_deref(), Some("mod"));
    assert_eq!(step(steps, &b(), 2).corrections, None, "not found");
    assert_eq!(issue_of(issues, &b()).corrections, Some(2));
    assert_eq!(agent(steps, "refiner-44").corrections, None, "a loop agent");
    assert_eq!(issue_of(issues, &a()).corrections, None);
    assert_eq!(
        log.scorer().score(),
        first,
        "a replay gives the same scores"
    );
}

#[test]
fn scores_count_repeated_settled_and_unchanged_points_per_stage() {
    use StepKind::Session as S;
    let file = |path: &str, c: &str| CorpusFile {
        path: path.into(),
        sha256: c.repeat(64),
        size: 10,
        kept: false,
    };
    let two = Corpus {
        config: Some(Half {
            from: "/home/vimes/.config".into(),
            files: vec![file("NOTES.md", "a"), file("AGENTS.md", "b")],
            why: None,
        }),
        work: None,
    };
    let mut log = Log::new();
    log.setup();
    issue_a(&mut log);
    let b = b();
    log.synced(&b, false);
    log.step(
        &b,
        1,
        "implement",
        S,
        false,
        Some("Opened pull request 21."),
        Some(two),
    );
    log.step(
        &b,
        2,
        "review",
        S,
        false,
        Some("Verdict: REVISE\n1. The clock still strikes twelve\n2. The plan sanctions it, yet the bell is silent\n"),
        None,
    );
    log.log(Event::StepFeedback {
        issue: b.clone(),
        step: 2,
        feedback: SessionFeedback {
            read_ms: log.at,
            tokens: Some(12_000),
            rewrites: Some(5),
            waited_ms: Some(90_000),
            ..Default::default()
        },
    });
    log.step(&b, 3, "implement", S, false, Some("Pushed again."), None);
    log.step(
        &b,
        4,
        "review",
        S,
        false,
        Some("Verdict: REVISE\n- the clock  still strikes TWELVE\n- The chime is flat\n"),
        None,
    );
    log.heads = [(sto_lat(), "c0ffee".to_string())].into();
    log.step(&b, 5, "review", S, false, Some("Ruling: FIX"), None);
    log.step(&b, 6, "review", S, false, Some("Ruling: APPROVE"), None);
    log.heads = [(sto_lat(), "decaf".to_string())].into();
    log.step(&b, 7, "review", S, false, Some("Ruling: APPROVE"), None);
    let (issues, steps) = log.scorer().score();
    let counts = |n: u32| {
        let s = step(&steps, &b, n);
        (s.repeated_points, s.settled_points, s.unchanged_rulings)
    };
    assert_eq!(counts(1), (None, None, None), "work");
    assert_eq!(counts(2), (Some(0), Some(1), None));
    assert_eq!(counts(4), (Some(1), Some(0), None));
    assert_eq!(counts(5), (None, None, Some(0)), "the first ruling");
    assert_eq!(counts(6), (None, None, Some(1)), "a second on one head");
    assert_eq!(counts(7), (None, None, Some(0)), "a new head");
    let i = issue_of(&issues, &b);
    assert_eq!(
        (i.repeated_points, i.settled_points, i.unchanged_rulings),
        (1, 1, 1)
    );
    let used = step(&steps, &b, 2);
    assert_eq!(
        (used.tokens, used.rewrites, used.waited_ms),
        (Some(12_000), Some(5), Some(90_000))
    );
    assert_eq!(
        (i.tokens, i.rewrites, i.waited_ms),
        (Some(12_000), Some(5), Some(90_000))
    );
    let reviewer = agent(&steps, "reviewer-1");
    assert_eq!(
        (reviewer.repeated_points, reviewer.settled_points),
        (Some(1), Some(0))
    );
    assert_eq!(agent(&steps, "arbiter-1").unchanged_rulings, Some(0));
    assert_eq!(agent(&steps, "author-1").repeated_points, None);
    assert_eq!(agent(&steps, "author-1").tokens, Some(120_000));

    let by_piece = group(&issues, &steps, By::Piece, None);
    let keys: BTreeMap<&str, usize> = by_piece
        .steps
        .iter()
        .map(|g| (g.key.as_str(), g.count))
        .collect();
    assert_eq!(keys["NOTES.md@aaaaaaaaaaaa"], 1);
    assert_eq!(keys["AGENTS.md@bbbbbbbbbbbb"], 1);
    assert_eq!(By::parse("piece"), Ok(By::Piece));
    let review = group(&issues, &steps, By::Stage, None)
        .steps
        .into_iter()
        .find(|g| g.key == "review")
        .expect("the review stage");
    assert_eq!(measure(&review, "repeated_points").value, 0.5);
    assert_eq!(measure(&review, "settled_points").value, 0.5);
}

#[test]
fn landed_moves_the_projects_cursor_and_since_is_the_start_of_the_day_in_the_daemons_zone() {
    let mut log = Log::new();
    log.setup();
    log.landed(&ankh(), vec![commit("m", T0, None, &[], &[])]);
    log.landed(
        &ProjectId::new("unseen"),
        vec![commit("n", T0, None, &[], &[])],
    );
    assert_eq!(log.w.project_files[&ankh()].landed.as_deref(), Some("m"));
    assert!(!log.w.project_files.contains_key(&ProjectId::new("unseen")));

    assert_eq!(since_ms("1970-01-01", 0), Ok(0));
    assert_eq!(since_ms("2026-12-01", 0), Ok(T0));
    assert_eq!(since_ms("2026-12-01", 7200), Ok(T0 - 7_200_000));
    for bad in [
        "2026-13-01",
        "2026-02-30",
        "26-12-01",
        "2026-1-01",
        "yesterday",
        "",
    ] {
        assert!(since_ms(bad, 0).is_err(), "{bad}");
    }
    let log = three_issues();
    let (issues, steps) = log.scorer().score();
    let later = since_ms("2026-12-02", 0).unwrap();
    let scores = group(&issues, &steps, By::Project, Some(later));
    assert!(scores.issues.is_empty() && scores.steps.is_empty());
    let scores = group(&issues, &steps, By::Project, Some(T0));
    assert_eq!(scores.issues.iter().map(|g| g.count).sum::<usize>(), 3);
}
