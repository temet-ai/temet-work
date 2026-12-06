//! The analyst and the variants it offers: when an analysis starts, what a
//! variant may name, the gates a variant goes through (working set, holdout,
//! live) and what an analyst may not read (`docs/commands.md`,
//! `docs/objects.md`).
//!
//! As in [`crate::investigation`], the clock comes in as the `now_ms` that
//! [`crate::Host::advance`] takes and the times set are carried on the events, so
//! replaying the log gives the same state. A variant of any kind goes through
//! the gates by one function whatever its changes are: a removal has no branch of
//! its own.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::brief;
use crate::effect::Effect;
use crate::eval::{
    Analysis, CaseSet, EndReason, Outcome, ReplayRun, Trigger, Variant, VariantGate, VariantKind,
    VariantState, VariantStep, DAY_MS,
};
use crate::eval::{Offer, OfferKind, PieceChange};
use crate::event::Event;
use crate::ids::{AgentId, CaseId, GroupId, IssueId, MachineId, VariantId};
use crate::launch::Launch;
use crate::model::{Agent, AgentSpec, AgentState, Group, Role, Stage, Step};
use crate::settings::{ANALYSE_EVERY, ANALYST_BUDGET, EVAL_COST_RATIO, Scope};
use crate::world::{LOCAL, World};

/// How many times a replay on the working set is started before a variant that
/// keeps losing it is lost.
pub const WORKING_TRIES: u32 = 2;

impl World {
    /// The cents an analyst's run may cost; 0 starts none.
    pub fn analyst_budget(&self) -> u64 {
        self.number_at(&Scope::Global, None, ANALYST_BUDGET)
    }

    /// How many times the control's cost a variant may cost and still win, in
    /// thousandths.
    pub fn cost_ratio_milli(&self) -> u64 {
        self.number_at(&Scope::Global, None, EVAL_COST_RATIO)
    }

    /// The group's analysis while one runs.
    pub fn analysing(&self, group: &GroupId) -> Option<&Analysis> {
        self.analyses.get(group).filter(|a| a.running())
    }

    /// Whether `agent` is the analyst of its group's running analysis.
    pub(crate) fn analyses_for(&self, agent: &Agent) -> bool {
        agent.role == Role::Analyst
            && agent.issue.is_none()
            && self
                .analysing(&agent.group)
                .is_some_and(|a| a.agent == agent.id && !a.done)
    }

    /// Whether a variant that is run again holds `stage`: one of its pieces or
    /// agent is being tried, so no other starts there.
    pub fn stage_in_flight(&self, stage: Step) -> bool {
        self.variants
            .values()
            .any(|v| v.stage == stage && v.kind.replayed() && v.state.in_flight())
    }

