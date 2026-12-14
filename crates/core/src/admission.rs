//! Launch attempts kept independently of session outcomes. Each work item,
//! machine and account has a bounded start rate, including cancelled starts.

use std::collections::BTreeMap;

use crate::ids::{AgentId, GroupId, IssueId, MachineId};
use crate::launch::Launch;
use crate::model::{Role, Step};
use crate::{Effect, Event, World};

/// The period in which one work item and role may start three sessions.
pub const WINDOW_MS: u64 = 15 * 60_000;
/// The most launches of one work item and role within [`WINDOW_MS`].
pub const STARTS: usize = 3;
/// The period of the machine and account burst limits.
pub const BURST_MS: u64 = 60_000;
/// The most launches on a machine or account within [`BURST_MS`].
pub const BURST: usize = 30;

/// What a runner says when it refuses a start because an earlier one failed.
pub const RESTS: &str = " starts no terminal on ";

/// The work whose launch attempts share a limit and an in-flight slot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Key {
    /// One role on an issue, across stage changes and replacement agents.
    Issue { issue: IssueId, role: Role },
    /// One role scoped to a named flow stage and optional reviewer seat.
    Seat {
        issue: IssueId,
        role: Role,
        stage: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<String>,
    },
    /// One role that works for a whole group.
    Group { group: GroupId, role: Role },
}

impl Launch {
    pub fn same_target(&self, other: &Self) -> bool {
        self.discussion == other.discussion
            && self.machine == other.machine
            && self.account == other.account
            && self.execution == other.execution
            && self.variant == other.variant
            && self.brief.runtime == other.brief.runtime
            && self.brief.model == other.brief.model
            && self.brief.folder == other.brief.folder
    }
}

impl Key {
    /// The key for an issue's role or a role that works for its group.
    pub fn new(group: &GroupId, issue: Option<&IssueId>, role: Role) -> Self {
        match issue {
            Some(issue) => Self::Issue {
                issue: issue.clone(),
                role,
            },
            None => Self::Group {
                group: group.clone(),
                role,
            },
        }
    }

    /// The key for a launch, scoped to its flow stage and reviewer seat when present.
    pub fn for_launch(launch: &Launch) -> Self {
        match (&launch.brief.issue, &launch.stage) {
            (Some(issue), Some(stage)) => Self::Seat {
                issue: issue.clone(),
                role: launch.brief.role,
                stage: stage.clone(),
                seat: launch.seat.clone(),
            },
            _ => Self::new(
                &launch.group,
                launch.brief.issue.as_ref(),
                launch.brief.role,
            ),
        }
    }

    /// The stream that owns these attempts.
    pub fn stream(&self) -> crate::Stream {
        match self {
            Self::Issue { issue, .. } | Self::Seat { issue, .. } => {
                crate::Stream::Issue(issue.clone())
            }
            Self::Group { .. } => crate::Stream::Global,
        }
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Issue { issue, role } => write!(f, "{issue} {}", role.name()),
            Self::Seat {
                issue,
                role,
                stage,
                seat: Some(seat),
            } => write!(f, "{issue} {} ({stage}/{seat})", role.name()),
            Self::Seat {
                issue,
                role,
                stage,
                seat: None,
            } => write!(f, "{issue} {} ({stage})", role.name()),
            Self::Group { group, role } => write!(f, "{group} {}", role.name()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadinessWait {
    pub key: Key,
    pub execution: Option<u32>,
    pub until_ms: u64,
    pub resume: Option<AgentId>,
    pub reason: String,
}

/// Whether a recorded launch is awaiting a definite terminal outcome.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Phase {
    /// A start recorded without an in-flight reservation.
    Recorded,
    /// The start or cancellation has not been resolved.
    Pending,
    /// The terminal started, definitely did not start, or was stopped.
    Settled,
}

/// A launch counted before its program runs, regardless of its eventual outcome.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attempt {
    /// The agent id, also the attempt's stable identity.
    pub agent: AgentId,
    /// When the start was recorded, in milliseconds since 1970.
    pub at_ms: u64,
    /// Where the terminal is started.
    pub machine: MachineId,
    /// The account whose quota and burst limit it uses.
    pub account: Option<crate::quota::Key>,
    /// Whether the external start has been resolved.
    pub phase: Phase,
}

/// Why a launch waits, and when its rate limit next allows a start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub reason: String,
    pub until_ms: Option<u64>,
}

