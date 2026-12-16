//! The objects the world keeps between runs, each under a key of its own, and
//! what a batch changed among them ([`Snapshot`]). A daemon starts from them
//! ([`World::from_loaded`]) instead of replaying every event.

pub use temet_work_model::objects::{AfterLoad, Changes, HeldOut, Loaded, Object, ObjectKey};
use temet_work_model::objects::{bare, each, issue_objects, single, walk};

use std::collections::BTreeMap;

use crate::activity::Activity;
use crate::ids::IssueId;
use crate::model::{Issue, Review};
use crate::world::{Updated, World};

impl World {
    /// Puts back the plan and rounds of a done issue held out of the load, from
    /// what the store's `issue` read gave, so a copy of the world can show the
    /// whole issue (`temet-work issue`). The issue stays held out.
    pub fn with_held_out(&mut self, id: &IssueId, read: Loaded) {
        let local = self.counters.local.clone();
        let Some(issue) = self.issues.get_mut(id) else {
            return;
        };
        let mut rounds = BTreeMap::new();
        for (k, o) in read.objects {
            match (k, o) {
                (ObjectKey::Plan(i), Object::Plan(plan)) if &i == id => issue.plan = Some(plan),
                (ObjectKey::Round(i, n), Object::Round(r)) if &i == id => {
                    rounds.insert(n, r);
                }
                (ObjectKey::Note(k), Object::Note(n)) if &n.issue == id => {
                    self.notes.insert(k, n);
                }
                (ObjectKey::Decision(k), Object::Decision(d)) if &d.issue == id => {
                    self.decisions.entry(k).or_insert(d);
                }
                (ObjectKey::Agent(k), Object::Agent(mut a)) if a.issue.as_ref() == Some(id) => {
                    if let Some(machine) = &local {
                        crate::naming::Naming(machine).agent(&mut a);
                    }
                    self.agents.entry(k).or_insert(a);
                }
                _ => {}
            }
        }
        if !rounds.is_empty() {
            issue.reviews = rounds.into_values().collect();
        }
        self.updated.remember(issue);
    }
}

