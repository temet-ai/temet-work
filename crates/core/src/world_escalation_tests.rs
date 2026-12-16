//! The escalation ladder: an issue that keeps going back to be fixed
//! steps its author's effort up, then switches it to the agent its agent
//! escalates to, and never before the second send-back.

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::event::{Event, Verdict};
use crate::ids::{GroupId, MachineId};
use crate::model::{AgentSpec, Check, Plan};
use crate::settings::{Choice, Scope, Takes, Value};

fn watch44() -> IssueId {
    IssueId::new("ankh", "44")
}

fn group() -> GroupId {
    GroupId::new("watch")
}

/// An agent as the machine file names it: its id, runtime, model and effort,
/// and the agent it escalates to.
fn spec(id: &str, runtime: &str, model: &str, effort: Option<&str>) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: runtime.into(),
        model: model.into(),
        effort: effort.map(Into::into),
        escalate_to: None,
    }
}

fn escalating(mut from: AgentSpec, to: AgentSpec) -> AgentSpec {
    from.escalate_to = Some(Box::new(to));
    from
}

/// A build of stand-in runtimes: alpha takes opus, sonnet and haiku with an
/// effort from low to max; beta any gpt- model with one from minimal to xhigh;
/// gamma any model and no effort.
fn catalog() -> BTreeMap<String, Choice> {
    let takes = |models: &[&str], efforts: &[&str]| Takes {
        models: models.iter().map(ToString::to_string).collect(),
        efforts: efforts.iter().map(ToString::to_string).collect(),
        permissions: Vec::new(),
    };
    [(
        "runtime".to_string(),
        Choice {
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
    )]
    .into()
}

/// A world and every event applied to it, in order, so a test can replay them.
struct Run {
    w: World,
    log: Vec<Event>,
    authors: u32,
}

impl Run {
    fn apply(&mut self, event: Event) -> Vec<Effect> {
        let out = self.w.apply(&event);
        self.log.push(event);
        out
    }

    /// Runs `command` as `by`, applying the events it becomes.
    fn command(&mut self, by: &str, command: &Command) -> Result<Vec<Effect>, String> {
        let events = self.w.events(Some(&AgentId::new(by)), command)?;
        Ok(events.into_iter().flat_map(|e| self.apply(e)).collect())
    }

    /// What the author of ankh#44 runs now.
    fn author(&self) -> (Option<String>, Option<String>, Option<String>) {
        let c = self.w.chosen(&group(), Role::Author, Some(&watch44()));
        (c.runtime, c.model, c.effort)
    }

    /// What a fresh author of ankh#44 would be started as.
    fn brief(&self) -> (Option<String>, Option<String>, Option<String>) {
        let b = self
            .w
            .launch(&group(), Role::Author, &watch44(), None)
            .expect("known")
            .brief;
        (b.runtime, b.model, b.effort)
    }

    /// Starts a fresh author on ankh#44 and returns its id.
    fn start_author(&mut self) -> AgentId {
        self.authors += 1;
        let agent = AgentId::new(format!("author-{}", self.authors));
        self.apply(Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: agent.clone(),
            group: group(),
            role: Role::Author,
            issue: Some(watch44()),
            machine: MachineId::new("morpork"),
            folder: Some(FolderId::new("yard")),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        agent
    }

    fn end(&mut self, agent: &AgentId) {
        self.apply(Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: false,
        });
    }

    /// The author's ready, then a reviewer's block of the round it starts.
    fn block(&mut self) -> Vec<Effect> {
        self.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        let round = self.w.issues[&watch44()].round;
        self.apply(Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: watch44(),
            round,
            verdict: Verdict::Block {
                points: vec!["the clock still strikes twelve".into()],
            },
            failed: None,
            open: None,
        })
    }

    /// The author's ready, then CI failing on the round it starts.
    fn ci_fails(&mut self) -> Vec<Effect> {
        self.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        self.apply(Event::ChecksFinished {
            issue: watch44(),
            passed: false,
            failing: Vec::new(),
            on_main: Vec::new(),
        })
    }

    fn set(&mut self, scope: Scope, key: &str, value: &str, by: &str) {
        self.apply(Event::SettingSet {
            scope,
            role: None,
            key: key.into(),
            value: Value::Text(value.into()),
            by: by.into(),
        });
    }

    /// Puts `values` in the author's stage of the project's stage file.
    fn set_stage(&mut self, values: &str) {
        let stage = "name = \"implement\"";
        self.set(
            Scope::Project(ProjectId::new("ankh")),
            crate::flow::FLOW_SETTING,
            &crate::flow::DEFAULT_FLOW.replace(stage, &format!("{stage}\n{values}")),
            "file",
        );
    }
}

