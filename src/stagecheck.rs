//! The part that checks an offering's change against its project's workflow stages: it reads
//! the stages' texts, applies the change and reports the conflicts the change adds
//! ([`temet_work_core::stagecheck`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use temet_work_core::host::Outcome;
use temet_work_core::ids::OfferingId;
use temet_work_core::stagecheck::{Finding, check};
use temet_work_core::stagetext::apply;
use temet_work_core::work::{Note, Work};
use temet_work_core::{Effect, Event, Part, World};

use crate::briefs::StageSource;

/// The stage check part: it carries out [`Effect::CheckStages`] one read each.
pub struct StageChecks {
    source: Arc<dyn StageSource>,
}

impl StageChecks {
    /// The part over `source`.
    pub fn new(source: Arc<dyn StageSource>) -> Self {
        Self { source }
    }
}

struct Checked {
    id: OfferingId,
    findings: Vec<String>,
    unread: Vec<String>,
}

fn added(base: &[Finding], changed: Vec<Finding>) -> Vec<String> {
    let before: BTreeSet<String> = base.iter().map(Finding::key).collect();
    changed
        .into_iter()
        .filter(|f| !before.contains(&f.key()))
        .map(|f| f.why)
        .collect()
}

impl Part for StageChecks {
    fn id(&self) -> &'static str {
        "stage-checks"
    }

    fn takes_stage_checks(&self) -> bool {
        true
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        let Effect::CheckStages {
            offering,
            project,
            stage,
            pieces,
        } = effect
        else {
            return Outcome::NotMine;
        };
        let (id, stage, pieces) = (*offering, stage.clone(), pieces.clone());
        let unread = |why: String| Outcome::Done {
            events: vec![Event::OfferingChecked {
                id,
                findings: Vec::new(),
                unread: vec![why],
                at_ms: now_ms,
            }],
            effects: Vec::new(),
        };
        let plan = match temet_work_core::stagetext::stage_plan(world, project, None) {
            Ok(p) => p,
            Err(why) => return unread(format!("every stage: {why}")),
        };
        let source = self.source.clone();
        let lost = move |why: String| Checked {
            id,
            findings: Vec::new(),
            unread: vec![format!("every stage: {why}")],
        };
        Outcome::later(Work::blocking_or(
            move || {
                let Some(folder) = plan.folder.clone() else {
                    return lost("the project has no checkout on this machine".into());
                };
                let files = match source.files(&folder) {
                    Ok(f) => f,
                    Err(why) => return lost(format!("instruction files: {why}")),
                };
                let parts = temet_work_core::stagetext::Parts {
                    stages: plan.build(&files),
                    repo: plan.repo.clone(),
                    folder: plan.folder.clone(),
                    issue: plan.issue.clone(),
                };
                let (base, unread) = crate::briefs::with_built(parts, source.as_ref());
                let mut changed = base.clone();
                apply(&mut changed, &stage, &pieces);
                Checked {
                    id,
                    findings: added(&check(&base), check(&changed)),
                    unread,
                }
            },
            move |why| Checked {
                id,
                findings: Vec::new(),
                unread: vec![format!("every stage: {why}")],
            },
        ))
    }

    fn settled(&mut self, note: Note, _world: &World, now_ms: u64) -> Outcome {
        let Ok(c) = note.downcast::<Checked>() else {
            return Outcome::done();
        };
        Outcome::Done {
            events: vec![Event::OfferingChecked {
                id: c.id,
                findings: c.findings.clone(),
                unread: c.unread.clone(),
                at_ms: now_ms,
            }],
            effects: Vec::new(),
        }
    }
}
