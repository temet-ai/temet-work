//! How the world carries gates: pieces seen at each start, the gates that open on direct
//! changes and proposals, each check's start and end, the judgement, the decision and the
//! writes, as events worked out from state on every round of the global stream.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    CORPORA, CacheCheck, Conflict, DAY_MS, DECISION_OPTIONS, DayLoads, EffectSource, Gate,
    GateChange, GateCost, GateEffect, GateReplay, GateState, HASHES_KEPT, Judgement, LOAD_DAYS,
    NO_REVIEWER, NearDuplicate, Piece, PieceChange, PieceKey, PieceScope, ProposedText, Proposer,
    REPLAY_TRIES, REPLAYED_STAGES, REVIEW_TRIES, REVIEWER_START_MS, ReplayState, Resolution,
    ReviewCheck, ReviewState, ScoreDiff, Seen, TextRef, WriteText, breaks_cache, cache_check,
    is_final, judge, place_of, role_of_stage, tokens, turned, turned_cache,
};
use crate::corpus::{Half, Side, Subject};
use crate::effect::{Effect, ReplayFor};
use crate::event::Event;
use crate::experiment::{
    Budget, Experiment, ExperimentRef, ExperimentResult, Judge, LEAST_SCORED, LEAST_SIZE, Origin,
    ReplayMeasure, Start,
};
use crate::ids::{AgentId, DecisionId, GateId, GroupId, IssueId, MachineId, ProjectId, RuleId};
use crate::launch::Launch;
use crate::model::{AgentState, Cost, Decision, DecisionKind, Note, NoteKind, Role, RuleState};
use crate::scores::IssueScore;
use crate::settings::Scope;
use crate::variants::{Do, Piece as VariantPiece, Place, Variant};
use crate::world::{LOCAL, World};

/// The event a finished replay of gate `gate` becomes, from `report` and the cache shares
/// of its arms: lost when it started no agent or stopped with no result, else each
/// measure's difference, variant less control, positive when better.
pub fn replay_event(
    gate: GateId,
    report: &crate::replay::Report,
    cache: Option<CacheCheck>,
) -> Event {
    let lost = |why: String| Event::GateReplayLost { gate, why };
    if let Some(why) = &report.refused {
        return lost(format!("the replay started no agent: {why}"));
    }
    if let Some(why) = &report.dropped {
        return lost(format!("a canary passed in the change's arm: {why}"));
    }
    let milli = |v: f64| (v * 1000.0).round() as i64;
    let diffs: Vec<ScoreDiff> = report
        .measures
        .iter()
        .filter_map(|m| {
            let d = m.difference?;
            let (l, h) = m.interval?;
            let (d, l, h) = if m.measure.lower_is_better() {
                (-d, -h, -l)
            } else {
                (d, l, h)
            };
            Some(ScoreDiff {
                score: m.measure.name().to_string(),
                diff_milli: milli(d),
                low_milli: milli(l),
                high_milli: milli(h),
                n_control: m.n as u64,
                n_variant: m.n as u64,
            })
        })
        .collect();
    if diffs.is_empty() {
        let why = report
            .stopped
            .clone()
            .unwrap_or_else(|| "no measure had an interval".into());
        return lost(format!("the replay gave no result: {why}"));
    }
    let main = report
        .stage
        .measures()
        .first()
        .map_or_else(|| diffs[0].score.clone(), |m| m.name().to_string());
    Event::GateReplayed {
        gate,
        effect: GateEffect {
            source: EffectSource::Replay,
            main,
            diffs,
        },
        cache,
    }
}

/// What a new gate is opened with: everything but its cost and where its checks start.
struct Opening {
    id: GateId,
    project: ProjectId,
    changes: Vec<GateChange>,
    proposer: Proposer,
    reason: String,
    texts: BTreeMap<String, String>,
    offering: Option<crate::ids::OfferingId>,
    now_ms: u64,
}

/// The prompt-cache shares of a replay's arms, from each session's request counts; none
/// when no session counted a request.
pub fn replay_cache(report: &crate::replay::Report) -> Option<CacheCheck> {
    let r = &report.requests;
    let counted = |v: &[(u64, u64)]| v.iter().any(|(n, _)| *n > 0);
    (counted(&r.control) || counted(&r.variant))
        .then(|| cache_check(EffectSource::Replay, &r.control, &r.variant))
}

/// Whether a lower value of the issue score `key` is better.
fn lower_better(key: &str) -> bool {
    key != "merged"
}

/// Why a gate was not measured, as its judgement: a direct change is kept, anything
/// else is refused.
fn not_measured(g: &Gate, why: &str) -> Judgement {
    let why = format!("not measured: {why}");
    if g.direct() {
        Judgement::Keep(why)
    } else {
        Judgement::Refuse(why)
    }
}

/// The rule a Rules piece's path names: `rule N`.
fn rule_of(key: &PieceKey) -> Option<RuleId> {
    (key.scope == PieceScope::Rules)
        .then(|| key.path.strip_prefix("rule ")?.parse().ok().map(RuleId))
        .flatten()
}

/// A text as a gate names it.
fn text_ref(text: &str) -> TextRef {
    TextRef {
        hash: crate::corpus::hash_of(text.as_bytes()),
        key: crate::records::text_key(text),
    }
}

/// A hash as a gate names it; none for a text that is absent.
fn hash_ref(hash: &str) -> Option<TextRef> {
    (!hash.is_empty()).then(|| TextRef {
        hash: hash.to_string(),
        key: crate::records::key_of(hash),
    })
}

impl World {
    /// `gate_budget` for `project`, in cents: at 0 no corpus reviewer starts.
    pub fn gate_budget(&self, project: &ProjectId) -> u64 {
        let scope = Scope::Project(project.clone());
        self.count_at(&scope, None, "gate_budget").unwrap_or(0)
    }

    /// `experiment_budget` for `project`, in cents: at 0 no live experiment starts.
    pub fn experiment_budget(&self, project: &ProjectId) -> u64 {
        let scope = Scope::Project(project.clone());
        self.count_at(&scope, None, "experiment_budget")
            .unwrap_or(0)
    }

    /// `replay_budget` for a gate's replay on `project`, in cents.
    pub fn gate_replay_budget(&self, project: &ProjectId) -> u64 {
        let scope = Scope::Project(project.clone());
        self.count_at(&scope, None, "replay_budget").unwrap_or(0)
    }

    /// The id the next gate takes.
    pub fn next_gate(&self) -> GateId {
        GateId(self.gates.keys().next_back().map_or(1, |g| g.0 + 1))
    }

    /// The gate that checks offering `id`.
    pub fn offering_gate(&self, id: crate::ids::OfferingId) -> Option<&Gate> {
        self.gates.values().find(|g| g.offering == Some(id))
    }

    /// The group whose corpus reviewer checks a gate on `project`: one that does `gate`,
    /// takes the project, and whose corpus reviewer's runtime reports a running cost.
    pub fn reviewer_group(&self, project: &ProjectId) -> Option<GroupId> {
        self.groups
            .values()
            .filter(|g| !g.leaving && g.does(crate::model::Step::Gate))
            .filter(|g| self.group_repos(g).contains(project))
            .find(|g| {
                self.chosen(&g.id, Role::CorpusReviewer, None)
                    .runtime
                    .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
                    .is_some_and(|r| self.cost_runtimes.contains(&r))
            })
            .map(|g| g.id.clone())
    }

    /// Whether any group does `gate` for `project`, whatever its runtime.
    fn reviews_corpus(&self, project: &ProjectId) -> bool {
        self.groups.values().any(|g| {
            !g.leaving && g.does(crate::model::Step::Gate) && self.group_repos(g).contains(project)
        })
    }

    /// Whether a gate runs a replay of its own: not a workflow-stages change, and not an
    /// offering's.
    fn replays(&self, g: &Gate) -> bool {
        !g.stages() && g.offering.is_none()
    }

    /// The setting or the missing reviewer an agent's proposal waits on now; none for a
    /// direct change or a rule trial, which wait on nothing.
    pub fn waits_on(&self, g: &Gate) -> Option<String> {
        if !g.proposer.is_agents() || g.landed {
            return None;
        }
        if self.gate_budget(&g.project) == 0 {
            return Some("gate_budget".into());
        }
        if self.replays(g) && self.takes_replays && self.gate_replay_budget(&g.project) == 0 {
            return Some("replay_budget".into());
        }
        if g.offering.is_none() && self.experiment_budget(&g.project) == 0 {
            return Some("experiment_budget".into());
        }
        if self.reviewer_group(&g.project).is_none() {
            return Some(if self.reviews_corpus(&g.project) {
                NO_REVIEWER.to_string()
            } else {
                format!("a group that reviews the corpus for {}", g.project)
            });
        }
        None
    }

    /// Where a new gate's conflict check starts.
    fn review_at_open(&self, g: &Gate) -> ReviewState {
        if let Some(setting) = self.waits_on(g) {
            return ReviewState::Waiting { setting };
        }
        if !g.proposer.is_agents() {
            if self.gate_budget(&g.project) == 0 {
                return ReviewState::Skipped {
                    setting: "gate_budget".into(),
                };
            }
            if self.reviewer_group(&g.project).is_none() {
                return ReviewState::Skipped {
                    setting: NO_REVIEWER.into(),
                };
            }
        }
        ReviewState::Queued { tries: 0 }
    }

    /// Where a new gate's replay starts.
    fn replay_at_open(&self, g: &Gate) -> ReplayState {
        if g.stages() {
            return ReplayState::NotReplayed {
                why: "a change of the workflow's stages changes which sessions run, so it is \
                      measured live only"
                    .into(),
            };
        }
        if g.offering.is_some() {
            return ReplayState::NotReplayed {
                why: "the offering's working set and holdout are its replay".into(),
            };
        }
        if !self.takes_replays {
            return ReplayState::NotReplayed {
                why: "no part in this build runs replays".into(),
            };
        }
        if self.gate_replay_budget(&g.project) == 0 {
            let setting = "replay_budget".to_string();
            return if g.proposer.is_agents() {
                ReplayState::Waiting { setting }
            } else {
                ReplayState::Skipped { setting }
            };
        }
        ReplayState::Queued
    }

    /// The starts that loaded `key` over the days its loads keep.
    fn loads_of(&self, key: &PieceKey) -> u64 {
        self.pieces.get(key).map_or(0, |p| {
            p.loads.iter().flat_map(|d| d.by_project.values()).sum()
        })
    }

    /// The project whose starts loaded `key` most over the days its loads keep.
    fn most_loaded(&self, key: &PieceKey) -> Option<ProjectId> {
        let mut by: BTreeMap<&ProjectId, u64> = BTreeMap::new();
        for d in self.pieces.get(key).map_or(&[][..], |p| p.loads.as_slice()) {
            for (p, n) in &d.by_project {
                *by.entry(p).or_default() += n;
            }
        }
        by.into_iter()
            .max_by_key(|(p, n)| (*n, std::cmp::Reverse((*p).clone())))
            .map(|(p, _)| p.clone())
    }

