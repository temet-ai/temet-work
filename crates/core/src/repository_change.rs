//! Project changes, the observations behind them and a cursor over committed changes.

use temet_work_model::repository_change::change;
pub use temet_work_model::repository_change::{
    CODE, COMMITS, Change, Check, Delivery, Detail, Feed, ISSUES, IssueNotice, Kind, Listed,
    Offers, PAGE, PULLS, Page, Part, Push, Sample, Source, Stamp, Ticket, Update, commit,
};

use crate::ids::ProjectId;
use crate::{Event, World};

pub(crate) fn emit(world: &World, project: &ProjectId, detail: &Detail) -> Result<Event, String> {
    world.configured(project)?;
    detail.validate()?;
    let serial = world
        .repository_feeds
        .get(project)
        .map_or(1, |f| f.serial + 1);
    Ok(change(
        project,
        detail.clone(),
        Source::Person,
        format!("person-{project}-{serial}"),
    ))
}