impl World {
    /// Everything this world keeps between runs, as objects: what a store
    /// keeps, and what [`World::from_loaded`] starts a world from.
    pub fn objects(&self) -> Loaded {
        let World {
            workflow_graphs: _,
            terminals: _,
            checking: _,
            readiness_waits: _,
            summaries: _,
            plans: _,
            log: _,
            projects: _,
            tracker_asks: _,
            reads_wanted: _,
            merge_commands: _,
            areas: _,
            issues: _,
            groups: _,
            agents: _,
            folders: _,
            decisions: _,
            rules: _,
            experiments: _,
            investigations: _,
            settings: _,
            setting_revisions: _,
            mirror_revisions: _,
            mirror_marks: _,
            plain_models: _,
            project_files: _,
            history: _,
            repository_feeds: _,
            ignored_keys: _,
            milestones: _,
            updated: _,
            held: _,
            held_since: _,
            milestone_runs: _,
            warm: _,
            fork_failures: _,
            fork_runtimes: _,
            personal_schedules: _,
            schedule_runs: _,
            schedule_reports: _,
            schedule_queues: _,
            schedule_plans: _,
            schedule_zones: _,
            order_bodies: _,
            order_lists: _,
            person_stops: _,
            stopped_issues: _,
            tidy: _,
            notices: _,
            slots: _,
            legacy_slot_holders: _,
            requests: _,
            grants: _,
            active_slots: _,
            health: _,
            launches: _,
            quotas: _,
            account_folders: _,
            listings: _,
            here: _,
            variants: _,
            variant_folders: _,
            channels: _,
            writes: _,
            pending_creations: _,
            notes: _,
            workflows: _,
            steps: _,
            records: _,
            record_tops: _,
            texts: _,
            leases: _,
            client_leases: _,
            lease_terms: _,
            gone: _,
            applied: _,
            activity: _,
            catalog: _,
            input_checks: _,
            addresses: _,
            clone_addresses: _,
            readers: _,
            worktrees: _,
            daemon_host: _,
            listed_agents: _,
            readings: _,
            usage_programs: _,
            disk_limits: _,
            reads_issue_branches: _,
            branch_holds: _,
            disk_free: _,
            tree_sizes: _,
            sign_in_programs: _,
            clock: _,
            claims: _,
            links_made: _,
            held_out: _,
            counters: _,
            case_projects: _,
            cases: _,
            handovers: _,
            analyses: _,
            offerings: _,
            falls: _,
            trends: _,
            instruction_rules: _,
            cost_runtimes: _,
            native_agents: _,
            takes_lessons: _,
            takes_replays: _,
            takes_stage_checks: _,
            offering_checks: _,
            gathered: _,
            unheld_paths: _,
        } = self;
        let mut o = BTreeMap::new();
        o.insert(
            ObjectKey::SummaryBudget,
            Object::SummaryBudget(self.summaries.budget.clone()),
        );
        each(&self.summaries.bodies, &mut o, |k, v| {
            (
                ObjectKey::SummaryBody(k.clone()),
                Object::SummaryBody(v.clone()),
            )
        });
        each(&self.summaries.inputs, &mut o, |k, v| {
            (
                ObjectKey::SummaryInput(k.clone()),
                Object::SummaryInput(v.clone()),
            )
        });
        each(&self.summaries.history, &mut o, |k, v| {
            (
                ObjectKey::SummaryHistory(k.clone()),
                Object::SummaryHistory(v.clone()),
            )
        });
        o.insert(ObjectKey::Log, Object::Log(self.log.clone()));
        o.insert(ObjectKey::Held, Object::Held(self.held));
        o.insert(ObjectKey::HeldSince, Object::HeldSince(self.held_since));
        o.insert(ObjectKey::Applied, Object::Applied(self.applied));
        o.insert(ObjectKey::Counters, Object::Counters(self.counters.clone()));
        o.insert(
            ObjectKey::PlainModels,
            Object::PlainModels(self.plain_models.clone()),
        );
        o.insert(ObjectKey::AsOf, Object::AsOf(self.activity.as_of_ms()));
        each(&self.projects, &mut o, |k, v| {
            (ObjectKey::Project(k.clone()), Object::Project(v.clone()))
        });
        each(&self.gone, &mut o, |k, v| {
            (ObjectKey::Gone(k.clone()), Object::Gone(v.clone()))
        });
        each(&self.areas, &mut o, |k, v| {
            (ObjectKey::Area(k.clone()), Object::Area(v.clone()))
        });
        each(&self.history, &mut o, |k, v| {
            (ObjectKey::Merge(k.clone()), Object::Merge(v.clone()))
        });
        each(&self.repository_feeds, &mut o, |k, v| {
            (
                ObjectKey::RepositoryFeed(k.clone()),
                Object::RepositoryFeed(v.clone()),
            )
        });
        each(&self.project_files, &mut o, |k, v| {
            (
                ObjectKey::ProjectFile(k.clone()),
                Object::ProjectFile(v.clone()),
            )
        });
        each(&self.milestones, &mut o, |k, v| {
            (
                ObjectKey::Milestones(k.clone()),
                Object::Milestones(v.clone()),
            )
        });
        each(&self.channels, &mut o, |k, v| {
            (ObjectKey::Channel(k.clone()), Object::Channel(*v))
        });
        each(&self.fork_failures, &mut o, |i, v| {
            (
                ObjectKey::ForkFailures(i.clone()),
                Object::ForkFailures(v.clone()),
            )
        });
        each(&self.warm, &mut o, |(p, stage), v| {
            (
                ObjectKey::Warm(p.clone(), stage.clone()),
                Object::Warm(Box::new(v.clone())),
            )
        });
        each(&self.milestone_runs, &mut o, |(p, m), v| {
            (
                ObjectKey::MilestoneRun(p.clone(), m.clone()),
                Object::MilestoneRun(v.clone()),
            )
        });
        for (id, issue) in &self.issues {
            issue_objects(
                id,
                issue,
                self.updated.at(id),
                self.updated.revision(id),
                &mut o,
            );
        }
        each(&self.stopped_issues, &mut o, |k, v| {
            (
                ObjectKey::StoppedIssue(k.clone()),
                Object::StoppedIssue(v.clone()),
            )
        });
        each(&self.notices, &mut o, |k, v| {
            (ObjectKey::Notices(k.clone()), Object::Notices(v.clone()))
        });
        each(&self.tidy, &mut o, |k, v| {
            (ObjectKey::Tidy(k.clone()), Object::Tidy(v.clone()))
        });
        each(&self.slots, &mut o, |k, v| {
            (
                ObjectKey::MachineSlots(k.clone()),
                Object::MachineSlots(v.clone()),
            )
        });
        each(&self.requests, &mut o, |k, v| {
            (ObjectKey::SlotRequest(k.clone()), Object::SlotRequest(*v))
        });
        each(&self.grants, &mut o, |k, v| {
            (ObjectKey::SlotGrant(k.clone()), Object::SlotGrant(*v))
        });
        each(&self.legacy_slot_holders, &mut o, |k, v| {
            (
                ObjectKey::SlotHolder(k.clone()),
                Object::SlotHolder(v.clone()),
            )
        });
        each(&self.launches, &mut o, |k, v| {
            (ObjectKey::Launches(k.clone()), Object::Launches(v.clone()))
        });
        each(&self.quotas, &mut o, |k, v| {
            (ObjectKey::Quota(k.clone()), Object::Quota(v.clone()))
        });
        each(&self.health, &mut o, |k, v| {
            (ObjectKey::Health(k.clone()), Object::Health(v.clone()))
        });
        each(&self.account_folders, &mut o, |k, v| {
            (ObjectKey::Account(k.clone()), Object::Account(v.clone()))
        });
        each(&self.listings, &mut o, |k, v| {
            (
                ObjectKey::Listing(k.clone()),
                Object::Listing(Box::new(v.clone())),
            )
        });
        each(&self.personal_schedules, &mut o, |p, v| {
            (
                ObjectKey::PersonalSchedules(p.clone()),
                Object::PersonalSchedules(v.clone()),
            )
        });
        each(&self.schedule_runs, &mut o, |(p, id), v| {
            (
                ObjectKey::ScheduleRun(p.clone(), *id),
                Object::ScheduleRun(Box::new(v.clone())),
            )
        });
        each(&self.schedule_reports, &mut o, |(p, name, to), v| {
            (
                ObjectKey::ScheduleReport(p.clone(), name.clone(), to.clone()),
                Object::ScheduleReport(Box::new(v.clone())),
            )
        });
        each(&self.schedule_queues, &mut o, |p, v| {
            (
                ObjectKey::ScheduleQueue(p.clone()),
                Object::ScheduleQueue(v.clone()),
            )
        });
        each(&self.variants, &mut o, |k, v| {
            (ObjectKey::Variant(k.clone()), Object::Variant(v.clone()))
        });
        each(&self.groups, &mut o, |k, v| {
            (ObjectKey::Group(k.clone()), Object::Group(v.clone()))
        });
        each(&self.investigations, &mut o, |k, v| {
            (
                ObjectKey::Investigation(k.clone()),
                Object::Investigation(v.clone()),
            )
        });
        each(&self.agents, &mut o, |k, v| {
            (ObjectKey::Agent(k.clone()), Object::Agent(v.clone()))
        });
        each(self.activity.tracks(), &mut o, |k, v| {
            (ObjectKey::Activity(k.clone()), Object::Activity(v.clone()))
        });
        each(&self.person_stops, &mut o, |k, v| {
            (ObjectKey::PersonStop(k.clone()), Object::PersonStop(*v))
        });
        each(&self.folders, &mut o, |k, v| {
            (ObjectKey::Folder(k.clone()), Object::Folder(v.clone()))
        });
        each(&self.decisions, &mut o, |k, v| {
            (ObjectKey::Decision(*k), Object::Decision(v.clone()))
        });
        each(&self.rules, &mut o, |k, v| {
            (ObjectKey::Rule(*k), Object::Rule(v.clone()))
        });
        each(&self.experiments, &mut o, |k, v| {
            (
                ObjectKey::Experiment(*k),
                Object::Experiment(Box::new(v.clone())),
            )
        });
        each(&self.settings, &mut o, |k, v| {
            (ObjectKey::Setting(k.clone()), Object::Setting(v.clone()))
        });
        each(&self.setting_revisions, &mut o, |k, v| {
            (
                ObjectKey::SettingRevision(k.clone()),
                Object::SettingRevision(*v),
            )
        });
        each(&self.mirror_revisions, &mut o, |k, v| {
            (
                ObjectKey::MirrorRevision(k.clone()),
                Object::MirrorRevision(*v),
            )
        });
        each(&self.writes, &mut o, |k, v| {
            (ObjectKey::Write(k.clone()), Object::Write(v.clone()))
        });
        each(&self.notes, &mut o, |k, v| {
            (ObjectKey::Note(k.clone()), Object::Note(v.clone()))
        });
        each(&self.workflows, &mut o, |k, v| {
            (ObjectKey::Workflow(k.clone()), Object::Workflow(v.clone()))
        });
        each(&self.steps, &mut o, |(i, n), v| {
            (ObjectKey::Step(i.clone(), *n), Object::Step(v.clone()))
        });
        each(&self.records, &mut o, |(p, k, key), v| {
            let mut record = v.clone();
            if k == crate::records::ORDER_KIND
                && let Some((version, body)) = self.order_bodies.get(&(p.clone(), key.clone()))
                && *version == record.version
            {
                record.body = Some(body.clone());
            }
            (
                ObjectKey::Record(p.clone(), k.clone(), key.clone()),
                Object::Record(record),
            )
        });
        each(&self.record_tops, &mut o, |p, v| {
            (ObjectKey::RecordTop(p.clone()), Object::RecordTop(*v))
        });
        each(&self.texts, &mut o, |(p, key), v| {
            (
                ObjectKey::Text(p.clone(), key.clone()),
                Object::Text(v.clone()),
            )
        });
        each(&self.client_leases, &mut o, |(p, kind, key), v| {
            (
                ObjectKey::Lease(p.clone(), kind.clone(), key.clone()),
                Object::Lease(v.clone()),
            )
        });
        each(&self.case_projects, &mut o, |p, v| {
            (
                ObjectKey::CaseProject(p.clone()),
                Object::CaseProject(v.clone()),
            )
        });
        each(&self.cases, &mut o, |(p, k), v| {
            (
                ObjectKey::Case(p.clone(), k.clone()),
                Object::Case(v.clone()),
            )
        });
        each(&self.analyses, &mut o, |k, v| {
            (ObjectKey::Analysis(k.clone()), Object::Analysis(v.clone()))
        });
        each(&self.offerings, &mut o, |k, v| {
            (
                ObjectKey::Offering(*k),
                Object::Offering(Box::new(v.clone())),
            )
        });
        each(&self.falls, &mut o, |k, v| {
            (ObjectKey::Fall(k.clone()), Object::Fall(v.clone()))
        });
        if let Some(t) = &self.trends {
            o.insert(ObjectKey::Trends, Object::Trends(Some(Box::new(t.clone()))));
        }
        Loaded {
            objects: o,
            held_out: BTreeMap::new(),
            after: AfterLoad::default(),
        }
    }

