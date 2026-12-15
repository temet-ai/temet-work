//! The runs of one issue: each agent's work, and the loop's merge, under the stage
//! it belonged to, built from the issue's events ([`runs`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::World;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, IssueId, MachineId, ProjectId};
use crate::model::{AgentState, DecisionKind, Role, Stage};
use crate::model::{IssueStep, LoopStep, NoteKind, StepResult, StepStart};

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunEnd {
    /// It has not ended.
    Running,
    /// It ended on its own, or its stage moved on.
    Finished,
    /// A person stopped its agent.
    Stopped,
    /// Its turn ended in an error, or its program was lost.
    Failed {
        /// The line the error ended on, or what was lost.
        why: String,
    },
    /// Its terminal did not start.
    NotStarted {
        /// Why, as the runner said.
        why: String,
    },
}

/// What a reviewer or an arbiter decided in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunVerdict {
    /// The reviewer approved.
    Approve,
    /// The reviewer blocked.
    Revise,
    /// The arbiter sent the change back to its author.
    Fix,
}

/// One run: an agent's work in one stage, or the loop's merge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// Its number in the issue's steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// How the session started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<StepStart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The agent; none for the merge.
    pub agent: Option<AgentId>,
    /// Its role; none for the merge.
    pub role: Option<Role>,
    /// The machine it ran on; none for the merge.
    pub machine: Option<MachineId>,
    /// Its runtime.
    pub runtime: Option<String>,
    /// Its model.
    pub model: Option<String>,
    /// Its effort.
    pub effort: Option<String>,
    /// When it started, in milliseconds since 1970.
    pub started_ms: u64,
    /// When it ended; none while it runs, and for a run whose end was pruned.
    pub ended_ms: Option<u64>,
    /// The review round it belongs to; 0 for a stage with no round.
    pub round: u8,
    /// How it ended.
    pub end: RunEnd,
    /// What a review or an arbiter decided.
    pub verdict: Option<RunVerdict>,
}

/// The runs of one stage, oldest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRuns {
    /// The stage, with the round of its last run.
    pub stage: Stage,
    /// The flow stage these runs belong to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its runs.
    pub runs: Vec<Run>,
}

/// The event kinds [`runs`] reads: what a store returns for it.
pub const KINDS: &[&str] = &[
    "StageStartRequested",
    "AgentStarted",
    "AgentChanged",
    "SessionResumed",
    "SessionNotResumed",
    "SessionFound",
    "NoteWritten",
    "AgentNotStarted",
    "AgentStoppedByPerson",
    "PlanWritten",
    "SeatReviewRecorded",
    "PullRequestReady",
    "ReviewFinished",
    "ChecksFinished",
    "DecisionMade",
    "Merged",
    "FindingProgress",
    "FindingClosed",
    "StageMoved",
    "Moved",
    "PullHead",
];

/// Whether `event` is a row [`runs`] reads: of a kind in [`KINDS`], and an
/// agent change only where the agent ends or its turn errors.
pub fn is_read(event: &Event) -> bool {
    match event {
        Event::AgentChanged { state, .. } => {
            matches!(state, AgentState::Ended | AgentState::Errored { .. })
        }
        other => KINDS.contains(&other.kind()),
    }
}

/// The stage a role's run belongs to: refiner to refining, author to working
/// (fixing after a block or failed check), reviewer to in review, arbiter to
/// with arbiter; the loop's merge is merging.
pub fn stage_of(role: Role, blocked: bool, round: u8) -> Option<Stage> {
    match role {
        Role::Refiner => Some(Stage::Refining),
        Role::Author if blocked => Some(Stage::Fixing { round }),
        Role::Author => Some(Stage::Working),
        Role::Reviewer => Some(Stage::InReview { round }),
        Role::Arbiter => Some(Stage::Arbitration { round }),
        Role::Investigator | Role::Analyst => None,
    }
}

