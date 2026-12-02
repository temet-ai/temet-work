//! The event log as a store keeps the store part's contract, and a commit that
//! fails after it wrote leaves the file as it was before.

use std::path::PathBuf;
use std::sync::Arc;

use jsonl::store::{Log, LogStore};
use store::Store;
use store::tests::{Harness, check};

struct Logs {
    path: PathBuf,
    last: Option<Arc<LogStore>>,
}

impl Logs {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("jsonl-store");
        std::fs::create_dir_all(&dir).expect("test folder");
        Self {
            path: dir.join(format!("{name}.jsonl")),
            last: None,
        }
    }

    fn open(&mut self) -> Arc<dyn Store> {
        // The old store holds the file's lock until it is dropped.
        self.last = None;
        let store = Arc::new(LogStore::open(&self.path, Default::default()).expect("open"));
        self.last = Some(Arc::clone(&store));
        store
    }
}

impl Harness for Logs {
    fn empty(&mut self) -> Arc<dyn Store> {
        self.last = None;
        let _ = std::fs::remove_file(&self.path);
        self.open()
    }
    fn again(&mut self) -> Arc<dyn Store> {
        self.open()
    }
    fn fail_next(&mut self) {
        self.last.as_ref().expect("a store").fail_next_commit();
    }
    fn keeps_everything(&self) -> bool {
        true
    }
}

#[test]
fn the_event_log_keeps_the_contract() {
    assert_eq!(check(&mut Logs::new("contract")), Ok(()));
}

#[test]
fn a_failed_commit_leaves_the_file_as_it_was() {
    let mut logs = Logs::new("failed");
    let store = logs.empty();
    let event = store::Event::Held;
    let batch = store::Batch {
        events: vec![(1, event.clone())],
        ..Default::default()
    };
    store::block_on(store.commit(vec![batch.clone()])).expect("commit");
    let before = std::fs::read(&logs.path).expect("read");
    logs.fail_next();
    assert!(store::block_on(store.commit(vec![batch.clone(), batch])).is_err());
    assert_eq!(std::fs::read(&logs.path).expect("read"), before);
    drop(store);
    logs.last = None;
    let (_, entries) = Log::open(&logs.path).expect("open");
    assert_eq!(entries.len(), 1, "only the kept event is read back");
    assert_eq!(entries[0].seq, 1);
}
