//! Project changes, the observations behind them and a cursor over committed changes.

use temet_work_model::repository_change::change;
pub use temet_work_model::repository_change::{
    CODE, COMMITS, Change, Check, Delivery, Detail, Feed, ISSUES, IssueNotice, Kind, Listed,
    Offers, PAGE, PULLS, Page, Part, Push, Sample, Source, Stamp, Ticket, Update, commit,
};

use crate::ids::ProjectId;
use crate::{Event, Stream, World};

impl World {
    pub fn configured(&self, project: &ProjectId) -> Result<&crate::model::Project, String> {
        self.projects
            .get(project)
            .filter(|p| !p.leaving)
            .ok_or_else(|| format!("no configured project {project}"))
    }

    pub fn observation(&self, project: &ProjectId, part: Part) -> Option<Stamp> {
        let p = self.configured(project).ok()?;
        if !self.decides(&Stream::Project(project.clone())) {
            return None;
        }
        let (service, name) = match part {
            Part::Issues => (&p.tracker, &p.name),
            Part::Code => (&p.code_host, &p.repo),
        };
        Some(Stamp {
            source: format!("{part:?}/{service}/{name}/"),
            serial: self.repository_feeds.get(project).map_or(0, |f| f.serial),
        })
    }

    pub fn sample(
        &self,
        project: &ProjectId,
        part: Part,
        started: Option<&Stamp>,
    ) -> Option<Sample<'_>> {
        let mut stamp = self.observation(project, part)?;
        if let Some(started) = started {
            if started.source != stamp.source {
                return None;
            }
            stamp.serial = started.serial;
        }
        Some(Sample {
            project: project.clone(),
            previous: self.repository_feeds.get(project),
            stamp,
            updates: Update::default(),
            public: Vec::new(),
        })
    }

    pub fn delivered(&self, project: &ProjectId, id: &str) -> bool {
        self.repository_feeds
            .get(project)
            .is_some_and(|f| f.deliveries.contains(id))
    }

    pub(crate) fn emit(&self, project: &ProjectId, detail: &Detail) -> Result<Event, String> {
        self.configured(project)?;
        detail.validate()?;
        let serial = self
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
}
