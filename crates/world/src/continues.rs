//! A stage whose first session carries on the newest finished session of an earlier stage, the
//! one its `continues` key names.

use std::path::{Path, PathBuf};

use crate::brief::{self, Reviewed};
use crate::effect::Effect;
use crate::fit::Part;
use crate::flow::{Kind, Stage};
use crate::ids::{FolderId, IssueId, MachineId, ProjectId};
use crate::launch::{Continues, Fresh, Resume};
use crate::model::{Agent, AgentState, DecisionKind, FolderKind, Issue, Role};
use crate::settings::Scope;
use crate::stages::Chosen;
use crate::world::World;

impl World {
    /// The stage the next agent of `role` on `issue` works in, and the one that stage continues.
    fn continues_stage(
        &self,
        issue: &IssueId,
        role: Role,
        stage: Option<&str>,
    ) -> Option<(String, String)> {
        let stage = stage
            .map(str::to_owned)
            .or_else(|| self.launch_stage(issue, role))?;
        let flow = self.issue_flow(issue);
        let named = flow.stage_by_name(&stage)?.continues.clone()?;
        Some((stage, named))
    }

    /// The newest session of the stage `stage` of `issue` continues, running or ended, when
    /// the next agent of `role` may carry it on where it starts; else why that agent starts fresh.
    fn continued_agent(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &Chosen,
        stage: Option<&str>,
    ) -> Result<&Agent, Fresh> {
        let (stage, named) = self
            .continues_stage(issue, role, stage)
            .ok_or(Fresh::FirstOfRole)?;
        let newest = |stage: &str| {
            self.agents
                .values()
                .filter(|a| {
                    a.discussion.is_none()
                        && a.issue.as_ref() == Some(issue)
                        && a.stage.as_deref() == Some(stage)
                        && (!a.not_started || a.resumed_from.is_some())
                })
                .max_by_key(|a| a.started)
        };
        let last = newest(&named).ok_or(Fresh::FirstOfRole)?;
        if newest(&stage).is_some_and(|own| own.started > last.started) {
            return Err(Fresh::FirstOfRole);
        }
        if last.not_started {
            return Err(Fresh::NotStarted);
        }
        if last.unassigned {
            return Err(Fresh::Unassigned);
        }
        if self.before_move(last) {
            return Err(Fresh::BeforeMove);
        }
        if self.person_stops.contains_key(&last.id) {
            return Err(Fresh::StoppedByPerson);
        }
        if last.stopped_idle {
            return Err(Fresh::StoppedIdle);
        }
        if last.ended_waited_on || last.lost_waited_on {
            return Err(Fresh::NotFinished);
        }
        if last.moved_from.is_some() && !last.briefed {
            return Err(Fresh::MovedUnbriefed);
        }
        if last.session_id.is_none() {
            return Err(Fresh::NoSession);
        }
        let runtime = chosen
            .runtime
            .as_ref()
            .or_else(|| self.catalog.get("runtime")?.default.as_ref());
        if runtime.is_some() && runtime != last.runtime.as_ref() {
            return Err(Fresh::RuntimeChanged);
        }
        if chosen.model != last.model {
            return Err(Fresh::ModelChanged);
        }
        if chosen.effort != last.effort {
            return Err(Fresh::EffortChanged);
        }
        if self.on(&last.machine) != self.on(machine) {
            return Err(Fresh::MachineChanged);
        }
        let project = folder
            .and_then(|f| self.folders.get(f))
            .map(|f| &f.project)
            .ok_or(Fresh::OtherRepository)?;
        if !self
            .ran_in(last)
            .is_some_and(|cwd| self.is_checkout(project, machine, &cwd))
        {
            return Err(Fresh::OtherRepository);
        }
        let scope = Scope::Task(issue.clone());
        if !Self::same_variant(
            last.variant.as_ref(),
            self.variant_of(&scope, role).as_ref(),
        ) {
            return Err(Fresh::OtherVariant);
        }
        if self.start_account(&scope, role, chosen, machine) != last.account {
            return Err(Fresh::AccountChanged);
        }
        Ok(last)
    }

    /// The finished session of the stage `stage` of `issue` continues, for its first agent.
    pub(crate) fn continue_stage(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &Chosen,
        stage: Option<&str>,
    ) -> Result<Resume, Fresh> {
        let last = self.continued_agent(issue, role, machine, folder, chosen, stage)?;
        if last.state != AgentState::Ended {
            return Err(Fresh::NotFinished);
        }
        Ok(Resume {
            from: last.id.clone(),
            session_id: last.session_id.clone().ok_or(Fresh::NoSession)?,
            message: String::new(),
            messages: Vec::new(),
            by_person: false,
        })
    }

    /// Whether `effect` starts an agent that carries on another stage's session once that
    /// session, which is being stopped, has ended. A session a person resumed is not waited for.
    pub(crate) fn waits_for_continued(&self, effect: &Effect) -> bool {
        let Effect::StartAgent {
            group,
            role,
            issue,
            folder: Some(folder),
        } = effect
        else {
            return false;
        };
        let Some(machine) = self.folders.get(folder).map(|f| &f.machine) else {
            return false;
        };
        if self.continues_stage(issue, *role, None).is_none() {
            return false;
        }
        let chosen = self.chosen_on(group, *role, Some(issue), machine);
        self.continued_agent(issue, *role, machine, Some(folder), &chosen, None)
            .is_ok_and(|a| a.state != AgentState::Ended && !a.by_person)
    }

