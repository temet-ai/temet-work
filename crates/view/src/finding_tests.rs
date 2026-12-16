//! An issue whose plan changes nothing: its review, its way back to the plan and its close.

use super::*;
use crate::finding::{Change, Closing, Comment, FINDING_BYTES};
use crate::view::{CloseKind, StageRowState, StopState};
use crate::world::tests::named;

const FINDING: &str = "The lamp is lit at dusk already.\n\nThe night log of Tuesday shows it.";
const DEFAULT: [&str; 5] = ["plan", "plan-review", "implement", "review", "merge"];
const RENAMED: [&str; 5] = ["draft", "second-look", "build", "audit", "land"];

fn flow([plan, look, build, audit, land]: [&str; 5]) -> String {
    format!(
        "[[stage]]\nname='{plan}'\n\
         [[stage]]\nname='{look}'\nreviewers=['vimes','vetinari']\n\
         [[stage]]\nname='{build}'\ncheckout='worktree'\n\
         [[stage]]\nname='{audit}'\nreviewers=['vimes']\n\
         [[stage]]\nname='{land}'\nmerge=true\ncheck='make lamps'\n\
         [[stage]]\nname='ring'\nrun='ring the bell'\n"
    )
}

fn unchanged() -> Plan {
    Plan {
        checks: vec![crate::model::Check {
            done_when: "the lamp lights at dusk".into(),
            proven_by: "the night log".into(),
            state: None,
        }],
        change: Some(Change::Nothing),
        finding: Some(format!("{FINDING}\u{7}\n")),
        ..Plan::default()
    }
}

struct Case {
    w: World,
    log: Vec<Event>,
    notes: u32,
}

impl Case {
    fn new(names: [&str; 5]) -> Self {
        let (mut w, mut log) = flow_world(&flow(names));
        for e in [Event::IssueFlowsEnabled, Event::AfterMergeStagesEnabled] {
            push_event(&mut w, &mut log, e);
        }
        Self { w, log, notes: 0 }
    }

    fn push(&mut self, e: Event) -> Vec<Effect> {
        push_event(&mut self.w, &mut self.log, e)
    }

    fn issue(&self) -> &Issue {
        &self.w.issues[&watch_12()]
    }

    fn start(&mut self, role: Role) -> (AgentId, crate::launch::Launch) {
        start_role(&mut self.w, &mut self.log, role, None)
    }

    fn plan(&mut self, plan: Plan) -> Vec<Effect> {
        let (refiner, _) = self.start(Role::Refiner);
        self.notes += 1;
        let note = Command::Note {
            issue: watch_12(),
            id: format!("01950000-0000-7000-8000-0000000002{:02}", self.notes),
            kind: "result".into(),
            text: "The lamp".into(),
            replaces: None,
            step: None,
        };
        run_cmd(&mut self.w, &mut self.log, &refiner, &note);
        let plan = Command::Plan {
            issue: watch_12(),
            plan,
        };
        run_cmd(&mut self.w, &mut self.log, &refiner, &plan)
    }

    fn vote(&mut self, by: &AgentId, verdict: Verdict) -> Vec<Effect> {
        run_cmd(&mut self.w, &mut self.log, by, &review(verdict))
    }

    fn approve(&mut self) -> Vec<Effect> {
        let seats = [self.start(Role::Reviewer).0, self.start(Role::Reviewer).0];
        seats
            .iter()
            .flat_map(|r| self.vote(r, Verdict::Approve))
            .collect()
    }

    fn progress(&mut self, comment: Comment, problem: Option<&str>) -> Vec<Effect> {
        let closing = Closing {
            comment,
            problem: problem.map(str::to_owned),
            ..self.issue().selection.closing.clone().expect("admitted")
        };
        self.push(Event::FindingProgress {
            issue: watch_12(),
            closing,
        })
    }

    fn closed(&mut self) -> Vec<Effect> {
        let c = self.issue().selection.closing.clone().expect("admitted");
        self.push(Event::FindingClosed {
            issue: watch_12(),
            plan: c.plan,
            execution: c.execution,
        })
    }

    fn row(&self, stage: &str) -> crate::view::StageRow {
        crate::view::issue_view(&self.w, self.issue())
            .stages
            .into_iter()
            .find(|r| r.stage == stage)
            .expect("stage row")
    }
}

fn review(verdict: Verdict) -> Command {
    Command::Review {
        issue: watch_12(),
        verdict,
        failed: Vec::new(),
        open: Vec::new(),
    }
}