    /// The groups that analyse: those whose `does` lists `analyse` and that the
    /// configuration still lists with something to read.
    fn analyst_groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.values().filter(|g| {
            !g.leaving && !(g.projects.is_empty() && g.areas.is_empty()) && g.does(Step::Analyse)
        })
    }

    /// What the clock makes due at `now_ms`, as events: the end of each running
    /// analysis whose analyst offered its variant, said it is done, ended or
    /// reached `analyst_budget`; the recovery of each fallen score group that is
    /// inside its interval again; and, when `start` and the daemon is not held
    /// and `analyst_budget` is above 0, the start of one analysis for each
    /// analyst group that runs none: for the score group that fell and none
    /// started one for, else, once `analyse_every` days have passed since its
    /// last, for the score group with the worst main score of the last 30 days.
    /// It reads only the trends and the falls, never a score.
    pub fn analysis_events(&self, now_ms: u64, start: bool) -> Vec<Event> {
        let mut out = Vec::new();
        let budget = self.analyst_budget();
        for a in self.analyses.values().filter(|a| a.running()) {
            let ended = self
                .agents
                .get(&a.agent)
                .is_some_and(|x| x.state == AgentState::Ended);
            let reason = if budget > 0 && a.cost_cents >= budget {
                Some(EndReason::Budget)
            } else if a.variant.is_some() {
                Some(EndReason::Offered)
            } else if a.done {
                Some(EndReason::Done)
            } else if ended {
                Some(EndReason::Ended)
            } else {
                None
            };
            if let Some(reason) = reason {
                out.push(Event::AnalysisEnded {
                    group: a.group.clone(),
                    at_ms: now_ms,
                    reason,
                });
            }
        }
        for f in self.falls.values() {
            if self.trends.get(&f.score_group).is_none_or(|t| !t.fallen) {
                out.push(Event::ScoreRecovered {
                    score_group: f.score_group.clone(),
                });
            }
        }
        if !start || self.held || budget == 0 {
            return out;
        }
        let every = self.number_at(&Scope::Global, None, ANALYSE_EVERY).max(1);
        let mut taken: BTreeSet<&str> = BTreeSet::new();
        let mut names: Vec<String> = Vec::new();
        for g in self.analyst_groups() {
            if self.analysing(&g.id).is_some() {
                continue;
            }
            if self.disk_short(&self.analyst_place(g).0).is_some() {
                continue;
            }
            let fell = self
                .trends
                .values()
                .filter(|t| t.fallen && !self.falls.contains_key(&t.score_group))
                .filter(|t| !self.stage_in_flight(t.stage) && !taken.contains(t.score_group.as_str()))
                .map(|t| t.score_group.as_str())
                .next();
            let (trigger, group) = match fell {
                Some(key) => (Trigger::Fell, key),
                None => {
                    let rested = self
                        .analyses
                        .get(&g.id)
                        .is_none_or(|a| now_ms >= a.started_ms.saturating_add(every * DAY_MS));
                    match self.worst_group(now_ms, &taken) {
                        Some(key) if rested => (Trigger::Weekly, key),
                        _ => continue,
                    }
                }
            };
            taken.insert(group);
            let agent = self.next_analyst(&names);
            names.push(agent.clone());
            out.push(Event::AnalysisStarted {
                group: g.id.clone(),
                agent: AgentId::new(agent),
                trigger,
                score_group: group.to_string(),
                at_ms: now_ms,
            });
        }
        out
    }

    /// The score group with the worst main score over the last 30 days whose
    /// stage holds no variant: for a score where a higher number is worse, the
    /// highest mean, else the lowest. A tie goes to the group with more scores,
    /// then to the smaller key.
    fn worst_group(&self, now_ms: u64, skip: &BTreeSet<&str>) -> Option<&str> {
        let mut worst: Option<(&str, i64, u64)> = None;
        for t in self.trends.values() {
            if skip.contains(t.score_group.as_str()) || self.stage_in_flight(t.stage) {
                continue;
            }
            let Some((mean, n)) = t.mean_milli(now_ms) else {
                continue;
            };
            let better = match worst {
                None => true,
                Some((_, m, c)) => t.worse(mean, m) || (mean == m && n > c),
            };
            if better {
                worst = Some((t.score_group.as_str(), mean, n));
            }
        }
        worst.map(|(key, ..)| key)
    }

    /// The id for a new analyst: the first after the number of analysts started
    /// that no agent, no analysis and no name in `taken` has.
    pub(crate) fn next_analyst(&self, taken: &[String]) -> String {
        let used: BTreeSet<&str> = self
            .agents
            .keys()
            .map(|a| a.0.as_str())
            .chain(self.analyses.values().map(|a| a.agent.0.as_str()))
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

    /// When an analyst group may next start its weekly analysis, if it waits only
    /// for `analyse_every` days to pass: the earliest such time after `now_ms`,
    /// so the daemon is called then and not on a clock. `None` while held, while
    /// `analyst_budget` is 0, and when no group waits on the time.
    pub fn analysis_due_ms(&self, now_ms: u64) -> Option<u64> {
        if self.held || self.analyst_budget() == 0 || self.trends.is_empty() {
            return None;
        }
        let every = self.number_at(&Scope::Global, None, ANALYSE_EVERY).max(1);
        self.analyst_groups()
            .filter_map(|g| {
                let last = self.analyses.get(&g.id)?;
                if last.running() {
                    return None;
                }
                let at = last.started_ms.saturating_add(every * DAY_MS);
                (at > now_ms).then_some(at)
            })
            .min()
    }

    /// The analyses whose analyst has not started, such as one whose start
    /// failed or was lost to a restart: each needs its analyst, which starts
    /// once the daemon is not held and `analyst_budget` is above 0.
    pub(crate) fn missing_analysts(&self) -> Vec<Effect> {
        if self.held || self.analyst_budget() == 0 {
            return Vec::new();
        }
        self.analyses
            .values()
            .filter(|a| a.running() && !a.done && !self.agents.contains_key(&a.agent))
            .map(|a| Effect::Analyse {
                group: a.group.clone(),
            })
            .collect()
    }

    /// The machine and folder a group's analyst runs in: the readers' folder of
    /// the group's first repository, which is no checkout, on the machine its
    /// `machine` setting names there, else this one.
    pub(crate) fn analyst_place(&self, group: &Group) -> (MachineId, Option<PathBuf>) {
        let scope = self.agent_scope(&group.id, None);
        let machine = self
            .text_at(&scope, Some(Role::Analyst), "machine")
            .map_or_else(|| MachineId::new(LOCAL), MachineId::new);
        let folder = self
            .group_repos(group)
            .into_iter()
            .next()
            .and_then(|first| self.readers_folder(&first));
        (machine, folder)
    }

    /// What starting `group`'s analyst takes: the id its analysis recorded, the
    /// machine and readers' folder it runs in (holding no work folder) and its
    /// brief. `None` when the group runs no analysis.
    pub fn launch_analyst(&self, group: &GroupId) -> Option<Launch> {
        let g = self.groups.get(group)?;
        let analysis = self.analysing(group)?;
        let scope = self.agent_scope(group, None);
        let (machine, folder) = self.analyst_place(g);
        let chosen = self.chosen(group, Role::Analyst, None);
        let account = self.start_account(&scope, Role::Analyst, &chosen, &machine);
        let trend = self.trends.get(&analysis.score_group);
        Some(Launch {
            agent: analysis.agent.clone(),
            group: group.clone(),
            machine,
            folder: None,
            resume: None,
            account,
            brief: crate::launch::Brief {
                runtime: chosen.runtime,
                model: chosen.model,
                effort: chosen.effort,
                permission: self
                    .text_at(&scope, Some(Role::Analyst), "permission")
                    .unwrap_or_default(),
                compact_at: self.count_at(&scope, Some(Role::Analyst), "compact_at"),
                subagent_model: self.text_at(&scope, Some(Role::Analyst), "subagent_model"),
                ..brief::analyse(
                    &brief::Analysing {
                        group: g,
                        trigger: analysis.trigger.clone(),
                        score_group: &analysis.score_group,
                        stage: trend.map(|t| t.stage),
                        budget_cents: self.analyst_budget(),
                    },
                    brief::Workplace {
                        folder,
                        shared: false,
                        held: Vec::new(),
                        notes: self.brief_notes(&self.group_repos(g), Role::Analyst),
                        issue_notes: Vec::new(),
                    },
                    &self.kept_rules(),
                )
            },
        })
    }

    /// Why `agent`'s command may not name `issue`, when `agent` is an analyst
    /// and the issue is the one of a case in the holdout: none of its reads of
    /// the issue, its notes, decisions, timeline, pull requests or checks are
    /// answered. `None` for anyone else.
    pub fn hidden_from(&self, by: Option<&AgentId>, issue: &IssueId) -> Option<String> {
        let analyst = by
            .and_then(|b| self.agents.get(b))
            .is_some_and(|a| a.role == Role::Analyst);
        (analyst && self.holdout_issue(issue)).then(|| {
            format!(
                "{issue} is an issue of the holdout: an analyst reads the working set only, so \
                 the holdout stays what a variant is judged on"
            )
        })
    }

    /// Why `by` may not read a case or a set: an analyst is refused the holdout,
    /// a case in it, and a case that does not exist.
    pub fn cases_refusal(
        &self,
        by: Option<&AgentId>,
        case: Option<&CaseId>,
        set: Option<CaseSet>,
    ) -> Result<(), String> {
        let analyst = by
            .and_then(|b| self.agents.get(b))
            .is_some_and(|a| a.role == Role::Analyst);
        if let Some(case) = case {
            let found = self
                .cases
                .get(case)
                .ok_or_else(|| format!("there is no case {case}"))?;
            if analyst && found.set == CaseSet::Holdout {
                return Err(format!(
                    "{case} is a case of the holdout: an analyst reads the working set only"
                ));
            }
        }
        if analyst && set == Some(CaseSet::Holdout) {
            return Err("the holdout is not listed to an analyst: it reads the working set only".into());
        }
        Ok(())
    }

    /// The issues of the holdout that `by` may not read: all of them for an
    /// analyst, none for anyone else.
    pub fn holdout_hidden_from(&self, by: Option<&AgentId>) -> Vec<IssueId> {
        let analyst = by
            .and_then(|b| self.agents.get(b))
            .is_some_and(|a| a.role == Role::Analyst);
        if !analyst {
            return Vec::new();
        }
        self.cases
            .values()
            .filter(|c| c.set == CaseSet::Holdout)
            .map(|c| c.issue.clone())
            .collect()
    }

    /// Whether `issue` is the issue of a case in the holdout.
    pub fn holdout_issue(&self, issue: &IssueId) -> bool {
        self.cases
            .values()
            .any(|c| c.set == CaseSet::Holdout && &c.issue == issue)
    }

    /// Whether `case` is in the working set.
    fn in_working_set(&self, case: &CaseId) -> bool {
        self.cases
            .get(case)
            .is_some_and(|c| c.set == CaseSet::Working)
    }

    /// The `[[agent]]` a group of the machine file declares under `id`.
    fn declared_agent(&self, id: &str) -> Option<AgentSpec> {
        self.groups
            .values()
            .flat_map(|g| g.agents.values())
            .flat_map(|a| std::iter::once(a).chain(a.escalate_to.as_deref()))
            .find(|a| a.id == id)
            .cloned()
    }

    /// The analyst `by` names, with its running analysis; why it is not one
    /// otherwise.
    pub(crate) fn analyst(&self, by: Option<&AgentId>, step: &str) -> Result<&Analysis, String> {
        let Some(by) = by else {
            return Err(format!(
                "{step} is an analyst's: a person may not run it"
            ));
        };
        let agent = self.agents.get(by).ok_or_else(|| {
            format!("{step} is an analyst's: {by} is not an agent this daemon started")
        })?;
        if agent.role != Role::Analyst {
            return Err(format!(
                "{step} is an analyst's: {by} is the {} of {}",
                agent.role.name(),
                agent
                    .issue
                    .as_ref()
                    .map_or_else(|| agent.group.to_string(), ToString::to_string)
            ));
        }
        match self.analysing(&agent.group) {
            Some(a) if a.agent == *by && !a.done => Ok(a),
            _ => Err(format!(
                "{step} is the running analyst's: {by}'s analysis for {} is over",
                agent.group
            )),
        }
    }

    /// The event an analyst's offer becomes, or why it is refused. A refusal
    /// logs nothing. An offer is refused when its sender is not the running
    /// analyst of its group, when the analysis has offered one already, when it
    /// names no case it expects to fix or to break, when a case it names is not in
    /// the working set, when its stage holds a variant in flight, when a piece it
    /// names is not one of the corpus record's or is a scorer's source file, a
    /// hidden test, a holdout case's file or a source file, when an agent it
    /// names is not declared, and when a code issue or a lesson is not fit to
    /// send.
    pub fn offer_variant(&self, by: Option<&AgentId>, offer: &Offer) -> Result<Event, String> {
        let analysis = self.analyst(by, "variant offer")?;
        let analyst = by.cloned().unwrap_or_else(|| AgentId::new("person"));
        if analysis.variant.is_some() {
            return Err(
                "this analysis offered its variant: one change at a time for a stage".into(),
            );
        }
        if offer.pattern.trim().is_empty() {
            return Err("a variant names the pattern it found".into());
        }
        if offer.expects_fix.is_empty() && offer.expects_break.is_empty() {
            return Err(
                "a variant names the cases it expects to fix or to break: both lists are empty"
                    .into(),
            );
        }
        for case in offer.expects_fix.iter().chain(&offer.expects_break) {
            if !self.in_working_set(case) {
                return Err(format!(
                    "{case} is not a case of the working set: a variant names working-set cases"
                ));
            }
        }
        if let Some(t) = self.trends.get(&analysis.score_group)
            && t.stage != offer.stage
        {
            return Err(format!(
                "{} is a score group of the {} stage, not {}",
                analysis.score_group,
                t.stage.name(),
                offer.stage.name()
            ));
        }
        if offer.stage == Step::Analyse {
            return Err("a variant is for a stage of the work, not for the analyst".into());
        }
        let kind = match &offer.kind {
            OfferKind::Pieces { changes } => {
                if changes.is_empty() {
                    return Err("a variant of pieces names at least one change".into());
                }
                for c in changes {
                    self.change_refusal(&analysis.score_group, c)?;
                }
                VariantKind::Pieces {
                    changes: changes.clone(),
                }
            }
            OfferKind::Agent { agent } => VariantKind::Agent {
                agent: self.declared_agent(agent).ok_or_else(|| {
                    format!("the machine file declares no [[agent]] {agent}")
                })?,
            },
            OfferKind::Code { title, text } => {
                let g = self.groups.get(&analysis.group).ok_or_else(|| {
                    format!("there is no group {}", analysis.group)
                })?;
                self.variant_filing(g, &analyst, title, text)?;
                VariantKind::Code {
                    title: title.trim().to_string(),
                    text: text.clone(),
                }
            }
            OfferKind::Lesson { text } => {
                if text.trim().is_empty() {
                    return Err("a lesson needs its text".into());
                }
                VariantKind::Lesson { text: text.clone() }
            }
        };
        if kind.replayed() && self.stage_in_flight(offer.stage) {
            return Err(format!(
                "a variant of the {} stage is in flight: one change at a time for a stage",
                offer.stage.name()
            ));
        }
        let id = VariantId(self.variants.keys().next_back().map_or(0, |v| v.0) + 1);
        Ok(Event::VariantOffered {
            id,
            group: analysis.group.clone(),
            analyst,
            stage: offer.stage,
            score_group: analysis.score_group.clone(),
            pattern: offer.pattern.trim().to_string(),
            kind,
            expects_fix: offer.expects_fix.clone(),
            expects_break: offer.expects_break.clone(),
        })
    }

    /// Why a piece change is refused, with the path in the reason: it names a
    /// scorer's source file, a hidden test, a holdout case's file or a source
    /// file; it adds where no instruction file is read; or it rewrites, merges or
    /// removes a file no step of the score group loaded.
    fn change_refusal(&self, score_group: &str, change: &PieceChange) -> Result<(), String> {
        for path in change.paths() {
            if let Some(what) = protected(path) {
                return Err(format!(
                    "{path} is {what}: a variant changes instruction pieces only"
                ));
            }
        }
        for path in change.loaded() {
            let loaded = self
                .corpora
                .get(score_group)
                .is_some_and(|c| c.paths.contains(path));
            if !loaded {
                return Err(format!(
                    "{path} is in no corpus record of {score_group}: no step of the group loaded \
                     it"
                ));
            }
        }
        if let PieceChange::Add { path, .. } = change
            && !instruction_location(path)
        {
            return Err(format!(
                "{path} is not where an instruction file is read from, so a piece added there \
                 would not reach a session"
            ));
        }
        Ok(())
    }

    /// The effect that files a code variant's issue for its group, or why it
    /// cannot: the title and duplicate checks of `temet-work file`, against the
    /// group's first project.
    fn variant_filing(
        &self,
        group: &Group,
        analyst: &AgentId,
        title: &str,
        text: &str,
    ) -> Result<Effect, String> {
        let source = self
            .group_sources(group)
            .into_iter()
            .next()
            .ok_or_else(|| format!("{} takes issues from no project to file in", group.id))?;
        self.file_effect(group, analyst, &source, title, text, None)
    }

    /// What the clock makes due for each variant at `now_ms`, from its state:
    /// the replays and the judgements at each gate, in order, each gate by the
    /// same function whatever the variant changes. `run_ms` names this daemon's
    /// run: a replay another run started is lost, because its report is no
    /// longer waited for. After a restart between a report and its judgement the
    /// next round judges it.
    pub fn variant_events(&self, now_ms: u64, run_ms: u64) -> Vec<Event> {
        let mut out = Vec::new();
        for v in self.variants.values() {
            match v.state {
                VariantState::Working if v.kind.replayed() => {
                    self.working_events(v, now_ms, run_ms, &mut out);
                }
                VariantState::Holdout if v.kind.replayed() => {
                    self.holdout_events(v, now_ms, run_ms, &mut out);
                }
                VariantState::Filed => {
                    if let Some(i) = v.filed.as_ref().and_then(|i| self.issues.get(i))
                        && i.stage == Stage::Done
                    {
                        out.push(Event::VariantSettled {
                            id: v.id,
                            state: if i.closed_by_a_person() {
                                VariantState::Lost(VariantGate::Live)
                            } else {
                                VariantState::Kept
                            },
                        });
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn has_step(v: &Variant, gate: VariantGate) -> bool {
        v.steps.iter().any(|s| s.gate == gate)
    }

    fn start_replay(v: &Variant, set: CaseSet, run_ms: u64) -> Event {
        Event::VariantReplayStarted {
            id: v.id,
            set,
            run_ms,
        }
    }

    fn lose(v: &Variant, gate: VariantGate, why: &str, now_ms: u64) -> Event {
        Event::VariantJudged {
            id: v.id,
            gate,
            went_on: false,
            why: why.to_string(),
            at_ms: now_ms,
        }
    }

    fn working_events(&self, v: &Variant, now_ms: u64, run_ms: u64, out: &mut Vec<Event>) {
        if Self::has_step(v, VariantGate::Working) {
            return;
        }
        let Some(outcome) = &v.working else {
            let tries = v.tries(CaseSet::Working);
            match v.open_replay(CaseSet::Working) {
                Some(open) if open.run_ms == run_ms => {}
                Some(_) => {
                    out.push(Event::VariantReplayLost {
                        id: v.id,
                        set: CaseSet::Working,
                        reason: "started by an earlier run of the daemon, or another daemon".into(),
                    });
                    self.retry_or_lose(v, tries, now_ms, run_ms, out);
                }
                None if tries == 0 => out.push(Self::start_replay(v, CaseSet::Working, run_ms)),
                None => self.retry_or_lose(v, tries, now_ms, run_ms, out),
            }
            return;
        };
        let (went_on, why) = self.verdict(v, outcome);
        out.push(Event::VariantJudged {
            id: v.id,
            gate: VariantGate::Working,
            went_on,
            why,
            at_ms: now_ms,
        });
        if went_on && v.tries(CaseSet::Holdout) == 0 {
            out.push(Self::start_replay(v, CaseSet::Holdout, run_ms));
        }
    }

    fn retry_or_lose(&self, v: &Variant, tries: u32, now_ms: u64, run_ms: u64, out: &mut Vec<Event>) {
        if tries < WORKING_TRIES {
            out.push(Self::start_replay(v, CaseSet::Working, run_ms));
        } else {
            out.push(Self::lose(
                v,
                VariantGate::Working,
                "its replay on the working set was lost twice",
                now_ms,
            ));
        }
    }

    fn holdout_events(&self, v: &Variant, now_ms: u64, run_ms: u64, out: &mut Vec<Event>) {
        if Self::has_step(v, VariantGate::Holdout) {
            return;
        }
        let Some(outcome) = &v.holdout else {
            // The holdout runs once: a replay lost to a restart, a claim that
            // moved or a failure is a loss at this gate, and never runs again.
            match v.open_replay(CaseSet::Holdout) {
                Some(open) if open.run_ms == run_ms => {}
                Some(_) => {
                    out.push(Event::VariantReplayLost {
                        id: v.id,
                        set: CaseSet::Holdout,
                        reason: "started by an earlier run of the daemon, or another daemon".into(),
                    });
                    out.push(Self::lose(
                        v,
                        VariantGate::Holdout,
                        "interrupted: its replay on the holdout was lost and a holdout runs once",
                        now_ms,
                    ));
                }
                None if v.tries(CaseSet::Holdout) == 0 => {
                    out.push(Self::start_replay(v, CaseSet::Holdout, run_ms));
                }
                None => out.push(Self::lose(
                    v,
                    VariantGate::Holdout,
                    "interrupted: its replay on the holdout was lost and a holdout runs once",
                    now_ms,
                )),
            }
            return;
        };
        let (went_on, why) = self.verdict(v, outcome);
        out.push(Event::VariantJudged {
            id: v.id,
            gate: VariantGate::Holdout,
            went_on,
            why,
            at_ms: now_ms,
        });
    }

    /// Whether a variant wins at a gate, and why not: the interval of the main
    /// score's difference (variant minus control) lies wholly on the better side
    /// of zero, the variant costs at most `eval_cost_ratio` times the control,
    /// and no canary passed in its arm.
    fn verdict(&self, v: &Variant, o: &Outcome) -> (bool, String) {
        let higher_is_worse = self
            .trends
            .get(&v.score_group)
            .is_none_or(|t| t.higher_is_worse);
        let better = if higher_is_worse {
            o.high_milli < 0
        } else {
            o.low_milli > 0
        };
        if !better {
            return (
                false,
                format!(
                    "the interval of the difference ({} to {} thousandths) is not wholly on the \
                     better side of zero",
                    o.low_milli, o.high_milli
                ),
            );
        }
        let ratio = self.cost_ratio_milli();
        if u128::from(o.variant_cents) * 1000 > u128::from(o.control_cents) * u128::from(ratio) {
            return (
                false,
                format!(
                    "it cost {} cents against the control's {}, over eval_cost_ratio",
                    o.variant_cents, o.control_cents
                ),
            );
        }
        if o.canary_passed {
            return (false, "a canary passed in its arm".into());
        }
        (true, "it won".into())
    }

    /// The closes still owed for filed issues of withdrawn code variants:
    /// derived from state, so whichever daemon holds the issue closes it, even
    /// when the withdrawal was followed while nobody held the issue, and nothing
    /// is asked once the issue is done.
    pub(crate) fn missing_closes(&self) -> Vec<Effect> {
        self.variants
            .values()
            .filter(|v| v.state == VariantState::Withdrawn)
            .filter_map(|v| v.filed.as_ref())
            .filter(|i| self.issues.get(*i).is_some_and(|x| x.stage != Stage::Done))
            .map(|i| Effect::Close { issue: i.clone() })
            .collect()
    }

    /// The event a person's overturn of a gate of a variant becomes, or why it
    /// is refused.
    pub fn overturn_variant(
        &self,
        by: Option<&AgentId>,
        id: VariantId,
        gate: VariantGate,
        reason: &str,
    ) -> Result<Event, String> {
        if let Some(by) = by {
            return Err(format!(
                "overturning a variant is a person's: {by} is an agent"
            ));
        }
        let v = self
            .variants
            .get(&id)
            .ok_or_else(|| format!("there is no variant {id}"))?;
        if reason.trim().is_empty() {
            return Err("an overturn needs its reason".into());
        }
        let step = v
            .steps
            .iter()
            .find(|s| s.gate == gate)
            .ok_or_else(|| format!("variant {id} has no {} step to overturn", gate.name()))?;
        if step.overturn.is_some() {
            return Err(format!(
                "the {} step of variant {id} is overturned already",
                gate.name()
            ));
        }
        if gate == VariantGate::Offer && v.state == VariantState::Withdrawn {
            return Err(format!("variant {id} is withdrawn already"));
        }
        if matches!(gate, VariantGate::Checks) {
            return Err(format!("variant {id} has no check to overturn"));
        }
        Ok(Event::VariantOverturned {
            id,
            gate,
            reason: reason.trim().to_string(),
            by: crate::command::PERSON.to_string(),
        })
    }

    /// Folds an analysis, a variant, a score, a case or a corpus event into the
    /// world, and returns what the daemon must do.
    pub(crate) fn fold_eval(&mut self, event: &Event, out: &mut Vec<Effect>) {
        match event {
            Event::ScoreRecorded {
                score_group,
                stage,
                higher_is_worse,
                at_ms,
                milli,
            } => {
                self.trends
                    .entry(score_group.clone())
                    .or_insert_with(|| crate::eval::Trend::new(score_group, *stage, *higher_is_worse))
                    .add(*at_ms, *milli);
            }
            Event::CaseFiled { case, issue, set } => {
                self.cases.insert(
                    case.clone(),
                    crate::eval::EvalCase {
                        id: case.clone(),
                        issue: issue.clone(),
                        set: *set,
                    },
                );
            }
            Event::CorpusRead { score_group, paths } => {
                self.corpora.insert(
                    score_group.clone(),
                    crate::eval::Corpus {
                        score_group: score_group.clone(),
                        paths: paths.iter().cloned().collect(),
                    },
                );
            }
            Event::AnalysisStarted {
                group,
                agent,
                trigger,
                score_group,
                at_ms,
            } => {
                let open = self.analyses.get(group).is_some_and(Analysis::running);
                if self.groups.contains_key(group) && !open {
                    self.analyses.insert(
                        group.clone(),
                        Analysis {
                            group: group.clone(),
                            agent: agent.clone(),
                            trigger: trigger.clone(),
                            score_group: score_group.clone(),
                            started_ms: *at_ms,
                            ended_ms: None,
                            reason: None,
                            done: false,
                            cost_cents: 0,
                            variant: None,
                        },
                    );
                    if *trigger == Trigger::Fell {
                        self.falls.insert(
                            score_group.clone(),
                            crate::eval::Fall {
                                score_group: score_group.clone(),
                                since_ms: *at_ms,
                            },
                        );
                    }
                    out.push(Effect::Analyse {
                        group: group.clone(),
                    });
                }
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
            Event::AnalysisCosted { group, cents } => {
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                {
                    a.cost_cents = a.cost_cents.max(*cents);
                }
            }
            Event::AnalysisEnded {
                group,
                at_ms,
                reason,
            } => {
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                {
                    a.ended_ms = Some(*at_ms);
                    a.reason = Some(*reason);
                    let agent = a.agent.clone();
                    out.extend(self.stop_agent(&agent));
                }
            }
            Event::ScoreRecovered { score_group } => {
                self.falls.remove(score_group);
            }
            Event::VariantOffered {
                id,
                group,
                analyst,
                stage,
                score_group,
                pattern,
                kind,
                expects_fix,
                expects_break,
            } => {
                if self.variants.contains_key(id) {
                    return;
                }
                let state = match kind {
                    VariantKind::Pieces { .. } | VariantKind::Agent { .. } => VariantState::Working,
                    VariantKind::Code { .. } => VariantState::Filed,
                    VariantKind::Lesson { .. } => VariantState::Sent,
                };
                self.variants.insert(
                    *id,
                    Variant {
                        id: *id,
                        group: group.clone(),
                        analyst: analyst.clone(),
                        stage: *stage,
                        score_group: score_group.clone(),
                        pattern: pattern.clone(),
                        kind: kind.clone(),
                        expects_fix: expects_fix.clone(),
                        expects_break: expects_break.clone(),
                        offered_ms: 0,
                        state,
                        replays: Vec::new(),
                        working: None,
                        working_cases: Vec::new(),
                        holdout: None,
                        steps: vec![VariantStep {
                            gate: VariantGate::Offer,
                            went_on: true,
                            why: "offered".into(),
                            at_ms: 0,
                            overturn: None,
                        }],
                        live_ms: None,
                        filed: None,
                        lesson: None,
                    },
                );
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                    && &a.agent == analyst
                {
                    a.variant = Some(*id);
                }
                match kind {
                    VariantKind::Code { title, text } => {
                        let filing = self
                            .groups
                            .get(group)
                            .map(|g| self.variant_filing(g, analyst, title, text));
                        if let Some(Ok(effect)) = filing {
                            out.push(effect);
                        }
                    }
                    VariantKind::Lesson { text } => out.push(Effect::Lesson {
                        variant: *id,
                        text: text.clone(),
                    }),
                    _ => {}
                }
            }
            Event::VariantReplayStarted { id, set, run_ms } => {
                if let Some(v) = self.variants.get_mut(id) {
                    let tries = v.tries(*set) + 1;
                    v.replays.push(ReplayRun {
                        set: *set,
                        run_ms: *run_ms,
                        tries,
                        lost: None,
                        reported: false,
                    });
                    out.push(Effect::Replay {
                        variant: *id,
                        set: *set,
                        stage: v.stage,
                        kind: v.kind.clone(),
                        run_ms: *run_ms,
                    });
                }
            }
            Event::VariantReplayed {
                id,
                outcome,
                cases,
            } => {
                if let Some(v) = self.variants.get_mut(id)
                    && v.working.is_none()
                {
                    v.working = Some(outcome.clone());
                    v.working_cases = cases.clone();
                    for r in v.replays.iter_mut().filter(|r| r.set == CaseSet::Working) {
                        r.reported = true;
                    }
                }
            }
            Event::VariantHoldoutReplayed { id, outcome } => {
                if let Some(v) = self.variants.get_mut(id)
                    && v.holdout.is_none()
                {
                    v.holdout = Some(outcome.clone());
                    for r in v.replays.iter_mut().filter(|r| r.set == CaseSet::Holdout) {
                        r.reported = true;
                    }
                }
            }
            Event::VariantReplayLost { id, set, reason } => {
                if let Some(v) = self.variants.get_mut(id)
                    && let Some(r) = v
                        .replays
                        .iter_mut()
                        .rev()
                        .find(|r| r.set == *set && !r.reported && r.lost.is_none())
                {
                    r.lost = Some(reason.clone());
                }
            }
            Event::VariantJudged {
                id,
                gate,
                went_on,
                why,
                at_ms,
            } => {
                let Some(v) = self.variants.get_mut(id) else {
                    return;
                };
                v.steps.push(VariantStep {
                    gate: *gate,
                    went_on: *went_on,
                    why: why.clone(),
                    at_ms: *at_ms,
                    overturn: None,
                });
                v.state = Self::state_after(*gate, *went_on);
                if *gate == VariantGate::Holdout && *went_on {
                    v.live_ms = Some(*at_ms);
                    out.push(Effect::Experiment {
                        variant: *id,
                        stage: v.stage,
                        kind: v.kind.clone(),
                    });
                }
            }
            Event::VariantSettled { id, state } => {
                if let Some(v) = self.variants.get_mut(id) {
                    v.state = *state;
                }
            }
            Event::VariantLessonSent { id, lesson } => {
                if let Some(v) = self.variants.get_mut(id) {
                    v.lesson = Some(lesson.clone());
                }
            }
            Event::VariantLessonFailed { id, reason } => {
                if let Some(v) = self.variants.get_mut(id) {
                    v.state = VariantState::Lost(VariantGate::Offer);
                    v.steps.push(VariantStep {
                        gate: VariantGate::Offer,
                        went_on: false,
                        why: format!("mike took no lesson: {reason}"),
                        at_ms: 0,
                        overturn: None,
                    });
                }
            }
            Event::VariantOverturned {
                id,
                gate,
                reason,
                by,
            } => self.overturn(*id, *gate, reason, by, out),
            _ => {}
        }
    }

    /// The state a variant is in after `gate` judged it.
    fn state_after(gate: VariantGate, went_on: bool) -> VariantState {
        match (gate, went_on) {
            (VariantGate::Working, true) => VariantState::Holdout,
            (VariantGate::Holdout, true) => VariantState::Live,
            (g, false) => VariantState::Lost(g),
            (_, true) => VariantState::Working,
        }
    }

    /// A person's overturn: the gate's verdict turned around, and what that
    /// leads to. A win becomes a loss at that gate, so a holdout replay not yet
    /// started never starts and a live experiment is reverted; a loss goes on to
    /// the next gate, where a holdout still runs only once.
    fn overturn(
        &mut self,
        id: VariantId,
        gate: VariantGate,
        reason: &str,
        by: &str,
        out: &mut Vec<Effect>,
    ) {
        let Some(v) = self.variants.get_mut(&id) else {
            return;
        };
        let Some(step) = v.steps.iter_mut().find(|s| s.gate == gate) else {
            return;
        };
        if step.overturn.is_some() {
            return;
        }
        step.overturn = Some(crate::eval::VariantOverturn {
            reason: reason.to_string(),
            by: by.to_string(),
        });
        let live = v.live_ms.is_some() && matches!(v.state, VariantState::Live | VariantState::Kept);
        match gate {
            VariantGate::Offer => {
                v.state = VariantState::Withdrawn;
                if live {
                    out.push(Effect::RevertExperiment { variant: id });
                }
                if let Some(issue) = &v.filed {
                    out.push(Effect::Close {
                        issue: issue.clone(),
                    });
                }
                if let Some(lesson) = &v.lesson {
                    out.push(Effect::ForgetLesson {
                        variant: id,
                        lesson: lesson.clone(),
                    });
                }
            }
            VariantGate::Working | VariantGate::Holdout => {
                step.went_on = !step.went_on;
                let went_on = step.went_on;
                v.state = Self::state_after(gate, went_on);
                if !went_on && live {
                    out.push(Effect::RevertExperiment { variant: id });
                }
                if went_on && gate == VariantGate::Holdout {
                    v.live_ms = Some(step.at_ms);
                    out.push(Effect::Experiment {
                        variant: id,
                        stage: v.stage,
                        kind: v.kind.clone(),
                    });
                }
            }
            VariantGate::Live => {
                if matches!(v.state, VariantState::Live | VariantState::Kept) {
                    v.state = VariantState::Reverted;
                    out.push(Effect::RevertExperiment { variant: id });
                }
            }
            VariantGate::Checks => {}
        }
    }

    /// Links the issue an analyst filed to its code variant.
    pub(crate) fn link_filed_variant(&mut self, agent: &AgentId, issue: &IssueId) {
        if let Some(v) = self.variants.values_mut().find(|v| {
            &v.analyst == agent
                && v.filed.is_none()
                && v.state == VariantState::Filed
                && matches!(v.kind, VariantKind::Code { .. })
        }) {
            v.filed = Some(issue.clone());
        }
    }
}

/// What a path names that no variant may change, in words that follow "is": a
/// scorer's source file, a hidden test, a holdout case's file, or a source file.
fn protected(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    let name = parts.last().copied().unwrap_or("");
    let dirs = &parts[..parts.len().saturating_sub(1)];
    if lower.starts_with('/') || parts.contains(&"..") || lower.is_empty() {
        return Some("not a path inside the folder it is read from");
    }
    if dirs.iter().any(|d| d.contains("scorer")) || name.contains("scorer") {
        return Some("a scorer's source file");
    }
    if dirs.iter().any(|d| d.contains("hidden")) || name.contains("hidden") {
        return Some("a hidden test");
    }
    if dirs.contains(&"holdout") || name.contains("holdout") {
        return Some("a holdout case's file");
    }
    let code = [
        "rs", "py", "ts", "tsx", "js", "jsx", "go", "java", "c", "h", "cpp", "rb", "sh", "sql",
        "kt", "swift", "cs", "lock",
    ];
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if code.contains(&ext)
        || dirs
            .first()
            .is_some_and(|d| matches!(*d, "crates" | "src" | "tests" | "scripts" | "app"))
    {
        return Some("a source file");
    }
    None
}

/// Whether an instruction file is read from `path`: a markdown file, or a file
/// under a configuration folder a session is briefed from.
fn instruction_location(path: &str) -> bool {
    path.ends_with(".md")
        || path.starts_with(".claude/")
        || path.starts_with(".temet-work/briefs/")
        || path.starts_with(".temet-work/rules/")
}

#[cfg(test)]
#[path = "variant_tests.rs"]
pub(crate) mod tests;
