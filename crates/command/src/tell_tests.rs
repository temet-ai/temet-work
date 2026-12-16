//! Messages between the agents of one issue (`temet-work tell`): who may
//! send one, how it reaches a running agent or the resumed session of an ended
//! one, and the wait of an agent whose question is not answered yet.

pub(crate) use crate::fixture::tell::{
    SESSION, ended, heard, in_review, in_review_with, started, started_on, state, tell, told,
    working,
};

use crate::command::Commands as _;

pub use temet_work_model::fixture::tell::{agent, watch_12};

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{GroupId, IssueId, MachineId};
use crate::model::{AgentState, Role, Stage};
use crate::world::LOCAL;

#[test]
fn messages_wait_for_a_turn_or_resume_the_addressed_session() {
    a_tell_to_the_refiner_after_its_plan_resumes_its_session_and_stops_it_after_its_turn();
    an_agent_with_a_message_waiting_is_not_stopped_and_one_waiting_on_an_answer_is_not_reminded();
    a_tell_resuming_nothing_from_a_wrong_sender_or_that_cannot_be_delivered_is_refused_not_queued();
}

pub fn a_tell_to_the_refiner_after_its_plan_resumes_its_session_and_stops_it_after_its_turn() {
    let (mut w, mut log) = in_review();
    let effects = told(
        &mut w,
        &mut log,
        "reviewer-1",
        "refiner",
        "Did the plan mean the rota covers Pseudopolis Yard too?",
    );
    let start = Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: watch_12(),
        folder: None,
    };
    assert_eq!(effects, vec![start]);
    let mut targeted = w.clone();
    let change = crate::model::ResultChange {
        reader: agent("refiner-1"),
        session: Some(SESSION.into()),
        step: 2,
        edit: "revision".into(),
    };
    targeted.issues.get_mut(&watch_12()).unwrap().messages[0].change = Some(change);
    targeted.apply(&Event::Held);
    assert!(targeted.deliveries(&watch_12()).is_empty());
    targeted.apply(&Event::Resumed);
    assert_eq!(targeted.deliveries(&watch_12()), effects);
    let call = targeted
        .call_resume(&watch_12(), Role::Refiner, &MachineId::new(LOCAL), None)
        .unwrap();
    assert_eq!(call.session_id, SESSION);
    assert!(!call.message.contains("Answer it"));
    targeted.apply(&started("refiner-2", Role::Refiner));
    assert!(targeted.deliveries(&watch_12()).is_empty());
    assert!(
        targeted
            .events(
                Some(&agent("refiner-2")),
                &Command::Heard { messages: vec![1] }
            )
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        targeted.failed_changes().as_slice(),
        [Event::MessageNotHeard { message: 1, .. }]
    ));
    targeted.apply(&Event::SessionResumed {
        agent: agent("refiner-2"),
        from: agent("refiner-1"),
        session_id: SESSION.into(),
    });
    assert!(targeted.may_deliver(
        targeted.message(&watch_12(), 1).unwrap(),
        &agent("refiner-2")
    ));
    let launch = w
        .launch(&GroupId::new("watch"), Role::Refiner, &watch_12(), None)
        .expect("a launch");
    let resume = launch.resume.expect("the refiner's session is resumed");
    assert_eq!(
        (resume.from, resume.session_id.as_str(), resume.messages),
        (agent("refiner-1"), SESSION, vec![1])
    );
    assert!(
        resume.message.contains("Pseudopolis Yard")
            && resume.message.contains("from reviewer-1, its reviewer"),
        "its first prompt is the message: {}",
        resume.message
    );
    assert_eq!(launch.agent, agent("refiner-2"));
    w.apply(&started("refiner-2", Role::Refiner));
    w.apply(&Event::SessionResumed {
        agent: agent("refiner-2"),
        from: agent("refiner-1"),
        session_id: SESSION.into(),
    });
    heard(&mut w, &mut log, 1, "refiner-2", true);
    let refiner = &w.agents[&agent("refiner-2")];
    assert!(refiner.called);
    assert!(
        !w.waiting_on(refiner),
        "nothing waits on it, so nothing reminds it"
    );
    assert!(
        !w.missing().start.contains(&Effect::StopAgent {
            agent: agent("refiner-2")
        }),
        "it is not stopped before its turn"
    );
    assert!(w.apply(&working("refiner-2")).is_empty());
    assert_eq!(
        w.apply(&state("refiner-2", AgentState::Idle)),
        vec![Effect::StopAgent {
            agent: agent("refiner-2")
        }],
        "stopped once its turn ends with no message waiting"
    );
    w.apply(&ended("refiner-2"));
    let refiner = &w.agents[&agent("refiner-2")];
    assert!(
        !refiner.ended_waited_on && !refiner.lost_waited_on,
        "its end uses no start"
    );
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::StartAgent { .. })),
        "no other refiner starts: {:?}",
        w.missing().start
    );
}

