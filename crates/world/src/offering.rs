//! The analyst and the changes it offers: when an analysis starts, what an offering may
//! name, the gates every offering goes through by one function (`crate::offering::offering_events`),
//! and what an analyst may not read (`docs/commands.md`, `docs/objects.md`).

pub use temet_work_model::offering::{
    Analyses, Analysis, AnalysisEnd, CHECK_TRIES, CaseResult, Change, CheckRun, Fall, Gate,
    InstructionRules, LESSON_KINDS, NO_COST_MS, NewLesson, Offer, Offering, OfferingState,
    OfferingStep, Overturned, ReplayChange, ReplayReport, ReplayRun, SCORER_PATHS, TRENDS_RETRY_MS,
    Trigger, WORKING_TRIES, is_hidden, issue_score, judge, piece_text_refused, replay_event,
};

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::cases::Side;
use crate::effect::Effect;
use crate::event::Event;
use crate::experiment::Origin;
use crate::ids::{GroupId, IssueId, MachineId, OfferingId, ProjectId};
use crate::launch::Launch;
use crate::model::{AgentState, Group, Role, Stage, Step};
use crate::settings::Scope;
use crate::trend::DAY_MS;
use crate::world::World;

impl World {
    /// `replay_budget` for an offering's replay, in cents: 0 starts none.
    pub fn offering_replay_budget(&self, o: &Offering) -> u64 {
        self.count_at(&self.agent_scope(&o.group, None), None, "replay_budget")
            .unwrap_or(0)
    }

    /// `analyst_budget` for `group`'s analyst, in cents: 0 starts none.
    pub fn analyst_budget(&self, group: &GroupId) -> u64 {
        self.count_at(&self.agent_scope(group, None), None, "analyst_budget")
            .unwrap_or(0)
    }

    pub fn analyse_every(&self, group: &GroupId) -> u64 {
        self.count_at(&self.agent_scope(group, None), None, "analyse_every")
            .unwrap_or(7)
    }

    /// `eval_main_score` at `scope`.
    pub fn main_score(&self, scope: &Scope) -> String {
        self.text_at(scope, None, "eval_main_score")
            .unwrap_or_else(|| "rounds_after".into())
    }

    /// `eval_cost_ratio` at `scope`, in thousandths.
    pub fn cost_ratio_milli(&self, scope: &Scope) -> u64 {
        self.text_at(scope, None, "eval_cost_ratio")
            .and_then(|t| crate::settings::ratio_milli(&t))
            .unwrap_or(1000)
    }

    /// The group's running analysis.
    pub fn analysing(&self, group: &GroupId) -> Option<&Analysis> {
        self.analyses.get(group).filter(|a| a.running())
    }

    /// Whether `agent` is the analyst of its group's running analysis.
    pub(crate) fn analyses_for(&self, agent: &crate::model::Agent) -> bool {
        agent.role == Role::Analyst
            && agent.issue.is_none()
            && self
                .analysing(&agent.group)
                .is_some_and(|a| a.agent == agent.id && !a.done)
    }
}

