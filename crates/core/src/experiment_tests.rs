//! Experiments: a change tried on a share of one project's new issues,
//! kept or reverted by their scores, its outcome a decision a person can
//! overturn; a rule trial is one kind.

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::effect::Effect;
use crate::event::Verdict;
use crate::ids::{FolderId, GroupId, MachineId};
use crate::model::{AgentState, IssueStep, Plan, Rule, StepKind};
use crate::scores::Scorer;
use crate::settings::{Scope, Target, Value};
use crate::stream::Stream;

const BRIEF: &str = "Lock the gate at dusk, and say so in the pull request.";
const OWN_BRIEF: &str = "Check the gate's hinges.";

fn watch(key: &str) -> IssueId {
    IssueId::new("watch", key)
}

fn core() -> GroupId {
    GroupId::new("core")
}

fn stages() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({"name": "plan"}),
        serde_json::json!({"name": "patrol"}),
    ]
}

/// A start of an experiment on watch, judged by review rounds, lower better,
/// five issues per arm, half the new issues in the variant.
fn start(variant: Variant) -> Start {
    Start {
        project: ProjectId::new("watch"),
        variant,
        share: 50,
        judge: Judge {
            score: "rounds".into(),
            better: Better::Lower,
        },
        size: 5,
        budget: Budget::default(),
        origin: Origin::Person("Sam Vimes".into()),
        replay: Vec::new(),
    }
}

fn brief_variant() -> Variant {
    Variant::Brief {
        role: Role::Author,
        text: BRIEF.into(),
    }
}

/// A world and every event applied to it with its time, in order.
struct Run {
    w: World,
    log: Vec<(u64, Event)>,
    now: u64,
    agents: u32,
}

