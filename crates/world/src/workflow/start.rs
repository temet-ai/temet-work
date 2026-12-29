use super::Pass;
use crate::admission::{Key, Phase};
use crate::flow::{Flow, Kind};
use crate::ids::{IssueId, MachineId, ProjectId};
use crate::model::{Group, Issue, Role, Stage, Step};
use crate::selection::{CommandInput, CommandStart, Deferred, StageStart};
use crate::{Effect, Event, Stream, World};
use temet_work_model::workflow::start::START_CLAIM;

impl World {
    pub fn stage_start(
        &self,
        i: &Issue,
        flow: &Flow,
        stage: &crate::flow::Stage,
    ) -> Result<StageStart, String> {
        if !self.decides(&Stream::Issue(i.id.clone())) {
            return Err(START_CLAIM.into());
        }
        if i.stage == Stage::Done && stage.kind != Kind::Session {
            return Err("only a session stage can start a discussion".into());
        }
        if i.stage != Stage::Done && stage.kind == Kind::Session && !i.merged.is_empty() {
            return Err("the issue is closed or merged".into());
        }
        if self.held {
            return Err("the daemon is held".into());
        }
        if self.stopped_by(&i.id).is_some() {
            return Err("a person stopped this issue".into());
        }
        if i.selection.start.is_some() {
            return Err("a stage start is already pending".into());
        }
        if stage.kind == Kind::Review {
            return self.review_start(i, flow, stage);
        }
        if stage.kind == Kind::Run {
            return self.start_command(i, flow, stage);
        }
        if stage.kind == Kind::Merge {
            return self.merge_start(i, flow, stage);
        }
        let role = if stage.is_worktree() {
            Role::Author
        } else {
            Role::Refiner
        };
        if i.stage == Stage::Done {
            self.discussion_group(i, role)?;
            let effect = Effect::Discuss {
                issue: i.id.clone(),
                stage: stage.name.clone(),
                role,
                request: i.selection.requests + 1,
            };
            self.check_room(&effect)?;
            let agent = crate::ids::AgentId::new(format!(
                "discussion-{}-{}",
                self.agent_id(role, self.applied + 1),
                i.selection.requests + 1
            ));
            return Ok(StageStart {
                discussion: Some(agent),
                seats: vec![],
                inputs: Default::default(),
                stage: stage.name.clone(),
                role: Some(role),
                command: None,
                recipient: None,
                round: i.round,
                execution: 0,
                fix: i.selection.fixes,
            });
        }
        let deferred = i.selection.deferred.as_deref();
        let due = match deferred {
            Some(Deferred::Advance { .. }) => i
                .flow
                .as_ref()
                .is_some_and(|f| flow.due_after(&f.completed).any(|s| s.name == stage.name)),
            Some(d) => flow.pending_name(i, d) == Some(&stage.name),
            None => {
                flow.next_name(i) == stage.name
                    && match i.stage {
                        Stage::New => !i.from_outside && i.group.is_none(),
                        Stage::Refining => role == Role::Refiner,
                        Stage::Ready | Stage::Working | Stage::Fixing { .. } => {
                            role == Role::Author
                        }
                        _ => i.fixing_in_review() && role == Role::Author,
                    }
            }
        };
        if !due || flow.stage_of(Step::of(role)) != Some(stage) {
            return Err("this session is not due".into());
        }
        let fixing = matches!(
            deferred,
            Some(
                Deferred::Revise { .. }
                    | Deferred::Resume(Stage::Fixing { .. } | Stage::InReview { .. })
            )
        ) || (i.to_tell() == Some(role) && !i.told);
        let phase = match deferred {
            Some(Deferred::Resume(phase)) => *phase,
            Some(Deferred::Revise { round, .. }) if role == Role::Author => {
                Stage::Fixing { round: *round }
            }
            _ if role == Role::Refiner => Stage::Refining,
            _ if i.stage == Stage::Ready => Stage::Working,
            _ => i.stage,
        };
        if flow.control.beyond_milestone(&stage.name)
            || self.milestone_blocks(i)
            || i.milestone
                .as_ref()
                .and_then(|m| self.milestone_runs.get(&(i.id.project.clone(), m.clone())))
                .is_some_and(|run| run.blocks(phase))
        {
            return Err("the milestone blocks this session".into());
        }
        if i.open_question().is_some() {
            return Err("an open question needs a ruling".into());
        }
        let group = self.start_group(i, role)?;
        let same_role = |key: &Key| match key {
            Key::Issue { issue, role: r } | Key::Seat { issue, role: r, .. } => {
                issue == &i.id && *r == role
            }
            Key::Group { .. } => false,
        };
        if self.stopping(&i.id, role) {
            return Err("the previous session is stopping".into());
        }
        if self.checking.values().flatten().any(|(k, _)| same_role(k))
            || self
                .launches
                .iter()
                .any(|(k, v)| same_role(k) && v.iter().any(|a| a.phase == Phase::Pending))
        {
            return Err("a session launch is pending".into());
        }
        let recipient = if let Some(agent) = self.running(&i.id, role) {
            if !fixing || agent.awaits_brief() || self.replaced(agent) {
                return Err("the session is already live".into());
            }
            Some(agent.id.clone())
        } else {
            self.check_session_room(i, group, role, &stage.name)?;
            None
        };
        Ok(StageStart {
            discussion: None,
            stage: stage.name.clone(),
            role: Some(role),
            command: None,
            recipient,
            seats: Vec::new(),
            inputs: Default::default(),
            round: i.round,
            execution: i.flow.as_ref().map_or(0, |f| f.generation),
            fix: i.selection.fixes,
        })
    }

