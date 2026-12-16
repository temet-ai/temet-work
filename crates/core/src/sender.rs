//! Who sent a request, and whether the daemon takes the sender at its word: an
//! agent by its secret ([`SECRET_VAR`](crate::launch::SECRET_VAR)), of which the log
//! keeps and the core compares only the SHA-256 digest, and a person by [`PERSON_VAR`].

pub use temet_work_command::sender::{Peer, Sender, admit, discusses};

pub use temet_work_model::sender::Digest;

#[cfg(test)]
use crate::command::Command;
#[cfg(test)]
use crate::ids::AgentId;
#[cfg(test)]
use crate::world::World;

#[cfg(test)]
mod tests {
    pub(crate) use temet_work_command::fixture::sender::{d, sender, world};

    use crate::command::Commands as _;

    use super::*;
    use crate::event::Verdict;
    use crate::ids::IssueId;

    fn approve() -> Command {
        Command::Review {
            issue: IssueId::new("ankh", "1"),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        }
    }

    fn a_scheduled_session_reads_and_tidies_its_project_when_its_schedule_allows_it(
        w: &World,
        run: &crate::schedule_run::Execution,
    ) {
        use crate::schedule::{Action, ResultOfRun, Verb};
        let session = sender(None, Some("a"), Peer::NONE);
        let watch = run.window.project.clone();
        let tidy = |project: Option<&str>| Command::Tidy {
            project: project.map(crate::ids::ProjectId::new),
            dry_run: false,
        };
        let schedule = |verb| Command::Schedule {
            project: watch.clone(),
            verb,
        };
        let ring = || Verb::Run {
            name: "bell".into(),
        };
        let mut cleanup = w.clone();
        let e = cleanup.schedule_runs.get_mut(&run.key()).unwrap();
        e.run.work.action = Action::Session {
            skill: Some("temet-work:morning-cleanup".into()),
            brief: None,
        };
        e.run
            .work
            .options
            .insert("allow".into(), serde_json::json!(["tidy"]));
        let mut ended = cleanup.clone();
        ended.schedule_runs.get_mut(&run.key()).unwrap().result = Some(ResultOfRun::Passed);
        let mut away = cleanup.clone();
        away.claims = Some(crate::Claims::default());
        for (case, w, command, taken) in [
            ("a read", w, schedule(Verb::List), true),
            ("a report", w, Command::Status, true),
            (
                "a person's read",
                w,
                Command::Docs {
                    project: watch.clone(),
                },
                false,
            ),
            ("a run now", &cleanup, schedule(ring()), false),
            (
                "a schedule that allows nothing",
                w,
                tidy(Some("watch")),
                false,
            ),
            ("the cleanup", &cleanup, tidy(Some("watch")), true),
            ("another project", &cleanup, tidy(Some("yard")), false),
            ("every project", &cleanup, tidy(None), false),
            ("an ended run", &ended, tidy(Some("watch")), false),
            (
                "another daemon's project",
                &away,
                tidy(Some("watch")),
                false,
            ),
        ] {
            assert_eq!(
                crate::sender::admit(w, &session, &command).is_ok(),
                taken,
                "{case}"
            );
        }
        for (who, command, taken) in [
            (
                sender(Some("author-1"), Some("a"), Peer::NONE),
                Verb::List,
                true,
            ),
            (
                sender(Some("author-1"), Some("a"), Peer::NONE),
                ring(),
                false,
            ),
            (sender(None, None, Peer::NONE), ring(), false),
            (sender(None, None, Peer::Person), ring(), true),
        ] {
            let command = schedule(command);
            assert_eq!(
                crate::sender::admit(&world(), &who, &command).is_ok(),
                taken,
                "{who:?} {command:?}"
            );
        }
    }