pub fn an_agent_with_a_message_waiting_is_not_stopped_and_one_waiting_on_an_answer_is_not_reminded()
{
    let (mut w, mut log) = in_review();
    told(
        &mut w,
        &mut log,
        "reviewer-1",
        "refiner",
        "Is Pseudopolis Yard in?",
    );
    w.apply(&started("refiner-2", Role::Refiner));
    heard(&mut w, &mut log, 1, "refiner-2", true);
    w.apply(&working("refiner-2"));
    let effects = told(
        &mut w,
        &mut log,
        "author-1",
        "refiner",
        "And the Dolly Sisters?",
    );
    assert_eq!(
        effects,
        vec![Effect::Tell {
            agent: agent("refiner-2"),
            issue: watch_12(),
            message: 2,
        }]
    );
    assert!(
        w.apply(&state("refiner-2", AgentState::Idle)).is_empty(),
        "message 2 waits for it"
    );
    heard(&mut w, &mut log, 2, "refiner-2", false);
    w.apply(&working("refiner-2"));
    assert_eq!(
        w.apply(&state("refiner-2", AgentState::Idle)),
        vec![Effect::StopAgent {
            agent: agent("refiner-2")
        }]
    );

    let (mut w, mut log) = in_review();
    w.apply(&working("reviewer-1"));
    w.apply(&state("reviewer-1", AgentState::Idle));
    assert!(
        w.reminds(&w.agents[&agent("reviewer-1")]),
        "idle in its round"
    );
    told(
        &mut w,
        &mut log,
        "reviewer-1",
        "author",
        "Which test covers the night shift?",
    );
    w.apply(&working("author-1"));
    assert!(
        !w.reminds(&w.agents[&agent("reviewer-1")]),
        "not reminded while the author works on its question"
    );
    let mut lost = w.clone();
    lost.apply(&Event::AgentChanged {
        agent: agent("reviewer-1"),
        state: AgentState::Ended,
        lost: true,
    });
    assert!(lost.agents[&agent("reviewer-1")].lost_waited_on);
    assert!(
        lost.launch(&GroupId::new("watch"), Role::Reviewer, &watch_12(), None)
            .unwrap()
            .resume
            .is_some()
    );
    w.apply(&state("author-1", AgentState::Idle));
    assert!(
        w.reminds(&w.agents[&agent("reviewer-1")]),
        "the author stopped without an answer: the reminders start again"
    );
    w.apply(&working("author-1"));
    told(
        &mut w,
        &mut log,
        "author-1",
        "reviewer",
        "tests/rota.rs, night_shift_rotates",
    );
    heard(&mut w, &mut log, 2, "reviewer-1", false);
    assert!(
        w.reminds(&w.agents[&agent("reviewer-1")]),
        "the answer reached it, so its reminders start again though the author works on"
    );
}

pub fn a_tell_resuming_nothing_from_a_wrong_sender_or_that_cannot_be_delivered_is_refused_not_queued()
 {
    let (w, _) = in_review_with("gamma");
    let why = w
        .events(
            Some(&agent("reviewer-1")),
            &tell("refiner", "Is the Yard in?"),
        )
        .expect_err("refused");
    assert!(
        why.contains("refiner-1 ran on gamma, which resumes no session")
            && why.contains("temet-work note watch#12"),
        "{why}"
    );

    let (mut w, _) = in_review();
    let why = w
        .events(None, &tell("author", "Hurry up"))
        .expect_err("a person is refused");
    assert!(why.contains("for the agents that work on it"), "{why}");

    let thirteen = IssueId::new("watch", "13");
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: thirteen.clone(),
        title: "Polish the badges".into(),
        milestone: None,
        depends_on: vec![],
        order: 2,
        from_outside: false,
        closed: false,
    });
    w.apply(&started_on("refiner-7", Role::Refiner, &thirteen, "alpha"));
    let why = w
        .events(
            Some(&agent("refiner-7")),
            &tell("author", "Lend me the folder"),
        )
        .expect_err("another issue's agent is refused");
    assert!(
        why.contains("refiner-7 works on watch#13")
            && why.contains("only the agents of the sender's own issue"),
        "{why}"
    );

    w.apply(&Event::AgentStarted {
        agent: agent("investigator-1"),
        group: GroupId::new("watch"),
        role: Role::Investigator,
        issue: None,
        machine: MachineId::new(LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("alpha".into()),
        model: None,
        session_id: None,
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    });
    let why = w
        .events(
            Some(&agent("investigator-1")),
            &tell("author", "What next?"),
        )
        .expect_err("an investigator is refused");
    assert!(why.contains("investigator-1 works on no issue"), "{why}");

    let why = w
        .events(Some(&agent("author-1")), &tell("investigator", "Hello"))
        .expect_err("no message goes to an investigator");
    assert!(why.contains("an investigator works on no issue"), "{why}");

    let (mut w, _) = in_review();
    w.issues.get_mut(&watch_12()).unwrap().stage = Stage::Done;
    assert!(
        w.events(
            Some(&agent("reviewer-1")),
            &tell("author", "Is the rota done?")
        )
        .unwrap_err()
        .contains("is done")
    );

    let (mut w, _) = in_review();
    for e in w
        .events(
            None,
            &Command::Stop {
                agent: agent("author-1"),
            },
        )
        .unwrap()
    {
        w.apply(&e);
    }
    w.apply(&ended("author-1"));
    assert!(
        w.events(
            Some(&agent("reviewer-1")),
            &tell("author", "Is the rota done?")
        )
        .unwrap_err()
        .contains("a person stopped")
    );
}

#[test]
fn queued_messages_are_delivered_in_order_within_the_prompt_limit() {
    pending_messages_fit_the_resume_prompt_and_the_rest_remain_queued();
}

pub fn pending_messages_fit_the_resume_prompt_and_the_rest_remain_queued() {
    let (mut w, mut log) = in_review();
    let full = "a".repeat(super::MESSAGE_BYTES);
    for _ in 0..2 {
        told(&mut w, &mut log, "reviewer-1", "refiner", &full);
    }
    let resume = w
        .launch(&GroupId::new("watch"), Role::Refiner, &watch_12(), None)
        .unwrap()
        .resume
        .unwrap();
    assert!(resume.message.len() <= crate::fit::LIMIT);
    assert_eq!(resume.messages, [1]);
    assert_eq!(w.unheard(&watch_12(), Role::Refiner).len(), 2);
    assert!(
        w.events(Some(&agent("reviewer-1")), &tell("refiner", &(full + "a")))
            .unwrap_err()
            .contains("shorter message")
    );
}
