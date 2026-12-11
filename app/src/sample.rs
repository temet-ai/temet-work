//! Sample data for the window's `--sample` mode, the tests and the screenshot tool: made-up
//! Discworld names, as a daemon view the window maps through `view_map`. [`running`] starts the
//! data's agents on `assets/sample-view.json`, the stopped daemon's view.

use gpui::SharedString;
use temet_work_core::ids::{AgentId, GroupId, IssueId, MachineId};
use temet_work_core::machine::{MachineAgent, MachineGroup, MachineProject, MachineView};
use temet_work_core::model::{IssueStep, IssueWorkflow, Role, Stage as CoreStage};
use temet_work_core::runs::{Run, RunEnd, RunVerdict, StageRuns};
use temet_work_core::view::{StageWord, StateWord};
use temet_work_core::{Command, Reply, View};

use crate::pages::project::ProjectView;
use crate::view_map;

/// The sample view, edited by hand.
const SAMPLE_VIEW: &str = include_str!("../assets/sample-view.json");

/// The sample's clock: 28 Nov 2026 13:30 UTC, in milliseconds since 1970. Each issue changed the data's "6 min ago" before it.
pub const NOW_MS: u64 = 1_795_872_600_000;

/// The stopped daemon's view: no agent runs.
pub fn view() -> View {
    let mut view: View = serde_json::from_str(SAMPLE_VIEW).expect("the sample view parses");
    view.machine = Box::new(machine());
    view
}

/// What the sample's machine file lists: three projects, two groups and three agents, one of
/// which no group uses.
pub fn machine() -> MachineView {
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    MachineView {
        projects: vec![
            MachineProject {
                id: "clacks".into(),
                authors: "3".into(),
                path: "/home/vimes/src/clacks".into(),
                groups: words(&["grand-trunk"]),
            },
            MachineProject {
                id: "ankh".into(),
                authors: "main".into(),
                path: "/home/vimes/src/ankh".into(),
                groups: words(&["grand-trunk", "night-watch"]),
            },
            MachineProject {
                id: "quirm".into(),
                authors: String::new(),
                path: String::new(),
                groups: Vec::new(),
            },
        ],
        groups: vec![
            MachineGroup {
                id: "grand-trunk".into(),
                name: "grand-trunk".into(),
                projects: words(&["clacks", "ankh"]),
                milestones: words(&["0.4", "0.5"]),
                does: words(&["refine", "author", "review"]),
                agent: "steady".into(),
            },
            MachineGroup {
                id: "night-watch".into(),
                name: "Night Watch".into(),
                projects: words(&["ankh"]),
                milestones: Vec::new(),
                does: words(&["review", "arbitrate", "investigate"]),
                agent: "deep".into(),
            },
        ],
        agents: vec![
            MachineAgent {
                id: "steady".into(),
                runtime: "claude".into(),
                model: "sonnet".into(),
                effort: Some("medium".into()),
                escalate_to: Some("deep".into()),
                used_by: words(&["grand-trunk"]),
            },
            MachineAgent {
                id: "deep".into(),
                runtime: "claude".into(),
                model: "opus".into(),
                effort: Some("high".into()),
                escalate_to: None,
                used_by: words(&["night-watch"]),
            },
            MachineAgent {
                id: "quick".into(),
                runtime: "codex".into(),
                model: "gpt-5".into(),
                effort: None,
                escalate_to: None,
                used_by: Vec::new(),
            },
        ],
    }
}

/// The agents the data runs while the daemon runs: id, issue, model, state, and what each is
/// doing as the daemon says it.
const RUNNING: [(&str, &str, &str, StateWord, &str); 7] = [
    (
        "author-71",
        "clacks#212",
        "opus",
        StateWord::Working,
        "fixing round 1",
    ),
    (
        "investigator-6",
        "clacks#212",
        "sonnet",
        StateWord::Working,
        "reading the Quirm logs",
    ),
    ("author-69", "clacks#215", "opus", StateWord::Working, ""),
    (
        "reviewer-74",
        "clacks#201",
        "opus",
        StateWord::Working,
        "round 2",
    ),
    ("reviewer-75", "clacks#203", "sonnet", StateWord::Idle, ""),
    ("refiner-82", "clacks#224", "opus", StateWord::Working, ""),
    (
        "refiner-83",
        "clacks#226",
        "sonnet",
        StateWord::Blocked,
        "the issue names no tower",
    ),
];

