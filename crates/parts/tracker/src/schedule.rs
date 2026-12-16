//! Opening the issues of schedules: the calls [`temet_work_world::schedule_issue`] asks for.

use super::*;
use std::sync::atomic::Ordering;
use temet_work_world::schedule::{Action, Run};
use temet_work_world::schedule_issue::{Answer, Ask, Last, Seen, Step};
use temet_work_world::schedule_run::{Execution, Key, Read as History};

/// The calls under way for schedules that open issues.
#[derive(Default)]
pub(super) struct Opening {
    /// The call each schedule waits for, by project and name.
    asked: BTreeMap<(ProjectId, String), Asked>,
    calls: u64,
    /// Reads the project's changes of a run's window.
    pub history: Option<History>,
}

struct Asked {
    call: u64,
    started: Arc<AtomicBool>,
}

impl Opening {
    /// Forgets the calls dropped with a commit that failed. One that started still answers.
    pub fn reload(&mut self) {
        self.asked.retain(|_, a| a.started.load(Ordering::Acquire));
    }
}

/// What a call for a run brought.
pub(super) struct Reply {
    call: u64,
    run: Key,
    answer: Answer,
    created: Option<TrackedIssue>,
}

/// What the tracker left out of the issue it made, as far as its answer says.
fn left_out(draft: &Draft, made: &TrackedIssue) -> Vec<String> {
    let has = |name: &String| {
        made.meta.as_ref().is_none_or(|m| {
            m.labels
                .iter()
                .any(|l| l.name.to_lowercase() == name.to_lowercase())
        })
    };
    let labels = draft.labels.iter().filter(|l| !has(l));
    let milestone = draft
        .milestone
        .iter()
        .filter(|m| made.milestone.as_ref() != Some(&m.title));
    labels
        .map(|l| format!("label {l}"))
        .chain(milestone.map(|m| format!("milestone {}", m.title)))
        .collect()
}

async fn state(tracker: &dyn Tracker, project: &str, key: String) -> Seen {
    match tracker.closed(project, &key).await {
        Ok(true) | Err(TrackerError::NotFound(_)) => Seen::Closed(key),
        Ok(false) => Seen::Open(key),
        Err(e) => Seen::Unknown(e.to_string()),
    }
}

/// The issue with the line `marker`: among the recent issues, or else among all the open ones
/// when the tracker cannot list every recent one.
async fn marked(tracker: &dyn Tracker, project: &str, marker: &str, since_ms: u64) -> Seen {
    let has = |body: &str| schedule_report::has_line(body, marker);
    match tracker.recent(project, since_ms).await {
        Ok(recent) => {
            if let Some(found) = recent.items.into_iter().find(|i| has(&i.body)) {
                return state(tracker, project, found.key).await;
            }
            if !recent.more {
                return Seen::Absent;
            }
        }
        Err(TrackerError::NotOffered(_)) => {}
        Err(e) => return Seen::Unknown(e.to_string()),
    }
    match tracker.issues(project).await {
        Ok(open) => open
            .into_iter()
            .find(|i| !i.closed && has(&i.body))
            .map_or(Seen::Absent, |i| Seen::Open(i.key)),
        Err(e) => Seen::Unknown(e.to_string()),
    }
}

async fn call(
    tracker: &dyn Tracker,
    project: &str,
    ask: Ask,
    history: Option<History>,
) -> (Answer, Option<TrackedIssue>) {
    match ask {
        Ask::Look { last, changes } => {
            let seen = match last.clone() {
                None => Seen::Nothing,
                Some(Last::Key(key)) => state(tracker, project, key).await,
                Some(Last::Marked { marker, since_ms }) => {
                    marked(tracker, project, &marker, since_ms).await
                }
            };
            let changes = match (changes, &seen) {
                (None, _) | (_, Seen::Open(_) | Seen::Unknown(_)) => Ok(String::new()),
                (Some(window), _) => history
                    .ok_or_else(|| "there is no store to read them from".to_owned())
                    .and_then(|read| read(&window)),
            };
            let answer = Answer::Looked {
                last,
                seen,
                changes,
            };
            (answer, None)
        }
        Ask::Create(draft) => match tracker.open(project, &draft).await {
            Ok(made) => {
                let answer = Answer::Created {
                    key: made.key.clone(),
                    left_out: left_out(&draft, &made),
                };
                (answer, Some(made))
            }
            Err(TrackerError::Other(why)) => (Answer::Lost(why), None),
            Err(e) => (Answer::Refused(e.to_string()), None),
        },
    }
}

impl Trackers {
    /// Takes a run that opens an issue, behind an earlier one of the same schedule.
    pub(super) fn open_issue(
        &mut self,
        world: &World,
        project: &ProjectId,
        run: &Run,
        now_ms: u64,
    ) -> Outcome {
        if !matches!(run.work.action, Action::Open(_)) {
            return Outcome::NotMine;
        }
        let e = match world.own_run(project, run, now_ms) {
            Ok(e) => e,
            Err(why) => return Outcome::Failed(why),
        };
        let mut events = vec![e.event()];
        let busy = world
            .schedule_issues()
            .iter()
            .any(|other| (&other.window.project, &other.run.name) == (project, &run.name));
        if busy {
            return Outcome::Done {
                events,
                effects: Vec::new(),
            };
        }
        let (more, ask) = world.look_for_issue(&e, now_ms);
        events.extend(more);
        self.ask(world, &e, (events, ask))
    }

