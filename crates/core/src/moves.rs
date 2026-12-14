//! A person's move of an issue to another stage (`temet-work move`): which moves
//! the loop takes, what each does to the issue's agents, folders, pull requests
//! and review rounds, and what the reply says.

use crate::effect::Effect;
use crate::finding::finding_move_refusal;
use crate::flow::Flow;
use crate::ids::{IssueId, ProjectId};
use crate::model::{Agent, AgentState, CheckState, Issue, Moved, Stage};
use crate::text;
use crate::view::StageWord;
use crate::world::World;

use crate::flow::{Kind, Stage as Node};
use crate::model::{Role, StageMove, Step};
use std::collections::{BTreeMap, BTreeSet};

impl Issue {
    pub fn move_serial(&self) -> Option<u64> {
        self.flow.as_ref()?.last_move.as_ref().map(|m| m.0)
    }

    pub fn move_wait(&self) -> Option<&'static str> {
        self.move_serial()?;
        if self.plan.is_none()
            && self
                .active_reviews()
                .any(|r| r.pre_worktree && r.source_note.is_none())
        {
            return Some("waiting for a plan");
        }
        if self.finding().is_some() {
            return (self.stage == Stage::Merging && !self.review_ok)
                .then_some("waiting for review approval");
        }
        let post = self.pending_command().is_some_and(|j| !j.pre)
            || self.active_reviews().any(|r| !r.pre_worktree)
            || self.stage == Stage::Merging;
        if matches!(self.stage, Stage::InReview { .. })
            && self.active_review().is_none()
            && self.pending_command().is_none()
            && self
                .flow
                .as_ref()
                .is_some_and(|f| f.last_move.as_ref().is_some_and(|m| m.1 == f.stage))
            && !self.review_ok
        {
            return Some("waiting for a merge");
        }
        if post && self.pulls.is_empty() {
            return Some("waiting for a pull request");
        }
        if self.stage == Stage::Merging {
            if !self.review_ok {
                return Some("waiting for review approval");
            }
            if self
                .pulls
                .keys()
                .any(|p| self.heads.get(p).is_none_or(String::is_empty))
            {
                return Some("waiting for a pull request head");
            }
            if self.checks_ok != Some(true) {
                return Some("waiting for CI");
            }
        }
        None
    }
}

fn lane(node: &Node) -> StageWord {
    match node.kind {
        Kind::Session if node.is_worktree() => StageWord::Ready,
        Kind::Session => StageWord::New,
        Kind::Review => StageWord::InReview,
        Kind::Merge => StageWord::Merging,
        Kind::Run => StageWord::Unknown,
    }
}

fn input(node: &Node) -> String {
    let name = &node.name;
    if matches!(name.as_str(), "new" | "ready")
        || name.starts_with("flow:")
        || StageWord::ALL
            .iter()
            .any(|w| w.name() == name && *w != lane(node))
    {
        format!("flow:{name}")
    } else {
        name.clone()
    }
}

fn allowed(i: &Issue, flow: &Flow, target: &Node, queue: bool) -> Result<(), String> {
    let id = &i.id;
    if i.stage == Stage::Done {
        return Err(format!("{id} is done: reopen it in its tracker"));
    }
    if i.has_merged || !i.merged.is_empty() {
        let repos = i
            .merged
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "{id} has its pull request in {repos} merged: the loop cannot undo a merge"
        ));
    }
    if i.selection.issued.is_some() {
        return Err(format!("{id} has a merge in flight"));
    }
    if i.selection
        .closing
        .as_ref()
        .is_some_and(|c| c.comment == crate::finding::Comment::Sent)
    {
        return Err(format!("{id} has its finding on the way to its tracker"));
    }
    if let Some(why) = finding_move_refusal(i, flow, target, &BTreeMap::new()) {
        return Err(why);
    }
    let name = &target.name;
    let active = i.active_reviews().any(|r| r.stage == *name)
        || i.pending_command().is_some_and(|job| job.stage == *name)
        || (i.stage == Stage::New && flow.stage_of(Step::Refine) == Some(target))
        || flow.place(i).is_some_and(|p| {
            p.stage == *name
                && (p.kind != Kind::Run || !flow.before_merge(name))
                && !(i.review_ok && p.kind == Kind::Review)
        });
    if active
        && !(queue
            && matches!(
                i.stage,
                Stage::Refining | Stage::Working | Stage::Fixing { .. }
            ))
    {
        return Err(format!("{id} is already at {name}"));
    }
    Ok(())
}

