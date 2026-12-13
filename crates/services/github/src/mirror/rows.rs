//! Compact local listings and their own view of writes that have yet to appear.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, PoisonError};

use ::mirror::{After, Failure, MilestoneRow, OpenRows};
use serde_json::{Value, json};

use super::{Made, reconcile, shape};

#[derive(Default)]
pub(crate) struct Rows(Mutex<HashMap<String, Listing>>);

#[derive(Default)]
struct Listing {
    issues: Option<Vec<Value>>,
    milestones: Option<Vec<MilestoneRow>>,
    made: Vec<(u64, Made)>,
    marks: HashMap<u64, u64>,
    generation: u64,
}

#[cfg(feature = "tracker")]
impl crate::Listings for Rows {
    fn issues(&self, repo: &str, items: &[Value]) {
        let issues = items.iter().filter_map(shape::open_issue).collect();
        self.change(repo, |list| {
            list.issues = Some(issues);
            let _ = list.visible(super::now_ms(), true);
        });
    }

    fn milestones(&self, repo: &str, items: &[Value]) {
        let milestones: Vec<_> = items.iter().filter_map(shape::open_milestone).collect();
        self.change(repo, |list| {
            if let Some(old) = &list.milestones {
                let by_number: HashMap<_, _> = old.iter().map(|m| (m.number, m)).collect();
                if old.len() == milestones.len()
                    && milestones
                        .iter()
                        .all(|m| by_number.get(&m.number) == Some(&m))
                {
                    return;
                }
            }
            list.generation += 1;
            list.milestones = Some(milestones);
        });
    }
}

impl Rows {
    #[cfg(feature = "tracker")]
    fn change(&self, repo: &str, update: impl FnOnce(&mut Listing)) {
        let mut repos = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        update(repos.entry(repo.to_lowercase()).or_default());
    }

    #[cfg(feature = "tracker")]
    pub(super) fn remember(&self, repo: &str, now: u64, made: &Made) {
        let effect = match made {
            Made::Issue(issue) => Made::Issue(shape::created_issue(issue)),
            Made::Labels { .. } | Made::Milestone { .. } => made.clone(),
            _ => return,
        };
        self.change(repo, |list| super::record_made(&mut list.made, now, effect));
    }

    pub(super) fn generation(&self, repo: &str) -> Option<u64> {
        let repos = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let list = repos.get(&repo.to_lowercase())?;
        list.issues.as_ref()?;
        list.milestones.as_ref()?;
        Some(list.generation)
    }

    pub(super) fn open(&self, repo: &str, now: u64) -> Result<OpenRows, Failure> {
        let unavailable = |what| {
            Failure::new(
                After::Refused,
                format!("no complete open {what} listing for {repo}"),
                None,
            )
        };
        let mut repos = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(list) = repos.get_mut(&repo.to_lowercase()) else {
            return Err(unavailable("issue or milestone"));
        };
        let issues = list
            .visible(now, false)
            .ok_or_else(|| unavailable("issue"))?
            .iter()
            .filter_map(shape::row)
            .collect();
        let milestones = list
            .milestones
            .clone()
            .ok_or_else(|| unavailable("milestone"))?;
        Ok(OpenRows {
            generation: list.generation,
            issues,
            milestones,
        })
    }

    /// Looks up one open issue from the latest compact tracker sync (with local write reconciliation),
    /// returning its raw shaped JSON record (retaining label ids for overlay reconciliation).
    pub(super) fn open_issue_value(&self, repo: &str, number: u64, now: u64) -> Option<Value> {
        let mut repos = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let list = repos.get_mut(&repo.to_lowercase())?;
        let visible = list.visible(now, false)?;
        visible
            .iter()
            .find(|i| i["number"].as_u64() == Some(number))
            .cloned()
    }
}

impl Listing {
    fn visible(&mut self, now: u64, synced: bool) -> Option<Cow<'_, [Value]>> {
        let issues = self.issues.as_ref()?;
        let rows: Cow<'_, [Value]> = if self.made.is_empty() {
            if !synced {
                return Some(Cow::Borrowed(issues));
            }
            Cow::Borrowed(issues)
        } else {
            let mut state = json!({"issues":issues});
            let (mut created, mut edits): (Vec<_>, Vec<_>) = std::mem::take(&mut self.made)
                .into_iter()
                .partition(|(_, made)| matches!(made, Made::Issue(_)));
            reconcile(&mut state, &mut created, now);
            reconcile(&mut state, &mut edits, now);
            created.extend(edits);
            created.sort_by_key(|(time, _)| *time);
            self.made = created;
            Cow::Owned(std::mem::take(state["issues"].as_array_mut()?))
        };
        let marks: HashMap<_, _> = rows
            .iter()
            .filter_map(|i| Some((i["number"].as_u64()?, mark(i))))
            .collect();
        if marks != self.marks {
            self.generation += 1;
            self.marks = marks;
        }
        Some(rows)
    }
}

fn mark(item: &impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    item.hash(&mut hash);
    hash.finish()
}
