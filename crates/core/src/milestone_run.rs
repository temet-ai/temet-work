//! How a milestone is run: with its group, running, paused or stopped, the stage a run goes
//! up to, the times a run, pause or stop is set for, and the reading of such a time.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::ids::{IssueId, ProjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Hash, PartialEq, Eq)]
enum Graph {
    Project(ProjectId),
    Saved([u8; 32]),
    Pinned(IssueId, usize, u32, Option<u64>),
}

type Limits = HashMap<(Graph, String), Option<Arc<HashSet<String>>>>;

thread_local! {
    static LIMITS: std::cell::RefCell<Option<Limits>> = const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    pub(crate) static TRAVERSALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) struct GraphPass(bool);

impl GraphPass {
    pub(crate) fn begin() -> Self {
        LIMITS.with_borrow_mut(|cache| {
            let outer = cache.is_none();
            if outer {
                *cache = Some(HashMap::new());
            }
            Self(outer)
        })
    }
}

impl Drop for GraphPass {
    fn drop(&mut self) {
        if self.0 {
            LIMITS.with_borrow_mut(|cache| *cache = None);
        }
    }
}

fn walk() {
    #[cfg(test)]
    TRAVERSALS.set(TRAVERSALS.get() + 1);
}

impl crate::World {
    pub(crate) fn index_workflow_graph(&mut self, row: &crate::model::IssueWorkflow) {
        let Some(stages) = row.stages.as_ref().and_then(|s| s.checked()) else {
            self.workflow_graphs.remove(&row.issue);
            return;
        };
        walk();
        let mut hash = Sha256::new();
        for stage in stages {
            hash.update(serde_json::to_vec(&(&stage.name, &stage.after)).expect("stage names"));
        }
        self.workflow_graphs
            .insert(row.issue.clone(), hash.finalize().into());
    }

    pub(crate) fn milestone_limit(
        &self,
        id: &IssueId,
        repo: &ProjectId,
        flow: &crate::flow::Flow,
        pinned: bool,
    ) -> Option<Arc<HashSet<String>>> {
        let target = self.cutoff(id)?;
        let graph = if pinned {
            let selection = &self.issues[id].selection;
            Graph::Pinned(
                id.clone(),
                selection.stages.len(),
                selection.merge_execution,
                self.workflows.get(id).map(|w| w.at_ms),
            )
        } else if self.issue_flows_enabled() && self.saved_stages(id).is_some() {
            let Some(key) = self.workflow_graphs.get(id) else {
                return calculate(flow, target);
            };
            Graph::Saved(*key)
        } else {
            Graph::Project(repo.clone())
        };
        allowed(graph, flow, target)
    }
}

fn calculate(flow: &crate::flow::Flow, target: &str) -> Option<Arc<HashSet<String>>> {
    walk();
    let mut found = false;
    let mut names = HashSet::from([target.to_owned()]);
    for node in flow.stages.iter().rev() {
        found |= node.name == target;
        if names.contains(&node.name) {
            names.extend(node.after.iter().cloned());
        }
    }
    found.then(|| Arc::new(names))
}

fn allowed(graph: Graph, flow: &crate::flow::Flow, target: &str) -> Option<Arc<HashSet<String>>> {
    LIMITS.with_borrow_mut(|cache| {
        let Some(cache) = cache else {
            return calculate(flow, target);
        };
        cache
            .entry((graph, target.to_owned()))
            .or_insert_with(|| calculate(flow, target))
            .clone()
    })
}

use crate::model::Stage;
use crate::view::StageWord;

/// What a person made of a milestone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Nobody ran it: its group works it as it works any of its milestones.
    #[default]
    WithGroup,
    /// A person ran it, to a stage when [`MilestoneRun::until`] says one.
    Running,
    /// Nothing new starts on it; agents at work go on.
    Paused,
    /// Its open issues wait for a person; agents at work finish their stage.
    Stopped,
}

impl RunState {
    /// The word the view and the command line use for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::WithGroup => "with_group",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
        }
    }
}

/// What a command does to a milestone's run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Run it, lifting a pause or a stop.
    Run,
    /// Lift a pause.
    Resume,
    /// Start nothing new on it.
    Pause,
    /// Leave its open issues to a person.
    Stop,
}

impl Action {
    /// Every action, in the order the command line lists them.
    pub const ALL: [Action; 4] = [Self::Run, Self::Resume, Self::Pause, Self::Stop];

