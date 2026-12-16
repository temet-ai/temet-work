//! What a schedule's run reports, the comment that carries the report, and the
//! issues and pull requests the run made.

pub(crate) use temet_work_model::schedule_report::SKEW_MS;
use temet_work_model::schedule_report::escaped;
pub use temet_work_model::schedule_report::{
    COMMENT_BYTES, Call, Comment, Conversation, Delivered, Delivery, Ended, FakeThreads, Fault,
    Finder, Item, Link, Look, Made, Order, PAGE, PAGES, Past, Place, Recent, ReportKey, Sent,
    Source, TextOf, has_line, made_marker,
};

use crate::ids::ProjectId;
use crate::notice::RunOutcome;
use crate::schedule::{Change, Diagnostic, ResultOfRun};
use crate::schedule_run::{Execution, Phase};
use crate::{Due, Event, Outcome, Stream, Work, World};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub mod fake;

/// How long after its end a run's issues and pull requests are still looked for.
pub const WINDOW_MS: u64 = 86_400_000;
/// How long after it is asked for a delivery may still begin a write.
pub const WRITE_MS: u64 = 60_000;
/// When a delivery's last write has ended, whatever became of its answer.
pub const SENT_MS: u64 = 180_000;

fn report_marker(project: &ProjectId, name: &str) -> String {
    format!(
        "<!-- temet-work:report project={} schedule={} -->",
        escaped(&project.0),
        escaped(name)
    )
}

fn run_marker(run: &str) -> String {
    format!("<!-- temet-work:run {run} -->")
}

/// What is next for a project's comments.
#[derive(Debug, Default)]
pub struct Orders {
    pub orders: Vec<Order>,
    /// The end of each delivery that cannot begin.
    pub events: Vec<Event>,
    pub next_ms: Option<u64>,
}

/// A part's deliveries under way.
#[derive(Default)]
pub struct Deliveries {
    pub texts: Option<TextOf>,
    live: BTreeMap<ReportKey, Arc<AtomicBool>>,
}

impl Deliveries {
    /// Adds the deliveries that begin now to `due`. `reach` gives the conversations of a
    /// service by its id.
    pub fn due(
        &mut self,
        world: &World,
        pull: bool,
        now: u64,
        reach: impl Fn(&str) -> Option<Arc<dyn Conversation>>,
        due: &mut Due,
    ) {
        let Orders {
            orders,
            events,
            next_ms,
        } = world.report_orders(pull, now);
        due.events.extend(events);
        due.next_ms = due.next_ms.into_iter().chain(next_ms).min();
        for order in orders {
            due.events.push(order.event());
            let Some(on) = reach(&order.place.source.service) else {
                let why = format!("no {} in this build", order.place.source.service);
                due.events.push(order.ended(Delivered::Refused(why.into())));
                continue;
            };
            let live = Arc::new(AtomicBool::new(true));
            self.live.insert(order.key.clone(), Arc::clone(&live));
            let (texts, lost) = (self.texts.clone(), (order.clone(), Arc::clone(&live)));
            let asked = std::time::Instant::now();
            due.work.push(Work::blocking_or(
                move || {
                    let may = || {
                        live.load(Ordering::Acquire)
                            && asked.elapsed() < std::time::Duration::from_millis(WRITE_MS)
                    };
                    let outcome = crate::work::block_on(order.deliver(&*on, texts.as_ref(), &may));
                    Ended {
                        order,
                        outcome,
                        live,
                    }
                },
                move |why| Ended {
                    order: lost.0,
                    outcome: Delivered::Unsure(why.into()),
                    live: lost.1,
                },
            ));
        }
    }

    /// Takes the end of a delivery, unless another has begun in its place.
    pub fn settled(&mut self, ended: Ended, world: &World) -> Outcome {
        let key = &ended.order.key;
        let current = self
            .live
            .get(key)
            .is_some_and(|live| Arc::ptr_eq(live, &ended.live));
        let event = if current {
            self.live.remove(key);
            world.report_ended(&ended.order, ended.outcome)
        } else {
            None
        };
        Outcome::Done {
            events: event.into_iter().collect(),
            effects: Vec::new(),
        }
    }

    /// Stops the deliveries of projects this daemon no longer decides for.
    pub fn claims_changed(&mut self, world: &World) {
        self.live.retain(|key, live| {
            let held = world.decides(&Stream::Project(key.0.clone()));
            if !held {
                live.store(false, Ordering::Release);
            }
            held
        });
    }
}

impl World {
    /// The project's source of issues, or of pull requests, when it has one.
    pub fn schedule_source(&self, p: &ProjectId, pull: bool) -> Option<Source> {
        let project = self.projects.get(p)?;
        let (service, name) = if pull {
            (&project.code_host, &project.repo)
        } else {
            (&project.tracker, &project.name)
        };
        (!service.is_empty() && !name.is_empty()).then(|| Source {
            pull,
            service: service.clone(),
            name: name.clone(),
        })
    }

