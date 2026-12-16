//! Resuming the session of an agent whose program was lost: the next
//! agent of its role carries on that session when its id is known, it was lost
//! while its issue waited on it, and the new agent runs where it ran.

pub(crate) use crate::fixture::world_resume::{
    HOUR, SESSION, agent, author, ended, lost, next_author, planned, resumed, rota12,
};

use super::*;
use crate::ids::{FolderId, GroupId, MachineId};
use crate::model::Stage;
use crate::settings::{Scope, Value};

/// One minute, in milliseconds.
const MINUTE: u64 = 60 * 1000;

/// A world where author-1, with the session [`SESSION`], was lost an hour into
/// its work on ankh-morpork/watch#12.
fn lost_an_hour_in() -> World {
    let mut w = planned();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    w
}

#[test]
fn a_lost_author_is_resumed_from_the_last_session_that_ran_and_hears_its_fixes_first() {
    a_lost_author_with_a_session_id_is_resumed();
    a_resumed_author_lost_after_five_minutes_is_resumed_again();
    a_fresh_start_that_never_ran_leaves_the_lost_session_to_resume();
    an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt();
}

#[test]
fn an_author_starts_fresh_when_its_lost_session_cannot_be_carried_on() {
    type Case = (&'static str, fn() -> World);
    let cases: [Case; 7] = [
        ("a lost author with no session id", || {
            let mut w = planned();
            w.apply(&author("author-1", None, None));
            w.apply(&lost("author-1"));
            w
        }),
        ("an author that ended by itself", || {
            let mut w = planned();
            w.apply(&author("author-1", None, Some(SESSION)));
            w.apply(&ended("author-1"));
            w
        }),
        (
            "an author whose model changed since: the model chosen now is not the one it ran",
            || {
                let mut w = planned();
                w.apply(&author("author-1", Some("haiku"), Some(SESSION)));
                w.apply(&lost("author-1"));
                w
            },
        ),
        ("an agent moved by a person and never briefed", || {
            let mut w = lost_an_hour_in();
            let a = w.agents.get_mut(&agent("author-1")).expect("author-1");
            a.moved_from = Some(IssueId::new("ankh-morpork/watch", "9"));
            a.briefed = false;
            w
        }),
        ("a resumed author lost within five minutes", || {
            let mut w = lost_an_hour_in();
            w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
            w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
            w.apply_at(HOUR + 3 * MINUTE, &lost("author-2"));
            w
        }),
        ("a resume with no times known", || {
            let mut w = planned();
            w.apply(&author("author-1", None, Some(SESSION)));
            w.apply(&lost("author-1"));
            w.apply(&author("author-2", None, Some("f-2")));
            w.apply(&resumed("author-2", "author-1"));
            w.apply(&lost("author-2"));
            w
        }),
        ("a resume that never ran", || {
            let mut w = lost_an_hour_in();
            w.apply(&author("author-2", None, Some("f-2")));
            w.apply(&resumed("author-2", "author-1"));
            w.apply(&Event::AgentNotStarted {
                agent: agent("author-2"),
                why: format!("the resume of session {SESSION} ended at once; a fresh one starts"),
            });
            w
        }),
    ];
    use crate::launch::Fresh;
    let reasons = [
        Fresh::NoSession,
        Fresh::NotWaitedOn,
        Fresh::ModelChanged,
        Fresh::MovedUnbriefed,
        Fresh::LostSoonAfterResume,
        Fresh::UnknownDuration,
        Fresh::NotStarted,
    ];
    for ((case, world), why) in cases.into_iter().zip(reasons) {
        let launch = next_author(&world());
        assert_eq!(launch.resume, None, "{case}");
        assert_eq!(launch.fresh, Some(why), "{case}");
    }
}

#[test]
fn resumed_authors_count_toward_the_lost_limit_and_a_resume_survives_a_replay() {
    resumed_authors_count_toward_the_lost_limit();
}

#[test]
fn a_resumed_session_stays_on_the_lost_agents_account_or_the_daemons_own_sign_in() {
    a_resumed_session_keeps_the_lost_agents_account();
    a_resumed_session_on_the_daemons_own_sign_in_stays_on_it();
}

fn a_lost_author_with_a_session_id_is_resumed() {
    let w = lost_an_hour_in();
    let launch = next_author(&w);
    assert_eq!(launch.agent, agent("author-2"));
    assert_eq!(launch.machine, MachineId::new("pseudopolis"));
    let resume = launch.resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
    assert_eq!(resume.session_id, SESSION);
    assert!(
        resume.message.contains("author of ankh-morpork/watch#12")
            && resume.message.contains("author-1"),
        "{}",
        resume.message
    );
    assert!(
        launch.brief.task.contains("Mend the clock"),
        "the brief stays whole for a fresh start"
    );
}

fn an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt() {
    let mut w = lost_an_hour_in();
    let i = w.issues.get_mut(&rota12()).expect("ankh-morpork/watch#12");
    i.stage = Stage::Fixing { round: 1 };
    i.told = false;
    i.fix = vec!["The clock strikes thirteen".into()];
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("Fix these") && resume.message.contains("strikes thirteen"),
        "its session has not heard the fixes, so its first prompt is them: {}",
        resume.message
    );
    w.issues
        .get_mut(&rota12())
        .expect("ankh-morpork/watch#12")
        .told = true;
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("program was lost"),
        "it had heard them: {}",
        resume.message
    );
}

fn a_resumed_author_lost_after_five_minutes_is_resumed_again() {
    let mut w = lost_an_hour_in();
    w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
    w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
    w.apply_at(HOUR + 7 * MINUTE, &lost("author-2"));
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-2"));
    assert_eq!(resume.session_id, SESSION, "the same session, carried on");
}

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

pub fn resumed_authors_count_toward_the_lost_limit() {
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
        [
            "ankh-morpork/watch#12: the programs of 3 authors were lost before it moved on; no more are started"
        ]
    );
}

/// A lost author's session is in the folder of the account it started under,
/// so the author that carries it on starts under that account, not the first
/// listed one.
fn a_resumed_session_keeps_the_lost_agents_account() {
    use crate::model::AgentAccount;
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
    assert_eq!(
        w.account_of_start(&next_start()),
        Some(account("alpha", Some("home")))
    );
}

/// A lost agent that ran on the daemon's own sign-in carries on there, not
/// under the listed accounts.
fn a_resumed_session_on_the_daemons_own_sign_in_stays_on_it() {
    let mut w = with_two_accounts();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    let launch = next_author(&w);
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, None, "on the daemon's own sign-in");
    assert_eq!(
        w.account_of_start(&next_start()),
        Some(account("alpha", None))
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
