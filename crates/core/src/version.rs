//! Versions of shared records and the guards clients send with edits.

pub use temet_work_model::version::{
    Guard, MirrorKey, MirrorObject, Refusal, Target, Version, mirror_key, mirror_mark,
    same_repository, token,
};

use crate::ids::{AgentId, IssueId};
use crate::model::Role;
use crate::settings::{self, Scope};
use crate::write::Write;
use crate::{Command, World};

impl World {
    pub(crate) fn advance_mirror(&mut self, repo: &str, write: &Write) -> u64 {
        MirrorObject::edited(write).map_or(0, |object| {
            let revision = self
                .mirror_revisions
                .entry(mirror_key(repo, object))
                .or_default();
            *revision += 1;
            *revision
        })
    }

    pub(crate) fn finish_mirror(&mut self, id: &str) {
        if let Some(record) = self
            .writes
            .get(id)
            .filter(|record| record.progress == crate::write::Progress::Pending)
            && let Some(object) = MirrorObject::edited(&record.write)
        {
            *self
                .mirror_revisions
                .entry(mirror_key(&record.repo, object))
                .or_default() += 1;
        }
    }

    /// The displayed version of a setting at its resolved storage key.
    pub fn setting_version(&self, scope: &Scope, role: Option<Role>, key: &str) -> Version {
        let id = (scope.clone(), role, key.to_string());
        let revision = self.setting_revisions.get(&id).copied().unwrap_or(0);
        let fallback = (role.is_none()
            && matches!(scope, Scope::Task(_))
            && settings::for_author(key))
        .then(|| {
            let author = (scope.clone(), Some(Role::Author), key.to_string());
            self.setting_revisions.get(&author).copied().unwrap_or(0)
        });
        token(&(id, revision, fallback))
    }

    /// The exact record's current version.
    pub fn version(&self, by: Option<&AgentId>, target: &Target) -> Result<Version, String> {
        Ok(match target {
            Target::Machine { id } => {
                if by.is_some() {
                    return Err("only a person can edit a machine".into());
                }
                let named = crate::ids::MachineId::new(id);
                let machine = self.on(&named).clone();
                let checkouts: Vec<_> = self
                    .folders
                    .values()
                    .filter(|f| f.machine == machine && !f.leaving)
                    .map(|f| (&f.id, &f.project, &f.kind, &f.path, f.clones))
                    .collect();
                token(&(
                    id,
                    self.slots.get(&machine),
                    self.disk_limits.get(&machine),
                    checkouts,
                ))
            }
            Target::Setting { target, role, key } => {
                let scope = self.scope_of(target)?;
                if role.is_some() {
                    settings::check_role(key, "--role")?;
                }
                self.may_set(by, &scope, *role, key)?;
                let who = by.map_or(crate::command::PERSON, |agent| &agent.0);
                let role = settings::recorded_role(*role, key, who);
                let key = self.setting_binding(&scope, role, key);
                self.setting_version(&scope, role, &key)
            }
            Target::Issue { issue } => {
                if !self.issues.contains_key(issue) {
                    return Err(format!("there is no issue {issue}"));
                }
                Version::Revision(self.updated.revision(issue))
            }
            Target::Schedule { project, name } => self.schedule_version(project, name)?,
            Target::Warm { project, stage } => {
                Version::Revision(self.warm_version(project, stage)?)
            }
            Target::Order { project, milestone } => self.order_version(by, project, *milestone)?,
            Target::Workflow { issue } => {
                if !self.issues.contains_key(issue) {
                    return Err(format!("there is no issue {issue}"));
                }
                self.workflow_version(issue)
            }
            Target::Notice { id } => Version::Revision(
                self.shown_notice(id)
                    .ok_or_else(|| crate::notice::no_notice(id))?
                    .1
                    .version,
            ),
            Target::Milestone { project, milestone } => {
                if !self.projects.contains_key(project) && !self.areas.contains_key(project) {
                    return Err(format!("there is no project {project}"));
                }
                if !self.has_milestone(project, milestone) {
                    return Err(format!("{project} has no milestone {milestone}"));
                }
                Version::Revision(
                    self.milestone_runs
                        .get(&(project.clone(), milestone.clone()))
                        .map_or(0, |run| run.revision),
                )
            }
        })
    }

