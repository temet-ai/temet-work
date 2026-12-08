//! A gate's writes at the code host: a write's pull request ([`Effect::ProposeFiles`]), and
//! the undoing of the write before one ([`Effect::Withdraw`]). A write that fails is a
//! problem line and is tried again [`GATE_RETRY_AFTER`] later.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use temet_work_core::gate::{self, Gate, GatePull, PieceScope, WriteText};
use temet_work_core::ids::{GateId, ProjectId};
use temet_work_core::records::TextReader;
use temet_work_core::{Event, Outcome, Work, World};

use crate::{CodeHosts, FileText, ProposedPull, PullState, Route, millis, work};

/// How long after a failed gate write it is tried again.
pub const GATE_RETRY_AFTER: Duration = Duration::from_secs(60);

/// Which of a gate's effects a write carries out, with the index of the gate's write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// [`temet_work_core::Effect::ProposeFiles`].
    Propose(usize),
    /// [`temet_work_core::Effect::Withdraw`].
    Withdraw(usize),
}

impl Ask {
    fn write(self) -> usize {
        match self {
            Self::Propose(w) | Self::Withdraw(w) => w,
        }
    }
}

/// A gate write waiting to start: asked while another of the gate's ran, or failed.
struct Pending {
    ask: Ask,
    /// Why the last try failed; none for one asked while another ran.
    why: Option<String>,
    failures: u32,
    /// When it may start, on the daemon's clock.
    next_ms: u64,
}

/// The gate writes running, each with the tries before it that failed, and those waiting
/// to start, by gate.
#[derive(Default)]
pub(crate) struct Gates {
    running: BTreeMap<GateId, (Ask, u32)>,
    pending: BTreeMap<GateId, Pending>,
}

/// One file of a proposal: its path, the key and hash of the text it gets or none to
/// delete it, and the hash of the text it replaces, none when there is none.
struct Wanted {
    path: String,
    text: Option<(String, String)>,
    replaces: Option<String>,
}

/// A proposal worked out from a gate, before any text is read.
struct Proposal {
    project: ProjectId,
    /// The other projects a text may be kept under, the gate's own first: a content text
    /// is kept under the project whose start first showed it.
    also: Vec<ProjectId>,
    route: Route,
    branch: String,
    wanted: Vec<Wanted>,
    title: String,
    body: String,
}

/// What a gate write brought back: the pull request it opened, none when it opened none,
/// or why it failed.
pub(crate) struct GateWritten {
    gate: GateId,
    result: Result<Option<ProposedPull>, String>,
}

/// The other of a write's two texts: the one it replaces.
fn other(text: WriteText) -> WriteText {
    match text {
        WriteText::After => WriteText::Before,
        WriteText::Before => WriteText::After,
    }
}

/// The one project whose work folder `gate` changes; none when it changes none, and an
/// error when it changes several, as one pull request carries one repository.
fn work_project(gate: &Gate) -> Result<Option<ProjectId>, String> {
    let projects: BTreeSet<&ProjectId> = gate
        .changes
        .iter()
        .filter_map(|c| match &c.piece.scope {
            PieceScope::Work(p) => Some(p),
            _ => None,
        })
        .collect();
    match projects.into_iter().collect::<Vec<_>>().as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).clone())),
        many => Err(format!(
            "{} changes files of {} projects, and one pull request carries one repository",
            gate.name(),
            many.len()
        )),
    }
}

/// The pull request write `write` withdraws, the one of the write before it, and the text
/// that undoes it, write `write`'s. None when that write opened no pull request.
fn withdrawn(gate: &Gate, write: usize) -> Option<(GatePull, WriteText)> {
    let undoing = gate.writes.get(write)?;
    let before = gate.writes.get(write.checked_sub(1)?)?;
    Some((before.pull.clone()?, undoing.text))
}

