//! The analyst and the changes it offers: when an analysis starts, what an offering may
//! name, the gates every offering goes through by one function ([`crate::offering::offering_events`]),
//! and what an analyst may not read (`docs/commands.md`, `docs/objects.md`).

use temet_work_command::offering::analyst_agent;
pub use temet_work_command::offering::{
    hidden_from, hidden_paths, holdout_issue, next_offering, offer_offering, overturn_offering,
    role_in_flight, stage_in_flight, text_for_analyst,
};

pub use temet_work_model::offering::{
    Analyses, Analysis, AnalysisEnd, CHECK_TRIES, CaseResult, Change, CheckRun, Fall, Gate,
    InstructionRules, LESSON_KINDS, NO_COST_MS, NewLesson, Offer, Offering, OfferingState,
    OfferingStep, Overturned, ReplayChange, ReplayReport, ReplayRun, SCORER_PATHS, TRENDS_RETRY_MS,
    Trigger, WORKING_TRIES, is_hidden, issue_score, judge, piece_text_refused, replay_event,
};

use std::collections::BTreeSet;

use crate::cases::Side;
#[cfg(test)]
use crate::corpus::Rule;
#[cfg(test)]
#[cfg(test)]
use crate::effect::Effect;
use crate::event::Event;
use crate::experiment::{self, Judge, Origin, ReplayMeasure, Start};
#[cfg(test)]
#[cfg(test)]
use crate::ids::MachineId;
#[cfg(test)]
use crate::ids::OfferingId;
use crate::ids::{AgentId, IssueId, ProjectId};
#[cfg(test)]
#[cfg(test)]
use crate::model::Step;
use crate::model::{AgentState, Role, Stage};
#[cfg(test)]
#[cfg(test)]
use crate::settings::Scope;
use crate::trend::{DAY_MS, stage_of};
#[cfg(test)]
use crate::variants::{Do, Piece, Place};
use crate::world::World;

/// The analyses' ends due at `now_ms` (analyst done, session ended, budget reached)
/// and, when `start`, each analysing group's start: on its worst fall not acted on,
/// else after `analyse_every` days on its worst score group with no change in flight.
pub fn analysis_events(world: &World, now_ms: u64, start: bool) -> Vec<Event> {
    let mut out = Vec::new();
    for a in world.analyses.values().filter(|a| a.running()) {
        let ended = world
            .agents
            .get(&a.agent)
            .is_some_and(|x| x.state == AgentState::Ended);
        let end = if a.done {
            Some(if a.offering.is_some() {
                AnalysisEnd::Offered
            } else {
                AnalysisEnd::Done
            })
        } else if ended {
            Some(AnalysisEnd::Ended)
        } else {
            world
                .over_budget(a, now_ms)
                .map(|(cents, why)| AnalysisEnd::Budget { cents, why })
        };
        if let Some(end) = end {
            out.push(Event::AnalysisEnded {
                group: a.group.clone(),
                at_ms: now_ms,
                end,
            });
        }
    }
    if !start || world.held {
        return out;
    }
    let Some(trends) = &world.trends else {
        return out;
    };
    let mut names: Vec<String> = Vec::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for g in world.analyst_groups() {
        if world.analyst_budget(&g.id) == 0
            || world.analysing(&g.id).is_some()
            || !world.own_list_has(&g.id)
        {
            continue;
        }
        if !world
            .analyst_runtime(&g.id)
            .is_some_and(|r| world.cost_runtimes.contains(&r))
        {
            continue;
        }
        if world.disk_short(&world.analyst_place(g).0).is_some() {
            continue;
        }
        let free = |key: &str| !taken.contains(key) && !stage_in_flight(world, stage_of(key));
        let fall = world
            .falls
            .values()
            .filter(|f| !f.acted && free(&f.score_group))
            .filter_map(|f| trends.group(&f.score_group))
            .map(|t| t.key.clone())
            .collect::<BTreeSet<_>>();
        let fell = trends.worst(|t| fall.contains(&t.key));
        let (trigger, score_group) = if let Some(t) = fell {
            (
                Trigger::Fell {
                    score_group: t.key.clone(),
                },
                t.key.clone(),
            )
        } else {
            let every = world.analyse_every(&g.id).saturating_mul(DAY_MS);
            let due = world
                .analyses
                .get(&g.id)
                .is_none_or(|a| now_ms >= a.started_ms.saturating_add(every));
            let worst = trends.worst(|t| free(&t.key));
            match (due, worst) {
                (true, Some(t)) => (Trigger::Weekly, t.key.clone()),
                _ => continue,
            }
        };
        taken.insert(score_group.clone());
        let agent = world.next_analyst(&names);
        names.push(agent.clone());
        out.push(Event::AnalysisStarted {
            group: g.id.clone(),
            agent: AgentId::new(agent),
            trigger,
            score_group,
            at_ms: now_ms,
        });
    }
    out
}

