//! The five cases of #271, each set up from its two files, given as text: the
//! machine file and each project's `.temet-work/config.toml`.
//!
//! 1. temet-work itself: Rust, GitHub issues and CI, no setup; a merged change
//!    is done.
//! 2. A Python project with its own CI and `setup = "uv sync"`: the setup runs
//!    in each worktree before its author, and nothing runs after a merge.
//! 3. A project worked in its main folder.
//! 4. A group that only refines and plans, and a group that only researches.
//! 5. Agents on claude, codex, gemini and opencode with OpenRouter, each with
//!    its model, and its effort where the runtime takes one.

#![cfg(all(
    feature = "harness-claude",
    feature = "harness-codex",
    feature = "harness-gemini",
    feature = "harness-opencode",
    feature = "runner"
))]

use std::collections::BTreeMap;

use temet_work::config::Config;
use temet_work_core::files;
use temet_work_core::ids::{AgentId, GroupId, IssueId, MilestoneId, ProjectId};
use temet_work_core::model::{AgentState, Check, FolderKind, Plan, Role, Stage};
use temet_work_core::{Effect, Event, Outcome, Part, Verdict, World};

/// The world a machine file and its projects' own files give, in a build with
/// every runtime: what the daemon holds once it has read them all.
/// A project's own file: its id, its text, and each brief file's path and text.
type OwnFile<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

fn world(machine: &str, projects: &[OwnFile]) -> World {
    let mut w = World {
        catalog: temet_work_core::host::catalog(&temet_work::parts()),
        worktrees: Some("/srv/worktrees".into()),
        ..World::default()
    };
    let config = Config::parse(machine).expect("the machine file reads");
    config.check_build(&w).expect("this build runs it");
    for e in config.events(&w) {
        w.apply(&e);
    }
    for (project, text, briefs) in projects {
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new(*project),
            commit: "5e1f00d5e1f00d".into(),
            text: Some((*text).to_string()),
            briefs: briefs
                .iter()
                .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
                .collect(),
        });
        assert!(
            w.project_file_problems().is_empty(),
            "{project}'s own file reads"
        );
    }
    w
}

/// A run of one issue through the loop, recording the role of every agent it
/// starts and every effect after the merge.
struct Run {
    w: World,
    issue: IssueId,
    started: Vec<Role>,
    effects: Vec<Effect>,
    agents: usize,
}

impl Run {
    fn new(w: World, project: &str, milestone: Option<&str>) -> Self {
        let mut run = Self {
            w,
            issue: IssueId::new(project, "12"),
            started: Vec::new(),
            effects: Vec::new(),
            agents: 0,
        };
        run.apply(Event::IssueSynced {
            issue: run.issue.clone(),
            title: "Mend the clock".into(),
            milestone: milestone.map(MilestoneId::new),
            depends_on: vec![],
            order: 1,
            closed: false,
        });
        run
    }

    /// Applies `e` and starts, as the runner would, each agent its effects ask
    /// for, recording its role.
    fn apply(&mut self, e: Event) {
        let effects = self.w.apply(&e);
        for effect in effects {
            let start = match &effect {
                Effect::StartAgent {
                    group, role, issue, ..
                } => Some((group.clone(), *role, Some(issue.clone()))),
                Effect::StartReview { issue, .. }
                    if self.w.running(issue, Role::Reviewer).is_none() =>
                {
                    let i = &self.w.issues[issue];
                    let group = self
                        .w
                        .stage_group(i, temet_work_core::model::Step::Review)
                        .expect("a group reviews it");
                    Some((group, Role::Reviewer, Some(issue.clone())))
                }
                Effect::Investigate { group } => Some((group.clone(), Role::Investigator, None)),
                _ => None,
            };
            if let Some((group, role, issue)) = start {
                self.agents += 1;
                self.started.push(role);
                let folder = issue
                    .as_ref()
                    .and_then(|i| self.w.issues.get(i))
                    .filter(|_| role == Role::Author)
                    .and_then(|i| i.folder.clone());
                let agent = AgentId::new(format!("{}-{}", role.name(), self.agents));
                self.apply(Event::AgentStarted {
                    effort: None,
                    brief: None,
                    base: None,
                    issue_text: None,
                    agent: agent.clone(),
                    group,
                    role,
                    issue,
                    machine: temet_work_core::ids::MachineId::new("local"),
                    folder,
                    secret_digest: None,
                    runtime: None,
                    model: None,
                    session_id: None,
                });
                self.apply(Event::AgentChanged {
                    agent,
                    state: AgentState::Working {
                        doing: String::new(),
                    },
                    lost: false,
                });
            } else {
                self.effects.push(effect);
            }
        }
    }