/// ankh#44 being refined by refiner-1 in group watch, whose author is `author`,
/// with up to 9 review rounds so no arbiter rules before a test is done.
fn refining(author: AgentSpec) -> Run {
    let mut run = Run {
        w: World {
            catalog: catalog(),
            ..World::default()
        },
        log: Vec::new(),
        authors: 0,
    };
    let ankh = ProjectId::new("ankh");
    for event in [
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "t".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("yard"),
            project: ankh.clone(),
            machine: MachineId::new("morpork"),
            path: "/srv/yard".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: group(),
            name: "Night watch".into(),
            projects: vec![ankh.clone()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: [(Role::Author, author)].into(),
        },
        Event::SettingSet {
            scope: Scope::Project(ankh),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(9),
            by: "file".into(),
        },
        Event::IssueSynced {
            labels: None,
            issue: watch44(),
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
            group: group(),
            role: Role::Refiner,
            issue: Some(watch44()),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
    ] {
        run.apply(event);
    }
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Refining);
    run
}

/// ankh#44's plan, with `settings`.
fn plan(settings: &[(&str, &str)]) -> Command {
    Command::Plan {
        issue: watch44(),
        plan: Plan {
            checks: vec![Check::new(
                "the clock strikes thirteen",
                "listening at midnight",
            )],
            repos: Vec::new(),
            settings: settings
                .iter()
                .map(|(k, v)| (k.to_string(), Value::Text(v.to_string())))
                .collect(),
            ..Default::default()
        },
    }
}

/// ankh#44 planned with `settings` and worked on by author-1.
fn worked(author: AgentSpec, settings: &[(&str, &str)]) -> Run {
    let mut run = refining(author);
    run.command("refiner-1", &plan(settings)).expect("accepted");
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Working);
    run.start_author();
    run
}

fn runs(
    runtime: &str,
    model: &str,
    effort: Option<&str>,
) -> (Option<String>, Option<String>, Option<String>) {
    (
        Some(runtime.into()),
        Some(model.into()),
        effort.map(Into::into),
    )
}

fn told_fix(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::RequestFix { .. }))
}

fn stops(effects: &[Effect], agent: &AgentId) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::StopAgent { agent: a } if a == agent))
}

/// The author of the ladder most tests climb: alpha sonnet at low, which
/// escalates to beta's gpt-5 at high.
fn climber() -> AgentSpec {
    escalating(
        spec("coder", "alpha", "sonnet", Some("low")),
        spec("deep", "beta", "gpt-5", Some("high")),
    )
}

#[test]
fn send_backs_after_the_first_climb_the_effort_to_the_cap_then_escalate_to_and_a_conflict_never_does()
 {
    the_first_send_back_never_escalates_whatever_sent_it();
    later_send_backs_step_the_effort_up_to_the_cap_then_switch_to_escalate_to_then_hold();
    the_cap_follows_effort_cap_and_with_no_escalate_to_the_ladder_ends_there();
    repeated_ci_failures_in_one_round_escalate_from_the_second();
    a_runtime_that_takes_no_effort_steps_straight_to_escalate_to();
    a_conflict_or_a_refused_merge_is_no_failure_of_the_change_and_never_escalates();
}

