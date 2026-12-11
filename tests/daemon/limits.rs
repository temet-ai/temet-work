//! An agent whose turn ends on a usage limit, through the daemon on the fake runner:
//! the account pauses, one recovery is sent after an increasing wait, and a
//! restarted daemon retains the pause and admitted recovery session.

use runner::{Runner, TerminalId};
use temet_work_core::Event;
use temet_work_core::ids::AgentId;

use super::*;

/// The line the fake's refiner ends its turn on at 16:40.
const LIMIT: &str = "You've hit your 5-hour limit · resets 5:40pm";

/// `hh:mm:ss` in UTC on the test's day, in milliseconds since 1970.
fn nov27(hh: i8, mm: i8, ss: i8) -> u64 {
    let ms = jiff::tz::TimeZone::UTC
        .to_zoned_datetime(jiff::civil::date(2026, 11, 27).at(hh, mm, ss, 0))
        .expect("a time")
        .timestamp()
        .as_millisecond();
    u64::try_from(ms).expect("after 1970")
}

const MINUTE: u64 = 60_000;

/// [`CONFIG`] with the group refining two issues at once.
fn config() -> String {
    format!("{CONFIG}refining_at_once = 2\n")
}

/// A host on `world` whose runner runs `fake`, with `tracker` as its tracker.
fn limited_host(world: World, tracker: &Titled, fake: &FakeRunner) -> Host {
    host_running(
        world,
        fake_runtimes(),
        &config(),
        None,
        Box::new(tracker.clone()),
        runner::Runners::default().zone(jiff::tz::TimeZone::UTC),
        fake.clone(),
    )
    .0
}

/// The agents `events` start on the fake runtime, by id.
fn fake_starts(events: &[(u64, Event)]) -> Vec<String> {
    events
        .iter()
        .filter_map(|(_, e)| match e {
            Event::AgentStarted {
                agent,
                runtime: Some(r),
                ..
            } if r == "fake" => Some(agent.0.clone()),
            _ => None,
        })
        .collect()
}

/// When the daemon sent `continue` to `agent`, in the order it did.
fn continued(host: &Host, agent: &AgentId) -> Vec<u64> {
    host.logged()
        .iter()
        .filter_map(|(at, e)| match e {
            Event::Continued { agent: a, .. } if a == agent => Some(*at),
            _ => None,
        })
        .collect()
}

/// ankh#1's refiner hits the limit at 16:40, and each turn it is continued into
/// ends on the limit again: the host, the tracker and the fake runner.
fn limited_at_16_40() -> (Host, Titled, FakeRunner) {
    let tracker = Titled::default();
    tracker
        .fake
        .lock()
        .expect("fake")
        .issues
        .push(tracked("city/ankh", "1", 1));
    let fake = fake_runner();
    let mut host = limited_host(world(), &tracker, &fake);
    host.advance(nov27(16, 30, 0)).expect("advance");
    assert_eq!(fake_starts(host.logged()), ["refiner-1", "investigator-1"]);
    let t1 = TerminalId("t1".into());
    fake.clone().end_in_error(&t1, LIMIT);
    fake.clone().keep_failing(&t1);
    host.advance(nov27(16, 40, 0)).expect("advance");
    assert!(
        host.world().agents[&AgentId::new("refiner-1")]
            .state
            .on_limit()
    );
    (host, tracker, fake)
}

/// Advances `host` to `due`, the time `continue` is due, and on until the turn it
/// started has ended on the limit again: the time of that error.
fn continue_at(host: &mut Host, due: u64) -> u64 {
    let refiner = AgentId::new("refiner-1");
    let before = continued(host, &refiner).len();
    host.advance(due - 1_000).expect("advance");
    assert_eq!(continued(host, &refiner).len(), before, "not before {due}");
    host.advance(due).expect("advance");
    assert_eq!(continued(host, &refiner).len(), before + 1, "at {due}");
    host.advance(due + 30_000).expect("advance");
    host.advance(due + MINUTE).expect("advance");
    assert!(host.world().agents[&refiner].state.on_limit());
    due + MINUTE
}