fn ordinal(stage: Stage) -> u8 {
    match stage {
        Stage::New => 0,
        Stage::Refining => 1,
        Stage::Ready => 2,
        Stage::Working => 3,
        Stage::Fixing { .. } => 4,
        Stage::InReview { .. } => 5,
        Stage::Arbitration { .. } => 6,
        Stage::Merging => 7,
        Stage::Done => 8,
    }
}

#[derive(Clone)]
struct Start {
    session: Option<String>,
    role: Role,
    machine: MachineId,
    runtime: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

/// An issue's runs and stage, following its events one at a time.
#[derive(Default)]
pub struct Fold {
    stage: Option<Stage>,
    round: u8,
    review_ok: bool,
    checks_ok: Option<bool>,
    blocked: bool,
    author: Option<AgentId>,
    reviewer: Option<AgentId>,
    heads: BTreeMap<ProjectId, String>,
    discussions: BTreeSet<AgentId>,
    starts: BTreeMap<AgentId, Start>,
    errors: BTreeMap<AgentId, String>,
    stopped: BTreeSet<AgentId>,
    lost: BTreeSet<AgentId>,
    runs: Vec<(Stage, Run)>,
    pending_fix: Option<usize>,
}

impl Fold {
    /// The issue's work phase after the events read so far. An accepted plan
    /// enters working; an author run opens only when its agent starts.
    pub fn stage(&self) -> Stage {
        self.stage.unwrap_or(Stage::New)
    }

    fn set(&mut self, stage: Stage) {
        self.stage = Some(stage);
    }

    fn open(&mut self, stage: Stage, at: u64, agent: Option<&AgentId>, round: u8) -> usize {
        let start = agent.and_then(|a| self.starts.get(a));
        let run = Run {
            step: None,
            start: Some(if agent.is_none() {
                StepStart::Merge
            } else {
                StepStart::Continued
            }),
            session: start.and_then(|s| s.session.clone()),
            note: None,
            agent: agent.cloned(),
            role: start.map(|s| s.role),
            machine: start.map(|s| s.machine.clone()),
            runtime: start.and_then(|s| s.runtime.clone()),
            model: start.and_then(|s| s.model.clone()),
            effort: start.and_then(|s| s.effort.clone()),
            started_ms: at,
            ended_ms: None,
            round,
            end: RunEnd::Running,
            verdict: None,
        };
        self.runs.push((stage, run));
        self.runs.len() - 1
    }

    fn close(&mut self, index: usize, at: u64, end: RunEnd) {
        if let Some((_, run)) = self.runs.get_mut(index)
            && run.end == RunEnd::Running
        {
            run.ended_ms = Some(at);
            run.end = end;
        }
    }

    fn close_where(&mut self, at: u64, end: &RunEnd, wanted: impl Fn(&Stage, &Run) -> bool) {
        let open: Vec<usize> = (0..self.runs.len())
            .filter(|&n| {
                self.runs[n].1.end == RunEnd::Running && wanted(&self.runs[n].0, &self.runs[n].1)
            })
            .collect();
        for n in open {
            self.close(n, at, end.clone());
        }
    }

    fn close_author_stage_runs(&mut self, at: u64) {
        self.close_where(at, &RunEnd::Finished, |s, r| {
            r.role == Some(Role::Author) && matches!(s, Stage::Working | Stage::Fixing { .. })
        });
        self.pending_fix = None;
    }

    fn fixing(&mut self, at: u64, round: u8) {
        self.set(Stage::Fixing { round });
        self.review_ok = false;
        self.blocked = true;
        self.pending_fix = self
            .author
            .clone()
            .map(|a| self.open(Stage::Fixing { round }, at, Some(&a), round));
    }

    fn merging(&mut self, at: u64) {
        self.set(Stage::Merging);
        self.open(Stage::Merging, at, None, 0);
    }

    fn leave_merging(&mut self, at: u64) {
        self.close_where(at, &RunEnd::Finished, |s, _| *s == Stage::Merging);
    }

