//! A person's run of a milestone: a paused or stopped one starts nothing new, a run to a stage
//! stops there, a hold wins, the kept order is followed, and a time set for an action takes
//! effect once.

pub(crate) use crate::fixture::world_milestone::{city, command_of, hog, person, pid, ran, wsync};

use super::*;
use crate::milestone_run::Action;

#[test]
fn a_milestone_command_is_a_persons_and_refused_where_it_changes_nothing() {
    let mut w = city(1);
    w.apply(&wsync("1", "Hogswatch", 1));
    w.apply(&ran(Action::Pause, None));
    let agent = AgentId::new("author-1");
    let at = |action| command_of(action, Some(1));
    let mut unknown_project = command_of(Action::Pause, None);
    if let Command::PauseMilestone { project, .. } = &mut unknown_project {
        *project = ProjectId::new("sto-lat/watch");
    }
    let mut unknown_milestone = command_of(Action::Pause, None);
    if let Command::PauseMilestone { milestone, .. } = &mut unknown_milestone {
        *milestone = MilestoneId::new("Soul Cake Tuesday");
    }
    let until_done = Command::RunMilestone {
        guard: crate::version::Guard::FORCE,
        project: pid(),
        milestone: hog(),
        until: Some("done".into()),
        at_ms: None,
    };
    let none_set = Command::CancelMilestoneAt {
        guard: crate::version::Guard::FORCE,
        project: pid(),
        milestone: hog(),
        action: Action::Stop,
    };
    let cases: [(Option<&AgentId>, Command, Option<&str>); 8] = [
        (
            Some(&agent),
            command_of(Action::Run, None),
            Some("is a person's"),
        ),
        (None, unknown_project, Some("there is no project")),
        (None, unknown_milestone, Some("has no milestone")),
        (
            None,
            command_of(Action::Pause, None),
            Some("already paused"),
        ),
        (None, until_done, Some("a run goes up to")),
        (None, none_set, Some("has no time set")),
        (None, command_of(Action::Stop, None), None),
        (None, command_of(Action::Resume, None), None),
    ];
    for (by, command, says) in cases {
        let got = w.events(by, &command);
        match says {
            None => assert!(got.is_ok(), "{command:?}: {got:?}"),
            Some(says) => {
                let why = got.expect_err(&format!("{command:?}"));
                assert!(why.contains(says), "{command:?}: {why}");
            }
        }
    }
    assert!(
        person(&w, &at(Action::Pause)).is_ok(),
        "a time may be set on a paused one"
    );
    w.apply(&ran(Action::Run, None));
    assert!(
        person(&w, &command_of(Action::Resume, None))
            .expect_err("not paused")
            .contains("is not paused")
    );
    w.apply(&ran(Action::Stop, None));
    assert!(
        person(&w, &command_of(Action::Stop, None))
            .expect_err("stopped")
            .contains("already stopped")
    );
}
