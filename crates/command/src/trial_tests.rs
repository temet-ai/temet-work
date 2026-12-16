//! Rules on trial: a rule on trial is kept when the issues it reaches merge no
//! worse than as many the group merged before, else reverted. A person's keep or
//! drop wins over either.

pub(crate) use crate::fixture::trial::{RULE, Run, before, id, watch};

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::ids::{AgentId, ProjectId};
use crate::model::Role;
use crate::settings::Value;

fn core() -> GroupId {
    GroupId::new("core")
}

fn ends_with_rule(task: &str) -> bool {
    task.ends_with(&format!("- {RULE}\n"))
}

#[test]
fn a_trial_ends_kept_when_the_measure_improves_reverted_when_it_worsens_and_a_persons_keep_or_drop_wins()
 {
    let mut run = before();
    let started = run.trial(1).expect("a person may");
    assert_eq!(
        started,
        vec![Event::RuleTrialStarted {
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

    let mut run = self::before();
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

    let mut run = self::before();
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
fn a_re_review_in_the_same_round_counts_as_one_round_and_an_overturn_after_the_merge_not_at_all() {
    let mut run = Run::new(2);
    run.sync(&watch("1"), false);
    run.through(&watch("1"), 0, 0, true);
    let i = &run.w.issues[&watch("1")];
    assert_eq!(i.reviews.len(), 2, "reviewed twice");
    assert_eq!(i.measured.as_ref().map(|m| m.rounds), Some(1));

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
fn trial_members_come_from_the_logged_start_and_one_closed_without_a_merge_gives_up_its_place() {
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
fn a_trial_is_refused_without_enough_issues_before_it_beside_another_in_its_group_for_an_agent_or_an_unproposed_rule()
 {
    let mut run = Run::new(2);
    run.merged(&watch("1"), 1, 1);
    run.propose(1, &watch("1"));
    let refused = run.trial(1).expect_err("one merged of two");
    assert!(refused.contains("core has merged 1 of the 2"), "{refused}");
    assert_eq!(run.state(1), RuleState::Proposed);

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
