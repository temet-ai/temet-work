//! Which group does each stage of an issue: a group does only the stages its
//! `does` names, and at most one group does each stage for a project and
//! milestone. An issue whose next stage no group does says so ([`World::waits`]).

use temet_work_model::stages::StageSource;
pub(crate) use temet_work_model::stages::{Chosen, Pick, Selection};

use crate::effect::Effect;
use crate::ids::{GroupId, IssueId, MachineId, ProjectId};
use crate::model::{Group, Issue, Role, Stage, Step};
use crate::route::{Place, Routed, Who};
use crate::settings::{Scope, Value};
use crate::view::{Wait, WaitKind};
use crate::world::World;

impl World {
    /// The group the configuration lists that does `step` for `issue`: it
    /// names the step and its scope covers the issue.
    pub fn group_for(&self, issue: &Issue, step: Step) -> Option<&Group> {
        self.groups
            .values()
            .find(|g| g.does(step) && self.takes(g, issue))
    }

    /// The group whose agent does `step` on `issue` now: the group that holds it, when that
    /// group does the step, still covers the issue and is in the file of the machine it is
    /// worked from, else the one that does the step for the issue's project and milestone.
    pub fn stage_group(&self, issue: &Issue, step: Step) -> Option<GroupId> {
        if let Some(id) = &issue.group {
            match self.groups.get(id) {
                None => return Some(id.clone()),
                Some(g)
                    if g.does(step)
                        && (self.in_scope(g, issue) || self.project_leaving(issue))
                        && (self.serves(g, issue) || self.group_for(issue, step).is_none()) =>
                {
                    return Some(id.clone());
                }
                Some(_) => {}
            }
        }
        self.group_for(issue, step).map(|g| g.id.clone())
    }

    /// The step `issue` waits on next, by its stage, while its approval is not
    /// in. None once it merges, and for an issue past its agents.
    pub fn next_step(&self, issue: &Issue) -> Option<Step> {
        match issue.stage {
            Stage::New | Stage::Refining => Some(Step::Refine),
            Stage::Ready | Stage::Working | Stage::Fixing { .. } => Some(Step::Author),
            Stage::InReview { .. } if !issue.review_ok => Some(Step::Review),
            Stage::Arbitration { .. } if !issue.review_ok => Some(Step::Arbitrate),
            _ => None,
        }
    }

    /// The pull request a person is to merge next for `issue`: the first one not
    /// yet merged ([`World::repos_of`]), with its repository, number and address.
    /// None unless the issue is merging by a person.
    pub fn person_to_merge(&self, issue: &Issue) -> Option<(ProjectId, String, Option<String>)> {
        if issue.stage != Stage::Merging || !self.person_merges(&issue.id) {
            return None;
        }
        let (repo, number) = self
            .pulls_of(issue)
            .into_iter()
            .find(|(repo, _)| !issue.merged.contains(*repo))?;
        let url = self
            .addresses
            .get(repo)
            .and_then(|a| a.code.as_deref())
            .map(|code| format!("{}/pull/{number}", code.trim_end_matches('/')));
        Some((repo.clone(), number.clone(), url))
    }

    /// Why `issue` waits for a person, a passing check or a group to do its next step.
    pub fn waits(&self, issue: &Issue) -> Option<String> {
        self.stage_waits(issue).into_iter().next().map(|w| w.words)
    }

    pub(crate) fn stage_waits(&self, issue: &Issue) -> Vec<Wait> {
        let mut waits = Vec::new();
        let mut add = |kind, words| waits.push(Wait { kind, words });
        if let Some(why) = issue.move_wait() {
            add(WaitKind::MissingInput, why.into());
        }
        if !issue.main_red.is_empty()
            && matches!(
                issue.stage,
                Stage::InReview { .. } | Stage::Arbitration { .. }
            )
        {
            let checks: Vec<&str> = issue.main_red.iter().map(|m| m.check.as_str()).collect();
            let mut filed: Vec<String> = Vec::new();
            for f in issue.main_red.iter().filter_map(|m| m.filed.as_ref()) {
                if !filed.contains(&f.to_string()) {
                    filed.push(f.to_string());
                }
            }
            add(
                WaitKind::MainRed,
                if filed.is_empty() {
                    format!("main is red: {}", checks.join(", "))
                } else {
                    format!("main is red: {} ({})", checks.join(", "), filed.join(", "))
                },
            );
        }
        if let Some((repo, number, url)) = self.person_to_merge(issue) {
            add(
                WaitKind::PersonMerge,
                match url {
                    Some(url) => format!("a person to merge {url}"),
                    None => format!("a person to merge pull request {number} of {repo}"),
                },
            );
        }
        for stage in self.failed_after_merge(issue) {
            add(
                WaitKind::StageFailed,
                format!("{stage} failed after the merge; start it again once the cause is gone"),
            );
        }
        if issue.stage == Stage::New && issue.group.is_none() && issue.from_outside {
            add(
                WaitKind::PersonIntake,
                format!(
                    "a person to take in this outside issue with temet-work refine {} --send",
                    issue.id
                ),
            );
        }
        if let Some(step) = self.next_step(issue)
            && self.stage_group(issue, step).is_none()
        {
            add(WaitKind::NoGroup, Self::none_does(issue, step));
        }
        waits
    }

