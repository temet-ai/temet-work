//! Scores of issues and of the steps that worked on them, read from what people
//! decided: merges, overturns, moves, re-runs, corrections and reverts. They are
//! a fold over the timed log ([`Scorer::apply`]) through a private [`World`].

use std::collections::{BTreeMap, BTreeSet};

use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, IssueId, ProjectId};
use crate::model::{
    DecisionKind, IssueStep, LandedCommit, Note, Outcome, PointState, Review, Role, SessionRead,
    Stage, StepKind, StepResult,
};
use crate::stream::Stream;
use crate::world::World;

/// How long after its merge a revert still marks an issue reverted: 14 days.
pub const REVERT_WINDOW_MS: u64 = 14 * 86_400_000;

/// The z of a 95% interval.
const Z: f64 = 1.96;

/// Phrases, in lower case, that mark a review point as judging the plan or the
/// issue text rather than the change.
const SETTLED_BY_PLAN: [&str; 3] = [
    "the plan sanctions it",
    "the plan departs from the issue",
    "plan does not match the issue",
];

/// What a step is, as its scores read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Work: a plan, a change, a fix; a loop refiner or author.
    Work,
    /// A review: a step whose note opens with a verdict, or a loop reviewer.
    Review,
    /// An arbiter: a step whose note opens with a ruling, or a loop arbiter.
    Arbiter,
    /// A command step, counted per stage only.
    Command,
}

impl Kind {
    /// The kind in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Review => "review",
            Self::Arbiter => "arbiter",
            Self::Command => "command",
        }
    }
}

/// Which step: a client's step by its number, or a loop agent.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepKey {
    /// A step of the issue's workflow.
    Step(u32),
    /// A loop agent that worked on the issue.
    Agent(AgentId),
}

/// A verdict or ruling and what came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    /// Whether it passed the change: a PASS, an approval, a ruling to approve.
    pub pass: bool,
    /// What came of it ([`crate::model::Outcome`]); none while its issue settled nothing.
    pub outcome: Option<Outcome>,
    /// Whether it passed a change that merged and whose merge was reverted
    /// within [`REVERT_WINDOW_MS`]; none when its issue's
    /// [`IssueScore::reverted`] is.
    pub reverted: Option<bool>,
}

/// One issue's scores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueScore {
    /// The issue.
    pub issue: IssueId,
    /// Its project.
    pub project: ProjectId,
    /// The stages its steps ran, in first-run order, joined with ` -> `;
    /// `loop` for an issue no step ran on.
    pub workflow: String,
    /// When its first event was logged, in milliseconds since 1970.
    pub first_ms: u64,
    /// Whether it is done.
    pub done: bool,
    /// Whether it merged: the loop merged it, or a commit that landed has a
    /// pull request that is its own or closes it. None when the loop did not
    /// merge it and it was done before its project's first [`Event::Landed`].
    pub merged: Option<bool>,
    /// Whether a revert of a commit that merged it landed within
    /// [`REVERT_WINDOW_MS`] of that commit, by committer times. None when
    /// its merge commit cannot be known.
    pub reverted: Option<bool>,
    /// The steps started, by stage; a loop agent's stage is its role.
    pub steps: BTreeMap<String, u32>,
    /// The steps that ended lost, stopped or failed.
    pub lost: u32,
    /// Review rounds, by review stage; the loop's are under `review`.
    pub rounds: BTreeMap<String, u32>,
    /// Failed CI runs, and re-runs of work steps nothing else explains.
    pub ci_failures: u32,
    /// The steps up its author took ([`crate::model::Issue::escalations`]).
    pub escalations: u32,
    /// A person's overturns: of decisions, and of step rulings by a re-run.
    pub overturns: u32,
    /// A person's moves of it to another stage.
    pub moves: u32,
    /// Steps a person asked to run again.
    pub again: u32,
    /// The corrections a person made in its steps' sessions; none when no
    /// step's session was found.
    pub corrections: Option<u32>,
    /// From its first event to the event that made it done; none while open.
    pub wall_ms: Option<u64>,
    /// The tokens its loop agents used, where their ends recorded them, and
    /// its steps' sessions used, where their reads gave them.
    pub tokens: Option<u64>,
    /// What its loop agents cost, in cents, where recorded.
    pub cost_cents: Option<u64>,
    /// The corpus size in tokens at each step's start, in start order, for
    /// each step whose manifest was read.
    pub corpus_tokens: Vec<u64>,
    /// The review points its steps repeated from an earlier round.
    pub repeated_points: u32,
    /// The review points its steps made on what the approved plan settled.
    pub settled_points: u32,
    /// The rulings its steps gave on work unchanged since the ruling before.
    pub unchanged_rulings: u32,
    /// The most times one step's session wrote to one file; none when no step's
    /// read gave it.
    pub rewrites: Option<u32>,
    /// The time its steps' sessions waited, in milliseconds; none when no
    /// step's read gave it.
    pub waited_ms: Option<u64>,
}

/// One step's scores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepScore {
    pub refusals: u32,
    /// Its issue.
    pub issue: IssueId,
    /// Its issue's project.
    pub project: ProjectId,
    /// Which step.
    pub step: StepKey,
    /// Its stage: the workflow's stage name, or a loop agent's role.
    pub stage: String,
    /// What it is.
    pub kind: Kind,
    /// The key of its brief; none when none was recorded.
    pub brief: Option<String>,
    /// `runtime/model/effort` ([`agent_key`]).
    pub agent: String,
    /// The lesson arm its session was in; none when not recorded.
    pub lessons: Option<String>,
    /// The hash of its corpus manifest ([`corpus_key`]); none until read.
    pub corpus: Option<String>,
    /// Its corpus manifest's size in tokens at its start; none until read.
    pub corpus_tokens: Option<u64>,
    /// Its issue's workflow.
    pub workflow: String,
    /// When it started, in milliseconds since 1970.
    pub started_ms: u64,
    /// Work: whether the first round (or ruling) on it passed; none when none
    /// judged it, and for a loop refiner, which has no plan review.
    pub accepted_first: Option<bool>,
    /// Work: the review rounds its issue needed after it.
    pub rounds_after: Option<u32>,
    /// Work: the CI failures of its work.
    pub ci_failures: Option<u32>,
    /// Review: its verdicts, one for a step and one per round for a loop
    /// reviewer.
    pub verdicts: Vec<Judged>,
    /// Arbiter: its rulings.
    pub rulings: Vec<Judged>,
    /// The corrections a person made in its session; none when its session
    /// was not found, and for a loop agent.
    pub corrections: Option<u32>,
    /// The instruction files of its manifest, each `path@sha` (first 12 hex
    /// digits); empty until its manifest is read.
    pub pieces: Vec<String>,
    /// Review: the points it repeated from an earlier round, or kept open.
    pub repeated_points: Option<u32>,
    /// Review: the points it made on what the approved plan settled
    /// ([`SETTLED_BY_PLAN`]).
    pub settled_points: Option<u32>,
    /// Arbiter: the rulings it gave on work with the same head as the ruling
    /// before; none counted when no head was recorded.
    pub unchanged_rulings: Option<u32>,
    /// The tokens its session used, where recorded.
    pub tokens: Option<u64>,
    /// The most times its session wrote to one file, where recorded.
    pub rewrites: Option<u32>,
    /// The milliseconds its session waited, where recorded.
    pub waited_ms: Option<u64>,
}