    /// Where the session `resume` names ran, when it is one of another stage.
    pub(crate) fn continues(
        &self,
        issue: &IssueId,
        role: Role,
        resume: &Resume,
    ) -> Option<Continues> {
        let from = self.agents.get(&resume.from).filter(|a| a.role != role)?;
        Some(Continues {
            stage: from.stage.clone()?,
            folder: self.ran_in(from)?,
            too_large: self.setting_number(issue, None, "fresh_at"),
        })
    }

    /// The agent of another stage whose session `agent` carried on when it started.
    pub fn continued_from(&self, agent: &Agent) -> Option<&Agent> {
        self.agents
            .get(agent.resumed_from.as_ref()?)
            .filter(|from| from.role != agent.role)
    }

    /// The first of the agents that ran the session `agent` carries on, `agent` itself for most.
    pub(crate) fn session_start<'a>(&'a self, agent: &'a Agent) -> &'a Agent {
        let mut first = agent;
        for _ in 0..self.agents.len() {
            let before = first.resumed_from.as_ref().and_then(|a| self.agents.get(a));
            match before.filter(|a| first.forked_from.is_none() && a.role == first.role) {
                Some(a) => first = a,
                None => break,
            }
        }
        first
    }

    /// The stage whose session the latest agent of `stage` on `issue` continues; none, without
    /// a look at the agents, for a stage that names no other.
    pub fn stage_continues(&self, issue: &IssueId, stage: &Stage) -> Option<&str> {
        stage.continues.as_ref()?;
        let latest = self
            .agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(issue) && a.stage.as_ref() == Some(&stage.name))
            .filter(|a| a.discussion.is_none() && !a.not_started)
            .max_by_key(|a| a.started)?;
        let first = self.session_start(latest);
        self.continued_from(first)?.stage.as_deref()
    }

    /// What opens the prompt of a session that goes on into the stage `stage`.
    pub(crate) fn continued_lead(
        &self,
        i: &Issue,
        role: Role,
        stage: &str,
        folder: Option<&Path>,
        from: &Continues,
    ) -> Vec<Part> {
        let flow = self.issue_flow(&i.id);
        let (before, after) = (flow.ancestors(stage), flow.descendants(&from.stage));
        let between: Vec<&str> = flow
            .stages
            .iter()
            .filter(|s| s.kind == Kind::Review)
            .map(|s| s.name.as_str())
            .filter(|s| before.contains(s) && after.contains(s))
            .collect();
        let reviews: Vec<Reviewed> = between
            .iter()
            .filter_map(|s| self.reviewed(i, s, between.len() == 1))
            .collect();
        brief::continued_parts(role, &i.id, from, stage, folder, &reviews)
    }

    /// What the review stage `stage` of `i` asked to change: in every round of its latest
    /// review when it is `alone` before the work, else in the last.
    fn reviewed(&self, i: &Issue, stage: &str, alone: bool) -> Option<Reviewed> {
        let last = *i.flow.as_ref()?.last_review.get(stage)?;
        let judged = i.reviews.get(last)?;
        let mut first = last;
        while alone && first > 0 && i.reviews[first - 1].round + 1 == i.reviews[first].round {
            first -= 1;
        }
        let ruling = self.decisions.values().rev().find(|d| {
            d.issue == i.id
                && matches!(d.kind, DecisionKind::Ruling { .. })
                && d.overturned_to.is_none()
                && self
                    .agents
                    .get(&d.by)
                    .is_some_and(|a| a.stage.as_deref() == Some(stage))
        });
        Some(Reviewed {
            stage: stage.to_owned(),
            points: i.reviews[first..=last]
                .iter()
                .filter(|r| !r.approve)
                .flat_map(|r| r.points.clone())
                .collect(),
            ruling: ruling.filter(|_| !judged.approve).map(|d| d.reason.clone()),
        })
    }

    fn ran_in(&self, agent: &Agent) -> Option<PathBuf> {
        let at = agent.location.as_ref().map(|l| l.cwd.clone());
        at.or_else(|| self.folder_of(agent))
    }

    /// Whether `path` on `machine` is a checkout of `project`: a listed work folder, the main
    /// folder its worktrees are made from, or the readers' worktree beside them.
    fn is_checkout(&self, project: &ProjectId, machine: &MachineId, path: &Path) -> bool {
        self.folders
            .values()
            .filter(|f| f.project == *project && self.on(&f.machine) == self.on(machine))
            .any(|f| {
                let main = match &f.kind {
                    FolderKind::Worktree { checkout } => Some(checkout),
                    FolderKind::Main => Some(&f.path),
                    FolderKind::Clone => None,
                };
                path == Path::new(f.work_path())
                    || main.is_some_and(|main| {
                        path == Path::new(main) || path == self.readers_folder_in(project, main)
                    })
            })
    }
}
