//! An account's usage windows: each reading checked before it is kept, the
//! newer reading winning, a passed reset shown as reset, the Accounts lines of
//! `status`, a window at 100% holding starts back, and a replay keeping the
//! same windows. The runtimes are made up (`vimes`, `carrot`).

use std::collections::BTreeMap;

use super::*;
use crate::event::Event;
use crate::ids::MachineId;
use crate::launch::Program;
use crate::objects::{Object, ObjectKey, Snapshot};

const MINUTE: u64 = 60_000;
/// Friday 27 November 2026 at 16:40 UTC, in milliseconds since 1970.
const AT_1640: u64 = 1_795_797_600_000;
/// The same day at 17:40 UTC.
const AT_1740: u64 = AT_1640 + 60 * MINUTE;
/// Tuesday 1 December 2026 at 09:00 UTC, in seconds since 1970.
const TUE_0900_S: i64 = 1_796_115_600;

fn account(runtime: &str, machine: &str) -> Account {
    Account {
        runtime: runtime.into(),
        machine: MachineId::new(machine),
        name: None,
    }
}

fn raw(window_mins: u32, used_percent: f64, resets_at_s: i64, seen_ms: u64) -> RawReading {
    RawReading {
        window_mins,
        used_percent,
        resets_at_s,
        seen_ms,
        confirmed_ms: seen_ms,
        source: "lamp".into(),
        identity: Some("a1b2c3d4e5f60718".into()),
    }
}

/// The five-hour window at `used`, resetting at 17:40, seen at `seen_ms`.
fn five_hours(used: f64, seen_ms: u64) -> Window {
    check(&raw(300, used, (AT_1740 / 1000) as i64, seen_ms), seen_ms).expect("a reading")
}

fn read(account: &Account, window: &Window) -> Event {
    Event::UsageRead {
        account: account.clone(),
        window: window.clone(),
    }
}

#[test]
fn a_reading_is_refused_when_its_percent_is_not_finite_or_below_zero() {
    for p in [f64::NAN, f64::INFINITY, -0.5] {
        let r = raw(300, p, (AT_1740 / 1000) as i64, AT_1640);
        assert!(check(&r, AT_1640).is_err(), "{p} was taken");
    }
    let over = check(&raw(300, 104.9, (AT_1740 / 1000) as i64, AT_1640), AT_1640);
    assert_eq!(over.map(|w| w.used), Ok(104), "above 100 is kept");
    let just_under = check(&raw(300, 99.9, (AT_1740 / 1000) as i64, AT_1640), AT_1640);
    assert_eq!(just_under.map(|w| w.used), Ok(99), "rounded down");
}

#[test]
fn a_reset_more_than_a_window_and_an_hour_from_now_is_refused() {
    let now_s = (AT_1640 / 1000) as i64;
    let in_six_hours = raw(300, 10.0, now_s + 6 * 3600, AT_1640);
    assert!(check(&in_six_hours, AT_1640).is_ok());
    let past_it = raw(300, 10.0, now_s + 6 * 3600 + 60, AT_1640);
    assert!(check(&past_it, AT_1640).is_err());
    // A week's window takes a reset four days away.
    assert!(check(&raw(10_080, 10.0, TUE_0900_S, AT_1640), AT_1640).is_ok());
}

#[test]
fn a_reset_read_in_seconds_as_milliseconds_is_refused() {
    let ms_as_s = raw(300, 10.0, AT_1740 as i64, AT_1640);
    assert!(check(&ms_as_s, AT_1640).is_err());
    assert!(check(&raw(300, 10.0, -5, AT_1640), AT_1640).is_err());
}

#[test]
fn a_reading_taken_after_now_is_refused() {
    let late = raw(300, 10.0, (AT_1740 / 1000) as i64, AT_1640 + 2 * MINUTE);
    assert!(check(&late, AT_1640).is_err());
}

#[test]
fn resets_a_second_apart_round_to_the_same_minute() {
    let s = (AT_1740 / 1000) as i64;
    let a = check(&raw(300, 10.0, s - 1, AT_1640), AT_1640).expect("a");
    let b = check(&raw(300, 10.0, s, AT_1640), AT_1640).expect("b");
    let c = check(&raw(300, 10.0, s + 29, AT_1640), AT_1640).expect("c");
    assert_eq!(a.resets_ms, AT_1740);
    assert_eq!((b.resets_ms, c.resets_ms), (AT_1740, AT_1740));
    assert_eq!(to_minute(AT_1740 + 30_000), AT_1740 + MINUTE);
}