/// A loop agent's start, as logged.
#[derive(Clone, Debug)]
struct LoopStart {
    agent: AgentId,
    issue: IssueId,
    role: Role,
    pos: u64,
    at_ms: u64,
    brief: Option<String>,
    runtime: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

/// A loop review round as it was recorded.
#[derive(Clone, Debug)]
struct ReviewSeen {
    pos: u64,
    run: usize,
    round: u8,
    approve: bool,
}

/// What the scorer keeps of an issue beside the world.
#[derive(Clone, Debug, Default)]
struct Track {
    first_ms: Option<u64>,
    done_ms: Option<u64>,
    moves: u32,
    ci_failed: Vec<u64>,
    reviews: Vec<ReviewSeen>,
    runs: Vec<Vec<Review>>,
    escalations: u32,
    escalations_seen: usize,
    pulls: BTreeSet<(ProjectId, String)>,
}

/// Each step's result note, by issue and step: its note, or the newest
/// note that replaces it.
fn texts(world: &World) -> BTreeMap<(IssueId, u32), &Note> {
    let mut newest: BTreeMap<&str, &crate::model::Note> = BTreeMap::new();
    for n in world.notes.values() {
        if let Some(old) = n.replaces.as_deref() {
            let e = newest.entry(old).or_insert(n);
            if n.at > e.at {
                *e = n;
            }
        }
    }
    let resolve = |id: &str| {
        let mut id = id;
        let mut hops = 0;
        while let Some(n) = newest.get(id)
            && hops < 64
        {
            id = n.id.as_str();
            hops += 1;
        }
        world.notes.get(id)
    };
    world
        .steps
        .iter()
        .filter(|(_, s)| s.by_loop.is_none())
        .filter_map(|(k, s)| match &s.result {
            Some(StepResult::Note(id)) => resolve(id).map(|t| (k.clone(), t)),
            _ => None,
        })
        .collect()
}

/// The stages, by project, any of whose steps' notes open with a verdict.
fn verdict_stages(
    world: &World,
    texts: &BTreeMap<(IssueId, u32), &Note>,
) -> BTreeSet<(ProjectId, String)> {
    world
        .steps
        .iter()
        .filter(|(k, _)| texts.get(k).is_some_and(|n| verdict_of(&n.text).is_some()))
        .map(|((i, _), s)| (i.project.clone(), s.stage.clone()))
        .collect()
}

struct Read<'a> {
    s: &'a IssueStep,
    kind: Kind,
    verdict: Option<bool>,
    ruling: Option<bool>,
}
fn read_steps<'a>(
    steps: &[&'a IssueStep],
    texts: &BTreeMap<(IssueId, u32), &Note>,
    verdict_stages: &BTreeSet<(ProjectId, String)>,
) -> Vec<Read<'a>> {
    steps
        .iter()
        .map(|s| {
            let text = texts
                .get(&(s.issue.clone(), s.step))
                .map(|n| n.text.as_str());
            let verdict = text.and_then(verdict_of);
            let ruling = text.and_then(ruling_of);
            let kind = if s.kind == StepKind::Command {
                Kind::Command
            } else if verdict.is_some() {
                Kind::Review
            } else if ruling.is_some() {
                Kind::Arbiter
            } else if text.is_none()
                && verdict_stages.contains(&(s.issue.project.clone(), s.stage.clone()))
            {
                Kind::Review
            } else {
                Kind::Work
            };
            Read {
                s,
                kind,
                verdict,
                ruling,
            }
        })
        .collect()
}

