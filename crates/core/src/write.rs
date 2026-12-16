//! Writes an outside client sends to a tracker or code host under an id it chose.
//! Recorded from `WriteAsked`, then `WriteDone` or `WriteFailed`, so the same id
//! makes nothing twice and a cut-off write carries on.

pub(crate) use temet_work_model::write::tracks;
pub use temet_work_model::write::{
    Checkpoint, Creation, ImageContent, InitialWorkflow, LabelAction, Link, MAX_IMAGE_BYTES,
    MAX_IMAGE_ENCODED, MOST_ID, Progress, SHOWN_MS, Write, WriteRecord, Written,
    escape_markdown_alt, id_refusal, image_extension, image_path, is_iso_date, normalize_color,
    repo_refusal, sha_refusal,
};

#[cfg(test)]
use base64::Engine as _;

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
    pub(crate) fn issue_target(&self, repo: &str) -> Result<Option<ProjectId>, String> {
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

#[cfg(test)]
mod tests {
    use crate::command::Commands as _;

    use super::*;
    use crate::command::Command;
    use crate::event::Event;
    use crate::ids::ProjectId;
    use crate::settings::Value;

    #[test]
    fn invalid_writes_and_image_bounds_are_refused_before_events_and_debug_redacts_bytes() {
        let world = World::default();
        let exact_10_mib =
            base64::engine::general_purpose::STANDARD.encode(vec![0x5a; MAX_IMAGE_BYTES]);
        assert_eq!(exact_10_mib.len(), MAX_IMAGE_ENCODED);
        let over_10_mib =
            base64::engine::general_purpose::STANDARD.encode(vec![0x5a; MAX_IMAGE_BYTES + 1]);

        let valid_exact = Write::Image {
            content: ImageContent::new(exact_10_mib.clone()),
            extension: "webp".into(),
            alt: None,
        };
        assert_eq!(valid_exact.refusal(), None);
        let debug = format!("{valid_exact:?}");
        assert!(!debug.contains("Wlpa"), "debug leaked base64: {debug}");
        assert!(debug.contains("13981016 base64 chars"), "{debug}");
        let events = world
            .events(
                None,
                &Command::Write {
                    guard: Default::default(),
                    repo: "ankh-morpork/watch".into(),
                    id: "img-exact".into(),
                    write: valid_exact,
                },
            )
            .expect("exact ceiling accepted");
        assert_eq!(events.len(), 1);

        let refused_cases = [
            (
                "blank milestone",
                Write::Milestone {
                    title: " ".into(),
                    description: String::new(),
                    due: None,
                },
            ),
            (
                "bad date",
                Write::Milestone {
                    title: "Parade".into(),
                    description: String::new(),
                    due: Some("2027-02-29".into()),
                },
            ),
            (
                "ambiguous milestone",
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    title: "Boots".into(),
                    body: String::new(),
                    labels: vec![],
                    milestone: Some(1),
                    milestone_name: Some("Parade".into()),
                },
            ),
            (
                "blank name",
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    title: "Boots".into(),
                    body: String::new(),
                    labels: vec![],
                    milestone: None,
                    milestone_name: Some(" ".into()),
                },
            ),
            (
                "blank issue title",
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    milestone_name: None,
                    title: " ".into(),
                    body: String::new(),
                    labels: Vec::new(),
                    milestone: None,
                },
            ),
            (
                "blank label make name",
                Write::Label {
                    action: LabelAction::Make,
                    name: "   ".into(),
                    label_id: None,
                    new_name: None,
                    color: Some("#d94fb0".into()),
                },
            ),
            (
                "label make missing color",
                Write::Label {
                    action: LabelAction::Make,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: None,
                },
            ),
            (
                "label make invalid color",
                Write::Label {
                    action: LabelAction::Make,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: Some("#ggg000".into()),
                },
            ),
            (
                "label rename blank new_name",
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: Some("  ".into()),
                    color: None,
                },
            ),
            (
                "label rename missing label_id",
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: Some("area: soles".into()),
                    color: None,
                },
            ),
            (
                "label rename zero label_id",
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: Some(0),
                    new_name: Some("area: soles".into()),
                    color: None,
                },
            ),
            (
                "label recolour missing color",
                Write::Label {
                    action: LabelAction::Recolour,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: None,
                    color: None,
                },
            ),
            (
                "label delete missing label_id",
                Write::Label {
                    action: LabelAction::Delete,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: None,
                },
            ),
            (
                "milestone edit zero number",
                Write::MilestoneEdit {
                    milestone: 0,
                    title: Some("Night Watch".into()),
                    description: None,
                    due_on: None,
                },
            ),
            (
                "milestone edit no-op",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: None,
                    description: None,
                    due_on: None,
                },
            ),
            (
                "milestone edit blank title",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: Some("  ".into()),
                    description: None,
                    due_on: None,
                },
            ),
            (
                "milestone edit bad due_on",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: None,
                    description: None,
                    due_on: Some("2026-02-29".into()),
                },
            ),
            (
                "milestone edit signed month",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: None,
                    description: None,
                    due_on: Some("2026-+1-01".into()),
                },
            ),
            (
                "issue edit zero number",
                Write::IssueEdit {
                    issue: 0,
                    title: Some("Boots".into()),
                    body: None,
                },
            ),
            (
                "issue edit no-op",
                Write::IssueEdit {
                    issue: 1,
                    title: None,
                    body: None,
                },
            ),
            (
                "issue edit blank title",
                Write::IssueEdit {
                    issue: 1,
                    title: Some("\t".into()),
                    body: Some("kept".into()),
                },
            ),
            (
                "image unsupported extension",
                Write::Image {
                    content: ImageContent::new("AQID"),
                    extension: "svg".into(),
                    alt: None,
                },
            ),
            (
                "image empty content",
                Write::Image {
                    content: ImageContent::new(""),
                    extension: "png".into(),
                    alt: None,
                },
            ),
            (
                "image unpadded base64",
                Write::Image {
                    content: ImageContent::new("AQ"),
                    extension: "png".into(),
                    alt: None,
                },
            ),
            (
                "image non-canonical trailing bits",
                Write::Image {
                    content: ImageContent::new("AB=="),
                    extension: "png".into(),
                    alt: None,
                },
            ),
            (
                "image one byte over 10 MiB",
                Write::Image {
                    content: ImageContent::new(over_10_mib),
                    extension: "png".into(),
                    alt: None,
                },
            ),
        ];
        for (case, write) in refused_cases {
            let err = world
                .events(
                    None,
                    &Command::Write {
                        guard: Default::default(),
                        repo: "ankh-morpork/watch".into(),
                        id: "refused-id".into(),
                        write,
                    },
                )
                .expect_err(case);
            assert!(!err.contains("Wlpa"), "{case} leaked content: {err}");
        }
    }

    #[test]
    fn image_branch_resolves_snapshots_across_changes_and_replays() {
        let mut world = World::default();
        let mut log = Vec::new();
        let mut emit = |w: &mut World, e: Event| {
            w.apply_at(1_000, &e);
            log.push(e);
        };
        emit(
            &mut world,
            Event::ProjectAdded {
                project: ProjectId::new("watch"),
                tracker: "clacks".into(),
                name: "Ankh-Morpork/Watch".into(),
                code_host: Some("clacks".into()),
                repo: Some("Ankh-Morpork/Watch".into()),
            },
        );
        emit(
            &mut world,
            Event::ProjectAdded {
                project: ProjectId::new("watch-alt"),
                tracker: "other".into(),
                name: "ankh-morpork/watch".into(),
                code_host: Some("other".into()),
                repo: Some("ankh-morpork/watch".into()),
            },
        );
        assert_eq!(
            world.image_branch_for("ankh-morpork/guild"),
            Ok("temet-images".into())
        );

        emit(
            &mut world,
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("assets/images".into()),
                by: "person".into(),
            },
        );
        assert_eq!(
            world.image_branch_for("ankh-morpork/watch"),
            Ok("assets/images".into())
        );
        assert_eq!(
            world.image_branch_for("clacks:ANKH-MORPORK/WATCH"),
            Ok("assets/images".into())
        );
        assert_eq!(
            world.image_branch_for("other:ankh-morpork/watch"),
            Ok("temet-images".into())
        );

        let img = Write::Image {
            content: ImageContent::new("AQID"),
            extension: "png".into(),
            alt: Some("boots".into()),
        };
        let cmd = Command::Write {
            guard: Default::default(),
            repo: "ankh-morpork/watch".into(),
            id: "img-1".into(),
            write: img.clone(),
        };
        for e in world.events(None, &cmd).expect("accepted") {
            emit(&mut world, e);
        }
        assert_eq!(
            world.writes["img-1"].image_branch.as_deref(),
            Some("assets/images")
        );

        emit(
            &mut world,
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("later/images".into()),
                by: "person".into(),
            },
        );
        assert_eq!(
            world.writes["img-1"].image_branch.as_deref(),
            Some("assets/images")
        );
        assert_eq!(world.events(None, &cmd), Ok(Vec::new()));

        emit(
            &mut world,
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch-alt")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("rival/images".into()),
                by: "person".into(),
            },
        );
        let conflict = world
            .events(
                None,
                &Command::Write {
                    guard: Default::default(),
                    repo: "ankh-morpork/watch".into(),
                    id: "img-conflict".into(),
                    write: img.clone(),
                },
            )
            .expect_err("conflicting overrides refused");
        assert!(conflict.contains("conflicting image_branch"), "{conflict}");
        assert_eq!(
            world.image_branch_for("other:ankh-morpork/watch"),
            Ok("rival/images".into())
        );
        assert_eq!(
            world.events(None, &cmd),
            Ok(Vec::new()),
            "duplicate id still returns original write even after later conflict"
        );

        let mut replayed = World::default();
        for e in &log {
            replayed.apply_at(1_000, e);
        }
        assert_eq!(
            replayed.writes["img-1"].image_branch.as_deref(),
            Some("assets/images")
        );
    }
}
