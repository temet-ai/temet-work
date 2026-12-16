//! Five kinds of project, each set up from its two files given as text: the machine
//! file and the project's `.temet-work/config.toml`.

#![cfg(all(
    feature = "harness-claude",
    feature = "harness-codex",
    feature = "harness-gemini",
    feature = "harness-opencode",
    feature = "harness-agy",
    feature = "runner"
))]

use crate::each;
use temet_work_core::Commands as _;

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
            labels: None,
            issue: run.issue.clone(),
            title: "Mend the clock".into(),
            milestone: milestone.map(MilestoneId::new),
            depends_on: vec![],
            order: 1,
            from_outside: false,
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
                    fresh: None,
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
        self.apply(Event::ChecksFinished {
            issue: self.issue.clone(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        self.apply(Event::Told {
            issue: self.issue.clone(),
            upto: 0,
        });
        self.apply(Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: self.issue.clone(),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        });
        assert_eq!(self.stage(), Stage::Merging);
        self.effects.clear();
        self.apply(Event::Merged {
            snapshot: None,
            commit: None,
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
    let prepares = run.prepares();
    assert_eq!(prepares.len(), 1, "{prepares:?}");
    assert!(!run.started.contains(&Role::Author));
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
    assert!(git[2].contains("worktree add -B"), "{git:?}");
    let at = "/home/vimes/src/ledger/.claude/worktrees/issue-12";
    assert_eq!(setup[4..], [at, "uv sync"]);
    let Effect::Prepare { folder, .. } = prepares[0].clone() else {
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
    let Outcome::Done { events, .. } = outcome else {
        unreachable!()
    };
    for e in events {
        run.apply(e);
    }
    assert_eq!(run.w.folders[&folder].work_path(), at);
    assert!(
        run.started.contains(&Role::Author),
        "the author starts once it is set up"
    );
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
        on_main: Vec::new(),
    });
    rest.apply(Event::Told {
        issue: rest.issue.clone(),
        upto: 0,
    });
    rest.apply(Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: rest.issue.clone(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    rest.effects.clear();
    rest.apply(Event::Merged {
        snapshot: None,
        commit: None,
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

fn case_3_a_project_worked_in_its_main_folder_switches_back_after_its_merge() {
    let machine = LEDGER.replace("authors = 2", "authors = \"main\"");
    let w = world(&machine, &[("ledger", LEDGER_FILE, &[])]);
    let mut run = Run::new(w, "ledger", None);
    let after = run.run_to_merged("ledger");
    let main = &run.w.folders[&temet_work_core::ids::FolderId::new("ledger/main")];
    assert_eq!(main.kind, FolderKind::Main);
    assert_eq!(main.path, "/home/vimes/src/ledger");
    assert!(
        after
            .iter()
            .all(|e| matches!(e, Effect::Close { .. } | Effect::ReleaseFolder { .. })),
        "{after:?}"
    );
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
    let mut w = world(machine, &[("rota", "[checks]\nci = true\n", &[])]);
    w.small_models = temet_work_core::host::small_models(&temet_work::parts(), &w.catalog);
    let mut run = Run::new(w, "rota", None);
    let mut harness = temet_work::parts()
        .into_iter()
        .find(|p| p.id() == "harness")
        .expect("the harness part");
    let offered = &harness.choices()[0];
    assert!(
        offered.allowed.iter().any(|id| id == "agy"),
        "{:?}",
        offered.allowed
    );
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
    let checkout = "authors = 2\n\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/srv/rota\"\n";
    let routed = Config::parse(&format!(
        "{}
[[machine]]
id = \"local\"
runtimes = [\"codex\", \"gemini\"]

[[route]]
id = \"authors\"
roles = [\"author\"]
use = [\"deep\", \"gem\"]
",
        machine.replacen("authors = 2\n", checkout, 1)
    ))
    .expect("the routed file reads");
    let mut by_route = run.w.clone();
    by_route.apply(&Event::MachineListed {
        machine: by_route.here().clone(),
        listing: Box::new(routed.listing(&by_route)),
    });
    let (runtime, author) = argv(&by_route, &mut harness, Role::Author);
    assert_eq!(runtime, "gemini", "this machine may not start claude");
    assert!(author.contains("gemini-2.5-pro"), "{author}");
    let effect = Effect::StartAgent {
        group: group.clone(),
        role: Role::Refiner,
        issue: run.issue.clone(),
        folder: None,
    };
    assert!(matches!(
        harness.carry_out(&effect, &by_route, 0),
        Outcome::Failed(why) if why.contains("local may not start claude")
    ));
    let target = temet_work_core::settings::Target::Issue(run.issue.clone());
    let said = temet_work_core::text::settings(&by_route, &target, None).expect("settings");
    for line in [
        "author on local: gemini gemini-2.5-pro (gem of route authors)\n    \
         passed over deep: local may not start claude",
        "refiner on local: claude opus high (deep of group build)\n    \
         no route matches it\n    cannot start: local may not start claude",
    ] {
        assert!(said.contains(line), "{line}\nin\n{said}");
    }
    let side = Config::parse(&format!(
        "{machine}
[[route]]
id = \"nights\"
roles = [\"schedule\"]
use = [\"coder\"]

[[route]]
id = \"notes\"
roles = [\"summary\"]
use = [\"gem\"]
"
    ))
    .expect("the side routes read");
    let mut bells = run.w.clone();
    let schedule = "[[schedule]]\nname = 'bell'\nevery = 'hour'\nbrief = 'Ring the bells'\n\
                    program = 'claude'\nmodel = 'opus'\neffort = 'max'\n";
    bells.apply(&Event::ProjectFileRead {
        project: ProjectId::new("rota"),
        commit: "be11be11be11".into(),
        text: Some("[checks]\nci = true\n".into()),
        briefs: [(temet_work_core::flow::FILE.into(), schedule.into())].into(),
    });
    let session = |w: &World, harness: &dyn Part| {
        use temet_work_core::schedule::{Cause, Run as Night, Waiting};
        let rota = ProjectId::new("rota");
        let night = Night {
            name: "bell".into(),
            id: 1,
            input: Waiting {
                due_ms: 0,
                arrival: 1,
                attempt: 0,
                causes: vec![Cause::Person],
                payload: None,
            },
            work: w.schedule_plans[&rota].entries["bell"]
                .schedule
                .work
                .clone(),
        };
        let target = w
            .schedule_target(&rota, &night, w.here().clone())
            .expect("it may start");
        let (model, effort) = target.runs(&night.work);
        let runtime = target.account.expect("a session").runtime;
        let brief = temet_work_core::launch::ScheduleBrief {
            task: "Ring the bells".into(),
            folder: "/home/vimes/src/rota".into(),
            permission: "auto".into(),
            model,
            effort,
            ..Default::default()
        };
        let built = harness.schedule_builders()[&runtime](&brief).expect("a program");
        built.program.argv.join(" ")
    };
    let own = session(&bells, harness.as_ref());
    assert!(
        own.starts_with("claude ") && own.contains("--model opus") && own.contains("max"),
        "{own}"
    );
    bells.apply(&Event::MachineListed {
        machine: bells.here().clone(),
        listing: Box::new(side.listing(&bells)),
    });
    let given = session(&bells, harness.as_ref());
    assert!(
        given.starts_with("codex ")
            && given.contains("gpt-5-codex")
            && given.contains("model_reasoning_effort=medium")
            && !given.contains("opus"),
        "{given}"
    );
    let said = temet_work_core::text::settings(&bells, &target, None).expect("settings");
    assert!(
        said.contains("Starts\n  summary on local: gemini gemini-2.5-pro (gem of route notes)\n"),
        "{said}"
    );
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
        fresh: None,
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

#[test]
fn each_documented_case_runs_as_its_machine_file_says() {
    each::cases!(
        case_1_temet_work_itself_runs_from_its_own_files_and_a_merged_change_is_done,
        case_2_a_python_project_sets_up_each_worktree_before_its_author_and_runs_nothing_after_a_merge,
        case_3_a_project_worked_in_its_main_folder_switches_back_after_its_merge,
        case_4_a_refine_only_group_plans_and_a_research_only_group_investigates,
        case_5_agents_on_four_runtimes_each_start_with_their_model_and_effort,
    );
}
