//! A main folder prepared for an issue goes back to its default branch after
//! the issue merges or closes, once no agent that held it runs, and no other
//! issue is given it until that is done.

pub(crate) use crate::fixture::world_switch_back::{
    Finish, back, ended, finished, issue, main_folder, prepare_4, worked,
};

use crate::event::Event;
use crate::ids::{MachineId, ProjectId};
use crate::model::{FolderKind, Stage};

#[test]
fn with_no_agent_left_in_it_a_main_folder_is_switched_back_in_the_batch_that_finishes_its_issue() {
    let (mut w, _) = worked(true, false);
    let mut want = Finish::Closed.effects(None);
    want.push(back());
    assert_eq!(w.apply(&Finish::Closed.event()), want);
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    assert_eq!(w.apply(&finished()), [prepare_4()]);
}

#[test]
fn a_main_folder_that_leaves_or_moves_before_its_switch_back_is_not_switched_back() {
    let (mut w, _) = worked(true, true);
    w.apply(&Finish::Closed.event());
    w.apply(&Event::FolderRemoved {
        folder: main_folder(),
    });
    assert_eq!(w.apply(&ended("author-1")), []);
    assert!(!w.folders.contains_key(&main_folder()));

    let (mut w, _) = worked(true, true);
    w.apply(&Finish::Closed.event());
    let moved = Event::FolderAdded {
        folder: main_folder(),
        project: ProjectId::new("ankh"),
        machine: MachineId::new("morpork"),
        path: "/home/vimes/src/ankh".into(),
        kind: FolderKind::Main,
    };
    assert_eq!(w.apply(&moved), []);
    assert_eq!(w.folders[&main_folder()].switch_back, None);
    assert_eq!(w.apply(&ended("author-1")), [prepare_4()]);
}