impl World {
    /// The groups whose configuration has them analyse.
    pub fn analyst_groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.values().filter(|g| {
            !g.leaving && !(g.projects.is_empty() && g.areas.is_empty()) && g.does(Step::Analyse)
        })
    }

    /// The runtime `group`'s analyst runs on.
    pub fn analyst_runtime(&self, group: &GroupId) -> Option<String> {
        self.chosen(group, Role::Analyst, None)
            .runtime
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
    }

    /// What an analysis has cost, in cents, summed over every analyst agent it
    /// started: an ended one's from its last reading, the running one's from
    /// its latest; and whether the running one has reported none.
    pub fn analysis_cost(&self, a: &Analysis) -> (u64, bool) {
        let mut sum = 0u64;
        let mut missing = false;
        for id in &a.agents {
            let Some(agent) = self.agents.get(id) else {
                continue;
            };
            let cost = if agent.state == AgentState::Ended {
                agent.used.and_then(|u| u.cost_cents)
            } else {
                let cost = self.readings.get(id).and_then(|r| r.cost_cents);
                if cost.is_none() && *id == a.agent {
                    missing = true;
                }
                cost
            };
            sum = sum.saturating_add(cost.unwrap_or(0));
        }
        (sum, missing)
    }

    /// Why a running analysis is over its budget, if it is: its cost reached
    /// `analyst_budget`, or its running analyst has reported no cost 10
    /// minutes after it started.
    pub fn over_budget(&self, a: &Analysis, now_ms: u64) -> Option<(u64, String)> {
        let budget = self.analyst_budget(&a.group);
        let (cents, missing) = self.analysis_cost(a);
        if cents >= budget {
            return Some((
                cents,
                format!("it cost {cents} cents, reaching analyst_budget {budget}"),
            ));
        }
        if !missing || !self.agents.contains_key(&a.agent) {
            return None;
        }
        let first = a.agents.first() == Some(&a.agent);
        let started = self
            .activity
            .started_ms(&a.agent)
            .or(first.then_some(a.started_ms))?;
        (now_ms >= started.saturating_add(NO_COST_MS)).then(|| {
            (
                cents,
                format!(
                    "no running cost reached temet-work from {}'s status line in 10 minutes",
                    a.agent
                ),
            )
        })
    }
}

impl World {
    /// The id for a new analyst: the first after the number of analysts
    /// started that no agent, no analysis and no name in `taken` has.
    pub fn next_analyst(&self, taken: &[String]) -> String {
        let used: BTreeSet<&str> = self
            .agents
            .keys()
            .map(|a| a.0.as_str())
            .chain(
                self.analyses
                    .values()
                    .flat_map(|a| a.agents.iter().chain([&a.agent]))
                    .map(|a| a.0.as_str()),
            )
            .collect();
        let mut n = self
            .agents
            .values()
            .filter(|a| a.role == Role::Analyst)
            .count()
            + 1;
        loop {
            let name = format!("{}-{n}", Role::Analyst.name());
            n += 1;
            if !used.contains(name.as_str()) && !taken.contains(&name) {
                return name;
            }
        }
    }

    /// Whether a trend read is due: a group analyses with a budget above 0,
    /// the daemon is not held, and the latest read is a day old or there is
    /// none.
    pub fn trends_due(&self, now_ms: u64) -> bool {
        !self.held
            && self
                .analyst_groups()
                .any(|g| self.analyst_budget(&g.id) > 0)
            && self
                .trends
                .as_ref()
                .is_none_or(|t| now_ms >= t.at_ms.saturating_add(DAY_MS))
    }

    /// The measure a trend read reads: `eval_main_score` of the first group
    /// that analyses, else the built-in.
    pub fn trend_measure(&self) -> String {
        let scope = self
            .analyst_groups()
            .next()
            .map_or(Scope::Global, |g| self.agent_scope(&g.id, None));
        self.main_score(&scope)
    }

    /// When the next weekly analysis or trend read is due after `now_ms`, so
    /// the daemon is called then and not on a clock. `None` while held, and
    /// when no group analyses with a budget.
    pub fn analysis_due_ms(&self, now_ms: u64) -> Option<u64> {
        if self.held {
            return None;
        }
        let groups: Vec<&Group> = self
            .analyst_groups()
            .filter(|g| self.analyst_budget(&g.id) > 0)
            .collect();
        if groups.is_empty() {
            return None;
        }
        let read = self.trends.as_ref().map(|t| t.at_ms.saturating_add(DAY_MS));
        groups
            .iter()
            .filter_map(|g| {
                let last = self.analyses.get(&g.id)?;
                if last.running() {
                    return None;
                }
                Some(
                    last.started_ms
                        .saturating_add(self.analyse_every(&g.id).saturating_mul(DAY_MS)),
                )
            })
            .chain(read)
            .filter(|at| *at > now_ms)
            .min()
    }

