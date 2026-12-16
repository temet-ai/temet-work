use super::*;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, FolderId, GroupId, MachineId, MilestoneId};
use crate::model::Stage as IssueStage;

const OWN: &str = include_str!("../../../tests/fixtures/stage-files/own/.temet/flow.toml");
const REVIEW: &str = include_str!("../../../tests/fixtures/stage-files/review/.temet/flow.toml");
const EXPECTED_REVIEWER: &str =
    include_str!("../../../tests/fixtures/stage-files/review/expected-reviewer.txt");

/// Role file `name` of the review fixture, with its path in that project.
fn role_file(name: &str) -> (String, String) {
    let path = Facts::default().agent_path(name);
    let at = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/stage-files/review")
        .join(&path);
    let text = std::fs::read_to_string(&at).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    (path, text)
}

/// The review fixture's files, by path in its project.
fn review_files() -> Vec<(String, String)> {
    let mut files = vec![(FILE.to_string(), REVIEW.to_string())];
    files.push(role_file("vimes"));
    files.push(role_file("vetinari"));
    files
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn six() -> IssueId {
    IssueId::new("ankh", "6")
}

fn read(files: &[(String, String)]) -> Event {
    Event::ProjectFileRead {
        project: ankh(),
        commit: "c0ffee11111111".into(),
        text: None,
        briefs: files.iter().cloned().collect(),
    }
}

pub(crate) fn format_file(project: &str, settings: &str) -> Event {
    Event::ProjectFileRead {
        project: ProjectId::new(project),
        commit: "decaf123456".into(),
        text: None,
        briefs: [(
            FILE.into(),
            format!("[project]\n{settings}\n[[stage]]\nname='land'\nmerge=true\n"),
        )]
        .into(),
    }
}

fn own() -> Vec<(String, String)> {
    vec![(FILE.to_string(), OWN.to_string())]
}

fn watch(files: Option<&[(String, String)]>) -> World {
    watch_in(files, Default::default())
}

fn watch_in(files: Option<&[(String, String)]>, kind: crate::model::FolderKind) -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ankh(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    if let Some(files) = files {
        w.apply(&read(files));
    }
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: "/srv/ankh/f1".into(),
        kind,
    });
    w
}

fn task(w: &World, role: Role, folder: Option<&str>) -> String {
    let folder = folder.map(FolderId::new);
    w.launch(&GroupId::new("watch"), role, &six(), folder.as_ref())
        .map(|l| l.brief.task)
        .unwrap_or_default()
}

fn sync() -> Event {
    Event::IssueSynced {
        labels: None,
        issue: six(),
        title: "Ring the bell at midnight".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 6,
        from_outside: false,
        closed: false,
    }
}

fn started(effects: &[Effect]) -> Vec<Role> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartAgent { role, .. } => Some(*role),
            _ => None,
        })
        .collect()
}

fn runtime() -> crate::settings::Choice {
    crate::settings::Choice {
        key: "runtime".into(),
        allowed: vec!["hex".into(), "octavo".into()],
        default: Some("hex".into()),
        takes: [
            (
                "hex".into(),
                crate::settings::Takes {
                    models: vec!["sonnet".into(), "opus".into(), "haiku".into()],
                    efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
                    permissions: Vec::new(),
                },
            ),
            (
                "octavo".into(),
                crate::settings::Takes {
                    models: vec!["octavo-*".into()],
                    efforts: Vec::new(),
                    permissions: Vec::new(),
                },
            ),
        ]
        .into(),
        accounts: Vec::new(),
        resumes: Vec::new(),
    }
}

