//! The objects a batch reports: exactly those whose value changed, and a world
//! started from the objects is the world their events replay to.

pub(crate) use crate::fixture::world_moves_objects::closed_by_a_person;

pub use temet_work_command::fixture::world_moves_objects::timed;

use super::*;
use crate::objects::ObjectKey;

#[test]
fn a_done_issue_held_out_acts_reads_back_and_reopens_as_the_whole_one() {
    a_held_out_issue_read_back_shows_as_the_whole_one();
}

pub fn a_held_out_issue_read_back_shows_as_the_whole_one() {
    let l = closed_by_a_person();
    let (replayed, _) = World::default().replay_at(timed(&l.log));
    let whole = replayed.objects();
    let mut w = World::from_loaded(whole.clone().without_done_plans(), BTreeMap::new());
    assert!(w.issues[&twelve()].plan.is_none());
    let read = crate::Loaded {
        objects: whole
            .objects
            .into_iter()
            .filter(|(k, o)| match (k, o) {
                (ObjectKey::Issue(i) | ObjectKey::Plan(i) | ObjectKey::Round(i, _), _) => {
                    *i == twelve()
                }
                (_, crate::Object::Agent(a)) => a.issue == Some(twelve()),
                (_, crate::Object::Decision(d)) => d.issue == twelve(),
                _ => false,
            })
            .collect(),
        held_out: BTreeMap::new(),
        after: Default::default(),
    };
    w.with_held_out(&twelve(), read);
    let none = Err("no tracker here".to_string());
    let shown = crate::text::issue(&w, &twelve(), &none);
    assert!(
        shown.as_deref().is_some_and(|t| t.contains("Plan")),
        "{shown:?}"
    );
    assert_eq!(shown, crate::text::issue(&replayed, &twelve(), &none));
    assert!(w.held_out.contains_key(&twelve()));
}
