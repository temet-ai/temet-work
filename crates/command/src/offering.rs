//! The analyst and the changes it offers: when an analysis starts, what an offering may
//! name, the gates every offering goes through by one function (`crate::offering::offering_events`),
//! and what an analyst may not read (`docs/commands.md`, `docs/objects.md`).

pub use temet_work_model::offering::{
    Analyses, Analysis, AnalysisEnd, CHECK_TRIES, CaseResult, Change, CheckRun, Fall, Gate,
    InstructionRules, LESSON_KINDS, NO_COST_MS, NewLesson, Offer, Offering, OfferingState,
    OfferingStep, Overturned, ReplayChange, ReplayReport, ReplayRun, SCORER_PATHS, TRENDS_RETRY_MS,
    Trigger, WORKING_TRIES, is_hidden, issue_score, judge, piece_text_refused, replay_event,
};

use std::collections::BTreeSet;

use crate::cases::Side;
use crate::corpus::Rule;
use crate::event::Event;
use crate::experiment;
use crate::ids::{AgentId, IssueId, OfferingId, ProjectId};
use crate::model::Role;
use crate::trend::stage_of;
use crate::variants::{Do, Piece, Place};
use crate::world::World;

/// Whether a change of `stage` is in flight: one change at a time per
/// stage.
pub fn stage_in_flight(world: &World, stage: &str) -> bool {
    world
        .offerings
        .values()
        .any(|o| o.stage == stage && o.in_flight())
}

/// Whether `role` is varied by an offering in flight or a running
/// experiment.
pub fn role_in_flight(world: &World, role: Role) -> bool {
    world
        .offerings
        .values()
        .any(|o| o.role == role && o.in_flight())
        || world.experiments.values().any(|e| {
            e.state == experiment::State::Running
                && match &e.variant {
                    experiment::Variant::Brief { role: r, .. }
                    | experiment::Variant::Corpus { role: r, .. }
                    | experiment::Variant::Agent { role: r, .. } => *r == role,
                    experiment::Variant::Stages { .. } => false,
                }
        })
}

/// The analyst agent `by` names, when it is one.
pub fn analyst_agent<'w>(
    world: &'w World,
    by: Option<&AgentId>,
) -> Option<&'w crate::model::Agent> {
    world
        .agents
        .get(by?)
        .filter(|a| a.role == Role::Analyst && a.issue.is_none())
}

/// The running analysis `by` is the analyst of, for `step`, or why not.
pub(crate) fn analyst<'w>(
    world: &'w World,
    by: Option<&AgentId>,
    step: &str,
) -> Result<&'w Analysis, String> {
    let Some(by) = by else {
        return Err(format!("{step} is the analyst's; a person does not run it"));
    };
    let Some(agent) = analyst_agent(world, Some(by)) else {
        return Err(format!("{step} is the analyst's, and {by} is no analyst"));
    };
    match world.analysing(&agent.group) {
        Some(a) if a.agent == *by && !a.done => Ok(a),
        _ => Err(format!("{by} runs no analysis now, so it cannot {step}")),
    }
}

/// Whether the issue is a holdout case's.
pub fn holdout_issue(world: &World, issue: &IssueId) -> bool {
    world
        .cases
        .get(&(issue.project.clone(), issue.key.clone()))
        .is_some_and(|c| c.side == Side::Holdout)
}

/// The paths an analyst may not read in `project` and no offering may name:
/// the scorers ([`SCORER_PATHS`]) and every case's hidden tests.
pub fn hidden_paths(world: &World, project: &ProjectId) -> Vec<String> {
    let mut out: BTreeSet<String> = SCORER_PATHS.iter().map(|s| (*s).to_string()).collect();
    for c in world.cases_of(project) {
        out.extend(c.tests.iter().cloned());
    }
    out.into_iter().collect()
}