impl World {
    pub(crate) fn move_blocked(&self, i: &Issue) -> bool {
        i.move_serial().is_some()
            && (i.move_wait().is_some()
                || self.stopped_by(&i.id).is_some()
                || (!matches!(i.stage, Stage::New | Stage::Refining)
                    && i.depends_on.iter().any(|id| {
                        id != &i.id && self.issues.get(id).is_none_or(|on| on.stage != Stage::Done)
                    })))
    }

    pub fn may_move(&self, issue: &Issue, stage: &str) -> Result<(), String> {
        self.stage_move(issue, stage).map(|_| ())
    }

    pub fn moves_of(&self, issue: &Issue) -> Vec<String> {
        self.move_names(issue, &self.issue_flow(&issue.id)).0
    }

    pub(crate) fn move_names(&self, issue: &Issue, flow: &Flow) -> (Vec<String>, Vec<StageWord>) {
        flow.stages
            .iter()
            .filter(|s| allowed(issue, flow, s, false).is_ok())
            .map(|s| (input(s), lane(s)))
            .unzip()
    }

    pub(crate) fn stage_move(&self, i: &Issue, name: &str) -> Result<StageMove, String> {
        let flow = self.issue_flow(&i.id);
        let queue = matches!(name, "new" | "ready");
        let target = match name {
            "new" => flow.stage_of(Step::Refine),
            "ready" => flow.stage_of(Step::Author),
            _ => flow.stages.iter().find(|s| input(s) == name),
        }
        .ok_or_else(|| {
            format!(
                "no stage {name} for move on {}; use {}",
                i.id,
                flow.stages.iter().map(input).collect::<Vec<_>>().join(", ")
            )
        })?;
        allowed(i, &flow, target, queue)?;
        let target_name = &target.name;
        let prior = flow.ancestors(target_name);
        let mut reset: BTreeSet<_> = flow
            .descendants(target_name)
            .into_iter()
            .map(str::to_owned)
            .collect();
        reset.insert(target_name.clone());
        let state = i.flow.as_ref();
        let place = flow.place(i);
        let mut completed = state.map(|f| f.completed.clone()).unwrap_or_default();
        if state.is_none()
            && let Some(p) = &place
        {
            completed.extend(flow.ancestors(&p.stage).into_iter().map(str::to_owned));
            if i.review_ok && p.kind == Kind::Review {
                completed.insert(p.stage.clone());
            }
        }
        let visited = |n: &str| {
            state
                .and_then(|f| f.stage_rounds.get(n))
                .copied()
                .unwrap_or_else(|| {
                    u8::from(completed.contains(n) || place.as_ref().is_some_and(|p| p.stage == n))
                })
        };
        let skipped: BTreeMap<_, _> = prior
            .into_iter()
            .filter(|s| !completed.contains(*s))
            .map(|n| {
                let current = visited(n);
                let active = place.as_ref().is_some_and(|p| p.stage == n)
                    || i.active_reviews().any(|r| r.stage == n)
                    || i.pending_command().is_some_and(|job| job.stage == n);
                let round = if active {
                    current.max(1)
                } else {
                    current.saturating_add(1)
                };
                (n.to_owned(), round)
            })
            .collect();
        if let Some(why) = finding_move_refusal(i, &flow, target, &skipped) {
            return Err(why);
        }
        let round = visited(target_name).saturating_add(1);
        let phase = match target.kind {
            Kind::Session if target.is_worktree() => Stage::Ready,
            Kind::Session => Stage::New,
            Kind::Merge => Stage::Merging,
            Kind::Run if flow.is_pre_worktree(target_name) => Stage::Refining,
            _ => Stage::InReview { round },
        };
        let displaced = self
            .agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(&i.id) && !self.before_move(a))
            .filter(|a| {
                let stage = a.stage.as_deref().or_else(|| {
                    let step = match a.role {
                        Role::Author => Step::Author,
                        Role::Refiner => Step::Refine,
                        Role::Reviewer | Role::Arbiter => Step::Review,
                        _ => return None,
                    };
                    flow.stage_of(step).map(|s| s.name.as_str())
                });
                stage.is_some_and(|s| reset.contains(s) || skipped.contains_key(s))
            })
            .map(|a| (a.id.clone(), a.execution))
            .collect();
        Ok(StageMove {
            target: target_name.clone(),
            phase,
            round,
            skipped,
            reset,
            displaced,
        })
    }

    pub(crate) fn apply_stage_move(
        &mut self,
        id: &IssueId,
        change: &StageMove,
        at: u64,
        out: &mut Vec<Effect>,
    ) {
        let def = self.issue_flow(id);
        let Some(target) = def.stage_by_name(&change.target) else {
            return;
        };
        let Some(i) = self.issues.get(id) else { return };
        let affected = |s: &str| change.reset.contains(s) || change.skipped.contains_key(s);
        let author = def
            .stage_of(Step::Author)
            .is_some_and(|s| affected(&s.name));
        let group = self.stage_group(i, if author { Step::Author } else { Step::Review });
        let mut state = i.flow.clone().unwrap_or_default();
        if i.flow.is_none()
            && let Some(p) = def.place(i)
        {
            state
                .completed
                .extend(def.ancestors(&p.stage).into_iter().map(str::to_owned));
            for n in &state.completed {
                state.stage_rounds.insert(n.clone(), 1);
            }
            state.stage_rounds.insert(p.stage.clone(), p.round);
            if p.kind == Kind::Review && i.review_ok {
                state.completed.insert(p.stage);
            }
        }
        if i.pending_command().is_some_and(|j| affected(&j.stage)) {
            self.cancel_command(id, at);
            state.command = None;
        }
        for (agent, execution) in &change.displaced {
            if let Some(a) = self.agents.get(agent)
                && a.execution == *execution
                && a.issue.as_ref() == Some(id)
            {
                state.displaced.insert(agent.clone(), self.applied);
                if a.state != AgentState::Ended {
                    out.push(Effect::StopAgent {
                        agent: agent.clone(),
                    });
                }
            }
        }
        state.completed.retain(|s| !affected(s));
        state.retain_reviews(|r| !affected(&r.stage));
        state.review_budgets.retain(|s, _| !affected(s));
        state.last_review.retain(|s, _| !affected(s));
        state.passed_commands.retain(|s, _| !affected(s));
        state.waived_reviews.retain(|s| !affected(s));
        state.stage_results.retain(|s, _| !affected(s));
        state.revised_by = None;
        for (name, round) in &change.skipped {
            state.completed.insert(name.clone());
            state.skipped.entry(name.clone()).or_default().push(*round);
            state.stage_rounds.insert(name.clone(), *round);
        }
        state.last_move = Some((self.applied, change.target.clone(), change.round));
        let i = self.issues.get_mut(id).unwrap();
        i.selection.deferred = None;
        i.selection.closing = None;
        i.selection.stages.retain(|s| !affected(&s.stage.name));
        i.selection.merges.clear();
        i.selection.merge_execution = i.selection.merge_execution.saturating_add(1);
        i.group = i.group.clone().or(group);
        i.stage = change.phase;
        i.fix.clear();
        i.told = false;
        i.fix_keeps_round = false;
        if target.kind != Kind::Merge
            || change
                .skipped
                .keys()
                .any(|s| def.stage_by_name(s).is_some_and(|n| n.kind == Kind::Review))
        {
            i.review_ok = false;
            i.review_waived = false;
        }
        let mut folders = Vec::new();
        let obsolete_check = i.preparing().is_some_and(|job| {
            matches!(&job.action, crate::stage_check::Action::Check { stage, .. } if affected(stage))
        });
        if author || obsolete_check {
            i.preparation.cancel();
        }
        if author {
            i.forget_checks();
            i.tests = None;
            i.branches.clear();
            i.fork_pulls.clear();
            i.pulls.clear();
            i.tidy.reopen();
            i.heads.clear();
            i.closed.clear();
            i.revised_from.clear();
            i.round = 0;
            i.send_backs = 0;
            i.escalations.clear();
            i.review_meters.clear();
            i.set_checks(CheckState::Waiting);
            folders = i.take_folders();
        }
        if i.stage == Stage::New {
            i.group = None;
            i.plan = None;
        }
        if target.kind == Kind::Review {
            state.enter_review(
                target,
                def.is_pre_worktree(&target.name),
                def.source_note(&state, &target.name),
                1,
                true,
            );
            if let Some(primary) = state.siblings.pop_if(|r| r.stage == target.name)
                && let Some(other) = state.review.replace(primary)
            {
                state.siblings.insert(0, other);
            }
            state.stage.clone_from(&target.name);
            i.round = 1;
            i.stage = Stage::InReview { round: 1 };
        } else {
            state.enter(&target.name);
            if target.kind == Kind::Run {
                def.queue_command(&mut state, target);
            }
        }
        state.stage_rounds.insert(target.name.clone(), change.round);
        i.flow = Some(state);
        self.record_step_rewind(id, &target.name);
        let mut release = Vec::new();
        self.release(folders, &mut release);
        if self.decides(&crate::Stream::Issue(id.clone())) {
            out.extend(release);
        }
        let i = &self.issues[id];
        if self.paused(i) || self.stopped_by(id).is_some() || i.move_wait().is_some() {
            return;
        }
        if target.kind == Kind::Review
            && let Some(group) = &i.group
            && (def.is_pre_worktree(&target.name) || i.checks_ok == Some(true))
        {
            out.extend(target.reviewers.iter().map(|_| Effect::StartAgent {
                group: group.clone(),
                issue: id.clone(),
                role: Role::Reviewer,
                folder: None,
            }));
        }
        if target.kind == Kind::Merge && !self.person_merges(id) {
            out.push(Effect::Merge { issue: id.clone() });
        }
    }
    /// Whether `agent` started, or was assigned to its issue, before a person
    /// last moved that issue. Its step is then over for good
    /// ([`World::over_for_good`]).
    pub fn before_move(&self, agent: &Agent) -> bool {
        agent
            .issue
            .as_ref()
            .and_then(|id| self.issues.get(id))
            .is_some_and(|i| {
                let start = agent.assigned_at.unwrap_or(agent.started);
                i.moved.is_some_and(|m| start < m.at)
                    || i.flow
                        .as_ref()
                        .and_then(|f| f.displaced.get(&agent.id))
                        .is_some_and(|at| start < *at)
            })
    }

    /// Why `agent` may not run `step` on its issue because a person moved the
    /// issue after it started; `None` when it started after the last move, or
    /// the issue was never moved.
    pub(crate) fn moved_past(&self, agent: &Agent, step: &str) -> Option<String> {
        if !self.before_move(agent) {
            return None;
        }
        let issue = agent.issue.as_ref()?;
        let i = self.issues.get(issue)?;
        let to = i
            .moved
            .filter(|m| agent.assigned_at.unwrap_or(agent.started) < m.at)
            .map(|m| m.to);
        let now = self.running(issue, agent.role).map_or_else(
            || format!("no {} is working on it now", agent.role.name()),
            |a| format!("{} is working on it now", a.id),
        );
        let what = if to == Some(Stage::Refining) {
            format!("sent {issue} to a refiner")
        } else {
            let name = to
                .map(text::stage)
                .or_else(|| i.flow.as_ref()?.last_move.as_ref().map(|m| m.1.clone()))?;
            format!("moved {issue} to {name}")
        };
        Some(format!(
            "{step} for {issue} is refused: a person {what} after {} started, so its step is \
             over and its session is being stopped; {now}",
            agent.id
        ))
    }

    /// Each pull request of `issue` on record, by repository in the order they
    /// merge: what a move of it drops and leaves open on the code host.
    pub fn open_pulls(&self, issue: &IssueId) -> Vec<(ProjectId, String)> {
        self.issues.get(issue).map_or_else(Vec::new, |i| {
            self.pulls_of(i)
                .into_iter()
                .filter(|(repo, _)| !i.merged.contains(*repo))
                .map(|(repo, number)| (repo.clone(), number.clone()))
                .collect()
        })
    }

    /// Replays a queue move to new or ready.
    pub(crate) fn apply_move(&mut self, issue: &IssueId, stage: Stage, out: &mut Vec<Effect>) {
        let Some(i) = self.issues.get(issue) else {
            return;
        };
        if i.stage == Stage::Done
            || i.finishing()
            || i.stage == stage
            || (stage == Stage::Ready && matches!(i.stage, Stage::New | Stage::Refining))
        {
            return;
        }
        self.take_back(issue, stage, out);
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        i.preparation.cancel();
        i.stage = stage;
        if stage == Stage::New {
            i.group = None;
            i.plan = None;
        } else {
            i.set_checks(CheckState::Waiting);
        }
    }

    /// What a person's move and a send to a refiner do alike to `issue`: its
    /// agents are stopped, its work folders released, and its pull requests,
    /// checks and review rounds go. The caller sets the stage.
    pub(crate) fn take_back(&mut self, issue: &IssueId, to: Stage, out: &mut Vec<Effect>) {
        out.extend(
            self.agents
                .values()
                .filter(|a| a.issue.as_ref() == Some(issue) && a.state != AgentState::Ended)
                .map(|a| Effect::StopAgent {
                    agent: a.id.clone(),
                }),
        );
        self.settle_taken_back(issue);
        let at = self.applied;
        let prior = if to == Stage::Ready && self.issue_flows_enabled() {
            let old = self.issue_flow(issue);
            old.stage_of(crate::model::Step::Author).map(|stage| {
                old.ancestors(&stage.name)
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<std::collections::BTreeSet<_>>()
            })
        } else {
            None
        };
        if let Some(i) = self.issues.get_mut(issue) {
            i.selection.stages.retain(|s| {
                prior
                    .as_ref()
                    .is_some_and(|names| names.contains(&s.stage.name))
            });
            i.selection.merges.clear();
        }
        let def = self.issue_flow(issue);
        self.record_step_rewind(issue, def.stage_name(to.into()));
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        let folders = i.take_folders();
        i.review_ok = false;
        i.forget_checks();
        i.pulls.clear();
        i.tidy.reopen();
        i.merged.clear();
        i.branches.clear();
        i.fork_pulls.clear();
        i.closed.clear();
        i.fix.clear();
        i.told = false;
        i.fix_keeps_round = false;
        i.review_meters.clear();
        i.round = 0;
        i.review_waived = false;
        i.reviews.clear();
        i.send_backs = 0;
        i.escalations.clear();
        if let Some(flow) = &mut i.flow
            && let Some(target) = def.stage_at(to.into())
        {
            flow.retain_reviews(|_| false);
            flow.enter(&target.name);
            flow.review_budgets.clear();
            flow.last_review.clear();
            flow.waived_reviews.clear();
            flow.revised_by = None;
            flow.completed = def
                .ancestors(&target.name)
                .into_iter()
                .map(str::to_owned)
                .collect();
            flow.stage_results.retain(|s, _| flow.completed.contains(s));
        } else {
            i.flow = None;
        }
        i.close_peers("a person moved the issue");
        i.moved = Some(Moved { at, to });
        self.release(folders, out);
    }
}
