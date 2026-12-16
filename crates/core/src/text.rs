//! The loop's state as plain text, for the command line, for agents and for
//! tests: one section per kind of object, one line per object.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::IssueText;
use crate::flow::Flow;
use crate::ids::{GroupId, IssueId};
use crate::model::{Agent, AgentState, Issue, PointState, Review, Role, Stage, Step};
use crate::placement::{Hold, StartWait, Unlisted, Why};
use crate::world::World;

pub fn functions(world: &World, by: Option<&crate::ids::AgentId>, id: &IssueId) -> String {
    let Some(issue) = world.issues.get(id) else {
        return String::new();
    };
    let (functions, matches) = match &issue.plan {
        _ if issue.stage == Stage::Done => (
            issue.publication.functions.clone(),
            world.plans.matches_functions(
                id,
                &issue.publication.functions,
                &issue.publication.repositories,
            ),
        ),
        Some(plan) => (
            plan.functions.clone(),
            world
                .plans
                .matches(id)
                .into_iter()
                .map(|(name, peers)| {
                    (
                        name.to_string(),
                        peers
                            .into_iter()
                            .cloned()
                            .collect::<std::collections::BTreeSet<_>>(),
                    )
                })
                .collect(),
        ),
        None => return String::new(),
    };
    let analyst = world.is_analyst(by);
    let mut lines = Vec::new();
    for name in functions.iter().collect::<std::collections::BTreeSet<_>>() {
        let peers = matches
            .get(name.as_str())
            .into_iter()
            .flat_map(|ids| ids.iter())
            .filter(|peer| !analyst || !world.holdout_issue(peer))
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        lines.push(if peers.is_empty() {
            name.clone()
        } else {
            format!("{name}  {}", peers.join(", "))
        });
    }
    lines.join("\n")
}

/// A stage in a word or two.
pub fn stage(stage: Stage) -> String {
    match stage {
        Stage::New => "new".into(),
        Stage::Refining => "refining".into(),
        Stage::Ready => "ready".into(),
        Stage::Working => "working".into(),
        Stage::InReview { round } => format!("in review, round {round}"),
        Stage::Fixing { round } => format!("fixing, round {round}"),
        Stage::Arbitration { round } => format!("with the arbiter after round {round}"),
        Stage::Merging => "merging".into(),
        Stage::Done => "done".into(),
    }
}

/// The `experiments` page: every experiment, newest first, and each rule on trial
/// or tried as one. A running experiment shows its arms, with each arm's score
/// when `scores` are given; a finished one shows its result and outcome decision.
pub fn experiments_page(world: &World, scores: Option<&[crate::scores::IssueScore]>) -> String {
    use crate::experiment::{Arm, ExperimentRef, State, milli};
    let mut out = String::new();
    let decision_line = |of: ExperimentRef, id: Option<crate::ids::DecisionId>| -> String {
        let d = id.and_then(|id| world.decisions.get(&id)).or_else(|| {
            world.decisions.values().find(|d| {
                matches!(d.kind, crate::model::DecisionKind::Experiment { experiment } if experiment == of)
            })
        });
        match d {
            None => "  outcome decision: none recorded\n".into(),
            Some(d) => {
                let overturn = match d.overturned_to {
                    Some(to) => format!(
                        "overturned by a person to \"{}\": {}",
                        d.options.get(to).map_or("?", String::as_str),
                        d.overturn_reason
                    ),
                    None => "not overturned".into(),
                };
                format!(
                    "  outcome decision {}: \"{}\", made by {}, {overturn}\n",
                    d.id.0,
                    d.options.get(d.chosen).map_or("?", String::as_str),
                    d.by
                )
            }
        }
    };
    for e in world.experiments.values().rev() {
        let _ = writeln!(
            out,
            "experiment {} of {}: {}",
            e.id.0,
            e.project,
            e.state.name()
        );
        let _ = writeln!(out, "  variant: {}", e.variant.line());
        let mut budget = Vec::new();
        if let Some(c) = e.budget.spend_cents {
            budget.push(format!("spend at most {c} cents"));
        }
        if let Some(p) = e.budget.cost_percent {
            budget.push(format!("cost per issue at most {p}% of the control's"));
        }
        let _ = writeln!(
            out,
            "  {}% of new issues get it; judged by {} ({} is better); {} done issues per arm; \
             budget: {}",
            e.share,
            e.judge.score,
            e.judge.better.name(),
            e.size,
            if budget.is_empty() {
                "none".into()
            } else {
                budget.join(", ")
            }
        );
        let _ = writeln!(out, "  started by {}", e.origin.line());
        for m in &e.replay {
            let cost = m
                .cost_cents
                .map_or(String::new(), |c| format!(", cost {c} cents"));
            let _ = writeln!(
                out,
                "  replay report: {} difference {} [{}, {}]{cost}",
                m.measure,
                milli(m.difference),
                milli(m.low),
                milli(m.high)
            );
        }
        match &e.result {
            None => {
                for arm in [Arm::Control, Arm::Variant] {
                    let members: Vec<&IssueId> = e.arm(arm).collect();
                    let done: Vec<&&IssueId> = members
                        .iter()
                        .filter(|i| world.issues.get(**i).is_none_or(|i| i.stage == Stage::Done))
                        .collect();
                    let so_far = scores.map(|s| {
                        let values: Vec<f64> = s
                            .iter()
                            .filter(|x| done.iter().any(|d| ***d == x.issue))
                            .filter_map(|x| crate::scores::issue_value(x, &e.judge.score))
                            .collect();
                        if values.is_empty() {
                            format!("; {} so far: none scored", e.judge.score)
                        } else {
                            format!(
                                "; {} so far: {:.3} (n={})",
                                e.judge.score,
                                values.iter().sum::<f64>() / values.len() as f64,
                                values.len()
                            )
                        }
                    });
                    let _ = writeln!(
                        out,
                        "  {}: {} joined, {} done{}",
                        arm.name(),
                        members.len(),
                        done.len(),
                        so_far.unwrap_or_default()
                    );
                }
            }
            Some(r) => {
                for (arm, a) in [(Arm::Control, &r.control), (Arm::Variant, &r.variant)] {
                    let mean = a
                        .mean
                        .map_or("no mean".into(), |m| format!("mean {}", milli(m)));
                    let cost = a.cost_mean_cents.map_or("no cost recorded".into(), |c| {
                        format!("{c} cents per issue")
                    });
                    let _ = writeln!(
                        out,
                        "  {}: {} counted, {} scored, {mean}, {cost}",
                        arm.name(),
                        a.counted.len(),
                        a.scored
                    );
                }
                if let (Some(d), Some((low, high))) = (r.difference, r.interval) {
                    let _ = writeln!(
                        out,
                        "  improvement {} [{}, {}] (95% interval); spent {} cents",
                        milli(d),
                        milli(low),
                        milli(high),
                        r.spent_cents
                    );
                } else {
                    let _ = writeln!(out, "  no interval; spent {} cents", r.spent_cents);
                }
                let _ = writeln!(
                    out,
                    "  {}: {}",
                    if r.kept { "kept" } else { "reverted" },
                    r.why
                );
            }
        }
        if e.state != State::Running {
            out.push_str(&decision_line(ExperimentRef::Split(e.id), e.decision));
        }
    }
    for r in world.rules.values().rev() {
        let Some(t) = r.trial.as_ref() else { continue };
        let _ = writeln!(
            out,
            "experiment rule-{} in group {}: {}",
            r.id.0,
            t.group,
            r.state.name()
        );
        let _ = writeln!(out, "  variant: rule \"{}\" ends the briefs", r.text);
        let _ = writeln!(
            out,
            "  judged by {}; {} issues against as many merged before",
            t.measure.name(),
            t.size
        );
        match &t.result {
            None => {
                let _ = writeln!(
                    out,
                    "  {} of {} joined",
                    world.trial_members(t).len(),
                    t.size
                );
            }
            Some(res) => {
                let _ = writeln!(
                    out,
                    "  before: {} issues, {} overturned, {} rounds; during: {} issues, {} \
                     overturned, {} rounds; {}",
                    res.before.issues,
                    res.before.overturned,
                    res.before.rounds,
                    res.during.issues,
                    res.during.overturned,
                    res.during.rounds,
                    if res.kept { "kept" } else { "reverted" }
                );
                out.push_str(&decision_line(ExperimentRef::Rule(r.id), None));
            }
        }
    }
    if out.is_empty() {
        out.push_str(
            "no experiments; start one with temet-work experiment start PROJECT, or put a \
             proposed rule on trial with temet-work proposal RULE trial\n",
        );
    }
    out
}

/// The reply to a person's accepted move of `issue`: the stage it is at now, the next one when
/// the loop took it at once, and each pull request the move dropped, left open. `dropped` is
/// what [`World::open_pulls`] gave for the issue before the move.
pub fn moved(
    world: &World,
    issue: &crate::ids::IssueId,
    dropped: &[(crate::ids::ProjectId, String)],
) -> String {
    let head = match world.issues.get(issue) {
        Some(i)
            if i.stage == Stage::Done || (i.stage == Stage::New && i.move_serial().is_none()) =>
        {
            format!("{issue} is {}", issue_stage(world, i))
        }
        Some(i) => format!("{issue} is at {}", issue_stage(world, i)),
        None => format!("{issue} is gone"),
    };
    let named = |(repo, number): &(crate::ids::ProjectId, String)| {
        if dropped.len() > 1 || *repo != issue.project {
            format!("{number} in {repo}")
        } else {
            number.clone()
        }
    };
    match dropped {
        [] => head,
        [one] => format!(
            "{head}; the move dropped its pull request {}, which is left open on the code host \
             for you to close or reuse",
            named(one)
        ),
        [first @ .., last] => format!(
            "{head}; the move dropped its pull requests {} and {}, which are left open on the \
             code host for you to close or reuse",
            first.iter().map(named).collect::<Vec<_>>().join(", "),
            named(last)
        ),
    }
}

/// An issue's stage, and "out of scope" when its group no longer covers it.
pub(crate) fn issue_stage(world: &World, issue: &Issue) -> String {
    stage_line(world, issue, &world.issue_flow(&issue.id)).1
}

/// The stage name and the line describing the issue's place.
pub(crate) fn stage_line(world: &World, issue: &Issue, flow: &Flow) -> (String, String) {
    let (name, mut at) = match flow.place(issue) {
        Some(place) => {
            let mut at = format!("{}, round {}", place.stage, place.round);
            if place.waiting {
                at.push_str(", waiting to start");
            }
            if place.with_arbiter {
                at.push_str(", with the arbiter");
            }
            if let Some(state) = &issue.flow {
                for rev in &state.siblings {
                    let round = state.stage_rounds.get(&rev.stage).copied().unwrap_or(1);
                    let _ = write!(at, " / {}, round {round}", rev.stage);
                    if rev.arbitrating {
                        at.push_str(", with the arbiter");
                    }
                }
            }
            (place.stage, at)
        }
        None => {
            let name = stage(issue.stage);
            (name.clone(), name)
        }
    };
    if let Some(why) = issue.move_wait() {
        let _ = write!(at, ", {why}");
    }
    if world.out_of_scope(issue) {
        at.push_str(", out of scope");
    } else if let Some(why) = world.milestone_wait(issue, flow) {
        let _ = write!(at, ", {why}");
    }
    (name, at)
}

/// Where an agent works, after its id: ` on ISSUE`, with `, assigned by a person`
/// when a person put it there, or ` unassigned from ISSUE by a person`, with
/// `, stopping` until it has ended. Empty for an agent on no issue.
pub fn placed(a: &crate::model::Agent) -> String {
    let Some(issue) = &a.issue else {
        return String::new();
    };
    if a.unassigned {
        let stopping = if a.state == AgentState::Ended {
            ""
        } else {
            ", stopping"
        };
        return format!(" unassigned from {issue} by a person{stopping}");
    }
    if a.assigned() {
        return format!(" on {issue}, assigned by a person");
    }
    if let Some(from) = &a.resumed_from {
        return format!(" on {issue}, resumed from {from}");
    }
    format!(" on {issue}")
}

/// An agent's state in a few words.
pub fn agent_state(state: &AgentState) -> String {
    match state {
        AgentState::Working { doing } if doing.is_empty() => "working".into(),
        AgentState::Working { doing } => format!("working: {doing}"),
        AgentState::Idle => "idle".into(),
        AgentState::Blocked { reason } => format!("blocked: {reason}"),
        AgentState::Errored { line, .. } if line.is_empty() => "error".into(),
        AgentState::Errored { line, .. } => format!("error: {line}"),
        AgentState::Ended => "ended".into(),
        AgentState::Unknown => "unknown".into(),
    }
}

/// The line that says the daemon is held, and since when; none while it is not.
pub fn held(world: &World) -> Option<String> {
    world.held.then(|| {
        let since = world
            .held_since
            .map(|at| format!(" since {}", crate::investigation::utc(at)))
            .unwrap_or_default();
        format!(
            "Held{since}: no issue is taken and no investigation starts; an issue with nothing \
             merged gets no new agent, fix, review or merge, and agents at work finish their turn. \
             temet-work resume lifts it."
        )
    })
}

/// What an agent's line says when a person stopped it, whatever state it is
/// in: `stopped by a person at TIME`; none when no person did.
pub fn agent_stopped(world: &World, agent: &crate::ids::AgentId) -> Option<String> {
    let at = world.person_stopped(agent)?;
    let at = at
        .map(|at| format!(" at {}", crate::investigation::utc(at)))
        .unwrap_or_default();
    Some(format!("stopped by a person{at}"))
}

/// What an issue's line says while a person has stopped an agent of it: the
/// agent, since when, and how the issue goes on; none while it is not stopped.
pub fn issue_stopped(world: &World, issue: &Issue) -> Option<String> {
    let agent = world.stopped_by(&issue.id)?;
    let since = world
        .person_stopped(agent)
        .flatten()
        .map(|at| format!(" since {}", crate::investigation::utc(at)))
        .unwrap_or_default();
    Some(format!(
        "stopped by a person ({agent}){since}: no agent starts on it until temet-work start {}",
        issue.id
    ))
}