fn rate(mut times: Vec<u64>, now: u64, window: u64, max: usize) -> Option<u64> {
    times.retain(|at| at.saturating_add(window) > now);
    times.sort_unstable();
    (times.len() >= max).then(|| times[times.len() - max].saturating_add(window))
}

impl World {
    pub(crate) fn reserved_discussion(
        &self,
        issue: Option<&IssueId>,
        agent: &AgentId,
    ) -> Option<(u64, String)> {
        let i = self.issues.get(issue?)?;
        let r = i.selection.start.as_ref()?;
        (r.discussion.as_ref() == Some(agent)).then(|| (i.selection.requests, r.stage.clone()))
    }

    pub(crate) fn record_launch(&mut self, at_ms: Option<u64>, event: &Event) {
        match event {
            Event::AgentStarted {
                agent,
                group,
                issue,
                role,
                machine,
                runtime,
                ..
            } => {
                if self.agents.contains_key(agent) {
                    return;
                }
                let key = match (issue, self.reserved_discussion(issue.as_ref(), agent)) {
                    (Some(issue), Some((_, stage))) => Key::Seat {
                        issue: issue.clone(),
                        role: *role,
                        stage,
                        seat: None,
                    },
                    _ => Key::new(group, issue.as_ref(), *role),
                };
                let attempts = self.launches.entry(key).or_default();
                if attempts.iter().any(|a| a.agent == *agent) {
                    return;
                }
                let now = at_ms.unwrap_or(0);
                attempts.retain(|a| {
                    a.phase == Phase::Pending || a.at_ms.saturating_add(WINDOW_MS) > now
                });
                attempts.push(Attempt {
                    agent: agent.clone(),
                    at_ms: now,
                    machine: machine.clone(),
                    account: runtime.as_ref().map(|r| crate::quota::Key::new(r, None)),
                    phase: Phase::Recorded,
                });
            }
            Event::AgentStage {
                agent, stage, seat, ..
            } => {
                let Some((issue, role)) = self
                    .agents
                    .get(agent)
                    .and_then(|a| Some((a.issue.clone()?, a.role)))
                else {
                    return;
                };
                let target = Key::Seat {
                    issue: issue.clone(),
                    role,
                    stage: stage.clone(),
                    seat: seat.clone(),
                };
                let original = Key::Issue { issue, role };
                if let Some(attempts) = self.launches.get_mut(&original)
                    && let Some(pos) = attempts.iter().position(|a| a.agent == *agent)
                {
                    let attempt = attempts.remove(pos);
                    if attempts.is_empty() {
                        self.launches.remove(&original);
                    }
                    let entry = self.launches.entry(target).or_default();
                    entry.retain(|a| {
                        a.phase == Phase::Pending
                            || a.at_ms.saturating_add(WINDOW_MS) > attempt.at_ms
                    });
                    entry.push(attempt);
                }
            }
            Event::AgentAccount { agent, account } => {
                if let Some(a) = self
                    .launches
                    .values_mut()
                    .flatten()
                    .find(|a| a.agent == *agent)
                    && let Some(key) = &mut a.account
                {
                    key.name = Some(account.name.clone());
                }
            }
            Event::LaunchPending { agent } | Event::LaunchSettled { agent, .. } => {
                if let Some(a) = self
                    .launches
                    .values_mut()
                    .flatten()
                    .find(|a| a.agent == *agent)
                {
                    if matches!(event, Event::LaunchSettled { .. }) {
                        a.phase = Phase::Settled;
                    } else if a.phase == Phase::Recorded {
                        a.phase = Phase::Pending;
                    }
                }
            }
            _ => {}
        }
    }