    /// That no group does `step` for issues like `issue`: "no group authors
    /// rota's Next issues", "no group refines rota's issues with no milestone".
    pub fn none_does(issue: &Issue, step: Step) -> String {
        let of = &issue.id.project;
        match &issue.milestone {
            Some(m) => format!("no group {} {of}'s {m} issues", step.verb()),
            None => format!("no group {} {of}'s issues with no milestone", step.verb()),
        }
    }

    /// Each effect that starts an agent on an issue, started by the group that
    /// does that agent's stage of the issue now ([`World::stage_group`]); one
    /// no group does is dropped.
    pub(crate) fn retarget(&self, effects: Vec<Effect>) -> Vec<Effect> {
        effects
            .into_iter()
            .filter_map(|e| match e {
                Effect::StartAgent {
                    role,
                    issue,
                    folder,
                    group,
                } => {
                    let Some(i) = self.issues.get(&issue) else {
                        return Some(Effect::StartAgent {
                            group,
                            role,
                            issue,
                            folder,
                        });
                    };
                    self.stage_group(i, Step::of(role))
                        .map(|group| Effect::StartAgent {
                            group,
                            role,
                            issue,
                            folder,
                        })
                }
                Effect::StartReview { issue, round } => {
                    let reviews = self
                        .issues
                        .get(&issue)
                        .is_none_or(|i| self.stage_group(i, Step::Review).is_some());
                    reviews.then_some(Effect::StartReview { issue, round })
                }
                other => Some(other),
            })
            .collect()
    }

    /// What an agent of `role` that `group` starts on `issue` runs: a person's value,
    /// else the ladder ([`crate::escalate`]), else a plan's, else an experiment variant's,
    /// else the stage's, else the group's agent. A switched agent outranks the middle three.
    pub fn chosen(&self, group: &GroupId, role: Role, issue: Option<&IssueId>) -> Chosen {
        self.selection(group, role, issue).into()
    }

    pub fn selection(&self, group: &GroupId, role: Role, issue: Option<&IssueId>) -> Selection {
        self.selection_at_machine(group, role, issue, None)
    }

    /// [`Self::chosen`] for a start on `machine`.
    pub(crate) fn chosen_on(
        &self,
        group: &GroupId,
        role: Role,
        issue: Option<&IssueId>,
        machine: &MachineId,
    ) -> Chosen {
        self.selection_at_machine(group, role, issue, Some(machine))
            .into()
    }

    fn selection_at_machine(
        &self,
        group: &GroupId,
        role: Role,
        issue: Option<&IssueId>,
        machine: Option<&MachineId>,
    ) -> Selection {
        let stage = issue
            .and_then(|id| self.issues.get(id))
            .and_then(|i| i.flow.as_ref())
            .filter(|f| match role {
                Role::Reviewer | Role::Arbiter => f.review.is_some(),
                Role::Author | Role::Refiner => f.review.is_none(),
                _ => false,
            })
            .map(|f| f.stage.as_str());
        self.selection_on(group, role, issue, stage, None, machine)
    }

    /// [`Self::chosen`] with overrides for the given flow stage and reviewer seat.
    pub fn chosen_for(
        &self,
        group: &GroupId,
        role: Role,
        issue: Option<&IssueId>,
        stage_name: Option<&str>,
        seat: Option<&str>,
    ) -> Chosen {
        self.selection_on(group, role, issue, stage_name, seat, None)
            .into()
    }

