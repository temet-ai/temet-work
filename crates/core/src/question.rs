//! Questions an agent puts to the arbiter (`temet-work arbitrate`) and the arbiter's
//! rulings on them (`temet-work rule --question`). A question is a record on its
//! issue; while one is open the issue needs an arbiter.

use std::hash::{Hash, Hasher};

use crate::command::Command;
use crate::ids::{AgentId, DecisionId, IssueId};
use crate::model::{Cost, Decision, DecisionKind, Message, Point, Question, Role, Stage};
use crate::text::clean;
use crate::world::World;

/// The most text a question may hold, so an arbiter's brief holds every open one whole.
const QUESTION_BYTES: usize = 8 * 1024;

/// What a ruling on a question offers a person who overturns it.
const RULED_OPTIONS: [&str; 2] = ["as ruled", "not as ruled"];

impl World {
    /// The question an `arbitrate` from `by` puts, or why it is refused. Only the refiner, author
    /// or reviewer of an issue that is not done may ask, on the issue it works on.
    pub(crate) fn asking(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Question, String> {
        let Command::Arbitrate {
            issue,
            text,
            options,
        } = command
        else {
            return Err(format!("{} is not arbitrate", command.name()));
        };
        let Some(by) = by else {
            return Err(format!(
                "arbitrate for {issue} is for the agents that work on it: a person decides \
                 through settings and overturn"
            ));
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!(
                "arbitrate for {issue} is for the agents that work on it: {by} is not an agent \
                 this daemon started"
            ));
        };
        if let Some(why) = Self::taken_off(agent, issue) {
            return Err(format!(
                "arbitrate for {issue} is for the agents that work on it: {why}"
            ));
        }
        if agent.issue.as_ref() != Some(issue) {
            let holds = agent.issue.as_ref().map_or_else(
                || "works on no issue".to_string(),
                |i| format!("works on {i}"),
            );
            return Err(format!(
                "arbitrate for {issue} is for the agents that work on it: {by} {holds}; put the \
                 question on the issue you work on"
            ));
        }
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        if i.stage == Stage::Done {
            return Err(format!("{issue} is done, so it has no question to put"));
        }
        if !matches!(agent.role, Role::Refiner | Role::Author | Role::Reviewer) {
            return Err(format!(
                "arbitrate is for the refiner, author or reviewer of {issue}; {by} is its {}, \
                 which rules",
                agent.role.name()
            ));
        }
        if let Some(why) = self.moved_past(agent, "arbitrate") {
            return Err(why);
        }
        if !self.agent_is_active_for_stage(agent, i) {
            return Err(format!(
                "arbitrate for {issue} is no longer {}'s: {issue} moved to another stage execution",
                agent.id
            ));
        }
        if i.questions
            .iter()
            .any(|q| q.from == *by && q.ruled.is_none())
        {
            return Err(format!(
                "{by} already has a question open on {issue}: the arbiter's ruling reaches you \
                 as a message"
            ));
        }
        let text = clean(text).trim().to_string();
        if text.is_empty() {
            return Err(format!(
                "arbitrate for {issue} has no question: give it on standard input"
            ));
        }
        if text.len() > QUESTION_BYTES {
            return Err(format!(
                "the question is {} bytes, over the {QUESTION_BYTES} one may hold; write the full \
                 finding as a note and ask a shorter question",
                text.len()
            ));
        }
        let options: Vec<String> = options
            .iter()
            .map(|o| clean(o).split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        if options.iter().any(String::is_empty) {
            return Err("an option is empty; give each option its text".into());
        }
        Ok(Question {
            n: self.question_number(issue),
            from: by.clone(),
            from_role: agent.role,
            text,
            options,
            stall: false,
            moved: 0,
            ruled: None,
        })
    }

    /// The number the next question on `issue` takes.
    pub fn question_number(&self, issue: &IssueId) -> u32 {
        self.issues.get(issue).map_or(0, |i| {
            u32::try_from(i.questions.len()).unwrap_or(u32::MAX - 1) + 1
        })
    }

    /// The decision a `rule --question N` from `by` records, or why it is refused: the question
    /// must be open, and the ruling not empty.
    pub(crate) fn question_ruling(
        &self,
        by: Option<&AgentId>,
        issue: &IssueId,
        n: u32,
        ruling: &str,
    ) -> Result<Decision, String> {
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        let Some(q) = i.questions.iter().find(|q| q.n == n) else {
            return Err(format!("{issue} has no question {n}"));
        };
        if let Some(d) = q.ruled {
            return Err(format!(
                "question {n} of {issue} is ruled already, by decision {}; the ruling is final",
                d.0
            ));
        }
        let ruling = clean(ruling).trim().to_string();
        if ruling.is_empty() {
            return Err("a ruling needs its text: give it on standard input".into());
        }
        let first = q.text.lines().next().unwrap_or_default();
        let mut question: String = first.chars().take(200).collect();
        if question.len() < first.len() {
            question.push('…');
        }
        Ok(Decision {
            id: DecisionId(self.next_decision()),
            issue: issue.clone(),
            by: by
                .cloned()
                .unwrap_or_else(|| AgentId::new(crate::command::PERSON)),
            kind: DecisionKind::Question { n },
            question,
            options: RULED_OPTIONS.map(String::from).to_vec(),
            chosen: 0,
            reason: ruling,
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: Some(Cost::Low),
            point: Some(Point::Merge),
        })
    }

    /// The message that carries a question's ruling to its asker's role.
    pub(crate) fn question_answer(&self, decision: &Decision, n: u32) -> Option<Message> {
        let i = self.issues.get(&decision.issue)?;
        let q = i.questions.iter().find(|q| q.n == n)?;
        Some(Message {
            n: u32::try_from(i.messages.len()).unwrap_or(u32::MAX - 1) + 1,
            issue: decision.issue.clone(),
            from: decision.by.clone(),
            from_role: Role::Arbiter,
            to: q.from_role,
            text: format!(
                "{}{}, question {n}, final:\n{}",
                crate::brief::RULING,
                decision.issue,
                decision.reason
            ),
            at: 0,
            heard_by: None,
            change: None,
            not_heard: None,
            peer: None,
        })
    }

    /// Whether `agent` has a question open on its issue, so its reminders wait for the ruling.
    pub fn asked_arbiter(&self, agent: &crate::model::Agent) -> bool {
        agent
            .issue
            .as_ref()
            .and_then(|id| self.issues.get(id))
            .is_some_and(|i| {
                i.questions
                    .iter()
                    .any(|q| q.ruled.is_none() && q.from_role == agent.role)
            })
    }

    /// A number that changes when something of `issue` moves: a note, a message that is not a
    /// ruling, a decision, a question an agent asked and the head of a pull request. A question
    /// the runner raised for a stalled agent, and its ruling, are not movement.
    pub fn movement(&self, issue: &IssueId) -> u64 {
        let Some(i) = self.issues.get(issue) else {
            return 0;
        };
        let stalled = |n: u32| i.questions.iter().any(|q| q.n == n && q.stall);
        let notes = self.notes.values().filter(|n| &n.issue == issue).count();
        let messages = i
            .messages
            .iter()
            .filter(|m| !m.text.starts_with(crate::brief::RULING))
            .count();
        let decisions = self
            .decisions
            .values()
            .filter(|d| &d.issue == issue)
            .filter(|d| !matches!(d.kind, DecisionKind::Question { n } if stalled(n)))
            .count();
        let questions = i.questions.iter().filter(|q| !q.stall).count();
        let heads: Vec<(&str, &str)> = i
            .heads
            .iter()
            .map(|(p, h)| (p.0.as_str(), h.as_str()))
            .collect();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (notes, messages, decisions, questions, heads).hash(&mut hasher);
        hasher.finish()
    }

    /// Whether the runner already raised a question for `role` of `issue` in the stretch of no
    /// movement that `moved` ends.
    pub fn stall_asked(&self, issue: &IssueId, role: Role, moved: u64) -> bool {
        self.issues.get(issue).is_some_and(|i| {
            i.questions
                .iter()
                .any(|q| q.stall && q.from_role == role && q.moved == moved)
        })
    }
}

/// The most of an agent's last reply a stalled agent's question carries.
const REPLY_BYTES: usize = 4 * 1024;

/// The lines of a terminal's screen that a stalled agent's question carries.
const REPLY_LINES: usize = 60;

/// The question the runner raises for `agent`, the `role` of an issue that has not moved since
/// its last reminder: the tail of its terminal's screen, which holds its last reply, without
/// control characters.
pub fn stalled_text(role: Role, agent: &AgentId, issue: &IssueId, screen: &str) -> String {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(REPLY_LINES)..].join("\n");
    let tail: String = tail
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    let mut from = tail.len().saturating_sub(REPLY_BYTES);
    while !tail.is_char_boundary(from) {
        from += 1;
    }
    format!(
        "The {role} {agent} of {issue} has not moved it since its last reminder: no commit, note, \
         message or decision. It was reminded and answered with nothing the loop can see, so it \
         may be blocked on a decision it may not make. The end of its terminal, which holds its \
         last reply, reads:\n---\n{}\n---\nDecide what it should do to go on, or whether it \
         should stop and be replaced.",
        &tail[from..],
        role = role.name(),
    )
}
