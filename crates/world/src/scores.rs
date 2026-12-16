//! Scores of issues and of the steps that worked on them, read from what people
//! decided: merges, overturns, moves, re-runs, corrections and reverts. They are
//! a fold over the timed log ([`Scorer::apply`]) through a private [`World`].

pub use temet_work_model::scores::{By, IssueScore, Judged, Kind, StepKey, StepScore};

use crate::ids::{IssueId, ProjectId};
use crate::model::{IssueStep, Note, StepKind, StepResult};
use crate::world::World;
use std::collections::{BTreeMap, BTreeSet};

/// Each step's result note, by issue and step: its note, or the newest
/// note that replaces it.
pub fn texts(world: &World) -> BTreeMap<(IssueId, u32), &Note> {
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
pub fn verdict_stages(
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

pub struct Read<'a> {
    pub s: &'a IssueStep,
    pub kind: Kind,
    pub verdict: Option<bool>,
    pub ruling: Option<bool>,
}
pub fn read_steps<'a>(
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

pub fn completed_work(read: &[Read<'_>]) -> BTreeSet<(u64, u32)> {
    read.iter()
        .filter(|r| r.kind == Kind::Work && matches!(r.s.result, Some(StepResult::Note(_))))
        .filter_map(|r| Some((r.s.ended_ms?, r.s.step)))
        .collect()
}

pub fn judged_by(work: &BTreeSet<(u64, u32)>, r: &Read<'_>) -> Option<u32> {
    work.range(..=(r.s.started_ms, u32::MAX))
        .next_back()
        .map(|&(_, step)| step)
}

/// Completed client review rounds, counting seats judging the same step once.
pub fn client_rounds(world: &World) -> BTreeMap<IssueId, BTreeMap<String, u64>> {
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
