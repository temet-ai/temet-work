//! Which route a start follows, in the file of the daemon that looks after the machine
//! it runs on, and why a start may not run what is chosen for it.

pub use temet_work_model::route::{Job, Route, Routed, Who};

use std::collections::BTreeMap;

use crate::effect::Effect;
use crate::ids::{GroupId, IssueId, MachineId, ProjectId};
use crate::launch::Launch;
use crate::listing::Listing;
use crate::model::{Agent, AgentSpec, Role, Stage, Step};
use crate::settings::Scope;
use crate::stages::Selection;
use crate::world::World;

/// Where a start runs.
pub(crate) struct Place {
    pub(crate) machine: MachineId,
    project: Option<ProjectId>,
    areas: Vec<ProjectId>,
}

/// One start of an issue's stage as it would be made now.
pub struct Preview {
    /// The stage's name.
    pub stage: String,
    /// Its role.
    pub role: Role,
    /// Its reviewer seat.
    pub seat: Option<String>,
    /// The group that starts it.
    pub group: GroupId,
    /// The machine it would run on.
    pub machine: MachineId,
    /// What it would run.
    pub selection: Selection,
    /// Whether the file that decides has routes and none of them matches it.
    pub unmatched: bool,
}

impl World {
    /// Whether a machine's file has a route or names the runtimes a machine may start.
    pub fn routes_work(&self) -> bool {
        self.listings
            .values()
            .any(|l| !l.routes.is_empty() || l.limits.values().any(|m| m.runtimes.is_some()))
    }

    fn file_over(&self, machine: &MachineId) -> Option<&Listing> {
        self.listings
            .get(self.minder(machine).or_else(|| self.only_listed())?)
    }

    /// Why `machine` may not start `runtime`, when its file names the ones it may.
    pub(crate) fn runtime_refused(&self, machine: &MachineId, runtime: &str) -> Option<String> {
        let runtimes = self.file_over(machine)?.limits.get(machine)?;
        let runtimes = runtimes.runtimes.as_ref()?;
        (!runtimes.iter().any(|r| r == runtime)).then(|| {
            format!(
                "{machine} may not start {runtime}: its [[machine]] runtimes are {}",
                runtimes.join(", ")
            )
        })
    }

    /// The route of `machine`'s file that `job` follows; refused when two of the highest
    /// priority match.
    pub(crate) fn route_for(&self, job: &Job<'_>) -> Result<Option<&Route>, String> {
        let Some(file) = self.file_over(job.machine) else {
            return Err(format!(
                "no machine file in use looks after {}, so what may run there is not known",
                job.machine
            ));
        };
        let mut matching: Vec<&Route> = file.routes.iter().filter(|r| r.matches(job)).collect();
        matching.sort_by_key(|r| std::cmp::Reverse(r.priority));
        match matching.as_slice() {
            [a, b, ..] if a.priority == b.priority => Err(format!(
                "routes {} and {} both match with priority {}: give one a higher priority",
                a.id, b.id, a.priority
            )),
            found => Ok(found.first().copied()),
        }
    }

    /// Where a start runs when no launch says it: an author in its folder, or where it
    /// would take one, and any other agent in its readers' folder.
    pub(crate) fn place_of(
        &self,
        group: Option<&GroupId>,
        role: Role,
        issue: Option<&IssueId>,
        project: Option<&ProjectId>,
        machine: Option<&MachineId>,
    ) -> Place {
        let issue = issue.and_then(|id| self.issues.get(id));
        let group = group.and_then(|id| self.groups.get(id));
        let project = project.cloned().or_else(|| match (issue, group) {
            (Some(i), _) => Some(self.folders_of(i)),
            (None, Some(g)) => match self.agent_scope(&g.id, None) {
                Scope::Project(p) | Scope::Area(p) => Some(p),
                _ => None,
            },
            (None, None) => None,
        });
        let machine = machine.cloned().unwrap_or_else(|| match (role, issue) {
            (Role::Author, Some(i)) => i
                .folder
                .as_ref()
                .and_then(|f| self.folders.get(f))
                .map(|f| f.machine.clone())
                .or_else(|| self.machine_for(&i.id, role))
                .or_else(|| {
                    (i.stage == Stage::Ready)
                        .then(|| self.next_start_machine(i))
                        .flatten()
                })
                .unwrap_or_else(|| self.issue_machine(i)),
            (_, Some(i)) => self.reader_place(i, role).0,
            (Role::Analyst, None) => {
                group.map_or_else(|| self.here().clone(), |g| self.analyst_place(g).0)
            }
            (_, None) => {
                group.map_or_else(|| self.here().clone(), |g| self.investigator_place(g).0)
            }
        });
        self.place_in(project, issue.map(|i| &i.id.project), &machine)
    }