    /// The word the command line spells it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Resume => "resume",
            Self::Pause => "pause",
            Self::Stop => "stop",
        }
    }

    /// Reads a word as [`Action::name`] spells it.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|a| a.name() == s)
            .ok_or_else(|| format!("{s} is not run, resume, pause or stop"))
    }
}

/// An action set for a time: when, and for a run, the stage it goes up to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    /// When it takes effect, in milliseconds since 1970.
    pub at_ms: u64,
    /// The stage a run goes up to.
    pub until: Option<StageWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_stage: Option<String>,
}

/// One milestone's run, kept by the daemon.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneRun {
    /// The revision of the run and its scheduled actions.
    #[serde(default, rename = "version")]
    pub revision: u64,
    /// What a person made of it.
    pub state: RunState,
    /// When the state began, in milliseconds since 1970; none in a world replayed without times.
    pub since_ms: Option<u64>,
    /// The last stage a run goes to; none runs every stage.
    pub until: Option<StageWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_stage: Option<String>,
    /// The actions set for a time, each with its time.
    pub pending: BTreeMap<Action, Pending>,
}

/// How far along the loop a stage is, for a run that goes up to a stage: refining 1, the author's
/// stage 2, review with its fixes and arbitration 3, merging 4.
pub fn stage_rank(stage: Stage) -> u8 {
    match stage {
        Stage::New => 0,
        Stage::Refining => 1,
        Stage::Ready | Stage::Working => 2,
        Stage::InReview { .. } | Stage::Fixing { .. } | Stage::Arbitration { .. } => 3,
        Stage::Merging => 4,
        Stage::Done => 5,
    }
}

/// The same rank for a word of the view; none for a word that is no stage a run stops at.
pub fn word_rank(word: StageWord) -> Option<u8> {
    match word {
        StageWord::New => Some(0),
        StageWord::Refining => Some(1),
        StageWord::Ready | StageWord::Working => Some(2),
        StageWord::InReview | StageWord::Fixing | StageWord::Arbitration => Some(3),
        StageWord::Merging => Some(4),
        StageWord::Done => Some(5),
        StageWord::Unknown => None,
    }
}

/// The stages a run goes up to: refining, working, in review and merging.
pub const UNTIL: [StageWord; 4] = [
    StageWord::Refining,
    StageWord::Working,
    StageWord::InReview,
    StageWord::Merging,
];

impl MilestoneRun {
    /// Applies `action`, which began at `at_ms`: a run lifts a pause or a stop and keeps `until`, a
    /// resume lifts a pause, a pause and a stop keep the stage a run went to.
    pub fn act(
        &mut self,
        action: Action,
        until: Option<StageWord>,
        until_stage: Option<String>,
        at_ms: Option<u64>,
    ) {
        match action {
            Action::Run => {
                self.state = RunState::Running;
                self.until = until;
                self.until_stage = until_stage;
            }
            Action::Resume => {
                if self.state != RunState::Paused {
                    return;
                }
                self.state = RunState::Running;
            }
            Action::Pause => self.state = RunState::Paused,
            Action::Stop => self.state = RunState::Stopped,
        }
        self.since_ms = at_ms;
    }

    /// Whether the run keeps an issue at `stage` from going on: it is paused or stopped, or it runs
    /// to a stage the issue is past.
    pub fn blocks(&self, stage: Stage) -> bool {
        match self.state {
            RunState::WithGroup => false,
            RunState::Paused | RunState::Stopped => true,
            RunState::Running => self
                .until
                .and_then(word_rank)
                .is_some_and(|last| stage_rank(stage) > last),
        }
    }
}

