//! A setting changes behaviour for exactly the scope it names.

use super::*;
use crate::command::Command;
use crate::event::{Event, Verdict};
use crate::ids::{GroupId, MachineId};
use crate::settings::{Level, Scope, Target, Value};

fn id(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

/// Two projects, ankh and klatch, each with a folder per issue, one group over both
/// that refines everything at once, and issues ankh#1, ankh#2 and klatch#1, all being
/// worked on.
fn working() -> World {
    let mut events = Vec::new();
    for project in ["ankh", "klatch"] {
        events.push(Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: "t".into(),
            name: format!("city/{project}"),
            code_host: None,
            repo: None,
        });
    }
    for (folder, project) in [("a1", "ankh"), ("a2", "ankh"), ("k1", "klatch")] {
        events.push(Event::FolderAdded {
            folder: FolderId::new(folder),
            project: ProjectId::new(project),
            machine: MachineId::new("morpork"),
            path: format!("/srv/{folder}"),
            kind: Default::default(),
        });
    }
    events.push(Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh"), ProjectId::new("klatch")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 3,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    for (n, (project, key)) in [("ankh", "1"), ("ankh", "2"), ("klatch", "1")]
        .into_iter()
        .enumerate()
    {
        events.push(Event::IssueSynced {
            issue: id(project, key),
            title: format!("{project} {key}"),
            milestone: None,
            depends_on: vec![],
            order: n as u64,
            closed: false,
        });
    }
    for (project, key) in [("ankh", "1"), ("ankh", "2"), ("klatch", "1")] {
        events.push(Event::PlanWritten {
            issue: id(project, key),
            plan: crate::model::Plan::default(),
        });
    }
    let (w, _) = World::replay(&events);
    w
}

fn set(w: &mut World, scope: Scope, role: Option<Role>, key: &str, value: Value) {
    w.apply(&Event::SettingSet {
        scope,
        role,
        key: key.into(),
        value,
        by: "person".into(),
    });
}

/// Sends `issue` into review and has the reviewer block round `round`.
fn blocked(w: &mut World, issue: &IssueId, round: u8) -> Vec<Effect> {
    w.apply(&Event::PullRequestReady {
        issue: issue.clone(),
        pull: Some("1".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    });
    w.apply(&Event::ReviewFinished {
        issue: issue.clone(),
        round,
        verdict: Verdict::Block {
            points: vec!["fix it".into()],
        },
        failed: None,
        open: None,
    })
}

#[test]
fn review_rounds_on_one_issue_sends_only_that_issue_to_the_arbiter() {
    let mut w = working();
    set(
        &mut w,
        Scope::Task(id("ankh", "1")),
        None,
        "review_rounds",
        Value::Number(1),
    );
    let first = blocked(&mut w, &id("ankh", "1"), 1);
    assert!(
        first.iter().any(|e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            }
        )),
        "one round was all it had: {first:?}"
    );
    let neighbour = blocked(&mut w, &id("ankh", "2"), 1);
    assert!(
        neighbour
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. })),
        "the neighbour still gets its second round: {neighbour:?}"
    );
    for round in 2..3 {
        let sent = blocked(&mut w, &id("ankh", "2"), round);
        assert!(sent.iter().any(|e| matches!(e, Effect::RequestFix { .. })));
    }
    let last = blocked(&mut w, &id("ankh", "2"), 3);
    assert!(last.iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Arbiter,
            ..
        }
    )));
}

/// Names, for each role in `agents`, the agent group watch starts it as: its
/// id, runtime, model and effort, as the machine file's `[[agent]]`s do.
fn name_agents(w: &mut World, agents: &[(Role, &str, &str, &str, Option<&str>)]) {
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh"), ProjectId::new("klatch")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 3,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: agents
            .iter()
            .map(|(role, agent, runtime, model, effort)| {
                (
                    *role,
                    crate::model::AgentSpec {
                        id: (*agent).into(),
                        runtime: (*runtime).into(),
                        model: (*model).into(),
                        effort: effort.map(Into::into),
                        provider: None,
                        aws_region: None,
                        background_model: None,
                    },
                )
            })
            .collect(),
    });
}

#[test]
fn a_runtime_or_model_a_person_set_on_a_project_before_agents_is_not_read_and_set_refuses_one_there()
 {
    let mut w = working();
    name_agents(
        &mut w,
        &[
            (Role::Author, "coder", "beta", "gpt-x", Some("medium")),
            (Role::Reviewer, "deep", "alpha", "opus", Some("high")),
        ],
    );
    // What a person set on ankh before groups named agents, in an older log.
    let ankh = || Scope::Project(ProjectId::new("ankh"));
    set(&mut w, ankh(), None, "runtime", Value::Text("gamma".into()));
    set(&mut w, ankh(), None, "model", Value::Text("haiku".into()));
    let group = GroupId::new("watch");
    let brief = |w: &World, role: Role, project: &str| {
        let b = w
            .launch(&group, role, &id(project, "1"), None)
            .expect("known")
            .brief;
        (b.runtime, b.model, b.effort)
    };
    let runs = |runtime: &str, model: &str, effort: &str| {
        (
            Some(runtime.to_string()),
            Some(model.to_string()),
            Some(effort.to_string()),
        )
    };
    // Neither is read: each agent runs what its group's agent says.
    for project in ["ankh", "klatch"] {
        assert_eq!(
            brief(&w, Role::Author, project),
            runs("beta", "gpt-x", "medium")
        );
        assert_eq!(
            brief(&w, Role::Reviewer, project),
            runs("alpha", "opus", "high")
        );
    }
    assert_eq!(w.setting_text(&id("ankh", "1"), None, "runtime"), None);
    assert_eq!(w.setting_text(&id("ankh", "1"), None, "model"), None);
    // A person's set of a runtime, model or effort there is refused, naming the
    // group's agents; so is one at any level but one issue.
    let named = "at ankh: group watch: author coder (beta gpt-x medium), reviewer deep \
                 (alpha opus high)";
    for key in ["runtime", "model", "model.alpha", "effort"] {
        let why = w
            .events(None, &set_command("ankh", key, "opus"))
            .expect_err("refused");
        let name = key.split('.').next().unwrap_or(key);
        assert_eq!(
            why,
            format!(
                "{name} is set by the machine file's [[agent]]s, which a group's agent or agents \
                 name, and for one issue only; {named}"
            )
        );
    }
    for target in ["global", "ankh:Clocks"] {
        let why = w
            .events(None, &set_command(target, "model", "opus"))
            .expect_err("refused");
        assert!(why.contains("group watch: author coder"), "{target}: {why}");
    }
    // The values stay where a person can see them and unset them.
    assert!(
        w.settings
            .contains_key(&(ankh(), None, "runtime".to_string()))
    );
    for key in ["runtime", "model"] {
        let events = w
            .events(None, &unset_command("ankh", key))
            .expect("a person may take an old value away");
        for event in events {
            w.apply(&event);
        }
    }
    assert!(w.settings.is_empty(), "{:?}", w.settings);
    // One issue's own values are a person's to set.
    for (key, value) in [("runtime", "alpha"), ("effort", "low")] {
        let events = w
            .events(None, &set_command("ankh#1", key, value))
            .expect("one issue's");
        for event in events {
            w.apply(&event);
        }
    }
    assert_eq!(
        brief(&w, Role::Author, "ankh"),
        (Some("alpha".into()), None, Some("low".into())),
        "gpt-x is beta's"
    );
}

