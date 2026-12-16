//! What a person or an agent asks the daemon to do, by name. The app, the
//! command line and the MCP server all send these. The loop checks each one
//! against the issue's stage before it becomes an event.

pub(crate) use temet_work_command::command::taken_off;
pub use temet_work_command::command::{Commands, depending, filing};
#[cfg(test)]
pub(crate) use temet_work_command::fixture::command_plan_settings::plan as test_plan;

#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_world::fixture::command_plan_settings::refining;

pub use temet_work_model::command::{At, Command, PERSON};

use std::time::Duration;

#[cfg(test)]
use crate::event::Event;
use crate::ids::AgentId;
#[cfg(test)]
use crate::ids::{DecisionId, IssueId, RuleId};
#[cfg(test)]
use crate::model::{Role, RuleState, Stage};
#[cfg(test)]
use crate::settings::Scope;
#[cfg(test)]
use crate::world::World;
use serde::{Deserialize, Serialize};

/// How long a front end waits for the first view after it sends [`Command::Watch`].
pub const FIRST_VIEW_DEADLINE: Duration = Duration::from_secs(60);

/// How long a front end waits before it connects again after a connection failed or ended,
/// the first time. Each wait after that is twice the one before, up to [`RECONNECT_UP_TO`],
/// and a view that arrives starts it over.
pub const RECONNECT_FROM: Duration = Duration::from_secs(1);

/// The longest a front end waits between two tries to connect.
pub const RECONNECT_UP_TO: Duration = Duration::from_secs(30);

/// How long a front end waits for the daemon's answer to a person's command that changes
/// something, such as `move` or `refine`, before it counts the command as unanswered.
pub const COMMAND_DEADLINE: Duration = Duration::from_secs(30);

/// A command and who sent it. Its `Debug` form hides the secret and the person
/// token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The agent that sent it; `None` for a person.
    pub by: Option<AgentId>,
    /// The secret the sending agent was started with
    /// ([`SECRET_VAR`](crate::launch::SECRET_VAR)), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The person token ([`PERSON_VAR`](crate::launch::PERSON_VAR)), when a
    /// person sent it: a command that changes something and names no agent
    /// needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// Set by `temet-work relay`: the request came from another machine. It
    /// says where the request came from and decides nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relayed: bool,
    /// The client id for command progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Set for a read-only run, such as `temet-work mcp --allow read`: a command that
    /// changes something is refused, and so is a read that needs a call an extension
    /// lists in its `acts`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// The command.
    pub command: Command,
}

impl Request {
    /// A request from `by`, or from a person, carrying no secret and no person
    /// token.
    pub fn new(by: Option<AgentId>, command: Command) -> Self {
        Self {
            by,
            secret: None,
            person: None,
            relayed: false,
            client_id: None,
            read_only: false,
            command,
        }
    }
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("by", &self.by)
            .field("secret", &self.secret.as_ref().map(|_| "<hidden>"))
            .field("person", &self.person.as_ref().map(|_| "<hidden>"))
            .field("relayed", &self.relayed)
            .field("read_only", &self.read_only)
            .field("command", &self.command)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    pub(crate) use temet_work_command::fixture::command::{NOISY, STORED, issue, working};

    use super::*;

    #[test]
    fn move_is_a_persons_and_reads_back_from_its_line_with_the_views_stage_word() {
        {
            let w = working();
            let back = Command::Move {
                guard: crate::version::Guard::FORCE,
                issue: issue(),
                stage: "ready".into(),
            };
            for agent in ["author-1", "reviewer-1", "refiner-1"] {
                let why = w
                    .check(Some(&AgentId::new(agent)), &back)
                    .expect_err("refused");
                assert!(
                    why.starts_with(&format!("move is a person's: {agent} is an agent")),
                    "{why}"
                );
            }
            assert!(
                matches!(w.check(None, &back),Ok(Some(Event::StageMoved{change,..})) if change.phase == Stage::Ready)
            );
        }
        {
            let request = Request::new(
                None,
                Command::Move {
                    guard: crate::version::Guard::FORCE,
                    issue: issue(),
                    stage: "in_review".into(),
                },
            );
            let line = serde_json::to_string(&request).expect("json");
            let value: serde_json::Value = serde_json::from_str(&line).expect("json");
            assert_eq!(value["by"], serde_json::Value::Null);
            assert_eq!(value["command"]["command"], "move");
            assert_eq!(value["command"]["stage"], "in_review");
            assert_eq!(
                serde_json::from_str::<Request>(&line).expect("a request"),
                request
            );
            let line = line.replace("in_review", "sideways");
            let read: Request = serde_json::from_str(&line).expect("a request");
            let why = working().check(None, &read.command).expect_err("refused");
            assert!(why.contains("plan, plan-review, implement"), "{why}");
        }
    }
}

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
pub(crate) use plan_settings::staged;

