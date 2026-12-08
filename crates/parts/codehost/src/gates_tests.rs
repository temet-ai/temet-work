//! A gate's writes at the fake code host: the pull request of a passed proposal or a revert,
//! its withdrawal, and a failed write tried again a minute later.

use super::*;
use temet_work_core::gate::{
    Gate, GateChange, GateCost, GatePull, GateReplay, GateState, GateWrite, PieceKey, PieceScope,
    Proposer, ReplayState, ReviewCheck, ReviewState, TextRef, WriteText,
};
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{AgentId, GateId, MachineId};
use temet_work_core::records::{TextCall, TextReader};

const REPO: &str = "ankh-morpork/watch";
const BEFORE: &str = "Sam Vimes walks the night shift.\n";
const AFTER: &str = "Sam Vimes walks the night shift with Nobby.\n";
const ORDERS: &str = "Report to the Yard at dawn.\n";

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn world() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch(),
        tracker: "fake".into(),
        name: REPO.into(),
        code_host: None,
        repo: None,
    });
    w
}

fn kept(text: &str) -> TextRef {
    TextRef {
        hash: temet_work_core::corpus::hash_of(text.as_bytes()),
        key: temet_work_core::records::text_key(text),
    }
}

fn work_change(path: &str, before: Option<&str>, after: Option<&str>) -> GateChange {
    GateChange {
        piece: PieceKey {
            scope: PieceScope::Work(watch()),
            path: path.into(),
        },
        before: before.map(kept),
        after: after.map(kept),
    }
}

/// Gate 7 on watch: AGENTS.md changed, and docs/ORDERS.md removed, with `writes`.
fn gate(writes: Vec<GateWrite>) -> Gate {
    Gate {
        id: GateId(7),
        project: watch(),
        changes: vec![
            work_change("AGENTS.md", Some(BEFORE), Some(AFTER)),
            work_change("docs/ORDERS.md", Some(ORDERS), None),
        ],
        proposer: Proposer::Agent(AgentId::new("analyst-1")),
        reason: "Nobby walks with Vimes now.".into(),
        opened_ms: 1_000,
        cost: GateCost::default(),
        review: ReviewCheck {
            state: ReviewState::Skipped {
                setting: "gate_budget".into(),
            },
            resolutions: Vec::new(),
        },
        replay: GateReplay {
            state: ReplayState::Skipped {
                setting: "gate_budget".into(),
            },
            stage: None,
            effect: None,
            cache: None,
        },
        experiment: None,
        effect: None,
        state: GateState::Passed,
        landed: false,
        landed_on: None,
        why: String::new(),
        decision: None,
        writes,
        offering: None,
        texts: Default::default(),
    }
}

fn write(text: WriteText, pull: Option<&str>) -> GateWrite {
    GateWrite {
        text,
        pull: pull.map(|n| GatePull {
            number: n.into(),
            address: format!("https://fake.example.com/{REPO}/pull/{n}"),
        }),
        applied: false,
        withdraws: false,
        carried: false,
    }
}

/// A write of `text` that undoes the write before it.
fn undoing(text: WriteText) -> GateWrite {
    GateWrite {
        withdraws: true,
        ..write(text, None)
    }
}

fn with(gate: Gate) -> World {
    let mut w = world();
    w.gates.insert(gate.id, gate);
    w
}

/// Texts kept in memory, by project and key.
#[derive(Default)]
struct Kept(BTreeMap<(ProjectId, String), String>);

impl TextReader for Kept {
    fn text(&self, project: ProjectId, key: String) -> TextCall {
        let found = self.0.get(&(project, key)).cloned();
        Box::pin(std::future::ready(Ok(found)))
    }
}

fn texts() -> Arc<dyn TextReader> {
    let mut kept = Kept::default();
    for text in [BEFORE, AFTER, ORDERS] {
        kept.0.insert(
            (watch(), temet_work_core::records::text_key(text)),
            text.into(),
        );
    }
    Arc::new(kept)
}