    pub(crate) fn discussion_group(&self, i: &Issue, role: Role) -> Result<&Group, String> {
        if i.stage != Stage::Done {
            return Err("the issue is no longer closed".into());
        }
        let on = Stream::Issue(i.id.clone());
        if !self.decides(&on) {
            return Err(START_CLAIM.into());
        }
        if self.held || self.stopped_by(&i.id).is_some() {
            return Err("the daemon is held or a person stopped this issue".into());
        }
        if self.checking.iter().any(|(id, key)| {
            i.selection
                .start
                .as_ref()
                .and_then(|r| r.discussion.as_ref())
                != Some(id)
                && key.as_ref().is_some_and(|(k, _)| k.stream() == on)
        }) || self
            .launches
            .iter()
            .any(|(k, v)| k.stream() == on && v.iter().any(|a| a.phase == Phase::Pending))
        {
            return Err("a session launch is pending".into());
        }
        if self
            .agents
            .values()
            .any(|a| a.issue.as_ref() == Some(&i.id) && a.state != crate::model::AgentState::Ended)
        {
            return Err("a session is already live".into());
        }
        let group = self
            .stage_group(i, Step::of(role))
            .and_then(|g| self.groups.get(&g))
            .ok_or("no group covers this session")?;
        let (machine, folder) = self.reader_place(i, role);
        if folder.is_none()
            || !self.machine_listed(&machine)
            || !self.reaches(&machine)
            || !self.accepts(&machine, &self.folders_of(i))
        {
            return Err("no readers folder on an eligible machine".into());
        }
        if !self.is_here(&machine) && self.daemon_host.as_deref().is_none_or(str::is_empty) {
            return Err("remote sessions need daemon_host".into());
        }
        if self.disk_short(&machine).is_some() {
            return Err("the machine is low on disk space".into());
        }
        Ok(group)
    }

    fn start_command(
        &self,
        i: &Issue,
        flow: &Flow,
        stage: &crate::flow::Stage,
    ) -> Result<StageStart, String> {
        if self.milestone_blocks(i) || flow.control.beyond_milestone(&stage.name) {
            return Err("the milestone blocks this command".into());
        }
        if self.out_of_scope(i) || i.open_question().is_some() || !i.pieces.is_empty() {
            return Err("other work on this issue must finish first".into());
        }
        if !self.command_dependencies_met(i) {
            return Err("waiting on a dependency".into());
        }
        let before = flow.stage_by_name(&stage.name).is_some() && flow.before_merge(&stage.name);
        let command = if before {
            self.before_merge_start(i, flow, stage)?
        } else {
            self.after_merge_start(i, &stage.name)?
        };
        self.command_place(&command.project, &command.run.on, before.then_some(&i.id))?;
        Ok(StageStart {
            stage: stage.name.clone(),
            discussion: None,
            command: Some(Box::new(command)),
            seats: Vec::new(),
            inputs: Default::default(),
            role: None,
            recipient: None,
            round: i.round,
            execution: i.flow.as_ref().map_or(0, |f| f.generation),
            fix: i.selection.fixes,
        })
    }

