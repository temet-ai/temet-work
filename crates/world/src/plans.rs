use crate::{Effect, World, ids::IssueId, model::Stage};
pub use temet_work_model::plans::{Delta, Entries, Entry, Index, Publication, Published};

impl World {
    pub fn plan_delta(&self, id: &IssueId) -> Delta {
        let Some(i) = self.issues.get(id) else {
            return Delta::default();
        };
        let p = &i.publication;
        if p.comparing {
            return Delta::default();
        }
        let mut wanted = Entries::new();
        if i.stage != Stage::Done
            && let Some(plan) = &i.plan
        {
            wanted.extend(plan.labels.iter().cloned().map(Entry::Label));
            wanted.extend(plan.depends_on.iter().cloned().map(Entry::Blocker));
            wanted.extend(self.plans.peers(id).into_iter().map(Entry::Related));
        }
        Delta {
            add: wanted
                .difference(&p.present)
                .filter(|e| !p.deleted.contains(e))
                .cloned()
                .collect(),
            remove: p
                .owned
                .difference(&wanted)
                .filter(|e| {
                    matches!(e, Entry::Related(_))
                        || (i.stage != Stage::Done && matches!(e, Entry::Blocker(_)))
                })
                .cloned()
                .collect(),
        }
    }

    pub(crate) fn plan_changed(&mut self, id: &IssueId, out: &mut Vec<Effect>) {
        let Some(i) = self.issues.get(id) else { return };
        let old = self.plans.peers(id);
        self.plans.replace(i);
        let new = self.plans.peers(id);
        for other in old.symmetric_difference(&new).chain([id]) {
            self.queue_plan(other, out);
        }
    }

    pub(crate) fn queue_plan(&mut self, id: &IssueId, out: &mut Vec<Effect>) {
        if self.issues[id].publication.confirming.is_empty() {
            self.plans.verifying.remove(id);
        } else {
            self.plans.verifying.insert(id.clone());
        }
        if self.plan_delta(id).is_empty() {
            self.plans.dirty.remove(id);
            if let Some(issue) = self.issues.get_mut(id)
                && issue.publication.confirming.is_empty()
            {
                issue.publication.problem = None;
                issue.publication.failures = 0;
                issue.publication.retry_ms = None;
            }
        } else {
            self.plans.dirty.insert(id.clone());
            if !self.issues[id].publication.comparing {
                out.push(Effect::PublishPlan { issue: id.clone() });
            }
        }
    }

    pub(crate) fn rebuild_plans(&mut self) {
        for issue in self.issues.values() {
            self.plans.replace(issue);
            if !issue.publication.confirming.is_empty() {
                self.plans.verifying.insert(issue.id.clone());
            }
        }
        self.plans.dirty = self
            .issues
            .keys()
            .filter(|id| !self.plan_delta(id).is_empty())
            .cloned()
            .collect();
    }

    pub(crate) fn finish_comparison(
        &mut self,
        issue: &IssueId,
        out: &mut Vec<Effect>,
        def: &crate::flow::Flow,
    ) {
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        i.publication.comparing = false;
        i.publication.previous.clear();
        if let Some(flow) = &i.flow {
            let stage = flow.stage.clone();
            self.advance_stage(issue, &stage, out, def);
        }
    }
}