pub(super) fn a_limit_pauses_other_starts_until_the_single_recovery_turn_succeeds() {
    let (mut host, tracker, fake) = limited_at_16_40();
    tracker
        .fake
        .lock()
        .expect("fake")
        .issues
        .push(tracked("city/ankh", "2", 2));
    host.advance(nov27(16, 45, 0)).expect("advance");
    assert_eq!(
        fake_starts(host.logged()),
        ["refiner-1", "investigator-1"],
        "the same account starts nothing while limited"
    );
    let text = temet_work_core::text::text(host.world(), host.problems());
    assert!(!text.contains("Accounts"), "{text}");
    assert!(text.contains("quota fake account default"), "{text}");
    host.advance(nov27(16, 55, 0)).expect("one recovery turn");
    assert_eq!(
        continued(&host, &AgentId::new("refiner-1")),
        [nov27(16, 55, 0)]
    );
    assert_eq!(fake_starts(host.logged()), ["refiner-1", "investigator-1"]);
    fake.clone().unblock(&TerminalId("t1".into()));
    host.advance(nov27(16, 55, 1)).expect("successful turn");
    host.advance(nov27(16, 55, 2)).expect("next issue");
    assert!(host.world().quotas.is_empty());
    assert!(fake_starts(host.logged()).contains(&"refiner-2".to_string()));
}

pub(super) fn a_limited_agent_is_continued_after_15_30_and_60_minutes_then_every_2_hours() {
    let (mut host, _tracker, _fake) = limited_at_16_40();
    let mut errored = nov27(16, 40, 0);
    let mut waits = Vec::new();
    for wait in [15, 30, 60, 120, 120] {
        let again = continue_at(&mut host, errored + wait * MINUTE);
        waits.push((again - MINUTE - errored) / MINUTE);
        errored = again;
    }
    assert_eq!(waits, [15, 30, 60, 120, 120]);
    let refiners: Vec<String> = fake_starts(host.logged())
        .into_iter()
        .filter(|a| a.starts_with("refiner"))
        .collect();
    assert_eq!(
        refiners,
        ["refiner-1"],
        "the same refiner, never a new start"
    );
}

pub(super) fn a_daemon_started_again_keeps_the_wait() {
    let (mut host, tracker, fake) = limited_at_16_40();
    let errored = continue_at(&mut host, nov27(16, 55, 0));
    let refiner = AgentId::new("refiner-1");
    let due = errored + 30 * MINUTE;
    assert_eq!(host.world().agents[&refiner].continue_ms(), Some(due));
    assert_eq!(replayed(&host).agents[&refiner].continue_ms(), Some(due));
    let mut again = limited_host(restarted(&host), &tracker, &fake);
    assert_eq!(again.world().agents[&refiner].continue_ms(), Some(due));
    fake.clone().reconnect();
    again.advance(due - 1_000).expect("advance");
    assert!(continued(&again, &refiner).is_empty());
    again.advance(due).expect("advance");
    assert_eq!(continued(&again, &refiner), [due]);
}

pub(super) fn a_new_recovery_session_that_finishes_before_the_first_poll_reopens_the_account() {
    for completed in [false, true] {
        let (mut host, tracker, fake) = limited_at_16_40();
        tracker
            .fake
            .lock()
            .unwrap()
            .issues
            .push(tracked("city/ankh", "2", 2));
        fake.clone().stop(&TerminalId("t1".into())).unwrap();
        host.advance(nov27(16, 45, 0)).unwrap();
        assert_eq!(fake_starts(host.logged()).len(), 2);
        if !completed {
            fake.clone().miss_launch_turns();
        }
        host.advance(nov27(16, 55, 0)).unwrap();
        assert_eq!(fake_starts(host.logged()).len(), 3, "one recovery start");
        assert_eq!(host.world().quotas.len(), 1);
        host.advance(nov27(16, 55, 1)).unwrap();
        assert_eq!(
            host.world().quotas.is_empty(),
            completed,
            "completed: {completed}"
        );
        assert_eq!(
            fake_starts(host.logged()).len(),
            if completed { 4 } else { 3 }
        );
    }
}