fn stage_agents(w: &mut World) {
    w.catalog.insert("runtime".into(), runtime());
    w.groups.get_mut(&GroupId::new("watch")).unwrap().agents =
        [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
            .into_iter()
            .map(|role| {
                (
                    role,
                    crate::model::AgentSpec {
                        id: "vimes".into(),
                        runtime: "hex".into(),
                        model: "sonnet".into(),
                        effort: Some("low".into()),
                        escalate_to: None,
                    },
                )
            })
            .collect();
}

#[test]
fn stage_agents_use_valid_stage_values_below_issue_choices_and_escalation() {
    use crate::settings::{Scope, Value};
    for (case, role, model, effort) in [
        ("reviewer", Role::Reviewer, Some("opus"), Some("high")),
        ("arbiter", Role::Arbiter, Some("opus"), Some("high")),
        ("refiner", Role::Refiner, Some("opus"), Some("high")),
        ("author", Role::Author, Some("opus"), Some("high")),
        ("absent", Role::Reviewer, Some("sonnet"), Some("low")),
        ("other stage", Role::Author, Some("sonnet"), Some("low")),
        ("person", Role::Reviewer, Some("haiku"), Some("medium")),
        ("plan", Role::Author, Some("haiku"), Some("medium")),
        ("ladder effort", Role::Author, Some("opus"), Some("max")),
        ("ladder agent", Role::Author, Some("sonnet"), Some("max")),
        (
            "person above ladder",
            Role::Author,
            Some("haiku"),
            Some("medium"),
        ),
        ("bad model", Role::Reviewer, Some("sonnet"), Some("high")),
        ("bad effort", Role::Reviewer, Some("opus"), Some("low")),
        ("both bad", Role::Reviewer, Some("sonnet"), Some("low")),
        ("other runtime", Role::Reviewer, None, None),
        (
            "unrestricted runtime",
            Role::Reviewer,
            Some("opus"),
            Some("high"),
        ),
    ] {
        let values = match case {
            "absent" => "",
            "bad model" => "model = 'unknown'\neffort = 'high'\n",
            "bad effort" => "model = 'opus'\neffort = 'unknown'\n",
            "both bad" => "model = 'unknown'\neffort = 'unknown'\n",
            _ => "model = 'opus'\neffort = 'high'\n",
        };
        let text = if case == "other stage" {
            REVIEW.replace("reviewers =", &format!("{values}reviewers ="))
        } else {
            REVIEW.replace("[[stage]]", &format!("[[stage]]\n{values}"))
        };
        let mut w = watch(Some(&[(FILE.into(), text)]));
        stage_agents(&mut w);
        w.apply(&sync());
        if case == "plan" {
            let refiner = AgentId::new("refiner-1");
            w.apply(&Event::AgentStarted {
                agent: refiner.clone(),
                group: GroupId::new("watch"),
                role: Role::Refiner,
                issue: Some(six()),
                machine: MachineId::new("morpork"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                effort: None,
                session_id: None,
                brief: None,
                base: None,
                issue_text: None,
            });
            let plan = crate::command::Command::Plan {
                issue: six(),
                plan: crate::model::Plan {
                    checks: vec![crate::model::Check {
                        done_when: "the clock strikes thirteen".into(),
                        proven_by: "listening at midnight".into(),
                        state: None,
                    }],
                    settings: [
                        ("model".into(), Value::Text("haiku".into())),
                        ("effort".into(), Value::Text("medium".into())),
                    ]
                    .into(),
                    ..Default::default()
                },
            };
            for event in w.events(Some(&refiner), &plan).expect("plan accepted") {
                w.apply(&event);
            }
        }
        if case.starts_with("ladder") || case == "person above ladder" {
            let mut agent = w.groups[&GroupId::new("watch")].agents[&role].clone();
            agent.effort = Some("max".into());
            w.issues
                .get_mut(&six())
                .unwrap()
                .escalations
                .push(crate::model::Escalation {
                    round: 2,
                    at: 1,
                    reason: "review block".into(),
                    effort: Some("max".into()),
                    agent: (case != "ladder effort").then_some(agent),
                });
        }
        if case.starts_with("person") {
            for (key, value) in [("model.hex", "haiku"), ("effort", "medium")] {
                w.apply(&Event::SettingSet {
                    scope: Scope::Task(six()),
                    role: Some(role),
                    key: key.into(),
                    value: Value::Text(value.into()),
                    by: "person".into(),
                });
            }
        }
        if case == "other runtime" {
            w.apply(&Event::SettingSet {
                scope: Scope::Task(six()),
                role: Some(role),
                key: "runtime".into(),
                value: Value::Text("octavo".into()),
                by: "person".into(),
            });
        }
        if case == "unrestricted runtime" {
            w.catalog.get_mut("runtime").unwrap().takes.clear();
        }
        let launch = w
            .launch(&GroupId::new("watch"), role, &six(), None)
            .expect(case);
        assert_eq!(
            (
                launch.brief.model.as_deref(),
                launch.brief.effort.as_deref()
            ),
            (model, effort),
            "{case}"
        );
        assert_eq!(
            launch.brief.runtime.as_deref(),
            Some(if case == "other runtime" {
                "octavo"
            } else {
                "hex"
            }),
            "{case}"
        );
    }
    reviewer_settings_override_the_stage_below_a_persons_choice();
}

#[test]
fn flow_health_limits_are_project_facts() {
    use crate::work_health::Limits;
    let mut limits = watch(None);
    assert_eq!(limits.work_limits(&ankh()), (Limits::default(), vec![]));
    let file = |values: &str| {
        read(&[(
            FILE.into(),
            format!("[project]\n{values}\n[[stage]]\nname='land'\nmerge=true\n"),
        )])
    };
    limits.apply(&file(
        "session_requests_per_hour=0\nreview_rounds='many'\nworktree_gb=-1",
    ));
    assert_eq!(
        limits.work_limits(&ankh()),
        (
            Limits {
                requests: 0,
                rounds: 3,
                gb: 50
            },
            vec!["review_rounds", "worktree_gb"]
        )
    );
    assert_eq!(limits.work_problems(0).len(), 2);
    let stages = limits.project_flow(&ankh()).stages;
    limits.apply(&file(
        "session_requests_per_hour=1\nreview_rounds=0\nworktree_gb=9",
    ));
    assert_eq!(limits.project_flow(&ankh()).stages, stages);
    assert_eq!(
        limits.work_limits(&ankh()),
        (
            Limits {
                requests: 1,
                rounds: 0,
                gb: 9
            },
            vec![]
        )
    );
    assert_eq!(
        limits.work_limits(&ProjectId::new("guild")),
        (Limits::default(), vec![])
    );
    assert!(limits.work_problems(0).is_empty());
}

#[test]
fn a_flow_or_stage_file_runs_its_own_stages_in_order_and_none_runs_the_default_set() {
    saved_stages_run_beside_the_project_flow();
    issues_from_before_flow_state_start_and_keep_their_rounds();
    let sessions = parse(
        r#"
[[stage]]
name = "plan"
[stage.session]
[[stage]]
name = "write"
checkout = "worktree"
[stage.session]
names = ["Vimes"]
[[stage]]
name = "read"
reviewers = ["Carrot"]
[stage.session]
rules = [{a = 2}, {a = 1}]
[[stage]]
name = "land"
merge = true
"#,
    )
    .unwrap();
    assert!(sessions.unread.is_empty());
    let table = |role| {
        sessions
            .stage_of(Step::of(role))
            .unwrap()
            .session
            .clone()
            .unwrap()
    };
    assert_eq!(table(Role::Refiner), serde_json::json!({}));
    assert_eq!(table(Role::Author)["names"][0], "Vimes");
    assert_eq!(table(Role::Reviewer), table(Role::Arbiter));
    assert_eq!(table(Role::Reviewer)["rules"][0]["a"], 2);
    assert_eq!(sessions.stages.last().unwrap().session, None);
    let default = parse(DEFAULT_FLOW).unwrap();
    assert!(default.unread.is_empty());
    assert!(default.merge_check().is_none());
    let file = "[[stage]]\nname = 'land'\nmerge = true\ncheck = 'make check'\nchek = 'x'\n";
    let flow = parse(file).unwrap();
    assert_eq!(flow.unread, [("land".into(), "chek".into())]);
    assert_eq!(
        flow.merge_check(),
        Some(Run {
            command: "make check".into(),
            on: MachineId::new(crate::world::LOCAL),
            timeout_minutes: 60,
            check: None,
        })
    );
    let custom = parse(&format!("{file}on = 'morpork'\ntimeout_minutes = 7")).unwrap();
    assert_eq!(custom.merge_check().unwrap().on, MachineId::new("morpork"));
    assert_eq!(custom.merge_check().unwrap().timeout_minutes, 7);
    for invalid in ["on = ''", "timeout_minutes = 0", "timeout_minutes = '7'"] {
        assert!(parse(&format!("{file}{invalid}")).is_err(), "{invalid}");
    }
    assert!(parse(&file.replace("make check", " ")).is_err());
    let mut w = watch(None);
    w.groups.clear();
    w.apply(&read(&[(FILE.into(), file.into())]));
    assert_eq!(w.flow_of(&ankh()).0, flow);
    let problems = w.project_file_problems();
    assert!(
        matches!(&problems[..], [(path, why)] if path.contains(FILE) && why.contains("stage land") && why.contains("chek")),
        "{problems:?}"
    );
    let corrected = "[project]\nworktrees = 'trees'\n[[stage]]\nname = 'plan'\n";
    for (key, help) in [
        ("worktrees = 3", "worktree_cap"),
        ("free_min_gb = 20", "disk_free_min"),
        ("sync_s = 3", "sync_every"),
        ("[workflow]", "[[group]]"),
        ("[warm]", "warm_life"),
        ("[shepherd]", "dropped"),
    ] {
        w.apply(&read(&[(FILE.into(), format!("{key}\n{corrected}"))]));
        let flow = w.flow_of(&ankh()).0;
        assert_eq!(flow.stages[0].name, "plan", "{key}");
        assert_eq!(flow.facts.worktrees.as_deref(), Some("trees"), "{key}");
        let problems = w.project_file_problems();
        assert!(
            matches!(&problems[..], [(_, why)] if why.contains(help)),
            "{key}: {problems:?}"
        );
    }
    w.apply(&read(&[(FILE.into(), corrected.into())]));
    assert!(w.project_file_problems().is_empty());
    let mut w = watch(None);
    stage_agents(&mut w);
    let group = &w.groups[&GroupId::new("watch")];
    for (values, expected) in [
        ("model = 'opus'\neffort = 'high'", None),
        ("model = 'unknown'", Some("model")),
        ("effort = 'unknown'", Some("effort")),
    ] {
        let text = REVIEW.replace("name = \"review\"", &format!("name = \"review\"\n{values}"));
        let flow = parse(&text).unwrap();
        let problems = flow.problems(group, w.catalog.get("runtime"));
        match expected {
            None => assert!(problems.is_empty(), "{values}: {problems:?}"),
            Some(key) => {
                assert_eq!(problems.len(), 2, "{values}: {problems:?}");
                assert!(
                    problems
                        .iter()
                        .all(|p| p.contains(&format!("stage review {key}"))),
                    "{values}: {problems:?}"
                );
            }
        }
    }
    for key in ["model", "effort"] {
        let text = format!("[[stage]]\nname = 'review'\n{key} = 42");
        assert_eq!(
            parse(&text).unwrap_err(),
            format!("review: {key} must be text")
        );
    }
    refused_reviewer_values_fall_back_independently_and_name_the_seat();
    let flow = parse(OWN).unwrap();
    assert_eq!(
        flow.runs(),
        [
            ("plan", Some(Step::Refine)),
            ("build", Some(Step::Author)),
            ("check-in", None),
        ]
    );
    assert!(!flow.has(Step::Review));
    assert_eq!(flow.stage_name(StageWord::InReview), "review");

    let mut w = watch(Some(&own()));
    assert_eq!(started(&w.apply(&sync())), [Role::Refiner]);
    let plan = task(&w, Role::Refiner, None);
    assert!(
        plan.contains("Ankh-Morpork plan: write down what the Watch will change."),
        "{plan}"
    );
    assert!(!plan.contains(ON_DEFAULT), "{plan}");
    let effects = w.apply(&Event::PlanWritten {
        issue: six(),
        plan: crate::model::Plan::default(),
    });
    assert_eq!(started(&effects), [Role::Author]);
    let build = task(&w, Role::Author, Some("f1"));
    assert!(
        build.contains("Ankh-Morpork build: change the code on the branch"),
        "{build}"
    );
    assert!(build.contains("This issue's branch is fix-6."), "{build}");
    assert!(!build.contains("Ankh-Morpork plan"), "{build}");
    w.apply(&Event::PullRequestReady {
        issue: six(),
        pull: Some("60".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert!(w.issues[&six()].review_ok, "no review stage, so no review");
    let effects = w.apply(&Event::ChecksFinished {
        issue: six(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert!(
        !effects.iter().any(|e| matches!(
            e,
            Effect::StartReview { .. }
                | Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                }
        )),
        "{effects:?}"
    );
    assert_eq!(w.issues[&six()].stage, IssueStage::Merging, "{effects:?}");

    let mut w = watch(None);
    w.apply(&read(&[]));
    let (flow, _, default) = w.flow_of(&ankh());
    assert!(default);
    assert_eq!(
        flow.stages
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["plan", "plan-review", "implement", "review", "merge"]
    );
    w.apply(&sync());
    let plan = task(&w, Role::Refiner, None);
    assert!(plan.contains(ON_DEFAULT), "{plan}");
    assert!(
        plan.contains("The issue's Done when lines are its acceptance criteria"),
        "{plan}"
    );
    let review = w.stage_text(&six(), &ankh(), Role::Reviewer);
    assert!(review.starts_with(ON_DEFAULT), "{review}");
    assert!(
        review.contains("You review one pull request. The plan that passed plan review"),
        "{review}"
    );

    default_flow_plan_review_starts_both_reviewers_in_readers_folder_and_waits_for_both_approvals();
    review_rounds_and_on_revise_validation_and_defaults();
}

/// Default flow plan-review starts both reviewers in the readers folder with their own
/// instructions and the completed plan result note, and advances only after both approve.
fn default_flow_plan_review_starts_both_reviewers_in_readers_folder_and_waits_for_both_approvals() {
    use crate::command::Command;
    use crate::event::Verdict;
    use crate::model::{Check, FolderKind, Plan};

    let twelve = IssueId::new("ankh", "12");
    let watch_group = GroupId::new("watch");
    let f1 = FolderId::new("f1");
    let mut w = watch_in(
        None,
        FolderKind::Worktree {
            checkout: "/srv/ankh/repo".into(),
        },
    );
    w.readers = Some(std::path::PathBuf::from("/srv/readers"));
    w.apply(&Event::LoopRulesChanged);
    let synced = w.apply(&Event::IssueSynced {
        labels: None,
        issue: twelve.clone(),
        title: "Light the watch lanterns".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 12,
        from_outside: false,
        closed: false,
    });
    assert_eq!(started(&synced), [Role::Refiner]);

    let refiner = AgentId::new("refiner-1");
    w.apply(&Event::AgentStarted {
        agent: refiner.clone(),
        group: watch_group.clone(),
        role: Role::Refiner,
        issue: Some(twelve.clone()),
        machine: MachineId::new(crate::world::LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        effort: None,
        session_id: None,
        brief: None,
        base: None,
        issue_text: None,
    });

    let plan_cmd = Command::Plan {
        issue: twelve.clone(),
        plan: Plan {
            checks: vec![Check {
                done_when: "the brass lantern lights at dusk".into(),
                proven_by: "cargo test lantern_dusk".into(),
                state: None,
            }],
            bug_test: Some("cargo test lantern_dusk".into()),
            functions: vec!["light_lamp".into()],
            ..Plan::default()
        },
    };
    for explicit in [false, true] {
        let mut missing = w.clone();
        if explicit {
            missing.apply(&read(&[(FILE.into(), DEFAULT_FLOW.into())]));
        }
        let why = missing.events(Some(&refiner), &plan_cmd).unwrap_err();
        assert!(why.contains("result note"), "{explicit}: {why}");
        assert_eq!(missing.issues[&twelve].stage, IssueStage::Refining);
        assert!(!missing.missing().start.iter().any(|e| matches!(
            e,
            Effect::Prepare { .. }
                | Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
        )));
    }
    let result_id = "01950000-0000-7000-8000-000000000012";
    let note_cmd = Command::Note {
        issue: twelve.clone(),
        id: result_id.into(),
        kind: "result".into(),
        text: "Plan for ankh-morpork/watch#12: wire the brass lantern switch.".into(),
        replaces: None,
        step: None,
    };
    for e in w.events(Some(&refiner), &note_cmd).expect("result note") {
        w.apply(&e);
    }

    let plan_events = w.events(Some(&refiner), &plan_cmd).expect("plan accepted");
    let waiting: Vec<Effect> = plan_events.iter().flat_map(|e| w.apply(e)).collect();
    assert_eq!(
        waiting
            .iter()
            .filter(|e| matches!(e, Effect::ComparePlan { .. }))
            .count(),
        1
    );
    assert!(started(&waiting).is_empty());
    assert!(w.issues[&twelve].folder.is_none());
    let plan_effects = w.apply(&Event::PlanCompared {
        issue: twelve.clone(),
        revision: 1,
    });

    let reviewer_starts = plan_effects
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::StartAgent {
                    role: Role::Reviewer,
                    issue,
                    folder: None,
                    ..
                } if *issue == twelve
            )
        })
        .count();
    assert_eq!(reviewer_starts, 2, "{plan_effects:?}");
    assert!(
        !plan_effects.iter().any(|e| matches!(
            e,
            Effect::Prepare { .. }
                | Effect::RunBugTest { .. }
                | Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
        )),
        "{plan_effects:?}"
    );
    assert!(w.issues[&twelve].pulls.is_empty());
    assert!(w.issues[&twelve].checks_ok.is_none());
    assert_eq!(
        w.next_start_machine(&w.issues[&twelve]),
        Some(MachineId::new(crate::world::LOCAL))
    );
    assert!(
        w.folders
            .values()
            .all(|folder| folder.holder.as_ref() != Some(&twelve))
    );
    assert_eq!(w.issues[&twelve].stage, IssueStage::InReview { round: 1 });

    let readers_dir = w.readers_folder(&ankh(), &MachineId::new(crate::world::LOCAL));
    let l1 = w
        .launch(&watch_group, Role::Reviewer, &twelve, None)
        .expect("first reviewer launch");
    assert_eq!(l1.brief.folder, readers_dir);
    assert!(
        l1.brief
            .task
            .contains("plan-specialist reviews the same plan"),
        "{}",
        l1.brief.task
    );
    assert!(l1.brief.task.contains(result_id), "{}", l1.brief.task);
    assert!(
        l1.brief.task.contains("wire the brass lantern switch"),
        "{}",
        l1.brief.task
    );
    assert!(
        !l1.brief.task.contains("temet-work pull"),
        "{}",
        l1.brief.task
    );
    let r1 = l1.agent.clone();
    w.apply(&Event::AgentStarted {
        agent: r1.clone(),
        group: watch_group.clone(),
        role: Role::Reviewer,
        issue: Some(twelve.clone()),
        machine: l1.machine.clone(),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        effort: None,
        session_id: None,
        brief: None,
        base: None,
        issue_text: None,
    });

    let l2 = w
        .launch(&watch_group, Role::Reviewer, &twelve, None)
        .expect("second reviewer launch");
    assert_ne!(l2.agent, r1);
    assert_eq!(l2.brief.folder, readers_dir);
    assert!(
        l2.brief
            .task
            .contains("plan-architect reviews the same plan"),
        "{}",
        l2.brief.task
    );
    assert!(l2.brief.task.contains(result_id), "{}", l2.brief.task);
    let r2 = l2.agent.clone();
    w.apply(&Event::AgentStarted {
        agent: r2.clone(),
        group: watch_group.clone(),
        role: Role::Reviewer,
        issue: Some(twelve.clone()),
        machine: l2.machine.clone(),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        effort: None,
        session_id: None,
        brief: None,
        base: None,
        issue_text: None,
    });

    assert_eq!(
        w.missing()
            .start
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                } | Effect::StartReview { .. }
            ))
            .count(),
        0
    );

    let approve = Command::Review {
        issue: twelve.clone(),
        verdict: Verdict::Approve,
        failed: Vec::new(),
        open: Vec::new(),
    };
    let first_events = w.events(Some(&r1), &approve).expect("seat 1 approves");
    let first_effects: Vec<Effect> = first_events.iter().flat_map(|e| w.apply(e)).collect();
    assert_eq!(w.issues[&twelve].stage, IssueStage::InReview { round: 1 });
    assert!(
        !first_effects.iter().any(|e| matches!(
            e,
            Effect::Prepare { .. }
                | Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
        )),
        "{first_effects:?}"
    );
    assert!(w.events(Some(&r1), &approve).is_err());

    let second_events = w.events(Some(&r2), &approve).expect("seat 2 approves");
    let second_effects: Vec<Effect> = second_events.iter().flat_map(|e| w.apply(e)).collect();
    assert_eq!(
        second_effects
            .iter()
            .filter(|e| matches!(e, Effect::Prepare { issue, folder } if *issue == twelve && *folder == f1))
            .count(),
        1,
        "{second_effects:?}"
    );
    let after_prepare = w.apply(&Event::FolderPrepared {
        folder: f1.clone(),
        issue: twelve.clone(),
        commit: None,
    });
    assert_eq!(
        after_prepare
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Author,
                    issue,
                    folder: Some(f),
                    ..
                } if *issue == twelve && *f == f1
            ))
            .count(),
        1,
        "{after_prepare:?}"
    );
    assert_eq!(w.issues[&twelve].stage, IssueStage::Working);
}