#[test]
fn a_persons_setting_holds_the_ladder_and_a_plans_lighter_setting_runs_first_then_climbs() {
    a_persons_effort_for_the_issue_holds_and_their_model_stops_the_switch();
    a_persons_effort_for_every_role_over_a_plans_effort_runs_and_holds_the_ladder();
    a_plans_lighter_model_climbs_to_the_cap_then_steps_to_escalate_to();
    a_plan_runs_its_lighter_setting_first_then_climbs_and_gives_way_to_the_groups_agent();
    only_a_model_the_plan_changed_gives_way_to_the_groups_agent();

    let mut run = refining(climber());
    run.apply(Event::SettingSet {
        scope: Scope::Project(ProjectId::new("ankh")),
        role: None,
        key: crate::flow::FLOW_SETTING.into(),
        value: Value::Text(crate::flow::DEFAULT_FLOW.replace("rounds = 1", "rounds = 3")),
        by: "person".into(),
    });
    run.command(
        "refiner-1",
        &Command::Note {
            issue: watch44(),
            id: "01950000-0000-7000-8000-000000000821".into(),
            kind: "result".into(),
            text: "Check the clock at midnight.".into(),
            replaces: None,
            step: None,
        },
    )
    .unwrap();
    run.command("refiner-1", &plan(&[])).unwrap();
    let start_reviewer = |run: &mut Run, name: &str| {
        let mut start = run
            .log
            .iter()
            .find(|e| {
                matches!(
                    e,
                    Event::AgentStarted {
                        role: Role::Refiner,
                        ..
                    }
                )
            })
            .unwrap()
            .clone();
        if let Event::AgentStarted { agent, role, .. } = &mut start {
            *agent = AgentId::new(name);
            *role = Role::Reviewer;
        }
        run.apply(start);
    };
    for name in ["reviewer-1", "reviewer-2"] {
        start_reviewer(&mut run, name);
        run.command(
            name,
            &Command::Review {
                issue: watch44(),
                verdict: Verdict::Approve,
                failed: vec![],
                open: vec![],
            },
        )
        .unwrap();
    }
    assert_eq!(run.w.issues[&watch44()].send_backs, 0);
    run.start_author();
    for (n, name) in ["reviewer-3", "reviewer-4"].into_iter().enumerate() {
        assert_eq!(run.w.issues[&watch44()].send_backs, n as u8);
        assert!(run.w.issues[&watch44()].escalations.is_empty());
        run.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        run.apply(Event::ChecksFinished {
            issue: watch44(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        });
        start_reviewer(&mut run, name);
        run.command(
            name,
            &Command::Review {
                issue: watch44(),
                verdict: Verdict::Block {
                    points: vec!["the clock still strikes twelve".into()],
                },
                failed: vec![1],
                open: vec![],
            },
        )
        .unwrap();
    }
    assert_eq!(run.w.issues[&watch44()].escalations.len(), 1);
}

#[test]
fn an_arbiters_send_back_escalates_a_move_restarts_the_ladder_and_a_replay_keeps_its_steps() {
    an_arbiters_send_back_escalates_even_on_the_first_round();
    a_move_by_a_person_starts_the_ladder_again();
    a_replay_of_the_log_gives_the_same_steps_runtime_model_effort_and_text();
    a_step_before_the_model_rule_stays_and_a_later_author_keeps_its_stages_model();
    a_daemon_records_the_model_rule_once_while_it_decides_the_global_stream();
}

#[test]
fn a_block_or_fix_ruling_goes_to_a_fresh_author_past_fresh_at_and_compaction_settings_reach_their_roles()
 {
    an_author_past_fresh_at_is_renewed_on_a_fix_ruling_and_not_on_the_block();
    a_block_goes_to_a_fresh_author_when_the_running_one_holds_fresh_at_tokens();
    a_block_goes_to_the_running_author_below_fresh_at_with_no_reading_or_to_an_arbiter();
    the_compaction_size_and_subagent_model_reach_the_roles_they_are_set_for();
}

fn the_first_send_back_never_escalates_whatever_sent_it() {
    for first in [Run::block as fn(&mut Run) -> Vec<Effect>, Run::ci_fails] {
        let mut run = worked(climber(), &[]);
        let effects = first(&mut run);
        assert!(told_fix(&effects), "{effects:?}");
        assert!(!stops(&effects, &AgentId::new("author-1")), "{effects:?}");
        let i = &run.w.issues[&watch44()];
        assert_eq!((i.send_backs, i.escalations.len()), (1, 0));
        assert_eq!(run.author(), runs("alpha", "sonnet", Some("low")));
    }
}

fn later_send_backs_step_the_effort_up_to_the_cap_then_switch_to_escalate_to_then_hold() {
    let mut run = worked(climber(), &[]);
    run.block();
    let author1 = AgentId::new("author-1");
    let effects = run.block();
    assert!(stops(&effects, &author1), "{effects:?}");
    assert!(!told_fix(&effects), "{effects:?}");
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("medium")));
    assert_eq!(
        run.w
            .chosen(&group(), Role::Author, Some(&watch44()))
            .agent
            .map(|a| a.id),
        Some("coder".into())
    );
    let old = &run.w.agents[&author1];
    assert!(run.w.over_for_good(old) && !run.w.waiting_on(old));
    let missing = run.w.missing();
    assert!(stops(&missing.start, &author1), "{missing:?}");
    assert!(!told_fix(&missing.start), "{missing:?}");
    assert!(
        !missing
            .start
            .iter()
            .any(|e| matches!(e, Effect::StartAgent { .. })),
        "{missing:?}"
    );
    let refused = run.w.events(
        Some(&author1),
        &Command::Ready {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: BTreeMap::new(),
            replies: Vec::new(),
        },
    );
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.contains("a fresh author takes it")),
        "{refused:?}"
    );
    run.end(&author1);
    assert!(!run.w.agents[&author1].ended_waited_on);
    let missing = run.w.missing();
    assert!(missing.given_up.is_empty(), "{missing:?}");
    assert!(
        missing.start.iter().any(|e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Author,
                ..
            }
        )),
        "{missing:?}"
    );
    assert_eq!(run.brief(), runs("alpha", "sonnet", Some("medium")));
    let author2 = run.start_author();
    assert!(run.w.waiting_on(&run.w.agents[&author2]));
    assert!(stops(&run.block(), &author2));
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("high")));
    run.end(&author2);
    run.start_author();
    run.block();
    assert_eq!(run.author(), runs("beta", "gpt-5", Some("high")));
    assert_eq!(
        run.w
            .chosen(&group(), Role::Author, Some(&watch44()))
            .agent
            .map(|a| a.id),
        Some("deep".into())
    );
    run.end(&AgentId::new("author-3"));
    let author4 = run.start_author();
    let effects = run.block();
    assert!(told_fix(&effects), "{effects:?}");
    assert!(!stops(&effects, &author4), "{effects:?}");
    assert_eq!(run.author(), runs("beta", "gpt-5", Some("high")));
    let steps: Vec<(u8, Option<&str>, Option<&str>)> = run.w.issues[&watch44()]
        .escalations
        .iter()
        .map(|e| {
            (
                e.round,
                e.effort.as_deref(),
                e.agent.as_ref().map(|a| a.id.as_str()),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            (2, Some("medium"), None),
            (3, Some("high"), None),
            (4, Some("high"), Some("deep")),
        ]
    );
}