    /// `project` on `machine`, with the areas it is in and the one `of` names.
    pub(crate) fn place_in(
        &self,
        project: Option<ProjectId>,
        of: Option<&ProjectId>,
        machine: &MachineId,
    ) -> Place {
        let areas = self
            .areas
            .values()
            .filter(|a| {
                Some(&a.id) == of
                    || Some(&a.id) == project.as_ref()
                    || project.as_ref().is_some_and(|p| a.projects.contains(p))
            })
            .map(|a| a.id.clone())
            .collect();
        Place {
            machine: self.on(machine).clone(),
            project,
            areas,
        }
    }

    /// Why nothing may start `runtime` for what `launch` is for: its route does not list
    /// the runtime, its machine may not start it, or what its issue sets cannot be kept.
    pub(crate) fn route_refuses(&self, launch: &Launch, runtime: &str) -> Option<String> {
        if !self.routes_work() {
            return None;
        }
        let role = launch.brief.role;
        let issue = launch.brief.issue.as_ref();
        let selection = self.selection_on(
            &launch.group,
            role,
            issue,
            launch.stage.as_deref(),
            launch.seat.as_deref(),
            Some(&launch.machine),
        );
        let by_person = launch.resume.as_ref().is_some_and(|r| r.by_person);
        selection.refused.filter(|_| !by_person).or_else(|| {
            let at = self.place_of(
                Some(&launch.group),
                role,
                issue,
                None,
                Some(&launch.machine),
            );
            self.runtime_barred(
                &at,
                role,
                issue,
                launch.stage.as_deref(),
                launch.seat.as_deref(),
                runtime,
            )
        })
    }

    /// Why the session of `agent` may not be carried on: its route or its machine's file
    /// no longer allows its runtime.
    pub(crate) fn route_bars(&self, agent: &Agent) -> Option<String> {
        if !self.routes_work() {
            return None;
        }
        let issue = agent.issue.as_ref();
        let at = self.place_of(
            Some(&agent.group),
            agent.role,
            issue,
            None,
            Some(&agent.machine),
        );
        self.runtime_barred(
            &at,
            agent.role,
            issue,
            agent.stage.as_deref(),
            agent.seat.as_deref(),
            &agent
                .runtime
                .clone()
                .or_else(|| self.catalog.get("runtime")?.default.clone())?,
        )
    }

    fn runtime_barred(
        &self,
        at: &Place,
        role: Role,
        issue: Option<&IssueId>,
        stage: Option<&str>,
        seat: Option<&str>,
        runtime: &str,
    ) -> Option<String> {
        if let Some(why) = self.runtime_refused(&at.machine, runtime) {
            return Some(why);
        }
        let route = match self.route_for(&at.job(Who::Role(role), stage, seat)) {
            Ok(route) => route.filter(|r| !r.runs(runtime))?,
            Err(why) => return Some(why),
        };
        let pinned = issue
            .and_then(|i| self.task_setting(i, role, "runtime"))
            .is_some_and(|(value, person)| person && value == runtime);
        (!pinned).then(|| format!("route {} lists no agent that runs {runtime}", route.id))
    }