/// The part on a fake code host, reading `texts`, with the fake's shared records.
fn part(host: FakeCodeHost, texts: Option<Arc<dyn TextReader>>) -> CodeHosts {
    let mut part = CodeHosts::default();
    part.add(Box::new(host));
    if let Some(texts) = texts {
        part.texts_with(texts);
    }
    part
}

fn file(path: &str, text: Option<&str>, replaces: Option<&str>) -> FileText {
    FileText {
        path: path.into(),
        text: text.map(str::to_string),
        replaces: replaces.map(crate::hash_of),
    }
}

/// Write `write` of gate 7 carried out with pull request `number`, or none.
fn carried(write: usize, number: Option<&str>) -> Outcome {
    Outcome::Done {
        events: vec![Event::FilesProposed {
            gate: GateId(7),
            write,
            pull: number.map(|n| GatePull {
                number: n.into(),
                address: format!("https://fake.example.com/{REPO}/pull/{n}"),
            }),
        }],
        effects: Vec::new(),
    }
}

fn proposed(number: &str) -> Outcome {
    carried(0, Some(number))
}

fn propose() -> Effect {
    Effect::ProposeFiles {
        gate: GateId(7),
        write: 0,
    }
}

fn withdraw() -> Effect {
    Effect::Withdraw {
        gate: GateId(7),
        write: 1,
    }
}

fn open_pull(number: &str, branch: &str, state: PullState) -> (String, Pull) {
    (
        REPO.into(),
        Pull {
            number: number.into(),
            state,
            checks: None,
            conflicting: false,
            draft: false,
            branch: branch.into(),
            head: String::new(),
            runs: None,
        },
    )
}

#[test]
fn a_passed_proposal_puts_its_after_texts_on_its_branch_and_logs_the_pull_request() {
    let host = FakeCodeHost::default();
    let asked = Arc::clone(&host.proposed);
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![write(WriteText::After, None)]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        proposed("100")
    );
    assert_eq!(
        *asked.lock().expect("proposed"),
        [Proposal {
            repo: REPO.into(),
            base: None,
            branch: "temet-work/gate-7".into(),
            files: vec![
                file("AGENTS.md", Some(AFTER), Some(BEFORE)),
                file("docs/ORDERS.md", None, Some(ORDERS))
            ],
        }]
    );
    assert_eq!(part.problem(), None);
}

#[test]
fn a_revert_puts_the_before_texts_back_on_its_own_branch_and_deletes_an_added_file() {
    let host = FakeCodeHost::default();
    let asked = Arc::clone(&host.proposed);
    let mut part = part(host, Some(texts()));
    let mut reverted = gate(vec![write(WriteText::Before, None)]);
    reverted.state = GateState::Reverted;
    reverted.changes[1] = work_change("docs/ORDERS.md", None, Some(ORDERS));
    let w = with(reverted);
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        proposed("100")
    );
    let asked = asked.lock().expect("proposed");
    assert_eq!(asked[0].branch, "temet-work/revert-gate-7");
    assert_eq!(
        asked[0].files,
        [
            file("AGENTS.md", Some(BEFORE), Some(AFTER)),
            file("docs/ORDERS.md", None, Some(ORDERS))
        ]
    );
}

#[test]
fn a_write_that_already_has_its_pull_request_or_touches_no_work_folder_asks_nothing() {
    let host = FakeCodeHost::default();
    let asked = Arc::clone(&host.proposed);
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![write(WriteText::After, Some("100"))]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    let mut config = gate(vec![write(WriteText::After, None)]);
    for c in &mut config.changes {
        c.piece.scope = PieceScope::Config(MachineId::new("pseudopolis"), "~/.claude".into());
    }
    let w = with(config);
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    assert!(asked.lock().expect("proposed").is_empty());
}

