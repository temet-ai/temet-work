//! What a change does to its tests, as the reviewer is told: the tests and
//! assertions a pull request removes or skips, and the plan's bug test run at the
//! merge base and the head (`World::waits_for_bug_test`).

pub use temet_work_model::tests_changed::{
    BugRun, ChangeSize, RUN_TAIL_BYTES, RUN_TAIL_LINES, ReadyTests, RunOutcome, TAIL_BYTES,
    TAIL_LINES, TEXT_CHARS, TestChange, TestChangeKind, TestReport, TestRun, cut_text,
    is_test_path, tail, tail_lines,
};