    /// The project a gate on `key` is measured on: the piece's own, else the one that
    /// loaded it most, else `fallback`.
    fn gate_project(&self, key: &PieceKey, fallback: Option<&ProjectId>) -> Option<ProjectId> {
        match &key.scope {
            PieceScope::Work(p) | PieceScope::Stages(p) => Some(p.clone()),
            _ => self
                .most_loaded(key)
                .or_else(|| fallback.cloned())
                .or_else(|| self.projects.keys().next().cloned()),
        }
    }

    /// What `changes` cost in tokens the sessions load.
    fn gate_cost(&self, changes: &[GateChange], texts: &BTreeMap<String, String>) -> GateCost {
        let size = |t: Option<&TextRef>, key: &PieceKey| -> u64 {
            let Some(t) = t else { return 0 };
            if let Some(text) = texts.get(&t.key) {
                return tokens(text.len() as u64);
            }
            self.pieces
                .get(key)
                .and_then(|p| p.hashes.iter().find(|s| s.hash == t.hash))
                .map_or(0, |s| s.tokens)
        };
        let before: u64 = changes
            .iter()
            .map(|c| size(c.before.as_ref(), &c.piece))
            .sum();
        let after: u64 = changes
            .iter()
            .map(|c| size(c.after.as_ref(), &c.piece))
            .sum();
        let loads = changes
            .iter()
            .map(|c| self.loads_of(&c.piece))
            .max()
            .unwrap_or(0);
        let per_day_milli = loads * 1000 / LOAD_DAYS;
        let delta = after as i64 - before as i64;
        GateCost {
            tokens_before: before,
            tokens_after: after,
            delta,
            sessions_per_day_milli: per_day_milli,
            per_day: delta * per_day_milli as i64 / 1000,
            cache: None,
            breaks_cache: None,
        }
    }

    /// A new gate, its checks where they start.
    fn new_gate(&self, o: Opening) -> Gate {
        let Opening {
            id,
            project,
            changes,
            proposer,
            reason,
            texts,
            offering,
            now_ms,
        } = o;
        let mut g = Gate {
            id,
            project,
            cost: self.gate_cost(&changes, &texts),
            changes,
            proposer,
            reason,
            opened_ms: now_ms,
            review: ReviewCheck {
                state: ReviewState::Queued { tries: 0 },
                resolutions: Vec::new(),
            },
            replay: GateReplay {
                state: ReplayState::Queued,
                stage: None,
                effect: None,
                cache: None,
            },
            experiment: None,
            effect: None,
            state: GateState::Checking,
            landed: false,
            why: String::new(),
            decision: None,
            writes: Vec::new(),
            offering,
            texts,
        };
        g.review.state = self.review_at_open(&g);
        g.replay.state = self.replay_at_open(&g);
        if self.replays(&g) {
            g.replay.stage = g.changes.first().map(|c| self.replay_stage(&c.piece));
        }
        g
    }

    /// The direct gate a change a start showed opens.
    fn direct_gate(&self, id: GateId, p: &Piece, c: &PieceChange, now_ms: u64) -> Option<Gate> {
        let project = match (&p.key.scope, &c.issue) {
            (PieceScope::Config(..), Some(issue)) => issue.project.clone(),
            _ => self.gate_project(&p.key, c.issue.as_ref().map(|i| &i.project))?,
        };
        Some(self.new_gate(Opening {
            id,
            project,
            changes: vec![GateChange {
                piece: p.key.clone(),
                before: hash_ref(&c.before),
                after: hash_ref(&c.after),
            }],
            proposer: Proposer::Person {
                issue: c.issue.clone(),
                start: Some(c.start.clone()),
            },
            reason: String::new(),
            texts: BTreeMap::new(),
            offering: None,
            now_ms,
        }))
    }

    /// Why a proposed file is refused, if it is: a config folder no start has shown, a
    /// file no runtime loads as instructions that no start has shown, or a path or text a
    /// corpus variant may not hold ([`Variant::check`]).
    fn proposed_file_refused(&self, t: &ProposedText) -> Result<(), String> {
        let Some(place) = place_of(&t.piece.scope) else {
            return Ok(());
        };
        if let PieceScope::Config(..) = &t.piece.scope
            && !self.pieces.keys().any(|k| k.scope == t.piece.scope)
        {
            return Err(format!(
                "no start has shown that config folder, so {} is not a piece the gate knows",
                t.piece.path
            ));
        }
        let shown = self.pieces.contains_key(&t.piece);
        let loaded = self.instruction_rules.values().any(|r| {
            let rules = match place {
                Place::Config => &r.config,
                _ => &r.work,
            };
            crate::corpus::matches(rules, &t.piece.path)
        });
        if !shown && !loaded {
            return Err(format!(
                "{} is no file a runtime loads as instructions",
                t.piece.path
            ));
        }
        Variant {
            id: "proposal".into(),
            pieces: vec![VariantPiece {
                place,
                path: t.piece.path.clone(),
                action: if t.text.is_some() {
                    Do::Replace
                } else {
                    Do::Withhold
                },
                text: t.text.clone(),
            }],
        }
        .check()
    }

    /// The gate a proposal of `texts` by `proposer` opens, or why it is refused.
    pub fn open_proposal(
        &self,
        proposer: Proposer,
        texts: &[ProposedText],
        why: &str,
        now_ms: u64,
    ) -> Result<Event, String> {
        if texts.is_empty() {
            return Err("a proposal names at least one piece".into());
        }
        let stages = texts
            .iter()
            .filter(|t| matches!(t.piece.scope, PieceScope::Stages(_)))
            .count();
        if stages > 0 && texts.len() > 1 {
            return Err(
                "a change of a workflow's stages is proposed alone, since it is measured live \
                 only and the other pieces are replayed"
                    .into(),
            );
        }
        if why.trim().is_empty() {
            return Err("a proposal gives its reason".into());
        }
        let mut seen = BTreeSet::new();
        let mut changes = Vec::new();
        let mut kept = BTreeMap::new();
        for t in texts {
            if t.piece.path.trim().is_empty() {
                return Err("a proposed piece names its path".into());
            }
            if !seen.insert(t.piece.clone()) {
                return Err(format!("{} is proposed twice", t.piece.path));
            }
            if t.piece.scope == PieceScope::Rules {
                return Err(
                    "a rule is proposed by overturning a decision, not by a proposal".into(),
                );
            }
            if let Some(text) = &t.text {
                if text.len() > crate::model::NOTE_BYTES {
                    return Err(format!(
                        "{} takes at most {} bytes",
                        t.piece.path,
                        crate::model::NOTE_BYTES
                    ));
                }
                if matches!(t.piece.scope, PieceScope::Stages(_)) {
                    let parsed: Result<Vec<serde_json::Value>, _> = serde_json::from_str(text);
                    if !parsed.is_ok_and(|s| !s.is_empty()) {
                        return Err("a stages proposal is a JSON list of 1 or more stages".into());
                    }
                }
            } else if matches!(t.piece.scope, PieceScope::Stages(_)) {
                return Err("a project's stages are changed, never removed".into());
            }
            if let PieceScope::Work(p) | PieceScope::Stages(p) = &t.piece.scope
                && !self.projects.contains_key(p)
            {
                return Err(format!("there is no project {p}"));
            }
            self.proposed_file_refused(t)?;
            let before = self
                .pieces
                .get(&t.piece)
                .and_then(|p| p.current.as_deref())
                .and_then(hash_ref);
            let after = t.text.as_deref().map(text_ref);
            if let (Some(after), Some(text)) = (&after, &t.text) {
                kept.insert(after.key.clone(), text.clone());
            }
            if before.is_none() && after.is_none() {
                return Err(format!("{} is not there to remove", t.piece.path));
            }
            if before.as_ref().map(|b| &b.hash) == after.as_ref().map(|a| &a.hash) {
                return Err(format!("{} already holds that text", t.piece.path));
            }
            changes.push(GateChange {
                piece: t.piece.clone(),
                before,
                after,
            });
        }
        let agent = match &proposer {
            Proposer::Analyst(a) | Proposer::Agent(a) => self.agents.get(a),
            _ => None,
        };
        let fallback = agent
            .and_then(|a| a.issue.as_ref().map(|i| i.project.clone()))
            .or_else(|| {
                agent
                    .and_then(|a| self.groups.get(&a.group))
                    .and_then(|g| self.group_repos(g).into_iter().next())
            });
        let project = self
            .gate_project(&changes[0].piece, fallback.as_ref())
            .ok_or("there is no project to measure the change on")?;
        Ok(Event::GateOpened {
            gate: Box::new(self.new_gate(Opening {
                id: self.next_gate(),
                project,
                changes,
                proposer,
                reason: why.trim().to_string(),
                texts: kept,
                offering: None,
                now_ms,
            })),
        })
    }

    /// The events a gate command becomes, or why it is refused: a proposal from any agent
    /// the daemon started, a report from a gate's running reviewer, a person's resolve.
    pub fn gate_command(
        &self,
        by: Option<&AgentId>,
        command: &crate::Command,
    ) -> Result<Vec<Event>, String> {
        let now_ms = self.activity.as_of_ms().unwrap_or(0);
        match command {
            crate::Command::Propose { texts, why } => {
                let Some(agent) = by.and_then(|b| self.agents.get(b)) else {
                    return Err(
                        "a person changes a piece directly; the gate judges the change after it"
                            .into(),
                    );
                };
                if agent.state == AgentState::Ended {
                    return Err(format!("{} has ended, so it proposes nothing", agent.id));
                }
                let proposer = if agent.role == Role::Analyst {
                    Proposer::Analyst(agent.id.clone())
                } else {
                    Proposer::Agent(agent.id.clone())
                };
                Ok(vec![self.open_proposal(proposer, texts, why, now_ms)?])
            }
            crate::Command::CorpusReport {
                gate,
                conflicts,
                near,
            } => {
                let g = self
                    .gates
                    .get(gate)
                    .ok_or_else(|| format!("there is no gate {}", gate.0))?;
                match (&g.review.state, by) {
                    (ReviewState::Running { agent, .. }, Some(b)) if agent == b => {
                        Ok(vec![Event::CorpusReported {
                            gate: *gate,
                            agent: agent.clone(),
                            conflicts: conflicts.clone(),
                            near: near.clone(),
                        }])
                    }
                    (ReviewState::Running { agent, .. }, _) => Err(format!(
                        "corpus report is {}'s running corpus reviewer's: {agent}'s",
                        g.name()
                    )),
                    _ => Err(format!(
                        "{} runs no corpus reviewer now, so it takes no report",
                        g.name()
                    )),
                }
            }
            crate::Command::CorpusResolve {
                gate,
                conflict,
                reason,
            } => {
                if let Some(by) = by {
                    return Err(format!(
                        "corpus resolve is a person's: {by} is an agent, and no agent sets a \
                         conflict aside"
                    ));
                }
                let g = self
                    .gates
                    .get(gate)
                    .ok_or_else(|| format!("there is no gate {}", gate.0))?;
                let ReviewState::Done { conflicts, .. } = &g.review.state else {
                    return Err(format!("{} has no reported conflicts", g.name()));
                };
                if *conflict == 0 || *conflict > conflicts.len() {
                    return Err(format!(
                        "{} has conflicts 1 to {}, not {conflict}",
                        g.name(),
                        conflicts.len()
                    ));
                }
                let index = conflict - 1;
                if !g.open_conflicts().contains(&index) {
                    return Err(format!(
                        "conflict {conflict} of {} is resolved already",
                        g.name()
                    ));
                }
                if reason.trim().is_empty() {
                    return Err("a resolve gives its reason".into());
                }
                let mut out = vec![Event::ConflictResolved {
                    gate: *gate,
                    resolution: Resolution {
                        conflict: index,
                        reason: reason.trim().to_string(),
                        by: crate::command::PERSON.to_string(),
                        at_ms: now_ms,
                    },
                }];
                if g.open_conflicts().len() == 1
                    && g.state == GateState::Refused
                    && g.proposer.is_agents()
                    && !g.landed
                    && g.experiment.is_none()
                {
                    out.push(Event::GateResumed {
                        gate: *gate,
                        at_ms: now_ms,
                    });
                }
                Ok(out)
            }
            _ => Err(format!("{} is not a gate command", command.name())),
        }
    }