/// The whole state, with what is wrong now. Done issues are counted, not listed.
pub fn text(world: &World, problems: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    if let Some(line) = held(world) {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "Projects");
    let project = |out: &mut String, p: &crate::model::Project, indent: &str| {
        let from = if p.tracker.is_empty() {
            "issues from its area".to_string()
        } else {
            format!("{} in {}", p.name, p.tracker)
        };
        let leaving = if p.leaving { "; leaving" } else { "" };
        let _ = writeln!(out, "{indent}{}: {from}{leaving}", p.id);
    };
    for a in world.areas.values() {
        let from = if a.tracker.is_empty() {
            String::new()
        } else {
            format!(", issues from {} in {}", a.tracker_name, a.tracker)
        };
        let _ = writeln!(out, "  {} ({}){from}", a.id, a.name);
        for p in a.projects.iter().filter_map(|id| world.projects.get(id)) {
            project(&mut out, p, "    ");
        }
    }
    for p in world.projects.values() {
        if !world.areas.values().any(|a| a.projects.contains(&p.id)) {
            project(&mut out, p, "  ");
        }
    }
    let _ = writeln!(out, "Machines");
    for m in crate::view::machines(world) {
        let mut line = world.disk_line(&m.name);
        for (pool, n, holders) in [
            ("session", m.slots, m.holders),
            ("command", m.commands, m.command_holders),
        ] {
            if n.is_none() && holders.is_empty() {
                continue;
            }
            let limit = n.map_or_else(String::new, |n| format!(" of {n}"));
            let _ = write!(line, "; {}{limit} {pool} slots in use", holders.len());
            if !holders.is_empty() {
                let _ = write!(line, " ({})", holders.join(", "));
            }
        }
        if let Some(ps) = m.accept {
            let _ = write!(
                line,
                "; accepts {}",
                if ps.is_empty() {
                    "none".into()
                } else {
                    ps.join(", ")
                }
            );
        }
        let _ = writeln!(out, "  {}  {line}", m.name);
    }
    let _ = writeln!(out, "Groups");
    for g in world.groups.values() {
        let projects: Vec<String> = g.projects.iter().map(ToString::to_string).collect();
        let milestones: Vec<String> = g.milestones.iter().map(ToString::to_string).collect();
        let scope = if milestones.is_empty() {
            "every milestone".to_string()
        } else {
            milestones.join(", ")
        };
        let investigation = match world.investigations.get(&g.id) {
            Some(i) if i.running() => format!("; investigating: {}", i.agent),
            Some(i) => {
                let filed = match i.filed.len() {
                    1 => "1 issue".to_string(),
                    n => format!("{n} issues"),
                };
                let ended = i
                    .ended_ms
                    .map(crate::investigation::utc)
                    .unwrap_or_default();
                format!("; last investigated {ended}, filed {filed}")
            }
            None => String::new(),
        };
        let leaving = if g.leaving { "; leaving" } else { "" };
        let does: Vec<&str> = g.does.iter().map(|s| s.name()).collect();
        let refines = if g.does(Step::Refine) {
            format!("; refines {} at a time", g.refining_at_once)
        } else {
            String::new()
        };
        let queue = if g.does(Step::Investigate) {
            format!(
                "; {} in its queue, investigates below {}",
                world.queue(g),
                world.queue_low(g)
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  {} ({}): {}; {scope}; does {}{refines}{queue}{investigation}{leaving}",
            g.id,
            g.name,
            projects.join(", "),
            does.join(", "),
        );
    }
    warm(&mut out, world);
    leaving(&mut out, world);
    switching_back(&mut out, world);
    let _ = writeln!(out, "Issues");
    let mut done = 0;
    let _graphs = crate::milestone_run::GraphPass::begin();
    let _memo = crate::memo::ReadPass::begin(world);
    let mut pass = crate::workflow::Pass::default();
    let mut flows = BTreeMap::new();
    for i in world.issues.values() {
        if i.stage == Stage::Done {
            done += 1;
            continue;
        }
        let milestone = i
            .milestone
            .as_ref()
            .map_or_else(String::new, |m| format!(" [{m}]"));
        let pulls = if i.pulls.len() > 1 {
            let each: Vec<String> = world
                .repos_of(i)
                .iter()
                .filter_map(|r| i.pulls.get(r).map(|n| (r, n)))
                .map(|(r, n)| {
                    let merged = if i.merged.contains(r) { " merged" } else { "" };
                    format!("{r} #{n}{merged}")
                })
                .collect();
            format!(" ({})", each.join(", "))
        } else {
            String::new()
        };
        let flow = flows
            .entry(&i.id.project)
            .or_insert_with(|| world.project_flow(&i.id.project));
        let stopped = issue_stopped(world, i).map_or_else(String::new, |s| format!("; {s}"));
        let escalated = i
            .escalations
            .last()
            .map_or_else(String::new, |e| format!("; author {}", escalation(e)));
        let _ = writeln!(
            out,
            "  {}  {}  {}{milestone}{pulls}{stopped}{escalated}",
            i.id,
            stage_line(world, i, world.flow_for_view(i, flow, &mut pass)).1,
            i.title
        );
    }
    if done > 0 {
        let _ = writeln!(out, "  and {done} done");
    }
    waiting(&mut out, world);
    let _ = writeln!(out, "Agents");
    for a in world.agents.values().filter(|a| world.open_agent(a)) {
        let stopped = agent_stopped(world, &a.id).map_or_else(String::new, |s| format!("; {s}"));
        let account = a
            .account
            .as_ref()
            .map_or_else(String::new, |x| format!(", account {}", x.name));
        let _ = writeln!(
            out,
            "  {}{}: {} (on {}{account}){stopped}",
            a.id,
            placed(a),
            agent_state(&a.state),
            a.machine
        );
    }
    let _ = writeln!(out, "Decisions");
    let inside = |text: &str| indented(text, 4);
    for d in world
        .decisions
        .values()
        .filter(|d| !world.done(Some(&d.issue)))
    {
        let options: Vec<String> = d.options.iter().map(|o| inside(o)).collect();
        let chosen = options.get(d.chosen).map_or("?", String::as_str);
        let overturned = d
            .overturned_to
            .and_then(|o| options.get(o).map(|text| (o, text)))
            .map_or_else(String::new, |(o, text)| {
                format!(
                    "; overturned to option {} ({text}): {}",
                    o + 1,
                    inside(&d.overturn_reason)
                )
            });
        let numbered: Vec<String> = options
            .iter()
            .enumerate()
            .map(|(n, o)| format!("{}={o}", n + 1))
            .collect();
        let point = d.point.map(|p| {
            let passed = world.issues.get(&d.issue).is_some_and(|i| p.passed(i));
            format!(
                "point {}{}",
                p.name(),
                if passed { " (passed)" } else { "" }
            )
        });
        let costs: Vec<String> = d
            .cost
            .map(|c| format!("cost {}", c.name()))
            .into_iter()
            .chain(point)
            .collect();
        let costs = if costs.is_empty() {
            String::new()
        } else {
            format!("; {}", costs.join(", "))
        };
        let _ = writeln!(
            out,
            "  {} {}: {} [{}] chose {chosen}, by {}: {}{costs}{overturned}",
            d.id.0,
            d.issue,
            inside(&d.question),
            numbered.join(", "),
            d.by,
            inside(&d.reason)
        );
    }
    let _ = writeln!(out, "Rules");
    for r in world
        .rules
        .values()
        .filter(|r| r.state != crate::model::RuleState::Dropped)
    {
        let _ = writeln!(
            out,
            "  {} {}: {} (from decision {} on {}, decided by {}, overturned by {}){}",
            r.id.0,
            r.state.name(),
            inside(&r.text),
            r.decision.0,
            r.issue,
            r.decided_by,
            r.overturned_by,
            trial_words(world, r)
        );
    }
    let _ = writeln!(out, "Settings");
    for ((scope, role, key), e) in &world.settings {
        let role = role.map_or_else(String::new, |r| format!(", {}", r.name()));
        let _ = writeln!(out, "  {scope}{role}: {key} = {}, set by {}", e.value, e.by);
    }
    let _ = writeln!(out, "Problems");
    for (from, what) in problems {
        if let Some(path) = world.unheld_paths.get(from) {
            let _ = writeln!(out, "  {from}: {what} in {}", path.display());
        } else {
            let _ = writeln!(out, "  {from}: {what}");
        }
    }
    out
}

/// What a rule's status line says of its trial, after its origin: on trial,
/// how many issues are left and which are in it; ended, its numbers against
/// those of the issues before it. Empty for a rule never put on trial.
fn trial_words(world: &World, rule: &crate::model::Rule) -> String {
    let Some(t) = rule.trial.as_ref() else {
        return String::new();
    };
    if let Some(r) = &t.result {
        let ended = format!(
            "; trial over {} issues: {} overturned and {} review rounds, against {} and {} in \
             the {} before",
            r.during.issues,
            r.during.overturned,
            r.during.rounds,
            r.before.overturned,
            r.before.rounds,
            r.before.issues
        );
        return if t.answered {
            format!("{ended}, then a person answered")
        } else {
            ended
        };
    }
    if t.answered {
        return "; a person answered it during its trial".into();
    }
    let members = world.trial_members(t);
    let merged = members
        .iter()
        .take(usize::try_from(t.size).unwrap_or(usize::MAX))
        .filter(|id| world.issues.get(**id).is_some_and(|i| i.measured.is_some()))
        .count() as u64;
    let left = t.size.saturating_sub(merged);
    let names: Vec<String> = members.iter().map(ToString::to_string).collect();
    let within = if names.is_empty() {
        ", none in it yet".to_string()
    } else {
        format!(" ({} in it)", names.join(", "))
    };
    format!(
        "; on trial in {}: {left} of {} issues left{within}",
        t.group, t.size
    )
}

/// Every issue a person closed in the projects and areas `group` takes issues
/// from, one to a line in the tracker's order, cleaned with later lines indented, or one line
/// saying there is none. `None` when there is no such group.
pub fn closed(world: &World, group: &GroupId) -> Option<String> {
    let issues = world.closed_by_persons(world.groups.get(group)?);
    if issues.is_empty() {
        return Some(format!(
            "A person closed no issue in the projects and areas {group} takes issues from.\n"
        ));
    }
    Some(
        issues
            .into_iter()
            .map(|i| indented(&crate::brief::closed_issue(i), 4) + "\n")
            .collect(),
    )
}

/// The work folders the configuration no longer lists that an issue or an
/// agent still holds, each with what holds it, and those whose worktree is
/// being removed, listed again or not; nothing when there are none.
fn leaving(out: &mut String, world: &World) {
    let in_use: BTreeMap<_, _> = world
        .agents
        .values()
        .filter(|a| a.state != AgentState::Ended)
        .flat_map(|a| a.held.iter().map(move |f| (f, &a.id)))
        .collect();
    let lines: Vec<String> = world
        .folders
        .values()
        .filter(|f| f.leaving || f.removing.is_some())
        .map(|f| {
            let by = match (&f.holder, in_use.get(&f.id)) {
                _ if f.removing.is_some() && !f.leaving => {
                    "listed again, free once its worktree is removed".to_string()
                }
                _ if f.removing.is_some() => "leaving, its worktree being removed".to_string(),
                (Some(issue), _) => format!("leaving, held by {issue}"),
                (None, Some(agent)) => format!("leaving, in use by {agent}"),
                (None, None) => "leaving, free".to_string(),
            };
            format!("  folder {} ({}): {by}", f.id, f.project)
        })
        .collect();
    if lines.is_empty() {
        return;
    }
    let _ = writeln!(out, "Leaving");
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
}

/// The main folders whose switch back an issue's merge or close owes, each with
/// what it waits on; nothing when there are none. No author is given one until
/// its switch back has run.
fn switching_back(out: &mut String, world: &World) {
    let in_use: BTreeMap<_, _> = world
        .agents
        .values()
        .filter(|a| a.state != AgentState::Ended)
        .flat_map(|a| a.held.iter().map(move |f| (f, &a.id)))
        .collect();
    let lines: Vec<String> = world
        .folders
        .values()
        .filter_map(|f| {
            let issue = f.switch_back.as_ref()?;
            let what = match in_use.get(&f.id) {
                Some(agent) => format!(
                    "switches back to its default branch after {issue} once {agent} has ended"
                ),
                None => format!("switching back to its default branch after {issue}"),
            };
            Some(format!("  folder {} ({}): {what}", f.id, f.project))
        })
        .collect();
    if lines.is_empty() {
        return;
    }
    let _ = writeln!(out, "Switching back");
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
}

/// Each session stage's warm session with when it goes cold; no section when no project keeps
/// any.
fn warm(out: &mut String, world: &World) {
    let mut heading = "Warm sessions\n";
    for p in world.projects.keys() {
        for l in world.warm_lines(p) {
            let until = match (l.cold_at_ms.map(crate::investigation::utc), l.state) {
                (Some(at), crate::warm::State::Cold) => format!(" since {at}"),
                (Some(at), _) => format!(" until {at}"),
                (None, _) => l.why.map_or_else(String::new, |why| format!(": {why}")),
            };
            let _ = writeln!(out, "{heading}  {p} {}: {}{until}", l.stage, l.state.word());
            heading = "";
        }
    }
}

/// The ready issues waiting for a work folder on the machine a setting names, the ready ones
/// that would not start once one is free, with each reason, and the issues whose next stage no
/// group does; no section when there are none.
fn waiting(out: &mut String, world: &World) {
    let machines = world.machine_waits();
    let starts: Vec<StartWait> = world
        .issues
        .values()
        .filter(|i| i.stage == Stage::Ready)
        .filter_map(|i| Some((world.groups.get(i.group.as_ref()?)?, i)))
        .flat_map(|(group, i)| world.start_waits(group, i))
        .collect();
    let slots: Vec<_> = world
        .issues
        .values()
        .filter(|i| i.stage != Stage::Done && !world.paused(i))
        .flat_map(|i| world.capacity_waits(i).into_iter().map(move |why| (i, why)))
        .collect();
    let listed: Vec<&crate::ids::IssueId> = machines
        .iter()
        .map(|w| &w.issue)
        .chain(starts.iter().map(|w| &w.issue))
        .chain(slots.iter().map(|(i, _)| &i.id))
        .collect();
    let stages = stage_waits(world, &listed);
    if machines.is_empty() && starts.is_empty() && stages.is_empty() && slots.is_empty() {
        return;
    }
    let _ = writeln!(out, "Waiting");
    for w in machines {
        let none = w.none_in.map_or_else(String::new, |repo| {
            format!(" ({repo} has no work folder there)")
        });
        let _ = writeln!(
            out,
            "  {} waiting for a work folder on {}{none}",
            w.issue, w.machine
        );
    }
    for (i, reason) in slots {
        let _ = writeln!(out, "  {} {reason}", i.id);
    }
    for w in starts {
        let _ = writeln!(out, "  {} {}", w.issue, start_wait(&w));
    }
    for line in stages {
        let _ = writeln!(out, "  {line}");
    }
}

/// A line for each issue whose next stage no group does, with why
/// ([`World::waits`]); new issues no group refines share one line per project
/// and milestone. Issues in `listed` are left out.
fn stage_waits(world: &World, listed: &[&crate::ids::IssueId]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut new: BTreeMap<String, Vec<&crate::ids::IssueId>> = BTreeMap::new();
    for i in world.issues.values().filter(|i| !listed.contains(&&i.id)) {
        let Some(why) = world.waits(i) else {
            continue;
        };
        if i.stage == Stage::New {
            new.entry(why).or_default().push(&i.id);
        } else {
            lines.push(format!("{} waits: {why}", i.id));
        }
    }
    for (why, ids) in new {
        lines.push(match ids.as_slice() {
            [one] => format!("{one} waits: {why}"),
            [a, b] => format!("{a} and {b} wait: {why}"),
            [a, b, rest @ ..] => format!("{a}, {b} and {} more wait: {why}", rest.len()),
            [] => continue,
        });
    }
    lines
}

/// One step up the escalation ladder in a few words: what it runs and when and
/// why it took it, as `effort high (escalated at round 2: review block)` or
/// `agent deep (escalated at round 3: arbiter ruling)`.
pub fn escalation(e: &crate::model::Escalation) -> String {
    let what = match (&e.agent, &e.effort) {
        (Some(a), Some(effort)) if e.effort != a.effort => {
            format!("agent {}, effort {effort}", a.id)
        }
        (Some(a), _) => format!("agent {}", a.id),
        (None, Some(effort)) => format!("effort {effort}"),
        (None, None) => "its runtime's default effort".to_string(),
    };
    format!("{what} (escalated at round {}: {})", e.round, e.reason)
}

/// Who `issue`'s agent of `step` is: the agent the group that does the step
/// names, with the runtime, model and effort it runs on this issue, each marked
/// when the issue's own setting gives it; or why none starts.
fn role_line(world: &World, i: &Issue, step: Step) -> String {
    let role = step.role();
    let Some(group) = world.stage_group(i, step) else {
        return format!("{}: {}", role.name(), World::none_does(i, step));
    };
    let chosen = world.chosen(&group, role, Some(&i.id));
    let agent = chosen.agent.as_ref();
    let step = i.escalations.last().filter(|_| role == Role::Author);
    let marked =
        |e: &crate::model::Escalation| format!(" (escalated at round {}: {})", e.round, e.reason);
    let switched = step
        .filter(|e| e.agent.is_some() && e.agent.as_ref() == agent)
        .map_or_else(String::new, marked);
    let own = |value: &str, agents: Option<&str>| {
        if agents == Some(value) {
            value.to_string()
        } else {
            format!("{value} for this issue")
        }
    };
    let mut what = vec![match &chosen.runtime {
        Some(r) => own(r, agent.map(|a| a.runtime.as_str())),
        None => match world
            .catalog
            .get("runtime")
            .and_then(|c| c.default.as_ref())
        {
            Some(r) => format!("{r}, the build's default"),
            None => "the build's default runtime".to_string(),
        },
    }];
    what.push(match &chosen.model {
        Some(m) => own(m, agent.map(|a| a.model.as_str())),
        None => "its runtime's default model".to_string(),
    });
    if let Some(e) = &chosen.effort {
        let agents = agent.and_then(|a| a.effort.as_deref());
        let stepped = step.filter(|s| s.effort.as_ref() == Some(e) && agents != Some(e.as_str()));
        what.push(match stepped {
            Some(s) => format!("effort {e}{}", marked(s)),
            None => format!("effort {}", own(e, agents)),
        });
    }
    let what = what.join(", ");
    match agent {
        Some(a) => format!(
            "{}: {}{switched} of group {group}: {what}",
            role.name(),
            a.id
        ),
        None => format!("{}: group {group} names no agent: {what}", role.name()),
    }
}

pub(crate) fn unlisted_reason(group: &GroupId, unlisted: &Unlisted) -> String {
    match unlisted {
        Unlisted::Project(p) => format!("{p} is not a project of {group}"),
        Unlisted::Area(a) => format!("{a} is not an area of {group}"),
        Unlisted::Milestone(m) => format!("{m} is not a milestone of {group}"),
        Unlisted::NoMilestone => "it has no milestone".to_string(),
    }
}

fn through_issues(through: &[IssueId]) -> String {
    let through: Vec<String> = through.iter().map(ToString::to_string).collect();
    match through.split_last() {
        None => String::new(),
        Some((only, [])) => format!(" through {only}"),
        Some((last, rest)) => format!(" through {} and {last}", rest.join(", ")),
    }
}

/// Why a ready issue waits, after its key: `waiting on klatch#5, never synced`.
pub(crate) fn start_wait(w: &StartWait) -> String {
    let group = &w.group;
    let (on, through, hold) = match &w.why {
        Why::OutOfScope(unlisted) => {
            let what = unlisted_reason(group, unlisted);
            return format!("waiting, out of scope ({what})");
        }
        Why::On { on, through, hold } => (on, through, hold),
    };
    let through = through_issues(through);
    let why = match hold {
        Hold::NeverSynced => "never synced".to_string(),
        Hold::OutOfScope(None) => "out of scope (no group covers it)".to_string(),
        Hold::OutOfScope(Some(m)) => {
            format!("out of scope ({m} is not a milestone of {group})")
        }
        Hold::NotDone(at) => format!("not done ({})", stage(*at)),
    };
    let on = on
        .unmatched()
        .map_or_else(|| on.to_string(), str::to_string);
    format!("waiting on {on}{through}, {why}")
}

/// The settings in effect over `target` for `role`, one per line with the level
/// that set each, under a line naming the target and the role.
pub fn settings(
    world: &World,
    target: &crate::settings::Target,
    role: Option<crate::model::Role>,
) -> Result<String, String> {
    let scope = world.scope_of(target)?;
    let head = role.map_or_else(|| target.to_string(), |r| format!("{target}, {}", r.name()));
    let mut text = format!("{head}\n{}", lines(world, &scope, role));
    text.push_str("Local versions\n");
    for (key, _) in world.in_effect(&scope, role) {
        let role = role.filter(|_| crate::settings::spec(key).is_ok_and(|spec| spec.per_role));
        let recorded = crate::settings::recorded_role(role, key, crate::command::PERSON);
        let bound = world.setting_binding(&scope, recorded, key);
        let version = world.setting_version(&scope, recorded, &bound);
        let _ = writeln!(text, "  {key}  {version}");
    }
    Ok(text)
}

/// The longest value listed in the value column.
const VALUE_COLUMN: usize = 40;

/// The settings in effect, as lines indented two spaces. A value of several lines,
/// or of more than [`VALUE_COLUMN`] characters, is printed below its key and
/// indented further than the keys.
fn lines(
    world: &World,
    scope: &crate::settings::Scope,
    role: Option<crate::model::Role>,
) -> String {
    let rows: Vec<_> = world
        .in_effect(scope, role)
        .into_iter()
        .map(|(k, r)| (k, r.value.to_string(), r.source()))
        .collect();
    let in_column = |v: &str| !v.contains('\n') && v.chars().count() <= VALUE_COLUMN;
    let key = rows.iter().map(|(k, ..)| k.len()).max().unwrap_or(0);
    let value = rows
        .iter()
        .filter(|(_, v, _)| in_column(v))
        .map(|(_, v, _)| v.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for (k, v, source) in rows {
        let (here, below) = if in_column(&v) {
            (v.as_str(), None)
        } else {
            ("", Some(v.as_str()))
        };
        let _ = writeln!(out, "  {k:key$}  {here:value$}  {source}");
        for line in below.into_iter().flat_map(str::lines) {
            let line = format!("      {line}");
            let _ = writeln!(out, "{}", line.trim_end());
        }
    }
    out
}

/// `issue`'s finished review rounds, all of them and each one whole, in the
/// order they finished. Empty before the first round ends. [`issue`] prints it.
pub(crate) fn review_rounds(issue: &Issue) -> String {
    let blocks = round_blocks(issue, None);
    if blocks.is_empty() {
        return String::new();
    }
    format!("Review rounds:\n{}{}", blocks.concat(), after_rounds(issue))
}

fn review_facts(
    size: Option<&[crate::tests_changed::ChangeSize]>,
    opened: Option<&[String]>,
    took_ms: Option<u64>,
) -> String {
    let size = size
        .map(|sizes| {
            sizes
                .iter()
                .map(|s| {
                    format!(
                        "{}: +{} -{} lines in {} files",
                        s.repo, s.added, s.removed, s.files
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_else(|| "unread".into());
    let opened = opened
        .map(|paths| {
            let listed = paths
                .iter()
                .take(5)
                .map(|p| clean(p))
                .collect::<Vec<_>>()
                .join(", ");
            if paths.is_empty() {
                "0".into()
            } else {
                let more = if paths.len() > 5 {
                    format!(", +{} more", paths.len() - 5)
                } else {
                    String::new()
                };
                format!("{} ({listed}{more})", paths.len())
            }
        })
        .unwrap_or_else(|| "unread".into());
    let took = took_ms
        .map(|ms| format!("{}m{}s", ms / 60_000, ms % 60_000 / 1000))
        .unwrap_or_else(|| "unread".into());
    format!("Change: {size}; files opened: {opened}; took: {took}")
}

/// One block of lines for each of `issue`'s finished review rounds: its verdict,
/// each point with the author's reply and what the next round made of it, whole
/// or with `pointer` cut as [`crate::fit::cut`] cuts it.
pub(crate) fn round_blocks(issue: &Issue, pointer: Option<&str>) -> Vec<String> {
    let said = |text: &str| match pointer {
        None => indented(text, 9),
        Some(pointer) => crate::fit::Item::new(text).printed(9, usize::MAX, pointer),
    };
    let block = |(at, r): (usize, &Review)| {
        let mut out = String::new();
        let verdict = if r.approve { "approved" } else { "blocked" };
        let _ = writeln!(out, "  Round {}: {verdict}", r.round);
        let _ = writeln!(
            out,
            "    {}",
            review_facts(r.size.as_deref(), r.opened.as_deref(), r.took_ms)
        );
        let next = issue.reviews.get(at + 1).filter(|n| n.round > 1);
        for (n, point) in r.points.iter().enumerate() {
            let reply = r.replies.get(n).map_or("none on record", String::as_str);
            let state = match (r.states.get(n), next) {
                (None, _) => "not on record".to_string(),
                (Some(_), None) => "not judged by a later round".into(),
                (Some(state), Some(next)) => {
                    let judged = match state {
                        PointState::Open => "kept open",
                        PointState::Resolved => "resolved",
                        PointState::Unknown => "marked with a word this build lacks",
                    };
                    let later = if next.round == r.round {
                        "the later "
                    } else {
                        ""
                    };
                    format!("{judged} by {later}round {}", next.round)
                }
            };
            let _ = writeln!(
                out,
                "    {}. {}\n       The author's reply: {}\n       State: {state}",
                n + 1,
                said(point),
                said(reply),
            );
        }
        out
    };
    issue.reviews.iter().enumerate().map(block).collect()
}

/// What is said after an issue's review rounds: for one with its arbiter whose
/// last block has no replies, where the author's answers are. Empty otherwise.
pub(crate) fn after_rounds(issue: &Issue) -> String {
    if matches!(issue.stage, Stage::Arbitration { .. })
        && let Some(last) = issue
            .reviews
            .last()
            .filter(|r| r.blocks() && r.replies.is_empty())
    {
        return format!(
            "  The points of round {} are the dispute: the author's answers to them are in the \
             issue's messages, not here.\n",
            last.round
        );
    }
    String::new()
}

/// `text` with each line after its first indented `by` spaces, so that none of
/// them reads as a line of the list it is printed in, and with the controls
/// [`clean`] drops dropped.
pub(crate) fn indented(text: &str, by: usize) -> String {
    lined(&clean(text), by)
}

/// `text`, which [`clean`] has cleaned, with each line after its first indented
/// `by` spaces.
pub(crate) fn lined(text: &str, by: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines.join(&format!("\n{:by$}", ""))
}

/// `text` with every control character (U+0000 to U+001F, DEL, U+0080 to U+009F) dropped but a
/// line feed and a tab, and every other line break (carriage return, NEL, U+2028, U+2029) made a
/// line feed.
pub(crate) fn clean(text: &str) -> String {
    cleaned(text).collect()
}

/// The characters of `text` as [`clean`] leaves them, one at a time.
pub(crate) fn cleaned(text: &str) -> impl Iterator<Item = char> + '_ {
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        loop {
            match chars.next()? {
                '\r' if chars.peek() == Some(&'\n') => {}
                '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => return Some('\n'),
                c @ ('\n' | '\t') => return Some(c),
                c if c.is_control() => {}
                c => return Some(c),
            }
        }
    })
}

/// One issue in full: where it is, its own text (`read`, or why there is none to
/// show), its plan, its pull request, what it is to fix, its review rounds and
/// its agents.
pub fn issue(
    world: &World,
    id: &crate::ids::IssueId,
    read: &Result<IssueText, String>,
) -> Option<String> {
    let i = world.issues.get(id)?;
    let mut out = String::new();
    let _ = writeln!(out, "{}  {}", i.id, i.title);
    let _ = writeln!(out, "Version: {}", world.updated.revision(id));
    let _ = writeln!(out, "Stage: {}", issue_stage(world, i));
    if let Some(state) = &i.flow {
        for (stage, rounds) in &state.skipped {
            for round in rounds {
                let _ = writeln!(out, "Skipped: {stage}, round {round}");
            }
        }
    }
    if let Some(why) = world.waits(i) {
        let _ = writeln!(out, "Waits: {why}");
    }
    if let Some(stopped) = issue_stopped(world, i) {
        let _ = writeln!(out, "Stopped: {stopped}");
    }
    if let Some(m) = &i.milestone {
        let _ = writeln!(out, "Milestone: {m}");
    }
    if let Some(g) = &i.group {
        let _ = writeln!(out, "Group: {g}");
    }
    if !i.depends_on.is_empty() {
        let deps: Vec<String> = i
            .depends_on
            .iter()
            .map(|d| {
                let at = world
                    .issues
                    .get(d)
                    .map_or("unknown".to_string(), |x| stage(x.stage));
                format!("{d} ({at})")
            })
            .collect();
        let _ = writeln!(out, "Depends on: {}", deps.join(", "));
    }
    if !i.pieces.is_empty() {
        let pieces: Vec<String> = i.pieces.iter().map(ToString::to_string).collect();
        let _ = writeln!(out, "Pieces: {}", pieces.join(", "));
    }
    let folders: Vec<String> = i
        .folder
        .iter()
        .chain(&i.other_folders)
        .map(ToString::to_string)
        .collect();
    if !folders.is_empty() {
        let label = if folders.len() > 1 {
            "Folders"
        } else {
            "Folder"
        };
        let _ = writeln!(out, "{label}: {}", folders.join(", "));
    }
    for (repo, number) in world.pulls_of(i) {
        let state = if i.merged.contains(repo) {
            ", merged"
        } else {
            ""
        };
        let _ = writeln!(out, "Pull request: {repo} #{number}{state}");
    }
    if !i.escalations.is_empty() {
        let _ = writeln!(out, "Escalations:");
        for e in &i.escalations {
            let _ = writeln!(out, "  - {}", escalation(e));
        }
    }
    own_text(&mut out, read);
    if let Some(plan) = &i.plan {
        let _ = writeln!(out, "Plan:");
        for c in &plan.checks {
            let check = format!("{} (shown by: {})", c.done_when, c.proven_by);
            let _ = writeln!(out, "  - {}", indented(&check, 4));
        }
        if let Some(finding) = plan.finding() {
            let _ = writeln!(out, "  Changes nothing: {}", indented(finding, 4));
        }
    }
    if let Some(why) = world.finding_problem(i) {
        let _ = writeln!(out, "Not closed yet: {}", indented(&why, 2));
    }
    if !i.person_checks.is_empty() {
        let _ = writeln!(out, "Person's checks:");
        for c in &i.person_checks {
            let check = if c.proven_by.trim().is_empty() {
                c.done_when.clone()
            } else {
                format!("{} (shown by: {})", c.done_when, c.proven_by)
            };
            let _ = writeln!(out, "  - {}", indented(&check, 4));
        }
    }
    if !i.fix.is_empty() {
        let _ = writeln!(out, "To fix:");
        for p in &i.fix {
            let _ = writeln!(out, "  - {}", indented(p, 4));
        }
    }
    out.push_str(&review_rounds(i));
    let _ = writeln!(out, "Agents:");
    for a in world
        .agents
        .values()
        .filter(|a| a.issue.as_ref() == Some(id))
    {
        let stopped = agent_stopped(world, &a.id).map_or_else(String::new, |s| format!("; {s}"));
        let by_a_person = if a.assigned() || a.unassigned {
            placed(a)
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  {} ({}){by_a_person}: {}{stopped}{}",
            a.id,
            a.role.name(),
            agent_state(&a.state),
            agent_setup(a)
        );
    }
    out.push_str(&steps_section(world, id));
    let used = crate::used::by_role(world, id);
    if !used.is_empty() {
        let _ = writeln!(out, "Used:");
        for u in &used {
            let _ = writeln!(out, "  {}", used_line(u));
        }
    }
    let on = world.notes_on(id);
    if !on.is_empty() {
        let _ = writeln!(out, "Notes (temet-work notes {id} prints each whole):");
        for n in on {
            let _ = writeln!(out, "  {}", note_summary(n));
        }
    }
    if !i.peers.is_empty() {
        let _ = writeln!(out, "Peer questions: temet-work questions {id}");
    }
    let mut plain = i.plain_messages().peekable();
    if plain.peek().is_some() {
        let _ = writeln!(out, "Messages:");
        for m in plain {
            let _ = writeln!(out, "  {}", message_line(m));
        }
    }
    if !matches!(i.stage, Stage::Merging | Stage::Done) {
        let _ = writeln!(out, "Roles:");
        for step in [Step::Refine, Step::Author, Step::Review, Step::Arbitrate] {
            let _ = writeln!(out, "  {}", role_line(world, i, step));
        }
    }
    let role = crate::settings::role_at(i.stage);
    let for_role = role.map_or_else(String::new, |r| format!(" for the {}", r.name()));
    let _ = writeln!(out, "Settings{for_role}:");
    out.push_str(&lines(
        world,
        &crate::settings::Scope::Task(id.clone()),
        role,
    ));
    Some(out)
}

/// What an agent started with, as the end of its line in `temet-work issue`:
/// its runtime, model and effort, the commit its work started from and the
/// size of its manifest; nothing for an agent that kept none of it.
fn agent_setup(a: &Agent) -> String {
    let run = [&a.runtime, &a.model, &a.effort]
        .into_iter()
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
    let mut parts = Vec::new();
    if !run.is_empty() {
        parts.push(format!("runs {}", run.join(" ")));
    }
    if let Some(base) = &a.base {
        parts.push(format!("from {base}"));
    }
    if let Some(c) = &a.corpus {
        parts.push(format!("manifest about {} tokens", c.tokens()));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join(", "))
    }
}

/// One half of a manifest as lines of `temet-work issue`.
fn half_lines(out: &mut String, side: crate::corpus::Side, half: &crate::corpus::Half) {
    let _ = write!(out, "      {} from {}", side.name(), half.from);
    match &half.why {
        Some(why) => {
            let _ = writeln!(out, ": not read, {why}");
        }
        None => {
            let _ = writeln!(out, ": {} files", half.files.len());
            for f in &half.files {
                let kept = if f.kept { "" } else { ", text not kept" };
                let _ = writeln!(
                    out,
                    "        {} sha256:{} {} bytes{kept}",
                    f.path, f.sha256, f.size
                );
            }
        }
    }
}

/// The `Steps:` section of `temet-work issue`: each step of the issue with what
/// it started with ([`crate::model::IssueStep`]) and its manifest; empty when
/// the issue has no step.
fn steps_section(world: &World, id: &IssueId) -> String {
    let mut out = String::new();
    for s in world.steps_on(id) {
        if out.is_empty() {
            out.push_str("Steps:\n");
        }
        let ended = match &s.result {
            None => "runs".to_string(),
            Some(crate::model::StepResult::Done(())) => "done".into(),
            Some(crate::model::StepResult::Replaced(by)) => format!("replaced by {by}"),
            Some(crate::model::StepResult::Note(note)) => format!("ended with note {note}"),
            Some(crate::model::StepResult::Lost(())) => "lost".to_string(),
            Some(crate::model::StepResult::Stopped(())) => "stopped".to_string(),
            Some(crate::model::StepResult::Failed(why)) => format!("failed: {why}"),
        };
        let _ = writeln!(out, "  {} {} on {}: {ended}", s.step, s.stage, s.machine);
        let run = [&s.runtime, &s.model, &s.effort]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>();
        let mut fields = Vec::new();
        if !run.is_empty() {
            fields.push(format!("runs {}", run.join(" ")));
        }
        for (name, value) in [
            ("session", &s.session),
            ("base", &s.base),
            ("brief", &s.brief),
            ("issue text", &s.issue_text),
        ] {
            if let Some(v) = value {
                fields.push(format!("{name} {v}"));
            }
        }
        if let Some(c) = &s.corpus {
            fields.push(format!("manifest about {} tokens", c.tokens()));
        }
        if !fields.is_empty() {
            let _ = writeln!(out, "    {}", fields.join("; "));
        }
        if let Some(c) = &s.corpus {
            for (side, half) in [
                (crate::corpus::Side::Config, &c.config),
                (crate::corpus::Side::Work, &c.work),
            ] {
                if let Some(half) = half {
                    half_lines(&mut out, side, half);
                }
            }
        }
    }
    out
}

/// One line of an issue's Used section: the role, its runtime and model, how
/// many agents, the tokens they added and, when a runtime reported one, the
/// cost in dollars.
fn used_line(u: &crate::used::RoleUse) -> String {
    let runtime = u.runtime.as_deref().unwrap_or("unknown runtime");
    let model = u
        .model
        .as_ref()
        .map_or_else(String::new, |m| format!(" {m}"));
    let agents = if u.agents == 1 { "agent" } else { "agents" };
    let cost = u
        .cost_cents
        .map_or_else(String::new, |c| format!("  ${}.{:02}", c / 100, c % 100));
    format!(
        "{}  {runtime}{model}  {} {agents}  {} tokens{cost}",
        u.role, u.agents, u.tokens
    )
}

/// The reply to a `tell`, said from the world before `message` is applied:
/// who it goes to and when it arrives.
pub fn sent(world: &World, message: &crate::model::Message) -> String {
    let issue = &message.issue;
    let role = message.to.name();
    if let Some(peer) = message.peer {
        let label = match peer {
            crate::model::PeerMessage::Question(n) => format!("question {n}"),
            crate::model::PeerMessage::Answer(n) => format!("answer to question {n}"),
        };
        return format!("{label} on {issue} recorded and queued for the {role}");
    }
    let to = match world.running(issue, message.to) {
        Some(a) => format!("{}, the {role}, once its turn ends", a.id),
        None if world
            .issues
            .get(issue)
            .is_some_and(|i| world.needs(i, message.to)) =>
        {
            format!("the {role} the loop starts next, once it runs")
        }
        None => world.call_of(issue, message.to).map_or_else(
            |_| format!("the {role}"),
            |last| {
                format!(
                    "the {role}, in {}'s session, which is resumed to read it",
                    last.id
                )
            },
        ),
    };
    format!("message {} on {issue} is sent; it reaches {to}", message.n)
}

/// Full text of one page of peer exchanges.
pub fn questions(issue: &crate::model::Issue, before: Option<u32>) -> String {
    let mut out = String::new();
    let mut page = issue.peer_page(before);
    let mut last = 0;
    for (n, q) in page.by_ref().take(crate::tell::PAGE) {
        last = n;
        let _ = writeln!(
            out,
            "Question {n} on {}\n  {}",
            issue.id,
            message_line(&issue.messages[q.question])
        );
        if let Some(pos) = q.answer {
            let _ = writeln!(
                out,
                "Answer to question {n}\n  {}",
                message_line(&issue.messages[pos])
            );
        } else if let Some(why) = &q.closed {
            let _ = writeln!(out, "Closed without an answer: {why}");
        } else {
            out.push_str("Open\n");
        }
    }
    if page.next().is_some() {
        let _ = writeln!(
            out,
            "Earlier questions: temet-work questions {} --before {last}",
            issue.id
        );
    }
    if out.is_empty() {
        return format!("No peer questions on {} in this range.", issue.id);
    }
    out
}

/// A message between two agents of an issue as `temet-work issue` lists it:
/// its number, sender, role told and whether it reached an agent, then its
/// whole text, indented.
pub fn message_line(m: &crate::model::Message) -> String {
    let reached = match (&m.heard_by, &m.not_heard) {
        (Some(a), _) => format!("heard by {a}"),
        (None, Some(why)) => format!("not heard: {why}"),
        (None, None) => "waiting".to_string(),
    };
    if let Some(c) = &m.change {
        return format!(
            "{}. Result change for {}, {reached}:\n    {}",
            m.n,
            c.reader,
            indented(&m.text, 4)
        );
    }
    format!(
        "{n}. {from} ({from_role}) to the {to}, {reached}:\n    {text}",
        n = m.n,
        from = m.from,
        from_role = m.from_role.name(),
        to = m.to.name(),
        text = indented(&m.text, 4),
    )
}

/// A note as one line of `temet-work issue`: its kind, writer, stage and
/// round, and its text's first line cut at 100 characters.
pub fn note_summary(n: &crate::model::Note) -> String {
    let by =
        n.by.as_ref()
            .map_or_else(|| "a person or client".to_string(), ToString::to_string);
    let stage = n
        .stage
        .as_ref()
        .map_or_else(String::new, |s| format!(" in {s}"));
    let round = n.round.map_or_else(String::new, |r| format!(", round {r}"));
    let first = n.text.lines().next().unwrap_or_default();
    let mut shown: String = first.chars().take(100).collect();
    if shown.len() < n.text.len() {
        shown.push_str(" ...");
    }
    format!("{} by {by}{stage}{round}: {shown}", n.kind.name())
}

/// Every field of `n` and its whole text, for `temet-work notes`.
pub fn note_whole(n: &crate::model::Note) -> String {
    let by =
        n.by.as_ref()
            .map_or_else(|| "a person or client".to_string(), ToString::to_string);
    let mut out = format!("{} {} on {} by {by}", n.id, n.kind.name(), n.issue);
    if let Some(s) = &n.stage {
        let _ = write!(out, " in {s}");
    }
    if let Some(r) = n.round {
        let _ = write!(out, ", round {r}");
    }
    if let Some(s) = n.step {
        let _ = write!(out, ", step {s}");
    }
    if let Some(s) = &n.session {
        let _ = write!(out, ", session {s}");
    }
    if !n.heads.is_empty() {
        let heads: Vec<String> = n.heads.iter().map(|(p, h)| format!("{p} {h}")).collect();
        let _ = write!(out, ", at {}", heads.join(", "));
    }
    if let Some(r) = &n.replaces {
        let _ = write!(out, ", replacing {r}");
    }
    let _ = writeln!(out);
    for line in n.text.lines() {
        let _ = writeln!(out, "  {line}");
    }
    out
}

/// The line that ends a page of a history read: how to ask for the next one,
/// when there is one.
fn next_page(command: &str, next: Option<u64>) -> String {
    next.map_or_else(String::new, |n| {
        format!("More follow: {command} --after {n}\n")
    })
}

/// The `temet-work notes` command that reads `issue`'s notes, of `kind` and
/// by `stage` when given: what a page of them repeats to read on.
pub fn notes_command(
    issue: &crate::ids::IssueId,
    kind: Option<&String>,
    stage: Option<&String>,
) -> String {
    let mut again = format!("temet-work notes {issue}");
    if let Some(k) = kind {
        let _ = write!(again, " --kind {k}");
    }
    if let Some(s) = stage {
        let _ = write!(again, " --stage {s}");
    }
    again
}

/// A page of notes, for `temet-work notes --search`: each with every field
/// and its whole text, then how to read the next page. `command` is the
/// command that read them, which the next page repeats.
pub fn notes_page(notes: &[crate::model::Note], command: &str, next: Option<u64>) -> String {
    if notes.is_empty() {
        return "no notes\n".into();
    }
    let mut out: String = notes.iter().map(note_whole).collect();
    out.push_str(&next_page(command, next));
    out
}

/// A page of one issue's notes, oldest first, as [`notes_page`], whose last page
/// ends with the command that reads only the notes written after its last one.
/// `after` is where the read began, which a page with no notes repeats.
pub fn issue_notes_page(
    notes: &[crate::model::Note],
    command: &str,
    next: Option<u64>,
    after: Option<u64>,
) -> String {
    let Some(last) = notes.last() else {
        return match after {
            Some(n) => format!("no notes after {n}. Newer notes only: {command} --after {n}\n"),
            None => format!("no notes. Newer notes only: {command} --after 0\n"),
        };
    };
    let mut out = notes_page(notes, command, next);
    if next.is_none() {
        let _ = writeln!(out, "Newer notes only: {command} --after {}", last.at);
    }
    out
}

/// A page of an issue's events, for `temet-work timeline`: one line each,
/// with when it was applied (milliseconds since 1970) and its kind.
pub fn timeline_page(
    issue: &crate::ids::IssueId,
    events: &[(u64, &crate::event::Event)],
    next: Option<u64>,
) -> String {
    if events.is_empty() {
        return format!("nothing is recorded on {issue}\n");
    }
    let mut out = String::new();
    for (at_ms, e) in events {
        let detail = event_detail(e);
        let suffix = if detail.is_empty() {
            String::new()
        } else {
            format!("  {detail}")
        };
        let _ = writeln!(out, "{at_ms} {}{suffix}", e.kind());
    }
    out.push_str(&next_page(&format!("temet-work timeline {issue}"), next));
    out
}

/// A bounded single line of useful event fields. Never serialize an event
/// whole: starts also contain authentication digests and private launch data.
pub(crate) fn event_detail(event: &crate::Event) -> String {
    use crate::Event;
    let session = |id: Option<&str>| id.map(|s| format!("; session {s}")).unwrap_or_default();
    let detail = match event {
        Event::ReviewMetered { meter, .. } if meter.requested => format!(
            "round {} verdict requested from {}",
            meter.round, meter.agent
        ),
        Event::ReviewMetered { meter, .. } => {
            format!("round {} request baseline for {}", meter.round, meter.agent)
        }
        Event::ReviewFinished {
            round,
            verdict,
            size,
            opened,
            took_ms,
            ..
        } => {
            let verdict = if matches!(verdict, crate::Verdict::Approve) {
                "approved"
            } else {
                "blocked"
            };
            format!(
                "round {round}: {verdict}; {}",
                review_facts(size.as_deref(), opened.as_deref(), *took_ms)
            )
        }
        Event::AgentStarted {
            agent,
            role,
            machine,
            session_id,
            ..
        } => format!(
            "{agent} ({}) on {machine}{}",
            role.name(),
            session(session_id.as_deref())
        ),
        Event::AgentChanged { agent, state, lost } => format!(
            "{agent}: {}{}",
            agent_state(state),
            if *lost { "; program lost" } else { "" }
        ),
        Event::AgentNotStarted { agent, why } => format!("{agent}: {why}"),
        Event::StoppedAfterReminders { agent }
        | Event::QuotaTurnRan { agent }
        | Event::AgentStoppedByPerson { agent }
        | Event::AgentResumeAsked { agent, .. } => agent.to_string(),
        Event::SessionResumed {
            agent,
            from,
            session_id,
        } => format!("{agent} from {from}; session {session_id}"),
        Event::SessionNotResumed { agent, from, why } => format!("{agent} from {from}: {why}"),
        Event::SessionForked { agent, warm } => format!("{agent} from warm session {warm}"),
        Event::SessionNotForked { agent, warm, why } => {
            format!("{agent} from warm session {warm}: {why}")
        }
        Event::SessionFound { agent, session_id } => format!("{agent}; session {session_id}"),
        Event::Continued { agent, due_ms } => format!("{agent}; due {due_ms}"),
        Event::NoteWritten { note } => format!(
            "{} {} by {}{}: {}",
            note.kind.name(),
            note.id,
            note.by
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "person/client".into()),
            session(note.session.as_deref()),
            note.text
        ),
        Event::MessageSent { message } => format!(
            "message {} from {} to {}: {}",
            message.n,
            message.from,
            message.to.name(),
            message.text
        ),
        Event::MessageHeard {
            message,
            agent,
            resumed,
            ..
        } => format!(
            "message {message} reached {agent}{}",
            if *resumed { "; resumed" } else { "" }
        ),
        Event::MessageNotHeard { message, why, .. } => format!("message {message}: {why}"),
        Event::MergeRefused { reason, .. } => reason.clone(),
        Event::StepStarted { step }
        | Event::StepChanged { step }
        | Event::StepEnded { step }
        | Event::StepLost { step } => format!(
            "step {} {} on {}{}{}",
            step.step,
            step.stage,
            step.machine,
            session(step.session.as_deref()),
            step.result
                .as_ref()
                .map(|r| format!("; {r:?}"))
                .unwrap_or_default()
        ),
        Event::StepFeedback { step, feedback, .. } => format!(
            "step {step}: {:?}{}{}, {} corrections, {} verdicts, {} lessons{}",
            feedback.read,
            if feedback.judged { ", judged" } else { "" },
            feedback
                .why
                .as_ref()
                .map(|w| format!(" ({w})"))
                .unwrap_or_default(),
            feedback.corrections.len(),
            feedback.verdicts.len(),
            feedback.lessons.len(),
            feedback
                .arm
                .as_ref()
                .map(|a| format!(", arm {a}"))
                .unwrap_or_default()
        ),
        Event::StepOutcomeSent { step, sent, .. } => match &sent.failed {
            Some(why) => format!("step {step}: not sent: {why}"),
            None => format!("step {step}: sent"),
        },
        _ => String::new(),
    };
    let mut chars = detail.chars();
    let out: String = chars
        .by_ref()
        .take(600)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

/// A page of an issue's decisions, for `temet-work decisions`: each with
/// its question, the option taken and why, and an overturn when a person made
/// one.
pub fn decisions_page(
    issue: &crate::ids::IssueId,
    decisions: &[crate::model::Decision],
    next: Option<u64>,
) -> String {
    if decisions.is_empty() {
        return format!("no decision is recorded on {issue}\n");
    }
    let mut out = String::new();
    for d in decisions {
        let took = d.options.get(d.chosen).map_or("", String::as_str);
        let of = match d.kind {
            crate::model::DecisionKind::Question { n } => format!(" (ruling on question {n})"),
            _ => String::new(),
        };
        let _ = writeln!(
            out,
            "decision {} by {}{of}: {}\n  took: {took}\n  why: {}",
            d.id.0,
            d.by,
            d.question,
            d.reason.replace('\n', "\n    ")
        );
        if let Some(to) = d.overturned_to {
            let to = d.options.get(to).map_or("", String::as_str);
            let _ = writeln!(out, "  overturned to: {to}, because {}", d.overturn_reason);
        }
    }
    out.push_str(&next_page(&format!("temet-work decisions {issue}"), next));
    out
}

/// What a person's refine of `id` did, from the world `before` it and the world
/// after: the new title, the person's checks, and for a send the stage, the
/// agents it stopped and each pull request it dropped from the record.
pub fn refined(before: &World, world: &World, id: &crate::ids::IssueId) -> String {
    let (Some(was), Some(now)) = (before.issues.get(id), world.issues.get(id)) else {
        return format!("there is no issue {id}");
    };
    let mut said = Vec::new();
    if now.title != was.title {
        said.push(format!("its title is now \"{}\" in its tracker", now.title));
    }
    if now.person_checks != was.person_checks {
        said.push(match now.person_checks.len() {
            0 => "it has no person's checks now".to_string(),
            1 => "it has 1 person's check".to_string(),
            n => format!("it has {n} person's checks"),
        });
    }
    if now.moved != was.moved {
        said.push(format!(
            "it is {}, and a refiner starts with a new brief",
            stage(now.stage)
        ));
        let stopped: Vec<String> = before
            .agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(id) && a.state != AgentState::Ended)
            .map(|a| a.id.to_string())
            .collect();
        if !stopped.is_empty() {
            said.push(format!(
                "{} {} stopped",
                and_list(&stopped),
                if stopped.len() == 1 { "is" } else { "are" }
            ));
        }
        let left: Vec<String> = before
            .pulls_of(was)
            .into_iter()
            .filter(|(repo, number)| now.pulls.get(*repo) != Some(*number))
            .map(|(repo, number)| format!("{repo} #{number}"))
            .collect();
        if !left.is_empty() {
            let (what, are, them) = if left.len() == 1 {
                ("pull request", "is", "it")
            } else {
                ("pull requests", "are", "them")
            };
            said.push(format!(
                "{what} {} {are} left open on the code host and dropped from the record; close \
                 {them} there if no longer wanted",
                and_list(&left),
            ));
        }
    }
    if said.is_empty() {
        return format!("nothing changed on {id}");
    }
    format!("{id}: {}", said.join("; "))
}

/// `items` joined as a list in words: `a`, `a and b`, `a, b and c`.
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An issue's own text between a line that says where it came from and a line
/// that ends it. Text that is empty, or was not read, is one line saying so: a
/// reader must not take the rest of the output for the issue's text.
fn own_text(out: &mut String, read: &Result<IssueText, String>) {
    let _ = match read {
        Ok(t) if t.text.trim().is_empty() => {
            writeln!(out, "The issue's text is empty: {}.", t.from)
        }
        Ok(t) => writeln!(
            out,
            "Text of {}:\n{}\nEnd of the issue's text.",
            t.from,
            t.text.trim_end()
        ),
        Err(why) => {
            let why: Vec<&str> = why.split_whitespace().collect();
            writeln!(out, "The issue's text was not read: {}", why.join(" "))
        }
    };
}

#[cfg(test)]
mod settings {
    use super::*;
    use crate::event::Event;
    use crate::ids::{IssueId, ProjectId};
    use crate::model::Role;
    use crate::settings::{Choice, Scope, Target, Value};

    fn world() -> World {
        let mut w = World::default();
        w.catalog.insert(
            "runtime".into(),
            Choice {
                key: "runtime".into(),
                allowed: vec!["alpha".into(), "beta".into()],
                default: Some("alpha".into()),
                takes: Default::default(),
                accounts: Vec::new(),
                resumes: Vec::new(),
            },
        );
        let id = IssueId::new("radar", "44");
        let set = |scope, key: &str, value: &str, by: &str| Event::SettingSet {
            scope,
            role: None,
            key: key.into(),
            value: Value::Text(value.into()),
            by: by.into(),
        };
        for e in [
            Event::ProjectAdded {
                project: ProjectId::new("radar"),
                tracker: "t".into(),
                name: "city/radar".into(),
                code_host: None,
                repo: None,
            },
            Event::IssueSynced {
                labels: None,
                issue: id.clone(),
                title: "Sign in".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            set(Scope::Global, "runtime", "alpha", "file"),
            set(Scope::Task(id.clone()), "model", "opus", "refiner-3"),
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("radar")),
                role: Some(Role::Reviewer),
                key: "permission".into(),
                value: Value::Text("plan".into()),
                by: "person".into(),
            },
        ] {
            w.apply(&e);
        }
        w
    }

    #[test]
    fn lists_each_setting_with_its_level_for_the_role_and_one_not_read_per_role_without_it() {
        {
            let w = world();
            let target = Target::parse("radar#44");
            let want = "\
radar#44, author
  runtime         alpha   built in
  model           opus    task, set by refiner-3
  permission      auto    built in
  ci              true    built in
  merge           squash  built in
  merged_by       daemon  built in
  remind_after    10      built in
  reminders       2       built in
  unpushed_wait   30      built in
  starts          3       built in
  sync_every      60      built in
  ci_every        30      built in
  effort_cap      high    built in
  sandbox         false   built in
  context_budget  28000   built in
  fresh_at        200000  built in
  trial_issues    5       built in
  replay_budget   0       built in
";
            let shown = settings(&w, &target, Some(Role::Author)).expect("a known issue");
            let (values, versions) = shown.split_once("Local versions\n").unwrap();
            assert_eq!(values, want);
            let current = w.setting_version(
                &Scope::Task(IssueId::new("radar", "44")),
                Some(Role::Author),
                "model.alpha",
            );
            assert!(versions.contains(&format!("  model  {current}\n")));
        }
        {
            let w = world();
            let for_reviewer =
                settings(&w, &Target::parse("radar"), Some(Role::Reviewer)).expect("ok");
            assert!(
                for_reviewer.starts_with("radar, reviewer\n"),
                "{for_reviewer}"
            );
            assert!(
                for_reviewer.contains("permission      plan          project"),
                "{for_reviewer}"
            );
            let for_author = settings(&w, &Target::parse("radar"), Some(Role::Author)).expect("ok");
            assert!(
                for_author.contains("permission      auto          built in"),
                "{for_author}"
            );
            assert!(settings(&w, &Target::parse("nowhere"), None).is_err());
        }
        {
            use crate::model::Stage;
            let mut w = world();
            let id = IssueId::new("radar", "44");
            let radar = Scope::Project(ProjectId::new("radar"));
            let every = [
                ("ci", Value::Flag(false), Value::Flag(true)),
                ("merge", text_of("rebase"), text_of("merge")),
                ("sync_every", Value::Number(90), Value::Number(1)),
                ("ci_every", Value::Number(45), Value::Number(1)),
            ];
            for (key, for_all, for_reviewers) in &every {
                w.put(&Scope::Global, None, key, for_all, crate::settings::FILE);
                w.put(
                    &radar,
                    Some(Role::Reviewer),
                    key,
                    for_reviewers,
                    crate::settings::FILE,
                );
            }
            w.put(
                &radar,
                Some(Role::Reviewer),
                "machine",
                &text_of("klatch"),
                crate::settings::FILE,
            );
            w.issues.get_mut(&id).expect("synced").stage = Stage::InReview { round: 1 };
            let target = Target::parse("radar");
            let listed = settings(&w, &target, Some(Role::Reviewer)).expect("known");
            let view = issue(&w, &id, &unread()).expect("known");
            assert!(view.contains("Settings for the reviewer:\n"), "{view}");
            for (key, for_all, _) in &every {
                let want = Some(format!("{for_all} global"));
                assert_eq!(row(&listed, key), want, "{key}: {listed}");
                assert_eq!(row(&view, key), want, "{key}: {view}");
            }
            assert_eq!(
                w.setting_number(&id, Some(Role::Reviewer), "sync_every"),
                w.setting_number(&id, None, "sync_every")
            );
            assert_eq!(w.setting_number(&id, None, "sync_every"), 90);
            assert_eq!(row(&listed, "machine").as_deref(), Some("klatch project"));
        }
    }

    fn text_of(value: &str) -> Value {
        Value::Text(value.into())
    }

    /// The words that follow `key` on the line of `listing` that lists it.
    fn row(listing: &str, key: &str) -> Option<String> {
        listing.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(key)).then(|| words.collect::<Vec<_>>().join(" "))
        })
    }

    #[test]
    fn machine_is_listed_when_set_the_status_names_the_machine_waited_for_and_the_model_is_the_runtimes()
     {
        {
            use crate::command::Command;
            let mut w = world();
            let target = Target::parse("radar#44");
            let listed = |w: &World| settings(w, &target, Some(Role::Author)).expect("known");
            assert!(!listed(&w).contains("machine"), "{}", listed(&w));
            for (at, role, value) in [
                ("radar", None, "local"),
                ("radar#44", None, "klatch"),
                ("radar#44", Some(Role::Author), "mac"),
            ] {
                let set = Command::Set {
                    guard: crate::version::Guard::FORCE,
                    target: Target::parse(at),
                    role,
                    key: "machine".into(),
                    value: value.into(),
                };
                for e in w.events(None, &set).expect("accepted") {
                    w.apply(&e);
                }
            }
            assert!(
                listed(&w).contains("  machine         mac     task, set by person\n"),
                "{}",
                listed(&w)
            );
            let reviewer = settings(&w, &target, Some(Role::Reviewer)).expect("known");
            assert!(
                reviewer.contains("  machine         klatch  task, set by person\n"),
                "{reviewer}"
            );
            let project = settings(&w, &Target::parse("radar"), None).expect("known");
            assert!(
                project.contains("  machine         local         project, set by person\n"),
                "{project}"
            );
        }
        {
            use crate::ids::{FolderId, GroupId, MachineId};
            use crate::model::Plan;
            let issue = |key: &str| IssueId::new("radar", key);
            let synced = |key: &str, depends_on: Vec<IssueId>| Event::IssueSynced {
                labels: None,
                issue: issue(key),
                title: format!("Issue {key}"),
                milestone: None,
                depends_on,
                order: key.parse().unwrap_or_default(),
                from_outside: false,
                closed: false,
            };
            let mac = |key: &str| Event::SettingSet {
                scope: Scope::Task(issue(key)),
                role: None,
                key: "machine".into(),
                value: Value::Text("mac".into()),
                by: "person".into(),
            };
            let planned = |key: &str| Event::PlanWritten {
                issue: issue(key),
                plan: Plan::default(),
            };
            let (mut w, _) = World::replay(&[
                Event::ProjectAdded {
                    project: ProjectId::new("radar"),
                    tracker: "t".into(),
                    name: "city/radar".into(),
                    code_host: None,
                    repo: None,
                },
                Event::FolderAdded {
                    folder: FolderId::new("radar-mac"),
                    project: ProjectId::new("radar"),
                    machine: MachineId::new("mac"),
                    path: "/srv/radar".into(),
                    kind: Default::default(),
                },
                Event::GroupCreated {
                    group: GroupId::new("watch"),
                    name: "Night watch".into(),
                    projects: vec![ProjectId::new("radar")],
                    areas: Vec::new(),
                    milestones: Vec::new(),
                    refining_at_once: 3,
                    model: None,
                    queue_low: None,
                    investigate_every: None,
                    does: None,
                    agents: Default::default(),
                },
                synced("1", vec![]),
                synced("2", vec![]),
                synced("3", vec![issue("2")]),
                mac("1"),
                mac("2"),
                mac("3"),
                planned("1"),
                planned("2"),
                planned("3"),
            ]);
            let want = "\
Projects
  radar: city/radar in t
Machines
  local  not read yet, no limit
  mac  not read yet, no limit
Groups
  watch (Night watch): radar; every milestone; does refine, author, review, arbitrate, investigate; refines 3 at a time; 1 in its queue, investigates below 2
Issues
  radar#1  implement, round 1  Issue 1
  radar#2  implement, round 1, waiting to start  Issue 2
  radar#3  implement, round 1, waiting to start  Issue 3
Waiting
  radar#2 waiting for a work folder on mac
  radar#3 waiting on radar#2, not done (ready)
Agents
Decisions
Rules
Settings
  radar#1: machine = mac, set by person
  radar#2: machine = mac, set by person
  radar#3: machine = mac, set by person
Problems
";
            assert_eq!(text(&w, &BTreeMap::new()), want);
            for (key, role) in [("2", None), ("1", Some(Role::Reviewer))] {
                let set = crate::command::Command::Set {
                    guard: crate::version::Guard::FORCE,
                    target: Target::Issue(issue(key)),
                    role,
                    key: "machine".into(),
                    value: "mac2".into(),
                };
                for e in w.events(None, &set).expect("accepted") {
                    w.apply(&e);
                }
            }
            w.apply(&Event::PullRequestReady {
                issue: issue("1"),
                pull: Some("7".into()),
                pulls: Default::default(),
                replies: Vec::new(),
                tests: None,
            });
            let status = text(&w, &BTreeMap::new());
            assert!(
                status.contains(
                    "Waiting\n  \
                 radar#2 waiting for a work folder on mac2 (radar has no work folder there)\n  \
                 radar#3 waiting on radar#2, not done (ready)\nAgents\n"
                ),
                "{status}"
            );
        }
        {
            let mut w = world();
            let target = Target::parse("radar#44");
            let set = |w: &mut World, scope, role, key: &str, value: &str| {
                w.apply(&Event::SettingSet {
                    scope,
                    role,
                    key: key.into(),
                    value: Value::Text(value.into()),
                    by: "person".into(),
                });
            };
            set(&mut w, Scope::Global, None, "model", "sonnet");
            let task = || Scope::Task(IssueId::new("radar", "44"));
            set(&mut w, task(), Some(Role::Reviewer), "runtime", "beta");
            let listed = |w: &World, role| settings(w, &target, Some(role)).expect("known");
            let author = listed(&w, Role::Author);
            assert!(
                author.contains("  model           opus    task, set by refiner-3\n"),
                "{author}"
            );
            assert!(!author.contains("sonnet"), "{author}");
            let reviewer = listed(&w, Role::Reviewer);
            assert!(
                reviewer.contains("  runtime         beta    task, set by person\n"),
                "{reviewer}"
            );
            assert!(
                !reviewer.contains("  model "),
                "no model reaches a beta reviewer: {reviewer}"
            );
            set(&mut w, task(), Some(Role::Reviewer), "model.beta", "gpt-x");
            let reviewer = listed(&w, Role::Reviewer);
            assert!(
                reviewer.contains("  model           gpt-x   task, set by person\n"),
                "{reviewer}"
            );
            assert_eq!(listed(&w, Role::Author), author);
            let status = text(&w, &BTreeMap::new());
            assert!(
                status.contains("  radar#44, reviewer: model.beta = gpt-x, set by person\n"),
                "{status}"
            );
            assert!(
                status.contains("  global: model.alpha = sonnet, set by person\n"),
                "{status}"
            );
        }
    }

    /// Both listings of `w`'s issue: `temet-work settings`, then `temet-work issue`.
    fn listings(w: &World) -> [String; 2] {
        let id = IssueId::new("radar", "44");
        [
            settings(w, &Target::Issue(id.clone()), Some(Role::Author))
                .expect("a known issue")
                .split_once("Local versions\n")
                .unwrap()
                .0
                .to_owned(),
            issue(w, &id, &unread()).expect("a known issue"),
        ]
    }

    /// The test world with `key` set to `value` for its project, by a person.
    fn with_setting(key: &str, value: &str) -> World {
        let mut w = world();
        let radar = Scope::Project(ProjectId::new("radar"));
        w.put(&radar, None, key, &text_of(value), "person");
        w
    }

    /// `listing` taken apart at the row of `key`: that row, the lines printed below
    /// it with their indent removed, and every other line as it was.
    fn take_row<'a>(listing: &'a str, key: &str) -> (&'a str, Vec<&'a str>, String) {
        let start = format!("  {key} ");
        let (mut row, mut below, mut others) = ("", Vec::new(), String::new());
        for line in listing.split_inclusive('\n') {
            let bare = line.trim_end_matches('\n');
            if line.starts_with(&start) {
                row = bare;
            } else if !row.is_empty() && (bare.is_empty() || bare.starts_with("      ")) {
                below.push(bare.strip_prefix("      ").unwrap_or(bare));
            } else {
                others.push_str(line);
            }
        }
        (row, below, others)
    }

    #[test]
    fn a_multi_line_value_or_one_over_the_limit_is_printed_below_its_key() {
        {
            let command = "The clacks towers belong to the Grand Trunk:\n  ask before changing them.\n  The semaphore code is theirs\n  too.";
            let without = listings(&world());
            let widest_gap = " ".repeat("context_budget".len() + "squash".len() + 4);
            for (before, after) in without
                .iter()
                .zip(listings(&with_setting("investigate", command)))
            {
                let (row, below, others) = take_row(&after, "investigate");
                assert_eq!(
                    row, "  investigate             project, set by person",
                    "{after}"
                );
                assert_eq!(below.join("\n"), command, "{after}");
                assert_eq!(&others, before);
                for line in after.lines() {
                    assert!(!line.ends_with(' '), "{line:?} in {after}");
                    assert!(
                        !line.contains(&format!("{widest_gap} ")),
                        "{line:?} in {after}"
                    );
                }
            }
            for (value, want) in [
                ("Mind the clacks\n", vec!["Mind the clacks"]),
                (
                    "Mind the towers  \r\n\r\nMind the clacks",
                    vec!["Mind the towers", "", "Mind the clacks"],
                ),
            ] {
                for after in listings(&with_setting("investigate", value)) {
                    let (row, below, _) = take_row(&after, "investigate");
                    assert!(row.ends_with("  project, set by person"), "{after}");
                    assert_eq!(below, want, "{after}");
                    assert!(!after.lines().any(|l| l.ends_with(' ')), "{after}");
                }
            }
        }
        {
            let long = format!("/srv/{}", "r".repeat(36));
            assert_eq!(long.chars().count(), 41);
            let without = listings(&world());
            for (before, after) in without
                .iter()
                .zip(listings(&with_setting("investigate", &long)))
            {
                let (row, below, others) = take_row(&after, "investigate");
                assert_eq!(
                    row, "  investigate             project, set by person",
                    "{after}"
                );
                assert_eq!(below, [long.as_str()], "{after}");
                assert_eq!(&others, before);
            }
            let fits = format!("/srv/\u{fc}berwald/{}", "r".repeat(26));
            assert_eq!(fits.chars().count(), 40);
            for after in listings(&with_setting("investigate", &fits)) {
                let (row, below, _) = take_row(&after, "investigate");
                assert_eq!(
                    row,
                    format!("  investigate     {fits}  project, set by person"),
                    "{after}"
                );
                assert!(below.is_empty(), "{after}");
                assert!(
                    after.contains(&format!("  merge           {:40}  built in\n", "squash")),
                    "{after}"
                );
            }
        }
    }

    /// What a build that reads no issue text gives the view.
    fn unread() -> Result<IssueText, String> {
        Err("not read here".into())
    }

    #[test]
    fn the_issue_view_shows_its_text_or_why_not_and_the_settings_of_the_role_at_work() {
        {
            let mut w = world();
            let id = IssueId::new("radar", "44");
            w.issues.get_mut(&id).expect("synced").plan = Some(crate::model::Plan::default());
            let view = |text: &str| {
                let read = Ok(IssueText {
                    meta: None,
                    from: "issue 44 of city/radar at the last sync".into(),
                    text: text.into(),
                });
                issue(&w, &id, &read).expect("known")
            };
            let shown = view("Sign in once.\n\nPlan:\nnone yet\n");
            assert!(
                shown.contains(
                    "\nText of issue 44 of city/radar at the last sync:\n\
                 Sign in once.\n\nPlan:\nnone yet\nEnd of the issue's text.\nPlan:\n"
                ),
                "{shown}"
            );
            let empty = view(" \n");
            assert!(
                empty.contains(
                    "\nThe issue's text is empty: issue 44 of city/radar at the last sync.\n"
                ),
                "{empty}"
            );
            assert!(!empty.contains("Text of"), "{empty}");
            let why = Err("city/radar: signed out\n  run the sign-in again".into());
            let missed = issue(&w, &id, &why).expect("known");
            assert!(
            missed.contains(
                "\nThe issue's text was not read: city/radar: signed out run the sign-in again\n\
                 Plan:\n"
            ),
            "{missed}"
        );
            assert!(!missed.contains("Text of"), "{missed}");
            assert!(missed.starts_with("radar#44  Sign in\n"), "{missed}");
        }
        {
            let w = world();
            let text = issue(&w, &IssueId::new("radar", "44"), &unread()).expect("known");
            assert!(text.contains("Settings for the refiner:\n"), "{text}");
            assert!(
                !text.contains("  model "),
                "the refiner's model is for the author, not the refiner: {text}"
            );
        }
    }

    #[test]
    fn the_status_shows_investigating_groups_and_counts_only_the_queue_in_scope() {
        {
            use crate::ids::{AgentId, GroupId, MachineId};
            let group = |id: &str| Event::GroupCreated {
                group: GroupId::new(id),
                name: id.to_uppercase(),
                projects: vec![ProjectId::new("radar")],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: Some(3),
                investigate_every: None,
                does: None,
                agents: Default::default(),
            };
            let started = |group: &str, agent: &str, at_ms| {
                [
                    Event::InvestigationStarted {
                        group: GroupId::new(group),
                        agent: AgentId::new(agent),
                        at_ms,
                    },
                    Event::AgentStarted {
                        effort: None,
                        brief: None,
                        base: None,
                        issue_text: None,
                        agent: AgentId::new(agent),
                        group: GroupId::new(group),
                        role: Role::Investigator,
                        issue: None,
                        machine: MachineId::new("local"),
                        folder: None,
                        fresh: None,
                        secret_digest: None,
                        runtime: None,
                        model: None,
                        session_id: None,
                    },
                ]
            };
            let filed = |key: &str| Event::IssueFiled {
                part_of: None,
                group: GroupId::new("guard"),
                agent: AgentId::new("investigator-1"),
                issue: IssueId::new("radar", key),
                title: format!("Issue {key}"),
                milestone: None,
                unlabelled: Vec::new(),
                unlinked: Vec::new(),
            };
            let mut w = world();
            for e in [group("guard"), group("watch")]
                .into_iter()
                .chain(started("guard", "investigator-1", 0))
                .chain([filed("7"), filed("8")])
                .chain([Event::InvestigationEnded {
                    group: GroupId::new("guard"),
                    at_ms: 1_795_784_700_000,
                    filed: 2,
                }])
                .chain(started("watch", "investigator-2", 1_795_784_700_000))
            {
                w.apply(&e);
            }
            let all = text(&w, &BTreeMap::new());
            assert!(
                all.contains(
                    "Groups\n  \
                 guard (GUARD): radar; every milestone; does refine, author, review, arbitrate, \
                 investigate; refines 1 at a time; 1 in its queue, investigates below 3; last \
                 investigated 2026-11-27 13:05 UTC, filed 2 issues\n  \
                 watch (WATCH): radar; every milestone; does refine, author, review, arbitrate, \
                 investigate; refines 1 at a time; 0 in its queue, investigates below 3; \
                 investigating: investigator-2\n"
                ),
                "{all}"
            );
            assert!(all.contains("  investigator-2: idle (on local)\n"), "{all}");
        }
        {
            use crate::ids::{GroupId, MilestoneId};
            let ankh = ProjectId::new("ankh");
            let mut w = World::default();
            w.apply(&Event::ProjectAdded {
                project: ankh.clone(),
                tracker: "t".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            });
            w.apply(&Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ankh],
                areas: Vec::new(),
                milestones: vec![MilestoneId::new("First")],
                refining_at_once: 1,
                model: None,
                queue_low: Some(8),
                investigate_every: None,
                does: None,
                agents: Default::default(),
            });
            let sync = |key: u64, milestone: &str| Event::IssueSynced {
                labels: None,
                issue: IssueId::new("ankh", key.to_string()),
                title: format!("Issue {key}"),
                milestone: Some(MilestoneId::new(milestone)),
                depends_on: Vec::new(),
                order: key,
                from_outside: false,
                closed: false,
            };
            for key in 1..=12 {
                w.apply(&sync(key, "First"));
                w.apply(&Event::PlanWritten {
                    issue: IssueId::new("ankh", key.to_string()),
                    plan: Default::default(),
                });
            }
            for key in 3..=12 {
                w.apply(&sync(key, "Later"));
            }
            let all = text(&w, &BTreeMap::new());
            assert!(
                all.contains(
                    "\n  watch (Night watch): ankh; First; does refine, author, review, arbitrate, \
                 investigate; refines 1 at a time; 2 in its queue, investigates below 8\n"
                ),
                "{all}"
            );
        }
    }

    #[test]
    fn the_status_names_an_out_of_scope_dependency_and_who_made_each_event() {
        {
            use crate::ids::{GroupId, MachineId, MilestoneId};
            let ankh = ProjectId::new("ankh");
            let mut w = World::default();
            for (id, name) in [("ankh", "city/ankh"), ("klatch", "desert/klatch")] {
                w.apply(&Event::ProjectAdded {
                    project: ProjectId::new(id),
                    tracker: "t".into(),
                    name: name.into(),
                    code_host: None,
                    repo: None,
                });
            }
            w.apply(&Event::FolderAdded {
                folder: crate::ids::FolderId::new("f1"),
                project: ankh.clone(),
                machine: MachineId::new("morpork"),
                path: "/srv/ankh/f1".into(),
                kind: Default::default(),
            });
            w.apply(&Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ankh],
                areas: Vec::new(),
                milestones: vec![MilestoneId::new("First")],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            });
            w.apply(&Event::GroupCreated {
                group: GroupId::new("guard"),
                name: "Day watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: Vec::new(),
                milestones: vec![MilestoneId::new("Later")],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: Some(vec![crate::model::Step::Author]),
                agents: Default::default(),
            });
            w.apply(&Event::SettingSet {
                scope: crate::settings::Scope::Task(IssueId::new("ankh", "2")),
                role: Some(Role::Author),
                key: "machine".into(),
                value: crate::settings::Value::Text("mac".into()),
                by: "person".into(),
            });
            let later = IssueId::new("ankh", "100");
            let uncovered = IssueId::new("klatch", "3");
            let sync = |issue: &IssueId, milestone: Option<&str>, depends_on: Vec<IssueId>| {
                Event::IssueSynced {
                    labels: None,
                    issue: issue.clone(),
                    title: format!("Issue {}", issue.key),
                    milestone: milestone.map(MilestoneId::new),
                    depends_on,
                    order: 1,
                    from_outside: false,
                    closed: false,
                }
            };
            w.apply(&sync(&later, Some("Later"), Vec::new()));
            w.apply(&sync(&uncovered, None, Vec::new()));
            for (key, depends_on) in [
                ("1", vec![later.clone(), uncovered.clone()]),
                ("2", Vec::new()),
                ("4", vec![IssueId::new("ankh", "2")]),
            ] {
                let issue = IssueId::new("ankh", key);
                w.apply(&sync(&issue, Some("First"), depends_on));
                w.apply(&Event::PlanWritten {
                    issue,
                    plan: Default::default(),
                });
            }
            let all = text(&w, &BTreeMap::new());
            assert!(
                all.contains(
                    "Waiting\n  \
                 ankh#2 waiting for a work folder on mac (ankh has no work folder there)\n  \
                 ankh#1 waiting on ankh#100, out of scope (Later is not a milestone of watch)\n  \
                 ankh#1 waiting on klatch#3, out of scope (no group covers it)\n  \
                 ankh#4 waiting on ankh#2, not done (ready)\n  \
                 ankh#100 waits: no group refines ankh's Later issues\n  \
                 klatch#3 waits: no group refines klatch's issues with no milestone\n\
                 Agents\n"
                ),
                "{all}"
            );
        }
        {
            let w = world();
            let all = text(&w, &BTreeMap::new());
            assert!(
                all.contains("  global: runtime = alpha, set by file\n"),
                "{all}"
            );
            assert!(
                all.contains("  radar#44, author: model.alpha = opus, set by refiner-3\n"),
                "{all}"
            );
            assert!(
                all.contains("  radar, reviewer: permission = plan, set by person\n"),
                "{all}"
            );
        }
    }
}

