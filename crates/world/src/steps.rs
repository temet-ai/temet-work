//! An issue's steps, each one run of a stage, numbered by the daemon that decides for the issue
//! ([`World::decides`]). A start is refused while a step of that stage, seat and kind is open
//! under a lease, or within a minute of its last start unless a person asked to run it again.

use temet_work_model::steps::Key;
pub use temet_work_model::steps::Leases;

use std::collections::{BTreeMap, BTreeSet};

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, IssueId, ProjectId};
use crate::model::{IssueStep, STEP_LEASE_MS, Stage, StepResult, WasStep};
use crate::stream::Stream;
use crate::world::World;

impl World {
    /// The issue's step numbered `step`, or why there is none.
    pub fn step_on(&self, issue: &IssueId, step: u32) -> Result<&IssueStep, String> {
        self.steps
            .get(&(issue.clone(), step))
            .ok_or_else(|| format!("there is no step {step} on {issue}"))
    }
}

impl World {
    /// Whether this daemon keeps `issue`'s steps and their leases: it decides for
    /// the issue, or the issue is done and it writes its stream ([`World::writes`])
    /// with its work there not paused.
    pub fn keeps_steps(&self, issue: &IssueId) -> bool {
        let on = Stream::Issue(issue.clone());
        if self.holds_claim(&on) {
            return true;
        }
        let done = self
            .issues
            .get(issue)
            .is_some_and(|i| i.stage == Stage::Done);
        done && self.works_on(&issue.project) && self.writes(&on)
    }

    /// Whether this daemon's work on `project` goes on: nothing paused it,
    /// there or everywhere.
    pub(crate) fn works_on(&self, project: &ProjectId) -> bool {
        self.claims
            .as_ref()
            .is_none_or(|c| c.paused.is_none() && !c.paused_projects.contains_key(project))
    }

    /// The tracker read that a note, workflow set, or step change, end or import from `by`
    /// waits for when it names an issue this daemon never took in, of a project or area with
    /// a tracker. None for any other command, or when the world has the issue.
    pub fn unread_issue(&self, by: Option<&AgentId>, command: &Command) -> Option<Effect> {
        let (
            None,
            Command::Note { issue, .. }
            | Command::SetWorkflow { issue, .. }
            | Command::ChangeStep { issue, .. }
            | Command::EndStep { issue, .. }
            | Command::ImportSteps { issue, .. },
        ) = (by, command)
        else {
            return None;
        };
        let tracked = self
            .projects
            .get(&issue.project)
            .is_some_and(|p| !p.tracker.is_empty())
            || self
                .areas
                .get(&issue.project)
                .is_some_and(|a| !a.tracker.is_empty());
        let read = Effect::ReadIssue {
            issue: issue.clone(),
        };
        (tracked
            && !self.issues.contains_key(issue)
            && self.works_on(&issue.project)
            && self.acts_on(&read))
        .then_some(read)
    }
}

impl World {
    /// The lease of `step` as this daemon holds it: the one it renews in
    /// memory, or, for a step it holds none of, the one its record keeps.
    pub fn lease_of(&self, step: &IssueStep) -> Option<u64> {
        self.leases
            .of(&(step.issue.clone(), step.step))
            .or(step.until_ms)
    }

    /// `step` with the lease this daemon holds of it as its `until_ms`, as a
    /// `steps` reply gives it.
    pub fn held(&self, step: &IssueStep) -> IssueStep {
        let mut s = step.clone();
        if s.is_open() {
            s.until_ms = self.lease_of(step);
        }
        s
    }
}

impl World {
    pub fn next_step_number(&self, issue: &IssueId) -> u32 {
        self.steps_on(issue).next_back().map_or(1, |s| s.step + 1)
    }

    pub fn recent_steps(&self, issue: &IssueId, before: Option<u32>, open: bool) -> Vec<IssueStep> {
        let mut page: Vec<_> = self
            .steps
            .range(
                (issue.clone(), 0)
                    ..=(
                        issue.clone(),
                        before.map_or(u32::MAX, |n| n.saturating_sub(1)),
                    ),
            )
            .rev()
            .filter(|(_, s)| !open || s.is_open())
            .take(20)
            .map(|(_, s)| self.held(s))
            .collect();
        page.reverse();
        page
    }