    /// The gate a rule's trial opens, put on trial by a person's overturn.
    fn trial_gate(&self, id: GateId, rule: &crate::model::Rule, now_ms: u64) -> Gate {
        let after = text_ref(&rule.text);
        let texts = BTreeMap::from([(after.key.clone(), rule.text.clone())]);
        self.new_gate(Opening {
            id,
            project: rule.issue.project.clone(),
            changes: vec![GateChange {
                piece: PieceKey {
                    scope: PieceScope::Rules,
                    path: format!("rule {}", rule.id.0),
                },
                before: None,
                after: Some(after),
            }],
            proposer: Proposer::Overturn {
                rule: rule.id,
                decision: rule.decision,
            },
            reason: String::new(),
            texts,
            offering: None,
            now_ms,
        })
    }

    /// The events a person's overturn tried as rule `rule` starts with: its gate, and the
    /// trial's start in the same batch when the gate's checks are skipped.
    pub(crate) fn gated_trial(&self, rule: RuleId, start: Event) -> Vec<Event> {
        let Some(r) = self.rules.get(&rule) else {
            return vec![start];
        };
        let g = self.trial_gate(self.next_gate(), r, self.activity.as_of_ms().unwrap_or(0));
        let goes_on = matches!(
            g.review.state,
            ReviewState::Skipped { .. } | ReviewState::Waiting { .. }
        ) && matches!(
            g.replay.state,
            ReplayState::Skipped { .. } | ReplayState::NotReplayed { .. }
        );
        let mut out = vec![Event::GateOpened { gate: Box::new(g) }];
        if goes_on {
            out.push(start);
        }
        out
    }

    /// The gate events a person's keep or drop of `rule` adds: it supersedes a running
    /// trial's gate, and a keep then, a keep of a rule never tried, or a drop of one the
    /// gate passed opens a person's gate.
    pub(crate) fn rule_answer_events(&self, rule: RuleId, keep: bool) -> Vec<Event> {
        let Some(r) = self.rules.get(&rule) else {
            return Vec::new();
        };
        let now_ms = self.activity.as_of_ms().unwrap_or(0);
        let id = self.next_gate();
        let running = self
            .gates
            .values()
            .find(|g| g.trial() == Some(rule) && !g.settled());
        let passed = self
            .gates
            .values()
            .any(|g| g.trial() == Some(rule) && g.state == GateState::Passed);
        let person = |from: Option<&Gate>| {
            let text = text_ref(&r.text);
            let change = GateChange {
                piece: PieceKey {
                    scope: PieceScope::Rules,
                    path: format!("rule {}", rule.0),
                },
                before: (!keep).then(|| text.clone()),
                after: keep.then(|| text.clone()),
            };
            let mut g = self.new_gate(Opening {
                id,
                project: r.issue.project.clone(),
                changes: vec![change],
                proposer: Proposer::Person {
                    issue: Some(r.issue.clone()),
                    start: None,
                },
                reason: String::new(),
                texts: BTreeMap::from([(text.key.clone(), r.text.clone())]),
                offering: None,
                now_ms,
            });
            if let Some(f) = from {
                if matches!(f.review.state, ReviewState::Done { .. }) {
                    g.review = f.review.clone();
                }
                if f.replay.effect.is_some() {
                    g.replay = f.replay.clone();
                    g.effect.clone_from(&f.effect);
                }
            }
            Event::GateOpened { gate: Box::new(g) }
        };
        let mut out = Vec::new();
        if let Some(g) = running {
            out.push(Event::GateSuperseded {
                gate: g.id,
                by: keep.then_some(id),
                why: if keep {
                    "a person kept the rule".into()
                } else {
                    "a person dropped the rule".into()
                },
                at_ms: now_ms,
            });
            if keep {
                out.push(person(Some(g)));
            }
        } else if (keep && r.state == RuleState::Proposed && r.trial.is_none())
            || (!keep && passed && r.state == RuleState::Kept)
        {
            out.push(person(None));
        }
        out
    }

    /// Takes in what a start's manifest half shows of each piece: its loads always, its
    /// text when it counts. A half that failed counts nothing; a work half counts only at
    /// the default branch's head; a variant's pieces add loads only.
    pub(crate) fn piece_seen(&mut self, at_ms: u64, subject: &Subject, side: Side, half: &Half) {
        if half.why.is_some() {
            return;
        }
        let Some(issue) = self.subject_issue(subject) else {
            return;
        };
        let project = issue.project.clone();
        let (runtime, machine, variant) = match subject {
            Subject::Agent { agent } => {
                let Some(a) = self.agents.get(agent) else {
                    return;
                };
                (a.runtime.clone(), a.machine.clone(), a.variant.clone())
            }
            Subject::Step { issue, step } => {
                let Some(s) = self.steps.get(&(issue.clone(), *step)) else {
                    return;
                };
                (s.runtime.clone(), s.machine.clone(), None)
            }
        };
        let scope = match side {
            Side::Work => PieceScope::Work(project.clone()),
            Side::Config => PieceScope::Config(machine, half.from.clone()),
        };
        let counts = match side {
            Side::Work => {
                half.commit.is_some()
                    && half.commit.as_deref()
                        == self.project_files.get(&project).map(|f| f.commit.as_str())
            }
            Side::Config => true,
        };
        let place = place_of(&scope);
        let touched = |path: &str| {
            variant.as_ref().is_some_and(|v| {
                v.pieces
                    .iter()
                    .any(|p| Some(p.place) == place && p.path == path)
            })
        };
        let mut shown: Vec<(String, String, u64)> = half
            .files
            .iter()
            .map(|f| (f.path.clone(), f.sha256.clone(), f.size))
            .collect();
        if counts && let Some(rt) = &runtime {
            for p in self.pieces.values().filter(|p| {
                p.key.scope == scope
                    && p.runtimes.contains(rt)
                    && p.current.as_deref().is_some_and(|c| !c.is_empty())
            }) {
                if !half.files.iter().any(|f| f.path == p.key.path) {
                    shown.push((p.key.path.clone(), String::new(), 0));
                }
            }
        }
        let day = at_ms / DAY_MS;
        for (path, hash, bytes) in shown {
            let key = PieceKey {
                scope: scope.clone(),
                path: path.clone(),
            };
            if hash.is_empty() && !self.pieces.contains_key(&key) {
                continue;
            }
            {
                let piece = self.pieces.entry(key.clone()).or_insert_with(|| Piece {
                    key: key.clone(),
                    hashes: Vec::new(),
                    current: None,
                    current_ms: 0,
                    loads: Vec::new(),
                    pending: Vec::new(),
                    runtimes: BTreeSet::new(),
                });
                if !hash.is_empty() {
                    match piece.loads.iter_mut().find(|d| d.day == day) {
                        Some(d) => *d.by_project.entry(project.clone()).or_default() += 1,
                        None => piece.loads.push(DayLoads {
                            day,
                            by_project: BTreeMap::from([(project.clone(), 1)]),
                        }),
                    }
                    let newest = piece.loads.iter().map(|d| d.day).max().unwrap_or(day);
                    piece.loads.retain(|d| d.day + LOAD_DAYS > newest);
                    piece.loads.sort_by_key(|d| d.day);
                    if let Some(rt) = &runtime {
                        piece.runtimes.insert(rt.clone());
                    }
                }
            }
            if !counts || touched(&path) {
                continue;
            }
            self.seen_hash(&key, hash, bytes, at_ms, &issue, subject);
        }
    }

    /// Takes in that a counted start at `t` showed `key` holding `h`.
    fn seen_hash(
        &mut self,
        key: &PieceKey,
        h: String,
        bytes: u64,
        t: u64,
        issue: &IssueId,
        subject: &Subject,
    ) {
        let config = matches!(key.scope, PieceScope::Config(..));
        let wrote = self.gates.values().any(|g| {
            g.writes.last().is_some_and(|w| {
                !w.applied
                    && g.changes
                        .iter()
                        .any(|c| c.piece == *key && Gate::hash_of(c, w.text) == h)
            })
        });
        let landed = self
            .gates
            .values()
            .find(|g| {
                g.proposer.is_agents()
                    && !g.settled()
                    && !g.landed
                    && !h.is_empty()
                    && g.changes
                        .iter()
                        .any(|c| c.piece == *key && Gate::hash_of(c, WriteText::After) == h)
            })
            .map(|g| g.id);
        let Some(piece) = self.pieces.get_mut(key) else {
            return;
        };
        let known = piece.hashes.iter().any(|s| s.hash == h);
        if !known {
            piece.hashes.push(Seen {
                hash: h.clone(),
                bytes,
                tokens: tokens(bytes),
                first_ms: t,
            });
            if piece.hashes.len() > HASHES_KEPT {
                piece.hashes.remove(0);
            }
        }
        let change = |before: String| PieceChange {
            before,
            after: h.clone(),
            at_ms: t,
            issue: Some(issue.clone()),
            start: subject.clone(),
        };
        if wrote || landed.is_some() {
            piece.current = Some(h.clone());
            piece.current_ms = piece.current_ms.max(t);
        } else if config {
            match piece.current.clone() {
                None => {
                    piece.current = Some(h.clone());
                    piece.current_ms = t;
                }
                Some(c) if t > piece.current_ms => {
                    if c != h {
                        piece.pending.push(change(c));
                        piece.current = Some(h.clone());
                    }
                    piece.current_ms = t;
                }
                Some(_) => {}
            }
        } else {
            match piece.current.clone() {
                None => piece.current = Some(h.clone()),
                Some(c) if !known && c != h => {
                    piece.pending.push(change(c));
                    piece.current = Some(h.clone());
                }
                _ => {}
            }
            piece.current_ms = piece.current_ms.max(t);
        }
        if let Some(id) = landed {
            self.land(id);
        }
    }