/// Whether `by` names an analyst: its `cases` reads list the working set
/// alone and print a case without its hidden tests.
pub fn is_analyst(world: &World, by: Option<&AgentId>) -> bool {
    analyst_agent(world, by).is_some()
}

/// The holdout issues whose steps an analyst's `scores` read leaves out:
/// none for any other sender.
pub fn scores_hidden(world: &World, by: Option<&AgentId>) -> BTreeSet<IssueId> {
    if analyst_agent(world, by).is_some() {
        world.holdout_issues()
    } else {
        BTreeSet::new()
    }
}

/// `command` as it is answered for the sender `by`: an analyst's code reads
/// leave out the hidden paths, and whatever a client sent in `hide` is replaced for
/// every sender.
pub fn narrowed(
    world: &World,
    by: Option<&AgentId>,
    mut command: crate::Command,
) -> crate::Command {
    let analyst = analyst_agent(world, by).is_some();
    match &mut command {
        crate::Command::SearchIssues { project, hide, .. } => {
            *hide = scores_hidden(world, by)
                .into_iter()
                .filter(|id| id.project == *project)
                .map(|id| id.key)
                .collect();
        }
        crate::Command::Offers { project, hide }
        | crate::Command::Search { project, hide, .. }
        | crate::Command::Code { project, hide, .. } => {
            *hide = if analyst {
                hidden_paths(world, project)
            } else {
                Vec::new()
            };
        }
        crate::Command::Change { issue, hide, .. } => {
            *hide = if analyst {
                let mut projects: BTreeSet<ProjectId> = BTreeSet::from([issue.project.clone()]);
                if let Some(i) = world.issues.get(issue) {
                    projects.extend(i.pulls.keys().cloned());
                }
                let paths: BTreeSet<String> = projects
                    .iter()
                    .flat_map(|p| hidden_paths(world, p))
                    .collect();
                paths.into_iter().collect()
            } else {
                Vec::new()
            };
        }
        _ => {}
    }
    command
}

/// The control of a replay of a change to `role`'s brief passages on `project`: the
/// newest agent of that role there with a runtime, model and launch text whose spans
/// are kept ([`crate::records::spans_key`]); or why there is none.
pub fn agent_control(
    world: &World,
    project: &ProjectId,
    role: Role,
) -> Result<crate::replay::AgentControl, String> {
    world
        .agents
        .values()
        .filter(|a| a.role == role && a.issue.as_ref().is_some_and(|i| i.project == *project))
        .filter_map(|a| {
            let brief = a.brief.clone()?;
            world.text_mark(project, &crate::records::spans_key(&brief))?;
            let control = crate::replay::AgentControl {
                agent: a.id.to_string(),
                runtime: a.runtime.clone()?,
                model: a.model.clone()?,
                effort: a.effort.clone(),
                brief,
            };
            Some((a.started, control))
        })
        .max_by_key(|(started, _)| *started)
        .map(|(_, control)| control)
        .ok_or_else(|| {
            format!(
                "no {} agent of {project} recorded its runtime, model and a brief whose \
                     passage spans are kept, so a brief piece has no recorded brief to go into",
                role.name()
            )
        })
}