/// Whether an analyst may read the text kept under `key` in `project`: a
/// key a step or agent of an issue outside the holdout names.
pub fn text_for_analyst(world: &World, project: &ProjectId, key: &str) -> bool {
    let holdout = world.holdout_issues();
    let corpus_keys = |c: &crate::corpus::Corpus| {
        [c.config.as_ref(), c.work.as_ref()]
            .into_iter()
            .flatten()
            .flat_map(|h| h.files.iter().map(crate::corpus::CorpusFile::key))
            .collect::<Vec<String>>()
    };
    let in_step = world.steps.values().any(|s| {
        s.issue.project == *project
            && !holdout.contains(&s.issue)
            && (s.brief.as_deref() == Some(key)
                || s.corpus
                    .as_ref()
                    .is_some_and(|c| corpus_keys(c).iter().any(|k| k == key)))
    });
    in_step
        || world.agents.values().any(|a| {
            a.issue
                .as_ref()
                .is_some_and(|i| i.project == *project && !holdout.contains(i))
                && a.corpus
                    .as_ref()
                    .is_some_and(|c| corpus_keys(c).iter().any(|k| k == key))
        })
}

/// Why an analyst may not send `command`, if it may not: a read of a holdout issue,
/// case or list, a build of cases, a `show` or `change` of a hidden path, or a text
/// no step outside the holdout names. Every other sender may.
pub fn hidden_from(
    world: &World,
    by: Option<&AgentId>,
    command: &crate::Command,
) -> Result<(), String> {
    use crate::Command as C;
    let Some(agent) = analyst_agent(world, by) else {
        return Ok(());
    };
    let refuse = |what: String| {
        Err(format!(
            "{} is the analyst, which may not read {what}: the holdout, the hidden tests and \
                 the scorers are kept from it",
            agent.id
        ))
    };
    match command {
        C::Version {
            target:
                crate::version::Target::Issue { issue } | crate::version::Target::Workflow { issue },
        }
        | C::Functions { issue }
        | C::Issue { issue, .. }
        | C::Settings {
            target: crate::settings::Target::Issue(issue),
            json: true,
            ..
        }
        | C::NotesAsRead { issue, .. }
        | C::Notes {
            issue: Some(issue), ..
        }
        | C::Decisions { issue, .. }
        | C::Timeline { issue, .. }
        | C::Runs { issue }
        | C::Change { issue, .. }
        | C::Ci { issue, .. }
        | C::Steps {
            issue: Some(issue), ..
        } if holdout_issue(world, issue) => refuse(format!("{issue}, a holdout case's issue")),
        C::Show { project, path, .. } if is_hidden(&hidden_paths(world, project), path) => {
            refuse(path.clone())
        }
        C::Text { project, key } if !text_for_analyst(world, project, key) => refuse(format!(
            "the text {key}, which no step outside the holdout names"
        )),
        C::Schedule {
            verb: crate::schedule::Verb::Report { .. },
            ..
        } => refuse("a schedule's log".into()),
        C::Cases { holdout: true, .. } => refuse("the holdout list".into()),
        C::Cases {
            project,
            case: Some(key),
            ..
        } if world
            .cases
            .get(&(project.clone(), key.clone()))
            .is_none_or(|c| c.side == Side::Holdout) =>
        {
            refuse(format!("case {key}, which is no working-set case"))
        }
        C::BuildCases { .. } => Err(format!(
            "cases build is a person's: {} is an agent, and no agent builds eval cases",
            agent.id
        )),
        _ => Ok(()),
    }
}

/// The paths a corpus record names for `stage`: every file of a step of
/// that stage, or of an agent of that stage's role, at `place`.
fn recorded_paths(world: &World, stage: &str, place: Place) -> BTreeSet<String> {
    let half = |c: &crate::corpus::Corpus| match place {
        Place::Config => c.config.clone(),
        Place::Work => c.work.clone(),
        Place::Brief => None,
    };
    let mut out = BTreeSet::new();
    for c in world
        .steps
        .values()
        .filter(|s| s.stage == stage)
        .filter_map(|s| s.corpus.as_ref())
        .chain(
            world
                .agents
                .values()
                .filter(|a| a.role.name() == stage)
                .filter_map(|a| a.corpus.as_ref()),
        )
    {
        if let Some(h) = half(c) {
            out.extend(h.files.iter().map(|f| f.path.clone()));
        }
    }
    out
}