    #[test]
    fn an_agent_is_taken_by_its_secret_or_older_id_refused_once_ended_and_its_refine_refused_by_the_loop()
     {
        let w = world();
        let (scheduled, run) = crate::schedule::tests::matched_execution();
        let result = |id: String| Command::RunNote {
            run: id,
            text: "Watch report".into(),
        };
        for author in [
            sender(None, None, Peer::Person),
            sender(Some("author-1"), Some("a"), Peer::NONE),
            sender(None, Some("d"), Peer::NONE),
        ] {
            let why =
                crate::sender::admit(&scheduled, &author, &result(run.id.clone())).unwrap_err();
            assert!(!why.contains(&d("a").0) && !why.contains(&d("d").0));
        }
        let session = sender(None, Some("a"), Peer::NONE);
        assert!(crate::sender::admit(&scheduled, &session, &result("wrong".into())).is_err());
        assert!(crate::sender::admit(&scheduled, &session, &Command::Hold).is_err());
        assert!(crate::sender::admit(&scheduled, &session, &result(run.id.clone())).is_ok());
        a_scheduled_session_reads_and_tidies_its_project_when_its_schedule_allows_it(
            &scheduled, &run,
        );
        let mut discussion = w.clone();
        discussion
            .agents
            .get_mut(&AgentId::new("reviewer-1"))
            .unwrap()
            .discussion = Some(1);
        let who = sender(Some("reviewer-1"), Some("b"), Peer::NONE);
        assert!(
            crate::sender::admit(&discussion, &who, &approve())
                .unwrap_err()
                .contains("read-only")
        );
        let review = |s: Sender| crate::sender::admit(&w, &s, &approve());
        assert_eq!(
            review(sender(Some("reviewer-1"), Some("b"), Peer::NONE)),
            Ok(())
        );
        let missing = review(sender(Some("reviewer-1"), None, Peer::NONE)).expect_err("no");
        assert!(
            missing.contains("reviewer-1") && missing.contains("no secret"),
            "{missing}"
        );
        let wrong = review(sender(Some("reviewer-1"), Some("c"), Peer::NONE)).expect_err("no");
        assert!(
            wrong.contains("reviewer-1") && wrong.contains("wrong"),
            "{wrong}"
        );
        let swapped = review(sender(Some("reviewer-1"), Some("a"), Peer::NONE)).expect_err("no");
        assert_eq!(
            swapped,
            "the request names reviewer-1 but carries author-1's secret, not reviewer-1's"
        );
        let unknown = review(sender(Some("reviewer-9"), Some("b"), Peer::NONE)).expect_err("no");
        assert_eq!(unknown, "reviewer-9 is not an agent this daemon started");
        let unnamed = sender(Some("reviewer-1"), None, Peer::NONE);
        assert!(crate::sender::admit(&w, &unnamed, &Command::Status).is_err());
        assert_eq!(
            crate::sender::admit(&w, &unnamed, &Command::View),
            crate::sender::admit(&w, &unnamed, &Command::Status)
        );
        let named = sender(Some("reviewer-1"), Some("b"), Peer::NONE);
        assert_eq!(crate::sender::admit(&w, &named, &Command::View), Ok(()));
        let person = sender(Some("reviewer-1"), None, Peer::Person);
        assert_eq!(review(person), Err(missing));

        let w = world();
        let rule = Command::Rule {
            issue: IssueId::new("ankh", "1"),
            approve: true,
            reason: "fine".into(),
            question: None,
        };
        assert_eq!(
            crate::sender::admit(&w, &sender(Some("arbiter-1"), None, Peer::NONE), &rule),
            Ok(())
        );

        let w = world();
        for peer in [Peer::NONE, Peer::Person] {
            assert_eq!(
                crate::sender::admit(&w, &sender(Some("reviewer-0"), None, peer), &approve()),
                Err(
                    "reviewer-0 has ended, so no request may name it; an agent the issue \
                     still needs is started again with a new id"
                        .into()
                )
            );
        }
        let why = crate::sender::admit(
            &w,
            &sender(Some("reviewer-2"), Some("e"), Peer::NONE),
            &Command::Status,
        )
        .expect_err("refused");
        assert!(why.starts_with("reviewer-2 has ended"), "{why}");
        let view = crate::sender::admit(
            &w,
            &sender(Some("reviewer-2"), Some("e"), Peer::NONE),
            &Command::View,
        );
        assert_eq!(view, Err(why));

        let w = world();
        let refine = Command::Refine {
            issue: IssueId::new("ankh", "1"),
            title: Some("The gate shuts at dusk".into()),
            checks: None,
            send: true,
        };
        assert_eq!(
            crate::sender::admit(
                &w,
                &sender(Some("author-1"), Some("a"), Peer::NONE),
                &refine
            ),
            Ok(())
        );
        let why = w
            .events(Some(&AgentId::new("author-1")), &refine)
            .expect_err("refused by the loop");
        assert!(
            why.starts_with("refine is a person's: author-1 is an agent"),
            "{why}"
        );
    }
}