/// The live experiment an offering that won the holdout starts, or why it
/// cannot.
fn live_start(world: &World, o: &Offering) -> Result<Event, String> {
    let variant = match &o.change {
        Change::Agent {
            runtime,
            model,
            effort,
        } => experiment::Variant::Agent {
            role: o.role,
            runtime: runtime.clone(),
            model: model.clone(),
            effort: effort.clone(),
        },
        Change::Pieces { .. } => experiment::Variant::Corpus {
            role: o.role,
            name: format!("offering-{}", o.id.0),
        },
        _ => return Err("only a change of pieces or of an agent runs live".into()),
    };
    let (score, better) = issue_score(&o.measure);
    let replay = o
        .holdout
        .as_ref()
        .map(|r| ReplayMeasure {
            measure: r.measure.clone(),
            difference: r.diff_milli,
            low: r.low_milli,
            high: r.high_milli,
            cost_cents: r.offering_cents,
        })
        .into_iter()
        .collect();
    crate::experiment::experiment_start(
        world,
        &Start {
            project: o.project.clone(),
            variant,
            share: 50,
            judge: Judge {
                score: score.into(),
                better,
            },
            size: experiment::LEAST_SIZE,
            budget: experiment::Budget::default(),
            origin: Origin::Gate(format!("offering-{}", o.id.0)),
            replay,
        },
    )
}

