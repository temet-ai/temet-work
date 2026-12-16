//! Moving an older store's history into a store, and checking a store against
//! its own events: what `temet-workd import` and `temet-workd verify` run,
//! through the [`Store`] contract alone.

use std::collections::{BTreeMap, BTreeSet};

use temet_work_core::ids::{AgentId, IssueId};
use temet_work_core::model::{Agent, AgentState, Stage, StepResult};
use temet_work_core::quota::{Key, Quota};
use temet_work_core::settings::Choice;
use temet_work_core::{Batch, Event, Object, ObjectKey, World};

use crate::contract::{Cursor, whole};
use crate::{Store, StoreError};

/// Whether `stored` is a review round as a build that keeps no commits of a verdict
/// writes it: its `heads` are empty and nothing else differs from `replayed`.
fn lacks_only_heads(stored: Option<&Object>, replayed: Option<&Object>) -> bool {
    let (Some(Object::Round(stored)), Some(Object::Round(replayed))) = (stored, replayed) else {
        return false;
    };
    let mut older = replayed.clone();
    older.heads.clear();
    stored.heads.is_empty() && *stored == older
}

/// The newest changes of one kind, newest first, from events in commit order.
pub fn recent_changes<'a>(
    events: impl DoubleEndedIterator<Item = &'a Event>,
    project: &temet_work_core::ids::ProjectId,
    kind: temet_work_core::repository_change::Kind,
    limit: usize,
) -> Vec<temet_work_core::repository_change::Change> {
    events
        .rev()
        .filter_map(|event| match event {
            Event::RepositoryChanged { change }
                if &change.project == project && change.detail.kind() == kind =>
            {
                Some(change.as_ref().clone())
            }
            _ => None,
        })
        .take(limit)
        .collect()
}

/// One page in commit order, starting after an ID even if the filter excludes its kind.
pub fn repository_changes<'a>(
    events: impl Iterator<Item = &'a Event>,
    project: &temet_work_core::ids::ProjectId,
    after: Option<&str>,
    kind: Option<temet_work_core::repository_change::Kind>,
) -> Result<temet_work_core::repository_change::Page, StoreError> {
    use temet_work_core::repository_change::{PAGE, Page};
    let mut rows = events.filter_map(|event| match event {
        Event::RepositoryChanged { change } if &change.project == project => Some(change.as_ref()),
        _ => None,
    });
    if let Some(id) = after
        && !rows.any(|c| c.id == id)
    {
        return Err(StoreError(format!("unknown change {id} for {project}")));
    }
    Ok(Page::from_changes(
        rows.filter(|c| kind.is_none_or(|k| c.detail.kind() == k))
            .take(PAGE + 1)
            .cloned()
            .collect(),
    ))
}

/// How many events go in one batch of an import.
pub const IMPORT_BATCH: usize = 1_000;

/// The batches that put `events`, applied in order onto a world that holds
/// `catalog`, into a store: the events a thousand at a time with their streams,
/// then every object of the world they replay to. Gives the world too.
pub fn import_batches(
    events: &[(u64, Event)],
    catalog: BTreeMap<String, Choice>,
) -> (Vec<Batch>, World) {
    let mut world = World {
        catalog,
        ..World::default()
    };
    let mut out = Vec::new();
    for chunk in events.chunks(IMPORT_BATCH) {
        let mut b = Batch::default();
        for (at, e) in chunk {
            world.replay_event_at(*at, e);
            b.streams.push(world.stream(e));
            b.events.push((*at, e.clone()));
        }
        out.push(b);
    }
    let mut objects = Batch::default();
    objects.changes.put = world.objects().objects;
    out.push(objects);
    (out, world)
}

/// What [`verify`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verified {
    /// How many kept events it replayed.
    pub events: usize,
    /// How many objects the store holds.
    pub objects: usize,
    /// Each object that differs from what the events replay to and that no
    /// retention explains: none for a store in order.
    pub differs: Vec<String>,
    /// Each object that differs because retention deleted the events behind
    /// it, including a done issue's agents and their step ends.
    pub retained: Vec<String>,
}

impl Verified {
    /// Whether the store holds what its events replay to.
    pub fn agrees(&self) -> bool {
        self.differs.is_empty()
    }
}

/// Starts launch accounting with no attempts and one wait per limited account,
/// using that account's most recently limited session.
fn start_launch_safety(world: &mut World) {
    let mut latest: BTreeMap<Key, &Agent> = BTreeMap::new();
    for agent in world.agents.values().filter(|a| a.state.on_limit()) {
        let Some(key) = Key::of(agent) else { continue };
        if latest
            .get(&key)
            .is_none_or(|a| agent.limited_ms.unwrap_or(0) > a.limited_ms.unwrap_or(0))
        {
            latest.insert(key, agent);
        }
    }
    world.launches.clear();
    world.quotas.clear();
    for (key, agent) in latest {
        let AgentState::Errored { line, .. } = &agent.state else {
            continue;
        };
        let failures = agent.limits_in_row.max(1);
        world.quotas.insert(
            key,
            Quota {
                failures,
                retry_ms: agent
                    .limited_ms
                    .unwrap_or(0)
                    .saturating_add(temet_work_core::limit::wait_ms(failures)),
                line: line.clone(),
                probe: None,
                agent: None,
                sent: false,
                limit_only: false,
            },
        );
    }
}

