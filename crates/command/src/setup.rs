//! What a step or an agent starts with, kept on its record: the base commit of
//! its work, the issue's text, the brief or launch text and the corpus manifest,
//! the texts kept whole under their key ([`crate::records::text_key`]).

#[cfg(test)]
use crate::event::Event;
#[cfg(test)]
use crate::ids::ProjectId;
use crate::ids::{FolderId, IssueId};
use crate::world::World;

/// The commit the work of `issue` starts from, as the daemon knows it: the
/// head of its pull request, else the commit the folder was prepared at,
/// else the head of the default branch the code host last gave.
pub fn base_of(world: &World, issue: &IssueId, folder: Option<&FolderId>) -> Option<String> {
    let folder = folder.and_then(|f| world.folders.get(f));
    let project = folder.map_or(&issue.project, |f| &f.project);
    let heads = &world.issues.get(issue)?.heads;
    let head = match folder {
        Some(_) => heads.get(project),
        None => heads.get(&issue.project).or_else(|| heads.values().next()),
    };
    head.cloned()
        .or_else(|| {
            folder
                .filter(|f| f.prepared.as_ref() == Some(issue))
                .and_then(|f| f.prepared_commit.clone())
        })
        .or_else(|| world.project_files.get(project).map(|f| f.commit.clone()))
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