fn the_cap_follows_effort_cap_and_with_no_escalate_to_the_ladder_ends_there() {
    let mut run = worked(spec("coder", "alpha", "sonnet", Some("high")), &[]);
    run.set(
        Scope::Project(ProjectId::new("ankh")),
        "effort_cap",
        "xhigh",
        "file",
    );
    run.block();
    run.block();
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("xhigh")));
    run.end(&AgentId::new("author-1"));
    let author = run.start_author();
    let effects = run.block();
    assert!(
        told_fix(&effects) && !stops(&effects, &author),
        "{effects:?}"
    );
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("xhigh")));
    assert_eq!(run.w.issues[&watch44()].escalations.len(), 1);
}

fn repeated_ci_failures_in_one_round_escalate_from_the_second() {
    let mut run = worked(climber(), &[]);
    run.ci_fails();
    assert_eq!(run.w.issues[&watch44()].round, 1);
    run.ci_fails();
    let i = &run.w.issues[&watch44()];
    assert_eq!((i.round, i.escalations.len()), (1, 1));
    assert_eq!(i.escalations[0].reason, "CI failed");
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("medium")));
}

fn a_runtime_that_takes_no_effort_steps_straight_to_escalate_to() {
    let author = escalating(
        spec("plain", "gamma", "abacus", None),
        spec("deep", "alpha", "opus", Some("high")),
    );
    let mut run = worked(author, &[]);
    run.block();
    assert_eq!(run.author(), runs("gamma", "abacus", None));
    run.block();
    assert_eq!(run.author(), runs("alpha", "opus", Some("high")));
}

fn a_conflict_or_a_refused_merge_is_no_failure_of_the_change_and_never_escalates() {
    let mut run = worked(climber(), &[]);
    run.block();
    run.apply(Event::PullRequestReady {
        issue: watch44(),
        pull: Some("7".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    let effects = run.apply(Event::PullConflicts {
        issue: watch44(),
        repo: None,
    });
    assert!(told_fix(&effects), "{effects:?}");
    let i = &run.w.issues[&watch44()];
    assert_eq!((i.send_backs, i.escalations.len()), (1, 0));
}

fn a_persons_effort_for_the_issue_holds_and_their_model_stops_the_switch() {
    let mut run = worked(climber(), &[]);
    run.set(Scope::Task(watch44()), "effort", "low", "person");
    for _ in 0..3 {
        run.block();
    }
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("low")));
    assert!(run.w.issues[&watch44()].escalations.is_empty());
    let mut run = worked(climber(), &[]);
    run.set(Scope::Task(watch44()), "model.alpha", "haiku", "person");
    for _ in 0..5 {
        run.block();
    }
    assert_eq!(run.author(), runs("alpha", "haiku", Some("high")));
    run.set(Scope::Task(watch44()), "effort", "max", "person");
    assert_eq!(run.author(), runs("alpha", "haiku", Some("max")));
}

fn a_persons_effort_for_every_role_over_a_plans_effort_runs_and_holds_the_ladder() {
    let mut run = refining(climber());
    run.command("refiner-1", &plan(&[("effort", "low")]))
        .expect("accepted");
    run.start_author();
    run.set(Scope::Task(watch44()), "effort", "high", "person");
    assert_eq!(
        run.w.task_setting(&watch44(), Role::Author, "effort"),
        Some(("high".into(), true)),
        "the person's value overturns the plan's"
    );
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("high")));
    for _ in 0..3 {
        run.block();
    }
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("high")));
    assert!(run.w.issues[&watch44()].escalations.is_empty());
}

fn a_plans_lighter_model_climbs_to_the_cap_then_steps_to_escalate_to() {
    let mut run = refining(climber());
    run.command("refiner-1", &plan(&[("model", "haiku")]))
        .expect("accepted");
    run.start_author();
    assert_eq!(run.brief(), runs("alpha", "haiku", Some("low")));
    run.block();
    run.block();
    assert_eq!(run.author(), runs("alpha", "haiku", Some("medium")));
    run.block();
    assert_eq!(run.author(), runs("alpha", "haiku", Some("high")));
    run.block();
    assert_eq!(run.author(), runs("beta", "gpt-5", Some("high")));
    let last = run.w.issues[&watch44()].escalations.last().cloned();
    assert_eq!(
        last.and_then(|e| e.agent).map(|a| a.id),
        Some("deep".into())
    );
}

