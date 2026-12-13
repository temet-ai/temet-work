//! A person's `assign` and `unassign` (`docs/commands.md`, "Assigning an agent"):
//! which agent a person may put on which issue, and what an accepted one does to
//! the agents of both issues.

use crate::brief;
use crate::effect::Effect;
use crate::ids::{AgentId, IssueId};
use crate::model::{AgentState, Issue, Role, Stage};
use crate::text::stage;
use crate::world::World;

impl World {
    /// The role `issue`'s stage needs an agent of now: a refiner, an author, a
    /// reviewer once CI has passed on the round's change, or an arbiter. None
    /// for any other stage.
    pub fn stage_needs(issue: &Issue) -> Option<Role> {
        match issue.stage {
            Stage::Refining => Some(Role::Refiner),
            Stage::Working | Stage::Fixing { .. } => Some(Role::Author),
            Stage::InReview { .. } if issue.fixing_in_review() => Some(Role::Author),
            Stage::InReview { .. } | Stage::Arbitration { .. } if issue.review_ok => None,
            Stage::InReview { .. }
                if !issue.in_pre_worktree_review() && issue.checks_ok != Some(true) =>
            {
                None
            }
            Stage::InReview { .. } => Some(Role::Reviewer),
            Stage::Arbitration { .. } => Some(Role::Arbiter),
            _ => None,
        }
    }

    /// `agent`'s issue now, when a person may assign it to `issue`, which must not be paused and must
    /// need its role; why not otherwise. The agent must be a running refiner, reviewer or arbiter this
    /// daemon started, of `issue`'s group, on another issue of the same project, not unassigned from it.
    pub fn assignment(&self, issue: &IssueId, agent: &AgentId) -> Result<IssueId, String> {
        let Some(a) = self.agents.get(agent) else {
            return Err(format!("{agent} is not an agent this daemon started"));
        };
        if a.discussion.is_some() {
            return Err("a discussion cannot be assigned".into());
        }
        if a.state == AgentState::Ended {
            return Err(format!(
                "{agent} has ended; only a running agent is assigned"
            ));
        }
        match a.role {
            Role::Author => {
                let author = self
                    .running(issue, Role::Author)
                    .map_or_else(|| "AUTHOR".to_string(), |a| a.id.to_string());
                return Err(format!(
                    "{agent} is an author, and an author is not assigned: it holds its issue's \
                     work folders and may be mid-edit in them, so moving it would leave two \
                     authors in one folder. Unassigning an issue's author starts a fresh one in \
                     its folders: temet-work unassign {issue} {author}"
                ));
            }
            Role::Investigator | Role::Analyst => {
                return Err(format!(
                    "{agent} is {} {}, which works for its group on no issue, so it is not \
                     assigned to one",
                    article(a.role),
                    a.role.name()
                ));
            }
            Role::Refiner | Role::Reviewer | Role::Arbiter => {}
        }
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        let Some(from) = a.issue.clone() else {
            return Err(format!("{agent} works on no issue"));
        };
        if a.unassigned {
            return Err(format!(
                "{agent} was unassigned from {from} by a person and is being stopped; assign a \
                 running agent that works on an issue"
            ));
        }
        if from == *issue {
            return Err(format!("{agent} is on {issue} already"));
        }
        if i.group.as_ref() != Some(&a.group) {
            let theirs = i.group.as_ref().map_or_else(
                || "is taken by no group".to_string(),
                |g| format!("is {g}'s"),
            );
            return Err(format!(
                "{agent} is of group {}, and {issue} {theirs}: an agent is assigned only within \
                 its own group",
                a.group
            ));
        }
        if from.project != issue.project {
            return Err(format!(
                "{agent} works on {from}, of project {}, and {issue} is of {}: an agent is \
                 assigned only within the project it works in",
                from.project, issue.project
            ));
        }
        if self.paused(i) {
            return Err(if self.held {
                format!(
                    "{issue} is paused while the daemon is held, and no work starts on it until \
                     a person resumes the daemon"
                )
            } else {
                format!(
                    "{issue} is paused: it left its group's scope, and no work starts on it until \
                     it is back"
                )
            });
        }
        match Self::stage_needs(i) {
            Some(role) if role == a.role => Ok(from),
            Some(role) => Err(format!(
                "{issue} is {}, so it needs {} {} now, not {} {}",
                stage(i.stage),
                article(role),
                role.name(),
                article(a.role),
                a.role.name()
            )),
            None if matches!(i.stage, Stage::InReview { .. })
                && !i.review_ok
                && i.checks_ok != Some(true) =>
            {
                Err(format!(
                    "{issue} is {}, and its code is reviewed only once CI has passed on it, so \
                     no {} is assigned to it before then",
                    stage(i.stage),
                    a.role.name()
                ))
            }
            None => Err(format!(
                "{issue} is {} and needs no agent now, so no {} is assigned to it",
                stage(i.stage),
                a.role.name()
            )),
        }
    }

