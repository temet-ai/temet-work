//! Resuming an ended session at a person's request.

use crate::ids::{AgentId, IssueId};
use crate::launch::{Launch, Resume};
use crate::model::{Agent, AgentState, Role};
use crate::world::World;

use std::collections::{BTreeMap, BTreeSet};

/// The agents that decide whether an ended session may be resumed.
pub(crate) struct Roster<'a> {
    roles: BTreeMap<(&'a IssueId, Role), Candidates<'a>>,
    discussed: BTreeSet<&'a IssueId>,
}

#[derive(Default)]
struct Candidates<'a> {
    last: Option<&'a Agent>,
    live: Vec<&'a Agent>,
}

impl World {
    pub(crate) fn roster(&self) -> Roster<'_> {
        let mut roles = BTreeMap::new();
        let mut discussed = BTreeSet::new();
        for a in self.agents.values() {
            let Some(issue) = &a.issue else { continue };
            if a.discussion.is_some() {
                if a.works_on(issue) {
                    discussed.insert(issue);
                }
                continue;
            }
            let group = roles
                .entry((issue, a.role))
                .or_insert_with(Candidates::default);
            if (!a.not_started || a.resumed_from.is_some())
                && group.last.is_none_or(|last| last.started <= a.started)
            {
                group.last = Some(a);
            }
            if a.works_on(issue) && !self.before_move(a) {
                group.live.push(a)
            }
        }
        Roster { roles, discussed }
    }

    pub(crate) fn may_resume(&self, id: &AgentId, roster: &Roster<'_>) -> Result<(), String> {
        if self.held {
            return Err("the daemon is held; resume the loop first".into());
        }
        let old = self
            .agents
            .get(id)
            .ok_or_else(|| format!("there is no agent {id}"))?;
        if old.discussion.is_some() {
            return Err("start a fresh discussion by stage".into());
        }
        if old.state != AgentState::Ended {
            return Err(format!("{id} is still live"));
        }
        let issue = old
            .issue
            .as_ref()
            .ok_or_else(|| format!("{id} has no issue"))?;
        let resume = crate::Effect::ResumeAgent {
            agent: id.clone(),
            at: None,
        };
        if !self.acts_on(&resume) {
            return Err(format!(
                "this daemon holds no active claim for resuming {id} on {issue}"
            ));
        }
        if let Some(stopped) = self.stopped_by(issue) {
            return Err(format!(
                "a person stopped {stopped} on {issue}; run temet-work start {issue} first"
            ));
        }
        if self.issues.get(issue).is_some_and(|i| {
            i.selection
                .start
                .as_ref()
                .is_some_and(|r| r.discussion.is_some())
        }) || roster.discussed.contains(issue)
        {
            return Err("a discussion is pending or live".into());
        }
        let candidates = &roster.roles[&(issue, old.role)];
        let current = self.issues.get(issue);
        if let Some(live) = candidates.live.iter().find(|live| {
            if old.stage.is_none() && old.seat.is_none() {
                return current.is_none_or(|i| self.agent_is_active_for_stage(live, i));
            }
            let generation = current
                .and_then(|i| i.flow.as_ref())
                .and_then(|f| f.execution(old.stage.as_ref().unwrap_or(&f.stage)));
            (old.stage.is_none() || live.stage == old.stage)
                && (old.seat.is_none() || live.seat == old.seat)
                && generation.is_some()
                && live.execution == generation
        }) {
            return Err(format!(
                "{} is still live on {issue} as {}",
                live.id,
                old.role.name()
            ));
        }
        let runtime = old
            .runtime
            .as_ref()
            .ok_or_else(|| format!("{id}'s runtime is unknown"))?;
        if self
            .catalog
            .get("runtime")
            .is_some_and(|c| !c.resumes.contains(runtime))
        {
            return Err(format!("{runtime} resumes no session"));
        }
        if old.session_id.is_none() {
            return Err(format!("{id}'s session id is unknown"));
        }
        let cwd = self.folder_of(old);
        if old.folder.as_ref().is_some_and(|id| {
            self.folders.get(id).is_none_or(|f| {
                f.leaving
                    || f.removing.is_some()
                    || (f.work.is_none()
                        && matches!(f.kind, crate::model::FolderKind::Worktree { .. }))
            })
        }) || old
            .location
            .as_ref()
            .is_some_and(|loc| Some(&loc.cwd) != cwd.as_ref())
        {
            return Err("its folder is gone".into());
        }
        if !self.machine_listed(&old.machine) {
            return Err(format!(
                "the runner cannot place {}: the machine is no longer listed",
                old.machine
            ));
        }
        self.reached().host(&old.machine)?;
        if let Some(folder) = &old.folder {
            let f = self
                .folders
                .get(folder)
                .ok_or_else(|| format!("{id}'s folder {folder} is no longer listed"))?;
            if f.leaving
                || f.machine != old.machine
                || f.holder.as_ref().is_some_and(|i| i != issue)
            {
                return Err(format!("{id}'s folder {folder} is unavailable"));
            }
        }
        if let Some(slot) = self.slot_for(&resume) {
            if !self.eligible(&resume, &slot) {
                return Err(format!("{id} cannot run on {}", old.machine));
            }
            if !self.room_for(&slot) {
                return Err(format!("no free session slot on {}", old.machine));
            }
        }
        let last = self.check_source(issue, old.role, true, candidates.last)?;
        if last.id != *id {
            return Err(format!(
                "{} ran later as {}; only its session can be resumed",
                last.id,
                old.role.name()
            ));
        }
        let variant = self.variant_of(&crate::settings::Scope::Task(issue.clone()), old.role);
        if !Self::same_variant(old.variant.as_ref(), variant.as_ref()) {
            return Err(format!(
                "{id}'s corpus variant changed; its session cannot be resumed"
            ));
        }
        if cwd.is_none() {
            return Err(format!("{id}'s session folder is unknown"));
        }
        Ok(())
    }

    pub fn launch_resume(&self, id: &AgentId) -> Result<Launch, String> {
        self.may_resume(id, &self.roster())?;
        let old = &self.agents[id];
        let issue = old.issue.as_ref().unwrap();
        let session = old.session_id.clone().unwrap();
        let mut launch = self
            .launch_for(
                &old.group,
                old.role,
                issue,
                old.folder.as_ref(),
                old.stage.as_deref(),
                old.seat.as_deref(),
                0,
            )
            .ok_or_else(|| format!("cannot launch {id} on {issue}"))?;
        launch.stage.clone_from(&old.stage);
        launch.execution = old.execution;
        launch.seat.clone_from(&old.seat);
        launch.machine = old.machine.clone();
        launch.brief.folder = self.folder_of(old);
        launch.brief.runtime = old.runtime.clone();
        launch.brief.model = old.model.clone();
        launch.brief.effort = old.effort.clone();
        launch.account = old.account.clone();
        launch.fresh = None;
        launch.resume = Some(Resume {
            from: id.clone(),
            session_id: session,
            message: crate::brief::resumed_by_person(old.role, issue, id),
            messages: Vec::new(),
            by_person: true,
        });
        launch.prompts = crate::prompt::Modes::new(
            launch.prompts.fresh,
            None,
            launch.resume.as_ref(),
            self.prompt_limit(issue),
        );
        Ok(launch)
    }
}