impl Run {
    /// Group core takes watch, with one work folder; watch's own file gives
    /// the author a brief note; rule trials take 2 issues.
    fn new() -> Self {
        let mut run = Self {
            w: World::default(),
            log: Vec::new(),
            now: 1_000_000,
            agents: 0,
        };
        run.apply(Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "clacks".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        run.apply(Event::GroupCreated {
            group: core(),
            name: "The night watch".into(),
            projects: vec![ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 50,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        run.apply(Event::FolderAdded {
            folder: FolderId::new("watch"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("morpork"),
            path: "/srv/watch".into(),
            kind: Default::default(),
        });
        run.apply(Event::SettingSet {
            scope: Scope::Project(ProjectId::new("watch")),
            role: None,
            key: crate::flow::FLOW_SETTING.into(),
            value: Value::Text(format!(
                "[[stage]]\nname = \"build\"\ncheckout = \"worktree\"\nbrief = \"{OWN_BRIEF}\"\n"
            )),
            by: "file".into(),
        });
        run.apply(Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: crate::trial::TRIAL_ISSUES.into(),
            value: Value::Number(2),
            by: "person".into(),
        });
        run
    }

    fn apply(&mut self, event: Event) -> Vec<Effect> {
        self.now += 1000;
        let out = self.w.apply_at(self.now, &event);
        self.log.push((self.now, event));
        out
    }

    fn person(&mut self, command: &Command) -> Result<Vec<Event>, String> {
        let events = self.w.events(None, command)?;
        for e in &events {
            self.apply(e.clone());
        }
        Ok(events)
    }

    fn experiment(&mut self, start: Start) -> Result<ExperimentId, String> {
        let events = self.person(&Command::ExperimentStart {
            start: Box::new(start),
        })?;
        match &events[0] {
            Event::ExperimentStarted { experiment } => Ok(experiment.id),
            other => panic!("{other:?}"),
        }
    }

    /// What the host logs for experiments after a batch, applied.
    fn pass(&mut self) -> Vec<Event> {
        let events = crate::experiment::experiment_events(&self.w);
        for e in &events {
            self.apply(e.clone());
        }
        events
    }

    fn sync(&mut self, issue: &IssueId) {
        self.apply(Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("Mend the gate, part {}", issue.key),
            milestone: None,
            depends_on: Vec::new(),
            order: issue.key.parse().unwrap_or(0),
            from_outside: false,
            closed: false,
        });
    }

    fn start(&mut self, role: Role, issue: &IssueId) -> AgentId {
        self.agents += 1;
        let agent = AgentId::new(format!("{}-{}", role.name(), self.agents));
        let folder = (role == Role::Author)
            .then(|| self.w.issues[issue].folder.clone())
            .flatten();
        self.apply(Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: agent.clone(),
            group: core(),
            role,
            issue: Some(issue.clone()),
            machine: MachineId::new("morpork"),
            folder,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        agent
    }

    /// A client's first step on `issue`, started now.
    fn step(&mut self, issue: &IssueId) {
        let step = IssueStep {
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            base: None,
            issue_text: None,
            corpus: None,
            feedback: None,
            by_loop: None,
            outcome_sent: None,
            agent: None,
            base_given: false,
            issue: issue.clone(),
            step: 1,
            stage: "plan".into(),
            seat: None,
            kind: StepKind::Session,
            machine: MachineId::new("morpork"),
            started_ms: self.now + 1000,
            ended_ms: None,
            until_ms: None,
            result: None,
            version: 1,
            again: false,
            was: None,
            body: Default::default(),
        };
        self.apply(Event::StepStarted { step });
    }

    /// Syncs `issue`, starts its refiner, lets the host assign it, then takes
    /// it to its merge with `blocks` review rounds blocked first; its author
    /// costs `cents` when given.
    fn through(&mut self, issue: &IssueId, blocks: u8, cents: Option<u64>) {
        self.sync(issue);
        let refiner = self.start(Role::Refiner, issue);
        self.pass();
        self.apply(Event::PlanWritten {
            issue: issue.clone(),
            plan: Plan::default(),
        });
        assert_eq!(self.w.issues[issue].stage, Stage::Working, "{issue} placed");
        let author = self.start(Role::Author, issue);
        let ready = Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(format!("7{}", issue.key)),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        };
        let verdict = |round: u8, approve: bool| Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue.clone(),
            round,
            verdict: if approve {
                Verdict::Approve
            } else {
                Verdict::Block {
                    points: vec!["the gate swings open at midnight".into()],
                }
            },
            failed: None,
            open: None,
        };
        self.apply(ready.clone());
        for round in 1..=blocks {
            self.apply(verdict(round, false));
            self.apply(ready.clone());
        }
        self.apply(verdict(blocks + 1, true));
        self.apply(Event::ChecksFinished {
            issue: issue.clone(),
            passed: true,
            failing: Vec::new(),
            on_main: Vec::new(),
        });
        self.apply(Event::Merged {
            snapshot: None,
            commit: None,
            issue: issue.clone(),
            repo: None,
        });
        assert_eq!(self.w.issues[issue].stage, Stage::Done, "{issue} done");
        if let Some(c) = cents {
            self.apply(Event::AgentUsed {
                agent: author.clone(),
                tokens: 1000,
                cost_cents: Some(c),
                requests: None,
            });
        }
        for agent in [refiner, author] {
            self.apply(Event::AgentChanged {
                agent,
                state: AgentState::Ended,
                lost: false,
            });
        }
    }

    /// The per-issue scores, folded from this run's log.
    fn scores(&self) -> Vec<crate::scores::IssueScore> {
        let mut s = Scorer::new(Default::default());
        for (at, e) in &self.log {
            s.apply(*at, e);
        }
        s.issues()
    }

    /// The end the daemon logs for `id` from the scores, applied.
    fn end(&mut self, id: ExperimentId) -> Vec<Event> {
        let events = crate::experiment::experiment_end(&self.w, id, &self.scores());
        for e in &events {
            self.apply(e.clone());
        }
        events
    }

    /// The text of the brief a fresh author of `issue` would get.
    fn brief(&self, issue: &IssueId) -> String {
        format!(
            "{:?}",
            self.w
                .launch(&core(), Role::Author, issue, None)
                .expect("known")
                .brief
        )
    }
}

/// `n` issue keys of watch from `from` on whose arm in `id` is `arm`.
fn keys(id: ExperimentId, arm: Arm, n: usize, from: u32) -> Vec<IssueId> {
    (from..)
        .map(|k| watch(&k.to_string()))
        .filter(|i| arm_for(id, i, 50) == arm)
        .take(n)
        .collect()
}

/// Runs five issues in each arm of experiment `id` with the review rounds
/// blocked and the costs given, control first, and returns the end.
fn judged(
    run: &mut Run,
    id: ExperimentId,
    control: [(u8, Option<u64>); 5],
    variant: [(u8, Option<u64>); 5],
) -> Vec<Event> {
    let c = keys(id, Arm::Control, 5, 100);
    let v = keys(id, Arm::Variant, 5, 100);
    for (i, (blocks, cents)) in c.iter().zip(control) {
        run.through(i, blocks, cents);
    }
    for (i, (blocks, cents)) in v.iter().zip(variant) {
        assert!(run.w.experiments_due().is_empty() || v.last() == Some(i));
        run.through(i, blocks, cents);
    }
    assert_eq!(
        run.w.experiments_due(),
        vec![id],
        "due once both arms are done"
    );
    run.end(id)
}

const BETTER: [(u8, Option<u64>); 5] = [(0, None), (0, None), (0, None), (1, None), (0, None)];
const WORSE: [(u8, Option<u64>); 5] = [(2, None), (1, None), (2, None), (2, None), (1, None)];
const MIXED_A: [(u8, Option<u64>); 5] = [(0, None), (1, None), (0, None), (1, None), (0, None)];
const MIXED_B: [(u8, Option<u64>); 5] = [(1, None), (0, None), (0, None), (1, None), (0, None)];

fn with_cost(arm: [(u8, Option<u64>); 5], cents: Option<u64>) -> [(u8, Option<u64>); 5] {
    arm.map(|(b, _)| (b, cents))
}

#[test]
fn assignment_is_the_same_on_a_replay_and_an_experiment_decision_is_in_the_global_stream() {
    let mut run = Run::new();
    let early = watch("1");
    run.sync(&early);
    run.start(Role::Refiner, &early);
    let id = run
        .experiment(start(Variant::Stages { stages: stages() }))
        .expect("started");
    let started = run.w.experiments[&id].started_ms;
    assert!(started > 0, "its start time is stamped");
    let issues: Vec<IssueId> = (10..18).map(|k| watch(&k.to_string())).collect();
    for (n, i) in issues.iter().enumerate() {
        run.sync(i);
        if n < 4 {
            run.start(Role::Refiner, i);
        } else {
            run.step(i);
        }
    }
    let logged = run.pass();
    assert_eq!(logged.len(), 8, "{logged:?}");
    for i in &issues {
        assert_eq!(
            run.w.experiments[&id].arm_of(i),
            Some(arm_for(id, i, 50)),
            "{i}"
        );
    }
    assert_eq!(run.w.experiments[&id].arm_of(&early), None);
    assert!(run.pass().is_empty(), "each is assigned once");

    let (replayed, _) = World::default().replay_at(run.log.iter().map(|(t, e)| (*t, e)));
    assert_eq!(replayed.experiments, run.w.experiments);

    let flipped = &issues[0];
    let other = match arm_for(id, flipped, 50) {
        Arm::Control => Arm::Variant,
        Arm::Variant => Arm::Control,
    };
    let log: Vec<(u64, Event)> = run
        .log
        .iter()
        .map(|(t, e)| match e {
            Event::ExperimentAssigned {
                experiment, issue, ..
            } if issue == flipped => (
                *t,
                Event::ExperimentAssigned {
                    experiment: *experiment,
                    issue: issue.clone(),
                    arm: other,
                },
            ),
            _ => (*t, e.clone()),
        })
        .collect();
    let (replayed, _) = World::default().replay_at(log.iter().map(|(t, e)| (*t, e)));
    assert_eq!(replayed.experiments[&id].arm_of(flipped), Some(other));
    assert_eq!(
        replayed.experiment_for(flipped).is_some(),
        other == Arm::Variant,
        "the variant follows the logged arm"
    );

    let late = watch("30");
    run.sync(&late);
    run.start(Role::Refiner, &late);
    let mut restarted = World::from_loaded(run.w.objects(), Default::default());
    assert_eq!(
        crate::experiment::experiment_events(&restarted),
        vec![Event::ExperimentAssigned {
            experiment: id,
            issue: late.clone(),
            arm: arm_for(id, &late, 50),
        }]
    );

    let (a, b) = (watch("40"), watch("41"));
    for (i, at, at_ms) in [(&a, 1_000_000, started - 1), (&b, 1, started + 1)] {
        restarted.apply(&Event::IssueSynced {
            labels: None,
            issue: i.clone(),
            title: "Count the swamp dragons".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
        restarted.issues.get_mut(i).expect("synced").started_by = Some(crate::model::Start {
            group: core(),
            at,
            at_ms,
        });
    }
    let assigned: Vec<IssueId> = crate::experiment::experiment_events(&restarted)
        .into_iter()
        .filter_map(|e| match e {
            Event::ExperimentAssigned { issue, .. } => Some(issue),
            _ => None,
        })
        .collect();
    assert!(!assigned.contains(&a), "{assigned:?}");
    assert!(assigned.contains(&b), "{assigned:?}");
    assert!(restarted.experiment_for(&a).is_none());

    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    let end = judged(&mut run, id, WORSE, BETTER);
    for e in &end {
        assert_eq!(run.w.stream(e), Stream::Global, "{e:?}");
    }
    let decision = run.w.experiments[&id].decision.expect("recorded");
    let member = run.w.decisions[&decision].issue.clone();
    let overturn = Event::DecisionOverturned {
        decision,
        to: 1,
        reason: "no".into(),
        by: "person".into(),
    };
    assert_eq!(run.w.stream(&overturn), Stream::Global);
    assert_eq!(
        run.w
            .owner(&crate::objects::ObjectKey::Decision(decision), None),
        Stream::Global
    );
    let ruling = Decision {
        id: DecisionId(99),
        issue: member.clone(),
        by: AgentId::new("arbiter-1"),
        kind: DecisionKind::Ruling { approve: true },
        question: "Merge?".into(),
        options: vec!["approve".into(), "send back".into()],
        chosen: 0,
        reason: "fine".into(),
        overturned_to: None,
        overturn_reason: String::new(),
        cost: None,
        point: None,
        outcome: None,
        ran_as: None,
    };
    assert_eq!(
        run.w.stream(&Event::DecisionMade {
            decision: ruling.clone()
        }),
        Stream::Issue(member.clone())
    );
    assert_eq!(
        run.w.owner(
            &crate::objects::ObjectKey::Decision(DecisionId(99)),
            Some(&crate::objects::Object::Decision(ruling))
        ),
        Stream::Issue(member)
    );
}

#[test]
fn an_experiment_ends_past_its_issue_count_or_budget_keeping_a_variant_above_zero_and_reverting_the_rest()
 {
    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    let end = judged(&mut run, id, WORSE, BETTER);
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if result.kept),
        "{end:?}"
    );
    assert!(matches!(&end[1], Event::DecisionMade { decision } if decision.chosen == 0));
    let e = &run.w.experiments[&id];
    assert_eq!(e.state, State::Kept);
    let r = e.result.as_ref().expect("ended");
    assert!(r.interval.expect("an interval").0 > 0, "{r:?}");
    assert_eq!(e.decision, Some(DecisionId(1)));
    assert!(run.w.experiments_due().is_empty());
    let fresh = watch("900");
    run.sync(&fresh);
    assert!(
        run.brief(&fresh).contains(BRIEF),
        "kept: the variant's brief"
    );
    assert!(!run.brief(&fresh).contains(OWN_BRIEF));

    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    let end = judged(&mut run, id, MIXED_A, MIXED_B);
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if !result.kept && result.why.contains("does not lie above zero")),
        "{end:?}"
    );
    assert_eq!(run.w.experiments[&id].state, State::Reverted);
    let fresh = watch("900");
    run.sync(&fresh);
    assert!(
        run.brief(&fresh).contains(OWN_BRIEF),
        "reverted: the project's own"
    );
    assert!(!run.brief(&fresh).contains(BRIEF));

