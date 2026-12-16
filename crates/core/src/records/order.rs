//! Numbered moves within the saved display order of a project.

use temet_work_model::records::order::key;

use super::ORDER_KIND;
use crate::World;
use crate::ids::{AgentId, ProjectId};
use crate::version::Version;

impl World {
    pub(crate) fn order_version(
        &self,
        by: Option<&AgentId>,
        project: &ProjectId,
        list: Option<u64>,
    ) -> Result<Version, String> {
        if project.0.trim().is_empty() {
            return Err("order needs a named project".into());
        }
        self.record_write_refusal("order", by, project)?;
        let p = self
            .projects
            .get(project)
            .ok_or("order needs a named project")?;
        if p.tracker.is_empty() || p.leaving {
            return Err(format!("{project} has no active tracker repository"));
        }
        let repo = format!("{}:{}", p.tracker, p.name);
        if let Some(why) = crate::write::repo_refusal(&repo) {
            return Err(why);
        }
        let revision = self
            .record(project, ORDER_KIND, &key(list))
            .map_or(0, |r| r.version);
        Ok(Version::Order { revision, repo })
    }
}
