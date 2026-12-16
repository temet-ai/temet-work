//! What the loop tells people outside it. [`Notice`] is said once and not kept: an issue
//! that changed stage, a decision an agent recorded. [`Record`] is a condition that waits on
//! a person, kept in its owner's stream under one id from when it began until it clears.

pub use temet_work_model::notice::{
    Change, Kind, Live, Notice, Owned, Record, RunOutcome, Source, TEXT, bounded, listing,
};
pub(crate) use temet_work_model::notice::{Observed, no_notice, told_otherwise};

use crate::event::Event;
#[cfg(test)]
use crate::ids::{IssueId, ProjectId};
#[cfg(test)]
use crate::model::Stage;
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
pub(crate) fn notice_dismissed(world: &World, id: &str) -> Result<Event, String> {
    let (owner, record) = shown_notice(world, id).ok_or_else(|| no_notice(id))?;
    Ok(Event::NoticeChanged {
        owner: owner.clone(),
        change: Box::new(Change::Dismissed {
            id: id.to_string(),
            version: record.version + 1,
        }),
    })
}

/// The records that last, as the last commits left them, in the order they began.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Board {
    live: std::collections::BTreeMap<String, (Record, bool)>,
}

impl Board {
    /// What `world` keeps.
    pub fn of(world: &World) -> Self {
        Self {
            live: world
                .notices
                .values()
                .flat_map(|o| &o.live)
                .map(|l| (l.notice.id.clone(), (l.notice.clone(), l.dismissed)))
                .collect(),
        }
    }

    /// Every record shown, as the changes that give a front end all of them.
    pub fn puts(&self) -> Vec<crate::follow::Change> {
        self.live
            .values()
            .filter(|(_, dismissed)| !dismissed)
            .map(|(r, _)| crate::follow::Change::Put(crate::follow::Item::Notice(r.clone())))
            .collect()
    }

    /// The changes that turn a front end's copy of this board into one of `next`.
    pub fn until(&self, next: &Self) -> Vec<crate::follow::Change> {
        let shown = |b: &Self| -> Vec<Record> {
            let shown = b.live.values().filter(|(_, dismissed)| !dismissed);
            shown.map(|(r, _)| r.clone()).collect()
        };
        let (had, has) = (shown(self), shown(next));
        let gone = had
            .iter()
            .filter(|r| !has.iter().any(|n| n.id == r.id))
            .map(|r| crate::follow::Change::Gone(crate::follow::Key::Notice(r.id.clone())));
        has.iter()
            .filter(|r| !had.contains(r))
            .map(|r| crate::follow::Change::Put(crate::follow::Item::Notice(r.clone())))
            .chain(gone)
            .collect()
    }

    /// Takes in `change` and gives what a front end hears of it; none for a record it does
    /// not show.
    pub fn apply(&mut self, change: &Change) -> Option<crate::follow::Change> {
        use crate::follow::{Change as Told, Item, Key as At};
        let gone = |id: &str| Told::Gone(At::Notice(id.to_string()));
        match change {
            Change::Began { notice, .. } => {
                let held = self.live.insert(notice.id.clone(), (notice.clone(), false));
                (held.as_ref().map(|(r, _)| r) != Some(notice))
                    .then(|| Told::Put(Item::Notice(notice.clone())))
            }
            Change::Reworded { id, text, version } => {
                let (record, dismissed) = self.live.get_mut(id)?;
                if record.version >= *version {
                    return None;
                }
                record.text.clone_from(text);
                record.version = *version;
                (!*dismissed).then(|| Told::Put(Item::Notice(record.clone())))
            }
            Change::Dismissed { id, version } => {
                let (record, dismissed) = self.live.get_mut(id)?;
                record.version = *version;
                (!std::mem::replace(dismissed, true)).then(|| gone(id))
            }
            Change::Ended { id, .. } => {
                let (_, dismissed) = self.live.remove(id)?;
                (!dismissed).then(|| gone(id))
            }
        }
    }
}

#[cfg(test)]
#[path = "notice_tests.rs"]
mod tests;
