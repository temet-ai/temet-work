//! The daemon's start records on disk: marks appended beside a log are read back and counted.

use crate::each;
use temet_work::starts::{append, beside, read};
use temet_work_core::starts::Mark;

fn appended_marks_are_read_back_and_counted() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("starts-appended");
    let _ = std::fs::remove_dir_all(&dir);
    let path = beside(&dir.join("state/events.jsonl"));
    assert_eq!(read(&path, 1_000), None);
    append(
        &path,
        &Mark::Started {
            at_ms: 900,
            build: "abc".into(),
        },
    )
    .expect("written");
    append(
        &path,
        &Mark::Failed {
            at_ms: 950,
            why: "the clacks are down".into(),
        },
    )
    .expect("written");
    let restarts = read(&path, 1_000).expect("read");
    assert_eq!(restarts.starts, 1);
    assert_eq!(
        restarts.last_failure,
        Some((950, "the clacks are down".into()))
    );
}

fn the_shipped_unit_stops_where_health_fails_and_tells_the_webhooks() {
    use temet_work_core::starts::{BUDGET, WINDOW_MS};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/systemd");
    let unit = std::fs::read_to_string(dir.join("temet-workd.service.d/limits.conf"))
        .expect("the drop-in");
    let base = std::fs::read_to_string(dir.join("temet-workd.service")).expect("the base unit");
    for key in ["StartLimit", "OnFailure", "Restart"] {
        assert!(!base.contains(key), "{key} is only in the drop-in: {base}");
    }
    let value = |key: &str| {
        unit.lines()
            .find_map(|l| l.strip_prefix(&format!("{key}=")))
            .unwrap_or_else(|| panic!("{key} in the unit"))
            .to_string()
    };
    assert_eq!(value("StartLimitBurst"), BUDGET.to_string());
    assert_eq!(
        value("StartLimitIntervalSec"),
        (WINDOW_MS / 1_000).to_string()
    );
    assert_eq!(value("OnFailure"), "temet-workd-failed.service");
    assert_eq!(value("RestartMode"), "direct");
    assert!(value("RestartMaxDelaySec").parse::<u64>().is_ok());
    let failed =
        std::fs::read_to_string(dir.join("temet-workd-failed.service")).expect("the failure unit");
    assert!(
        failed.contains("ExecStart=%h/.local/bin/temet-work daemon-failed"),
        "{failed}"
    );
}

#[test]
fn the_starts_file_counts_starts_and_the_unit_stops_at_its_budget() {
    each::cases!(
        appended_marks_are_read_back_and_counted,
        the_shipped_unit_stops_where_health_fails_and_tells_the_webhooks,
    );
}
