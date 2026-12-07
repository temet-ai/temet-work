//! The mirror part: holds a repository's state for outside clients that would
//! otherwise read the service themselves, and makes the writes they send,
//! each once.
//!
//! - `repo` asks a service for a repository's state ([`Mirror::state`]). The
//!   service keeps what it read and reads again only what can have changed,
//!   so one daemon reads a repository once for every client on its machine.
//!   The part adds the repository's writes that are not finished, or that
//!   finished in the last hour, as `pending`.
//! - `write` is logged as `WriteAsked` before anything is sent, and the part
//!   carries it out from [`Part::due`], so a write a restart cut off is
//!   carried on from the log. A write that may have reached the service
//!   before its answer was lost (a timeout, a dropped connection, a 5xx), and
//!   every write asked for before this process started, is first looked for
//!   ([`Mirror::find`]) and only sent again when nothing is found. It ends as
//!   `WriteDone` or `WriteFailed`.
//!
//! A repository is named `OWNER/NAME`, with the service's id and a colon
//! before it or not (`github:OWNER/NAME`); a bare name goes to the first
//! service added.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Value, json};
pub use temet_work_core::links::closes_in;
use temet_work_core::settings::Scope;
use temet_work_core::write::{Progress, WriteRecord};
pub use temet_work_core::write::{Write, Written};
use temet_work_core::{Answer, Command, Due, Event, Note, Outcome, Part, Work, World};

pub mod contract;
pub mod fake;
pub mod global;

#[cfg(test)]
mod tests;

/// One call to a service, running on the daemon's runtime.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = Result<T, Failure>> + Send + 'a>>;

/// What a failed call leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// The service answered no: a write fails and is not tried again.
    Refused,
    /// No answer, or the service failed (5xx): a write may have been made.
    Unknown,
    /// A rate limit: nothing was made; the call may be made again at this
    /// time, in milliseconds since 1970, or after a minute when none.
    Wait(Option<u64>),
}

/// A failed call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// What went wrong, in a line: the service's own message when it gave one.
    pub why: String,
    /// The service's HTTP status, when it answered.
    pub status: Option<u16>,
    /// What it leads to.
    pub after: After,
}

impl Failure {
    /// A failure that leads to `after`.
    pub fn new(after: After, why: impl Into<String>, status: Option<u16>) -> Self {
        Self {
            why: why.into(),
            status,
            after,
        }
    }
}

/// A service that holds repositories and makes writes to them.
pub trait Mirror: Send + Sync {
    /// A short, stable id: the name of the service that adds it (`github`).
    fn id(&self) -> &'static str;

    /// Follows the webhook channel at `url` for `repo`, so a quiet channel
    /// lets the service answer from what it holds; an empty `url` stops
    /// following. A service with no channels ignores it.
    fn follow(&self, repo: &str, url: &str) {
        let _ = (repo, url);
    }

    /// The repository's state, as JSON (`docs/commands.md`, "Repositories for
    /// other clients"), without `pending`, which the part adds.
    fn state<'a>(&'a self, repo: &'a str) -> Call<'a, Value>;

    /// Makes `write` once, and says what it made.
    fn write<'a>(&'a self, repo: &'a str, write: &'a Write) -> Call<'a, Written>;

    /// What an earlier attempt at `write`, sent no earlier than `since_ms`,
    /// made, if the service shows it made anything. A write that is the same
    /// change when made twice, as setting labels, may answer none.
    fn find<'a>(
        &'a self,
        repo: &'a str,
        write: &'a Write,
        since_ms: u64,
    ) -> Call<'a, Option<Written>>;
}

/// How many times a write that may have been made is looked for and sent
/// again before it fails.
pub const MOST_TRIES: u32 = 3;

/// How long a write waits before its next try after one with no answer,
/// times the tries so far.
pub const RETRY_MS: u64 = 10_000;

/// How long a rate limit with no time holds a write.
pub const LIMIT_MS: u64 = 60_000;

/// How long a finished write stays in a repository's `pending`.
pub const KEPT_MS: u64 = 3_600_000;

/// What the part knows of a write in this process.
#[derive(Clone, Debug, Default)]
struct Attempt {
    /// Tries that got no answer.
    unanswered: u32,
    /// Whether the last try may have made it, so the next looks first.
    unsure: bool,
    /// Not before this time.
    wait_until: u64,
    /// A try is running.
    running: bool,
}

/// What a write's work brought back.
struct Tried {
    id: String,
    result: Result<Written, Failure>,
}

