//! Several daemons on one store: each applies every event, writes the
//! rows of the streams it holds, and starts agents only for its own issues.

pub(crate) use temet_work_command::fixture::world_moves_claims::holding;

use super::*;
use crate::claims::Claims;
use crate::host::Host;
use crate::objects::ObjectKey;
use crate::stream::Stream;

const NOW: u64 = 1_700_000_000_000;

/// watch#12 and watch#13 each waiting for an agent: author-1 on watch#12 and
/// refiner-2 on watch#13 have ended.
fn both_waiting() -> World {
    let mut l = working(&["w1", "w2"]);
    l.apply_all([ended("author-1"), ended("refiner-2")]);
    l.w
}

fn host(world: World, claims: Option<Claims>) -> Host {
    let mut h = Host::new(world, Vec::new());
    h.set_claims(claims);
    h
}

/// The issues `host` asked to start an agent on: with no part to do it,
/// each start is listed as a problem.
fn starts(host: &Host) -> Vec<String> {
    host.problems()
        .keys()
        .filter(|k| k.starts_with("start a"))
        .cloned()
        .collect()
}

#[test]
fn a_daemon_starts_agents_only_for_its_own_issues_and_none_while_paused() {
    two_daemons_each_start_agents_only_for_their_own_issues();
    a_paused_daemon_or_project_starts_nothing();
    crate::schedule::tests::schedules_move_with_the_claim();
}

#[test]
fn a_daemon_writes_only_its_own_issues_rows_and_a_stream_it_gains_whole() {
    an_event_on_another_daemons_issue_is_left_to_it_but_its_projects_sync_is_not();
    a_followed_event_brings_both_worlds_to_the_same_objects();
    a_stream_gained_is_written_whole_in_the_next_batch();
    a_daemon_records_the_model_rule_once_while_it_decides_the_global_stream();
}

fn two_daemons_each_start_agents_only_for_their_own_issues() {
    let mut ankh = host(
        both_waiting(),
        Some(holding("ankh", &[twelve()], &[(watch("13"), "lancre")])),
    );
    let mut lancre = host(
        both_waiting(),
        Some(holding("lancre", &[watch("13")], &[(twelve(), "ankh")])),
    );
    ankh.recover(NOW).unwrap();
    lancre.recover(NOW).unwrap();
    assert_eq!(starts(&ankh), ["start a author on watch#12"]);
    assert_eq!(starts(&lancre), ["start a refiner on watch#13"]);

    let mut alone = host(both_waiting(), None);
    alone.recover(NOW).unwrap();
    assert_eq!(
        starts(&alone)
            .iter()
            .filter(|s| s.contains(" on watch#"))
            .count(),
        2,
        "a lone daemon starts both: {:?}",
        starts(&alone)
    );
}

fn a_paused_daemon_or_project_starts_nothing() {
    let mut paused = holding("ankh", &[twelve(), watch("13")], &[]);
    paused.paused = Some("no renewal for 20 s".into());
    let mut h = host(both_waiting(), Some(paused));
    h.recover(NOW).unwrap();
    assert_eq!(starts(&h), Vec::<String>::new());

    let mut project = holding("ankh", &[twelve(), watch("13")], &[]);
    project.paused_projects.insert(
        pid("watch"),
        "an event of a kind this build cannot read".into(),
    );
    let mut h = host(both_waiting(), Some(project));
    h.recover(NOW).unwrap();
    assert_eq!(starts(&h), Vec::<String>::new());
}

fn an_event_on_another_daemons_issue_is_left_to_it_but_its_projects_sync_is_not() {
    let mut claims = holding("ankh", &[], &[(watch("13"), "lancre")]);
    claims.projects.insert(pid("watch"));
    let mut h = host(both_waiting(), Some(claims));
    h.handle(
        NOW,
        started("author-ankh-9", Role::Author, watch("13"), Some("w1")),
    )
    .unwrap();
    assert!(h.logged().is_empty(), "lancre writes watch#13");
    h.handle(NOW, synced(watch("13"), 9)).unwrap();
    h.handle(NOW, synced(watch("14"), 9)).unwrap();
    assert_eq!(h.logged().len(), 2);
}