/// Validates per-stage rounds and on_revise parsing, explicit earlier-stage targets and diagnostics.
fn review_rounds_and_on_revise_validation_and_defaults() {
    let valid_earlier_review = r#"
[[stage]]
name = "draft"
brief = "Draft the plan."

[[stage]]
name = "plan-check"
reviewers = ["vimes"]
rounds = 2

[[stage]]
name = "build"
checkout = "worktree"

[[stage]]
name = "code-check"
reviewers = ["vimes"]
rounds = 3
on_revise = "plan-check"

[[stage]]
name = "land"
merge = "squash"
"#;
    let parsed = parse(valid_earlier_review).expect("valid explicit review target");
    assert!(parsed.unread.is_empty());

    let dag = parse(
        r#"
[[stage]]
name = "join"
after = ["a", "b"]
[[stage]]
name = "root"
after = []
[[stage]]
name = "a"
[[stage]]
name = "b"
after = "root"
on_revise = "root"
"#,
    )
    .unwrap();
    assert_eq!(
        dag.stages
            .iter()
            .map(|s| (s.name.as_str(), s.column))
            .collect::<Vec<_>>(),
        [("root", 0), ("a", 1), ("b", 1), ("join", 2)]
    );
    assert_eq!(dag.stages[1].after, ["root"]);
    let invalid_cases = [
        ("unknown", "[[stage]]\nname='a'\nafter='b'"),
        ("duplicate", "[[stage]]\nname='a'\n[[stage]]\nname='a'"),
        ("empty", "[[stage]]\nname='a'\nafter=''"),
        ("blank", "[[stage]]\nname='a'\nafter=[' ']"),
        ("number", "[[stage]]\nname='a'\nafter=1"),
        ("mixed", "[[stage]]\nname='a'\nafter=['b', false]"),
        ("self", "[[stage]]\nname='a'\nafter='a'"),
        (
            "mutual",
            "[[stage]]\nname='a'\nafter='b'\n[[stage]]\nname='b'\nafter='a'",
        ),
        (
            "implicit",
            "[[stage]]\nname='a'\nafter='b'\n[[stage]]\nname='b'",
        ),
        (
            "cycle",
            "[[stage]]\nname='a'\nafter='c'\n[[stage]]\nname='b'\nafter='a'\n[[stage]]\nname='c'\nafter='b'",
        ),
        (
            "sibling",
            "[[stage]]\nname='a'\n[[stage]]\nname='b'\nafter=[]\non_revise='a'",
        ),
        (
            "zero rounds",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\nrounds = 0\n",
        ),
        (
            "negative rounds",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\nrounds = -1\n",
        ),
        (
            "overflow rounds",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\nrounds = 256\n",
        ),
        (
            "text rounds",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\nrounds = '2'\n",
        ),
        (
            "empty on_revise",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\non_revise = ''\n",
        ),
        (
            "unknown on_revise",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\non_revise = 'nope'\n",
        ),
        (
            "self on_revise",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\non_revise = 'r'\n",
        ),
        (
            "forward on_revise",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\non_revise = 'build'\n[[stage]]\nname = 'build'\ncheckout = 'worktree'\n",
        ),
        (
            "ambiguous on_revise",
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'plan'\n[[stage]]\nname = 'r'\nreviewers = ['vimes']\non_revise = 'plan'\n",
        ),
    ];
    for (case, text) in invalid_cases {
        assert!(parse(text).is_err(), "{case}: {text}");
        let w = watch(Some(&[(FILE.into(), text.into())]));
        assert!(
            !w.project_file_problems().is_empty(),
            "{case}: expected flow diagnostic"
        );
        assert!(w.flow_of(&six().project).2, "{case}");
    }
}

