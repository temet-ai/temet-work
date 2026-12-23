//! Plumbing: the Stages card's facts, built from what the view holds of an issue and the read of
//! its kept workflow and steps or of its runs ([`card`]), the command its switch sends, and when
//! the card reads again ([`Reads`]). It draws nothing.

use std::time::{Duration, Instant};

use gpui::SharedString;
use temet_work_view::Command;
use temet_work_view::ids::IssueId;
use temet_work_view::model::{IssueStep, IssueWorkflow, Role, StepResult};
use temet_work_view::runs::{Run, RunEnd, RunVerdict, StageRuns};
use temet_work_view::scores::{ruling_of, verdict_of};
use temet_work_view::view::{
    Issue, NoteLine, Review, StageLook, StageRow, StageRowState, StageWord, StateWord, View,
};

use crate::components::controls::workflow_switch::SwitchLook;
use crate::components::labels::stage_square::SquareLook;
use crate::components::labels::state_mark::AgentState;
use crate::components::lists::run_row::{RunLead, RunLine, RunRowFacts};
use crate::components::lists::stage_row::{RowEnd, RowPull, StageRowFacts};
use crate::composites::issues::stages_card::{CardStage, StagesCardFacts, SwitchFacts};
use crate::problem_key::StageFailure;
use crate::theme::values::Rgba;
use crate::view_map::{ago, clock, failure_of, flow_look, held_for};

fn s(text: impl Into<String>) -> SharedString {
    SharedString::from(text.into())
}

/// An agent on the issue, as the card marks its state.
#[derive(Clone, Debug, PartialEq)]
pub struct CardAgent {
    pub id: String,
    pub role: String,
    pub state: StateWord,
    pub since_ms: Option<u64>,
}

/// The issue's pull request the merging row opens.
#[derive(Clone, Debug, PartialEq)]
pub struct CardPull {
    pub number: String,
    pub url: Option<String>,
}

/// What the view holds of an issue that the card draws, beside what it reads.
#[derive(Clone, Debug, PartialEq)]
pub struct CardIssue {
    pub stage: StageWord,
    pub stages: Vec<StageRow>,
    pub round: u8,
    pub updated_ms: Option<u64>,
    pub waits: Option<String>,
    pub reviews: Vec<Review>,
    pub notes: Vec<NoteLine>,
    pub pull: Option<CardPull>,
    pub checks_ok: Option<bool>,
    /// A person stopped an agent on it.
    pub stopped: bool,
    /// Its agents that have not ended.
    pub agents: Vec<CardAgent>,
    /// How the command of the stage it is in failed.
    pub failure: Option<StageFailure>,
}

impl Default for CardIssue {
    fn default() -> Self {
        Self {
            stage: StageWord::New,
            stages: Vec::new(),
            round: 0,
            updated_ms: None,
            waits: None,
            reviews: Vec::new(),
            notes: Vec::new(),
            pull: None,
            checks_ok: None,
            stopped: false,
            agents: Vec::new(),
            failure: None,
        }
    }
}

impl CardIssue {
    /// What `view` holds of `issue` for the card.
    pub fn of(view: &View, issue: &Issue) -> Self {
        Self {
            stage: issue.loop_word(),
            stages: issue.stages.clone(),
            round: issue.round,
            updated_ms: issue.updated_ms,
            waits: (!issue.waits.is_empty()).then(|| {
                issue
                    .waits
                    .iter()
                    .map(|wait| wait.words.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ")
            }),
            reviews: issue.reviews.clone(),
            notes: issue.notes.clone(),
            pull: issue.pulls.last().map(|p| CardPull {
                number: p.number.clone(),
                url: p.url.clone(),
            }),
            checks_ok: issue.checks_ok,
            stopped: issue.stopped.is_some(),
            agents: view
                .agents
                .iter()
                .filter(|a| a.issue.as_deref() == Some(issue.id.as_str()))
                .filter(|a| a.state != StateWord::Ended && !a.stopped_by_person)
                .map(|a| CardAgent {
                    id: a.id.0.clone(),
                    role: a.role.clone(),
                    state: a.state,
                    since_ms: a.state_since_ms,
                })
                .collect(),
            failure: failure_of(view, issue),
        }
    }
}

/// What the card read: an outside client's kept workflow with its steps, or the loop's runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Workflow {
        workflow: Box<IssueWorkflow>,
        steps: Vec<IssueStep>,
    },
    Loop(Vec<StageRuns>),
}

/// The loop's stages, in the order the card lists them.
const LOOP: [StageWord; 7] = [
    StageWord::Refining,
    StageWord::Ready,
    StageWord::Working,
    StageWord::Fixing,
    StageWord::InReview,
    StageWord::Arbitration,
    StageWord::Merging,
];

/// The page's name of a loop stage, as StageSquare and the row take it.
fn loop_name(word: StageWord) -> &'static str {
    match word {
        StageWord::InReview => "in review",
        StageWord::Arbitration => "with arbiter",
        other => other.name(),
    }
}

