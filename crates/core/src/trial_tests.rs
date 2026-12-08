//! Rules on trial: a rule on trial is kept when the issues it reaches merge no
//! worse than as many the group merged before, else reverted. A person's keep or
//! drop wins over either.

use super::*;
use crate::command::Command;
use crate::effect::Effect;
use crate::event::Verdict;
use crate::ids::{AgentId, DecisionId, FolderId, MachineId, ProjectId};
use crate::model::{AgentState, Decision, DecisionKind, Plan, Role};
use crate::settings::{Scope, Value};

const RULE: &str = "Lock the gate at night. Prefer: the iron bar. Why: Nobby forgot it";

fn id(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

fn watch(key: &str) -> IssueId {
    id("watch", key)
}

fn core() -> GroupId {
    GroupId::new("core")
}

/// The group that takes `project`'s issues: core takes watch, night takes ankh.
fn group_of(project: &str) -> GroupId {
    GroupId::new(if project == "watch" { "core" } else { "night" })
}

/// A world and every event applied to it, in order, so a test can replay them.
struct Run {
    w: World,
    log: Vec<Event>,
    agents: u32,
}

impl Run {
    /// Two groups, core on watch and night on ankh, each with one work folder,
    /// and trials of `n` issues.
    fn new(n: u64) -> Self {
        let mut run = Self {
            w: World::default(),
            log: Vec::new(),
            agents: 0,
        };
        for (group, project) in [("core", "watch"), ("night", "ankh")] {
            run.apply(Event::GroupCreated {
                group: GroupId::new(group),
                name: format!("The {group} watch"),
                projects: vec![ProjectId::new(project)],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 10,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            });
            run.apply(Event::FolderAdded {
                folder: FolderId::new(project),
                project: ProjectId::new(project),
                machine: MachineId::new("morpork"),
                path: format!("/srv/{project}"),
                kind: Default::default(),
            });
        }
        run.apply(Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: TRIAL_ISSUES.into(),
            value: Value::Number(n),
            by: "person".into(),
        });
        run
    }

    fn apply(&mut self, event: Event) -> Vec<Effect> {
        let out = self.w.apply(&event);
        self.log.push(event);
        out
    }

    /// Runs `command` as a person, applying the events it becomes.
    fn person(&mut self, command: &Command) -> Result<Vec<Event>, String> {
        let events = self.w.events(None, command)?;
        for e in &events {
            self.apply(e.clone());
        }
        Ok(events)
    }

    fn sync(&mut self, issue: &IssueId, closed: bool) {
        self.apply(Event::IssueSynced {
            issue: issue.clone(),
            title: format!("Mend the gate, part {}", issue.key),
            milestone: None,
            depends_on: Vec::new(),
            order: issue.key.parse().unwrap_or(0),
            closed,
        });
    }

    /// Starts an agent of `role` on `issue` for its project's group.
    fn start(&mut self, role: Role, issue: &IssueId) -> AgentId {
        self.start_for(role, issue, group_of(&issue.project.0))
    }

    /// Starts an agent of `role` on `issue` for `group`, as its logged start
    /// names it.
    fn start_for(&mut self, role: Role, issue: &IssueId, group: GroupId) -> AgentId {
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
            group,
            role,
            issue: Some(issue.clone()),
            machine: MachineId::new("morpork"),
            folder,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        agent
    }

    /// A decision on `issue` by `by`, then a person's overturn of it when
    /// `overturned`. Returns its id.
    fn decide(&mut self, issue: &IssueId, by: &AgentId, overturned: bool) -> DecisionId {
        let n = DecisionId(self.w.decisions.len() as u64 + 1);
        self.apply(Event::DecisionMade {
            decision: Decision {
                id: n,
                issue: issue.clone(),
                by: by.clone(),
                kind: DecisionKind::Choice,
                question: "Which bar locks the gate?".into(),
                options: vec!["the iron bar".into(), "the wooden bar".into()],
                chosen: 1,
                reason: "it was nearer".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        if overturned {
            self.overturn(n);
        }
        n
    }

    fn overturn(&mut self, decision: DecisionId) {
        self.apply(Event::DecisionOverturned {
            decision,
            to: 0,
            reason: "Nobby forgot it".into(),
            by: "person".into(),
        });
    }

    /// Takes `issue` from its refiner's start to its merge, with `overturns`
    /// decisions overturned, `blocks` review rounds blocked, and, when
    /// `ci_again`, a failed check reviewed again in the same round.
    fn through(&mut self, issue: &IssueId, overturns: usize, blocks: u8, ci_again: bool) {
        let refiner = self.start(Role::Refiner, issue);
        self.finish(issue, refiner, overturns, blocks, ci_again);
    }

    /// As [`Run::through`], for an issue whose refiner has started.
    fn finish(
        &mut self,
        issue: &IssueId,
        refiner: AgentId,
        overturns: usize,
        blocks: u8,
        ci_again: bool,
    ) {
        for _ in 0..overturns {
            self.decide(issue, &refiner, true);
        }
        self.apply(Event::PlanWritten {
            issue: issue.clone(),
            plan: Plan::default(),
        });
        assert_eq!(self.w.issues[issue].stage, Stage::Working, "{issue} placed");
        let author = self.start(Role::Author, issue);
        let ready = |issue: &IssueId| Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(format!("7{}", issue.key)),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        };
        let verdict = |round: u8, approve: bool| Event::ReviewFinished {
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
        let checks = |passed: bool| Event::ChecksFinished {
            issue: issue.clone(),
            passed,
            failing: Vec::new(),
        };
        self.apply(ready(issue));
        for round in 1..=blocks {
            self.apply(verdict(round, false));
            self.apply(ready(issue));
        }
        let last = blocks + 1;
        self.apply(verdict(last, true));
        if ci_again {
            self.apply(checks(false));
            self.apply(ready(issue));
            self.apply(verdict(last, true));
        }
        self.apply(checks(true));
        assert_eq!(
            self.w.issues[issue].stage,
            Stage::Merging,
            "{issue} merging"
        );
        self.apply(Event::Merged {
            issue: issue.clone(),
            repo: None,
        });
        assert_eq!(self.w.issues[issue].stage, Stage::Done, "{issue} done");
        for agent in [refiner, author] {
            self.apply(Event::AgentChanged {
                agent,
                state: AgentState::Ended,
                lost: false,
            });
        }
    }

    /// Syncs `issue` and takes it to its merge, as [`Run::through`].
    fn merged(&mut self, issue: &IssueId, overturns: usize, blocks: u8) {
        self.sync(issue, false);
        self.through(issue, overturns, blocks, false);
    }

    /// A rule proposed from a decision on `issue`, as an overturn proposes it.
    fn propose(&mut self, rule: u64, issue: &IssueId) {
        let by = AgentId::new("refiner-1");
        let decision = self.decide(issue, &by, true);
        self.apply(Event::RuleProposed {
            rule: Rule {
                id: RuleId(rule),
                text: RULE.into(),
                decision,
                issue: issue.clone(),
                decided_by: by,
                overturned_by: "person".into(),
                state: RuleState::Proposed,
                trial: None,
            },
        });
    }

    fn trial(&mut self, rule: u64) -> Result<Vec<Event>, String> {
        self.person(&Command::Trial { rule: RuleId(rule) })
    }

    fn state(&self, rule: u64) -> RuleState {
        self.w.rules[&RuleId(rule)].state
    }

    /// The task a fresh agent of `role` on `issue` would be briefed with.
    fn brief(&self, role: Role, issue: &IssueId) -> String {
        self.w
            .launch(&group_of(&issue.project.0), role, issue, None)
            .expect("known")
            .brief
            .task
    }

    /// Applies each trial end that is due, as the host does after a batch.
    fn end_trials(&mut self) -> Vec<Event> {
        let due = self.w.trial_events();
        for e in &due {
            self.apply(e.clone());
        }
        due
    }
}

/// Two issues merged in core, each with one overturn and two review rounds,
/// and the rule proposed from watch#1, with trials of two issues.
fn before() -> Run {
    let mut run = Run::new(2);
    run.merged(&watch("1"), 1, 1);
    run.merged(&watch("2"), 1, 1);
    run.propose(1, &watch("1"));
    run
}

fn ends_with_rule(task: &str) -> bool {
    task.ends_with(&format!("- {RULE}\n"))
}

#[test]
fn a_trial_that_improves_the_measure_ends_kept() {
    let mut run = before();
    let started = run.trial(1).expect("a person may");
    let [Event::GateOpened { gate }, rest @ ..] = started.as_slice() else {
        panic!("the trial's gate opens first: {started:?}");
    };
    assert!(matches!(
        gate.review.state,
        crate::gate::ReviewState::Skipped { .. }
    ));
    assert!(matches!(
        gate.replay.state,
        crate::gate::ReplayState::NotReplayed { .. } | crate::gate::ReplayState::Skipped { .. }
    ));
    assert_eq!(
        rest,
        [Event::RuleTrialStarted {
            rule: RuleId(1),
            group: core(),
            size: 2,
            measure: Measure::OverturnsAndRounds,
            before: vec![watch("2"), watch("1")],
        }]
    );
    assert_eq!(run.state(1), RuleState::OnTrial);
    run.merged(&watch("3"), 0, 0);
    assert!(run.w.trial_events().is_empty(), "one of two merged");
    run.merged(&watch("4"), 0, 0);
    let ended = run.end_trials();
    assert_eq!(
        ended,
        vec![Event::RuleTrialEnded {
            rule: RuleId(1),
            issues: vec![watch("3"), watch("4")],
            before: Tally {
                issues: 2,
                overturned: 2,
                rounds: 4
            },
            during: Tally {
                issues: 2,
                overturned: 0,
                rounds: 2
            },
            kept: true,
        }]
    );
    assert_eq!(run.state(1), RuleState::Kept);
    assert!(run.w.trial_events().is_empty(), "it ends once");
    run.sync(&watch("5"), false);
    assert!(ends_with_rule(&run.brief(Role::Refiner, &watch("5"))));
    run.sync(&id("ankh", "9"), false);
    assert!(ends_with_rule(&run.brief(Role::Refiner, &id("ankh", "9"))));
}

#[test]
fn a_trial_that_worsens_the_measure_ends_reverted() {
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 2);
    run.merged(&watch("4"), 0, 2);
    let ended = run.end_trials();
    let [
        Event::RuleTrialEnded {
            during,
            before,
            kept,
            ..
        },
    ] = ended.as_slice()
    else {
        panic!("one end: {ended:?}");
    };
    assert_eq!((during.rounds, before.rounds, *kept), (6, 4, false));
    assert_eq!(run.state(1), RuleState::Reverted);
    run.sync(&watch("5"), false);
    assert!(!run.brief(Role::Refiner, &watch("5")).contains(RULE));
}

#[test]
fn a_persons_keep_or_drop_wins_over_the_trial() {
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.person(&Command::Proposal {
        rule: RuleId(1),
        keep: false,
    })
    .expect("a rule on trial can be dropped");
    assert_eq!(run.state(1), RuleState::Dropped);
    run.sync(&watch("4"), false);
    assert!(!run.brief(Role::Refiner, &watch("4")).contains(RULE));
    run.through(&watch("4"), 0, 0, false);
    assert!(run.w.trial_events().is_empty(), "the person's drop stands");
    assert_eq!(run.state(1), RuleState::Dropped);

    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 2);
    run.merged(&watch("4"), 0, 2);
    run.end_trials();
    assert_eq!(run.state(1), RuleState::Reverted);
    run.person(&Command::Proposal {
        rule: RuleId(1),
        keep: true,
    })
    .expect("a reverted rule can be kept");
    assert_eq!(run.state(1), RuleState::Kept);
    let again = run
        .person(&Command::Proposal {
            rule: RuleId(1),
            keep: false,
        })
        .expect_err("answered once");
    assert!(again.contains("kept, not proposed"), "{again}");
}

#[test]
fn a_re_review_in_the_same_round_counts_as_one_round() {
    let mut run = Run::new(2);
    run.sync(&watch("1"), false);
    run.through(&watch("1"), 0, 0, true);
    let i = &run.w.issues[&watch("1")];
    assert_eq!(i.reviews.len(), 2, "reviewed twice");
    assert_eq!(i.measured.as_ref().map(|m| m.rounds), Some(1));
}

#[test]
fn an_overturn_after_the_merge_is_not_counted() {
    let mut run = Run::new(2);
    run.merged(&watch("1"), 1, 1);
    run.sync(&watch("2"), false);
    let refiner = run.start(Role::Refiner, &watch("2"));
    let late = run.decide(&watch("2"), &refiner, false);
    run.finish(&watch("2"), refiner, 0, 1, false);
    let tally = |run: &Run| run.w.tally(&[watch("1"), watch("2")]);
    let at_merge = tally(&run);
    run.overturn(late);
    assert_eq!(run.w.overturned_on(&watch("2")), 1, "overturned now");
    assert_eq!(
        run.w.issues[&watch("2")]
            .measured
            .as_ref()
            .map(|m| m.overturned),
        Some(0)
    );
    assert_eq!(tally(&run), at_merge);
    assert_eq!(at_merge.overturned, 1);
}

#[test]
fn trial_members_come_from_the_logged_start_not_the_configuration() {
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    for (group, project) in [("core", "ankh"), ("night", "watch")] {
        run.apply(Event::GroupCreated {
            group: GroupId::new(group),
            name: format!("The {group} watch"),
            projects: vec![ProjectId::new(project)],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 10,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
    }
    let members = |w: &World| w.rules[&RuleId(1)].trial.clone().expect("trial").issues;
    assert_eq!(members(&run.w), vec![watch("3")]);
    run.sync(&watch("4"), false);
    run.sync(&watch("5"), false);
    assert_eq!(run.w.issues[&watch("5")].group, Some(GroupId::new("night")));
    run.start_for(Role::Refiner, &watch("4"), GroupId::new("night"));
    let refiner = run.start_for(Role::Refiner, &watch("5"), core());
    assert_eq!(members(&run.w), vec![watch("3"), watch("5")]);
    run.finish(&watch("5"), refiner, 0, 0, false);
    let ended = run.end_trials();
    let [Event::RuleTrialEnded { issues, kept, .. }] = ended.as_slice() else {
        panic!("one end: {ended:?}");
    };
    assert_eq!(
        (issues.clone(), *kept),
        (vec![watch("3"), watch("5")], true)
    );
    let (replayed, _) = World::replay(&run.log);
    assert_eq!(replayed.rules, run.w.rules);
    assert_eq!(replayed.rules[&RuleId(1)].state, RuleState::Kept);
    assert_eq!(
        replayed.issues[&watch("3")]
            .started_by
            .as_ref()
            .map(|s| &s.group),
        Some(&core())
    );
}

#[test]
fn every_brief_of_a_trial_issue_ends_with_the_rule() {
    let mut run = before();
    run.sync(&watch("3"), false);
    let early = run.start(Role::Refiner, &watch("3"));
    run.trial(1).expect("a person may");
    run.sync(&watch("4"), false);
    run.sync(&watch("5"), false);
    run.sync(&watch("6"), false);
    run.sync(&id("ankh", "1"), false);
    assert!(ends_with_rule(&run.brief(Role::Refiner, &watch("4"))));
    run.start(Role::Refiner, &watch("4"));
    run.start(Role::Refiner, &watch("5"));
    run.start(Role::Refiner, &watch("6"));
    run.start(Role::Refiner, &id("ankh", "1"));
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        for joined in ["4", "5"] {
            let task = run.brief(role, &watch(joined));
            assert!(ends_with_rule(&task), "{role:?} on watch#{joined}: {task}");
        }
        for out in [watch("3"), watch("6"), id("ankh", "1")] {
            assert!(!run.brief(role, &out).contains(RULE), "{role:?} on {out}");
        }
    }
    let _ = early;
}

#[test]
fn a_trial_needs_as_many_issues_before_it() {
    let mut run = Run::new(2);
    run.merged(&watch("1"), 1, 1);
    run.propose(1, &watch("1"));
    let refused = run.trial(1).expect_err("one merged of two");
    assert!(refused.contains("core has merged 1 of the 2"), "{refused}");
    assert_eq!(run.state(1), RuleState::Proposed);
}

#[test]
fn a_trial_issue_closed_without_a_merge_gives_up_its_place() {
    let mut run = before();
    run.trial(1).expect("a person may");
    run.sync(&watch("3"), false);
    run.start(Role::Refiner, &watch("3"));
    run.sync(&watch("3"), true);
    assert_eq!(run.w.issues[&watch("3")].stage, Stage::Done);
    run.merged(&watch("4"), 0, 0);
    assert!(run.w.trial_events().is_empty(), "watch#3 gave up its place");
    run.merged(&watch("5"), 0, 0);
    let ended = run.end_trials();
    let [Event::RuleTrialEnded { issues, during, .. }] = ended.as_slice() else {
        panic!("one end: {ended:?}");
    };
    assert_eq!(issues, &vec![watch("4"), watch("5")]);
    assert_eq!(during.issues, 2);
    assert_eq!(
        run.w.rules[&RuleId(1)]
            .trial
            .as_ref()
            .map(|t| t.issues.clone()),
        Some(vec![watch("3"), watch("4"), watch("5")])
    );
}

#[test]
fn a_second_trial_in_a_group_is_refused() {
    let mut run = Run::new(1);
    run.merged(&watch("1"), 1, 1);
    run.merged(&id("ankh", "1"), 1, 1);
    run.propose(1, &watch("1"));
    run.propose(2, &watch("1"));
    run.propose(3, &id("ankh", "1"));
    run.trial(1).expect("a person may");
    let refused = run.trial(2).expect_err("core tries rule 1");
    assert!(refused.contains("rule 1 is on trial in core"), "{refused}");
    run.trial(3).expect("night has none on trial");
    assert_eq!(run.state(3), RuleState::OnTrial);
}

#[test]
fn trial_is_refused_for_an_agent_and_a_rule_not_proposed() {
    let mut run = before();
    let agent = AgentId::new("author-1");
    let by_agent = run
        .w
        .events(Some(&agent), &Command::Trial { rule: RuleId(1) })
        .expect_err("an agent");
    assert!(by_agent.contains("a person's"), "{by_agent}");
    let unknown = run.trial(9).expect_err("unknown");
    assert!(unknown.contains("no rule 9"), "{unknown}");
    run.person(&Command::Proposal {
        rule: RuleId(1),
        keep: true,
    })
    .expect("kept");
    let kept = run.trial(1).expect_err("kept");
    assert!(kept.contains("kept, not proposed"), "{kept}");
    run.propose(2, &watch("99"));
    let unstarted = run.trial(2).expect_err("never started");
    assert!(unstarted.contains("never started"), "{unstarted}");
}

#[test]
fn status_shows_issues_left_on_trial_and_a_finished_trials_numbers() {
    let status = |run: &Run| crate::text::text(&run.w, &Default::default());
    let mut run = before();
    assert!(status(&run).contains("  1 proposed: "), "{}", status(&run));
    run.trial(1).expect("a person may");
    let line = "; on trial in core: 2 of 2 issues left, none in it yet\n";
    assert!(status(&run).contains(line), "{}", status(&run));
    run.merged(&watch("3"), 0, 0);
    run.sync(&watch("4"), false);
    run.start(Role::Refiner, &watch("4"));
    let line = "; on trial in core: 1 of 2 issues left (watch#3, watch#4 in it)\n";
    assert!(status(&run).contains(line), "{}", status(&run));
    assert!(status(&run).contains("  1 on trial: "), "{}", status(&run));
    run.apply(Event::RuleAnswered {
        rule: RuleId(1),
        keep: true,
    });
    let line = " (from decision 3 on watch#1, decided by refiner-1, overturned by person); a person answered it during its trial\n";
    assert!(status(&run).contains("  1 kept: "), "{}", status(&run));
    assert!(status(&run).contains(line), "{}", status(&run));
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.merged(&watch("4"), 0, 0);
    run.end_trials();
    let line = "; trial over 2 issues: 0 overturned and 2 review rounds, against 2 and 4 in the 2 before\n";
    assert!(status(&run).contains(line), "{}", status(&run));
    assert!(status(&run).contains("  1 kept: "), "{}", status(&run));
}

#[test]
fn the_host_ends_a_trial_in_the_batch_of_its_last_merge() {
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.sync(&watch("4"), false);
    let refiner = run.start(Role::Refiner, &watch("4"));
    let mut last = run.log.len();
    run.finish(&watch("4"), refiner, 0, 0, false);
    while !matches!(run.log[last], Event::Merged { .. }) {
        last += 1;
    }
    let (world, _) = World::replay(&run.log[..last]);
    let mut host = crate::host::Host::new(world, Vec::new());
    host.handle(0, run.log[last].clone()).expect("logged");
    let logged = host.logged();
    assert!(
        logged
            .iter()
            .any(|(_, e)| matches!(e, Event::RuleTrialEnded { kept: true, .. })),
        "{logged:?}"
    );
    assert_eq!(host.world().rules[&RuleId(1)].state, RuleState::Kept);
}

#[test]
fn trial_issues_is_five_built_in_and_at_least_one() {
    assert_eq!(
        crate::settings::builtin(TRIAL_ISSUES),
        Some(Value::Number(5))
    );
    assert!(crate::settings::parse_value(TRIAL_ISSUES, "0").is_err());
    assert_eq!(
        crate::settings::parse_value(TRIAL_ISSUES, "3"),
        Ok(Value::Number(3))
    );
    let spec = crate::settings::spec(TRIAL_ISSUES).expect("a setting");
    assert!(matches!(spec.agents, crate::settings::Agents::MayNot(_)));
}

impl Run {
    /// The gate events of the clock, applied.
    fn gates(&mut self) -> Vec<Event> {
        let due = self.w.gate_events(0, 0);
        for e in &due {
            self.apply(e.clone());
        }
        due
    }

    /// The gate of rule `rule`'s trial.
    fn gate_of(&self, rule: u64) -> &crate::gate::Gate {
        self.w
            .gates
            .values()
            .find(|g| g.trial() == Some(RuleId(rule)))
            .expect("the trial's gate")
    }
}

#[test]
fn a_rule_trial_with_gate_budget_zero_is_judged_without_a_conflict_check() {
    let mut run = before();
    let started = run.trial(1).expect("a person may");
    assert!(matches!(
        started.as_slice(),
        [Event::GateOpened { .. }, Event::RuleTrialStarted { .. }]
    ));
    assert_eq!(run.gate_of(1).state, crate::gate::GateState::Live);
    run.merged(&watch("3"), 0, 0);
    run.merged(&watch("4"), 0, 0);
    let ended = run.end_trials();
    assert!(matches!(
        ended.as_slice(),
        [Event::RuleTrialEnded { kept: true, .. }]
    ));
    let judged = run.gates();
    assert!(
        judged.iter().any(|e| matches!(
            e,
            Event::GateJudged {
                judgement: crate::gate::Judgement::Pass(_),
                ..
            }
        )),
        "{judged:?}"
    );
    assert_eq!(run.gate_of(1).state, crate::gate::GateState::Passed);
}

#[test]
fn a_trial_started_before_the_gate_ends_by_not_worse() {
    let mut run = before();
    let size = 2;
    let start = run.w.trial_event(RuleId(1)).expect("it may start");
    run.apply(start);
    assert!(run.w.gates.is_empty());
    run.merged(&watch("3"), 0, 0);
    run.merged(&watch("4"), 0, 0);
    let ended = run.end_trials();
    assert!(matches!(
        ended.as_slice(),
        [Event::RuleTrialEnded { kept: true, issues, .. }] if issues.len() == size
    ));
    assert!(run.gates().is_empty());
    assert_eq!(run.state(1), RuleState::Kept);
}

#[test]
fn a_persons_keep_during_a_gated_trial_takes_over_its_finished_report_and_replay() {
    use crate::gate::{EffectSource, GateEffect, ReplayState, ReviewState, ScoreDiff};
    let mut run = before();
    run.trial(1).expect("a person may");
    let id = run.gate_of(1).id;
    let effect = GateEffect {
        source: EffectSource::Replay,
        main: "rounds".into(),
        diffs: vec![ScoreDiff {
            score: "rounds".into(),
            diff_milli: 100,
            low_milli: -200,
            high_milli: 400,
            n_control: 12,
            n_variant: 12,
        }],
    };
    let trial = run.w.gates.get_mut(&id).expect("the trial's gate");
    trial.review.state = ReviewState::Done {
        conflicts: Vec::new(),
        near: Vec::new(),
    };
    trial.replay.state = ReplayState::Done;
    trial.replay.effect = Some(effect.clone());
    let kept = run
        .person(&Command::Proposal {
            rule: RuleId(1),
            keep: true,
        })
        .expect("a person may");
    let person = kept
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.clone()),
            _ => None,
        })
        .expect("a person's gate");
    assert_eq!(
        person.review.state,
        ReviewState::Done {
            conflicts: Vec::new(),
            near: Vec::new(),
        },
        "the finished conflict report is not run again"
    );
    assert_eq!(person.replay.state, ReplayState::Done);
    assert_eq!(
        person.replay.effect,
        Some(effect),
        "the replay is not run again"
    );
}