#[test]
fn withdrawing_closes_an_open_pull_request_and_leaves_one_closed_unmerged() {
    let mut host = FakeCodeHost::default();
    host.pulls
        .push(open_pull("100", "temet-work/gate-7", PullState::Open));
    host.pulls
        .push(open_pull("101", "temet-work/gate-7", PullState::Closed));
    let (closes, asked) = (Arc::clone(&host.closes), Arc::clone(&host.proposed));
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![
        write(WriteText::After, Some("100")),
        undoing(WriteText::Before),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &withdraw(), &w, 5_000),
        carried(1, None)
    );
    assert_eq!(
        *closes.lock().expect("closes"),
        [(REPO.to_string(), "100".to_string())]
    );
    let w = with(gate(vec![
        write(WriteText::After, Some("101")),
        undoing(WriteText::Before),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &withdraw(), &w, 5_000),
        carried(1, None)
    );
    assert_eq!(closes.lock().expect("closes").len(), 1);
    assert!(asked.lock().expect("proposed").is_empty());
}

#[test]
fn withdrawing_a_merged_write_proposes_the_other_text_on_an_undo_or_restore_branch() {
    let mut host = FakeCodeHost::default();
    host.pulls
        .push(open_pull("57", "temet-work/gate-7", PullState::Merged));
    host.pulls.push(open_pull(
        "58",
        "temet-work/revert-gate-7",
        PullState::Merged,
    ));
    let asked = Arc::clone(&host.proposed);
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![
        write(WriteText::After, Some("57")),
        undoing(WriteText::Before),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &withdraw(), &w, 5_000),
        carried(1, Some("100"))
    );
    let w = with(gate(vec![
        write(WriteText::Before, Some("58")),
        undoing(WriteText::After),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &withdraw(), &w, 5_000),
        carried(1, Some("101"))
    );
    let asked = asked.lock().expect("proposed");
    assert_eq!(asked[0].branch, "temet-work/undo-gate-7");
    assert_eq!(
        asked[0].files,
        [
            file("AGENTS.md", Some(BEFORE), Some(AFTER)),
            file("docs/ORDERS.md", Some(ORDERS), None)
        ]
    );
    assert_eq!(asked[1].branch, "temet-work/restore-gate-7");
    assert_eq!(
        asked[1].files,
        [
            file("AGENTS.md", Some(AFTER), Some(BEFORE)),
            file("docs/ORDERS.md", None, Some(ORDERS))
        ]
    );
}

#[test]
fn a_failed_proposal_is_a_problem_and_is_tried_again_once_a_minute_later() {
    let host = FakeCodeHost::default();
    let (asked, fail) = (Arc::clone(&host.proposed), Arc::clone(&host.writes_fail));
    *fail.lock().expect("fail") = Some(CodeHostError::Other("GitHub is down".into()));
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![write(WriteText::After, None)]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    assert_eq!(
        part.problem().as_deref(),
        Some(
            "gate-7: opening the pull request of write 0 failed 1 time(s): GitHub is down; next attempt at 65000 ms"
        )
    );
    let early = part.due(&w, 64_999);
    assert!(early.work.is_empty());
    assert_eq!(early.next_ms, Some(65_000));
    assert_eq!(asked.lock().expect("proposed").len(), 1);
    *fail.lock().expect("fail") = None;
    let mut due = part.due(&w, 65_000);
    assert_eq!(due.work.len(), 1);
    let note = due.work.remove(0).wait();
    assert_eq!(part.settled(note, &w, 65_000), proposed("100"));
    assert_eq!(asked.lock().expect("proposed").len(), 2);
    assert_eq!(part.problem(), None);
    assert!(part.due(&w, 200_000).work.is_empty());
}

