//! A main folder prepared for an issue goes back to its default branch after
//! the issue merges or closes, once no agent that held it runs, and no other
//! issue is given it until that is done.

pub(crate) use temet_work_world::fixture::world_switch_back::{
    Finish, back, ended, finished, issue, main_folder, prepare_4, worked,
};

use super::*;
use crate::event::{Event, Verdict};
use crate::ids::MilestoneId;
use crate::model::Stage;

/// ankh#3's pull request approved with passing checks: it merges next.
fn to_merging() -> [Event; 3] {
    [
        Event::PullRequestReady {
            issue: issue("3"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("3"),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: issue("3"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
    ]
}

/// The switch backs and preparations among `effects`.
fn folder_work(effects: &[Effect]) -> Vec<&Effect> {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::SwitchBack { .. } | Effect::Prepare { .. }))
        .collect()
}

fn status(w: &World) -> String {
    crate::text::text(w, &BTreeMap::new())
}

#[test]
fn a_main_folder_never_prepared_for_the_issue_is_not_switched_back_on_a_close_or_a_merge() {
    let (mut w, _) = worked(false, false);
    assert_eq!(
        w.apply(&Finish::Closed.event()),
        [
            Effect::ReleaseFolder {
                folder: main_folder()
            },
            prepare_4()
        ]
    );
    assert_eq!(w.folders[&main_folder()].switch_back, None);
    assert_eq!(folder_work(&w.missing().start), [&prepare_4()]);

    for finish in [Finish::Merged, Finish::Closed] {
        let (mut w, _) = worked(false, true);
        if finish == Finish::Merged {
            for e in to_merging() {
                w.apply(&e);
            }
        }
        assert_eq!(
            w.apply(&finish.event()),
            finish.effects(Some("author-1")),
            "{finish:?}"
        );
        assert_eq!(w.apply(&ended("author-1")), [prepare_4()], "{finish:?}");
        assert_eq!(w.folders[&main_folder()].switch_back, None);
        assert!(!status(&w).contains("Switching back"), "{}", status(&w));
    }
}

#[test]
fn a_main_folder_is_switched_back_once_its_author_has_ended_and_given_out_only_after() {
    for finish in [Finish::Merged, Finish::Closed] {
        let (mut w, mut log) = worked(true, true);
        if finish == Finish::Merged {
            for e in to_merging() {
                log.push(e.clone());
                w.apply(&e);
            }
        }
        log.push(finish.event());
        assert_eq!(
            w.apply(&finish.event()),
            finish.effects(Some("author-1")),
            "{finish:?}"
        );
        assert_eq!(w.issues[&issue("3")].stage, Stage::Done);
        assert_eq!(w.folders[&main_folder()].switch_back, Some(issue("3")));
        assert_eq!(folder_work(&w.missing().start), Vec::<&Effect>::new());
        assert!(
            status(&w).contains(
                "Switching back\n  folder ankh/main (ankh): switches back to its default branch \
                 after ankh#3 once author-1 has ended\n"
            ),
            "{}",
            status(&w)
        );

        log.push(ended("author-1"));
        assert_eq!(w.apply(&ended("author-1")), [back()], "{finish:?}");
        assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
        assert_eq!(w.folders[&main_folder()].holder, None);
        let order = Event::IssueSynced {
            labels: None,
            issue: issue("5"),
            title: "Mend clock 5".into(),
            milestone: Some(MilestoneId::new("Elsewhere")),
            depends_on: Vec::new(),
            order: 5,
            from_outside: false,
            closed: false,
        };
        log.push(order.clone());
        assert_eq!(w.apply(&order), [], "{finish:?}");
        assert_eq!(folder_work(&w.missing().start), [&back()]);
        let (replayed, _) = World::replay(&log);
        assert_eq!(replayed, w);
        assert_eq!(folder_work(&replayed.missing().start), [&back()]);
        assert!(
            status(&w).contains(
                "  folder ankh/main (ankh): switching back to its default branch after ankh#3\n"
            ),
            "{}",
            status(&w)
        );

        assert_eq!(w.apply(&finished()), [prepare_4()], "{finish:?}");
        assert_eq!(w.folders[&main_folder()].switch_back, None);
        assert_eq!(folder_work(&w.missing().start), [&prepare_4()]);
        assert!(!status(&w).contains("Switching back"), "{}", status(&w));
    }
}
