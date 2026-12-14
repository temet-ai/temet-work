//! What a scheduled session may read and change with its run's credential.

use super::Work;
use crate::repository_change::Detail;
use crate::schedule_run::Execution;
use crate::write::{Write, tracks};
use crate::{Command, World};

/// The words a schedule's `allow` list takes, each one kind of change.
const WORDS: [&str; 4] = ["labels", "milestone", "file", "tidy"];

/// Why `allow` cannot be read, if it cannot.
pub(super) fn refusal(value: &toml::Value) -> Option<String> {
    let known = value.as_array().is_some_and(|list| {
        !list.is_empty()
            && list
                .iter()
                .all(|v| v.as_str().is_some_and(|s| WORDS.contains(&s)))
    });
    (!known).then(|| format!("allow needs a list of {}", WORDS.join(", ")))
}

impl Work {
    /// Whether the schedule's own entry allows this kind of change.
    fn allows(&self, word: &str) -> bool {
        self.list("allow").iter().any(|w| w == word)
    }
}

impl Execution {
    /// Whether `issue` is the one whose opening started this run.
    fn opened(&self, issue: u64) -> bool {
        self.run.input.payload.as_ref().is_some_and(|p| {
            matches!(&p.event.detail, Detail::Opened(t) | Detail::Reopened(t)
                if t.number == issue.to_string())
        })
    }
}

