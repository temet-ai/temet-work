//! The contract every tracker runs: the fake, each service in this repository,
//! and a tracker outside it through its bridge.

use ::tracker::{Blocked, BlockingTracker, Tracker, TrackerError};
use temet_work_world::work::block_on;

/// What a tracker's tests supply.
pub trait Harness {
    /// A project with open issues and at least one open milestone.
    fn project(&self) -> String;

    /// An issue the contract may retitle, link as blocked by another open
    /// issue, comment on, close and reopen, when the harness allows writes. A live tracker's harness answers `None`: the
    /// contract never changes a real project.
    fn writable_issue(&self) -> Option<String>;

    /// Whether the contract may file a new issue in the project. A live
    /// tracker's harness answers false, as it does for writes.
    fn may_create(&self) -> bool {
        self.writable_issue().is_some()
    }

    /// Whether the tracker edits its comments; none when either will do.
    fn edits_comments(&self) -> Option<bool> {
        None
    }
}

/// Runs the steps of a comment that is edited in place on an issue. Returns whether the
/// tracker offers them, all or none.
pub fn check_comments(tracker: &dyn Tracker, project: &str, key: &str) -> Result<bool, String> {
    use ::tracker::TrackerError::NotOffered;
    if let Err(NotOffered(_)) = block_on(tracker.find_comments(project, key, "", None)) {
        ensure(
            matches!(
                block_on(tracker.edit_comment(project, key, "999999999", "")),
                Err(NotOffered(_))
            ) && matches!(
                block_on(tracker.post_comment(project, key, "")),
                Err(NotOffered(_))
            ),
            "a tracker that finds no comment offers to edit and post none either",
        )?;
        return Ok(false);
    }
    crate::comments::check(&crate::comments::Thread {
        post: &|text| block_on(tracker.post_comment(project, key, text)).map_err(|e| e.to_string()),
        find: &|marker, id| {
            block_on(tracker.find_comments(project, key, marker, id)).map_err(|e| e.to_string())
        },
        edit: &|id, text| {
            block_on(tracker.edit_comment(project, key, id, text)).map_err(|e| e.to_string())
        },
    })?;
    ensure(
        block_on(tracker.post_comment(project, "999999999", "lost")).is_err(),
        "a comment on an issue the tracker does not have is an error",
    )?;
    Ok(true)
}

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

/// Runs the contract against a tracker whose calls block, one call at a
/// time. Returns the first step that failed, in words.
pub fn check_blocking(
    tracker: &mut dyn BlockingTracker,
    harness: &dyn Harness,
) -> Result<(), String> {
    check(&Blocked::new(tracker), harness)
}

