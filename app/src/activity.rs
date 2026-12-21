//! Plumbing: what an entry of an issue's activity says to a person, in plain words. An entry that
//! tells a person nothing, or of a kind this build does not know, has none.

use temet_work_view::pane::{Entry, SHOWN};

/// What `entry` says happened; none when it is of a kind [`SHOWN`] leaves out, or an agent
/// change that is not an end, a lost program, an error or a block.
pub fn told(entry: &Entry) -> Option<String> {
    if !SHOWN.contains(&entry.kind.as_str()) {
        return None;
    }
    let said = (entry.words != entry.kind).then_some(entry.words.as_str());
    let plain = match entry.kind.as_str() {
        "AgentChanged" => return changed(said?),
        "AgentStarted" => "An agent started",
        "AgentNotStarted" => "An agent didn't start",
        "AgentStoppedByPerson" => "A person stopped the agent",
        "StoppedAfterReminders" => "The agent was stopped after it answered no reminder",
        "AgentResumeAsked" => "A person asked for the agent to carry on",
        "SessionResumed" => "An agent carried on an earlier session",
        "SessionNotResumed" => "An agent started a new session",
        "NoteWritten" => "A note was written",
        "MessageSent" => "An agent sent a message",
        "MessageNotHeard" => "A message was not delivered",
        "QuestionAsked" => "A question was put to the arbiter",
        "PlanWritten" => "The plan was written",
        "Refined" => "A person refined the issue",
        "PullRequestReady" => "The pull request was ready for review",
        "StageRunFinished" => "A stage's command finished",
        "BugTestRan" => "The plan's bug test ran",
        "ReviewFinished" => "A review round finished",
        "SeatReviewRecorded" => "A reviewer gave a verdict",
        "AuthorRenewed" => "A new author took over for the next round",
        "ReviewWorkFinished" => "The check before review finished",
        "ChecksFinished" => "The pull request's checks finished",
        "MergeCheckRan" => "The change was checked on the latest default branch",
        "MergeRefused" => "The pull request could not merge",
        "Merged" => "The pull request was merged",
        "PullConflicts" => "The pull request conflicts with its target branch",
        "PullClosed" => "A person closed the pull request without merging it",
        "DecisionMade" => "An agent made a decision",
        "DecisionOverturned" => "A person overturned a decision",
        "IssueStartedByPerson" => "A person started the issue again",
        "StageStartRequested" => "A person asked to start a stage",
        "StageMoved" | "Moved" => "A person moved the issue to another stage",
        "Assigned" => "A person assigned an agent",
        "Unassigned" => "A person took the agent off the issue",
        "IssueFiled" => "An agent filed the issue",
        "DependencyLinked" => "The issue was linked to one it waits for",
        "FindingClosed" => "The issue was closed with its finding",
        "WorkflowSet" => "The workflow was changed",
        "WorkflowRenamed" => "Stages of the workflow were renamed",
        "InitialWorkflowRefused" => "The issue's first workflow was refused",
        "StepStarted" => "A stage started",
        "StepEnded" => "A stage ended",
        "StepLost" => "A stage was lost when its machine stopped answering",
        _ => return None,
    };
    let full = said.and_then(|said| detailed(&entry.kind, said).or(Some(said.to_string())));
    Some(full.unwrap_or_else(|| plain.to_string()))
}

/// What an agent's new state says, from "NAME: STATE"; none while it works or is between turns.
fn changed(said: &str) -> Option<String> {
    let (agent, state) = said.split_once(": ")?;
    if state.ends_with("; program lost") {
        return Some(format!("{agent}'s program was lost"));
    }
    match state.split_once(": ").unwrap_or((state, "")) {
        ("ended", _) => Some(format!("{agent} ended")),
        ("error", "") => Some(format!("{agent} stopped on an error")),
        ("error", why) => Some(format!("{agent} stopped on an error: {why}")),
        ("blocked", why) => Some(format!("{agent} waits for an answer: {why}")),
        _ => None,
    }
}

/// The daemon's detail `said` of an entry of `kind`, without the ids it carries; none when it is
/// not in the form that kind has.
fn detailed(kind: &str, said: &str) -> Option<String> {
    let head = said.split("; session ").next().unwrap_or(said);
    let stage = || {
        let (_, at) = said.strip_prefix("step ")?.split_once(' ')?;
        Some(at.split("; ").next()?.rsplit_once(" on ")?.0)
    };
    Some(match kind {
        "AgentStarted" => {
            let (agent, rest) = head.split_once(" (")?;
            format!("{agent} started as {}", rest.split_once(')')?.0)
        }
        "AgentNotStarted" => {
            let (agent, why) = said.split_once(": ")?;
            format!("{agent} didn't start: {why}")
        }
        "AgentStoppedByPerson" => format!("A person stopped {said}"),
        "StoppedAfterReminders" => format!("{said} was stopped after it answered no reminder"),
        "AgentResumeAsked" => format!("A person asked for {said} to carry on"),
        "SessionResumed" => {
            let (agent, from) = head.split_once(" from ")?;
            format!("{agent} carried on the session of {from}")
        }
        "SessionNotResumed" => {
            let (who, why) = said.split_once(": ")?;
            let (agent, from) = who.split_once(" from ")?;
            format!("{agent} started a new session, not {from}'s: {why}")
        }
        "NoteWritten" => {
            let (who, text) = said.split_once(": ")?;
            let (note, by) = who.split("; session ").next()?.split_once(" by ")?;
            let by = match by {
                "person/client" => "A person or a program",
                agent => agent,
            };
            format!("{by} wrote a note ({}): {text}", note.split(' ').next()?)
        }
        "MessageSent" => {
            let (who, text) = said.split_once(": ")?;
            let (from, to) = who.split_once(" from ")?.1.split_once(" to ")?;
            format!("{from} wrote to the {to}: {text}")
        }
        "MessageNotHeard" => format!("A message was not delivered: {}", said.split_once(": ")?.1),
        "ReviewFinished" => {
            let (round, rest) = said.split_once(": ")?;
            let verdict = match rest.split("; ").next()? {
                "approved" => "approved the change",
                _ => "asked for changes",
            };
            format!("Review {round} {verdict}")
        }
        "MergeRefused" => format!("The pull request could not merge: {said}"),
        "StepStarted" => format!("Stage {} started", stage()?),
        "StepEnded" => format!("Stage {} ended", stage()?),
        "StepLost" => format!(
            "Stage {} was lost when its machine stopped answering",
            stage()?
        ),
        _ => return None,
    })
}
