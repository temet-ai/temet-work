//! A project's channel (`webhook_channel`): its state is an event, the world
//! keeps the latest, the view carries it, and a report that comes too late to
//! matter changes nothing.

use super::*;
use crate::model::Channel;

fn added(project: &str) -> Event {
    Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: "fake".into(),
        name: format!("ankh-morpork/{project}"),
        code_host: None,
        repo: None,
    }
}

fn channel(project: &str, channel: Channel) -> Event {
    Event::ChannelChanged {
        project: ProjectId::new(project),
        channel,
    }
}

fn shown(w: &World, project: &str) -> Option<Channel> {
    crate::View::new(w, &BTreeMap::new())
        .projects
        .into_iter()
        .find(|p| p.id.0 == project)
        .and_then(|p| p.channel)
}

#[test]
fn a_channel_connects_is_lost_and_goes_off_and_the_view_carries_each() {
    let mut w = World::default();
    w.apply(&added("watch"));
    assert_eq!(shown(&w, "watch"), None, "no channel followed");
    for state in [Channel::Connected, Channel::Lost, Channel::Connected] {
        assert_eq!(w.apply(&channel("watch", state)), Vec::new(), "no effect");
        assert_eq!(w.channels.get(&ProjectId::new("watch")), Some(&state));
        assert_eq!(shown(&w, "watch"), Some(state));
    }
    w.apply(&channel("watch", Channel::Off));
    assert!(w.channels.is_empty(), "off is not listed");
    assert_eq!(shown(&w, "watch"), None);
}

#[test]
fn a_report_for_a_project_not_configured_changes_nothing() {
    let mut w = World::default();
    w.apply(&added("watch"));
    // A part's report for a project the configuration has since left out.
    assert_eq!(w.apply(&channel("guild", Channel::Connected)), Vec::new());
    assert!(w.channels.is_empty());
}

#[test]
fn a_channel_report_changes_no_issue_and_replays_to_the_same_state() {
    let events = [
        added("watch"),
        Event::IssueSynced {
            issue: IssueId::new("watch", "12"),
            title: "The night watch keeps the rota".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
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