    /// Why a launch no longer belongs to the current work or daemon.
    pub fn launch_refused(&self, launch: &Launch) -> Option<String> {
        if self.held {
            return Some("the daemon is held".into());
        }
        if self.agents.contains_key(&launch.agent) {
            return Some(format!("{} already has a recorded launch", launch.agent));
        }
        let by_person = launch.resume.as_ref().is_some_and(|r| r.by_person);
        if let Some(issue) = launch.brief.issue.as_ref() {
            let Some(i) = self.issues.get(issue) else {
                return Some(format!("{issue} no longer exists"));
            };
            if let Some(n) = launch.discussion {
                let mut current = match self.launch_discussion(issue, n) {
                    Ok(l) => l,
                    Err(why) => return Some(why),
                };
                current
                    .brief
                    .session_id
                    .clone_from(&launch.brief.session_id);
                return (!self.session_allowed(launch)
                    || current.agent != launch.agent
                    || current.group != launch.group
                    || current.stage != launch.stage
                    || !current.same_target(launch)
                    || current.brief != launch.brief)
                    .then(|| format!("discussion placement or settings changed on {issue}"));
            }
            let owns = if by_person {
                launch.resume.as_ref().is_some_and(|r| {
                    self.acts_on(&crate::Effect::ResumeAgent {
                        at: None,
                        agent: r.from.clone(),
                    })
                })
            } else {
                self.holds_claim(&crate::Stream::Issue(issue.clone()))
            };
            if !owns {
                return Some(format!("this daemon no longer owns the launch on {issue}"));
            }
            if self.stopped_issues.contains_key(issue) || (!by_person && self.paused(i)) {
                return Some(format!("{issue} is stopped or paused"));
            }
            if !by_person
                && matches!(launch.brief.role, Role::Reviewer | Role::Arbiter)
                && let Some(r) = i.review_request()
                && (r.role != Some(launch.brief.role)
                    || !r.targets(
                        launch.stage.as_deref().unwrap_or_default(),
                        launch.execution.unwrap_or_default(),
                        launch.seat.as_deref(),
                    ))
            {
                return Some("this review seat was not requested".into());
            }
            if let Some(request) = &i.selection.start
                && request.role == Some(launch.brief.role)
                && !by_person
                && (request.recipient.is_some()
                    || launch.stage.as_ref().is_some_and(|s| *s != request.stage)
                    || !self.request_permits(
                        i,
                        &crate::Effect::StartAgent {
                            issue: issue.clone(),
                            group: launch.group.clone(),
                            role: launch.brief.role,
                            folder: launch.folder.clone(),
                        },
                    )
                    || !self.session_allowed(launch))
            {
                return Some("the requested session is no longer eligible".into());
            }
            if !by_person
                && !launch
                    .resume
                    .as_ref()
                    .is_some_and(|r| !r.messages.is_empty())
                && self.controlled(issue)
            {
                let flow = self.issue_flow(issue);
                if i.selection.deferred.is_some()
                    || !flow
                        .control
                        .allows(launch.stage.as_deref().unwrap_or_else(|| flow.next_name(i)))
                {
                    return Some(format!("{issue} waits for its workflow"));
                }
            }
            if !match (&i.flow, &launch.stage) {
                (Some(flow), Some(stage)) => flow
                    .execution(stage)
                    .is_some_and(|g| Some(g) == launch.execution),
                (None, None) => launch.execution.is_none(),
                _ => false,
            } {
                return Some(format!("{issue} moved past that stage execution"));
            }
            if let Some(a) = self.running_for(
                issue,
                launch.brief.role,
                launch.stage.as_deref(),
                launch.seat.as_deref(),
            ) {
                return Some(format!(
                    "{issue}: {} is still live as {}",
                    a.id,
                    a.role.name()
                ));
            }
            if launch.brief.role == Role::Reviewer
                && let Some(review) = i.review_for(launch.stage.as_deref())
                && let Some(seat) = launch.seat.as_ref()
                && (!review.seats.contains(seat) || review.seat_done(seat))
            {
                return Some(format!("{issue}: reviewer seat {seat} already decided"));
            }
            let message = launch.resume.as_ref().is_some_and(|r| {
                r.messages.iter().any(|n| {
                    self.unheard(issue, launch.brief.role).iter().any(|m| {
                        m.n == *n
                            && (m.change.is_none()
                                || self.agents.get(&r.from).is_some_and(|a| {
                                    self.for_reader(m, a)
                                        && a.session_id.as_ref() == Some(&r.session_id)
                                }))
                    })
                })
            });
            if !by_person && !message && !self.needs(i, launch.brief.role) {
                return Some(format!(
                    "{issue} no longer needs a {}",
                    launch.brief.role.name()
                ));
            }
        } else {
            if !self.decides(&crate::Stream::Global) {
                return Some("this daemon no longer owns group work".into());
            }
            if self.agents.values().any(|a| {
                a.group == launch.group
                    && a.role == launch.brief.role
                    && a.issue.is_none()
                    && a.state != crate::model::AgentState::Ended
            }) {
                return Some(format!(
                    "{} still has a live {}",
                    launch.group,
                    launch.brief.role.name()
                ));
            }
            if !by_person {
                let needed = match launch.brief.role {
                    Role::Investigator => self
                        .investigating(&launch.group)
                        .is_some_and(|i| !i.done && i.agent == launch.agent),
                    Role::Analyst => self
                        .analysing(&launch.group)
                        .is_some_and(|a| !a.done && a.agent == launch.agent),
                    _ => false,
                };
                if !needed {
                    return Some(format!(
                        "{} no longer needs this {}",
                        launch.group,
                        launch.brief.role.name()
                    ));
                }
            }
        }
        None
    }

