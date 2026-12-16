//! Settings at every level, from global down to one task, built from
//! `SettingSet` and `SettingUnset` events, and the resolver that answers what a
//! setting is for an issue and role, and which level set it.

pub use temet_work_command::settings::{check_choice, check_task_value, model_key, scope_of};

pub(crate) use temet_work_model::settings::recorded_role;
pub use temet_work_model::settings::{
    Agents, BRIEF_TEXT_BYTES, COMPACT_AT, Choice, DEFAULT_IMAGE_BRANCH, EFFORT_CAP, Entry, FILE,
    IMAGE_BRANCH, KEEP_AGENT_CHANGES, KEEP_WRITES, Key, Kind, Level, MAIN_SCORES, NOTIFY, RETIRED,
    Resolved, SPECS, ScheduleDefaults, Scope, SettingRow, Source, Spec, Takes, Target, Value,
    builtin, check_branch, check_level, check_role, check_value, glob, parse_value, ratio_milli,
    retired, role_at, spec, specs,
};
use temet_work_model::settings::{ONLY_GLOBAL, ONLY_PROJECT};

#[cfg(test)]
use crate::ids::{IssueId, ProjectId};
#[cfg(test)]
use crate::model::Role;
#[cfg(test)]
use crate::world::World;

mod read;
pub use read::settings_read;

#[cfg(test)]
mod level {
    pub(crate) use temet_work_world::fixture::settings_level::{base, set};
}

#[cfg(test)]
mod replay {
    use super::level::{base, set};
    use super::*;
    use crate::event::Event;

    /// `events` replayed onto a build with the runtimes alpha, its default, and
    /// beta, as the daemon replays its log.
    fn on_two_runtimes(events: &[Event]) -> World {
        World {
            catalog: [(
                "runtime".to_string(),
                Choice {
                    key: "runtime".into(),
                    allowed: vec!["alpha".into(), "beta".into()],
                    default: Some("alpha".into()),
                    takes: Default::default(),
                    accounts: Vec::new(),
                    resumes: Vec::new(),
                },
            )]
            .into(),
            ..World::default()
        }
        .replay_onto(events)
        .0
    }

    /// Every model value kept, as its scope, role, key and value.
    fn models(w: &World) -> Vec<(Scope, Option<Role>, &str, String)> {
        w.settings
            .iter()
            .filter(|((_, _, key), _)| key.starts_with("model"))
            .map(|((scope, role, key), e)| {
                (scope.clone(), *role, key.as_str(), e.value.to_string())
            })
            .collect()
    }

    fn unset(scope: Scope, role: Option<Role>, key: &str, by: &str) -> Event {
        Event::SettingUnset {
            scope,
            role,
            key: key.into(),
            by: by.into(),
        }
    }