    /// A world started from what a store kept, holding `catalog`, the build's
    /// offer for the settings that name a service. What no event carries is
    /// left empty.
    pub fn from_loaded(loaded: Loaded, catalog: BTreeMap<String, crate::settings::Choice>) -> Self {
        let mut w = World {
            catalog,
            held_out: loaded.held_out,
            ..World::default()
        };
        let mut revisions = BTreeMap::new();
        let mut times = BTreeMap::new();
        let mut plans = BTreeMap::new();
        let mut rounds: BTreeMap<IssueId, BTreeMap<usize, Review>> = BTreeMap::new();
        let mut as_of = None;
        let mut tracks = BTreeMap::new();
        for (key, object) in loaded.objects {
            match (key, object) {
                (ObjectKey::Notices(k), Object::Notices(v)) => {
                    w.notices.insert(k, v);
                }
                (ObjectKey::Tidy(k), Object::Tidy(v)) => {
                    w.tidy.insert(k, v);
                }
                (ObjectKey::SummaryBudget, Object::SummaryBudget(v)) => w.summaries.budget = v,
                (ObjectKey::SummaryBody(k), Object::SummaryBody(v)) => {
                    w.summaries.bodies.insert(k, v);
                }
                (ObjectKey::SummaryInput(k), Object::SummaryInput(v)) => {
                    w.summaries.inputs.insert(k, v);
                }
                (ObjectKey::SummaryHistory(k), Object::SummaryHistory(v)) => {
                    w.summaries.history.insert(k, v);
                }
                (ObjectKey::Log, Object::Log(v)) => w.log = v,
                (ObjectKey::Held, Object::Held(v)) => w.held = v,
                (ObjectKey::HeldSince, Object::HeldSince(v)) => w.held_since = v,
                (ObjectKey::Applied, Object::Applied(v)) => w.applied = v,
                (ObjectKey::Counters, Object::Counters(v)) => w.counters = v,
                (ObjectKey::PlainModels, Object::PlainModels(v)) => w.plain_models = v,
                (ObjectKey::AsOf, Object::AsOf(v)) => as_of = v,
                (ObjectKey::Project(k), Object::Project(v)) => {
                    w.projects.insert(k, v);
                }
                (ObjectKey::Gone(k), Object::Gone(v)) => {
                    w.gone.insert(k, v);
                }
                (ObjectKey::Area(k), Object::Area(v)) => {
                    w.areas.insert(k, v);
                }
                (ObjectKey::Merge(k), Object::Merge(v)) => {
                    w.history.insert(k, v);
                }
                (ObjectKey::RepositoryFeed(k), Object::RepositoryFeed(v)) => {
                    w.repository_feeds.insert(k, v);
                }
                (ObjectKey::ProjectFile(k), Object::ProjectFile(v)) => {
                    w.project_files.insert(k, v);
                }
                (ObjectKey::Milestones(k), Object::Milestones(v)) => {
                    w.milestones.insert(k, v);
                }
                (ObjectKey::Channel(k), Object::Channel(v)) => {
                    w.channels.insert(k, v);
                }
                (ObjectKey::ForkFailures(i), Object::ForkFailures(v)) => {
                    w.fork_failures.insert(i, v);
                }
                (ObjectKey::Warm(p, stage), Object::Warm(v)) => {
                    w.warm.insert((p, stage), *v);
                }
                (ObjectKey::MilestoneRun(p, m), Object::MilestoneRun(v)) => {
                    w.milestone_runs.insert((p, m), v);
                }
                (
                    ObjectKey::Issue(k),
                    Object::Issue {
                        issue,
                        updated,
                        revision,
                    },
                ) => {
                    if revision != 0 {
                        revisions.insert(k.clone(), revision);
                    }
                    if let Some(at) = updated {
                        times.insert(k.clone(), at);
                    }
                    w.issues.insert(k, issue);
                }
                (ObjectKey::Plan(k), Object::Plan(v)) => {
                    plans.insert(k, v);
                }
                (ObjectKey::Round(k, n), Object::Round(v)) => {
                    rounds.entry(k).or_default().insert(n, v);
                }
                (ObjectKey::StoppedIssue(k), Object::StoppedIssue(v)) => {
                    w.stopped_issues.insert(k, v);
                }
                (ObjectKey::MachineSlots(k), Object::MachineSlots(v)) => {
                    if let Some(n) = v.disk_free_min {
                        w.disk_limits.insert(k.clone(), n);
                    }
                    w.slots.insert(k, v);
                }
                (ObjectKey::SlotRequest(k), Object::SlotRequest(v)) => {
                    w.requests.insert(k, v);
                }
                (ObjectKey::SlotGrant(k), Object::SlotGrant(v)) => {
                    w.grants.insert(k, v);
                }
                (ObjectKey::SlotHolder(k), Object::SlotHolder(v)) => {
                    w.legacy_slot_holders.insert(k, v);
                }
                (ObjectKey::Launches(k), Object::Launches(v)) => {
                    w.launches.insert(k, v);
                }
                (ObjectKey::Quota(k), Object::Quota(v)) => {
                    w.quotas.insert(k, v);
                }
                (ObjectKey::Health(k), Object::Health(v)) => {
                    w.health.insert(k, v);
                }
                (ObjectKey::Account(k), Object::Account(v)) => {
                    w.account_folders.insert(k, v);
                }
                (ObjectKey::Listing(k), Object::Listing(v)) => {
                    w.listings.insert(k, *v);
                }
                (ObjectKey::PersonalSchedules(p), Object::PersonalSchedules(v)) => {
                    w.personal_schedules.insert(p, v);
                }
                (ObjectKey::ScheduleRun(p, id), Object::ScheduleRun(v)) => {
                    w.schedule_runs.insert((p, id), *v);
                }
                (ObjectKey::ScheduleReport(p, name, to), Object::ScheduleReport(v)) => {
                    w.schedule_reports.insert((p, name, to), *v);
                }
                (ObjectKey::ScheduleQueue(p), Object::ScheduleQueue(v)) => {
                    w.schedule_queues.insert(p, v);
                }
                (ObjectKey::Variant(k), Object::Variant(v)) => {
                    w.variants.insert(k, v);
                }
                (ObjectKey::Group(k), Object::Group(v)) => {
                    w.groups.insert(k, v);
                }
                (ObjectKey::Investigation(k), Object::Investigation(v)) => {
                    w.investigations.insert(k, v);
                }
                (ObjectKey::Agent(k), Object::Agent(v)) => {
                    w.agents.insert(k, v);
                }
                (ObjectKey::Activity(k), Object::Activity(v)) => {
                    tracks.insert(k, v);
                }
                (ObjectKey::PersonStop(k), Object::PersonStop(v)) => {
                    w.person_stops.insert(k, v);
                }
                (ObjectKey::Folder(k), Object::Folder(v)) => {
                    w.folders.insert(k, v);
                }
                (ObjectKey::Decision(k), Object::Decision(v)) => {
                    w.decisions.insert(k, v);
                }
                (ObjectKey::Rule(k), Object::Rule(v)) => {
                    w.rules.insert(k, v);
                }
                (ObjectKey::Experiment(k), Object::Experiment(v)) => {
                    w.experiments.insert(k, *v);
                }
                (ObjectKey::Setting(k), Object::Setting(v)) => {
                    w.settings.insert(k, v);
                }
                (ObjectKey::SettingRevision(k), Object::SettingRevision(v)) => {
                    w.setting_revisions.insert(k, v);
                }
                (ObjectKey::MirrorRevision(k), Object::MirrorRevision(v)) => {
                    w.mirror_revisions.insert(k, v);
                }
                (ObjectKey::Write(k), Object::Write(v)) => {
                    if v.progress == crate::write::Progress::Pending && v.write.compound() {
                        w.pending_creations.insert(k.clone());
                    }
                    w.writes.insert(k, v);
                }
                (ObjectKey::Note(k), Object::Note(v)) => {
                    w.notes.insert(k, v);
                }
                (ObjectKey::Workflow(k), Object::Workflow(v)) => {
                    w.index_workflow_graph(&v);
                    w.workflows.insert(k, v);
                }
                (ObjectKey::Step(i, n), Object::Step(v)) => {
                    w.steps.insert((i, n), v);
                }
                (ObjectKey::Record(p, k, key), Object::Record(v)) => {
                    w.keep_order_list(&v);
                    w.records
                        .insert((p, k, key), crate::records::Record { body: None, ..v });
                }
                (ObjectKey::RecordTop(p), Object::RecordTop(v)) => {
                    w.record_tops.insert(p, v);
                }
                (ObjectKey::Text(p, key), Object::Text(v)) => {
                    w.texts
                        .insert((p, key), crate::records::Text { text: None, ..v });
                }
                (ObjectKey::Lease(p, kind, key), Object::Lease(v)) => {
                    w.client_leases.insert((p, kind, key), v);
                }
                (ObjectKey::CaseProject(p), Object::CaseProject(v)) => {
                    w.case_projects.insert(p, v);
                }
                (ObjectKey::Case(p, k), Object::Case(v)) => {
                    w.cases.insert((p, k), v);
                }
                (ObjectKey::Analysis(k), Object::Analysis(v)) => {
                    w.analyses.insert(k, v);
                }
                (ObjectKey::Offering(k), Object::Offering(v)) => {
                    w.offerings.insert(k, *v);
                }
                (ObjectKey::Fall(k), Object::Fall(v)) => {
                    w.falls.insert(k, v);
                }
                (ObjectKey::Trends, Object::Trends(v)) => {
                    w.trends = v.map(|t| *t);
                }
                _ => {}
            }
        }
        if let Some(machine) = w.counters.local.clone() {
            w.name_local(&machine);
        }
        for (id, plan) in plans {
            if let Some(issue) = w.issues.get_mut(&id) {
                issue.plan = Some(plan);
            }
        }
        for (id, kept) in rounds {
            if let Some(issue) = w.issues.get_mut(&id) {
                issue.reviews = kept.into_values().collect();
            }
        }
        w.updated = Updated::restore(times, revisions, &w.issues);
        w.activity = Activity::restore(as_of, tracks);
        w.index_leases();
        w.index_client_leases();
        for project in w.projects.keys().cloned().collect::<Vec<_>>() {
            w.index_merge_command(&project);
            w.recover_after_merge(&project);
            w.schedule_inputs(&project, 0);
        }
        w.rebuild_plans();
        w.settle_merge_checks(&mut Vec::new());
        w.index_summaries();
        w
    }
}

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
