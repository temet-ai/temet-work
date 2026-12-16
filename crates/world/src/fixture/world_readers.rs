use crate::fixture::world::watch_12;
use crate::fixture::world::watch_12_working;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::launch::Launch;
use crate::model::Role;
use crate::world::World;
use temet_work_model::world::LOCAL;

/// The daemon's readers' folder in these tests.
pub const READERS: &str = "/srv/temet-work/readers";

/// The readers' folder of the project watch.
pub fn readers_of_watch() -> Option<std::path::PathBuf> {
    Some(format!("{READERS}/watch").into())
}

/// author-1 working on watch#12 in w1, the only work folder of watch, in a
/// world with a readers' folder.
pub fn author_1_holds_the_only_folder() -> World {
    let mut w = watch_12_working();
    w.readers = Some(READERS.into());
    assert_eq!(w.folders.len(), 1);
    assert_eq!(w.folders[&FolderId::new("w1")].holder, Some(watch_12()));
    w
}

/// The launch of a `role` on `issue` now, holding no work folder.
pub fn reader(w: &World, role: Role, issue: &IssueId) -> Launch {
    w.launch(&GroupId::new("watch"), role, issue, None)
        .expect("launch")
}

/// Whether `launch` runs on this machine in the daemon's empty readers' folder
/// of watch, holding no work folder.
pub fn in_readers_folder(launch: &Launch) {
    in_readers_folder_at(launch, readers_of_watch());
}

/// Whether `launch` runs on this machine in `folder`, holding no work folder.
pub fn in_readers_folder_at(launch: &Launch, folder: Option<std::path::PathBuf>) {
    assert_eq!(launch.machine, MachineId::new(LOCAL));
    assert_eq!(launch.folder, None);
    assert_eq!(launch.brief.folder, folder);
    assert_ne!(launch.brief.folder, Some("/srv/watch/w1".into()));
}