/// The daemon's problems while it runs, as the data has them.
const PROBLEMS: [(&str, &str); 2] = [
    (
        "tracker",
        "GitHub answered 502 three times; the next read is in 2 min",
    ),
    (
        "start reviewer on clacks#203",
        "the runner could not open a terminal: no free slot on local; it tries again when one frees",
    ),
];

/// `view` with the daemon running: the data's seven agents at work, the two new issues their
/// refiners took now refining in the group, changed just now, and the daemon's problems.
pub fn running(mut view: View) -> View {
    let group = view
        .groups
        .first()
        .map_or_else(|| GroupId::new("grand-trunk"), |g| g.id.clone());
    for (id, issue, model, state, doing) in RUNNING {
        let Some(agent) = view.agents.iter_mut().find(|a| a.id.0 == id) else {
            continue;
        };
        agent.issue = Some(issue.to_string());
        agent.model = Some(model.to_string());
        agent.state = state;
        agent.state_text = doing.to_string();
        if let Some(i) = view.issues.iter_mut().find(|i| i.id == issue) {
            let agent = AgentId::new(id);
            if !i.agents.contains(&agent) {
                i.agents.push(agent);
            }
            if id.starts_with("refiner") && i.stage == StageWord::New {
                i.stage = StageWord::Refining;
                i.stage_text = "refining".into();
                i.group = Some(group.clone());
                i.updated_ms = Some(NOW_MS);
            }
        }
    }
    view.problems = PROBLEMS
        .iter()
        .map(|(name, text)| (name.to_string(), text.to_string()))
        .collect();
    view
}

/// The page's view of the stopped daemon's sample.
pub fn project_view() -> ProjectView {
    view_map::project_view(&view(), None, NOW_MS).expect("the sample has a project")
}

/// The page's view of the sample with the daemon running.
pub fn running_view() -> ProjectView {
    view_map::project_view(&running(view()), None, NOW_MS).expect("the sample has a project")
}

/// The issue open in the pane when the window opens, as the radar page opens it.
pub fn selected() -> Option<SharedString> {
    Some("clacks#212".into())
}

/// The Stages card's sample, edited by hand.
const STAGES_VIEW: &str = include_str!("../assets/stages-view.json");

/// The Stages card's sample: two issues of ankh-morpork/watch, one the loop worked from refining
/// to its merge, the other with a kept workflow in its review stage's second round.
pub fn stages_view() -> View {
    let mut view: View = serde_json::from_str(STAGES_VIEW).expect("the stages sample parses");
    for issue in &mut view.issues {
        issue.offers = vec![
            temet_work_core::role_choice::Offer {
                runtime: "claude".into(),
                models: vec!["sonnet".into(), "opus".into()],
                efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
            },
            temet_work_core::role_choice::Offer {
                runtime: "codex".into(),
                models: vec!["gpt-5".into()],
                efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
            },
        ];
        issue.choices = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
            .into_iter()
            .map(|role| temet_work_core::role_choice::RoleChoice {
                role,
                runtime: Some("claude".into()),
                model: Some("sonnet".into()),
                effort: Some("high".into()),
                brief: None,
                set: ["runtime", "model", "effort", "brief"]
                    .into_iter()
                    .map(|k| {
                        (
                            k.into(),
                            temet_work_core::role_choice::SetBy {
                                source: "agent vimes of group watch".into(),
                                expect: String::new(),
                            },
                        )
                    })
                    .collect(),
            })
            .collect();
    }
    view
}

/// The page's view of the Stages card's sample.
pub fn stages_project_view() -> ProjectView {
    view_map::project_view(&stages_view(), None, NOW_MS).expect("the sample has a project")
}