    /// The agents a person may assign to `issue` now, by [`World::assignment`],
    /// in agent order.
    pub fn assignable(&self, issue: &IssueId) -> Vec<AgentId> {
        let Some(role) = self.issues.get(issue).and_then(Self::stage_needs) else {
            return Vec::new();
        };
        self.agents
            .values()
            .filter(|a| a.role == role && a.state != AgentState::Ended && !a.unassigned)
            .filter(|a| self.assignment(issue, &a.id).is_ok())
            .map(|a| a.id.clone())
            .collect()
    }

    /// Why a person may not unassign `agent` from `issue`: it is not an agent
    /// this daemon started, has ended, is an investigator, is not on `issue`,
    /// or was unassigned from it already. It works on a paused issue too.
    pub fn unassignment(&self, issue: &IssueId, agent: &AgentId) -> Result<(), String> {
        let Some(a) = self.agents.get(agent) else {
            return Err(format!("{agent} is not an agent this daemon started"));
        };
        if a.discussion.is_some() {
            return Err("stop the discussion to end it".into());
        }
        if a.state == AgentState::Ended {
            return Err(format!("{agent} has ended; there is nothing to unassign"));
        }
        if a.role == Role::Investigator {
            return Err(format!(
                "{agent} is an investigator, which works for its group on no issue, so it is not \
                 unassigned from one"
            ));
        }
        if !self.issues.contains_key(issue) {
            return Err(format!("there is no issue {issue}"));
        }
        if a.issue.as_ref() == Some(issue) && a.unassigned {
            return Err(format!(
                "{agent} was unassigned from {issue} already and is being stopped"
            ));
        }
        match a.issue.as_ref() {
            Some(on) if on == issue => Ok(()),
            Some(on) if a.unassigned => Err(format!(
                "{agent} is not on {issue}: it was unassigned from {on} and is being stopped"
            )),
            Some(on) => Err(format!("{agent} is not on {issue}; it works on {on}")),
            None => Err(format!("{agent} is not on {issue}; it works on no issue")),
        }
    }

    /// Whether an agent of `role` a person took off `issue` still runs. No fresh
    /// agent of that role starts on the issue until it has ended.
    pub fn stopping(&self, issue: &IssueId, role: Role) -> bool {
        self.agents.values().any(|a| {
            a.issue.as_ref() == Some(issue)
                && a.role == role
                && a.unassigned
                && a.state != AgentState::Ended
        })
    }

    /// Whether `effect` would start a fresh agent on an issue while an agent of
    /// its role that a person took off the issue still runs ([`World::stopping`]).
    /// The loop drops it; [`World::missing`] asks again once that one has ended.
    pub(crate) fn waits_for_unassigned(&self, effect: &Effect) -> bool {
        let (issue, role) = match effect {
            Effect::StartAgent { issue, role, .. } => (issue, *role),
            Effect::StartReview { issue, .. } if self.running(issue, Role::Reviewer).is_none() => {
                (issue, Role::Reviewer)
            }
            _ => return false,
        };
        self.stopping(issue, role)
    }

    /// What a person's accepted assign of `agent` from `from` to `issue` does: the agent `issue` had
    /// in that role is stopped, `agent` moves to `issue` with its terminal and is sent the brief, and
    /// `from` gets a fresh agent of the role at once when its stage needs one.
    pub(crate) fn assign(
        &mut self,
        issue: &IssueId,
        agent: &AgentId,
        from: &IssueId,
        out: &mut Vec<Effect>,
    ) {
        let Some(role) = self
            .agents
            .get(agent)
            .filter(|a| a.works_on(from))
            .map(|a| a.role)
        else {
            return;
        };
        if !self.issues.contains_key(issue) || issue == from {
            return;
        }
        if let Some(old) = self.issues.get_mut(from) {
            old.lose_recipient(role, "recipient moved to another issue");
        }
        let flow = self.issues[issue].flow.as_ref();
        let target = (role == Role::Reviewer)
            .then(|| self.next_unstarted_seat(issue, &[]))
            .flatten();
        let stage = target
            .as_ref()
            .map(|(s, _, _)| s.clone())
            .or_else(|| flow.map(|f| f.stage.clone()));
        let generation = flow.and_then(|f| f.execution(stage.as_deref()?));
        let seat = target.map(|(_, _, seat)| seat).or_else(|| {
            let review = flow?.review.as_ref().filter(|_| role == Role::Reviewer)?;
            review.seats.iter().find(|s| !review.seat_done(s)).cloned()
        });
        let had: Vec<AgentId> = self
            .agents
            .values()
            .filter(|a| {
                a.id != *agent
                    && a.role == role
                    && a.works_on(issue)
                    && a.stage == stage
                    && a.seat == seat
            })
            .map(|a| a.id.clone())
            .collect();
        for id in &had {
            self.unassign(id, out);
        }
        if let Some(a) = self.agents.get_mut(agent) {
            a.issue = Some(issue.clone());
            a.stage.clone_from(&stage);
            a.execution = generation;
            a.seat.clone_from(&seat);
            a.moved_from = Some(from.clone());
            a.assigned_at = Some(self.applied);
            a.briefed = false;
        }
        if role == Role::Reviewer
            && let Some(i) = self.issues.get_mut(issue)
        {
            if let Some(rev) = i
                .flow
                .as_mut()
                .and_then(|f| f.review_mut(stage.as_deref()?))
                && let Some(seat) = seat
            {
                rev.seat_state.entry(seat).or_default().told = false;
            }
            i.told = false;
        }
        out.push(Effect::Brief {
            agent: agent.clone(),
            issue: issue.clone(),
        });
        let others = self
            .agents
            .values()
            .any(|a| a.role == role && a.works_on(from));
        if let Some(f) = self.issues.get(from)
            && !others
            && Self::stage_needs(f) == Some(role)
            && let Some(group) = f.group.clone()
        {
            out.push(match (role, f.stage) {
                (Role::Reviewer, Stage::InReview { round }) => Effect::StartReview {
                    issue: from.clone(),
                    round,
                },
                _ => Effect::StartAgent {
                    group,
                    role,
                    issue: from.clone(),
                    folder: None,
                },
            });
        }
    }

