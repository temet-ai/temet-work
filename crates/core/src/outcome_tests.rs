//! What came of a verdict or a ruling (temet-work#371): when an issue settles
//! each, what is counted on the issue, and which `[[agent]]` it is counted
//! under.

use std::collections::BTreeMap;

use super::*;
use crate::command::Command;
use crate::effect::Effect;
use crate::event::{Event, Verdict};
use crate::ids::{FolderId, GroupId, MachineId, ProjectId};
use crate::model::{AgentSpec, Check, Decision, Plan, Review, Stage};
use crate::settings::{Scope, Value};
use crate::view::View;

fn watch44() -> IssueId {
    IssueId::new("ankh", "44")
}

fn group() -> GroupId {
    GroupId::new("watch")
}

fn spec(id: &str, model: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: "alpha".into(),
        model: model.into(),
        effort: None,
        escalate_to: None,
    }
}

/// ankh#44, planned and worked on by author-1, in a group whose reviewer runs
/// as `vimes` and whose arbiter runs as `vetinari`, both on alpha's sonnet.
struct Run {
    w: World,
    reviewers: u32,
    decisions: u64,
}

impl Run {
    /// With `rounds` review rounds before the arbiter rules.
    fn new(rounds: u64) -> Self {
        let mut run = Run {
            w: World::default(),
            reviewers: 0,
            decisions: 0,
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
                agents: [
                    (Role::Author, spec("coder", "sonnet")),
                    (Role::Reviewer, spec("vimes", "sonnet")),
                    (Role::Arbiter, spec("vetinari", "sonnet")),
                ]
                .into(),
            },
            Event::SettingSet {
                scope: Scope::Project(ankh),
                role: None,
                key: "review_rounds".into(),
                value: Value::Number(rounds),
                by: "file".into(),
            },
            Event::IssueSynced {
                issue: watch44(),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                closed: false,
            },
        ] {
            run.apply(event);
        }
        run.start("refiner-1", Role::Refiner, None);
        let plan = Command::Plan {
            issue: watch44(),
            plan: Plan {
                checks: vec![Check::new("the clock strikes thirteen", "listening")],
                repos: Vec::new(),
                settings: BTreeMap::new(),
                bug_test: None,
            },
        };
        let events = run
            .w
            .events(Some(&AgentId::new("refiner-1")), &plan)
            .expect("accepted");
        for e in events {
            run.apply(e);
        }
        assert_eq!(run.w.issues[&watch44()].stage, Stage::Working);
        run.start("author-1", Role::Author, Some("sonnet"));
        run
    }

    fn apply(&mut self, event: Event) -> Vec<Effect> {
        self.w.apply(&event)
    }

    fn start(&mut self, id: &str, role: Role, model: Option<&str>) {
        self.apply(Event::AgentStarted {
            agent: AgentId::new(id),
            group: group(),
            role,
            issue: Some(watch44()),
            machine: MachineId::new("morpork"),
            folder: None,
            secret_digest: None,
            runtime: Some("alpha".into()),
            model: model.map(Into::into),
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        });
    }

    /// The author's ready, which starts the next round.
    fn ready(&mut self) -> u8 {
        self.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        self.w.issues[&watch44()].round
    }

    /// The author's ready, then the verdict of the round it starts, by a
    /// reviewer on sonnet.
    fn review(&mut self, approve: bool) {
        if self.w.running(&watch44(), Role::Reviewer).is_none() {
            self.reviewers += 1;
            let id = format!("reviewer-{}", self.reviewers);
            self.start(&id, Role::Reviewer, Some("sonnet"));
        }
        let round = self.ready();
        self.verdict(round, approve);
    }

    fn verdict(&mut self, round: u8, approve: bool) {
        let verdict = if approve {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: vec!["the clock still strikes twelve".into()],
            }
        };
        self.apply(Event::ReviewFinished {
            issue: watch44(),
            round,
            verdict,
            failed: None,
            open: None,
        });
    }

    fn checks(&mut self, passed: bool) {
        self.apply(Event::ChecksFinished {
            issue: watch44(),
            passed,
            failing: Vec::new(),
        });
    }

    /// The arbiter's ruling, or a person's.
    fn rule(&mut self, by: &str, approve: bool) -> DecisionId {
        self.decisions += 1;
        let id = DecisionId(self.decisions);
        self.apply(Event::DecisionMade {
            decision: Decision {
                id,
                issue: watch44(),
                by: AgentId::new(by),
                kind: DecisionKind::Ruling { approve },
                question: "Is the clock mended?".into(),
                options: vec!["merge".into(), "fix first".into()],
                chosen: if approve { 0 } else { 1 },
                reason: "it strikes thirteen".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        id
    }

    /// Takes the issue to the arbiter and has `vetinari` rule.
    fn arbitrated(&mut self, approve: bool) -> DecisionId {
        self.start("arbiter-1", Role::Arbiter, Some("sonnet"));
        self.rule("arbiter-1", approve)
    }

    fn overturn(&mut self, decision: DecisionId) {
        let to = 1 - self.w.decisions[&decision].chosen;
        self.apply(Event::DecisionOverturned {
            decision,
            to,
            reason: "the hands are stuck".into(),
            by: "person".into(),
        });
    }

    fn merge(&mut self) {
        assert_eq!(self.w.issues[&watch44()].stage, Stage::Merging);
        self.apply(Event::Merged {
            issue: watch44(),
            repo: None,
        });
        assert_eq!(self.w.issues[&watch44()].stage, Stage::Done);
    }

    fn reviews(&self) -> Vec<Option<Outcome>> {
        self.w.issues[&watch44()]
            .reviews
            .iter()
            .map(|r| r.outcome)
            .collect()
    }

    fn review_at(&self, at: usize) -> &Review {
        &self.w.issues[&watch44()].reviews[at]
    }

    /// The issue's count of `outcome` for `role` run as `ran_as`.
    fn count(&self, role: Role, ran_as: Option<&str>, outcome: Outcome) -> u64 {
        self.w.issues[&watch44()]
            .outcomes
            .iter()
            .filter(|c| c.role == role && c.ran_as.as_deref() == ran_as && c.outcome == outcome)
            .map(|c| c.count)
            .sum()
    }

    /// Every count the issue holds, as (role, agent, outcome, count).
    fn counts(&self) -> Vec<(Role, Option<String>, Outcome, u64)> {
        self.w.issues[&watch44()]
            .outcomes
            .iter()
            .map(|c| (c.role, c.ran_as.clone(), c.outcome, c.count))
            .collect()
    }
}

#[test]
fn a_block_the_next_round_approves_after_the_fix_reads_borne_out() {
    let mut run = Run::new(9);
    run.review(false);
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Fixing { round: 1 });
    assert_eq!(run.reviews(), [None], "nothing settles a block yet");
    run.review(true);
    assert_eq!(run.review_at(0).outcome, Some(Outcome::BorneOut));
    assert_eq!(
        run.count(Role::Reviewer, Some("vimes"), Outcome::BorneOut),
        1
    );
    // The approval waits for the merge.
    assert_eq!(run.review_at(1).outcome, None);
    run.checks(true);
    run.merge();
    assert_eq!(run.review_at(1).outcome, Some(Outcome::Merged));
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Merged, 1),
            (Role::Reviewer, Some("vimes".into()), Outcome::BorneOut, 1),
        ]
    );
}