/// The branch a write of `text` goes on: `withdrawn` for one that undoes the gate's last
/// write, which put the other text in place.
fn branch_of(gate: &Gate, text: WriteText, withdrawn: bool) -> String {
    let name = gate.name();
    match (text, withdrawn) {
        (WriteText::After, false) => format!("temet-work/{name}"),
        (WriteText::Before, false) => format!("temet-work/revert-{name}"),
        (WriteText::Before, true) => format!("temet-work/undo-{name}"),
        (WriteText::After, true) => format!("temet-work/restore-{name}"),
    }
}

/// The title and description of the pull request of a write of `text`.
fn words(gate: &Gate, text: WriteText, withdrawn: bool, paths: &str) -> (String, String) {
    let name = gate.name();
    let (verb, what) = match (text, withdrawn) {
        (WriteText::After, false) => (
            "change",
            format!(
                "temet-work's {name} passed this change to the instructions sessions run under."
            ),
        ),
        (WriteText::Before, false) => (
            "revert",
            format!(
                "temet-work's {name} reverts a direct change to the instructions sessions run under."
            ),
        ),
        (WriteText::Before, true) => (
            "undo",
            format!(
                "A person overturned {name}'s decision, so this puts back the text from before its change."
            ),
        ),
        (WriteText::After, true) => (
            "restore",
            format!("A person overturned {name}'s revert, so this puts its change back."),
        ),
    };
    let mut body = what;
    for why in [&gate.why, &gate.reason] {
        if !why.is_empty() {
            body.push_str("\n\n");
            body.push_str(why);
        }
    }
    (format!("{name}: {verb} {paths}"), body)
}

