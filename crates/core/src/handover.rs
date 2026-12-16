//! What an author that takes another's place is told the old one pushed and
//! posted: read from the code host once per replacement, kept as an event, and
//! printed in the new author's first prompt.

pub use temet_work_model::handover::{
    COMMENT_CHARS, Handover, HandoverAsk, HandoverComment, HandoverCommit, MOST_COMMENTS,
    MOST_COMMITS, RepoHandover, cut, not_read, text, unrecorded,
};

use crate::ids::{AgentId, ProjectId};

impl crate::world::World {
    /// The author last started on `issue` when it ended with the issue waiting
    /// on it, or was stopped after its reminders, and no author runs now: the
    /// one the next author takes the place of.
    pub fn replaced_author(&self, issue: &crate::ids::IssueId) -> Option<&crate::model::Agent> {
        use crate::model::{AgentState, Role};
        if self.running(issue, Role::Author).is_some() {
            return None;
        }
        let last = self
            .agents
            .values()
            .filter(|a| {
                a.role == Role::Author
                    && a.issue.as_ref() == Some(issue)
                    && !a.not_started
                    && !self.before_move(a)
            })
            .max_by_key(|a| a.started)?;
        (last.state == AgentState::Ended
            && !last.unassigned
            && !self.person_stops.contains_key(&last.id)
            && (last.ended_waited_on || last.lost_waited_on || last.stopped_idle))
            .then_some(last)
    }

    /// The pull requests of `issue` to read for the author replaced, with where
    /// each was when it started; none when no pull request is on record.
    fn handover_asks(
        &self,
        issue: &crate::model::Issue,
        from: &crate::model::Agent,
    ) -> Vec<HandoverAsk> {
        issue
            .pulls
            .iter()
            .filter(|(project, _)| !issue.merged.contains(*project))
            .map(|(project, number)| HandoverAsk {
                project: project.clone(),
                number: number.clone(),
                then: from.heads.get(project).cloned(),
            })
            .collect()
    }

    /// The read of what the author replaced left, when `issue`'s next author
    /// takes one's place, the issue has a pull request on record and no read of
    /// it was reported yet.
    fn read_handover(&self, issue: &crate::ids::IssueId) -> Option<crate::effect::Effect> {
        let from = self.replaced_author(issue)?;
        if self.handovers.contains_key(&from.id) {
            return None;
        }
        let asks = self.handover_asks(self.issues.get(issue)?, from);
        (!asks.is_empty()).then(|| crate::effect::Effect::ReadHandover {
            issue: issue.clone(),
            from: from.id.clone(),
            since_ms: self.activity.started_ms(&from.id).unwrap_or(0),
            asks,
        })
    }

    /// `effects` with each start of an author that takes another's place,
    /// whose read is not in yet, as the read: the start follows its report.
    pub(crate) fn handing_over(
        &self,
        effects: Vec<crate::effect::Effect>,
    ) -> Vec<crate::effect::Effect> {
        use crate::effect::Effect;
        use crate::model::Role;
        let mut out: Vec<Effect> = Vec::new();
        for e in effects {
            let read = match &e {
                Effect::StartAgent {
                    role: Role::Author,
                    issue,
                    ..
                } => self.read_handover(issue),
                _ => None,
            };
            let e = read.unwrap_or(e);
            if !(matches!(e, Effect::ReadHandover { .. }) && out.contains(&e)) {
                out.push(e);
            }
        }
        out
    }

    /// What the first prompt of the author that takes another's place on
    /// `issue` says that one pushed and posted; none when it replaces none.
    pub fn handover_text(&self, issue: &crate::ids::IssueId) -> Option<String> {
        let from = self.replaced_author(issue)?;
        let i = self.issues.get(issue)?;
        if let Some(h) = self.handovers.get(&from.id) {
            let repo_of = |p: &ProjectId| {
                self.projects
                    .get(p)
                    .map_or_else(|| p.to_string(), |p| p.repo.clone())
            };
            return Some(text(&from.id, h, &repo_of));
        }
        if self.handover_asks(i, from).is_empty() {
            let folders: Vec<String> = i
                .folder
                .iter()
                .chain(&i.other_folders)
                .filter_map(|f| self.folders.get(f))
                .map(|f| f.path.clone())
                .collect();
            return Some(unrecorded(&from.id, &folders));
        }
        Some(not_read(&from.id))
    }

    /// Keeps what a read of a replaced author's pull requests found.
    pub(crate) fn keep_handover(
        &mut self,
        from: &AgentId,
        repos: &[RepoHandover],
        unread: &Option<String>,
    ) {
        if self.agents.contains_key(from) {
            self.handovers
                .entry(from.clone())
                .or_insert_with(|| Handover {
                    repos: repos.to_vec(),
                    unread: unread.clone(),
                });
        }
    }
}

/// Answers the read of what a replaced author left, with nothing pushed or
/// posted, when `w` asks for one.
#[cfg(test)]
pub(crate) fn answer_empty(w: &mut crate::world::World) {
    let asked = w
        .missing()
        .start
        .into_iter()
        .find(|e| matches!(e, crate::effect::Effect::ReadHandover { .. }));
    if let Some(crate::effect::Effect::ReadHandover { issue, from, .. }) = asked {
        w.apply(&crate::event::Event::HandoverRead {
            issue,
            from,
            repos: Vec::new(),
            unread: None,
        });
    }
}
