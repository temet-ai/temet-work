//! Per-issue session, review and worktree measurements.

use crate::ids::{AgentId, FolderId, IssueId, MachineId};
use crate::model::{AgentState, FolderKind, SessionRequests, Stage, Step};
use crate::{Stream, World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The prepared worktree a machine was asked to measure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub folder: FolderId,
    pub machine: MachineId,
    pub issue: IssueId,
    pub path: String,
    daemon: Option<String>,
    commit: Option<String>,
}

/// A worktree's allocated space when readable, and the time it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeSample {
    pub tree: Worktree,
    pub bytes: Option<u64>,
    pub at_ms: u64,
}

impl World {
    /// The worktree still held and prepared for its issue under this daemon's claim.
    pub fn held_tree(&self, id: &FolderId) -> Option<Worktree> {
        let f = self.folders.get(id)?;
        let issue = f.holder.as_ref()?;
        let i = self.issues.get(issue)?;
        let path = f.work.as_deref()?;
        if !matches!(f.kind, FolderKind::Worktree { .. })
            || f.prepared.as_ref() != Some(issue)
            || f.removing.is_some()
            || i.stage == Stage::Done
            || path.is_empty()
            || path == f.path
            || !(i.folder.as_ref() == Some(id) || i.other_folders.contains(id))
            || !self.holds_claim(&Stream::Issue(issue.clone()))
        {
            return None;
        }
        Some(Worktree {
            folder: id.clone(),
            machine: f.machine.clone(),
            issue: issue.clone(),
            path: path.into(),
            daemon: self.claims.as_ref().map(|c| c.daemon.clone()),
            commit: f.prepared_commit.clone(),
        })
    }
}

/// The limits that report a problem without changing a stage's behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    pub requests: u64,
    pub rounds: u64,
    pub gb: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            requests: 200,
            rounds: 3,
            gb: 50,
        }
    }
}

/// One live session's counts or the observation kept when its step ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub agent: AgentId,
    pub step: Option<u32>,
    pub stage: String,
    pub live: bool,
    pub requests: SessionRequests,
}

/// Space allocated to an issue's worktree, when the machine could read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub machine: MachineId,
    pub folder: FolderId,
    pub bytes: Option<u64>,
    pub at_ms: u64,
}

/// The issue's observed session counts, completed review rounds and worktree sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkHealth {
    pub sessions: Vec<Session>,
    pub rounds: BTreeMap<String, u64>,
    pub trees: Vec<Size>,
}

/// Prefix of the problems derived from per-issue readings.
pub const KEY: &str = "health: work ";

impl Session {
    fn label(&self) -> String {
        match self.step {
            Some(step) => format!("step {step} {} ({})", self.stage, self.agent),
            None => format!("{} ({})", self.stage, self.agent),
        }
    }
}

impl WorkHealth {
    /// Lines printed for this issue, including readings within the limits.
    pub fn lines(&self, id: &str, now_ms: u64) -> Vec<String> {
        let age = |at_ms| match now_ms.saturating_sub(at_ms) / 60_000 {
            0 => "less than a minute ago".to_owned(),
            1 => "one minute ago".to_owned(),
            n => format!("{n} minutes ago"),
        };
        let mut lines = Vec::new();
        for session in &self.sessions {
            let r = session.requests;
            let hour = r
                .hour
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unknown".into());
            let state = if session.live {
                "read"
            } else {
                "final reading"
            };
            let noun = if r.total == 1 { "request" } else { "requests" };
            lines.push(format!(
                "{id} {} {} {noun}, {hour} in the last hour ({state} {})",
                session.label(),
                r.total,
                age(r.at_ms)
            ));
        }
        for (name, rounds) in &self.rounds {
            let noun = if *rounds == 1 { "round" } else { "rounds" };
            lines.push(format!("{id} {name} {rounds} review {noun}"));
        }
        for tree in &self.trees {
            let size = tree
                .bytes
                .map(|n| format!("{n} bytes"))
                .unwrap_or_else(|| "unavailable".into());
            lines.push(format!(
                "{id} worktree {} on {} {size} (read {})",
                tree.folder,
                tree.machine,
                age(tree.at_ms)
            ));
        }
        lines
    }
}

