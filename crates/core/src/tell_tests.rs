//! Messages between the agents of one issue (`temet-work tell`): who may
//! send one, how it reaches a running agent or the resumed session of an ended
//! one, and the wait of an agent whose question is not answered yet.

use crate::command::Commands as _;

pub(crate) use temet_work_model::fixture::tell::{agent, watch_12};

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{AgentState, Plan, Role, Stage};
use crate::settings::Choice;
use crate::world::{LOCAL, World};

pub(crate) const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// The start of `id`, of `role`, on `issue`, with the runtime `runtime` and
/// the session [`SESSION`]. An author runs in `w1` on morpork, a reader in
/// the readers' folder on this machine.
fn started_on(id: &str, role: Role, issue: &IssueId, runtime: &str) -> Event {
    let author = role == Role::Author;
    Event::AgentStarted {
        agent: agent(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue.clone()),
        machine: MachineId::new(if author { "morpork" } else { LOCAL }),
        folder: author.then(|| FolderId::new("w1")),
        fresh: None,
        secret_digest: None,
        runtime: Some(runtime.into()),
        model: None,
        session_id: Some(SESSION.into()),
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    }
}

pub(crate) fn started(id: &str, role: Role) -> Event {
    started_on(id, role, &watch_12(), "alpha")
}

pub(crate) fn state(id: &str, state: AgentState) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state,
        lost: false,
    }
}

pub(crate) fn working(id: &str) -> Event {
    state(
        id,
        AgentState::Working {
            doing: String::new(),
        },
    )
}

pub(crate) fn ended(id: &str) -> Event {
    state(id, AgentState::Ended)
}

/// The runtimes this build has: `alpha` resumes a session by its id, `gamma`
/// resumes none.
fn runtimes() -> Choice {
    Choice {
        key: "runtime".into(),
        allowed: vec!["alpha".into(), "gamma".into()],
        default: Some("alpha".into()),
        takes: Default::default(),
        accounts: Vec::new(),
        resumes: vec!["alpha".into()],
    }
}

