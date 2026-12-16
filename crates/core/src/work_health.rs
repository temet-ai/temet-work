//! Per-issue session, review and worktree measurements.

pub(crate) use temet_work_model::work_health::Limits;
pub use temet_work_model::work_health::{KEY, Session, Size, TreeSample, WorkHealth, Worktree};

use crate::ids::{FolderId, IssueId};
use crate::model::{AgentState, FolderKind, Stage, Step};
use crate::{Stream, World};
use std::collections::BTreeMap;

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