    /// What an agent of `role` runs in the given stage and seat on `machine`, or where it
    /// would run when none is given (`World::place_of`), and where each value is from.
    pub fn selection_on(
        &self,
        group: &GroupId,
        role: Role,
        issue: Option<&IssueId>,
        stage_name: Option<&str>,
        seat: Option<&str>,
        machine: Option<&MachineId>,
    ) -> Selection {
        let at = self
            .routes_work()
            .then(|| self.place_of(Some(group), role, issue, None, machine));
        if let Some(id) = issue
            && let Some(node) = self.instruction_stage(id, role, stage_name)
        {
            let source = if node.revision.is_some() {
                StageSource::Workflow
            } else if node
                .inputs
                .get(&id.project)
                .is_some_and(|input| input.default)
            {
                StageSource::BuiltIn
            } else {
                StageSource::Project
            };
            return self.selection_at(
                Some(group),
                role,
                issue,
                Some((&node.stage, &source)),
                seat,
                at.as_ref(),
            );
        }
        let flow = issue.map(|id| {
            let (mut flow, fallback) = self.project_flow_with_fallback(&id.project);
            let source = if let Some(stages) = self.saved_stages(id) {
                flow.use_stages(stages);
                StageSource::Workflow
            } else if fallback {
                StageSource::BuiltIn
            } else {
                StageSource::Project
            };
            (flow, source)
        });
        let stage = flow.as_ref().and_then(|(f, source)| {
            stage_name
                .and_then(|name| f.stage_by_name(name))
                .or_else(|| f.stage_of(Step::of(role)))
                .map(|stage| (stage, source))
        });
        self.selection_at(Some(group), role, issue, stage, seat, at.as_ref())
    }

    /// What a warm session of `project`'s `stage` runs on `machine`, or why none may start.
    pub(crate) fn warm_choice(
        &self,
        group: &GroupId,
        role: Role,
        project: &ProjectId,
        stage: &crate::flow::Stage,
        machine: &MachineId,
    ) -> Result<Chosen, String> {
        let at = self
            .routes_work()
            .then(|| self.place_of(Some(group), role, None, Some(project), Some(machine)));
        let stage = Some((stage, &StageSource::Project));
        let selection = self.selection_at(Some(group), role, None, stage, None, at.as_ref());
        match selection.refused {
            Some(why) => Err(why),
            None => Ok(selection.into()),
        }
    }

    pub fn chosen_at(
        &self,
        group: Option<&GroupId>,
        role: Role,
        issue: Option<&IssueId>,
        stage: Option<&crate::flow::Stage>,
        seat: Option<&str>,
    ) -> Chosen {
        let at = self
            .routes_work()
            .then(|| self.place_of(group, role, issue, None, None));
        self.selection_at(
            group,
            role,
            issue,
            stage.map(|s| (s, &StageSource::Workflow)),
            seat,
            at.as_ref(),
        )
        .into()
    }