    /// The analyses whose analyst has not started, such as one whose start
    /// failed or was lost to a restart: each needs its analyst, while the
    /// daemon is not held and its budget is above 0.
    pub fn missing_analysts(&self) -> Vec<Effect> {
        if self.held {
            return Vec::new();
        }
        self.analyses
            .values()
            .filter(|a| a.running() && !a.done && !self.agents.contains_key(&a.agent))
            .filter(|a| self.analyst_budget(&a.group) > 0)
            .map(|a| Effect::Analyse {
                group: a.group.clone(),
            })
            .collect()
    }

    /// A line for each group whose analyst would start on a runtime that
    /// reports no running cost, so `analyst_budget` cannot hold it.
    pub fn analyst_problems(&self) -> Vec<(String, String)> {
        self.analyst_groups()
            .filter(|g| self.analyst_budget(&g.id) > 0)
            .filter_map(|g| {
                let runtime = self.analyst_runtime(&g.id).unwrap_or_default();
                (!self.cost_runtimes.contains(&runtime)).then(|| {
                    (
                        format!("analyst of {} not started", g.id),
                        format!(
                            "{runtime} reports no running cost, so analyst_budget cannot hold it"
                        ),
                    )
                })
            })
            .collect()
    }

    /// The machine and folder a group's analyst runs in: `analyst-GROUP` beside the
    /// readers' folders, empty and never a checkout, on the machine its `machine`
    /// setting names, else this one.
    pub fn analyst_place(&self, group: &Group) -> (MachineId, Option<PathBuf>) {
        let scope = self.agent_scope(&group.id, None);
        let machine = self
            .text_at(&scope, Some(Role::Analyst), "machine")
            .map_or_else(
                || self.here().clone(),
                |m| self.on(&MachineId::new(m)).clone(),
            );
        let folder = self
            .readers
            .as_ref()
            .map(|r| r.join(format!("analyst-{}", group.id.0)));
        (machine, folder)
    }

    /// What starting `group`'s analyst takes: the id its analysis recorded,
    /// the machine and readers' folder it runs in and its brief. `None` when
    /// the group runs no analysis.
    pub fn launch_analyst(&self, group: &GroupId) -> Option<Launch> {
        let g = self.groups.get(group)?;
        let analysis = self.analysing(group)?;
        let scope = self.agent_scope(group, None);
        let (machine, folder) = self.analyst_place(g);
        let repos = self.group_repos(g);
        let chosen = self.chosen_on(group, Role::Analyst, None, &machine);
        let account = self.start_account(&scope, Role::Analyst, &chosen, &machine);
        let trend = self
            .trends
            .as_ref()
            .and_then(|t| t.group(&analysis.score_group))
            .cloned();
        Some(Launch {
            discussion: None,
            initial: None,
            check: None,
            agent: analysis.agent.clone(),
            group: group.clone(),
            machine,
            folder: None,
            fresh: None,
            resume: None,
            account,
            variant: None,
            cut: None,
            fork: None,
            continues: None,
            config_home: None,
            variant_folder: None,
            stage: None,
            execution: None,
            seat: None,
            spans: Vec::new(),
            prompts: Default::default(),
            brief: crate::launch::Brief {
                runtime: chosen.runtime,
                model: chosen.model,
                effort: chosen.effort,
                permission: self
                    .text_at(&scope, Some(Role::Analyst), "permission")
                    .unwrap_or_default(),
                compact_at: self.count_at(&scope, Some(Role::Analyst), "compact_at"),
                subagent_model: self.text_at(&scope, Some(Role::Analyst), "subagent_model"),
                sandbox: self.sandbox_at(&scope, Role::Analyst, folder.as_deref(), &repos),
                ..crate::brief::analyse(
                    &crate::brief::Analysing {
                        formats: repos
                            .iter()
                            .map(|p| (p.clone(), self.issue_format(p)))
                            .collect(),
                        group: g,
                        analysis,
                        trend,
                        measure: self.main_score(&scope),
                        projects: repos.clone(),
                        budget: self.analyst_budget(group),
                    },
                    crate::brief::Workplace {
                        folder,
                        shared: false,
                        reads: crate::placement::ReadersFolder::Empty,
                        held: Vec::new(),
                        notes: self.brief_notes(&repos, Role::Analyst),
                        issue_notes: Vec::new(),
                        passages: Default::default(),
                        handover: None,
                    },
                    &self.kept_rules(),
                )
            },
        })
    }
}

