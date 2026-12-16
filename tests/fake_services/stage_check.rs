//! The gate's check of an offering's change against its project's workflow stages, on a world
//! and the stage check part with a fake source that counts its reads.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use temet_work::briefs::StageSource;
use temet_work::stagecheck::StageChecks;
use temet_work_core::host::Outcome;
use temet_work_core::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, OfferingId, ProjectId};
use temet_work_core::model::{FolderKind, Role};
use temet_work_core::offering::{Change, Gate, Offering, OfferingState};
use temet_work_core::stagetext::{Files, StageText};
use temet_work_core::variants::{Do, Piece, Place};
use temet_work_core::{Effect, Event, Part, World};

const FLOW: &str = r#"
[[stage]]
name = "plan"
brief = "Write the plan."

[[stage]]
name = "plan-review"
reviewers = ["plan-architect"]
brief = "Plan review decides the plan against the issue."

[[stage]]
name = "implement"
checkout = "worktree"
brief = "Follow the plan."

[[stage]]
name = "review"
reviewers = ["code-reviewer"]
arbiter = "arbiter"
brief = "Judge the pull request."
"#;

const CODE_REVIEWER: &str =
    "---\nname: code-reviewer\n---\nJudge the pull request against the done-when and the plan.\n";

#[derive(Default)]
struct Fake {
    files: AtomicUsize,
    built: AtomicUsize,
    unreadable: Option<&'static str>,
}

impl StageSource for Fake {
    fn files(&self, folder: &str) -> Result<Files, String> {
        self.files.fetch_add(1, Ordering::SeqCst);
        assert_eq!(folder, "/srv/ankh");
        let work = [
            (".temet/flow.toml", FLOW),
            (
                ".claude/agents/plan-architect.md",
                "---\nname: a\n---\nCheck the fit.\n",
            ),
            (".claude/agents/code-reviewer.md", CODE_REVIEWER),
            (
                ".claude/agents/arbiter.md",
                "---\nname: arbiter\n---\nRule PASS or FIX.\n",
            ),
            ("AGENTS.md", "Rust code has no comments.\n"),
        ];
        Ok(Files {
            config: Vec::new(),
            work: work
                .iter()
                .map(|(p, t)| ((*p).into(), (*t).into()))
                .collect(),
        })
    }

    fn built(&self, _: &str, _: &str, _: &str, stage: &str) -> Result<Vec<StageText>, String> {
        self.built.fetch_add(1, Ordering::SeqCst);
        if self.unreadable == Some(stage) {
            return Err("temet prompt did not start".into());
        }
        Ok(Vec::new())
    }
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn world(change: Change) -> World {
    let mut w = World::replay(&[
        Event::ProjectAdded {
            project: ankh(),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: Some("city/ankh".into()),
        },
        Event::FolderAdded {
            folder: FolderId::new("ankh/main"),
            project: ankh(),
            machine: MachineId::new(temet_work_core::world::LOCAL),
            path: "/srv/ankh".into(),
            kind: FolderKind::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "1"),
            title: "The rota".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    ])
    .0;
    w.takes_stage_checks = true;
    w.apply(&Event::Offered {
        offering: Box::new(Offering {
            id: OfferingId(1),
            group: GroupId::new("watch"),
            analyst: AgentId::new("analyst-1"),
            project: ankh(),
            role: Role::Reviewer,
            stage: "review".into(),
            score_group: "review|none|clacks/opus/high".into(),
            measure: "eval_main_score".into(),
            pattern: "reviews reopen the plan".into(),
            change,
            expects_fix: Vec::new(),
            expects_break: Vec::new(),
            offered_ms: 0,
            state: OfferingState::Checking,
            replays: Vec::new(),
            working: None,
            working_cases: Vec::new(),
            holdout: None,
            steps: Vec::new(),
            experiment: None,
            filed: None,
            lesson: None,
            why: None,
        }),
    });
    w
}

fn add(text: &str) -> Change {
    Change::Pieces {
        pieces: vec![Piece {
            place: Place::Work,
            path: ".claude/agents/code-reviewer.md".into(),
            action: Do::Add,
            text: Some(text.into()),
        }],
    }
}

/// `rounds` rounds of the gate with the stage check part over `source`; the offering after.
fn rounds(change: Change, source: Arc<Fake>, rounds: u64) -> Offering {
    let mut w = world(change);
    let mut part = StageChecks::new(source);
    for round in 0..rounds {
        let mut pending: Vec<Event> = temet_work_core::offering::offering_events(&w, round, 7);
        while let Some(event) = pending.pop() {
            for effect in w.apply(&event) {
                if let Effect::CheckStages { .. } = effect {
                    let Outcome::Later { work, .. } = part.carry_out(&effect, &w, round) else {
                        panic!("the check is blocking work");
                    };
                    let temet_work_core::work::Work::Blocking(call) = work else {
                        panic!("the check is blocking work");
                    };
                    let Outcome::Done { events, .. } = part.settled(call.run(), &w, round) else {
                        panic!("the check settles");
                    };
                    pending.extend(events);
                }
            }
        }
    }
    w.offerings[&OfferingId(1)].clone()
}

#[test]
fn the_gate_checks_an_offerings_stages_once_and_a_finding_loses_at_checks() {
    let conflict =
        add("A plan that departs from the issue is a block, even when the plan sanctions it.");
    let source = Arc::new(Fake::default());
    let lost = rounds(conflict, source.clone(), 20);
    assert_eq!(lost.state, OfferingState::Lost { at: Gate::Checks });
    assert_eq!(lost.steps.len(), 1, "{:?}", lost.steps);
    let why = &lost.steps[0].why;
    assert!(
        why.contains(".claude/agents/code-reviewer.md:")
            && why.contains(".temet/flow.toml stage plan-review:"),
        "{why}"
    );
    assert_eq!(source.files.load(Ordering::SeqCst), 1);
    assert_eq!(source.built.load(Ordering::SeqCst), 4);

    let source = Arc::new(Fake::default());
    let clean = rounds(add("Name the point's number."), source.clone(), 20);
    assert_eq!(clean.steps[0].gate, Gate::Checks);
    assert!(clean.steps[0].went_on, "{:?}", clean.steps);
    assert_eq!(clean.state, OfferingState::Lost { at: Gate::Working });
    assert_eq!(source.built.load(Ordering::SeqCst), 4);

    let source = Arc::new(Fake {
        unreadable: Some("review"),
        ..Fake::default()
    });
    let unread = rounds(add("Name the point's number."), source, 20);
    assert!(unread.steps[0].went_on);
    assert!(
        unread.steps[0].why.contains("not read: review: "),
        "{:?}",
        unread.steps
    );
    assert_eq!(unread.state, OfferingState::Lost { at: Gate::Working });
}
