//! A setting changes behaviour for exactly the scope it names.

pub(crate) use temet_work_world::fixture::world_settings_scope::{
    blocked, id, name_agents, set, working,
};

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::event::Event;
use crate::ids::{GroupId, MachineId};
use crate::settings::{Scope, Target, Value};

#[test]
fn review_rounds_starts_and_notify_reach_only_what_they_are_set_for() {
    notify_is_a_persons_to_set_for_a_project_and_names_a_variable_or_a_file();
}

#[test]
fn a_model_or_runtime_reaches_only_the_agents_and_runtimes_it_is_set_for() {
    a_runtime_or_model_a_person_set_on_a_project_before_agents_is_not_read_and_set_refuses_one_there();
    a_plain_model_keeps_the_runtime_it_was_written_for();
    a_plans_model_reaches_an_author_whose_runtime_takes_it_and_is_refused_for_one_that_does_not();
}

#[test]
fn with_no_settings_the_codes_values_hold_and_an_older_logs_retired_settings_replay_as_nothing() {
    an_old_role_value_for_a_setting_not_read_per_role_replays_as_nothing();
}

#[test]
fn a_setting_is_taken_listed_and_unset_only_at_the_levels_that_read_it() {
    a_setting_is_refused_at_a_level_that_never_reads_it();
    a_setting_is_accepted_at_the_levels_that_read_it();
    an_unread_level_value_from_the_log_can_be_unset();
    the_listing_passes_over_a_value_at_a_level_that_never_reads_it();
}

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
            accounts: Vec::new(),
            resumes: Vec::new(),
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
                    escalate_to: None,
                },
            )]
            .into(),
        },
        Event::SettingSet {
            scope: Scope::Project(ankh.clone()),
            role: None,
            key: "model".into(),
            value: text("haiku"),
            by: crate::settings::FILE.into(),
        },
        Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("refiner-1"),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(issue.clone()),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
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
            ..Default::default()
        },
    };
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
    let set = |role: Option<Role>, value: &str| Command::Set {
        guard: crate::version::Guard::FORCE,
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
    run(&mut w, None, set(Some(Role::Author), "alpha"));
    assert_eq!(author(&w).as_deref(), Some("opus"));
}

fn an_old_role_value_for_a_setting_not_read_per_role_replays_as_nothing() {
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
    assert_eq!(w.old_review_rounds(&issue), 3);
    let status = crate::text::text(&w, &Default::default());
    assert!(!status.contains("review_rounds"), "{status}");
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
            labels: None,
            issue: id("ankh", "44"),
            title: "Mend the clock".into(),
            milestone: Some(crate::ids::MilestoneId::new("Clocks")),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("refiner-1"),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(id("ankh", "44")),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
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
        guard: crate::version::Guard::FORCE,
        target: Target::parse(target),
        role: None,
        key: key.into(),
        value: value.into(),
    }
}

fn unset_command(target: &str, key: &str) -> Command {
    Command::Unset {
        guard: crate::version::Guard::FORCE,
        target: Target::parse(target),
        role: None,
        key: key.into(),
    }
}

/// A change as an older daemon logged it.
fn logged(target: &str, key: &str, value: Value, by: &str) -> Event {
    Event::SettingSet {
        scope: crate::settings::scope_of(&refining(), &Target::parse(target)).expect("known"),
        role: None,
        key: key.into(),
        value,
        by: by.into(),
    }
}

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
            ..Default::default()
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

fn a_setting_is_accepted_at_the_levels_that_read_it() {
    let w = refining();
    let refiner = AgentId::new("refiner-1");
    assert_eq!(
        w.events(Some(&refiner), &set_command("ankh#44", "sync_every", "5")),
        Err(unread("sync_every", "task"))
    );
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
    for spec in crate::settings::specs() {
        let levels: Vec<&str> = spec.levels.iter().map(|l| l.name()).collect();
        let want: &[&str] = if FROM_PROJECT.iter().any(|(key, _)| *key == spec.key) {
            &["project", "area", "global"]
        } else if ["runtime", "model", "effort"].contains(&spec.key) {
            &["task"]
        } else if spec.key == "brief" {
            &["task", "project"]
        } else if [
            "webhook_channel",
            "setup",
            "notify",
            "case_test",
            "worktree_cap",
            "warm",
            "warm_life",
            "image_branch",
        ]
        .contains(&spec.key)
        {
            &["project"]
        } else if [
            "summary_model",
            "summaries_per_hour",
            "keep_agent_changes",
            "keep_writes",
        ]
        .contains(&spec.key)
        {
            &["global"]
        } else {
            &["task", "milestone", "project", "area", "global"]
        };
        assert_eq!(levels, want, "{}", spec.key);
    }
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
    let status = crate::text::text(&w, &Default::default());
    for held in [
        "  ankh#44: sync_every = 5, set by refiner-1\n",
        "  ankh:Clocks: sync_every = 7, set by person\n",
    ] {
        assert!(status.contains(held), "{status}");
    }
}

/// ankh#44 being refined, with group watch's author on `runtime` with `model`,
/// in a build of stand-in runtimes: alpha takes opus, sonnet and haiku; beta any
/// gpt- model; gamma any model and no effort.
fn on_runtimes(runtime: &str, model: &str) -> World {
    let mut w = refining();
    let takes = |models: &[&str], efforts: &[&str]| crate::settings::Takes {
        models: models.iter().map(ToString::to_string).collect(),
        efforts: efforts.iter().map(ToString::to_string).collect(),
        permissions: Vec::new(),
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
            accounts: Vec::new(),
            resumes: Vec::new(),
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
                escalate_to: None,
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
            ..Default::default()
        },
    }
}

fn a_plans_model_reaches_an_author_whose_runtime_takes_it_and_is_refused_for_one_that_does_not() {
    let refiner = AgentId::new("refiner-1");
    let opus = plan_with(&[("model", "opus"), ("effort", "high")]);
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
    let w = on_runtimes("beta", "gpt-x");
    let before = w.clone();
    let refused = "the plan's settings: the author of ankh#44 runs beta: opus is not a model \
                   beta takes; it takes gpt-*";
    assert_eq!(w.events(Some(&refiner), &opus), Err(refused.into()));
    assert_eq!(w.check(Some(&refiner), &opus), Err(refused.into()));
    assert_eq!(w, before);
    assert_eq!(w.issues[&id("ankh", "44")].stage, Stage::Refining);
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
    assert_eq!(
        w.events(None, &set_command("ankh#44", "model", "opus")),
        Err(
            "the author of ankh#44 runs beta: opus is not a model beta takes; it takes gpt-*"
                .into()
        )
    );
    let w = on_runtimes("gamma", "anything");
    assert_eq!(
        w.events(Some(&refiner), &plan_with(&[("effort", "low")])),
        Err("the plan's settings: the author of ankh#44 runs gamma: gamma takes no effort".into())
    );
}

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