/// The documented example, with stand-in runtimes: `alpha` is the build's
/// default and `beta`. Group watch's authors, arbiters and refiners are deep, on
/// alpha with sonnet; its reviewers are wide, on beta with gpt-x. A person set
/// a runtime and models globally, on the project and on a milestone before
/// groups named agents, which are no longer read. ankh#1 is in no milestone,
/// ankh#2 is in "Clocks".
fn two_runtimes() -> World {
    let mut w = working();
    w.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into(), "beta".into()],
            default: Some("alpha".into()),
            takes: Default::default(),
        },
    );
    name_agents(
        &mut w,
        &[
            (Role::Refiner, "deep", "alpha", "sonnet", None),
            (Role::Author, "deep", "alpha", "sonnet", None),
            (Role::Reviewer, "wide", "beta", "gpt-x", None),
            (Role::Arbiter, "deep", "alpha", "sonnet", None),
        ],
    );
    w.apply(&Event::IssueSynced {
        issue: id("ankh", "2"),
        title: "ankh 2".into(),
        milestone: Some(crate::ids::MilestoneId::new("Clocks")),
        depends_on: vec![],
        order: 1,
        closed: false,
    });
    let text = |t: &str| Value::Text(t.into());
    let clocks = Scope::Milestone {
        of: ProjectId::new("ankh"),
        name: "Clocks".into(),
    };
    set(&mut w, Scope::Global, None, "runtime", text("alpha"));
    set(&mut w, Scope::Global, None, "model", text("fable"));
    set(
        &mut w,
        Scope::Global,
        Some(Role::Reviewer),
        "runtime",
        text("beta"),
    );
    set(
        &mut w,
        Scope::Project(ProjectId::new("ankh")),
        None,
        "model",
        text("haiku"),
    );
    set(&mut w, clocks, None, "model", text("opus"));
    w
}

/// The model in the brief of an agent of `role` on ankh's issue `key`.
fn briefed(w: &World, role: Role, key: &str) -> Option<String> {
    w.launch(&GroupId::new("watch"), role, &id("ankh", key), None)
        .expect("known")
        .brief
        .model
}

#[test]
fn a_model_reaches_only_its_runtime() {
    let mut w = two_runtimes();
    // Each runs its group's agent's model: none a person set before groups
    // named agents is read.
    for key in ["1", "2"] {
        assert_eq!(
            briefed(&w, Role::Reviewer, key).as_deref(),
            Some("gpt-x"),
            "ankh#{key}"
        );
        assert_eq!(
            briefed(&w, Role::Author, key).as_deref(),
            Some("sonnet"),
            "ankh#{key}"
        );
    }
    // One issue's model, alpha's, reaches its alpha agents only.
    set(
        &mut w,
        Scope::Task(id("ankh", "1")),
        None,
        "model.alpha",
        Value::Text("fable".into()),
    );
    assert_eq!(briefed(&w, Role::Author, "1").as_deref(), Some("fable"));
    assert_eq!(briefed(&w, Role::Arbiter, "1").as_deref(), Some("fable"));
    assert_eq!(briefed(&w, Role::Reviewer, "1").as_deref(), Some("gpt-x"));
    assert_eq!(briefed(&w, Role::Author, "2").as_deref(), Some("sonnet"));
    // An author a person put on beta for that issue gets neither: fable and its
    // agent's sonnet are alpha's.
    set(
        &mut w,
        Scope::Task(id("ankh", "1")),
        Some(Role::Author),
        "runtime",
        Value::Text("beta".into()),
    );
    assert_eq!(briefed(&w, Role::Author, "1"), None);
    let launch = w
        .launch(&GroupId::new("watch"), Role::Author, &id("ankh", "1"), None)
        .expect("known");
    assert_eq!(launch.brief.runtime.as_deref(), Some("beta"));
}

#[test]
fn a_plain_model_keeps_the_runtime_it_was_written_for() {
    use crate::command::Command;
    use crate::ids::AgentId;
    use crate::settings::Target;
    let ankh = ProjectId::new("ankh");
    let issue = id("ankh", "1");
    let mut w = World::default();
    w.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into(), "beta".into()],
            default: Some("alpha".into()),
            takes: Default::default(),
        },
    );
    let text = |t: &str| Value::Text(t.into());
    for event in [
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "t".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        // Its authors are deep, on alpha with sonnet.
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ankh.clone()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: [(
                Role::Author,
                crate::model::AgentSpec {
                    id: "deep".into(),
                    runtime: "alpha".into(),
                    model: "sonnet".into(),
                    effort: None,
                    provider: None,
                    aws_region: None,
                    background_model: None,
                },
            )]
            .into(),
        },
        // An older log's ankh had model = "haiku" in the file: no longer read.
        Event::SettingSet {
            scope: Scope::Project(ankh.clone()),
            role: None,
            key: "model".into(),
            value: text("haiku"),
            by: crate::settings::FILE.into(),
        },
        Event::IssueSynced {
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            closed: false,
        },
        Event::AgentStarted {
            agent: AgentId::new("refiner-1"),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(issue.clone()),
            machine: MachineId::new("morpork"),
            folder: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
            provider: None,
        },
    ] {
        w.apply(&event);
    }
    let run = |w: &mut World, by: Option<&str>, command: Command| {
        let by = by.map(AgentId::new);
        for event in w.events(by.as_ref(), &command).expect("accepted") {
            w.apply(&event);
        }
    };
    let plan = Command::Plan {
        issue: issue.clone(),
        plan: crate::model::Plan {
            checks: vec![crate::model::Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            repos: Vec::new(),
            settings: [("model".to_string(), text("opus"))].into(),
        },
    };
    // The author runs alpha, its group's agent's runtime, so opus is alpha's.
    run(&mut w, Some("refiner-1"), plan);
    assert!(w.settings.contains_key(&(
        Scope::Task(issue.clone()),
        Some(Role::Author),
        "model.alpha".to_string()
    )));
    let author = |w: &World| {
        w.launch(&GroupId::new("watch"), Role::Author, &issue, None)
            .expect("known")
            .brief
            .model
    };
    assert_eq!(author(&w).as_deref(), Some("opus"));
    // A person puts this issue's author on beta.
    let set = |role: Option<Role>, value: &str| Command::Set {
        target: Target::Issue(issue.clone()),
        role,
        key: "runtime".into(),
        value: value.into(),
    };
    run(&mut w, None, set(Some(Role::Author), "beta"));
    assert_eq!(
        w.setting_text(&issue, Some(Role::Author), "runtime")
            .as_deref(),
        Some("beta")
    );
    assert_eq!(
        author(&w),
        None,
        "opus and its agent's sonnet are alpha's, and haiku is never read"
    );
    // Opus is still alpha's, and reaches an alpha author again.
    run(&mut w, None, set(Some(Role::Author), "alpha"));
    assert_eq!(author(&w).as_deref(), Some("opus"));
}

#[test]
fn a_runtimes_own_model_reaches_the_agents_of_that_runtime_only() {
    let mut w = two_runtimes();
    // One for ankh#2's reviewers, which run beta.
    set(
        &mut w,
        Scope::Task(id("ankh", "2")),
        Some(Role::Reviewer),
        "model.beta",
        Value::Text("gpt-z".into()),
    );
    assert_eq!(briefed(&w, Role::Reviewer, "2").as_deref(), Some("gpt-z"));
    assert_eq!(briefed(&w, Role::Reviewer, "1").as_deref(), Some("gpt-x"));
    assert_eq!(briefed(&w, Role::Author, "2").as_deref(), Some("sonnet"));
    // The same for every role still leaves the other runtime's authors alone.
    set(
        &mut w,
        Scope::Task(id("ankh", "1")),
        None,
        "model.beta",
        Value::Text("gpt-y".into()),
    );
    assert_eq!(briefed(&w, Role::Reviewer, "1").as_deref(), Some("gpt-y"));
    assert_eq!(briefed(&w, Role::Author, "1").as_deref(), Some("sonnet"));
}