    pub fn still_wanted(&self, launch: &Launch, runtime: &str) -> bool {
        self.readiness_target(launch, runtime)
            .is_some_and(|mut current| {
                current
                    .brief
                    .session_id
                    .clone_from(&launch.brief.session_id);
                current.brief == launch.brief && current.resume == launch.resume
            })
    }

    pub fn still_waiting_for(&self, launch: &Launch, runtime: &str) -> bool {
        self.readiness_target(launch, runtime).is_some()
    }

    fn readiness_target(&self, launch: &Launch, runtime: &str) -> Option<Launch> {
        let account = crate::model::Account {
            runtime: runtime.into(),
            machine: launch.machine.clone(),
            name: launch.account.as_ref().map(|a| a.name.clone()),
        };
        if let Some(h) = self.health.get(&account).filter(|h| h.retry_ms.is_some())
            && (h.agent.is_some() || !h.probe.as_ref().is_some_and(|p| p.matches_launch(launch)))
        {
            return None;
        }
        if self.launch_refused(launch).is_some() {
            return None;
        }
        let role = launch.brief.role;
        let current = if launch.discussion.is_some() {
            Some(launch.clone())
        } else if let Some(resume) = launch.resume.as_ref().filter(|r| r.by_person) {
            self.launch_resume(&resume.from).ok()
        } else if let Some(id) = &launch.brief.issue {
            if self
                .stage_group(&self.issues[id], crate::model::Step::of(role))
                .as_ref()
                != Some(&launch.group)
                || (role == Role::Author && self.issues[id].folder != launch.folder)
            {
                return None;
            }
            self.launch_for(
                &launch.group,
                role,
                id,
                launch.folder.as_ref(),
                launch.stage.as_deref(),
                launch.seat.as_deref(),
                0,
            )
        } else if role == Role::Analyst {
            self.launch_analyst(&launch.group)
        } else {
            self.launch_investigator(&launch.group)
        }?;
        (launch.same_target(&current)
            && launch
                .check
                .as_ref()
                .is_none_or(|c| c.session == self.session_stage(&current).and_then(|s| s.session)))
        .then_some(current)
    }

    /// Whether this work still has a launch or cancellation in flight.
    pub fn launch_pending(&self, agent: &AgentId) -> bool {
        self.launches
            .values()
            .flatten()
            .any(|a| a.agent == *agent && a.phase == Phase::Pending)
    }

    /// The common launch gate, including fresh sessions and every kind of resume.
    pub fn launch_wait(&self, launch: &Launch, runtime: &str, now_ms: u64) -> Option<Wait> {
        let key = Key::for_launch(launch);
        let account =
            crate::quota::Key::new(runtime, launch.account.as_ref().map(|a| a.name.as_str()));
        self.rate_wait(&key, &launch.machine, &account, now_ms)
            .or_else(|| self.quota_launch_wait(launch, &account))
    }