    /// Reads one event, which happened at `at` milliseconds since 1970.
    pub fn apply(&mut self, at: u64, event: &Event) {
        match event {
            Event::StageStartRequested { request, .. } => {
                self.discussions.extend(request.discussion.iter().cloned());
            }
            Event::AgentStarted { agent, .. } if self.discussions.remove(agent) => {}
            Event::AgentStarted {
                agent,
                role,
                issue: Some(_),
                machine,
                runtime,
                model,
                effort,
                session_id,
                fresh,
                ..
            } => {
                self.starts.insert(
                    agent.clone(),
                    Start {
                        session: session_id.clone(),
                        role: *role,
                        machine: machine.clone(),
                        runtime: runtime.clone(),
                        model: model.clone(),
                        effort: effort.clone(),
                    },
                );
                self.started(at, agent, *role);
                if let Some(run) = self.last(agent) {
                    run.start = Some(fresh.map_or(StepStart::Unknown, StepStart::Fresh));
                }
            }
            Event::SessionResumed {
                agent,
                from,
                session_id,
            } => {
                if let Some(s) = self.starts.get_mut(agent) {
                    s.session = Some(session_id.clone());
                }
                if let Some(run) = self.last(agent) {
                    run.session = Some(session_id.clone());
                    run.start = Some(StepStart::Resumed {
                        from: from.clone(),
                        session: session_id.clone(),
                    });
                }
            }
            Event::SessionNotResumed { agent, from, why } => {
                if let Some(run) = self.last(agent) {
                    run.start = Some(StepStart::NotResumed {
                        from: from.clone(),
                        why: why.clone(),
                    });
                }
            }
            Event::SessionFound { agent, session_id } => {
                if let Some(s) = self.starts.get_mut(agent) {
                    s.session.get_or_insert_with(|| session_id.clone());
                }
                for (_, run) in &mut self.runs {
                    if run.agent.as_ref() == Some(agent) {
                        run.session.get_or_insert_with(|| session_id.clone());
                    }
                }
            }
            Event::NoteWritten { note } if note.kind == NoteKind::Result => {
                if let Some(run) = note.by.as_ref().and_then(|a| self.last(a))
                    && run.end == RunEnd::Running
                {
                    run.note = Some(note.id.clone());
                }
            }
            Event::AgentChanged { agent, state, lost } => match state {
                AgentState::Errored { line, .. } => {
                    self.errors.insert(agent.clone(), line.clone());
                }
                AgentState::Ended => {
                    let end = if self.stopped.contains(agent) {
                        RunEnd::Stopped
                    } else if *lost {
                        self.lost.insert(agent.clone());
                        RunEnd::Failed {
                            why: "its program was lost".into(),
                        }
                    } else if let Some(line) = self.errors.remove(agent) {
                        RunEnd::Failed { why: line }
                    } else {
                        RunEnd::Finished
                    };
                    self.close_where(at, &end, |_, r| r.agent.as_ref() == Some(agent));
                    if self.reviewer.as_ref() == Some(agent) {
                        self.reviewer = None;
                    }
                    if self.author.as_ref() == Some(agent) {
                        self.author = None;
                    }
                }
                _ => {}
            },
            Event::AgentNotStarted { agent, why } => {
                let end = RunEnd::NotStarted { why: why.clone() };
                self.close_where(at, &end, |_, r| r.agent.as_ref() == Some(agent));
                if self.author.as_ref() == Some(agent) {
                    self.author = None;
                }
                if self.reviewer.as_ref() == Some(agent) {
                    self.reviewer = None;
                }
            }
            Event::AgentStoppedByPerson { agent } => {
                self.stopped.insert(agent.clone());
            }
            Event::PlanWritten { .. } => {
                if self.stage() == Stage::Refining {
                    self.set(Stage::Working);
                }
            }
            Event::SeatReviewRecorded {
                round,
                agent,
                verdict,
                ..
            } => {
                let decided = match verdict {
                    Verdict::Approve => RunVerdict::Approve,
                    Verdict::Block { .. } => RunVerdict::Revise,
                };
                if let Some(n) = self.runs.iter().rposition(|(s, r)| {
                    matches!(s, Stage::InReview { .. })
                        && r.role == Some(Role::Reviewer)
                        && r.round == *round
                        && (agent.is_none() || r.agent.as_ref() == agent.as_ref())
                        && r.verdict.is_none()
                }) {
                    self.runs[n].1.verdict = Some(decided);
                    self.close(n, at, RunEnd::Finished);
                }
            }
            Event::PullRequestReady { .. } => self.ready(at),
            Event::ReviewFinished { round, verdict, .. } => self.reviewed(at, *round, verdict),
            Event::ChecksFinished {
                passed, on_main, ..
            } => self.checked(at, *passed, !on_main.is_empty()),
            Event::DecisionMade { decision } => {
                if let DecisionKind::Ruling { approve } = decision.kind {
                    self.ruled(at, &decision.by, approve);
                }
            }
            Event::MergeCheckRan { passed: false, .. } if self.stage() == Stage::Merging => {
                self.leave_merging(at);
                self.fixing(at, self.round.max(1));
            }
            Event::Merged { .. } if self.stage() == Stage::Merging => {
                self.leave_merging(at);
                self.set(Stage::Done);
            }
            Event::FindingProgress { .. } if self.stage() != Stage::Merging => self.merging(at),
            Event::FindingClosed { .. } => {
                self.leave_merging(at);
                self.set(Stage::Done);
            }
            Event::StageMoved { change, .. } => self.moved(at, change.phase),
            Event::Moved { stage, .. } => self.moved(at, *stage),
            Event::PullHead { repo, head, .. } => {
                let before = self.heads.insert(repo.clone(), head.clone());
                if self.stage() == Stage::Merging && before.is_some_and(|b| b != *head) {
                    self.leave_merging(at);
                    self.round = self.round.max(1);
                    self.review_ok = false;
                    self.set(Stage::InReview { round: self.round });
                }
            }
            _ => {}
        }
    }