#[cfg(test)]
mod closed_issues {
    use super::*;
    use crate::event::Event;
    use crate::ids::{AgentId, IssueId, ProjectId};
    use crate::{Command, World};

    fn group(id: &str) -> GroupId {
        GroupId::new(id)
    }

    /// Project ankh with the group watch, and klatch with the group guild.
    fn world() -> World {
        let project = |id: &str| Event::ProjectAdded {
            project: ProjectId::new(id),
            tracker: "fake".into(),
            name: format!("ankh-morpork/{id}"),
            code_host: None,
            repo: None,
        };
        let takes = |id: &str, project: &str| Event::GroupCreated {
            group: group(id),
            name: "Night watch".into(),
            projects: vec![ProjectId::new(project)],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        };
        let events = [
            project("ankh"),
            project("klatch"),
            takes("watch", "ankh"),
            takes("guild", "klatch"),
        ];
        World::replay(&events).0
    }

    /// Syncs `ankh#key` as the tracker lists it, `closed` or open.
    fn sync(w: &mut World, key: u64, title: &str, order: u64, closed: bool) {
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", key.to_string()),
            title: title.into(),
            milestone: None,
            depends_on: Vec::new(),
            order,
            from_outside: false,
            closed,
        });
    }

    #[test]
    fn closed_lists_each_persons_closed_issue_cleaned_in_order_says_none_and_refuses_an_unknown_group()
     {
        {
            let mut w = world();
            for is_closed in [false, true] {
                sync(&mut w, 3, "Wind the clock", 3, is_closed);
            }
            let one = w.issues.remove(&IssueId::new("ankh", "3")).expect("closed");
            let mut expected = Vec::new();
            for n in 0..1100 {
                let mut issue = one.clone();
                issue.id = IssueId::new("ankh", (2100 - n).to_string());
                issue.title = format!("{:-<100}", format!("Wind {} ", issue.id));
                issue.order = n;
                expected.push(format!("{} {}", issue.id, issue.title));
                w.issues.insert(issue.id.clone(), issue);
            }
            sync(&mut w, 4, "Sweep the yard", 2000, false);
            let swept = IssueId::new("ankh", "4");
            w.issues.get_mut(&swept).expect("held").stage = Stage::Merging;
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: swept,
                repo: None,
            });
            for is_closed in [false, true, false] {
                sync(&mut w, 8, "Paint the door", 2001, is_closed);
            }

            let text = closed(&w, &group("watch")).expect("the group");
            assert_eq!(text.lines().collect::<Vec<_>>(), expected);
            w.apply(&Event::InvestigationStarted {
                group: group("watch"),
                agent: AgentId::new("investigator-1"),
                at_ms: 0,
            });
            let launch = w.launch_investigator(&group("watch")).expect("launch");
            let listed: Vec<&str> = launch
                .brief
                .task
                .lines()
                .filter_map(|l| l.strip_prefix("- "))
                .filter(|l| l.starts_with("ankh#"))
                .collect();
            assert!(!listed.is_empty());
            assert_eq!(listed, expected[..listed.len()]);
        }
        {
            let w = world();
            assert_eq!(
                closed(&w, &group("guild")).as_deref(),
                Some(
                    "A person closed no issue in the projects and areas guild takes issues from.\n"
                )
            );
            assert_eq!(closed(&w, &group("wizards")), None);
            let ask = |id: &str| w.events(None, &Command::Closed { group: group(id) });
            assert_eq!(ask("guild"), Ok(Vec::new()));
            assert_eq!(ask("wizards"), Err("there is no group wizards".into()));
        }
        {
            let mut w = world();
            for is_closed in [false, true] {
                let title = "Paint\x1b[1E\0\r\nankh#7 Fake";
                sync(&mut w, 99, title, 99, is_closed);
            }
            assert_eq!(
                closed(&w, &group("watch")).as_deref(),
                Some("ankh#99 Paint[1E\n    ankh#7 Fake\n")
            );
        }
    }
}