    /// Marks gate `id`'s proposed text as landed, so it is judged as a direct change: a
    /// check still waiting goes on as a direct change's does, and a live gate is measured
    /// again with the text before restored.
    fn land(&mut self, id: GateId) {
        let Some(project) = self.gates.get(&id).map(|g| g.project.clone()) else {
            return;
        };
        let review = if self.gate_budget(&project) == 0 {
            ReviewState::Skipped {
                setting: "gate_budget".into(),
            }
        } else if self.reviewer_group(&project).is_none() {
            ReviewState::Skipped {
                setting: NO_REVIEWER.into(),
            }
        } else {
            ReviewState::Queued { tries: 0 }
        };
        let replay = if self.gate_replay_budget(&project) == 0 {
            ReplayState::Skipped {
                setting: "replay_budget".into(),
            }
        } else {
            ReplayState::Queued
        };
        let Some(g) = self.gates.get_mut(&id) else {
            return;
        };
        g.landed = true;
        if matches!(g.review.state, ReviewState::Waiting { .. }) {
            g.review.state = review;
        }
        if matches!(g.replay.state, ReplayState::Waiting { .. }) {
            g.replay.state = replay;
        }
        if g.state == GateState::Live {
            g.state = GateState::Checking;
        }
    }

    /// The stage a gate on `key` replays: of the stages replays run, the one whose
    /// sessions loaded it most; a tie goes to the earlier in [`REPLAYED_STAGES`].
    pub fn replay_stage(&self, key: &PieceKey) -> String {
        let mut by: BTreeMap<&str, u64> = BTreeMap::new();
        let holds = |c: &crate::corpus::Corpus| -> bool {
            let half = match key.scope {
                PieceScope::Work(_) => c.work.as_ref(),
                PieceScope::Config(..) => c.config.as_ref(),
                _ => None,
            };
            half.is_some_and(|h| h.files.iter().any(|f| f.path == key.path))
        };
        for s in self.steps.values() {
            if let Some(stage) = REPLAYED_STAGES.iter().find(|st| **st == s.stage)
                && s.corpus.as_ref().is_some_and(holds)
            {
                *by.entry(stage).or_default() += 1;
            }
        }
        for a in self.agents.values() {
            let stage = match a.role {
                Role::Refiner => "plan",
                Role::Reviewer => "review",
                Role::Author => "implement",
                _ => continue,
            };
            if a.corpus.as_ref().is_some_and(holds) {
                *by.entry(stage).or_default() += 1;
            }
        }
        REPLAYED_STAGES
            .iter()
            .copied()
            .max_by_key(|st| {
                let n = by.get(st).copied().unwrap_or(0);
                let rank = REPLAYED_STAGES.iter().position(|x| x == st).unwrap_or(0);
                (n, std::cmp::Reverse(rank))
            })
            .unwrap_or("plan")
            .to_string()
    }

    /// The whole text `t` names for gate `g`: the gate's own, else the text store's.
    fn gate_text(&self, g: &Gate, t: &TextRef) -> Option<String> {
        g.texts.get(&t.key).cloned().or_else(|| {
            self.texts
                .iter()
                .find(|((_, k), x)| *k == t.key && x.text.is_some())
                .and_then(|(_, x)| x.text.clone())
        })
    }

    /// Gate `id`'s change as a corpus variant, `gate-N`: a proposal's text put in place, a
    /// direct change's before restored, a rule as the passage `rule:N`. None for a gate the
    /// world does not hold, a stages change, or a text it does not hold.
    pub fn gate_variant(&self, id: GateId) -> Option<Variant> {
        let g = self.gates.get(&id)?;
        let restore = g.direct();
        let mut pieces = Vec::new();
        for c in &g.changes {
            let place = place_of(&c.piece.scope)?;
            if place == Place::Brief {
                let rule = rule_of(&c.piece)?;
                let (action, text) = match (restore, &c.before, &c.after) {
                    (false, _, Some(t)) | (true, Some(t), None) => (Do::Add, t),
                    (true, _, Some(t)) | (false, Some(t), None) => (Do::Withhold, t),
                    (_, None, None) => return None,
                };
                pieces.push(VariantPiece {
                    place,
                    path: crate::variants::Passage::Rule(rule).name(),
                    action,
                    text: Some(self.gate_text(g, text)?),
                });
                continue;
            }
            let (from, to) = if restore {
                (&c.after, &c.before)
            } else {
                (&c.before, &c.after)
            };
            pieces.push(match to {
                Some(t) => VariantPiece {
                    place,
                    path: c.piece.path.clone(),
                    action: if from.is_some() { Do::Replace } else { Do::Add },
                    text: Some(self.gate_text(g, t)?),
                },
                None => VariantPiece {
                    place,
                    path: c.piece.path.clone(),
                    action: Do::Withhold,
                    text: None,
                },
            });
        }
        (!pieces.is_empty()).then(|| Variant {
            id: g.name(),
            pieces,
        })
    }

    /// The issue a gate's decision and note go on: the start's or the rule's, else the
    /// issue of the agent that proposed it.
    fn gate_issue(&self, g: &Gate) -> Option<IssueId> {
        if g.landed
            && let Some(issue) = self.landing_issue(g)
        {
            return Some(issue);
        }
        match &g.proposer {
            Proposer::Person { issue, .. } => issue.clone(),
            Proposer::Overturn { rule, .. } => self.rules.get(rule).map(|r| r.issue.clone()),
            Proposer::Analyst(a) | Proposer::Agent(a) => {
                self.agents.get(a).and_then(|a| a.issue.clone())
            }
            Proposer::Effects { .. } => None,
        }
    }

    /// The issue of the earliest start whose manifest showed a landed gate's proposed text,
    /// read from the agents' and steps' manifests the world holds.
    fn landing_issue(&self, g: &Gate) -> Option<IssueId> {
        let shows = |c: &crate::corpus::Corpus| {
            g.changes.iter().any(|x| {
                let after = Gate::hash_of(x, WriteText::After);
                !after.is_empty()
                    && c.files()
                        .any(|f| f.path == x.piece.path && f.sha256 == after)
            })
        };
        self.agents
            .values()
            .filter(|a| a.variant.is_none() && a.corpus.as_ref().is_some_and(shows))
            .filter_map(|a| Some((a.started, a.issue.clone()?)))
            .min_by_key(|(at, _)| *at)
            .map(|(_, issue)| issue)
            .or_else(|| {
                self.steps
                    .values()
                    .filter(|s| s.corpus.as_ref().is_some_and(shows))
                    .min_by_key(|s| s.started_ms)
                    .map(|s| s.issue.clone())
            })
    }

    /// The events judgement `j` of gate `g` becomes: the judgement, and for a revert the
    /// decision that records it and, for a config file, the note to the person.
    fn gate_judged(&self, g: &Gate, j: Judgement, now_ms: u64, decision: &mut u64) -> Vec<Event> {
        let mut out = Vec::new();
        if let Judgement::Revert(why) = &j
            && let Some(issue) = self.gate_issue(g)
        {
            let id = DecisionId(*decision);
            *decision = self.decision_number(*decision + 1);
            out.push(Event::DecisionMade {
                decision: Decision {
                    id,
                    issue: issue.clone(),
                    by: AgentId(g.name()),
                    kind: DecisionKind::Gate { gate: g.id },
                    question: format!("whether {} keeps the change to {}", g.name(), g.paths()),
                    options: DECISION_OPTIONS.iter().map(|o| (*o).to_string()).collect(),
                    chosen: 1,
                    reason: why.clone(),
                    overturned_to: None,
                    overturn_reason: String::new(),
                    cost: Some(Cost::Low),
                    point: None,
                    outcome: None,
                    ran_as: None,
                },
            });
        }
        out.insert(
            0,
            Event::GateJudged {
                gate: g.id,
                judgement: j,
                at_ms: now_ms,
            },
        );
        out
    }

    /// The note a config file's revert leaves the person on `issue`.
    fn revert_note(&self, g: &Gate, issue: &IssueId, why: &str) -> Note {
        let session = match &g.proposer {
            Proposer::Person {
                start: Some(Subject::Agent { agent }),
                ..
            } => self.agents.get(agent).and_then(|a| a.session_id.clone()),
            _ => None,
        };
        let mut text = format!(
            "{} reverts a change to your own instruction files: {why}.\n",
            g.name()
        );
        for c in &g.changes {
            let place = match &c.piece.scope {
                PieceScope::Config(m, folder) => format!("{folder} on {m}"),
                _ => continue,
            };
            text.push_str(&format!(
                "- {} in {place}: from {} to {}; the text before is kept as {}.\n",
                c.piece.path,
                c.before.as_ref().map_or("absent", |t| t.hash.as_str()),
                c.after.as_ref().map_or("absent", |t| t.hash.as_str()),
                c.before
                    .as_ref()
                    .map_or("(none: remove the file)", |t| t.key.as_str()),
            ));
        }
        text.push_str(&format!(
            "temet-work corpus apply {} writes the text before, on that machine.",
            g.id.0
        ));
        Note {
            id: format!("{}-revert", g.name()),
            issue: issue.clone(),
            kind: NoteKind::Finding,
            by: None,
            stage: None,
            round: None,
            step: None,
            session,
            heads: BTreeMap::new(),
            replaces: None,
            at: 0,
            at_ms: 0,
            text,
        }
    }