#[test]
fn a_text_the_store_does_not_keep_is_a_problem_that_names_its_key() {
    let mut part = part(FakeCodeHost::default(), Some(Arc::new(Kept::default())));
    let w = with(gate(vec![write(WriteText::After, None)]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    let problem = part.problem().expect("a problem");
    assert!(
        problem.contains(&temet_work_core::records::text_key(AFTER)),
        "{problem}"
    );
}

#[test]
fn withdrawing_after_the_overturn_added_its_write_undoes_the_write_before_it() {
    let mut host = FakeCodeHost::default();
    host.pulls
        .push(open_pull("57", "temet-work/gate-7", PullState::Merged));
    host.pulls
        .push(open_pull("58", "temet-work/gate-7", PullState::Open));
    let (asked, closes) = (Arc::clone(&host.proposed), Arc::clone(&host.closes));
    let mut part = part(host, Some(texts()));
    let merged = with(gate(vec![
        write(WriteText::After, Some("57")),
        undoing(WriteText::Before),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &withdraw(), &merged, 5_000),
        carried(1, Some("100"))
    );
    assert_eq!(
        asked.lock().expect("proposed")[0].branch,
        "temet-work/undo-gate-7"
    );
    let open = with(gate(vec![
        write(WriteText::After, Some("58")),
        undoing(WriteText::Before),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &withdraw(), &open, 5_000),
        carried(1, None)
    );
    assert_eq!(
        *closes.lock().expect("closes"),
        [(REPO.to_string(), "58".to_string())]
    );
}

#[test]
fn a_proposal_whose_file_changed_since_the_gates_record_is_refused_by_its_path() {
    let host = FakeCodeHost::default();
    host.held.lock().expect("held").insert(
        REPO.into(),
        BTreeMap::from([
            ("AGENTS.md".into(), "Carrot walks the night shift.\n".into()),
            ("docs/ORDERS.md".into(), ORDERS.into()),
        ]),
    );
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![write(WriteText::After, None)]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    let problem = part.problem().expect("a problem");
    assert!(
        problem.contains("AGENTS.md changed since the gate's record"),
        "{problem}"
    );
}

#[test]
fn a_propose_for_a_write_an_overturn_followed_asks_nothing() {
    let host = FakeCodeHost::default();
    let asked = Arc::clone(&host.proposed);
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![
        write(WriteText::After, None),
        undoing(WriteText::Before),
    ]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    assert!(asked.lock().expect("proposed").is_empty());
}

#[test]
fn a_before_text_kept_under_another_project_is_found_there() {
    let host = FakeCodeHost::default();
    let asked = Arc::clone(&host.proposed);
    let guild = ProjectId::new("guild");
    let mut kept = Kept::default();
    kept.0.insert(
        (guild.clone(), temet_work_core::records::text_key(BEFORE)),
        BEFORE.into(),
    );
    kept.0.insert(
        (watch(), temet_work_core::records::text_key(ORDERS)),
        ORDERS.into(),
    );
    let mut part = part(host, Some(Arc::new(kept)));
    let mut w = with(gate(vec![write(WriteText::Before, None)]));
    w.apply(&Event::ProjectAdded {
        project: guild,
        tracker: "fake".into(),
        name: "ankh-morpork/guild".into(),
        code_host: None,
        repo: None,
    });
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        proposed("100")
    );
    assert_eq!(
        asked.lock().expect("proposed")[0].files[0],
        file("AGENTS.md", Some(BEFORE), Some(AFTER))
    );
}

#[test]
fn the_same_effect_again_before_its_retry_makes_no_second_call() {
    let host = FakeCodeHost::default();
    let (asked, fail) = (Arc::clone(&host.proposed), Arc::clone(&host.writes_fail));
    *fail.lock().expect("fail") = Some(CodeHostError::Other("GitHub is down".into()));
    let mut part = part(host, Some(texts()));
    let w = with(gate(vec![write(WriteText::After, None)]));
    carry_out_here(&mut part, &propose(), &w, 5_000);
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 30_000),
        Outcome::done()
    );
    assert_eq!(asked.lock().expect("proposed").len(), 1);
}

#[test]
fn an_applied_write_or_a_gate_that_is_gone_asks_nothing_and_is_no_problem() {
    let host = FakeCodeHost::default();
    let asked = Arc::clone(&host.proposed);
    let mut part = part(host, Some(texts()));
    let mut applied = write(WriteText::After, None);
    applied.applied = true;
    let w = with(gate(vec![applied]));
    assert_eq!(
        carry_out_here(&mut part, &propose(), &w, 5_000),
        Outcome::done()
    );
    assert_eq!(
        carry_out_here(&mut part, &propose(), &world(), 5_000),
        Outcome::done()
    );
    assert!(asked.lock().expect("proposed").is_empty());
    assert_eq!(part.problem(), None);
}