#[test]
fn a_block_an_arbiter_merges_past_reads_overruled() {
    let mut run = Run::new(1);
    run.review(false);
    assert_eq!(
        run.w.issues[&watch44()].stage,
        Stage::Arbitration { round: 1 }
    );
    run.checks(true);
    let ruling = run.arbitrated(true);
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Merging);
    // Nothing settles the block or the ruling before the merge.
    assert_eq!(run.reviews(), [None]);
    assert_eq!(run.w.decisions[&ruling].outcome, None);
    assert_eq!(run.w.decisions[&ruling].ran_as.as_deref(), Some("vetinari"));
    run.merge();
    assert_eq!(run.review_at(0).outcome, Some(Outcome::Overruled));
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Overruled, 1),
            (Role::Arbiter, Some("vetinari".into()), Outcome::Kept, 1),
        ]
    );
}

#[test]
fn an_overturned_ruling_reads_overturned() {
    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    let ruling = run.arbitrated(true);
    run.overturn(ruling);
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Overturned));
    assert_eq!(
        run.count(Role::Arbiter, Some("vetinari"), Outcome::Overturned),
        1
    );
    // The overturn sent the change back, and the block waits for the fix.
    assert!(matches!(
        run.w.issues[&watch44()].stage,
        Stage::Fixing { .. }
    ));
    assert_eq!(run.reviews(), [None]);
    run.review(true);
    assert_eq!(run.review_at(0).outcome, Some(Outcome::BorneOut));
    run.checks(true);
    run.merge();
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Merged, 1),
            (Role::Reviewer, Some("vimes".into()), Outcome::BorneOut, 1),
            (
                Role::Arbiter,
                Some("vetinari".into()),
                Outcome::Overturned,
                1
            ),
        ]
    );
}