/// The card's facts for `issue` at `now_ms`, from `read` when it came, with `problem`, why the
/// last read failed, under the head.
pub fn card(
    issue: &CardIssue,
    read: Option<&Read>,
    problem: Option<&str>,
    now_ms: u64,
) -> StagesCardFacts {
    let mut facts = match read {
        Some(Read::Workflow { workflow, steps }) => workflow_card(issue, workflow, steps, now_ms),
        Some(Read::Loop(stages)) if issue.stages.is_empty() => loop_card(issue, stages, now_ms),
        Some(Read::Loop(stages)) => flow_card(issue, stages, now_ms),
        None if !issue.stages.is_empty() => flow_card(issue, &[], now_ms),
        None => StagesCardFacts::default(),
    };
    if let Some(failure) = &issue.failure {
        mark_failed(&mut facts, failure);
    }
    facts.waits = issue.waits.clone().map(SharedString::from);
    facts.problem = problem.map(|why| s(format!("Can't read the stages: {why}")));
    facts.done = facts
        .stages
        .iter()
        .filter(|st| st.row.look == SquareLook::Done)
        .count();
    facts.total = facts.stages.len();
    facts.at_work = facts
        .stages
        .iter()
        .find(|st| matches!(st.row.look, SquareLook::AtWork { .. }))
        .or_else(|| {
            facts
                .stages
                .iter()
                .find(|st| matches!(st.row.look, SquareLook::Needs { .. }))
        })
        .map(|st| st.row.key.clone());
    facts
}

/// Says on the row of the stage that failed, and on its last run, that it did and why.
fn mark_failed(facts: &mut StagesCardFacts, failure: &StageFailure) {
    let stages = facts.stages.iter_mut();
    let Some(stage) = stages.into_iter().find(|st| st.row.key == failure.stage) else {
        return;
    };
    let needs = SquareLook::Needs { sent_back: false };
    stage.row.look = needs;
    stage.row.waiting = false;
    stage.row.end = RowEnd::Problem(s(failure.word()));
    stage.row.detail = Some(s(failure.why.clone()));
    if let Some(run) = stage.runs.last_mut() {
        run.lead = RunLead::Square(needs);
        run.details = s(format!("{} \u{b7} Failed: {}", run.details, failure.why));
        run.lines.push(RunLine::Point(s(failure.why.clone())));
    }
}

/// "10:02–10:31", or the start alone when the end is not known.
fn span(started_ms: u64, ended_ms: Option<u64>) -> String {
    match ended_ms {
        Some(end) => format!("{}\u{2013}{}", clock(started_ms), clock(end)),
        None => clock(started_ms).to_string(),
    }
}

/// When a run started, and how long it took once done.
fn when(
    started_ms: u64,
    ended_ms: Option<u64>,
    running: bool,
    now_ms: u64,
) -> (SharedString, Option<SharedString>) {
    if running {
        return (s(format!("started {}", ago(now_ms, started_ms))), None);
    }
    (
        clock(started_ms),
        ended_ms.map(|end| held_for(end, started_ms)),
    )
}

/// The first line of a note's text that the run does not show already: not a verdict or a
/// ruling, which its square shows, nor one of the points and replies in `shown`.
fn first_line(text: &str, shown: &[RunLine]) -> Option<SharedString> {
    let said = |l: &str| {
        shown.iter().any(|line| match line {
            RunLine::Point(t) | RunLine::Reply(t) => t.trim() == l,
            RunLine::Note { .. } => false,
        })
    };
    text.lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty() && !l.starts_with("Verdict:") && !l.starts_with("Ruling:") && !said(l)
        })
        .map(s)
}

fn note_line(n: &NoteLine, shown: &[RunLine]) -> Option<RunLine> {
    Some(RunLine::Note {
        id: s(n.id.clone()),
        kind: s(n.kind.clone()),
        text: first_line(&n.text, shown)?,
        stage: n.stage.clone().map(SharedString::from),
    })
}

/// Whether a note written at `at_ms` falls inside a run's time; one with no time falls in any.
fn inside(at_ms: u64, started_ms: u64, ended_ms: Option<u64>) -> bool {
    at_ms == 0 || (at_ms >= started_ms && ended_ms.is_none_or(|end| at_ms <= end))
}

/// The points of review round `round` and the author's replies.
fn points(reviews: &[Review], round: u8) -> Vec<RunLine> {
    reviews
        .iter()
        .filter(|r| r.round == round)
        .flat_map(|r| r.points.iter())
        .flat_map(|p| {
            std::iter::once(RunLine::Point(s(p.text.clone())))
                .chain(p.reply.clone().map(|r| RunLine::Reply(s(r))))
        })
        .collect()
}

/// The model and effort where they differ from the stage's, as "opus · high effort".
fn differs(
    model: Option<&String>,
    effort: Option<&String>,
    stage: (Option<&String>, Option<&String>),
) -> Option<SharedString> {
    let parts: Vec<String> = [
        model.filter(|m| Some(*m) != stage.0).cloned(),
        effort
            .filter(|e| Some(*e) != stage.1)
            .map(|e| format!("{e} effort")),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| s(parts.join(" \u{b7} ")))
}