/// Why a change of pieces for `project`'s `stage` on `runtime` is refused, if it is:
/// the variant's own checks, a hidden path, a path the runtime loads no instructions
/// from, a replace or withhold of a path no step loaded, or text a file may not hold.
fn pieces_refused(
    world: &World,
    id: OfferingId,
    project: &ProjectId,
    stage: &str,
    runtime: &str,
    pieces: &[Piece],
) -> Result<(), String> {
    if pieces.is_empty() {
        return Err("a change of pieces names at least one piece".into());
    }
    crate::variants::Variant {
        id: format!("offering-{}", id.0),
        pieces: pieces.to_vec(),
    }
    .check()?;
    let hidden = hidden_paths(world, project);
    let rules = world.instruction_rules.get(runtime);
    for p in pieces {
        if p.place == Place::Brief {
            continue;
        }
        if is_hidden(&hidden, &p.path) {
            return Err(format!(
                "{}: a scorer, a hidden test or a case's file may not be changed",
                p.path
            ));
        }
        let place_rules: &[Rule] = match (rules, p.place) {
            (Some(r), Place::Config) => &r.config,
            (Some(r), Place::Work) => &r.work,
            _ => &[],
        };
        if !p.path.ends_with(".md") || !crate::corpus::matches(place_rules, &p.path) {
            return Err(format!(
                "{}: {runtime} loads no instructions from that path at {}; a piece is an \
                     instruction file the runtime loads, never a hook, a setting or code",
                p.path,
                p.place.word()
            ));
        }
        if matches!(p.action, Do::Replace | Do::Withhold)
            && !recorded_paths(world, stage, p.place).contains(&p.path)
        {
            return Err(format!(
                "{}: no step of {stage} loaded it at {}, so it cannot be {}",
                p.path,
                p.place.word(),
                if p.action == Do::Replace {
                    "replaced"
                } else {
                    "withheld"
                }
            ));
        }
        if let Some(text) = &p.text
            && let Some(why) = piece_text_refused(&p.path, text, place_rules)
        {
            return Err(why);
        }
    }
    Ok(())
}

/// The number the next offering takes.
pub fn next_offering(world: &World) -> OfferingId {
    OfferingId(world.offerings.keys().next_back().map_or(1, |o| o.0 + 1))
}

/// The event an analyst's offer becomes, or why it is refused, logging nothing: from
/// its group's running analyst with no offering yet, naming a working-set case, for a
/// stage with no change in flight, with a change that holds up for its kind.
pub fn offer_offering(
    world: &World,
    by: Option<&AgentId>,
    offer: &Offer,
    now_ms: u64,
) -> Result<Event, String> {
    let analysis = self::analyst(world, by, "offer")?;
    if analysis.offering.is_some() {
        return Err("this analysis has offered its change already: an analysis offers one".into());
    }
    if offer.expects_fix.is_empty() && offer.expects_break.is_empty() {
        return Err(
                "an offering names the working-set cases it expects to fix or to break, at \
                 least one, in expects_fix or expects_break: a change that predicts nothing cannot be \
                 checked"
                    .into(),
            );
    }
    let group = world
        .groups
        .get(&analysis.group)
        .ok_or_else(|| format!("there is no group {}", analysis.group))?;
    if !world.group_repos(group).contains(&offer.project) {
        return Err(format!(
            "{} does not work {}, so it offers no change for it",
            group.id, offer.project
        ));
    }
    for case in offer.expects_fix.iter().chain(&offer.expects_break) {
        match world.cases.get(&(offer.project.clone(), case.clone())) {
            Some(c) if c.side == Side::Working && !c.is_canary() => {}
            _ => {
                return Err(format!(
                    "{case} is no working-set case of {}: an offering names only cases \
                         `temet-work cases {}` lists",
                    offer.project, offer.project
                ));
            }
        }
    }
    let stage = stage_of(&analysis.score_group).to_string();
    if offer.change.replayed()
        && (stage_in_flight(world, &stage) || role_in_flight(world, offer.role))
    {
        return Err(format!(
            "a change of {stage} ({}) is in flight already: one change at a time per stage",
            offer.role.name()
        ));
    }
    if offer.pattern.trim().is_empty() {
        return Err("an offering names the pattern it answers".into());
    }
    let id = next_offering(world);
    let analyst = world.agents.get(&analysis.agent);
    match &offer.change {
        Change::Pieces { pieces } => {
            let runtime = analysis
                .score_group
                .rsplit('|')
                .next()
                .and_then(|a| a.split('/').next())
                .unwrap_or_default()
                .to_string();
            pieces_refused(world, id, &offer.project, &stage, &runtime, pieces)?;
        }
        Change::Agent {
            runtime: None,
            model: None,
            effort: None,
        } => return Err("an agent change gives a runtime, a model or an effort".into()),
        Change::Agent { .. } => {}
        Change::Code { .. } | Change::Lesson { .. } => {}
    }
    if let Some(replayed) = offer.change.replay_change(id) {
        crate::replay::ReplayStage::parse(&stage).map_err(|why| {
            format!("{why}: a change of pieces or agent is replayed on its stage")
        })?;
        replayed.variant_file()?;
    }
    let change = match &offer.change {
        Change::Code { title, text } => {
            if title.trim().is_empty() {
                return Err("a code change needs a title".into());
            }
            let format = world.issue_format(&offer.project);
            format.check_title(title)?;
            Change::Code {
                title: title.trim().into(),
                text: format.issue_body(text, analyst.and_then(|a| a.session_id.as_deref()))?,
            }
        }
        Change::Lesson { lesson_kind, text } => {
            if !world.takes_lessons {
                return Err("no part sends lessons to the session store in this build".into());
            }
            if !LESSON_KINDS.contains(&lesson_kind.as_str()) {
                return Err(format!(
                    "the session store takes lessons of kind {}, not {lesson_kind}",
                    LESSON_KINDS.join(", ")
                ));
            }
            if text.trim().is_empty() {
                return Err("a lesson needs its text".into());
            }
            if world.checkout_path(&offer.project).is_none() {
                return Err(format!(
                    "{} has no checkout on this daemon's machine, which the session store files a lesson \
                         under",
                    offer.project
                ));
            }
            offer.change.clone()
        }
        other => other.clone(),
    };
    let scope = world.agent_scope(&analysis.group, None);
    Ok(Event::Offered {
        offering: Box::new(Offering {
            id,
            group: analysis.group.clone(),
            analyst: analysis.agent.clone(),
            project: offer.project.clone(),
            role: offer.role,
            stage,
            score_group: analysis.score_group.clone(),
            measure: world.main_score(&scope),
            pattern: offer.pattern.trim().to_string(),
            change,
            expects_fix: offer.expects_fix.clone(),
            expects_break: offer.expects_break.clone(),
            offered_ms: now_ms,
            state: OfferingState::Checking,
            replays: Vec::new(),
            working: None,
            working_cases: Vec::new(),
            holdout: None,
            steps: Vec::new(),
            experiment: None,
            filed: None,
            lesson: None,
            why: None,
        }),
    })
}

