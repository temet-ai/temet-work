//! A project's channel (`webhook_channel`): its state is an event, the world
//! keeps the latest, the view carries it, and a report that comes too late to
//! matter changes nothing.

pub(crate) use crate::fixture::world_channel::{added, channel};

use super::*;
use crate::model::Channel;

#[test]
fn a_report_for_a_project_not_configured_changes_nothing() {
    let mut w = World::default();
    w.apply(&added("watch"));
    assert_eq!(w.apply(&channel("guild", Channel::Connected)), Vec::new());
    assert!(w.channels.is_empty());
}

#[test]
fn a_channel_report_changes_no_issue_and_replays_to_the_same_state() {
    let events = [
        added("watch"),
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("watch", "12"),
            title: "The night watch keeps the rota".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
        channel("watch", Channel::Connected),
        channel("watch", Channel::Connected),
    ];
    let (w, _) = World::replay(&events);
    let (before, _) = World::replay(&events[..2]);
    assert_eq!(w.issues, before.issues, "a channel changes no issue");
    assert_eq!(
        w.channels.get(&ProjectId::new("watch")),
        Some(&Channel::Connected),
        "a report of the state it already has is the same state"
    );
}