/// The part.
#[derive(Default)]
pub struct Mirrors {
    services: Vec<Arc<dyn Mirror>>,
    attempts: BTreeMap<String, Attempt>,
    /// The time of the part's first call, so writes asked for before it are
    /// known to come from an earlier process.
    started_ms: Option<u64>,
    /// The daemon's clock at the part's last call.
    now_ms: u64,
    /// The channel each repository is followed on, by service and name.
    followed: BTreeMap<(usize, String), String>,
}

impl Mirrors {
    /// Holds repositories on `service` too.
    pub fn add(&mut self, service: Arc<dyn Mirror>) {
        self.services.push(service);
    }

    /// The service a repository's name points at, and the name without the
    /// service's id.
    fn service(&self, repo: &str) -> Option<(usize, String)> {
        match repo.split_once(':') {
            Some((id, name)) => self
                .services
                .iter()
                .position(|s| s.id() == id)
                .map(|i| (i, name.to_string())),
            None => (!self.services.is_empty()).then(|| (0, repo.to_string())),
        }
    }

    /// Follows each project's webhook channel on the service that holds its
    /// repository, and stops following the ones no project names any more.
    fn follow(&mut self, world: &World) {
        let mut now = BTreeMap::new();
        for p in world.projects.values().filter(|p| !p.leaving) {
            let url = world
                .text_at(&Scope::Project(p.id.clone()), None, "webhook_channel")
                .unwrap_or_default();
            if url.is_empty() {
                continue;
            }
            for (host, name) in [(&p.tracker, &p.name), (&p.code_host, &p.repo)] {
                if let Some(i) = self.services.iter().position(|s| s.id() == host.as_str()) {
                    now.insert((i, name.to_lowercase()), url.clone());
                }
            }
        }
        for (key, _) in self.followed.iter().filter(|(k, _)| !now.contains_key(*k)) {
            self.services[key.0].follow(&key.1, "");
        }
        for (key, url) in &now {
            if self.followed.get(key) != Some(url) {
                self.services[key.0].follow(&key.1, url);
            }
        }
        self.followed = now;
    }

    /// The work that tries `id` once: looking first when the last try may have
    /// made it.
    fn try_write(&self, id: &str, record: &WriteRecord, unsure: bool) -> Option<Work> {
        let (i, name) = self.service(&record.repo)?;
        let service = Arc::clone(&self.services[i]);
        let write = record.write.clone();
        let since = record.asked_ms;
        let id = id.to_string();
        let lost_id = id.clone();
        Some(Work::future_or(
            async move {
                let result = async {
                    if unsure && let Some(made) = service.find(&name, &write, since).await? {
                        return Ok(made);
                    }
                    service.write(&name, &write).await
                }
                .await;
                Tried { id, result }
            },
            move |why| Tried {
                id: lost_id,
                result: Err(Failure::new(After::Unknown, why, None)),
            },
        ))
    }
}

/// A write as the repository's `pending` lists it.
pub fn pending_entry(id: &str, record: &WriteRecord) -> Value {
    let (state, error) = match &record.progress {
        Progress::Pending => ("pending", Value::Null),
        Progress::Done { .. } => ("done", Value::Null),
        Progress::Failed { why, .. } => ("failed", json!(why)),
    };
    let mut entry = json!({
        "id": id,
        "kind": record.write.kind(),
        "state": state,
        "sent_ms": record.asked_ms,
        "done_ms": record.finished_ms,
        "error": error,
        "issue": Value::Null,
    });
    match &record.write {
        Write::Issue {
            title,
            body,
            labels,
            milestone,
        } => {
            if let Progress::Done {
                done: Written::Issue { issue, url },
            } = &record.progress
            {
                entry["issue"] = json!(issue);
                entry["url"] = json!(url);
            }
            entry["title"] = json!(title);
            entry["body"] = json!(body);
            entry["labels"] = json!(labels);
            entry["milestone"] = json!(milestone);
        }
        Write::Labels { issue, labels } => {
            entry["issue"] = json!(issue);
            entry["labels"] = json!(labels);
        }
        Write::Move { issue, milestone } => {
            entry["issue"] = json!(issue);
            entry["milestone"] = json!(milestone);
        }
        Write::Merge { pull, .. } => {
            entry["pull"] = json!(pull);
            if let Progress::Done {
                done: Written::Merge { sha, .. },
            } = &record.progress
            {
                entry["sha"] = json!(sha);
            }
        }
    }
    entry
}