#[test]
fn a_tasks_model_comes_before_its_agents_and_a_plain_one_is_its_runtimes_key() {
    let mut w = two_runtimes();
    let text = |t: &str| Value::Text(t.into());
    let task = || Scope::Task(id("ankh", "1"));
    // A global model.alpha is not read: the group's agent's model is.
    set(&mut w, Scope::Global, None, "model.alpha", text("global"));
    assert_eq!(briefed(&w, Role::Author, "1").as_deref(), Some("sonnet"));
    // A refiner's task-level model comes before it.
    w.apply(&Event::SettingSet {
        scope: task(),
        role: Some(Role::Author),
        key: "model".into(),
        value: text("opus"),
        by: "refiner-1".into(),
    });
    assert_eq!(briefed(&w, Role::Author, "1").as_deref(), Some("opus"));
    // At one place a plain model and model.alpha are one key: the later wins.
    set(
        &mut w,
        task(),
        Some(Role::Author),
        "model.alpha",
        text("own"),
    );
    assert_eq!(briefed(&w, Role::Author, "1").as_deref(), Some("own"));
    assert!(
        !w.settings.keys().any(|(_, _, key)| key == "model"),
        "every plain model was bound to alpha"
    );
    // And the role's own model before every role's.
    let klatch_1 = || Scope::Task(id("klatch", "1"));
    set(&mut w, klatch_1(), None, "model.alpha", text("everyone"));
    set(
        &mut w,
        klatch_1(),
        Some(Role::Author),
        "model",
        text("authors"),
    );
    let klatch = |w: &World, role| {
        w.launch(&GroupId::new("watch"), role, &id("klatch", "1"), None)
            .expect("known")
            .brief
            .model
    };
    assert_eq!(klatch(&w, Role::Author).as_deref(), Some("authors"));
    assert_eq!(klatch(&w, Role::Arbiter).as_deref(), Some("everyone"));
    assert_eq!(klatch(&w, Role::Reviewer).as_deref(), Some("gpt-x"));
}

#[test]
fn a_reviewers_only_runtime_reaches_reviewers_and_not_authors() {
    let mut w = working();
    // A global one from an older log is not read.
    set(
        &mut w,
        Scope::Global,
        Some(Role::Reviewer),
        "runtime",
        Value::Text("gamma".into()),
    );
    // One for ankh#1's reviewers is.
    set(
        &mut w,
        Scope::Task(id("ankh", "1")),
        Some(Role::Reviewer),
        "runtime",
        Value::Text("beta".into()),
    );
    let runtime = |role, project| {
        w.launch(&GroupId::new("watch"), role, &id(project, "1"), None)
            .expect("known")
            .brief
            .runtime
    };
    assert_eq!(runtime(Role::Reviewer, "ankh").as_deref(), Some("beta"));
    assert_eq!(runtime(Role::Author, "ankh"), None);
    assert_eq!(runtime(Role::Arbiter, "ankh"), None);
    assert_eq!(runtime(Role::Reviewer, "klatch"), None);
}

#[test]
fn starts_changes_how_many_agents_of_a_role_are_tried_on_one_issue() {
    let mut w = working();
    set(
        &mut w,
        Scope::Task(id("ankh", "1")),
        None,
        "starts",
        Value::Number(1),
    );
    let author = |n: u32| Event::AgentStarted {
        agent: crate::ids::AgentId::new(format!("author-{n}")),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(id("ankh", "1")),
        machine: MachineId::new("morpork"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
        provider: None,
    };
    for e in [author(1), author(2)] {
        w.apply(&e);
        w.apply(&Event::AgentChanged {
            agent: match &e {
                Event::AgentStarted { agent, .. } => agent.clone(),
                _ => unreachable!(),
            },
            state: crate::model::AgentState::Ended,
            lost: false,
        });
    }
    // ankh#2 has had none and starts one; ankh#1 gave up after one.
    let missing = w.missing();
    assert_eq!(missing.given_up.len(), 1, "{missing:?}");
    assert!(missing.given_up[0].starts_with("ankh#1"));
    assert!(missing.start.iter().any(|e| matches!(
        e,
        Effect::StartAgent { issue, .. } if issue == &id("ankh", "2")
    )));
}

#[test]
fn with_no_settings_every_value_is_the_one_the_code_had() {
    let w = working();
    assert!(w.settings.is_empty());
    let issue = id("ankh", "1");
    let number = |key| w.setting_number(&issue, None, key);
    assert_eq!(number("review_rounds"), 3);
    assert_eq!(number("starts"), 3);
    assert_eq!(number("remind_after"), 10);
    assert_eq!(number("reminders"), 2);
    assert_eq!(number("sync_every"), 60);
    assert_eq!(number("ci_every"), 30);
    assert!(w.setting_flag(&issue, None, "ci"));
    assert_eq!(
        w.setting_text(&issue, None, "merge").as_deref(),
        Some("squash")
    );
    assert_eq!(
        w.setting_text(&issue, None, "permission").as_deref(),
        Some("auto")
    );
    for none in ["model", "deploy", "verify", "run_in"] {
        assert_eq!(w.setting(&issue, None, none), None, "{none}");
    }
    let launch = w
        .launch(&GroupId::new("watch"), Role::Author, &issue, None)
        .expect("known");
    assert_eq!(
        (launch.brief.model, launch.brief.permission.as_str()),
        (None, "auto")
    );
    // Three rounds, as before.
    let mut w = w;
    for round in 1..3 {
        let sent = blocked(&mut w, &issue, round);
        assert!(sent.iter().any(|e| matches!(e, Effect::RequestFix { .. })));
    }
    let last = blocked(&mut w, &issue, 3);
    assert!(last.iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Arbiter,
            ..
        }
    )));
    let level = w.setting(&issue, None, "review_rounds").map(|r| r.level);
    assert_eq!(level, Some(Level::BuiltIn));
}

#[test]
fn an_old_role_value_for_a_setting_not_read_per_role_replays_as_nothing() {
    // The lines as an older daemon wrote them.
    let old = [
        r#"{"SettingSet":{"scope":{"Project":"ankh"},"role":"Reviewer","key":"review_rounds","value":1,"by":"person"}}"#,
        r#"{"SettingSet":{"scope":"Global","role":"Reviewer","key":"review_rounds","value":1,"by":"file"}}"#,
    ];
    let mut w = working();
    for line in old {
        let event: Event = serde_json::from_str(line).expect("still read");
        assert_eq!(w.apply(&event), vec![]);
    }
    assert!(w.settings.is_empty(), "{:?}", w.settings);
    let issue = id("ankh", "1");
    let r = w
        .setting(&issue, Some(Role::Reviewer), "review_rounds")
        .expect("built in");
    assert_eq!((r.value, r.level), (Value::Number(3), Level::BuiltIn));
    let listed = crate::text::settings(
        &w,
        &crate::settings::Target::parse("ankh"),
        Some(Role::Reviewer),
    )
    .expect("known");
    assert!(
        listed.lines().any(|l| l
            .split_whitespace()
            .eq(["review_rounds", "3", "built", "in"])),
        "{listed}"
    );
    let status = crate::text::text(&w, &Default::default());
    assert!(!status.contains("review_rounds"), "{status}");
    // Three rounds still.
    for round in 1..3 {
        let sent = blocked(&mut w, &issue, round);
        assert!(sent.iter().any(|e| matches!(e, Effect::RequestFix { .. })));
    }
    let last = blocked(&mut w, &issue, 3);
    assert!(last.iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Arbiter,
            ..
        }
    )));
}

#[test]
fn an_older_log_with_commands_and_a_group_model_reads_ci_and_keeps_the_model_unread() {
    let mut w = working();
    w.apply(&Event::ProjectCommandsSet {
        project: ProjectId::new("ankh"),
        deploy: Some("make deploy".into()),
        verify: None,
        run_in: Some("/srv".into()),
        ci: Some(false),
    });
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: Some("haiku".into()),
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    let i = id("ankh", "1");
    // temet-work no longer deploys: the commands are not kept.
    for key in ["deploy", "verify", "run_in"] {
        assert_eq!(w.setting_text(&i, None, key), None, "{key}");
    }
    assert!(
        !w.settings
            .keys()
            .any(|(_, _, key)| crate::settings::retired(key))
    );
    assert!(!w.setting_flag(&i, None, "ci"));
    // The group's model is kept as the project's, where a person can unset it,
    // and no agent reads it: a group's agents say what runs (decision 125).
    let kept = &w.settings[&(
        Scope::Project(ProjectId::new("ankh")),
        None,
        "model".to_string(),
    )];
    assert_eq!(kept.value, Value::Text("haiku".into()));
    assert_eq!(w.setting_text(&i, None, "model"), None);
    let launch = w
        .launch(&GroupId::new("watch"), Role::Author, &i, None)
        .expect("known");
    assert_eq!(launch.brief.model, None);
}

