//! Messages between the agents of one issue (`temet-work tell`). A message moves
//! no stage; it is taken by a working recipient ([`World::hear`]), else typed once
//! its turn ends, or resumes the role's last session when none runs.

pub(crate) use temet_work_model::tell::PAGE;
use temet_work_model::tell::{HEAR_BYTES, MESSAGE_BYTES, SEPARATOR};

use crate::command::Command;
use crate::effect::Effect;
use crate::ids::{AgentId, FolderId, IssueId, MachineId};
use crate::model::{Agent, AgentState, Issue, Message, PeerMessage, Role, Stage};
use crate::text::clean;
use crate::world::World;

impl World {
    pub(crate) fn for_reader(&self, m: &Message, a: &Agent) -> bool {
        let Some(c) = &m.change else { return true };
        let original = self.agents.get(&c.reader);
        let session = c.session.as_ref().or_else(|| original?.session_id.as_ref());
        a.issue.as_ref() == Some(&m.issue)
            && a.role == m.to
            && (if a.id == c.reader {
                session.is_none() || a.session_id.as_ref() == session
            } else {
                session.is_some()
                    && session == a.session_id.as_ref()
                    && original.is_some_and(|o| o.machine == a.machine && o.runtime == a.runtime)
                    && a.resumed_from.is_some()
            })
    }

    fn live_reader(&self, m: &Message) -> Option<&Agent> {
        let i = self.issues.get(&m.issue)?;
        let c = m.change.as_ref()?;
        self.agents
            .get(&c.reader)
            .into_iter()
            .chain(self.running(&m.issue, m.to))
            .find(|a| {
                a.works_on(&m.issue)
                    && self.for_reader(m, a)
                    && !self.before_move(a)
                    && self.agent_is_active_for_stage(a, i)
            })
    }

    pub fn may_deliver(&self, m: &Message, id: &AgentId) -> bool {
        m.heard_by.is_none()
            && m.not_heard.is_none()
            && (m.change.is_none()
                || self.live_reader(m).is_some_and(|a| {
                    &a.id == id
                        && !a.awaits_brief()
                        && !self.person_stops.contains_key(id)
                        && !self.stopped_issues.contains_key(&m.issue)
                        && self
                            .issues
                            .get(&m.issue)
                            .is_some_and(|i| i.stage != Stage::Done && !self.paused(i))
                }))
    }

    pub(crate) fn change_failure(&self, m: &Message) -> Option<crate::Event> {
        let c = m.change.as_ref()?;
        if m.heard_by.is_some() || m.not_heard.is_some() {
            return None;
        }
        let i = self.issues.get(&m.issue)?;
        let why = if i.stage == Stage::Done {
            "the issue is done".to_string()
        } else if self.stopped_issues.contains_key(&m.issue)
            || self.person_stops.contains_key(&c.reader)
        {
            "a person stopped the issue or reader".into()
        } else if self.paused(i) || self.live_reader(m).is_some() {
            return None;
        } else if self.running(&m.issue, m.to).is_some() {
            format!("{}'s session was replaced", c.reader)
        } else {
            match self.call_of(&m.issue, m.to) {
                Ok(last) if self.for_reader(m, last) => return None,
                Ok(_) => format!(
                    "{}'s session is no longer the one that can resume",
                    c.reader
                ),
                Err(why) => why,
            }
        };
        Some(crate::Event::MessageNotHeard {
            issue: m.issue.clone(),
            message: m.n,
            why,
        })
    }

