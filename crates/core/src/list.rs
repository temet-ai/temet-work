//! Open tracker rows, local stages and authorized edits for one project.

use temet_work_world::list::Palette;
pub use temet_work_world::list::{Inputs, Issue, Milestone, RowId, Snapshot};

pub use temet_work_model::list::{
    IssueRow, Listing, MilestoneRow, OpenRows, Reconciliation, RowLabel, Source,
};

mod watch;
use crate::ids::ProjectId;
use crate::version::MirrorObject;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub use watch::Frame;
pub(crate) use watch::Watches;

/// The same fields returned by the one-shot listing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Row {
    Issue(Issue),
    Milestone(Milestone),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub project: ProjectId,
    pub id: RowId,
    pub row: Row,
}

/// Pairs a temporary creation with its own client id even when other edits also mark it.
pub fn followed(
    inputs: Inputs,
    project: &ProjectId,
    rows: OpenRows,
    history: &mut Reconciliation,
    repo: &str,
    revisions: &BTreeMap<MirrorObject, u64>,
) -> Result<crate::follow::Snapshot, String> {
    use crate::follow::{Item, Snapshot};
    let temporary: Vec<_> = inputs
        .creations
        .iter()
        .filter(|c| c.number.is_none())
        .map(|c| c.id.clone())
        .collect();
    let mut ids = temporary.into_iter();
    let listing = inputs.project(rows, history, repo, revisions)?;
    let mut held = Snapshot::default();
    let mut put = |id, row| {
        let item = Item::List(Box::new(Entry {
            project: project.clone(),
            id,
            row,
        }));
        held.items.insert(item.key(), item);
    };
    for m in listing.milestones {
        put(RowId::Milestone(m.number), Row::Milestone(m));
    }
    for i in listing.issues {
        let id = match i.number {
            Some(n) => RowId::Issue(n),
            None => RowId::Creating(ids.next().ok_or("a creation has no client id")?),
        };
        put(id, Row::Issue(i));
    }
    Ok(held)
}