#[test]
fn an_older_logs_deploy_verify_and_run_in_settings_replay_as_nothing() {
    let ankh = || Scope::Project(ProjectId::new("ankh"));
    let mut log = vec![Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "t".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    }];
    for (key, value) in [
        ("deploy", "make deploy"),
        ("verify", "make smoke"),
        ("run_in", "/srv/ankh"),
    ] {
        log.push(Event::SettingSet {
            scope: ankh(),
            role: None,
            key: key.into(),
            value: Value::Text(value.into()),
            by: "person".into(),
        });
    }
    log.push(Event::SettingUnset {
        scope: ankh(),
        role: None,
        key: "verify".into(),
        by: "person".into(),
    });
    log.push(Event::SettingSet {
        scope: ankh(),
        role: None,
        key: "review_rounds".into(),
        value: Value::Number(4),
        by: "person".into(),
    });
    let (w, effects) = World::replay(&log);
    assert!(effects.is_empty(), "{effects:?}");
    let keys: Vec<&str> = w.settings.keys().map(|(_, _, k)| k.as_str()).collect();
    assert_eq!(keys, ["review_rounds"]);
    let i = id("ankh", "1");
    for key in crate::settings::RETIRED {
        assert_eq!(w.setting_text(&i, None, key), None, "{key}");
    }
}

/// ankh with the work folders `folders` (id and machine), one group refining three
/// at once, and issues ankh#1 and ankh#2 in milestone "Clocks", not yet planned.
fn machines(folders: &[(&str, &str)]) -> World {
    let mut events = vec![Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "t".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    }];
    events.extend(
        folders
            .iter()
            .map(|(folder, machine)| work_folder(folder, machine)),
    );
    events.push(Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 3,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    events.extend(["1", "2"].map(|key| Event::IssueSynced {
        issue: id("ankh", key),
        title: format!("ankh {key}"),
        milestone: Some(crate::ids::MilestoneId::new("Clocks")),
        depends_on: vec![],
        order: key.parse().unwrap_or_default(),
        closed: false,
    }));
    World {
        readers: Some(READERS.into()),
        ..World::replay(&events).0
    }
}

/// The daemon's readers' folder in the worlds of [`machines`].
const READERS: &str = "/srv/readers";

fn work_folder(folder: &str, machine: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(folder),
        project: ProjectId::new("ankh"),
        machine: MachineId::new(machine),
        path: format!("/srv/{folder}"),
        kind: Default::default(),
    }
}

const BOTH: [(&str, &str); 2] = [("a-local", "local"), ("b-mac", "mac")];

fn machine(w: &mut World, scope: Scope, role: Option<Role>, on: &str) -> Vec<Effect> {
    w.apply(&Event::SettingSet {
        scope,
        role,
        key: "machine".into(),
        value: Value::Text(on.into()),
        by: "person".into(),
    })
}

fn ankh() -> Scope {
    Scope::Project(ProjectId::new("ankh"))
}

fn task(key: &str) -> Scope {
    Scope::Task(id("ankh", key))
}

fn plan(w: &mut World, key: &str) -> Vec<Effect> {
    w.apply(&Event::PlanWritten {
        issue: id("ankh", key),
        plan: crate::model::Plan::default(),
    })
}

fn author(key: &str, folder: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: id("ankh", key),
        folder: Some(FolderId::new(folder)),
    }
}

/// The machine and folder path an agent of `role` on ankh#`key` would start in.
fn place_of(w: &World, role: Role, key: &str) -> Option<(String, String)> {
    let issue = id("ankh", key);
    let held = (role == Role::Author)
        .then(|| w.issues[&issue].folder.clone())
        .flatten();
    let launch = w.launch(&GroupId::new("watch"), role, &issue, held.as_ref())?;
    let path = launch.brief.folder?.display().to_string();
    Some((launch.machine.0, path))
}

fn at(machine: &str, folder: &str) -> Option<(String, String)> {
    Some((machine.into(), format!("/srv/{folder}")))
}

/// The readers' folder of ankh, on `machine`.
fn readers_on(machine: &str) -> Option<(String, String)> {
    Some((machine.into(), format!("{READERS}/ankh")))
}

#[test]
fn an_author_takes_a_folder_on_its_issues_machine_and_any_folder_without_one() {
    let mut w = machines(&BOTH);
    machine(&mut w, task("1"), None, "mac");
    assert_eq!(plan(&mut w, "1"), vec![author("1", "b-mac")]);
    assert_eq!(place_of(&w, Role::Author, "1"), at("mac", "b-mac"));
    // Without the setting, the first free folder, as before.
    assert_eq!(plan(&mut w, "2"), vec![author("2", "a-local")]);
    let mut w = machines(&[("a-mac", "mac"), ("b-local", "local")]);
    assert_eq!(plan(&mut w, "1"), vec![author("1", "a-mac")]);
}

/// The folders watch-mac (on mac) and watch-omit (local), both free; one group
/// holding WATCH-12 and WATCH-13, planned and depending on the open WATCH-11, with
/// WATCH-13 pinned to the Mac. `held` is planned first, pinned to this machine, so
/// it holds watch-omit.
fn pinned_below_unpinned(held: Option<&str>) -> World {
    let watch = ProjectId::new("watch");
    let mut events = vec![Event::ProjectAdded {
        project: watch.clone(),
        tracker: "t".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    }];
    for (folder, machine) in [("watch-mac", "mac"), ("watch-omit", "local")] {
        events.push(Event::FolderAdded {
            folder: FolderId::new(folder),
            project: watch.clone(),
            machine: MachineId::new(machine),
            path: format!("/srv/{folder}"),
            kind: Default::default(),
        });
    }
    events.push(Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![watch],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 4,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    let blocker = id("watch", "WATCH-11");
    events.extend(
        held.into_iter()
            .chain(["WATCH-11", "WATCH-12", "WATCH-13"])
            .enumerate()
            .map(|(order, key)| Event::IssueSynced {
                issue: id("watch", key),
                title: key.into(),
                milestone: None,
                depends_on: if matches!(key, "WATCH-12" | "WATCH-13") {
                    vec![blocker.clone()]
                } else {
                    vec![]
                },
                order: order as u64,
                closed: false,
            }),
    );
    let mut w = World::replay(&events).0;
    let pin = |w: &mut World, key: &str, on: &str| {
        machine(w, Scope::Task(id("watch", key)), None, on);
    };
    let ready = |w: &mut World, key: &str| {
        w.apply(&Event::PlanWritten {
            issue: id("watch", key),
            plan: crate::model::Plan::default(),
        })
    };
    if let Some(key) = held {
        pin(&mut w, key, "local");
        ready(&mut w, key);
        assert_eq!(
            w.folders[&FolderId::new("watch-omit")].holder,
            Some(id("watch", key))
        );
    }
    pin(&mut w, "WATCH-13", "mac");
    for key in ["WATCH-12", "WATCH-13"] {
        assert_eq!(ready(&mut w, key), vec![], "WATCH-11 is open");
    }
    w
}

/// Closes WATCH-11, which makes WATCH-12 and WATCH-13 startable at once.
fn close_blocker(w: &mut World) -> Vec<Effect> {
    w.apply(&Event::IssueSynced {
        issue: id("watch", "WATCH-11"),
        title: "WATCH-11".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        closed: true,
    })
}

fn watch_author(key: &str, folder: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: id("watch", key),
        folder: Some(FolderId::new(folder)),
    }
}

#[test]
fn an_unpinned_issue_leaves_a_pinned_issue_its_only_folder() {
    let mut w = pinned_below_unpinned(None);
    let effects = close_blocker(&mut w);
    let authors: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::StartAgent { .. }))
        .collect();
    assert_eq!(
        authors,
        [
            &watch_author("WATCH-12", "watch-omit"),
            &watch_author("WATCH-13", "watch-mac")
        ]
    );
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn an_unpinned_issue_still_takes_the_only_free_folder() {
    let mut w = pinned_below_unpinned(Some("WATCH-10"));
    let effects = close_blocker(&mut w);
    assert!(
        effects.contains(&watch_author("WATCH-12", "watch-mac")),
        "{effects:?}"
    );
    assert_eq!(
        w.machine_waits(),
        vec![crate::placement::Waiting {
            issue: id("watch", "WATCH-13"),
            machine: MachineId::new("mac"),
            none_in: None,
        }]
    );
}