impl World {
    /// Every holdout case's issue.
    pub fn holdout_issues(&self) -> BTreeSet<IssueId> {
        self.cases
            .values()
            .filter(|c| c.side == Side::Holdout && !c.is_canary())
            .map(|c| IssueId {
                project: c.project.clone(),
                key: c.key.clone(),
            })
            .collect()
    }
}

impl World {
    /// The checkout path of `project` on this daemon's machine, from the
    /// configuration's folders: a main folder's path, else a worktree's
    /// checkout.
    pub fn checkout_path(&self, project: &ProjectId) -> Option<String> {
        let mine = |f: &&crate::model::Folder| &f.project == project && self.is_here(&f.machine);
        self.folders
            .values()
            .filter(mine)
            .find(|f| !matches!(f.kind, crate::model::FolderKind::Worktree { .. }))
            .map(|f| f.path.clone())
            .or_else(|| {
                self.folders
                    .values()
                    .filter(mine)
                    .find_map(|f| match &f.kind {
                        crate::model::FolderKind::Worktree { checkout } => Some(checkout.clone()),
                        _ => None,
                    })
            })
    }
}

impl World {
    pub fn gate_step(o: &Offering, gate: Gate, went_on: bool, why: String, at_ms: u64) -> Event {
        Event::OfferingJudged {
            id: o.id,
            gate,
            went_on,
            why,
            at_ms,
        }
    }

    pub fn replay_start(o: &Offering, set: Side, run_ms: u64, tries: u32) -> Event {
        Event::OfferingReplayStarted {
            id: o.id,
            set,
            run_ms,
            tries,
        }
    }
}

impl World {
    /// A close of each still-open issue a withdrawn code offering filed, for the daemon
    /// that holds it, worked out from state on every round.
    pub fn missing_closes(&self) -> Vec<Effect> {
        self.offerings
            .values()
            .filter(|o| o.state == OfferingState::Withdrawn)
            .filter_map(|o| o.filed.as_ref())
            .filter(|i| self.issues.get(*i).is_some_and(|i| i.stage != Stage::Done))
            .map(|issue| Effect::Close {
                issue: issue.clone(),
            })
            .collect()
    }
}

