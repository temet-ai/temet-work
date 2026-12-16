use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use temet_work_world::plans::{Entries, Entry, Published};

pub struct Document {
    pub issue: TrackedIssue,
    pub rich: Option<serde_json::Value>,
}

impl From<TrackedIssue> for Document {
    fn from(issue: TrackedIssue) -> Self {
        Self { issue, rich: None }
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct LineEdit {
    pub add: Vec<String>,
    pub remove: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reject_existing: Vec<String>,
}

impl LineEdit {
    pub fn apply(&self, body: &str) -> Result<String, TrackerError> {
        for line in self.add.iter().chain(&self.remove) {
            if line.contains(['\r', '\n'])
                || !["Depends on ", "Related: "].iter().any(|p| {
                    line.strip_prefix(p)
                        .is_some_and(|s| !s.is_empty() && !s.contains(char::is_whitespace))
                })
            {
                return Err(TrackerError::Other("invalid plan line".into()));
            }
        }
        if self.reject_existing.iter().any(|line| {
            body.lines()
                .any(|current| current.trim_end_matches('\r') == line)
        }) {
            return Err(TrackerError::Other("plan line appeared before edit".into()));
        }
        let mut text = String::new();
        let mut remove = self.remove.clone();
        for line in body.split_inclusive('\n') {
            if let Some(at) = remove
                .iter()
                .position(|s| s == line.trim_end_matches(['\r', '\n']))
            {
                remove.remove(at);
                if !line.ends_with('\n') && text.ends_with('\n') {
                    text.pop();
                }
            } else {
                text.push_str(line);
            }
        }
        for line in &self.add {
            if text.lines().any(|l| l == line) {
                continue;
            }
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(line);
            if body.ends_with('\n') {
                text.push('\n');
            }
        }
        Ok(text)
    }
}

struct Change {
    entry: Entry,
    key: String,
    remove: bool,
}

impl Change {
    fn new(world: &World, id: &IssueId, entry: Entry, remove: bool) -> Self {
        let key = match &entry {
            Entry::Label(name) => name.clone(),
            Entry::Blocker(on) | Entry::Related(on) => tracker_key(world, &id.project, on),
        };
        Self { entry, key, remove }
    }

    fn line(&self) -> String {
        let prefix = if matches!(self.entry, Entry::Related(_)) {
            "Related:"
        } else {
            "Depends on"
        };
        let hash = if self.key.chars().all(|c| c.is_ascii_digit()) {
            "#"
        } else {
            ""
        };
        format!("{prefix} {hash}{}", self.key)
    }

    fn present(&self, issue: &TrackedIssue) -> bool {
        match &self.entry {
            Entry::Label(name) => issue
                .meta
                .as_ref()
                .is_some_and(|m| m.labels.iter().any(|l| l.name == *name)),
            Entry::Blocker(_) => issue.depends_on.contains(&self.key),
            Entry::Related(_) => issue.body.lines().any(|l| l.trim() == self.line()),
        }
    }
}

async fn write(
    tracker: &dyn Tracker,
    project: &str,
    key: &str,
    changes: Vec<Change>,
    verify: Vec<Change>,
    result: &mut Published,
    active: &AtomicBool,
) -> Result<(), TrackerError> {
    let document = tracker.plan_issue(project, key).await?;
    if !active.load(Ordering::Acquire) {
        return Ok(());
    }
    for check in verify {
        if check.present(&document.issue) {
            result.confirmed.insert(check.entry);
        } else if !matches!(check.entry, Entry::Label(_)) || document.issue.meta.is_some() {
            result.absent.insert(check.entry);
        } else {
            return Err(TrackerError::Other("issue read omitted labels".into()));
        }
    }
    let mut labels = Vec::new();
    let mut lines = LineEdit::default();
    let mut edits = Vec::new();
    for change in changes {
        let present = change.present(&document.issue);
        if !change.remove && present {
            result.existing.insert(change.entry);
        } else if change.remove && !present {
            result.absent.insert(change.entry);
        } else if let Entry::Label(name) = change.entry {
            labels.push(name);
        } else if matches!(change.entry, Entry::Blocker(_)) && tracker.links() {
            if !active.load(Ordering::Acquire) {
                return Ok(());
            }
            if change.remove {
                tracker.unblock(project, key, &change.key).await?;
                result.removed.insert(change.entry);
            } else if tracker.plan_block(project, key, &change.key).await? {
                result.created.insert(change.entry);
            } else {
                result.existing.insert(change.entry);
            }
        } else {
            if change.remove {
                if !document
                    .issue
                    .body
                    .lines()
                    .any(|line| line == change.line())
                {
                    result.absent.insert(change.entry);
                    continue;
                }
                lines.remove.push(change.line());
            } else {
                lines.add.push(change.line());
            }
            edits.push(change);
        }
    }
    if !labels.is_empty() {
        if !active.load(Ordering::Acquire) {
            return Ok(());
        }
        tracker.add_labels(project, key, &labels).await?;
        result.created.extend(labels.into_iter().map(Entry::Label));
    }
    if !edits.is_empty() {
        if !active.load(Ordering::Acquire) {
            return Ok(());
        }
        lines.reject_existing = lines.add.clone();
        tracker.edit_lines(project, key, &document, &lines).await?;
        for change in edits {
            if change.remove {
                result.removed.insert(change.entry);
            } else {
                result.created.insert(change.entry);
            }
        }
    }
    Ok(())
}

pub(super) struct Answer {
    issue: IssueId,
    result: Published,
    error: Option<TrackerError>,
    active: Arc<AtomicBool>,
}

impl Trackers {
    pub(super) fn publish(
        &mut self,
        world: &World,
        id: &IssueId,
        now: u64,
    ) -> (Option<Work>, Option<u64>) {
        let Some(issue) = world.issues.get(id) else {
            return (None, None);
        };
        let p = &issue.publication;
        if !world.decides(&Stream::Issue(id.clone()))
            || self.publishing.contains_key(id)
            || p.comparing
        {
            return (None, None);
        }
        if let Some(why) = &p.problem {
            self.plan_errors.insert(id.clone(), format!("{id}: {why}"));
            if p.retry_ms.is_none() {
                return (None, None);
            }
        }
        let check_at = p.written_ms.saturating_add(KEEP_WRITTEN_MS);
        if !world.plans.dirty.contains(id) && now < check_at {
            return (None, (!p.confirming.is_empty()).then_some(check_at));
        }
        let route = self.route(&sources(world), id);
        let held = route.as_ref().ok().and_then(|(t, _, _)| t.held_until_ms());
        if let Some(at) = held.max(p.retry_ms).filter(|t| *t > now) {
            return (None, Some(at));
        }
        let delta = world.plan_delta(id);
        let verify: Vec<_> = p
            .confirming
            .iter()
            .filter(|entry| now >= check_at && !delta.remove.contains(*entry))
            .cloned()
            .map(|e| Change::new(world, id, e, false))
            .collect();
        if delta.is_empty() && verify.is_empty() {
            return (None, None);
        }
        let changes = delta
            .add
            .into_iter()
            .map(|e| Change::new(world, id, e, false))
            .chain(
                delta
                    .remove
                    .into_iter()
                    .map(|e| Change::new(world, id, e, true)),
            )
            .collect();
        let active = Arc::new(AtomicBool::new(true));
        self.publishing.insert(id.clone(), active.clone());
        let issue = id.clone();
        let lost = id.clone();
        let work_active = active.clone();
        let blocks = route.as_ref().is_ok_and(|(t, _, _)| t.blocks());
        let job = work(
            blocks,
            async move {
                let mut result = Published::default();
                let error = match route {
                    Ok((tracker, _, project)) => write(
                        &*tracker,
                        &project,
                        &issue.key,
                        changes,
                        verify,
                        &mut result,
                        &work_active,
                    )
                    .await
                    .err(),
                    Err(why) => Some(TrackerError::NotOffered(why)),
                };
                Answer {
                    issue,
                    result,
                    error,
                    active: work_active,
                }
            },
            move |why| Answer {
                issue: lost,
                result: Published::default(),
                error: Some(TrackerError::Other(why)),
                active,
            },
        );
        (Some(job), None)
    }

    pub(super) fn published(&mut self, answer: Answer, world: &World, now: u64) -> Outcome {
        let Answer {
            issue,
            mut result,
            error,
            active,
        } = answer;
        if self
            .publishing
            .get(&issue)
            .is_none_or(|current| !Arc::ptr_eq(current, &active))
        {
            return Outcome::done();
        }
        self.publishing.remove(&issue);
        self.plan_errors.remove(&issue);
        if !active.load(Ordering::Acquire) || !world.decides(&Stream::Issue(issue.clone())) {
            return Outcome::done();
        }
        if let Some(e) = error {
            if !matches!(e, TrackerError::NotOffered(_)) {
                let count = world
                    .issues
                    .get(&issue)
                    .map_or(0, |i| i.publication.failures);
                let base = self
                    .every_ms
                    .unwrap_or_else(|| {
                        world
                            .source_number(&issue.project, "sync_every")
                            .saturating_mul(1000)
                    })
                    .max(1);
                let delay = base
                    .saturating_mul(1u64 << count.min(31))
                    .min(base.max(1_800_000));
                result.retry_ms = Some(now.saturating_add(delay));
            }
            result.failure = Some(e.to_string());
            self.plan_errors
                .insert(issue.clone(), format!("{issue}: {e}"));
        }
        Outcome::Done {
            events: vec![Event::PlanPublished { issue, result }],
            effects: Vec::new(),
        }
    }

    pub(super) fn observe_plans(&self, world: &World, read: &Read) -> Vec<Event> {
        let mut out = Vec::new();
        if !world.decides(&claimed_by(world, &read.source))
            || !sources(world)
                .iter()
                .any(|(id, _, name)| *id == read.source && *name == read.name)
        {
            return out;
        }
        let Ok(open) = &read.open else {
            return out;
        };
        let started = self
            .synced_at
            .get(&read.source)
            .copied()
            .unwrap_or_default();
        for item in open {
            let id = IssueId::new(read.source.0.clone(), &item.key);
            let Some(i) = world.issues.get(&id) else {
                continue;
            };
            let p = &i.publication;
            if item.closed || self.publishing.contains_key(&id) || started < p.written_ms {
                continue;
            }
            let mut seen = Entries::new();
            let mut absent = Entries::new();
            for e in p.present.iter().chain(&p.removed) {
                if matches!(e, Entry::Label(_)) && item.meta.is_none() {
                    continue;
                }
                if Change::new(world, &id, e.clone(), false).present(item) {
                    if p.confirming.contains(e) || p.removed.contains(e) {
                        seen.insert(e.clone());
                    }
                } else if !p.confirming.contains(e) {
                    absent.insert(e.clone());
                }
            }
            if !seen.is_empty() || !absent.is_empty() {
                out.push(Event::PlanObserved {
                    issue: id,
                    started,
                    seen,
                    absent,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_human_related_line_added_after_preflight_is_not_claimed() {
        let edit = LineEdit {
            add: vec!["Related: #7".into()],
            reject_existing: vec!["Related: #7".into()],
            ..Default::default()
        };
        let before = "human text";
        assert_eq!(edit.apply(before).unwrap(), "human text\nRelated: #7");
        let after = "human text\nRelated: #7";
        assert!(edit.apply(after).is_err());
        assert_eq!(after, "human text\nRelated: #7");
    }
}