    /// Goes on with each run that has no call under way.
    pub(super) fn open_due(&mut self, world: &World, now_ms: u64) -> (Vec<Event>, Vec<Work>) {
        let (mut events, mut work) = (Vec::new(), Vec::new());
        for e in world.schedule_issues() {
            let key = (e.window.project.clone(), e.run.name.clone());
            if self.opening.asked.contains_key(&key) {
                continue;
            }
            match self.ask(world, e, world.look_for_issue(e, now_ms)) {
                Outcome::Later {
                    events: more,
                    work: job,
                } => {
                    events.extend(more);
                    work.push(job);
                }
                Outcome::Done { events: more, .. } => events.extend(more),
                Outcome::NotMine | Outcome::Finish(_) | Outcome::Failed(_) => {}
            }
        }
        (events, work)
    }

    fn ask(&mut self, world: &World, e: &Execution, (events, ask): Step) -> Outcome {
        let Some(ask) = ask else {
            return Outcome::Done {
                events,
                effects: Vec::new(),
            };
        };
        let project = &e.window.project;
        self.opening.calls += 1;
        let call_id = self.opening.calls;
        let started = Arc::new(AtomicBool::new(false));
        let asked = Asked {
            call: call_id,
            started: started.clone(),
        };
        self.opening
            .asked
            .insert((project.clone(), e.run.name.clone()), asked);
        let route = self.route(&sources(world), &IssueId::new(project.0.clone(), ""));
        let history = self.opening.history.clone();
        let reads = matches!(
            &ask,
            Ask::Look {
                changes: Some(_),
                ..
            }
        );
        let blocks = reads || route.as_ref().is_ok_and(|(t, _, _)| t.blocks());
        let run = e.key();
        let lost_run = run.clone();
        let unknown = match &ask {
            Ask::Look { last, .. } => Some(last.clone()),
            Ask::Create(_) => None,
        };
        let creates = unknown.is_none();
        let work = work(
            blocks,
            async move {
                started.store(true, Ordering::Release);
                let (answer, created) = match route {
                    Ok((tracker, _, name)) => call(&*tracker, &name, ask, history).await,
                    Err(why) if creates => (Answer::Refused(format!("no tracker{why}")), None),
                    Err(why) => (unread(unknown, format!("no tracker{why}")), None),
                };
                Reply {
                    call: call_id,
                    run,
                    answer,
                    created,
                }
            },
            move |why| Reply {
                call: call_id,
                run: lost_run,
                answer: Answer::Lost(why),
                created: None,
            },
        );
        Outcome::Later { events, work }
    }

    pub(super) fn opening_answered(&mut self, reply: Reply, world: &World, now_ms: u64) -> Outcome {
        let Some(e) = world.schedule_runs.get(&reply.run) else {
            return Outcome::done();
        };
        let project = &e.window.project;
        let key = (project.clone(), e.run.name.clone());
        if self.opening.asked.get(&key).map(|a| a.call) != Some(reply.call) {
            return Outcome::done();
        }
        self.opening.asked.remove(&key);
        if e.result.is_some() || !world.decides(&Stream::Project(project.clone())) {
            return Outcome::done();
        }
        let (settled, ask) = world.issue_answered(e, reply.answer, now_ms);
        let mut events = Vec::new();
        if let Some(made) = reply.created {
            let issue = IssueId::new(project.0.clone(), made.key.as_str());
            if self.syncing.contains(project) {
                self.filed_during
                    .entry(project.clone())
                    .or_default()
                    .insert(issue.clone());
            }
            events.push(synced(world, project, &made));
            events.extend(world.observe_body(&issue, &made.body));
        }
        events.extend(settled);
        self.ask(world, e, (events, ask))
    }

    /// The open issues of `source` by milestone in a whole read, with those filed while it ran.
    pub(super) fn count_open(
        &self,
        world: &World,
        source: &ProjectId,
        open: &[TrackedIssue],
        filed: &BTreeSet<IssueId>,
    ) -> OpenIssues {
        let mut counts = BTreeMap::new();
        let listed = open
            .iter()
            .filter(|t| !t.closed)
            .filter_map(|t| t.milestone.as_deref().map(MilestoneId::new));
        let unlisted = filed
            .iter()
            .filter(|id| !open.iter().any(|t| t.key == id.key))
            .filter_map(|id| world.issues.get(id)?.milestone.clone());
        for milestone in listed.chain(unlisted) {
            *counts.entry(milestone).or_default() += 1;
        }
        OpenIssues {
            started_ms: self.synced_at.get(source).copied().unwrap_or_default(),
            counts,
        }
    }
}

fn unread(last: Option<Option<Last>>, why: String) -> Answer {
    Answer::Looked {
        last: last.flatten(),
        seen: Seen::Unknown(why),
        changes: Ok(String::new()),
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
