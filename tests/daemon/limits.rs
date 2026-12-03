//! An account's usage limit, through the daemon on the fake runner: once an
//! agent's turn ends on a limit error with a reset time, no agent of that
//! runtime starts on that machine before the reset, the issue that waits
//! starts at the first round after it, `status` lists the limit, and a daemon
//! started again during the limit from what the store keeps holds it too.

use runner::TerminalId;
use temet_work_core::Event;
use temet_work_core::model::{Account, Limit};

use super::*;

/// The line the fake's refiner ends its turn on at 16:40.
const LIMIT: &str = "You've hit your 5-hour limit · resets 5:40pm";

/// 27 November 2026 at `hh:mm:ss` in UTC, the zone the runner reads reset
/// times in here, in milliseconds since 1970.
fn nov27(hh: i8, mm: i8, ss: i8) -> u64 {
    let ms = jiff::tz::TimeZone::UTC
        .to_zoned_datetime(jiff::civil::date(2026, 11, 27).at(hh, mm, ss, 0))
        .expect("a time")
        .timestamp()
        .as_millisecond();
    u64::try_from(ms).expect("after 1970")
}

/// [`CONFIG`] with the group refining two issues at once.
fn config() -> String {
    format!("{CONFIG}refining_at_once = 2\n")
}

/// A host on `world` whose runner reads reset times in UTC and runs `fake`,
/// with `tracker` as its tracker.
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

fn the_limit() -> (Account, Limit) {
    (
        Account {
            runtime: "fake".into(),
            machine: temet_work_core::ids::MachineId::new("local"),
        },
        Limit {
            resets_ms: nov27(17, 40, 0),
            opens_ms: nov27(17, 41, 0),
        },
    )
}

/// ankh#1's refiner hits the limit at 16:40, and ankh#2 is synced at 16:45
/// and taken for refining: the host, the tracker and the fake runner.
fn limited_at_16_45() -> (Host, Titled, FakeRunner) {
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
    // The group also investigates, and its queue is short.
    assert_eq!(fake_starts(host.logged()), ["refiner-1", "investigator-1"]);
    fake.clone().end_in_error(&TerminalId("t1".into()), LIMIT);
    host.advance(nov27(16, 40, 0)).expect("advance");
    let (account, limit) = the_limit();
    assert_eq!(
        host.world().limits.get(&account),
        Some(&limit),
        "the refiner's account is limited until a minute after the reset"
    );
    tracker
        .fake
        .lock()
        .expect("fake")
        .issues
        .push(tracked("city/ankh", "2", 2));
    host.advance(nov27(16, 45, 0)).expect("advance");
    let two = IssueId::new("ankh", "2");
    assert_eq!(
        host.world().issues[&two].stage,
        Stage::Refining,
        "taken for refining: it holds its place"
    );
    (host, tracker, fake)
}

#[test]
fn no_agent_of_a_limited_runtime_starts_before_the_reset() {
    let (mut host, _tracker, _fake) = limited_at_16_45();
    for at in [
        nov27(16, 45, 30),
        nov27(17, 0, 0),
        nov27(17, 40, 0),
        nov27(17, 40, 59),
    ] {
        host.advance(at).expect("advance");
        assert_eq!(
            fake_starts(host.logged()),
            ["refiner-1", "investigator-1"],
            "nothing more starts on fake by {at}"
        );
    }
    let text = temet_work_core::text::text(host.world(), host.problems());
    assert!(
        text.contains("Limits: fake on local until 2026-11-27 17:40 UTC"),
        "{text}"
    );
    let view = temet_work_core::view::View::new(host.world(), host.problems());
    assert_eq!(view.limits.len(), 1, "{:?}", view.limits);

    // The first round after the reset ends the limit and starts the refiner
    // ankh#2 waited for, in the same batch.
    let before = host.logged().len();
    host.advance(nov27(17, 41, 0)).expect("advance");
    let batch = &host.logged()[before..];
    let reset = batch
        .iter()
        .position(|(_, e)| matches!(e, Event::LimitReset { .. }))
        .unwrap_or_else(|| panic!("no LimitReset in {batch:?}"));
    let started = batch
        .iter()
        .position(|(_, e)| {
            matches!(e, Event::AgentStarted { issue: Some(i), .. } if *i == IssueId::new("ankh", "2"))
        })
        .unwrap_or_else(|| panic!("ankh#2's refiner did not start in {batch:?}"));
    assert!(reset < started, "{batch:?}");
    assert!(host.world().limits.is_empty());
    let text = temet_work_core::text::text(host.world(), host.problems());
    assert!(!text.contains("Limits:"), "{text}");
}

#[test]
fn a_daemon_started_again_during_a_limit_keeps_it() {
    let (host, tracker, fake) = limited_at_16_45();
    // The objects a store keeps, as the daemon starts from them.
    let mut again = limited_host(restarted(&host), &tracker, &fake);
    let (account, limit) = the_limit();
    assert_eq!(again.world().limits.get(&account), Some(&limit));
    again.advance(nov27(17, 40, 59)).expect("advance");
    assert!(
        fake_starts(again.logged()).is_empty(),
        "{:?}",
        again.logged()
    );
    again.advance(nov27(17, 41, 0)).expect("advance");
    assert!(again.world().limits.is_empty());
    assert_eq!(fake_starts(again.logged()).len(), 1, "ankh#2's refiner");

    // The log replays to the same limits as the daemon held, during the limit
    // and after it.
    assert_eq!(replayed(&host).limits, host.world().limits);
}
