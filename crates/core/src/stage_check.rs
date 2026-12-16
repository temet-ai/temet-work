//! Work on the author's commit before a round reaches its reviewers.

pub use temet_work_model::stage_check::{Action, Job, Preparation, ResultOf, Update};

#[cfg(test)]
#[cfg(test)]
use crate::flow::Run;
#[cfg(test)]
use crate::ids::{IssueId, ProjectId};
#[cfg(test)]
use crate::model::{Role, Stage};
#[cfg(test)]
use crate::tests_changed::ReadyTests;
#[cfg(test)]
use crate::{Effect, World};

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use temet_work_world::fixture::stage_check::{
        check, finish, group, pushed, reviewers, submit, watch,
    };

    use crate::command::Commands as _;

    use super::*;
    use crate::ids::{AgentId, GroupId, MachineId};
    use crate::model::AgentState;
    use crate::{Command, Event};

    #[test]
    fn session_stage_check_resumes_author_with_tail_escalates_and_reuses_pass_at_same_commit() {
        let (mut w, id) = watch("check='make test'", "check='make test'", false);
        let group = GroupId::new("watch");
        let author = AgentId::new("author-1");
        w.apply(&Event::AgentStarted {
            agent: author.clone(),
            group: group.clone(),
            role: Role::Author,
            issue: Some(id.clone()),
            machine: MachineId::new("morpork"),
            folder: w.issues[&id].folder.clone(),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            effort: None,
            session_id: Some("vimes".into()),
            brief: None,
            base: None,
            issue_text: None,
        });
        let start = submit(&mut w, &id);
        assert!(
            start
                .iter()
                .any(|e| matches!(e, Effect::PrepareReview { .. })),
            "{start:?}"
        );
        assert_eq!(w.issues[&id].stage, Stage::Working);
        assert!(!w.waiting_on(&w.agents[&author]));
        let sequence = w.issues[&id].preparation.sequence;
        assert!(submit(&mut w, &id).is_empty());
        assert_eq!(w.issues[&id].preparation.sequence, sequence);
        let duplicate = Command::Ready {
            issue: id.clone(),
            pull: None,
            pulls: Default::default(),
            replies: vec![],
        };
        assert!(
            w.events(Some(&author), &duplicate)
                .unwrap_err()
                .contains("already being prepared")
        );
        let mut passed = w.clone();
        let mut live = w.clone();
        assert!(finish(&mut live, &id, check("cafe", false)).iter().any(
            |e| matches!(e, Effect::RequestFix { points, .. } if points[0].contains("third lamp"))
        ));
        w.apply(&Event::AgentChanged {
            agent: author.clone(),
            state: AgentState::Ended,
            lost: false,
        });
        finish(&mut w, &id, check("cafe", false));
        let i = &w.issues[&id];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert_eq!(i.send_backs, 1);
        assert!(i.fix[0].contains("third lamp"));
        assert!(
            w.notes
                .values()
                .any(|n| n.kind == crate::model::NoteKind::Result && n.text == i.fix[0])
        );
        let launch = w
            .launch(&group, Role::Author, &id, i.folder.as_ref())
            .unwrap();
        let resume = launch.resume.expect("the author resumes");
        assert_eq!(resume.from, author);
        assert!(resume.message.contains("third lamp"), "{}", resume.message);
        w.catalog.insert(
            "runtime".into(),
            crate::settings::Choice {
                key: "runtime".into(),
                allowed: vec!["hex".into()],
                default: Some("hex".into()),
                takes: [(
                    "hex".into(),
                    crate::settings::Takes {
                        efforts: vec!["low".into(), "high".into()],
                        ..Default::default()
                    },
                )]
                .into(),
                accounts: vec![],
                resumes: vec![],
            },
        );
        w.issues.get_mut(&id).unwrap().group = Some(group.clone());
        submit(&mut w, &id);
        finish(&mut w, &id, check("cafe", false));
        assert_eq!(w.issues[&id].send_backs, 2);
        assert_eq!(w.issues[&id].escalations.len(), 1);
        let out = finish(&mut passed, &id, check("cafe", true));
        assert!(passed.issues[&id].preparing().is_none(), "{out:?}");
        assert_eq!(passed.issues[&id].stage, Stage::InReview { round: 1 });
        let i = passed.issues.get_mut(&id).unwrap();
        i.stage = Stage::Fixing { round: 1 };
        let again = submit(&mut passed, &id);
        assert!(
            !again
                .iter()
                .any(|e| matches!(e, Effect::PrepareReview { .. }))
        );
        assert!(!passed.issues[&id].preparation.pending());
        let (mut w, id) = watch("check='make test'", "check='make test'", true);
        submit(&mut w, &id);
        finish(&mut w, &id, check("cafe", true));
        let out = finish(
            &mut w,
            &id,
            ResultOf::Updated(Update {
                head: "cafe".into(),
                base: "face".into(),
                ..Default::default()
            }),
        );
        assert!(
            !out.iter()
                .chain(&w.missing().start)
                .any(|e| matches!(e, Effect::PrepareReview { .. }))
        );
        assert!(!w.issues[&id].preparation.pending());
    }

    pub(crate) fn add_check(log: &mut [Event], id: &IssueId, stage: &str, rebase: bool) {
        let mut jobs = Vec::new();
        if rebase {
            jobs.push(Job {
                repo: id.project.clone(),
                head: "cafe".into(),
                action: Action::Rebase {
                    branch: "watch-12".into(),
                },
            });
        }
        jobs.push(Job {
            repo: id.project.clone(),
            head: "cafe".into(),
            action: Action::Check {
                stage: stage.into(),
                session: stage == "implement",
                run: Run {
                    command: format!("make {stage}"),
                    on: MachineId::new("morpork"),
                    timeout_minutes: 5,
                    check: None,
                },
            },
        });
        if rebase {
            jobs.push(jobs[1].clone());
        }
        let ready = log
            .iter_mut()
            .find(|e| matches!(e, Event::PullRequestReady { .. }))
            .unwrap();
        let Event::PullRequestReady { tests, .. } = ready else {
            unreachable!()
        };
        *tests = Some(ReadyTests {
            paths: vec![],
            preparation: jobs,
            changes: vec![],
            size: vec![],
            base: "face".into(),
            head: "cafe".into(),
        });
    }

    fn manual_preparation() {
        use crate::world::tests::{named, observed, review_submission};
        let mut log = review_submission();
        let id = IssueId::new("ankh", "12");
        let (mut released, _) = World::replay(&log);
        assert!(released.issues[&id].waiting_for_review());
        let mut workflow = released.workflows[&id].clone();
        workflow.runs = true;
        workflow.until = None;
        workflow.at_ms += 1;
        let effects = released.apply(&Event::WorkflowSet { workflow });
        assert_eq!(reviewers(&effects), 1, "{effects:?}");
        assert_eq!(released.issues[&id].checks_ok, None, "CI still runs");
        assert_eq!(reviewers(&released.missing().start), 1);
        add_check(&mut log, &id, "review", true);
        let (mut w, _) = World::replay(&log);
        assert!(
            !w.missing()
                .start
                .iter()
                .any(|e| matches!(e, Effect::PrepareReview { .. }))
        );
        let request = w.events(None, &named(&w, &id, "review")).unwrap();
        assert!(matches!(
            w.apply(&request[0]).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        let update = ResultOf::Updated(Update {
            previous: "cafe".into(),
            head: "feed".into(),
            ..Default::default()
        });
        assert!(matches!(
            finish(&mut w, &id, update).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        assert!(w.issues[&id].selection.readiness.is_empty());
        let mut failure = w.clone();
        let effects = finish(&mut failure, &id, check("feed", false));
        assert!(!effects.iter().any(|e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }
        )));
        assert!(failure.issues[&id].review_request().is_none());
        assert!(
            failure
                .events(None, &named(&failure, &id, "review"))
                .unwrap_err()
                .contains("check failed")
        );
        assert!(finish(&mut w, &id, check("feed", true)).is_empty());
        assert!(w.issues[&id].preparing().is_none());
        assert!(w.missing().start.is_empty());
        w.apply(&Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: "feed".into(),
        });
        w.apply(&observed(&id, "feed"));
        let effects = w.apply(&Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        });
        assert_eq!(
            effects
                .iter()
                .filter(|e| matches!(
                    e,
                    Effect::StartAgent {
                        role: Role::Reviewer,
                        ..
                    }
                ))
                .count(),
            1
        );
    }

    fn occupy_command(w: &mut World, effect: &Effect) -> crate::capacity::Slot {
        let machine = w.start_machine(effect).unwrap();
        w.slots.insert(
            machine.clone(),
            crate::machine::Limits {
                commands: Some(1),
                ..Default::default()
            },
        );
        let slot = crate::capacity::Slot {
            machine,
            owner: crate::Stream::Project(ProjectId::new("guild")),
            command: true,
            job: "guild test".into(),
        };
        w.apply(&Event::SlotRequested {
            slot: slot.clone(),
            ticket: 0,
        });
        slot
    }

    fn waits_for_command_and_runs_after_release(
        w: &mut World,
        e: &Effect,
        slot: crate::capacity::Slot,
    ) {
        assert!(w.slot_for(e).unwrap().command, "{e:?}");
        assert!(w.waits_for_slot(e), "{e:?}");
        assert!(!w.missing().start.contains(e), "{e:?}");
        w.apply(&Event::SlotReleased { slot, ticket: 0 });
        assert!(!w.waits_for_slot(e), "{e:?}");
        assert_eq!(
            w.missing().start.iter().filter(|job| *job == e).count(),
            1,
            "{e:?}"
        );
    }

    #[test]
    fn review_stage_check_runs_after_rebase_sends_failure_to_on_revise_and_starts_no_reviewer() {
        manual_preparation();
        {
            use crate::merge_check::tests as merging;
            let mut w = merging::watch();
            let id = IssueId::new("watch", "12");
            let effect = merging::run(&id);
            assert_eq!(merging::ready(&mut w, &id), std::slice::from_ref(&effect));
            let held = occupy_command(&mut w, &effect);
            waits_for_command_and_runs_after_release(&mut w, &effect, held);
        }
        let (mut changed, id) = watch("check='make test'", "check='make review'", false);
        changed.apply(&Event::IssueFlowsEnabled);
        submit(&mut changed, &id);
        let sequence = changed.issues[&id].preparation.sequence;
        changed.apply(&crate::flow::tests::saved(
            &id,
            serde_json::json!([
                {"name":"plan"},
                {"name":"implement","checkout":"worktree","check":"make later"},
                {"name":"inspect","reviewers":["angua"],"check":"make bell"},
                {"name":"merge","merge":true}
            ]),
            1,
        ));
        assert_eq!(changed.issues[&id].preparation.sequence, sequence);
        assert!(
            matches!(&changed.issues[&id].preparing().unwrap().action,Action::Check{run,..} if run.command=="make test")
        );
        finish(&mut changed, &id, check("cafe", true));
        assert!(
            matches!(&changed.issues[&id].preparing().unwrap().action,Action::Check{run,..} if run.command=="make bell")
        );
        assert_eq!(
            changed.issues[&id].active_review().unwrap().seats,
            ["angua"]
        );
        for (target, expected) in [
            ("", Stage::Fixing { round: 1 }),
            ("on_revise='plan'", Stage::Refining),
        ] {
            let (mut w, id) = watch("", &format!("check='make review'\n{target}"), true);
            group(&mut w, &id);
            assert_eq!(reviewers(&submit(&mut w, &id)), 0);
            assert!(matches!(
                w.issues[&id].preparing().unwrap().action,
                Action::Rebase { .. }
            ));
            let rebase = w.issues[&id].prepare_effect().unwrap();
            let held = occupy_command(&mut w, &rebase);
            assert!(w.slot_for(&rebase).is_none());
            assert!(w.missing().start.contains(&rebase));
            let ci = Event::ChecksFinished {
                issue: id.clone(),
                passed: true,
                failing: vec![],
                on_main: vec![],
            };
            assert!(w.apply(&ci).is_empty());
            assert_eq!(reviewers(&w.missing().start), 0);
            let result = Update {
                head: "feed".into(),
                base: "beef".into(),
                previous: "cafe".into(),
                default_branch: "main".into(),
                merged: vec!["beef Repair the roof".into()],
                omitted: 0,
            };
            finish(&mut w, &id, ResultOf::Updated(result));
            assert!(matches!(
                w.issues[&id].preparing().unwrap().action,
                Action::Check { session: false, .. }
            ));
            let review = w.issues[&id].prepare_effect().unwrap();
            waits_for_command_and_runs_after_release(&mut w, &review, held);
            let mut passed = w.clone();
            passed.apply(&crate::runs::tests::start_on(
                &id,
                "angua",
                Role::Reviewer,
                "morpork",
                "opus",
            ));
            assert!(
                !passed.issues[&id].told,
                "a reviewer recorded during the stage's check is not told"
            );
            let effects = finish(&mut passed, &id, check("feed", true));
            assert_eq!(reviewers(&effects), 0, "the rebased commit is not seen yet");
            assert_eq!(reviewers(&passed.apply(&pushed(&id, "feed"))), 1);
            assert_eq!(passed.issues[&id].checks_ok, None, "CI still runs");
            let effects = finish(&mut w, &id, check("feed", false));
            assert_eq!(reviewers(&effects), 0);
            assert_eq!(w.issues[&id].send_backs, 1, "{target}");
            assert_eq!(w.issues[&id].stage, expected, "{target}");
            assert!(w.issues[&id].fix[0].contains("third lamp"));
        }
    }
}
