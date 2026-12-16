//! What a scheduled session may read and change with its run's credential.

use crate::{Command, World};

/// `command` with a project's id in place of a repository's name filled in with the
/// repository the project's issues are kept in.
pub fn name_repository(world: &World, command: &mut Command) {
    let (Command::Repo { repo } | Command::Write { repo, .. }) = command else {
        return;
    };
    if let Some(p) = world
        .projects
        .get(&crate::ids::ProjectId::new(repo.as_str()))
        && !repo.contains('/')
        && !p.tracker.is_empty()
    {
        *repo = format!("{}:{}", p.tracker, p.name);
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
            let said = crate::sender::admit(w, &run("a"), &command);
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
                assert!(
                    crate::sender::admit(w, &nobody, &command).is_err(),
                    "{case} forged"
                );
                let mut done = Host::new(w.clone(), vec![]);
                for event in e.clone().finish(crate::schedule::ResultOfRun::Passed, 2) {
                    done.handle(2, event).unwrap();
                }
                let late = Sender {
                    peer: Peer::NONE,
                    ..run("a")
                };
                assert!(
                    crate::sender::admit(done.world(), &late, &command).is_err(),
                    "{case} late"
                );
            }
        }

        let (w, _) = started("");
        for (given, named) in [
            ("watch", "fake:ankh-morpork/watch"),
            (own, own),
            ("guild", "guild"),
        ] {
            let mut command = repo(given);
            crate::schedule::allow::name_repository(&w, &mut command);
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