#[test]
fn a_persons_keep_during_a_gated_trial_supersedes_its_gate_and_one_after_it_passed_opens_none() {
    let mut run = before();
    run.trial(1).expect("a person may");
    let kept = run
        .person(&Command::Proposal {
            rule: RuleId(1),
            keep: true,
        })
        .expect("a person may");
    assert!(
        kept.iter().any(|e| matches!(
            e,
            Event::GateSuperseded { why, .. } if why == "a person kept the rule"
        )),
        "{kept:?}"
    );
    let person = kept
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.clone()),
            _ => None,
        })
        .expect("a person's gate");
    assert!(matches!(
        person.proposer,
        crate::gate::Proposer::Person { .. }
    ));
    assert_ne!(
        person.replay.state,
        crate::gate::ReplayState::NotReplayed {
            why: "a person's answer on a rule is not replayed".into()
        }
    );

    let mut run = before();
    run.trial(1).expect("a person may");
    let dropped = run
        .person(&Command::Proposal {
            rule: RuleId(1),
            keep: false,
        })
        .expect("a person may");
    assert!(
        dropped.iter().any(|e| matches!(
            e,
            Event::GateSuperseded { why, by: None, .. } if why == "a person dropped the rule"
        )),
        "{dropped:?}"
    );
    assert!(
        !dropped
            .iter()
            .any(|e| matches!(e, Event::GateOpened { .. })),
        "{dropped:?}"
    );
    assert_eq!(run.gate_of(1).state, crate::gate::GateState::Superseded);

    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.merged(&watch("4"), 0, 0);
    run.end_trials();
    run.gates();
    assert_eq!(run.gate_of(1).state, crate::gate::GateState::Passed);
    let kept = run
        .person(&Command::Proposal {
            rule: RuleId(1),
            keep: true,
        })
        .expect("a person may");
    assert!(
        !kept.iter().any(|e| matches!(e, Event::GateOpened { .. })),
        "{kept:?}"
    );

    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.merged(&watch("4"), 0, 0);
    run.end_trials();
    run.gates();
    let dropped = run
        .person(&Command::Proposal {
            rule: RuleId(1),
            keep: false,
        })
        .expect("a person may");
    let gate = dropped
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.clone()),
            _ => None,
        })
        .expect("a drop of a passed rule opens a person's gate");
    assert!(gate.changes[0].after.is_none());
}