/// Replays every event `store` keeps onto a world that holds `catalog`, and
/// compares the objects they replay to with every object the store holds.
pub async fn verify(
    store: &dyn Store,
    catalog: BTreeMap<String, Choice>,
) -> Result<Verified, StoreError> {
    let mut world = World {
        catalog: catalog.clone(),
        ..World::default()
    };
    let held = whole(store).await?;
    let mut legacy = held
        .after
        .facts
        .iter()
        .find(|fact| fact.kind == "store" && fact.key == "launch_safety")
        .map(|fact| {
            fact.body
                .as_deref()
                .unwrap_or_default()
                .parse::<u64>()
                .map_err(|_| StoreError("unknown transaction boundary for launch safety".into()))
        })
        .transpose()?;
    let mut after = Cursor::default();
    let mut events = 0;
    let mut changed: BTreeSet<AgentId> = BTreeSet::new();
    loop {
        let page = store.events_after(after, Vec::new(), IMPORT_BATCH).await?;
        if page.events.is_empty() {
            break;
        }
        for f in &page.events {
            if legacy.is_some_and(|last| f.cursor.xid > last) {
                start_launch_safety(&mut world);
                legacy = None;
            } else if legacy.is_some()
                && matches!(
                    f.event,
                    Event::LaunchPending { .. }
                        | Event::LaunchSettled { .. }
                        | Event::QuotaProbe { .. }
                )
            {
                return Err(StoreError(
                    "launch safety event precedes its migration boundary".into(),
                ));
            }
            if let Event::AgentChanged { agent, .. } = &f.event {
                changed.insert(agent.clone());
            }
            world.replay_event_at(f.at_ms, &f.event);
        }
        events += page.events.len();
        after = page.next;
        if !page.more {
            break;
        }
    }
    if legacy.is_some() {
        start_launch_safety(&mut world);
    }
    let stored = held.objects.len();
    let kept = World::from_loaded(held, catalog).objects().objects;
    let replayed = world.objects().objects;
    let done_issue = |a: &AgentId| {
        let issue = match kept.get(&ObjectKey::Agent(a.clone())) {
            Some(Object::Agent(agent)) => agent.issue.clone(),
            _ => None,
        };
        issue.is_some_and(|i| {
            matches!(
                kept.get(&ObjectKey::Issue(i)),
                Some(Object::Issue { issue, .. }) if issue.stage == Stage::Done
            )
        })
    };
    let pruned = |a: &AgentId| !changed.contains(a) && done_issue(a);
    let pruned_agents: BTreeSet<AgentId> = kept
        .keys()
        .filter_map(|k| match k {
            ObjectKey::Agent(a) if pruned(a) => Some(a.clone()),
            _ => None,
        })
        .collect();
    let pruned_issue = |i: &IssueId| {
        pruned_agents.iter().any(|a| {
            matches!(kept.get(&ObjectKey::Agent(a.clone())),
                Some(Object::Agent(agent)) if agent.issue.as_ref() == Some(i))
        })
    };
    let pruned_end = |key: &ObjectKey| {
        let (Some(Object::Step(stored)), Some(Object::Step(open))) =
            (kept.get(key), replayed.get(key))
        else {
            return false;
        };
        let Some(work) = &stored.by_loop else {
            return false;
        };
        let Some(id) = &work.agent else {
            return false;
        };
        let agent_end = match &stored.result {
            Some(StepResult::Done(())) => work.note.is_none(),
            Some(StepResult::Note(note)) => work.note.as_ref() == Some(note),
            Some(StepResult::Failed(_) | StepResult::Stopped(()) | StepResult::Lost(())) => true,
            Some(StepResult::Replaced(_)) | None => false,
        };
        if !agent_end
            || !pruned_agents.contains(id)
            || !matches!(kept.get(&ObjectKey::Agent(id.clone())),
                Some(Object::Agent(a)) if a.state == AgentState::Ended && a.issue.as_ref() == Some(&stored.issue))
            || stored.ended_ms.is_none()
            || !open.is_open()
            || open.ended_ms.is_some()
        {
            return false;
        }
        let mut ended = open.clone();
        ended.ended_ms = stored.ended_ms;
        ended.result.clone_from(&stored.result);
        ended.version += 1;
        &ended == stored
    };
    let pruned_write = |k: &ObjectKey| {
        !kept.contains_key(k)
            && matches!(replayed.get(k), Some(Object::Write(w)) if w.finished_ms.is_some())
    };
    let mut out = Verified {
        events,
        objects: stored,
        ..Verified::default()
    };
    let keys: BTreeSet<&ObjectKey> = kept.keys().chain(replayed.keys()).collect();
    for key in keys {
        if kept.get(key) == replayed.get(key) || lacks_only_heads(kept.get(key), replayed.get(key))
        {
            continue;
        }
        let line = format!("{key:?}");
        let by_retention = match key {
            ObjectKey::Agent(a) | ObjectKey::Activity(a) => pruned_agents.contains(a),
            ObjectKey::Issue(i) => pruned_issue(i),
            ObjectKey::Step(..) => pruned_end(key),
            ObjectKey::Write(_) => pruned_write(key),
            _ => false,
        };
        if by_retention {
            out.retained.push(line);
        } else {
            out.differs.push(line);
        }
    }
    if !out.retained.is_empty() {
        let (counts, rest): (Vec<String>, Vec<String>) = out
            .differs
            .drain(..)
            .partition(|l| l == "Applied" || l == "AsOf");
        out.differs = rest;
        out.retained.extend(counts);
    }
    Ok(out)
}
