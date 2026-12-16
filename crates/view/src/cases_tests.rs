//! Eval cases: the split, the canaries, the versions, a new merge, the build
//! slot and who may read them.

pub(crate) use temet_work_world::fixture::cases::{MAC, found, listed, ran, text, world};

use crate::command::Commands as _;

pub(crate) use temet_work_model::fixture::cases::ankh;

use super::*;
use crate::claims::Claims;
use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, GroupId, IssueId};
use crate::sender::{Peer, Sender};
use crate::tests_changed::RunOutcome;

#[test]
fn cases_are_carried_out_under_the_projects_claim_reach_no_watch_client_and_only_a_person_reads_or_builds_them()
 {
    let mut w = world();
    let effects = [
        Effect::ListCases {
            project: ankh(),
            since_ms: None,
        },
        Effect::FindCase {
            project: ankh(),
            key: "1".into(),
            pull: None,
        },
        Effect::ReadCaseText {
            project: ankh(),
            key: "1".into(),
            at_ms: 0,
        },
        Effect::RunCase {
            project: ankh(),
            key: "1".into(),
        },
    ];
    w.claims = Some(Claims {
        daemon: "uberwald".into(),
        others: [(crate::Stream::Project(ankh()), "lancre".to_string())].into(),
        ..Claims::default()
    });
    for e in &effects {
        assert!(!w.acts_on(e), "{e:?}");
    }
    w.claims = Some(Claims {
        daemon: "uberwald".into(),
        projects: [ankh()].into(),
        ..Claims::default()
    });
    for e in &effects {
        assert!(w.acts_on(e), "{e:?}");
    }

    let w = world();
    for e in [
        Event::CasesAsked { project: ankh() },
        listed(&["1"]),
        found("1"),
        text("1"),
        ran("1", RunOutcome::Failed, RunOutcome::Passed),
        Event::CaseRefused {
            project: ankh(),
            key: "1".into(),
            refusal: Refusal::TooLarge,
        },
    ] {
        assert_eq!(crate::reply::news(&e), None, "{e:?}");
        assert_eq!(w.stream(&e), crate::Stream::Project(ankh()));
    }

    let mut w = world();
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: crate::model::Role::Author,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new(MAC),
        folder: None,
        fresh: None,
        secret_digest: Some(crate::sender::Digest("a".repeat(64))),
        runtime: None,
        model: None,
        session_id: None,
    });
    let reads = [
        Command::Cases {
            project: ankh(),
            holdout: false,
            case: None,
            json: true,
        },
        Command::Cases {
            project: ankh(),
            holdout: true,
            case: Some("1".into()),
            json: false,
        },
        Command::BuildCases { project: ankh() },
    ];
    let agent = Sender {
        by: Some(AgentId::new("author-1")),
        proof: Some(crate::sender::Digest("a".repeat(64))),
        peer: Peer::NONE,
    };
    let secret_only = Sender {
        by: None,
        proof: Some(crate::sender::Digest("a".repeat(64))),
        peer: Peer::Person,
    };
    let nobody = Sender {
        by: None,
        proof: None,
        peer: Peer::NONE,
    };
    let person = Sender {
        by: None,
        proof: None,
        peer: Peer::Person,
    };
    for c in &reads {
        assert!(crate::sender::admit(&w, &agent, c).is_err(), "{c:?}");
        assert!(crate::sender::admit(&w, &secret_only, c).is_err(), "{c:?}");
        assert!(crate::sender::admit(&w, &nobody, c).is_err(), "{c:?}");
        assert_eq!(crate::sender::admit(&w, &person, c), Ok(()), "{c:?}");
    }
    assert_eq!(
        w.check(None, &Command::BuildCases { project: ankh() }),
        Ok(Some(Event::CasesAsked { project: ankh() }))
    );
    assert!(
        w.check(
            None,
            &Command::BuildCases {
                project: ProjectId::new("quirm")
            }
        )
        .is_err()
    );
}