fn a_plan_runs_its_lighter_setting_first_then_climbs_and_gives_way_to_the_groups_agent() {
    let mut run = refining(spec("coder", "alpha", "opus", Some("high")));
    for (settings, refused) in [
        (
            [("effort", "minimal")],
            "minimal is not an effort alpha takes",
        ),
        (
            [("model.alpha", "gpt-5")],
            "gpt-5 is not a model alpha takes",
        ),
    ] {
        let why = run
            .command("refiner-1", &plan(&settings))
            .expect_err("refused");
        assert!(why.contains(refused), "{why}");
    }
    run.command("refiner-1", &plan(&[("model", "haiku"), ("effort", "low")]))
        .expect("accepted");
    run.start_author();
    assert_eq!(run.brief(), runs("alpha", "haiku", Some("low")));
    run.block();
    assert_eq!(run.author(), runs("alpha", "haiku", Some("low")));
    run.block();
    assert_eq!(run.author(), runs("alpha", "haiku", Some("medium")));
    run.block();
    assert_eq!(run.author(), runs("alpha", "haiku", Some("high")));
    run.block();
    assert_eq!(run.author(), runs("alpha", "opus", Some("high")));
    let last = run.w.issues[&watch44()].escalations.last().cloned();
    assert_eq!(
        last.and_then(|e| e.agent).map(|a| a.id),
        Some("coder".into())
    );
    run.block();
    assert_eq!(run.w.issues[&watch44()].escalations.len(), 3);
}

/// The steps ankh#44's author takes from here, one for each send-back a judge
/// makes, until the ladder ends.
fn climb(run: &mut Run) -> Vec<String> {
    let mut steps = Vec::new();
    while let Some(step) = run.w.escalation(&watch44(), 1, "arbiter ruling", true) {
        assert!(steps.len() < 5, "the ladder has no end: {steps:?}");
        steps.push(match (&step.agent, &step.effort) {
            (Some(agent), _) => format!("agent {}", agent.id),
            (None, effort) => format!("effort {}", effort.as_deref().unwrap_or("none")),
        });
        let issue = run.w.issues.get_mut(&watch44()).expect("known");
        issue.escalations.push(step);
    }
    steps
}