/// Runs the contract, each call to its end on this thread. Returns the
/// first step that failed, in words.
pub fn check(tracker: &dyn Tracker, harness: &dyn Harness) -> Result<(), String> {
    let project = harness.project();
    let issues = block_on(tracker.issues(&project)).map_err(|e| format!("issues: {e}"))?;
    ensure(!issues.is_empty(), "a project with open issues lists them")?;
    let mut keys: Vec<&str> = issues.iter().map(|i| i.key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    ensure(keys.len() == issues.len(), "each issue's key is unique")?;
    ensure(
        issues.iter().all(|i| !i.title.is_empty() && !i.closed),
        "every listed issue has a title and is open",
    )?;
    if !tracker.changes().reads.is_empty() {
        for issue in &issues {
            let item = issue.observation();
            ensure(
                item.ticket.number == issue.key && item.ticket.milestone == issue.milestone,
                "observing a ticket must preserve its key and milestone",
            )?;
            if let Some(meta) = &issue.meta {
                ensure(
                    item.created_ms == meta.opened_ms
                        && item.labels
                            == Some(meta.labels.iter().map(|l| l.name.clone()).collect()),
                    "the read must report the issue labels and creation time",
                )?;
            }
        }
    }
    let milestones =
        block_on(tracker.milestones(&project)).map_err(|e| format!("milestones: {e}"))?;
    ensure(
        milestones
            .iter()
            .all(|m| m.due.as_deref().is_none_or(::tracker::is_date)),
        "a milestone's due date is YYYY-MM-DD",
    )?;
    ensure(
        tracker
            .address(&project)
            .is_some_and(|a| a.starts_with("https://") && a.contains(&project)),
        "the project's issues have an https address that holds its name",
    )?;
    ensure(
        !milestones.is_empty(),
        "a project with open milestones lists them",
    )?;
    let first = &issues[0].key;
    ensure(
        block_on(tracker.closed(&project, first)) == Ok(false),
        "a listed open issue is not closed",
    )?;
    ensure(
        block_on(tracker.closed(&project, "999999999")).is_err(),
        "an issue the tracker does not have is an error, not open or closed",
    )?;
    ensure(
        issues
            .iter()
            .filter_map(|i| i.milestone.as_deref())
            .all(|m| milestones.iter().any(|x| x.title == m)),
        "an open issue's milestone is one of the open milestones",
    )?;
    if harness.may_create() {
        let milestone = &milestones[0].title;
        let body = format!("Filed by the contract check.\nDepends on #{first}");
        let created = block_on(tracker.create(&project, "Contract check", &body, Some(milestone)))
            .map_err(|e| format!("create: {e}"))?;
        ensure(
            created.title == "Contract check"
                && created.milestone.as_deref() == Some(milestone.as_str())
                && !created.closed,
            "a created issue is open, with its title and milestone",
        )?;
        ensure(
            !issues.iter().any(|i| i.key == created.key),
            "a created issue has a key of its own",
        )?;
        let listed =
            block_on(tracker.issues(&project)).map_err(|e| format!("issues after create: {e}"))?;
        ensure(
            listed.iter().any(|i| {
                i.key == created.key
                    && i.title == created.title
                    && i.milestone == created.milestone
                    && i.order == created.order
                    && i.depends_on == created.depends_on
            }),
            "a created issue is then listed as it was returned, with its milestone",
        )?;
        let draft = ::tracker::Draft {
            title: "Contract check with a label".into(),
            body: "Filed by the contract check.".into(),
            labels: vec!["contract-check".into()],
            milestone: Some(::tracker::DraftMilestone {
                title: milestone.clone(),
                number: milestones[0].number,
            }),
        };
        let opened = block_on(tracker.open(&project, &draft));
        let after =
            block_on(tracker.issues(&project)).map_err(|e| format!("issues after open: {e}"))?;
        match opened {
            Err(TrackerError::NotOffered(_)) => ensure(
                !after.iter().any(|i| i.title == draft.title),
                "an open that is not offered files nothing",
            )?,
            Err(e) => return Err(format!("open: {e}")),
            Ok(opened) => {
                let found = after.iter().find(|i| i.key == opened.key);
                ensure(
                    opened.milestone.as_ref() == Some(milestone)
                        && found.is_some_and(|i| {
                            i.title == draft.title
                                && i.milestone == opened.milestone
                                && i.meta.as_ref().is_some_and(|m| {
                                    m.labels.iter().any(|l| l.name == draft.labels[0])
                                })
                        }),
                    "an opened issue is listed with the labels and milestone it was opened with",
                )?;
            }
        }
    }
    if let Some(key) = harness.writable_issue() {
        let title = "Contract check: a new title";
        block_on(tracker.retitle(&project, &key, title)).map_err(|e| format!("retitle: {e}"))?;
        let retitled =
            block_on(tracker.issues(&project)).map_err(|e| format!("issues after retitle: {e}"))?;
        ensure(
            retitled.iter().any(|i| i.key == key && i.title == title),
            "a retitled issue is then listed with its new title",
        )?;
        ensure(
            block_on(tracker.retitle(&project, "999999999", title)).is_err(),
            "retitling an issue the tracker does not have is an error",
        )?;
        let prior = &retitled
            .iter()
            .find(|i| i.key == key)
            .ok_or("writable issue missing")?
            .depends_on;
        let other = retitled
            .iter()
            .filter(|i| i.key != key)
            .min_by_key(|i| prior.contains(&i.key))
            .map(|i| i.key.clone())
            .ok_or("the project lists an open issue besides the writable one, to link it to")?;
        let read =
            || block_on(tracker.plan_issue(&project, &key)).map_err(|e| format!("plan issue: {e}"));
        let before = read()?;
        let line = format!("Related: #{other}");
        let edit = ::tracker::LineEdit {
            add: vec![line.clone()],
            remove: vec![],
            reject_existing: vec![],
        };
        block_on(tracker.edit_lines(&project, &key, &before, &edit))
            .map_err(|e| format!("edit_lines: {e}"))?;
        let added = read()?;
        ensure(
            added.issue.body.lines().filter(|l| *l == line).count() == 1
                && added.issue.body.contains(&before.issue.body),
            "a related line preserves the issue",
        )?;
        let guarded = ::tracker::LineEdit {
            reject_existing: vec![line.clone()],
            ..edit
        };
        ensure(
            block_on(tracker.edit_lines(&project, &key, &added, &guarded)).is_err(),
            "an edit that rejects a line already there is refused",
        )?;
        let undo = ::tracker::LineEdit {
            add: vec![],
            remove: vec![line],
            reject_existing: vec![],
        };
        block_on(tracker.edit_lines(&project, &key, &added, &undo))
            .map_err(|e| format!("edit_lines: {e}"))?;
        let restored = read()?;
        ensure(
            restored.issue.body == before.issue.body
                && before
                    .rich
                    .as_ref()
                    .is_none_or(|v| v.is_null() || Some(v) == restored.rich.as_ref()),
            "the original document survives a round trip",
        )?;
        for name in ["lanterns", "lamps"] {
            block_on(tracker.add_labels(&project, &key, &[name.into()]))
                .map_err(|e| format!("add_labels: {e}"))?;
        }
        let labelled = read()?.issue.meta.unwrap_or_default();
        ensure(
            ["lanterns", "lamps"]
                .iter()
                .all(|name| labelled.labels.iter().any(|l| l.name == *name))
                && before
                    .issue
                    .meta
                    .iter()
                    .flat_map(|m| &m.labels)
                    .all(|l| labelled.labels.iter().any(|n| n.name == l.name)),
            "adding labels preserves earlier labels",
        )?;
        if tracker.links() {
            let created = block_on(tracker.plan_block(&project, &key, &other))
                .map_err(|e| format!("plan_block: {e}"))?;
            ensure(
                block_on(tracker.plan_block(&project, &key, &other)) == Ok(false),
                "a duplicate is not owned",
            )?;
            let linked = block_on(tracker.issues(&project))
                .map_err(|e| format!("issues after block: {e}"))?;
            ensure(
                linked
                    .iter()
                    .any(|i| i.key == key && i.depends_on.contains(&other)),
                "a linked issue is then listed as depending on the issue it is blocked by",
            )?;
            ensure(
                block_on(tracker.block(&project, &key, &other)).is_ok(),
                "linking an issue to one it is blocked by already counts as linked",
            )?;
            if created {
                block_on(tracker.unblock(&project, &key, &other))
                    .map_err(|e| format!("unblock: {e}"))?;
                ensure(
                    !read()?.issue.depends_on.contains(&other),
                    "an unblocked issue no longer waits",
                )?;
                ensure(
                    block_on(tracker.unblock(&project, &key, &other)).is_ok(),
                    "unblock is idempotent",
                )?;
            }
        } else {
            ensure(
                matches!(
                    block_on(tracker.unblock(&project, &key, &other)),
                    Err(::tracker::TrackerError::NotOffered(_))
                ),
                "unblock is not offered",
            )?;
            ensure(
                block_on(tracker.block(&project, &key, &other)).is_err(),
                "a tracker that says it does not link issues refuses a link",
            )?;
        }
        block_on(tracker.comment(&project, &key, "contract check"))
            .map_err(|e| format!("comment: {e}"))?;
        let edits = check_comments(tracker, &project, &key)?;
        ensure(
            harness.edits_comments().is_none_or(|want| want == edits),
            "a tracker edits its comments when its harness says so, and only then",
        )?;
        block_on(tracker.close(&project, &key)).map_err(|e| format!("close: {e}"))?;
        let after =
            block_on(tracker.issues(&project)).map_err(|e| format!("issues after close: {e}"))?;
        ensure(
            !after.iter().any(|i| i.key == key),
            "a closed issue is no longer listed as open",
        )?;
        block_on(tracker.reopen(&project, &key)).map_err(|e| format!("reopen: {e}"))?;
        let reopened =
            block_on(tracker.issues(&project)).map_err(|e| format!("issues after reopen: {e}"))?;
        ensure(
            reopened.iter().any(|i| i.key == key && !i.closed),
            "a reopened issue is listed as open again",
        )?;
        ensure(
            block_on(tracker.reopen(&project, &key)).is_ok(),
            "reopening an open issue counts as reopened",
        )?;
    }
    ensure(
        block_on(tracker.issues("no-such/project")).is_err(),
        "an unknown project is an error, not an empty list",
    )?;
    Ok(())
}