fn run_details(
    machine: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    started: u64,
    ended: Option<u64>,
) -> SharedString {
    let mut parts: Vec<String> = [
        machine.map(|m| format!("Machine: {m}")),
        model.map(|m| format!("Model: {m}")),
        effort.map(|e| format!("Effort: {e}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    parts.push(format!("Started: {}", clock(started)));
    if let Some(end) = ended {
        parts.push(format!("Ended: {}", clock(end)));
        parts.push(format!("Duration: {}", held_for(end, started)));
    }
    s(parts.join(" · "))
}

fn agent_state(state: StateWord) -> AgentState {
    match state {
        StateWord::Working => AgentState::Working,
        StateWord::Idle => AgentState::Idle,
        StateWord::Blocked => AgentState::Blocked,
        StateWord::Errored => AgentState::Failed,
        StateWord::Ended => AgentState::Ended,
        StateWord::Unknown => AgentState::Unknown,
    }
}

/// The stage a loop agent's role works in, at the issue's stage `now`.
fn role_stage(role: &str, now: StageWord) -> Option<StageWord> {
    match role {
        "refiner" => Some(StageWord::Refining),
        "author" if now == StageWord::Fixing => Some(StageWord::Fixing),
        "author" => Some(StageWord::Working),
        "reviewer" => Some(StageWord::InReview),
        "arbiter" => Some(StageWord::Arbitration),
        _ => None,
    }
}

fn end_word(end: &RunEnd) -> Option<SharedString> {
    match end {
        RunEnd::Stopped => Some(s("stopped by you")),
        RunEnd::NotStarted { .. } => Some(s("didn't start")),
        RunEnd::Failed { why } => Some(s(format!("failed, {why}"))),
        RunEnd::Running | RunEnd::Finished => None,
    }
}

fn verdict_word(verdict: RunVerdict, arbiter: bool) -> &'static str {
    match (verdict, arbiter) {
        (RunVerdict::Approve, true) => "APPROVE",
        (RunVerdict::Approve, false) => "PASS",
        (RunVerdict::Revise, _) => "REVISE",
        (RunVerdict::Fix, _) => "FIX",
    }
}

fn run_summary(run: &Run, count: usize, review: bool, now_ms: u64) -> SharedString {
    let who = run.agent.as_ref().map(|a| a.0.clone());
    if run.end == RunEnd::Running {
        let parts: Vec<_> = [
            who,
            Some(format!("started {}", ago(now_ms, run.started_ms))),
        ]
        .into_iter()
        .flatten()
        .collect();
        return s(parts.join(" · "));
    }
    if let (true, Some(verdict)) = (review, run.verdict) {
        let from = who.map(|w| format!(" from {w}")).unwrap_or_default();
        let word = verdict_word(verdict, run.role == Some(Role::Arbiter));
        return s(match run.round {
            0 | 1 => format!("round {} · {word}{from}", run.round.max(1)),
            _ => format!("{word}{from}"),
        });
    }
    let parts: Vec<_> = [
        (count > 1).then(|| format!("run {count}")),
        who,
        run.machine.as_ref().map(|m| m.0.clone()),
        Some(span(run.started_ms, run.ended_ms)),
    ]
    .into_iter()
    .flatten()
    .collect();
    s(parts.join(" · "))
}

/// How far along the loop a stage is: the review's stages share a step.
fn rank(word: StageWord) -> u8 {
    match word {
        StageWord::New => 0,
        StageWord::Refining => 1,
        StageWord::Ready => 2,
        StageWord::Working => 3,
        StageWord::InReview | StageWord::Fixing | StageWord::Arbitration => 4,
        StageWord::Merging => 5,
        StageWord::Done | StageWord::Unknown => 6,
    }
}

/// Whether the issue at `now` has passed `word` on its way: fixing and with arbiter only when
/// they ran, which the caller knows.
fn passed(word: StageWord, now: StageWord) -> bool {
    !matches!(word, StageWord::Fixing | StageWord::Arbitration) && rank(word) < rank(now)
}

/// The stage the loop takes an issue at `now` to next.
fn next_of(now: StageWord) -> Option<StageWord> {
    match now {
        StageWord::New => Some(StageWord::Refining),
        StageWord::Refining => Some(StageWord::Ready),
        StageWord::Ready => Some(StageWord::Working),
        StageWord::Working | StageWord::Fixing => Some(StageWord::InReview),
        StageWord::InReview | StageWord::Arbitration => Some(StageWord::Merging),
        StageWord::Merging | StageWord::Done | StageWord::Unknown => None,
    }
}

fn flow_card(issue: &CardIssue, read: &[StageRuns], now_ms: u64) -> StagesCardFacts {
    let stages = issue
        .stages
        .iter()
        .enumerate()
        .map(|(n, row)| {
            let mut runs: Vec<&Run> = read
                .iter()
                .filter(|sr| {
                    if let Some(name) = &sr.name {
                        return name == &row.stage;
                    }
                    let history = match StageWord::from(sr.stage) {
                        StageWord::Fixing => StageWord::Working,
                        StageWord::Arbitration => StageWord::InReview,
                        word => word,
                    };
                    row.history == Some(history)
                })
                .flat_map(|sr| &sr.runs)
                .collect();
            runs.sort_by_key(|r| (r.started_ms, r.step));
            let last = runs.last().copied();
            let agent = row.agent.as_ref().map(|a| s(a.0.clone()));
            let review = row.history == Some(StageWord::InReview)
                || runs
                    .iter()
                    .any(|run| matches!(run.role, Some(Role::Reviewer | Role::Arbiter)));
            let at_merge = row.history == Some(StageWord::Merging);
            let since = row
                .agent
                .as_ref()
                .and_then(|id| issue.agents.iter().find(|a| a.id == id.0))
                .and_then(|a| a.since_ms)
                .map(clock);
            let state = match row.state {
                StageRowState::Working => Some(AgentState::Working),
                StageRowState::Idle => Some(AgentState::Idle),
                StageRowState::Blocked => Some(AgentState::Blocked),
                StageRowState::Errored => Some(AgentState::Failed),
                _ => None,
            };
            let end = match (state, row.state) {
                (Some(state), _) if agent.is_some() => RowEnd::Working { state, since },
                (_, StageRowState::Skipped) => RowEnd::Problem(s("skipped")),
                (_, StageRowState::Stopped) => RowEnd::Problem(s("stopped by you")),
                (_, StageRowState::NeedsPerson) if issue.checks_ok == Some(false) => {
                    RowEnd::Problem(s("checks failed"))
                }
                _ => {
                    if let Some(verdict) = last.filter(|_| review).and_then(|r| r.verdict) {
                        RowEnd::Verdict {
                            passed: verdict == RunVerdict::Approve,
                        }
                    } else if let Some(word) = last.and_then(|r| end_word(&r.end)) {
                        RowEnd::Problem(word)
                    } else {
                        RowEnd::Nothing
                    }
                }
            };
            let detail = last
                .map(|run| run_summary(run, runs.len(), review, now_ms))
                .or_else(|| {
                    let who: Vec<_> = [agent.as_deref(), row.model.as_deref()]
                        .into_iter()
                        .flatten()
                        .collect();
                    (!who.is_empty()).then(|| s(who.join(" · ")))
                });
            let continued = row
                .continued_from
                .as_ref()
                .map(|from| s(format!("continued from {from}")));
            let detail = match (continued, detail) {
                (Some(from), Some(detail)) => Some(s(format!("{from} · {detail}"))),
                (from, detail) => from.or(detail),
            };
            CardStage {
                row: StageRowFacts {
                    key: s(row.stage.clone()),
                    name: s(row.stage.clone()),
                    stage: s(row.stage.clone()),
                    look: flow_look(row.look, row.state, n),
                    color: row.color.as_deref().and_then(Rgba::parse_hex),
                    waiting: row.look == StageLook::Waiting,
                    round: (row.round >= 2).then(|| {
                        let from = row.sent_back_from.as_deref().map_or_else(
                            || format!("round {}", row.round),
                            |from| format!("round {} · sent back from {from}", row.round),
                        );
                        (row.round, s(from))
                    }),
                    runtime: row
                        .runtime
                        .clone()
                        .or_else(|| last.and_then(|r| r.runtime.clone()))
                        .map(s),
                    detail,
                    end,
                    stop: agent,
                    pull: issue
                        .pull
                        .as_ref()
                        .filter(|_| at_merge)
                        .map(|pull| RowPull {
                            number: s(pull.number.clone()),
                            url: pull.url.clone().map(s),
                        }),
                },
                runs: loop_run_facts(issue, &runs, &row.stage, &row.stage, review, now_ms),
            }
        })
        .collect();
    StagesCardFacts {
        stages,
        ..StagesCardFacts::default()
    }
}

fn loop_run_facts(
    issue: &CardIssue,
    runs: &[&Run],
    name: &str,
    key: &str,
    review: bool,
    now_ms: u64,
) -> Vec<RunRowFacts> {
    let stage_model = runs.last().map(|r| (r.model.as_ref(), r.effort.as_ref()));
    let mut previous_round = None;
    runs.iter()
        .enumerate()
        .map(|(n, r)| {
            let running = r.end == RunEnd::Running;
            let lead = match (&r.end, r.verdict) {
                (RunEnd::Running, _) => RunLead::Number(n as u32 + 1),
                (_, Some(RunVerdict::Approve)) => RunLead::Square(SquareLook::Done),
                (_, Some(_)) => RunLead::Square(SquareLook::Needs { sent_back: true }),
                (RunEnd::Finished, None) => RunLead::Square(SquareLook::Done),
                _ => RunLead::Square(SquareLook::Needs { sent_back: false }),
            };
            let agent = r.agent.as_ref().map(|a| a.0.clone());
            let who = match (r.role, agent) {
                (Some(Role::Arbiter), Some(a)) => Some(s(format!("arbiter \u{b7} {a}"))),
                (_, a) => a.map(SharedString::from),
            };
            let (time, took) = when(r.started_ms, r.ended_ms, running, now_ms);
            let rule_above = review && previous_round.is_some_and(|p| p != r.round);
            previous_round = Some(r.round);
            let mut lines = if r.role == Some(Role::Reviewer) {
                points(&issue.reviews, r.round)
            } else {
                Vec::new()
            };
            lines.extend(
                issue
                    .notes
                    .iter()
                    .filter(|n| {
                        n.by.is_some()
                            && n.by == r.agent
                            && inside(n.at_ms, r.started_ms, r.ended_ms)
                    })
                    .filter_map(|n| note_line(n, &lines))
                    .collect::<Vec<_>>(),
            );
            RunRowFacts {
                agent: r
                    .agent
                    .as_ref()
                    .filter(|id| {
                        running
                            && issue
                                .agents
                                .iter()
                                .any(|a| a.id == id.0 && a.state != StateWord::Ended)
                    })
                    .map(|id| s(id.0.clone())),
                id: s(format!("{key}-{n}")),
                stage: s(name),
                stage_name: s(name),
                lead,
                runtime: r.runtime.clone().map(SharedString::from),
                who,
                differs: stage_model.and_then(|m| differs(r.model.as_ref(), r.effort.as_ref(), m)),
                details: run_details(
                    r.machine.as_ref().map(|m| m.0.as_str()),
                    r.model.as_deref(),
                    r.effort.as_deref(),
                    r.started_ms,
                    r.ended_ms,
                ),
                time,
                took,
                started_ms: r.started_ms,
                rule_above,
                lines,
            }
        })
        .collect()
}

fn loop_card(issue: &CardIssue, read: &[StageRuns], now_ms: u64) -> StagesCardFacts {
    let runs_of = |word: StageWord| -> Vec<&Run> {
        read.iter()
            .filter(|sr| StageWord::from(sr.stage) == word)
            .flat_map(|sr| sr.runs.iter())
            .collect()
    };
    let current = LOOP.iter().position(|w| *w == issue.stage);
    let next = next_of(issue.stage);
    let mut stages = Vec::new();
    for (i, word) in LOOP.into_iter().enumerate() {
        let name = loop_name(word);
        let key = s(word.name());
        let runs = runs_of(word);
        if runs.is_empty()
            && matches!(word, StageWord::Fixing | StageWord::Arbitration)
            && rank(issue.stage) > rank(StageWord::InReview)
        {
            continue;
        }
        let last = runs.last().copied();
        let review = matches!(word, StageWord::InReview | StageWord::Arbitration);
        let is_current = current == Some(i);
        let agent = issue
            .agents
            .iter()
            .find(|a| is_current && role_stage(&a.role, issue.stage) == Some(word));
        let look = if is_current {
            match agent.map(|a| a.state) {
                Some(StateWord::Blocked | StateWord::Errored) => {
                    SquareLook::Needs { sent_back: false }
                }
                _ if issue.stopped => SquareLook::Needs { sent_back: false },
                Some(StateWord::Idle) => SquareLook::AtWork { idle: true },
                Some(_) => SquareLook::AtWork { idle: false },
                None if last.is_some_and(|r| r.end == RunEnd::Running) => {
                    SquareLook::AtWork { idle: false }
                }
                None => SquareLook::Next(i as u32 + 1),
            }
        } else if !runs.is_empty() || passed(word, issue.stage) {
            SquareLook::Done
        } else if Some(word) == next {
            SquareLook::Next(i as u32 + 1)
        } else {
            SquareLook::Waiting(i as u32 + 1)
        };
        let round = runs.iter().map(|r| r.round).max().unwrap_or(0);
        let round = (round >= 2).then(|| {
            let why = match word {
                StageWord::Fixing => format!("round {round}: review round {round} said REVISE"),
                _ => format!("round {round}: round {} said REVISE", round - 1),
            };
            (round, s(why))
        });
        let detail = last.map(|run| run_summary(run, runs.len(), review, now_ms));
        let checks_failed = is_current
            && matches!(word, StageWord::Merging | StageWord::InReview)
            && issue.checks_ok == Some(false);
        let end = if let Some(a) = agent {
            RowEnd::Working {
                state: agent_state(a.state),
                since: a.since_ms.map(clock),
            }
        } else if checks_failed {
            RowEnd::Problem(s("checks failed"))
        } else if let Some(word) = last.and_then(|r| end_word(&r.end)) {
            RowEnd::Problem(word)
        } else if let Some(verdict) = last.filter(|_| review).and_then(|r| r.verdict) {
            RowEnd::Verdict {
                passed: verdict == RunVerdict::Approve,
            }
        } else {
            RowEnd::Nothing
        };
        let run_facts = loop_run_facts(issue, &runs, name, word.name(), review, now_ms);
        stages.push(CardStage {
            row: StageRowFacts {
                key,
                name: s(name),
                stage: s(name),
                look,
                color: None,
                waiting: matches!(look, SquareLook::Waiting(_)),
                round,
                runtime: last.and_then(|r| r.runtime.clone()).map(SharedString::from),
                detail,
                end,
                stop: agent.map(|a| s(a.id.clone())),
                pull: (word == StageWord::Merging)
                    .then(|| issue.pull.clone())
                    .flatten()
                    .map(|p| RowPull {
                        number: s(p.number),
                        url: p.url.map(SharedString::from),
                    }),
            },
            runs: run_facts,
        });
    }
    StagesCardFacts {
        stages,
        ..StagesCardFacts::default()
    }
}

/// A workflow stage's key and its name, from the JSON the client kept: `{"key":"plan"}`, a
/// `name` beside it, or a bare string.
fn stage_key(value: &serde_json::Value) -> Option<(String, String)> {
    if let Some(key) = value.as_str() {
        return Some((key.to_string(), key.to_string()));
    }
    let key = value
        .get("key")
        .or_else(|| value.get("name"))?
        .as_str()?
        .to_string();
    let name = value
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or(&key)
        .to_string();
    Some((key, name))
}

/// The keys of a kept workflow's stages, in its order.
pub fn workflow_keys(workflow: &IssueWorkflow) -> Vec<(String, String)> {
    workflow
        .stages
        .iter()
        .flat_map(|s| s.to_values())
        .filter_map(|s| stage_key(&s))
        .collect()
}

/// Which run of its stage each step was in, from 1: an unbroken stretch of the stage's steps in
/// start order, so a review's reviewers and arbiter of one round share it.
pub fn stage_rounds(steps: &[IssueStep]) -> Vec<u32> {
    let mut order: Vec<usize> = (0..steps.len()).collect();
    order.sort_by_key(|i| (steps[*i].started_ms, steps[*i].step));
    let mut rounds = vec![0; steps.len()];
    let mut counts: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    let mut last: Option<&str> = None;
    for i in order {
        let stage = steps[i].stage.as_str();
        if last != Some(stage) {
            *counts.entry(stage).or_default() += 1;
        }
        rounds[i] = counts[stage];
        last = Some(stage);
    }
    rounds
}

/// Whether a step's seat is an arbiter's.
fn is_arbiter(step: &IssueStep) -> bool {
    step.seat
        .as_deref()
        .is_some_and(|s| s.starts_with("arbiter"))
}

/// The verdict a finished step's result note gives: true for PASS or APPROVE.
fn step_verdict(step: &IssueStep, notes: &[NoteLine]) -> Option<bool> {
    let Some(StepResult::Note(id)) = &step.result else {
        return None;
    };
    let text = &notes.iter().find(|n| &n.id == id)?.text;
    if is_arbiter(step) {
        ruling_of(text)
    } else {
        verdict_of(text)
    }
}

fn step_end_word(result: &Option<StepResult>) -> Option<SharedString> {
    match result {
        Some(StepResult::Stopped(())) => Some(s("stopped by you")),
        Some(StepResult::Failed(why)) => Some(s(format!("failed, {why}"))),
        Some(StepResult::Lost(())) => Some(s("lost")),
        Some(StepResult::Replaced(by)) => Some(s(format!("replaced by {by}"))),
        Some(StepResult::Done(()) | StepResult::Note(_)) | None => None,
    }
}

/// Whether a kept workflow has stopped at its `until`: it runs by itself, and its stop stage is
/// the last one done.
pub fn at_stop(workflow: &IssueWorkflow, steps: &[IssueStep]) -> bool {
    let Some(until) = workflow.until.as_deref() else {
        return false;
    };
    let keys = workflow_keys(workflow);
    let Some(at) = keys.iter().position(|(k, _)| k == until) else {
        return false;
    };
    let done = |key: &str| {
        let mine: Vec<&IssueStep> = steps.iter().filter(|st| st.stage == key).collect();
        !mine.is_empty() && mine.iter().all(|st| st.ended_ms.is_some())
    };
    workflow.runs
        && done(until)
        && keys[at + 1..]
            .iter()
            .all(|(k, _)| steps.iter().all(|st| &st.stage != k))
}

/// The `set_workflow` a click on the switch sends: `runs` turned over, or at its stop the stop
/// cleared so it runs on to the end; `expect` is the kept workflow's `at_ms`.
pub fn switch_command(workflow: &IssueWorkflow, stopped: bool, now_ms: u64) -> Command {
    Command::SetWorkflow {
        force: false,
        issue: workflow.issue.clone(),
        stages: workflow.stages.as_ref().map(|s| s.to_values()),
        planned: workflow.planned,
        runs: if stopped { true } else { !workflow.runs },
        until: if stopped {
            None
        } else {
            workflow.until.clone()
        },
        at_ms: now_ms.max(workflow.at_ms.saturating_add(1)),
        expect: Some(workflow.at_ms),
    }
}

/// The workflow as the switch's command sets it.
pub fn switched(workflow: &IssueWorkflow, command: &Command) -> IssueWorkflow {
    match command {
        Command::SetWorkflow {
            runs, until, at_ms, ..
        } => IssueWorkflow {
            runs: *runs,
            until: until.clone(),
            at_ms: *at_ms,
            ..workflow.clone()
        },
        _ => workflow.clone(),
    }
}

fn workflow_card(
    issue: &CardIssue,
    workflow: &IssueWorkflow,
    steps: &[IssueStep],
    now_ms: u64,
) -> StagesCardFacts {
    let keys = workflow_keys(workflow);
    let rounds = stage_rounds(steps);
    let mut next_given = false;
    let mut stages = Vec::new();
    for (i, (key, name)) in keys.iter().enumerate() {
        let mut mine: Vec<(usize, &IssueStep)> = steps
            .iter()
            .enumerate()
            .filter(|(_, st)| &st.stage == key)
            .collect();
        mine.sort_by_key(|(_, st)| (st.started_ms, st.step));
        let last = mine.last().map(|(n, st)| (rounds[*n], *st));
        let review = key.contains("review");
        let merge = key.starts_with("merg");
        let running = last.is_some_and(|(_, st)| st.ended_ms.is_none());
        let verdict = last
            .filter(|_| review)
            .and_then(|(_, st)| step_verdict(st, &issue.notes));
        let problem = last.and_then(|(_, st)| step_end_word(&st.result));
        let look = match last {
            Some(_) if running => SquareLook::AtWork { idle: false },
            Some(_) if problem.is_some() => SquareLook::Needs { sent_back: false },
            Some(_) if verdict == Some(false) => SquareLook::Needs { sent_back: true },
            Some(_) => SquareLook::Done,
            None if !next_given => {
                next_given = true;
                SquareLook::Next(i as u32 + 1)
            }
            None => SquareLook::Waiting(i as u32 + 1),
        };
        let who_of = |st: &IssueStep| st.agent.clone().or_else(|| st.seat.clone());
        let detail = last.map(|(round, st)| {
            let who = who_of(st);
            if running {
                let parts: Vec<String> =
                    [who, Some(format!("started {}", ago(now_ms, st.started_ms)))]
                        .into_iter()
                        .flatten()
                        .collect();
                return s(parts.join(" \u{b7} "));
            }
            if let (true, Some(passed)) = (review, verdict) {
                let word = match (passed, is_arbiter(st)) {
                    (true, true) => "APPROVE",
                    (true, false) => "PASS",
                    (false, true) => "FIX",
                    (false, false) => "REVISE",
                };
                let from = who.map(|w| format!(" from {w}")).unwrap_or_default();
                return s(if round >= 2 {
                    format!("{word}{from}")
                } else {
                    format!("round {round} \u{b7} {word}{from}")
                });
            }
            let parts: Vec<String> = [
                (mine.len() > 1).then(|| format!("run {}", mine.len())),
                who,
                Some(st.machine.0.clone()),
                Some(span(st.started_ms, st.ended_ms)),
            ]
            .into_iter()
            .flatten()
            .collect();
            s(parts.join(" \u{b7} "))
        });
        let round = last.map(|(r, _)| r).filter(|r| *r >= 2).map(|r| {
            let r = u8::try_from(r).unwrap_or(u8::MAX);
            (
                r,
                s(format!(
                    "round {r}: {name} ran again after the stages after it"
                )),
            )
        });
        let checks_failed = merge && look != SquareLook::Done && issue.checks_ok == Some(false);
        let end = if running {
            RowEnd::Working {
                state: AgentState::Working,
                since: last.map(|(_, st)| clock(st.started_ms)),
            }
        } else if checks_failed {
            RowEnd::Problem(s("checks failed"))
        } else if let Some(word) = problem {
            RowEnd::Problem(word)
        } else if let Some(passed) = verdict {
            RowEnd::Verdict { passed }
        } else {
            RowEnd::Nothing
        };
        let stage_model = last.map(|(_, st)| (st.model.as_ref(), st.effort.as_ref()));
        let mut previous_round = None;
        let runs = mine
            .iter()
            .enumerate()
            .map(|(n, (at, st))| {
                let round = rounds[*at];
                let going = st.ended_ms.is_none();
                let passed = if review {
                    step_verdict(st, &issue.notes)
                } else {
                    None
                };
                let lead = match (going, passed, &st.result) {
                    (true, _, _) => RunLead::Number(n as u32 + 1),
                    (_, Some(true), _) => RunLead::Square(SquareLook::Done),
                    (_, Some(false), _) => RunLead::Square(SquareLook::Needs { sent_back: true }),
                    (_, None, Some(StepResult::Note(_))) => RunLead::Square(SquareLook::Done),
                    _ => RunLead::Square(SquareLook::Needs { sent_back: false }),
                };
                let who = who_of(st).map(|w| {
                    if is_arbiter(st) {
                        s(format!("arbiter \u{b7} {w}"))
                    } else {
                        s(w)
                    }
                });
                let (time, took) = when(st.started_ms, st.ended_ms, going, now_ms);
                let rule_above = review && previous_round.is_some_and(|p| p != round);
                previous_round = Some(round);
                let mut lines = if review && !is_arbiter(st) {
                    points(&issue.reviews, u8::try_from(round).unwrap_or(u8::MAX))
                } else {
                    Vec::new()
                };
                let result = match &st.result {
                    Some(StepResult::Note(id)) => Some(id.as_str()),
                    _ => None,
                };
                lines.extend(
                    issue
                        .notes
                        .iter()
                        .filter(|note| {
                            Some(note.id.as_str()) == result
                                || (note.stage.as_deref() == Some(key.as_str())
                                    && note.at_ms != 0
                                    && inside(note.at_ms, st.started_ms, st.ended_ms))
                        })
                        .filter_map(|n| note_line(n, &lines))
                        .collect::<Vec<_>>(),
                );
                RunRowFacts {
                    agent: st
                        .agent
                        .as_ref()
                        .filter(|id| {
                            going
                                && issue
                                    .agents
                                    .iter()
                                    .any(|a| &a.id == *id && a.state != StateWord::Ended)
                        })
                        .cloned()
                        .map(s),
                    id: s(format!("{key}-{n}")),
                    stage: s(key.clone()),
                    stage_name: s(name.clone()),
                    lead,
                    runtime: st.runtime.clone().map(SharedString::from),
                    who,
                    differs: stage_model
                        .and_then(|m| differs(st.model.as_ref(), st.effort.as_ref(), m)),
                    details: run_details(
                        Some(&st.machine.0),
                        st.model.as_deref(),
                        st.effort.as_deref(),
                        st.started_ms,
                        st.ended_ms,
                    ),
                    time,
                    took,
                    started_ms: st.started_ms,
                    rule_above,
                    lines,
                }
            })
            .collect();
        stages.push(CardStage {
            row: StageRowFacts {
                key: s(key.clone()),
                name: s(name.clone()),
                stage: s(key.clone()),
                look,
                color: None,
                waiting: matches!(look, SquareLook::Waiting(_)),
                round,
                runtime: last
                    .and_then(|(_, st)| st.runtime.clone())
                    .map(SharedString::from),
                detail,
                end,
                stop: None,
                pull: merge
                    .then(|| issue.pull.clone())
                    .flatten()
                    .map(|p| RowPull {
                        number: s(p.number),
                        url: p.url.map(SharedString::from),
                    }),
            },
            runs,
        });
    }
    let stopped = at_stop(workflow, steps);
    let next = stages
        .iter()
        .find(|st| st.row.look != SquareLook::Done)
        .map(|st| st.row.stage.clone());
    let (look, stage, tip) = if stopped {
        let until = workflow.until.clone().unwrap_or_default();
        (
            SwitchLook::Stopped,
            s(until.clone()),
            s(format!(
                "Stopped after {until}. A click runs it on to the end."
            )),
        )
    } else if workflow.runs {
        (
            SwitchLook::Runs,
            next.unwrap_or_default(),
            s(
                "Runs by itself: each stage starts once the one before it is done. A click makes \
               it wait for you.",
            ),
        )
    } else {
        (
            SwitchLook::Waits,
            next.unwrap_or_default(),
            s("Waits for you to start each stage. A click makes it run by itself."),
        )
    };
    StagesCardFacts {
        switch: Some(SwitchFacts { look, stage, tip }),
        stages,
        ..StagesCardFacts::default()
    }
}

/// How often an open pane reads its card again at most.
pub const READ_EVERY: Duration = Duration::from_secs(1);

/// What the card does next about reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Read now.
    Send,
    /// Read once this has passed.
    Wait(Duration),
    /// Nothing.
    Nothing,
}

/// When an open pane's card reads: on open; again when the issue changed, at most once every
/// [`READ_EVERY`], a change inside it arming one read at its end; never while nothing changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reads {
    sent: Option<Instant>,
    armed: bool,
}