    /// The preparations asked for since the last look, which a test answers.
    fn prepares(&mut self) -> Vec<Effect> {
        let (prepares, rest) = std::mem::take(&mut self.effects)
            .into_iter()
            .partition(|e| matches!(e, Effect::Prepare { .. }));
        self.effects = rest;
        prepares
    }

    fn stage(&self) -> Stage {
        self.w.issues[&self.issue].stage
    }

    /// From new to merged: the refiner's plan, the prepared folders, the
    /// author's pull request, an approving review, passing checks and the merge.
    /// Returns the effects after the merge.
    fn run_to_merged(&mut self, project: &str) -> Vec<Effect> {
        assert_eq!(self.stage(), Stage::Refining);
        self.apply(Event::PlanWritten {
            issue: self.issue.clone(),
            plan: Plan {
                checks: vec![Check::new("the clock strikes twelve", "the bell test")],
                ..Plan::default()
            },
        });
        assert_eq!(self.stage(), Stage::Working);
        for p in self.prepares() {
            let Effect::Prepare { folder, issue } = p else {
                unreachable!()
            };
            self.apply(Event::FolderPrepared {
                commit: None,
                folder,
                issue,
            });
        }
        assert!(self.started.contains(&Role::Author), "{:?}", self.started);
        self.apply(Event::PullRequestReady {
            issue: self.issue.clone(),
            pull: None,
            pulls: BTreeMap::from([(ProjectId::new(project), "7".to_string())]),
            replies: vec![],
            tests: None,
        });
        // CI passes, which starts the reviewer.
        self.apply(Event::ChecksFinished {
            issue: self.issue.clone(),
            passed: true,
            failing: vec![],
        });
        self.apply(Event::Told {
            issue: self.issue.clone(),
            upto: 0,
        });
        self.apply(Event::ReviewFinished {
            issue: self.issue.clone(),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        });
        assert_eq!(self.stage(), Stage::Merging);
        self.effects.clear();
        self.apply(Event::Merged {
            issue: self.issue.clone(),
            repo: Some(ProjectId::new(project)),
        });
        assert_eq!(self.stage(), Stage::Done);
        std::mem::take(&mut self.effects)
            .into_iter()
            .filter(|e| !matches!(e, Effect::StopAgent { .. }))
            .collect()
    }
}