#[test]
fn an_older_reading_never_replaces_a_newer_one() {
    let vimes = account("vimes", "local");
    let mut w = World::default();
    let newer = five_hours(42.0, AT_1640 + 10 * MINUTE);
    let older = five_hours(30.0, AT_1640);
    w.apply(&read(&vimes, &newer));
    assert!(!w.usage_news(&vimes, &older));
    w.apply(&read(&vimes, &older));
    assert_eq!(w.usage[&vimes][&300], newer);
}

#[test]
fn a_reading_of_another_login_drops_the_old_logins_windows() {
    let vimes = account("vimes", "local");
    let mut w = World::default();
    w.apply(&read(&vimes, &five_hours(42.0, AT_1640)));
    let week = check(&raw(10_080, 63.0, TUE_0900_S, AT_1640), AT_1640).expect("week");
    w.apply(&read(&vimes, &week));
    assert_eq!(w.usage[&vimes].len(), 2);
    let mut other = five_hours(5.0, AT_1640 + MINUTE);
    other.identity = Some("ffffeeeeddddcccc".into());
    assert!(w.usage_news(&vimes, &other));
    w.apply(&read(&vimes, &other));
    assert_eq!(w.usage[&vimes], BTreeMap::from([(300, other)]));
}

#[test]
fn an_unchanged_reading_is_not_news() {
    let vimes = account("vimes", "local");
    let mut w = World::default();
    let first = five_hours(42.0, AT_1640);
    assert!(w.usage_news(&vimes, &first));
    w.apply(&read(&vimes, &first));
    assert!(!w.usage_news(&vimes, &first));
    // The same figures read later are no news; a new percent is.
    assert!(!w.usage_news(&vimes, &five_hours(42.0, AT_1640 + MINUTE)));
    assert!(w.usage_news(&vimes, &five_hours(43.0, AT_1640 + MINUTE)));
    // So is another window of the same account.
    let week = check(&raw(10_080, 63.0, TUE_0900_S, AT_1640), AT_1640).expect("week");
    assert!(w.usage_news(&vimes, &week));
}

/// A world holding vimes's five-hour window at 42% and its week at 63%, with
/// the daemon's clock at `now_ms` and its zone `offset_s` east of UTC.
fn read_world(now_ms: u64, offset_s: i32) -> World {
    let vimes = account("vimes", "local");
    let mut w = World::default();
    w.apply(&read(&vimes, &five_hours(42.0, AT_1640)));
    let week = check(&raw(10_080, 63.0, TUE_0900_S, AT_1640), AT_1640).expect("week");
    w.apply(&read(&vimes, &week));
    w.clock = Clock { now_ms, offset_s };
    w
}

#[test]
fn the_accounts_line_names_each_window_its_percent_and_its_reset() {
    let w = read_world(AT_1640 + 5 * MINUTE, 0);
    assert_eq!(
        crate::text::accounts(&w).as_deref(),
        Some("Accounts\n  vimes local: 5h 42% until 17:40, week 63% until Tue 09:00\n")
    );
    // In a zone two hours east, at the daemon's own time of day.
    let w = read_world(AT_1640 + 5 * MINUTE, 7200);
    assert_eq!(
        crate::text::account_line(&w, &account("vimes", "local")),
        "vimes local: 5h 42% until 19:40, week 63% until Tue 11:00"
    );
    // The whole status shows the section after the agents.
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(
        text.contains("Agents\nAccounts\n  vimes local: 5h 42%"),
        "{text}"
    );
    let view = crate::view::View::new(&w, &BTreeMap::new());
    assert_eq!(view.accounts.usage.len(), 2);
    assert_eq!(
        (view.accounts.usage[0].mins, view.accounts.usage[0].used),
        (300, 42)
    );
}

#[test]
fn a_window_whose_reset_has_passed_shows_as_reset() {
    let w = read_world(AT_1740, 0);
    assert!(has_reset(
        &w.usage[&account("vimes", "local")][&300],
        AT_1740
    ));
    assert_eq!(
        crate::text::account_line(&w, &account("vimes", "local")),
        "vimes local: 5h reset, week 63% until Tue 09:00 (read 60 min ago)"
    );
}