    /// Why no command for `project` starts on `machine` now; `issue` is the one it runs
    /// for before the merge.
    pub(super) fn command_place(
        &self,
        project: &ProjectId,
        machine: &MachineId,
        issue: Option<&IssueId>,
    ) -> Result<(), String> {
        let machine = self.on(machine);
        if !self.machine_listed(machine)
            || !self.reaches(machine)
            || !self.accepts(machine, project)
        {
            return Err(format!("machine {machine} is unavailable for {project}"));
        }
        if self
            .checkout_on(project, machine)
            .is_none_or(|c| c.path.trim().is_empty())
        {
            return Err(format!("no checkout for {project} on {machine}"));
        }
        if self.disk_holds(machine, issue, None) {
            return Err(format!("{machine} is low on disk space"));
        }
        if self
            .slots
            .get(machine)
            .and_then(|l| l.commands)
            .is_some_and(|limit| {
                self.held_slots()
                    .filter(|s| s.command && s.machine == *machine)
                    .count()
                    >= limit
            })
        {
            return Err(format!("no free command slot on {machine}"));
        }
        Ok(())
    }

    pub(crate) fn command_dependencies_met(&self, i: &Issue) -> bool {
        i.group
            .as_ref()
            .and_then(|g| self.groups.get(g))
            .map_or_else(
                || {
                    i.depends_on
                        .iter()
                        .all(|id| self.issues.get(id).is_some_and(|d| d.stage == Stage::Done))
                },
                |g| self.start_waits(g, i).is_empty(),
            )
    }

    fn before_merge_start(
        &self,
        i: &Issue,
        flow: &Flow,
        stage: &crate::flow::Stage,
    ) -> Result<CommandStart, String> {
        if !i.merged.is_empty() || i.preparation.pending() {
            return Err("the command input is not ready".into());
        }
        let due = if let Some(job) = i.pending_command() {
            if job.step.is_some() || job.problem.is_some() {
                return Err("a command is already running or failed".into());
            }
            job.stage == stage.name && stage.run.as_ref() == Some(&job.run)
        } else if i.stage == Stage::New {
            self.start_group(i, Role::Refiner)?;
            !i.from_outside && i.group.is_none() && flow.stages.first() == Some(stage)
        } else {
            i.flow.is_some()
                && (matches!(
                    i.selection.deferred.as_deref(),
                    Some(Deferred::Advance { .. } | Deferred::Submit { .. })
                ) || matches!(i.stage, Stage::InReview { .. } | Stage::Arbitration { .. }))
        } && i
            .flow
            .as_ref()
            .is_none_or(|f| flow.due_after(&f.completed).any(|s| s == stage));
        if !due {
            return Err("this command is not due".into());
        }
        let input = if flow.stage_of(Step::Author).is_none() || flow.is_pre_worktree(&stage.name) {
            CommandInput::DefaultBranch
        } else {
            let head = i
                .command_head()
                .filter(|h| !h.trim().is_empty())
                .ok_or("the pull request head is missing")?;
            if i.flow
                .as_ref()
                .and_then(|f| f.passed_commands.get(&stage.name))
                == Some(head)
            {
                return Err("this command already passed at this head".into());
            }
            CommandInput::Head(head.clone())
        };
        Ok(CommandStart {
            request: i.selection.requests + 1,
            project: i.id.project.clone(),
            run: stage.run.clone().ok_or("missing command")?,
            input,
        })
    }

    pub(super) fn start_group(&self, i: &Issue, role: Role) -> Result<&Group, String> {
        let group = self
            .stage_group(i, Step::of(role))
            .and_then(|id| self.groups.get(&id))
            .filter(|g| self.takes(g, i))
            .ok_or("no group covers this session")?;
        if let Some(wait) = self.start_waits(group, i).first() {
            return Err(match &wait.why {
                crate::placement::Why::On { on, .. } if on.unmatched().is_none() => {
                    format!("waiting on dependency {on}")
                }
                _ => "waiting on a dependency outside the group".into(),
            });
        }
        if !i.pieces.is_empty()
            || (i.preparing().is_some() && !matches!(role, Role::Reviewer | Role::Arbiter))
            || (i.pending_command().is_some() && !i.fixing_in_review())
        {
            return Err("other work on this issue must finish first".into());
        }
        Ok(group)
    }