#[test]
fn a_ruling_overturned_after_its_merge_goes_from_kept_to_overturned() {
    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    let ruling = run.arbitrated(true);
    run.merge();
    assert_eq!(run.count(Role::Arbiter, Some("vetinari"), Outcome::Kept), 1);
    run.overturn(ruling);
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Overturned));
    assert_eq!(run.count(Role::Arbiter, Some("vetinari"), Outcome::Kept), 0);
    assert_eq!(
        run.count(Role::Arbiter, Some("vetinari"), Outcome::Overturned),
        1
    );
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Done);
    // Once more does nothing.
    run.overturn(ruling);
    assert_eq!(
        run.count(Role::Arbiter, Some("vetinari"), Outcome::Overturned),
        1
    );
}

#[test]
fn an_approval_ci_fails_reads_sent_back_and_the_next_merged() {
    let mut run = Run::new(9);
    run.review(true);
    assert_eq!(run.reviews(), [None]);
    run.checks(false);
    assert_eq!(run.review_at(0).outcome, Some(Outcome::SentBack));
    run.review(true);
    run.checks(true);
    run.merge();
    assert_eq!(
        run.reviews(),
        [Some(Outcome::SentBack), Some(Outcome::Merged)]
    );
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Merged, 1),
            (Role::Reviewer, Some("vimes".into()), Outcome::SentBack, 1),
        ]
    );
}

#[test]
fn a_ruling_to_merge_then_failed_ci_leaves_the_block_to_the_next_approval() {
    let mut run = Run::new(1);
    run.review(false);
    let ruling = run.arbitrated(true);
    run.checks(false);
    assert_eq!(run.reviews(), [None], "the failed CI settles no block");
    assert_eq!(run.w.decisions[&ruling].outcome, None);
    run.review(true);
    assert_eq!(run.reviews(), [Some(Outcome::BorneOut), None]);
    run.checks(true);
    run.merge();
    assert_eq!(
        run.reviews(),
        [Some(Outcome::BorneOut), Some(Outcome::Merged)]
    );
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));
}

#[test]
fn an_arbiters_ruling_to_fix_takes_an_approval_back() {
    let mut run = Run::new(1);
    run.review(true);
    // A person's block of the same round, then the arbiter.
    run.verdict(1, false);
    assert_eq!(run.reviews(), [Some(Outcome::SentBack), None]);
    let ruling = run.arbitrated(false);
    assert_eq!(run.w.decisions[&ruling].outcome, None);
    run.review(true);
    run.checks(true);
    run.merge();
    assert_eq!(
        run.reviews(),
        [
            Some(Outcome::SentBack),
            Some(Outcome::BorneOut),
            Some(Outcome::Merged)
        ]
    );
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));
}

#[test]
fn an_approval_a_person_moves_back_reads_sent_back() {
    for send in [false, true] {
        let mut run = Run::new(9);
        run.review(true);
        assert_eq!(run.reviews(), [None]);
        if send {
            run.apply(Event::Refined {
                issue: watch44(),
                title: None,
                checks: None,
                send: true,
            });
        } else {
            run.apply(Event::Moved {
                issue: watch44(),
                stage: Stage::Ready,
            });
        }
        // The rounds are gone, and the counts keep what they came to.
        assert!(run.w.issues[&watch44()].reviews.is_empty(), "{send}");
        assert_eq!(
            run.counts(),
            [(Role::Reviewer, Some("vimes".into()), Outcome::SentBack, 1)],
            "{send}"
        );
    }
}