    /// Where the run's report goes: the issue its schedule names, or the issue or
    /// pull request of the last change that started it.
    pub(crate) fn report_place(&self, p: &ProjectId, run: &crate::schedule::Run) -> Option<Place> {
        let (pull, key) = match run.work.option("report_on")? {
            "event" => run.input.payload.as_ref()?.event.detail.subject()?,
            named => (false, named.strip_prefix("issue:")?),
        };
        Some(Place {
            source: self.schedule_source(p, pull)?,
            key: key.to_owned(),
        })
    }

    fn look(&self, p: &ProjectId, runs: Vec<(String, u64, u64)>) -> Look {
        Look {
            sources: [false, true]
                .into_iter()
                .filter_map(|pull| self.schedule_source(p, pull))
                .collect(),
            runs,
        }
    }

    /// The look for what earlier runs of the schedule of `e` made, empty with no such run.
    pub fn look_before(&self, e: &Execution, now: u64) -> Look {
        let p = &e.window.project;
        let runs = self
            .schedule_queues
            .get(p)
            .into_iter()
            .flat_map(|q| q.recent.values())
            .filter(|r| r.name == e.run.name && now < r.to_ms.saturating_add(WINDOW_MS))
            .map(|r| (made_marker(p, &r.name, &r.run), r.from_ms, r.to_ms))
            .chain(
                self.schedule_runs
                    .values()
                    .filter(|r| {
                        &r.window.project == p
                            && r.run.name == e.run.name
                            && r.run.id < e.run.id
                            && r.result.is_none()
                    })
                    .filter_map(|r| Some((r.marker(), r.started_ms?, now))),
            )
            .collect();
        self.look(p, runs)
    }

    /// The look for what the ended run `e` made.
    pub fn look_after(&self, e: &Execution) -> Look {
        let runs = e
            .started_ms
            .zip(e.ended_ms)
            .map(|(from, to)| (e.marker(), from, to));
        self.look(&e.window.project, runs.into_iter().collect())
    }

    /// `made` with the address of each entry, for those of a source the project still has.
    pub fn linked(&self, p: &ProjectId, mut made: Made) -> Made {
        let at = self.addresses.get(p);
        for link in &mut made.links {
            let place = &link.place;
            if self.schedule_source(p, place.source.pull).as_ref() == Some(&place.source) {
                let template = at.and_then(|a| {
                    if place.source.pull {
                        a.pull.as_ref()
                    } else {
                        a.issue.as_ref()
                    }
                });
                link.url = template
                    .filter(|t| t.starts_with("https://") || t.starts_with("http://"))
                    .map(|t| t.replace("{}", &place.key));
            }
        }
        made
    }

    /// The deliveries this daemon begins now for issues, or for pull requests.
    pub fn report_orders(&self, pull: bool, now: u64) -> Orders {
        let mut out = Orders::default();
        for (key, d) in &self.schedule_reports {
            if d.place.source.pull != pull
                || (d.sent.is_none() && !d.pending(d.wanted))
                || !self.decides(&Stream::Project(key.0.clone()))
                || self.projects.get(&key.0).is_none_or(|p| p.leaving)
            {
                continue;
            }
            if let Some(sent) = d.sent.as_ref().filter(|s| now < s.until_ms) {
                out.next_ms = Some(out.next_ms.map_or(sent.until_ms, |n| n.min(sent.until_ms)));
                continue;
            }
            let Some(e) = self.schedule_runs.get(&(key.0.clone(), d.wanted)) else {
                continue;
            };
            let order = Order {
                key: key.clone(),
                sent: Sent {
                    run: d.wanted,
                    until_ms: now.saturating_add(SENT_MS),
                    again: d.sent.is_some(),
                },
                place: d.place.clone(),
                comment: d.comment.clone(),
                unsure: d.unsure,
                absent: d.absent,
                text_key: e.report_key(),
                head: e.head(),
                marker: report_marker(&key.0, &key.1),
                run_marker: run_marker(&e.id),
            };
            if self.schedule_source(&key.0, pull).as_ref() == Some(&d.place.source) {
                out.orders.push(order);
            } else {
                out.events.push(order.event());
                out.events.push(
                    order.ended(Delivered::Refused(
                        format!(
                            "{} {} is of a source {} no longer has",
                            d.place.word(),
                            d.place.key,
                            key.0
                        )
                        .into(),
                    )),
                );
            }
        }
        out
    }

