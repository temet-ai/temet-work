//! Settings at every level, from global down to one task, built from
//! `SettingSet` and `SettingUnset` events, and the resolver that answers what a
//! setting is for an issue and role, and which level set it.

use temet_work_model::settings::model_runtime;
pub use temet_work_model::settings::recorded_role;
pub use temet_work_model::settings::{
    Agents, BRIEF_TEXT_BYTES, COMPACT_AT, Choice, DEFAULT_IMAGE_BRANCH, EFFORT_CAP, Entry, FILE,
    IMAGE_BRANCH, KEEP_AGENT_CHANGES, KEEP_WRITES, Key, Kind, Level, MAIN_SCORES, NOTIFY, RETIRED,
    Resolved, SPECS, ScheduleDefaults, Scope, SettingRow, Source, Spec, Takes, Target, Value,
    builtin, check_branch, check_level, check_role, check_value, glob, parse_value, ratio_milli,
    retired, role_at, spec, specs,
};

use crate::ids::{IssueId, ProjectId};
use crate::model::Role;
use crate::world::World;

/// Refuses a value that names a service this build does not have, or a
/// model for a runtime it does not have, and says which ones it has.
pub fn check_choice(world: &World, key: &str, value: &Value) -> Result<(), String> {
    check_model_runtime(world, key)?;
    crate::accounts::check_accounts(world, key, &value.to_string())?;
    crate::variants::check_variants(world, key, &value.to_string())?;
    if key == EFFORT_CAP {
        return check_effort_anywhere(world, key, value);
    }
    let Some(choice) = world.catalog.get(key) else {
        return Ok(());
    };
    match value {
        Value::Text(t) if choice.allowed.iter().any(|a| a == t) => Ok(()),
        _ => Err(format!(
            "{key} \"{value}\" is not in this build; this build has: {}",
            choice.listed()
        )),
    }
}