#[test]
fn a_ruling_a_person_moves_back_reads_by_what_it_ruled() {
    for (approve, outcome) in [(true, Outcome::Overturned), (false, Outcome::Kept)] {
        let mut run = Run::new(1);
        run.review(false);
        let ruling = run.arbitrated(approve);
        run.apply(Event::Moved {
            issue: watch44(),
            stage: Stage::Ready,
        });
        assert_eq!(run.w.decisions[&ruling].outcome, Some(outcome), "{approve}");
        // The block went with its round without being counted.
        assert_eq!(
            run.counts(),
            [(Role::Arbiter, Some("vetinari".into()), outcome, 1)],
            "{approve}"
        );
    }
}

#[test]
fn a_conflict_a_closed_pull_request_and_a_refused_merge_settle_nothing() {
    let mut run = Run::new(9);
    run.review(true);
    run.apply(Event::PullConflicts {
        issue: watch44(),
        repo: None,
    });
    assert_eq!(run.reviews(), [None]);
    assert!(run.w.issues[&watch44()].outcomes.is_empty());
}

#[test]
fn a_persons_ruling_counts_under_no_agent() {
    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    let ruling = run.rule("person", true);
    assert_eq!(run.w.decisions[&ruling].ran_as, None);
    run.merge();
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));
    assert_eq!(run.count(Role::Arbiter, None, Outcome::Kept), 1);
}

#[test]
fn a_verdict_records_the_agent_its_reviewer_runs_as() {
    let mut run = Run::new(9);
    run.review(false);
    assert_eq!(run.review_at(0).ran_as.as_deref(), Some("vimes"));
    // A task's model setting started the next reviewer on another model.
    let mut other = Run::new(9);
    other.apply(Event::SettingSet {
        scope: Scope::Task(watch44()),
        role: None,
        key: "model".into(),
        value: Value::Text("haiku".into()),
        by: "person".into(),
    });
    other.start("reviewer-9", Role::Reviewer, Some("haiku"));
    other.review(false);
    assert_eq!(other.review_at(0).ran_as, None);
    // And a verdict with no reviewer running, as a person's, has none.
    let mut person = Run::new(9);
    person.ready();
    person.verdict(1, false);
    assert_eq!(person.review_at(0).reviewer, None);
    assert_eq!(person.review_at(0).ran_as, None);
}

#[test]
fn the_counts_survive_a_load_that_holds_out_done_rounds() {
    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    run.arbitrated(true);
    run.merge();
    let counts = run.counts();
    assert_eq!(counts.len(), 2);
    let none = BTreeMap::new();
    let loaded = run.w.objects().without_done_plans();
    let w = World::from_loaded(loaded, BTreeMap::new());
    assert!(
        w.issues[&watch44()].reviews.is_empty(),
        "the rounds are held out"
    );
    assert!(w.decisions.is_empty(), "the decisions are held out");
    assert_eq!(
        w.issues[&watch44()].outcomes,
        run.w.issues[&watch44()].outcomes
    );
    assert_eq!(View::new(&w, &none).judged, View::new(&run.w, &none).judged);
    assert_eq!(View::new(&w, &none).judged.outcomes.len(), 2);
}

#[test]
fn counts_stay_sorted_and_hold_no_zero() {
    let mut counts = Vec::new();
    let vimes = "vimes".to_string();
    count(
        &mut counts,
        Role::Reviewer,
        Some(&vimes),
        Outcome::Merged,
        true,
    );
    count(&mut counts, Role::Arbiter, None, Outcome::Kept, true);
    count(&mut counts, Role::Reviewer, None, Outcome::Merged, true);
    count(
        &mut counts,
        Role::Reviewer,
        Some(&vimes),
        Outcome::Merged,
        true,
    );
    let order: Vec<(Role, Option<&str>, u64)> = counts
        .iter()
        .map(|c| (c.role, c.ran_as.as_deref(), c.count))
        .collect();
    assert_eq!(
        order,
        [
            (Role::Reviewer, None, 1),
            (Role::Reviewer, Some("vimes"), 2),
            (Role::Arbiter, None, 1)
        ]
    );
    count(&mut counts, Role::Arbiter, None, Outcome::Kept, false);
    count(&mut counts, Role::Arbiter, None, Outcome::Kept, false);
    assert_eq!(counts.len(), 2);
}