fn only_a_model_the_plan_changed_gives_way_to_the_groups_agent() {
    type Case<'a> = (
        &'a str,
        AgentSpec,
        &'a str,
        &'a [(&'a str, &'a str)],
        &'a [&'a str],
        (&'a str, &'a str),
    );
    let coder = || spec("coder", "alpha", "sonnet", Some("high"));
    let deep = || spec("deep", "beta", "gpt-5", Some("high"));
    let opus = "model = 'opus'\neffort = 'high'";
    let cases: [Case<'_>; 8] = [
        ("the stage's", coder(), opus, &[], &[], ("alpha", "opus")),
        (
            "the stage's, below the cap",
            coder(),
            "model = 'opus'\neffort = 'medium'",
            &[],
            &["effort high"],
            ("alpha", "opus"),
        ),
        (
            "the stage's, with a plan's effort",
            coder(),
            opus,
            &[("effort", "medium")],
            &["effort high"],
            ("alpha", "opus"),
        ),
        (
            "the stage's, with a plan's model for another runtime",
            coder(),
            "program = 'beta'\nmodel = 'gpt-5'\neffort = 'high'",
            &[("model", "haiku")],
            &[],
            ("beta", "gpt-5"),
        ),
        (
            "the stage's, named again by the plan",
            coder(),
            opus,
            &[("model", "opus")],
            &[],
            ("alpha", "opus"),
        ),
        (
            "the stage's, with an escalate_to",
            escalating(coder(), deep()),
            opus,
            &[],
            &["agent deep"],
            ("beta", "gpt-5"),
        ),
        (
            "the plan's, over the stage's",
            coder(),
            opus,
            &[("model", "haiku"), ("effort", "medium")],
            &["effort high", "agent coder"],
            ("alpha", "sonnet"),
        ),
        ("an experiment's", coder(), "", &[], &[], ("alpha", "haiku")),
    ];
    let mut wrong = Vec::new();
    for (case, author, stage, planned, steps, (runtime, model)) in cases {
        let mut run = worked(author, planned);
        run.apply(Event::StageModelsKept);
        if stage.is_empty() {
            let id = crate::ids::ExperimentId(1);
            run.w.experiments.insert(id, haiku_authors(id));
        } else {
            run.set_stage(stage);
        }
        let got = (climb(&mut run), run.author());
        let due = (
            steps.iter().map(ToString::to_string).collect::<Vec<_>>(),
            runs(runtime, model, Some("high")),
        );
        if got != due {
            wrong.push(format!("{case}: {got:?}, not {due:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An experiment whose variant, haiku for authors, ankh#44 is in.
fn haiku_authors(id: crate::ids::ExperimentId) -> crate::experiment::Experiment {
    use crate::experiment::{Arm, Better, Experiment, Judge, Member, Origin, State, Variant};
    Experiment {
        id,
        project: ProjectId::new("ankh"),
        variant: Variant::Agent {
            role: Role::Author,
            runtime: None,
            model: Some("haiku".into()),
            effort: None,
        },
        share: 50,
        judge: Judge {
            score: "rounds".into(),
            better: Better::Lower,
        },
        size: 5,
        budget: Default::default(),
        origin: Origin::Person("person".into()),
        replay: Vec::new(),
        started_ms: 1,
        members: vec![Member {
            issue: watch44(),
            arm: Arm::Variant,
        }],
        spent_cents: 0,
        state: State::Running,
        result: None,
        decision: None,
        ended_ms: None,
    }
}

fn an_arbiters_send_back_escalates_even_on_the_first_round() {
    let mut run = worked(climber(), &[]);
    run.apply(Event::SettingSet {
        scope: Scope::Task(watch44()),
        role: None,
        key: "review_rounds".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    run.block();
    assert!(matches!(
        run.w.issues[&watch44()].stage,
        Stage::Arbitration { round: 1 }
    ));
    run.apply(Event::DecisionMade {
        decision: crate::model::Decision {
            id: DecisionId(1),
            issue: watch44(),
            by: AgentId::new("arbiter-1"),
            kind: DecisionKind::Ruling { approve: false },
            question: "Does ankh#44 merge after 1 review round?".into(),
            options: vec!["merge".into(), "fix first".into()],
            chosen: 1,
            reason: "the clock is still a minute slow".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: None,
            point: None,
        },
    });
    let i = &run.w.issues[&watch44()];
    assert_eq!(i.escalations.len(), 1, "{i:?}");
    assert_eq!(i.escalations[0].reason, "arbiter ruling");
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("medium")));
}

fn a_move_by_a_person_starts_the_ladder_again() {
    let mut run = worked(climber(), &[]);
    run.block();
    run.block();
    assert_eq!(run.w.issues[&watch44()].escalations.len(), 1);
    let mut out = Vec::new();
    run.w.take_back(&watch44(), Stage::Ready, &mut out);
    let i = &run.w.issues[&watch44()];
    assert_eq!((i.send_backs, i.escalations.len()), (0, 0));
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("low")));
}

fn a_replay_of_the_log_gives_the_same_steps_runtime_model_effort_and_text() {
    let mut run = worked(climber(), &[]);
    run.block();
    run.block();
    run.end(&AgentId::new("author-1"));
    run.start_author();
    run.block();
    run.end(&AgentId::new("author-2"));
    run.start_author();
    run.block();
    let (replayed, _) = World {
        catalog: catalog(),
        ..World::default()
    }
    .replay_onto(&run.log);
    assert_eq!(replayed.issues, run.w.issues);
    assert_eq!(
        replayed.chosen(&group(), Role::Author, Some(&watch44())),
        run.w.chosen(&group(), Role::Author, Some(&watch44()))
    );
    let status = crate::text::text(&run.w, &BTreeMap::new());
    assert_eq!(crate::text::text(&replayed, &BTreeMap::new()), status);
    assert!(
        status.contains("; author agent deep (escalated at round 4: review block)"),
        "{status}"
    );
    let read = Ok(crate::IssueText {
        meta: None,
        from: "the tracker".into(),
        text: String::new(),
    });
    let issue = crate::text::issue(&run.w, &watch44(), &read).expect("known");
    assert_eq!(
        crate::text::issue(&replayed, &watch44(), &read),
        Some(issue.clone())
    );
    for line in [
        "Escalations:\n  - effort medium (escalated at round 2: review block)\n  \
         - effort high (escalated at round 3: review block)\n  \
         - agent deep (escalated at round 4: review block)\n",
        "  author: deep (escalated at round 4: review block) of group watch: beta, gpt-5, \
         effort high\n",
    ] {
        assert!(issue.contains(line), "{line} is not in {issue}");
    }
    let mut run = worked(climber(), &[]);
    run.block();
    run.block();
    let issue = crate::text::issue(&run.w, &watch44(), &read).expect("known");
    assert!(
        issue.contains(
            "  author: coder of group watch: alpha, sonnet, effort medium (escalated at \
             round 2: review block)\n"
        ),
        "{issue}"
    );
    let settings = run.w.in_effect(&Scope::Task(watch44()), Some(Role::Author));
    let effort = settings
        .iter()
        .find(|(k, _)| *k == "effort")
        .map(|(_, r)| r.by.clone());
    assert_eq!(
        effort,
        Some(Some("escalation at round 2 (review block)".into()))
    );
}

fn a_step_before_the_model_rule_stays_and_a_later_author_keeps_its_stages_model() {
    let counters = serde_json::to_string(&World::default().counters).expect("counters");
    assert!(!counters.contains("stage_models_kept"), "{counters}");
    let mut run = worked(spec("coder", "alpha", "sonnet", Some("high")), &[]);
    run.set_stage("model = 'opus'");
    assert_eq!(run.author(), runs("alpha", "opus", Some("high")));
    run.ci_fails();
    run.ci_fails();
    let step = run.w.issues[&watch44()].escalations.last().cloned();
    assert_eq!(
        step.and_then(|e| e.agent).map(|a| a.id),
        Some("coder".into())
    );
    run.apply(Event::StageModelsKept);
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("high")));
    let replayed = |run: &Run| {
        let empty = World {
            catalog: catalog(),
            ..World::default()
        };
        let (w, _) = empty.replay_onto(&run.log);
        assert_eq!(w.issues, run.w.issues);
        assert!(w.counters.stage_models_kept);
    };
    replayed(&run);
    run.apply(Event::Moved {
        issue: watch44(),
        stage: Stage::Ready,
    });
    replayed(&run);
    let steps = climb(&mut run);
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(run.author(), runs("alpha", "opus", Some("high")));
}