    fn last(&mut self, agent: &AgentId) -> Option<&mut Run> {
        self.runs
            .iter_mut()
            .rev()
            .find(|(_, r)| r.agent.as_ref() == Some(agent))
            .map(|(_, r)| r)
    }

    fn started(&mut self, at: u64, agent: &AgentId, role: Role) {
        let round = self.round.max(1);
        let Some(stage) = stage_of(role, self.blocked, round) else {
            return;
        };
        match role {
            Role::Refiner => {
                self.set(Stage::Refining);
                self.open(stage, at, Some(agent), 0);
            }
            Role::Author => {
                if matches!(self.stage(), Stage::New | Stage::Refining | Stage::Ready) {
                    self.set(Stage::Working);
                }
                if let Some(n) = self.pending_fix.take() {
                    self.close(n, at, RunEnd::Finished);
                }
                self.author = Some(agent.clone());
                self.open(stage, at, Some(agent), round_of(stage));
            }
            Role::Reviewer => {
                self.reviewer = Some(agent.clone());
                self.open(stage, at, Some(agent), round);
            }
            Role::Arbiter => {
                if let (Stage::Fixing { round }, Some(n)) = (self.stage(), self.pending_fix.take())
                {
                    self.runs.remove(n);
                    self.set(Stage::Arbitration { round });
                }
                self.open(Stage::Arbitration { round }, at, Some(agent), round);
            }
            Role::Investigator | Role::Analyst => {}
        }
    }

    fn ready(&mut self, at: u64) {
        let next = match self.stage() {
            Stage::Working => Some(1),
            Stage::Fixing { round } if self.checks_ok == Some(false) => Some(round),
            Stage::Fixing { round } => Some(round.saturating_add(1)),
            _ => None,
        };
        if let Some(round) = next {
            self.close_author_stage_runs(at);
            self.round = round;
            self.review_ok = false;
            self.checks_ok = None;
            self.set(Stage::InReview { round });
        }
    }

