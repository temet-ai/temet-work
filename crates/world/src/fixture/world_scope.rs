use crate::event::Event;
use crate::event::Verdict;
use crate::fixture::world::issue;
use crate::fixture::world::sync;
use crate::fixture::world::verdict;
use crate::settings::Scope;
use crate::settings::Value;

/// Issue `key` synced again, now in `milestone`.
pub fn moved(key: &str, milestone: &str) -> Event {
    sync(key, milestone, key.parse().unwrap_or_default(), &[])
}

/// `key` pinned by a person to `machine`.
pub fn pinned(key: &str, machine: &str) -> Event {
    Event::SettingSet {
        scope: Scope::Task(issue(key)),
        role: None,
        key: "machine".into(),
        value: Value::Text(machine.into()),
        by: "person".into(),
    }
}

pub fn block(round: u8) -> Event {
    verdict(
        round,
        Verdict::Block {
            points: vec!["no test for a stopped clock".into()],
        },
    )
}

pub fn pull_ready() -> Event {
    Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}
