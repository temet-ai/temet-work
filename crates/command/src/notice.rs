//! What the loop tells people outside it. [`Notice`] is said once and not kept: an issue
//! that changed stage, a decision an agent recorded. [`Record`] is a condition that waits on
//! a person, kept in its owner's stream under one id from when it began until it clears.

pub(crate) use temet_work_model::notice::no_notice;
pub use temet_work_model::notice::{
    Change, Kind, Live, Notice, Owned, Record, RunOutcome, Source, TEXT, bounded, listing,
};
pub use temet_work_model::notice::{Observed, told_otherwise};

use crate::event::Event;
use crate::stream::Stream;
use crate::world::World;

/// The lasting record `id` with its owner, unless a person dismissed it.
pub fn shown_notice<'w>(world: &'w World, id: &str) -> Option<(&'w Stream, &'w Record)> {
    world.notices.iter().find_map(|(owner, o)| {
        o.live
            .iter()
            .find(|l| l.notice.id == id && !l.dismissed)
            .map(|l| (owner, &l.notice))
    })
}

/// The event that hides the record `id`, or why there is none to hide.
pub fn notice_dismissed(world: &World, id: &str) -> Result<Event, String> {
    let (owner, record) = shown_notice(world, id).ok_or_else(|| no_notice(id))?;
    Ok(Event::NoticeChanged {
        owner: owner.clone(),
        change: Box::new(Change::Dismissed {
            id: id.to_string(),
            version: record.version + 1,
        }),
    })
}