#[cfg(test)]
mod review_rounds {
    use super::*;
    use crate::brief;
    use crate::event::{Event, Verdict};
    use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
    use crate::model::{Check, Plan, Role};

    fn watch12() -> IssueId {
        IssueId::new("watch", "12")
    }

    /// `watch#12` with its author at work, and no review round yet.
    fn working() -> World {
        let group = GroupId::new("night-watch");
        let started = |agent: &str, role| Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(agent),
            group: group.clone(),
            role,
            issue: Some(watch12()),
            machine: MachineId::new("pseudopolis"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        };
        let events = [
            Event::ProjectAdded {
                project: ProjectId::new("watch"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::FolderAdded {
                folder: FolderId::new("yard-1"),
                project: ProjectId::new("watch"),
                machine: MachineId::new("pseudopolis"),
                path: "/srv/pseudopolis-yard/watch".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: group.clone(),
                name: "Night Watch".into(),
                projects: vec![ProjectId::new("watch")],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            Event::IssueSynced {
                labels: None,
                issue: watch12(),
                title: "Shut the gate at dusk".into(),
                milestone: None,
                depends_on: Vec::new(),
                order: 12,
                from_outside: false,
                closed: false,
            },
            started("refiner-1", Role::Refiner),
            Event::PlanWritten {
                issue: watch12(),
                plan: Plan {
                    checks: vec![Check::new("the gate shuts at dusk", "the dusk test")],
                    ..Plan::default()
                },
            },
            started("author-2", Role::Author),
        ];
        World::replay(&events).0
    }

    fn ready(w: &mut World, replies: &[&str]) {
        w.apply(&Event::PullRequestReady {
            issue: watch12(),
            pull: Some("41".into()),
            pulls: BTreeMap::new(),
            replies: replies.iter().map(ToString::to_string).collect(),
            tests: None,
        });
    }

    /// The verdict on `round`: an approval with no `points`, else a block. `open`
    /// is none in a log from before points had states.
    fn verdict(w: &mut World, round: u8, points: &[&str], open: Option<&[usize]>) {
        let verdict = if points.is_empty() {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: points.iter().map(ToString::to_string).collect(),
            }
        };
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: watch12(),
            round,
            verdict,
            failed: None,
            open: open.map(<[usize]>::to_vec),
        });
    }