fn completed_work(read: &[Read<'_>]) -> BTreeSet<(u64, u32)> {
    read.iter()
        .filter(|r| r.kind == Kind::Work && matches!(r.s.result, Some(StepResult::Note(_))))
        .filter_map(|r| Some((r.s.ended_ms?, r.s.step)))
        .collect()
}

fn judged_by(work: &BTreeSet<(u64, u32)>, r: &Read<'_>) -> Option<u32> {
    work.range(..=(r.s.started_ms, u32::MAX))
        .next_back()
        .map(|&(_, step)| step)
}

/// Completed client review rounds, counting seats judging the same step once.
pub(crate) fn client_rounds(world: &World) -> BTreeMap<IssueId, BTreeMap<String, u64>> {
    let mut steps = BTreeMap::<_, Vec<_>>::new();
    for s in world.steps.values().filter(|s| {
        s.by_loop.is_none()
            && world
                .issues
                .get(&s.issue)
                .is_some_and(|i| i.stage != crate::model::Stage::Done)
    }) {
        steps.entry(&s.issue).or_default().push(s);
    }
    if steps.is_empty() {
        return BTreeMap::new();
    }
    let texts = texts(world);
    let stages = verdict_stages(world, &texts);
    let mut by_issue = BTreeMap::new();
    for (issue, steps) in steps {
        let read = read_steps(&steps, &texts, &stages);
        let work = completed_work(&read);
        let mut rounds = BTreeSet::new();
        for r in &read {
            if r.verdict.is_some()
                && let Some(w) = judged_by(&work, r)
            {
                rounds.insert((&r.s.stage, w));
            }
        }
        let mut counts = BTreeMap::new();
        for (stage, _) in rounds {
            *counts.entry(stage.clone()).or_default() += 1;
        }
        if !counts.is_empty() {
            by_issue.insert(issue.clone(), counts);
        }
    }
    by_issue
}

/// The fold of the log into scores.
#[derive(Clone, Debug)]
pub struct Scorer {
    world: World,
    pos: u64,
    dropped: usize,
    tracks: BTreeMap<IssueId, Track>,
    starts: Vec<LoopStart>,
    landed: BTreeMap<(ProjectId, String), LandedCommit>,
    /// When each project's first [`Event::Landed`] was logged: its commits
    /// are known from then on.
    first_landed: BTreeMap<ProjectId, u64>,
}

impl Scorer {
    /// A scorer whose private world has `catalog`, the build's: escalations
    /// are worked out with it as the loop worked them out.
    pub fn new(catalog: BTreeMap<String, crate::settings::Choice>) -> Self {
        Self {
            world: World {
                catalog,
                ..World::default()
            },
            pos: 0,
            dropped: 0,
            tracks: BTreeMap::new(),
            starts: Vec::new(),
            landed: BTreeMap::new(),
            first_landed: BTreeMap::new(),
        }
    }

    /// Applies one event logged at `at_ms`. The private world's effects are
    /// dropped: what is returned, the effects passed on, is always empty.
    pub fn apply(&mut self, at_ms: u64, event: &Event) -> Vec<Effect> {
        self.pos += 1;
        let effects = self.world.apply_at(at_ms, event);
        self.dropped += effects
            .iter()
            .filter(|e| matches!(e, Effect::StartAgent { .. } | Effect::Investigate { .. }))
            .count();
        let touched = match event {
            Event::IssueSynced { issue, .. } => Some(issue.clone()),
            _ => match self.world.stream(event) {
                Stream::Issue(i) => Some(i),
                _ => None,
            },
        };
        match event {
            Event::AgentStarted {
                agent,
                role,
                issue: Some(issue),
                runtime,
                model,
                effort,
                brief,
                ..
            } if matches!(
                role,
                Role::Refiner | Role::Author | Role::Reviewer | Role::Arbiter
            ) && self
                .world
                .agents
                .get(agent)
                .is_none_or(|a| a.discussion.is_none()) =>
            {
                self.starts.push(LoopStart {
                    agent: agent.clone(),
                    issue: issue.clone(),
                    role: *role,
                    pos: self.pos,
                    at_ms,
                    brief: brief.clone(),
                    runtime: runtime.clone(),
                    model: model.clone(),
                    effort: effort.clone(),
                });
            }
            Event::Landed {
                project, commits, ..
            } => {
                self.first_landed.entry(project.clone()).or_insert(at_ms);
                for c in commits {
                    self.landed
                        .entry((project.clone(), c.commit.clone()))
                        .or_insert_with(|| c.clone());
                }
            }
            _ => {}
        }
        if let Some(issue) = touched {
            self.track(at_ms, event, &issue);
        }
        Vec::new()
    }

    /// How many agent-starting effects the private world asked for and the
    /// scorer dropped.
    pub fn dropped_starts(&self) -> usize {
        self.dropped
    }

    fn track(&mut self, at_ms: u64, event: &Event, issue: &IssueId) {
        let pos = self.pos;
        let t = self.tracks.entry(issue.clone()).or_default();
        t.first_ms.get_or_insert(at_ms);
        match event {
            Event::StageMoved { .. } | Event::Moved { .. } => t.moves += 1,
            Event::ChecksFinished {
                passed: false,
                failing,
                on_main,
                ..
            } if on_main.is_empty() || !failing.is_empty() => t.ci_failed.push(pos),
            _ => {}
        }
        let Some(i) = self.world.issues.get(issue) else {
            return;
        };
        match (i.stage == Stage::Done, t.done_ms) {
            (true, None) => t.done_ms = Some(at_ms),
            (false, Some(_)) => t.done_ms = None,
            _ => {}
        }
        let n = i.escalations.len();
        if n > t.escalations_seen {
            t.escalations += u32::try_from(n - t.escalations_seen).unwrap_or(u32::MAX);
        }
        t.escalations_seen = n;
        for (p, n) in &i.pulls {
            t.pulls.insert((p.clone(), n.clone()));
        }
        if t.runs.is_empty() {
            t.runs.push(Vec::new());
        }
        let last = t.runs.len() - 1;
        if i.reviews.len() < t.runs[last].len() {
            if matches!(event, Event::Moved { .. } | Event::Refined { .. }) {
                for r in t.runs[last]
                    .iter_mut()
                    .filter(|r| r.approve && r.outcome.is_none())
                {
                    r.outcome = Some(Outcome::SentBack);
                }
            }
            t.runs.push(i.reviews.clone());
            let run = t.runs.len() - 1;
            for r in &i.reviews {
                t.reviews.push(ReviewSeen {
                    pos,
                    run,
                    round: r.round,
                    approve: r.approve,
                });
            }
        } else {
            for r in &i.reviews[t.runs[last].len()..] {
                t.reviews.push(ReviewSeen {
                    pos,
                    run: last,
                    round: r.round,
                    approve: r.approve,
                });
            }
            t.runs[last] = i.reviews.clone();
        }
    }

    /// The scores of every issue the log names, by issue.
    pub fn issues(&self) -> Vec<IssueScore> {
        self.score().0
    }

    /// The scores of every step and loop agent, by issue and start.
    pub fn steps(&self) -> Vec<StepScore> {
        self.score().1
    }

    /// Both, worked out once.
    pub fn score(&self) -> (Vec<IssueScore>, Vec<StepScore>) {
        let texts = texts(&self.world);
        let verdict_stages = verdict_stages(&self.world, &texts);
        let mut issues = Vec::new();
        let mut steps = Vec::new();
        for (id, t) in &self.tracks {
            let Some(first_ms) = t.first_ms else { continue };
            let (issue, mut s) = self.score_issue(id, t, first_ms, &texts, &verdict_stages);
            issues.push(issue);
            steps.append(&mut s);
        }
        (issues, steps)
    }

    /// Whether `id` merged and whether its merge was reverted, each none when
    /// the log cannot tell.
    fn merged_and_reverted(&self, id: &IssueId, t: &Track) -> (Option<bool>, Option<bool>) {
        let seen = self
            .first_landed
            .get(&id.project)
            .is_some_and(|first| t.done_ms.is_none_or(|done| done >= *first));
        let loop_merged = self
            .world
            .issues
            .get(id)
            .is_some_and(|i| i.has_merged || i.closed_by_loop);
        let linked: Vec<(&ProjectId, &LandedCommit)> = self
            .landed
            .iter()
            .filter(|((p, _), c)| {
                c.landed
                    && (c
                        .pull
                        .as_ref()
                        .is_some_and(|n| t.pulls.contains(&(p.clone(), n.clone())))
                        || (*p == id.project && c.closes.iter().any(|n| n.to_string() == id.key)))
            })
            .map(|((p, _), c)| (p, c))
            .collect();
        let reverted = linked.iter().any(|(p, m)| {
            self.landed.iter().any(|((q, _), r)| {
                q == *p
                    && r.reverts.contains(&m.commit)
                    && r.at_ms >= m.at_ms
                    && r.at_ms - m.at_ms <= REVERT_WINDOW_MS
            })
        });
        if !linked.is_empty() {
            (Some(true), Some(reverted))
        } else if loop_merged {
            (Some(true), seen.then_some(false))
        } else {
            (seen.then_some(false), seen.then_some(false))
        }
    }

    fn score_issue(
        &self,
        id: &IssueId,
        t: &Track,
        first_ms: u64,
        texts: &BTreeMap<(IssueId, u32), &Note>,
        verdict_stages: &BTreeSet<(ProjectId, String)>,
    ) -> (IssueScore, Vec<StepScore>) {
        let (merged, reverted) = self.merged_and_reverted(id, t);
        let done = self
            .world
            .issues
            .get(id)
            .is_some_and(|i| i.stage == Stage::Done);
        let mut issue_steps: Vec<&IssueStep> = self
            .world
            .steps_on(id)
            .filter(|s| s.by_loop.is_none())
            .collect();
        issue_steps.sort_by_key(|s| (s.started_ms, s.step));
        let mut workflow: Vec<&str> = Vec::new();
        for s in &issue_steps {
            if !workflow.contains(&s.stage.as_str()) {
                workflow.push(&s.stage);
            }
        }
        let workflow = if workflow.is_empty() {
            "loop".to_string()
        } else {
            workflow.join(" -> ")
        };
        let mut score = IssueScore {
            issue: id.clone(),
            project: id.project.clone(),
            workflow: workflow.clone(),
            first_ms,
            done,
            merged,
            reverted,
            steps: BTreeMap::new(),
            lost: 0,
            rounds: BTreeMap::new(),
            ci_failures: u32::try_from(t.ci_failed.len()).unwrap_or(u32::MAX),
            escalations: t.escalations,
            overturns: 0,
            moves: t.moves,
            again: 0,
            corrections: None,
            wall_ms: t
                .done_ms
                .filter(|_| done)
                .map(|d| d.saturating_sub(first_ms)),
            tokens: None,
            cost_cents: None,
            corpus_tokens: Vec::new(),
            repeated_points: 0,
            settled_points: 0,
            unchanged_rulings: 0,
            rewrites: None,
            waited_ms: None,
        };
        let mut out = self.score_steps(&mut score, &issue_steps, texts, verdict_stages, &workflow);
        out.extend(self.score_agents(&mut score, id, t, &workflow));
        out.sort_by_key(|s| (s.started_ms, s.step.clone()));
        score.corpus_tokens = out.iter().filter_map(|s| s.corpus_tokens).collect();
        score.repeated_points = out.iter().filter_map(|s| s.repeated_points).sum();
        score.settled_points = out.iter().filter_map(|s| s.settled_points).sum();
        score.unchanged_rulings = out.iter().filter_map(|s| s.unchanged_rulings).sum();
        score.rewrites = out.iter().filter_map(|s| s.rewrites).max();
        let waited: Vec<u64> = out.iter().filter_map(|s| s.waited_ms).collect();
        score.waited_ms = (!waited.is_empty()).then(|| waited.iter().sum());
        let used: Vec<u64> = out
            .iter()
            .filter(|s| matches!(s.step, StepKey::Step(_)))
            .filter_map(|s| s.tokens)
            .collect();
        if !used.is_empty() {
            *score.tokens.get_or_insert(0) += used.iter().sum::<u64>();
        }
        let corrections: Vec<u32> = out.iter().filter_map(|s| s.corrections).collect();
        score.corrections = (!corrections.is_empty()).then(|| corrections.iter().sum());
        let decisions = self
            .world
            .decisions
            .values()
            .filter(|d| d.issue == *id && d.overturned_to.is_some())
            .filter(|d| !matches!(d.kind, DecisionKind::Experiment { .. }))
            .count();
        let step_rulings = out
            .iter()
            .filter(|s| matches!(s.step, StepKey::Step(_)))
            .flat_map(|s| &s.rulings)
            .filter(|r| r.outcome == Some(Outcome::Overturned))
            .count();
        score.overturns = u32::try_from(decisions + step_rulings).unwrap_or(u32::MAX);
        (score, out)
    }

    /// The scores of a client's steps on one issue, in start order, and their
    /// counts on the issue.
    fn score_steps(
        &self,
        issue: &mut IssueScore,
        steps: &[&IssueStep],
        texts: &BTreeMap<(IssueId, u32), &Note>,
        verdict_stages: &BTreeSet<(ProjectId, String)>,
        workflow: &str,
    ) -> Vec<StepScore> {
        let read = read_steps(steps, texts, verdict_stages);
        for r in &read {
            *issue.steps.entry(r.s.stage.clone()).or_insert(0) += 1;
            if unfinished(r.s) {
                issue.lost += 1;
            }
            if r.s.again {
                issue.again += 1;
            }
        }
        let work = completed_work(&read);
        let judged = |r: &Read| judged_by(&work, r);
        struct Round {
            stage: String,
            judged: u32,
            start: u64,
            pass: bool,
        }
        let mut rounds: Vec<Round> = Vec::new();
        let mut rulings: Vec<(u32, u32, bool)> = Vec::new();
        for r in &read {
            let Some(w) = judged(r) else { continue };
            if let Some(pass) = r.verdict {
                match rounds
                    .iter_mut()
                    .find(|x| x.stage == r.s.stage && x.judged == w)
                {
                    Some(x) => {
                        x.pass &= pass;
                        x.start = x.start.min(r.s.started_ms);
                    }
                    None => rounds.push(Round {
                        stage: r.s.stage.clone(),
                        judged: w,
                        start: r.s.started_ms,
                        pass,
                    }),
                }
            }
            if let Some(approve) = r.ruling {
                rulings.push((r.s.step, w, approve));
            }
        }
        for x in &rounds {
            *issue.rounds.entry(x.stage.clone()).or_insert(0) += 1;
        }
        let stage_of = |n: u32| {
            read.iter()
                .find(|r| r.s.step == n)
                .map(|r| r.s.stage.as_str())
        };
        let started = |n: u32| read.iter().find(|r| r.s.step == n).map(|r| r.s.started_ms);
        let mut ci: BTreeMap<u32, u32> = BTreeMap::new();
        let mut by_stage: BTreeMap<&str, Vec<&Read>> = BTreeMap::new();
        for r in read.iter().filter(|r| r.kind == Kind::Work) {
            by_stage.entry(&r.s.stage).or_default().push(r);
        }
        for list in by_stage.values() {
            for pair in list.windows(2) {
                let (prev, s) = (pair[0].s, pair[1].s);
                if unfinished(prev) {
                    continue;
                }
                let explained = s.again
                    || rounds.iter().any(|x| x.judged == prev.step && !x.pass)
                    || rulings
                        .iter()
                        .any(|(_, w, approve)| *w == prev.step && !approve);
                if !explained {
                    *ci.entry(prev.step).or_insert(0) += 1;
                    issue.ci_failures += 1;
                }
            }
        }
        let merged = issue.merged == Some(true);
        let reverted = issue.reverted;
        let reverted_if = |pass: bool, outcome: Option<Outcome>, merge: Outcome| {
            if pass && outcome == Some(merge) {
                reverted
            } else {
                Some(false)
            }
        };
        let rerun_after = |judged: u32, after: u64| {
            let stage = stage_of(judged);
            read.iter().any(|w| {
                w.kind == Kind::Work
                    && Some(w.s.stage.as_str()) == stage
                    && w.s.started_ms > after
                    && w.s.step != judged
            })
        };
        let mut out = Vec::new();
        let note_of = |s: &IssueStep| texts.get(&(s.issue.clone(), s.step)).copied();
        let points_at = |s: &IssueStep| note_of(s).map(|n| points_of(&n.text)).unwrap_or_default();
        for r in &read {
            let s = r.s;
            let found = s.feedback.as_ref().filter(|f| f.read == SessionRead::Found);
            let mut score = StepScore {
                refusals: 0,
                issue: s.issue.clone(),
                project: s.issue.project.clone(),
                step: StepKey::Step(s.step),
                stage: s.stage.clone(),
                kind: r.kind,
                brief: s.brief.clone(),
                agent: agent_key(
                    s.runtime.as_deref(),
                    s.model.as_deref(),
                    s.effort.as_deref(),
                ),
                lessons: s.feedback.as_ref().and_then(|f| f.arm.clone()),
                corpus: s.corpus.as_ref().map(corpus_key),
                corpus_tokens: s.corpus.as_ref().map(crate::corpus::Corpus::tokens),
                workflow: workflow.to_string(),
                started_ms: s.started_ms,
                accepted_first: None,
                rounds_after: None,
                ci_failures: None,
                verdicts: Vec::new(),
                rulings: Vec::new(),
                corrections: s
                    .feedback
                    .as_ref()
                    .filter(|f| f.read == SessionRead::Found)
                    .map(|f| u32::try_from(f.corrections.len()).unwrap_or(u32::MAX)),
                pieces: s.corpus.as_ref().map(pieces_of).unwrap_or_default(),
                repeated_points: None,
                settled_points: None,
                unchanged_rulings: None,
                tokens: found.and_then(|f| f.tokens),
                rewrites: found.and_then(|f| f.rewrites),
                waited_ms: found.and_then(|f| f.waited_ms),
            };
            match r.kind {
                Kind::Work => {
                    let first_round = rounds
                        .iter()
                        .filter(|x| x.judged == s.step)
                        .min_by_key(|x| x.start)
                        .map(|x| x.pass);
                    let first_ruling = rulings
                        .iter()
                        .find(|(_, w, _)| *w == s.step)
                        .map(|(_, _, a)| *a);
                    score.accepted_first = first_round.or(first_ruling);
                    let from = s.ended_ms.unwrap_or(s.started_ms);
                    score.rounds_after = Some(
                        u32::try_from(rounds.iter().filter(|x| x.start >= from).count())
                            .unwrap_or(u32::MAX),
                    );
                    score.ci_failures = Some(ci.get(&s.step).copied().unwrap_or(0));
                }
                Kind::Review => {
                    let points = points_at(s);
                    let earlier: BTreeSet<String> = read
                        .iter()
                        .filter(|w| {
                            w.kind == Kind::Review
                                && w.s.stage == s.stage
                                && (w.s.started_ms, w.s.step) < (s.started_ms, s.step)
                        })
                        .flat_map(|w| points_at(w.s))
                        .collect();
                    let unique: BTreeSet<&String> = points.iter().collect();
                    score.repeated_points = Some(count(
                        unique.iter().filter(|p| earlier.contains(**p)).count(),
                    ));
                    score.settled_points =
                        Some(count(unique.iter().filter(|p| settled_by_plan(p)).count()));
                    if let (Some(pass), Some(w)) = (r.verdict, judged(r)) {
                        let outcome = if pass {
                            if rerun_after(w, s.started_ms) {
                                Some(Outcome::SentBack)
                            } else {
                                merged.then_some(Outcome::Merged)
                            }
                        } else {
                            let stage = stage_of(w);
                            let borne = rounds.iter().any(|x| {
                                x.stage == s.stage
                                    && x.pass
                                    && x.start > s.started_ms
                                    && stage_of(x.judged) == stage
                                    && started(x.judged) > started(w)
                            });
                            if borne {
                                Some(Outcome::BorneOut)
                            } else {
                                merged.then_some(Outcome::Overruled)
                            }
                        };
                        score.verdicts.push(Judged {
                            pass,
                            outcome,
                            reverted: reverted_if(pass, outcome, Outcome::Merged),
                        });
                    } else if let Some(pass) = r.verdict {
                        score.verdicts.push(Judged {
                            pass,
                            outcome: None,
                            reverted: Some(false),
                        });
                    }
                }
                Kind::Arbiter => {
                    let before = read
                        .iter()
                        .filter(|x| {
                            x.ruling.is_some()
                                && (x.s.started_ms, x.s.step) < (s.started_ms, s.step)
                        })
                        .max_by_key(|x| (x.s.started_ms, x.s.step));
                    let head = note_of(s).map(|n| &n.heads).filter(|h| !h.is_empty());
                    let same = before.and_then(|x| note_of(x.s)).map(|n| &n.heads) == head;
                    score.unchanged_rulings = Some(u32::from(head.is_some() && same));
                    if let Some(approve) = r.ruling {
                        let next = read
                            .iter()
                            .filter(|x| x.ruling.is_some() && x.s.started_ms > s.started_ms)
                            .map(|x| x.s.started_ms)
                            .min()
                            .unwrap_or(u64::MAX);
                        let overturned = read.iter().any(|x| {
                            x.s.again && x.s.started_ms > s.started_ms && x.s.started_ms < next
                        });
                        let outcome = if overturned {
                            Some(Outcome::Overturned)
                        } else {
                            merged.then_some(Outcome::Kept)
                        };
                        score.rulings.push(Judged {
                            pass: approve,
                            outcome,
                            reverted: reverted_if(approve, outcome, Outcome::Kept),
                        });
                    }
                }
                Kind::Command => {}
            }
            out.push(score);
        }
        out
    }

    /// The scores of the loop agents that worked on `id`, and their counts on
    /// the issue.
    fn score_agents(
        &self,
        issue: &mut IssueScore,
        id: &IssueId,
        t: &Track,
        workflow: &str,
    ) -> Vec<StepScore> {
        let starts: Vec<&LoopStart> = self.starts.iter().filter(|s| s.issue == *id).collect();
        if starts.is_empty() {
            return Vec::new();
        }
        let rounds: BTreeSet<(usize, u8)> = t.reviews.iter().map(|r| (r.run, r.round)).collect();
        if !rounds.is_empty() {
            *issue.rounds.entry("review".into()).or_insert(0) +=
                u32::try_from(rounds.len()).unwrap_or(u32::MAX);
        }
        let rounds_after = |pos: u64| {
            let after: BTreeSet<(usize, u8)> = t
                .reviews
                .iter()
                .filter(|r| r.pos > pos)
                .map(|r| (r.run, r.round))
                .collect();
            u32::try_from(after.len()).unwrap_or(u32::MAX)
        };
        let reviews: Vec<&Review> = t.runs.iter().flatten().collect();
        let mut points: BTreeMap<&AgentId, (u32, u32)> = BTreeMap::new();
        for run in &t.runs {
            for (r, (repeated, settled)) in run.iter().zip(round_counts(run)) {
                if let Some(who) = &r.reviewer {
                    let e = points.entry(who).or_default();
                    e.0 += repeated;
                    e.1 += settled;
                }
            }
        }
        let mut previous_heads: Option<&BTreeMap<ProjectId, String>> = None;
        let mut tokens: Option<u64> = None;
        let mut cents: Option<u64> = None;
        let mut out = Vec::new();
        for (n, s) in starts.iter().enumerate() {
            *issue.steps.entry(s.role.name().to_string()).or_insert(0) += 1;
            let agent = self.world.agents.get(&s.agent);
            if let Some(used) = agent.and_then(|a| a.used) {
                *tokens.get_or_insert(0) += used.added_tokens;
                if let Some(c) = used.added_cents {
                    *cents.get_or_insert(0) += c;
                }
            }
            let corpus = agent.and_then(|a| a.corpus.as_ref());
            let mut score = StepScore {
                issue: id.clone(),
                project: id.project.clone(),
                refusals: agent.map_or(0, |a| a.refusals),
                step: StepKey::Agent(s.agent.clone()),
                stage: s.role.name().to_string(),
                kind: match s.role {
                    Role::Reviewer => Kind::Review,
                    Role::Arbiter => Kind::Arbiter,
                    _ => Kind::Work,
                },
                brief: s.brief.clone(),
                agent: agent_key(
                    s.runtime.as_deref(),
                    s.model.as_deref(),
                    s.effort.as_deref(),
                ),
                lessons: None,
                corpus: corpus.map(corpus_key),
                corpus_tokens: corpus.map(crate::corpus::Corpus::tokens),
                workflow: workflow.to_string(),
                started_ms: s.at_ms,
                accepted_first: None,
                rounds_after: None,
                ci_failures: None,
                verdicts: Vec::new(),
                rulings: Vec::new(),
                corrections: None,
                pieces: corpus.map(pieces_of).unwrap_or_default(),
                repeated_points: None,
                settled_points: None,
                unchanged_rulings: None,
                tokens: agent.and_then(|a| a.used).map(|u| u.added_tokens),
                rewrites: None,
                waited_ms: None,
            };
            match s.role {
                Role::Refiner => {
                    score.rounds_after = Some(rounds_after(s.pos));
                    score.ci_failures = Some(0);
                }
                Role::Author => {
                    let end = starts[n + 1..]
                        .iter()
                        .find(|x| x.role == Role::Author)
                        .map_or(u64::MAX, |x| x.pos);
                    score.accepted_first = t
                        .reviews
                        .iter()
                        .find(|r| r.pos > s.pos && r.pos < end)
                        .map(|r| r.approve);
                    score.rounds_after = Some(rounds_after(s.pos));
                    score.ci_failures = Some(
                        u32::try_from(
                            t.ci_failed
                                .iter()
                                .filter(|p| **p > s.pos && **p < end)
                                .count(),
                        )
                        .unwrap_or(u32::MAX),
                    );
                }
                Role::Reviewer => {
                    let (repeated, settled) = points.get(&s.agent).copied().unwrap_or_default();
                    score.repeated_points = Some(repeated);
                    score.settled_points = Some(settled);
                    score.verdicts = reviews
                        .iter()
                        .filter(|r| r.reviewer.as_ref() == Some(&s.agent))
                        .map(|r| Judged {
                            pass: r.approve,
                            outcome: r.outcome,
                            reverted: if r.approve && r.outcome == Some(Outcome::Merged) {
                                issue.reverted
                            } else {
                                Some(false)
                            },
                        })
                        .collect();
                }
                Role::Arbiter => {
                    let heads = agent.map(|a| &a.heads).filter(|h| !h.is_empty());
                    score.unchanged_rulings =
                        Some(u32::from(heads.is_some() && heads == previous_heads));
                    previous_heads = heads;
                    score.rulings = self
                        .world
                        .decisions
                        .values()
                        .filter(|d| d.issue == *id && d.by == s.agent)
                        .filter_map(|d| match d.kind {
                            DecisionKind::Ruling { approve } => Some(Judged {
                                pass: approve,
                                outcome: d.outcome,
                                reverted: if approve && d.outcome == Some(Outcome::Kept) {
                                    issue.reverted
                                } else {
                                    Some(false)
                                },
                            }),
                            DecisionKind::Choice
                            | DecisionKind::Question { .. }
                            | DecisionKind::Experiment { .. } => None,
                        })
                        .collect();
                }
                Role::Investigator | Role::Analyst => {}
            }
            out.push(score);
        }
        issue.tokens = tokens;
        issue.cost_cents = cents;
        out
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `text` in lower case with its whitespace folded to single spaces.
fn normal(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether a review point judges the plan or the issue text rather than the
/// change, by [`SETTLED_BY_PLAN`].
fn settled_by_plan(point: &str) -> bool {
    SETTLED_BY_PLAN.iter().any(|p| point.contains(p))
}

/// The points of a review's note, one per numbered or bulleted line, in
/// [`normal`] form.
fn points_of(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let digits = l.trim_start_matches(|c: char| c.is_ascii_digit());
            let rest = if digits.len() < l.len() {
                digits.strip_prefix(['.', ')'])
            } else {
                l.strip_prefix(['-', '*'])
            }?;
            Some(normal(rest)).filter(|p| !p.is_empty())
        })
        .collect()
}

/// Each round of a review run: its points repeated from an earlier round or
/// kept open by the next, and its points the plan settled.
fn round_counts(run: &[Review]) -> Vec<(u32, u32)> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for (n, r) in run.iter().enumerate() {
        let points: BTreeSet<String> = r.points.iter().map(|p| normal(p)).collect();
        let mut repeated: BTreeSet<String> = points.intersection(&seen).cloned().collect();
        if n > 0 {
            let before = &run[n - 1];
            repeated.extend(
                before
                    .points
                    .iter()
                    .zip(&before.states)
                    .filter(|(_, s)| **s == PointState::Open)
                    .map(|(p, _)| normal(p)),
            );
        }
        let settled = points.iter().filter(|p| settled_by_plan(p)).count();
        out.push((count(repeated.len()), count(settled)));
        seen.extend(points);
    }
    out
}

/// The files of a manifest as `path@sha`, the sha cut to 12 hex digits.
fn pieces_of(corpus: &crate::corpus::Corpus) -> Vec<String> {
    let mut out: Vec<String> = [&corpus.config, &corpus.work]
        .into_iter()
        .flat_map(|h| h.iter().flat_map(|h| &h.files))
        .map(|f| format!("{}@{}", f.path, &f.sha256[..f.sha256.len().min(12)]))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether a step ended lost, stopped or failed.
fn unfinished(s: &IssueStep) -> bool {
    matches!(
        s.result,
        Some(StepResult::Lost(_) | StepResult::Stopped(_) | StepResult::Failed(_))
    )
}

/// The first non-empty line of `text`, trimmed.
fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|l| !l.is_empty())
}