fn a_followed_event_brings_both_worlds_to_the_same_objects() {
    let (active, e) = crate::schedule::tests::matched_execution();
    let mut follower = Host::new(active, Vec::new());
    follower.set_claims(Some(Claims::default()));
    assert!(crate::schedule_run::live_result(follower.world(), &e.id).is_err());
    assert!(follower.flush(5).unwrap().jobs.is_empty());
    follower.set_claims(Some(Claims {
        projects: [e.window.project.clone()].into(),
        ..Default::default()
    }));
    assert_eq!(
        crate::schedule_run::live_result(follower.world(), &e.id),
        Ok(&e)
    );
    assert_eq!(
        follower.world().stream(&e.event()),
        Stream::Project(e.window.project.clone())
    );
    let mut ankh_claims = holding("ankh", &[twelve()], &[(watch("13"), "lancre")]);
    ankh_claims.global = true;
    ankh_claims.projects.insert(pid("watch"));
    let mut ankh = host(both_waiting(), Some(ankh_claims));
    let mut lancre = host(
        both_waiting(),
        Some(holding("lancre", &[watch("13")], &[(twelve(), "ankh")])),
    );
    ankh.take_batch();
    lancre.take_batch();

    let event = started("author-ankh-2", Role::Author, twelve(), Some("w1"));
    ankh.handle(NOW, event.clone()).unwrap();
    lancre.follow(NOW, &event).unwrap();
    assert_eq!(ankh.world().objects(), lancre.world().objects());

    let ours = ankh.take_batch();
    assert!(
        ours.changes
            .put
            .contains_key(&ObjectKey::Agent(agent("author-ankh-2")))
    );
    assert!(ours.owners.contains(&Stream::Issue(twelve())));
    let theirs = lancre.take_batch();
    assert!(theirs.events.is_empty());
    assert!(
        theirs.changes.is_empty(),
        "lancre writes no row of watch#12: {:?}",
        theirs.changes
    );
}

fn a_stream_gained_is_written_whole_in_the_next_batch() {
    let mut h = host(
        both_waiting(),
        Some(holding("lancre", &[watch("13")], &[(twelve(), "ankh")])),
    );
    h.take_batch();
    h.set_claims(Some(holding("lancre", &[watch("13"), twelve()], &[])));
    let batch = h.take_batch();
    assert!(batch.changes.put.contains_key(&ObjectKey::Issue(twelve())));
    assert!(batch.changes.put.contains_key(&ObjectKey::Plan(twelve())));
    assert!(
        !batch
            .changes
            .put
            .contains_key(&ObjectKey::Issue(watch("13")))
    );
}

fn a_daemon_records_the_model_rule_once_while_it_decides_the_global_stream() {
    let claims = |global| {
        Some(crate::Claims {
            daemon: "vimes".into(),
            global,
            ..Default::default()
        })
    };
    let recorded = |host: &crate::Host| {
        host.logged()
            .iter()
            .filter(|(_, e)| matches!(e, Event::StageModelsKept))
            .count()
    };
    let mut host = crate::Host::new(World::default(), Vec::new());
    host.set_claims(claims(false));
    host.keep_stage_models(1).expect("a start");
    host.recover(2).expect("a round");
    assert_eq!(recorded(&host), 0, "another daemon decides the stream");
    host.set_claims(claims(true));
    host.recover(3).expect("a round");
    host.recover(4).expect("a round");
    assert_eq!(recorded(&host), 1, "it took the stream over");
    host.reload(World::default());
    host.recover(5).expect("a round");
    host.recover(6).expect("a round");
    assert_eq!(recorded(&host), 1, "the commit that held it failed");
}

