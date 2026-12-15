//! The local folder as a tracker: it reads `issues.json` and refuses every write.

use std::collections::BTreeMap;

use ::tracker::{BlockingTracker, TrackedIssue, TrackedMilestone, TrackerError};

use crate::{Folder, ID, Issue, Missing, REFUSED};

/// The tracker on a [`Folder`].
#[derive(Clone, Debug)]
pub struct Local {
    folder: Folder,
}

impl Local {
    /// The tracker on `folder`.
    pub fn new(folder: Folder) -> Self {
        Self { folder }
    }

    fn all(&self, project: &str) -> Result<Vec<Issue>, TrackerError> {
        self.folder.issues(project).map_err(|m| match m {
            Missing::Project => TrackerError::NotFound(format!("no local project {project}")),
            Missing::File(why) => TrackerError::Other(why),
        })
    }

    fn refused(&self, write: &str, project: &str, on: &str) -> TrackerError {
        self.folder.refuse(write, project, on);
        TrackerError::Denied(REFUSED.into())
    }
}

impl Default for Local {
    fn default() -> Self {
        Self::new(Folder::from_env())
    }
}

fn tracked(n: usize, i: &Issue) -> TrackedIssue {
    TrackedIssue {
        meta: None,
        key: i.key.clone(),
        title: i.title.clone(),
        body: i.text.clone(),
        milestone: i.milestone.clone(),
        depends_on: Vec::new(),
        order: n as u64 + 1,
        from_outside: false,
        closed: i.closed,
    }
}

impl BlockingTracker for Local {
    fn id(&self) -> &'static str {
        ID
    }

    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        Ok(self
            .all(project)?
            .iter()
            .enumerate()
            .filter(|(_, i)| !i.closed)
            .map(|(n, i)| tracked(n, i))
            .collect())
    }

    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        let mut open: BTreeMap<String, u64> = BTreeMap::new();
        for i in self.all(project)?.iter().filter(|i| !i.closed) {
            if let Some(m) = &i.milestone {
                *open.entry(m.clone()).or_default() += 1;
            }
        }
        Ok(open
            .into_iter()
            .map(|(title, open)| TrackedMilestone {
                title,
                open,
                due: None,
                number: None,
            })
            .collect())
    }

    fn address(&self, project: &str) -> Option<String> {
        Some(crate::address(project))
    }

    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        self.all(project)?
            .iter()
            .find(|i| i.key == key)
            .map(|i| i.closed)
            .ok_or_else(|| TrackerError::NotFound(format!("{project} has no issue {key}")))
    }

    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        Ok(self
            .all(project)?
            .iter()
            .enumerate()
            .find(|(_, i)| i.key == key)
            .map(|(n, i)| tracked(n, i)))
    }

    fn comment(&mut self, project: &str, key: &str, _text: &str) -> Result<(), TrackerError> {
        Err(self.refused("comment", project, key))
    }

    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        _text: &str,
    ) -> Result<String, TrackerError> {
        self.folder.refuse("post_comment", project, key);
        Err(TrackerError::NotOffered("post_comment".into()))
    }

    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        _id: &str,
        _text: &str,
    ) -> Result<(), TrackerError> {
        self.folder.refuse("edit_comment", project, key);
        Err(TrackerError::NotOffered("edit_comment".into()))
    }

    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        Err(self.refused("close", project, key))
    }

    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        Err(self.refused("reopen", project, key))
    }

    fn retitle(&mut self, project: &str, key: &str, _title: &str) -> Result<(), TrackerError> {
        Err(self.refused("retitle", project, key))
    }

    fn create(
        &mut self,
        project: &str,
        _title: &str,
        _body: &str,
        _milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        Err(self.refused("create", project, ""))
    }
}