    /// The live experiment gate `g` starts, or why it cannot.
    fn gate_start(&self, g: &Gate, budget: u64) -> Result<Event, String> {
        let variant = if g.stages() {
            let c = g
                .changes
                .iter()
                .find(|c| matches!(c.piece.scope, PieceScope::Stages(_)))
                .ok_or("no stages change")?;
            let text = c
                .after
                .as_ref()
                .and_then(|t| self.gate_text(g, t))
                .ok_or("the gate does not hold the stages it would run")?;
            let stages: Vec<serde_json::Value> =
                serde_json::from_str(&text).map_err(|e| format!("the stages: {e}"))?;
            crate::experiment::Variant::Stages { stages }
        } else {
            if self.gate_variant(g.id).is_none() {
                return Err("the gate does not hold the text it would run".into());
            }
            let stage = g
                .replay
                .stage
                .clone()
                .unwrap_or_else(|| self.replay_stage(&g.changes[0].piece));
            crate::experiment::Variant::Corpus {
                role: role_of_stage(&stage),
                name: g.name(),
            }
        };
        let scope = Scope::Project(g.project.clone());
        let (score, better) = crate::offering::issue_score(&self.main_score(&scope));
        let size = self
            .count_at(&scope, None, "trial_issues")
            .unwrap_or(LEAST_SIZE)
            .max(LEAST_SIZE);
        let replay = g
            .effect
            .iter()
            .flat_map(|e| e.diffs.iter().filter(move |d| d.score == e.main))
            .map(|d| ReplayMeasure {
                measure: d.score.clone(),
                difference: d.diff_milli,
                low: d.low_milli,
                high: d.high_milli,
                cost_cents: None,
            })
            .collect();
        self.experiment_start(&Start {
            project: g.project.clone(),
            variant,
            share: 50,
            judge: Judge {
                score: score.into(),
                better,
            },
            size,
            budget: Budget {
                spend_cents: Some(budget),
                cost_percent: None,
            },
            origin: Origin::Gate(g.name()),
            replay,
        })
    }

    /// The events that take gate `g`, its checks done, live: its rule's trial, its
    /// experiment, or, where nothing runs live, its end.
    fn go_live(
        &self,
        g: &Gate,
        now_ms: u64,
        decision: &mut u64,
        started: &mut bool,
        out: &mut Vec<Event>,
    ) {
        if let Some(rule) = g.trial() {
            if *started {
                return;
            }
            match self.trial_event(rule) {
                Ok(e) => {
                    out.push(e);
                    *started = true;
                }
                Err(why)
                    if why.contains("is on trial in") || why.contains("one change at a time") => {}
                Err(why) => {
                    out.extend(self.gate_judged(g, Judgement::Refuse(why), now_ms, decision))
                }
            }
            return;
        }
        let budget = self.experiment_budget(&g.project);
        if budget == 0 {
            if g.direct() {
                out.extend(self.gate_judged(
                    g,
                    not_measured(g, "experiment_budget is 0, so it is not tried live"),
                    now_ms,
                    decision,
                ));
            }
            return;
        }
        if *started {
            return;
        }
        match self.gate_start(g, budget) {
            Ok(e) => {
                out.push(e);
                *started = true;
            }
            Err(why) if why.contains("one change at a time") => {}
            Err(why) => out.extend(self.gate_judged(g, not_measured(g, &why), now_ms, decision)),
        }
    }

    /// The conflict check's events for gate `g`, and whether the check is over.
    fn review_events(
        &self,
        g: &Gate,
        now_ms: u64,
        busy: &mut BTreeSet<GroupId>,
        names: &mut Vec<String>,
        out: &mut Vec<Event>,
    ) -> bool {
        let start = |tries: u32,
                     busy: &mut BTreeSet<GroupId>,
                     names: &mut Vec<String>,
                     out: &mut Vec<Event>| {
            if self.held {
                return;
            }
            let Some(group) = self.reviewer_group(&g.project) else {
                return;
            };
            if !busy.insert(group.clone()) {
                return;
            }
            let agent = self.next_reviewer(names);
            names.push(agent.clone());
            out.push(Event::CorpusReviewStarted {
                gate: g.id,
                agent: AgentId::new(agent),
                group,
                tries: tries + 1,
                at_ms: now_ms,
            });
        };
        let blocked = if self.gate_budget(&g.project) == 0 {
            Some("gate_budget".to_string())
        } else if self.reviewer_group(&g.project).is_none() {
            Some(NO_REVIEWER.to_string())
        } else {
            None
        };
        match &g.review.state {
            ReviewState::Waiting { .. } => {
                if self.waits_on(g).is_none() {
                    start(0, busy, names, out);
                }
                false
            }
            ReviewState::Queued { .. } if blocked.is_some() => {
                out.push(Event::CorpusReviewWaits {
                    gate: g.id,
                    setting: blocked.unwrap_or_default(),
                });
                false
            }
            ReviewState::Queued { tries } => {
                start(*tries, busy, names, out);
                false
            }
            ReviewState::Running {
                agent,
                tries,
                since_ms,
                ..
            } if !self.agents.contains_key(agent) => {
                if now_ms >= since_ms.saturating_add(REVIEWER_START_MS) {
                    out.push(Event::CorpusReviewEnded {
                        gate: g.id,
                        tries: *tries,
                    });
                }
                false
            }
            ReviewState::Running { agent, tries, .. } => {
                if let Some(a) = self.agents.get(agent) {
                    let spent = self
                        .readings
                        .get(agent)
                        .and_then(|r| r.cost_cents)
                        .or_else(|| a.used.and_then(|u| u.cost_cents))
                        .unwrap_or(0);
                    if a.state == AgentState::Ended {
                        out.push(Event::CorpusReviewEnded {
                            gate: g.id,
                            tries: *tries,
                        });
                    } else if spent >= self.gate_budget(&g.project) {
                        out.push(Event::CorpusReviewStopped {
                            gate: g.id,
                            spent_cents: spent,
                        });
                    }
                }
                false
            }
            _ => true,
        }
    }

    /// The id for a new corpus reviewer: the first after the number started that no
    /// agent, no gate and no name in `taken` has.
    fn next_reviewer(&self, taken: &[String]) -> String {
        let used: BTreeSet<&str> = self
            .agents
            .keys()
            .map(|a| a.0.as_str())
            .chain(self.gates.values().filter_map(|g| match &g.review.state {
                ReviewState::Running { agent, .. } => Some(agent.0.as_str()),
                _ => None,
            }))
            .collect();
        let mut n = self
            .agents
            .values()
            .filter(|a| a.role == Role::CorpusReviewer)
            .count()
            + 1;
        loop {
            let name = format!("{}-{n}", Role::CorpusReviewer.name());
            n += 1;
            if !used.contains(name.as_str()) && !taken.contains(&name) {
                return name;
            }
        }
    }

    /// What the gates make due at `now_ms`, read from state on every round of the daemon
    /// deciding the global stream: a gate for each direct change seen, each check's start
    /// and end, the live step, the judgement and its decision, and each write shown.
    pub fn gate_events(&self, now_ms: u64, run_ms: u64) -> Vec<Event> {
        if self.gates.is_empty()
            && self.offerings.is_empty()
            && self.pieces.values().all(|p| p.pending.is_empty())
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut next = self.next_gate().0;
        let mut decision = self.next_decision();
        let mut opened: BTreeMap<PieceKey, GateId> = BTreeMap::new();
        for p in self.pieces.values() {
            for c in &p.pending {
                let id = GateId(next);
                let Some(gate) = self.direct_gate(id, p, c, now_ms) else {
                    continue;
                };
                next += 1;
                let older: Vec<GateId> = self
                    .gates
                    .values()
                    .filter(|g| {
                        g.direct() && !g.settled() && g.changes.iter().any(|x| x.piece == p.key)
                    })
                    .map(|g| g.id)
                    .chain(opened.get(&p.key).copied())
                    .collect();
                for o in older {
                    out.push(Event::GateSuperseded {
                        gate: o,
                        by: Some(id),
                        why: format!("a newer change to {} took its place", p.key.path),
                        at_ms: now_ms,
                    });
                }
                out.push(Event::GateOpened {
                    gate: Box::new(gate),
                });
                opened.insert(p.key.clone(), id);
            }
        }
        for o in self.offerings.values().filter(|o| {
            o.state == crate::offering::OfferingState::Checking
                && self.offering_gate(o.id).is_none()
        }) {
            if let Some(e) = self.offering_gate_open(o, GateId(next), now_ms) {
                next += 1;
                out.push(e);
            }
        }
        let mut busy: BTreeSet<GroupId> = self
            .gates
            .values()
            .filter_map(|g| match &g.review.state {
                ReviewState::Running { group, .. } if !g.settled() => Some(group.clone()),
                _ => None,
            })
            .collect();
        let mut names = Vec::new();
        let mut started = false;
        for g in self.gates.values() {
            if let Some(w) = g.writes.last()
                && !w.applied
                && g.changes.iter().all(|c| {
                    self.pieces.get(&c.piece).and_then(|p| p.current.as_deref())
                        == Some(Gate::hash_of(c, w.text).as_str())
                })
            {
                out.push(Event::GateWriteApplied {
                    gate: g.id,
                    write: g.writes.len() - 1,
                    at_ms: now_ms,
                });
            }
            if g.settled() || (g.landed && g.state == GateState::Checking) {
                let why = if g.settled() {
                    format!("{} ended: {}", g.name(), g.why)
                } else {
                    format!(
                        "{}'s text landed, so it is measured again with the text before restored",
                        g.name()
                    )
                };
                if let Some(e) = self.end_gate_experiment(g, why) {
                    out.push(e);
                    continue;
                }
            }
            if g.settled() {
                continue;
            }
            if !self.review_events(g, now_ms, &mut busy, &mut names, &mut out) {
                continue;
            }
            if g.offering.is_some() {
                if g.state == GateState::Checking {
                    let j = judge(g);
                    if is_final(&j) {
                        out.extend(self.gate_judged(g, j, now_ms, &mut decision));
                    }
                }
                continue;
            }
            match g.state {
                GateState::Checking => {
                    let j = judge(g);
                    if is_final(&j) {
                        out.extend(self.gate_judged(g, j, now_ms, &mut decision));
                        continue;
                    }
                    match &g.replay.state {
                        ReplayState::Queued => {
                            self.gate_replay_start(g, run_ms, 1, now_ms, &mut decision, &mut out)
                        }
                        ReplayState::Waiting { .. } => {
                            if self.gate_replay_budget(&g.project) > 0 {
                                self.gate_replay_start(
                                    g,
                                    run_ms,
                                    1,
                                    now_ms,
                                    &mut decision,
                                    &mut out,
                                );
                            }
                        }
                        ReplayState::Running { .. } => {}
                        _ => self.go_live(g, now_ms, &mut decision, &mut started, &mut out),
                    }
                }
                GateState::Replaying => match &g.replay.state {
                    ReplayState::Running { run_ms: r, .. } if *r != run_ms => {
                        out.push(Event::GateReplayLost {
                            gate: g.id,
                            why: "lost to a restart".into(),
                        });
                    }
                    ReplayState::Running { .. } => {}
                    ReplayState::Lost { tries, .. }
                        if *tries < REPLAY_TRIES && self.takes_replays =>
                    {
                        self.gate_replay_start(
                            g,
                            run_ms,
                            tries + 1,
                            now_ms,
                            &mut decision,
                            &mut out,
                        );
                    }
                    ReplayState::Lost { why, .. } => {
                        if g.direct() || g.trial().is_some() {
                            self.go_live(g, now_ms, &mut decision, &mut started, &mut out);
                        } else {
                            out.extend(self.gate_judged(
                                g,
                                not_measured(g, &format!("its replay was lost: {why}")),
                                now_ms,
                                &mut decision,
                            ));
                        }
                    }
                    _ => {
                        let j = judge(g);
                        if is_final(&j) {
                            out.extend(self.gate_judged(g, j, now_ms, &mut decision));
                        } else {
                            self.go_live(g, now_ms, &mut decision, &mut started, &mut out);
                        }
                    }
                },
                GateState::Live => self.live_events(g, now_ms, &mut decision, &mut out),
                _ => {}
            }
        }
        out
    }

