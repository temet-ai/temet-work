use super::*;
use crate::ids::{MachineId, ProjectId};
use crate::model::{ClientLease, LeaseHolder};
use crate::starts::Mark;

const MIN: u64 = 60_000;
const T0: u64 = 1_000 * MIN;

fn summary(n: u64) -> Command {
    Command::SetRecord {
        project: ProjectId::new("ankh"),
        kind: "summary".into(),
        key: "issues/276".into(),
        body: serde_json::json!({ "text": format!("the clock tower, look {n}") }),
        version: Some(n),
    }
}

fn start_step() -> Command {
    serde_json::from_value(serde_json::json!({
        "command": "start_step",
        "issue": { "project": "ankh", "key": "12" },
        "stage": "implement",
        "kind": "session",
        "machine": "mac",
    }))
    .expect("a start_step")
}

fn lease(holder: Option<&str>) -> ClientLease {
    ClientLease {
        project: ProjectId::new("ankh"),
        kind: "drive".into(),
        key: "mac".into(),
        holder: holder.map(|m| LeaseHolder {
            machine: MachineId::new(m),
            pid: 7,
        }),
        epoch: 1,
        until_ms: 0,
    }
}

#[test]
fn loop_and_view_readings_open_and_clear_problems_at_their_thresholds() {
    a_quiet_hour_opens_nothing_and_readings_list_the_loop_even_when_idle();
    a_loop_busy_half_the_time_opens_one_problem_and_clears_once_it_is_quiet();
    a_problem_open_less_than_its_hold_stays_open_when_the_reading_drops();
    views_over_five_percent_of_ten_minutes_or_over_six_hundred_open_their_problem();
}

fn a_quiet_hour_opens_nothing_and_readings_list_the_loop_even_when_idle() {
    let mut health = Health::new(Budgets::default());
    for s in (0..3_600u64).step_by(10) {
        let now = T0 + s * 1_000;
        health.command(now, &Command::Status, false);
        health.busy(now, 20);
        health.view_built(now, 2);
    }
    for n in 0..3 {
        health.command(T0 + n * 20 * MIN, &summary(n), false);
    }
    let changed = health.update(T0 + 60 * MIN);
    assert_eq!(changed, Changed::default());
    assert!(health.readings(T0 + 60 * MIN).iter().all(|r| !r.over));

    let health = Health::new(Budgets::default());
    let readings = health.readings(T0);
    assert_eq!(
        readings.iter().map(|r| r.what.as_str()).collect::<Vec<_>>(),
        ["loop busy", "view building", "views built"]
    );
    let said = text(&readings);
    assert!(
        said.starts_with("ok    loop busy: 0% of the last 10 minutes, budget 20\n"),
        "{said}"
    );
}

#[test]
fn write_and_change_request_problems_identify_their_source() {
    record_writes_over_budget_or_unchanged_open_one_problem_naming_the_record_once();
    refused_or_over_budget_change_requests_open_a_problem_for_their_command_and_reads_do_not();
}

fn record_writes_over_budget_or_unchanged_open_one_problem_naming_the_record_once() {
    let mut health = Health::new(Budgets::default());
    let mut opened = Vec::new();
    for i in 0..240u64 {
        let now = T0 + i * 30_000;
        health.command(now, &summary(i), false);
        opened.extend(health.update(now).opened);
    }
    let keys: Vec<&str> = opened.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        ["health: record writes summary/issues/276 of ankh"],
        "{opened:?}"
    );
    assert!(
        opened[0].1.contains("61 in the last hour, budget 60"),
        "{opened:?}"
    );

    let mut health = Health::new(Budgets::default());
    let same = summary(1);
    let mut opened = Vec::new();
    for i in 0..12u64 {
        health.command(T0 + i * MIN, &same, false);
        opened.extend(health.update(T0 + i * MIN).opened);
    }
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(
        opened[0].0,
        "health: unchanged record writes summary/issues/276 of ankh"
    );

    let mut health = Health::new(Budgets::default());
    for i in 0..(SOURCES as u64 + 10) {
        health.command(
            T0,
            &Command::SetRecord {
                project: ProjectId::new("ankh"),
                kind: "notice".into(),
                key: format!("n/{i}"),
                body: serde_json::json!(i),
                version: None,
            },
            false,
        );
    }
    let writes = health
        .readings(T0)
        .into_iter()
        .filter(|r| r.what == "record writes")
        .count();
    assert_eq!(writes, SOURCES);
}