impl CodeHosts {
    /// The proposal that puts `text` of `gate`'s work-folder changes in place; none when it
    /// changes no work folder.
    fn proposal(
        &self,
        world: &World,
        gate: &Gate,
        text: WriteText,
        withdrawn: bool,
    ) -> Result<Option<Proposal>, String> {
        let Some(project) = work_project(gate)? else {
            return Ok(None);
        };
        let route = self.host_for(world, &project)?;
        let wanted: Vec<Wanted> = gate
            .changes
            .iter()
            .filter(|c| matches!(c.piece.scope, PieceScope::Work(_)))
            .map(|c| {
                let of = |t: WriteText| match t {
                    WriteText::After => &c.after,
                    WriteText::Before => &c.before,
                };
                Wanted {
                    path: c.piece.path.clone(),
                    text: of(text).as_ref().map(|t| (t.key.clone(), t.hash.clone())),
                    replaces: of(other(text)).as_ref().map(|t| t.hash.clone()),
                }
            })
            .collect();
        let paths = wanted
            .iter()
            .map(|w| w.path.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let (title, body) = words(gate, text, withdrawn, &paths);
        Ok(Some(Proposal {
            branch: branch_of(gate, text, withdrawn),
            also: std::iter::once(gate.project.clone())
                .chain(
                    world
                        .projects
                        .keys()
                        .filter(|p| **p != gate.project)
                        .cloned(),
                )
                .collect(),
            project,
            route,
            wanted,
            title,
            body,
        }))
    }

    /// The work that carries out `ask` for gate `id`; none when there is nothing to do at
    /// the code host, and why when it cannot start.
    fn gate_work(&self, world: &World, id: GateId, ask: Ask) -> Result<Option<Work>, String> {
        let Some(gate) = world.gates.get(&id) else {
            return Ok(None);
        };
        let Some(asked) = gate.writes.get(ask.write()) else {
            return Ok(None);
        };
        if asked.carried || asked.pull.is_some() || asked.applied {
            return Ok(None);
        }
        let texts = self.texts.clone();
        let lost = move |why: String| GateWritten {
            gate: id,
            result: Err(why),
        };
        match ask {
            Ask::Propose(write) => {
                if write + 1 != gate.writes.len() {
                    return Ok(None);
                }
                let Some(proposal) = self.proposal(world, gate, asked.text, false)? else {
                    return Ok(None);
                };
                let blocks = proposal.route.0.blocks();
                Ok(Some(work(
                    blocks,
                    async move {
                        GateWritten {
                            gate: id,
                            result: propose(texts, proposal).await.map(Some),
                        }
                    },
                    lost,
                )))
            }
            Ask::Withdraw(write) => {
                let Some((pull, undoing)) = withdrawn(gate, write) else {
                    return Ok(None);
                };
                let Some(undo) = self.proposal(world, gate, undoing, true)? else {
                    return Ok(None);
                };
                let blocks = undo.route.0.blocks();
                Ok(Some(work(
                    blocks,
                    async move {
                        GateWritten {
                            gate: id,
                            result: withdraw(texts, pull, undo).await,
                        }
                    },
                    lost,
                )))
            }
        }
    }

    /// Starts `ask` for gate `id` now, or once the one running for it ends. The same ask
    /// again while it runs, or before its failure is tried again, changes nothing.
    pub(crate) fn gate_asked(
        &mut self,
        world: &World,
        id: GateId,
        ask: Ask,
        now_ms: u64,
    ) -> Outcome {
        let waiting = self
            .gates
            .pending
            .get(&id)
            .is_some_and(|p| p.ask == ask && p.why.is_some() && p.next_ms > now_ms);
        if waiting {
            return Outcome::done();
        }
        if let Some((running, _)) = self.gates.running.get(&id) {
            if *running == ask {
                return Outcome::done();
            }
            self.gates.pending.insert(
                id,
                Pending {
                    ask,
                    why: None,
                    failures: 0,
                    next_ms: now_ms,
                },
            );
            return Outcome::done();
        }
        self.gates.pending.remove(&id);
        match self.start_gate(world, id, ask, 0, now_ms) {
            Some(work) => Outcome::later(work),
            None => Outcome::done(),
        }
    }

    /// The work for `ask`, marked running; none when there is nothing to do, or when it
    /// could not start, which is kept to try again.
    fn start_gate(
        &mut self,
        world: &World,
        id: GateId,
        ask: Ask,
        failures: u32,
        now_ms: u64,
    ) -> Option<Work> {
        match self.gate_work(world, id, ask) {
            Ok(Some(work)) => {
                self.gates.running.insert(id, (ask, failures));
                Some(work)
            }
            Ok(None) => None,
            Err(why) => {
                self.gate_failed(id, ask, why, failures, now_ms);
                None
            }
        }
    }

    fn gate_failed(&mut self, id: GateId, ask: Ask, why: String, failures: u32, now_ms: u64) {
        self.gates.pending.insert(
            id,
            Pending {
                ask,
                why: Some(why),
                failures: failures.saturating_add(1),
                next_ms: now_ms.saturating_add(millis(GATE_RETRY_AFTER)),
            },
        );
    }

    /// The gate writes due again now, and when the next one is.
    pub(crate) fn gates_due(&mut self, world: &World, now_ms: u64) -> (Vec<Work>, Option<u64>) {
        let due: Vec<(GateId, Ask, u32)> = self
            .gates
            .pending
            .iter()
            .filter(|(id, p)| !self.gates.running.contains_key(id) && p.next_ms <= now_ms)
            .map(|(id, p)| (*id, p.ask, p.failures))
            .collect();
        let mut works = Vec::new();
        for (id, ask, failures) in due {
            self.gates.pending.remove(&id);
            works.extend(self.start_gate(world, id, ask, failures, now_ms));
        }
        let next = self
            .gates
            .pending
            .iter()
            .filter(|(id, _)| !self.gates.running.contains_key(id))
            .map(|(_, p)| p.next_ms.max(now_ms.saturating_add(1)))
            .min();
        (works, next)
    }

    /// Takes in what a gate write brought back. A failure is tried again later, unless the
    /// gate was asked again while it ran.
    pub(crate) fn gate_written(&mut self, written: GateWritten, now_ms: u64) -> Outcome {
        let GateWritten { gate, result } = written;
        let Some((ask, failures)) = self.gates.running.remove(&gate) else {
            return Outcome::done();
        };
        match result {
            Ok(pull) => Outcome::Done {
                events: vec![Event::FilesProposed {
                    gate,
                    write: ask.write(),
                    pull: pull.map(|p| GatePull {
                        number: p.number,
                        address: p.address,
                    }),
                }],
                effects: Vec::new(),
            },
            Err(why) => {
                if !self.gates.pending.contains_key(&gate) {
                    self.gate_failed(gate, ask, why, failures, now_ms);
                }
                Outcome::done()
            }
        }
    }

    /// A line for each gate write that failed, with when it is tried again.
    pub(crate) fn gate_problems(&self) -> Vec<String> {
        self.gates
            .pending
            .iter()
            .filter_map(|(id, p)| {
                let why = p.why.as_ref()?;
                let what = match p.ask {
                    Ask::Propose(w) => format!("opening the pull request of write {w}"),
                    Ask::Withdraw(w) => format!("withdrawing the write before write {w}"),
                };
                Some(format!(
                    "{}: {what} failed {} time(s): {why}; next attempt at {} ms",
                    gate::name(*id),
                    p.failures,
                    p.next_ms
                ))
            })
            .collect()
    }
}

/// Reads the texts `proposal` names and proposes them.
async fn propose(
    texts: Option<Arc<dyn TextReader>>,
    proposal: Proposal,
) -> Result<ProposedPull, String> {
    let mut files = Vec::new();
    for wanted in proposal.wanted {
        let text = match wanted.text {
            None => None,
            Some((key, hash)) => Some(
                read_text(
                    texts.as_deref(),
                    &proposal.project,
                    &proposal.also,
                    &key,
                    &hash,
                )
                .await?,
            ),
        };
        files.push(FileText {
            path: wanted.path,
            text,
            replaces: wanted.replaces,
        });
    }
    let (host, _, name) = &proposal.route;
    host.propose_files(
        name,
        None,
        &proposal.branch,
        files,
        &proposal.title,
        &proposal.body,
    )
    .await
    .map_err(|e| e.to_string())
}

/// Undoes the write `pull` carries: closes it while open, proposes `undo` once it merged,
/// and does nothing for one closed without merging.
async fn withdraw(
    texts: Option<Arc<dyn TextReader>>,
    pull: GatePull,
    undo: Proposal,
) -> Result<Option<ProposedPull>, String> {
    let (host, _, name) = &undo.route;
    let read = host
        .pull(name, &pull.number, false)
        .await
        .map_err(|e| e.to_string())?;
    match read.state {
        PullState::Open => host
            .close_pull(name, &pull.number)
            .await
            .map(|()| None)
            .map_err(|e| e.to_string()),
        PullState::Closed => Ok(None),
        PullState::Merged => propose(texts, undo).await.map(Some),
    }
}

/// The text kept under `key`, in `project` or else in the first of `also` that keeps it,
/// checked against `hash`.
async fn read_text(
    texts: Option<&dyn TextReader>,
    project: &ProjectId,
    also: &[ProjectId],
    key: &str,
    hash: &str,
) -> Result<String, String> {
    let texts = texts.ok_or("this daemon keeps no store to read the gate's texts from")?;
    let mut found = texts.text(project.clone(), key.to_string()).await?;
    for other in also.iter().filter(|p| *p != project) {
        if found.is_some() {
            break;
        }
        found = texts.text(other.clone(), key.to_string()).await?;
    }
    let text = found.ok_or_else(|| format!("the text {key} is not kept"))?;
    let made = temet_work_core::corpus::hash_of(text.as_bytes());
    if made != hash {
        return Err(format!(
            "the text kept under {key} has SHA-256 {made}, not {hash}"
        ));
    }
    Ok(text)
}