    /// The end of gate `g`'s running split experiment, for `why`: not kept, and with no
    /// decision, since the gate records its outcome.
    fn end_gate_experiment(&self, g: &Gate, why: String) -> Option<Event> {
        let Some(ExperimentRef::Split(id)) = g.experiment else {
            return None;
        };
        let e = self
            .experiments
            .get(&id)
            .filter(|e| e.state == crate::experiment::State::Running)?;
        Some(Event::ExperimentEnded {
            experiment: id,
            result: Box::new(ExperimentResult {
                control: Default::default(),
                variant: Default::default(),
                difference: None,
                interval: None,
                spent_cents: e.spent_cents,
                kept: false,
                why,
            }),
        })
    }

    /// The code-host write each gate's last write still needs, as after a restart lost the
    /// one asked for: a work write the code host has not carried out and no start has
    /// shown. A withdrawal is asked for only when the write before it has a pull request.
    pub(crate) fn missing_gate_writes(&self) -> Vec<Effect> {
        if self.held {
            return Vec::new();
        }
        let mut out = Vec::new();
        for g in self.gates.values().filter(|g| g.offering.is_none()) {
            let Some(write) = g.writes.len().checked_sub(1) else {
                continue;
            };
            let w = &g.writes[write];
            let work = g
                .changes
                .iter()
                .any(|c| matches!(c.piece.scope, PieceScope::Work(_)));
            if !work || w.carried || w.pull.is_some() || w.applied {
                continue;
            }
            if !w.withdraws {
                out.push(Effect::ProposeFiles { gate: g.id, write });
            } else if write
                .checked_sub(1)
                .and_then(|b| g.writes.get(b))
                .is_some_and(|b| b.pull.is_some())
            {
                out.push(Effect::Withdraw { gate: g.id, write });
            }
        }
        out
    }

    /// The replay's start for gate `g`, try `tries`, or its end where it cannot run.
    fn gate_replay_start(
        &self,
        g: &Gate,
        run_ms: u64,
        tries: u32,
        now_ms: u64,
        decision: &mut u64,
        out: &mut Vec<Event>,
    ) {
        if self.gate_variant(g.id).is_none() {
            out.extend(self.gate_judged(
                g,
                not_measured(g, "the gate does not hold the text it would run"),
                now_ms,
                decision,
            ));
            return;
        }
        out.push(Event::GateReplayStarted {
            gate: g.id,
            stage: g
                .replay
                .stage
                .clone()
                .unwrap_or_else(|| self.replay_stage(&g.changes[0].piece)),
            run_ms,
            tries,
        });
    }

    /// A live gate's end, when its experiment ended without one, or its rule's trial ended.
    fn live_events(&self, g: &Gate, now_ms: u64, decision: &mut u64, out: &mut Vec<Event>) {
        match g.experiment {
            Some(ExperimentRef::Split(id)) => {
                let Some(e) = self.experiments.get(&id) else {
                    return;
                };
                if e.state == crate::experiment::State::Running {
                    return;
                }
                let live = g
                    .effect
                    .as_ref()
                    .is_some_and(|x| x.source == EffectSource::Live);
                let j = if live {
                    judge(g)
                } else {
                    let why = e
                        .result
                        .as_ref()
                        .map_or_else(|| "its experiment ended".to_string(), |r| r.why.clone());
                    not_measured(g, &why)
                };
                if is_final(&j) {
                    out.extend(self.gate_judged(g, j, now_ms, decision));
                }
            }
            Some(ExperimentRef::Rule(rule)) => {
                let Some(result) = self
                    .rules
                    .get(&rule)
                    .and_then(|r| r.trial.as_ref())
                    .and_then(|t| t.result.clone())
                else {
                    return;
                };
                let j = if result.kept {
                    Judgement::Pass(
                        "the trial's issues were no worse on overturns and review rounds".into(),
                    )
                } else {
                    Judgement::Refuse(
                        "the trial's issues were worse on overturns or review rounds".into(),
                    )
                };
                out.extend(self.gate_judged(g, j, now_ms, decision));
            }
            None => {}
        }
    }

    /// Each score's difference over the counted members of `e`'s arms, variant less
    /// control, positive when better, and the cache shares of their ended agents.
    pub fn effect_of(
        &self,
        e: &Experiment,
        scores: &[IssueScore],
    ) -> (GateEffect, Option<CacheCheck>) {
        let size = usize::try_from(e.size).unwrap_or(usize::MAX);
        let arm = |a| -> Vec<IssueId> { e.arm(a).take(size).cloned().collect() };
        let (control, variant) = (
            arm(crate::experiment::Arm::Control),
            arm(crate::experiment::Arm::Variant),
        );
        let by: BTreeMap<&IssueId, &IssueScore> = scores.iter().map(|s| (&s.issue, s)).collect();
        let values = |list: &[IssueId], key: &str| -> Vec<f64> {
            list.iter()
                .filter_map(|i| by.get(i))
                .filter_map(|s| crate::scores::issue_value(s, key))
                .collect()
        };
        let mut diffs = Vec::new();
        for key in crate::scores::ISSUE_KEYS {
            let (c, v) = (values(&control, key), values(&variant, key));
            let lower = if key == e.judge.score {
                e.judge.better == crate::experiment::Better::Lower
            } else {
                lower_better(key)
            };
            let found = if lower {
                crate::experiment::interval(&c, &v)
            } else {
                crate::experiment::interval(&v, &c)
            };
            if let Some((d, l, h)) = found {
                let m = |x: f64| (x * 1000.0).round() as i64;
                diffs.push(ScoreDiff {
                    score: key.to_string(),
                    diff_milli: m(d),
                    low_milli: m(l),
                    high_milli: m(h),
                    n_control: c.len() as u64,
                    n_variant: v.len() as u64,
                });
            }
        }
        let sessions = |list: &[IssueId]| -> Vec<(u64, u64)> {
            self.agents
                .values()
                .filter(|a| a.issue.as_ref().is_some_and(|i| list.contains(i)))
                .filter_map(|a| a.used.map(|u| (u.requests, u.full_requests)))
                .collect()
        };
        let (sc, sv) = (sessions(&control), sessions(&variant));
        let cache =
            (!sc.is_empty() || !sv.is_empty()).then(|| cache_check(EffectSource::Live, &sc, &sv));
        (
            GateEffect {
                source: EffectSource::Live,
                main: e.judge.score.clone(),
                diffs,
            },
            cache,
        )
    }

    /// The gate events the end of experiment `e` adds, and its outcome as the gate judges
    /// it; none for an experiment no gate started. The flag says whether the experiment's
    /// own decision is recorded: not for a direct change, whose revert is the gate's.
    pub(crate) fn gate_end(
        &self,
        e: &Experiment,
        result: &mut ExperimentResult,
        scores: &[IssueScore],
        mut decision: u64,
    ) -> Option<(Vec<Event>, bool)> {
        let Origin::Gate(origin) = &e.origin else {
            return None;
        };
        let id: u64 = origin.strip_prefix("gate-")?.parse().ok()?;
        let g = self.gates.get(&GateId(id))?;
        if g.settled() {
            result.kept = false;
            result.why = format!("{} ended before its experiment: {}", g.name(), g.why);
            return Some((Vec::new(), false));
        }
        let now_ms = self.activity.as_of_ms().unwrap_or(0);
        let (effect, cache) = self.effect_of(e, scores);
        let mut after = g.clone();
        let restore = g.direct();
        after.effect = Some(if restore {
            turned(&effect)
        } else {
            effect.clone()
        });
        if let Some(c) = &cache {
            let c = if restore { turned_cache(c) } else { c.clone() };
            after.cost.breaks_cache = breaks_cache(&c);
            after.cost.cache = Some(c);
        }
        let thin = result.control.scored < LEAST_SCORED
            || result.variant.scored < LEAST_SCORED
            || result.interval.is_none();
        let j = if thin {
            not_measured(g, &result.why)
        } else {
            judge(&after)
        };
        let why = match &j {
            Judgement::Pending(w)
            | Judgement::Pass(w)
            | Judgement::Refuse(w)
            | Judgement::Keep(w)
            | Judgement::Revert(w) => w.clone(),
        };
        result.kept =
            matches!(j, Judgement::Pass(_)) || (matches!(j, Judgement::Keep(_)) && !restore);
        result.why = format!("{}: {why}", g.name());
        let mut events = vec![Event::GateMeasured {
            gate: g.id,
            effect,
            cache,
        }];
        if is_final(&j) {
            events.extend(self.gate_judged(&after, j, now_ms, &mut decision));
        }
        Some((events, !restore))
    }

    /// The gates whose corpus reviewer has not started, such as one whose start failed or
    /// was lost to a restart: each needs its reviewer, while the daemon is not held.
    pub(crate) fn missing_corpus_reviewers(&self) -> Vec<Effect> {
        if self.held {
            return Vec::new();
        }
        self.gates
            .values()
            .filter(|g| !g.settled())
            .filter_map(|g| match &g.review.state {
                ReviewState::Running { agent, .. } if !self.agents.contains_key(agent) => {
                    Some(Effect::ReviewCorpus { gate: g.id })
                }
                _ => None,
            })
            .collect()
    }

    /// The gate whose running corpus reviewer `agent` is.
    pub(crate) fn reviewing_gate(&self, agent: &AgentId) -> Option<GateId> {
        self.gates
            .values()
            .find(
                |g| matches!(&g.review.state, ReviewState::Running { agent: a, .. } if a == agent),
            )
            .map(|g| g.id)
    }

    /// The machine a gate's corpus reviewer runs on, and its group.
    pub fn reviewer_place(&self, gate: GateId) -> Option<(GroupId, MachineId)> {
        let g = self.gates.get(&gate)?;
        let ReviewState::Running { group, .. } = &g.review.state else {
            return None;
        };
        let scope = self.agent_scope(group, None);
        let machine = self
            .text_at(&scope, Some(Role::CorpusReviewer), "machine")
            .map_or_else(|| MachineId::new(LOCAL), MachineId::new);
        Some((group.clone(), machine))
    }

    /// The corpora gate `gate`'s reviewer reads, the most loaded project first: each
    /// project's latest manifest as (path, text key), each key kept under that project, the
    /// changed paths taken out and, in the gate's project, the changed texts put in.
    pub fn corpora(&self, gate: GateId) -> super::Corpora {
        self.gates
            .get(&gate)
            .map(|g| self.corpora_of(g).0)
            .unwrap_or_default()
    }