fn a_daemon_records_the_model_rule_once_while_it_decides_the_global_stream() {
    let claims = |global| {
        Some(crate::Claims {
            daemon: "vimes".into(),
            global,
            ..Default::default()
        })
    };
    let recorded = |host: &crate::Host| {
        host.logged()
            .iter()
            .filter(|(_, e)| matches!(e, Event::StageModelsKept))
            .count()
    };
    let mut host = crate::Host::new(World::default(), Vec::new());
    host.set_claims(claims(false));
    host.keep_stage_models(1).expect("a start");
    host.recover(2).expect("a round");
    assert_eq!(recorded(&host), 0, "another daemon decides the stream");
    host.set_claims(claims(true));
    host.recover(3).expect("a round");
    host.recover(4).expect("a round");
    assert_eq!(recorded(&host), 1, "it took the stream over");
    host.reload(World::default());
    host.recover(5).expect("a round");
    host.recover(6).expect("a round");
    assert_eq!(recorded(&host), 1, "the commit that held it failed");
}

/// ankh#44 worked on by author-1, with `starts` at 1 so an end that counted
/// would give up, ready for round 1, CI passed on it and reviewer-1 running,
/// and author-1's latest reading at `tokens` of context (none: no reading).
fn in_review(tokens: Option<u64>) -> (Run, AgentId) {
    let mut run = worked(climber(), &[]);
    let author1 = AgentId::new("author-1");
    run.apply(Event::SettingSet {
        scope: Scope::Project(ProjectId::new("ankh")),
        role: None,
        key: "starts".into(),
        value: Value::Number(1),
        by: "file".into(),
    });
    run.apply(Event::PullRequestReady {
        issue: watch44(),
        pull: Some("7".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    run.apply(Event::ChecksFinished {
        issue: watch44(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    });
    run.apply(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("reviewer-1"),
        group: group(),
        role: Role::Reviewer,
        issue: Some(watch44()),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    if let Some(tokens) = tokens {
        run.w.readings.insert(
            author1.clone(),
            crate::model::Reading {
                context_tokens: tokens,
                context_window: Some(1_000_000),
                total_tokens: tokens * 20,
                cost_cents: None,
                requests: None,
            },
        );
    }
    (run, author1)
}

/// reviewer-1's block of round 1 of ankh#44.
fn review_block(run: &mut Run) -> Vec<Effect> {
    run.command(
        "reviewer-1",
        &Command::Review {
            issue: watch44(),
            verdict: Verdict::Block {
                points: vec!["the clock strikes thirteen only on Tuesdays".into()],
            },
            failed: Vec::new(),
            open: Vec::new(),
        },
    )
    .expect("taken")
}

fn an_author_past_fresh_at_is_renewed_on_a_fix_ruling_and_not_on_the_block() {
    let (mut run, author1) = in_review(Some(250_000));
    run.apply(Event::LoopRulesChanged);
    run.apply(Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch44(),
        round: 1,
        verdict: Verdict::Block {
            points: vec!["the clock strikes thirteen only on Tuesdays".into()],
        },
        failed: Some(vec![1]),
        open: None,
    });
    assert_eq!(renewals(&run), 0, "the block goes to the arbiter");
    run.apply(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("arbiter-1"),
        group: group(),
        role: Role::Arbiter,
        issue: Some(watch44()),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let effects = run
        .command(
            "arbiter-1",
            &Command::Rule {
                issue: watch44(),
                approve: false,
                reason: "1 upheld: the clock test fails on a Tuesday".into(),
                question: None,
            },
        )
        .expect("ruled");
    assert_eq!(renewals(&run), 1);
    assert!(stops(&effects, &author1), "{effects:?}");
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Fixing { round: 1 });
}

fn renewals(run: &Run) -> usize {
    run.log
        .iter()
        .filter(|e| matches!(e, Event::AuthorRenewed { .. }))
        .count()
}

fn a_block_goes_to_a_fresh_author_when_the_running_one_holds_fresh_at_tokens() {
    let (mut run, author1) = in_review(Some(250_000));
    let effects = review_block(&mut run);
    let n = run.log.len();
    assert_eq!(
        run.log[n - 2],
        Event::AuthorRenewed {
            issue: watch44(),
            agent: author1.clone(),
            tokens: 250_000,
        }
    );
    assert!(matches!(run.log[n - 1], Event::ReviewFinished { .. }));
    assert!(stops(&effects, &author1), "{effects:?}");
    assert!(!told_fix(&effects), "{effects:?}");
    let old = &run.w.agents[&author1];
    assert!(run.w.over_for_good(old) && !run.w.waiting_on(old));
    let missing = run.w.missing();
    assert!(!told_fix(&missing.start), "{missing:?}");
    let refused = run.w.events(
        Some(&author1),
        &Command::Ready {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: BTreeMap::new(),
            replies: Vec::new(),
        },
    );
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.contains("a fresh author takes it from a short brief")),
        "{refused:?}"
    );
    run.end(&author1);
    let missing = run.w.missing();
    assert!(missing.given_up.is_empty(), "{missing:?}");
    assert!(
        missing.start.iter().any(|e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Author,
                ..
            }
        )),
        "{missing:?}"
    );
    let task = run
        .w
        .launch(&group(), Role::Author, &watch44(), None)
        .expect("known")
        .brief
        .task;
    assert!(
        task.contains("the clock strikes thirteen only on Tuesdays"),
        "{task}"
    );
    let author2 = run.start_author();
    assert!(run.w.waiting_on(&run.w.agents[&author2]));
    assert!(!run.w.over_for_good(&run.w.agents[&author2]));
    assert!(run.w.issues[&watch44()].told);
    let mut replayed = World {
        catalog: catalog(),
        ..World::default()
    };
    for event in &run.log {
        replayed.apply(event);
    }
    assert_eq!(replayed.issues[&watch44()], run.w.issues[&watch44()]);
    assert!(replayed.over_for_good(&replayed.agents[&author1]));
    assert!(!replayed.over_for_good(&replayed.agents[&author2]));
}

