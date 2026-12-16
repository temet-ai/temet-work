//! Questions an agent puts to the arbiter (`temet-work arbitrate`) and the arbiter's
//! rulings on them (`temet-work rule --question`). A question is a record on its
//! issue; while one is open the issue needs an arbiter.

pub use temet_work_model::question::stalled_text;
use temet_work_model::question::{QUESTION_BYTES, RULED_OPTIONS};

use crate::command::Command;
use crate::ids::{AgentId, DecisionId, IssueId};
use crate::model::{Cost, Decision, DecisionKind, Message, Point, Question, Role, Stage};
use crate::text::clean;
use crate::world::World;

/// The question an `arbitrate` from `by` puts, or why it is refused. Only the refiner, author
/// or reviewer of an issue that is not done may ask, on the issue it works on.
pub(crate) fn asking(
    world: &World,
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
    let Some(agent) = world.agents.get(by) else {
        return Err(format!(
            "arbitrate for {issue} is for the agents that work on it: {by} is not an agent \
                 this daemon started"
        ));
    };
    if let Some(why) = crate::command::taken_off(agent, issue) {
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
    let Some(i) = world.issues.get(issue) else {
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
    if let Some(why) = crate::moves::moved_past(world, agent, "arbitrate") {
        return Err(why);
    }
    if !world.agent_is_active_for_stage(agent, i) {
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
        n: world.question_number(issue),
        from: by.clone(),
        from_role: agent.role,
        text,
        options,
        stall: false,
        moved: 0,
        ruled: None,
    })
}

/// The decision a `rule --question N` from `by` records, or why it is refused: the question
/// must be open, and the ruling not empty.
pub(crate) fn question_ruling(
    world: &World,
    by: Option<&AgentId>,
    issue: &IssueId,
    n: u32,
    ruling: &str,
) -> Result<Decision, String> {
    let Some(i) = world.issues.get(issue) else {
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
        id: DecisionId(crate::world::next_decision(world)),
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
pub(crate) fn question_answer(world: &World, decision: &Decision, n: u32) -> Option<Message> {
    let i = world.issues.get(&decision.issue)?;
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
