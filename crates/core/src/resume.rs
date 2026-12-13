//! Resuming an ended session at a person's request.

use crate::ids::AgentId;
use crate::launch::{Launch, Resume};
use crate::model::AgentState;
use crate::world::World;

impl World {
    /// The launch of an ended agent's session on its original machine, or why it cannot resume.
    pub fn launch_resume(&self, id: &AgentId) -> Result<Launch, String> {
        if self.held {
            return Err("the daemon is held; resume the loop first".into());
        }
        let old = self
            .agents
            .get(id)
            .ok_or_else(|| format!("there is no agent {id}"))?;
        if old.state != AgentState::Ended {
            return Err(format!("{id} is still live"));
        }
        let issue = old
            .issue
            .as_ref()
            .ok_or_else(|| format!("{id} has no issue"))?;
        if !self.acts_on(&crate::Effect::ResumeAgent { agent: id.clone() }) {
            return Err(format!(
                "this daemon holds no active claim for resuming {id} on {issue}"
            ));
        }
        if let Some(stopped) = self.stopped_by(issue) {
            return Err(format!(
                "a person stopped {stopped} on {issue}; run temet-work start {issue} first"
            ));
        }
        if let Some(live) =
            self.running_for(issue, old.role, old.stage.as_deref(), old.seat.as_deref())
        {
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
        let session = old
            .session_id
            .clone()
            .ok_or_else(|| format!("{id}'s session id is unknown"))?;
        if !self.machine_listed(&old.machine) {
            return Err(format!(
                "the runner cannot place {}: the machine is no longer listed",
                old.machine
            ));
        }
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
        let last = self.resume_source(issue, old.role, true)?;
        if last.id != *id {
            return Err(format!(
                "{} ran later as {}; only its session can be resumed",
                last.id,
                old.role.name()
            ));
        }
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
        if !Self::same_variant(old.variant.as_ref(), launch.variant.as_ref()) {
            return Err(format!(
                "{id}'s corpus variant changed; its session cannot be resumed"
            ));
        }
        if old.folder.is_none() && launch.machine != old.machine {
            return Err(format!(
                "the runner cannot place {} in its original readers folder",
                old.machine
            ));
        }
        launch.machine = old.machine.clone();
        launch.brief.folder = self.folder_of(old);
        if launch.brief.folder.is_none() {
            return Err(format!("{id}'s session folder is unknown"));
        }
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