impl World {
    /// Applies an analysis or offering event.
    pub(crate) fn apply_offering(&mut self, event: &Event, out: &mut Vec<Effect>) {
        match event {
            Event::AnalysisStarted {
                group,
                agent,
                trigger,
                score_group,
                at_ms,
            } => {
                if !self.groups.contains_key(group) || self.analysing(group).is_some() {
                    return;
                }
                if let Trigger::Fell { score_group } = trigger
                    && let Some(f) = self.falls.get_mut(score_group)
                {
                    f.acted = true;
                }
                self.analyses.insert(
                    group.clone(),
                    Analysis {
                        group: group.clone(),
                        agent: agent.clone(),
                        agents: vec![agent.clone()],
                        trigger: trigger.clone(),
                        score_group: score_group.clone(),
                        started_ms: *at_ms,
                        ended_ms: None,
                        end: None,
                        done: false,
                        offering: None,
                    },
                );
                out.push(Effect::Analyse {
                    group: group.clone(),
                });
            }
            Event::Analysed { group, agent } => {
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                    && &a.agent == agent
                {
                    a.done = true;
                    out.extend(self.stop_agent(agent));
                }
            }
            Event::AnalysisEnded { group, at_ms, end } => {
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                {
                    a.ended_ms = Some(*at_ms);
                    a.end = Some(end.clone());
                    let agent = a.agent.clone();
                    out.extend(self.stop_agent(&agent));
                }
            }
            Event::TrendsRead { read } => {
                let fallen: BTreeSet<&str> = read
                    .groups
                    .iter()
                    .filter(|g| g.fallen)
                    .map(|g| g.key.as_str())
                    .collect();
                self.falls.retain(|k, _| fallen.contains(k.as_str()));
                for key in fallen {
                    self.falls.entry(key.to_string()).or_insert_with(|| Fall {
                        score_group: key.to_string(),
                        since_ms: read.at_ms,
                        acted: false,
                    });
                }
                self.trends = Some((**read).clone());
            }
            Event::Offered { offering } => {
                if self.offerings.contains_key(&offering.id) {
                    return;
                }
                let mut o = (**offering).clone();
                if let Some(a) = self.analyses.get_mut(&o.group)
                    && a.agent == o.analyst
                {
                    a.offering = Some(o.id);
                }
                match &o.change {
                    Change::Code { title, text } => {
                        let group = self.groups.get(&o.group);
                        out.push(Effect::File {
                            labels: Vec::new(),
                            part_of: None,
                            group: o.group.clone(),
                            agent: o.analyst.clone(),
                            source: o.project.clone(),
                            title: title.clone(),
                            body: text.clone(),
                            milestone: group.and_then(|g| self.filing_milestone(g)),
                            depends_on: Vec::new(),
                        });
                    }
                    Change::Lesson { lesson_kind, text } => {
                        o.state = OfferingState::Sending;
                        out.push(Effect::Lesson {
                            offering: o.id,
                            lesson: NewLesson {
                                project_path: self.checkout_path(&o.project).unwrap_or_default(),
                                kind: lesson_kind.clone(),
                                text: text.clone(),
                                session: self
                                    .agents
                                    .get(&o.analyst)
                                    .and_then(|a| a.session_id.clone()),
                            },
                        });
                    }
                    _ => {}
                }
                self.offerings.insert(o.id, o);
            }
            Event::OfferingReplayStarted {
                id,
                set,
                run_ms,
                tries,
            } => {
                let Some(o) = self.offerings.get_mut(id) else {
                    return;
                };
                o.replays.push(ReplayRun {
                    set: *set,
                    run_ms: *run_ms,
                    tries: *tries,
                    lost: None,
                });
                if o.state == OfferingState::Checking {
                    o.state = OfferingState::Working;
                }
                let o = o.clone();
                if let Some(change) = o.replay_change() {
                    out.push(Effect::Replay {
                        offering: o.id,
                        project: o.project.clone(),
                        role: o.role,
                        stage: o.stage.clone(),
                        set: *set,
                        change,
                        cases: if *set == Side::Working {
                            o.expects_fix
                                .iter()
                                .chain(&o.expects_break)
                                .cloned()
                                .collect()
                        } else {
                            Vec::new()
                        },
                        budget_cents: self.offering_replay_budget(&o),
                        run_ms: *run_ms,
                    });
                }
            }
            Event::OfferingCheckStarted { id, run_ms, tries } => {
                let Some(o) = self.offerings.get(id) else {
                    return;
                };
                let (project, stage, change) =
                    (o.project.clone(), o.stage.clone(), o.change.clone());
                self.offering_checks.insert(
                    *id,
                    CheckRun {
                        run_ms: *run_ms,
                        tries: *tries,
                        done: false,
                    },
                );
                if let Change::Pieces { pieces } = change {
                    out.push(Effect::CheckStages {
                        offering: *id,
                        project,
                        stage,
                        pieces,
                    });
                }
            }
            Event::OfferingChecked {
                id,
                findings,
                unread,
                at_ms,
            } => {
                let Some(o) = self.offerings.get_mut(id) else {
                    return;
                };
                let Some(run) = self.offering_checks.get_mut(id).filter(|r| !r.done) else {
                    return;
                };
                run.done = true;
                let mut why: Vec<String> = findings.clone();
                if !unread.is_empty() {
                    why.push(format!("not read: {}", unread.join("; ")));
                }
                if why.is_empty() {
                    why.push("no conflict between the stages".into());
                }
                let lost = !findings.is_empty();
                o.steps.push(OfferingStep {
                    gate: Gate::Checks,
                    went_on: !lost,
                    why: why.join("; "),
                    at_ms: *at_ms,
                    overturned: None,
                });
                if lost && o.state == OfferingState::Checking {
                    o.state = OfferingState::Lost { at: Gate::Checks };
                }
            }
            Event::OfferingReplayed { id, report, cases } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && o.state == OfferingState::Working
                    && o.working.is_none()
                {
                    o.working = Some(report.clone());
                    o.working_cases = cases.clone();
                }
            }
            Event::OfferingHoldoutReplayed { id, report } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && o.state == OfferingState::Holdout
                    && o.holdout.is_none()
                {
                    o.holdout = Some(report.clone());
                }
            }
            Event::OfferingReplayLost { id, set, why } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && let Some(r) = o.replays.iter_mut().rev().find(|r| r.set == *set)
                    && r.lost.is_none()
                {
                    r.lost = Some(why.clone());
                }
            }
            Event::OfferingJudged {
                id,
                gate,
                went_on,
                why,
                at_ms,
            } => {
                let Some(o) = self.offerings.get_mut(id) else {
                    return;
                };
                o.steps.push(OfferingStep {
                    gate: *gate,
                    went_on: *went_on,
                    why: why.clone(),
                    at_ms: *at_ms,
                    overturned: None,
                });
                o.state = match (gate, went_on) {
                    (Gate::Working, true) => OfferingState::Holdout,
                    (Gate::Holdout, true) => OfferingState::Won,
                    (gate, _) => OfferingState::Lost { at: *gate },
                };
            }
            Event::OfferingSettled {
                id,
                state,
                why,
                at_ms,
            } => {
                if let Some(o) = self.offerings.get_mut(id) {
                    o.state = state.clone();
                    o.why = Some(why.clone());
                    let gate = match state {
                        OfferingState::Kept | OfferingState::Reverted => Gate::Live,
                        OfferingState::Won => Gate::Holdout,
                        _ => Gate::Outcome,
                    };
                    if !matches!(state, OfferingState::Won) {
                        o.steps.push(OfferingStep {
                            gate,
                            went_on: matches!(state, OfferingState::Kept),
                            why: why.clone(),
                            at_ms: *at_ms,
                            overturned: None,
                        });
                    }
                }
            }
            Event::OfferingLessonSent { id, lesson } => {
                if let Some(o) = self.offerings.get_mut(id) {
                    o.lesson = Some(lesson.clone());
                    if o.state == OfferingState::Sending {
                        o.state = OfferingState::Sent;
                    }
                }
            }
            Event::OfferingLessonFailed { id, why } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && o.state == OfferingState::Sending
                {
                    o.state = OfferingState::Lost { at: Gate::Outcome };
                    o.why = Some(why.clone());
                }
            }
            Event::OfferingOverturned {
                id,
                gate,
                reason,
                by,
                at_ms,
            } => self.overturned_offering(*id, *gate, reason, by, *at_ms, out),
            Event::IssueFiled { agent, issue, .. } => {
                if let Some(o) = self.offerings.values_mut().find(|o| {
                    &o.analyst == agent
                        && matches!(o.change, Change::Code { .. })
                        && o.filed.is_none()
                }) {
                    o.filed = Some(issue.clone());
                    if o.state == OfferingState::Checking {
                        o.state = OfferingState::Filed;
                    }
                }
            }
            Event::ExperimentStarted { experiment } => {
                if let Origin::Gate(origin) = &experiment.origin
                    && let Some(n) = origin.strip_prefix("offering-")
                    && let Ok(n) = n.parse::<u64>()
                    && let Some(o) = self.offerings.get_mut(&OfferingId(n))
                    && o.experiment.is_none()
                {
                    o.experiment = Some(experiment.id);
                    if o.state == OfferingState::Won {
                        o.state = OfferingState::Live;
                    }
                }
            }
            Event::AgentStarted { agent, .. } => {
                let Some(a) = self.agents.get(agent) else {
                    return;
                };
                if a.role != Role::Analyst || a.issue.is_some() {
                    return;
                }
                let group = a.group.clone();
                if let Some(an) = self.analyses.get_mut(&group)
                    && an.running()
                    && !an.agents.contains(agent)
                {
                    an.agents.push(agent.clone());
                    an.agent = agent.clone();
                }
            }
            _ => {}
        }
    }

    fn overturned_offering(
        &mut self,
        id: OfferingId,
        gate: Gate,
        reason: &str,
        by: &str,
        at_ms: u64,
        out: &mut Vec<Effect>,
    ) {
        let filed_open = |w: &World, o: &Offering| {
            o.filed
                .as_ref()
                .filter(|i| w.issues.get(*i).is_some_and(|i| i.stage != Stage::Done))
                .cloned()
        };
        let Some(snapshot) = self.offerings.get(&id).cloned() else {
            return;
        };
        let overturn = Overturned {
            reason: reason.to_string(),
            by: by.to_string(),
            at_ms,
        };
        let close = filed_open(self, &snapshot);
        let Some(o) = self.offerings.get_mut(&id) else {
            return;
        };
        match gate {
            Gate::Offer => {
                o.state = OfferingState::Withdrawn;
                o.why = Some(format!("withdrawn by {by}: {reason}"));
                o.steps.push(OfferingStep {
                    gate,
                    went_on: false,
                    why: reason.to_string(),
                    at_ms,
                    overturned: Some(overturn),
                });
                if let Some(issue) = close {
                    out.push(Effect::Close { issue });
                }
                if let Some(lesson) = o.lesson.clone() {
                    out.push(Effect::ForgetLesson {
                        offering: id,
                        lesson,
                    });
                }
            }
            Gate::Working | Gate::Holdout => {
                let Some(step) = o.steps.iter_mut().rev().find(|s| s.gate == gate) else {
                    return;
                };
                let was = step.went_on;
                step.overturned = Some(overturn);
                o.state = match (gate, was) {
                    (_, true) => OfferingState::Lost { at: gate },
                    (Gate::Working, false) => OfferingState::Holdout,
                    (_, false) => OfferingState::Won,
                };
                o.why = None;
            }
            _ => {}
        }
    }

    /// The offerings, newest first, as `temet-work offerings` prints them: no
    /// holdout case is named anywhere, since no report of the holdout holds
    /// one.
    pub fn offerings_text(&self) -> String {
        if self.offerings.is_empty() {
            return "No change has been offered.\n".into();
        }
        let mut out = String::new();
        for o in self.offerings.values().rev() {
            out.push_str(&format!(
                "offering {} for {} ({} of {}), from {}: {}\n  pattern: {}\n  change: {}\n",
                o.id.0,
                o.project,
                o.role.name(),
                o.score_group,
                o.analyst,
                o.state.line(),
                o.pattern,
                o.change.line(),
            ));
            if !o.expects_fix.is_empty() {
                out.push_str(&format!("  expects to fix: {}\n", o.expects_fix.join(", ")));
            }
            if !o.expects_break.is_empty() {
                out.push_str(&format!(
                    "  expects to break: {}\n",
                    o.expects_break.join(", ")
                ));
            }
            let score = |s: Option<i64>| {
                s.map_or_else(
                    || "no score".to_string(),
                    |m| format!("{}.{:03}", m / 1000, (m % 1000).abs()),
                )
            };
            for c in &o.working_cases {
                out.push_str(&format!(
                    "  working case {}: control {}, offering {}\n",
                    c.case,
                    score(c.control),
                    score(c.offering),
                ));
            }
            for s in &o.steps {
                out.push_str(&format!(
                    "  {}: {}: {}{}\n",
                    s.gate.word(),
                    if s.went_on { "went on" } else { "stopped" },
                    s.why,
                    s.overturned
                        .as_ref()
                        .map(|v| format!(" (overturned by {}: {})", v.by, v.reason))
                        .unwrap_or_default()
                ));
            }
            if let Some(e) = o.experiment {
                out.push_str(&format!("  experiment: {}\n", e.0));
            }
            if let Some(i) = &o.filed {
                out.push_str(&format!("  filed as: {i}\n"));
            }
            if let Some(why) = &o.why {
                out.push_str(&format!("  {why}\n"));
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "offering_tests.rs"]
mod tests;