    #[test]
    fn an_older_logs_plain_model_set_and_unset_replay_against_the_runtime_global_at_that_point() {
        {
            let radar = || Scope::Project(ProjectId::new("radar"));
            let task = || Scope::Task(IssueId::new("radar", "44"));
            let mut events = base();
            events.push(Event::GroupCreated {
                group: crate::ids::GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("radar")],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: Some("sonnet".into()),
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            });
            let guild = || Scope::Area(ProjectId::new("guild"));
            events.push(set(guild(), None, "model", "haiku", "person"));
            events.push(unset(guild(), None, "model", "person"));
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "runtime",
                "beta",
                "person",
            ));
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "model",
                "gpt-x",
                "person",
            ));
            events.push(set(task(), None, "model", "opus", "refiner-3"));
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            events.push(set(
                radar(),
                Some(Role::Arbiter),
                "model",
                "gpt-y",
                "person",
            ));
            events.push(unset(
                Scope::Global,
                Some(Role::Reviewer),
                "model",
                "person",
            ));
            let w = on_two_runtimes(&events);
            let read = |role| {
                w.setting(&IssueId::new("radar", "44"), Some(role), "model")
                    .map(|r| r.value.to_string())
            };
            assert_eq!(read(Role::Author).as_deref(), Some("opus"));
            assert_eq!(read(Role::Reviewer), None, "gpt-x was taken away");
            assert_eq!(read(Role::Arbiter), None, "gpt-y is the project's");
            assert_eq!(
                models(&w),
                [
                    (radar(), None, "model.alpha", "sonnet".into()),
                    (radar(), Some(Role::Arbiter), "model.beta", "gpt-y".into()),
                    (task(), Some(Role::Author), "model.alpha", "opus".into()),
                ]
            );
            let status = crate::text::text(&w, &Default::default());
            assert!(
                !status.contains("  global, reviewer: model.alpha = gpt-x, set by person\n"),
                "{status}"
            );
        }
        {
            let radar = || Scope::Project(ProjectId::new("radar"));
            let mut events = base();
            events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "model",
                "gpt-x",
                "person",
            ));
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            events.push(unset(
                Scope::Global,
                Some(Role::Reviewer),
                "model",
                "person",
            ));
            let w = on_two_runtimes(&events);
            assert_eq!(models(&w), []);
            let status = crate::text::text(&w, &Default::default());
            assert!(
                !status.contains("global, reviewer: model.alpha = gpt-x"),
                "{status}"
            );
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "runtime",
                "alpha",
                "person",
            ));
            let w = on_two_runtimes(&events);
            assert_eq!(
                w.setting(&IssueId::new("radar", "44"), Some(Role::Reviewer), "model"),
                None
            );
            events.push(set(
                radar(),
                Some(Role::Reviewer),
                "model.beta",
                "gpt-z",
                "person",
            ));
            events.push(unset(radar(), Some(Role::Reviewer), "model", "person"));
            assert_eq!(models(&on_two_runtimes(&events)), []);
        }
        {
            let mut events = base();
            events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "model",
                "gpt-x",
                "person",
            ));
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "model",
                "gpt-y",
                "person",
            ));
            assert_eq!(
                models(&on_two_runtimes(&events)),
                [(
                    Scope::Global,
                    Some(Role::Reviewer),
                    "model.beta",
                    "gpt-y".into()
                )]
            );
        }
        {
            let radar = || Scope::Project(ProjectId::new("radar"));
            let guild = || Scope::Area(ProjectId::new("guild"));
            let mut events = base();
            events.push(Event::GroupCreated {
                group: crate::ids::GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("radar")],
                areas: vec![ProjectId::new("guild")],
                milestones: Vec::new(),
                refining_at_once: 1,
                model: Some("sonnet".into()),
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            });
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            events.push(unset(radar(), None, "model", "person"));
            assert_eq!(
                models(&on_two_runtimes(&events)),
                [(guild(), None, "model.alpha", "sonnet".into())]
            );
            events.push(unset(guild(), None, "model", "person"));
            assert_eq!(models(&on_two_runtimes(&events)), []);
        }
        {
            let reviewers = || Some(Role::Reviewer);
            let radar = || Scope::Project(ProjectId::new("radar"));
            let mut events = base();
            events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
            events.push(set(radar(), reviewers(), "model", "gpt-x", "person"));
            events.push(set(radar(), reviewers(), "model.beta", "gpt-y", "person"));
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            events.push(unset(radar(), reviewers(), "model", "person"));
            assert_eq!(
                models(&on_two_runtimes(&events)),
                [(radar(), reviewers(), "model.beta", "gpt-y".into())]
            );
            let mut events = base();
            events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
            events.push(set(radar(), reviewers(), "model", "gpt-x", "person"));
            events.push(set(radar(), reviewers(), "model.alpha", "gpt-w", "person"));
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            events.push(unset(radar(), reviewers(), "model", "person"));
            assert_eq!(models(&on_two_runtimes(&events)), []);
        }
        {
            let task = || Scope::Task(IssueId::new("radar", "44"));
            let mut events = base();
            events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
            events.push(set(task(), None, "model", "opus", "refiner-3"));
            assert_eq!(
                models(&on_two_runtimes(&events)),
                [(task(), Some(Role::Author), "model.alpha", "opus".into())],
                "the refiner's model is the author's"
            );
            events.push(set(Scope::Global, None, "runtime", "beta", "person"));
            let mut unset_it = events.clone();
            unset_it.push(unset(task(), None, "model", "person"));
            assert_eq!(models(&on_two_runtimes(&unset_it)), []);
            events.push(set(task(), None, "model", "gpt-y", "person"));
            assert_eq!(
                models(&on_two_runtimes(&events)),
                [(task(), None, "model.beta", "gpt-y".into())]
            );
        }
    }
}