impl World {
    /// Why the live scheduled session `e` may not send `command`: it reads, and changes
    /// only what its schedule's `allow` names, in its own project.
    pub(crate) fn scheduled_may(&self, e: &Execution, command: &Command) -> Result<(), String> {
        let project = &e.window.project;
        let own = |repo: &str| self.projects.get(project).is_some_and(|p| tracks(p, repo));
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

    /// `command` with a project's id in place of a repository's name filled in with the
    /// repository the project's issues are kept in.
    pub fn name_repository(&self, command: &mut Command) {
        let (Command::Repo { repo } | Command::Write { repo, .. }) = command else {
            return;
        };
        if let Some(p) = self
            .projects
            .get(&crate::ids::ProjectId::new(repo.as_str()))
            && !repo.contains('/')
            && !p.tracker.is_empty()
        {
            *repo = format!("{}:{}", p.tracker, p.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::ids::{IssueId, ProjectId};
    use crate::repository_change::{Detail, Ticket};
    use crate::schedule::tests::{Runs, notice, world};
    use crate::schedule_run::{Execution, Phase};
    use crate::version::{Guard, Version};
    use crate::write::Write;
    use crate::{Command, Host, Peer, Sender, World};

    /// A live session of the schedule `options` describe, started by issue 12 opening.
    fn started(options: &str) -> (World, Execution) {
        let runs = Runs::default();
        let mut host = runs.host(world(&format!(
            "[[schedule]]\nname='lamps'\non='opened'\nskill='temet-work:triage'\n{options}"
        )));
        host.flush(0).unwrap();
        let ticket = Ticket {
            number: "12".into(),
            milestone: None,
        };
        host.handle(1, notice("yard", Detail::Opened(ticket)))
            .unwrap();
        host.flush(1).unwrap();
        let run = runs.take().pop().expect("a run");
        let mut e = host
            .world()
            .execution(&ProjectId::new("watch"), &run, 1)
            .unwrap();
        e.secret = Some(crate::sender::Digest("a".repeat(64)));
        e.phase = Phase::Running;
        host.handle(1, e.event()).unwrap();
        (host.world().clone(), e)
    }

    fn write(repo: &str, write: Write, guard: Guard) -> Command {
        Command::Write {
            repo: repo.into(),
            id: "lamp-1".into(),
            write,
            guard,
        }
    }

    fn file(project: &str, depends_on: Vec<IssueId>) -> Command {
        Command::File {
            project: ProjectId::new(project),
            title: "The docs name a lamp that is gone".into(),
            body: "docs/lamps.md:4".into(),
            milestone: None,
            labels: Vec::new(),
            depends_on,
            part_of: None,
        }
    }

    #[test]
    fn plugin_schedule_permissions() {
        let seen = || Guard {
            expect: Some(Version::Token("v1-lamp".into())),
            force: false,
        };
        let label = |issue| Write::Labels {
            issue,
            labels: vec!["area: lamps".into()],
        };
        let to = |milestone| Write::Move {
            issue: 12,
            milestone,
        };
        let tidy = |p: Option<&str>| Command::Tidy {
            project: p.map(ProjectId::new),
            dry_run: false,
        };
        let repo = |repo: &str| Command::Repo { repo: repo.into() };
        let own = "ankh-morpork/watch";
        let every = "allow=['labels','milestone','file','tidy']";
        let cases = [
            ("a read", "", Command::Status, None),
            ("its repository", "", repo("fake:Ankh-Morpork/Watch"), None),
            (
                "another repository",
                every,
                repo("guild/clacks"),
                Some("alone"),
            ),
            (
                "its labels",
                "allow=['labels']",
                write(own, label(12), seen()),
                None,
            ),
            (
                "labels not allowed",
                "allow=['file']",
                write(own, label(12), seen()),
                Some("does not allow labels"),
            ),
            (
                "no allow",
                "",
                write(own, label(12), seen()),
                Some("does not allow labels"),
            ),
            (
                "another issue",
                every,
                write(own, label(13), seen()),
                Some("started it"),
            ),
            (
                "another project's",
                every,
                write("guild/clacks", label(12), seen()),
                Some("started it"),
            ),
            (
                "force",
                every,
                write(own, label(12), Guard::FORCE),
                Some("started it"),
            ),
            (
                "its milestone",
                "allow=['milestone']",
                write(own, to(Some(3)), seen()),
                None,
            ),
            (
                "no milestone",
                every,
                write(own, to(None), seen()),
                Some("alone"),
            ),
            (
                "a merge",
                every,
                write(
                    own,
                    Write::Merge {
                        pull: 12,
                        method: None,
                        sha: None,
                    },
                    seen(),
                ),
                Some("alone"),
            ),
            ("a filing", "allow=['file']", file("watch", vec![]), None),
            (
                "a filing elsewhere",
                every,
                file("guild", vec![]),
                Some("own project"),
            ),
            (
                "a linked filing",
                every,
                file("watch", vec![IssueId::new("watch", "1")]),
                Some("unlinked"),
            ),
            ("a tidy", "allow=['tidy']", tidy(Some("watch")), None),
            ("a tidy of all", every, tidy(None), Some("own project")),
            (
                "a person's command",
                every,
                Command::Hold,
                Some("hold is refused"),
            ),
            (
                "a person's read",
                every,
                Command::Docs {
                    project: ProjectId::new("watch"),
                },
                Some("docs is refused"),
            ),
        ];
        let mut worlds = std::collections::BTreeMap::new();
        for (case, options, command, refused) in cases {
            let (w, e) = worlds.entry(options).or_insert_with(|| started(options));
            let run = |proof: &str| Sender {
                by: None,
                proof: Some(crate::sender::Digest(proof.repeat(64))),
                peer: Peer::Person,
            };
            let said = w.admit(&run("a"), &command);
            match refused {
                None => assert_eq!(said, Ok(()), "{case}"),
                Some(part) => {
                    let why = said.expect_err(case);
                    assert!(why.contains(part), "{case}: {why}");
                }
            }
            if command.changes() && refused.is_none() {
                let nobody = Sender {
                    peer: Peer::NONE,
                    ..run("b")
                };
                assert!(w.admit(&nobody, &command).is_err(), "{case} forged");
                let mut done = Host::new(w.clone(), vec![]);
                for event in e.clone().finish(crate::schedule::ResultOfRun::Passed, 2) {
                    done.handle(2, event).unwrap();
                }
                let late = Sender {
                    peer: Peer::NONE,
                    ..run("a")
                };
                assert!(done.world().admit(&late, &command).is_err(), "{case} late");
            }
        }

        let (w, _) = started("");
        for (given, named) in [
            ("watch", "fake:ankh-morpork/watch"),
            (own, own),
            ("guild", "guild"),
        ] {
            let mut command = repo(given);
            w.name_repository(&mut command);
            assert_eq!(command, repo(named));
        }
        for bad in ["allow='labels'", "allow=[]", "allow=['hold']"] {
            let w = world(&format!(
                "[[schedule]]\nname='lamps'\non='opened'\nskill='lanterns'\n{bad}"
            ));
            let plan = &w.schedule_plans[&ProjectId::new("watch")];
            assert!(plan.entries.is_empty(), "{bad}");
        }
    }
}