    let mut run = Run::new();
    let mut s = start(brief_variant());
    s.judge.score = "corrections".into();
    let id = run.experiment(s).expect("started");
    let end = judged(&mut run, id, WORSE, BETTER);
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if !result.kept && result.why.contains("scored on corrections")),
        "{end:?}"
    );

    let budgeted = |run: &mut Run| {
        run.through(&watch("1"), 0, Some(100));
        let mut s = start(brief_variant());
        s.budget.cost_percent = Some(120);
        run.experiment(s).expect("started")
    };
    let mut run = Run::new();
    let id = budgeted(&mut run);
    let end = judged(
        &mut run,
        id,
        with_cost(WORSE, Some(100)),
        with_cost(BETTER, Some(200)),
    );
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if !result.kept && result.why.contains("over 120% of the control's 100")),
        "{end:?}"
    );
    let page = crate::text::experiments_page(&run.w, None);
    assert!(page.contains("over 120%"), "{page}");
    let mut run = Run::new();
    let id = budgeted(&mut run);
    let end = judged(
        &mut run,
        id,
        with_cost(WORSE, Some(100)),
        with_cost(BETTER, Some(110)),
    );
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if result.kept),
        "{end:?}"
    );
    let mut run = Run::new();
    let id = budgeted(&mut run);
    let end = judged(&mut run, id, with_cost(WORSE, Some(100)), BETTER);
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if result.why == "no cost recorded for the variant arm"),
        "{end:?}"
    );
    let mut run = Run::new();
    let mut s = start(brief_variant());
    s.budget.cost_percent = Some(120);
    let refused = run.experiment(s).expect_err("refused");
    assert!(
        refused.contains("no done issue of watch has a cost"),
        "{refused}"
    );

    let mut run = Run::new();
    let mut s = start(brief_variant());
    s.budget.spend_cents = Some(250);
    let id = run.experiment(s).expect("started");
    for k in 100..103 {
        assert!(run.w.experiments_due().is_empty(), "below its budget");
        run.through(&watch(&k.to_string()), 0, Some(100));
    }
    assert_eq!(run.w.experiments[&id].spent_cents, 300);
    assert_eq!(run.w.experiments_due(), vec![id]);
    let restarted = World::from_loaded(run.w.objects().without_done_plans(), Default::default());
    assert!(
        !restarted.agents.values().any(|a| a.used.is_some()),
        "no reading of an ended agent loads"
    );
    assert_eq!(restarted.experiments[&id].spent_cents, 300);
    assert_eq!(restarted.experiments_due(), vec![id]);
    assert_eq!(
        crate::experiment::experiment_end(&restarted, id, &run.scores()),
        crate::experiment::experiment_end(&run.w, id, &run.scores())
    );
    let end = run.end(id);
    assert!(
        matches!(&end[0], Event::ExperimentEnded { result, .. } if !result.kept && result.why.contains("reaching its budget of 250")),
        "{end:?}"
    );
    assert!(matches!(&end[1], Event::DecisionMade { .. }));
    assert_eq!(run.w.experiments[&id].state, State::Reverted);
    let later = watch("200");
    run.sync(&later);
    run.start(Role::Refiner, &later);
    assert!(run.pass().is_empty(), "no more assignments");
    let fresh = watch("900");
    run.sync(&fresh);
    assert!(!run.brief(&fresh).contains(BRIEF));
    let decision = run.w.experiments[&id].decision.expect("recorded");
    run.person(&Command::Overturn {
        decision,
        option: 1,
        reason: "the budget was too tight".into(),
    })
    .expect("overturned");
    assert!(run.brief(&fresh).contains(BRIEF));
}

