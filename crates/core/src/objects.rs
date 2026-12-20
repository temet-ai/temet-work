//! The objects the world keeps between runs, each under a key of its own, and
//! what a batch changed among them ([`Snapshot`]). A daemon starts from them
//! ([`World::from_loaded`]) instead of replaying every event.

use crate::ids::IssueId;
use crate::model::Issue;
use crate::world::World;
pub use temet_work_model::objects::{AfterLoad, Changes, HeldOut, Loaded, Object, ObjectKey};
use temet_work_model::objects::{bare, single, walk};

/// The objects as the end of the last batch left them, for [`Snapshot::diff`]
/// to compare the world against.
#[derive(Clone, Debug)]
pub struct Snapshot(World);

impl Snapshot {
    /// A copy of `world` as it is now, without a client's records and texts,
    /// which the host collects as it writes them ([`crate::Host::take_batch`]).
    pub fn of(world: &World) -> Self {
        let mut copy = world.clone();
        copy.records.clear();
        copy.record_tops.clear();
        copy.texts.clear();
        Self(copy)
    }

    /// The copy with `id`'s rows `read` from the store put back
    /// ([`World::with_held_out`]): the store holds them, so the next batch
    /// does not write them again.
    pub fn with_held_out(&mut self, id: &IssueId, read: Loaded) {
        self.0.with_held_out(id, read);
    }

    /// [`Snapshot::diff`] of only what changes without the view showing it: the count of
    /// events applied, the counters, the time of the last event, the client leases and the
    /// notices.
    pub fn diff_client_writes(&mut self, now: &World) -> Changes {
        let mut c = Changes::default();
        let old = &mut self.0;
        single(
            &mut c,
            ObjectKey::Applied,
            &mut old.applied,
            &now.applied,
            Object::Applied,
        );
        single(
            &mut c,
            ObjectKey::Counters,
            &mut old.counters,
            &now.counters,
            Object::Counters,
        );
        let (old_as_of, _) = old.activity.parts_mut();
        single(
            &mut c,
            ObjectKey::AsOf,
            old_as_of,
            &now.activity.as_of_ms(),
            Object::AsOf,
        );
        walk(
            &mut c,
            &mut old.client_leases,
            &now.client_leases,
            |(p, kind, key)| ObjectKey::Lease(p.clone(), kind.clone(), key.clone()),
            |v| Object::Lease(v.clone()),
        );
        walk(
            &mut c,
            &mut old.notices,
            &now.notices,
            |k| ObjectKey::Notices(k.clone()),
            |v| Object::Notices(v.clone()),
        );
        c
    }

