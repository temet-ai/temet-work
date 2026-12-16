//! Messages between the agents of one issue (`temet-work tell`): who may
//! send one, how it reaches a running agent or the resumed session of an ended
//! one, and the wait of an agent whose question is not answered yet.

pub(crate) use temet_work_command::fixture::tell::{
    SESSION, ended, heard, in_review, started, started_on, state, told, working,
};

use crate::command::Commands as _;

pub(crate) use temet_work_model::fixture::tell::{agent, watch_12};

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, FolderId, GroupId, IssueId};
use crate::model::{AgentState, Role, Stage};
use crate::world::World;

fn issue_text(w: &World) -> String {
    crate::text::issue(w, &watch_12(), &Err("not read".into())).expect("watch#12")
}

#[test]
fn messages_wait_for_a_turn_or_resume_the_addressed_session() {
    a_reviewers_question_reaches_the_running_author_after_its_turn_and_is_listed();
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

#[test]
fn queued_messages_are_delivered_in_order_within_the_prompt_limit() {
    a_working_author_hears_its_messages_oldest_first_once_and_an_oversized_one_waits();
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