    pub(crate) fn failed_changes(&self) -> Vec<crate::Event> {
        self.issues
            .values()
            .filter(|i| {
                !i.messages.is_empty() && self.holds_claim(&crate::Stream::Issue(i.id.clone()))
            })
            .flat_map(|i| &i.messages)
            .filter_map(|m| self.change_failure(m))
            .collect()
    }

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
        let Some(i) = self.issues.get(issue) else {
            return Vec::new();
        };
        if !i.peers.is_empty() {
            return i
                .peers
                .pending
                .iter()
                .map(|&pos| &i.messages[pos])
                .filter(|m| m.to == role)
                .collect();
        }
        i.messages
            .iter()
            .filter(|m| m.to == role && m.heard_by.is_none() && m.not_heard.is_none())
            .collect()
    }

    /// The messages `agent` takes while its turn goes on, oldest first: those waiting for
    /// its role, up to [`HEAR_BYTES`] of the text it would be typed. None for an agent a
    /// person stopped, one not yet briefed, or one that no longer works on a live issue.
    pub fn hear(&self, agent: &Agent) -> Vec<&Message> {
        let Some(issue) = agent.issue.as_ref() else {
            return Vec::new();
        };
        let Some(i) = self.issues.get(issue) else {
            return Vec::new();
        };
        let reaches = agent.discussion.is_none()
            && i.stage != Stage::Done
            && !self.paused(i)
            && !self.person_stops.contains_key(&agent.id)
            && !agent.awaits_brief()
            && Self::taken_off(agent, issue).is_none()
            && self
                .running(issue, agent.role)
                .is_some_and(|a| a.id == agent.id);
        if !reaches {
            return Vec::new();
        }
        let mut used = 0;
        let mut taken = Vec::new();
        for m in self.unheard(issue, agent.role) {
            if m.change.is_some() {
                continue;
            }
            used += crate::brief::told_on(i, m).len() + SEPARATOR.len();
            if used > HEAR_BYTES {
                break;
            }
            taken.push(m);
        }
        taken
    }

    /// The text of `messages`, as it is shown to an agent that takes them.
    pub fn heard_text(&self, messages: &[&Message]) -> String {
        let texts: Vec<String> = messages
            .iter()
            .filter_map(|m| Some(crate::brief::told_on(self.issues.get(&m.issue)?, m)))
            .collect();
        texts.join(SEPARATOR)
    }

    /// Whether `issue`'s stage needs an agent of `role` now: a refiner while refining, an author
    /// while worked on or fixed, and in review while [`Issue::fixing_in_review`]; a reviewer in
    /// review and an arbiter with the arbiter, each only until the approval is in.
    pub fn needs(&self, issue: &Issue, role: Role) -> bool {
        crate::lifecycle::demand(issue, role) == crate::lifecycle::Demand::Needed
    }

    /// The message a `tell` from `by` records, or why it is refused. Only an
    /// agent working on the issue may tell another of its roles, and a tell
    /// that needs a session it cannot resume is refused with the reason.
    pub(crate) fn tell(&self, by: Option<&AgentId>, command: &Command) -> Result<Message, String> {
        let name = command.name();
        let (issue, text) = match command {
            Command::Tell { issue, text, .. }
            | Command::Ask { issue, text, .. }
            | Command::Answer { issue, text, .. } => (issue, text),
            _ => return Err(format!("{name} sends no message")),
        };
        let Some(by) = by else {
            return Err(format!(
                "{name} for {issue} is for the agents that work on it: a person reads and writes \
                 notes (temet-work notes, temet-work note) or types into an agent's terminal"
            ));
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!(
                "{name} for {issue} is for the agents that work on it: {by} is not an agent this \
                 daemon started"
            ));
        };
        if let Some(why) = Self::taken_off(agent, issue) {
            return Err(format!(
                "{name} for {issue} is for the agents that work on it: {why}"
            ));
        }
        if agent.issue.as_ref() != Some(issue) {
            let holds = agent.issue.as_ref().map_or_else(
                || "works on no issue".to_string(),
                |i| format!("works on {i}"),
            );
            return Err(format!(
                "{name} for {issue} is for the agents that work on it: {by} {holds}, and a message \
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
        if let Some(why) = self.moved_past(agent, name) {
            return Err(why);
        }
        if !matches!(command, Command::Tell { .. })
            && (agent.awaits_brief()
                || !agent.works_on(issue)
                || !self.agent_is_active_for_stage(agent, i)
                || !matches!(
                    agent.role,
                    Role::Author | Role::Refiner | Role::Reviewer | Role::Arbiter
                ))
        {
            return Err(format!("{by} is not active on {issue}"));
        }
        let (to, peer) = match command {
            Command::Tell { role, .. } => (Role::parse(role)?, None),
            Command::Ask { role, .. } => {
                let role = Role::parse(role)?;
                if !matches!(role, Role::Author | Role::Refiner | Role::Reviewer) {
                    return Err(format!(
                        "ask a refiner, author or reviewer on {issue}. For a ruling use temet-work arbitrate {issue} -"
                    ));
                }
                let n =
                    u32::try_from(i.peers.entries.len() + 1).map_err(|_| "too many questions")?;
                (role, Some(PeerMessage::Question(n)))
            }
            Command::Answer { question, .. } => {
                let q = question
                    .checked_sub(1)
                    .and_then(|n| i.peers.entries.get(n as usize))
                    .ok_or_else(|| format!("no peer question {question} on {issue}"))?;
                if q.answer.is_some() || q.closed.is_some() {
                    return Err(format!("question {question} on {issue} is closed"));
                }
                let asked = &i.messages[q.question];
                if asked.to != agent.role {
                    return Err(format!(
                        "only the {} may answer question {question} on {issue}",
                        asked.to.name()
                    ));
                }
                (asked.from_role, Some(PeerMessage::Answer(*question)))
            }
            _ => unreachable!(),
        };
        if to == Role::Investigator {
            return Err(format!(
                "tell reaches the refiner, author, reviewer or arbiter of {issue}; an \
                 investigator works on no issue"
            ));
        }
        if to == agent.role {
            return Err(format!(
                "{by} is the {} of {issue}: {name} another of its roles",
                to.name()
            ));
        }
        let text = clean(text).trim().to_string();
        if text.is_empty() {
            return Err(format!(
                "{name} for {issue} has no text: give the message on standard input"
            ));
        }
        let limit = if peer.is_some() {
            8 * 1024
        } else {
            MESSAGE_BYTES
        };
        if text.len() > limit {
            return Err(format!(
                "the message is {} bytes, over the {limit} a message may hold; write the full finding as a note and send a shorter message",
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
            Some(_) => {}
            None if self.stopped_issues.contains_key(issue) => {
                return Err(format!(
                    "a person stopped {issue}, so no {} starts to hear a message; write a note instead: temet-work note {issue} --kind finding -",
                    to.name()
                ));
            }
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
            change: None,
            not_heard: None,
            peer,
        })
    }

    /// The last agent of `role` on `issue`, whose session a message to the role
    /// resumes when no agent of it runs and its stage needs none, or why it cannot be resumed
    /// where it ran: its machine, work folder, runtime and model, or the readers' folder.
    pub fn call_of(&self, issue: &IssueId, role: Role) -> Result<&Agent, String> {
        self.resume_source(issue, role, false)
    }

    pub(crate) fn resume_source(
        &self,
        issue: &IssueId,
        role: Role,
        by_person: bool,
    ) -> Result<&Agent, String> {
        let last = self
            .agents
            .values()
            .filter(|a| {
                a.issue.as_ref() == Some(issue)
                    && a.role == role
                    && a.discussion.is_none()
                    && (!a.not_started || a.resumed_from.is_some())
            })
            .max_by_key(|a| a.started);
        self.check_source(issue, role, by_person, last)
    }

    pub(crate) fn check_source<'a>(
        &self,
        issue: &IssueId,
        role: Role,
        by_person: bool,
        last: Option<&'a Agent>,
    ) -> Result<&'a Agent, String> {
        let refused = |why: String| {
            if by_person {
                return Err(why);
            }
            Err(format!(
                "no {} runs on {issue}, and {why}; write a note instead: temet-work note {issue} \
                 --kind finding -",
                role.name()
            ))
        };
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        let Some(last) = last else {
            return refused("none has worked on it".to_string());
        };
        if last.unassigned {
            return refused(format!("a person took {} off it", last.id));
        }
        if !by_person && self.person_stops.contains_key(&last.id) {
            return refused(format!("a person stopped {}", last.id));
        }
        if self.before_move(last) {
            return refused(format!("a person moved {issue} after {} started", last.id));
        }
        if matches!(role, Role::Reviewer | Role::Arbiter)
            && !self.agent_is_active_for_stage(last, i)
        {
            return refused(format!("{} worked on an earlier stage execution", last.id));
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
        if by_person {
            return Ok(last);
        }
        let chosen = self.chosen_for(
            &last.group,
            role,
            Some(issue),
            last.stage.as_deref(),
            last.seat.as_deref(),
        );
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
            None if last.role == Role::Author => (self.issue_machine(issue), None),
            None => (self.reader_place(issue, last.role).0, None),
        }
    }

    /// The session the next agent of `role` on `issue` resumes to hear the
    /// messages waiting for the role: the oldest in its first prompt within its byte budget, the
    /// rest queued. `None` when there is none, or it cannot be resumed at `machine` and `folder`.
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
        let last = self.call_of(issue, role).ok()?;
        let mut unheard = self.unheard(issue, role);
        unheard.retain(|m| self.for_reader(m, last) && self.change_failure(m).is_none());
        unheard.truncate(1);
        if unheard.is_empty() {
            return None;
        }
        if &last.machine != machine || last.folder.as_ref() != folder {
            return None;
        }
        Some(crate::launch::Resume {
            by_person: false,
            from: last.id.clone(),
            session_id: last.session_id.clone()?,
            message: crate::brief::called(role, i, &unheard),
            messages: unheard.iter().map(|m| m.n).collect(),
        })
    }

    /// What delivers the messages waiting on `issue`: each typed to its role's
    /// running agent once its turn ends, or a start that resumes the role's last session. Nothing
    /// goes to an agent a person stopped, one moved here without its brief, or a done or paused issue.
    pub(crate) fn deliveries(&self, issue: &IssueId) -> Vec<Effect> {
        let mut out = crate::world::Missing::default();
        if let Some(i) = self.issues.get(issue) {
            self.deliver_issue(i, &mut out);
        }
        out.start
    }

    fn deliver_issue(&self, i: &Issue, out: &mut crate::world::Missing) {
        let issue = &i.id;
        if i.stage == Stage::Done || self.paused(i) {
            return;
        }
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let mut unheard = self.unheard(issue, role);
            unheard.retain(|m| {
                if m.change.is_none() {
                    return true;
                }
                if let Some(a) = self.live_reader(m) {
                    if self.may_deliver(m, &a.id) {
                        out.start.push(Effect::Tell {
                            agent: a.id.clone(),
                            issue: issue.clone(),
                            message: m.n,
                        });
                    }
                    return false;
                }
                self.change_failure(m).is_none()
            });
            if unheard.is_empty() {
                continue;
            }
            match self.running(issue, role) {
                Some(a) if !self.person_stops.contains_key(&a.id) && !a.awaits_brief() => {
                    out.start.extend(unheard.iter().map(|m| Effect::Tell {
                        agent: a.id.clone(),
                        issue: issue.clone(),
                        message: m.n,
                    }));
                }
                Some(_) => {}
                None if self.needs(i, role)
                    || self.stopped_issues.contains_key(issue)
                    || !unheard.iter().any(|m| {
                        m.peer.is_some() || m.change.is_some() || crate::brief::asks_answer(&m.text)
                    }) => {}
                None => match self.call_of(issue, role) {
                    Ok(last) => out.start.push(Effect::StartAgent {
                        group: last.group.clone(),
                        role,
                        issue: issue.clone(),
                        folder: last.folder.clone(),
                    }),
                    Err(why) => {
                        out.undeliverable
                            .extend(unheard.iter().filter(|m| m.peer.is_some()).map(|m| {
                                crate::Event::MessageNotHeard {
                                    issue: issue.clone(),
                                    message: m.n,
                                    why: why.clone(),
                                }
                            }))
                    }
                },
            }
        }
    }

    /// [`Self::deliveries`] for every issue, after each batch: a message whose
    /// delivery was lost to a restart, or whose agent ended before it arrived,
    /// is sent again.
    pub(crate) fn deliveries_again(&self, out: &mut crate::world::Missing) {
        for i in self.issues.values() {
            if !i.messages.is_empty()
                && (i.peers.is_empty() || !i.peers.pending.is_empty())
                && self.holds_claim(&crate::Stream::Issue(i.id.clone()))
            {
                self.deliver_issue(i, out);
            }
        }
    }

    /// Whether `agent` waits on an answer from another agent of its issue: a
    /// message it sent has had no reply from that role, and that role's agent is
    /// working. Nothing reminds it until the answer reaches it or that agent stops ([`Self::reminds`]).
    pub fn awaits_answer(&self, agent: &Agent) -> bool {
        let Some(issue) = &agent.issue else {
            return false;
        };
        let Some(i) = self.issues.get(issue) else {
            return false;
        };
        i.plain_messages()
            .filter(|q| q.change.is_none() && q.from == agent.id)
            .any(|q| {
                let answered = i.plain_messages().any(|r| {
                    r.change.is_none()
                        && r.n > q.n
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
        self.waiting_on(agent)
            && !agent
                .issue
                .as_ref()
                .and_then(|id| self.issues.get(id))
                .is_some_and(|i| i.peers.waits_for(agent.role))
            && !self.awaits_answer(agent)
            && !self.asked_arbiter(agent)
    }

    /// Whether `agent`, started to hear a message ([`Agent::called`]), has done
    /// so: its turn on the last message has ended, no message waits for it, and
    /// its issue's stage needs no agent of its role. The loop stops it.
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