/// The verdict the first non-empty line of `text` gives: `Verdict: PASS` is
/// true, `Verdict: REVISE` false. No other line is read.
pub fn verdict_of(text: &str) -> Option<bool> {
    match first_line(text)?
        .strip_prefix("Verdict:")?
        .split_whitespace()
        .next()?
    {
        "PASS" => Some(true),
        "REVISE" => Some(false),
        _ => None,
    }
}

/// The ruling the first non-empty line of `text` gives: `Ruling: APPROVE` is
/// true, `Ruling: FIX` false. No other line is read.
pub fn ruling_of(text: &str) -> Option<bool> {
    match first_line(text)?
        .strip_prefix("Ruling:")?
        .split_whitespace()
        .next()?
    {
        "APPROVE" => Some(true),
        "FIX" => Some(false),
        _ => None,
    }
}

/// The agent a step ran as: `runtime/model/effort`, with `-` for a part
/// recorded as none, and `none` when all three are.
pub fn agent_key(runtime: Option<&str>, model: Option<&str>, effort: Option<&str>) -> String {
    if runtime.is_none() && model.is_none() && effort.is_none() {
        return "none".into();
    }
    [runtime, model, effort]
        .iter()
        .map(|p| p.unwrap_or("-"))
        .collect::<Vec<_>>()
        .join("/")
}

