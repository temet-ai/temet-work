//! What a scheduled session may read and change with its run's credential.

use crate::schedule_run::Execution;
use crate::write::{Write, tracks};
use crate::{Command, World};

/// Why the live scheduled session `e` may not send `command`: it reads, and changes
/// only what its schedule's `allow` names, in its own project.
pub(crate) fn scheduled_may(world: &World, e: &Execution, command: &Command) -> Result<(), String> {
    let project = &e.window.project;
    let own = |repo: &str| world.projects.get(project).is_some_and(|p| tracks(p, repo));
    let allow = |word: &str, fits: bool, only: &str| {
        if !e.run.work.allows(word) {
            Err(format!(
                "schedule {} does not allow {word}: its entry needs allow = [\"{word}\"]",
                e.run.name
            ))
        } else if fits {
            Ok(())
        } else {
            Err(format!("a scheduled session allowed {word} {only}"))
        }
    };
    match command {
        Command::Repo { repo } | Command::Pull { repo, .. } if !own(repo) => Err(format!(
            "a scheduled session reads {project}'s repository alone"
        )),
        c if !c.changes() && !c.person_only() => Ok(()),
        Command::Write {
            repo, write, guard, ..
        } => {
            let only = "changes the issue that started it, with the version it read";
            let fits = |issue: u64| own(repo) && !guard.force && e.opened(issue);
            match write {
                Write::Labels { issue, .. } => allow("labels", fits(*issue), only),
                Write::Move {
                    issue,
                    milestone: Some(_),
                } => allow("milestone", fits(*issue), only),
                _ => Err("a scheduled session writes labels and a milestone alone".into()),
            }
        }
        Command::File {
            project: at,
            depends_on,
            part_of,
            ..
        } => allow(
            "file",
            at == project && depends_on.is_empty() && part_of.is_none(),
            "files an unlinked issue in its own project",
        ),
        Command::Tidy { project: at, .. } => allow(
            "tidy",
            at.as_ref() == Some(project),
            "names its own project",
        ),
        _ => Err(format!(
            "{} is refused: a scheduled session sends its own result and what its \
                 schedule's allow names",
            command.name()
        )),
    }
}