    fn selection_at(
        &self,
        group: Option<&GroupId>,
        role: Role,
        issue: Option<&IssueId>,
        stage: Option<(&crate::flow::Stage, &StageSource)>,
        seat: Option<&str>,
        at: Option<&Place>,
    ) -> Selection {
        let step = issue
            .and_then(|id| self.issues.get(id))
            .filter(|_| role == Role::Author)
            .and_then(|i| i.escalations.last());
        let given = |key: &str, person_only: bool| {
            self.task_entry(issue?, role, key)
                .filter(|e| !person_only || !crate::settings::is_agent(&e.by))
                .map(|e| (e.value.to_string(), Pick::Task(e.by.clone())))
        };
        let mut refused = None;
        let matched = at.and_then(|at| {
            let stage = stage.map(|(s, _)| s.name.as_str());
            self.route_for(&at.job(Who::Role(role), stage, seat))
                .unwrap_or_else(|why| {
                    refused = Some(why);
                    None
                })
        });
        let mut routed = matched.map(|r| Routed {
            route: r.id.clone(),
            followed: false,
            passed: Vec::new(),
        });
        let mut pass = |why: String| {
            if let Some(routed) = &mut routed {
                routed.passed.push(why);
            }
        };
        let pin = given("runtime", true).map(|(runtime, _)| runtime);
        let route = matched.filter(|r| match &pin {
            Some(pin) if !r.agents.iter().any(|a| &a.runtime == pin) => {
                pass(format!("every agent: a person set runtime {pin}"));
                false
            }
            _ => true,
        });
        let switched = step.and_then(|e| e.agent.clone()).filter(|a| {
            let kept = route.is_none_or(|r| r.reaches(a));
            if !kept {
                pass(format!(
                    "escalation to {}: no agent of the route escalates to it",
                    a.id
                ));
            }
            kept
        });
        let step = step.filter(|e| e.agent.is_none() || switched.is_some());
        let stage =
            stage.filter(|(_, source)| route.is_none() || matches!(source, StageSource::Workflow));
        let option = route.filter(|_| switched.is_none()).map(|r| {
            let machine = &at.expect("a route has a place").machine;
            let mut eligible = Vec::new();
            for a in &r.agents {
                match self.runtime_refused(machine, &a.runtime) {
                    Some(why) => pass(format!("{}: {why}", a.id)),
                    None => eligible.push(a),
                }
            }
            let of = |runtime: &str| eligible.iter().find(|a| a.runtime == runtime).copied();
            if let Some(pin) = &pin {
                return r.agents.iter().find(|a| &a.runtime == pin);
            }
            if let Some((runtime, id)) = issue.and_then(|i| self.experiment_value(i, role, "runtime"))
            {
                if of(&runtime).is_none() {
                    refused.get_or_insert(format!(
                        "experiment {} runs {runtime}, and route {} lists no agent that may run it on {machine}",
                        id.0, r.id
                    ));
                }
                return of(&runtime).or(r.agents.first());
            }
            let program = stage.and_then(|(s, _)| self.stage_program(s, role, seat));
            if let Some(program) = program {
                if let Some(a) = of(&program) {
                    return Some(a);
                }
                pass(format!(
                    "the issue's workflow: it names {program}, and the route lists no agent that may run it on {machine}"
                ));
            }
            if eligible.is_empty() {
                refused.get_or_insert(format!(
                    "route {} has no agent {machine} may start",
                    r.id
                ));
            }
            eligible.first().copied().or(r.agents.first())
        });
        let agent = switched
            .clone()
            .or_else(|| option.flatten().cloned())
            .or_else(|| {
                group
                    .filter(|_| route.is_none())
                    .and_then(|id| self.groups.get(id))
                    .and_then(|g| g.agents.get(&role))
                    .cloned()
            });
        let from_agent = |v: String| {
            (
                v,
                match route {
                    _ if switched.is_some() => Pick::Escalation,
                    Some(r) => Pick::Route(r.id.clone()),
                    None => Pick::Agent,
                },
            )
        };
        let task = |key: &str| {
            given(
                key,
                switched.is_some() || (route.is_some() && key == "runtime"),
            )
        };
        let experiment = |key: &str| {
            self.experiment_value(issue?, role, key)
                .filter(|_| switched.is_none())
                .map(|(v, id)| (v, Pick::Experiment(id)))
        };
        let from_stage = |value: String| {
            let source = match stage {
                Some((s, StageSource::Workflow)) => Pick::Workflow(s.name.clone()),
                Some((s, StageSource::Project)) => Pick::Flow(s.name.clone()),
                _ => Pick::BuiltIn,
            };
            (value, source)
        };
        let stage = stage
            .filter(|_| switched.is_none())
            .map(|(s, _)| s)
            .filter(|s| {
                route.is_none()
                    || self
                        .stage_program(s, role, seat)
                        .is_none_or(|p| agent.as_ref().is_some_and(|a| a.runtime == p))
            });
        let reviewer = stage
            .filter(|s| {
                role == Role::Reviewer
                    && seat.is_some_and(|name| s.reviewers.iter().any(|n| n == name))
            })
            .and_then(|s| s.reviewer_choices.get(seat?));
        let catalog = self.catalog.get("runtime");
        let program = |v: &Option<String>| v.clone().filter(|r| crate::flow::built(r, catalog));
        let reviewer_program = reviewer.and_then(|r| program(&r.program));
        let stage_program = stage.and_then(|s| program(&s.program));
        let runtime = task("runtime")
            .or_else(|| experiment("runtime"))
            .or_else(|| reviewer_program.clone().map(from_stage))
            .or_else(|| stage_program.clone().map(from_stage))
            .or_else(|| agent.as_ref().map(|a| from_agent(a.runtime.clone())));
        let runs = runtime
            .as_ref()
            .map(|(v, _)| v)
            .or_else(|| catalog?.default.as_ref());
        let own = agent.as_ref().filter(|a| runs == Some(&a.runtime));
        let takes = runs.and_then(|r| Some((r, catalog?.takes.get(r)?)));
        let model_of = |program: &Option<String>, model: &Option<String>| {
            model.clone().filter(|v| {
                (program.is_none() || program.as_ref() == runs)
                    && takes.is_none_or(|(r, t)| t.check_model(r, v).is_ok())
            })
        };
        let effort_of = |effort: &Option<String>| {
            effort
                .clone()
                .filter(|v| takes.is_none_or(|(r, t)| t.check_effort(r, v).is_ok()))
        };
        let variant_model = || {
            experiment("model")
                .filter(|_| experiment("runtime").is_none_or(|(r, _)| runs == Some(&r)))
        };
        let takes_model =
            |v: &str| route.is_none() || takes.is_none_or(|(r, t)| t.check_model(r, v).is_ok());
        let takes_effort =
            |v: &str| route.is_none() || takes.is_none_or(|(r, t)| t.check_effort(r, v).is_ok());
        let name = runs.map_or("its runtime", String::as_str);
        if route.is_some() {
            let others = catalog.into_iter().flat_map(|c| &c.allowed);
            for other in others.filter(|r| Some(*r) != runs) {
                let key = format!("model.{other}");
                if let Some((v, _)) = task(&key) {
                    pass(format!("{key} {v}: the route runs {name}"));
                }
            }
            let own_model = runs.is_some_and(|r| task(&format!("model.{r}")).is_some());
            for (key, kept, variant, set) in [
                (
                    "model",
                    &takes_model as &dyn Fn(&str) -> bool,
                    variant_model(),
                    own_model,
                ),
                ("effort", &takes_effort, experiment("effort"), false),
            ] {
                let given = task(key);
                if let Some((v, _)) = given.as_ref().filter(|(v, _)| !kept(v)) {
                    pass(format!("{key} {v}: {name} does not take it"));
                }
                let set = set || given.is_some_and(|(v, _)| kept(&v));
                if let Some((v, Pick::Experiment(id))) = variant.filter(|(v, _)| !set && !kept(v)) {
                    let why = format!(
                        "experiment {} sets {key} {v}, which {name} does not take",
                        id.0
                    );
                    if pin.is_some() {
                        pass(why);
                    } else {
                        refused.get_or_insert(why);
                    }
                }
            }
        }
        let set = runs
            .and_then(|r| task(&format!("model.{r}")))
            .or_else(|| task("model").filter(|(v, _)| takes_model(v)));
        let unset = variant_model()
            .filter(|(v, _)| takes_model(v))
            .or_else(|| {
                reviewer
                    .and_then(|r| model_of(&reviewer_program, &r.model))
                    .map(from_stage)
            })
            .or_else(|| {
                stage
                    .and_then(|s| model_of(&stage_program, &s.model))
                    .map(from_stage)
            })
            .or_else(|| own.map(|a| from_agent(a.model.clone())));
        let model_changed = set
            .as_ref()
            .is_some_and(|(v, _)| unset.as_ref().is_none_or(|(u, _)| u != v));
        let model = set.or(unset);
        let unstepped = || {
            task("effort")
                .filter(|(v, _)| takes_effort(v))
                .or_else(|| experiment("effort").filter(|(v, _)| takes_effort(v)))
                .or_else(|| reviewer.and_then(|r| effort_of(&r.effort)).map(from_stage))
                .or_else(|| stage.and_then(|s| effort_of(&s.effort)).map(from_stage))
                .or_else(|| own.and_then(|a| a.effort.clone()).map(from_agent))
        };
        let rank = |v: &str| takes.and_then(|(_, t)| t.efforts.iter().position(|e| e == v));
        let effort = match step {
            Some(e) => given("effort", true)
                .filter(|(v, _)| takes_effort(v))
                .or_else(|| {
                    let stepped = e.effort.clone().map(|v| (v, Pick::Escalation));
                    if route.is_none() {
                        return stepped;
                    }
                    let base = unstepped();
                    let least = base.as_ref().and_then(|(v, _)| rank(v));
                    stepped
                        .filter(|(v, _)| takes_effort(v) && rank(v) >= least)
                        .or(base)
                }),
            None => unstepped(),
        };
        if let Some(routed) = &mut routed {
            routed.followed = route.is_some();
        }
        if let (None, Some(at), Some(runs)) = (&refused, at, runs) {
            refused = self.runtime_refused(&at.machine, runs);
        }
        Selection {
            runtime,
            model,
            effort,
            agent,
            model_changed,
            routed,
            refused,
        }
    }

