//! Moving an older store's history into a store, and checking a store against
//! its own events: what `temet-workd import` and `temet-workd verify` run,
//! through the [`Store`] contract alone.

use std::collections::{BTreeMap, BTreeSet};

use temet_work_core::ids::{AgentId, IssueId};
use temet_work_core::model::{Agent, AgentState, Stage, StepResult};
use temet_work_core::quota::{Key, Quota};
use temet_work_core::settings::Choice;
use temet_work_core::{Batch, Event, Object, ObjectKey, Stream, World};

use crate::contract::{Cursor, Followed, whole};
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
    /// The count of events and the time of the last one, when they stand together where the
    /// global claimant left them and every commit since is another daemon's.
    pub behind: Vec<String>,
    /// Each stream that lacks events its last number counts, or holds more, and that
    /// no pruned agent of a done issue explains.
    pub missing: Vec<String>,
    /// Each done issue's stream that lacks events, with how many and how many of its agents
    /// show that retention deleted some. The kinds of those events are not known.
    pub pruned: Vec<String>,
}

impl Verified {
    /// Whether the store holds what its events replay to.
    pub fn agrees(&self) -> bool {
        self.differs.is_empty() && self.missing.is_empty()
    }
}

/// Finds whether the count of events and the time of the last one stand as the global
/// claimant last wrote them, with only other daemons' commits after.
#[derive(Default)]
struct Tail {
    /// The daemon that committed the last global event, while every event since names one.
    claimant: Option<String>,
    /// The transaction of the last event replayed.
    xid: u64,
    /// The count and the time after that event.
    at: (u64, Option<u64>),
    /// Whether a transaction ended at the stored pair, and later ones are all others'.
    left: bool,
}

impl Tail {
    /// Notes `f`, just replayed onto `world`, against the `stored` count and time.
    fn note(&mut self, f: &Followed, world: &World, stored: (u64, Option<u64>)) {
        if f.cursor.xid != self.xid {
            self.left |= self.at == stored;
            self.xid = f.cursor.xid;
        }
        if f.daemon.is_empty() {
            self.claimant = None;
        } else if f.stream == Stream::Global {
            self.claimant = Some(f.daemon.clone());
        }
        self.left &= self.claimant.as_ref().is_some_and(|d| *d != f.daemon);
        self.at = (world.applied, world.activity.as_of_ms());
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
/// compares the objects they replay to with every object the store holds, and each
/// stream's events with its last number. An event this build cannot read is an error.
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
    let count = match held.objects.get(&ObjectKey::Applied) {
        Some(Object::Applied(n)) => *n,
        _ => 0,
    };
    let time = match held.objects.get(&ObjectKey::AsOf) {
        Some(Object::AsOf(at)) => *at,
        _ => None,
    };
    let mut tail = Tail::default();
    let mut read: BTreeMap<Stream, (u64, u64)> = BTreeMap::new();
    loop {
        let page = store.events_after(after, Vec::new(), IMPORT_BATCH).await?;
        if let Some(u) = page.unread {
            return Err(StoreError(format!(
                "this build cannot read the event of kind {} on {} at position {} ({}), so it \
                 cannot check the store",
                u.kind, u.stream, u.cursor.position, u.why
            )));
        }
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
            let (kept, last) = read.entry(f.stream.clone()).or_default();
            *kept += 1;
            *last = f.seq.max(*last);
            world.replay_event_at(f.at_ms, &f.event);
            tail.note(f, &world, (count, time));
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
    let seqs = held.after.seqs.clone();
    let is_numbered = !seqs.is_empty() || !store.daemon().is_empty();
    let last_of = |i: &IssueId| {
        let on = Stream::Issue(i.clone());
        let numbered = seqs.get(&on).copied().unwrap_or_default();
        (numbered, read.get(&on).copied().unwrap_or_default())
    };
    let loaded = World::from_loaded(held, catalog);
    let mut kept = loaded.objects().objects;
    kept.insert(ObjectKey::Applied, Object::Applied(count));
    kept.insert(ObjectKey::AsOf, Object::AsOf(time));
    let replayed = world.objects().objects;
    let done_issue = |a: &AgentId| {
        let issue = match kept.get(&ObjectKey::Agent(a.clone())) {
            Some(Object::Agent(agent)) => agent.issue.clone(),
            _ => None,
        };
        issue.is_some_and(|i| {
            let (numbered, (events, _)) = last_of(&i);
            (!is_numbered || events < numbered)
                && matches!(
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
    let pruned_on = |i: &IssueId| {
        let shows = |a: &&AgentId| {
            let key = ObjectKey::Agent((*a).clone());
            replayed.contains_key(&key)
                && kept.get(&key) != replayed.get(&key)
                && matches!(kept.get(&key),
                    Some(Object::Agent(agent)) if agent.issue.as_ref() == Some(i))
        };
        pruned_agents.iter().filter(shows).count() as u64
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
    let streams: BTreeSet<&Stream> = if is_numbered {
        seqs.keys().chain(read.keys()).collect()
    } else {
        BTreeSet::new()
    };
    for stream in streams {
        let numbered = seqs.get(stream).copied().unwrap_or_default();
        let (events, last) = read.get(stream).copied().unwrap_or_default();
        if events == numbered && last == numbered {
            continue;
        }
        let agents = match stream {
            Stream::Issue(i) => pruned_on(i),
            _ => 0,
        };
        if agents > 0 && last <= numbered && events + agents <= numbered {
            out.pruned.push(format!(
                "{stream} ({} of {numbered} events, {agents} agents)",
                numbered - events
            ));
        } else {
            out.missing.push(format!(
                "{stream} ({events} events up to number {last}, of {numbered})"
            ));
        }
    }
    let numbered: u64 = seqs.values().sum();
    let whole = out.missing.is_empty() && out.pruned.is_empty();
    let behind = !seqs.is_empty() && whole && tail.left;
    let counted = Object::Applied(if whole { world.applied } else { numbered });
    let last_deleted = time > world.activity.as_of_ms()
        && pruned_agents.iter().any(|a| {
            loaded.activity.since_ms(a) == time
                && matches!(kept.get(&ObjectKey::Agent(a.clone())),
                Some(Object::Agent(agent)) if agent.issue.as_ref().is_some_and(|i| {
                    let (numbered, (_, last)) = last_of(i);
                    last < numbered
                }))
        });
    let keys: BTreeSet<&ObjectKey> = kept.keys().chain(replayed.keys()).collect();
    for key in keys {
        let replayed = match key {
            ObjectKey::Applied => Some(&counted),
            _ => replayed.get(key),
        };
        if kept.get(key) == replayed || lacks_only_heads(kept.get(key), replayed) {
            continue;
        }
        let line = format!("{key:?}");
        if behind && matches!(key, ObjectKey::Applied | ObjectKey::AsOf) {
            out.behind.push(match key {
                ObjectKey::Applied => format!("{line} ({count} of {})", world.applied),
                _ => line,
            });
            continue;
        }
        let by_retention = match key {
            ObjectKey::Agent(a) | ObjectKey::Activity(a) => pruned_agents.contains(a),
            ObjectKey::Issue(i) => pruned_issue(i),
            ObjectKey::Step(..) => pruned_end(key),
            ObjectKey::Write(_) => pruned_write(key),
            ObjectKey::AsOf => last_deleted,
            _ => false,
        };
        if by_retention {
            out.retained.push(match key {
                ObjectKey::AsOf => format!("{line} (the time of a deleted state change)"),
                _ => line,
            });
        } else {
            out.differs.push(line);
        }
    }
    Ok(out)
}