/// A corpus manifest's key: the first 12 hex digits of the SHA-256 of its
/// files, one `side path sha256` line each, config half first. Two steps
/// that loaded the same files have the same key.
pub fn corpus_key(corpus: &crate::corpus::Corpus) -> String {
    let mut lines = String::new();
    for (side, half) in [("config", &corpus.config), ("work", &corpus.work)] {
        for f in half.iter().flat_map(|h| &h.files) {
            lines.push_str(&format!("{side} {} {}\n", f.path, f.sha256));
        }
    }
    crate::corpus::hash_of(lines.as_bytes())[..12].to_string()
}

/// What scores are grouped by.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum By {
    /// The brief's key.
    Brief,
    /// `runtime/model/effort`.
    Agent,
    /// The stage, or a loop agent's role.
    #[default]
    Stage,
    /// The issue's workflow.
    Workflow,
    /// The project.
    Project,
    /// The lesson arm.
    Lessons,
    /// The corpus manifest's hash.
    Corpus,
    /// Each file of the corpus manifest, as `path@sha`: a step is in the group
    /// of every file it loaded.
    Piece,
}

impl By {
    /// Every grouping, in the order `--by` lists them.
    pub const ALL: [By; 8] = [
        Self::Brief,
        Self::Agent,
        Self::Stage,
        Self::Workflow,
        Self::Project,
        Self::Lessons,
        Self::Corpus,
        Self::Piece,
    ];