/// The repository's writes that are not finished, or finished within
/// [`KEPT_MS`] of `now_ms`, oldest first.
pub fn pending(world: &World, repo: &str, now_ms: u64) -> Value {
    let bare = |r: &str| r.split_once(':').map_or(r, |(_, n)| n).to_lowercase();
    let wanted = bare(repo);
    let mut out: Vec<(&u64, &String, &WriteRecord)> = world
        .writes
        .iter()
        .filter(|(_, w)| bare(&w.repo) == wanted)
        .filter(|(_, w)| w.finished_ms.is_none_or(|at| at + KEPT_MS > now_ms))
        .map(|(id, w)| (&w.asked_ms, id, w))
        .collect();
    out.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    Value::Array(
        out.into_iter()
            .map(|(_, id, w)| pending_entry(id, w))
            .collect(),
    )
}

impl Part for Mirrors {
    fn id(&self) -> &'static str {
        "mirror"
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        self.now_ms = now_ms;
        let started = *self.started_ms.get_or_insert(now_ms);
        self.follow(world);
        let mut due = Due::nothing();
        for (id, record) in &world.writes {
            if record.progress != Progress::Pending {
                self.attempts.remove(id);
                continue;
            }
            let attempt = self.attempts.entry(id.clone()).or_default();
            if attempt.running {
                continue;
            }
            if attempt.wait_until > now_ms {
                due.next_ms = Some(
                    due.next_ms
                        .map_or(attempt.wait_until, |n| n.min(attempt.wait_until)),
                );
                continue;
            }
            // Asked for before this process started: an earlier one may have
            // sent it.
            let unsure = attempt.unsure || record.asked_ms < started;
            let attempt = attempt.clone();
            match self.try_write(id, record, unsure) {
                Some(work) => {
                    self.attempts.insert(
                        id.clone(),
                        Attempt {
                            running: true,
                            ..attempt
                        },
                    );
                    due.work.push(work);
                }
                None => due.events.push(Event::WriteFailed {
                    id: id.clone(),
                    repo: record.repo.clone(),
                    kind: record.write.kind().into(),
                    why: format!("no service in this build holds {}", record.repo),
                    status: None,
                }),
            }
        }
        due
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        self.now_ms = now_ms;
        let Ok(tried) = note.downcast::<Tried>() else {
            return Outcome::done();
        };
        let Tried { id, result } = *tried;
        let Some(record) = world.writes.get(&id) else {
            return Outcome::done();
        };
        if record.progress != Progress::Pending {
            self.attempts.remove(&id);
            return Outcome::done();
        }
        let attempt = self.attempts.entry(id.clone()).or_default();
        attempt.running = false;
        let failed = |why: String, status| Outcome::Done {
            events: vec![Event::WriteFailed {
                id: id.clone(),
                repo: record.repo.clone(),
                kind: record.write.kind().into(),
                why,
                status,
            }],
            effects: Vec::new(),
        };
        match result {
            Ok(done) => {
                self.attempts.remove(&id);
                Outcome::Done {
                    events: vec![Event::WriteDone {
                        id: id.clone(),
                        repo: record.repo.clone(),
                        done,
                    }],
                    effects: Vec::new(),
                }
            }
            Err(f) => match f.after {
                After::Refused => {
                    self.attempts.remove(&id);
                    failed(f.why, f.status)
                }
                After::Wait(at) => {
                    attempt.wait_until = at.unwrap_or(now_ms + LIMIT_MS).max(now_ms + 1_000);
                    Outcome::done()
                }
                After::Unknown => {
                    attempt.unanswered += 1;
                    attempt.unsure = true;
                    if attempt.unanswered >= MOST_TRIES {
                        let tries = attempt.unanswered;
                        self.attempts.remove(&id);
                        return failed(
                            format!(
                                "no answer after {tries} tries, and none of them shows: {}",
                                f.why
                            ),
                            f.status,
                        );
                    }
                    attempt.wait_until = now_ms + RETRY_MS * u64::from(attempt.unanswered);
                    Outcome::done()
                }
            },
        }
    }

    fn read(&mut self, world: &World, command: &Command) -> Option<Result<Answer, String>> {
        let Command::Repo { repo } = command else {
            return None;
        };
        let Some((i, name)) = self.service(repo) else {
            return Some(Err(format!("no service in this build holds {repo}")));
        };
        let service = Arc::clone(&self.services[i]);
        let pending = pending(world, repo, self.now_ms);
        Some(Ok(Answer::Future(Box::pin(async move {
            let mut state = service.state(&name).await.map_err(|f| f.why)?;
            state["pending"] = pending;
            Ok(state.to_string())
        }))))
    }
}