    /// [`World::corpora`] of `g`, and how many more projects loaded its pieces.
    fn corpora_of(&self, g: &Gate) -> (super::Corpora, usize) {
        let mut by: BTreeMap<ProjectId, u64> = BTreeMap::new();
        for c in &g.changes {
            for d in self
                .pieces
                .get(&c.piece)
                .map_or(&[][..], |p| p.loads.as_slice())
            {
                for (p, n) in &d.by_project {
                    *by.entry(p.clone()).or_default() += n;
                }
            }
        }
        by.entry(g.project.clone()).or_default();
        let mut order: Vec<(ProjectId, u64)> = by.into_iter().collect();
        order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let more = order.len().saturating_sub(CORPORA);
        let mut out = Vec::new();
        for (project, _) in order.into_iter().take(CORPORA) {
            let latest = self
                .steps
                .values()
                .filter(|s| s.issue.project == project && s.corpus.is_some())
                .max_by_key(|s| s.started_ms)
                .and_then(|s| s.corpus.clone());
            let mut files: Vec<(String, String)> = Vec::new();
            if let Some(c) = latest {
                for half in [&c.config, &c.work] {
                    for f in half.iter().flat_map(|h| h.files.iter()) {
                        files.push((f.path.clone(), f.key()));
                    }
                }
            }
            for c in &g.changes {
                if let Some(b) = &c.before {
                    files.retain(|(p, k)| !(*p == c.piece.path && *k == b.key));
                }
                if let Some(a) = c.after.as_ref().filter(|_| project == g.project) {
                    files.push((c.piece.path.clone(), a.key.clone()));
                }
            }
            files.sort();
            files.dedup();
            out.push((project, files));
        }
        (out, more)
    }

    /// What starting a gate's corpus reviewer takes: the id its check recorded, the
    /// machine and readers' folder it runs in and its brief. None when the gate runs no
    /// reviewer.
    pub fn launch_corpus_reviewer(&self, gate: GateId) -> Option<Launch> {
        let g = self.gates.get(&gate)?;
        let ReviewState::Running { agent, group, .. } = &g.review.state else {
            return None;
        };
        let grp = self.groups.get(group)?;
        let (_, machine) = self.reviewer_place(gate)?;
        let scope = self.agent_scope(group, None);
        let chosen = self.chosen(group, Role::CorpusReviewer, None);
        let account = self.start_account(&scope, Role::CorpusReviewer, &chosen, &machine);
        let (corpora, more) = self.corpora_of(g);
        Some(Launch {
            agent: agent.clone(),
            group: group.clone(),
            machine: machine.clone(),
            folder: None,
            resume: None,
            account,
            variant: None,
            variant_folder: None,
            spans: Vec::new(),
            brief: crate::launch::Brief {
                runtime: chosen.runtime,
                model: chosen.model,
                effort: chosen.effort,
                permission: self
                    .text_at(&scope, Some(Role::CorpusReviewer), "permission")
                    .unwrap_or_default(),
                compact_at: self.count_at(&scope, Some(Role::CorpusReviewer), "compact_at"),
                subagent_model: self.text_at(&scope, Some(Role::CorpusReviewer), "subagent_model"),
                ..crate::brief::corpus_review(
                    &crate::brief::CorpusReview {
                        gate: g,
                        corpora,
                        more,
                        budget: self.gate_budget(&g.project),
                    },
                    crate::brief::Workplace {
                        folder: self.readers_folder(&g.project),
                        shared: false,
                        reads: self.readers_folder_on(&g.project, &machine),
                        held: Vec::new(),
                        notes: self.brief_notes(&self.group_repos(grp), Role::CorpusReviewer),
                        issue_notes: Vec::new(),
                        passages: Default::default(),
                    },
                    &self.kept_rules(),
                )
            },
        })
    }

    /// Notes a start of rule `rule`'s trial on its gate: the gate is live, its experiment
    /// the trial.
    pub(crate) fn gate_trial_started(&mut self, rule: RuleId) {
        if let Some(g) = self
            .gates
            .values_mut()
            .find(|g| g.trial() == Some(rule) && !g.settled())
        {
            g.state = GateState::Live;
            g.experiment = Some(ExperimentRef::Rule(rule));
        }
    }

    /// Notes a start of experiment `e` on the gate that started it.
    pub(crate) fn gate_experiment_started(&mut self, e: &Experiment) {
        let Origin::Gate(origin) = &e.origin else {
            return;
        };
        let Some(id) = origin
            .strip_prefix("gate-")
            .and_then(|n| n.parse::<u64>().ok())
        else {
            return;
        };
        if let Some(g) = self.gates.get_mut(&GateId(id))
            && !g.settled()
        {
            g.state = GateState::Live;
            g.experiment = Some(ExperimentRef::Split(e.id));
        }
    }

    /// Notes decision `d` on its gate.
    pub(crate) fn gate_decided(&mut self, d: &Decision) {
        if let DecisionKind::Gate { gate } = d.kind
            && let Some(g) = self.gates.get_mut(&gate)
        {
            g.decision = Some(d.id);
        }
    }

    /// The gate a person's overturn of decision `d` flips: a gate's revert, or the
    /// experiment or trial a gate started.
    pub fn gate_of_decision(&self, d: &Decision) -> Option<GateId> {
        match d.kind {
            DecisionKind::Gate { gate } => Some(gate),
            DecisionKind::Experiment {
                experiment: ExperimentRef::Split(id),
            } => {
                let e = self.experiments.get(&id)?;
                let Origin::Gate(origin) = &e.origin else {
                    return None;
                };
                origin
                    .strip_prefix("gate-")
                    .and_then(|n| n.parse().ok())
                    .map(GateId)
                    .filter(|g| self.gates.contains_key(g))
            }
            DecisionKind::Experiment {
                experiment: ExperimentRef::Rule(rule),
            } => self
                .gates
                .values()
                .find(|g| g.trial() == Some(rule))
                .map(|g| g.id),
            _ => None,
        }
    }

    /// Sets rule `id`'s state, when the world holds it.
    fn set_rule(&mut self, id: Option<RuleId>, state: RuleState) {
        if let Some(r) = id.and_then(|id| self.rules.get_mut(&id)) {
            r.state = state;
        }
    }

    /// Applies a gate's event to the pieces and gates, adding the effects it asks for.
    pub(crate) fn apply_gate(&mut self, event: &Event, out: &mut Vec<Effect>) {
        match event {
            Event::GateOpened { gate } => {
                if self.gates.contains_key(&gate.id) {
                    return;
                }
                if let Proposer::Person { start: Some(_), .. } = &gate.proposer {
                    for c in &gate.changes {
                        if let Some(p) = self.pieces.get_mut(&c.piece) {
                            let (b, a) = (
                                c.before.as_ref().map_or("", |t| t.hash.as_str()),
                                c.after.as_ref().map_or("", |t| t.hash.as_str()),
                            );
                            if let Some(n) =
                                p.pending.iter().position(|x| x.before == b && x.after == a)
                            {
                                p.pending.remove(n);
                            }
                        }
                    }
                }
                let texts: Vec<(String, String)> = gate
                    .texts
                    .iter()
                    .filter(|(k, _)| self.text_mark(&gate.project, k).is_none())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !texts.is_empty() {
                    out.push(Effect::KeepTexts {
                        project: gate.project.clone(),
                        texts: crate::corpus::Texts(texts),
                    });
                }
                self.gates.insert(gate.id, (**gate).clone());
            }
            Event::CorpusReviewStarted {
                gate,
                agent,
                group,
                tries,
                at_ms,
            } => {
                if let Some(g) = self.gates.get_mut(gate)
                    && !g.settled()
                {
                    g.review.state = ReviewState::Running {
                        agent: agent.clone(),
                        group: group.clone(),
                        tries: *tries,
                        since_ms: *at_ms,
                    };
                    out.push(Effect::ReviewCorpus { gate: *gate });
                }
            }
            Event::CorpusReviewWaits { gate, setting } => {
                if let Some(g) = self.gates.get_mut(gate)
                    && matches!(g.review.state, ReviewState::Queued { .. })
                {
                    let setting = setting.clone();
                    g.review.state = if g.proposer.is_agents() && !g.landed {
                        ReviewState::Waiting { setting }
                    } else {
                        ReviewState::Skipped { setting }
                    };
                }
            }
            Event::CorpusReported {
                gate,
                agent,
                conflicts,
                near,
            } => {
                if self
                    .gates
                    .get(gate)
                    .is_some_and(|g| matches!(g.review.state, ReviewState::Running { .. }))
                {
                    out.extend(self.stop_agent(agent));
                }
                if let Some(g) = self.gates.get_mut(gate)
                    && matches!(g.review.state, ReviewState::Running { .. })
                {
                    g.review.state = ReviewState::Done {
                        conflicts: conflicts.clone(),
                        near: near.clone(),
                    };
                }
            }
            Event::CorpusReviewEnded { gate, tries } => {
                if let Some(g) = self.gates.get_mut(gate)
                    && matches!(g.review.state, ReviewState::Running { .. })
                {
                    g.review.state = if *tries < REVIEW_TRIES {
                        ReviewState::Queued { tries: *tries }
                    } else {
                        ReviewState::NotReviewed {
                            why: "the corpus reviewer ended twice without a report".into(),
                        }
                    };
                }
            }
            Event::CorpusReviewStopped { gate, spent_cents } => {
                let budget = self
                    .gates
                    .get(gate)
                    .map_or(0, |g| self.gate_budget(&g.project));
                if let Some(g) = self.gates.get_mut(gate)
                    && let ReviewState::Running { agent, .. } = &g.review.state
                {
                    out.push(Effect::StopAgent {
                        agent: agent.clone(),
                    });
                    g.review.state = ReviewState::NotReviewed {
                        why: format!(
                            "stopped at gate_budget {budget} cents, having spent {spent_cents}"
                        ),
                    };
                }
            }
            Event::ConflictResolved { gate, resolution } => {
                if let Some(g) = self.gates.get_mut(gate)
                    && !g
                        .review
                        .resolutions
                        .iter()
                        .any(|r| r.conflict == resolution.conflict)
                {
                    g.review.resolutions.push(resolution.clone());
                }
            }
            Event::GateResumed { gate, .. } => {
                if let Some(g) = self.gates.get_mut(gate)
                    && g.state == GateState::Refused
                {
                    g.state = GateState::Checking;
                    g.why.clear();
                }
            }
            Event::GateReplayStarted {
                gate,
                stage,
                run_ms,
                tries,
            } => {
                let budget = self
                    .gates
                    .get(gate)
                    .map_or(0, |g| self.gate_replay_budget(&g.project));
                let change = self.gate_variant(*gate);
                if let Some(g) = self.gates.get_mut(gate)
                    && !g.settled()
                {
                    g.replay.state = ReplayState::Running {
                        run_ms: *run_ms,
                        tries: *tries,
                    };
                    g.replay.stage = Some(stage.clone());
                    g.state = GateState::Replaying;
                    if let Some(v) = change {
                        out.push(Effect::Replay {
                            owner: ReplayFor::Gate(*gate),
                            project: g.project.clone(),
                            role: role_of_stage(stage),
                            stage: stage.clone(),
                            set: crate::cases::Side::Working,
                            change: crate::offering::ReplayChange::Corpus(v),
                            cases: Vec::new(),
                            budget_cents: budget,
                            run_ms: *run_ms,
                        });
                    }
                }
            }
            Event::GateReplayed {
                gate,
                effect,
                cache,
            } => {
                if let Some(g) = self.gates.get_mut(gate) {
                    let restore = g.direct();
                    let effect = if restore {
                        turned(effect)
                    } else {
                        effect.clone()
                    };
                    let cache = cache
                        .as_ref()
                        .map(|c| if restore { turned_cache(c) } else { c.clone() });
                    if g.offering.is_none() {
                        g.replay.state = ReplayState::Done;
                    }
                    g.replay.effect = Some(effect.clone());
                    g.replay.cache.clone_from(&cache);
                    g.effect = Some(effect);
                    if let Some(c) = cache {
                        g.cost.breaks_cache = breaks_cache(&c);
                        g.cost.cache = Some(c);
                    }
                }
            }
            Event::GateReplayLost { gate, why } => {
                if let Some(g) = self.gates.get_mut(gate) {
                    let tries = match g.replay.state {
                        ReplayState::Running { tries, .. } => tries,
                        ReplayState::Lost { tries, .. } => tries,
                        _ => 0,
                    };
                    g.replay.state = ReplayState::Lost {
                        why: why.clone(),
                        tries,
                    };
                }
            }
            Event::GateMeasured {
                gate,
                effect,
                cache,
            } => {
                if let Some(g) = self.gates.get_mut(gate) {
                    let restore = g.direct();
                    g.effect = Some(if restore {
                        turned(effect)
                    } else {
                        effect.clone()
                    });
                    if let Some(c) = cache {
                        let c = if restore { turned_cache(c) } else { c.clone() };
                        g.cost.breaks_cache = breaks_cache(&c);
                        g.cost.cache = Some(c);
                    }
                }
            }
            Event::GateJudged {
                gate, judgement, ..
            } => self.apply_judged(*gate, judgement, out),
            Event::GateSuperseded { gate, why, .. } => {
                self.stop_reviewer(*gate, out);
                if let Some(g) = self.gates.get_mut(gate)
                    && !g.settled()
                {
                    g.state = GateState::Superseded;
                    g.why.clone_from(why);
                }
            }
            Event::GateOverturned { gate, reason, .. } => self.apply_overturned(*gate, reason, out),
            Event::FilesProposed { gate, write, pull } => {
                if let Some(w) = self
                    .gates
                    .get_mut(gate)
                    .and_then(|g| g.writes.get_mut(*write))
                {
                    w.pull.clone_from(pull);
                    w.carried = true;
                }
            }
            Event::GateWriteApplied { gate, write, .. } => {
                if let Some(w) = self
                    .gates
                    .get_mut(gate)
                    .and_then(|g| g.writes.get_mut(*write))
                {
                    w.applied = true;
                }
            }
            _ => {}
        }
    }

