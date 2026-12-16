//! Reading the session of one numbered step.

pub use temet_work_model::transcript::{Kind, Location, Row, Source, display, first_line, line};

use crate::World;
use crate::ids::AgentId;
use crate::model::{Role, StepKind, StepRef, StepResult};
use std::path::PathBuf;

impl World {
    pub fn point_source(&self, id: &AgentId, point: &str) -> Result<Source, String> {
        let (number, digest) = point.split_once('-').ok_or("invalid resume point")?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid resume point".into());
        }
        let issue = self
            .agents
            .get(id)
            .and_then(|a| a.issue.clone())
            .ok_or("no issue for this agent")?;
        let step = StepRef {
            issue,
            step: number.parse().map_err(|_| "invalid resume point")?,
        };
        let s = self.step_on(&step.issue, step.step)?;
        if s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) != Some(id) {
            return Err("the point does not belong to this agent".into());
        }
        self.session_source(&step)
    }

    pub fn session_source(&self, step: &StepRef) -> Result<Source, String> {
        step.validate()?;
        let s = self.step_on(&step.issue, step.step)?;
        if s.kind != StepKind::Session {
            return Err("a command step has no session".into());
        }
        let mut alternatives = Vec::new();
        let (role, runtime, session, machine, location) = if let Some(l) = &s.by_loop {
            let a = l
                .agent
                .as_ref()
                .and_then(|id| self.agents.get(id))
                .ok_or("the step's agent is unavailable")?;
            if a.machine != s.machine
                || l.not_started
                || l.role.is_some_and(|role| role != a.role)
                || (a.issue.as_ref() != Some(&step.issue)
                    && (s.ended_ms.is_none()
                        || a.issue
                            .as_ref()
                            .is_none_or(|i| i.project != step.issue.project)))
            {
                return Err("the step's session is unavailable".into());
            }
            let location = match &a.location {
                Some(place) => place.clone(),
                None => {
                    let cwd = if a.folder.is_none() {
                        self.issues.get(&step.issue).and_then(|issue| {
                            self.readers_folder(&self.folders_of(issue), &s.machine)
                        })
                    } else {
                        self.folder_of(a)
                    }
                    .ok_or("the original folder is unknown")?;
                    let variant =
                        self.variant_of(&crate::settings::Scope::Task(step.issue.clone()), a.role);
                    if a.variant.is_some()
                        && !Self::same_variant(a.variant.as_ref(), variant.as_ref())
                    {
                        return Err("the original config folder is unknown".into());
                    }
                    let home = a
                        .variant
                        .as_ref()
                        .and_then(|_| self.variant_folder_of(variant.as_ref(), &a.id))
                        .or_else(|| a.account.as_ref().map(|v| v.folder.clone().into()));
                    Location { cwd, home }
                }
            };
            (
                a.role,
                s.runtime.as_ref().or(a.runtime.as_ref()),
                s.session.as_ref().or(a.session_id.as_ref()),
                &s.machine,
                location,
            )
        } else {
            let hint = s
                .body
                .get("folder")
                .or_else(|| s.body.get("cwd"))
                .and_then(|v| v.as_str())
                .ok_or("the step has no recorded work folder")?;
            let f = self
                .folders
                .values()
                .find(|f| {
                    !f.leaving
                        && f.project == s.issue.project
                        && f.machine == s.machine
                        && f.work_path() == hint
                })
                .ok_or("the step's folder is unavailable on that machine")?;
            alternatives.extend(
                self.account_folders
                    .values()
                    .filter(|a| a.machine == s.machine && Some(&a.runtime) == s.runtime.as_ref())
                    .map(|a| PathBuf::from(&a.folder)),
            );
            (
                Role::Author,
                s.runtime.as_ref(),
                s.session.as_ref(),
                &s.machine,
                Location {
                    cwd: f.work_path().into(),
                    home: None,
                },
            )
        };
        if !self.machine_listed(machine) {
            return Err(format!("the machine {machine} is no longer listed"));
        }
        self.reached().host(machine)?;
        Ok(Source {
            step: step.clone(),
            machine: machine.clone(),
            role,
            runtime: runtime.cloned().ok_or("unknown runtime")?,
            session: session.cloned().ok_or("unknown session id")?,
            location,
            alternatives,
            started_ms: s.started_ms,
            ended_ms: s.ended_ms,
        })
    }

    pub(crate) fn step_result_line(
        &self,
        step: &StepRef,
        points: bool,
    ) -> Result<Option<Vec<Row>>, String> {
        step.validate()?;
        let s = self.step_on(&step.issue, step.step)?;
        if s.kind != StepKind::Command {
            return Ok(None);
        }
        if points {
            return Err("a command step has no session".into());
        }
        let note = s
            .by_loop
            .as_ref()
            .and_then(|l| l.note.as_ref())
            .or(match &s.result {
                Some(StepResult::Note(id)) => Some(id),
                _ => None,
            });
        let text = note
            .and_then(|id| self.notes.get(id))
            .filter(|n| n.issue == step.issue)
            .map(|n| line(&n.text))
            .filter(|s| !s.is_empty())
            .or_else(|| match &s.result {
                Some(StepResult::Failed(why)) => Some(line(why)),
                _ => None,
            });
        Ok(Some(
            text.filter(|s| !s.is_empty())
                .map(|text| Row::Result { text })
                .into_iter()
                .collect(),
        ))
    }
}