#[test]
fn a_second_gated_trial_waits_while_another_rule_is_on_trial() {
    let mut run = before();
    run.propose(2, &watch("2"));
    run.w.takes_replays = true;
    run.apply(Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: "replay_budget".into(),
        value: Value::Number(1000),
        by: "person".into(),
    });
    run.trial(1).expect("a person may");
    run.trial(2).expect("no rule is on trial yet");
    let replays = run.gates();
    let gates: Vec<crate::ids::GateId> = replays
        .iter()
        .filter_map(|e| match e {
            Event::GateReplayStarted { gate, .. } => Some(*gate),
            _ => None,
        })
        .collect();
    assert_eq!(gates.len(), 2, "{replays:?}");
    for gate in gates {
        run.apply(Event::GateReplayed {
            gate,
            effect: crate::gate::GateEffect {
                source: crate::gate::EffectSource::Replay,
                main: "rounds".into(),
                diffs: vec![crate::gate::ScoreDiff {
                    score: "rounds".into(),
                    diff_milli: 0,
                    low_milli: -300,
                    high_milli: 300,
                    n_control: 8,
                    n_variant: 8,
                }],
            },
            cache: None,
        });
    }
    for _ in 0..2 {
        let next = run.gates();
        assert!(
            next.iter()
                .filter(|e| matches!(e, Event::RuleTrialStarted { .. }))
                .count()
                <= 1,
            "{next:?}"
        );
        assert!(
            !next.iter().any(|e| matches!(e, Event::GateJudged { .. })),
            "the second trial waits, unjudged: {next:?}"
        );
    }
    let on_trial = run
        .w
        .rules
        .values()
        .filter(|r| r.state == RuleState::OnTrial)
        .count();
    assert_eq!(on_trial, 1);
    let waiting = run.gate_of(2);
    assert!(!waiting.settled(), "{:?}", waiting.state);
}

#[test]
fn a_rule_trial_replays_before_it_starts() {
    let mut run = before();
    run.w.takes_replays = true;
    run.apply(Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: "replay_budget".into(),
        value: Value::Number(1000),
        by: "person".into(),
    });
    let started = run.trial(1).expect("a person may");
    assert!(matches!(started.as_slice(), [Event::GateOpened { .. }]));
    let replay = run.gates();
    let gate = run.gate_of(1).id;
    assert!(
        replay
            .iter()
            .any(|e| matches!(e, Event::GateReplayStarted { .. })),
        "{replay:?}"
    );
    run.apply(Event::GateReplayed {
        gate,
        effect: crate::gate::GateEffect {
            source: crate::gate::EffectSource::Replay,
            main: "rounds".into(),
            diffs: vec![crate::gate::ScoreDiff {
                score: "rounds".into(),
                diff_milli: 0,
                low_milli: -300,
                high_milli: 300,
                n_control: 8,
                n_variant: 8,
            }],
        },
        cache: None,
    });
    let next = run.gates();
    assert!(
        next.iter()
            .any(|e| matches!(e, Event::RuleTrialStarted { .. })),
        "{next:?}"
    );
    assert_eq!(run.state(1), RuleState::OnTrial);
}