#[test]
fn a_persons_overturn_of_the_outcome_restores_the_other_setup() {
    let mut run = Run::new();
    let id = run
        .experiment(start(Variant::Stages { stages: stages() }))
        .expect("started");
    judged(&mut run, id, MIXED_A, MIXED_B);
    assert_eq!(run.w.experiments[&id].state, State::Reverted);
    let fresh = watch("900");
    run.sync(&fresh);
    assert!(crate::workflow::workflows_of(&run.w, Some(&fresh), None).is_empty());
    let decision = run.w.experiments[&id].decision.expect("recorded");
    let control_member = keys(id, Arm::Control, 1, 100).remove(0);
    let overturned = run
        .w
        .overturned_on(&run.w.decisions[&decision].issue.clone());
    let events = run
        .person(&Command::Overturn {
            decision,
            option: 1,
            reason: "Vimes wants the patrol stage".into(),
        })
        .expect("overturned");
    assert_eq!(events.len(), 1, "no rule proposed: {events:?}");
    assert!(run.w.rules.is_empty());
    assert_eq!(run.w.experiments[&id].state, State::Kept);
    assert_eq!(
        crate::workflow::workflows_of(&run.w, Some(&fresh), None)[0]
            .stages
            .as_ref()
            .map(crate::model::WorkflowStages::to_values),
        Some(stages())
    );
    assert!(
        run.w.experiment_for(&control_member).is_none(),
        "members keep their arm"
    );
    assert_eq!(
        run.w
            .overturned_on(&run.w.decisions[&decision].issue.clone()),
        overturned,
        "no overturn on the member issue"
    );

    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    judged(&mut run, id, WORSE, BETTER);
    let fresh = watch("900");
    run.sync(&fresh);
    assert!(run.brief(&fresh).contains(BRIEF));
    let decision = run.w.experiments[&id].decision.expect("recorded");
    run.person(&Command::Overturn {
        decision,
        option: 2,
        reason: "the dusk line confuses Nobby".into(),
    })
    .expect("overturned");
    assert_eq!(run.w.experiments[&id].state, State::Reverted);
    assert!(run.brief(&fresh).contains(OWN_BRIEF));
    assert!(!run.brief(&fresh).contains(BRIEF));
    let variant_member = keys(id, Arm::Variant, 1, 100).remove(0);
    assert!(
        run.w.experiment_for(&variant_member).is_some(),
        "members keep their arm"
    );
}