    fn reviewed(&mut self, at: u64, round: u8, verdict: &Verdict) {
        if self.stage() != (Stage::InReview { round }) {
            return;
        }
        let found = self.runs.iter().rposition(|(s, r)| {
            matches!(s, Stage::InReview { .. })
                && r.role == Some(Role::Reviewer)
                && r.round == round
                && r.verdict.is_none()
        });
        let decided = match verdict {
            Verdict::Approve => RunVerdict::Approve,
            Verdict::Block { .. } => RunVerdict::Revise,
        };
        if let Some(n) = found {
            self.runs[n].1.verdict = Some(decided);
            self.close(n, at, RunEnd::Finished);
        }
        match verdict {
            Verdict::Approve => {
                self.review_ok = true;
                if self.checks_ok == Some(true) {
                    self.merging(at);
                }
            }
            Verdict::Block { .. } => self.fixing(at, round),
        }
    }

    fn checked(&mut self, at: u64, passed: bool, on_main: bool) {
        let round = match self.stage() {
            Stage::InReview { round } | Stage::Arbitration { round } => round,
            _ => return,
        };
        if on_main && !passed {
            return;
        }
        self.checks_ok = Some(passed);
        if !passed {
            self.fixing(at, round);
        } else if self.review_ok {
            self.merging(at);
        } else if self.stage() == (Stage::InReview { round })
            && let Some(agent) = self.reviewer.clone()
            && !self.runs.iter().any(|(_, r)| {
                r.role == Some(Role::Reviewer)
                    && r.round == round
                    && r.agent.as_ref() == Some(&agent)
            })
        {
            self.open(Stage::InReview { round }, at, Some(&agent), round);
        }
    }

    fn ruled(&mut self, at: u64, by: &AgentId, approve: bool) {
        let found = self.runs.iter().rposition(|(_, r)| {
            r.role == Some(Role::Arbiter) && r.agent.as_ref() == Some(by) && r.verdict.is_none()
        });
        if let Some(n) = found {
            self.runs[n].1.verdict = Some(if approve {
                RunVerdict::Approve
            } else {
                RunVerdict::Fix
            });
            self.close(n, at, RunEnd::Finished);
        }
        let Stage::Arbitration { round } = self.stage() else {
            return;
        };
        if approve {
            self.review_ok = true;
            if self.checks_ok == Some(true) {
                self.merging(at);
            }
        } else {
            self.fixing(at, round);
        }
    }

    fn moved(&mut self, at: u64, stage: Stage) {
        self.leave_merging(at);
        self.close_author_stage_runs(at);
        self.set(stage);
        self.review_ok = false;
        self.checks_ok = None;
        if matches!(stage, Stage::New | Stage::Refining | Stage::Ready) {
            self.round = 0;
            self.blocked = false;
            self.author = None;
        } else if let Stage::InReview { round } | Stage::Fixing { round } = stage {
            self.round = round;
        }
    }

    /// The runs read, by stage from refining to merging, oldest first within
    /// a stage.
    pub fn finish(self) -> Vec<StageRuns> {
        grouped(
            self.runs
                .into_iter()
                .map(|(stage, run)| (stage, None, run))
                .collect(),
        )
    }