    /// Its word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Agent => "agent",
            Self::Stage => "stage",
            Self::Workflow => "workflow",
            Self::Project => "project",
            Self::Lessons => "lessons",
            Self::Corpus => "corpus",
            Self::Piece => "piece",
        }
    }

    /// Reads a grouping from its word.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|b| b.name() == s)
            .ok_or_else(|| {
                format!(
                    "no grouping {s}; --by takes {}",
                    Self::ALL.map(By::name).join(", ")
                )
            })
    }

    fn of_step(self, s: &StepScore) -> Vec<String> {
        let or_none = |v: &Option<String>| vec![v.clone().unwrap_or_else(|| "none".into())];
        match self {
            Self::Brief => or_none(&s.brief),
            Self::Agent => vec![s.agent.clone()],
            Self::Stage => vec![s.stage.clone()],
            Self::Workflow => vec![s.workflow.clone()],
            Self::Project => vec![s.project.to_string()],
            Self::Lessons => or_none(&s.lessons),
            Self::Corpus => or_none(&s.corpus),
            Self::Piece if s.pieces.is_empty() => vec!["none".into()],
            Self::Piece => s.pieces.clone(),
        }
    }

    fn of_issue(self, i: &IssueScore) -> String {
        match self {
            Self::Workflow => i.workflow.clone(),
            Self::Project => i.project.to_string(),
            _ => "all".into(),
        }
    }
}

