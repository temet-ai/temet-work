//! The mike part: writes agents' notes to their sessions in mike, reads each ended
//! session step back as one [`Event::StepFeedback`], posts a done issue's step outcomes,
//! and posts the lessons analysts offer, deleting a withdrawn offering's.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use temet_work_world::ids::OfferingId;
use temet_work_world::model::{OutcomeSent, SessionRead};
/// A lesson an offering gives, for a service.
pub use temet_work_world::offering::NewLesson;
use temet_work_world::{Due, Effect, Event, Note, Outcome, Part, Work, World};

/// What the service reads, writes and posts, as the core keeps them, for a
/// service, which does not depend on the core itself.
pub use temet_work_world::ids::IssueId;
/// Whether a read found the session, for a service.
pub use temet_work_world::model::SessionRead as Read;
pub use temet_work_world::model::{
    Correction, FEEDBACK_MOST, FEEDBACK_TEXT_CHARS, GivenLesson, Note as Written, NoteKind,
    SessionFeedback, SessionVerdict, StepOutcome, feedback_text,
};

/// How long after a session step ends its session is first read, in
/// milliseconds.
pub const READ_AFTER_MS: u64 = 40 * 60 * 1000;

/// How long after a try that failed, or found the session not judged, the
/// next one runs: 10 minutes, 1 hour and 6 hours. The try after the last of
/// these is the last.
pub const AGAIN_MS: [u64; 3] = [10 * 60 * 1000, 60 * 60 * 1000, 6 * 60 * 60 * 1000];

/// The most reads and posts that run at once.
pub const MOST_IN_FLIGHT: usize = 4;

/// A call to the service: a future the daemon runs away from its loop.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The service that keeps sessions: mike's inspect API in the daemon.
pub trait Sessions: Send + Sync {
    /// Writes `note` on the session `session`. It ends in a bounded time.
    fn write<'a>(&'a self, session: &'a str, note: &'a Written) -> Call<'a, Result<(), String>>;

    /// Reads `session`'s corrections, verdicts and lessons ([`Read::Found`]), or
    /// that the service does not hold it ([`Read::Missing`]), in a bounded time.
    /// An error is a read that failed, which is tried again.
    fn feedback<'a>(&'a self, session: &'a str) -> Call<'a, Result<SessionFeedback, String>>;

    /// Posts `outcome` on the session `session`. It ends in a bounded time.
    fn post_outcome<'a>(
        &'a self,
        session: &'a str,
        outcome: &'a StepOutcome,
    ) -> Call<'a, Result<(), String>>;

    /// Records `lesson` and gives the service's id for it. It ends in a
    /// bounded time.
    fn lesson<'a>(&'a self, lesson: &'a NewLesson) -> Call<'a, Result<String, String>>;

    /// Deletes the lesson `id`. It ends in a bounded time.
    fn forget<'a>(&'a self, id: &'a str) -> Call<'a, Result<(), String>>;
}

/// Why a lesson is not sent when the part has no service.
pub const NO_SERVICE: &str = "MIKE_INSPECT_URL is not set";

/// A step by its issue and number.
type Key = (IssueId, u32);

/// What runs for a step: a read of its session or a post of its outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Job {
    Read,
    Post,
}

/// The tries a step's job has had, and when the next is due.
#[derive(Clone, Copy, Debug)]
struct Tries {
    done: usize,
    next_ms: u64,
}

/// The part, with its service when one is configured.
#[derive(Default)]
pub struct Mike {
    sessions: Option<Arc<dyn Sessions>>,
    /// The tries of each job that has had one and is not over.
    tries: BTreeMap<(Job, Key), Tries>,
    /// The jobs running now.
    flying: BTreeSet<(Job, Key)>,
    /// Why the latest call failed, until one succeeds.
    failed: Option<String>,
}

impl Mike {
    /// The part working through `sessions`.
    pub fn with(sessions: Arc<dyn Sessions>) -> Self {
        Self {
            sessions: Some(sessions),
            ..Self::default()
        }
    }
}

