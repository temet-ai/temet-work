//! A person's move of an issue to another stage (`temet-work move`): which moves
//! the loop takes, what each does to the issue's agents, folders, pull requests
//! and review rounds, and what the reply says.

use crate::finding::finding_move_refusal;
use crate::model::{Agent, Issue, Stage};
use crate::text;
use crate::world::World;
use temet_work_model::moves::{allowed, input};

use crate::flow::Kind;
use crate::model::{Role, StageMove, Step};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
pub(crate) fn may_move(world: &World, issue: &Issue, stage: &str) -> Result<(), String> {
    stage_move(world, issue, stage).map(|_| ())
}

pub(crate) fn stage_move(world: &World, i: &Issue, name: &str) -> Result<StageMove, String> {
    let flow = world.issue_flow(&i.id);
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
    let displaced = world
        .agents
        .values()
        .filter(|a| a.issue.as_ref() == Some(&i.id) && !world.before_move(a))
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

/// Why `agent` may not run `step` on its issue because a person moved the
/// issue after it started; `None` when it started after the last move, or
/// the issue was never moved.
pub(crate) fn moved_past(world: &World, agent: &Agent, step: &str) -> Option<String> {
    if !world.before_move(agent) {
        return None;
    }
    let issue = agent.issue.as_ref()?;
    let i = world.issues.get(issue)?;
    let to = i
        .moved
        .filter(|m| agent.assigned_at.unwrap_or(agent.started) < m.at)
        .map(|m| m.to);
    let now = world.running(issue, agent.role).map_or_else(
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