/// A rule on trial in core, proposed on watch#1, with two issues merged
/// before it.
fn on_trial(run: &mut Run) {
    run.through(&watch("1"), 1, None);
    run.through(&watch("2"), 1, None);
    let by = AgentId::new("refiner-1");
    run.apply(Event::DecisionMade {
        decision: Decision {
            id: DecisionId(1),
            issue: watch("1"),
            by: by.clone(),
            kind: DecisionKind::Choice,
            question: "Which bar locks the gate?".into(),
            options: vec!["the iron bar".into(), "the wooden bar".into()],
            chosen: 1,
            reason: "it was nearer".into(),
            overturned_to: Some(0),
            overturn_reason: "Nobby forgot it".into(),
            cost: None,
            point: None,
            outcome: None,
            ran_as: None,
        },
    });
    run.apply(Event::RuleProposed {
        rule: Rule {
            id: RuleId(1),
            text: "Lock the gate. Prefer: the iron bar.".into(),
            decision: DecisionId(1),
            issue: watch("1"),
            decided_by: by,
            overturned_by: "person".into(),
            state: RuleState::Proposed,
            trial: None,
        },
    });
    run.person(&Command::Trial { rule: RuleId(1) })
        .expect("on trial");
}

#[test]
fn an_existing_rule_trial_runs_as_an_experiment() {
    let mut run = Run::new();
    on_trial(&mut run);
    run.through(&watch("3"), 0, None);
    run.through(&watch("4"), 0, None);
    let before = run.w.trial_events();
    assert_eq!(before.len(), 1, "{before:?}");
    let now = crate::experiment::experiment_events(&run.w);
    assert_eq!(now[0], before[0], "the unchanged RuleTrialEnded");
    let Event::DecisionMade { decision } = &now[1] else {
        panic!("{now:?}")
    };
    assert_eq!(
        decision.kind,
        DecisionKind::Experiment {
            experiment: ExperimentRef::Rule(RuleId(1))
        }
    );
    assert_eq!(decision.by, AgentId::new("experiment-rule-1"));
    for e in &now {
        assert_eq!(run.w.stream(e), Stream::Global);
        run.apply(e.clone());
    }
    assert_eq!(run.w.rules[&RuleId(1)].state, RuleState::Kept);
    let page = crate::text::experiments_page(&run.w, None);
    assert!(
        page.contains("experiment rule-1 in group core: kept"),
        "{page}"
    );
    assert!(page.contains("outcome decision"), "{page}");

    let fresh = watch("9");
    run.sync(&fresh);
    let has_rule = |w: &World| {
        w.rules_for(&fresh, &core())
            .iter()
            .any(|r| r.contains("iron bar"))
    };
    assert!(has_rule(&run.w), "a kept rule reaches it");
    let rules = run.w.rules.len();
    let overturned = run
        .person(&Command::Overturn {
            decision: decision.id,
            option: 2,
            reason: "the gate stuck shut on Hogswatch night".into(),
        })
        .expect("overturned");
    assert!(
        !overturned
            .iter()
            .any(|e| matches!(e, Event::RuleProposed { .. })),
        "{overturned:?}"
    );
    assert_eq!(run.w.rules.len(), rules, "no rule proposed");
    let rule = &run.w.rules[&RuleId(1)];
    assert_eq!(rule.state, RuleState::Reverted);
    assert!(rule.trial.as_ref().is_some_and(|t| t.answered));
    assert!(!has_rule(&run.w), "a reverted rule does not");

    let mut run = Run::new();
    on_trial(&mut run);
    run.w = World::from_loaded(run.w.objects(), Default::default());
    assert!(run.w.experiments.is_empty());
    run.through(&watch("3"), 0, None);
    assert!(
        run.w
            .rules_for(&watch("3"), &core())
            .iter()
            .any(|r| r.contains("iron bar")),
        "a member gets the rule"
    );
    run.through(&watch("4"), 0, None);
    let ended = crate::experiment::experiment_events(&run.w);
    assert_eq!(ended[0], before[0], "the same end after a restart");
}

