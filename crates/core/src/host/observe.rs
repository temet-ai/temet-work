//! What the host tells as kept notices ([`crate::notice`]): at the end of each batch it
//! compares what waits on a person now with the records that last, for each stream this
//! daemon decides, and logs only the differences.

use std::collections::{BTreeMap, BTreeSet};

use super::{Host, Step};
use crate::event::Event;
use crate::ids::ProjectId;
use crate::model::AgentState;
use crate::notice::{Observed, Record, RunOutcome, Source};
use crate::stream::Stream;

/// What the host remembers between two observations.
#[derive(Debug, Default)]
pub(super) struct Watch {
    /// [`Host::shown`] when holds, starts and stage files were last compared.
    compared: Option<u64>,
    /// How many pieces of work are out.
    out: usize,
    /// Of those, how many each part asked for in [`crate::Part::due`].
    due: BTreeMap<&'static str, usize>,
    /// The parts that had no such work out at the end of some batch since the start.
    heard: BTreeSet<&'static str>,
    /// Whether no work at all was out at the end of some batch since the start.
    quiet: bool,
    /// Every problem listed since the start, as its record names it.
    listed: BTreeSet<String>,
    /// The problems that say only what an ordinary start waits for.
    waits: BTreeSet<String>,
}

impl Watch {
    /// Counts work of `part` that started; `due` when the part asked for it itself.
    pub(super) fn started(&mut self, part: &'static str, due: bool) {
        self.out += 1;
        if due {
            *self.due.entry(part).or_default() += 1;
        }
    }

    /// Counts work of `part` that came back.
    pub(super) fn finished(&mut self, part: &'static str, due: bool) {
        self.out = self.out.saturating_sub(1);
        if due && let Some(n) = self.due.get_mut(part) {
            *n = n.saturating_sub(1);
        }
    }

    /// Notes whether the problem under `key` is only a start that waits its turn.
    pub(super) fn waits(&mut self, key: &str, wait: bool) {
        if wait {
            self.waits.insert(key.to_string());
        } else {
            self.waits.remove(key);
        }
    }

    /// Compares everything again at the end of this batch.
    pub(super) fn again(&mut self) {
        self.compared = None;
    }
}

impl Host {
    /// Logs each notice that began, changed or ended since the last batch.
    pub(super) fn observe(&mut self, now_ms: u64) -> Result<(), String> {
        let mut told = Vec::new();
        if self.watch.compared != Some(self.shown) {
            self.watch.compared = Some(self.shown);
            self.compare_state(&mut told);
        }
        self.compare_problems(&mut told);
        let world = &self.world;
        let steps = told
            .into_iter()
            .rev()
            .filter(|t| world.notice_event(t, now_ms).is_some())
            .map(Step::Tell)
            .collect();
        self.run(now_ms, steps)
    }

    fn compare_state(&self, out: &mut Vec<Observed>) {
        let w = &self.world;
        let seen: BTreeMap<Source, String> = w.states_to_tell().into_iter().collect();
        let there = seen
            .iter()
            .map(|(source, text)| Observed::seen(source.clone(), text.clone()));
        out.extend(there);
        for (owner, kept) in &w.notices {
            if kept.live.is_empty() || !w.decides(owner) {
                continue;
            }
            out.extend(
                kept.live
                    .iter()
                    .map(|l| &l.source)
                    .filter(|source| match source {
                        Source::Start(key) => !w.start_wanted(key),
                        Source::Run { project, .. } => {
                            w.projects.get(project).is_none_or(|p| p.leaving)
                        }
                        Source::Problem { .. } => false,
                        _ => !seen.contains_key(source),
                    })
                    .cloned()
                    .map(Observed::cleared),
            );
        }
    }

    fn compare_problems(&mut self, out: &mut Vec<Observed>) {
        for part in &self.parts {
            if self.watch.due.get(part.id()).is_none_or(|n| *n == 0) {
                self.watch.heard.insert(part.id());
            }
        }
        self.watch.quiet |= self.watch.out == 0;
        let problems = &self.problems;
        self.watch.waits.retain(|k| problems.contains_key(k));
        let w = &self.world;
        let mut seen = BTreeSet::new();
        for (key, line) in problems {
            if crate::unheld::listed(key)
                || self.watch.waits.contains(key)
                || crate::notice::told_otherwise(key)
            {
                continue;
            }
            let part = self
                .parts
                .iter()
                .find(|p| p.id() == key || key.strip_suffix(": work") == Some(p.id()));
            if part.is_some_and(|p| p.delivers_notices()) {
                continue;
            }
            let line = match part {
                Some(part) if part.id() == key => match part.untold_problem() {
                    Some(line) => line,
                    None => continue,
                },
                _ => w.summary_notice(key).unwrap_or_else(|| line.clone()),
            };
            let key = crate::files::without_commit(key);
            self.watch.listed.insert(key.clone());
            let source = Source::Problem {
                owner: w.problem_owner(&key),
                key,
            };
            if !w.decides(&source.owner()) {
                continue;
            }
            let Source::Problem { key, .. } = &source else {
                continue;
            };
            out.push(Observed::seen(source.clone(), format!("{key}: {line}")));
            seen.insert(source);
        }
        for (owner, kept) in &w.notices {
            if kept.live.is_empty() || !w.decides(owner) {
                continue;
            }
            for live in &kept.live {
                let Source::Problem { key, .. } = &live.source else {
                    continue;
                };
                let judged = !matches!(owner, Stream::Origin(_))
                    || self.watch.listed.contains(key)
                    || match self.parts.iter().find(|p| p.id() == key) {
                        Some(part) => self.watch.heard.contains(part.id()),
                        None => self.watch.quiet,
                    };
                if judged && !seen.contains(&live.source) {
                    out.push(Observed::cleared(live.source.clone()));
                }
            }
        }
    }