impl Reads {
    /// The pane opened at `now`: it reads.
    pub fn open(&mut self, now: Instant) -> Next {
        self.armed = false;
        self.sent = Some(now);
        Next::Send
    }

    /// The issue changed at `now`: a read, or one armed for the end of the second.
    pub fn changed(&mut self, now: Instant) -> Next {
        if self.armed {
            return Next::Nothing;
        }
        match self.sent {
            Some(sent) if now.saturating_duration_since(sent) < READ_EVERY => {
                self.armed = true;
                Next::Wait(READ_EVERY - now.saturating_duration_since(sent))
            }
            _ => {
                self.sent = Some(now);
                Next::Send
            }
        }
    }

    /// The armed read's time came at `now`.
    pub fn due(&mut self, now: Instant) -> Next {
        if !self.armed {
            return Next::Nothing;
        }
        self.armed = false;
        self.sent = Some(now);
        Next::Send
    }

    /// The pane shut: an armed read is dropped.
    pub fn shut(&mut self) {
        self.armed = false;
    }
}

/// The issue a read answers for, so a reply for another is not taken as its.
pub fn workflow_of(workflows: Vec<IssueWorkflow>, issue: &IssueId) -> Option<IssueWorkflow> {
    workflows
        .into_iter()
        .find(|w| &w.issue == issue && w.stages.as_ref().is_some_and(|s| !s.is_empty()))
}