    /// The currently bound storage key of a setting, including plain model.
    pub(crate) fn setting_binding(&self, scope: &Scope, role: Option<Role>, key: &str) -> String {
        match scope {
            Scope::Task(issue) if key == "model" => self
                .task_runtime(issue, role)
                .map_or_else(|| key.to_string(), |runtime| format!("model.{runtime}")),
            _ => self.bound_key(key),
        }
    }

    /// Checks the precondition of a local command from a sender with access to the target.
    pub fn check_version(&self, by: Option<&AgentId>, command: &Command) -> Result<(), Refusal> {
        if command.guard().is_some()
            && by.is_some_and(|agent| self.person_stops.contains_key(agent))
        {
            return Err("the sender was stopped by a person".into());
        }
        if let Command::Write {
            repo,
            id,
            write,
            guard,
        } = command
        {
            return self.check_mirror_guard(by, repo, id, write, guard);
        }
        let Some(target) = command.version_target() else {
            return Ok(());
        };
        if let Command::PlanStages { issue, expect, .. } = command {
            self.may_step(by, "plan", Role::Refiner, issue)?;
            if !self.holds_claim(&crate::Stream::Issue(issue.clone())) {
                return Err(format!("this daemon does not hold the claim for {issue}").into());
            }
            if expect.is_none() {
                return Err("a plan with stages needs the workflow version it read".into());
            }
        } else if let Some(by) = by
            && !matches!(target, Target::Setting { .. })
        {
            let who = match target {
                Target::Workflow { .. } => "set_workflow is a person's or an outside client's",
                _ => &format!("{} is a person's", command.name()),
            };
            return Err(format!("{who}: {by} is an agent").into());
        }
        let current = match target {
            Target::Workflow { issue } => self.workflow_version(&issue),
            _ => match self.version(by, &target)? {
                Version::Order { revision, .. } => Version::Revision(revision),
                version => version,
            },
        };
        if matches!(command, Command::Order { expect: None, .. }) {
            return Err("order needs the list version it read".into());
        }
        command.guard().expect("guarded command").check(current)
    }

    fn workflow_version(&self, issue: &IssueId) -> Version {
        Version::Revision(self.workflows.get(issue).map_or(0, |w| w.at_ms))
    }

    fn check_mirror_guard(
        &self,
        by: Option<&AgentId>,
        repo: &str,
        id: &str,
        write: &Write,
        guard: &Guard,
    ) -> Result<(), Refusal> {
        if let Some(by) = by {
            return Err(
                format!("a write is an outside client's or a person's: {by} is an agent").into(),
            );
        }
        if let Some(why) = crate::write::id_refusal(id)
            .or_else(|| crate::write::repo_refusal(repo))
            .or_else(|| write.refusal())
        {
            return Err(why.into());
        }
        if let Some(known) = self.writes.get(id) {
            if same_repository(&known.repo, repo) && known.write == *write {
                return Ok(());
            }
            return Err(format!("write {id} was sent before with another write").into());
        }
        let Some(object) = MirrorObject::edited(write) else {
            return Ok(());
        };
        let key = mirror_key(repo, object);
        let revision = self.mirror_revisions.get(&key).copied().unwrap_or(0);
        let mark = self.mirror_marks.get(&key);
        if mark.is_none() && guard.expect.is_some() && !guard.force {
            return Err("read the repository on the writer before editing".into());
        }
        guard.check(token(&(&key, revision, mark)))?;
        if !guard.force
            && self.writes.values().any(|record| {
                record.progress == crate::write::Progress::Pending
                    && MirrorObject::edited(&record.write)
                        .is_some_and(|object| mirror_key(&record.repo, object) == key)
            })
        {
            return Err("another write to this repository object is pending".into());
        }
        Ok(())
    }
}
