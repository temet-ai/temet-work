//! Readers run in the daemon's readers' folder: a refiner, reviewer, arbiter or
//! investigator starts while an author holds every work folder of its project,
//! and its launch names the readers' folder, never the author's.

pub(crate) use temet_work_world::fixture::world_readers::{
    author_1_holds_the_only_folder, in_readers_folder, reader, readers_of_watch,
};

use super::*;
use crate::settings::{Scope, Value};

#[test]
fn every_reader_role_starts_while_author_1_holds_the_only_work_folder() {
    let mut w = author_1_holds_the_only_folder();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    let effects = w.apply(&passed_12());
    assert!(
        effects.contains(&Effect::StartReview {
            issue: watch_12(),
            round: 1,
        }),
        "{effects:?}"
    );
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.agent, AgentId::new("reviewer-1"));
    in_readers_folder(&launch);
    assert_eq!(w.machine_waits(), vec![]);

    let mut w = author_1_holds_the_only_folder();
    let watch_13 = IssueId::new("watch", "13");
    let effects = w.apply(&Event::IssueSynced {
        labels: None,
        issue: watch_13.clone(),
        title: "A rota for the day shift".into(),
        milestone: None,
        depends_on: vec![],
        order: 2,
        from_outside: false,
        closed: false,
    });
    assert_eq!(
        effects,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: watch_13.clone(),
            folder: None,
        }]
    );
    let launch = reader(&w, Role::Refiner, &watch_13);
    assert_eq!(launch.agent, AgentId::new("refiner-1"));
    in_readers_folder(&launch);

    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(watch_12()),
        role: None,
        key: "review_rounds".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&passed_12());
    w.apply(&on_watch_12(started("reviewer-1", Role::Reviewer, "12")));
    let effects = w.apply(&block_12(1));
    assert!(
        effects.contains(&Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Arbiter,
            issue: watch_12(),
            folder: None,
        }),
        "{effects:?}"
    );
    let launch = reader(&w, Role::Arbiter, &watch_12());
    assert_eq!(launch.agent, AgentId::new("arbiter-1"));
    in_readers_folder(&launch);

    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 0,
    });
    let launch = w
        .launch_investigator(&GroupId::new("watch"))
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new("investigator-1"));
    in_readers_folder(&launch);
}

#[test]
fn a_reader_runs_in_its_machines_readers_folder_or_none_and_an_agents_folder_is_its_work_folder_first()
 {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(watch_12()),
        role: Some(Role::Reviewer),
        key: "machine".into(),
        value: Value::Text("uberwald".into()),
        by: "person".into(),
    });
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    let effects = w.apply(&passed_12());
    assert!(
        effects.contains(&Effect::StartReview {
            issue: watch_12(),
            round: 1,
        }),
        "no folder of watch is on uberwald, and it starts all the same: {effects:?}"
    );
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.machine, MachineId::new("uberwald"));
    assert_eq!(launch.brief.folder, readers_of_watch());
    assert_eq!(w.machine_waits(), vec![]);

    let w = watch_12_working();
    assert_eq!(w.readers, None);
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.brief.folder, None);

    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-2"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(watch_12()),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new("w1")),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    w.apply(&on_watch_12(started("reviewer-1", Role::Reviewer, "12")));
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 0,
    });
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("investigator-1"),
        group: GroupId::new("watch"),
        role: Role::Investigator,
        issue: None,
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let folder_of = |agent: &str| w.folder_of(&w.agents[&AgentId::new(agent)]);
    assert_eq!(folder_of("author-2"), Some("/srv/watch/w1".into()));
    assert_eq!(folder_of("reviewer-1"), readers_of_watch());
    assert_eq!(folder_of("investigator-1"), readers_of_watch());
}