/// What a call brought back.
enum Brought {
    Wrote(Result<(), String>),
    Read(Key, Result<SessionFeedback, String>),
    Posted(Key, Result<(), String>),
    Lesson(OfferingId, Result<String, String>),
    Forgot(OfferingId, String, Result<(), String>),
}

impl Part for Mike {
    fn id(&self) -> &'static str {
        "mike"
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        let Some(sessions) = self.sessions.clone() else {
            return Due::nothing();
        };
        let mut wanted: Vec<(Job, Key, String, u64)> = Vec::new();
        for s in world.sessions_to_read() {
            if let (Some(session), Some(ended)) = (&s.session, s.ended_ms) {
                let key = (s.issue.clone(), s.step);
                wanted.push((Job::Read, key, session.clone(), ended + READ_AFTER_MS));
            }
        }
        for s in world.outcomes_to_send() {
            if let Some(session) = &s.session {
                wanted.push((
                    Job::Post,
                    (s.issue.clone(), s.step),
                    session.clone(),
                    now_ms,
                ));
            }
        }
        let listed: BTreeSet<(Job, Key)> =
            wanted.iter().map(|(j, k, _, _)| (*j, k.clone())).collect();
        self.tries
            .retain(|job, _| listed.contains(job) || self.flying.contains(job));
        let mut due = Due::nothing();
        for (job, key, session, first_ms) in wanted {
            let id = (job, key);
            if self.flying.contains(&id) {
                continue;
            }
            let at = self.tries.get(&id).map_or(first_ms, |t| t.next_ms);
            if at > now_ms {
                due = due.no_later_than(Some(at));
                continue;
            }
            if self.flying.len() >= MOST_IN_FLIGHT {
                continue;
            }
            let (job, key) = id;
            let s = Arc::clone(&sessions);
            due.work.push(match job {
                Job::Read => {
                    let k = key.clone();
                    let lost = key.clone();
                    Work::future_or(
                        async move { Brought::Read(k, s.feedback(&session).await) },
                        move |why| Brought::Read(lost, Err(why)),
                    )
                }
                Job::Post => {
                    let Some(step) = world.steps.get(&key) else {
                        continue;
                    };
                    let outcome = world.step_outcome(step);
                    let k = key.clone();
                    let lost = key.clone();
                    Work::future_or(
                        async move { Brought::Posted(k, s.post_outcome(&session, &outcome).await) },
                        move |why| Brought::Posted(lost, Err(why)),
                    )
                }
            });
            self.flying.insert((job, key));
        }
        due
    }

    fn takes_lessons(&self) -> bool {
        true
    }

    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        match effect {
            Effect::Noted { note } => {
                let (Some(sessions), Some(session)) = (self.sessions.clone(), note.session.clone())
                else {
                    return Outcome::NotMine;
                };
                let note = (**note).clone();
                Outcome::later(Work::future_or(
                    async move { Brought::Wrote(sessions.write(&session, &note).await) },
                    |why| Brought::Wrote(Err(why)),
                ))
            }
            Effect::Lesson { offering, lesson } => {
                let id = *offering;
                let Some(sessions) = self.sessions.clone() else {
                    return Outcome::Done {
                        events: vec![Event::OfferingLessonFailed {
                            id,
                            why: NO_SERVICE.into(),
                        }],
                        effects: Vec::new(),
                    };
                };
                let lesson = lesson.clone();
                Outcome::later(Work::future_or(
                    async move { Brought::Lesson(id, sessions.lesson(&lesson).await) },
                    move |why| Brought::Lesson(id, Err(why)),
                ))
            }
            Effect::ForgetLesson { offering, lesson } => {
                let id = *offering;
                let Some(sessions) = self.sessions.clone() else {
                    self.failed = Some(forget_failed(id, lesson, NO_SERVICE));
                    return Outcome::done();
                };
                let (lesson, lost) = (lesson.clone(), lesson.clone());
                Outcome::later(Work::future_or(
                    async move {
                        let forgot = sessions.forget(&lesson).await;
                        Brought::Forgot(id, lesson, forgot)
                    },
                    move |why| Brought::Forgot(id, lost, Err(why)),
                ))
            }
            _ => Outcome::NotMine,
        }
    }

    fn settled(&mut self, note: Note, _world: &World, now_ms: u64) -> Outcome {
        let Ok(brought) = note.downcast::<Brought>() else {
            return Outcome::done();
        };
        let events = match *brought {
            Brought::Wrote(wrote) => {
                self.failed = wrote
                    .err()
                    .map(|why| format!("the last note was not written to mike: {why}"));
                Vec::new()
            }
            Brought::Read(key, read) => self.read(key, read, now_ms),
            Brought::Posted(key, posted) => self.posted(key, posted, now_ms),
            Brought::Lesson(id, sent) => vec![match sent {
                Ok(lesson) => Event::OfferingLessonSent { id, lesson },
                Err(why) => Event::OfferingLessonFailed { id, why },
            }],
            Brought::Forgot(id, lesson, forgot) => {
                self.failed = forgot.err().map(|why| forget_failed(id, &lesson, &why));
                Vec::new()
            }
        };
        Outcome::Done {
            events,
            effects: Vec::new(),
        }
    }

    fn problem(&self) -> Option<String> {
        self.failed.clone()
    }
}

