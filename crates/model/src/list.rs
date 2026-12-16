//! Open tracker rows, local stages and authorized edits for one project.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A label on an issue in a compact listing.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RowLabel {
    pub name: String,
    pub color: String,
}

/// An issue in a compact listing. The mark identifies the source record for guarded edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IssueRow {
    pub number: u64,
    pub title: String,
    pub milestone: Option<u64>,
    pub labels: Vec<RowLabel>,
    pub state: String,
    pub updated_at: Option<String>,
    pub closed_at: Option<String>,
    pub mark: String,
}

/// An open milestone and the counts reported for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MilestoneRow {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub due_on: Option<String>,
    pub open: u64,
    pub closed: u64,
    pub updated_at: Option<String>,
    pub mark: String,
}

/// The latest complete listings. The generation belongs to this repository in this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRows {
    pub generation: u64,
    pub issues: Vec<IssueRow>,
    pub milestones: Vec<MilestoneRow>,
}

/// A compact local observation. A generation check omits the payload.
pub struct Source {
    pub repository: String,
    pub default_service: bool,
    pub generation: u64,
    pub recent_ms: u64,
    pub rows: Option<OpenRows>,
    pub history: Option<std::sync::Arc<std::sync::Mutex<Listing>>>,
}

#[derive(Default)]
pub struct Listing {
    pub sequence: u64,
    pub history: Reconciliation,
}

impl Source {
    pub fn accepts(&self, repo: &str) -> bool {
        (self.default_service || repo.contains(':'))
            && crate::version::same_repository(repo, &self.repository)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Creation,
    Title,
    Updated,
    Labels,
    Milestone,
    Due,
    Name,
    Color,
    Deleted,
}

/// Confirmations already visible in the compact source, per repository.
#[derive(Clone, Default)]
pub struct Reconciliation {
    pub generation: u64,
    pub retired: BTreeSet<(String, Field)>,
}
