//! Several daemons on one store: each applies every event, writes the
//! rows of the streams it holds, and starts agents only for its own issues.

pub(crate) use crate::fixture::world_moves_claims::holding;

use super::*;

#[test]
fn two_daemons_give_out_distinct_ids_and_each_lets_go_only_of_its_own_agents() {
    two_daemons_never_give_out_one_id();
    a_daemon_lets_go_only_of_its_own_agents_on_an_issue_another_daemon_holds();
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
    let (a, b) = (
        crate::world::next_decision(&ankh),
        crate::world::next_decision(&lancre),
    );
    assert_ne!(a, b, "each daemon numbers its decisions in its own slot");
    assert_eq!(crate::world::next_decision(&World::default()), 1);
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