/// What the gates make due for each offering, read from state on every round of the
/// daemon deciding the global stream: checks, then working set, holdout once, live,
/// and a filed issue's outcome. A replay started before run `run_ms` was lost.
pub fn offering_events(world: &World, now_ms: u64, run_ms: u64) -> Vec<Event> {
    let mut out = Vec::new();
    for o in world.offerings.values() {
        let ratio = world.cost_ratio_milli(&world.agent_scope(&o.group, None));
        match &o.state {
            OfferingState::Checking if o.change.replayed() => {
                if world.takes_stage_checks && matches!(o.change, Change::Pieces { .. }) {
                    match world.offering_checks.get(&o.id) {
                        None => {
                            out.push(Event::OfferingCheckStarted {
                                id: o.id,
                                run_ms,
                                tries: 1,
                            });
                            continue;
                        }
                        Some(run) if !run.done => {
                            if run.run_ms != run_ms {
                                out.push(if run.tries < CHECK_TRIES {
                                    Event::OfferingCheckStarted {
                                        id: o.id,
                                        run_ms,
                                        tries: run.tries + 1,
                                    }
                                } else {
                                    Event::OfferingChecked {
                                        id: o.id,
                                        findings: Vec::new(),
                                        unread: vec!["the check was lost to a restart".into()],
                                        at_ms: now_ms,
                                    }
                                });
                            }
                            continue;
                        }
                        Some(_) => {}
                    }
                }
                if !world.takes_replays {
                    out.push(World::gate_step(
                        o,
                        Gate::Working,
                        false,
                        "no part in this build runs replays".into(),
                        now_ms,
                    ));
                } else if world.offering_replay_budget(o) == 0 {
                    out.push(World::gate_step(
                        o,
                        Gate::Working,
                        false,
                        format!(
                            "replay_budget is 0 for {}, so a replay starts no agent",
                            o.project
                        ),
                        now_ms,
                    ));
                } else {
                    out.push(World::replay_start(o, Side::Working, run_ms, 1));
                }
            }
            OfferingState::Working => {
                if let Some(report) = &o.working {
                    let (win, why) = judge(report, ratio);
                    out.push(World::gate_step(o, Gate::Working, win, why, now_ms));
                    if win {
                        out.push(World::replay_start(o, Side::Holdout, run_ms, 1));
                    }
                    continue;
                }
                let Some(last) = o.last_replay(Side::Working) else {
                    out.push(World::replay_start(o, Side::Working, run_ms, 1));
                    continue;
                };
                let lost = last
                    .lost
                    .clone()
                    .or_else(|| (last.run_ms != run_ms).then(|| "lost to a restart".to_string()));
                if let Some(why) = lost {
                    if last.lost.is_none() {
                        out.push(Event::OfferingReplayLost {
                            id: o.id,
                            set: Side::Working,
                            why: why.clone(),
                        });
                    }
                    if last.tries < WORKING_TRIES {
                        out.push(World::replay_start(
                            o,
                            Side::Working,
                            run_ms,
                            last.tries + 1,
                        ));
                    } else {
                        out.push(World::gate_step(
                            o,
                            Gate::Working,
                            false,
                            format!("its working-set replay was lost {WORKING_TRIES} times: {why}"),
                            now_ms,
                        ));
                    }
                }
            }
            OfferingState::Holdout => {
                if let Some(report) = &o.holdout {
                    let (win, why) = judge(report, ratio);
                    out.push(World::gate_step(o, Gate::Holdout, win, why, now_ms));
                    if win {
                        match live_start(world, o) {
                            Ok(e) => out.push(e),
                            Err(why) => out.push(Event::OfferingSettled {
                                id: o.id,
                                state: OfferingState::Won,
                                why,
                                at_ms: now_ms,
                            }),
                        }
                    }
                    continue;
                }
                match o.last_replay(Side::Holdout) {
                    None if world.takes_replays => {
                        out.push(World::replay_start(o, Side::Holdout, run_ms, 1));
                    }
                    None => out.push(World::gate_step(
                        o,
                        Gate::Holdout,
                        false,
                        "no part in this build runs replays".into(),
                        now_ms,
                    )),
                    Some(last) => {
                        let lost = last.lost.clone().or_else(|| {
                            (last.run_ms != run_ms).then(|| "lost to a restart".to_string())
                        });
                        if let Some(why) = lost {
                            out.push(World::gate_step(
                                o,
                                Gate::Holdout,
                                false,
                                format!(
                                    "interrupted: {why}; the holdout runs once, so it is not \
                                         run again"
                                ),
                                now_ms,
                            ));
                        }
                    }
                }
            }
            OfferingState::Won if o.experiment.is_none() && o.why.is_none() => {
                match live_start(world, o) {
                    Ok(e) => out.push(e),
                    Err(why) => out.push(Event::OfferingSettled {
                        id: o.id,
                        state: OfferingState::Won,
                        why,
                        at_ms: now_ms,
                    }),
                }
            }
            OfferingState::Live => {
                let ended = o
                    .experiment
                    .and_then(|e| world.experiments.get(&e))
                    .map(|e| e.state);
                let settled = match ended {
                    Some(experiment::State::Kept) => Some(OfferingState::Kept),
                    Some(experiment::State::Reverted) => Some(OfferingState::Reverted),
                    _ => None,
                };
                if let Some(state) = settled {
                    out.push(Event::OfferingSettled {
                        id: o.id,
                        why: format!("its experiment ended {}", state.line()),
                        state,
                        at_ms: now_ms,
                    });
                }
            }
            OfferingState::Filed => {
                let Some(issue) = o.filed.as_ref().and_then(|i| world.issues.get(i)) else {
                    continue;
                };
                if issue.stage == Stage::Done {
                    let (state, why) = if issue.merged.is_empty() {
                        (
                            OfferingState::Lost { at: Gate::Outcome },
                            format!("{} was closed without a merge", issue.id),
                        )
                    } else {
                        (OfferingState::Kept, format!("{} merged", issue.id))
                    };
                    out.push(Event::OfferingSettled {
                        id: o.id,
                        state,
                        why,
                        at_ms: now_ms,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
#[path = "offering_tests.rs"]
mod tests;