    /// Records that the scheduled run `run` of `project` went wrong, once for each outcome.
    pub fn run_went_wrong(
        &mut self,
        now_ms: u64,
        project: &ProjectId,
        run: u64,
        outcome: RunOutcome,
        text: &str,
    ) -> Result<(), String> {
        let source = Source::Run {
            project: project.clone(),
            run,
            outcome,
        };
        let seen = Observed::seen(source, text.into());
        self.run(now_ms, vec![Step::Tell(seen)])
    }

    /// Ends what was recorded of the scheduled run `run` of `project`, which a person need
    /// not look at any more.
    pub fn run_set_right(
        &mut self,
        now_ms: u64,
        project: &ProjectId,
        run: u64,
    ) -> Result<(), String> {
        let ended = Source::of_run(project, run)
            .map(|source| Step::Tell(Observed::cleared(source)))
            .into();
        self.run(now_ms, ended)
    }

    /// The runs that have gone wrong before `event`, when it can change which have.
    pub(super) fn wrong_before(&self, event: &Event) -> BTreeSet<(ProjectId, u64)> {
        match event {
            Event::ScheduleChanged { project, .. } => self.world.runs_gone_wrong(Some(project)),
            e if Self::changes_schedule_inputs(e) => self.world.runs_gone_wrong(None),
            _ => BTreeSet::new(),
        }
    }

    /// Ends the notices of those of `before` that are right now, or of no schedule any more.
    pub(super) fn tell_runs_set_right(
        &self,
        before: &BTreeSet<(ProjectId, u64)>,
        stack: &mut Vec<Step>,
    ) {
        if before.is_empty() {
            return;
        }
        for (project, run) in before.difference(&self.world.runs_gone_wrong(None)) {
            let told = Source::of_run(project, *run).map(|s| Step::Tell(Observed::cleared(s)));
            stack.extend(told);
        }
    }

    /// Begins the notice of the run that went wrong by `event`, now applied.
    pub(super) fn tell_run_gone_wrong(&self, event: &Event, stack: &mut Vec<Step>) {
        if let Event::ScheduleChanged {
            project,
            name,
            change,
        } = event
            && let Some((run, outcome, text)) = self.world.run_gone_wrong(project, name, change)
        {
            let source = Source::Run {
                project: project.clone(),
                run,
                outcome,
            };
            stack.push(Step::Tell(Observed::seen(source, text)));
        }
    }

    /// Whether a part delivers notices, so the records a batch began are worth handing on.
    pub fn announces(&self) -> bool {
        self.notices
    }

    /// Hands the parts that deliver notices the records a batch this daemon committed began.
    pub fn announce(&mut self, now_ms: u64, records: &[Record]) -> Result<(), String> {
        let mut stack = Vec::new();
        for n in 0..self.parts.len() {
            if !self.parts[n].delivers_notices() {
                continue;
            }
            let part = self.parts[n].id();
            let outcome = self.parts[n].announce(records, &self.world, now_ms);
            self.take(&mut stack, part, super::Origin::of_due(), outcome);
        }
        self.run(now_ms, stack)
    }

    /// What the outcome of a start, in `event`, changes of its notice: a failure of the
    /// latest attempt begins it and a terminal that is up ends it.
    pub(super) fn start_told(&self, event: &Event) -> Option<Observed> {
        let w = &self.world;
        match event {
            Event::AgentNotStarted { agent, why } => {
                let a = w.agents.get(agent)?;
                let key = w.latest_start(agent)?;
                (a.discussion.is_none() && w.start_wanted(key)).then(|| {
                    Observed::seen(
                        Source::Start(key.clone()),
                        format!("{key} did not start: {why}"),
                    )
                })
            }
            Event::LaunchSettled { agent, up: true } => {
                let a = w.agents.get(agent)?;
                if a.state == AgentState::Ended {
                    return None;
                }
                let key = w.latest_start(agent)?;
                Some(Observed::cleared(Source::Start(key.clone())))
            }
            _ => None,
        }
    }
}

/// Whether a part refused `effect` with `why` only because an earlier start it tells of
/// failed and its runner rests.
pub(super) fn rests(effect: &str, why: &str) -> bool {
    effect.starts_with("run ") && why.contains(crate::admission::RESTS)
}
