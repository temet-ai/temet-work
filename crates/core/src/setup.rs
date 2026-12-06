//! What a step or an agent starts with, kept on its record (temet-work#385):
//! the base commit of its work, the issue's text at the start, the stage brief
//! or launch text, and the corpus manifest ([`crate::corpus`]). The daemon
//! fills them at the start; a client sends only what it knows.
//!
//! The texts (the brief, the issue's text, each instruction file) are kept
//! whole in `texts` under the issue's project and their SHA-256 key
//! ([`crate::records::text_key`]), with no event of their own: a key names its
//! one possible content, so every daemon that writes it writes the same row,
//! and a daemon that holds only the issue's claim still puts it. The text goes
//! in the batch before the start that marks it kept.

use crate::effect::Effect;
use crate::event::Event;
use crate::host::Outcome;
use crate::ids::{FolderId, IssueId, ProjectId};
use crate::objects::{Object, ObjectKey};
use crate::records::{self, Text};
use crate::world::World;

impl World {
    /// The commit the work of `issue` starts from, as the daemon knows it, the
    /// first of:
    /// 1. the head of the issue's pull request in the folder's project, or in
    ///    the issue's first repository when there is no folder: a fix round, a
    ///    review or a ruling goes on from the pull request;
    /// 2. the commit the folder's HEAD was at when it was prepared for `issue`:
    ///    an author's first round;
    /// 3. the head of the default branch the code host's read last gave for
    ///    that project: what TemeT's steps, whose worktrees the daemon never
    ///    sees, and the readers start from, and a hand-made clone, which is
    ///    never prepared.
    pub fn base_of(&self, issue: &IssueId, folder: Option<&FolderId>) -> Option<String> {
        let folder = folder.and_then(|f| self.folders.get(f));
        let project = folder.map_or(&issue.project, |f| &f.project);
        let heads = &self.issues.get(issue)?.heads;
        let head = match folder {
            Some(_) => heads.get(project),
            None => heads.get(&issue.project).or_else(|| heads.values().next()),
        };
        head.cloned()
            .or_else(|| {
                folder
                    .filter(|f| f.prepared.as_ref() == Some(issue))
                    .and_then(|f| f.prepared_commit.clone())
            })
            .or_else(|| self.project_files.get(project).map(|f| f.commit.clone()))
    }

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

impl crate::Host {
    /// Holds each of `texts`, by key, for the next batch to put under
    /// `project` at version 1, unless the world marks it kept already. It
    /// runs before the start that marks them.
    pub(crate) fn put_texts(
        &mut self,
        project: &ProjectId,
        texts: Vec<(String, String)>,
        now_ms: u64,
    ) {
        for (key, text) in texts {
            if self.world().text_mark(project, &key).is_some() {
                continue;
            }
            self.put_text(project, key, text, now_ms);
        }
    }

    /// Holds immutable content under its hash. Its mark has no timestamp:
    /// the same bytes have the same identity on every replay and daemon.
    pub(crate) fn put_text(
        &mut self,
        project: &ProjectId,
        key: String,
        text: String,
        _now_ms: u64,
    ) {
        self.record_put(
            ObjectKey::Text(project.clone(), key.clone()),
            Object::Text(Text {
                project: project.clone(),
                key,
                version: 1,
                at_ms: 0,
                text: Some(text),
            }),
        );
    }

    /// The key and text of `issue`'s text at the last sync, none when no
    /// part has read it or it is empty.
    pub(crate) fn issue_text_kept(&self, issue: &IssueId) -> Option<(String, String)> {
        let text = self.issue_text(issue).ok()?.text;
        (!text.is_empty()).then(|| (records::text_key(&text), text))
    }

    /// Fills the start of an agent an `Effect::Run` is about to log: the key
    /// of its launch text, its base and the key of its issue's text, and holds
    /// those texts. Only an agent on an issue is filled. Returns the manifest
    /// read to ask for once the start is applied. Events other daemons wrote,
    /// or the store holds, never pass here, so they are never changed.
    pub(crate) fn stamp_start(
        &mut self,
        effect: &Effect,
        outcome: &mut Outcome,
        now_ms: u64,
    ) -> Vec<Effect> {
        let Effect::Run {
            launch,
            runtime,
            program,
            ..
        } = effect
        else {
            return Vec::new();
        };
        let events = match outcome {
            Outcome::Done { events, .. } | Outcome::Later { events, .. } => events,
            _ => return Vec::new(),
        };
        let mut asks = Vec::new();
        for event in events.iter_mut() {
            let Event::AgentStarted {
                agent,
                issue: Some(issue),
                brief,
                base,
                issue_text,
                ..
            } = event
            else {
                continue;
            };
            if *agent != launch.agent {
                continue;
            }
            let mut texts = Vec::new();
            let task = launch.brief.task.clone();
            *brief = Some(records::text_key(&task));
            texts.push((records::text_key(&task), task));
            *base = self.world().base_of(issue, launch.folder.as_ref());
            if let Some((key, text)) = self.issue_text_kept(issue) {
                *issue_text = Some(key.clone());
                texts.push((key, text));
            }
            self.put_texts(&issue.project.clone(), texts, now_ms);
            asks.push(Effect::ReadCorpus {
                ask: Box::new(crate::corpus::Ask {
                    subject: crate::corpus::Subject::Agent {
                        agent: agent.clone(),
                    },
                    project: issue.project.clone(),
                    runtime: runtime.clone(),
                    machine: launch.machine.clone(),
                    env: program
                        .env
                        .iter()
                        .filter(|(k, _)| k != crate::launch::SECRET_VAR)
                        .cloned()
                        .collect(),
                    folder: launch
                        .brief
                        .folder
                        .as_ref()
                        .map(|f| f.to_string_lossy().into_owned()),
                    base: base.clone(),
                }),
            });
        }
        asks
    }
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