fn blocked() -> Verdict {
    Verdict::Block {
        points: vec![LAMP.into()],
    }
}

fn close() -> Effect {
    Effect::CloseFinding { issue: watch_12() }
}

/// What a recovery pass starts in `w`, beside the agents it stops.
fn owed(w: &World) -> Vec<Effect> {
    let mut out = w.missing().start;
    out.retain(|e| !matches!(e, Effect::StopAgent { .. }));
    out
}

fn closes(out: &[Effect]) -> usize {
    out.iter().filter(|e| **e == close()).count()
}

/// Whether nothing in `out` works on a branch, a pull request or a plain close.
fn branchless(out: &[Effect]) -> bool {
    !out.iter().any(|e| {
        matches!(
            e,
            Effect::Prepare { .. }
                | Effect::ReadIssueBranches { .. }
                | Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
                | Effect::PrepareReview { .. }
                | Effect::RunBugTest { .. }
                | Effect::RunMergeCheck { .. }
                | Effect::Merge { .. }
                | Effect::RunAfterMerge { .. }
                | Effect::RunStage { .. }
                | Effect::Close { .. }
        )
    })
}

#[test]
fn a_plan_that_changes_nothing_is_reviewed_and_its_issue_closed_with_the_finding() {
    for names in [DEFAULT, RENAMED] {
        closes_after_every_approval(names);
    }
    a_finding_goes_with_change_none_and_a_flow_that_reviews_it();
    a_rejected_finding_returns_to_the_plan();
    an_overturned_approval_goes_back_to_the_plan();
    a_waiting_workflow_closes_on_a_persons_start();
    a_close_waits_for_scope_and_its_milestones_run();
    a_close_waits_for_dependencies_and_a_person_may_close_it();
}

fn closes_after_every_approval(names: [&str; 5]) {
    let [plan, look, build, audit, land] = names;
    let mut c = Case::new(names);
    let out = c.plan(unchanged());
    assert_eq!(out.iter().filter(|e| starts_a_reviewer(e)).count(), 2);
    assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
    assert_eq!(c.issue().finding(), Some(FINDING));
    assert_eq!(
        c.w.events(None, &named(&c.w, &watch_12(), land)),
        Err("the finding is not approved".into())
    );
    for stage in [build, audit, land] {
        let why = crate::moves::may_move(&c.w, c.issue(), stage).unwrap_err();
        assert!(
            why.contains(if stage == land { look } else { plan }),
            "{why}"
        );
    }

    let (first, launch) = c.start(Role::Reviewer);
    assert!(launch.brief.task.contains(FINDING), "{}", launch.brief.task);
    let (second, _) = c.start(Role::Reviewer);
    let out = c.vote(&first, Verdict::Approve);
    assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
    assert_eq!(closes(&owed(&c.w)), 0);
    let out = c.vote(&second, Verdict::Approve);
    assert!(branchless(&out) && closes(&out) == 1, "{out:?}");
    assert_eq!(c.issue().stage, Stage::Merging);
    assert!(c.w.folders.values().all(|f| f.holder.is_none()));
    for stage in [build, audit] {
        assert_eq!(c.row(stage).state, StageRowState::Skipped, "{stage}");
    }
    assert_eq!(
        c.row(land).start_refusal.as_deref(),
        Some("the issue is already being closed with its finding")
    );
    assert_eq!(owed(&c.w), [close()]);
    let (replayed, _) = World::replay(&c.log);
    assert_eq!(replayed.issues[&watch_12()], *c.issue());
    let reloaded = World::from_loaded(c.w.objects(), c.w.catalog.clone());
    assert_eq!(reloaded.issues[&watch_12()], *c.issue());
    assert_eq!(owed(&reloaded), [close()]);

    assert!(c.progress(Comment::Sent, None).is_empty());
    assert!(crate::moves::may_move(&c.w, c.issue(), plan).is_err());
    assert_eq!(c.progress(Comment::Posted, None), [close()]);
    assert!(c.progress(Comment::Due, Some("late")).is_empty());
    assert_eq!(
        c.issue().selection.closing.as_ref().unwrap().comment,
        Comment::Posted
    );
    let out = c.closed();
    assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
    let i = c.issue();
    assert_eq!(i.stage, Stage::Done);
    assert!(i.closed_by_loop && !i.has_merged && i.merged.is_empty() && i.after_merge.is_empty());
    assert_eq!(
        crate::view::issue_view(&c.w, i).close_kind,
        Some(CloseKind::ClosedWithFinding)
    );
    assert!(owed(&c.w).is_empty());
    assert!(c.closed().is_empty());
}

