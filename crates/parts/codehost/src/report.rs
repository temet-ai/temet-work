//! A schedule's comment on a pull request, and the recent pull requests a look for its
//! runs' markers reads.

use super::*;
use temet_work_world::schedule_report::{self as report, Comment, Conversation, Fault, Place};

impl From<CodeHostError> for Fault {
    fn from(e: CodeHostError) -> Self {
        let why = e.to_string();
        match e {
            CodeHostError::NotFound(_) => Self::Missing(why),
            CodeHostError::Denied(_) => Self::Refused(why),
            CodeHostError::Other(_) if why == NO_COMMENTS => Self::Refused(why),
            CodeHostError::Other(_) => Self::Unsure(why),
        }
    }
}

impl From<Fault> for CodeHostError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Missing(why) => Self::NotFound(why),
            Fault::Refused(why) => Self::Denied(why),
            Fault::Unsure(why) => Self::Other(why),
        }
    }
}

struct Pulls(Service);

impl Conversation for Pulls {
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

impl CodeHosts {
    pub(super) fn reports_due(&mut self, world: &World, now: u64, due: &mut Due) {
        let adapters = &self.adapters;
        self.reports.due(
            world,
            true,
            now,
            |id| {
                let a = adapters.iter().find(|a| a.id == id)?;
                Some(Arc::new(Pulls(Arc::clone(&a.host))))
            },
            due,
        );
    }

    pub(super) fn finder(&self) -> report::Finder {
        let adapters: Vec<Service> = self.adapters.iter().map(|a| Arc::clone(&a.host)).collect();
        Arc::new(move |source, since| {
            if !source.pull {
                return None;
            }
            let host = adapters.iter().find(|a| a.id() == source.service)?;
            Some(
                temet_work_world::work::block_on(host.recent_pulls(&source.name, since))
                    .map_err(|e| e.to_string()),
            )
        })
    }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