    /// The event for how a delivery ended, when this daemon still waits for it.
    pub fn report_ended(&self, order: &Order, outcome: Delivered) -> Option<Event> {
        (self.decides(&Stream::Project(order.key.0.clone()))
            && self
                .schedule_reports
                .get(&order.key)
                .is_some_and(|d| d.sent.as_ref() == Some(&order.sent)))
        .then(|| order.ended(outcome))
    }

    fn want_report(&mut self, p: &ProjectId, run: u64) {
        let Some(e) = self.schedule_runs.get(&(p.clone(), run)) else {
            return;
        };
        let (
            Some(place),
            Some(ResultOfRun::Passed | ResultOfRun::Skipped(_) | ResultOfRun::Failed(_)),
        ) = (&e.report_on, &e.result)
        else {
            return;
        };
        let d = self
            .schedule_reports
            .entry((p.clone(), e.run.name.clone(), place.digest()))
            .or_insert_with(|| Delivery {
                place: place.clone(),
                comment: None,
                wanted: run,
                settled: 0,
                failed: 0,
                sent: None,
                unsure: false,
                absent: false,
                problem: None,
            });
        d.wanted = d.wanted.max(run);
    }

    /// Applies what a schedule's reports and kept runs change, before its queue does.
    pub(crate) fn apply_report(&mut self, p: &ProjectId, name: &str, at: u64, change: &Change) {
        match change {
            Change::Finished { id, .. } => {
                let Some(e) = self.schedule_runs.get(&(p.clone(), *id)) else {
                    return;
                };
                let (looking, past) = (
                    e.looking,
                    e.started_ms.map(|from_ms| Past {
                        name: name.to_owned(),
                        run: e.id.clone(),
                        from_ms,
                        to_ms: e.ended_ms.unwrap_or(at),
                    }),
                );
                if let Some(q) = self.schedule_queues.get_mut(p) {
                    q.recent
                        .retain(|_, r| at < r.to_ms.saturating_add(WINDOW_MS));
                    q.recent.extend(past.map(|r| (*id, r)));
                }
                if !looking {
                    self.want_report(p, *id);
                }
            }
            Change::Made { id, made } => {
                let Some(e) = self.schedule_runs.get_mut(&(p.clone(), *id)) else {
                    return;
                };
                if std::mem::take(&mut e.looking) {
                    e.made = Some(made.clone());
                    self.want_report(p, *id);
                }
            }
            Change::Sending { to, sent } => {
                let key = (p.clone(), name.to_owned(), to.clone());
                if let Some(d) = self.schedule_reports.get_mut(&key)
                    && d.wanted == sent.run
                {
                    d.unsure |= d.comment.is_none() && d.sent.is_some();
                    d.sent = Some(sent.clone());
                }
            }
            Change::Sent { to, sent, outcome } => {
                let key = (p.clone(), name.to_owned(), to.clone());
                let Some(d) = self
                    .schedule_reports
                    .get_mut(&key)
                    .filter(|d| d.sent.as_ref() == Some(sent))
                else {
                    return;
                };
                let problem = match outcome {
                    Delivered::Kept(id) => {
                        d.comment = Some(id.clone());
                        (d.settled, d.sent) = (sent.run, None);
                        (d.unsure, d.absent) = (false, false);
                        None
                    }
                    Delivered::Unsure(why) => {
                        d.unsure |= d.comment.is_none();
                        if sent.again {
                            (d.failed, d.sent) = (sent.run, None);
                        }
                        Some(why.clone())
                    }
                    Delivered::Refused(why) => {
                        (d.failed, d.sent) = (sent.run, None);
                        Some(why.clone())
                    }
                    Delivered::Absent => {
                        (d.failed, d.sent, d.absent) = (sent.run, None, true);
                        Some(
                            format!(
                                "a comment on {} {} may have been made, and none was found",
                                d.place.word(),
                                d.place.key
                            )
                            .into(),
                        )
                    }
                };
                d.problem = problem;
            }
            Change::Pruned { runs } => self.prune(p, name, runs),
            _ => {}
        }
    }

    fn prune(&mut self, p: &ProjectId, name: &str, runs: &[u64]) {
        for id in runs {
            let Some(e) = self.schedule_runs.remove(&(p.clone(), *id)) else {
                continue;
            };
            for key in e.texts() {
                self.texts.remove(&(p.clone(), key.clone()));
            }
            if let Some(entry) = self
                .schedule_queues
                .get_mut(p)
                .and_then(|q| q.entries.get_mut(name))
            {
                entry.keep_place(&e);
                entry.went_wrong.remove(id);
            }
        }
    }

    /// The runs of `p`, or of every project, that went wrong and that none has set right.
    pub(crate) fn runs_gone_wrong(&self, p: Option<&ProjectId>) -> BTreeSet<(ProjectId, u64)> {
        let entries = |(p, q): (&ProjectId, &crate::schedule::Queue)| {
            let runs = q.entries.values().flat_map(|e| &e.went_wrong);
            runs.map(|run| (p.clone(), *run)).collect::<Vec<_>>()
        };
        self.schedule_queues
            .iter()
            .filter(|(of, _)| p.is_none_or(|p| p == *of))
            .flat_map(entries)
            .collect()
    }