    /// What changed in `now` since this copy was taken, or last brought up to
    /// date; the copy is brought up to date with it. It compares each object
    /// with its copy and clones only those that differ.
    pub fn diff(&mut self, now: &World) -> Changes {
        let mut c = Changes::default();
        let old = &mut self.0;
        single(
            &mut c,
            ObjectKey::SummaryBudget,
            &mut old.summaries.budget,
            &now.summaries.budget,
            Object::SummaryBudget,
        );
        walk(
            &mut c,
            &mut old.summaries.bodies,
            &now.summaries.bodies,
            |k| ObjectKey::SummaryBody(k.clone()),
            |v| Object::SummaryBody(v.clone()),
        );
        walk(
            &mut c,
            &mut old.summaries.inputs,
            &now.summaries.inputs,
            |k| ObjectKey::SummaryInput(k.clone()),
            |v| Object::SummaryInput(v.clone()),
        );
        walk(
            &mut c,
            &mut old.summaries.history,
            &now.summaries.history,
            |k| ObjectKey::SummaryHistory(k.clone()),
            |v| Object::SummaryHistory(v.clone()),
        );
        single(&mut c, ObjectKey::Log, &mut old.log, &now.log, Object::Log);
        single(
            &mut c,
            ObjectKey::Held,
            &mut old.held,
            &now.held,
            Object::Held,
        );
        single(
            &mut c,
            ObjectKey::HeldSince,
            &mut old.held_since,
            &now.held_since,
            Object::HeldSince,
        );
        single(
            &mut c,
            ObjectKey::Applied,
            &mut old.applied,
            &now.applied,
            Object::Applied,
        );
        single(
            &mut c,
            ObjectKey::Counters,
            &mut old.counters,
            &now.counters,
            Object::Counters,
        );
        single(
            &mut c,
            ObjectKey::PlainModels,
            &mut old.plain_models,
            &now.plain_models,
            Object::PlainModels,
        );
        let (old_as_of, old_tracks) = old.activity.parts_mut();
        single(
            &mut c,
            ObjectKey::AsOf,
            old_as_of,
            &now.activity.as_of_ms(),
            Object::AsOf,
        );
        walk(
            &mut c,
            old_tracks,
            now.activity.tracks(),
            |k| ObjectKey::Activity(k.clone()),
            |v| Object::Activity(v.clone()),
        );
        walk(
            &mut c,
            &mut old.projects,
            &now.projects,
            |k| ObjectKey::Project(k.clone()),
            |v| Object::Project(v.clone()),
        );
        walk(
            &mut c,
            &mut old.gone,
            &now.gone,
            |k| ObjectKey::Gone(k.clone()),
            |v| Object::Gone(v.clone()),
        );
        walk(
            &mut c,
            &mut old.areas,
            &now.areas,
            |k| ObjectKey::Area(k.clone()),
            |v| Object::Area(v.clone()),
        );
        walk(
            &mut c,
            &mut old.history,
            &now.history,
            |k| ObjectKey::Merge(k.clone()),
            |v| Object::Merge(v.clone()),
        );
        walk(
            &mut c,
            &mut old.repository_feeds,
            &now.repository_feeds,
            |k| ObjectKey::RepositoryFeed(k.clone()),
            |v| Object::RepositoryFeed(v.clone()),
        );
        walk(
            &mut c,
            &mut old.project_files,
            &now.project_files,
            |k| ObjectKey::ProjectFile(k.clone()),
            |v| Object::ProjectFile(v.clone()),
        );
        walk(
            &mut c,
            &mut old.milestones,
            &now.milestones,
            |k| ObjectKey::Milestones(k.clone()),
            |v| Object::Milestones(v.clone()),
        );
        walk(
            &mut c,
            &mut old.channels,
            &now.channels,
            |k| ObjectKey::Channel(k.clone()),
            |v| Object::Channel(*v),
        );
        walk(
            &mut c,
            &mut old.personal_schedules,
            &now.personal_schedules,
            |p| ObjectKey::PersonalSchedules(p.clone()),
            |v| Object::PersonalSchedules(v.clone()),
        );
        walk(
            &mut c,
            &mut old.schedule_runs,
            &now.schedule_runs,
            |(p, id)| ObjectKey::ScheduleRun(p.clone(), *id),
            |v| Object::ScheduleRun(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.schedule_reports,
            &now.schedule_reports,
            |(p, name, to)| ObjectKey::ScheduleReport(p.clone(), name.clone(), to.clone()),
            |v| Object::ScheduleReport(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.schedule_queues,
            &now.schedule_queues,
            |p| ObjectKey::ScheduleQueue(p.clone()),
            |v| Object::ScheduleQueue(v.clone()),
        );
        walk(
            &mut c,
            &mut old.fork_failures,
            &now.fork_failures,
            |i| ObjectKey::ForkFailures(i.clone()),
            |v| Object::ForkFailures(v.clone()),
        );
        walk(
            &mut c,
            &mut old.warm,
            &now.warm,
            |(p, stage)| ObjectKey::Warm(p.clone(), stage.clone()),
            |v| Object::Warm(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.project_pauses,
            &now.project_pauses,
            |p| ObjectKey::ProjectPause(p.clone()),
            |v| Object::ProjectPause(*v),
        );
        walk(
            &mut c,
            &mut old.milestone_runs,
            &now.milestone_runs,
            |(p, m)| ObjectKey::MilestoneRun(p.clone(), m.clone()),
            |v| Object::MilestoneRun(v.clone()),
        );
        issues(&mut c, old, now);
        held_out(&mut c, old, now);
        walk(
            &mut c,
            &mut old.stopped_issues,
            &now.stopped_issues,
            |k| ObjectKey::StoppedIssue(k.clone()),
            |v| Object::StoppedIssue(v.clone()),
        );
        walk(
            &mut c,
            &mut old.notices,
            &now.notices,
            |k| ObjectKey::Notices(k.clone()),
            |v| Object::Notices(v.clone()),
        );
        walk(
            &mut c,
            &mut old.tidy,
            &now.tidy,
            |k| ObjectKey::Tidy(k.clone()),
            |v| Object::Tidy(v.clone()),
        );
        walk(
            &mut c,
            &mut old.slots,
            &now.slots,
            |k| ObjectKey::MachineSlots(k.clone()),
            |v| Object::MachineSlots(v.clone()),
        );
        walk(
            &mut c,
            &mut old.requests,
            &now.requests,
            |k| ObjectKey::SlotRequest(k.clone()),
            |v| Object::SlotRequest(*v),
        );
        walk(
            &mut c,
            &mut old.grants,
            &now.grants,
            |k| ObjectKey::SlotGrant(k.clone()),
            |v| Object::SlotGrant(*v),
        );
        walk(
            &mut c,
            &mut old.legacy_slot_holders,
            &now.legacy_slot_holders,
            |k| ObjectKey::SlotHolder(k.clone()),
            |v| Object::SlotHolder(v.clone()),
        );
        walk(
            &mut c,
            &mut old.launches,
            &now.launches,
            |k| ObjectKey::Launches(k.clone()),
            |v| Object::Launches(v.clone()),
        );
        walk(
            &mut c,
            &mut old.quotas,
            &now.quotas,
            |k| ObjectKey::Quota(k.clone()),
            |v| Object::Quota(v.clone()),
        );
        walk(
            &mut c,
            &mut old.health,
            &now.health,
            |k| ObjectKey::Health(k.clone()),
            |v| Object::Health(v.clone()),
        );
        walk(
            &mut c,
            &mut old.account_folders,
            &now.account_folders,
            |k| ObjectKey::Account(k.clone()),
            |v| Object::Account(v.clone()),
        );
        walk(
            &mut c,
            &mut old.listings,
            &now.listings,
            |k| ObjectKey::Listing(k.clone()),
            |v| Object::Listing(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.variants,
            &now.variants,
            |k| ObjectKey::Variant(k.clone()),
            |v| Object::Variant(v.clone()),
        );
        walk(
            &mut c,
            &mut old.groups,
            &now.groups,
            |k| ObjectKey::Group(k.clone()),
            |v| Object::Group(v.clone()),
        );
        walk(
            &mut c,
            &mut old.investigations,
            &now.investigations,
            |k| ObjectKey::Investigation(k.clone()),
            |v| Object::Investigation(v.clone()),
        );
        walk(
            &mut c,
            &mut old.agents,
            &now.agents,
            |k| ObjectKey::Agent(k.clone()),
            |v| Object::Agent(v.clone()),
        );
        walk(
            &mut c,
            &mut old.person_stops,
            &now.person_stops,
            |k| ObjectKey::PersonStop(k.clone()),
            |v| Object::PersonStop(*v),
        );
        walk(
            &mut c,
            &mut old.folders,
            &now.folders,
            |k| ObjectKey::Folder(k.clone()),
            |v| Object::Folder(v.clone()),
        );
        walk(
            &mut c,
            &mut old.decisions,
            &now.decisions,
            |k| ObjectKey::Decision(*k),
            |v| Object::Decision(v.clone()),
        );
        walk(
            &mut c,
            &mut old.rules,
            &now.rules,
            |k| ObjectKey::Rule(*k),
            |v| Object::Rule(v.clone()),
        );
        walk(
            &mut c,
            &mut old.experiments,
            &now.experiments,
            |k| ObjectKey::Experiment(*k),
            |v| Object::Experiment(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.settings,
            &now.settings,
            |k| ObjectKey::Setting(k.clone()),
            |v| Object::Setting(v.clone()),
        );
        walk(
            &mut c,
            &mut old.setting_revisions,
            &now.setting_revisions,
            |k| ObjectKey::SettingRevision(k.clone()),
            |v| Object::SettingRevision(*v),
        );
        walk(
            &mut c,
            &mut old.mirror_revisions,
            &now.mirror_revisions,
            |k| ObjectKey::MirrorRevision(k.clone()),
            |v| Object::MirrorRevision(*v),
        );
        walk(
            &mut c,
            &mut old.writes,
            &now.writes,
            |k| ObjectKey::Write(k.clone()),
            |v| Object::Write(v.clone()),
        );
        walk(
            &mut c,
            &mut old.notes,
            &now.notes,
            |k| ObjectKey::Note(k.clone()),
            |v| Object::Note(v.clone()),
        );
        walk(
            &mut c,
            &mut old.workflows,
            &now.workflows,
            |k| ObjectKey::Workflow(k.clone()),
            |v| Object::Workflow(v.clone()),
        );
        walk(
            &mut c,
            &mut old.steps,
            &now.steps,
            |(i, n)| ObjectKey::Step(i.clone(), *n),
            |v| Object::Step(v.clone()),
        );
        walk(
            &mut c,
            &mut old.client_leases,
            &now.client_leases,
            |(p, kind, key)| ObjectKey::Lease(p.clone(), kind.clone(), key.clone()),
            |v| Object::Lease(v.clone()),
        );
        walk(
            &mut c,
            &mut old.case_projects,
            &now.case_projects,
            |p| ObjectKey::CaseProject(p.clone()),
            |v| Object::CaseProject(v.clone()),
        );
        walk(
            &mut c,
            &mut old.cases,
            &now.cases,
            |(p, k)| ObjectKey::Case(p.clone(), k.clone()),
            |v| Object::Case(v.clone()),
        );
        walk(
            &mut c,
            &mut old.analyses,
            &now.analyses,
            |k| ObjectKey::Analysis(k.clone()),
            |v| Object::Analysis(v.clone()),
        );
        walk(
            &mut c,
            &mut old.offerings,
            &now.offerings,
            |k| ObjectKey::Offering(*k),
            |v| Object::Offering(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.falls,
            &now.falls,
            |k| ObjectKey::Fall(k.clone()),
            |v| Object::Fall(v.clone()),
        );
        single(
            &mut c,
            ObjectKey::Trends,
            &mut old.trends,
            &now.trends,
            |t| Object::Trends(t.map(Box::new)),
        );
        c
    }
}

/// Reports the plan and rounds a store kept back for a done issue as removed
/// once the issue is no longer held out, as after a reopen, which cleared
/// them: all but those the issue has gained since, which [`issues`] put.
fn held_out(c: &mut Changes, old: &mut World, now: &World) {
    let ended: Vec<(IssueId, HeldOut)> = old
        .held_out
        .iter()
        .filter(|(id, _)| !now.held_out.contains_key(*id))
        .map(|(id, h)| (id.clone(), *h))
        .collect();
    for (id, h) in ended {
        let issue = now.issues.get(&id);
        if h.plan && issue.is_none_or(|i| i.plan.is_none()) {
            c.removed.insert(ObjectKey::Plan(id.clone()));
        }
        let has = issue.map_or(0, |i| i.reviews.len());
        for n in has..h.rounds {
            c.removed.insert(ObjectKey::Round(id.clone(), n));
        }
        old.held_out.remove(&id);
    }
}

/// Reports each issue that changed at the grain a store keeps it: the issue
/// with its time when either changed, its plan when that changed, and each
/// round that changed, came or went.
fn issues(c: &mut Changes, old: &mut World, now: &World) {
    for (id, issue) in &now.issues {
        let at = now.updated.at(id);
        let revision = now.updated.revision(id);
        let unchanged = old.updated.at(id) == at && old.updated.revision(id) == revision;
        let was = old.issues.get(id);
        if was == Some(issue) && unchanged {
            continue;
        }
        let empty = Issue {
            plan: None,
            reviews: Vec::new(),
            ..issue.clone()
        };
        let before = was.unwrap_or(&empty);
        if was.is_none() || bare(before) != bare(issue) || !unchanged {
            c.put.insert(
                ObjectKey::Issue(id.clone()),
                Object::Issue {
                    issue: bare(issue),
                    updated: at,
                    revision,
                },
            );
        }
        if before.plan != issue.plan {
            match &issue.plan {
                Some(plan) => {
                    c.put
                        .insert(ObjectKey::Plan(id.clone()), Object::Plan(plan.clone()));
                }
                None => {
                    c.removed.insert(ObjectKey::Plan(id.clone()));
                }
            }
        }
        for n in 0..before.reviews.len().max(issue.reviews.len()) {
            match (before.reviews.get(n), issue.reviews.get(n)) {
                (a, Some(b)) if a != Some(b) => {
                    c.put
                        .insert(ObjectKey::Round(id.clone(), n), Object::Round(b.clone()));
                }
                (Some(_), None) => {
                    c.removed.insert(ObjectKey::Round(id.clone(), n));
                }
                _ => {}
            }
        }
        old.issues.insert(id.clone(), issue.clone());
        old.updated.set_at(id, at);
        old.updated.set_revision(id, revision);
    }
    if old.issues.len() == now.issues.len() {
        return;
    }
    let gone: Vec<IssueId> = old
        .issues
        .keys()
        .filter(|k| !now.issues.contains_key(*k))
        .cloned()
        .collect();
    for id in gone {
        if let Some(was) = old.issues.remove(&id) {
            c.removed.insert(ObjectKey::Issue(id.clone()));
            if was.plan.is_some() {
                c.removed.insert(ObjectKey::Plan(id.clone()));
            }
            for n in 0..was.reviews.len() {
                c.removed.insert(ObjectKey::Round(id.clone(), n));
            }
        }
        old.updated.set_at(&id, None);
        old.updated.set_revision(&id, 0);
    }
}