fn refused_or_over_budget_change_requests_open_a_problem_for_their_command_and_reads_do_not() {
    let mut health = Health::new(Budgets::default());
    for i in 0..31u64 {
        health.command(T0 + i * 1_000, &start_step(), true);
    }
    let changed = health.update(T0 + 31_000);
    assert_eq!(
        changed
            .opened
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        ["health: refused requests start_step of ankh"]
    );

    let mut health = Health::new(Budgets::default());
    for i in 0..2_000u64 {
        health.command(T0 + i * 1_000, &Command::Status, false);
    }
    assert_eq!(health.update(T0 + 2_000_000), Changed::default());
    for i in 0..601u64 {
        health.command(T0 + i * 5_000, &start_step(), false);
    }
    let changed = health.update(T0 + 601 * 5_000);
    assert_eq!(
        changed
            .opened
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        ["health: change requests start_step of ankh"]
    );
    assert!(
        changed.opened[0]
            .1
            .contains("601 in the last hour, budget 600")
    );
}

#[test]
fn lease_restart_and_client_problems_follow_their_lifetimes() {
    leases_that_churn_or_lapse_are_problems_until_taken_again_or_past_their_term_and_a_given_lease_is_none();
    a_daemon_that_restarted_over_and_over_is_a_problem_naming_why_until_ten_minutes_after_its_start(
    );
    a_clients_problem_opens_at_once_clears_at_once_and_lapses_unless_reported_again();
}

fn leases_that_churn_or_lapse_are_problems_until_taken_again_or_past_their_term_and_a_given_lease_is_none()
 {
    let mut health = Health::new(Budgets::default());
    for i in 0..31u64 {
        let now = T0 + i * MIN;
        health.events(
            now,
            &[
                (
                    now,
                    Event::LeaseTaken {
                        lease: lease(Some("mac")),
                    },
                ),
                (now, Event::LeaseGiven { lease: lease(None) }),
            ],
        );
    }
    let changed = health.update(T0 + 31 * MIN);
    assert_eq!(
        changed
            .opened
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        ["health: lease takes drive/mac of ankh"]
    );

    let mut health = Health::new(Budgets::default());
    health.events(
        T0,
        &[(
            T0,
            Event::LeaseTaken {
                lease: lease(Some("mac")),
            },
        )],
    );
    health.events(
        T0 + 2 * MIN,
        &[(T0 + 2 * MIN, Event::LeaseLapsed { lease: lease(None) })],
    );
    let changed = health.update(T0 + 2 * MIN);
    assert_eq!(changed.opened.len(), 1);
    assert_eq!(
        changed.opened[0].0,
        "health: lease lapsed drive/mac of ankh"
    );
    assert!(changed.opened[0].1.contains("stopped renewing"));
    assert_eq!(health.update(T0 + 30 * MIN), Changed::default());
    let back = T0 + 31 * MIN;
    health.events(
        back,
        &[(
            back,
            Event::LeaseTaken {
                lease: lease(Some("mac")),
            },
        )],
    );
    let changed = health.update(back);
    assert_eq!(changed.cleared.len(), 1, "{changed:?}");
    assert!(health.problems().is_empty());

    let mut health = Health::new(Budgets::default());
    health.events(
        T0,
        &[(
            T0,
            Event::LeaseTaken {
                lease: lease(Some("mac")),
            },
        )],
    );
    health.events(
        T0 + MIN,
        &[(T0 + MIN, Event::LeaseGiven { lease: lease(None) })],
    );
    assert_eq!(health.update(T0 + 10 * MIN), Changed::default());

    let mut health = Health::new(Budgets::default());
    health.events(T0, &[(T0, Event::LeaseLapsed { lease: lease(None) })]);
    assert_eq!(health.update(T0).opened.len(), 1);
    assert_eq!(health.update(T0 + LAPSED_TERM_MS - 1), Changed::default());
    assert_eq!(health.update(T0 + LAPSED_TERM_MS).cleared.len(), 1);

    let mut health = Health::new(Budgets::default());
    for i in 0..(SOURCES as u64 + 5) {
        let mut l = lease(None);
        l.key = format!("mac-{i}");
        health.events(T0 + i, &[(T0 + i, Event::LeaseLapsed { lease: l })]);
    }
    let lapsed: Vec<String> = health
        .update(T0 + SOURCES as u64 + 5)
        .opened
        .into_iter()
        .map(|(k, _)| k)
        .filter(|k| k.contains("lease lapsed"))
        .collect();
    assert_eq!(lapsed.len(), SOURCES);
    assert!(!lapsed.contains(&"health: lease lapsed drive/mac-0 of ankh".to_string()));
}