    fn check_session_room(
        &self,
        i: &Issue,
        group: &Group,
        role: Role,
        stage: &str,
    ) -> Result<(), String> {
        self.seat_starts_ok(&i.id, role, i.flow.as_ref().map(|_| stage), None)?;
        let folder = if role == Role::Author {
            if i.folder.is_none() && i.stage != Stage::Ready {
                return Err("the author has no assigned worktree".into());
            }
            let folders =
                if let Some(first) = &i.folder {
                    std::iter::once(first)
                        .chain(&i.other_folders)
                        .cloned()
                        .collect()
                } else {
                    self.author_folders(i).ok_or_else(|| {
                        if self
                            .repos_of(i)
                            .iter()
                            .any(|p| self.worktree_full(p).is_some())
                        {
                            "the project worktree cap is full"
                        } else if self.folders.values().any(|f| {
                            f.project == self.folders_of(i) && !self.author_room(&f.machine)
                        }) {
                            "no free session slot for the author"
                        } else {
                            "no free worktree for the author"
                        }
                    })?
                };
            for id in &folders {
                let f = self.folders.get(id).ok_or("the worktree is missing")?;
                if !f.ready_for(&i.id) {
                    self.check_room(&Effect::Prepare {
                        issue: i.id.clone(),
                        folder: id.clone(),
                    })?;
                }
            }
            Some(
                folders
                    .into_iter()
                    .next()
                    .ok_or("no worktree for the author")?,
            )
        } else {
            if i.stage != Stage::Refining
                && self
                    .issues
                    .values()
                    .filter(|other| {
                        other.group.as_ref() == Some(&group.id) && other.stage == Stage::Refining
                    })
                    .count()
                    >= group.refining_at_once
            {
                return Err("the group has no free refiner slot".into());
            }
            None
        };
        self.check_room(&Effect::StartAgent {
            group: group.id.clone(),
            role,
            issue: i.id.clone(),
            folder,
        })
    }

    pub(super) fn check_room(&self, effect: &Effect) -> Result<(), String> {
        if self.waits_for_disk(effect) {
            return Err("the machine is low on disk space".into());
        }
        if self.waits_for_slot(effect) {
            return Err(if matches!(effect, Effect::Prepare { .. }) {
                "no free setup command slot"
            } else {
                "no free session slot on an eligible machine"
            }
            .into());
        }
        Ok(())
    }

    pub(crate) fn offer_requested(&self, id: &IssueId, out: &mut Vec<Effect>) {
        let i = &self.issues[id];
        let Some(request) = &i.selection.start else {
            return;
        };
        if request.discussion.is_some() {
            return;
        }
        if request.review() {
            self.offer_review_request(i, out);
            return;
        }
        if request.merge() {
            self.offer_merge_request(i, out);
            return;
        }
        let Some(role) = request.role else { return };
        let Some(group) = &i.group else { return };
        if matches!(i.stage, Stage::New | Stage::Ready) {
            return;
        }
        out.retain(|e| match e {
            Effect::RequestFix { issue, .. }
            | Effect::StartAgent {
                issue,
                role: Role::Author | Role::Refiner,
                ..
            } => issue != id,
            _ => true,
        });
        if request.recipient.is_some() {
            out.push(Effect::RequestFix {
                issue: id.clone(),
                points: i.fix.clone(),
            });
        } else if role == Role::Author {
            out.extend(self.author_start(group, id));
        } else {
            out.push(Effect::StartAgent {
                group: group.clone(),
                issue: id.clone(),
                role,
                folder: None,
            });
        }
    }

    pub fn request_permits(&self, i: &Issue, e: &Effect) -> bool {
        let Some(r) = &i.selection.start else {
            return true;
        };
        if r.review() {
            return self.review_permits(i, r, e);
        }
        if r.merge() && matches!(e, Effect::Merge { .. } | Effect::RunMergeCheck { .. }) {
            return self.merge_permits(i, r);
        }
        let Some(target) = r.role else { return true };
        let matches = match e {
            Effect::RequestFix { points, .. } => {
                r.recipient.is_some()
                    && i.to_tell() == Some(target)
                    && !i.told
                    && *points == i.fix
                    && self.running(&i.id, target).map(|a| &a.id) == r.recipient.as_ref()
            }
            Effect::StartAgent { role, .. } if *role == target => {
                r.recipient.is_none() && self.running(&i.id, target).is_none()
            }
            Effect::Prepare { .. } | Effect::ReadIssueBranches { .. } => {
                r.recipient.is_none() && target == Role::Author
            }
            _ => return true,
        };
        matches
            && !self.paused(i)
            && self.stopped_by(&i.id).is_none()
            && self.start_group(i, target).is_ok()
    }