#[test]
fn a_machine_for_one_role_or_one_task_wins_where_the_chain_says() {
    let mut w = machines(&BOTH);
    machine(&mut w, ankh(), None, "mac");
    machine(&mut w, ankh(), Some(Role::Reviewer), "local");
    // The author reads the value for every role, the reviewer its own.
    assert_eq!(plan(&mut w, "1"), vec![author("1", "b-mac")]);
    assert_eq!(place_of(&w, Role::Reviewer, "1"), readers_on("local"));
    assert_eq!(place_of(&w, Role::Arbiter, "1"), readers_on("mac"));
    // A value on the task is nearer than the project's, whatever its role.
    machine(&mut w, task("1"), None, "mac");
    assert_eq!(place_of(&w, Role::Reviewer, "1"), readers_on("mac"));
    let r = w
        .setting(&id("ankh", "1"), Some(Role::Reviewer), "machine")
        .expect("set");
    assert_eq!(r.level, Level::Task);
    // A role's value for the author alone leaves the reviewer on this machine.
    let mut w = machines(&BOTH);
    machine(&mut w, ankh(), Some(Role::Author), "mac");
    assert_eq!(plan(&mut w, "1"), vec![author("1", "b-mac")]);
    assert_eq!(w.machine_for(&id("ankh", "1"), Role::Reviewer), None);
    assert_eq!(place_of(&w, Role::Reviewer, "1"), readers_on("local"));
}

#[test]
fn a_reader_runs_in_the_readers_folder_on_its_machine_not_in_the_authors_folder_there() {
    let mut w = machines(&BOTH);
    machine(&mut w, ankh(), None, "mac");
    assert_eq!(plan(&mut w, "1"), vec![author("1", "b-mac")]);
    assert_eq!(place_of(&w, Role::Reviewer, "1"), readers_on("mac"));
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn an_issue_waits_ready_for_a_folder_on_its_machine_and_starts_when_one_is_released() {
    let mut w = machines(&[("a-local", "local"), ("b-mac", "mac"), ("c-local", "local")]);
    machine(&mut w, task("1"), None, "mac");
    machine(&mut w, task("2"), None, "mac");
    assert_eq!(plan(&mut w, "1"), vec![author("1", "b-mac")]);
    assert_eq!(plan(&mut w, "2"), vec![], "two local folders are free");
    let second = &w.issues[&id("ankh", "2")];
    assert_eq!((second.stage, &second.folder), (Stage::Ready, &None));
    assert!(
        w.folders
            .values()
            .all(|f| f.holder != Some(id("ankh", "2")))
    );
    assert!(w.missing().start.iter().all(|e| !matches!(
        e,
        Effect::StartAgent { issue, .. } if issue == &id("ankh", "2")
    )));
    assert_eq!(
        w.machine_waits(),
        vec![crate::placement::Waiting {
            issue: id("ankh", "2"),
            machine: MachineId::new("mac"),
            none_in: None,
        }]
    );
    // Another folder on this machine changes nothing.
    assert_eq!(w.apply(&work_folder("d-local", "local")), vec![]);
    // The first issue is closed, which releases the Mac folder.
    let effects = w.apply(&Event::IssueSynced {
        issue: id("ankh", "1"),
        title: "ankh 1".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        closed: true,
    });
    assert!(effects.contains(&author("2", "b-mac")), "{effects:?}");
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn a_machine_no_folder_is_on_keeps_the_author_waiting_and_starts_its_readers_there() {
    let mut w = machines(&BOTH);
    // The refiner: the issue is taken, and its refiner runs on that machine.
    let mut fresh = machines(&BOTH);
    let milestone = Scope::Milestone {
        of: ProjectId::new("ankh"),
        name: "Clocks".into(),
    };
    machine(&mut fresh, milestone, Some(Role::Refiner), "mac2");
    let effects = fresh.apply(&Event::IssueSynced {
        issue: id("ankh", "3"),
        title: "ankh 3".into(),
        milestone: Some(crate::ids::MilestoneId::new("Clocks")),
        depends_on: vec![],
        order: 3,
        closed: false,
    });
    assert_eq!(
        effects,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: id("ankh", "3"),
            folder: None,
        }]
    );
    assert_eq!(fresh.issues[&id("ankh", "3")].stage, Stage::Refining);
    assert_eq!(place_of(&fresh, Role::Refiner, "3"), readers_on("mac2"));
    assert!(
        fresh
            .machine_waits()
            .iter()
            .all(|w| w.issue != id("ankh", "3"))
    );

    // The author.
    machine(&mut w, task("1"), Some(Role::Author), "mac2");
    assert_eq!(plan(&mut w, "1"), vec![]);
    assert_eq!(w.issues[&id("ankh", "1")].stage, Stage::Ready);
    let waits = w.machine_waits();
    assert!(
        matches!(&waits[..], [w] if w.issue == id("ankh", "1") && w.none_in.is_some()),
        "{waits:?}"
    );

    // The reviewer and the arbiter start on that machine, in the readers' folder.
    let mut w = machines(&BOTH);
    set(&mut w, task("1"), None, "review_rounds", Value::Number(1));
    machine(&mut w, task("1"), Some(Role::Reviewer), "mac2");
    machine(&mut w, task("1"), Some(Role::Arbiter), "klatch");
    plan(&mut w, "1");
    let issue = id("ankh", "1");
    let review = w.apply(&Event::PullRequestReady {
        issue: issue.clone(),
        pull: Some("1".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    });
    assert_eq!(
        review,
        vec![Effect::StartReview {
            issue: issue.clone(),
            round: 1,
        }]
    );
    assert_eq!(place_of(&w, Role::Reviewer, "1"), readers_on("mac2"));
    assert_eq!(w.machine_waits(), vec![]);
    let ruled = w.apply(&Event::ReviewFinished {
        issue: issue.clone(),
        round: 1,
        verdict: Verdict::Block {
            points: vec!["fix it".into()],
        },
        failed: None,
        open: None,
    });
    assert!(
        ruled.contains(&Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Arbiter,
            issue,
            folder: None,
        }),
        "{ruled:?}"
    );
    assert_eq!(place_of(&w, Role::Arbiter, "1"), readers_on("klatch"));
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn an_issue_waiting_for_something_else_is_not_waiting_for_a_machine() {
    // One local folder, held: the second issue waits for a folder, with no setting.
    let mut w = machines(&[("a-local", "local")]);
    plan(&mut w, "1");
    assert_eq!(plan(&mut w, "2"), vec![]);
    assert_eq!(w.machine_waits(), vec![]);
    // A dependency is not done: that is what it waits for.
    let mut w = machines(&BOTH);
    w.apply(&Event::IssueSynced {
        issue: id("ankh", "2"),
        title: "ankh 2".into(),
        milestone: None,
        depends_on: vec![id("ankh", "1")],
        order: 2,
        closed: false,
    });
    machine(&mut w, task("2"), None, "mac2");
    machine(&mut w, task("2"), Some(Role::Refiner), "mac");
    plan(&mut w, "2");
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn an_issue_across_repositories_takes_all_its_folders_on_its_machine_or_none() {
    let project = |id: &str| Event::ProjectAdded {
        project: ProjectId::new(id),
        tracker: "t".into(),
        name: format!("city/{id}"),
        code_host: None,
        repo: None,
    };
    let folder = |folder: &str, repo: &str, machine: &str| Event::FolderAdded {
        folder: FolderId::new(folder),
        project: ProjectId::new(repo),
        machine: MachineId::new(machine),
        path: format!("/srv/{folder}"),
        kind: Default::default(),
    };
    let issue = id("guild", "1");
    let (mut w, _) = World::replay(&[
        project("ui"),
        project("api"),
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![ProjectId::new("ui"), ProjectId::new("api")],
            tracker: "t".into(),
            tracker_name: "GLD".into(),
        },
        folder("ui-local", "ui", "local"),
        folder("ui-mac", "ui", "mac"),
        folder("api-local", "api", "local"),
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: Vec::new(),
            areas: vec![ProjectId::new("guild")],
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            issue: issue.clone(),
            title: "Both".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            closed: false,
        },
    ]);
    machine(&mut w, Scope::Task(issue.clone()), None, "mac");
    let planned = w.apply(&Event::PlanWritten {
        issue: issue.clone(),
        plan: crate::model::Plan {
            repos: vec![ProjectId::new("ui"), ProjectId::new("api")],
            ..crate::model::Plan::default()
        },
    });
    // Both are free on this machine, but api has no folder on the Mac.
    assert_eq!(planned, vec![]);
    assert!(w.folders.values().all(|f| f.holder.is_none()));
    assert_eq!(w.machine_waits()[0].none_in, Some(ProjectId::new("api")));
    let effects = w.apply(&folder("api-mac", "api", "mac"));
    assert!(
        matches!(
            &effects[..],
            [Effect::StartAgent {
                role: Role::Author,
                ..
            }]
        ),
        "{effects:?}"
    );
    let held: Vec<&str> = w
        .folders
        .values()
        .filter(|f| f.holder.is_some())
        .map(|f| f.id.0.as_str())
        .collect();
    assert_eq!(held, ["api-mac", "ui-mac"]);
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn a_project_with_no_folder_runs_a_reader_here_or_on_the_machine_named() {
    let mut w = machines(&[]);
    let launch = |w: &World| {
        w.launch(
            &GroupId::new("watch"),
            Role::Refiner,
            &id("ankh", "1"),
            None,
        )
        .map(|l| l.machine.0)
    };
    assert_eq!(launch(&w).as_deref(), Some("local"));
    machine(&mut w, ankh(), None, "local");
    assert_eq!(launch(&w).as_deref(), Some("local"));
    machine(&mut w, ankh(), None, "mac");
    assert_eq!(launch(&w).as_deref(), Some("mac"));
    assert_eq!(place_of(&w, Role::Refiner, "1"), readers_on("mac"));
}

/// ankh#44 in milestone "Clocks" of ankh, which is in the area guild, being
/// refined by refiner-1.
fn refining() -> World {
    let ankh = ProjectId::new("ankh");
    let mut w = World::default();
    for event in [
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "t".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![ankh.clone()],
            tracker: String::new(),
            tracker_name: String::new(),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ankh],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            issue: id("ankh", "44"),
            title: "Mend the clock".into(),
            milestone: Some(crate::ids::MilestoneId::new("Clocks")),
            depends_on: vec![],
            order: 1,
            closed: false,
        },
        Event::AgentStarted {
            agent: AgentId::new("refiner-1"),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(id("ankh", "44")),
            machine: MachineId::new("morpork"),
            folder: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
            provider: None,
        },
    ] {
        w.apply(&event);
    }
    assert_eq!(w.issues[&id("ankh", "44")].stage, Stage::Refining);
    w
}

