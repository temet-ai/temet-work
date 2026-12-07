//! `temet-work replay` from a shell: the live daemon as the source, sessions in labelled
//! terminals, and a `temet-workd` of the replay's own.

use std::path::Path;

/// The machine file of a replay's daemon: one project, `replay`, on the local code host
/// and tracker kept under `local`, with its store on `database`, and no group, so its
/// loop starts no agent.
pub fn machine_file(project: &str, local: &Path, database: &str) -> String {
    format!(
        "[store]\ndatabase = {database:?}\n\n[[project]]\nid = {project:?}\nrepo = \"local:{project}\"\npath = {:?}\n",
        local.join(project).join("work").to_string_lossy()
    )
}