fn a_finding_goes_with_change_none_and_a_flow_that_reviews_it() {
    let full = flow(DEFAULT);
    let unreviewed = "[[stage]]\nname='plan'\n[[stage]]\nname='implement'\ncheckout='worktree'\n\
                      [[stage]]\nname='review'\nreviewers=['vimes']\n\
                      [[stage]]\nname='merge'\nmerge=true";
    let unmerged = "[[stage]]\nname='plan'\n[[stage]]\nname='look'\nreviewers=['vimes']\n\
                    [[stage]]\nname='implement'\ncheckout='worktree'";
    type Case<'a> = (&'a str, fn(&mut Plan), &'a str);
    let cases: [Case; 8] = [
        (&full, |p| p.change = None, "goes with change: none"),
        (&full, |p| p.finding = None, "needs a finding"),
        (&full, |p| p.finding = Some(" \u{7}".into()), "needs a"),
        (&full, |p| p.bug_test = Some("make".into()), "bug_test"),
        (&full, |p| p.repos = vec![ProjectId::new("watch")], "repos"),
        (
            &full,
            |p| p.finding = Some("x".repeat(FINDING_BYTES + 1)),
            "at most",
        ),
        (unreviewed, |_| {}, "needs a review stage"),
        (unmerged, |_| {}, "needs a merge stage"),
    ];
    for (flow, change, why) in cases {
        let (mut w, mut log) = flow_world(flow);
        let (refiner, _) = start_role(&mut w, &mut log, Role::Refiner, None);
        let mut plan = unchanged();
        change(&mut plan);
        let refused = w
            .events(
                Some(&refiner),
                &Command::Plan {
                    issue: watch_12(),
                    plan,
                },
            )
            .unwrap_err();
        assert!(refused.contains(why), "{why}: {refused}");
    }
    let old = r#"{"checks":[{"done_when":"a","proven_by":"b"}]}"#;
    let plan: Plan = serde_json::from_str(old).unwrap();
    assert_eq!(plan.finding(), None);
    assert!(!serde_json::to_string(&plan).unwrap().contains("finding"));
}

fn a_rejected_finding_returns_to_the_plan() {
    let ordinary = || Plan {
        change: None,
        finding: None,
        ..unchanged()
    };
    for (ruled, replacement) in [
        (false, ordinary()),
        (true, ordinary()),
        (false, unchanged()),
        (true, unchanged()),
    ] {
        let finding = replacement.finding().is_some();
        let case = format!("ruled {ruled}, finding {finding}");
        let text = flow(DEFAULT).replace(
            "reviewers=['vimes','vetinari']",
            "reviewers=['vimes','vetinari']\nrounds=2",
        );
        let (w, log) = flow_world(&text);
        let mut c = Case { w, log, notes: 0 };
        c.plan(unchanged());
        let (first, _) = c.start(Role::Reviewer);
        let (second, _) = c.start(Role::Reviewer);
        c.vote(&first, Verdict::Approve);
        let before = c.issue().flow.as_ref().unwrap().generation;
        let mut out = c.vote(&second, blocked());
        if ruled {
            c.plan(unchanged());
            let seats = [c.start(Role::Reviewer).0, c.start(Role::Reviewer).0];
            for seat in &seats {
                c.vote(seat, blocked());
            }
            assert_eq!(c.issue().stage, Stage::Arbitration { round: 2 }, "{case}");
            let (arbiter, launch) = c.start(Role::Arbiter);
            assert!(launch.brief.task.contains(FINDING), "{case}");
            out = run_cmd(
                &mut c.w,
                &mut c.log,
                &arbiter,
                &Command::Rule {
                    issue: watch_12(),
                    approve: false,
                    reason: "1 upheld: it was dark\n2 upheld: it was dark".into(),
                    question: None,
                },
            );
        }
        assert!(branchless(&out) && closes(&out) == 0, "{case}: {out:?}");
        assert_eq!(c.issue().stage, Stage::Refining, "{case}");
        let state = c.issue().flow.as_ref().unwrap();
        assert_eq!(state.stage, "plan", "{case}");
        assert!(state.generation > before, "{case}");
        assert!(c.w.events(Some(&first), &review(Verdict::Approve)).is_err());

        let out = c.plan(replacement);
        let covered = ruled && finding;
        assert_eq!(closes(&out), usize::from(covered), "{case}: {out:?}");
        assert!(branchless(&out), "{case}: {out:?}");
        assert!(c.w.events(Some(&first), &review(Verdict::Approve)).is_err());
        if covered {
            continue;
        }
        assert!(matches!(c.issue().stage, Stage::InReview { .. }), "{case}");
        let out = c.approve();
        assert_eq!(closes(&out), usize::from(finding), "{case}: {out:?}");
        assert_eq!(branchless(&out), finding, "{case}: {out:?}");
        if !finding {
            assert_eq!(c.issue().stage, Stage::Working, "{case}");
        }
    }
}

