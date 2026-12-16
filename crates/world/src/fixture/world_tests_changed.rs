use crate::effect::Effect;
use crate::event::Event;
use crate::fixture::world::pid;
use crate::fixture::world::watch_12;
use crate::fixture::world::watch_12_working;
use crate::model::Check;
use crate::model::Plan;
use crate::model::Role;
use crate::tests_changed::BugRun;
use crate::tests_changed::ChangeSize;
use crate::tests_changed::ReadyTests;
use crate::tests_changed::RunOutcome;
use crate::tests_changed::TestChange;
use crate::tests_changed::TestRun;
use crate::world::World;

pub const BUG_TEST: &str = "grep -q fixed src/watch.txt";

pub const BASE: &str = "b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0";

pub const HEAD: &str = "c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0";

/// The plan of watch#12, naming `bug_test` when one is given.
pub fn plan(bug_test: Option<&str>) -> Plan {
    Plan {
        checks: vec![Check::new("the rota rings at midnight", "the rota test")],
        bug_test: bug_test.map(Into::into),
        ..Plan::default()
    }
}

/// watch#12 worked on by author-1, its plan naming `bug_test` when given.
pub fn working(bug_test: Option<&str>) -> World {
    let mut w = watch_12_working();
    w.issues.get_mut(&watch_12()).expect("issue").plan = Some(plan(bug_test));
    w
}

/// The ready the code-host part gives for pull request 57 of watch#12, with
/// what it read of the change's tests.
pub fn ready(changes: Vec<TestChange>) -> Event {
    Event::PullRequestReady {
        issue: watch_12(),
        pull: None,
        pulls: [(pid("watch"), "57".to_string())].into(),
        replies: Vec::new(),
        tests: Some(ReadyTests {
            paths: Default::default(),
            preparation: Vec::new(),
            size: vec![change_size("watch")],
            changes,
            base: BASE.into(),
            head: HEAD.into(),
        }),
    }
}

pub fn change_size(repo: &str) -> ChangeSize {
    ChangeSize {
        repo: pid(repo),
        added: 23,
        removed: 7,
        files: 3,
    }
}

pub fn run(base: RunOutcome, head: RunOutcome) -> BugRun {
    BugRun {
        command: BUG_TEST.into(),
        base: BASE.into(),
        head: HEAD.into(),
        at_base: TestRun {
            outcome: base,
            tail: "the bell rang at noon".into(),
        },
        at_head: TestRun {
            outcome: head,
            tail: "the bell rang at midnight".into(),
        },
    }
}

pub fn ran(round: u8, run: BugRun) -> Event {
    Event::BugTestRan {
        issue: watch_12(),
        round,
        run,
    }
}

/// CI passed on watch#12's change.
pub fn ci_passed() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    }
}

pub fn run_bug_test(round: u8) -> Effect {
    Effect::RunBugTest {
        issue: watch_12(),
        round,
    }
}

/// Whether `e` starts or tells watch#12's reviewer: a review round reaching a
/// part.
pub fn reviews(e: &Effect) -> bool {
    match e {
        Effect::StartReview { issue, .. } => *issue == watch_12(),
        Effect::StartAgent { issue, role, .. } => *issue == watch_12() && *role == Role::Reviewer,
        _ => false,
    }
}