/// The event a person's overturn of offering `id` at `gate` becomes, or why it is
/// refused: only a person overturns, and only a gate a not-withdrawn offering has
/// been through.
pub fn overturn_offering(
    world: &World,
    by: Option<&AgentId>,
    id: OfferingId,
    gate: Gate,
    reason: &str,
    now_ms: u64,
) -> Result<Event, String> {
    if let Some(by) = by {
        return Err(format!(
            "offering overturn is a person's: {by} is an agent, and no agent overturns an \
                 offering"
        ));
    }
    let Some(o) = world.offerings.get(&id) else {
        return Err(format!("there is no offering {}", id.0));
    };
    if reason.trim().is_empty() {
        return Err("an overturn gives its reason".into());
    }
    if o.state == OfferingState::Withdrawn {
        return Err(format!("offering {} is withdrawn already", id.0));
    }
    match gate {
        Gate::Offer => {}
        Gate::Working | Gate::Holdout => {
            if o.last_step(gate).is_none() {
                return Err(format!(
                    "offering {} has not been judged at {}",
                    id.0,
                    gate.word()
                ));
            }
            if matches!(
                o.state,
                OfferingState::Live | OfferingState::Kept | OfferingState::Reverted
            ) {
                return Err(format!(
                    "offering {} is live or settled: overturn its experiment's decision with \
                         temet-work overturn",
                    id.0
                ));
            }
        }
        Gate::Live => {
            return Err(format!(
                "a live offering's outcome is its experiment's decision: overturn it with \
                     temet-work overturn{}",
                o.experiment
                    .map(|e| format!(" (experiment {})", e.0))
                    .unwrap_or_default()
            ));
        }
        Gate::Checks | Gate::Outcome => {
            return Err(format!(
                "the {} gate is not overturned; withdraw the offering with gate offer",
                gate.word()
            ));
        }
    }
    Ok(Event::OfferingOverturned {
        id,
        gate,
        reason: reason.trim().to_string(),
        by: crate::command::PERSON.to_string(),
        at_ms: now_ms,
    })
}

#[cfg(test)]
#[path = "offering_tests.rs"]
mod tests;