    pub(crate) fn expire_changed_commands(
        &mut self,
        project: &ProjectId,
        out: &mut Vec<Effect>,
        pass: &mut Pass,
    ) {
        let mut changed = Vec::new();
        for i in self.issues.values() {
            if let Some(request) = &i.selection.start
                && let Some(target) = &request.command
                && target.project == *project
            {
                let due = match &target.input {
                    CommandInput::Merged(_) => self.after_merge_start(i, &request.stage).ok(),
                    _ => {
                        let flow = self.latest_flow(&i.id, project);
                        flow.stage_by_name(&request.stage)
                            .filter(|_| flow.before_merge(&request.stage))
                            .and_then(|stage| self.before_merge_start(i, &flow, stage).ok())
                    }
                };
                if due.is_none_or(|c| {
                    c.project != target.project || c.run != target.run || c.input != target.input
                }) {
                    changed.push(i.id.clone());
                }
            }
        }
        for id in changed {
            let i = self.issues.get_mut(&id).unwrap();
            i.selection.start = None;
            if i.pending_command().is_some_and(|c| c.step.is_none()) {
                pass.reopened(&id);
                self.refresh_pending(&id, out, pass);
            }
        }
    }

    pub(crate) fn update_requests(&mut self, event: &Event, effects: &[Effect], pass: &mut Pass) {
        if matches!(event, Event::StageStartRequested { .. }) {
            return;
        }
        let id = match event {
            Event::IssueSynced { issue, .. } => issue.clone(),
            _ => match self.stream(event) {
                Stream::Issue(id) => id,
                _ => return,
            },
        };
        let Some(i) = self.issues.get_mut(&id) else {
            return;
        };
        i.forget_obsolete_pulls();
        let i = &self.issues[&id];
        if i.selection
            .start
            .as_ref()
            .is_some_and(|r| r.discussion.is_some())
        {
            return;
        }
        let replaced = effects
            .iter()
            .any(|e| matches!(e,Effect::RequestFix{issue,..} if issue == &id))
            && !matches!(
                event,
                Event::WorkflowSet { .. } | Event::WorkflowRenamed { .. }
            );
        if i.selection.start.as_ref().is_some_and(StageStart::review) && !replaced {
            self.update_review_request(&id, event, pass);
            return;
        }
        if i.merge_request().is_some() && !replaced {
            self.update_merge_request(&id, event, pass);
            return;
        }
        let expired = i.selection.start.as_ref().is_some_and(|r| {
            if let Some(command) = &r.command {
                return i.round != r.round
                    || i.flow.as_ref().map_or(0, |f| f.generation) != r.execution
                    || self.stopped_by(&id).is_some()
                    || i.stage == Stage::Done
                    || matches!(event, Event::Moved { .. } | Event::StageMoved { .. })
                    || !i.command_matches(command, &r.stage);
            }
            let Some(role) = r.role else { return true };
            i.round != r.round
                || i.flow.as_ref().map_or(0, |f| f.generation) != r.execution
                || i.selection.fixes != r.fix
                || self.stopped_by(&id).is_some()
                || matches!(
                    i.stage,
                    Stage::Done | Stage::New | Stage::Ready | Stage::Merging
                )
                || matches!(event, Event::Moved { .. } | Event::StageMoved { .. })
                || match &r.recipient {
                    Some(a) => {
                        i.told
                            || i.to_tell() != Some(role)
                            || self
                                .running(&id, role)
                                .is_none_or(|live| live.id != *a || self.replaced(live))
                    }
                    None => {
                        matches!(event,Event::AgentStarted{role: started,..} if *started == role)
                    }
                }
        });
        if replaced || expired {
            let i = self.issues.get_mut(&id).unwrap();
            if replaced {
                i.selection.fixes += 1;
                i.tells_from = self.applied;
            }
            i.selection.start = None;
            pass.reopened(&id);
        }
    }
}
