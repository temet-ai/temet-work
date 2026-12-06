//! Resuming the session of an agent whose program was lost (#221): the next
//! agent of its role carries on that session when its id is known, it was lost
//! while its issue waited on it, and the new agent runs where it ran.

use super::*;
use crate::ids::{FolderId, GroupId, MachineId, MilestoneId, ProjectId};
use crate::model::{Plan, Stage};
use crate::settings::{Scope, Value};

const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// One hour, in milliseconds.
const HOUR: u64 = 60 * 60 * 1000;

/// One minute, in milliseconds.
const MINUTE: u64 = 60 * 1000;

fn rota12() -> IssueId {
    IssueId::new("rota", "12")
}

fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

/// A world where rota#12 has a plan and a work folder, `w1` on the machine
/// `pseudopolis`, so its author starts there.
fn planned() -> World {
    let (w, _) = World::replay(&[
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("rota")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Hogswatch")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("rota"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/rota/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            issue: rota12(),
            title: "Mend the clock in the Watch House".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        },
        Event::PlanWritten {
            issue: rota12(),
            plan: Plan::default(),
        },
    ]);
    w
}

/// The start of `id`, an author of rota#12 in `w1`, with `model` and the
/// session `session`.
fn author(id: &str, model: Option<&str>, session: Option<&str>) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(rota12()),
        machine: MachineId::new("pseudopolis"),
        folder: Some(FolderId::new("w1")),
        secret_digest: None,
        runtime: Some("alpha".into()),
        model: model.map(String::from),
        session_id: session.map(String::from),
    }
}

fn lost(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: crate::model::AgentState::Ended,
        lost: true,
    }
}

fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: crate::model::AgentState::Ended,
        lost: false,
    }
}

fn resumed(id: &str, from: &str) -> Event {
    Event::SessionResumed {
        agent: agent(id),
        from: agent(from),
        session_id: SESSION.into(),
    }
}

/// The launch of the next author of rota#12, in `w1`.
fn next_author(w: &World) -> crate::launch::Launch {
    assert_eq!(
        w.missing().start,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: rota12(),
            folder: Some(FolderId::new("w1")),
        }]
    );
    w.launch(
        &GroupId::new("watch"),
        Role::Author,
        &rota12(),
        Some(&FolderId::new("w1")),
    )
    .expect("a launch")
}

/// A world where author-1, with the session [`SESSION`], was lost an hour into
/// its work on rota#12.
fn lost_an_hour_in() -> World {
    let mut w = planned();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    w
}

#[test]
fn a_lost_author_with_a_session_id_is_resumed() {
    let w = lost_an_hour_in();
    let launch = next_author(&w);
    assert_eq!(launch.agent, agent("author-2"));
    assert_eq!(launch.machine, MachineId::new("pseudopolis"));
    let resume = launch.resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
    assert_eq!(resume.session_id, SESSION);
    assert!(
        resume.message.contains("author of rota#12") && resume.message.contains("author-1"),
        "{}",
        resume.message
    );
    assert!(
        launch.brief.task.contains("Mend the clock"),
        "the brief stays whole for a fresh start"
    );
}

#[test]
fn a_lost_author_with_no_session_id_starts_fresh() {
    let mut w = planned();
    w.apply(&author("author-1", None, None));
    w.apply(&lost("author-1"));
    assert_eq!(next_author(&w).resume, None);
}

#[test]
fn an_author_that_ended_by_itself_starts_fresh() {
    let mut w = planned();
    w.apply(&author("author-1", None, Some(SESSION)));
    w.apply(&ended("author-1"));
    assert_eq!(next_author(&w).resume, None);
}

#[test]
fn an_author_whose_model_changed_since_starts_fresh() {
    let mut w = planned();
    w.apply(&author("author-1", Some("haiku"), Some(SESSION)));
    w.apply(&lost("author-1"));
    assert_eq!(
        next_author(&w).resume,
        None,
        "the model chosen now is not the one it ran"
    );
}