/// A value of each setting that is read from a project or an area only.
const FROM_PROJECT: [(&str, &str); 2] = [
    ("sync_every", "5"),
    ("investigate", "The clock tower is the Guild's"),
];

/// Why `key` is refused at `level`.
fn unread(key: &str, level: &str) -> String {
    format!(
        "{key} is not read at the {level} level, so a value there would have no effect; the \
         levels that read it are: project, area, global"
    )
}

fn set_command(target: &str, key: &str, value: &str) -> Command {
    Command::Set {
        target: Target::parse(target),
        role: None,
        key: key.into(),
        value: value.into(),
    }
}

fn unset_command(target: &str, key: &str) -> Command {
    Command::Unset {
        target: Target::parse(target),
        role: None,
        key: key.into(),
    }
}

/// A change as an older daemon logged it.
fn logged(target: &str, key: &str, value: Value, by: &str) -> Event {
    Event::SettingSet {
        scope: refining().scope_of(&Target::parse(target)).expect("known"),
        role: None,
        key: key.into(),
        value,
        by: by.into(),
    }
}

#[test]
fn a_setting_is_refused_at_a_level_that_never_reads_it() {
    let w = refining();
    for (target, level) in [("ankh#44", "task"), ("ankh:Clocks", "milestone")] {
        for (key, value) in FROM_PROJECT {
            assert_eq!(
                w.events(None, &set_command(target, key, value)),
                Err(unread(key, level)),
                "{target} {key}"
            );
        }
    }
    let plan = Command::Plan {
        issue: id("ankh", "44"),
        plan: crate::model::Plan {
            checks: vec![crate::model::Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            repos: Vec::new(),
            settings: [("sync_every".to_string(), Value::Number(5))].into(),
        },
    };
    assert_eq!(
        w.events(Some(&AgentId::new("refiner-1")), &plan),
        Err(format!(
            "the plan's settings: {}",
            unread("sync_every", "task")
        ))
    );
    assert_eq!(w.issues[&id("ankh", "44")].stage, Stage::Refining);
    // A log that already holds such values replays with all of them.
    let text = |t: &str| Value::Text(t.into());
    let old = [
        logged("ankh#44", "sync_every", Value::Number(5), "refiner-1"),
        logged("ankh:Clocks", "sync_every", Value::Number(7), "person"),
        logged("ankh#44", "investigate", text("the tower"), "person"),
        logged("ankh:Clocks", "investigate", text("the bells"), "person"),
    ];
    let (replayed, _) = World::replay(&old);
    let kept: Vec<String> = replayed
        .settings
        .iter()
        .map(|((scope, _, key), e)| format!("{scope} {key} {}", e.value))
        .collect();
    assert_eq!(
        kept,
        [
            "ankh:Clocks investigate the bells",
            "ankh:Clocks sync_every 7",
            "ankh#44 investigate the tower",
            "ankh#44 sync_every 5",
        ]
    );
}

#[test]
fn a_setting_is_accepted_at_the_levels_that_read_it() {
    let w = refining();
    let refiner = AgentId::new("refiner-1");
    // The refiner's own issue, at a step where it may set what agents set.
    assert_eq!(
        w.events(Some(&refiner), &set_command("ankh#44", "sync_every", "5")),
        Err(unread("sync_every", "task"))
    );
    // That only a person sets it comes before the level.
    let why = w
        .events(
            Some(&refiner),
            &set_command("ankh#44", "investigate", "the tower"),
        )
        .expect_err("an agent");
    assert!(
        why.starts_with("only a person sets investigate, because "),
        "{why}"
    );
    for target in ["ankh", "guild", "global"] {
        for (key, value) in FROM_PROJECT {
            let set = w.events(None, &set_command(target, key, value));
            assert!(set.is_ok(), "{target} {key}: {set:?}");
        }
    }
    // Every other setting is read at every level, but what one issue's agents
    // run and what one repository holds.
    for spec in crate::settings::specs() {
        let levels: Vec<&str> = spec.levels.iter().map(|l| l.name()).collect();
        let want: &[&str] = if FROM_PROJECT.iter().any(|(key, _)| *key == spec.key) {
            &["project", "area", "global"]
        } else if ["runtime", "model", "effort"].contains(&spec.key) {
            // Its group's agent says, else one issue's own value (decision 125).
            &["task"]
        } else if ["webhook_channel", "setup", "brief", "notify"].contains(&spec.key) {
            // A channel carries one repository's deliveries; a setup command and
            // a brief text are in one repository's own file; a webhook takes
            // one repository's notices.
            &["project"]
        } else {
            &["task", "milestone", "project", "area", "global"]
        };
        assert_eq!(levels, want, "{}", spec.key);
    }
    // A channel carries one repository's deliveries: it is set for a project alone.
    let channel = |target: &str| {
        w.events(
            None,
            &set_command(
                target,
                "webhook_channel",
                "https://channel.example.com/watch",
            ),
        )
    };
    assert!(channel("ankh").is_ok());
    for (target, level) in [("guild", "area"), ("global", "global"), ("ankh#44", "task")] {
        assert_eq!(
            channel(target),
            Err(format!(
                "webhook_channel is not read at the {level} level, so a value there would have \
                 no effect; the levels that read it are: project"
            )),
            "{target}"
        );
    }
    for target in ["ankh#44", "ankh:Clocks"] {
        let set = w.events(None, &set_command(target, "ci_every", "5"));
        assert!(set.is_ok(), "{target}: {set:?}");
    }
}

#[test]
fn an_unread_level_value_from_the_log_can_be_unset() {
    let mut w = refining();
    w.apply(&logged(
        "ankh#44",
        "sync_every",
        Value::Number(5),
        "refiner-1",
    ));
    w.apply(&logged(
        "ankh:Clocks",
        "investigate",
        Value::Text("the bells".into()),
        "person",
    ));
    assert_eq!(w.settings.len(), 2);
    for (target, key) in [("ankh#44", "sync_every"), ("ankh:Clocks", "investigate")] {
        let events = w
            .events(None, &unset_command(target, key))
            .expect("accepted");
        assert!(
            matches!(events.as_slice(), [Event::SettingUnset { key: k, .. }] if k == key),
            "{events:?}"
        );
        for event in events {
            w.apply(&event);
        }
    }
    assert!(w.settings.is_empty(), "{:?}", w.settings);
}

#[test]
fn the_listing_passes_over_a_value_at_a_level_that_never_reads_it() {
    let mut w = refining();
    for event in [
        logged("ankh#44", "sync_every", Value::Number(5), "refiner-1"),
        logged("ankh:Clocks", "sync_every", Value::Number(7), "person"),
        logged(
            "ankh#44",
            "investigate",
            Value::Text("the tower".into()),
            "person",
        ),
    ] {
        w.apply(&event);
    }
    let listed = crate::text::settings(&w, &Target::parse("ankh#44"), None).expect("known");
    let line = |key: &str| {
        listed
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .find(|words| words.first() == Some(&key))
            .map(|words| words.join(" "))
    };
    assert_eq!(
        line("sync_every").as_deref(),
        Some("sync_every 60 built in")
    );
    assert_eq!(line("investigate"), None, "{listed}");
    assert_eq!(
        w.source_number(&ProjectId::new("ankh"), "sync_every"),
        60,
        "what the project is synced at"
    );
    // A person can still find each value, to unset it.
    let status = crate::text::text(&w, &Default::default());
    for held in [
        "  ankh#44: sync_every = 5, set by refiner-1\n",
        "  ankh:Clocks: sync_every = 7, set by person\n",
    ] {
        assert!(status.contains(held), "{status}");
    }
}

/// ankh#44 being refined, in a build whose runtimes say what they take, with
/// group watch's author on `runtime` with `model`. The core names no runtime,
/// so they are stand-ins: alpha takes opus, sonnet and haiku with an effort from
/// low to max; beta takes any gpt- model with one from minimal to xhigh; gamma
/// takes any model and no effort.
fn on_runtimes(runtime: &str, model: &str) -> World {
    let mut w = refining();
    let takes = |models: &[&str], efforts: &[&str]| crate::settings::Takes {
        models: models.iter().map(ToString::to_string).collect(),
        efforts: efforts.iter().map(ToString::to_string).collect(),
        permissions: Vec::new(),
        providers: Vec::new(),
    };
    w.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into(), "beta".into(), "gamma".into()],
            default: Some("alpha".into()),
            takes: [
                (
                    "alpha".to_string(),
                    takes(
                        &["opus", "sonnet", "haiku"],
                        &["low", "medium", "high", "xhigh", "max"],
                    ),
                ),
                (
                    "beta".to_string(),
                    takes(&["gpt-*"], &["minimal", "low", "medium", "high", "xhigh"]),
                ),
                ("gamma".to_string(), takes(&[], &[])),
            ]
            .into(),
        },
    );
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: [(
            Role::Author,
            crate::model::AgentSpec {
                id: "coder".into(),
                runtime: runtime.into(),
                model: model.into(),
                effort: None,
                provider: None,
                aws_region: None,
                background_model: None,
            },
        )]
        .into(),
    });
    w
}