    /// The run that went wrong by `change`, now applied, and what its notice says.
    pub(crate) fn run_gone_wrong(
        &self,
        p: &ProjectId,
        name: &str,
        change: &Change,
    ) -> Option<(u64, RunOutcome, String)> {
        let queue = self.schedule_queues.get(p)?;
        let wrong = &queue.entries.get(name)?.went_wrong;
        let (id, outcome, text) = match change {
            Change::Finished { id, result } => {
                let text = match result {
                    ResultOfRun::Passed | ResultOfRun::Skipped(_) => return None,
                    ResultOfRun::Failed(why) => format!("failed: {}", why.text()),
                    ResultOfRun::Refused(why) => format!("could not start: {}", why.text()),
                    ResultOfRun::Unavailable => "could not start: no part runs it".into(),
                };
                (*id, RunOutcome::Failed, text)
            }
            Change::Elapsed {
                missed: Some(missed),
                ..
            } => (
                queue.serial,
                RunOutcome::Missed,
                format!("missed {}", missed.words()),
            ),
            _ => return None,
        };
        wrong
            .contains(&id)
            .then(|| (id, outcome, format!("schedule {name} of {p} {text}")))
    }

    /// The text keys of the runs a prune takes away.
    pub(crate) fn pruned_texts(&self, p: &ProjectId, runs: &[u64]) -> Vec<String> {
        runs.iter()
            .filter_map(|id| self.schedule_runs.get(&(p.clone(), *id)))
            .flat_map(|e| e.texts().cloned())
            .collect()
    }

    /// The event that removes a schedule's oldest ended runs past the number it keeps.
    pub(crate) fn schedule_prune(&self, p: &ProjectId, name: &str) -> Option<Event> {
        if !self.decides(&Stream::Project(p.clone())) {
            return None;
        }
        let keep = self
            .schedule_plans
            .get(p)
            .and_then(|plan| plan.entries.get(name))
            .map(|d| d.schedule.work.keep())?;
        let entry = self
            .schedule_queues
            .get(p)
            .and_then(|q| q.entries.get(name));
        let awaited = |id: u64| {
            entry
                .and_then(|e| e.waiting.as_ref())
                .is_some_and(|w| w.causes.contains(&crate::schedule::Cause::Retry(id)))
                || self
                    .schedule_reports
                    .iter()
                    .any(|((of, n, _), d)| of == p && n == name && d.pending(id))
        };
        let runs: Vec<u64> = self
            .schedule_runs
            .range((p.clone(), 0)..=(p.clone(), u64::MAX))
            .map(|(_, e)| e)
            .filter(|e| e.run.name == name && e.result.is_some())
            .rev()
            .skip(keep)
            .filter(|e| e.phase == Phase::Ended && e.cleaned && !e.looking && !awaited(e.run.id))
            .map(|e| e.run.id)
            .collect();
        (!runs.is_empty()).then(|| Event::ScheduleChanged {
            project: p.clone(),
            name: name.to_owned(),
            change: Box::new(Change::Pruned { runs }),
        })
    }

    pub(crate) fn schedule_prunes(&self) -> Vec<Event> {
        self.schedule_plans
            .iter()
            .flat_map(|(p, plan)| plan.entries.keys().map(move |name| (p, name)))
            .filter_map(|(p, name)| self.schedule_prune(p, name))
            .collect()
    }

    pub(crate) fn report_problems(&self) -> Vec<(String, String)> {
        let comments = self
            .schedule_reports
            .iter()
            .filter_map(|((p, name, _), d)| {
                let why = d.problem.as_ref()?;
                Some((
                    format!(
                        "schedules of {p}, {name} report on {} {}",
                        d.place.word(),
                        d.place.key
                    ),
                    why.text().to_owned(),
                ))
            });
        let mut newest = BTreeMap::new();
        for e in self.schedule_runs.values() {
            if let Some(made) = e.made.as_ref().or(e.found.as_ref()) {
                newest.insert((&e.window.project, &e.run.name), made);
            }
        }
        let looks = newest
            .into_iter()
            .filter(|(_, made)| !made.missed.is_empty())
            .map(|((p, name), made)| {
                let why: Vec<_> = made.missed.iter().map(Diagnostic::text).collect();
                (
                    format!("schedules of {p}, what {name} made"),
                    why.join("; "),
                )
            });
        comments.chain(looks).collect()
    }
}

#[cfg(test)]
#[path = "schedule_report_tests.rs"]
mod tests;
