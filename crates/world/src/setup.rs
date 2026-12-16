//! What a step or an agent starts with, kept on its record: the base commit of
//! its work, the issue's text, the brief or launch text and the corpus manifest,
//! the texts kept whole under their key ([`crate::records::text_key`]).

use crate::ids::IssueId;
use crate::world::World;

impl World {
    /// The project an agent's or a step's texts are kept under, and its issue.
    pub fn subject_issue(&self, subject: &crate::corpus::Subject) -> Option<IssueId> {
        match subject {
            crate::corpus::Subject::Step { issue, .. } => Some(issue.clone()),
            crate::corpus::Subject::Agent { agent } => self.agents.get(agent)?.issue.clone(),
        }
    }

    /// Keeps a manifest half on its subject, and marks the texts it names as
    /// kept under the subject's project. A subject the world does not know
    /// keeps nothing.
    pub(crate) fn keep_corpus(
        &mut self,
        subject: &crate::corpus::Subject,
        side: crate::corpus::Side,
        half: &crate::corpus::Half,
    ) {
        let Some(issue) = self.subject_issue(subject) else {
            return;
        };
        let corpus = match subject {
            crate::corpus::Subject::Step { issue, step } => self
                .steps
                .get_mut(&(issue.clone(), *step))
                .map(|s| s.corpus.get_or_insert_default()),
            crate::corpus::Subject::Agent { agent } => self
                .agents
                .get_mut(agent)
                .map(|a| a.corpus.get_or_insert_default()),
        };
        let Some(corpus) = corpus else {
            return;
        };
        corpus.set(side, half.clone());
        for file in half.files.iter().filter(|f| f.kept) {
            self.keep_text_mark(&issue.project, &file.key(), 1, 0);
        }
    }

    /// Marks the texts a start names as kept: the brief and the issue's text.
    pub(crate) fn keep_start_texts(
        &mut self,
        issue: &IssueId,
        keys: impl IntoIterator<Item = String>,
    ) {
        for key in keys {
            self.keep_text_mark(&issue.project, &key, 1, 0);
        }
    }
}