    fn view(w: &World) -> String {
        let unread = Err("not read here".into());
        issue(w, &watch12(), &unread).expect("known")
    }

    #[test]
    fn the_issue_view_lists_every_round_reply_and_state_indented_and_an_older_logs_state_as_not_on_record()
     {
        {
            let mut w = working();
            assert!(!view(&w).contains("Review rounds:"), "{}", view(&w));
            ready(&mut w, &[]);
            assert!(!view(&w).contains("Review rounds:"), "{}", view(&w));
            verdict(
                &mut w,
                1,
                &["the hinge squeaks", "the bar is bent"],
                Some(&[]),
            );
            let fixing = view(&w);
            assert!(
                fixing.contains(
                    "To fix:\n  - the hinge squeaks\n  - the bar is bent\n\
                 Review rounds:\n  Round 1: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                 1. the hinge squeaks\n       The author's reply: none on record\n       \
                 State: not judged by a later round\n    \
                 2. the bar is bent\n       The author's reply: none on record\n       \
                 State: not judged by a later round\n\
                 Agents:\n"
                ),
                "{fixing}"
            );
            ready(&mut w, &["oiled it", "the bar holds"]);
            verdict(
                &mut w,
                2,
                &["the lock sticks", "the bar is bent"],
                Some(&[2]),
            );
            ready(&mut w, &["filed the lock", "straightened the bar"]);
            verdict(
                &mut w,
                3,
                &["the chain is short", "the lock sticks"],
                Some(&[1]),
            );
            assert_eq!(w.issues[&watch12()].stage, Stage::Arbitration { round: 3 });
            let rounds = "Review rounds:\n  \
             Round 1: blocked\n    Change: unread; files opened: unread; took: unread\n    \
             1. the hinge squeaks\n       The author's reply: oiled it\n       \
             State: resolved by round 2\n    \
             2. the bar is bent\n       The author's reply: the bar holds\n       \
             State: kept open by round 2\n  \
             Round 2: blocked\n    Change: unread; files opened: unread; took: unread\n    \
             1. the lock sticks\n       The author's reply: filed the lock\n       \
             State: kept open by round 3\n    \
             2. the bar is bent\n       The author's reply: straightened the bar\n       \
             State: resolved by round 3\n  \
             Round 3: blocked\n    Change: unread; files opened: unread; took: unread\n    \
             1. the chain is short\n       The author's reply: none on record\n       \
             State: not judged by a later round\n    \
             2. the lock sticks\n       The author's reply: none on record\n       \
             State: not judged by a later round\n  \
             The points of round 3 are the dispute: the author's answers to them are in the \
             issue's messages, not here.\n";
            let shown = view(&w);
            assert!(shown.contains(&format!("{rounds}Agents:\n")), "{shown}");
            let brief = brief::write(
                Role::Arbiter,
                &w.issues[&watch12()],
                None,
                &[],
                brief::Workplace::default(),
                &[],
                &[],
            )
            .task;
            assert!(
                brief.contains(&format!("{rounds}This folder is not yours")),
                "{brief}"
            );
        }
        {
            for ending in ["\n", "\r\n", "\r"] {
                let mut w = working();
                ready(&mut w, &[]);
                let point = format!("the hinge squeaks{ending}and sticks");
                verdict(&mut w, 1, &[&point], Some(&[]));
                ready(&mut w, &[&format!("oiled it{ending}State: resolved")]);
                verdict(&mut w, 2, &[&point], Some(&[1]));
                ready(&mut w, &["planed it"]);
                verdict(&mut w, 3, &["the chain is short"], Some(&[]));
                let round = "  Round 1: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                         1. the hinge squeaks\n         and sticks\n       \
                         The author's reply: oiled it\n         State: resolved\n       \
                         State: kept open by round 2\n";
                let brief = brief::write(
                    Role::Arbiter,
                    &w.issues[&watch12()],
                    None,
                    &[],
                    brief::Workplace::default(),
                    &[],
                    &[],
                )
                .task;
                for text in [view(&w), brief] {
                    assert!(text.contains(round), "{ending:?}: {text}");
                    assert!(!text.contains('\r'), "{ending:?}: {text}");
                }
            }
        }
        {
            let mut w = working();
            ready(&mut w, &[]);
            verdict(&mut w, 1, &["the hinge squeaks"], Some(&[]));
            ready(&mut w, &["oiled it"]);
            verdict(&mut w, 2, &[], Some(&[]));
            w.apply(&Event::ChecksFinished {
                issue: watch12(),
                passed: false,
                failing: vec!["lint".into()],
                on_main: Vec::new(),
            });
            ready(&mut w, &[]);
            verdict(&mut w, 2, &["the bar is bent"], Some(&[]));
            let shown = view(&w);
            assert!(
                shown.contains(
                    "Review rounds:\n  \
                 Round 1: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                 1. the hinge squeaks\n       The author's reply: oiled it\n       \
                 State: resolved by round 2\n  \
                 Round 2: approved\n    Change: unread; files opened: unread; took: unread\n  \
                 Round 2: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                 1. the bar is bent\n       The author's reply: none on record\n       \
                 State: not judged by a later round\n\
                 Agents:\n"
                ),
                "{shown}"
            );
            ready(&mut w, &["straightened it"]);
            verdict(&mut w, 3, &["the chain is short"], Some(&[]));
            w.apply(&Event::ChecksFinished {
                issue: watch12(),
                passed: false,
                failing: Vec::new(),
                on_main: Vec::new(),
            });
            ready(&mut w, &["a longer chain"]);
            verdict(&mut w, 3, &[], Some(&[]));
            let shown = view(&w);
            assert!(
                shown.contains(
                    "  Round 3: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                 1. the chain is short\n       The author's reply: a longer chain\n       \
                 State: resolved by the later round 3\n  \
                 Round 3: approved\n    Change: unread; files opened: unread; took: unread\n"
                ),
                "{shown}"
            );
        }
        {
            let mut w = working();
            ready(&mut w, &[]);
            verdict(&mut w, 1, &["the hinge squeaks"], None);
            ready(&mut w, &[]);
            verdict(&mut w, 2, &["the bar is bent"], None);
            let shown = view(&w);
            assert!(
                shown.contains(
                    "Review rounds:\n  \
                 Round 1: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                 1. the hinge squeaks\n       The author's reply: none on record\n       \
                 State: not on record\n  \
                 Round 2: blocked\n    Change: unread; files opened: unread; took: unread\n    \
                 1. the bar is bent\n       The author's reply: none on record\n       \
                 State: not on record\n\
                 Agents:\n"
                ),
                "{shown}"
            );
        }
    }