    /// The program `stage` names for `role` and `seat`, when this build has it.
    fn stage_program(
        &self,
        stage: &crate::flow::Stage,
        role: Role,
        seat: Option<&str>,
    ) -> Option<String> {
        let named = |v: &Option<String>| {
            v.clone()
                .filter(|r| crate::flow::built(r, self.catalog.get("runtime")))
        };
        seat.filter(|seat| role == Role::Reviewer && stage.reviewers.iter().any(|n| n == seat))
            .and_then(|seat| stage.reviewer_choices.get(seat))
            .and_then(|r| named(&r.program))
            .or_else(|| named(&stage.program))
    }

    /// The value of `key` set for `issue` that an agent of `role` runs, the
    /// role's own before the one for every role, and whether a person set it.
    pub fn task_setting(&self, issue: &IssueId, role: Role, key: &str) -> Option<(String, bool)> {
        self.task_entry(issue, role, key)
            .map(|e| (e.value.to_string(), !crate::settings::is_agent(&e.by)))
    }

    fn task_entry(
        &self,
        issue: &IssueId,
        role: Role,
        key: &str,
    ) -> Option<&crate::settings::Entry> {
        let at = Scope::Task(issue.clone());
        self.settings
            .get(&(at.clone(), Some(role), key.to_string()))
            .or_else(|| self.settings.get(&(at, None, key.to_string())))
    }