/// ankh#44's plan, with `settings`.
fn plan_with(settings: &[(&str, &str)]) -> Command {
    Command::Plan {
        issue: id("ankh", "44"),
        plan: crate::model::Plan {
            checks: vec![crate::model::Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            repos: Vec::new(),
            settings: settings
                .iter()
                .map(|(k, v)| (k.to_string(), Value::Text(v.to_string())))
                .collect(),
        },
    }
}

#[test]
fn a_plans_model_reaches_an_author_whose_runtime_takes_it_and_is_refused_for_one_that_does_not() {
    let refiner = AgentId::new("refiner-1");
    let opus = plan_with(&[("model", "opus"), ("effort", "high")]);
    // The author runs alpha, which takes opus and high: both reach it.
    let mut w = on_runtimes("alpha", "sonnet");
    for event in w.events(Some(&refiner), &opus).expect("accepted") {
        w.apply(&event);
    }
    assert!(w.settings.contains_key(&(
        Scope::Task(id("ankh", "44")),
        Some(Role::Author),
        "model.alpha".to_string()
    )));
    let brief = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &id("ankh", "44"),
            None,
        )
        .expect("known")
        .brief;
    assert_eq!(
        (brief.runtime, brief.model, brief.effort),
        (
            Some("alpha".into()),
            Some("opus".into()),
            Some("high".into())
        )
    );
    // The author runs beta, which takes no opus: the plan is refused, by its
    // check as by its events, and nothing of it is recorded.
    let w = on_runtimes("beta", "gpt-x");
    let before = w.clone();
    let refused = "the plan's settings: the author of ankh#44 runs beta: opus is not a model \
                   beta takes; it takes gpt-*";
    assert_eq!(w.events(Some(&refiner), &opus), Err(refused.into()));
    assert_eq!(w.check(Some(&refiner), &opus), Err(refused.into()));
    assert_eq!(w, before);
    assert_eq!(w.issues[&id("ankh", "44")].stage, Stage::Refining);
    // Nor an effort it does not take; ones it takes are accepted.
    assert_eq!(
        w.events(Some(&refiner), &plan_with(&[("effort", "max")])),
        Err(
            "the plan's settings: the author of ankh#44 runs beta: max is not an effort beta \
             takes; it takes minimal, low, medium, high, xhigh"
                .into()
        )
    );
    let events = w
        .events(
            Some(&refiner),
            &plan_with(&[("model", "gpt-y"), ("effort", "xhigh")]),
        )
        .expect("accepted");
    assert!(
        matches!(&events[..], [
            Event::SettingSet { key: effort, .. },
            Event::SettingSet { key: model, .. },
            Event::PlanWritten { .. },
        ] if effort == "effort" && model == "model.beta"),
        "{events:?}"
    );
    // A person's set for the issue is held to the same.
    assert_eq!(
        w.events(None, &set_command("ankh#44", "model", "opus")),
        Err(
            "the author of ankh#44 runs beta: opus is not a model beta takes; it takes gpt-*"
                .into()
        )
    );
    // A runtime that takes no effort refuses one.
    let w = on_runtimes("gamma", "anything");
    assert_eq!(
        w.events(Some(&refiner), &plan_with(&[("effort", "low")])),
        Err("the plan's settings: the author of ankh#44 runs gamma: gamma takes no effort".into())
    );
}

#[test]
fn notify_is_a_persons_to_set_for_a_project_and_names_a_variable_or_a_file() {
    let w = refining();
    for value in ["env:HOOK", "file:/home/vimes/.config/temet-work/hook"] {
        let set = w.events(None, &set_command("ankh", "notify", value));
        assert!(set.is_ok(), "{value}: {set:?}");
    }
    let literal = "https://hooks.example.com/services/T0/B0/k3y";
    let why = w
        .events(None, &set_command("ankh", "notify", literal))
        .expect_err("a literal address");
    assert!(why.contains("env:NAME or file:PATH"), "{why}");
    assert!(
        !why.contains(literal),
        "the refusal repeats the address: {why}"
    );
    for target in ["ankh", "ankh#44"] {
        let why = w
            .events(
                Some(&AgentId::new("refiner-1")),
                &set_command(target, "notify", "env:HOOK"),
            )
            .expect_err("an agent");
        assert!(
            why.starts_with("only a person sets notify, because "),
            "{why}"
        );
    }
    assert_eq!(
        w.events(None, &set_command("global", "notify", "env:HOOK")),
        Err(
            "notify is not read at the global level, so a value there would have no effect; \
             the levels that read it are: project"
                .into()
        )
    );
}