    /// Why the start `effect` makes may not run what is chosen for it.
    pub(crate) fn route_stops(&self, effect: &Effect) -> Option<String> {
        if !self.routes_work() {
            return None;
        }
        let machine = self.start_machine(effect)?;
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
        let next = issue
            .filter(|_| role == Role::Reviewer)
            .and_then(|i| self.next_unstarted_seat(i, &[]));
        let stage = match &next {
            Some((stage, ..)) => Some(stage.clone()),
            None => issue.and_then(|i| self.launch_stage(i, role)),
        };
        self.selection_on(
            &group,
            role,
            issue,
            stage.as_deref(),
            next.as_ref().map(|(_, _, seat)| seat.as_str()),
            Some(&machine),
        )
        .refused
    }

    /// The runtimes the reviewers of `issue`'s stages would run, each with their names;
    /// none when no file has a route or names a machine's runtimes.
    pub fn reviewer_runtimes(&self, issue: &IssueId) -> BTreeMap<String, Vec<String>> {
        let default = self.catalog.get("runtime").and_then(|c| c.default.clone());
        let mut out = BTreeMap::<_, Vec<_>>::new();
        for p in self.route_preview(issue) {
            let runtime = p.selection.runtime.map(|(r, _)| r);
            if let (Some(seat), Some(runtime)) = (p.seat, runtime.or_else(|| default.clone())) {
                out.entry(runtime).or_default().push(seat);
            }
        }
        out
    }

    /// The agent a route gives the summaries of `issue`, made on this machine, with the
    /// route's id; none when no route is for them.
    pub fn summary_agent(&self, issue: &IssueId) -> Result<Option<(&str, &AgentSpec)>, String> {
        let Some(i) = self.issues.get(issue).filter(|_| self.routes_work()) else {
            return Ok(None);
        };
        let at = self.place_in(Some(self.folders_of(i)), Some(&issue.project), self.here());
        let route = self.route_for(&at.job(Who::Summary, None, None))?;
        Ok(route.and_then(|r| Some((r.id.as_str(), r.agents.first()?))))
    }

    /// What each session, reviewer and arbiter of `issue`'s stages would run if it started
    /// now; none when no file has a route or names a machine's runtimes.
    pub fn route_preview(&self, issue: &IssueId) -> Vec<Preview> {
        let Some(i) = self.issues.get(issue).filter(|_| self.routes_work()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for stage in &self.issue_flow(issue).stages {
            let mut add = |role: Role, seat: Option<&str>| {
                let Some(group) = self.stage_group(i, Step::of(role)) else {
                    return;
                };
                let machine = self
                    .place_of(Some(&group), role, Some(issue), None, None)
                    .machine;
                let selection = self.selection_on(
                    &group,
                    role,
                    Some(issue),
                    Some(&stage.name),
                    seat,
                    Some(&machine),
                );
                out.push(Preview {
                    stage: stage.name.clone(),
                    role,
                    seat: seat.map(str::to_owned),
                    unmatched: selection.routed.is_none()
                        && self
                            .file_over(&machine)
                            .is_some_and(|f| !f.routes.is_empty()),
                    selection,
                    machine,
                    group,
                });
            };
            match stage.kind {
                crate::flow::Kind::Session if stage.is_worktree() => add(Role::Author, None),
                crate::flow::Kind::Session => add(Role::Refiner, None),
                crate::flow::Kind::Review => {
                    for seat in &stage.reviewers {
                        add(Role::Reviewer, Some(seat));
                    }
                    if stage.arbiter.is_some() {
                        add(Role::Arbiter, None);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

impl Place {
    pub(crate) fn job<'a>(
        &'a self,
        who: Who,
        stage: Option<&'a str>,
        seat: Option<&'a str>,
    ) -> Job<'a> {
        Job {
            machine: &self.machine,
            who,
            project: self.project.as_ref(),
            areas: &self.areas,
            stage,
            seat,
        }
    }
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