/// watch#12 in review round 1, its plan written by refiner-1 on
/// `refiner_runtime`, which has ended, and author-1's pull request 57 passing CI.
/// Returns the world and every event it was built from.
fn in_review_with(refiner_runtime: &str) -> (World, Vec<Event>) {
    let mut w = World::default();
    w.catalog.insert("runtime".into(), runtimes());
    let mut events = vec![
        Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: Some("ankh-morpork/watch".into()),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "A night shift rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        started_on("refiner-1", Role::Refiner, &watch_12(), refiner_runtime),
        Event::PlanWritten {
            issue: watch_12(),
            plan: Plan::default(),
        },
        ended("refiner-1"),
        started("author-1", Role::Author),
    ];
    for e in &events {
        w.apply(e);
    }
    let ready = Command::Ready {
        issue: watch_12(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    let more = w.events(Some(&agent("author-1")), &ready).expect("ready");
    let passed = Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    };
    for e in more
        .iter()
        .chain([&passed, &started("reviewer-1", Role::Reviewer)])
    {
        w.apply(e);
        events.push(e.clone());
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    (w, events)
}

pub(crate) fn in_review() -> (World, Vec<Event>) {
    in_review_with("alpha")
}

fn tell(role: &str, text: &str) -> Command {
    Command::Tell {
        issue: watch_12(),
        role: role.into(),
        text: text.into(),
    }
}

/// What `by` telling `role` `text` logs, applied to `w` and added to `log`,
/// with the effects it led to.
fn told(w: &mut World, log: &mut Vec<Event>, by: &str, role: &str, text: &str) -> Vec<Effect> {
    let events = w
        .events(Some(&agent(by)), &tell(role, text))
        .expect("a tell");
    let mut effects = Vec::new();
    for e in events {
        effects.extend(w.apply(&e));
        log.push(e);
    }
    effects
}

fn heard(w: &mut World, log: &mut Vec<Event>, n: u32, by: &str, resumed: bool) -> Vec<Effect> {
    let e = Event::MessageHeard {
        issue: watch_12(),
        message: n,
        agent: agent(by),
        resumed,
    };
    log.push(e.clone());
    w.apply(&e)
}

fn issue_text(w: &World) -> String {
    crate::text::issue(w, &watch_12(), &Err("not read".into())).expect("watch#12")
}

#[test]
fn messages_wait_for_a_turn_or_resume_the_addressed_session() {
    a_reviewers_question_reaches_the_running_author_after_its_turn_and_is_listed();
    a_tell_to_the_refiner_after_its_plan_resumes_its_session_and_stops_it_after_its_turn();
    an_agent_with_a_message_waiting_is_not_stopped_and_one_waiting_on_an_answer_is_not_reminded();
    a_tell_resuming_nothing_from_a_wrong_sender_or_that_cannot_be_delivered_is_refused_not_queued();
}

fn a_reviewers_question_reaches_the_running_author_after_its_turn_and_is_listed() {
    let (mut w, mut log) = in_review();
    let effects = told(
        &mut w,
        &mut log,
        "reviewer-1",
        "author",
        "Why does the rota skip Sam Vimes on Hogswatch night?",
    );
    assert_eq!(
        effects,
        vec![Effect::Tell {
            agent: agent("author-1"),
            issue: watch_12(),
            message: 1,
        }],
        "the runner part types it into the author once its turn ends"
    );
    let m = w.message(&watch_12(), 1).expect("message 1").clone();
    assert_eq!(
        (m.from.clone(), m.from_role, m.to),
        (agent("reviewer-1"), Role::Reviewer, Role::Author)
    );
    let typed = crate::brief::told(&m);
    assert!(
        typed.starts_with("Message 1 on watch#12 from reviewer-1, its reviewer:")
            && typed.contains("temet-work tell watch#12 reviewer -"),
        "headed with the sender and the reply command: {typed}"
    );
    let listed = issue_text(&w);
    assert!(
        listed.contains("1. reviewer-1 (reviewer) to the author, waiting:")
            && listed.contains("skip Sam Vimes"),
        "{listed}"
    );
    heard(&mut w, &mut log, 1, "author-1", false);
    assert!(
        issue_text(&w).contains("to the author, heard by author-1:"),
        "{}",
        issue_text(&w)
    );
    assert_eq!(
        w.issues[&watch_12()].stage,
        Stage::InReview { round: 1 },
        "a message moves no stage"
    );
    let (replayed, _) = World::replay(&log);
    assert_eq!(
        replayed.messages_on(&watch_12()),
        w.messages_on(&watch_12()),
        "a replay of the log gives the same messages"
    );
    let view = crate::view::View::new(&w, &Default::default());
    let on = view
        .issues
        .iter()
        .find(|i| i.id == "watch#12")
        .expect("watch#12 in the view");
    assert_eq!(on.messages.len(), 1);
    assert_eq!(on.messages[0].heard_by, Some(agent("author-1")));
}

fn a_tell_to_the_refiner_after_its_plan_resumes_its_session_and_stops_it_after_its_turn() {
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

fn an_agent_with_a_message_waiting_is_not_stopped_and_one_waiting_on_an_answer_is_not_reminded() {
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

fn a_tell_resuming_nothing_from_a_wrong_sender_or_that_cannot_be_delivered_is_refused_not_queued() {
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
    a_working_author_hears_its_messages_oldest_first_once_and_an_oversized_one_waits();
}

fn pending_messages_fit_the_resume_prompt_and_the_rest_remain_queued() {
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

fn a_working_author_hears_its_messages_oldest_first_once_and_an_oversized_one_waits() {
    let (mut w, mut log) = in_review();
    let author = agent("author-1");
    w.apply(&working("author-1"));
    let hear = |w: &World, by: &str| w.events(Some(&agent(by)), &Command::Hear);
    let handed = |w: &World, by: &str| -> Vec<u32> {
        crate::tell::hear(w, &w.agents[&agent(by)])
            .iter()
            .map(|m| m.n)
            .collect()
    };
    let heard = |w: &World, by: &str, messages: &[u32]| {
        w.events(
            Some(&agent(by)),
            &Command::Heard {
                messages: messages.to_vec(),
            },
        )
    };
    assert_eq!(handed(&w, "author-1"), Vec::<u32>::new(), "nothing waits");
    told(
        &mut w,
        &mut log,
        "reviewer-1",
        "author",
        "Mend the Hogswatch rota",
    );
    told(
        &mut w,
        &mut log,
        "reviewer-1",
        "author",
        "And the Watch clock",
    );
    told(&mut w, &mut log, "author-1", "reviewer", "Which rota?");
    let heard_by = |n: u32, by: &AgentId| Event::MessageHeard {
        issue: watch_12(),
        message: n,
        agent: by.clone(),
        resumed: false,
    };
    assert_eq!(
        handed(&w, "reviewer-1"),
        [3],
        "each role is handed only its own"
    );
    assert_eq!(
        hear(&w, "reviewer-1"),
        Ok(Vec::new()),
        "a hear records nothing"
    );
    assert_eq!(handed(&w, "author-1"), [1, 2], "oldest first");
    let taken = crate::tell::hear(&w, &w.agents[&author]);
    let text = w.heard_text(&taken);
    assert!(
        text.find("Mend the Hogswatch rota") < text.find("And the Watch clock")
            && text.contains("Message 2 on watch#12 from reviewer-1, its reviewer:"),
        "{text}"
    );
    assert_eq!(
        hear(&w, "author-1"),
        Ok(Vec::new()),
        "a hear records nothing"
    );
    assert_eq!(
        handed(&w, "author-1"),
        [1, 2],
        "with no confirmation they are handed out again"
    );
    assert_eq!(w.unheard(&watch_12(), Role::Author).len(), 2);
    assert_eq!(
        heard(&w, "author-1", &[9]),
        Ok(Vec::new()),
        "a message that does not wait gives nothing"
    );
    assert_eq!(
        heard(&w, "reviewer-1", &[1]),
        Ok(Vec::new()),
        "a message for another role gives nothing"
    );
    let events = heard(&w, "author-1", &[1, 2]).expect("a confirmation");
    assert_eq!(events, [heard_by(1, &author), heard_by(2, &author)]);
    for e in &events {
        w.apply(e);
    }
    assert_eq!(
        heard(&w, "author-1", &[1, 2]),
        Ok(Vec::new()),
        "a second confirmation records nothing"
    );
    assert_eq!(handed(&w, "author-1"), Vec::<u32>::new(), "heard once");
    assert_eq!(
        w.unheard(&watch_12(), Role::Author)
            .iter()
            .map(|m| m.n)
            .collect::<Vec<_>>(),
        Vec::<u32>::new()
    );
    told(&mut w, &mut log, "reviewer-1", "author", &"x".repeat(9_500));
    assert_eq!(
        handed(&w, "author-1"),
        Vec::<u32>::new(),
        "left to be typed"
    );
    assert_eq!(w.unheard(&watch_12(), Role::Author).len(), 1);
    assert!(w.events(None, &Command::Hear).is_err(), "a person has none");
}

fn ask(role: &str, text: &str) -> Command {
    Command::Ask {
        issue: watch_12(),
        role: role.into(),
        text: text.into(),
    }
}

fn answer(question: u32, text: &str) -> Command {
    Command::Answer {
        issue: watch_12(),
        question,
        text: text.into(),
    }
}

fn send(w: &mut World, log: &mut Vec<Event>, by: &str, command: Command) -> Vec<Effect> {
    let events = w.events(Some(&agent(by)), &command).unwrap();
    assert_eq!(events.len(), 1, "{command:?}");
    assert_eq!(w.stream(&events[0]), crate::Stream::Issue(watch_12()));
    let effects = w.apply(&events[0]);
    log.extend(events);
    effects
}

fn detail(w: &World) -> crate::follow::IssueDetail {
    use crate::follow::{Followed, Following, Item, Key, Snapshot};
    let mut following = Following::default();
    following.follow(&Followed::Issue(watch_12()));
    let mut snapshot =
        Snapshot::of(&crate::view::View::new(w, &Default::default()), 1).heard_by(&following);
    let Some(Item::Detail(d)) = snapshot.items.remove(&Key::Detail(watch_12().to_string())) else {
        panic!("missing detail")
    };
    *d
}

#[test]
fn peer_questions_are_delivered_linked_and_paged_by_number() {
    peer_questions_link_replies_on_the_same_issue();
    peer_questions_use_the_existing_delivery_paths();
    peer_questions_page_by_number();
}

fn peer_questions_link_replies_on_the_same_issue() {
    let (mut w, mut log) = in_review();
    let id = watch_12();
    let stage = w.issues[&id].stage;
    let other = IssueId::new("watch", "13");
    for event in [
        Event::IssueSynced {
            issue: other.clone(),
            title: "Check the lamps".into(),
            labels: None,
            milestone: None,
            depends_on: vec![],
            order: 2,
            from_outside: false,
            closed: false,
        },
        started("refiner-2", Role::Refiner),
        started_on("refiner-3", Role::Refiner, &other, "alpha"),
        started_on("author-3", Role::Author, &other, "alpha"),
    ] {
        w.apply(&event);
        log.push(event);
    }
    told(&mut w, &mut log, "author-1", "refiner", "The rota is ready");
    let legacy = serde_json::to_value(w.message(&id, 1).unwrap()).unwrap();
    assert!(legacy.get("peer").is_none());
    let old: crate::model::Message = serde_json::from_value(legacy).unwrap();
    assert!(!crate::brief::told(&old).contains("temet-work answer"));
    assert!(detail(&w).peer_questions.is_empty());
    heard(&mut w, &mut log, 1, "refiner-2", false);
    assert_eq!(
        send(&mut w, &mut log, "author-1", ask("refiner", "Which gate?")),
        [Effect::Tell {
            agent: agent("refiner-2"),
            issue: id.clone(),
            message: 2
        }]
    );
    let prompt = w.heard_text(&crate::tell::hear(&w, &w.agents[&agent("refiner-2")]));
    assert!(
        prompt.contains("Question 1") && prompt.contains("temet-work answer watch#12 1 -"),
        "{prompt}"
    );
    heard(&mut w, &mut log, 2, "refiner-2", false);
    told(&mut w, &mut log, "refiner-2", "author", "I have the rota");
    heard(&mut w, &mut log, 3, "author-1", false);
    send(&mut w, &mut log, "author-1", ask("refiner", "Which shift?"));
    heard(&mut w, &mut log, 4, "refiner-2", false);
    send(
        &mut w,
        &mut log,
        "author-1",
        Command::Arbitrate {
            issue: id.clone(),
            text: "May we move the lamp?".into(),
            options: vec![],
        },
    );
    assert_eq!(w.issues[&id].questions[0].n, 1);
    let other_ask = Command::Ask {
        issue: other.clone(),
        role: "refiner".into(),
        text: "How many lamps?".into(),
    };
    let other_events = w.events(Some(&agent("author-3")), &other_ask).unwrap();
    for e in other_events {
        w.apply(&e);
        log.push(e);
    }
    assert_eq!(w.issues[&other].peers.entries.len(), 1);
    let before = w.issues[&id].clone();
    for (by, cmd) in [
        ("reviewer-1", answer(1, "South")),
        ("refiner-1", answer(1, "South")),
        ("refiner-3", answer(1, "South")),
        ("refiner-2", answer(0, "South")),
        ("refiner-2", answer(3, "South")),
        ("refiner-2", answer(1, "  ")),
        ("refiner-2", answer(1, &"a".repeat(8193))),
        ("author-1", ask("refiner", &"é".repeat(4097))),
        ("author-1", ask("author", "When?")),
        ("author-1", ask("arbiter", "When?")),
        ("author-1", ask("analyst", "When?")),
    ] {
        assert!(w.events(Some(&agent(by)), &cmd).is_err(), "{by} {cmd:?}");
    }
    assert_eq!(w.issues[&id], before);
    send(&mut w, &mut log, "refiner-2", answer(2, "Night"));
    heard(&mut w, &mut log, 5, "author-1", false);
    assert!(detail(&w).peer_questions[1].answer.is_none());
    assert!(
        w.events(Some(&agent("refiner-2")), &answer(2, "Day"))
            .is_err()
    );
    assert_eq!(
        send(&mut w, &mut log, "refiner-2", answer(1, "South")),
        [Effect::Tell {
            agent: agent("author-1"),
            issue: id.clone(),
            message: 6
        }]
    );
    let reply = w.heard_text(&crate::tell::hear(&w, &w.agents[&agent("author-1")]));
    assert!(
        reply.contains("Answer to question 1")
            && reply.contains("refiner-2")
            && reply.contains("South")
            && !reply.contains("temet-work answer"),
        "{reply}"
    );
    heard(&mut w, &mut log, 6, "author-1", false);
    let d = detail(&w);
    assert_eq!(d.messages.len(), 2);
    assert_eq!(d.peer_questions.len(), 2);
    for (q, n, question, reply) in [
        (&d.peer_questions[0], 2, "Which shift?", "Night"),
        (&d.peer_questions[1], 1, "Which gate?", "South"),
    ] {
        assert_eq!(q.n, n);
        assert_eq!(q.question.text, question);
        assert_eq!(q.question.from, agent("author-1"));
        let a = q.answer.as_ref().unwrap();
        assert_eq!(a.text, reply);
        assert_eq!(a.from, agent("refiner-2"));
        assert_eq!(a.heard_by, Some(agent("author-1")));
    }
    assert!(w.issues[&other].peers.entries[0].answer.is_none());
    assert_eq!(w.issues[&id].stage, stage);
    assert_eq!(w.issues[&id].open_question().unwrap().n, 1);
    let (again, _) = World::replay(&log);
    assert_eq!(detail(&again).peer_questions, d.peer_questions);
}

fn peer_questions_use_the_existing_delivery_paths() {
    let (mut w, mut log) = in_review();
    let id = watch_12();
    let author = agent("author-1");
    let refiner = agent("refiner-2");
    let group = GroupId::new("watch");
    let start = send(
        &mut w,
        &mut log,
        "author-1",
        ask("refiner", "Done with the rota?"),
    );
    assert!(matches!(
        start.as_slice(),
        [Effect::StartAgent {
            role: Role::Refiner,
            ..
        }]
    ));
    let resume = w
        .launch(&group, Role::Refiner, &id, None)
        .unwrap()
        .resume
        .unwrap();
    assert_eq!(
        (resume.from, resume.session_id.as_str(), resume.messages),
        (agent("refiner-1"), SESSION, vec![1])
    );
    assert!(resume.message.contains("temet-work answer watch#12 1 -"));
    w.apply(&started("refiner-2", Role::Refiner));
    heard(&mut w, &mut log, 1, "refiner-2", true);
    w.apply(&working("refiner-2"));
    w.apply(&ended("author-1"));
    let start = send(&mut w, &mut log, "refiner-2", answer(1, "Done."));
    assert!(matches!(
        start.as_slice(),
        [Effect::StartAgent {
            role: Role::Author,
            ..
        }]
    ));
    let resume = w
        .launch(&group, Role::Author, &id, Some(&FolderId::new("w1")))
        .unwrap()
        .resume
        .unwrap();
    assert_eq!(
        (resume.from, resume.session_id.as_str(), resume.messages),
        (author, SESSION, vec![2])
    );
    assert!(
        resume.message.contains("Answer to question 1")
            && !resume.message.contains("temet-work answer")
            && !resume.message.contains("answer what follows")
    );
    w.apply(&Event::MessageNotHeard {
        issue: id.clone(),
        message: 2,
        why: "missing session".into(),
    });
    assert_eq!(
        detail(&w).peer_questions[0]
            .answer
            .as_ref()
            .unwrap()
            .not_heard
            .as_deref(),
        Some("missing session")
    );
    assert_eq!(
        w.apply(&state("refiner-2", AgentState::Idle)),
        [Effect::StopAgent { agent: refiner }]
    );

    let (mut w, mut log) = in_review();
    let by = agent("author-1");
    w.apply(&working("author-1"));
    for n in 1..=2 {
        send(
            &mut w,
            &mut log,
            "reviewer-1",
            ask("author", &"é".repeat(4096)),
        );
        let taken = crate::tell::hear(&w, &w.agents[&by]);
        assert_eq!(taken.len(), 1);
        assert!(w.heard_text(&taken).len() <= 9000);
        assert_eq!(w.deliveries(&id).len(), n);
    }
    let ack = Command::Heard {
        messages: vec![1, 1],
    };
    assert_eq!(w.events(Some(&by), &Command::Hear), Ok(vec![]));
    send(&mut w, &mut log, "author-1", ack.clone());
    assert!(w.events(Some(&by), &ack).unwrap().is_empty());
    assert_eq!(crate::tell::hear(&w, &w.agents[&by])[0].n, 2);
    w.apply(&state("author-1", AgentState::Idle));
    assert_eq!(
        w.deliveries(&id),
        [Effect::Tell {
            agent: by,
            issue: id.clone(),
            message: 2
        }]
    );
    assert!(
        w.events(Some(&agent("author-1")), &answer(1, "late"))
            .is_err()
    );
    w.apply(&Event::Held);
    assert!(w.deliveries(&id).is_empty());
    w.apply(&Event::Resumed);
    assert_eq!(w.deliveries(&id).len(), 1);
    w.apply(&Event::AgentStoppedByPerson {
        agent: agent("author-1"),
    });
    assert!(
        detail(&w).peer_questions[0]
            .closed
            .as_deref()
            .unwrap()
            .contains("stopped")
    );

    let (mut w, mut log) = in_review();
    w.apply(&started("refiner-2", Role::Refiner));
    w.agents.get_mut(&agent("refiner-2")).unwrap().session_id = None;
    send(
        &mut w,
        &mut log,
        "reviewer-1",
        ask("refiner", "Which bell?"),
    );
    w.apply(&ended("refiner-2"));
    assert!(!w.reminds(&w.agents[&agent("reviewer-1")]));
    w.claims = Some(Default::default());
    assert!(w.missing().undeliverable.is_empty());
    w.claims = None;
    let mut host = crate::host::Host::new(w, vec![]);
    host.recover(1).unwrap();
    let batch = host.take_batch();
    assert_eq!(
        batch
            .events
            .iter()
            .filter(|(_, e)| matches!(e, Event::MessageNotHeard { message: 1, .. }))
            .count(),
        1
    );
    assert!(
        batch
            .changes
            .put
            .contains_key(&crate::objects::ObjectKey::Issue(id.clone()))
    );
    let world = host.world();
    assert!(world.reminds(&world.agents[&agent("reviewer-1")]));
    assert!(crate::text::questions(&world.issues[&id], None).contains("session is not known"));
    host.recover(2).unwrap();
    assert!(host.take_batch().events.is_empty());
}

pub(crate) fn many_questions() -> World {
    let (mut w, mut log) = in_review();
    for n in 1..=43 {
        let text = if n == 43 {
            "é".repeat(1001)
        } else {
            format!("Gate {n}?")
        };
        send(&mut w, &mut log, "author-1", ask("reviewer", &text));
    }
    send(&mut w, &mut log, "reviewer-1", answer(2, "East"));
    send(&mut w, &mut log, "reviewer-1", answer(43, "West"));
    w
}

fn peer_questions_page_by_number() {
    let mut w = many_questions();
    let id = watch_12();
    let before = w.objects();
    let row = serde_json::to_string(&w.issues[&id]).unwrap();
    w.issues
        .insert(id.clone(), serde_json::from_str(&row).unwrap());
    let again = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(again.issues[&id].peers, w.issues[&id].peers);
    let mut numbers = Vec::new();
    for (cursor, next) in [(None, Some(24)), (Some(24), Some(4)), (Some(4), None)] {
        let page = crate::text::questions(&again.issues[&id], cursor);
        assert_eq!(page, crate::text::questions(&w.issues[&id], cursor));
        assert_eq!(page.contains("Earlier questions:"), next.is_some());
        if let Some(n) = next {
            assert!(page.contains(&format!("temet-work questions watch#12 --before {n}")));
        }
        assert_eq!(page.contains("East"), cursor == Some(4));
        assert_eq!(page.contains(&"é".repeat(1001)), cursor.is_none());
        numbers.extend(
            page.lines()
                .filter_map(|l| l.strip_prefix("Question "))
                .map(|s| s.split_once(' ').unwrap().0.parse::<u32>().unwrap()),
        );
    }
    assert_eq!(numbers, (1..=43).rev().collect::<Vec<_>>());
    assert!(
        w.events(
            None,
            &Command::Questions {
                issue: id.clone(),
                before: Some(0)
            }
        )
        .is_err()
    );
    assert!(crate::objects::Changes::between(&before, &w.objects()).is_empty());
}
