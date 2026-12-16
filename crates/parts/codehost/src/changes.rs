use super::{CodeHosts, Pull, PullState, feed, work};
use std::collections::{BTreeMap, BTreeSet};
use temet_work_world::{Event, Outcome, Work, World, ids::ProjectId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeRead {
    pub commits: Vec<String>,
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedRun {
    pub check: feed::Check,
    pub passed: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observed<T> {
    pub value: T,
    pub checks: Vec<ObservedRun>,
}

impl<T> From<T> for Observed<T> {
    fn from(value: T) -> Self {
        Self {
            value,
            checks: vec![],
        }
    }
}

#[derive(Default)]
pub(super) struct Reads(BTreeMap<ProjectId, Record>);

struct Record {
    stamp: feed::Stamp,
    pulls: Vec<feed::Detail>,
    runs: Vec<ObservedRun>,
}

impl Reads {
    pub fn start<'a>(world: &World, projects: impl IntoIterator<Item = &'a ProjectId>) -> Self {
        Self(
            projects
                .into_iter()
                .filter_map(|p| {
                    let stamp = world.observation(p, feed::Part::Code)?;
                    Some((
                        p.clone(),
                        Record {
                            stamp,
                            pulls: vec![],
                            runs: vec![],
                        },
                    ))
                })
                .collect(),
        )
    }

    pub fn pull(
        &mut self,
        project: &ProjectId,
        offered: feed::Offers,
        read: Observed<Pull>,
    ) -> Pull {
        let p = self.runs(project, read);
        if let Some(r) = self.0.get_mut(project) {
            let number = p.number.clone();
            let detail = match p.state {
                PullState::Open => feed::Detail::PullOpened { number },
                PullState::Closed => feed::Detail::PullClosed { number },
                PullState::Merged => feed::Detail::Merged {
                    number,
                    branch: Some(p.branch.clone()).filter(|b| !b.is_empty()),
                },
            };
            if offered.reads.contains(&detail.kind()) {
                r.pulls.push(detail);
            }
        }
        p
    }

    pub fn runs<T>(&mut self, project: &ProjectId, read: Observed<T>) -> T {
        if let Some(r) = self.0.get_mut(project) {
            r.runs.extend(read.checks);
        }
        read.value
    }

    pub fn finish(self, world: &World) -> Vec<Event> {
        let mut events = vec![];
        for (id, r) in self.0 {
            let Some(mut s) = world.sample(&id, feed::Part::Code, Some(&r.stamp)) else {
                continue;
            };
            for detail in r.pulls {
                s.code_read(detail);
            }
            for run in r.runs {
                match run.passed {
                    Some(true) => s.code_read(feed::Detail::CheckPassed(run.check)),
                    Some(false) => s.code_read(feed::Detail::CheckFailed(run.check)),
                    None => s.pending_check(&run.check),
                }
            }
            events.extend(s.finish());
        }
        events
    }
}

type Source = (String, String);

#[derive(Default)]
pub(super) struct Inbox {
    waiting: BTreeMap<Source, Vec<feed::Delivery>>,
    active: BTreeSet<Source>,
    errors: BTreeMap<Source, String>,
}

impl Inbox {
    pub fn hear(&mut self, host: &str, repo: &str, deliveries: &[feed::Delivery]) {
        if !deliveries.is_empty() {
            self.waiting
                .entry((host.into(), repo.into()))
                .or_default()
                .extend_from_slice(deliveries);
        }
    }

    pub fn problems(&self) -> impl Iterator<Item = String> + '_ {
        self.errors.iter().map(|((host, repo), e)| {
            format!("{host}/{repo}: could not read the pushed commits: {e}")
        })
    }
}

#[derive(Clone)]
pub(super) struct Compared {
    source: Source,
    projects: Vec<(ProjectId, feed::Stamp)>,
    deliveries: Vec<feed::Delivery>,
    error: Option<String>,
}

impl Compared {
    fn events(self, world: &World) -> Vec<Event> {
        let mut events = vec![];
        for (project, stamp) in self.projects {
            if let Some(mut sample) = world.sample(&project, feed::Part::Code, Some(&stamp)) {
                for d in &self.deliveries {
                    sample.delivery(d);
                }
                events.extend(sample.finish());
            }
        }
        events
    }
}

impl CodeHosts {
    pub(super) fn drain_changes(
        &mut self,
        world: &World,
        events: &mut Vec<Event>,
        work_items: &mut Vec<Work>,
    ) {
        self.inbox.errors.retain(|(host, repo), _| {
            self.followed
                .values()
                .any(|(h, r, _)| h == host && r == repo)
        });
        for (source, mut deliveries) in std::mem::take(&mut self.inbox.waiting) {
            if self.inbox.active.contains(&source) {
                self.inbox.waiting.insert(source, deliveries);
                continue;
            }
            let projects: Vec<_> = self
                .followed
                .iter()
                .filter(|(_, (host, repo, _))| host == &source.0 && repo == &source.1)
                .filter_map(|(id, _)| Some((id.clone(), world.observation(id, feed::Part::Code)?)))
                .collect();
            let Some((p, _)) = projects.first() else {
                continue;
            };
            let Ok((host, _, repo)) = self.host_for(world, p) else {
                continue;
            };
            let offered = host.changes();
            let mut ids = BTreeSet::new();
            deliveries.retain(|d| {
                offered.channel.contains(&d.detail.kind())
                    && d.detail.validate().is_ok()
                    && projects.iter().any(|(id, _)| {
                        world
                            .sample(id, feed::Part::Code, None)
                            .is_some_and(|s| s.fresh(&d.id))
                    })
                    && ids.insert(d.id.clone())
            });
            let mut comparisons = BTreeSet::new();
            let mut moves = BTreeSet::new();
            for (n, d) in deliveries.iter().enumerate() {
                if let feed::Detail::Push(push) = &d.detail
                    && !push.before.bytes().all(|b| b == b'0')
                    && moves.insert((&push.branch, &push.before, &push.after))
                    && projects.iter().any(|(id, _)| {
                        world
                            .sample(id, feed::Part::Code, None)
                            .is_some_and(|s| s.fresh(&d.id) && !s.knows_move(push))
                    })
                {
                    comparisons.insert(n);
                }
            }
            let mut batch = Compared {
                source: source.clone(),
                projects,
                deliveries,
                error: None,
            };
            if comparisons.is_empty() {
                events.extend(batch.events(world));
                continue;
            }
            self.inbox.active.insert(source);
            let mut lost = batch.clone();
            work_items.push(work(
                host.blocks(),
                async move {
                    for n in comparisons {
                        let feed::Detail::Push(push) = &mut batch.deliveries[n].detail else {
                            continue;
                        };
                        match host.compare_push(&repo, &push.before, &push.after).await {
                            Ok(range) => {
                                push.commits = range.commits;
                                push.complete = range.complete;
                            }
                            Err(e) => {
                                batch.error = Some(e.to_string());
                                push.complete = false;
                            }
                        }
                    }
                    batch
                },
                move |why| {
                    for d in &mut lost.deliveries {
                        if let feed::Detail::Push(p) = &mut d.detail {
                            p.complete = false;
                        }
                    }
                    lost.error = Some(why);
                    lost
                },
            ));
        }
    }

    pub(super) fn compared(&mut self, batch: Compared, world: &World) -> Outcome {
        self.inbox.active.remove(&batch.source);
        if let Some(why) = &batch.error {
            self.inbox.errors.insert(batch.source.clone(), why.clone());
        } else {
            self.inbox.errors.remove(&batch.source);
        }
        Outcome::Done {
            events: batch.events(world),
            effects: vec![],
        }
    }
}
