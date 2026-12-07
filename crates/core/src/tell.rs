//! Messages between the agents of one issue (`temet-work tell`): its refiner,
//! author, reviewer and arbiter ask each other what they need to know, answer,
//! and say what they changed. A message moves no stage. The runner part types
//! it into the recipient's terminal once its turn ends; when the role has no
//! agent running and its issue's stage needs none, the session of its last
//! agent is resumed with the message as its first prompt, and that agent is
//! stopped once its turn ends with no message waiting for it. Agents of other
//! issues, investigators and people send none.

use crate::command::Command;
use crate::effect::Effect;
use crate::ids::{AgentId, FolderId, IssueId, MachineId};
use crate::model::{Agent, AgentState, Issue, Message, Role, Stage};
use crate::text::clean;
use crate::world::World;

/// A message may become a resumed session's first prompt, one process
/// argument. Leave room for its sender and reply instructions below the
/// same 100 KiB budget as the other briefs. Longer findings belong in notes.
const MESSAGE_BYTES: usize = 64 * 1024;

impl World {
    /// The messages sent on `issue`, oldest first.
    pub fn messages_on(&self, issue: &IssueId) -> &[Message] {
        self.issues
            .get(issue)
            .map_or(&[], |i| i.messages.as_slice())
    }

    /// Message `n` of `issue`.
    pub fn message(&self, issue: &IssueId, n: u32) -> Option<&Message> {
        self.messages_on(issue).iter().find(|m| m.n == n)
    }

    /// The messages to `role` on `issue` that have not reached an agent and
    /// still can, oldest first.
    pub fn unheard(&self, issue: &IssueId, role: Role) -> Vec<&Message> {
        self.messages_on(issue)
            .iter()
            .filter(|m| m.to == role && m.heard_by.is_none() && m.not_heard.is_none())
            .collect()
    }

    /// Whether `issue`'s stage needs an agent of `role` now, so the loop starts
    /// one when none runs: a refiner while it is refining, an author while it is
    /// worked on or fixed, or while it fixes in review what CI found on a commit
    /// pushed during the review ([`Issue::fixing_in_review`]), a reviewer in
    /// review and an arbiter with the arbiter, until the approval is in. In
    /// review the loop starts the reviewer once CI has passed on the round's
    /// change ([`World::missing`]), and a message to the reviewer waits for that
    /// one rather than resuming an earlier session.
    pub fn needs(&self, issue: &Issue, role: Role) -> bool {
        match (issue.stage, role) {
            (Stage::Refining, Role::Refiner)
            | (Stage::Working | Stage::Fixing { .. }, Role::Author) => true,
            (Stage::InReview { .. }, Role::Author) => issue.fixing_in_review(),
            (Stage::InReview { .. }, Role::Reviewer)
            | (Stage::Arbitration { .. }, Role::Arbiter) => !issue.review_ok,
            _ => false,
        }
    }

