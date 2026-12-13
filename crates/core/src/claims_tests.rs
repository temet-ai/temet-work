//! Several daemons on one store: each applies every event, writes the
//! rows of the streams it holds, and starts agents only for its own issues.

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

fn holding(daemon: &str, issues: &[IssueId], others: &[(IssueId, &str)]) -> Claims {
    Claims {
        daemon: daemon.into(),
        issues: issues.iter().cloned().collect(),
        others: others
            .iter()
            .map(|(i, d)| (Stream::Issue(i.clone()), d.to_string()))
            .collect(),
        ..Claims::default()
    }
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
}

#[test]
fn two_daemons_give_out_distinct_ids_and_each_lets_go_only_of_its_own_agents() {
    two_daemons_never_give_out_one_id();
    a_daemon_lets_go_only_of_its_own_agents_on_an_issue_another_daemon_holds();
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
    assert!(follower.world().live_result(&e.id).is_err());
    assert!(follower.flush(5).unwrap().jobs.is_empty());
    follower.set_claims(Some(Claims {
        projects: [e.window.project.clone()].into(),
        ..Default::default()
    }));
    assert_eq!(follower.world().live_result(&e.id), Ok(&e));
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

fn two_daemons_never_give_out_one_id() {
    let ankh = World {
        claims: Some(holding("ankh", &[], &[])),
        ..World::default()
    };
    let lancre = World {
        claims: Some(holding("lancre", &[], &[])),
        ..World::default()
    };
    assert_eq!(ankh.agent_id(Role::Author, 3), agent("author-ankh-3"));
    assert_ne!(
        ankh.agent_id(Role::Author, 3),
        lancre.agent_id(Role::Author, 3)
    );
    assert_eq!(
        World::default().agent_id(Role::Author, 3),
        agent("author-3")
    );
    let (a, b) = (ankh.next_decision(), lancre.next_decision());
    assert_ne!(a, b, "each daemon numbers its decisions in its own slot");
    assert_eq!(World::default().next_decision(), 1);
}

/// A daemon stops the agents it started on an issue another daemon now
/// holds, and none of the other daemon's, none that ended and none on an
/// issue it holds. A pause keeps its claims, so it stops nothing.
fn a_daemon_lets_go_only_of_its_own_agents_on_an_issue_another_daemon_holds() {
    let mut l = working(&["w1", "w2"]);
    l.apply_all([
        started("author-ankh-4", Role::Author, twelve(), None),
        started("reviewer-ankh-5", Role::Reviewer, twelve(), None),
        started("author-lancre-1", Role::Author, twelve(), None),
        started("refiner-ankh-6", Role::Refiner, watch("13"), None),
        ended("reviewer-ankh-5"),
    ]);
    let mut w = l.w;
    let mut paused = holding("ankh", &[twelve(), watch("13")], &[]);
    paused.paused = Some("no renewal for 20 s".into());
    w.claims = Some(paused);
    assert_eq!(w.let_go(), [], "a pause keeps the claims");
    w.claims = Some(holding("ankh", &[watch("13")], &[(twelve(), "lancre")]));
    assert_eq!(w.let_go(), [stop("author-ankh-4")]);
    w.claims = None;
    assert_eq!(w.let_go(), [], "a lone daemon holds every issue");
}