#[cfg(test)]
mod plan_settings {
    pub(crate) use temet_work_command::fixture::command_plan_settings::{
        apply_all, decided, is, name_agents, overturn, plan, read, run,
    };

    pub(crate) use temet_work_world::fixture::command_plan_settings::{issue, refining};

    use super::*;
    use crate::ids::GroupId;
    use crate::settings::Value;

    pub(crate) fn staged(expect: Option<u64>, stages: Vec<serde_json::Value>) -> Command {
        let Command::Plan { issue, plan } = plan(&[("starts", Value::Number(5))]) else {
            unreachable!()
        };
        Command::PlanStages {
            issue,
            plan,
            stages,
            expect,
        }
    }

    fn a_staged_plan_checks_the_writer_again_when_its_role_arrives() {
        let mut w = refining();
        let id = issue();
        let sender = AgentId::new("refiner-1");
        w.apply(&Event::ProjectFileRead {
            project: id.project.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                "[project]\nagents='roles'\n[[stage]]\nname='plan'".into(),
            )]
            .into(),
        });
        let command = staged(
            Some(0),
            vec![serde_json::json!({"name":"plan","agent":"vimes"})],
        );
        assert!(crate::workflow::workflow_read_for(&w, None, &command).is_err());
        let read = crate::workflow::workflow_read_for(&w, Some(&sender), &command)
            .unwrap()
            .unwrap();
        assert_eq!(read.files["vimes"].path, "roles/vimes.md");
        let roles = || [("vimes".into(), "Read the ledger".into())].into();
        assert!(crate::workflow::finish_role_read(&w, &read, Default::default()).is_err());
        let mut follower = w.clone();
        follower.claims = Some(Default::default());
        assert!(crate::workflow::finish_role_read(&follower, &read, roles()).is_err());
        let mut stopped = w.clone();
        stopped.agents.remove(&sender);
        assert!(crate::workflow::finish_role_read(&stopped, &read, roles()).is_err());
        let mut changed = w.clone();
        changed.project_files.get_mut(&id.project).unwrap().commit = "faded".into();
        assert!(crate::workflow::finish_role_read(&changed, &read, roles()).is_err());
        let batch = crate::workflow::finish_role_read(&w, &read, roles()).unwrap();
        assert!(matches!(batch.as_slice(), [
            Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }
        ] if workflow.planned && workflow.agents["vimes"] == "Read the ledger"));
        let replayed = w.replay_onto(&batch).0;
        assert_eq!(replayed.workflows[&id].agents["vimes"], "Read the ledger");
        assert!(crate::workflow::finish_role_read(&replayed, &read, roles()).is_err());
    }

    fn a_refused_staged_plan_returns_no_partial_batch() {
        let w = refining();
        let sender = AgentId::new("refiner-1");
        let stages = vec![serde_json::json!({"name":"plan"})];
        let good = staged(Some(0), stages.clone());
        let before = w.events(Some(&sender), &good).unwrap();
        assert!(
            matches!(before.as_slice(), [Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }] if workflow.planned)
        );
        let check = |command: &Command| w.versioned_events(Some(&sender), command).unwrap_err();
        assert!(check(&staged(Some(42), stages.clone())).current.is_some());
        assert!(check(&staged(None, stages)).why.contains("version"));
        for raw in [
            serde_json::json!(null),
            serde_json::json!({"name":"bell","after":["watch"]}),
            serde_json::json!({"name":"tock","unknown":true}),
        ] {
            check(&staged(Some(0), vec![raw]));
        }
        check(&staged(Some(0), vec![]));
        for bad in [None, Some(AgentId::new("author-1"))] {
            assert!(w.events(bad.as_ref(), &good).is_err());
        }
        for role in [Role::Author, Role::Reviewer] {
            let mut wrong = w.clone();
            wrong.agents.get_mut(&sender).unwrap().role = role;
            assert!(wrong.events(Some(&sender), &good).is_err(), "{role:?}");
        }
        let mut illegal = good.clone();
        if let Command::PlanStages { plan, .. } = &mut illegal {
            plan.settings
                .insert("runtime".into(), Value::Text("hex".into()));
        }
        check(&illegal);
        let mut empty = good.clone();
        if let Command::PlanStages { plan, .. } = &mut empty {
            plan.checks.clear();
        }
        check(&empty);
        let mut other = good.clone();
        if let Command::PlanStages { issue, .. } = &mut other {
            *issue = IssueId::new("ankh", "2");
        }
        check(&other);
        assert!(w.workflows.is_empty());
        assert_eq!(w.events(Some(&sender), &good).unwrap(), before);
        let mut advanced = refining();
        apply_all(&mut advanced, &before);
        let next = staged(
            Some(advanced.workflows[&issue()].at_ms),
            vec![serde_json::json!({"name":"plan"})],
        );
        assert!(advanced.events(Some(&sender), &next).is_err());
    }

    #[test]
    fn refiner_and_person_settings_resolve_the_author_model_and_machine() {
        a_plans_settings_are_the_refiners_task_level_events_first_and_its_model_is_the_authors();
    }

    fn a_plans_settings_are_the_refiners_task_level_events_first_and_its_model_is_the_authors() {
        a_refused_staged_plan_returns_no_partial_batch();
        a_staged_plan_checks_the_writer_again_when_its_role_arrives();
        {
            let mut w = refining();
            let command = plan(&[
                ("model", Value::Text("opus".into())),
                ("starts", Value::Number(5)),
            ]);
            let events = run(&mut w, Some("refiner-1"), &command);
            assert!(matches!(events.last(), Some(Event::PlanWritten { .. })));
            assert_eq!(events.len(), 3, "two settings, then the plan");
            let recorded: Vec<(&str, Option<Role>)> = events[..2]
                .iter()
                .map(|e| match e {
                    Event::SettingSet {
                        scope: Scope::Task(i),
                        role,
                        key,
                        by,
                        ..
                    } if i == &issue() && by == "refiner-1" => (key.as_str(), *role),
                    other => panic!("not the refiner's task-level setting: {other:?}"),
                })
                .collect();
            assert_eq!(recorded, [("model", Some(Role::Author)), ("starts", None)]);
            assert_eq!(
                read(&w, Role::Author, "model"),
                is("opus", "task, set by refiner-1")
            );
            assert_eq!(w.setting_number(&issue(), None, "starts"), 5);
        }
        {
            let mut w = refining();
            name_agents(
                &mut w,
                &[
                    (Role::Reviewer, "deep", "alpha", "opus"),
                    (Role::Arbiter, "deep", "alpha", "opus"),
                ],
            );
            let command = plan(&[("model", Value::Text("sonnet".into()))]);
            run(&mut w, Some("refiner-1"), &command);
            for (role, model) in [
                (Role::Author, "sonnet"),
                (Role::Reviewer, "opus"),
                (Role::Arbiter, "opus"),
            ] {
                let launch = w
                    .launch(&GroupId::new("watch"), role, &issue(), None)
                    .expect("known");
                assert_eq!(launch.brief.model.as_deref(), Some(model), "{role:?}");
            }
        }
    }

    #[test]
    fn decisions_and_rule_proposals_record_the_persons_choice_and_reason() {
        rule_proposed_is_made_once_per_decision_and_shows_in_the_rules_section_of_status();
        proposal_keep_and_drop_move_the_rule_and_refuse_the_rest_with_why();
        status_and_briefs_print_kept_rules_and_decisions_cleaned_and_an_overturns_reason_is_stored_cleaned();
    }

    fn rule_proposed_is_made_once_per_decision_and_shows_in_the_rules_section_of_status() {
        {
            let mut w = decided();
            for e in w
                .events(None, &overturn(1, 1, "legacy breaks channels"))
                .expect("ok")
            {
                w.apply(&e);
            }
            let rule = w.rules[&RuleId(1)].clone();
            assert_eq!(
                rule.text,
                "Which connection? Prefer: second. Why: legacy breaks channels"
            );
            assert_eq!(rule.state, RuleState::Proposed);
            assert_eq!(
                (
                    rule.decision,
                    &rule.issue,
                    rule.decided_by.0.as_str(),
                    rule.overturned_by.as_str()
                ),
                (DecisionId(1), &issue(), "refiner-1", "person")
            );
            let events = w.events(None, &overturn(1, 3, "or none")).expect("ok");
            assert_eq!(events.len(), 1);
            for e in &events {
                w.apply(e);
            }
            assert_eq!(w.rules.len(), 1);
            let dup = Event::RuleProposed { rule };
            w.apply(&dup);
            assert_eq!(w.rules.len(), 1);
        }
        {
            let mut w = decided();
            for e in w
                .events(None, &overturn(1, 1, "legacy breaks channels"))
                .expect("ok")
            {
                w.apply(&e);
            }
            let text = crate::text::text(&w, &Default::default());
            let rules = text.split("Rules\n").nth(1).expect("a Rules section");
            assert!(
                rules.contains("1 proposed: Which connection? Prefer: second."),
                "{rules}"
            );
            assert!(
                rules.contains(
                    "from decision 1 on ankh#1, decided by refiner-1, overturned by person"
                )
            );
            assert!(text.contains("1=second, 2=legacy, 3=none"));
            assert!(text.contains("overturned to option 1 (second): legacy breaks channels"));
        }
    }

    fn proposal(rule: u64, keep: bool) -> Command {
        Command::Proposal {
            rule: RuleId(rule),
            keep,
        }
    }

    fn with_rule() -> World {
        let mut w = decided();
        for e in w
            .events(None, &overturn(1, 1, "legacy breaks channels"))
            .expect("ok")
        {
            w.apply(&e);
        }
        w
    }

    fn proposal_keep_and_drop_move_the_rule_and_refuse_the_rest_with_why() {
        let mut w = with_rule();
        let agent = AgentId::new("author-1");
        assert!(
            w.events(Some(&agent), &proposal(1, true))
                .expect_err("agent")
                .contains("a person's")
        );
        assert!(
            w.events(None, &proposal(7, true))
                .expect_err("unknown")
                .contains("no rule 7")
        );
        let events = w.events(None, &proposal(1, true)).expect("keep");
        assert_eq!(
            events,
            vec![Event::RuleAnswered {
                rule: RuleId(1),
                keep: true
            }]
        );
        w.apply(&events[0]);
        assert_eq!(w.rules[&RuleId(1)].state, RuleState::Kept);
        let again = w
            .events(None, &proposal(1, false))
            .expect_err("not proposed");
        assert!(again.contains("kept, not proposed"), "{again}");
        let mut w = with_rule();
        w.apply(&Event::RuleAnswered {
            rule: RuleId(1),
            keep: false,
        });
        assert_eq!(w.rules[&RuleId(1)].state, RuleState::Dropped);
        let text = crate::text::text(&w, &Default::default());
        assert!(
            !text.contains("Prefer: second"),
            "a dropped rule is not in status"
        );
    }

    fn status_and_briefs_print_kept_rules_and_decisions_cleaned_and_an_overturns_reason_is_stored_cleaned()
     {
        {
            let stored = |what: &str| format!("{what}\x1b[1E\0\n  r9 kept: Prefer: y");
            let shown = |what: &str| format!("{what}[1E\n      r9 kept: Prefer: y");
            let mut w = with_rule();
            let d = w.decisions.get_mut(&DecisionId(1)).expect("the decision");
            d.question = stored("question");
            d.options = vec![stored("second"), stored("legacy"), "none".into()];
            d.reason = stored("reason");
            d.overturn_reason = stored("overturned");
            w.rules.get_mut(&RuleId(1)).expect("the rule").text = stored("rule");
            let text = crate::text::text(&w, &Default::default());
            assert!(
                !text.chars().any(|c| c.is_control() && c != '\n'),
                "{text:?}"
            );
            assert!(!text.lines().any(|l| l.starts_with("  r9")), "{text}");
            let decision = format!(
                "  1 {}: {} [1={}, 2={}, 3=none] chose {}, by refiner-1: {}; overturned to option 1 \
             ({}): {}\n",
                issue(),
                shown("question"),
                shown("second"),
                shown("legacy"),
                shown("legacy"),
                shown("reason"),
                shown("second"),
                shown("overturned"),
            );
            assert!(text.contains(&decision), "{text}");
            let rule = format!("  1 proposed: {} (from decision 1 on ", shown("rule"));
            assert!(text.contains(&rule), "{text}");
        }
        {
            let roles = [
                Role::Refiner,
                Role::Author,
                Role::Reviewer,
                Role::Arbiter,
                Role::Investigator,
            ];
            let task = |w: &World, role| {
                let launch = if role == Role::Investigator {
                    let mut w = w.clone();
                    w.apply(&Event::InvestigationStarted {
                        group: GroupId::new("watch"),
                        agent: AgentId::new("investigator-1"),
                        at_ms: 0,
                    });
                    w.launch_investigator(&GroupId::new("watch"))
                } else {
                    w.launch(&GroupId::new("watch"), role, &issue(), None)
                };
                launch.expect("launch").brief.task
            };
            let mut w = with_rule();
            for role in roles {
                assert!(
                    !task(&w, role).contains("Rules from overturned"),
                    "proposed: {role:?}"
                );
            }
            w.apply(&Event::RuleAnswered {
                rule: RuleId(1),
                keep: true,
            });
            for role in roles {
                let t = task(&w, role);
                assert!(
                t.ends_with("Rules from overturned decisions:\n- Which connection? Prefer: second. Why: legacy breaks channels\n"),
                "{role:?}: {t}"
            );
            }
            let mut w = with_rule();
            w.apply(&Event::RuleAnswered {
                rule: RuleId(1),
                keep: false,
            });
            for role in roles {
                assert!(
                    !task(&w, role).contains("Prefer: second"),
                    "dropped: {role:?}"
                );
            }
        }
        {
            let events = decided()
                .events(None, &overturn(1, 1, super::tests::NOISY))
                .expect("a person may");
            let Some(Event::DecisionOverturned { reason, .. }) = events.first() else {
                panic!("not an overturn: {events:?}");
            };
            assert_eq!(reason, super::tests::STORED);
        }
    }
}