fn a_loop_busy_half_the_time_opens_one_problem_and_clears_once_it_is_quiet() {
    let mut health = Health::new(Budgets::default());
    let mut opened = Vec::new();
    for s in 0..600u64 {
        let now = T0 + s * 1_000;
        health.busy(now, 500);
        opened.extend(health.update(now).opened);
    }
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0].0, "health: loop busy");
    let quiet = T0 + 30 * MIN;
    let changed = health.update(quiet);
    assert_eq!(changed.cleared.len(), 1);
    assert!(changed.cleared[0].1.contains("0% of the last 10 minutes"));
}

fn a_problem_open_less_than_its_hold_stays_open_when_the_reading_drops() {
    let mut health = Health::new(Budgets::default());
    for _ in 0..12 {
        health.command(T0, &summary(1), false);
    }
    assert_eq!(health.update(T0).opened.len(), 1);
    let budgets = Budgets {
        unchanged_writes_per_hour: 100,
        ..Budgets::default()
    };
    health.set_budgets(budgets);
    assert_eq!(health.update(T0 + MIN), Changed::default());
    assert_eq!(health.update(T0 + HOLD_MS).cleared.len(), 1);
}

fn a_daemon_that_restarted_over_and_over_is_a_problem_naming_why_until_ten_minutes_after_its_start()
{
    let mut text = String::new();
    for i in 0..24u64 {
        text.push_str(
            &Mark::Started {
                at_ms: T0 + i * 5_000,
                build: "abc".into(),
            }
            .line(),
        );
        text.push_str(
            &Mark::Failed {
                at_ms: T0 + i * 5_000 + 1,
                why: "the database lacks the migration 0042_clacks.sql".into(),
            }
            .line(),
        );
    }
    let mut health = Health::new(Budgets::default());
    health.set_restarts(Restarts::of(&text, T0 + 2 * MIN));
    let changed = health.update(T0 + 2 * MIN);
    assert_eq!(changed.opened.len(), 1);
    assert_eq!(changed.opened[0].0, "health: daemon starts");
    assert!(changed.opened[0].1.contains("0042_clacks.sql"));

    let text: String = (0..5u64)
        .map(|i| format!("{}\tstarted\tabc\n", T0 + i * 10_000))
        .collect();
    let started = T0 + 40_000;
    let mut health = Health::new(Budgets::default());
    health.set_restarts(Restarts::of(&text, started));
    assert_eq!(health.update(started).opened.len(), 1);
    assert_eq!(health.update(started + 9 * MIN), Changed::default());
    let changed = health.update(started + crate::starts::WINDOW_MS);
    assert_eq!(changed.cleared.len(), 1, "{changed:?}");
    assert!(health.problems().is_empty());
}

fn a_clients_problem_opens_at_once_clears_at_once_and_lapses_unless_reported_again() {
    let mut health = Health::new(Budgets::default());
    health.report(T0, "ankh", "git/mac", Some("120 git processes a minute"));
    let changed = health.update(T0);
    assert_eq!(
        changed.opened,
        [(
            "client: ankh git/mac".into(),
            "120 git processes a minute".into()
        )]
    );
    health.report(T0 + MIN, "ankh", "git/mac", None);
    assert_eq!(health.update(T0 + MIN).cleared.len(), 1);
    health.report(T0 + 2 * MIN, "ankh", "git/mac", Some("again"));
    assert_eq!(health.update(T0 + 2 * MIN).opened.len(), 1);
    assert_eq!(health.update(T0 + 20 * MIN), Changed::default());
    assert_eq!(
        health
            .update(T0 + 2 * MIN + CLIENT_TERM_MS + 1)
            .cleared
            .len(),
        1
    );
}

fn views_over_five_percent_of_ten_minutes_or_over_six_hundred_open_their_problem() {
    let mut health = Health::new(Budgets::default());
    for i in 0..400u64 {
        health.view_built(T0 + i * 1_500, 100);
    }
    let changed = health.update(T0 + 600_000 - 1);
    let keys: Vec<&str> = changed.opened.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["health: view building"], "{changed:?}");
    assert!(
        changed.opened[0]
            .1
            .contains("6% of the last 10 minutes, budget 5")
    );

    let mut health = Health::new(Budgets::default());
    for i in 0..601u64 {
        health.view_built(T0 + i * 900, 0);
    }
    let changed = health.update(T0 + 601 * 900);
    let keys: Vec<&str> = changed.opened.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["health: views built"], "{changed:?}");
}