#[test]
fn a_reading_older_than_ten_minutes_shows_its_age() {
    let vimes = account("vimes", "local");
    let mut w = read_world(AT_1640 + 10 * MINUTE, 0);
    assert!(!crate::text::account_line(&w, &vimes).contains("read"));
    w.clock.now_ms = AT_1640 + 25 * MINUTE;
    assert_eq!(
        crate::text::account_line(&w, &vimes),
        "vimes local: 5h 42% until 17:40 (read 25 min ago), week 63% until Tue 09:00 (read 25 \
         min ago)"
    );
    // A read that confirmed the five-hour figures five minutes ago counts.
    w.usage_confirmed
        .insert((vimes.clone(), 300), AT_1640 + 20 * MINUTE);
    assert_eq!(
        crate::text::account_line(&w, &vimes),
        "vimes local: 5h 42% until 17:40, week 63% until Tue 09:00 (read 25 min ago)"
    );
}

#[test]
fn an_account_with_a_live_agent_and_no_reading_says_no_readings() {
    let mut w = World::default();
    assert_eq!(crate::text::accounts(&w), None);
    w.account_programs
        .insert(account("carrot", "mac"), Program::default());
    assert_eq!(
        crate::text::accounts(&w).as_deref(),
        Some("Accounts\n  carrot mac: no readings\n")
    );
}

#[test]
fn a_held_account_shows_held_until_before_its_windows() {
    let vimes = account("vimes", "local");
    let mut w = World::default();
    w.clock.now_ms = AT_1640;
    w.apply_at(AT_1640, &read(&vimes, &five_hours(100.0, AT_1640)));
    assert_eq!(
        crate::text::account_line(&w, &vimes),
        "vimes local: held until 17:40; 5h 100% until 17:40"
    );
}

#[test]
fn a_window_at_100_holds_starts_on_its_account_until_a_minute_after_its_reset() {
    let vimes = account("vimes", "local");
    let mut w = World::default();
    w.apply_at(AT_1640, &read(&vimes, &five_hours(99.0, AT_1640)));
    assert!(w.limits.is_empty(), "99% holds nothing");
    w.apply_at(
        AT_1640 + MINUTE,
        &read(&vimes, &five_hours(100.0, AT_1640 + MINUTE)),
    );
    assert_eq!(
        w.limits.get(&vimes),
        Some(&crate::model::Limit {
            resets_ms: AT_1740,
            opens_ms: AT_1740 + crate::limit::RESET_GRACE_MS,
        })
    );
    assert_eq!(w.limit_due_ms(AT_1640), Some(AT_1740 + MINUTE));
    // An older reading at 100% of a window already read lower is no limit.
    let mut other = World::default();
    other.apply_at(AT_1640, &read(&vimes, &five_hours(50.0, AT_1640 + MINUTE)));
    other.apply_at(AT_1640, &read(&vimes, &five_hours(100.0, AT_1640)));
    assert!(other.limits.is_empty());
    // Nor is a reading at 100% whose reset has passed when it is logged.
    let mut late = World::default();
    late.apply_at(AT_1740, &read(&vimes, &five_hours(100.0, AT_1640)));
    assert!(late.limits.is_empty());
}

#[test]
fn a_replay_gives_the_same_readings() {
    let vimes = account("vimes", "local");
    let carrot = account("carrot", "mac");
    let week = check(&raw(10_080, 63.0, TUE_0900_S, AT_1640), AT_1640).expect("week");
    let events = vec![
        (
            AT_1640 + MINUTE,
            read(&vimes, &five_hours(42.0, AT_1640 + MINUTE)),
        ),
        (AT_1640 + 2 * MINUTE, read(&vimes, &week)),
        // An older reading after a newer one changes nothing.
        (
            AT_1640 + 3 * MINUTE,
            read(&vimes, &five_hours(30.0, AT_1640)),
        ),
        (
            AT_1640 + 4 * MINUTE,
            read(&carrot, &five_hours(100.0, AT_1640 + 4 * MINUTE)),
        ),
    ];
    let mut live = World::default();
    let mut snapshot = Snapshot::of(&live);
    for (at, e) in &events {
        live.apply_at(*at, e);
    }
    let changes = snapshot.diff(&live);
    assert_eq!(
        changes.put.get(&ObjectKey::Usage(vimes.clone())),
        Some(&Object::Usage(live.usage[&vimes].clone()))
    );
    // Through the log's JSON lines, into a fresh world.
    let mut replayed = World::default();
    for (at, e) in &events {
        let line = serde_json::to_string(e).expect("json");
        let back: Event = serde_json::from_str(&line).expect("an event");
        replayed.apply_at(*at, &back);
    }
    assert_eq!(replayed.usage, live.usage);
    assert_eq!(replayed.limits, live.limits);
    assert_eq!(live.usage[&vimes][&300].used, 42);
    // And from the objects a store keeps.
    let restarted = World::from_loaded(live.objects(), BTreeMap::new());
    assert_eq!(restarted.usage, live.usage);
}