/// One measure of a group: a rate or a mean, with its 95% interval.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    /// Its name.
    pub name: &'static str,
    /// Its value.
    pub value: f64,
    /// The interval's ends; none for a mean of fewer than two.
    pub interval: Option<(f64, f64)>,
    /// How many it was taken over.
    pub n: usize,
}

/// One group's count and measures.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Its key.
    pub key: String,
    /// How many issues or steps it holds.
    pub count: usize,
    /// Its measures, each left out when it has no data.
    pub measures: Vec<Measure>,
}

/// The groups of issues and of steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Scores {
    /// What they are grouped by.
    pub by: By,
    /// The issues' groups.
    pub issues: Vec<Group>,
    /// The steps' groups.
    pub steps: Vec<Group>,
}

/// The Wilson 95% interval of `k` out of `n`.
pub fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n) = (k as f64, n as f64);
    let p = k / n;
    let z2 = Z * Z;
    let centre = (p + z2 / (2.0 * n)) / (1.0 + z2 / n);
    let half = Z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / (1.0 + z2 / n);
    ((centre - half).max(0.0), (centre + half).min(1.0))
}

/// The mean of `values` and its 95% interval, mean ± 1.96·s/√n with the
/// sample s, floored at 0; no interval for fewer than two.
pub fn mean_interval(values: &[f64]) -> Option<(f64, Option<(f64, f64)>)> {
    if values.is_empty() {
        return None;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    if values.len() < 2 {
        return Some((mean, None));
    }
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    let half = Z * var.sqrt() / n.sqrt();
    Some((mean, Some(((mean - half).max(0.0), mean + half))))
}

fn rate(name: &'static str, k: usize, n: usize) -> Option<Measure> {
    (n > 0).then(|| Measure {
        name,
        value: k as f64 / n as f64,
        interval: Some(wilson(k, n)),
        n,
    })
}

fn mean(name: &'static str, values: &[f64]) -> Option<Measure> {
    mean_interval(values).map(|(value, interval)| Measure {
        name,
        value,
        interval,
        n: values.len(),
    })
}

/// The per-issue score keys an experiment can be judged by: the issue
/// measures [`group`] gives, each as one issue's value.
pub const ISSUE_KEYS: [&str; 12] = [
    "merged",
    "reverted",
    "rounds",
    "ci_failures",
    "escalations",
    "overturns",
    "moves",
    "again",
    "corrections",
    "wall_hours",
    "tokens",
    "cost_cents",
];

/// One issue's value of the score `key` ([`ISSUE_KEYS`]): a rate's is 1 or
/// 0, read as the rate reads it. None when the issue has none: a rate whose
/// outcome is not known, or a mean whose value was not recorded.
pub fn issue_value(i: &IssueScore, key: &str) -> Option<f64> {
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    match key {
        "merged" => i.merged.filter(|m| i.done || *m).map(flag),
        "reverted" => i.merged.filter(|m| *m).and(i.reverted).map(flag),
        "rounds" => Some(f64::from(i.rounds.values().sum::<u32>())),
        "ci_failures" => Some(f64::from(i.ci_failures)),
        "escalations" => Some(f64::from(i.escalations)),
        "overturns" => Some(f64::from(i.overturns)),
        "moves" => Some(f64::from(i.moves)),
        "again" => Some(f64::from(i.again)),
        "corrections" => i.corrections.map(f64::from),
        "wall_hours" => i.wall_ms.map(|w| w as f64 / 3_600_000.0),
        "tokens" => i.tokens.map(|t| t as f64),
        "cost_cents" => i.cost_cents.map(|c| c as f64),
        _ => None,
    }
}

fn issue_measures(list: &[&IssueScore]) -> Vec<Measure> {
    let done: Vec<&&IssueScore> = list
        .iter()
        .filter(|i| i.merged.is_some() && (i.done || i.merged == Some(true)))
        .collect();
    let merged: Vec<&&IssueScore> = list.iter().filter(|i| i.merged == Some(true)).collect();
    let revert_known: Vec<&&&IssueScore> = merged.iter().filter(|i| i.reverted.is_some()).collect();
    let of = |f: &dyn Fn(&IssueScore) -> Option<f64>| -> Vec<f64> {
        list.iter().filter_map(|i| f(i)).collect()
    };
    [
        rate("merged", merged.len(), done.len()),
        rate(
            "reverted",
            revert_known
                .iter()
                .filter(|i| i.reverted == Some(true))
                .count(),
            revert_known.len(),
        ),
        mean(
            "rounds",
            &of(&|i| Some(f64::from(i.rounds.values().sum::<u32>()))),
        ),
        mean("ci_failures", &of(&|i| Some(f64::from(i.ci_failures)))),
        mean("escalations", &of(&|i| Some(f64::from(i.escalations)))),
        mean("overturns", &of(&|i| Some(f64::from(i.overturns)))),
        mean("moves", &of(&|i| Some(f64::from(i.moves)))),
        mean("again", &of(&|i| Some(f64::from(i.again)))),
        mean("corrections", &of(&|i| i.corrections.map(f64::from))),
        mean(
            "wall_hours",
            &of(&|i| i.wall_ms.map(|w| w as f64 / 3_600_000.0)),
        ),
        mean("tokens", &of(&|i| i.tokens.map(|t| t as f64))),
        mean("cost_cents", &of(&|i| i.cost_cents.map(|c| c as f64))),
        mean(
            "repeated_points",
            &of(&|i| Some(f64::from(i.repeated_points))),
        ),
        mean(
            "settled_points",
            &of(&|i| Some(f64::from(i.settled_points))),
        ),
        mean(
            "unchanged_rulings",
            &of(&|i| Some(f64::from(i.unchanged_rulings))),
        ),
        mean("rewrites", &of(&|i| i.rewrites.map(f64::from))),
        mean("waited_ms", &of(&|i| i.waited_ms.map(|w| w as f64))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn step_measures(list: &[&StepScore]) -> Vec<Measure> {
    let accepted: Vec<bool> = list.iter().filter_map(|s| s.accepted_first).collect();
    let verdicts: Vec<&Judged> = list.iter().flat_map(|s| &s.verdicts).collect();
    let blocks: Vec<&&Judged> = verdicts
        .iter()
        .filter(|v| !v.pass && matches!(v.outcome, Some(Outcome::BorneOut | Outcome::Overruled)))
        .collect();
    let passes: Vec<&&Judged> = verdicts
        .iter()
        .filter(|v| v.pass && matches!(v.outcome, Some(Outcome::Merged | Outcome::SentBack)))
        .collect();
    let merged: Vec<&&Judged> = passes
        .iter()
        .copied()
        .filter(|v| v.outcome == Some(Outcome::Merged) && v.reverted.is_some())
        .collect();
    let rulings: Vec<&Judged> = list
        .iter()
        .flat_map(|s| &s.rulings)
        .filter(|r| matches!(r.outcome, Some(Outcome::Kept | Outcome::Overturned)))
        .collect();
    let of = |f: &dyn Fn(&StepScore) -> Option<f64>| -> Vec<f64> {
        list.iter().filter_map(|s| f(s)).collect()
    };
    [
        rate(
            "accepted_first",
            accepted.iter().filter(|a| **a).count(),
            accepted.len(),
        ),
        mean("rounds_after", &of(&|s| s.rounds_after.map(f64::from))),
        mean("ci_failures", &of(&|s| s.ci_failures.map(f64::from))),
        rate(
            "borne_out",
            blocks
                .iter()
                .filter(|v| v.outcome == Some(Outcome::BorneOut))
                .count(),
            blocks.len(),
        ),
        rate(
            "sent_back",
            passes
                .iter()
                .filter(|v| v.outcome == Some(Outcome::SentBack))
                .count(),
            passes.len(),
        ),
        rate(
            "reverted",
            merged.iter().filter(|v| v.reverted == Some(true)).count(),
            merged.len(),
        ),
        rate(
            "overturned",
            rulings
                .iter()
                .filter(|r| r.outcome == Some(Outcome::Overturned))
                .count(),
            rulings.len(),
        ),
        mean("corrections", &of(&|s| s.corrections.map(f64::from))),
        mean("corpus_tokens", &of(&|s| s.corpus_tokens.map(|t| t as f64))),
        mean(
            "repeated_points",
            &of(&|s| s.repeated_points.map(f64::from)),
        ),
        mean("settled_points", &of(&|s| s.settled_points.map(f64::from))),
        mean(
            "unchanged_rulings",
            &of(&|s| s.unchanged_rulings.map(f64::from)),
        ),
        mean("tokens", &of(&|s| s.tokens.map(|t| t as f64))),
        mean("rewrites", &of(&|s| s.rewrites.map(f64::from))),
        mean("waited_ms", &of(&|s| s.waited_ms.map(|w| w as f64))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Groups `issues` and `steps` by `by`, keeping the issues whose first event
/// and the steps that started at or after `since_ms`.
pub fn group(issues: &[IssueScore], steps: &[StepScore], by: By, since_ms: Option<u64>) -> Scores {
    let since = since_ms.unwrap_or(0);
    let mut issue_groups: BTreeMap<String, Vec<&IssueScore>> = BTreeMap::new();
    for i in issues.iter().filter(|i| i.first_ms >= since) {
        issue_groups.entry(by.of_issue(i)).or_default().push(i);
    }
    let mut step_groups: BTreeMap<String, Vec<&StepScore>> = BTreeMap::new();
    for s in steps.iter().filter(|s| s.started_ms >= since) {
        for key in by.of_step(s) {
            step_groups.entry(key).or_default().push(s);
        }
    }
    Scores {
        by,
        issues: issue_groups
            .into_iter()
            .map(|(key, list)| Group {
                key,
                count: list.len(),
                measures: issue_measures(&list),
            })
            .collect(),
        steps: step_groups
            .into_iter()
            .map(|(key, list)| Group {
                key,
                count: list.len(),
                measures: step_measures(&list),
            })
            .collect(),
    }
}

/// The start of `date`, `YYYY-MM-DD`, in a time zone `offset_s` seconds east
/// of UTC, in milliseconds since 1970.
pub fn since_ms(date: &str, offset_s: i32) -> Result<u64, String> {
    let bad = || format!("--since takes a date as YYYY-MM-DD, not {date}");
    let parts: Vec<&str> = date.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return Err(bad());
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return Err(bad());
    }
    let num = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse::<i64>().ok())
            .flatten()
            .ok_or_else(bad)
    };
    let (y, m, d) = (num(y)?, num(m)?, num(d)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days_in = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1970..=9999).contains(&y)
        || !(1..=12).contains(&m)
        || d < 1
        || d > days_in[(m - 1) as usize]
    {
        return Err(bad());
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ms = days * 86_400_000 - i64::from(offset_s) * 1000;
    u64::try_from(ms).map_err(|_| bad())
}

/// The groups as lines: the issues', then the steps', each with its count
/// and each measure as `name value [low, high] (n=k)`.
pub fn text(scores: &Scores) -> String {
    let mut out = format!("scores by {}\n", scores.by.name());
    for (title, groups) in [("issues", &scores.issues), ("steps", &scores.steps)] {
        out.push_str(&format!("{title}:\n"));
        if groups.is_empty() {
            out.push_str("  none\n");
        }
        for g in groups {
            out.push_str(&format!("  {}  n={}", g.key, g.count));
            for m in &g.measures {
                out.push_str(&format!("  {} {:.3}", m.name, m.value));
                if let Some((low, high)) = m.interval {
                    out.push_str(&format!(" [{low:.3}, {high:.3}]"));
                }
                out.push_str(&format!(" (n={})", m.n));
            }
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
#[path = "scores_tests.rs"]
mod tests;
