//! The tests a change removes or skips, and the plan's bug test, as the core
//! holds a review round for them, keeps them in the round's record and tells
//! the reviewer. The parts' events are given by hand.

use crate::tests_changed::{is_test_path, tail};

#[test]
fn test_files_are_known_by_folder_and_name_and_a_runs_tail_is_thirty_lines_and_four_kilobytes() {
    for path in [
        "tests/watch.rs",
        "crates/core/tests/parts.rs",
        "crates/core/src/world_tests.rs",
        "src/rota_test.rs",
        "watch/test_rota.py",
        "watch/rota_test.py",
        "conftest.py",
        "tests/fixtures/data.json",
    ] {
        assert!(is_test_path(path), "{path}");
    }
    for path in [
        "src/lib.rs",
        "src/testing.rs",
        "watch/rota.py",
        "contest.py",
    ] {
        assert!(!is_test_path(path), "{path}");
    }

    let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
    let t = tail(&lines.join("\n"));
    assert_eq!(t.lines().count(), 30);
    assert!(t.starts_with("line 11\n") && t.ends_with("line 40"), "{t}");
    let long = "é".repeat(5000);
    let t = tail(&long);
    assert!(t.len() <= 4096 && t.chars().all(|c| c == 'é'));
}