fn an_overturned_approval_goes_back_to_the_plan() {
    let text = flow(DEFAULT).replace("'vetinari']", "'vetinari']\nrounds=1");
    for posted in [false, true] {
        let (w, log) = flow_world(&text);
        let mut c = Case { w, log, notes: 0 };
        c.plan(unchanged());
        let seats = [c.start(Role::Reviewer).0, c.start(Role::Reviewer).0];
        for seat in &seats {
            c.vote(seat, blocked());
        }
        let (arbiter, _) = c.start(Role::Arbiter);
        let rule = Command::Rule {
            issue: watch_12(),
            approve: true,
            reason: "1 rejected: it was lit\n2 rejected: it was lit".into(),
            question: None,
        };
        let out = run_cmd(&mut c.w, &mut c.log, &arbiter, &rule);
        assert_eq!(closes(&out), 1, "{out:?}");
        if posted {
            c.progress(Comment::Sent, None);
            c.progress(Comment::Posted, None);
        }
        let ruling =
            c.w.decisions
                .values()
                .find(|d| matches!(d.kind, crate::model::DecisionKind::Ruling { .. }))
                .expect("ruling");
        let overturn = Event::DecisionOverturned {
            decision: ruling.id,
            to: 1 - ruling.chosen,
            reason: "the lamp was dark".into(),
            by: "person".into(),
        };
        let out = c.push(overturn);
        assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
        if posted {
            assert_eq!(owed(&c.w), [close()], "too late for a posted finding");
            continue;
        }
        assert_eq!(c.issue().stage, Stage::Refining);
        assert_eq!(c.issue().selection.closing, None);
        let out = c.plan(Plan {
            change: None,
            finding: None,
            ..unchanged()
        });
        assert_eq!(closes(&out), 0, "{out:?}");
        assert!(matches!(c.issue().stage, Stage::InReview { .. }));
        c.approve();
        assert_eq!(c.issue().stage, Stage::Working);
    }
}

fn a_close_waits_for_scope_and_its_milestones_run() {
    let run = |until: Option<&str>| Event::MilestoneRunSet {
        project: ProjectId::new("watch"),
        milestone: MilestoneId::new("dusk"),
        action: crate::milestone_run::Action::Run,
        until: None,
        until_stage: until.map(str::to_owned),
    };
    let takes = |milestone: &str| Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("watch")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new(milestone)],
        refining_at_once: 2,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    };
    let cases = [
        (run(Some("plan-review")), run(None), "the milestone blocks"),
        (takes("dawn"), takes("dusk"), "no group covers"),
    ];
    for (blocks, frees, why) in cases {
        let mut c = Case::new(DEFAULT);
        c.push(Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "Keep the watch lamp lit".into(),
            milestone: Some(MilestoneId::new("dusk")),
            depends_on: Vec::new(),
            order: 12,
            from_outside: false,
            closed: false,
        });
        c.plan(unchanged());
        let seats = [c.start(Role::Reviewer).0, c.start(Role::Reviewer).0];
        c.vote(&seats[0], Verdict::Approve);
        let mut out = c.push(blocks);
        out.extend(c.vote(&seats[1], Verdict::Approve));
        assert!(branchless(&out) && closes(&out) == 0, "{why}: {out:?}");
        assert!(owed(&c.w).is_empty(), "{why}");
        assert_eq!(c.issue().selection.closing, None, "{why}");
        let refused = c.row("merge").start_refusal.unwrap_or_default();
        assert!(refused.contains(why), "{why}: {refused}");
        let out = c.push(frees);
        assert_eq!(closes(&out), 1, "{why}: {out:?}");
    }
}