/// The settings that say where an agent's model calls go, with a value each.
const WHERE_CALLS_GO: [(&str, &str); 3] = [
    ("provider", "cloud"),
    ("aws_region", "ankh-east-1"),
    ("background_model", "cloud.haiku"),
];

/// [`refining`] with runtimes whose providers are stand-ins, as on
/// [`on_runtimes`]: alpha calls `home`, its first, or `cloud`; beta takes no
/// provider and calls its own. The group's author runs `author`, its refiner
/// alpha with no provider of its own.
fn on_providers(author: crate::model::AgentSpec) -> World {
    let mut w = refining();
    let takes = |providers: &[&str]| crate::settings::Takes {
        providers: providers.iter().map(ToString::to_string).collect(),
        ..Default::default()
    };
    w.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into(), "beta".into()],
            default: Some("alpha".into()),
            takes: [
                ("alpha".to_string(), takes(&["home", "cloud"])),
                ("beta".to_string(), takes(&[])),
            ]
            .into(),
        },
    );
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: [
            (Role::Author, author),
            (Role::Refiner, spec("alpha", None, None, None)),
        ]
        .into(),
    });
    w
}

/// A group's agent of `runtime` with these provider, region and background
/// model.
fn spec(
    runtime: &str,
    provider: Option<&str>,
    aws_region: Option<&str>,
    background_model: Option<&str>,
) -> crate::model::AgentSpec {
    crate::model::AgentSpec {
        id: format!("{runtime}-agent"),
        runtime: runtime.into(),
        model: "sonnet".into(),
        effort: None,
        provider: provider.map(String::from),
        aws_region: aws_region.map(String::from),
        background_model: background_model.map(String::from),
    }
}

/// Where `role` on ankh#44 sends its model calls, as its launch says:
/// provider, region and background model.
fn calls_go(w: &World, role: Role) -> (Option<String>, Option<String>, Option<String>) {
    let brief = w
        .launch(&GroupId::new("watch"), role, &id("ankh", "44"), None)
        .expect("known")
        .brief;
    (brief.provider, brief.aws_region, brief.background_model)
}

fn some(values: (&str, &str, &str)) -> (Option<String>, Option<String>, Option<String>) {
    (
        Some(values.0.into()),
        Some(values.1.into()),
        Some(values.2.into()),
    )
}

#[test]
fn where_model_calls_go_is_set_at_every_level_for_every_role_or_one() {
    let issue = id("ankh", "44");
    for (target, level) in [
        ("global", Level::Global),
        ("guild", Level::Area),
        ("ankh", Level::Project),
        ("ankh:Clocks", Level::Milestone),
        ("ankh#44", Level::Task),
    ] {
        for role in [None, Some(Role::Refiner)] {
            let mut w = on_providers(spec("alpha", None, None, None));
            for (key, value) in WHERE_CALLS_GO {
                let set = Command::Set {
                    target: Target::parse(target),
                    role,
                    key: key.into(),
                    value: value.into(),
                };
                for event in w.events(None, &set).expect("a person's set") {
                    w.apply(&event);
                }
                let r = w.setting(&issue, Some(Role::Refiner), key).expect("set");
                assert_eq!(
                    (r.value, r.level),
                    (Value::Text(value.into()), level),
                    "{key} at {target} for {role:?}"
                );
                // A value for the refiner is the refiner's only.
                assert_eq!(
                    w.setting(&issue, Some(Role::Author), key).is_some(),
                    role.is_none(),
                    "{key} at {target} for {role:?}"
                );
            }
            assert_eq!(
                calls_go(&w, Role::Refiner),
                some(("cloud", "ankh-east-1", "cloud.haiku")),
                "at {target} for {role:?}"
            );
        }
    }
}

#[test]
fn a_provider_no_runtime_takes_is_refused_naming_those_taken() {
    let w = on_providers(spec("alpha", None, None, None));
    for target in ["global", "ankh", "ankh#44"] {
        assert_eq!(
            w.events(None, &set_command(target, "provider", "foo")),
            Err(
                "provider \"foo\" is taken by no runtime in this build; they take: home, cloud"
                    .into()
            ),
            "{target}"
        );
    }
    // A region and a background model are any text.
    for (key, value) in WHERE_CALLS_GO {
        assert!(
            w.events(None, &set_command("global", key, value)).is_ok(),
            "{key}"
        );
    }
}

#[test]
fn a_refiner_may_not_say_where_model_calls_go() {
    let w = on_providers(spec("alpha", None, None, None));
    let refiner = AgentId::new("refiner-1");
    for (key, value) in WHERE_CALLS_GO {
        let why = w
            .events(Some(&refiner), &plan_with(&[(key, value)]))
            .expect_err("a refiner's plan is refused");
        assert!(
            why.contains(key) && why.contains("model calls"),
            "{key}: {why}"
        );
        let why = w
            .events(Some(&refiner), &set_command("ankh#44", key, value))
            .expect_err("a refiner's set is refused");
        assert!(why.contains("model calls"), "{key}: {why}");
    }
}

#[test]
fn a_setting_beats_the_agents_provider_which_beats_the_runtimes_first() {
    // No setting, no provider of its own: the runtime's first, with no region
    // or background model.
    let w = on_providers(spec("alpha", None, None, None));
    assert_eq!(
        calls_go(&w, Role::Author),
        (Some("home".into()), None, None)
    );
    let chosen = w.chosen(
        &GroupId::new("watch"),
        Role::Author,
        Some(&id("ankh", "44")),
    );
    assert!(!chosen.provider_set);
    // The agent's own, with no value in the chain.
    let w = on_providers(spec(
        "alpha",
        Some("cloud"),
        Some("ankh-west-2"),
        Some("cloud.small"),
    ));
    assert_eq!(
        calls_go(&w, Role::Author),
        some(("cloud", "ankh-west-2", "cloud.small"))
    );
    // A global value beats an agent's own.
    let mut w = on_providers(spec("alpha", Some("cloud"), Some("ankh-west-2"), None));
    for (key, value) in [("provider", "home"), ("aws_region", "ankh-east-1")] {
        for event in w
            .events(None, &set_command("global", key, value))
            .expect("set")
        {
            w.apply(&event);
        }
    }
    assert_eq!(
        calls_go(&w, Role::Author),
        (Some("home".into()), Some("ankh-east-1".into()), None)
    );
    let chosen = w.chosen(
        &GroupId::new("watch"),
        Role::Author,
        Some(&id("ankh", "44")),
    );
    assert!(chosen.provider_set, "a setting gave it");
}

#[test]
fn a_refiners_provider_is_its_own_and_the_author_keeps_the_agents() {
    let mut w = on_providers(spec("alpha", None, None, None));
    let set = Command::Set {
        target: Target::Global,
        role: Some(Role::Refiner),
        key: "provider".into(),
        value: "cloud".into(),
    };
    for event in w.events(None, &set).expect("set") {
        w.apply(&event);
    }
    assert_eq!(calls_go(&w, Role::Refiner).0.as_deref(), Some("cloud"));
    assert_eq!(calls_go(&w, Role::Author).0.as_deref(), Some("home"));
}

#[test]
fn a_runtime_that_takes_no_provider_calls_its_own_whatever_the_setting_says() {
    let mut w = on_providers(spec("beta", None, None, None));
    for (key, value) in WHERE_CALLS_GO {
        for event in w
            .events(None, &set_command("global", key, value))
            .expect("set")
        {
            w.apply(&event);
        }
    }
    // The author runs beta: none of the three reach it.
    assert_eq!(calls_go(&w, Role::Author), (None, None, None));
    // The refiner runs alpha, which takes them.
    assert_eq!(
        calls_go(&w, Role::Refiner),
        some(("cloud", "ankh-east-1", "cloud.haiku"))
    );
}