#[test]
fn each_arm_starts_with_its_setup_and_a_corpus_variant_reaches_its_arm_after_a_restart() {
    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    let v = keys(id, Arm::Variant, 1, 100).remove(0);
    let c = keys(id, Arm::Control, 1, 100).remove(0);
    for i in [&v, &c] {
        run.sync(i);
    }
    assert!(run.brief(&v).contains(BRIEF) && !run.brief(&v).contains(OWN_BRIEF));
    assert!(run.brief(&c).contains(OWN_BRIEF) && !run.brief(&c).contains(BRIEF));

    let mut run = Run::new();
    let id = run
        .experiment(start(Variant::Agent {
            role: Role::Author,
            runtime: Some("hex".into()),
            model: Some("thaum".into()),
            effort: Some("high".into()),
        }))
        .expect("started");
    let v = keys(id, Arm::Variant, 2, 100);
    let c = keys(id, Arm::Control, 1, 100).remove(0);
    for i in v.iter().chain([&c]) {
        run.sync(i);
    }
    let check_source = |world: &World, issue: &IssueId, key: &str, experiment: ExperimentId| {
        let source = crate::settings::settings_read(
            world,
            &Target::Issue(issue.clone()),
            Some(Role::Author),
        )
        .unwrap()
        .into_iter()
        .find(|row| row.key == key)
        .unwrap()
        .source
        .unwrap();
        assert_eq!(source.level, "experiment", "{key}");
        assert_eq!(source.experiment, Some(experiment.0.to_string()), "{key}");
        assert_eq!(source.scope, Some(issue.to_string()), "{key}");
    };
    check_source(&run.w, &v[0], "model", id);
    let chosen = run.w.chosen(&core(), Role::Author, Some(&v[0]));
    assert_eq!(
        (
            chosen.runtime.as_deref(),
            chosen.model.as_deref(),
            chosen.effort.as_deref()
        ),
        (Some("hex"), Some("thaum"), Some("high"))
    );
    let chosen = run.w.chosen(&core(), Role::Author, Some(&c));
    assert_eq!(
        (chosen.runtime, chosen.model, chosen.effort),
        (None, None, None)
    );
    assert_eq!(
        run.w.chosen(&core(), Role::Reviewer, Some(&v[0])).model,
        None,
        "the variant is the author's only"
    );
    run.apply(Event::SettingSet {
        scope: Scope::Task(v[1].clone()),
        role: None,
        key: "effort".into(),
        value: Value::Text("low".into()),
        by: "person".into(),
    });
    assert_eq!(
        run.w
            .chosen(&core(), Role::Author, Some(&v[1]))
            .effort
            .as_deref(),
        Some("low"),
        "a person's value for the issue wins"
    );
    let listed = crate::text::settings(
        &run.w,
        &Target::parse(&v[0].to_string()),
        Some(Role::Author),
    )
    .expect("known");
    assert!(
        listed
            .lines()
            .any(|l| l.starts_with("  model") && l.contains(&format!("experiment {}", id.0))),
        "{listed}"
    );
    let here = run.w.here().clone();
    run.apply(Event::MachineListed {
        machine: here,
        listing: Box::new(crate::listing::Listing {
            routes: vec![crate::route::Route {
                id: "golems".into(),
                agents: vec![crate::model::AgentSpec {
                    id: "dorfl".into(),
                    runtime: "golem".into(),
                    model: "clay".into(),
                    effort: None,
                    escalate_to: None,
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    let held = run.w.selection(&core(), Role::Author, Some(&v[0])).refused;
    assert!(
        held.as_ref()
            .is_some_and(|why| why.contains(&format!("experiment {} runs hex", id.0))),
        "{held:?}"
    );
    let free = run.w.selection(&core(), Role::Author, Some(&c));
    assert_eq!(
        (free.model.unwrap().0.as_str(), free.refused),
        ("clay", None)
    );

    let mut run = Run::new();
    let id = run
        .experiment(start(Variant::Stages { stages: stages() }))
        .expect("started");
    let v = keys(id, Arm::Variant, 2, 100);
    let c = keys(id, Arm::Control, 1, 100).remove(0);
    for i in v.iter().chain([&c]) {
        run.sync(i);
    }
    let read = |w: &World, i: &IssueId| {
        crate::workflow::workflows_of(w, Some(i), None)
            .first()
            .and_then(|w| w.stages.as_ref())
            .map(crate::model::WorkflowStages::to_values)
    };
    assert_eq!(
        read(&run.w, &v[0]),
        Some(stages()),
        "read before its first step"
    );
    assert_eq!(read(&run.w, &c), None);
    for i in [&v[0], &c] {
        assert!(!run.w.controlled(i));
        let flow = run.w.issue_flow(i);
        assert!(flow.control.allows(flow.first_name()));
    }
    run.step(&v[0]);
    run.step(&c);
    run.pass();
    assert_eq!(read(&run.w, &v[0]), Some(stages()), "after its first step");
    assert_eq!(read(&run.w, &c), None);
    assert_eq!(
        crate::workflow::workflows_of(&run.w, None, Some(&ProjectId::new("watch")))
            .iter()
            .filter(|w| w.stages.is_some())
            .count(),
        2,
        "a project read gives both variant issues theirs"
    );
    let own = vec![serde_json::json!({"name": "only"})];
    run.apply(Event::WorkflowSet {
        workflow: crate::model::IssueWorkflow {
            agents: Default::default(),
            agents_commit: None,
            issue: v[1].clone(),
            stages: Some(crate::model::WorkflowStages::from_values(own.clone())),
            planned: true,
            runs: true,
            until: None,
            at_ms: 5,
        },
    });
    assert_eq!(read(&run.w, &v[1]), Some(own), "its own stages win");

    use crate::settings::Level;
    use crate::variants::VARIANT;
    let mut run = Run::new();
    for name in ["lamp", "candle"] {
        run.apply(Event::VariantSet {
            id: name.into(),
            variant: crate::variants::Variant {
                id: name.into(),
                pieces: Vec::new(),
            },
        });
    }
    let id = run
        .experiment(start(Variant::Corpus {
            role: Role::Author,
            name: "lamp".into(),
        }))
        .expect("started");
    let v = keys(id, Arm::Variant, 2, 100);
    let c = keys(id, Arm::Control, 1, 100).remove(0);
    for i in v.iter().chain([&c]) {
        run.sync(i);
        run.start(Role::Refiner, i);
    }
    run.pass();
    run.apply(Event::SettingSet {
        scope: Scope::Task(v[1].clone()),
        role: None,
        key: VARIANT.into(),
        value: Value::Text("candle".into()),
        by: "person".into(),
    });
    check_source(&run.w, &v[0], VARIANT, id);
    let answers = |w: &World| {
        let task = |i: &IssueId| Scope::Task(i.clone());
        let level = |i: &IssueId| {
            w.resolve(&task(i), Some(Role::Author), VARIANT)
                .map(|r| (r.level, r.by))
        };
        (
            w.variant_for(&task(&v[0]), Role::Author),
            w.variant_for(&task(&c), Role::Author),
            w.variant_for(&task(&v[1]), Role::Author),
            w.variant_for(&task(&v[0]), Role::Reviewer),
            level(&v[0]),
            level(&c).map(|(l, _)| l),
            level(&v[1]).map(|(l, _)| l),
        )
    };
    let want = (
        Some("lamp".to_string()),
        None,
        Some("candle".to_string()),
        None,
        Some((Level::Experiment, Some(format!("experiment {}", id.0)))),
        None,
        Some(Level::Task),
    );
    assert_eq!(
        answers(&run.w),
        want,
        "the variant arm, the control, a task value"
    );
    let restarted = World::from_loaded(run.w.objects(), Default::default());
    assert_eq!(answers(&restarted), want, "the same after a restart");
}

#[test]
fn the_experiments_page_lists_running_and_finished_and_a_gate_started_ones_record() {
    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    let c = keys(id, Arm::Control, 2, 100);
    run.through(&c[0], 2, None);
    run.sync(&c[1]);
    run.start(Role::Refiner, &c[1]);
    run.pass();
    let page = crate::text::experiments_page(&run.w, Some(&run.scores()));
    assert!(page.contains("experiment 1 of watch: running"), "{page}");
    assert!(page.contains("variant: the author brief"), "{page}");
    assert!(
        page.contains("control: 2 joined, 1 done; rounds so far: 3.000 (n=1)"),
        "{page}"
    );
    assert!(
        page.contains("variant: 0 joined, 0 done; rounds so far: none scored"),
        "{page}"
    );

    let mut run = Run::new();
    let id = run.experiment(start(brief_variant())).expect("started");
    judged(
        &mut run,
        id,
        with_cost(WORSE, Some(300)),
        with_cost(BETTER, Some(200)),
    );
    let page = crate::text::experiments_page(&run.w, None);
    assert!(page.contains("experiment 1 of watch: kept"), "{page}");
    let line = |arm: &str| {
        page.lines()
            .find(|l| l.starts_with(&format!("  {arm}: 5 counted, 5 scored, mean")))
            .unwrap_or_else(|| panic!("{arm}\n{page}"))
    };
    assert!(line("control").ends_with(", 300 cents per issue"), "{page}");
    assert!(line("variant").ends_with(", 200 cents per issue"), "{page}");
    assert!(page.contains("(95% interval); spent 2500 cents"), "{page}");
    assert!(page.contains("improvement "), "{page}");
    assert!(page.contains("kept: the 95% interval"), "{page}");
    assert!(page.contains("outcome decision 1"), "{page}");

    let mut run = Run::new();
    let mut s = start(brief_variant());
    s.origin = Origin::Gate("gate-7".into());
    s.replay = vec![ReplayMeasure {
        measure: "rounds".into(),
        difference: -800,
        low: -1200,
        high: -400,
        cost_cents: Some(340),
    }];
    let id = run.experiment(s).expect("started");
    judged(&mut run, id, WORSE, BETTER);
    let decision = run.w.experiments[&id].decision.expect("recorded");
    run.person(&Command::Overturn {
        decision,
        option: 2,
        reason: "Vimes prefers the old brief".into(),
    })
    .expect("overturned");
    let page = crate::text::experiments_page(&run.w, None);
    for want in [
        "started by gate record gate-7",
        "replay report: rounds difference -0.800 [-1.200, -0.400], cost 340 cents",
        "control: 5 counted, 5 scored",
        "variant: 5 counted, 5 scored",
        "kept: the 95% interval",
        "outcome decision 1: \"keep the variant\", made by experiment-1, overturned by a person \
         to \"revert to the control\": Vimes prefers the old brief",
    ] {
        assert!(page.contains(want), "{want}\n{page}");
    }
    let mut run = Run::new();
    run.experiment(start(brief_variant())).expect("started");
    let page = crate::text::experiments_page(&run.w, None);
    assert!(page.contains("started by Sam Vimes, a person"), "{page}");
}

#[test]
fn experiment_start_is_checked_and_one_runs_at_a_time_over_a_projects_issues() {
    let mut run = Run::new();
    let refused = |run: &mut Run, s: Start, want: &str| {
        let why = run.experiment(s).expect_err("refused");
        assert!(why.contains(want), "{want}: {why}");
    };
    for share in [0, 100] {
        let mut s = start(brief_variant());
        s.share = share;
        refused(&mut run, s, "--share takes a percent from 1 to 99");
    }
    let mut s = start(brief_variant());
    s.judge.score = "dragons".into();
    refused(&mut run, s, "no score dragons");
    let mut s = start(brief_variant());
    s.size = 4;
    refused(&mut run, s, "at least 5 per arm");
    let mut s = start(brief_variant());
    s.project = ProjectId::new("ankh");
    refused(&mut run, s, "there is no project ankh");
    run.experiment(start(brief_variant())).expect("started");
    refused(
        &mut run,
        start(brief_variant()),
        "already runs experiment 1",
    );
    let agent = run
        .w
        .events(
            Some(&AgentId::new("refiner-1")),
            &Command::ExperimentStart {
                start: Box::new(start(brief_variant())),
            },
        )
        .expect_err("refused");
    assert!(agent.contains("a person's"), "{agent}");

    let mut run = Run::new();
    on_trial(&mut run);
    let refused = run.experiment(start(brief_variant())).expect_err("refused");
    assert!(refused.contains("a trial of rule 1"), "{refused}");

    let mut run = Run::new();
    run.through(&watch("1"), 1, None);
    run.through(&watch("2"), 1, None);
    run.experiment(start(brief_variant())).expect("started");
    run.apply(Event::RuleProposed {
        rule: Rule {
            id: RuleId(1),
            text: "Lock the gate.".into(),
            decision: DecisionId(1),
            issue: watch("1"),
            decided_by: AgentId::new("refiner-1"),
            overturned_by: "person".into(),
            state: RuleState::Proposed,
            trial: None,
        },
    });
    let refused = run
        .person(&Command::Trial { rule: RuleId(1) })
        .expect_err("refused");
    assert!(refused.contains("experiment 1"), "{refused}");
}
