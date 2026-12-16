//! A schedule's comment on an issue, and the recent issues a look for its runs' markers reads.

use super::*;
use temet_work_world::schedule_report::{self as report, Comment, Conversation, Fault, Place};

impl From<TrackerError> for Fault {
    fn from(e: TrackerError) -> Self {
        let why = e.to_string();
        match e {
            TrackerError::NotFound(_) => Self::Missing(why),
            TrackerError::NotOffered(_) | TrackerError::Denied(_) => Self::Refused(why),
            TrackerError::Other(_) => Self::Unsure(why),
        }
    }
}

impl From<Fault> for TrackerError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Missing(why) => Self::NotFound(why),
            Fault::Refused(why) => Self::Denied(why),
            Fault::Unsure(why) => Self::Other(why),
        }
    }
}

struct Issues(Held);

impl Conversation for Issues {
    fn create<'a>(&'a self, at: &'a Place, text: &'a str) -> report::Call<'a, String> {
        Box::pin(async move { Ok(self.0.post_comment(&at.source.name, &at.key, text).await?) })
    }
    fn find<'a>(
        &'a self,
        at: &'a Place,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> report::Call<'a, Vec<Comment>> {
        Box::pin(async move {
            Ok(self
                .0
                .find_comments(&at.source.name, &at.key, marker, id)
                .await?)
        })
    }
    fn edit<'a>(&'a self, at: &'a Place, id: &'a str, text: &'a str) -> report::Call<'a, ()> {
        Box::pin(async move {
            Ok(self
                .0
                .edit_comment(&at.source.name, &at.key, id, text)
                .await?)
        })
    }
}

impl Trackers {
    pub(super) fn reports_due(&mut self, world: &World, now: u64, due: &mut Due) {
        let adapters = &self.adapters;
        self.reports.due(
            world,
            false,
            now,
            |id| {
                let a = adapters.iter().find(|a| a.id == id)?;
                Some(Arc::new(Issues(Arc::clone(&a.tracker))))
            },
            due,
        );
    }

    pub(super) fn finder(&self) -> report::Finder {
        let adapters: Vec<Held> = self
            .adapters
            .iter()
            .map(|a| Arc::clone(&a.tracker))
            .collect();
        Arc::new(move |source, since| {
            if source.pull {
                return None;
            }
            let tracker = adapters.iter().find(|a| a.id() == source.service)?;
            Some(
                temet_work_world::work::block_on(tracker.recent(&source.name, since))
                    .map_err(|e| e.to_string()),
            )
        })
    }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