/// The problem line of a lesson that was not deleted.
fn forget_failed(offering: OfferingId, lesson: &str, why: &str) -> String {
    format!(
        "offering {}'s lesson {lesson} was not deleted in mike: {why}",
        offering.0
    )
}

impl Mike {
    /// Counts a try of `job` on `key` that came back, and whether it was the
    /// last; schedules the next when it was not.
    fn tried(&mut self, job: Job, key: &Key, now_ms: u64) -> bool {
        let id = (job, key.clone());
        self.flying.remove(&id);
        let done = self.tries.get(&id).map_or(0, |t| t.done) + 1;
        match AGAIN_MS.get(done - 1) {
            Some(wait) => {
                self.tries.insert(
                    id,
                    Tries {
                        done,
                        next_ms: now_ms + wait,
                    },
                );
                false
            }
            None => true,
        }
    }

    /// The events a read of `key`'s session leads to: one
    /// [`Event::StepFeedback`] when it found a verdict, found no session, or
    /// was the last try; none when it is tried again.
    fn read(&mut self, key: Key, read: Result<SessionFeedback, String>, now_ms: u64) -> Vec<Event> {
        let last = self.tried(Job::Read, &key, now_ms);
        let feedback = match read {
            Ok(mut found) => {
                found.read_ms = now_ms;
                self.failed = None;
                if found.read == SessionRead::Found && !found.judged && !last {
                    return Vec::new();
                }
                found
            }
            Err(why) => {
                self.failed = Some(format!(
                    "step {} of {} was not read from mike: {why}",
                    key.1, key.0
                ));
                if !last {
                    return Vec::new();
                }
                SessionFeedback {
                    read: SessionRead::Failed,
                    why: Some(why),
                    read_ms: now_ms,
                    ..SessionFeedback::default()
                }
            }
        };
        self.tries.remove(&(Job::Read, key.clone()));
        vec![Event::StepFeedback {
            issue: key.0,
            step: key.1,
            feedback,
        }]
    }

    /// The events a post of `key`'s outcome leads to: one
    /// [`Event::StepOutcomeSent`] when it was sent or was the last try.
    fn posted(&mut self, key: Key, posted: Result<(), String>, now_ms: u64) -> Vec<Event> {
        let last = self.tried(Job::Post, &key, now_ms);
        let failed = match posted {
            Ok(()) => {
                self.failed = None;
                None
            }
            Err(why) => {
                self.failed = Some(format!(
                    "the outcome of step {} of {} was not sent to mike: {why}",
                    key.1, key.0
                ));
                if !last {
                    return Vec::new();
                }
                Some(why)
            }
        };
        self.tries.remove(&(Job::Post, key.clone()));
        vec![Event::StepOutcomeSent {
            issue: key.0,
            step: key.1,
            sent: OutcomeSent {
                at_ms: now_ms,
                failed,
            },
        }]
    }
}