/// Refuses an effort no runtime of this build takes, when some take one: a
/// cap no runtime names would never be reached.
fn check_effort_anywhere(world: &World, key: &str, value: &Value) -> Result<(), String> {
    let Some(c) = world.catalog.get("runtime") else {
        return Ok(());
    };
    let efforts: std::collections::BTreeSet<&str> = c
        .takes
        .values()
        .flat_map(|t| t.efforts.iter().map(String::as_str))
        .collect();
    let v = value.to_string();
    if efforts.is_empty() || efforts.contains(v.as_str()) {
        return Ok(());
    }
    Err(format!(
        "{key} \"{v}\" is no effort a runtime of this build takes; they take: {}",
        efforts.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

/// Refuses a `model.<runtime>` key whose runtime this build does not have.
pub(crate) fn check_model_runtime(world: &World, key: &str) -> Result<(), String> {
    match (model_runtime(key), world.catalog.get("runtime")) {
        (Some(runtime), Some(c)) if !c.allowed.iter().any(|a| a == runtime) => Err(format!(
            "{key} is for runtime \"{runtime}\", which is not in this build; \
                 this build has: {}",
            c.listed()
        )),
        _ => Ok(()),
    }
}

/// The key a change of `key` at `scope` for `role` is recorded under: a plain
/// `model` is bound to the global runtime ([`World::bound_key`]), and refused
/// where the runtime in effect there is another.
pub fn model_key(
    world: &World,
    scope: &Scope,
    role: Option<Role>,
    key: &str,
) -> Result<String, String> {
    if let Scope::Task(issue) = scope
        && (key == "model" || model_runtime(key).is_some())
    {
        return task_model_key(world, issue, role, key);
    }
    let bound = world.bound_key(key);
    if bound == key {
        return Ok(bound);
    }
    let global = world.global_runtime().map(|r| r.to_string());
    let here = world
        .resolve(scope, role, "runtime")
        .map(|r| r.value.to_string());
    match (here, global) {
        (Some(here), Some(global)) if here != global => {
            let who =
                role.map_or_else(|| "every role".to_string(), |r| format!("the {}", r.name()));
            let at = match scope {
                Scope::Global => "globally".to_string(),
                other => format!("at {other}"),
            };
            Err(format!(
                "a plain model is the global runtime's ({global}), and {who} runs \
                     {here} {at}: name the runtime, as model.{here}"
            ))
        }
        _ => Ok(bound),
    }
}

/// The runtimes of `issue`'s reviewers with the reviewers that run each, when `role` is
/// theirs and routes give them more than one.
fn reviewers_differ(
    world: &World,
    issue: &IssueId,
    role: Option<Role>,
) -> Option<std::collections::BTreeMap<String, Vec<String>>> {
    (role == Some(Role::Reviewer))
        .then(|| world.reviewer_runtimes(issue))
        .filter(|runs| runs.len() > 1)
}

/// `runs` in words: `hex (vimes, angua) and octavo (carrot)`.
fn running(runs: &std::collections::BTreeMap<String, Vec<String>>) -> String {
    let each = runs
        .iter()
        .map(|(runtime, seats)| format!("{runtime} ({})", seats.join(", ")));
    each.collect::<Vec<_>>().join(" and ")
}

/// The key one issue's model for `role` is recorded under, checked against
/// what that agent's runtime takes.
fn task_model_key(
    world: &World,
    issue: &IssueId,
    role: Option<Role>,
    key: &str,
) -> Result<String, String> {
    if let Some(runs) = reviewers_differ(world, issue, role) {
        return match model_runtime(key) {
            Some(named) if runs.contains_key(named) => Ok(key.to_string()),
            named => Err(format!(
                "the reviewers of {issue} run {}: {} takes a model for one of those runtimes, \
                 as model.{}",
                running(&runs),
                named.map_or_else(
                    || format!("a plain {key}"),
                    |_| format!("{key} reaches none; set")
                ),
                runs.keys().next().map_or("", String::as_str)
            )),
        };
    }
    let runs = world.task_runtime(issue, role);
    let runtime = match (model_runtime(key), &runs) {
        (Some(named), Some(runs)) if named != runs => {
            let who = role.map_or("author", Role::name);
            return Err(format!(
                "{key} is for {named}, and the {who} of {issue} runs {runs}: name the \
                     model as model.{runs}, or a plain model"
            ));
        }
        (Some(named), _) => named.to_string(),
        (None, Some(runs)) => runs.clone(),
        (None, None) => return Ok(key.to_string()),
    };
    Ok(format!("model.{runtime}"))
}

/// Refuses `value` for one issue's `key` when the runtime the agent of
/// `role` runs does not take it: a model or an effort.
pub fn check_task_value(
    world: &World,
    issue: &IssueId,
    role: Option<Role>,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    if key == "effort"
        && let Some(runs) = reviewers_differ(world, issue, role)
        && let Some(c) = world.catalog.get("runtime")
    {
        for (runtime, seats) in &runs {
            if let Some(takes) = c.takes.get(runtime) {
                takes
                    .check_effort(runtime, &value.to_string())
                    .map_err(|e| {
                        format!(
                            "the reviewers of {issue} run {}, and one effort reaches all of \
                             them: {e}; give {} another agent in its [[route]] instead",
                            running(&runs),
                            seats.join(", ")
                        )
                    })?;
            }
        }
        return Ok(());
    }
    let Some(runtime) = model_runtime(key)
        .map(String::from)
        .or_else(|| world.task_runtime(issue, role))
    else {
        return Ok(());
    };
    let Some(takes) = world
        .catalog
        .get("runtime")
        .and_then(|c| c.takes.get(&runtime))
    else {
        return Ok(());
    };
    let who = role.map_or("author", Role::name);
    let why = match key {
        "effort" => takes.check_effort(&runtime, &value.to_string()),
        k if k == "model" || model_runtime(k).is_some() => {
            takes.check_model(&runtime, &value.to_string())
        }
        _ => Ok(()),
    };
    why.map_err(|e| format!("the {who} of {issue} runs {runtime}: {e}"))
}

#[cfg(test)]
mod level {
    pub(crate) use temet_work_world::fixture::settings_level::world;
    pub use temet_work_world::fixture::settings_level::{base, set};

    use crate::command::Commands as _;

    use super::*;

    #[test]
    fn each_setting_says_whether_it_is_read_per_role_and_a_wrong_permission_or_kind_is_refused() {
        {
            let per = [
                "runtime",
                "model",
                "effort",
                "runner",
                "machine",
                "account",
                "variant",
                "permission",
                "remind_after",
                "reminders",
                "starts",
                "compact_at",
                "subagent_model",
                "sandbox",
                "sandbox_hosts",
                "review_requests",
                "brief",
            ];
            let every = [
                "unpushed_wait",
                "ci",
                "merge",
                "merged_by",
                "sync_every",
                "worktree_cap",
                "warm",
                "warm_life",
                "ci_every",
                "effort_cap",
                "context_budget",
                "fresh_at",
                "trial_issues",
                "replay_budget",
                "analyse_every",
                "analyst_budget",
                "eval_main_score",
                "eval_cost_ratio",
                "investigate",
                "case_test",
                "setup",
                "webhook_channel",
                "notify",
                "keep_agent_changes",
                "summaries_per_hour",
                "summary_model",
                "keep_writes",
                "image_branch",
            ];
            for (keys, per_role) in [(&per[..], true), (&every[..], false)] {
                for key in keys {
                    assert_eq!(spec(key).map(|s| s.per_role), Ok(per_role), "{key}");
                }
            }
            assert_eq!(per.len() + every.len(), SPECS.len(), "a key is in neither");
        }
        {
            let modes = [
                "default",
                "acceptEdits",
                "plan",
                "auto",
                "dontAsk",
                "bypassPermissions",
            ];
            for mode in modes {
                assert_eq!(
                    parse_value("permission", mode),
                    Ok(Value::Text(mode.into()))
                );
            }
            let set = crate::command::Command::Set {
                guard: crate::version::Guard::FORCE,
                target: Target::parse("global"),
                role: None,
                key: "permission".into(),
                value: "yolo".into(),
            };
            assert_eq!(
                world(&base()).events(None, &set),
                Err(format!(
                    "permission takes one of {}, not yolo",
                    modes.join(", ")
                ))
            );
            assert_eq!(builtin("permission"), Some(Value::Text("auto".into())));
            assert_eq!(builtin("sandbox"), Some(Value::Flag(false)));
        }
        {
            assert!(parse_value("starts", "many").is_err_and(|e| e.contains("whole number")));
            assert!(parse_value("starts", "0").is_err());
            assert!(parse_value("ci", "maybe").is_err_and(|e| e.contains("true or false")));
            assert!(parse_value("merge", "fast-forward").is_err_and(|e| e.contains("squash")));
            assert_eq!(parse_value("ci", "false"), Ok(Value::Flag(false)));
            assert!(
                parse_value("merged_by", "someone").is_err_and(|e| e.contains("daemon, person"))
            );
            assert!(parse_value("colour", "red").is_err_and(|e| e.contains("no setting colour")));
        }
    }
}

#[cfg(test)]
mod milestone {
    use super::level::{base, set, world};
    use super::*;
    use crate::event::Event;
    use crate::ids::MilestoneId;

    #[test]
    fn an_issue_is_matched_to_its_projects_or_areas_milestone_by_the_trackers_field() {
        {
            let milestone = |name: &str| Scope::Milestone {
                of: ProjectId::new("radar"),
                name: name.into(),
            };
            let mut events = base();
            events.push(set(
                milestone("Sign-in"),
                None,
                "machine",
                "morpork",
                "file",
            ));
            events.push(set(milestone("Other"), None, "machine", "klatch", "file"));
            let w = world(&events);
            let machine = |key: &str| w.setting(&IssueId::new("radar", key), None, "machine");
            assert_eq!(
                machine("44").map(|r| r.value.to_string()).as_deref(),
                Some("morpork")
            );
            let mut events = events.clone();
            events.push(Event::IssueSynced {
                labels: None,
                issue: IssueId::new("radar", "45"),
                title: "t".into(),
                milestone: None,
                depends_on: vec![],
                order: 2,
                from_outside: false,
                closed: false,
            });
            events.push(Event::IssueSynced {
                labels: None,
                issue: IssueId::new("radar", "46"),
                title: "t".into(),
                milestone: Some(MilestoneId::new("Other")),
                depends_on: vec![],
                order: 3,
                from_outside: false,
                closed: false,
            });
            let w = world(&events);
            let machine = |key: &str| w.setting(&IssueId::new("radar", key), None, "machine");
            assert_eq!(machine("45"), None);
            assert_eq!(
                machine("46").map(|r| r.value.to_string()).as_deref(),
                Some("klatch")
            );
        }
        {
            let w = world(&base());
            let target =
                |s: &str| crate::settings::scope_of(&w, &crate::settings::Target::parse(s));
            assert_eq!(
                target("radar:Sign-in rework"),
                Ok(Scope::Milestone {
                    of: ProjectId::new("radar"),
                    name: "Sign-in rework".into()
                })
            );
            assert_eq!(
                target("guild:Heist"),
                Ok(Scope::Milestone {
                    of: ProjectId::new("guild"),
                    name: "Heist".into()
                })
            );
            assert!(target("nowhere:Heist").is_err_and(|e| e.contains("nowhere")));
        }
        {
            let mut events = base();
            events.push(Event::AreaDefined {
                area: ProjectId::new("guild"),
                name: "Guild".into(),
                projects: vec![ProjectId::new("radar")],
                tracker: "t".into(),
                tracker_name: "GLD".into(),
            });
            events.push(Event::IssueSynced {
                labels: None,
                issue: IssueId::new("guild", "GLD-1"),
                title: "t".into(),
                milestone: Some(MilestoneId::new("Heist")),
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
            events.push(set(
                Scope::Milestone {
                    of: ProjectId::new("guild"),
                    name: "Heist".into(),
                },
                None,
                "machine",
                "morpork",
                "file",
            ));
            let w = world(&events);
            let r = w
                .setting(&IssueId::new("guild", "GLD-1"), None, "machine")
                .expect("set");
            assert_eq!(r.level, Level::Milestone);
        }
    }
}

#[cfg(test)]
mod unknown_adapter {
    pub(crate) use temet_work_world::fixture::settings_unknown_adapter::with_catalog;

    use super::*;
    use crate::command::Command;
    use crate::command::Commands as _;
    use crate::ids::{AgentId, MachineId};
    use crate::model::{Check, Plan};

    #[test]
    fn an_adapter_or_a_runtimes_model_the_build_lacks_is_refused_with_the_ones_it_has() {
        {
            let w = with_catalog();
            let set = |value: &str| Command::Set {
                guard: crate::version::Guard::FORCE,
                target: Target::parse("radar#44"),
                role: None,
                key: "runtime".into(),
                value: value.into(),
            };
            let why = w.check(None, &set("nonesuch")).expect_err("refused");
            assert!(
                why.contains("nonesuch") && why.contains("alpha, beta"),
                "{why}"
            );
            assert!(w.check(None, &set("beta")).is_ok());
        }
        {
            use crate::event::Event;
            let mut w = with_catalog();
            let set = |key: &str| Command::Set {
                guard: crate::version::Guard::FORCE,
                target: Target::parse("radar#44"),
                role: None,
                key: key.into(),
                value: "x".into(),
            };
            let unset = |key: &str| Command::Unset {
                guard: crate::version::Guard::FORCE,
                target: Target::parse("radar#44"),
                role: None,
                key: key.into(),
            };
            let lacking = |why: String| {
                assert!(
                    why.contains("model.nonesuch") && why.contains("alpha, beta"),
                    "{why}"
                );
            };
            lacking(w.check(None, &set("model.nonesuch")).expect_err("refused"));
            lacking(
                w.check(None, &unset("model.nonesuch"))
                    .expect_err("refused"),
            );
            w.put(
                &Scope::Task(IssueId::new("radar", "44")),
                None,
                "model.nonesuch",
                &Value::Text("x".into()),
                "person",
            );
            assert!(w.check(None, &unset("model.nonesuch")).is_ok());
            assert!(w.check(None, &set("model.nonesuch")).is_err());
            for event in w.events(None, &set("model.alpha")).expect("accepted") {
                w.apply(&event);
            }
            assert!(w.check(None, &unset("model.alpha")).is_ok());
            for empty in ["model.", "models.beta", "merge.beta"] {
                let why = w.check(None, &set(empty)).expect_err("no such setting");
                assert!(why.starts_with(&format!("no setting {empty}")), "{why}");
            }
            w.apply(&Event::GroupCreated {
                group: crate::ids::GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("radar")],
                areas: Vec::new(),
                milestones: vec![crate::ids::MilestoneId::new("Sign-in")],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: [(
                    Role::Author,
                    crate::model::AgentSpec {
                        id: "clerk".into(),
                        runtime: "beta".into(),
                        model: "gpt-x".into(),
                        effort: None,
                        escalate_to: None,
                    },
                )]
                .into(),
            });
            let refiner = AgentId::new("refiner-1");
            w.apply(&Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: refiner.clone(),
                group: crate::ids::GroupId::new("watch"),
                role: Role::Refiner,
                issue: Some(IssueId::new("radar", "44")),
                folder: None,
                machine: MachineId::new("local"),
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            });
            let plan = |key: &str| Command::Plan {
                issue: IssueId::new("radar", "44"),
                plan: Plan {
                    checks: vec![Check {
                        done_when: "it works".into(),
                        proven_by: "a test".into(),
                        state: None,
                    }],
                    repos: Vec::new(),
                    settings: [(key.to_string(), Value::Text("x".into()))].into(),
                    ..Default::default()
                },
            };
            lacking(
                w.check(Some(&refiner), &plan("model.nonesuch"))
                    .expect_err("refused"),
            );
            let events = w
                .events(Some(&refiner), &plan("model.beta"))
                .expect("accepted");
            assert!(
                matches!(
                    &events[0],
                    Event::SettingSet { key, role: Some(Role::Author), .. } if key == "model.beta"
                ),
                "{events:?}"
            );
        }
    }
}

/// The scope a target names, or why it names none.
pub fn scope_of(world: &World, target: &Target) -> Result<Scope, String> {
    let place = |id: &str| {
        let id = ProjectId::new(id);
        if world.projects.contains_key(&id) {
            Ok(Scope::Project(id))
        } else if world.areas.contains_key(&id) {
            Ok(Scope::Area(id))
        } else {
            Err(format!("there is no project or area {id}"))
        }
    };
    match target {
        Target::Global => Ok(Scope::Global),
        Target::Id(id) => place(id),
        Target::Milestone { of, name } => {
            if name.trim().is_empty() {
                return Err(format!("{of}: needs a milestone name after the colon"));
            }
            match place(of)? {
                Scope::Project(of) | Scope::Area(of) => Ok(Scope::Milestone {
                    of,
                    name: name.clone(),
                }),
                _ => unreachable!("place returns a project or an area"),
            }
        }
        Target::Issue(issue) => {
            if world.issues.contains_key(issue) {
                Ok(Scope::Task(issue.clone()))
            } else {
                Err(format!("there is no issue {issue}"))
            }
        }
    }
}