    /// The steps of `issue`, in order.
    pub fn steps_on<'a>(
        &'a self,
        issue: &'a IssueId,
    ) -> impl DoubleEndedIterator<Item = &'a IssueStep> + 'a {
        self.steps
            .range((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            .map(|(_, s)| s)
    }

    /// The steps of `issue`, or of every issue of `project`, by issue and
    /// number, each with the lease this daemon holds of it; with `open`,
    /// only those with no result.
    pub fn steps_of(
        &self,
        issue: Option<&IssueId>,
        project: Option<&ProjectId>,
        open: bool,
    ) -> Vec<IssueStep> {
        let all: Box<dyn Iterator<Item = &IssueStep>> = match issue {
            Some(i) => Box::new(self.steps_on(i)),
            None => Box::new(self.steps.values()),
        };
        all.filter(|s| project.is_none_or(|p| s.issue.project == *p))
            .filter(|s| !open || s.is_open())
            .map(|s| self.held(s))
            .collect()
    }

    /// The ended session steps whose session has not been read yet, on the
    /// issues this daemon keeps the steps of (`World::keeps_steps`).
    pub fn sessions_to_read(&self) -> impl Iterator<Item = &IssueStep> + '_ {
        self.ended_sessions()
            .filter(|s| s.feedback.is_none())
            .filter(|s| self.keeps_steps(&s.issue))
    }

    /// The ended session steps of done issues whose outcome has not been
    /// sent yet, on the issues this daemon keeps the steps of.
    pub fn outcomes_to_send(&self) -> impl Iterator<Item = &IssueStep> + '_ {
        self.ended_sessions()
            .filter(|s| s.outcome_sent.is_none())
            .filter(|s| {
                self.issues
                    .get(&s.issue)
                    .is_some_and(|i| i.stage == Stage::Done)
            })
            .filter(|s| self.keeps_steps(&s.issue))
    }

    /// The steps that ran a session, have its id and have ended.
    fn ended_sessions(&self) -> impl Iterator<Item = &IssueStep> + '_ {
        self.steps
            .values()
            .filter(|s| s.by_loop.is_none() && s.session.is_some() && !s.is_open())
    }

    pub(crate) fn stop_displaced_steps(
        &mut self,
        issue: &IssueId,
        change: &crate::model::StageMove,
        at: u64,
    ) {
        for (key, step) in self
            .steps
            .range_mut((issue.clone(), 0)..=(issue.clone(), u32::MAX))
        {
            if step.is_open()
                && (change.reset.contains(&step.stage)
                    || change.skipped.contains_key(&step.stage)
                    || step
                        .by_loop
                        .as_ref()
                        .and_then(|s| s.agent.as_ref())
                        .is_some_and(|a| change.displaced.contains_key(a)))
            {
                step.finish_loop(at, Some(StepResult::Stopped(())));
                self.leases.remove(key);
            }
        }
    }

    pub(crate) fn record_step_rewind(&mut self, issue: &IssueId, stage: &str) {
        let previous = self
            .steps_on(issue)
            .rev()
            .find(|s| s.by_loop.is_none())
            .map(|s| s.step);
        if let Some(previous) = previous
            && let Some(item) = self.issues.get_mut(issue)
        {
            item.flow
                .get_or_insert_with(Default::default)
                .step_rewinds
                .entry(previous)
                .or_default()
                .insert(stage.to_owned());
        }
    }

    /// What came of `step`, from what the world holds of its issue: which run of
    /// its stage it was in, whether the stage ran again, how many steps each stage ran, a person
    /// ran again, or ended lost, stopped or failed, and the loop's own counts for a loop agent.
    pub fn step_outcome(&self, step: &IssueStep) -> crate::model::StepOutcome {
        let mut all: Vec<&IssueStep> = self
            .steps_on(&step.issue)
            .filter(|s| s.by_loop.is_none())
            .collect();
        all.sort_by_key(|s| (s.started_ms, s.step));
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let mut runs = 0u32;
        let mut this_run = 0u32;
        let mut later_run = false;
        let flow = self.issue_flow(&step.issue);
        let ancestors = flow.ancestors(&step.stage);
        let issue = self.issues.get(&step.issue);
        let rewinds = issue.and_then(|i| i.flow.as_ref()).map(|f| &f.step_rewinds);
        let mut new_visit = true;
        for s in &all {
            if s.stage == step.stage {
                if new_visit {
                    runs += 1;
                    later_run |= this_run != 0;
                }
                new_visit = false;
            } else if ancestors.contains(s.stage.as_str()) {
                new_visit = true;
            }
            if let Some(targets) = rewinds.and_then(|r| r.get(&s.step))
                && targets
                    .iter()
                    .any(|target| target == &step.stage || ancestors.contains(target.as_str()))
            {
                new_visit = true;
            }
            if s.step == step.step {
                this_run = runs;
            }
        }
        let mut stages = BTreeMap::new();
        for s in &all {
            *stages.entry(s.stage.clone()).or_insert(0u32) += 1;
        }
        crate::model::StepOutcome {
            issue: step.issue.clone(),
            step: step.step,
            stage: step.stage.clone(),
            seat: step.seat.clone(),
            result: step.result.clone(),
            stage_round: this_run,
            stage_ran_again: later_run,
            stages,
            run_again: count(all.iter().filter(|s| s.again).count()),
            unfinished: count(
                all.iter()
                    .filter(|s| {
                        matches!(
                            s.result,
                            Some(
                                StepResult::Lost(_)
                                    | StepResult::Stopped(_)
                                    | StepResult::Failed(_)
                            )
                        )
                    })
                    .count(),
            ),
            loop_counts: issue.filter(|i| i.started_by.is_some()).map(|i| {
                crate::model::LoopCounts {
                    merged: i.has_merged,
                    closed_by_loop: i.closed_by_loop,
                    review_rounds: i.rounds(),
                    send_backs: i.send_backs,
                    overturned: self.overturned_on(&step.issue),
                }
            }),
        }
    }

    /// Keeps what the read of a step's session found on the step, unless the
    /// step is gone or has one already. It changes no `version`: that counts
    /// the client's own changes.
    pub(crate) fn keep_feedback(
        &mut self,
        issue: &IssueId,
        step: u32,
        feedback: &crate::model::SessionFeedback,
    ) {
        if let Some(s) = self.steps.get_mut(&(issue.clone(), step))
            && s.feedback.is_none()
        {
            s.feedback = Some(feedback.clone());
        }
    }

    /// Keeps that a step's outcome was sent, unless the step is gone or has
    /// one already. It changes no `version`.
    pub(crate) fn keep_outcome_sent(
        &mut self,
        issue: &IssueId,
        step: u32,
        sent: &crate::model::OutcomeSent,
    ) {
        if let Some(s) = self.steps.get_mut(&(issue.clone(), step))
            && s.outcome_sent.is_none()
        {
            s.outcome_sent = Some(sent.clone());
        }
    }

    /// A [`Event::StepLost`] for each step whose lease has passed at
    /// `now_ms`, on an issue this daemon keeps the steps of.
    pub fn lapsed_steps(&self, now_ms: u64) -> Vec<Event> {
        self.leases
            .passed(now_ms)
            .filter_map(|k| self.steps.get(k))
            .filter(|s| s.is_open())
            .filter(|s| self.keeps_steps(&s.issue))
            .map(|s| {
                let mut lost = s.clone();
                lost.ended_ms = Some(now_ms.max(s.started_ms));
                lost.result = Some(StepResult::Lost(()));
                lost.version += 1;
                Event::StepLost { step: lost }
            })
            .collect()
    }

    /// When the next lease after `now_ms` passes, so the daemon is called
    /// then; `None` when no step runs under a lease.
    pub fn step_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.leases.next_after(now_ms)
    }

    /// Gives each open step on `issues` (every issue when none) whose steps this
    /// daemon keeps a lease of at least [`STEP_LEASE_MS`] from `now_ms`.
    pub fn raise_leases(&mut self, now_ms: u64, issues: Option<&BTreeSet<IssueId>>) {
        let keys: Vec<Key> = self
            .steps
            .values()
            .filter(|s| s.is_open() && s.until_ms.is_some())
            .filter(|s| issues.is_none_or(|i| i.contains(&s.issue)))
            .filter(|s| self.keeps_steps(&s.issue))
            .map(|s| (s.issue.clone(), s.step))
            .collect();
        for k in &keys {
            self.leases.raise(k, now_ms + STEP_LEASE_MS);
        }
    }

    /// Drops the lease of each step on an issue this daemon no longer keeps
    /// the steps of: its holder keeps it.
    pub fn drop_undecided_leases(&mut self) {
        let kept: BTreeSet<IssueId> = self
            .steps
            .keys()
            .map(|(i, _)| i)
            .filter(|i| self.keeps_steps(i))
            .cloned()
            .collect();
        self.leases.retain(|(i, _)| kept.contains(i));
    }

    /// The leases the steps' records give, for a world loaded from them.
    pub(crate) fn index_leases(&mut self) {
        self.leases = Leases::default();
        let keys: Vec<(Key, u64)> = self
            .steps
            .values()
            .filter(|s| s.is_open() && self.keeps_steps(&s.issue))
            .filter_map(|s| s.until_ms.map(|u| ((s.issue.clone(), s.step), u)))
            .collect();
        for (k, u) in &keys {
            self.leases.raise(k, *u);
        }
    }

    /// Gives a logged client start its number, shifting only steps derived from the log.
    pub(crate) fn reserve_logged_step(&mut self, event: &Event) {
        let Event::StepStarted { step } = event else {
            return;
        };
        let key = (step.issue.clone(), step.step);
        if step.by_loop.is_some() || !self.steps.get(&key).is_some_and(|s| s.by_loop.is_some()) {
            return;
        }
        let mut free = self.next_step_number(&step.issue);
        for n in (step.step..free).rev() {
            let key = (step.issue.clone(), n);
            if self.steps.get(&key).is_some_and(|s| s.by_loop.is_some())
                && let Some(mut shifted) = self.steps.remove(&key)
            {
                shifted.step = free;
                self.steps.insert((step.issue.clone(), free), shifted);
                free = n;
            }
        }
    }

    /// Keeps `step` as an event brings it, with its lease. The read of its session
    /// and the send of its outcome stay when the event's step has none.
    pub(crate) fn keep_step(&mut self, step: &IssueStep) {
        let key = (step.issue.clone(), step.step);
        let mut step = step.clone();
        if let Some(kept) = self.steps.get_mut(&key) {
            if let Some(run) = &mut kept.by_loop {
                if !run.stale
                    && step
                        .by_loop
                        .as_ref()
                        .is_some_and(|s| s.stale && s.agent == run.agent)
                {
                    run.stale = true;
                    kept.version += 1;
                }
                return;
            }
            if step.feedback.is_none() {
                step.feedback.clone_from(&kept.feedback);
            }
            if step.outcome_sent.is_none() {
                step.outcome_sent.clone_from(&kept.outcome_sent);
            }
        }
        let step = &step;
        match step.until_ms {
            Some(until) if step.is_open() && self.keeps_steps(&step.issue) => {
                self.leases.raise(&key, until);
            }
            _ => self.leases.remove(&key),
        }
        self.steps.insert(key, step.clone());
        self.keep_start_texts(
            &step.issue,
            step.brief.iter().chain(&step.issue_text).cloned(),
        );
        if let Some(corpus) = &step.corpus {
            let at_ms = self.clock.now_ms;
            for file in corpus.files().filter(|f| f.kept) {
                self.keep_text_mark(&step.issue.project, &file.key(), 1, at_ms);
            }
        }
    }

    /// Keeps every step of `issue` as an import gave them, each open step's lease
    /// moving with it to its new number.
    pub(crate) fn keep_imported(&mut self, issue: &IssueId, steps: &[IssueStep]) {
        let held: Vec<(Option<WasStep>, u32, u64)> = self
            .steps_on(issue)
            .filter_map(|s| {
                let lease = self.leases.of(&(issue.clone(), s.step))?;
                Some((s.was.clone(), s.step, lease))
            })
            .collect();
        self.steps.retain(|(i, _), _| i != issue);
        self.leases.retain(|(i, _)| i != issue);
        for s in steps {
            self.keep_step(s);
            let key = (issue.clone(), s.step);
            if self.leases.of(&key).is_none() {
                continue;
            }
            let kept = held.iter().find(|(was, n, _)| match (&s.was, was) {
                (Some(now), Some(before)) => now == before,
                (None, None) => *n == s.step,
                _ => false,
            });
            if let Some((_, _, lease)) = kept {
                self.leases.raise(&key, *lease);
            }
        }
    }
}
