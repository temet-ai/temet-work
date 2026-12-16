//! The two writes that close an issue with its plan's finding: one comment, then the close.

use super::*;
use temet_work_world::finding::{Closing, Comment};

pub(super) struct Answer {
    issue: IssueId,
    sent: Closing,
    result: Result<(), TrackerError>,
}

impl Trackers {
    /// Sends the next write of the issue's close, unless one runs or it is not due.
    pub(super) fn close_finding(&mut self, world: &World, issue: &IssueId, now: u64) -> Outcome {
        let Some((i, closing)) = world
            .issues
            .get(issue)
            .and_then(|i| Some((i, world.close_owed(i)?)))
        else {
            return Outcome::done();
        };
        if self.closing_findings.get(issue) == Some(closing)
            || closing.retry_ms.is_some_and(|at| at > now)
        {
            return Outcome::done();
        }
        if closing.comment == Comment::Sent {
            return progress(
                issue,
                Closing {
                    comment: Comment::Unsure,
                    problem: Some("the answer to it was lost".into()),
                    ..closing.clone()
                },
            );
        }
        let (tracker, _, name) = match self.writes_to(world, &issue.project, true) {
            Ok(found) => found,
            Err(why) => return Outcome::Failed(why),
        };
        if tracker.held_until_ms().is_some_and(|at| at > now) {
            return Outcome::done();
        }
        let Some(text) = i.finding().map(str::to_owned) else {
            return Outcome::done();
        };
        let post = closing.comment == Comment::Due;
        let sent = if post {
            Closing {
                comment: Comment::Sent,
                problem: None,
                retry_ms: None,
                ..closing.clone()
            }
        } else {
            closing.clone()
        };
        self.closing_findings.insert(issue.clone(), sent.clone());
        let lost = (issue.clone(), sent.clone());
        let key = issue.clone();
        let events = if post {
            vec![Event::FindingProgress {
                issue: issue.clone(),
                closing: sent.clone(),
            }]
        } else {
            Vec::new()
        };
        let work = work(
            tracker.blocks(),
            async move {
                let result = if post {
                    tracker.comment(&name, &key.key, &text).await
                } else {
                    close(&*tracker, &name, &key.key).await
                };
                Answer {
                    issue: key,
                    sent,
                    result,
                }
            },
            move |why| Answer {
                issue: lost.0,
                sent: lost.1,
                result: Err(TrackerError::Other(why)),
            },
        );
        Outcome::Later { events, work }
    }

    pub(super) fn finding_answered(&mut self, answer: Answer, world: &World, now: u64) -> Outcome {
        let Answer {
            issue,
            sent,
            result,
        } = answer;
        if self.closing_findings.get(&issue) == Some(&sent) {
            self.closing_findings.remove(&issue);
        }
        let (comment, problem) = match (sent.comment, result) {
            (Comment::Posted, Ok(())) => {
                return Outcome::Done {
                    events: vec![Event::FindingClosed {
                        issue,
                        plan: sent.plan,
                        execution: sent.execution,
                    }],
                    effects: Vec::new(),
                };
            }
            (Comment::Posted, Err(e)) => (Comment::Posted, Some(e)),
            (_, Ok(())) => (Comment::Posted, None),
            (_, Err(e @ TrackerError::Other(_))) => (Comment::Unsure, Some(e)),
            (_, Err(e)) => (Comment::Due, Some(e)),
        };
        let every = self
            .every_ms
            .unwrap_or_else(|| world.source_number(&issue.project, "sync_every") * 1000)
            .max(1);
        let retry_ms =
            (problem.is_some() && comment != Comment::Unsure).then(|| now.saturating_add(every));
        progress(
            &issue,
            Closing {
                comment,
                problem: problem.map(|e| e.to_string()),
                retry_ms,
                ..sent
            },
        )
    }

    /// When the next write of a close may go, for those that wait.
    pub(super) fn findings_due(&self, world: &World, now: u64) -> Option<u64> {
        world
            .issues
            .values()
            .filter_map(|i| {
                let closing = world.close_owed(i)?;
                if self.closing_findings.get(&i.id) == Some(closing)
                    || !world.decides(&Stream::Issue(i.id.clone()))
                {
                    return None;
                }
                let held = self
                    .writes_to(world, &i.id.project, true)
                    .ok()
                    .and_then(|(t, _, _)| t.held_until_ms());
                held.max(closing.retry_ms).filter(|at| *at > now)
            })
            .min()
    }
}

fn progress(issue: &IssueId, closing: Closing) -> Outcome {
    Outcome::Done {
        events: vec![Event::FindingProgress {
            issue: issue.clone(),
            closing,
        }],
        effects: Vec::new(),
    }
}

/// Closes an issue; one the tracker shows closed after a failed close counts as closed.
pub(super) async fn close(
    tracker: &dyn Tracker,
    name: &str,
    key: &str,
) -> Result<(), TrackerError> {
    match tracker.close(name, key).await {
        Ok(()) => Ok(()),
        Err(e) => match tracker.closed(name, key).await {
            Ok(true) => Ok(()),
            _ => Err(e),
        },
    }
}