fn a_waiting_workflow_closes_on_a_persons_start() {
    for (runs, until) in [(false, None), (true, Some("plan-review"))] {
        let mut c = Case::new(DEFAULT);
        c.plan(unchanged());
        let seats = [c.start(Role::Reviewer).0, c.start(Role::Reviewer).0];
        c.vote(&seats[0], Verdict::Approve);
        c.push(Event::WorkflowSet {
            workflow: crate::model::IssueWorkflow {
                issue: watch_12(),
                stages: None,
                agents: Default::default(),
                agents_commit: None,
                planned: false,
                runs,
                until: until.map(str::to_owned),
                at_ms: 7,
            },
        });
        let out = c.vote(&seats[1], Verdict::Approve);
        assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
        for _ in 0..2 {
            assert!(owed(&c.w).is_empty());
        }
        let kept = c.w.workflows.clone();
        let row = c.row("merge");
        assert!(row.can_start, "{:?}", row.start_refusal);
        let flow = c.w.issue_flow(&watch_12());
        if until.is_some() {
            assert_eq!(c.w.stop_state(c.issue(), &flow), StopState::At);
        }
        let start = named(&c.w, &watch_12(), "merge");
        let events = c.w.events(None, &start).expect("started");
        assert_eq!(events.len(), 1);
        assert!(c.w.events(Some(&seats[0]), &start).is_err());
        let out: Vec<_> = events.into_iter().flat_map(|e| c.push(e)).collect();
        assert!(branchless(&out) && closes(&out) == 1, "{out:?}");
        assert!(c.w.events(None, &start).is_err(), "a stale start");
        assert_eq!(
            c.w.events(None, &named(&c.w, &watch_12(), "merge")),
            Err("the issue is already being closed with its finding".into())
        );
        assert_eq!(owed(&c.w), [close()], "the admission holds");
        assert_eq!(c.w.workflows, kept);
        let (replayed, _) = World::replay(&c.log);
        assert_eq!(replayed.issues[&watch_12()], *c.issue());
        c.progress(Comment::Sent, None);
        assert_eq!(c.progress(Comment::Posted, None), [close()]);
        c.progress(Comment::Posted, Some("locked"));
        assert_eq!(owed(&c.w), [close()], "a waiting workflow keeps the close");
        c.closed();
        assert_eq!(c.issue().stage, Stage::Done);
        assert_eq!(c.w.workflows, kept);
    }
}

fn a_close_waits_for_dependencies_and_a_person_may_close_it() {
    let synced = |key: &str, on: &[&str], closed| Event::IssueSynced {
        labels: None,
        issue: IssueId::new("watch", key),
        title: "Keep the watch lamp lit".into(),
        milestone: None,
        depends_on: on.iter().map(|k| IssueId::new("watch", *k)).collect(),
        order: 12,
        from_outside: true,
        closed,
    };
    let mut c = Case::new(DEFAULT);
    c.push(synced("3", &[], false));
    c.push(synced("12", &["3"], false));
    c.plan(unchanged());
    let out = c.approve();
    assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
    assert!(owed(&c.w).is_empty());
    let shown = crate::view::issue_view(&c.w, c.issue());
    assert!(
        shown.waits.iter().any(|w| w.words.contains("watch#3")),
        "{:?}",
        shown.waits
    );
    assert_eq!(
        c.row("merge").start_refusal.as_deref(),
        Some("waiting on a dependency")
    );
    let out = c.push(synced("3", &[], true));
    assert_eq!(closes(&out), 1, "{out:?}");

    let held = c.w.apply(&Event::Held);
    assert!(held.is_empty() && owed(&c.w).is_empty());
    let mut unsure = c.w.clone();
    unsure.apply(&Event::Resumed);
    assert_eq!(owed(&unsure), [close()]);
    c.w = unsure;
    c.progress(Comment::Sent, None);
    c.progress(Comment::Unsure, Some("the line went dead"));
    assert!(owed(&c.w).is_empty());
    let problems = c.w.finding_problems();
    let why = &problems["finding of watch#12"];
    assert!(why.contains("the line went dead") && why.contains("not sent again"));
    let out = c.push(synced("12", &["3"], true));
    assert!(branchless(&out) && closes(&out) == 0, "{out:?}");
    assert_eq!(c.issue().stage, Stage::Done);
    assert!(!c.issue().closed_by_loop);
    assert!(c.w.finding_problems().is_empty());
}