    /// The message a `tell` from `by` records, or why it is refused. Any agent
    /// working on the issue may tell the agent of another of its roles, as
    /// `choose` allows; a person, an agent of another issue and an investigator
    /// are refused. A role with no agent running whose stage needs none hears
    /// it in the resumed session of its last agent, so a tell that cannot
    /// resume that session is refused with the reason.
    pub(crate) fn tell(&self, by: Option<&AgentId>, command: &Command) -> Result<Message, String> {
        let Command::Tell { issue, role, text } = command else {
            return Err(format!("{} is not tell", command.name()));
        };
        let Some(by) = by else {
            return Err(format!(
                "tell for {issue} is for the agents that work on it: a person reads and writes \
                 notes (temet-work notes, temet-work note) or types into an agent's terminal"
            ));
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!(
                "tell for {issue} is for the agents that work on it: {by} is not an agent this \
                 daemon started"
            ));
        };
        if let Some(why) = Self::taken_off(agent, issue) {
            return Err(format!(
                "tell for {issue} is for the agents that work on it: {why}"
            ));
        }
        if agent.issue.as_ref() != Some(issue) {
            let holds = agent.issue.as_ref().map_or_else(
                || "works on no issue".to_string(),
                |i| format!("works on {i}"),
            );
            return Err(format!(
                "tell for {issue} is for the agents that work on it: {by} {holds}, and a message \
                 reaches only the agents of the sender's own issue"
            ));
        }
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        if i.stage == Stage::Done {
            return Err(format!(
                "{issue} is done, so its agents receive no new messages"
            ));
        }
        if let Some(why) = self.moved_past(agent, "tell") {
            return Err(why);
        }
        let to = Role::parse(role)?;
        if to == Role::Investigator {
            return Err(format!(
                "tell reaches the refiner, author, reviewer or arbiter of {issue}; an \
                 investigator works on no issue"
            ));
        }
        if to == agent.role {
            return Err(format!(
                "{by} is the {} of {issue}: tell another of its roles",
                to.name()
            ));
        }
        let text = clean(text).trim().to_string();
        if text.is_empty() {
            return Err(format!(
                "tell for {issue} has no text: give the message on standard input"
            ));
        }
        if text.len() > MESSAGE_BYTES {
            return Err(format!(
                "the message is {} bytes, over the {MESSAGE_BYTES} a message may hold; write the full finding as a note and send a shorter message",
                text.len()
            ));
        }
        match self.running(issue, to) {
            Some(a) if self.person_stops.contains_key(&a.id) => {
                return Err(format!(
                    "a person stopped {}, the {} of {issue}, so it is told nothing; write a note \
                     instead: temet-work note {issue} --kind finding -",
                    a.id,
                    to.name()
                ));
            }
            // It hears it once its turn ends.
            Some(_) => {}
            None if self.stopped_issues.contains_key(issue) => {
                return Err(format!(
                    "a person stopped {issue}, so no {} starts to hear a message; write a note instead: temet-work note {issue} --kind finding -",
                    to.name()
                ));
            }
            // The loop starts one, which hears it once it runs.
            None if self.needs(i, to) => {}
            None => {
                self.call_of(issue, to)?;
            }
        }
        Ok(Message {
            n: u32::try_from(self.messages_on(issue).len()).unwrap_or(u32::MAX - 1) + 1,
            issue: issue.clone(),
            from: by.clone(),
            from_role: agent.role,
            to,
            text,
            at: 0,
            heard_by: None,
            not_heard: None,
        })
    }

    /// The last agent of `role` on `issue`, whose session a message to the role
    /// resumes when no agent of it runs and its stage needs none; or why it
    /// cannot be resumed. The session is resumed where it ran, with the runtime
    /// and model it ran: its machine and work folder, or the readers' folder
    /// on the machine the issue's readers start on now.
    pub fn call_of(&self, issue: &IssueId, role: Role) -> Result<&Agent, String> {
        let refused = |why: String| {
            Err(format!(
                "no {} runs on {issue}, and {why}; write a note instead: temet-work note {issue} \
                 --kind finding -",
                role.name()
            ))
        };
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        let mut of_role: Vec<&Agent> = self
            .agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(issue) && a.role == role)
            .collect();
        of_role.sort_by_key(|a| a.started);
        let Some(last) = of_role
            .into_iter()
            .rev()
            .find(|a| !a.not_started || a.resumed_from.is_some())
        else {
            return refused("none has worked on it".to_string());
        };
        if last.unassigned {
            return refused(format!("a person took {} off it", last.id));
        }
        if self.person_stops.contains_key(&last.id) {
            return refused(format!("a person stopped {}", last.id));
        }
        if self.before_move(last) {
            return refused(format!("a person moved {issue} after {} started", last.id));
        }
        if last.not_started {
            return refused(format!(
                "the resume of {}'s session ended at once",
                last.resumed_from.as_ref().unwrap_or(&last.id)
            ));
        }
        if last.state != AgentState::Ended {
            return refused(format!("{} is still being stopped", last.id));
        }
        let Some(runtime) = &last.runtime else {
            return refused(format!("the runtime {} ran on is not known", last.id));
        };
        if let Some(c) = self.catalog.get("runtime")
            && !c.resumes.contains(runtime)
        {
            return refused(format!(
                "{} ran on {runtime}, which resumes no session",
                last.id
            ));
        }
        if last.session_id.is_none() {
            return refused(format!("the id of {}'s session is not known", last.id));
        }
        let (machine, folder) = self.call_place(i, last);
        if machine != last.machine || folder != last.folder {
            return refused(format!(
                "{} ran on {}, and a {} of {issue} would start on {machine} now",
                last.id,
                last.machine,
                role.name()
            ));
        }
        let chosen = self.chosen(&last.group, role, Some(issue));
        let same_runtime = chosen.runtime.is_none() || chosen.runtime == last.runtime;
        if !same_runtime || chosen.model != last.model {
            return refused(format!(
                "its runtime or model setting changed since {} ran",
                last.id
            ));
        }
        Ok(last)
    }

    /// Where an agent started to resume `last`'s session for a message would
    /// run: `last`'s work folder for an author, while it is still a folder of
    /// this daemon's, else the readers' folder of the issue's project.
    fn call_place(&self, issue: &Issue, last: &Agent) -> (MachineId, Option<FolderId>) {
        match last
            .folder
            .as_ref()
            .and_then(|f| self.folders.get(f).map(|x| (f, x)))
        {
            Some((id, f)) => (f.machine.clone(), Some(id.clone())),
            None if last.role == Role::Author => (MachineId::new(crate::world::LOCAL), None),
            None => (self.reader_place(issue, last.role).0, None),
        }
    }

    /// The session the next agent of `role` on `issue` resumes to hear the
    /// messages waiting for the role, when none of it runs and its stage needs
    /// none; its first prompt holds the oldest message, and the rest queue
    /// for later turns, keeping the first prompt within its byte budget. `None`
    /// when there is no such message, or the session cannot be resumed where
    /// the agent is to start (`machine`, `folder`).
    pub fn call_resume(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
    ) -> Option<crate::launch::Resume> {
        let i = self.issues.get(issue)?;
        if self.needs(i, role) || self.running(issue, role).is_some() {
            return None;
        }
        let mut unheard = self.unheard(issue, role);
        unheard.truncate(1);
        if unheard.is_empty() {
            return None;
        }
        let last = self.call_of(issue, role).ok()?;
        if &last.machine != machine || last.folder.as_ref() != folder {
            return None;
        }
        Some(crate::launch::Resume {
            from: last.id.clone(),
            session_id: last.session_id.clone()?,
            message: crate::brief::called(role, i, &unheard),
            messages: unheard.iter().map(|m| m.n).collect(),
        })
    }

    /// What delivers the messages waiting on `issue`: each to its role's
    /// running agent, typed once its turn ends; for a role with none running
    /// whose stage needs none, the start that resumes its last agent's session
    /// to hear them. A role its stage needs gets its agent from the loop, which
    /// hears them once it runs. Nothing goes to an agent a person stopped or
    /// to one a person moved here that has not had its brief, nor on a done or
    /// paused issue.
    pub(crate) fn deliveries(&self, issue: &IssueId) -> Vec<Effect> {
        let Some(i) = self.issues.get(issue) else {
            return Vec::new();
        };
        if i.stage == Stage::Done || self.paused(i) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let unheard = self.unheard(issue, role);
            if unheard.is_empty() {
                continue;
            }
            match self.running(issue, role) {
                Some(a) if !self.person_stops.contains_key(&a.id) && !a.awaits_brief() => {
                    out.extend(unheard.iter().map(|m| Effect::Tell {
                        agent: a.id.clone(),
                        issue: issue.clone(),
                        message: m.n,
                    }));
                }
                Some(_) => {}
                None if self.needs(i, role) || self.stopped_issues.contains_key(issue) => {}
                None => {
                    if let Ok(last) = self.call_of(issue, role) {
                        out.push(Effect::StartAgent {
                            group: last.group.clone(),
                            role,
                            issue: issue.clone(),
                            folder: last.folder.clone(),
                        });
                    }
                }
            }
        }
        out
    }

    /// [`Self::deliveries`] for every issue, after each batch: a message whose
    /// delivery was lost to a restart, or whose agent ended before it arrived,
    /// is sent again.
    pub(crate) fn deliveries_again(&self) -> Vec<Effect> {
        self.issues
            .values()
            .filter(|i| !i.messages.is_empty())
            .flat_map(|i| self.deliveries(&i.id))
            .collect()
    }

    /// Whether `agent` waits on an answer from another agent of its issue: a
    /// message it sent has had no message back from that role that reached it,
    /// and the agent of that role is working. Nothing reminds it meanwhile
    /// ([`Self::reminds`]); once the answer reaches it, or the one it asked
    /// stops working, its reminders start again.
    pub fn awaits_answer(&self, agent: &Agent) -> bool {
        let Some(issue) = &agent.issue else {
            return false;
        };
        let messages = self.messages_on(issue);
        messages.iter().filter(|q| q.from == agent.id).any(|q| {
            let answered = messages.iter().any(|r| {
                r.n > q.n
                    && r.from_role == q.to
                    && r.to == agent.role
                    && r.heard_by.as_ref() == Some(&agent.id)
            });
            !answered
                && self
                    .running(issue, q.to)
                    .is_some_and(|b| matches!(b.state, AgentState::Working { .. }))
        })
    }

    /// Reminders pause while another agent works on the answer. The issue
    /// still waits for this agent's step, so a crash retains its normal
    /// retry accounting and can resume the session.
    pub fn reminds(&self, agent: &Agent) -> bool {
        self.waiting_on(agent) && !self.awaits_answer(agent)
    }

    /// Whether `agent`, started to hear a message ([`Agent::called`]), has done
    /// what it was started for: its turn on the last message that reached it
    /// has ended, no message waits for it, and its issue's stage still needs
    /// no agent of its role. The loop stops it.
    pub fn call_over(&self, agent: &Agent) -> bool {
        agent.called
            && agent.state == AgentState::Idle
            && agent.worked_since_heard
            && agent.issue.as_ref().is_some_and(|id| {
                self.issues
                    .get(id)
                    .is_some_and(|i| !self.needs(i, agent.role))
                    && self.unheard(id, agent.role).is_empty()
            })
    }
}

#[cfg(test)]
#[path = "tell_tests.rs"]
pub(crate) mod tests;
