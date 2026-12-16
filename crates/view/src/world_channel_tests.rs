//! A project's channel (`webhook_channel`): its state is an event, the world
//! keeps the latest, the view carries it, and a report that comes too late to
//! matter changes nothing.

pub(crate) use temet_work_world::fixture::world_channel::{added, channel};

use super::*;
use crate::model::Channel;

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