    /// Stops the corpus reviewer of a gate that ends while it runs, whose check then ends
    /// with no report.
    fn stop_reviewer(&mut self, gate: GateId, out: &mut Vec<Effect>) {
        let Some(ReviewState::Running { agent, .. }) =
            self.gates.get(&gate).map(|g| g.review.state.clone())
        else {
            return;
        };
        out.extend(self.stop_agent(&agent));
        if let Some(g) = self.gates.get_mut(&gate) {
            g.review.state = ReviewState::NotReviewed {
                why: "the gate ended before its corpus reviewer reported".into(),
            };
        }
    }

    /// Applies a gate's judgement: its state, and on an end its write and the effect that
    /// carries it, or its rule's state.
    fn apply_judged(&mut self, gate: GateId, judgement: &Judgement, out: &mut Vec<Effect>) {
        if is_final(judgement) {
            self.stop_reviewer(gate, out);
        }
        if let Judgement::Revert(why) = judgement
            && let Some(g) = self.gates.get(&gate).filter(|g| !g.settled())
            && g.changes
                .iter()
                .any(|c| matches!(c.piece.scope, PieceScope::Config(..)))
            && let Some(issue) = self.gate_issue(g)
        {
            out.push(Effect::Log {
                event: Box::new(Event::NoteWritten {
                    note: self.revert_note(g, &issue, why),
                }),
            });
        }
        let Some(g) = self.gates.get_mut(&gate) else {
            return;
        };
        if g.settled() {
            return;
        }
        let rule = g.changes.iter().find_map(|c| rule_of(&c.piece));
        let work = g
            .changes
            .iter()
            .any(|c| matches!(c.piece.scope, PieceScope::Work(_)));
        let files = g
            .changes
            .iter()
            .any(|c| matches!(c.piece.scope, PieceScope::Work(_) | PieceScope::Config(..)));
        let keeps_rule = g.changes.iter().any(|c| c.after.is_some());
        let trial = g.trial().is_some();
        let mut rule_state = None;
        match judgement {
            Judgement::Pending(why) => {
                g.why.clone_from(why);
                return;
            }
            Judgement::Pass(why) => {
                g.state = GateState::Passed;
                g.why.clone_from(why);
                if g.offering.is_none() && !trial && files && !g.landed {
                    let write = g.write(WriteText::After, false);
                    if work {
                        out.push(Effect::ProposeFiles { gate, write });
                    }
                }
            }
            Judgement::Refuse(why) => {
                g.state = GateState::Refused;
                g.why.clone_from(why);
                if trial {
                    rule_state = Some(RuleState::Reverted);
                }
            }
            Judgement::Keep(why) => {
                g.state = GateState::Kept;
                g.why.clone_from(why);
            }
            Judgement::Revert(why) => {
                g.state = GateState::Reverted;
                g.why.clone_from(why);
                if files {
                    let write = g.write(WriteText::Before, false);
                    if work {
                        out.push(Effect::ProposeFiles { gate, write });
                    }
                }
                if rule.is_some() {
                    rule_state = Some(if keeps_rule {
                        RuleState::Reverted
                    } else {
                        RuleState::Kept
                    });
                }
            }
        }
        if let Some(state) = rule_state {
            let current = rule.and_then(|r| self.rules.get(&r)).map(|r| r.state);
            if !(trial && current == Some(RuleState::Reverted)) {
                self.set_rule(rule, state);
            }
        }
    }

    /// Applies a person's overturn of a gate's outcome: a reverted change is kept, a passed
    /// proposal is withdrawn, a refused one passes, each with the write that carries it.
    fn apply_overturned(&mut self, gate: GateId, reason: &str, out: &mut Vec<Effect>) {
        let Some(g) = self.gates.get_mut(&gate) else {
            return;
        };
        let rule = g.changes.iter().find_map(|c| rule_of(&c.piece));
        let work = g
            .changes
            .iter()
            .any(|c| matches!(c.piece.scope, PieceScope::Work(_)));
        let config = g
            .changes
            .iter()
            .any(|c| matches!(c.piece.scope, PieceScope::Config(..)));
        let trial = g.trial().is_some();
        let keeps_rule = g.changes.iter().any(|c| c.after.is_some());
        g.why = format!("overturned by a person: {reason}");
        let mut rule_state = None;
        match g.state {
            GateState::Reverted => {
                g.state = GateState::Kept;
                if work || config {
                    let write = g.write(WriteText::After, true);
                    if work {
                        out.push(Effect::Withdraw { gate, write });
                    }
                }
                if rule.is_some() {
                    rule_state = Some(if keeps_rule {
                        RuleState::Kept
                    } else {
                        RuleState::Reverted
                    });
                }
            }
            GateState::Passed => {
                g.state = GateState::Refused;
                if !trial && (work || config) && g.offering.is_none() {
                    let write = g.write(WriteText::Before, true);
                    if work {
                        out.push(Effect::Withdraw { gate, write });
                    }
                }
            }
            GateState::Refused => {
                g.state = GateState::Passed;
                if !trial && (work || config) && g.offering.is_none() {
                    let write = g.write(WriteText::After, false);
                    if work {
                        out.push(Effect::ProposeFiles { gate, write });
                    }
                }
            }
            _ => {}
        }
        if !trial && let Some(state) = rule_state {
            self.set_rule(rule, state);
        }
    }

    /// The event that opens offering `o`'s gate, which checks its pieces for conflicts.
    pub(crate) fn offering_gate_open(
        &self,
        o: &crate::offering::Offering,
        id: GateId,
        now_ms: u64,
    ) -> Option<Event> {
        let crate::offering::Change::Pieces { pieces } = &o.change else {
            return None;
        };
        let mut changes = Vec::new();
        let mut texts = BTreeMap::new();
        for p in pieces {
            let key = match p.place {
                Place::Work => PieceKey {
                    scope: PieceScope::Work(o.project.clone()),
                    path: p.path.clone(),
                },
                Place::Config => self
                    .pieces
                    .keys()
                    .filter(|k| matches!(k.scope, PieceScope::Config(..)) && k.path == p.path)
                    .max_by_key(|k| self.loads_of(k))
                    .cloned()
                    .unwrap_or_else(|| PieceKey {
                        scope: PieceScope::Config(MachineId::new(LOCAL), String::new()),
                        path: p.path.clone(),
                    }),
                Place::Brief => PieceKey {
                    scope: PieceScope::Work(o.project.clone()),
                    path: format!("brief:{}", p.path),
                },
            };
            let before = self
                .pieces
                .get(&key)
                .and_then(|x| x.current.as_deref())
                .and_then(hash_ref);
            let after = match (&p.action, &p.text) {
                (Do::Withhold, _) | (_, None) => None,
                (_, Some(t)) => {
                    let r = text_ref(t);
                    texts.insert(r.key.clone(), t.clone());
                    Some(r)
                }
            };
            changes.push(GateChange {
                piece: key,
                before,
                after,
            });
        }
        Some(Event::GateOpened {
            gate: Box::new(self.new_gate(Opening {
                id,
                project: o.project.clone(),
                changes,
                proposer: Proposer::Analyst(o.analyst.clone()),
                reason: o.pattern.clone(),
                texts,
                offering: Some(o.id),
                now_ms,
            })),
        })
    }
}

/// The conflicts a gate's report holds, for the pages.
pub(crate) fn conflicts_of(g: &Gate) -> (&[Conflict], &[NearDuplicate]) {
    match &g.review.state {
        ReviewState::Done { conflicts, near } => (conflicts, near),
        _ => (&[], &[]),
    }
}