fn read(path: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn case_1_temet_work_itself_runs_from_its_own_files_and_a_merged_change_is_done() {
    let machine = r#"
[[project]]
id = "temet-work"
repo = "github:temet-ai/temet-work"
path = "/home/vimes/src/temet-work"
authors = 4

[[agent]]
id = "sonnet"
runtime = "claude"
model = "sonnet"
effort = "medium"

[[agent]]
id = "opus"
runtime = "claude"
model = "opus"
effort = "high"

[[group]]
id = "core"
projects = ["temet-work"]
milestones = ["Next"]
does = ["refine", "author", "review", "arbitrate"]
refining_at_once = 5
agent = "sonnet"
agents = { refiner = "opus", reviewer = "opus", arbiter = "opus" }
"#;
    let own = read(".temet-work/config.toml");
    let parsed = files::parse_project(&own).expect("reads");
    let briefs: Vec<(String, String)> = parsed
        .briefs
        .values()
        .map(|p| (p.clone(), read(p)))
        .collect();
    let briefs: Vec<(&str, &str)> = briefs
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let w = world(machine, &[("temet-work", &own, &briefs)]);
    let p = &w.projects[&ProjectId::new("temet-work")];
    assert_eq!(
        (p.tracker.as_str(), p.code_host.as_str()),
        ("github", "github")
    );
    let issue = IssueId::new("temet-work", "12");
    assert!(
        w.setting_flag(&issue, None, "ci"),
        "its own CI gates the merge"
    );
    assert_eq!(
        w.setting_text(&issue, None, "merge").as_deref(),
        Some("squash")
    );
    assert_eq!(
        w.text_at(
            &temet_work_core::settings::Scope::Project(ProjectId::new("temet-work")),
            None,
            "setup"
        ),
        None
    );
    let mut run = Run::new(w, "temet-work", Some("Next"));
    let after = run.run_to_merged("temet-work");
    assert_eq!(
        run.started,
        [Role::Refiner, Role::Author, Role::Reviewer],
        "one group does every stage it names"
    );
    // A merged change is done: the close and the folder let go, nothing run.
    assert!(
        after
            .iter()
            .all(|e| matches!(e, Effect::Close { .. } | Effect::ReleaseFolder { .. })),
        "{after:?}"
    );
    assert!(after.iter().any(|e| matches!(e, Effect::Close { .. })));
}

const LEDGER: &str = r#"
[[project]]
id = "ledger"
repo = "github:ankh-morpork/ledger"
path = "/home/vimes/src/ledger"
authors = 2

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[group]]
id = "books"
projects = ["ledger"]
does = ["refine", "author", "review", "arbitrate"]
agent = "deep"
"#;

const LEDGER_FILE: &str = r#"
[checks]
ci = true

[checkout]
setup = "uv sync"

[merge]
how = "squash"
"#;