    /// The steps recovered from one issue's earlier log in start order.
    pub fn steps(self, issue: &IssueId, flow: &crate::flow::Flow) -> Vec<IssueStep> {
        self.runs
            .into_iter()
            .enumerate()
            .map(|(index, (phase, run))| {
                let lost = run.agent.as_ref().is_some_and(|a| self.lost.contains(a));
                let record = LoopStep {
                    stale: false,
                    prompts: Vec::new(),
                    checks: None,
                    agent: run.agent,
                    role: run.role,
                    phase,
                    round: run.round,
                    verdict: run.verdict,
                    note: run.note,
                    start: run.start.unwrap_or(StepStart::Unknown),
                    not_started: matches!(run.end, RunEnd::NotStarted { .. }),
                };
                let mut step = record.step(
                    issue,
                    flow,
                    run.machine
                        .unwrap_or_else(|| MachineId::new(crate::world::LOCAL)),
                    index as u32 + 1,
                    run.started_ms,
                );
                step.runtime = run.runtime;
                step.model = run.model;
                step.effort = run.effort;
                step.session = run.session;
                if let Some(at) = run.ended_ms {
                    step.finish_loop(
                        at,
                        match run.end {
                            RunEnd::Stopped => Some(StepResult::Stopped(())),
                            RunEnd::Failed { .. } if lost => Some(StepResult::Lost(())),
                            RunEnd::Failed { why } | RunEnd::NotStarted { why } => {
                                Some(StepResult::Failed(why))
                            }
                            _ => None,
                        },
                    );
                }
                step
            })
            .collect()
    }
}

impl World {
    /// The loop's steps grouped by their phase in the work loop.
    pub fn runs_of(&self, issue: &IssueId) -> Vec<StageRuns> {
        grouped(
            self.steps_on(issue)
                .filter_map(|s| {
                    let l = s.by_loop.as_ref()?;
                    let end = match &s.result {
                        None => RunEnd::Running,
                        Some(StepResult::Stopped(())) => RunEnd::Stopped,
                        Some(StepResult::Lost(())) => RunEnd::Failed {
                            why: "its program was lost".into(),
                        },
                        Some(StepResult::Failed(why)) if l.not_started => {
                            RunEnd::NotStarted { why: why.clone() }
                        }
                        Some(StepResult::Failed(why)) => RunEnd::Failed { why: why.clone() },
                        Some(
                            StepResult::Done(()) | StepResult::Replaced(_) | StepResult::Note(_),
                        ) => RunEnd::Finished,
                    };
                    Some((
                        l.phase,
                        Some(s.stage.clone()),
                        Run {
                            step: Some(s.step),
                            start: Some(l.start.clone()),
                            note: l.note.clone(),
                            session: s.session.clone(),
                            agent: l.agent.clone(),
                            role: l.role,
                            machine: l.agent.as_ref().map(|_| s.machine.clone()),
                            runtime: s.runtime.clone(),
                            model: s.model.clone(),
                            effort: s.effort.clone(),
                            started_ms: s.started_ms,
                            ended_ms: s.ended_ms,
                            round: l.round,
                            end,
                            verdict: l.verdict,
                        },
                    ))
                })
                .collect(),
        )
    }
}

fn grouped(mut runs: Vec<(Stage, Option<String>, Run)>) -> Vec<StageRuns> {
    runs.sort_by(
        |(left, left_name, left_run), (right, right_name, right_run)| {
            (ordinal(*left), left_name, left_run.started_ms).cmp(&(
                ordinal(*right),
                right_name,
                right_run.started_ms,
            ))
        },
    );
    let mut out: Vec<StageRuns> = Vec::new();
    for (stage, name, run) in runs {
        match out.last_mut() {
            Some(last) if ordinal(last.stage) == ordinal(stage) && last.name == name => {
                last.stage = stage;
                last.runs.push(run);
            }
            _ => out.push(StageRuns {
                stage,
                name,
                runs: vec![run],
            }),
        }
    }
    out
}

pub(crate) fn round_of(stage: Stage) -> u8 {
    match stage {
        Stage::InReview { round } | Stage::Fixing { round } | Stage::Arbitration { round } => round,
        _ => 0,
    }
}

/// The runs of one issue from its `(at_ms, event)` rows, oldest first, of the
/// kinds [`is_read`] says. A run's stage is the issue's when its agent started;
/// a block that goes to arbitration reads as such from the arbiter's start.
pub fn runs(rows: &[(u64, Event)]) -> Vec<StageRuns> {
    let mut fold = Fold::default();
    for (at, event) in rows {
        fold.apply(*at, event);
    }
    fold.finish()
}

#[cfg(test)]
#[path = "runs_tests.rs"]
pub(crate) mod tests;