/// The sample's day at `hour`:`minute` UTC, in milliseconds since 1970.
fn at(hour: u64, minute: u64) -> u64 {
    NOW_MS - 13 * 3_600_000 - 30 * 60_000 + (hour * 60 + minute) * 60_000
}

/// What the daemon answers the Stages card's reads on its sample: the kept workflow and its steps,
/// the loop's runs, and the notes of a stage; a refusal for anything else.
pub fn stages_answer(command: &Command) -> Result<Reply, String> {
    let watch = |key: &str| IssueId::new("watch", key);
    match command {
        Command::Workflow { issue: Some(i), .. } => Ok(Reply::Workflow {
            workflows: (*i == watch("14"))
                .then(stages_workflow)
                .into_iter()
                .collect(),
        }),
        Command::Steps { issue: Some(i), .. } if *i == watch("14") => Ok(Reply::Steps {
            steps: stages_steps(),
        }),
        Command::Runs { issue } if *issue == watch("12") => Ok(Reply::Runs {
            issue: issue.clone(),
            stages: stages_runs(),
        }),
        Command::Text { project, key } => Ok(Reply::Text {
            project: project.clone(),
            key: key.clone(),
            version: 1,
            at_ms: NOW_MS,
            text: Some("Check the night watch rota against each shift.".into()),
        }),
        Command::Notes { stage, .. } => Ok(Reply::Done {
            text: format!("the notes of {}", stage.as_deref().unwrap_or("the issue")),
        }),
        other => Err(format!("the sample has no answer to {}", other.name())),
    }
}

/// The sample's kept workflow: plan, plan-review, implement, review and merge, running by itself.
pub fn stages_workflow() -> IssueWorkflow {
    let stages = ["plan", "plan-review", "implement", "review", "merge"]
        .map(|key| {
            let mut stage = serde_json::json!({ "key": key, "program": "claude", "runtimes": ["claude", "codex"], "model": "sonnet", "effort": "high", "brief": "Check the night watch rota against each shift. Keep Nobby and Colon on different patrols.", "kept": { "extension": true } });
            if key.contains("review") {
                stage["reviewers"] = serde_json::json!(["angua", "vimes"]);
                stage["rounds"] = serde_json::json!(3);
                stage["on_revise"] = serde_json::json!("implement");
                stage["waits_for"] = serde_json::json!("implement");
            } else { stage["agent"] = serde_json::json!("carrot"); }
            stage
        })
        .to_vec();
    IssueWorkflow {
        issue: IssueId::new("watch", "14"),
        stages: Some(stages),
        planned: true,
        runs: true,
        until: None,
        at_ms: at(9, 55),
    }
}

/// The kept workflow's steps: each stage once, the review sending the work back once, and its
/// second round under way.
pub fn stages_steps() -> Vec<IssueStep> {
    let step = |n: u32, stage: &str, agent: &str, run: (&str, &str), from: u64, to: Option<u64>| {
        let seat = stage.contains("review").then_some("reviewer-1");
        serde_json::from_value(serde_json::json!({
            "issue": { "project": "watch", "key": "14" },
            "step": n,
            "stage": stage,
            "seat": seat,
            "kind": "session",
            "machine": "pseudopolis",
            "started_ms": from,
            "ended_ms": to,
            "until_ms": null,
            "result": to.map(|_| serde_json::json!({ "note": format!("n-14-{n}") })),
            "version": 1,
            "was": null,
            "body": {},
            "runtime": run.0,
            "model": run.1,
            "effort": "high",
            "agent": agent,
            "brief": temet_work_core::records::text_key("Check the night watch rota against each shift."),
        }))
        .expect("a step")
    };
    let claude = ("claude", "opus");
    let codex = ("codex", "gpt-5");
    vec![
        step(1, "plan", "vimes", claude, at(10, 0), Some(at(10, 12))),
        step(
            2,
            "plan-review",
            "angua",
            codex,
            at(10, 13),
            Some(at(10, 20)),
        ),
        step(
            3,
            "implement",
            "carrot",
            claude,
            at(10, 21),
            Some(at(11, 5)),
        ),
        step(4, "review", "angua", codex, at(11, 6), Some(at(11, 20))),
        step(
            5,
            "implement",
            "carrot",
            claude,
            at(11, 21),
            Some(at(12, 30)),
        ),
        step(6, "review", "angua", codex, at(13, 26), None),
    ]
}