#[test]
fn case_2_a_python_project_sets_up_each_worktree_before_its_author_and_runs_nothing_after_a_merge()
{
    let w = world(LEDGER, &[("ledger", LEDGER_FILE, &[])]);
    let mut run = Run::new(w, "ledger", None);
    run.apply(Event::PlanWritten {
        issue: run.issue.clone(),
        plan: Plan {
            checks: vec![Check::new("the sums add up", "the ledger test")],
            ..Plan::default()
        },
    });
    // The worktree is prepared first, and no author starts before it is.
    let prepares = run.prepares();
    assert_eq!(prepares.len(), 1, "{prepares:?}");
    assert!(!run.started.contains(&Role::Author));
    // The runner part prepares it with git and then the project's setup, in
    // the worktree, before it reports it prepared.
    let fake = runner::fake::FakeRunner::named("herdr").prints("-c", "done\n");
    let mut part = runner::Runners::default();
    part.add(Box::new(fake.clone()));
    let outcome = temet_work_core::host::carry_out_here(&mut part, &prepares[0], &run.w, 0);
    assert!(
        matches!(&outcome, Outcome::Done { events, .. }
            if matches!(events.as_slice(), [Event::FolderPrepared { .. }])),
        "{outcome:?}"
    );
    let sent: Vec<Vec<String>> = fake
        .calls()
        .lock()
        .expect("lock")
        .iter()
        .filter_map(|c| match c {
            runner::fake::Call::Exec { program, .. } => Some(program.argv.clone()),
            _ => None,
        })
        .collect();
    let [git, setup] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert!(git[2].contains("worktree add --detach"), "{git:?}");
    assert_eq!(setup[4..], ["/srv/worktrees/ledger/1", "uv sync"]);
    // The setup the project file names is what runs in the worktree.
    let Effect::Prepare { folder, issue } = prepares[0].clone() else {
        unreachable!()
    };
    let f = &run.w.folders[&folder];
    assert!(
        matches!(&f.kind, FolderKind::Worktree { checkout } if checkout == "/home/vimes/src/ledger")
    );
    assert_eq!(f.path, "/srv/worktrees/ledger/1");
    assert_eq!(
        run.w
            .text_at(
                &temet_work_core::settings::Scope::Project(ProjectId::new("ledger")),
                None,
                "setup"
            )
            .as_deref(),
        Some("uv sync")
    );
    run.apply(Event::FolderPrepared {
        commit: None,
        folder,
        issue,
    });
    assert!(
        run.started.contains(&Role::Author),
        "the author starts once it is set up"
    );
    // On to the merge, after which nothing runs.
    let mut rest = Run {
        w: run.w.clone(),
        issue: run.issue.clone(),
        started: run.started.clone(),
        effects: Vec::new(),
        agents: run.agents,
    };
    rest.apply(Event::PullRequestReady {
        issue: rest.issue.clone(),
        pull: None,
        pulls: BTreeMap::from([(ProjectId::new("ledger"), "7".to_string())]),
        replies: vec![],
        tests: None,
    });
    rest.apply(Event::ChecksFinished {
        issue: rest.issue.clone(),
        passed: true,
        failing: vec![],
    });
    rest.apply(Event::Told {
        issue: rest.issue.clone(),
        upto: 0,
    });
    rest.apply(Event::ReviewFinished {
        issue: rest.issue.clone(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    rest.effects.clear();
    rest.apply(Event::Merged {
        issue: rest.issue.clone(),
        repo: None,
    });
    assert_eq!(rest.stage(), Stage::Done);
    assert!(
        rest.effects.iter().all(|e| matches!(
            e,
            Effect::Close { .. } | Effect::ReleaseFolder { .. } | Effect::StopAgent { .. }
        )),
        "{:?}",
        rest.effects
    );
}

#[test]
fn case_3_a_project_worked_in_its_main_folder_switches_back_after_its_merge() {
    let machine = LEDGER.replace("authors = 2", "authors = \"main\"");
    let w = world(&machine, &[("ledger", LEDGER_FILE, &[])]);
    let mut run = Run::new(w, "ledger", None);
    let after = run.run_to_merged("ledger");
    let main = &run.w.folders[&temet_work_core::ids::FolderId::new("ledger/main")];
    assert_eq!(main.kind, FolderKind::Main);
    assert_eq!(main.path, "/home/vimes/src/ledger");
    // Its author still runs: the branch is not switched under it.
    assert!(
        after
            .iter()
            .all(|e| matches!(e, Effect::Close { .. } | Effect::ReleaseFolder { .. })),
        "{after:?}"
    );
    // Once its end is reported, the switch back is the only command.
    let author = run
        .w
        .agents
        .values()
        .find(|a| a.role == Role::Author)
        .map(|a| a.id.clone())
        .expect("an author");
    run.apply(Event::AgentChanged {
        agent: author,
        state: AgentState::Ended,
        lost: false,
    });
    assert_eq!(
        std::mem::take(&mut run.effects),
        [Effect::SwitchBack {
            machine: temet_work_core::ids::MachineId::new("local"),
            path: "/home/vimes/src/ledger".into()
        }]
    );
}

#[test]
fn case_4_a_refine_only_group_plans_and_a_research_only_group_investigates() {
    let machine = r#"
[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"
authors = 2

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[agent]]
id = "wide"
runtime = "opencode"
model = "openrouter/google/gemini-2.5-pro"
effort = "high"

[[group]]
id = "planning"
projects = ["rota"]
milestones = ["Next"]
does = ["refine"]
refining_at_once = 3
agent = "deep"

[[group]]
id = "research"
projects = ["rota"]
milestones = ["Next"]
does = ["investigate"]
queue_low = 3
agent = "wide"
"#;
    let w = world(machine, &[("rota", "[checks]\nci = true\n", &[])]);
    // The research group finds the queue short and starts an investigator.
    let events = w.investigation_events(0, true);
    assert!(
        events.iter().all(
            |e| matches!(e, Event::InvestigationStarted { group, .. } if group.0 == "research")
        ),
        "{events:?}"
    );
    assert_eq!(events.len(), 1);
    let mut run = Run::new(w, "rota", Some("Next"));
    for e in events {
        run.apply(e);
    }
    run.apply(Event::PlanWritten {
        issue: run.issue.clone(),
        plan: Plan {
            checks: vec![Check::new("the rota prints", "the rota test")],
            ..Plan::default()
        },
    });
    // The refine-only group started a refiner, the research group an
    // investigator, and the planned issue waits: no group authors it.
    assert_eq!(run.started, [Role::Refiner, Role::Investigator]);
    assert_eq!(run.stage(), Stage::Ready);
    let i = &run.w.issues[&run.issue];
    assert_eq!(
        run.w.waits(i).as_deref(),
        Some("no group authors rota's Next issues")
    );
    assert!(run.w.missing().start.iter().all(|e| !matches!(
        e,
        Effect::StartAgent {
            role: Role::Author,
            ..
        }
    )));
}

#[test]
fn case_5_agents_on_four_runtimes_each_start_with_their_model_and_effort() {
    let machine = r#"
[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"
authors = 2

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[agent]]
id = "coder"
runtime = "codex"
model = "gpt-5-codex"
effort = "medium"

[[agent]]
id = "gem"
runtime = "gemini"
model = "gemini-2.5-pro"

[[agent]]
id = "wide"
runtime = "opencode"
model = "openrouter/google/gemini-2.5-pro"
effort = "high"

[[group]]
id = "build"
projects = ["rota"]
does = ["refine", "author", "review", "arbitrate"]
agents = { refiner = "deep", author = "coder", reviewer = "gem", arbiter = "wide" }
"#;
    let w = world(machine, &[("rota", "[checks]\nci = true\n", &[])]);
    let mut run = Run::new(w, "rota", None);
    let mut harness = temet_work::parts()
        .into_iter()
        .find(|p| p.id() == "harness")
        .expect("the harness part");
    let group = GroupId::new("build");
    let argv = |w: &World, harness: &mut Box<dyn Part>, role: Role| {
        let effect = Effect::StartAgent {
            group: group.clone(),
            role,
            issue: IssueId::new("rota", "12"),
            folder: None,
        };
        let Outcome::Done { effects, .. } = harness.carry_out(&effect, w, 0) else {
            panic!("{role:?} was not started");
        };
        let Some(Effect::Run {
            program, runtime, ..
        }) = effects.into_iter().next()
        else {
            panic!("no program for {role:?}");
        };
        (runtime, program.argv.join(" "))
    };
    let (runtime, refiner) = argv(&run.w, &mut harness, Role::Refiner);
    assert_eq!(runtime, "claude");
    assert!(
        refiner.contains("--model opus") && refiner.contains("--effort high"),
        "{refiner}"
    );
    let (runtime, author) = argv(&run.w, &mut harness, Role::Author);
    assert_eq!(runtime, "codex");
    assert!(
        author.contains("--model gpt-5-codex") && author.contains("model_reasoning_effort=medium"),
        "{author}"
    );
    let (runtime, reviewer) = argv(&run.w, &mut harness, Role::Reviewer);
    assert_eq!(runtime, "gemini");
    assert!(
        reviewer.contains("gemini-2.5-pro") && !reviewer.contains("effort"),
        "{reviewer}"
    );
    let (runtime, arbiter) = argv(&run.w, &mut harness, Role::Arbiter);
    assert_eq!(runtime, "opencode");
    assert!(
        arbiter.contains("openrouter/google/gemini-2.5-pro#high"),
        "{arbiter}"
    );
    // A plan's plain model for the codex author is refused: opus is claude's.
    run.apply(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("refiner-9"),
        group: group.clone(),
        role: Role::Refiner,
        issue: Some(run.issue.clone()),
        machine: temet_work_core::ids::MachineId::new("local"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let plan = temet_work_core::Command::Plan {
        issue: run.issue.clone(),
        plan: Plan {
            checks: vec![Check::new("the rota prints", "the rota test")],
            settings: BTreeMap::from([(
                "model".into(),
                temet_work_core::settings::Value::Text("opus".into()),
            )]),
            ..Plan::default()
        },
    };
    let why = run
        .w
        .events(Some(&AgentId::new("refiner-9")), &plan)
        .expect_err("opus is not codex's");
    assert!(why.contains("opus is not a model codex takes"), "{why}");
}