/// A [`Sessions`] for tests that keeps the notes written, the feedback it
/// holds for each session and the outcomes posted, counts its requests (three
/// for a read, one for a write or post), and fails when set to.
#[derive(Clone, Default)]
pub struct FakeMike {
    written: Arc<Mutex<Vec<(String, Written)>>>,
    held: Arc<Mutex<BTreeMap<String, SessionFeedback>>>,
    posted: Arc<Mutex<Vec<(String, StepOutcome)>>>,
    lessons: Arc<Mutex<Vec<NewLesson>>>,
    forgotten: Arc<Mutex<Vec<String>>>,
    requests: Arc<Mutex<usize>>,
    fails: Arc<Mutex<Option<String>>>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeMike {
    /// What was written, oldest first.
    pub fn written(&self) -> Vec<(String, Written)> {
        locked(&self.written).clone()
    }

    /// The outcomes posted, oldest first, by session.
    pub fn posted(&self) -> Vec<(String, StepOutcome)> {
        locked(&self.posted).clone()
    }

    /// The lessons recorded, oldest first; the id of each is its place
    /// counted from 1.
    pub fn lessons(&self) -> Vec<NewLesson> {
        locked(&self.lessons).clone()
    }

    /// The ids of the lessons deleted, oldest first.
    pub fn forgotten(&self) -> Vec<String> {
        locked(&self.forgotten).clone()
    }

    /// How many requests it was sent.
    pub fn requests(&self) -> usize {
        *locked(&self.requests)
    }

    /// Holds `feedback` for `session`, which a read gives.
    pub fn hold(&self, session: &str, feedback: SessionFeedback) {
        locked(&self.held).insert(session.into(), feedback);
    }

    /// Makes each call fail with `why`, or succeed again with none.
    pub fn fail(&self, why: Option<&str>) {
        *locked(&self.fails) = why.map(String::from);
    }

    /// Counts `n` requests, then gives the failure set, if any.
    fn ask(&self, n: usize) -> Result<(), String> {
        *locked(&self.requests) += n;
        locked(&self.fails).clone().map_or(Ok(()), Err)
    }
}

impl Sessions for FakeMike {
    fn write<'a>(&'a self, session: &'a str, note: &'a Written) -> Call<'a, Result<(), String>> {
        let done = self.ask(1).map(|()| {
            locked(&self.written).push((session.to_string(), note.clone()));
        });
        Box::pin(std::future::ready(done))
    }

    fn feedback<'a>(&'a self, session: &'a str) -> Call<'a, Result<SessionFeedback, String>> {
        let read = self.ask(3).map(|()| {
            locked(&self.held)
                .get(session)
                .cloned()
                .unwrap_or(SessionFeedback {
                    read: SessionRead::Missing,
                    ..SessionFeedback::default()
                })
        });
        Box::pin(std::future::ready(read))
    }

    fn post_outcome<'a>(
        &'a self,
        session: &'a str,
        outcome: &'a StepOutcome,
    ) -> Call<'a, Result<(), String>> {
        let done = self.ask(1).map(|()| {
            locked(&self.posted).push((session.to_string(), outcome.clone()));
        });
        Box::pin(std::future::ready(done))
    }

    fn lesson<'a>(&'a self, lesson: &'a NewLesson) -> Call<'a, Result<String, String>> {
        let done = self.ask(1).map(|()| {
            let mut lessons = locked(&self.lessons);
            lessons.push(lesson.clone());
            lessons.len().to_string()
        });
        Box::pin(std::future::ready(done))
    }

    fn forget<'a>(&'a self, id: &'a str) -> Call<'a, Result<(), String>> {
        let done = self.ask(1).map(|()| {
            locked(&self.forgotten).push(id.to_string());
        });
        Box::pin(std::future::ready(done))
    }
}

#[cfg(test)]
mod tests;
