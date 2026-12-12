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

#[test]
fn a_logged_client_keeps_its_number_after_an_agent_start_on_reload_and_import() {
    use store::core::ids::{AgentId, IssueId};
    use store::core::model::{AgentState, IssueStep, StepResult};
    use store::{Event, World, block_on};

    let issue = IssueId::new("ankh", "12");
    let agent = AgentId::new("refiner-1");
    let mut client: IssueStep = serde_json::from_value(serde_json::json!({
        "issue": issue, "step": 1, "stage": "plan", "kind": "session", "machine": "morpork",
        "started_ms": 20, "until_ms": 180020, "version": 1, "body": {"bell": 1}
    }))
    .expect("a client step");
    let mut logs = Logs::new("client-after-agent");
    let store = logs.empty();
    let mut events: Vec<_> = store::tests::batches()
        .into_iter()
        .take(2)
        .flatten()
        .map(|e| (10, e))
        .collect();
    assert!(
        matches!(&events.last().unwrap().1, Event::AgentStarted { agent: id, .. } if id == &agent)
    );
    events.push((
        20,
        Event::StepStarted {
            step: client.clone(),
        },
    ));
    client.body.insert("bell".into(), 2.into());
    client.version = 2;
    events.push((
        30,
        Event::StepChanged {
            step: client.clone(),
        },
    ));
    client.ended_ms = Some(40);
    client.result = Some(StepResult::Stopped(()));
    client.version = 3;
    events.push((
        40,
        Event::StepEnded {
            step: client.clone(),
        },
    ));
    events.push((
        50,
        Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: false,
        },
    ));
    block_on(store.commit(vec![store::Batch {
        events,
        ..Default::default()
    }]))
    .expect("write old log");
    drop(store);

    let check = |world: &World| {
        let steps = world.steps_of(Some(&issue), None, false);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0], client);
        assert_eq!(steps[1].step, 2);
        assert_eq!(
            steps[1].by_loop.as_ref().unwrap().agent.as_ref(),
            Some(&agent)
        );
        assert_eq!(steps[1].ended_ms, Some(50));
    };
    let reopened = logs.again();
    check(&store::tests::loaded(reopened.as_ref()).expect("reload"));
    let events: Vec<_> = Log::read(&logs.path)
        .expect("read")
        .into_iter()
        .map(|e| (e.at_ms, e.event))
        .collect();
    assert!(
        !events
            .iter()
            .any(|(_, e)| matches!(e, Event::StepsFolded { .. }))
    );
    let (batches, imported) = store::history::import_batches(&events, Default::default());
    check(&imported);
    let target = store::Fake::default();
    block_on(target.import(batches)).expect("import");
    check(&store::tests::loaded(&target).expect("load imported objects"));
    let verified = block_on(store::history::verify(&target, Default::default())).expect("verify");
    assert!(
        verified.agrees() && verified.retained.is_empty(),
        "{verified:?}"
    );
}