    /// The wait [`Self::launch_wait`] finds for the launch `effect` leads to, before it takes a slot.
    pub(crate) fn start_wait(&self, effect: &Effect, now_ms: u64) -> Option<Wait> {
        if self.launches.is_empty() && self.quotas.is_empty() {
            return None;
        }
        let account = self.account_of_start(effect)?;
        let (group, role, issue) = match effect {
            Effect::StartAgent {
                group, role, issue, ..
            } => (group.clone(), *role, Some(issue)),
            Effect::StartReview { issue, .. } => (
                self.stage_group(self.issues.get(issue)?, Step::Review)?,
                Role::Reviewer,
                Some(issue),
            ),
            Effect::Investigate { group } => (group.clone(), Role::Investigator, None),
            Effect::Analyse { group } => (group.clone(), Role::Analyst, None),
            _ => return None,
        };
        let seat = issue
            .filter(|_| role == Role::Reviewer)
            .and_then(|i| self.next_unstarted_seat(i, &[]));
        let (stage, seat) = match seat {
            Some((stage, _, seat)) => (Some(stage), Some(seat)),
            None => (issue.and_then(|i| self.launch_stage(i, role)), None),
        };
        let key = match (issue, stage) {
            (Some(issue), Some(stage)) => Key::Seat {
                issue: issue.clone(),
                role,
                stage,
                seat,
            },
            _ => Key::new(&group, issue, role),
        };
        let quota = crate::quota::Key::new(&account.runtime, account.name.as_deref());
        self.rate_wait(&key, &account.machine, &quota, now_ms)
            .or_else(|| {
                let start = crate::outage::Probe::of(effect);
                self.quota_wait(&quota, |probe| Some(probe) == start.as_ref())
            })
    }

    fn rate_wait(
        &self,
        key: &Key,
        on: &MachineId,
        account: &crate::quota::Key,
        now_ms: u64,
    ) -> Option<Wait> {
        if let Some(a) = self
            .launches
            .get(key)
            .into_iter()
            .flatten()
            .find(|a| a.phase == Phase::Pending)
        {
            return Some(Wait {
                reason: format!(
                    "{key}: {} has an unresolved launch or cancellation",
                    a.agent
                ),
                until_ms: None,
            });
        }
        let own = self
            .launches
            .get(key)
            .into_iter()
            .flatten()
            .map(|a| a.at_ms)
            .collect();
        let all = || self.launches.values().flatten();
        let machine = all()
            .filter(|a| a.machine == *on)
            .map(|a| a.at_ms)
            .collect();
        let under = all()
            .filter(|a| a.account.as_ref() == Some(account))
            .map(|a| a.at_ms)
            .collect();
        let until = [
            rate(own, now_ms, WINDOW_MS, STARTS),
            rate(machine, now_ms, BURST_MS, BURST),
            rate(under, now_ms, BURST_MS, BURST),
        ]
        .into_iter()
        .flatten()
        .max();
        until.map(|until_ms| Wait {
            reason: format!("{key}: launch rate limit; next attempt at {until_ms} ms"),
            until_ms: Some(until_ms),
        })
    }

    /// The next time a retained launch attempt can leave a rate window.
    pub fn launch_due_ms(&self, now_ms: u64) -> Option<u64> {
        let mut due: Vec<u64> = self
            .launches
            .values()
            .filter_map(|a| {
                rate(
                    a.iter().map(|a| a.at_ms).collect(),
                    now_ms,
                    WINDOW_MS,
                    STARTS,
                )
            })
            .collect();
        let mut machines: BTreeMap<&MachineId, Vec<u64>> = BTreeMap::new();
        let mut accounts: BTreeMap<&crate::quota::Key, Vec<u64>> = BTreeMap::new();
        for a in self.launches.values().flatten() {
            machines.entry(&a.machine).or_default().push(a.at_ms);
            if let Some(account) = &a.account {
                accounts.entry(account).or_default().push(a.at_ms);
            }
        }
        due.extend(
            machines
                .into_values()
                .chain(accounts.into_values())
                .filter_map(|times| rate(times, now_ms, BURST_MS, BURST)),
        );
        due.into_iter().min()
    }

    /// Unresolved external starts, including those recovered after a daemon restart.
    pub fn launch_problems(&self) -> BTreeMap<String, String> {
        self.launches
            .iter()
            .filter_map(|(key, attempts)| {
                let pending = attempts.iter().find(|a| a.phase == Phase::Pending)?;
                Some((
                    format!("launch {key}"),
                    format!(
                        "{}: waiting for its launch or cancellation to be resolved",
                        pending.agent
                    ),
                ))
            })
            .collect()
    }
}
