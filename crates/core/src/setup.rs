//! What a step or an agent starts with, kept on its record: the base commit of
//! its work, the issue's text, the brief or launch text and the corpus manifest,
//! the texts kept whole under their key ([`crate::records::text_key`]).

use crate::effect::Effect;
use crate::event::Event;
use crate::host::Outcome;
use crate::ids::{FolderId, IssueId, ProjectId};
use crate::objects::{Object, ObjectKey};
use crate::records::{self, Text};
use crate::world::World;

impl World {
    /// The commit the work of `issue` starts from, as the daemon knows it: the
    /// head of its pull request, else the commit the folder was prepared at,
    /// else the head of the default branch the code host last gave.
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
    pub fn keep_run_note(&mut self, run: &str, text: &str, now: u64) -> Result<(), String> {
        let e = self.world().live_result(run)?;
        let p = e.window.project.clone();
        let key = e.report_key();
        self.put_text(&p, key, crate::redact::text(text).into_owned(), now);
        Ok(())
    }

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
        let text = crate::redact::text(&self.issue_text(issue).ok()?.text).into_owned();
        (!text.is_empty()).then(|| (records::text_key(&text), text))
    }

    /// Fills the start of an agent on an issue that an `Effect::Run` is about
    /// to log with its launch text key, base and issue text key, and holds those
    /// texts. Returns the manifest read to ask for once the start is applied.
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
        let mut kept = Vec::new();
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
            let key = records::text_key(&task);
            *brief = Some(key.clone());
            if !launch.spans.is_empty()
                && let Ok(json) = serde_json::to_string(&launch.spans)
            {
                let spans = records::spans_key(&key);
                kept.push(Event::TextKept {
                    project: issue.project.clone(),
                    key: spans.clone(),
                    version: 1,
                    at_ms: 0,
                });
                texts.push((spans, json));
            }
            if !launch.prompts.fresh.parts.is_empty() {
                let receipt = self.world().receipt(
                    issue,
                    launch.stage.as_deref(),
                    &launch.prompts.fresh,
                    launch.prompts.resume.as_ref(),
                    false,
                    &mut texts,
                );
                kept.push(Event::PromptRecorded {
                    issue: issue.clone(),
                    agent: agent.clone(),
                    receipt: Box::new(receipt),
                });
            }
            texts.push((key, task));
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
        events.extend(kept);
        asks
    }
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