#[test]
fn an_issue_gets_its_own_worktree_where_the_project_says_and_it_is_removed_once_when_released() {
    let f1 = FolderId::new("f1");
    let author = AgentId::new("author-1");
    let default = format!("R/{}/issue-6", default_facts().worktrees.unwrap());
    let on_main = [
        ("R/wt/fix-6", "fix-6", Some(own())),
        (default.as_str(), "issue-6", None),
    ];
    for (path, branch, files) in on_main {
        let kind = crate::model::FolderKind::Worktree {
            checkout: "R".into(),
        };
        let mut w = watch_in(files.as_deref(), kind);
        w.apply(&sync());
        let prepares = w.apply(&Event::PlanWritten {
            issue: six(),
            plan: crate::model::Plan::default(),
        });
        assert_eq!(
            prepares,
            [Effect::Prepare {
                issue: six(),
                folder: f1.clone()
            }]
        );
        assert_eq!(
            w.worktree_for(&f1, &six()),
            Some((path.into(), branch.into()))
        );
        w.reads_issue_branches = true;
        assert!(w.missing().start.contains(&Effect::ReadIssueBranches {
            issue: six(),
            project: six().project
        }));
        let read = w.apply(&Event::IssueBranchesRead {
            issue: six(),
            project: six().project,
            pulls: vec!["vimes/lamps".into()],
            linked: vec![],
        });
        assert_eq!(read, prepares);
        assert_eq!(
            w.worktree_for(&f1, &six()),
            Some((path.into(), "vimes/lamps".into()))
        );
        let brief = w.stage_text(&six(), &six().project, Role::Author);
        assert!(
            brief.contains("This issue's branch is vimes/lamps."),
            "{brief}"
        );
        assert!(!brief.contains(&format!("branch {branch},")), "{brief}");
        assert_eq!(w.folders[&f1].work_path(), "/srv/ankh/f1");
        let effects = w.apply(&Event::FolderPrepared {
            folder: f1.clone(),
            issue: six(),
            commit: None,
        });
        assert_eq!(started(&effects), [Role::Author]);
        w.apply(&Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: author.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(six()),
            machine: MachineId::new("morpork"),
            folder: Some(f1.clone()),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        let agent = &w.agents[&author];
        assert_eq!(w.folder_of(agent), Some(path.into()));
        assert_eq!(w.agent_folder(agent), Some(path.into()));

        let ended = |w: &mut World| {
            w.apply(&Event::AgentChanged {
                agent: author.clone(),
                state: crate::model::AgentState::Ended,
                lost: false,
            })
        };
        w.apply(&Event::PullRequestReady {
            issue: six(),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: six(),
            round: 1,
            verdict: crate::event::Verdict::Approve,
            failed: None,
            open: None,
        });
        w.apply(&Event::ChecksFinished {
            issue: six(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        let merged = w.apply(&Event::Merged {
            snapshot: None,
            commit: None,
            issue: six(),
            repo: None,
        });
        let removes = |effects: &[Effect]| {
            effects
                .iter()
                .filter(|e| matches!(e, Effect::RemoveWorktree { .. }))
                .count()
        };
        assert_eq!(
            removes(&merged),
            0,
            "the author still runs in it: {merged:?}"
        );
        let effects = ended(&mut w);
        assert_eq!(
            effects
                .iter()
                .filter_map(|e| match e {
                    Effect::RemoveWorktree {
                        path: p, checkout, ..
                    } => Some((p.as_str(), checkout.as_str())),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [(path, "R")]
        );
        assert_eq!(removes(&w.missing().start), 1, "asked again until reported");
        assert_eq!(w.folders[&f1].holder, None);
        assert!(w.folders[&f1].removing.is_some());
        let mut kept = w.clone();
        kept.reads_issue_branches = false;
        let mut next = sync();
        let seven = IssueId::new("ankh", "7");
        if let Event::IssueSynced { issue, .. } = &mut next {
            *issue = seven.clone();
        }
        kept.apply(&next);
        kept.apply(&Event::PlanWritten {
            issue: seven.clone(),
            plan: Default::default(),
        });
        assert!(kept.folders[&f1].holder.is_none());
        let placed = kept.apply(&Event::WorktreeLeft { folder: f1.clone() });
        assert_eq!(kept.folders[&f1].holder.as_ref(), Some(&seven));
        assert!(kept.folders[&f1].work.is_none());
        assert!(
            placed.contains(&Effect::Prepare {
                issue: seven,
                folder: f1.clone()
            }),
            "{placed:?}"
        );
        assert_eq!(removes(&kept.missing().start), 0);
        w.apply(&Event::WorktreeRemoved { folder: f1.clone() });
        let f = &w.folders[&f1];
        assert_eq!(
            (f.work.clone(), f.removing.clone(), f.prepared.clone()),
            (None, None, None)
        );
        assert_eq!(removes(&w.missing().start), 0);
        assert_eq!(removes(&w.apply(&sync())), 0);
    }
}

#[test]
fn every_roles_prompt_is_its_role_file_body_then_its_stage_text_plus_facts() {
    let w = watch(Some(&review_files()));
    let text = |role| w.stage_text(&six(), &ankh(), role);
    assert!(text(Role::Refiner).starts_with("Write the plan for the Watch."));
    assert!(text(Role::Author).starts_with("Build what the plan says."));
    assert!(text(Role::Reviewer).starts_with(EXPECTED_REVIEWER.trim()));
    assert!(
        text(Role::Arbiter)
            .starts_with("You are the Patrician. Rule each open point; your ruling is final.")
    );
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        assert!(
            text(role).ends_with(
                "From the defaults, as the project's .temet/flow.toml sets none: branch issue-6, \
                 no build command, no test command, no check command, no setup command."
            ),
            "{role:?}: {}",
            text(role)
        );
    }

    let flow = parse(REVIEW).unwrap();
    let agents = [("vimes".to_string(), role_file("vimes").1)].into();
    assert_eq!(
        flow.instruction(Role::Reviewer, &agents),
        EXPECTED_REVIEWER.trim()
    );
    assert_eq!(
        flow.agent_paths(),
        [role_file("vetinari").0, role_file("vimes").0]
    );

    let flow = "[[stage]]\nname = \"build\"\ncheckout = \"worktree\"\nbrief = \"Build it.\"\n\
                [[stage]]\nname = \"review\"\nreviewers = [\"vimes\"]\nbrief = \"Judge it.\"\n";
    let w = watch(Some(&[(FILE.to_string(), flow.to_string())]));
    let arbiter = w.stage_text(&six(), &ankh(), Role::Arbiter);
    let default = DEFAULT_AGENTS
        .iter()
        .find(|(n, _)| *n == "arbiter")
        .map(|(_, t)| body(t))
        .unwrap();
    assert!(
        arbiter.starts_with(&format!("{}\n\n{default}", unnamed_role("arbiter"))),
        "{arbiter}"
    );
    assert!(!arbiter.contains(ON_DEFAULT), "{arbiter}");
    let reviewer = w.stage_text(&six(), &ankh(), Role::Reviewer);
    assert!(reviewer.starts_with("Judge it."), "{reviewer}");
    assert!(!reviewer.contains("stages/default"), "{reviewer}");
    let default = DEFAULT_AGENTS
        .iter()
        .find(|(n, _)| *n == "code-reviewer")
        .map(|(_, t)| body(t))
        .unwrap();
    assert!(
        default.contains("your verdict does not wait for it")
            && !default.contains("with its checks passing"),
        "{default}"
    );

    assert_eq!(body("---\nname: x\n---\n\nSay it.\n"), "Say it.");
    assert_eq!(body("No header.\n"), "No header.");
}

#[test]
fn worktree_and_branch_come_from_the_facts_and_an_author_in_no_worktree_keeps_its_review() {
    let repo = Path::new("/srv/ankh-morpork/watch");
    let own_facts = parse(OWN).unwrap().facts;
    assert_eq!(
        own_facts.worktree(repo, "6"),
        (repo.join("wt/fix-6"), "fix-6".to_string())
    );
    let none = Facts::default();
    let folder = default_facts().worktrees.unwrap();
    assert_eq!(
        none.worktree(repo, "6"),
        (repo.join(&folder).join("issue-6"), "issue-6".to_string())
    );
    assert_eq!(
        own_facts.defaults_line("6", true).as_deref(),
        Some(
            "From the defaults, as the project's .temet/flow.toml sets none: no test command, no \
             check command, no setup command."
        )
    );
    assert_eq!(
        own_facts.commands_line().as_deref(),
        Some("From the project's .temet/flow.toml: build `make`.")
    );
    assert_eq!(none.commands_line(), None);
    let w = watch(Some(&own()));
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        let said = w.stage_text(&six(), &ankh(), role);
        assert!(
            said.contains(
                "From the project's .temet/flow.toml: build `make`.\n\nFrom the defaults"
            ),
            "{role:?}: {said}"
        );
    }
    assert_eq!(
        none.defaults_line("6", true),
        Some(format!(
            "From the defaults, as the project's .temet/flow.toml sets none: branch issue-6, \
             worktree folder {folder}, no build command, no test command, no check command, no \
             setup command."
        ))
    );

    let folder = "[[stage]]\nname = \"build\"\ncheckout = \"folder\"\n[[stage]]\nname = \"merge\"\nmerge = \"squash\"\n";
    let w = watch(Some(&[(FILE.to_string(), folder.to_string())]));
    assert!(
        !w.skips_review(&ankh()),
        "no author stage found, so review is not skipped"
    );
    let w = watch(Some(&own()));
    assert!(w.skips_review(&ankh()));
    let mut w = watch(Some(&[(
        FILE.to_string(),
        "[[stage]\nname = \"plan\"\n".to_string(),
    )]));
    let problems = w.project_file_problems();
    assert!(
        problems
            .iter()
            .any(|(at, why)| at.starts_with("ankh's .temet/flow.toml at ")
                && why.ends_with("it runs on the default stages until the file reads")),
        "{problems:?}"
    );
    assert!(
        w.flow_of(&ankh()).2,
        "a broken file runs on the default set"
    );
    w.apply(&read(&own()));
    assert!(w.project_file_problems().is_empty());
}

#[test]
fn run_stage_keys_default_machine_to_local_and_parse_check_and_on_revise() {
    let file = "[[stage]]\nname = 'merge'\nmerge = true\n[[stage]]\nname = 'deploy'\nrun = 'make deploy'\non = 'morpork'\n";
    let flow = parse(file).expect("flow");
    assert_eq!(
        flow.after_merge(),
        vec![Run {
            command: "make deploy".into(),
            on: MachineId::new("morpork"),
            timeout_minutes: 60,
            check: None,
        }]
    );
    assert_eq!(
        parse(&format!("{file}timeout_minutes = 7\n"))
            .expect("flow")
            .after_merge()[0]
            .timeout_minutes,
        7
    );
    let local = parse(&file.replace("on = 'morpork'", "check = 'make verify'")).unwrap();
    let command = &local.after_merge()[0];
    assert_eq!(command.on, MachineId::new(crate::world::LOCAL));
    assert_eq!(command.check.as_deref(), Some("make verify"));
    let definition = "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'integration'\nrun = 'make'\ncheck = 'make test'\non_revise = 'plan'\n";
    let graph = parse(&format!("{definition}{file}")).unwrap();
    assert!(graph.unread.is_empty(), "{:?}", graph.unread);
    assert_eq!(graph.after_merge(), flow.after_merge());
    assert_eq!(graph.revise_target("integration").unwrap().name, "plan");
    assert_eq!(
        graph
            .stage_by_name("integration")
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .command,
        "make test"
    );
    assert!(parse(&definition.replace("make test", " ")).is_err());
    assert!(parse(&definition.replace("on_revise = 'plan'", "on_revise = 'missing'")).is_err());
    assert!(parse(&file.replace("on = 'morpork'", "on = ''")).is_err());
    let deploy = r#"[[stage]]
name = "merge"
merge = "squash"
[[stage]]
name = "deploy"
run = 'scripts/deploy-everywhere "$1"'
machine = "morpork"
"#;
    assert!(
        parse(deploy)
            .expect_err("legacy machine key")
            .contains("on")
    );
    let migrated = parse(&deploy.replace("machine =", "on =")).expect("deploy stage");
    assert_eq!(
        migrated.after_merge()[0].command,
        r#"scripts/deploy-everywhere "$1""#
    );
    assert_eq!(migrated.after_merge()[0].on, MachineId::new("morpork"));
    for timeout in ["0", "-1", "'7'"] {
        assert!(
            parse(&format!("{file}timeout_minutes = {timeout}\n")).is_err(),
            "{timeout}"
        );
    }
}

pub(crate) const PARALLEL: &str = r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "security"
after = "implement"
reviewers = ["vimes"]
brief = "Check the lock."
model = "brass"
effort = "high"
rounds = 2
on_revise = "implement"
[[stage]]
name = "review"
after = "implement"
reviewers = ["carrot"]
brief = "Check the lamp."
model = "copper"
effort = "low"
[[stage]]
name = "merge"
after = ["security", "review"]
merge = "squash"
"#;

fn two_seats(config: &str) -> World {
    use crate::model::{FlowState, ReviewState};
    let file = format!(
        "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'plan-review'\n{config}\nrounds = 2\n[[stage]]\nname = 'implement'\ncheckout = 'worktree'"
    );
    let mut w = watch(Some(&[(FILE.into(), file)]));
    stage_agents(&mut w);
    w.apply(&sync());
    let item = w.issues.get_mut(&six()).unwrap();
    item.stage = IssueStage::InReview { round: 1 };
    item.flow = Some(FlowState {
        stage: "plan-review".into(),
        generation: 2,
        review: Some(ReviewState {
            stage: "plan-review".into(),
            generation: 2,
            round: 1,
            pre_worktree: true,
            seats: vec!["plan-architect".into(), "plan-specialist".into()],
            ..Default::default()
        }),
        ..Default::default()
    });
    w
}

fn start_seat(w: &mut World, l: crate::launch::Launch, session_id: Option<String>) {
    w.apply(&seat_started(l, session_id));
}

fn seat_started(l: crate::launch::Launch, session_id: Option<String>) -> Event {
    Event::AgentStarted {
        agent: l.agent,
        group: l.group,
        role: Role::Reviewer,
        issue: Some(six()),
        machine: l.machine,
        folder: l.folder,
        fresh: None,
        secret_digest: None,
        runtime: l.brief.runtime,
        model: l.brief.model,
        effort: l.brief.effort,
        session_id,
        brief: None,
        base: None,
        issue_text: None,
    }
}

#[test]
fn a_followed_seat_review_masks_its_points_before_the_other_seat_answers() {
    let world = two_seats("reviewers = ['plan-architect', 'plan-specialist']");
    let mut host = crate::Host::new(world, Vec::new());
    host.follow(
        1,
        &Event::SeatReviewRecorded {
            issue: six(),
            stage: "plan-review".into(),
            generation: 2,
            round: 1,
            seat: "plan-architect".into(),
            agent: None,
            verdict: crate::Verdict::Block {
                points: vec![format!("remove sk-{}", "x".repeat(20))],
            },
            failed: Vec::new(),
            open: Vec::new(),
            dispute: false,
            report: None,
        },
    )
    .unwrap();
    let flow = host.world().issues[&six()].flow.as_ref().unwrap();
    assert_eq!(
        flow.review.as_ref().unwrap().aggregated_points(),
        ["remove [redacted:openai]"]
    );
    assert!(host.logged().is_empty());
}

#[test]
fn every_round_uses_each_reviewers_model_and_resumes_only_that_seat() {
    let mut w = two_seats(
        "reviewers = ['plan-architect', 'plan-specialist']\nmodel = 'opus'\nreviewer_models = { plan-specialist = 'sonnet' }",
    );
    w.catalog.get_mut("runtime").unwrap().resumes = vec!["hex".into()];
    let group = GroupId::new("watch");
    let mut first = Vec::new();
    for (name, model) in [("plan-architect", "opus"), ("plan-specialist", "sonnet")] {
        let l = w.launch(&group, Role::Reviewer, &six(), None).unwrap();
        assert_eq!(l.seat.as_deref(), Some(name));
        assert_eq!(l.brief.model.as_deref(), Some(model));
        first.push(l.agent.clone());
        start_seat(&mut w, l, Some(name.into()));
    }
    for id in &first {
        w.apply(&Event::AgentChanged {
            agent: id.clone(),
            state: crate::model::AgentState::Ended,
            lost: false,
        });
    }
    let i = w.issues.get_mut(&six()).unwrap();
    i.stage = IssueStage::InReview { round: 2 };
    i.flow.as_mut().unwrap().review.as_mut().unwrap().round = 2;
    assert_eq!(w.call_of(&six(), Role::Reviewer).unwrap().id, first[1]);
    w.agents.get_mut(&first[0]).unwrap().session_id = None;
    for id in first {
        let a = &w.agents[&id];
        let l = w
            .launch_for(
                &group,
                Role::Reviewer,
                &six(),
                None,
                Some("plan-review"),
                a.seat.as_deref(),
                0,
            )
            .unwrap();
        assert_eq!(l.brief.model, a.model);
        if a.session_id.is_some() {
            assert_eq!(
                l.resume.as_ref().map(|r| &r.from),
                Some(&id),
                "{:?}",
                l.fresh
            );
        } else {
            assert!(l.resume.is_none());
            assert_eq!(l.fresh, Some(crate::launch::Fresh::NoSession));
        }
    }
}

fn reviewer_settings_override_the_stage_below_a_persons_choice() {
    use crate::settings::{Scope, Value};
    let mut w = two_seats(
        "reviewers = ['plan-architect', {agent='plan-specialist',program='hex',model='haiku',effort='medium'}]\nreviewer_models = { plan-specialist='sonnet' }\nprogram='octavo'\nmodel='octavo-small'",
    );
    let group = GroupId::new("watch");
    let launch = |w: &World, name| {
        w.launch_for(
            &group,
            Role::Reviewer,
            &six(),
            None,
            Some("plan-review"),
            Some(name),
            0,
        )
        .unwrap()
        .brief
    };
    let first = launch(&w, "plan-architect");
    assert_eq!(first.runtime.as_deref(), Some("octavo"));
    assert_eq!(first.model.as_deref(), Some("octavo-small"));
    let second = launch(&w, "plan-specialist");
    assert_eq!(second.runtime.as_deref(), Some("hex"));
    assert_eq!(second.model.as_deref(), Some("haiku"));
    assert_eq!(second.effort.as_deref(), Some("medium"));
    for (name, runtime) in [("copper", "octavo"), ("brass", "hex")] {
        w.apply(&Event::AccountSet {
            account: name.into(),
            runtime: runtime.into(),
            machine: w.reader_place(&w.issues[&six()], Role::Reviewer).0,
            folder: format!("/home/vimes/{name}"),
        });
        w.apply(&Event::SettingSet {
            scope: Scope::Task(six()),
            role: Some(Role::Reviewer),
            key: format!("account.{runtime}"),
            value: Value::Text(name.into()),
            by: "person".into(),
        });
    }
    let effect = Effect::StartAgent {
        group: group.clone(),
        role: Role::Reviewer,
        issue: six(),
        folder: None,
    };
    for (runtime, name) in [("octavo", "copper"), ("hex", "brass")] {
        let l = w.launch(&group, Role::Reviewer, &six(), None).unwrap();
        let account = w.account_of_start(&effect).unwrap();
        assert_eq!(account.runtime, runtime);
        assert_eq!(account.name.as_deref(), Some(name));
        assert_eq!(l.account.as_ref().unwrap().name, name);
        start_seat(&mut w, l, None);
    }
    for (key, value) in [
        ("model.hex", "opus"),
        ("effort", "high"),
        ("runtime", "hex"),
    ] {
        w.apply(&Event::SettingSet {
            scope: Scope::Task(six()),
            role: Some(Role::Reviewer),
            key: key.into(),
            value: Value::Text(value.into()),
            by: "person".into(),
        });
    }
    for name in ["plan-architect", "plan-specialist"] {
        let b = launch(&w, name);
        assert_eq!(b.runtime.as_deref(), Some("hex"));
        assert_eq!(b.model.as_deref(), Some("opus"));
        assert_eq!(b.effort.as_deref(), Some("high"));
    }

    let mut w = two_seats(
        "reviewers = ['plan-architect', {agent='plan-specialist',program='hex'}]\nprogram='octavo'\nmodel='opus'",
    );
    w.catalog
        .get_mut("runtime")
        .unwrap()
        .takes
        .get_mut("octavo")
        .unwrap()
        .models
        .push("opus".into());
    assert_eq!(launch(&w, "plan-architect").model.as_deref(), Some("opus"));
    assert_eq!(
        launch(&w, "plan-specialist").model.as_deref(),
        Some("sonnet")
    );
}

fn refused_reviewer_values_fall_back_independently_and_name_the_seat() {
    let w = two_seats(
        "reviewers = ['plan-architect',{agent='plan-specialist',program='broken',model='invalid',effort='urgent',typo=true}]\nreviewer_models={plan-architect='invalid',ghost='opus'}\nmodel='opus'\neffort='high'",
    );
    let problems = w.project_file_problems();
    let [(file, why)] = &problems[..] else {
        panic!("{problems:?}")
    };
    assert!(file.contains(FILE));
    for field in [
        "plan-specialist program",
        "plan-specialist model",
        "plan-specialist effort",
        "plan-specialist has an unknown key typo",
        "plan-architect model",
        "reviewer_models names unknown reviewer ghost",
    ] {
        assert!(
            why.contains(&format!(
                "plan-review {}{field}",
                if field.starts_with("reviewer_models") {
                    ""
                } else {
                    "reviewer "
                }
            )),
            "{field}: {why}"
        );
    }
    for name in ["plan-architect", "plan-specialist"] {
        let b = w
            .launch_for(
                &GroupId::new("watch"),
                Role::Reviewer,
                &six(),
                None,
                Some("plan-review"),
                Some(name),
                0,
            )
            .unwrap()
            .brief;
        assert_eq!(b.runtime.as_deref(), Some("hex"));
        assert_eq!(b.model.as_deref(), Some("opus"));
        assert_eq!(b.effort.as_deref(), Some("high"));
    }
    let w = two_seats(
        "program='broken'\nmodel='opus'\nreviewers=['plan-architect',{agent='plan-specialist',program='broken',model='haiku'}]",
    );
    assert!(
        w.project_file_problems()[0]
            .1
            .contains("stage plan-review program")
    );
    for (name, model) in [("plan-architect", "opus"), ("plan-specialist", "haiku")] {
        let launch = w
            .launch_for(
                &GroupId::new("watch"),
                Role::Reviewer,
                &six(),
                None,
                Some("plan-review"),
                Some(name),
                0,
            )
            .unwrap()
            .brief;
        assert_eq!(launch.runtime.as_deref(), Some("hex"));
        assert_eq!(launch.model.as_deref(), Some(model));
    }
    for fields in [
        "program=3",
        "reviewers='vimes'",
        "reviewers=['']",
        "reviewers=[1]",
        "reviewers=[{}]",
        "reviewers=['vimes',{agent='vimes'}]",
        "reviewers=[{agent=' ',model=1}]",
        "reviewers=[{agent='vimes',program=1}]",
        "reviewers=[{agent='vimes',model=1}]",
        "reviewers=[{agent='vimes',effort=1}]",
        "reviewer_models=[]",
        "reviewer_models={vimes=1}",
    ] {
        let err = parse(&format!("[[stage]]\nname='plan-review'\n{fields}")).unwrap_err();
        assert!(err.contains("plan-review"), "{fields}: {err}");
    }
}

#[test]
fn stage_check_and_rebase_follow_the_worktree_boundary() {
    let text = "[[stage]]\nname='plan'\ncheck='early'\n[[stage]]\nname='read'\nreviewers=['vimes']\ncheck='early'\n[[stage]]\nname='implement'\ncheckout='worktree'\ncheck='make tests'\n[[stage]]\nname='review'\nreviewers=['vimes']\ncheck='make check'\ntimeout_minutes=7";
    let flow = parse(text).unwrap();
    assert!(flow.facts.rebase_before_review());
    assert!(
        !parse("[project]\nrebase_before_review=false")
            .unwrap()
            .facts
            .rebase_before_review()
    );
    assert!(parse("[project]\nrebase_before_review='no'").is_err());
    assert_eq!(
        flow.stage_of(Step::Author)
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .command,
        "make tests"
    );
    assert_eq!(
        flow.stage_of(Step::Review)
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .timeout_minutes,
        7
    );
    let w = watch(Some(&[(FILE.into(), text.into())]));
    let problems = w.project_file_problems();
    let [(_, why)] = &problems[..] else {
        panic!("{problems:?}")
    };
    assert!(
        why.contains("stage plan")
            && why.contains("stage read")
            && !why.contains("stage implement")
            && !why.contains("stage review"),
        "{why}"
    );
    for invalid in ["check=' '", "check='make test'\ntimeout_minutes=0"] {
        assert!(
            parse(&format!(
                "[[stage]]\nname='implement'\ncheckout='worktree'\n{invalid}"
            ))
            .is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn settings_read_reports_values_defaults_and_sources() {
    use crate::settings::{Scope, Target, Value};
    let mut file = String::from("[project]\nbranch = 'watch-{n}'\nsetup = 'make start'\n");
    file.push_str(&REVIEW.replace(
        "name = \"implement\"",
        "name = \"implement\"\nmodel = 'sonnet'\neffort = 'low'",
    ));
    let mut w = watch(Some(&[(FILE.into(), file)]));
    stage_agents(&mut w);
    w.apply(&sync());
    let area = ProjectId::new("guild");
    w.apply(&Event::AreaDefined {
        area: area.clone(),
        name: "Guild".into(),
        projects: vec![ankh()],
        tracker: String::new(),
        tracker_name: String::new(),
    });
    let author = Some(Role::Author);
    let issue = Target::Issue(six());
    let set = |w: &mut World, scope: Scope, role: Option<Role>, key: &str, value: Value| {
        w.apply(&Event::SettingSet {
            scope,
            role,
            key: key.into(),
            value,
            by: "person".into(),
        });
    };
    let row = |w: &World, target: &Target, role: Option<Role>, key: &str| {
        w.settings_read(target, role)
            .expect("known target")
            .into_iter()
            .find(|r| r.key == key)
            .expect("applicable setting")
    };
    let initial = row(&w, &issue, author, "remind_after");
    assert_eq!(initial.value, Some(Value::Number(10)));
    assert_eq!(initial.source.unwrap().level, "built_in");
    let chain = [
        (Scope::Global, Target::Global, "global"),
        (Scope::Area(area), Target::Id("guild".into()), "area"),
        (Scope::Project(ankh()), Target::Id("ankh".into()), "project"),
        (
            Scope::Milestone {
                of: ankh(),
                name: "m1".into(),
            },
            Target::Milestone {
                of: "ankh".into(),
                name: "m1".into(),
            },
            "milestone",
        ),
        (Scope::Task(six()), issue.clone(), "task"),
    ];
    for (i, (scope, target, level)) in chain.into_iter().enumerate() {
        let n = 11 + i as u64;
        set(
            &mut w,
            scope.clone(),
            None,
            "remind_after",
            Value::Number(n),
        );
        for at in [&target, &issue] {
            let effective = row(&w, at, author, "remind_after");
            assert_eq!(effective.value, Some(Value::Number(n)), "{at:?}");
            assert_eq!(effective.default, Some(Value::Number(10)));
            let winner = effective.source.unwrap();
            assert_eq!(winner.level, level);
            assert_eq!(winner.scope.as_deref(), Some(scope.to_string().as_str()));
            assert_eq!(winner.by.as_deref(), Some("person"));
        }
        set(&mut w, scope, author, "remind_after", Value::Number(60 + n));
        assert_eq!(
            row(&w, &issue, author, "remind_after").value,
            Some(Value::Number(60 + n))
        );
        assert_eq!(
            row(&w, &issue, Some(Role::Reviewer), "remind_after").value,
            Some(Value::Number(n))
        );
    }
    assert_eq!(row(&w, &issue, None, "ci").value, Some(Value::Flag(true)));
    for (key, expected) in [("model", "sonnet"), ("effort", "low")] {
        let chosen = row(&w, &issue, author, key);
        assert_eq!(chosen.value, Some(Value::Text(expected.into())));
        assert_eq!(chosen.default, None);
        let source = chosen.source.unwrap();
        assert_eq!(source.level, "flow");
        assert_eq!(source.file, Some(FILE));
        assert_eq!(source.stage.as_deref(), Some("implement"));
    }
    let mut custom = w.clone();
    custom.apply(&Event::WorkflowSet {
        workflow: crate::model::IssueWorkflow {
            agents: Default::default(),
            agents_commit: None,
            issue: six(),
            stages: Some(crate::model::WorkflowStages::Checked(
                parse(&REVIEW.replace(
                    "name = \"implement\"",
                    "name = \"implement\"\nmodel = 'opus'",
                ))
                .unwrap()
                .stages,
            )),
            planned: true,
            runs: true,
            until: None,
            at_ms: 1,
        },
    });
    let model = row(&custom, &issue, author, "model");
    assert_eq!(model.value, Some(Value::Text("opus".into())));
    let source = model.source.unwrap();
    assert_eq!(source.level, "workflow");
    assert_eq!(source.scope, Some(six().to_string()));
    assert_eq!(source.stage.as_deref(), Some("implement"));
    assert_eq!(source.file, None);

    let runtime = row(&w, &issue, author, "runtime");
    assert_eq!(runtime.default, Some(Value::Text("hex".into())));
    let agent = runtime.source.unwrap();
    assert_eq!(agent.level, "agent");
    assert_eq!(agent.agent.as_deref(), Some("vimes"));
    assert_eq!(agent.group.as_deref(), Some("watch"));
    set(
        &mut w,
        Scope::Task(six()),
        author,
        "model.hex",
        Value::Text("sonnet".into()),
    );
    assert_eq!(
        row(&w, &issue, author, "model").source.unwrap().level,
        "task"
    );

    let mut escalated = w.clone();
    let agent = escalated.groups[&GroupId::new("watch")].agents[&Role::Author].clone();
    escalated
        .issues
        .get_mut(&six())
        .unwrap()
        .escalations
        .push(crate::model::Escalation {
            round: 2,
            at: 1,
            reason: "blocked".into(),
            effort: Some("low".into()),
            agent: Some(agent),
        });
    let effort = row(&escalated, &issue, author, "effort").source.unwrap();
    assert_eq!(effort.level, "escalation");
    assert_eq!(effort.round, Some(2));
    assert_eq!(
        row(&escalated, &issue, author, "model")
            .source
            .unwrap()
            .level,
        "task"
    );

    let project = Target::Id("ankh".into());
    set(
        &mut w,
        Scope::Project(ankh()),
        None,
        "setup",
        Value::Text("make old".into()),
    );
    let defaults = default_facts();
    for at in [&project, &Target::parse("ankh:m1"), &issue] {
        for (key, value) in [("branch", "watch-{n}"), ("setup", "make start")] {
            let fact = row(&w, at, None, key);
            assert_eq!(fact.value, Some(Value::Text(value.into())));
            let source = fact.source.unwrap();
            assert_eq!(source.file, Some(FILE));
            assert_eq!(source.scope.as_deref(), Some("ankh"));
            assert!(source.stage.is_none());
        }
        let fallback = row(&w, at, None, "worktrees");
        assert_eq!(fallback.value, defaults.worktrees.clone().map(Value::Text));
        assert_eq!(fallback.value, fallback.default);
        assert_eq!(fallback.source.unwrap().level, "built_in");
        let facts = w.settings_read(at, None).unwrap();
        assert!(facts.iter().rev().take(7).map(|r| r.key).eq([
            "setup",
            "check",
            "test",
            "build",
            "agents",
            "worktrees",
            "branch"
        ]));
    }
    for files in [
        vec![(FILE.into(), REVIEW.into())],
        vec![(FILE.into(), "bad [".into())],
        vec![],
    ] {
        w.apply(&read(&files));
        let setup = row(&w, &project, None, "setup");
        assert_eq!(setup.value, Some(Value::Text("make old".into())));
        assert_eq!(setup.source.unwrap().level, "project");
        let branch = row(&w, &issue, None, "branch");
        assert_eq!(branch.value, defaults.branch.clone().map(Value::Text));
        assert_eq!(branch.source.unwrap().level, "built_in");
    }
    let blank = watch(None);
    let optional = row(&blank, &project, None, "setup");
    assert!(optional.value.is_none() && optional.default.is_none() && optional.source.is_none());
    assert!(
        !blank
            .settings_read(&Target::Global, None)
            .unwrap()
            .iter()
            .any(|r| r.key == "branch")
    );
}

pub(crate) fn saved(id: &IssueId, stages: serde_json::Value, at_ms: u64) -> Event {
    let stages: Option<crate::model::WorkflowStages> = serde_json::from_value(stages).unwrap();
    assert!(
        stages.as_ref().is_none_or(|s| s.checked().is_some()),
        "{stages:?}"
    );
    Event::WorkflowSet {
        workflow: crate::model::IssueWorkflow {
            issue: id.clone(),
            stages,
            agents: Default::default(),
            agents_commit: None,
            at_ms,
            planned: false,
            runs: true,
            until: None,
        },
    }
}

fn submit(id: &IssueId) -> Event {
    Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    }
}

fn submit_at(id: &IssueId, head: &str) -> Event {
    let mut event = submit(id);
    if let Event::PullRequestReady { tests, .. } = &mut event {
        *tests = Some(crate::tests_changed::ReadyTests {
            paths: vec![],
            preparation: vec![],
            size: vec![],
            changes: vec![],
            base: "cafe".into(),
            head: head.into(),
        });
    }
    event
}

fn green(id: &IssueId) -> Event {
    Event::ChecksFinished {
        issue: id.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    }
}

fn red(id: &IssueId) -> Event {
    Event::ChecksFinished {
        issue: id.clone(),
        passed: false,
        failing: vec!["bells".into()],
        on_main: vec![],
    }
}

fn saved_stages_run_beside_the_project_flow() {
    use serde_json::json;
    let mut files = review_files();
    files[0].1 = format!("[project]\nbranch='bell-{{n}}'\nbuild='make bells'\n{REVIEW}");
    let mut w = watch(Some(&files));
    stage_agents(&mut w);
    let id = IssueId::new("ankh", "12");
    let mut event = sync();
    if let Event::IssueSynced { issue, .. } = &mut event {
        *issue = id.clone();
    }
    w.apply(&Event::IssueFlowsEnabled);
    w.apply(&Event::Held);
    w.apply(&event);
    w.apply(&saved(
        &id,
        json!([
            {"name":"plan","brief":"Plan the bell."},
            {"name":"implement","checkout":"worktree","brief":"Cast the bell.","model":"haiku"},
            {"name":"merge","merge":true}
        ]),
        1,
    ));
    let mut trace = w.apply(&Event::Resumed);
    assert_eq!(started(&trace), [Role::Refiner]);
    assert!(
        w.stage_text(&id, &ankh(), Role::Refiner)
            .contains("Plan the bell.")
    );
    trace.extend(w.apply(&Event::PlanWritten {
        issue: id.clone(),
        plan: Default::default(),
    }));
    assert_eq!(started(&trace), [Role::Refiner, Role::Author]);
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &id,
            Some(&FolderId::new("f1")),
        )
        .unwrap();
    assert_eq!(launch.brief.model.as_deref(), Some("haiku"));
    for text in ["Cast the bell.", "bell-12", "make bells"] {
        assert!(
            launch.brief.task.contains(text),
            "{text}: {}",
            launch.brief.task
        );
    }
    let mut project = w.clone();
    project.apply(&saved(&id, json!(null), 2));
    assert!(
        project
            .stage_text(&id, &ankh(), Role::Author)
            .contains("Cast the bell.")
    );
    project.apply(&submit(&id));
    assert_eq!(
        project.issues[&id].active_review().unwrap().seats,
        ["vimes"]
    );
    trace.extend(w.apply(&submit(&id)));
    assert!(w.issues[&id].review_ok);
    let merge = Effect::Merge { issue: id.clone() };
    assert!(!trace.contains(&merge));
    trace.extend(w.apply(&green(&id)));
    trace.extend(w.apply(&green(&id)));
    assert_eq!(trace.iter().filter(|e| **e == merge).count(), 1);
    assert!(!trace.iter().any(|e| matches!(
        e,
        Effect::StartReview { .. }
            | Effect::StartAgent {
                role: Role::Reviewer | Role::Arbiter,
                ..
            }
    )));
    let rows = crate::view::issue_view(&w, &w.issues[&id]).stages;
    assert_eq!(
        rows.iter()
            .map(|s| (s.stage.as_str(), s.round))
            .collect::<Vec<_>>(),
        [("plan", 1), ("implement", 1), ("merge", 1)]
    );
    let done = Event::Merged {
        snapshot: None,
        issue: id.clone(),
        repo: Some(ankh()),
        commit: None,
    };
    trace.extend(w.apply(&done));
    trace.extend(w.apply(&done));
    assert_eq!(
        trace
            .iter()
            .filter(|e| matches!(e,Effect::Close{issue} if *issue==id))
            .count(),
        1
    );
    let id = six();
    w.apply(&sync());
    w.apply(&saved(
        &id,
        json!([
            {"name":"plan","brief":"Plan the bell."},
            {"name":"implement","checkout":"worktree","brief":"Cast the bell."},
            {"name":"review","reviewers":["vimes"],"on_revise":"implement","rounds":2,"brief":"Hear the bell."},
            {"name":"merge","merge":true}
        ]),
        2,
    ));
    w.apply(&Event::StageEntered {
        issue: id.clone(),
        stage: "plan".into(),
        source_note: None,
    });
    w.apply(&Event::PlanWritten {
        issue: id.clone(),
        plan: Default::default(),
    });
    an_approve_counts_for_one_commit(w);
}

/// `w` has issue six with its author, before the first ready of a reviewed flow.
fn an_approve_counts_for_one_commit(mut w: World) {
    const MINUTE: u64 = 60_000;
    let id = six();
    w.catalog.get_mut("runtime").unwrap().resumes = vec!["hex".into()];
    let offers = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|e| matches!(e, Effect::StartReview { .. }))
            .count()
    };
    let merge = Effect::Merge { issue: id.clone() };
    let merges = |effects: &[Effect]| effects.iter().filter(|e| **e == merge).count();
    let next = |w: &World| {
        w.launch(&GroupId::new("watch"), Role::Reviewer, &id, None)
            .unwrap()
    };
    let start = |w: &mut World, at: u64, l: crate::launch::Launch, session: &str| {
        let (agent, resumed) = (l.agent.clone(), l.resume.clone());
        w.apply_at(at, &seat_started(l, Some(session.into())));
        if let Some(r) = resumed {
            w.apply_at(
                at,
                &Event::SessionResumed {
                    agent: agent.clone(),
                    from: r.from,
                    session_id: r.session_id,
                },
            );
        }
        agent
    };
    let end = |w: &mut World, at: u64, agent: &AgentId| {
        w.apply_at(
            at,
            &Event::AgentChanged {
                agent: agent.clone(),
                state: crate::model::AgentState::Ended,
                lost: false,
            },
        );
    };
    let judge = |w: &mut World, agent: &AgentId, verdict: crate::Verdict| {
        let command = crate::Command::Review {
            issue: id.clone(),
            verdict,
            failed: vec![],
            open: vec![],
        };
        let events = w.events(Some(agent), &command).expect("a verdict");
        events.iter().flat_map(|e| w.apply(e)).collect::<Vec<_>>()
    };
    let message = |w: &World, l: &crate::launch::Launch, from: &AgentId| {
        let resume = l.resume.as_ref();
        assert_eq!(resume.map(|r| &r.from), Some(from), "{:?}", l.fresh);
        assert_eq!(
            resume.map(|r| &r.session_id),
            w.agents[from].session_id.as_ref()
        );
        resume.unwrap().message.clone()
    };
    let approved = "You approved commit";

    let offered = w.apply(&submit_at(&id, "f00d"));
    assert_eq!(w.issues[&id].active_review().unwrap().seats, ["vimes"]);
    assert_eq!(offers(&offered), 1);
    let l = next(&w);
    let first = start(&mut w, 0, l, "bell-1");
    let running = w.clone();
    let effects = judge(&mut w, &first, crate::Verdict::Approve);
    assert_eq!(merges(&effects), 0);
    assert!(effects.contains(&Effect::StopAgent {
        agent: first.clone()
    }));
    assert!(w.issues[&id].review_ok && w.issues[&id].checks_ok.is_none());
    assert_eq!(w.issues[&id].stage, IssueStage::InReview { round: 1 });
    assert_eq!(merges(&w.clone().apply(&green(&id))), 1);
    let effects = w.apply(&red(&id));
    assert_eq!(merges(&effects), 0);
    assert_eq!(w.issues[&id].stage, IssueStage::Fixing { round: 1 });
    assert_eq!(w.issues[&id].fix, ["CI check bells failed"]);
    end(&mut w, MINUTE, &first);

    let mut same = w.clone();
    assert_eq!(offers(&same.apply(&submit_at(&id, "f00d"))), 1);
    let said = message(&same, &next(&same), &first);
    assert!(
        !said.contains(approved)
            && said.contains("patch since the approved commit ankh#57 f00d..f00d:\n(empty)"),
        "{said}"
    );
    assert_eq!(merges(&same.apply(&green(&id))), 0);

    assert_eq!(offers(&w.apply(&submit_at(&id, "beef"))), 1);
    assert!(!w.issues[&id].review_ok, "the approve does not carry over");
    assert_eq!(w.issues[&id].checks_ok, None);
    let l = next(&w);
    let said = message(&w, &l, &first);
    for text in [
        "You approved commit f00d, and the commit there now is beef.",
        "patch since the approved commit ankh#57 f00d..beef",
        "review round 1",
    ] {
        assert!(said.contains(text), "{text}: {said}");
    }
    let second = start(&mut w, 2 * MINUTE, l, "bell-1");
    assert_eq!(merges(&w.apply(&green(&id))), 0, "f00d was approved");
    assert_eq!(merges(&w.missing().start), 0);
    let mut again = w.clone();
    assert_eq!(merges(&judge(&mut w, &second, crate::Verdict::Approve)), 1);

    again.issues.get_mut(&id).unwrap().checks_ok = None;
    judge(&mut again, &second, crate::Verdict::Approve);
    again.apply(&red(&id));
    for (ran, fresh) in [
        (4, Some(crate::launch::Fresh::LostSoonAfterResume)),
        (6, None),
    ] {
        let mut w = again.clone();
        end(&mut w, (2 + ran) * MINUTE, &second);
        w.apply(&submit_at(&id, "d00f"));
        let l = next(&w);
        assert_eq!(l.fresh, fresh, "{ran} minutes");
        assert_eq!(l.resume.is_none(), fresh.is_some());
        assert!(!l.brief.task.contains(approved));
        if fresh.is_none() {
            assert!(message(&w, &l, &second).contains("You approved commit beef"));
        }
    }

    let mut cut = running.clone();
    cut.apply(&red(&id));
    assert_eq!(offers(&cut.apply(&submit_at(&id, "beef"))), 0);
    let mut older = cut.clone();
    older.apply(&crate::runs::tests::start_on(
        &id,
        "angua",
        Role::Reviewer,
        "morpork",
        "opus",
    ));
    assert_eq!(
        older.agents[&AgentId::new("angua")].seat.as_deref(),
        Some("vimes"),
        "a start beside the earlier session keeps its seat"
    );
    for _ in 0..2 {
        let due = cut.missing().start;
        let stops = due
            .iter()
            .filter(|e| matches!(e, Effect::StopAgent { agent } if *agent == first));
        assert_eq!((stops.count(), offers(&due)), (1, 0));
    }
    let mut pair = cut.clone();
    let flow = pair.issues.get_mut(&id).unwrap().flow.as_mut().unwrap();
    flow.review.as_mut().unwrap().seats.push("angua".into());
    for free in [vec!["angua"], vec!["vimes", "angua"]] {
        let due = started(&pair.missing().start);
        assert_eq!(due, vec![Role::Reviewer; free.len()], "{free:?}");
        assert_eq!(next(&pair).seat.as_deref(), Some(free[0]));
        end(&mut pair, MINUTE, &first);
    }
    end(&mut cut, MINUTE, &first);
    assert_eq!(offers(&cut.missing().start), 1);
    let l = next(&cut);
    assert!(!message(&cut, &l, &first).contains(approved));
    start(&mut cut, 2 * MINUTE, l, "bell-1");
    assert_eq!(offers(&cut.missing().start), 0);

    let mut blocked = running;
    let block = crate::Verdict::Block {
        points: vec!["The bell is cracked.".into()],
    };
    judge(&mut blocked, &first, block);
    assert_eq!(blocked.issues[&id].stage, IssueStage::Fixing { round: 1 });
    assert_eq!(offers(&blocked.apply(&submit_at(&id, "beef"))), 1);
    end(&mut blocked, MINUTE, &first);
    let l = next(&blocked);
    assert_eq!(l.fresh, Some(crate::launch::Fresh::FirstOfRole));
    let second = start(&mut blocked, 2 * MINUTE, l, "bell-2");
    let mut interrupted = blocked.clone();
    judge(&mut blocked, &second, crate::Verdict::Approve);
    for (w, names) in [(&mut interrupted, false), (&mut blocked, true)] {
        w.apply(&red(&id));
        assert_eq!(w.issues[&id].stage, IssueStage::Fixing { round: 2 });
        end(w, 3 * MINUTE, &second);
        w.apply(&submit_at(&id, "d00f"));
        let said = message(w, &next(w), &second);
        assert_eq!(said.contains("You approved commit beef"), names, "{said}");
    }
}

pub(crate) fn edited_round() {
    use serde_json::json;
    let id = six();
    let mut w = watch(Some(&review_files()));
    stage_agents(&mut w);
    let group = GroupId::new("watch");
    let initial = json!([
        {"name":"plan","brief":"Plan the bell."},
        {"name":"implement","checkout":"worktree","brief":"First cast."},
        {"name":"inspect","reviewers":["vimes","angua"],"on_revise":"implement","rounds":3,"brief":"Listen."},
        {"name":"land","merge":true}
    ]);
    let mut update = initial.clone();
    update[0]["brief"] = json!("Plan again.");
    update[1]["brief"] = json!("Second cast.");
    update[1]["model"] = json!("haiku");
    let mut save = saved(&id, update, 2);
    if let Event::WorkflowSet { workflow } = &mut save {
        workflow.agents.insert(
            "angua".into(),
            "---\nname: angua\n---\nHear the bell.".into(),
        );
    }
    let before = w.clone();
    let mut log = vec![
        Event::Held,
        sync(),
        saved(&id, initial, 1),
        Event::IssueFlowsEnabled,
        Event::Resumed,
        save,
        Event::PlanWritten {
            issue: id.clone(),
            plan: Default::default(),
        },
        submit(&id),
        green(&id),
    ];
    for event in &log {
        w.apply(event);
    }
    assert!(
        w.stage_text(&id, &ankh(), Role::Refiner)
            .contains("Plan the bell.")
    );
    assert!(
        w.stage_text(&id, &ankh(), Role::Author)
            .contains("Second cast.")
    );
    let review = w.issues[&id].active_review().unwrap().clone();
    let answer = |seat: &str, verdict| Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: seat.into(),
        agent: None,
        verdict,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    };
    let approved = answer("vimes", crate::Verdict::Approve);
    w.apply(&approved);
    log.push(approved.clone());
    let revise = answer(
        "angua",
        crate::Verdict::Block {
            points: vec!["Recast it.".into()],
        },
    );
    for (removed, stages) in [
        (
            false,
            json!([
                {"name":"plan","brief":"Plan again."},
                {"name":"cast","renamed_from":"implement","checkout":"worktree","brief":"Third cast.","model":"opus"},
                {"name":"inspect","reviewers":["vimes"],"on_revise":"plan","brief":"Read the roster."},
                {"name":"land","merge":true}
            ]),
        ),
        (
            true,
            json!([
                {"name":"plan","brief":"Plan again."},
                {"name":"forge","checkout":"worktree"},
                {"name":"land","merge":true}
            ]),
        ),
    ] {
        let edit = w
            .check(
                None,
                &crate::Command::SetWorkflow {
                    issue: id.clone(),
                    stages: stages.as_array().cloned(),
                    at_ms: 3,
                    planned: false,
                    runs: true,
                    until: None,
                    force: false,
                    expect: Some(2),
                },
            )
            .unwrap()
            .unwrap();
        let mut active = w.clone();
        active.apply(&edit);
        let restored = World::from_loaded(active.objects(), active.catalog.clone());
        let bytes = serde_json::to_vec(&edit).unwrap();
        let replay = before
            .clone()
            .replay_onto(&[log.clone(), vec![serde_json::from_slice(&bytes).unwrap()]].concat())
            .0;
        for case in [&active, &restored, &replay] {
            assert_eq!(case.issues[&id].selection, active.issues[&id].selection);
            assert_eq!(case.issues[&id].flow, active.issues[&id].flow);
            assert!(case.issues[&id].active_review().unwrap().seat_done("vimes"));
            assert_eq!(
                case.issue_flow(&id).revise_target("inspect").unwrap().name,
                "implement"
            );
            let launch = case.launch(&group, Role::Reviewer, &id, None).unwrap();
            assert_eq!(launch.seat.as_deref(), Some("angua"));
            assert!(
                launch.brief.task.contains("Hear the bell.")
                    && launch.brief.task.contains("Listen.")
            );
            let files = crate::stagetext::Files {
                work: own(),
                ..Default::default()
            };
            let preview = case.stage_plan(&ankh(), Some(&id)).unwrap().build(&files);
            assert!(
                preview
                    .iter()
                    .any(|s| s.stage == "inspect" && s.text().contains("Hear the bell."))
            );
            assert!(
                case.stage_plan(&ankh(), None)
                    .unwrap()
                    .build(&files)
                    .iter()
                    .any(|s| s.stage == "build")
            );
        }
        let mut cleared = active.clone();
        cleared.apply(&saved(&id, json!(null), 4));
        assert!(
            cleared.issues[&id]
                .active_review()
                .unwrap()
                .seat_done("vimes")
        );
        assert!(
            cleared
                .stage_text_for(&id, &ankh(), Role::Reviewer, Some("inspect"), Some("angua"))
                .contains("Hear the bell.")
        );
        active.apply(&revise);
        let place = active.place(&active.issues[&id]).unwrap();
        assert_eq!(place.round, 2);
        if removed {
            assert_eq!(place.stage, "plan");
            assert!(
                active
                    .stage_text(&id, &ankh(), Role::Refiner)
                    .contains("Plan again.")
            );
        } else {
            assert_eq!(place.stage, "cast");
            assert_eq!(
                active
                    .chosen(&group, Role::Author, Some(&id))
                    .model
                    .as_deref(),
                Some("opus")
            );
            assert!(
                active
                    .stage_text(&id, &ankh(), Role::Author)
                    .contains("Third cast.")
            );
            active.apply(&submit(&id));
            active.apply(&green(&id));
            let next = active.issues[&id].active_review().unwrap();
            assert_ne!(next.generation, review.generation);
            assert_eq!(next.seats, ["vimes"]);
            assert_eq!(
                active
                    .issue_flow(&id)
                    .revise_target("inspect")
                    .unwrap()
                    .name,
                "plan"
            );
            assert!(active.apply(&approved).is_empty());
            assert!(
                !active.issues[&id]
                    .active_review()
                    .unwrap()
                    .seat_done("vimes")
            );
        }
    }
}

#[test]
fn schedule_sources_and_problems() {
    use crate::schedule::{personal, tests::Runs};
    let mut files = review_files();
    let bell = "[[schedule]]\nname='bells'\nevery='hour'\nrun='ring'\n";
    let valid = format!("{REVIEW}\n{bell}{}", bell.replace("bells", "gong"));
    files[0].1 = format!(
        "{valid}
[[schedule]]
name='late'
every='day'
at='24:30'
run='ring'
[[schedule]]
name='early'
cron='60 * * * *'
run='ring'
[[schedule]]
name='limit'
every='hour'
at_most='0/h'
run='ring'
[[schedule]]
name='echo'
after='missing'
run='ring'
[[schedule]]
name='first'
after='second'
run='ring'
[[schedule]]
name='second'
after='first'
run='ring'
[[schedule]]
name='lost'
every='hour'
zone='Watch/Clock'
run='ring'
{0}{0}",
        bell.replace("bells", "twin")
    );
    let mut w = watch(Some(&files));
    let lancre = ProjectId::new("lancre");
    w.apply(&Event::ProjectAdded {
        project: lancre.clone(),
        tracker: "fake".into(),
        name: "lancre/watch".into(),
        code_host: None,
        repo: None,
    });
    let mine = |project| format!("{bell}project='{project}'\n");
    let definitions = personal(
        &format!("{}{}", mine("ankh"), mine("lancre"))
            .parse()
            .unwrap(),
    )
    .unwrap();
    w.apply(&Event::PersonalSchedulesSet { definitions });
    let stage_file = w.project_flow(&ankh());
    let original = parse(REVIEW).unwrap();
    assert_eq!(stage_file.stages, original.stages);
    assert_eq!(stage_file.agent_paths(), original.agent_paths());
    assert!(stage_file.schedules.entries.contains_key("bells"));
    assert!(w.personal_schedules[&ankh()].contains_key("bells"));
    let runs = Runs::default();
    let mut h = runs.host(w);
    let request = h.world().schedule_zones_needed();
    h.accept_schedule_zones(
        &request,
        BTreeMap::from([("Watch/Clock".into(), Err("unknown zone".into()))]),
    );
    h.flush(0).unwrap();
    for (name, why) in [
        ("late", "24-hour"),
        ("early", "cron"),
        ("limit", "at_most"),
        ("echo", "missing"),
        ("first", "cycle"),
        ("twin", "twice"),
        ("lost", "unknown zone"),
        ("bells", "config.toml"),
    ] {
        assert!(
            h.problems().iter().any(|(k, v)| k.contains(FILE)
                && k.contains("c0ffee")
                && (k.contains(name) || v.contains(name))
                && v.contains(why)),
            "{name} {why} {:?}",
            h.problems()
        );
    }
    assert!(
        !h.world().schedule_queues[&ankh()]
            .entries
            .contains_key("bells")
    );
    assert_eq!(
        h.world().schedule_queues[&lancre].entries["bells"]
            .active
            .len(),
        1
    );
    let got = runs.take();
    assert_eq!(
        got.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["gong", "bells"]
    );
    files[0].1 = valid;
    h.handle(1, read(&files)).unwrap();
    h.handle(
        1,
        Event::PersonalSchedulesSet {
            definitions: personal(&mine("lancre").parse().unwrap()).unwrap(),
        },
    )
    .unwrap();
    h.flush(1).unwrap();
    assert!(!h.problems().keys().any(|k| k.starts_with("schedules of ")));
    assert_eq!(
        h.world().schedule_queues[&ankh()].entries["bells"]
            .next
            .unwrap()
            .wake_ms,
        3_600_000
    );
    h.flush(3_600_000).unwrap();
    let got = runs.take();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, "bells");
}

/// The flow state of an issue as a store from before it was kept holds it.
fn without_state(w: &mut World) {
    let i = w.issues.get_mut(&six()).unwrap();
    i.flow = None;
    for a in w.agents.values_mut() {
        (a.stage, a.execution, a.seat) = (None, None, None);
    }
}

fn issues_from_before_flow_state_start_and_keep_their_rounds() {
    use crate::{Host, Verdict};
    let reviewed = |round, passed| Event::ReviewFinished {
        issue: six(),
        round,
        verdict: if passed {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: vec!["Oil the clapper".into()],
            }
        },
        failed: None,
        open: None,
        size: None,
        opened: None,
        took_ms: None,
    };
    let planned = Event::PlanWritten {
        issue: six(),
        plan: Default::default(),
    };
    let review = [planned.clone(), submit(&six()), green(&six())];
    let fixing = [&review[..], &[reviewed(1, false)]].concat();
    let second = [&fixing[..], &[submit(&six()), green(&six())]].concat();
    for (case, log, role, stage, round) in [
        ("refining", vec![], Role::Refiner, "plan", 1),
        ("working", vec![planned], Role::Author, "implement", 1),
        ("in review", review.to_vec(), Role::Reviewer, "review", 1),
        ("fixing", fixing, Role::Author, "implement", 2),
        ("second review", second, Role::Reviewer, "review", 2),
    ] {
        let mut old = watch(Some(&review_files()));
        stage_agents(&mut old);
        old.apply(&sync());
        for event in &log {
            old.apply(event);
        }
        assert!(old.issues[&six()].flow.is_none(), "{case}");
        let before = old.issues[&six()].clone();
        let mut upgraded = old.clone();
        upgraded.apply(&Event::IssueFlowsEnabled);
        let mut stuck = upgraded.clone();
        without_state(&mut stuck);
        let loaded = World::from_loaded(stuck.objects(), stuck.catalog.clone());
        let mut host = Host::new(loaded, vec![]);
        let repaired = host.flush(1).unwrap().batch;
        let key = crate::ObjectKey::Issue(six());
        assert!(repaired.changes.put.contains_key(&key), "{case}: kept");
        for w in [&upgraded, host.world()] {
            let i = &w.issues[&six()];
            let flow = i.flow.as_ref().unwrap_or_else(|| panic!("{case}"));
            assert_eq!(flow.stage, stage, "{case}");
            assert_eq!(flow.current_round(), round, "{case}");
            assert_eq!((i.stage, i.round), (before.stage, before.round), "{case}");
            assert_eq!(i.reviews, before.reviews, "{case}");
            assert_eq!(flow.completed.contains("plan"), stage != "plan", "{case}");
            let launch = w
                .launch(&GroupId::new("watch"), role, &six(), i.folder.as_ref())
                .unwrap();
            assert_eq!(launch.stage.as_deref(), Some(stage), "{case}");
            assert_eq!(w.launch_refused(&launch), None, "{case}");
        }
        assert_eq!(
            host.world().issues[&six()].flow,
            upgraded.issues[&six()].flow,
            "{case}"
        );
        let repairs = |batch: crate::Batch| {
            let repair = |(_, e): &&(u64, Event)| matches!(e, Event::IssueFlowsEnabled);
            batch.events.iter().filter(repair).count()
        };
        assert_eq!(repairs(repaired), 1, "{case}");
        let again = host.flush(2).unwrap().batch;
        assert_eq!(repairs(again), 0, "{case}: repaired once");
        if case == "fixing" {
            upgraded.apply(&submit(&six()));
            let review = upgraded.issues[&six()].active_review().unwrap();
            assert_eq!((review.stage.as_str(), review.round), ("review", 2));
        }
    }
    for role in [Role::Reviewer, Role::Arbiter] {
        let mut w = watch(Some(&review_files()));
        stage_agents(&mut w);
        w.apply(&sync());
        for event in &review {
            w.apply(event);
        }
        if role == Role::Arbiter {
            w.apply(&Event::LoopRulesChanged);
            let mut block = reviewed(1, false);
            if let Event::ReviewFinished { failed, .. } = &mut block {
                *failed = Some(vec![1]);
            }
            w.apply(&block);
        }
        let agent = crate::ids::AgentId::new("vimes-1");
        let start = |agent: &crate::ids::AgentId| Event::AgentStarted {
            agent: agent.clone(),
            group: GroupId::new("watch"),
            role,
            issue: Some(six()),
            machine: crate::ids::MachineId::new("local"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("hex".into()),
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        };
        w.apply(&start(&agent));
        w.apply(&Event::Told {
            issue: six(),
            upto: 0,
        });
        let before = (w.issues[&six()].stage, w.missing().start);
        w.apply(&Event::IssueFlowsEnabled);
        let i = &w.issues[&six()];
        assert_eq!((i.stage, w.missing().start), before, "{role:?}");
        let review = i.active_review().unwrap();
        assert_eq!(review.arbitrating, role == Role::Arbiter);
        let running = w.running_for(&six(), role, Some("review"), None);
        assert_eq!(running.map(|a| &a.id), Some(&agent), "{role:?}");
        assert!(!w.over_for_good(&w.agents[&agent]), "{role:?}");
        let execution = review.generation;
        let next = crate::ids::AgentId::new("vimes-2");
        let ended = |agent: &crate::ids::AgentId| Event::AgentChanged {
            agent: agent.clone(),
            state: crate::model::AgentState::Ended,
            lost: true,
        };
        for event in [
            ended(&agent),
            start(&next),
            Event::AgentStage {
                location: None,
                agent: next.clone(),
                stage: "review".into(),
                execution,
                seat: (role == Role::Reviewer).then(|| "vimes".into()),
            },
            Event::LaunchPending {
                agent: next.clone(),
            },
            ended(&next),
        ] {
            w.apply(&event);
        }
        let due = w.missing().start;
        assert_eq!(due.len(), 1, "{role:?}: {due:?}");
        let wait = w.start_wait(&due[0], 0).unwrap().reason;
        assert!(wait.contains("unresolved launch"), "{role:?}: {wait}");
    }
    let mut w = watch(Some(&review_files()));
    stage_agents(&mut w);
    w.apply(&Event::IssueFlowsEnabled);
    w.apply(&sync());
    let refused = |w: &World, role| {
        let i = &w.issues[&six()];
        let group = GroupId::new("watch");
        let launch = w.launch(&group, role, &six(), i.folder.as_ref()).unwrap();
        w.launch_refused(&launch)
    };
    assert_eq!(refused(&w, Role::Refiner), None, "a new issue");
    for event in &review[..2] {
        w.apply(event);
    }
    w.apply(&Event::ChecksFinished {
        issue: six(),
        passed: false,
        failing: vec!["bells".into()],
        on_main: vec![],
    });
    assert_eq!(refused(&w, Role::Author), None, "its checks failed");
}