    /// The runtime the author of `issue` runs: the issue's own, else that of the
    /// agent the group that authors it names, else the build's default.
    pub fn author_runtime(&self, issue: &Issue) -> Option<String> {
        let group = self.stage_group(issue, Step::Author)?;
        let chosen = self.chosen(&group, Role::Author, Some(&issue.id));
        chosen
            .runtime
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
    }

    /// The text each of `repos` adds to an investigator's or analyst's brief:
    /// the file its own `[briefs]` names for the role, under the repository's
    /// name. A stage's role takes its text from the stage file instead.
    pub fn brief_notes(&self, repos: &[ProjectId], role: Role) -> Vec<(ProjectId, String)> {
        if !matches!(role, Role::Investigator | Role::Analyst) {
            return Vec::new();
        }
        repos
            .iter()
            .filter_map(|p| {
                let e = self.settings.get(&(
                    Scope::Project(p.clone()),
                    Some(role),
                    "brief".to_string(),
                ))?;
                match &e.value {
                    Value::Text(t) => Some((p.clone(), t.clone())),
                    _ => None,
                }
            })
            .collect()
    }

    /// What each of `repos` tells an agent of `role` on `issue`: its stage file's
    /// text ([`World::stage_text`]) or [`World::brief_notes`], or the text of an
    /// experiment's brief variant that reaches the issue.
    pub fn brief_notes_on(
        &self,
        issue: &IssueId,
        repos: &[ProjectId],
        role: Role,
    ) -> Vec<(ProjectId, String)> {
        self.brief_notes_for_stage(issue, repos, role, None, None)
    }

    /// [`Self::brief_notes_on`] for a specific named flow stage and reviewer seat.
    pub fn brief_notes_for_stage(
        &self,
        issue: &IssueId,
        repos: &[ProjectId],
        role: Role,
        stage: Option<&str>,
        seat: Option<&str>,
    ) -> Vec<(ProjectId, String)> {
        let mut notes = self.brief_notes(repos, role);
        notes.extend(
            repos
                .iter()
                .map(|p| (p.clone(), self.stage_text_for(issue, p, role, stage, seat)))
                .filter(|(_, t)| !t.is_empty()),
        );
        if let Some((e, crate::experiment::Variant::Brief { role: r, text })) =
            self.experiment_for(issue)
            && *r == role
            && repos.contains(&e.project)
        {
            match notes.iter_mut().find(|(p, _)| *p == e.project) {
                Some(n) => n.1.clone_from(text),
                None => notes.push((e.project.clone(), text.clone())),
            }
        }
        if matches!(
            role,
            Role::Refiner | Role::Author | Role::Reviewer | Role::Arbiter
        ) && let Some((text, true)) = self.task_setting(issue, role, "brief")
        {
            notes.push((
                issue.project.clone(),
                format!("Person's instructions for {issue}:\n{text}"),
            ));
        }
        notes
    }
}
