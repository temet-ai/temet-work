//! The daemon's start records on disk: marks appended beside a log are read back and counted.

use temet_work::starts::{append, beside, read};
use temet_work_core::starts::Mark;

#[test]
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