    #[test]
    fn the_issue_view_numbers_no_broken_line_heads_the_persons_checks_and_prints_an_older_reply_plainly()
     {
        {
            let mut w = working();
            ready(&mut w, &[]);
            verdict(
                &mut w,
                1,
                &["trim the wick\n2. dry lamp refused"],
                Some(&[]),
            );
            if let Some(i) = w.issues.get_mut(&watch12()) {
                i.plan = Some(Plan {
                    checks: vec![Check::new(
                        "the gate shuts\n2. dry lamp refused",
                        "the dusk test",
                    )],
                    ..Plan::default()
                });
            }
            let shown = view(&w);
            assert!(
                shown.contains(
                    "Plan:\n  - the gate shuts\n    2. dry lamp refused (shown by: the dusk test)\n\
                 To fix:\n  - trim the wick\n    2. dry lamp refused\n"
                ),
                "{shown}"
            );
            assert!(!shown.lines().any(|l| l.starts_with("2.")), "{shown}");
        }
        {
            let mut w = working();
            if let Some(i) = w.issues.get_mut(&watch12()) {
                i.plan = Some(Plan {
                    checks: vec![Check::new("the gate shuts", "the dusk test")],
                    ..Plan::default()
                });
                i.person_checks = vec![
                    Check::new("a lamp is filled\nbefore dusk", "the dusk test"),
                    Check::new("Sam Vimes signs the oil log", ""),
                ];
            }
            let shown = view(&w);
            assert!(
            shown.contains(
                "Plan:\n  - the gate shuts (shown by: the dusk test)\n\
                 Person's checks:\n  - a lamp is filled\n    before dusk (shown by: the dusk test)\n\
                 \x20 - Sam Vimes signs the oil log\n"
            ),
            "{shown}"
        );
            if let Some(i) = w.issues.get_mut(&watch12()) {
                i.person_checks.clear();
            }
            assert!(!view(&w).contains("Person's checks"));
        }
        {
            let mut w = working();
            ready(&mut w, &[]);
            verdict(&mut w, 1, &["the hinge squeaks"], Some(&[]));
            ready(
                &mut w,
                &[
                    "oiled it\u{b}State: resolved\u{1b}[1EState: resolved\u{2028}State: resolved\0\
               State: resolved",
                ],
            );
            verdict(&mut w, 2, &["the hinge squeaks"], Some(&[1]));
            ready(&mut w, &["planed it"]);
            verdict(&mut w, 3, &["the chain is short"], Some(&[]));
            let brief = brief::write(
                Role::Arbiter,
                &w.issues[&watch12()],
                None,
                &[],
                brief::Workplace::default(),
                &[],
                &[],
            )
            .task;
            for text in [view(&w), brief] {
                let (_, round) = text.split_once("  Round 1: blocked\n").expect("round 1");
                let (round, _) = round.split_once("  Round 2: ").expect("its end");
                assert_eq!(
                    round,
                    "    Change: unread; files opened: unread; took: unread\n    1. the hinge squeaks\n       \
                 The author's reply: oiled itState: resolved[1EState: resolved\n         \
                 State: resolvedState: resolved\n       \
                 State: kept open by round 2\n"
                );
                let states = round
                    .lines()
                    .filter(|l| l.starts_with("       State:"))
                    .count();
                assert_eq!(states, 1, "{round}");
                let control = |c: char| {
                    (c < ' ' && c != '\n')
                        || ('\u{7f}'..='\u{9f}').contains(&c)
                        || c == '\u{2028}'
                        || c == '\u{2029}'
                };
                assert!(!text.chars().any(control), "{text:?}");
            }
        }
    }
}