    /// Takes `agent` off its issue and asks for its stop, unless it has ended
    /// or was taken off already.
    pub(crate) fn unassign(&mut self, agent: &AgentId, out: &mut Vec<Effect>) {
        if let Some(a) = self.agents.get_mut(agent)
            && a.state != AgentState::Ended
            && !a.unassigned
        {
            if let Some(i) = a.issue.as_ref().and_then(|id| self.issues.get_mut(id)) {
                i.lose_recipient(a.role, "a person unassigned the recipient");
            }
            a.unassigned = true;
            out.push(Effect::StopAgent {
                agent: agent.clone(),
            });
        }
    }

    /// The brief for its issue reached a moved agent: a moved reviewer has heard
    /// its round, so its verdict is taken from now on.
    pub(crate) fn briefed(&mut self, agent: &AgentId, issue: &IssueId) {
        let Some(a) = self
            .agents
            .get_mut(agent)
            .filter(|a| a.works_on(issue) && a.assigned())
        else {
            return;
        };
        a.briefed = true;
        if a.role == Role::Reviewer
            && let Some(i) = self.issues.get_mut(issue)
            && matches!(i.stage, Stage::InReview { .. })
        {
            if let Some(rev) = i
                .flow
                .as_mut()
                .and_then(|f| f.review_mut(a.stage.as_deref()?))
                && let Some(seat) = a.seat.clone()
            {
                rev.seat_state.entry(seat).or_default().told = true;
                i.sync_review();
            } else {
                i.told = true;
            }
        }
    }

    /// A [`Effect::Brief`] for each running agent a person moved whose brief has
    /// not reached it, in agent order.
    pub(crate) fn briefs_again(&self) -> Vec<Effect> {
        self.agents
            .values()
            .filter(|a| a.awaits_brief())
            .filter_map(|a| {
                Some(Effect::Brief {
                    agent: a.id.clone(),
                    issue: a.issue.clone()?,
                })
            })
            .collect()
    }

    /// What a running agent a person moved is sent: a line saying who moved it
    /// and where, then the brief a fresh agent of its role on its new issue
    /// would start with. `None` for an agent no person moved.
    pub fn moved_brief(&self, agent: &AgentId) -> Option<String> {
        self.moved_prompt(agent).map(|p| p.text())
    }

    pub fn moved_prompt(&self, agent: &AgentId) -> Option<crate::prompt::Prompt> {
        let a = self.agents.get(agent)?;
        let from = a.moved_from.as_ref()?;
        let i = self.issues.get(a.issue.as_ref()?)?;
        let line = format!(
            "A person moved you from {from} to {issue}: you work on {issue} now, and your commands \
             for {from} are refused from here on. Leave {from} as it is. Your brief for {issue} \
             follows.\n\n",
            issue = i.id
        );
        let heard: Vec<_> = self
            .brief_notes_for(&i.id, a.role)
            .into_iter()
            .cloned()
            .collect();
        Some(
            brief::moved_prompt(
                &line,
                a.role,
                i,
                self.source_name(&i.id),
                &self.area_repos(&i.id),
                &self.reads_of(a),
                &self.pulled(i),
                &brief::Rules {
                    own: &self.brief_notes_for_stage(
                        &i.id,
                        &self.repos_of(i),
                        a.role,
                        a.stage.as_deref(),
                        a.seat.as_deref(),
                    ),
                    kept: &self.rules_for(&i.id, &a.group),
                    heard: &heard,
                },
                (
                    self.evidence(i, a.role, a.stage.as_deref(), &heard),
                    self.prompt_limit(&i.id),
                ),
            )
            .with_heads(self, i),
        )
    }
}

/// "a" or "an" before a role's name.
fn article(role: Role) -> &'static str {
    match role {
        Role::Author | Role::Arbiter | Role::Investigator | Role::Analyst => "an",
        Role::Refiner | Role::Reviewer => "a",
    }
}