impl World {
    /// The latest readings for open issues, from the loaded world alone.
    pub fn work_health(&self) -> BTreeMap<IssueId, WorkHealth> {
        let mut out = BTreeMap::<IssueId, WorkHealth>::new();
        let mut steps = BTreeMap::new();
        for s in self.steps.values() {
            if let Some(id) = s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) {
                steps.insert(id, s);
            }
        }
        for a in self.agents.values().filter(|a| a.discussion.is_none()) {
            let Some(issue) = a
                .issue
                .as_ref()
                .and_then(|id| self.issues.get(id))
                .filter(|i| i.stage != Stage::Done)
            else {
                continue;
            };
            let live = a.works_on(&issue.id);
            let requests = if live {
                self.readings.get(&a.id).and_then(|r| r.requests)
            } else if a.state == AgentState::Ended {
                a.used.and_then(|u| u.requests)
            } else {
                None
            };
            let Some(requests) = requests else { continue };
            let step = steps.get(&a.id).filter(|s| s.issue == issue.id);
            out.entry(issue.id.clone())
                .or_default()
                .sessions
                .push(Session {
                    agent: a.id.clone(),
                    step: step.map(|s| s.step),
                    stage: step
                        .map(|s| s.stage.clone())
                        .unwrap_or_else(|| a.role.name().to_string()),
                    live,
                    requests,
                });
        }
        for sample in self.tree_sizes.values() {
            let tree = &sample.tree;
            if self.held_tree(&tree.folder).as_ref() != Some(tree) {
                continue;
            }
            out.entry(tree.issue.clone()).or_default().trees.push(Size {
                machine: tree.machine.clone(),
                folder: tree.folder.clone(),
                bytes: sample.bytes,
                at_ms: sample.at_ms,
            });
        }
        for (id, rounds) in crate::scores::client_rounds(self) {
            out.entry(id).or_default().rounds = rounds;
        }
        let mut stages = BTreeMap::new();
        for i in self.issues.values().filter(|i| i.stage != Stage::Done) {
            if i.reviews.is_empty() && !out.contains_key(&i.id) {
                continue;
            }
            let stage = stages.entry(&i.id.project).or_insert_with(|| {
                self.project_flow(&i.id.project)
                    .stage_of(Step::Review)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "review".into())
            });
            *out.entry(i.id.clone())
                .or_default()
                .rounds
                .entry(stage.clone())
                .or_default() += i.rounds();
        }
        out
    }

    /// Problems for the work this daemon coordinates, including invalid limits.
    pub fn work_problems(&self, now_ms: u64) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut limits = BTreeMap::new();
        for p in self.projects.keys() {
            let (budget, invalid) = self.work_limits(p);
            if self.decides(&Stream::Project(p.clone())) {
                for key in invalid {
                    out.insert(format!("{KEY}{p} {key}"),format!("{p} needs a non-negative integer for [project].{key}. Using the default."));
                }
            }
            limits.insert(p, budget);
        }
        for (id, item) in self.work_health() {
            if !self.holds_claim(&Stream::Issue(id.clone())) {
                continue;
            }
            let limit = limits.get(&id.project).copied().unwrap_or_default();
            let stale = |at: u64| {
                let age = now_ms.saturating_sub(at);
                if age > crate::disk::STALE_MS {
                    format!(" (last read {} minutes ago)", age / 60_000)
                } else {
                    String::new()
                }
            };
            for s in item.sessions.into_iter().filter(|s| s.live) {
                if let Some(n) = s.requests.hour
                    && n > limit.requests
                {
                    out.insert(
                        format!("{KEY}{id} session {}", s.agent),
                        format!(
                            "{id} {} made {n} requests in the last hour, limit {}{}",
                            s.label(),
                            limit.requests,
                            stale(s.requests.at_ms)
                        ),
                    );
                }
            }
            for (stage, n) in item.rounds {
                if n > limit.rounds {
                    out.insert(
                        format!("{KEY}{id} reviews {stage}"),
                        format!("{id} {stage} has {n} review rounds, limit {}", limit.rounds),
                    );
                }
            }
            for t in item.trees {
                let key = format!("{KEY}{id} worktree {} {}", t.machine, t.folder);
                let name = format!("{id} worktree {} on {}", t.folder, t.machine);
                let age = stale(t.at_ms);
                match t.bytes {
                    Some(n) if n > limit.gb.saturating_mul(1_000_000_000) => {
                        out.insert(
                            key,
                            format!("{name} uses {n} bytes, limit {} GB{age}", limit.gb),
                        );
                    }
                    None => {
                        out.insert(key, format!("{name} size unavailable{age}"));
                    }
                    _ => {}
                }
            }
        }
        out
    }
}