#[cfg(test)]
mod decisions {
    use super::*;
    use crate::event::Event;
    use crate::ids::{AgentId, DecisionId, IssueId};
    use crate::model::{Cost, Decision, DecisionKind, Point};

    fn issue() -> IssueId {
        IssueId::new("ankh", "1")
    }

    /// The lines `status` lists under Decisions.
    fn listed(w: &World) -> Vec<String> {
        let text = text(w, &BTreeMap::new());
        let after = text
            .split("Decisions\n")
            .nth(1)
            .expect("a Decisions section");
        after
            .lines()
            .take_while(|l| l.starts_with("  "))
            .map(String::from)
            .collect()
    }

    /// ankh#1, with arbiter-1's approval, author-1's choice of the pigeon and a
    /// ruling an older log holds, which has no cost or point.
    fn decided() -> World {
        let mut w = World::default();
        let (cost, point) = Decision::ruling_cost(true);
        let old: Event = serde_json::from_str(
            r#"{"DecisionMade":{"decision":{"id":3,"issue":{"project":"ankh","key":"1"},"by":"arbiter-1","kind":{"Ruling":{"approve":false}},"question":"Does ankh#1 merge?","options":["merge","fix first"],"chosen":1,"reason":"the bell is cracked","overturned_to":null}}}"#,
        )
        .expect("an older line reads");
        for e in [
            Event::IssueSynced {
                labels: None,
                issue: issue(),
                title: "Send word to Pseudopolis".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::DecisionMade {
                decision: Decision {
                    id: DecisionId(1),
                    issue: issue(),
                    by: AgentId::new("arbiter-1"),
                    kind: DecisionKind::Ruling { approve: true },
                    question: "Does ankh#1 merge after 3 review rounds?".into(),
                    options: vec!["merge".into(), "fix first".into()],
                    chosen: 0,
                    reason: "it rings true".into(),
                    overturned_to: None,
                    overturn_reason: String::new(),
                    outcome: None,
                    ran_as: None,
                    cost: Some(cost),
                    point: Some(point),
                },
            },
            Event::DecisionMade {
                decision: Decision {
                    id: DecisionId(2),
                    issue: issue(),
                    by: AgentId::new("author-1"),
                    kind: DecisionKind::Choice,
                    question: "Which way does the clacks message go?".into(),
                    options: vec!["clacks".into(), "pigeon".into(), "Post Office".into()],
                    chosen: 1,
                    reason: "the towers are down".into(),
                    overturned_to: None,
                    overturn_reason: String::new(),
                    outcome: None,
                    ran_as: None,
                    cost: Some(Cost::Medium),
                    point: Some(Point::Merge),
                },
            },
            Event::DecisionOverturned {
                decision: DecisionId(2),
                to: 2,
                reason: "the Post Office delivers".into(),
                by: "person".into(),
            },
            old,
        ] {
            w.apply(&e);
        }
        w
    }

    #[test]
    fn each_decision_lists_its_cost_and_point_and_an_older_ruling_neither() {
        let mut w = decided();
        assert_eq!(
            listed(&w),
            [
                "  1 ankh#1: Does ankh#1 merge after 3 review rounds? [1=merge, 2=fix first] chose \
                 merge, by arbiter-1: it rings true; cost high, point merge",
                "  2 ankh#1: Which way does the clacks message go? [1=clacks, 2=pigeon, 3=Post \
                 Office] chose pigeon, by author-1: the towers are down; cost medium, point merge; \
                 overturned to option 3 (Post Office): the Post Office delivers",
                "  3 ankh#1: Does ankh#1 merge? [1=merge, 2=fix first] chose fix first, by \
                 arbiter-1: the bell is cracked",
            ]
        );
        let stage = |w: &mut World, s| w.issues.get_mut(&issue()).expect("synced").stage = s;
        stage(&mut w, Stage::Merging);
        assert!(listed(&w)[0].ends_with("; cost high, point merge"));
        stage(&mut w, Stage::Done);
        assert!(listed(&w).is_empty(), "{:?}", listed(&w));
    }
}

#[cfg(test)]
mod person_stops {
    use super::*;
    use crate::event::Event;
    use crate::ids::{AgentId, GroupId, IssueId, MachineId};
    use crate::model::Role;

