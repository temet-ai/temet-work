//! Resuming an author or reviewer that ended at the next fix or review round,
//! unless a person stopped it, it was stopped after its last reminder or its
//! context was renewed.

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::event::Verdict;
use crate::ids::FolderId;
use crate::model::AgentState;
use crate::{
    fixture::tell::{SESSION, ended, in_review, state, working},
    tell::tests::{agent, watch_12},
};

fn block_round_1(w: &mut World) -> Vec<Effect> {
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec!["Sam Vimes is missing from the Hogswatch night shift".into()],
        },
        failed: None,
        open: None,
    })
}

fn launch_of(w: &World, role: Role, folder: Option<&str>) -> crate::launch::Launch {
    let folder = folder.map(FolderId::new);
    w.launch(&GroupId::new("watch"), role, &watch_12(), folder.as_ref())
        .expect("a launch")
}

#[test]
fn the_next_rounds_agents_resume_or_start_fresh_by_how_the_last_ones_ended() {
    a_reviewer_lost_while_its_author_fixed_is_resumed_for_the_next_round();
    an_author_whose_context_was_renewed_starts_fresh_and_one_that_ended_otherwise_hears_its_fixes();
    a_reviewer_stopped_after_its_last_reminder_starts_fresh_and_one_that_ended_otherwise_resumes();
    an_author_a_person_stopped_starts_fresh();
    unassigning_the_latest_reviewer_does_not_resume_an_older_one();
}

pub fn a_reviewer_lost_while_its_author_fixed_is_resumed_for_the_next_round() {
    let (mut w, _) = in_review();
    block_round_1(&mut w);
    assert_eq!(w.issues[&watch_12()].stage, Stage::Fixing { round: 1 });
    w.apply(&Event::Told {
        issue: watch_12(),
        upto: 0,
    });
    w.apply(&Event::AgentChanged {
        agent: agent("reviewer-1"),
        state: AgentState::Ended,
        lost: true,
    });
    assert!(!w.agents[&agent("reviewer-1")].lost_waited_on);
    let ready = Command::Ready {
        issue: watch_12(),
        pull: None,
        pulls: Default::default(),
        replies: vec!["Added him to the rota".into()],
    };
    for e in w.events(Some(&agent("author-1")), &ready).expect("ready") {
        w.apply(&e);
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
    w.apply(&Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    });
    assert!(w.missing().start.contains(&Effect::StartReview {
        issue: watch_12(),
        round: 2,
    }));
    let resume = launch_of(&w, Role::Reviewer, None)
        .resume
        .expect("reviewer-1's session is resumed");
    assert_eq!(
        (resume.from, resume.session_id.as_str()),
        (agent("reviewer-1"), SESSION)
    );
    assert!(
        resume.message.starts_with(
            "temet-work: The author pushed fixes for watch#12; this is review round 2."
        ),
        "its first prompt is the next round's text: {}",
        resume.message
    );
}

pub fn an_author_whose_context_was_renewed_starts_fresh_and_one_that_ended_otherwise_hears_its_fixes()
 {
    let (before, _) = in_review();

    let mut w = before.clone();
    block_round_1(&mut w);
    w.apply(&ended("author-1"));
    let resume = launch_of(&w, Role::Author, Some("w1"))
        .resume
        .expect("an author that ended between rounds is resumed");
    assert!(
        resume
            .message
            .starts_with("temet-work: Review round 1 blocked watch#12. Fix each of its points:")
            && resume.message.contains("Sam Vimes is missing"),
        "its first prompt is the fixes: {}",
        resume.message
    );

    let mut w = before;
    w.apply(&Event::AuthorRenewed {
        issue: watch_12(),
        agent: agent("author-1"),
        tokens: 250_000,
    });
    let effects = block_round_1(&mut w);
    assert!(effects.contains(&Effect::StopAgent {
        agent: agent("author-1")
    }));
    w.apply(&ended("author-1"));
    assert_eq!(
        launch_of(&w, Role::Author, Some("w1")).resume,
        None,
        "a renewed context starts fresh"
    );
}

pub fn a_reviewer_stopped_after_its_last_reminder_starts_fresh_and_one_that_ended_otherwise_resumes()
 {
    let (before, _) = in_review();
    let idle = |w: &mut World| {
        w.apply(&working("reviewer-1"));
        w.apply(&state("reviewer-1", AgentState::Idle));
    };

    let mut w = before.clone();
    idle(&mut w);
    w.apply(&ended("reviewer-1"));
    assert!(
        launch_of(&w, Role::Reviewer, None).resume.is_some(),
        "a reviewer whose session ended by itself is resumed"
    );

    let mut w = before;
    idle(&mut w);
    w.apply(&Event::StoppedAfterReminders {
        agent: agent("reviewer-1"),
    });
    w.apply(&ended("reviewer-1"));
    assert_eq!(launch_of(&w, Role::Reviewer, None).resume, None);
}

pub fn an_author_a_person_stopped_starts_fresh() {
    let (mut w, _) = in_review();
    block_round_1(&mut w);
    let stop = w
        .events(
            None,
            &Command::Stop {
                agent: agent("author-1"),
            },
        )
        .expect("a person's stop");
    for e in stop {
        w.apply(&e);
    }
    w.apply(&ended("author-1"));
    w.apply(&Event::IssueStartedByPerson { issue: watch_12() });
    assert_eq!(launch_of(&w, Role::Author, Some("w1")).resume, None);
}

pub fn unassigning_the_latest_reviewer_does_not_resume_an_older_one() {
    let (mut w, _) = in_review();
    w.apply(&ended("reviewer-1"));
    w.apply(&crate::tell::tests::started("reviewer-2", Role::Reviewer));
    w.apply(&Event::Unassigned {
        issue: watch_12(),
        agent: agent("reviewer-2"),
    });
    w.apply(&ended("reviewer-2"));
    assert_eq!(launch_of(&w, Role::Reviewer, None).resume, None);
}