#[test]
fn scheduled_issue_creation_survives_pruning_and_handover() {
    use crate::schedule::tests::own::{Desk, Lose};
    use crate::schedule::{Change, ResultOfRun};
    use crate::schedule_issue::SETTLE_MS;
    use crate::schedule_report::SKEW_MS;
    let watch = ProjectId::new("watch");
    let rota = "[[schedule]]\nname='rota'\nevery='hour'\nkeep=1\nissue={title='Relieve the watch'}";
    let desk = Desk::default();
    let claims = |daemon: &str, holds: bool| Claims {
        daemon: daemon.into(),
        projects: holds.then(|| watch.clone()).into_iter().collect(),
        others: (!holds)
            .then(|| (Stream::Project(watch.clone()), "vimes".to_owned()))
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let open = |world: World, daemon: &str, holds| {
        let mut h = Host::new(world, vec![Box::new(desk.clone())]);
        h.set_claims(Some(claims(daemon, holds)));
        h
    };
    let reload = |h: &Host| World::from_loaded(h.world().objects(), BTreeMap::new());
    let creates = || desk.look(|b| b.drafts.len());
    let newest = |h: &Host| h.world().schedule_runs.values().next_back().cloned();
    let guard = |h: &Host| {
        let kept = &h.world().schedule_queues[&watch].opened["rota"];
        assert_eq!(kept.len(), 1);
        kept["fake ankh-morpork/watch"].clone()
    };
    const HOUR: u64 = 3_600_000;

    let mut vimes = open(crate::schedule::tests::world(rota), "vimes", true);
    vimes.flush(1).unwrap();
    desk.look(|b| b.lose = Some(Lose::Made));
    vimes.flush(HOUR).unwrap();
    assert_eq!(creates(), 1);
    let lost = newest(&vimes).unwrap();
    assert!(
        matches!(&lost.result, Some(ResultOfRun::Failed(why)) if why.text().contains("lost")),
        "{lost:?}"
    );
    let sent = guard(&vimes).sent.expect("the create is kept");
    assert_eq!((sent.run.as_str(), sent.at_ms), (lost.id.as_str(), HOUR));

    let mut carrot = open(reload(&vimes), "carrot", false);
    carrot.flush(2 * HOUR).unwrap();
    assert_eq!(desk.look(|b| b.looks), 0, "a follower asks nothing");
    carrot.set_claims(Some(claims("carrot", true)));
    carrot.flush(2 * HOUR + 1).unwrap();
    assert_eq!(desk.look(|b| b.since), Some(HOUR - SKEW_MS));
    let found = newest(&carrot).unwrap();
    assert!(
        matches!(&found.result, Some(ResultOfRun::Skipped(why)) if why.text().contains("watch#1,")),
        "{found:?}"
    );
    assert_eq!(guard(&carrot).last.as_deref(), Some("1"));
    assert!(guard(&carrot).sent.is_none());
    for hour in 3..6 {
        carrot.flush(hour * HOUR).unwrap();
    }
    assert_eq!(
        carrot.world().schedule_runs.len(),
        1,
        "older runs are pruned"
    );
    assert_eq!((creates(), desk.look(|b| b.looks)), (1, 4));

    carrot
        .handle(6 * HOUR - 2, crate::schedule::tests::flow(""))
        .unwrap();
    carrot.flush(6 * HOUR - 2).unwrap();
    let mut angua = open(reload(&carrot), "angua", true);
    assert_eq!(guard(&angua).last.as_deref(), Some("1"));
    let renamed = rota.replace("the watch", "the night watch");
    angua
        .handle(6 * HOUR - 1, crate::schedule::tests::flow(&renamed))
        .unwrap();
    angua.flush(6 * HOUR - 1).unwrap();
    angua.flush(6 * HOUR).unwrap();
    assert_eq!(creates(), 1, "an edited schedule keeps the guard");

    desk.look(|b| {
        b.open.clear();
        b.lose = Some(Lose::Unmade);
    });
    angua.flush(7 * HOUR).unwrap();
    assert_eq!(creates(), 2);
    let unsure = guard(&angua);
    assert!(unsure.last.as_deref() == Some("1") && unsure.sent.is_some());
    let ask = |h: &mut Host, at| {
        let person = change(&watch, "rota", Change::Asked);
        h.handle(at, person).unwrap();
        h.flush(at).unwrap();
        newest(h).unwrap().result.unwrap()
    };
    let early = ask(&mut angua, 7 * HOUR + SETTLE_MS - 1);
    assert!(matches!(&early, ResultOfRun::Failed(why) if why.text().contains("ten minutes")));
    assert_eq!(creates(), 2);
    let sure = ask(&mut angua, 7 * HOUR + SETTLE_MS);
    assert_eq!(sure, ResultOfRun::Passed);
    assert_eq!(creates(), 3);
    assert_eq!(guard(&angua).last.as_deref(), Some("3"));

    desk.look(|b| {
        b.open.clear();
        b.lose = Some(Lose::Refused);
    });
    let refused = ask(&mut angua, 7 * HOUR + SETTLE_MS + 1);
    assert!(matches!(&refused, ResultOfRun::Failed(why) if why.text().contains("no such label")));
    assert!(guard(&angua).sent.is_none(), "nothing was made");
    assert_eq!(creates(), 3);
    assert_eq!(desk.look(|b| b.starts), 0);
}

fn change(project: &ProjectId, name: &str, change: crate::schedule::Change) -> Event {
    Event::ScheduleChanged {
        project: project.clone(),
        name: name.into(),
        change: Box::new(change),
    }
}