#[test]
fn an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt() {
    let mut w = lost_an_hour_in();
    let i = w.issues.get_mut(&rota12()).expect("rota#12");
    i.stage = Stage::Fixing { round: 1 };
    i.told = false;
    i.fix = vec!["The clock strikes thirteen".into()];
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("Fix these") && resume.message.contains("strikes thirteen"),
        "its session has not heard the fixes, so its first prompt is them: {}",
        resume.message
    );
    w.issues.get_mut(&rota12()).expect("rota#12").told = true;
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("program was lost"),
        "it had heard them: {}",
        resume.message
    );
}

#[test]
fn an_agent_moved_by_a_person_and_never_briefed_starts_fresh() {
    let mut w = lost_an_hour_in();
    let a = w.agents.get_mut(&agent("author-1")).expect("author-1");
    a.moved_from = Some(IssueId::new("rota", "9"));
    a.briefed = false;
    assert_eq!(next_author(&w).resume, None);
}

#[test]
fn a_resumed_author_lost_within_five_minutes_starts_fresh() {
    let mut w = lost_an_hour_in();
    w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
    w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
    w.apply_at(HOUR + 3 * MINUTE, &lost("author-2"));
    assert_eq!(next_author(&w).resume, None);
}

#[test]
fn a_resumed_author_lost_after_five_minutes_is_resumed_again() {
    let mut w = lost_an_hour_in();
    w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
    w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
    w.apply_at(HOUR + 7 * MINUTE, &lost("author-2"));
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-2"));
    assert_eq!(resume.session_id, SESSION, "the same session, carried on");
}

#[test]
fn a_resume_with_no_times_known_starts_fresh() {
    let mut w = planned();
    w.apply(&author("author-1", None, Some(SESSION)));
    w.apply(&lost("author-1"));
    w.apply(&author("author-2", None, Some("f-2")));
    w.apply(&resumed("author-2", "author-1"));
    w.apply(&lost("author-2"));
    assert_eq!(next_author(&w).resume, None);
}

#[test]
fn a_resume_that_never_ran_is_followed_by_a_fresh_start() {
    let mut w = lost_an_hour_in();
    w.apply(&author("author-2", None, Some("f-2")));
    w.apply(&resumed("author-2", "author-1"));
    w.apply(&Event::AgentNotStarted {
        agent: agent("author-2"),
        why: format!("the resume of session {SESSION} ended at once; a fresh one starts"),
    });
    assert_eq!(next_author(&w).resume, None);
}

#[test]
fn a_fresh_start_that_never_ran_leaves_the_lost_session_to_resume() {
    let mut w = lost_an_hour_in();
    w.apply(&author("author-2", None, Some("f-2")));
    w.apply(&Event::AgentNotStarted {
        agent: agent("author-2"),
        why: "the runner could not be reached".into(),
    });
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
}

#[test]
fn resumed_authors_count_toward_the_lost_limit() {
    let mut w = planned();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(rota12()),
        role: Some(Role::Author),
        key: "starts".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    for n in 2_u64..=3 {
        let id = format!("author-{n}");
        let from = format!("author-{}", n - 1);
        assert!(next_author(&w).resume.is_some(), "{id} resumes");
        let at = n * HOUR;
        w.apply_at(at, &author(&id, None, Some("fresh")));
        w.apply_at(at, &resumed(&id, &from));
        w.apply_at(at + HOUR, &lost(&id));
    }
    let missing = w.missing();
    assert_eq!(missing.start, vec![]);
    assert_eq!(
        missing.given_up,
        ["rota#12: the programs of 3 authors were lost before it moved on; no more are started"]
    );
}

#[test]
fn a_resume_and_a_found_session_id_survive_a_replay() {
    let events = [
        author("author-1", None, Some(SESSION)),
        lost("author-1"),
        author("author-2", None, Some("f-2")),
        resumed("author-2", "author-1"),
        author("author-3", None, None),
        Event::SessionFound {
            agent: agent("author-3"),
            session_id: "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55".into(),
        },
        Event::SessionFound {
            agent: agent("author-3"),
            session_id: "0000-later".into(),
        },
    ];
    let mut w = planned();
    for e in &events {
        w.apply(e);
    }
    let text: Vec<String> = events
        .iter()
        .map(|e| serde_json::to_string(e).expect("written"))
        .collect();
    let mut again = planned();
    for line in &text {
        again.apply(&serde_json::from_str::<Event>(line).expect("read"));
    }
    assert_eq!(again.agents, w.agents);
    let a2 = &again.agents[&agent("author-2")];
    assert_eq!(a2.resumed_from, Some(agent("author-1")));
    assert_eq!(a2.session_id.as_deref(), Some(SESSION));
    assert_eq!(
        crate::text::placed(a2),
        " on rota#12, resumed from author-1"
    );
    assert_eq!(
        again.agents[&agent("author-3")].session_id.as_deref(),
        Some("019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55"),
        "the first id found stays"
    );
}

