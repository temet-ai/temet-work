//! Writes an outside client sends to a tracker or code host under an id it chose.
//! Recorded from `WriteAsked`, then `WriteDone` or `WriteFailed`, so the same id
//! makes nothing twice and a cut-off write carries on.

pub use temet_work_model::write::tracks;
pub use temet_work_model::write::{
    Checkpoint, Creation, ImageContent, InitialWorkflow, LabelAction, Link, MAX_IMAGE_BYTES,
    MAX_IMAGE_ENCODED, MOST_ID, Progress, SHOWN_MS, Write, WriteRecord, Written,
    escape_markdown_alt, id_refusal, image_extension, image_path, is_iso_date, normalize_color,
    repo_refusal, sha_refusal,
};

use crate::ids::ProjectId;
use crate::settings::{DEFAULT_IMAGE_BRANCH, Level, Scope};
use crate::world::World;

impl World {
    pub fn write_workflow_status(&self, record: &WriteRecord) -> Result<bool, String> {
        let Some(issue) = record.created_issue() else {
            return Ok(true);
        };
        if !matches!(
            record.write,
            Write::Issue {
                workflow: Some(_),
                ..
            }
        ) {
            return Ok(true);
        }
        if self.workflows.contains_key(&issue) {
            return Ok(true);
        }
        if let Some(why) = &record.workflow_error {
            return Err(why.clone());
        }
        if !self
            .projects
            .get(&issue.project)
            .is_some_and(|p| tracks(p, &record.repo))
        {
            return Err(format!(
                "the project for {issue} no longer tracks {}",
                record.repo
            ));
        }
        if self
            .issues
            .get(&issue)
            .is_some_and(|i| i.stage == crate::model::Stage::Done)
        {
            return Err(format!("{issue} closed before its workflow was set"));
        }
        Ok(false)
    }
}

impl World {
    pub fn issue_target(&self, repo: &str) -> Result<Option<ProjectId>, String> {
        let mut matches = self.projects.values().filter(|p| tracks(p, repo));
        let project = matches.next().map(|p| p.id.clone());
        if matches.next().is_some() {
            return Err(format!("more than one active project tracks {repo}"));
        }
        Ok(project)
    }
    /// The image branch for `repo`, matching active projects case-insensitively
    /// and respecting an explicit `SERVICE:` prefix. Refuses conflicting overrides.
    pub fn image_branch_for(&self, repo: &str) -> Result<String, String> {
        let qualified = repo.split_once(':');
        let mut overrides: Vec<(String, String)> = Vec::new();
        for p in self.projects.values().filter(|p| !p.leaving) {
            let matches = match qualified {
                Some((service, target)) => {
                    (p.tracker.eq_ignore_ascii_case(service) && p.name.eq_ignore_ascii_case(target))
                        || (p.code_host.eq_ignore_ascii_case(service)
                            && p.repo.eq_ignore_ascii_case(target))
                }
                None => p.name.eq_ignore_ascii_case(repo) || p.repo.eq_ignore_ascii_case(repo),
            };
            if !matches {
                continue;
            }
            if let Some(resolved) =
                self.resolve(&Scope::Project(p.id.clone()), None, "image_branch")
                && resolved.level == Level::Project
            {
                overrides.push((p.id.0.clone(), resolved.value.to_string()));
            }
        }
        let Some((_, first)) = overrides.first() else {
            return Ok(DEFAULT_IMAGE_BRANCH.into());
        };
        if overrides.iter().any(|(_, b)| b != first) {
            let detail: Vec<String> = overrides
                .iter()
                .map(|(id, branch)| format!("{id}={branch}"))
                .collect();
            return Err(format!(
                "conflicting image_branch settings for {repo}: {}",
                detail.join(", ")
            ));
        }
        Ok(first.clone())
    }
}
