pub(crate) use crate::fixture::setup::{DEFAULT_HEAD, synced};

use super::*;
use crate::ids::{FolderId, MachineId};
const FOLDER_HEAD: &str = "f01de70000000000000000000000000000000000";
const PULL_HEAD: &str = "9a11ed0000000000000000000000000000000000";

fn world_with_folder() -> (World, IssueId, FolderId) {
    let issue = IssueId::new("ankh", "1");
    let folder = FolderId::new("f1");
    let mut w = World::default();
    for e in [
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: folder.clone(),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/ankh/f1".into(),
            kind: Default::default(),
        },
        synced("1"),
    ] {
        w.apply(&e);
    }
    (w, issue, folder)
}

#[test]
fn the_base_is_the_pull_head_then_the_folders_prepared_commit_then_the_default_head() {
    let (mut w, issue, folder) = world_with_folder();
    assert_eq!(crate::setup::base_of(&w, &issue, None), None);
    assert_eq!(crate::setup::base_of(&w, &issue, Some(&folder)), None);
    w.apply(&Event::ProjectFileRead {
        project: ProjectId::new("ankh"),
        commit: DEFAULT_HEAD.into(),
        text: None,
        briefs: Default::default(),
    });
    assert_eq!(
        crate::setup::base_of(&w, &issue, None).as_deref(),
        Some(DEFAULT_HEAD)
    );
    assert_eq!(
        crate::setup::base_of(&w, &issue, Some(&folder)).as_deref(),
        Some(DEFAULT_HEAD)
    );
    w.folders.get_mut(&folder).expect("folder").holder = Some(issue.clone());
    w.apply(&Event::FolderPrepared {
        folder: folder.clone(),
        issue: issue.clone(),
        commit: Some(FOLDER_HEAD.into()),
    });
    assert_eq!(
        crate::setup::base_of(&w, &issue, Some(&folder)).as_deref(),
        Some(FOLDER_HEAD)
    );
    assert_eq!(
        crate::setup::base_of(&w, &issue, None).as_deref(),
        Some(DEFAULT_HEAD)
    );
    w.issues
        .get_mut(&issue)
        .expect("issue")
        .pulls
        .insert(ProjectId::new("ankh"), "9".into());
    w.apply(&Event::PullHead {
        issue: issue.clone(),
        repo: ProjectId::new("ankh"),
        number: "9".into(),
        head: PULL_HEAD.into(),
    });
    assert_eq!(
        crate::setup::base_of(&w, &issue, Some(&folder)).as_deref(),
        Some(PULL_HEAD)
    );
    assert_eq!(
        crate::setup::base_of(&w, &issue, None).as_deref(),
        Some(PULL_HEAD)
    );
    let mut freed = Vec::new();
    w.release(vec![folder.clone()], &mut freed);
    assert_eq!(w.folders[&folder].prepared_commit, None);
}