/// The time `text` says, in milliseconds since 1970, read in a zone `utc_offset_secs` ahead of
/// UTC at `now_ms`: `hh:mm` is the next such time, `yyyy-mm-dd hh:mm` the time on that day.
/// Anything else is refused, saying what a time looks like.
pub fn parse_at(text: &str, now_ms: u64, utc_offset_secs: i32) -> Result<u64, String> {
    let bad = || format!("{text:?} is not a time: write hh:mm or yyyy-mm-dd hh:mm");
    let offset = i64::from(utc_offset_secs);
    let local_now = i64::try_from(now_ms / 1000).map_err(|_| bad())? + offset;
    let words: Vec<&str> = text.split_whitespace().collect();
    let (day, clock) = match words.as_slice() {
        [clock] => (None, *clock),
        [date, clock] => (Some(*date), *clock),
        _ => return Err(bad()),
    };
    let (h, m) = clock.split_once(':').ok_or_else(bad)?;
    let (h, m) = match (h.parse::<i64>(), m.parse::<i64>()) {
        (Ok(h), Ok(m)) if (0..24).contains(&h) && (0..60).contains(&m) => (h, m),
        _ => return Err(bad()),
    };
    let secs_of_day = h * 3600 + m * 60;
    let local = match day {
        None => {
            let today = local_now.div_euclid(86_400) * 86_400 + secs_of_day;
            if today > local_now {
                today
            } else {
                today + 86_400
            }
        }
        Some(date) => {
            let mut parts = date.split('-');
            let (Some(y), Some(mo), Some(d), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(bad());
            };
            let (Ok(y), Ok(mo), Ok(d)) = (y.parse::<i64>(), mo.parse::<i64>(), d.parse::<i64>())
            else {
                return Err(bad());
            };
            if !(1970..=9999).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
                return Err(bad());
            }
            let days = days_from_civil(y, mo, d);
            if civil_of(days) != (y, mo, d) {
                return Err(format!("{text:?} is not a day on the calendar"));
            }
            days * 86_400 + secs_of_day
        }
    };
    u64::try_from((local - offset) * 1000).map_err(|_| bad())
}

/// The days from the first day of 1970 to the given day of the calendar.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The day of the calendar `days` after the first day of 1970.
fn civil_of(days: i64) -> (i64, i64, i64) {
    let (y, m, d) = crate::investigation::civil(days.max(0) as u64);
    (y as i64, m as i64, d as i64)
}

impl crate::World {
    pub(crate) fn cutoff(&self, id: &crate::ids::IssueId) -> Option<&str> {
        let milestone = self.issues.get(id)?.milestone.as_ref()?;
        self.milestone_runs
            .get(&(id.project.clone(), milestone.clone()))?
            .until_stage
            .as_deref()
    }

    /// Runs, pauses, resumes or stops a milestone, and gives the issues whose next stage may change.
    pub(crate) fn move_milestone(
        &mut self,
        project: &ProjectId,
        milestone: &crate::ids::MilestoneId,
        action: Action,
        (until, until_stage): (Option<StageWord>, &Option<String>),
        at_ms: Option<u64>,
    ) -> Vec<IssueId> {
        let run = self
            .milestone_runs
            .entry((project.clone(), milestone.clone()))
            .or_default();
        let named = run.until_stage.is_some() || until_stage.is_some();
        run.act(action, until, until_stage.clone(), at_ms);
        run.revision += 1;
        if run.state != RunState::Running {
            return Vec::new();
        }
        self.issues
            .values()
            .filter(|i| {
                i.id.project == *project
                    && i.milestone.as_ref() == Some(milestone)
                    && (named || !i.after_merge.is_empty() || i.selection.deferred.is_some())
            })
            .map(|i| i.id.clone())
            .collect()
    }

    /// Whether a project or area has the milestone: its tracker lists it, or an issue names it.
    pub fn has_milestone(
        &self,
        project: &crate::ids::ProjectId,
        milestone: &crate::ids::MilestoneId,
    ) -> bool {
        self.milestones
            .get(project)
            .is_some_and(|listed| listed.contains_key(milestone))
            || self
                .issues
                .values()
                .any(|i| i.id.project == *project && i.milestone.as_ref() == Some(milestone))
    }

    /// The milestone limit that prevents the next stage from starting.
    pub(crate) fn milestone_wait(
        &self,
        issue: &crate::model::Issue,
        flow: &crate::flow::Flow,
    ) -> Option<String> {
        if issue.stage == Stage::Done || (!issue.merged.is_empty() && issue.after_merge.is_empty())
        {
            return None;
        }
        let milestone = issue.milestone.as_ref()?;
        let run = self
            .milestone_runs
            .get(&(issue.id.project.clone(), milestone.clone()))?;
        if !run.blocks(issue.stage) {
            let name = run.until_stage.as_deref()?;
            if !self.waits_at_cutoff(issue, flow) {
                return None;
            }
            return Some(format!("{milestone} runs only to {name}"));
        }
        Some(match (run.state, run.until) {
            (RunState::Running, Some(until)) => {
                format!("{milestone} runs only to {}", flow.stage_name(until))
            }
            (state, _) => format!("{milestone} is {}", state.name()),
        })
    }