fn a_block_goes_to_the_running_author_below_fresh_at_with_no_reading_or_to_an_arbiter() {
    for tokens in [Some(150_000), None] {
        let (mut run, author1) = in_review(tokens);
        let effects = review_block(&mut run);
        assert_eq!(renewals(&run), 0, "{tokens:?}");
        assert!(told_fix(&effects), "{effects:?}");
        assert!(!stops(&effects, &author1), "{effects:?}");
        assert!(!run.w.over_for_good(&run.w.agents[&author1]));
    }
    let (mut run, author1) = in_review(Some(150_000));
    run.apply(Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: "fresh_at".into(),
        value: Value::Number(100_000),
        by: "person".into(),
    });
    assert!(stops(&review_block(&mut run), &author1));
    assert_eq!(renewals(&run), 1);
    let (mut run, _) = in_review(Some(900_000));
    run.apply(Event::SettingSet {
        scope: Scope::Task(watch44()),
        role: None,
        key: "review_rounds".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    review_block(&mut run);
    assert_eq!(renewals(&run), 0);
    assert_eq!(
        run.w.issues[&watch44()].stage,
        Stage::Arbitration { round: 1 }
    );
}

fn the_compaction_size_and_subagent_model_reach_the_roles_they_are_set_for() {
    let mut run = worked(climber(), &[]);
    let yard = FolderId::new("yard");
    let work = run.w.folders.get_mut(&yard).expect("author's folder");
    work.kind = FolderKind::Worktree {
        checkout: "/home/vimes/ankh".into(),
    };
    work.work = Some("/srv/yard/issue-44".into());
    for (key, value) in [
        ("compact_at", Value::Number(300_000)),
        ("subagent_model", Value::Text("sonnet".into())),
        ("sandbox", Value::Flag(true)),
        (
            "sandbox_hosts",
            Value::Text("clacks.invalid, post.invalid  clacks.invalid".into()),
        ),
    ] {
        run.apply(Event::SettingSet {
            scope: Scope::Global,
            role: Some(Role::Author),
            key: key.into(),
            value,
            by: "file".into(),
        });
    }
    let remote = &[
        "example.com",
        "*.example.com",
        "clacks.invalid",
        "post.invalid",
    ][..];
    for (address, hosts) in [
        ("https://vimes@example.com:443/watch/ankh.git", remote),
        ("ssh://git@example.com:22/watch/ankh", remote),
        ("git@example.com:watch/ankh.git", remote),
        (
            "file:///srv/ankh.git",
            &["clacks.invalid", "post.invalid"][..],
        ),
    ] {
        run.w
            .clone_addresses
            .insert(watch44().project, address.into());
        let author = run
            .w
            .launch(&group(), Role::Author, &watch44(), Some(&yard))
            .expect("known")
            .brief;
        assert_eq!(
            (author.compact_at, author.subagent_model.as_deref()),
            (Some(300_000), Some("sonnet")),
            "{address}"
        );
        let sandbox = author.sandbox.expect("author's sandbox");
        assert_eq!(
            sandbox.write,
            ["/srv/yard/issue-44", "/home/vimes/ankh/.git"],
            "{address}"
        );
        assert_eq!(sandbox.hosts, hosts, "{address}");
    }
    let reviewer = run
        .w
        .launch(&group(), Role::Reviewer, &watch44(), None)
        .expect("known")
        .brief;
    assert_eq!((reviewer.compact_at, reviewer.subagent_model), (None, None));
    assert_eq!(reviewer.sandbox, None);
    for refused in ["50000", "2000000", "lots"] {
        let why = crate::settings::parse_value("compact_at", refused).expect_err(refused);
        assert!(why.contains("from 100000 to 1000000"), "{why}");
    }
    assert_eq!(
        crate::settings::parse_value("compact_at", "1000000"),
        Ok(Value::Number(1_000_000))
    );
    assert_eq!(
        crate::settings::builtin("fresh_at"),
        Some(Value::Number(200_000))
    );
}