/// The loop's runs: refined by vimes, worked by carrot, reviewed by angua with REVISE in round 1
/// and PASS in round 2, fixed between them, and merged.
pub fn stages_runs() -> Vec<StageRuns> {
    let run =
        |agent: &str, role: Role, runtime: &str, model: &str, round: u8, span: (u64, u64)| Run {
            agent: Some(AgentId::new(agent)),
            role: Some(role),
            machine: Some(MachineId::new("pseudopolis")),
            runtime: Some(runtime.into()),
            model: Some(model.into()),
            effort: Some("high".into()),
            started_ms: span.0,
            ended_ms: Some(span.1),
            round,
            end: RunEnd::Finished,
            verdict: None,
        };
    let reviewed = |round: u8, span: (u64, u64), verdict: RunVerdict| Run {
        verdict: Some(verdict),
        ..run("angua", Role::Reviewer, "codex", "gpt-5", round, span)
    };
    let merged = Run {
        agent: None,
        role: None,
        machine: None,
        runtime: None,
        model: None,
        effort: None,
        ..run("", Role::Author, "", "", 0, (at(10, 21), at(10, 22)))
    };
    vec![
        StageRuns {
            stage: CoreStage::Refining,
            runs: vec![run(
                "vimes",
                Role::Refiner,
                "claude",
                "sonnet",
                0,
                (at(8, 30), at(8, 42)),
            )],
        },
        StageRuns {
            stage: CoreStage::Working,
            runs: vec![run(
                "carrot",
                Role::Author,
                "claude",
                "opus",
                0,
                (at(9, 0), at(9, 40)),
            )],
        },
        StageRuns {
            stage: CoreStage::Fixing { round: 1 },
            runs: vec![run(
                "carrot",
                Role::Author,
                "claude",
                "opus",
                1,
                (at(9, 56), at(10, 10)),
            )],
        },
        StageRuns {
            stage: CoreStage::InReview { round: 2 },
            runs: vec![
                reviewed(1, (at(9, 42), at(9, 55)), RunVerdict::Revise),
                reviewed(2, (at(10, 12), at(10, 20)), RunVerdict::Approve),
            ],
        },
        StageRuns {
            stage: CoreStage::Merging,
            runs: vec![merged],
        },
    ]
}

/// The issue pane's working, blocked and ended sessions.
pub fn agents_project_view() -> ProjectView {
    let mut view = stages_view();
    view.agents = [
        ("vimes", "working", "author"),
        ("angua", "blocked", "reviewer"),
        ("carrot", "ended", "refiner"),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, (id, state, role))| {
        serde_json::from_value(serde_json::json!({
            "id": id, "group": "watch", "role": role, "issue": "watch#14",
            "machine": "pseudopolis", "folder": null, "state": state, "state_text": state,
            "started": n + 1, "started_ms": NOW_MS - (n as u64 + 1) * 60_000,
            "runtime": "claude", "model": "sonnet", "effort": "high"
        }))
        .expect("sample agent")
    })
    .collect();
    for d in &mut view.decisions {
        d.by = temet_work_core::ids::AgentId::new("vimes");
    }
    view_map::project_view(&view, None, NOW_MS).expect("the sample has a project")
}

pub const AGENT_SCREEN: &str = "Night Watch · pseudopolis\n\n  Checking the rota for Hogswatch\n  ✓ Day watch        8 shifts\n  ✓ Night watch     12 shifts\n\n  cargo nextest run -p watch\n  PASS  watch::rota::covers_each_shift\n\n> ";