    /// The stage `until` names for a run of `milestone`: a word of the loop, or a stage of the
    /// project's flow or of a flow one of the milestone's issues has.
    pub(crate) fn milestone_limit_named(
        &self,
        project: &ProjectId,
        milestone: &crate::ids::MilestoneId,
        until: Option<&str>,
    ) -> Result<(Option<StageWord>, Option<String>), String> {
        let Some(input) = until else {
            return Ok((None, None));
        };
        if UNTIL.iter().any(|word| word.name() == input) {
            return Ok((StageWord::parse(input).ok(), None));
        }
        let mut choices = BTreeMap::new();
        let mut add = |flow: crate::flow::Flow| {
            for stage in flow.stages {
                let name = stage.name;
                let spelling = if name.starts_with("flow:") || StageWord::parse(&name).is_ok() {
                    format!("flow:{name}")
                } else {
                    name.clone()
                };
                choices.insert(spelling, name);
            }
        };
        add(self.project_flow(project));
        for issue in self
            .issues
            .values()
            .filter(|i| i.id.project == *project && i.milestone.as_ref() == Some(milestone))
        {
            if !issue.selection.stages.is_empty() || self.saved_stages(&issue.id).is_some() {
                add(self.selected_flow(&issue.id));
            }
        }
        let Some(name) = choices.remove(input) else {
            let listed = choices
                .keys()
                .map(String::as_str)
                .chain(UNTIL.map(|w| w.name()))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("a run goes up to {listed}, not {input}"));
        };
        Ok((None, Some(name)))
    }

    /// The event a person's run, pause, resume, stop or cancel of a milestone becomes, or why it
    /// is refused. An agent's is refused; so is one the milestone's run does not allow now.
    pub(crate) fn check_milestone_run(
        &self,
        by: Option<&crate::ids::AgentId>,
        command: &crate::Command,
    ) -> Result<crate::Event, String> {
        use crate::Command as C;
        let (project, milestone, action, until, at_ms) = match command {
            C::RunMilestone {
                project,
                milestone,
                until,
                at_ms,
                ..
            } => (project, milestone, Action::Run, until.as_deref(), *at_ms),
            C::PauseMilestone {
                project,
                milestone,
                at_ms,
                ..
            } => (project, milestone, Action::Pause, None, *at_ms),
            C::ResumeMilestone {
                project,
                milestone,
                at_ms,
                ..
            } => (project, milestone, Action::Resume, None, *at_ms),
            C::StopMilestone {
                project,
                milestone,
                at_ms,
                ..
            } => (project, milestone, Action::Stop, None, *at_ms),
            C::CancelMilestoneAt {
                project,
                milestone,
                action,
                ..
            } => (project, milestone, *action, None, None),
            _ => return Err(format!("{} is no milestone command", command.name())),
        };
        let cancel = matches!(command, C::CancelMilestoneAt { .. });
        if let Some(by) = by {
            return Err(format!(
                "{} is a person's: {by} is an agent; an agent finishes its step, and a person \
                 runs a milestone from a shell outside any agent's terminal",
                command.name()
            ));
        }
        if !self.projects.contains_key(project) && !self.areas.contains_key(project) {
            return Err(format!("there is no project {project}"));
        }
        if !self.has_milestone(project, milestone) {
            return Err(format!("{project} has no milestone {milestone}"));
        }
        let (until, until_stage) = self.milestone_limit_named(project, milestone, until)?;
        let run = self
            .milestone_runs
            .get(&(project.clone(), milestone.clone()));
        let state = run.map_or(RunState::WithGroup, |r| r.state);
        let name = format!("{project} milestone {milestone}");
        if cancel {
            if run.is_some_and(|r| r.pending.contains_key(&action)) {
                return Ok(crate::Event::MilestoneActionCancelled {
                    project: project.clone(),
                    milestone: milestone.clone(),
                    action,
                });
            }
            return Err(format!("{name} has no time set to {}", action.name()));
        }
        if at_ms.is_none() {
            match (action, state) {
                (Action::Pause, RunState::Paused) => {
                    return Err(format!("{name} is already paused; resume lifts it"));
                }
                (Action::Pause, RunState::Stopped) => {
                    return Err(format!("{name} is stopped; run it first"));
                }
                (Action::Resume, s) if s != RunState::Paused => {
                    return Err(format!("{name} is not paused; run starts it"));
                }
                (Action::Stop, RunState::Stopped) => {
                    return Err(format!("{name} is already stopped; run starts it"));
                }
                _ => {}
            }
        }
        Ok(match at_ms {
            Some(at_ms) => crate::Event::MilestoneActionSet {
                project: project.clone(),
                milestone: milestone.clone(),
                action,
                until,
                until_stage,
                at_ms,
            },
            None => crate::Event::MilestoneRunSet {
                project: project.clone(),
                milestone: milestone.clone(),
                action,
                until,
                until_stage,
            },
        })
    }
}