    fn started(agent: &str, role: Role) -> Event {
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(agent),
            group: GroupId::new("watch"),
            role,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        }
    }

    /// ankh#1 refining, its refiner working and an author idle, with the
    /// refiner stopped by a person at `at`.
    fn stopped(at: u64) -> World {
        let mut w = World::default();
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "1"),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        w.issues
            .get_mut(&IssueId::new("ankh", "1"))
            .expect("synced")
            .stage = Stage::Refining;
        w.apply(&started("refiner-1", Role::Refiner));
        w.apply(&started("author-1", Role::Author));
        w.apply(&Event::AgentChanged {
            agent: AgentId::new("refiner-1"),
            state: AgentState::Working {
                doing: "reading the clock".into(),
            },
            lost: false,
        });
        w.apply_at(
            at,
            &Event::AgentStoppedByPerson {
                agent: AgentId::new("refiner-1"),
            },
        );
        w
    }

    #[test]
    fn text_status_shows_the_agent_stopped_by_a_person_whatever_its_state_and_its_issue_stopped() {
        let at = 1_795_784_700_000;
        let w = stopped(at);
        let status = text(&w, &BTreeMap::new());
        assert!(
            status.contains(
                "refiner-1 on ankh#1: working: reading the clock (on morpork); stopped by a \
                 person at 2026-11-27 13:05 UTC"
            ),
            "{status}"
        );
        assert!(
            status.contains("author-1 on ankh#1: idle (on morpork)\n"),
            "{status}"
        );
        assert!(
            status.contains(
                "ankh#1  plan, round 1  Mend the clock; stopped by a person (refiner-1) since \
                 2026-11-27 13:05 UTC: no agent starts on it until temet-work start ankh#1"
            ),
            "{status}"
        );
        let shown = issue(
            &w,
            &IssueId::new("ankh", "1"),
            &Err("not read in this test".into()),
        )
        .expect("an issue");
        assert!(
            shown.contains("Stopped: stopped by a person (refiner-1) since 2026-11-27 13:05 UTC"),
            "{shown}"
        );
        assert!(
            shown.contains("refiner-1 (refiner): working: reading the clock; stopped by a person"),
            "{shown}"
        );

        let mut w = w;
        w.apply(&Event::IssueStartedByPerson {
            issue: IssueId::new("ankh", "1"),
        });
        let status = text(&w, &BTreeMap::new());
        assert!(
            status.contains("ankh#1  plan, round 1  Mend the clock\n"),
            "{status}"
        );
        assert!(status.contains("; stopped by a person at "), "{status}");
    }
}

#[cfg(test)]
pub(crate) mod stages {
    use super::*;
    use crate::event::Event;
    use crate::ids::{FolderId, IssueId, MachineId, MilestoneId, ProjectId};
    use crate::model::{AgentSpec, FolderKind, Role, Step};
    use crate::settings::{Choice, Scope, Value};

    fn rota(key: &str) -> IssueId {
        IssueId::new("rota", key)
    }

    fn agent(id: &str, runtime: &str, model: &str, effort: &str) -> AgentSpec {
        AgentSpec {
            id: id.into(),
            runtime: runtime.into(),
            model: model.into(),
            effort: Some(effort.into()),
            escalate_to: None,
        }
    }

    /// Group `id` over rota's milestone Next, doing `does` with `agents`.
    fn group(id: &str, does: &[Step], agents: &[(Role, AgentSpec)]) -> Event {
        Event::GroupCreated {
            group: GroupId::new(id),
            name: format!("The {id}"),
            projects: vec![ProjectId::new("rota")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Next")],
            refining_at_once: 2,
            model: None,
            queue_low: Some(5),
            investigate_every: None,
            does: Some(does.to_vec()),
            agents: agents.iter().cloned().collect(),
        }
    }

    fn sync(key: &str, milestone: Option<&str>) -> Event {
        Event::IssueSynced {
            labels: None,
            issue: rota(key),
            title: format!("Light lamp {key}"),
            milestone: milestone.map(MilestoneId::new),
            depends_on: vec![],
            order: key.parse().unwrap_or_default(),
            from_outside: false,
            closed: false,
        }
    }

    /// rota, with groups that plan, author and research its Next issues but none
    /// that reviews, so rota#12 waits for a reviewer, and issues in Later,
    /// Someday and no milestone, which no group takes.
    pub(crate) fn split() -> World {
        let deep = agent("deep", "alpha", "opus", "high");
        let coder = agent("coder", "beta", "gpt-x", "medium");
        let mut events = vec![
            Event::ProjectAdded {
                project: ProjectId::new("rota"),
                tracker: "fake".into(),
                name: "ankh-morpork/rota".into(),
                code_host: None,
                repo: None,
            },
            group("planning", &[Step::Refine], &[(Role::Refiner, deep)]),
            group("makers", &[Step::Author], &[(Role::Author, coder)]),
            group("research", &[Step::Investigate], &[]),
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("rota"),
                machine: MachineId::new("morpork"),
                path: "/srv/rota/f1".into(),
                kind: FolderKind::Clone,
            },
            sync("12", Some("Next")),
            Event::PlanWritten {
                issue: rota("12"),
                plan: Default::default(),
            },
            Event::PullRequestReady {
                issue: rota("12"),
                pull: Some("7".into()),
                pulls: Default::default(),
                replies: Vec::new(),
                tests: None,
            },
            sync("30", Some("Next")),
            sync("40", None),
            sync("50", Some("Someday")),
            sync("51", Some("Someday")),
        ];
        events.extend(["20", "21", "22", "23"].map(|k| sync(k, Some("Later"))));
        World::replay(&events).0
    }

    #[test]
    fn the_status_lists_stages_and_what_waits_and_the_issue_says_why_and_names_each_roles_agent() {
        {
            let w = split();
            assert_eq!(w.issues[&rota("12")].stage, Stage::InReview { round: 1 });
            assert_eq!(w.issues[&rota("30")].stage, Stage::Refining);
            let all = text(&w, &BTreeMap::new());
            assert!(
                all.contains(
                    "Groups\n  \
                 makers (The makers): rota; Next; does author\n  \
                 planning (The planning): rota; Next; does refine; refines 2 at a time\n  \
                 research (The research): rota; Next; does investigate; 2 in its queue, \
                 investigates below 5\n"
                ),
                "{all}"
            );
            assert!(
                all.contains(
                    "Waiting\n  \
                 rota#12 waits: no group reviews rota's Next issues\n  \
                 rota#20, rota#21 and 2 more wait: no group refines rota's Later issues\n  \
                 rota#50 and rota#51 wait: no group refines rota's Someday issues\n  \
                 rota#40 waits: no group refines rota's issues with no milestone\n\
                 Agents\n"
                ),
                "{all}"
            );
            assert!(!all.contains("rota#30 wait"), "{all}");
        }
        {
            let mut w = split();
            let unread = Err("not read here".into());
            let shown = issue(&w, &rota("12"), &unread).expect("known");
            assert!(
                shown.starts_with(
                    "rota#12  Light lamp 12\n\
                 Version: 3\n\
                 Stage: review, round 1\n\
                 Waits: no group reviews rota's Next issues\n"
                ),
                "{shown}"
            );
            let roles = "Roles:\n  \
                     refiner: deep of group planning: alpha, opus, effort high\n  \
                     author: coder of group makers: beta, gpt-x, effort medium\n  \
                     reviewer: no group reviews rota's Next issues\n  \
                     arbiter: no group arbitrates rota's Next issues\n";
            assert!(shown.contains(roles), "{shown}");
            w.apply(&Event::SettingSet {
                scope: Scope::Task(rota("12")),
                role: Some(Role::Author),
                key: "model.beta".into(),
                value: Value::Text("gpt-y".into()),
                by: "person".into(),
            });
            let shown = issue(&w, &rota("12"), &unread).expect("known");
            assert!(
                shown.contains(
                    "  author: coder of group makers: beta, gpt-y for this issue, effort medium\n"
                ),
                "{shown}"
            );
            let shown = issue(&w, &rota("30"), &unread).expect("known");
            assert!(!shown.contains("Waits:"), "{shown}");
            let mut old = World::replay(&[
                Event::ProjectAdded {
                    project: ProjectId::new("rota"),
                    tracker: "fake".into(),
                    name: "ankh-morpork/rota".into(),
                    code_host: None,
                    repo: None,
                },
                Event::GroupCreated {
                    group: GroupId::new("watch"),
                    name: "Night watch".into(),
                    projects: vec![ProjectId::new("rota")],
                    areas: Vec::new(),
                    milestones: Vec::new(),
                    refining_at_once: 1,
                    model: None,
                    queue_low: None,
                    investigate_every: None,
                    does: None,
                    agents: Default::default(),
                },
                sync("12", Some("Next")),
            ])
            .0;
            old.catalog.insert(
                "runtime".into(),
                Choice {
                    key: "runtime".into(),
                    allowed: vec!["alpha".into()],
                    default: Some("alpha".into()),
                    takes: Default::default(),
                    accounts: Vec::new(),
                    resumes: Vec::new(),
                },
            );
            let shown = issue(&old, &rota("12"), &unread).expect("known");
            assert!(
            shown.contains(
                "  refiner: group watch names no agent: alpha, the build's default, its runtime's \
                 default model\n"
            ),
            "{shown}"
        );
            let mut done = old;
            done.issues.get_mut(&rota("12")).expect("synced").stage = Stage::Done;
            let shown = issue(&done, &rota("12"), &unread).expect("known");
            assert!(!shown.contains("Roles:"), "{shown}");
        }
    }
}

#[cfg(test)]
mod used {
    use super::*;
    use crate::event::Event;
    use crate::ids::IssueId;

    fn shown(w: &World) -> String {
        let unread: Result<IssueText, String> = Err("not read here".into());
        issue(w, &IssueId::new("ankh", "1"), &unread).expect("known")
    }

    #[test]
    fn an_issue_lists_what_its_ended_agents_used_and_has_no_used_section_without_any() {
        {
            let (w, _) = World::replay(&crate::used::tests::sums());
            let text = shown(&w);
            let section = text.split("Used:\n").nth(1).expect("a Used section");
            let lines: Vec<&str> = section.lines().take(2).collect();
            assert_eq!(
                lines,
                [
                    "  author  vimes sonnet  2 agents  180000 tokens  $3.00",
                    "  reviewer  carrot gpt-5  1 agent  50000 tokens",
                ]
            );
        }
        {
            let mut events = crate::used::tests::sums();
            events.retain(|e| !matches!(e, Event::AgentUsed { .. }));
            let (w, _) = World::replay(&events);
            let text = shown(&w);
            assert!(!text.contains("Used:"), "{text}");
            assert!(text.contains("Agents:"), "{text}");
        }
    }
}

#[cfg(test)]
mod issue_threads {
    use super::*;

    #[test]
    fn history_links_sessions_and_bounds_readable_failure_reasons() {
        let issue = IssueId::new("watch", "12");
        let events = [
            crate::Event::SessionResumed {
                agent: crate::ids::AgentId::new("author-2"),
                from: crate::ids::AgentId::new("author-1"),
                session_id: "vimes-session".into(),
            },
            crate::Event::AgentNotStarted {
                agent: crate::ids::AgentId::new("reviewer-1"),
                why: "offline\n".repeat(200),
            },
            crate::Event::MessageNotHeard {
                issue: issue.clone(),
                message: 3,
                why: "no session on ankh".into(),
            },
        ];
        let text = timeline_page(
            &issue,
            &events
                .iter()
                .enumerate()
                .map(|(n, e)| (n as u64, e))
                .collect::<Vec<_>>(),
            Some(3),
        );
        assert!(text.contains("author-2 from author-1; session vimes-session"));
        assert!(text.contains("message 3: no session on ankh"));
        assert!(text.contains("--after 3"));
        assert!(text.len() < 1_000);
        for figures in [false, true] {
            let size = figures.then(|| {
                vec![crate::tests_changed::ChangeSize {
                    repo: issue.project.clone(),
                    added: 27,
                    removed: 4,
                    files: 3,
                }]
            });
            let opened = figures.then(|| vec!["watch:src/rota.rs".to_string()]);
            let took_ms = figures.then_some(72_000);
            let event = crate::Event::ReviewFinished {
                issue: issue.clone(),
                round: 1,
                verdict: crate::Verdict::Approve,
                failed: None,
                open: None,
                size: size.clone(),
                opened: opened.clone(),
                took_ms,
            };
            let text = timeline_page(&issue, &[(1, &event)], None);
            let facts = if figures {
                "Change: watch: +27 -4 lines in 3 files; files opened: 1 (watch:src/rota.rs); took: 1m12s"
            } else {
                "Change: unread; files opened: unread; took: unread"
            };
            assert!(text.contains(facts), "{text}");
            let mut w = World::default();
            w.apply(&crate::Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: "Night shift".into(),
                milestone: None,
                depends_on: Vec::new(),
                order: 0,
                from_outside: false,
                closed: false,
            });
            let i = w.issues.get_mut(&issue).expect("issue");
            i.reviews.push(crate::model::Review {
                round: 1,
                reviewer: None,
                approve: true,
                points: Vec::new(),
                replies: Vec::new(),
                states: Vec::new(),
                outcome: None,
                ran_as: None,
                tests: None,
                heads: Default::default(),
                size,
                opened,
                took_ms,
            });
            assert!(round_blocks(i, None).concat().contains(facts));
        }
        assert_eq!(
            text.lines()
                .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()))
                .count(),
            3
        );
    }
}