/// A lost author's session is in the folder of the account it started under,
/// so the author that carries it on starts under that account, even while
/// that account is limited and another listed one is free.
#[test]
fn a_resumed_session_keeps_the_lost_agents_account_even_when_it_is_limited() {
    use crate::model::{Account, AgentAccount, Limit};
    let mut w = planned();
    for (name, folder) in [
        ("work", "/home/vimes/.alpha-work"),
        ("home", "/home/vimes/.alpha-home"),
    ] {
        w.apply_at(
            0,
            &Event::AccountSet {
                account: name.into(),
                runtime: "alpha".into(),
                machine: MachineId::new("pseudopolis"),
                folder: folder.into(),
            },
        );
    }
    w.apply_at(
        0,
        &Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: "account".into(),
            value: Value::Text("work, home".into()),
            by: "person".into(),
        },
    );
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    let home = AgentAccount {
        name: "home".into(),
        folder: "/home/vimes/.alpha-home".into(),
    };
    w.apply_at(
        0,
        &Event::AgentAccount {
            agent: agent("author-1"),
            account: home.clone(),
        },
    );
    w.limits.insert(
        Account {
            runtime: "alpha".into(),
            machine: MachineId::new("pseudopolis"),
            name: Some("home".into()),
        },
        Limit {
            resets_ms: 3 * HOUR,
            opens_ms: 3 * HOUR + MINUTE,
        },
    );
    w.apply_at(HOUR, &lost("author-1"));
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &rota12(),
            Some(&FolderId::new("w1")),
        )
        .expect("a launch");
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, Some(home));
    let start = next_start();
    assert!(
        w.waits_for_limit(&start),
        "the start waits for home, the account it would start under"
    );
    w.limits.clear();
    w.limits.insert(account("alpha", Some("work")), limit());
    assert!(
        !w.waits_for_limit(&start),
        "work's limit does not hold back a start under home"
    );
}

/// A lost agent that ran on the daemon's own sign-in carries on there, so it
/// is not held back while every listed account is limited.
#[test]
fn a_resumed_session_on_the_daemons_own_sign_in_does_not_wait_for_the_listed_accounts() {
    let mut w = with_two_accounts();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.limits.insert(account("alpha", Some("work")), limit());
    w.limits.insert(account("alpha", Some("home")), limit());
    w.apply_at(HOUR, &lost("author-1"));
    assert!(!w.waits_for_limit(&next_start()));
    let launch = next_author(&w);
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, None, "on the daemon's own sign-in");
    w.limits.insert(account("alpha", None), limit());
    assert!(
        w.waits_for_limit(&next_start()),
        "it waits once its own sign-in is limited"
    );
}

fn next_start() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: rota12(),
        folder: Some(FolderId::new("w1")),
    }
}

fn account(runtime: &str, name: Option<&str>) -> crate::model::Account {
    crate::model::Account {
        runtime: runtime.into(),
        machine: MachineId::new("pseudopolis"),
        name: name.map(String::from),
    }
}

fn limit() -> crate::model::Limit {
    crate::model::Limit {
        resets_ms: 3 * HOUR,
        opens_ms: 3 * HOUR + MINUTE,
    }
}

/// [`planned`], with accounts `work` and `home` of runtime alpha listed in
/// that order.
fn with_two_accounts() -> World {
    let mut w = planned();
    for (name, folder) in [
        ("work", "/home/vimes/.alpha-work"),
        ("home", "/home/vimes/.alpha-home"),
    ] {
        w.apply_at(
            0,
            &Event::AccountSet {
                account: name.into(),
                runtime: "alpha".into(),
                machine: MachineId::new("pseudopolis"),
                folder: folder.into(),
            },
        );
    }
    w.apply_at(
        0,
        &Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: "account".into(),
            value: Value::Text("work, home".into()),
            by: "person".into(),
        },
    );
    w
}
