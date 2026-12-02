//! The notify part: tells people outside the loop what happens to a project's
//! issues. The host works out each notice ([`temet_work_core::notice`]) and
//! offers it as [`Effect::Notify`]; this part turns it into one text and posts
//! it, through its [`Poster`], to the address the project's `notify` setting
//! names. That setting is a reference, `env:NAME` or `file:PATH`, never the
//! address itself, and the service reads the address from it at each post.
//!
//! Posts go one at a time for each address reference, in order. A post that
//! fails is tried again three times on the part's own timer ([`DELAYS_MS`]),
//! then dropped with a problem line that names the reference, never the
//! address. A reference that cannot be read is dropped at once. At most
//! [`MOST_WAITING`] texts wait for one reference; the oldest goes first. The
//! loop never waits on a post: posts run as work away from it.
//!
//! This crate holds the [`Poster`] contract, a [`FakePoster`] and the
//! [`contract`] every poster service runs.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use temet_work_core::notice::Notice;
use temet_work_core::{Due, Effect, Note, Outcome, Part, Work, World};

pub mod contract;
mod fake;

pub use fake::FakePoster;

/// A call to a poster: a future the daemon runs away from its loop.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why a post did not arrive. Neither ever holds the address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostError {
    /// The reference could not be read: the variable is not set, the file is
    /// missing, empty or readable by others than its owner. Nothing was sent,
    /// and nothing is tried again.
    Unreadable(String),
    /// The post was sent and failed: no connection, no answer in time, or an
    /// answer that is not a success, by its kind or status. It is tried again.
    Failed(String),
}

impl std::fmt::Display for PostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(why) | Self::Failed(why) => f.write_str(why),
        }
    }
}

/// A service that posts one text to the address a reference names.
pub trait Poster: Send + Sync {
    /// A short, stable id: the name of the service that adds it (`webhook`).
    fn id(&self) -> &'static str;

    /// Posts `text` to the address `reference` names (`env:NAME` or
    /// `file:PATH`), read now, so a changed secret needs no restart. Each
    /// attempt ends in a bounded time.
    fn post<'a>(&'a self, reference: &'a str, text: &'a str) -> Call<'a, Result<(), PostError>>;
}

/// How a poster reads an environment variable: the process's own
/// ([`process_env`]), or a test's.
pub type Env = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The process's environment.
pub fn process_env() -> Env {
    Arc::new(|name| std::env::var(name).ok())
}

/// The address `reference` names, read now: the value of the variable an
/// `env:NAME` names, or the text of the file a `file:PATH` names, which only
/// its owner may read. The error never holds the address.
pub fn address(reference: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<String, PostError> {
    let unreadable = |why: String| Err(PostError::Unreadable(why));
    let found = if let Some(name) = reference.strip_prefix("env:") {
        match env(name) {
            Some(value) => value,
            None => return unreadable(format!("the variable {name} is not set")),
        }
    } else if let Some(path) = reference.strip_prefix("file:") {
        let path = std::path::Path::new(path);
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return unreadable(format!("the file {} is missing", path.display()));
            }
            Err(e) => {
                return unreadable(format!("cannot read {}: {}", path.display(), e.kind()));
            }
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if meta.permissions().mode() & 0o077 != 0 {
                return unreadable(format!(
                    "{} may be read by others than its owner; make it 0600",
                    path.display()
                ));
            }
        }
        let _ = meta;
        match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) => {
                return unreadable(format!("cannot read {}: {}", path.display(), e.kind()));
            }
        }
    } else {
        return unreadable("it names neither env:NAME nor file:PATH".into());
    };
    let found = found.trim();
    if found.is_empty() {
        return unreadable("it holds no address".into());
    }
    Ok(found.to_string())
}

/// How many times a post is made before its text is dropped: once, and three
/// times more.
pub const ATTEMPTS: usize = 4;

/// The waits before the second, third and fourth attempt, in milliseconds.
pub const DELAYS_MS: [u64; 3] = [10_000, 60_000, 300_000];

/// The most texts that wait for one reference; the oldest is dropped first.
pub const MOST_WAITING: usize = 100;

/// One text to post, with what it is about in a line, for a problem line.
#[derive(Clone, Debug)]
struct Message {
    summary: String,
    text: String,
}

/// The texts waiting for one reference.
#[derive(Debug, Default)]
struct Hook {
    /// In order; the first is the one being posted or tried again.
    waiting: VecDeque<Message>,
    /// Whether the first is being posted now.
    sending: bool,
    /// How many times the first has been posted and failed.
    failed: usize,
    /// When the first is tried again.
    retry_at: Option<u64>,
}

/// What a round of posts brought back: each reference with how its post went.
struct Posted(Vec<(String, Result<(), PostError>)>);

/// The part.
pub struct Notices {
    poster: Option<Arc<dyn Poster>>,
    delays: [u64; 3],
    hooks: BTreeMap<String, Hook>,
    /// The problem line of each reference whose last text was dropped.
    problems: BTreeMap<String, String>,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            poster: None,
            delays: DELAYS_MS,
            hooks: BTreeMap::new(),
            problems: BTreeMap::new(),
        }
    }
}

impl Notices {
    /// Posts through `poster`. A build has one; the last added is used.
    pub fn add(&mut self, poster: Arc<dyn Poster>) {
        self.poster = Some(poster);
    }

    /// The same part with other waits before attempts two, three and four, in
    /// milliseconds: for tests.
    pub fn delays(mut self, delays: [u64; 3]) -> Self {
        self.delays = delays;
        self
    }

    /// Puts `message` last in `reference`'s queue, dropping the oldest that is
    /// not being posted when more than [`MOST_WAITING`] wait.
    fn queue(&mut self, reference: &str, message: Message) {
        let hook = self.hooks.entry(reference.to_string()).or_default();
        hook.waiting.push_back(message);
        while hook.waiting.len() > MOST_WAITING {
            let oldest = usize::from(hook.sending);
            if let Some(dropped) = hook.waiting.remove(oldest) {
                if oldest == 0 {
                    hook.failed = 0;
                    hook.retry_at = None;
                }
                self.problems.insert(
                    reference.to_string(),
                    format!(
                        "notify {reference}: more than {MOST_WAITING} notices waited; dropped \
                         the oldest, {}",
                        dropped.summary
                    ),
                );
            }
        }
    }

    /// The work that posts the first text of each reference that is free and
    /// not waiting to try again, all at once; none when there is nothing to post.
    fn start(&mut self, now_ms: u64) -> Option<Work> {
        let poster = self.poster.clone()?;
        let mut posts = Vec::new();
        for (reference, hook) in &mut self.hooks {
            if hook.sending || hook.retry_at.is_some_and(|at| at > now_ms) {
                continue;
            }
            let Some(first) = hook.waiting.front() else {
                continue;
            };
            hook.sending = true;
            hook.retry_at = None;
            posts.push((reference.clone(), first.text.clone()));
        }
        if posts.is_empty() {
            return None;
        }
        let references: Vec<String> = posts.iter().map(|(r, _)| r.clone()).collect();
        Some(Work::future_or(post_all(poster, posts), move |why| {
            Posted(
                references
                    .into_iter()
                    .map(|r| (r, Err(PostError::Failed(why.clone()))))
                    .collect(),
            )
        }))
    }

    /// What is left to do: the next posts, or nothing.
    fn go_on(&mut self, now_ms: u64) -> Outcome {
        match self.start(now_ms) {
            Some(work) => Outcome::later(work),
            None => Outcome::done(),
        }
    }

    /// Drops the problem line of each reference no project names any more: its
    /// `notify` was changed or unset, or its project left, so no post to it
    /// will come to clear the line.
    fn forget_unnamed(&mut self, world: &World) {
        if self.problems.is_empty() {
            return;
        }
        let named: BTreeSet<String> = world
            .projects
            .keys()
            .filter_map(|p| world.notify_reference(p))
            .collect();
        self.problems
            .retain(|reference, _| named.contains(reference));
    }

    /// Drops the first text of `reference`'s queue with a problem line saying why.
    fn drop_first(&mut self, reference: &str, why: &str) {
        let Some(hook) = self.hooks.get_mut(reference) else {
            return;
        };
        hook.failed = 0;
        hook.retry_at = None;
        if let Some(dropped) = hook.waiting.pop_front() {
            self.problems.insert(
                reference.to_string(),
                format!("notify {reference}: {why}; dropped {}", dropped.summary),
            );
        }
    }
}

/// Posts each text to its reference at once and waits for all of them.
async fn post_all(poster: Arc<dyn Poster>, posts: Vec<(String, String)>) -> Posted {
    type One = Pin<Box<dyn Future<Output = (String, Result<(), PostError>)> + Send>>;
    let mut pending: Vec<Option<One>> = posts
        .into_iter()
        .map(|(reference, text)| {
            let poster = Arc::clone(&poster);
            Some(Box::pin(async move {
                let result = poster.post(&reference, &text).await;
                (reference, result)
            }) as One)
        })
        .collect();
    let mut done: Vec<Option<(String, Result<(), PostError>)>> =
        pending.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        for (slot, out) in pending.iter_mut().zip(done.iter_mut()) {
            if let Some(f) = slot
                && let Poll::Ready(result) = f.as_mut().poll(cx)
            {
                *out = Some(result);
                *slot = None;
            }
        }
        if pending.iter().all(Option::is_none) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    Posted(done.into_iter().flatten().collect())
}

/// The text of `notice`: what it is about, then the issue's address and the
/// address of each of its pull requests that the tracker and code-host parts
/// give. It holds no issue text, review point, plan, brief or reason.
pub fn text(notice: &Notice, world: &World) -> String {
    let about = |issue: &temet_work_core::ids::IssueId, title: &str| {
        format!("{}: {issue} {title}", issue.project)
    };
    let mut lines = Vec::new();
    match notice {
        Notice::Stage {
            issue,
            title,
            from,
            to,
        } => {
            lines.push(about(issue, title));
            lines.push(format!(
                "{} → {}",
                temet_work_core::text::stage(*from),
                temet_work_core::text::stage(*to)
            ));
        }
        Notice::Decision {
            issue,
            title,
            question,
            took,
        } => {
            lines.push(about(issue, title));
            lines.push(format!("Decision recorded: {question}"));
            lines.push(format!("Took: {took}"));
        }
        Notice::ToMerge {
            issue,
            title,
            repo,
            number,
        } => {
            lines.push(about(issue, title));
            let pull = world
                .addresses
                .get(repo)
                .and_then(|a| a.pull(number))
                .unwrap_or_else(|| format!("pull request {number} of {repo}"));
            lines.push(format!("Waits on a person to merge {pull}"));
        }
        Notice::Problem { key, line } => lines.push(format!("Problem {key}: {line}")),
    }
    if let Some(issue) = notice.issue() {
        let at = |project: &temet_work_core::ids::ProjectId| world.addresses.get(project);
        if let Some(address) = at(&issue.project).and_then(|a| a.issue(&issue.key)) {
            lines.push(format!("Issue: {address}"));
        }
        if let Some(i) = world.issues.get(issue) {
            for (repo, number) in &i.pulls {
                if let Some(address) = at(repo).and_then(|a| a.pull(number)) {
                    lines.push(format!("Pull request: {address}"));
                }
            }
        }
    }
    lines.join("\n")
}

impl Part for Notices {
    fn id(&self) -> &'static str {
        "notify"
    }

    fn delivers_notices(&self) -> bool {
        self.poster.is_some()
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        let Effect::Notify { notice } = effect else {
            return Outcome::NotMine;
        };
        if self.poster.is_none() {
            return Outcome::NotMine;
        }
        // An issue's notice goes to its project's reference; a problem's to every
        // distinct one.
        let references: BTreeSet<String> = match notice.issue() {
            Some(issue) => world.notify_reference(&issue.project).into_iter().collect(),
            None => world
                .projects
                .keys()
                .filter_map(|p| world.notify_reference(p))
                .collect(),
        };
        if references.is_empty() {
            return Outcome::done();
        }
        let message = Message {
            summary: notice.summary(),
            text: text(notice, world),
        };
        for reference in &references {
            self.queue(reference, message.clone());
        }
        self.go_on(now_ms)
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        let Ok(posted) = note.downcast::<Posted>() else {
            return Outcome::done();
        };
        for (reference, result) in posted.0 {
            let Some(hook) = self.hooks.get_mut(&reference) else {
                continue;
            };
            hook.sending = false;
            match result {
                Ok(()) => {
                    hook.waiting.pop_front();
                    hook.failed = 0;
                    self.problems.remove(&reference);
                }
                Err(PostError::Unreadable(why)) => self.drop_first(&reference, &why),
                Err(PostError::Failed(why)) => {
                    hook.failed += 1;
                    if hook.failed >= ATTEMPTS {
                        self.drop_first(&reference, &format!("{why}, {ATTEMPTS} times"));
                    } else {
                        hook.retry_at = Some(now_ms + self.delays[hook.failed - 1]);
                    }
                }
            }
        }
        self.hooks.retain(|_, h| h.sending || !h.waiting.is_empty());
        self.forget_unnamed(world);
        self.go_on(now_ms)
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        self.forget_unnamed(world);
        let work = self.start(now_ms).into_iter().collect();
        let next_ms = self
            .hooks
            .values()
            .filter(|h| !h.sending && !h.waiting.is_empty())
            .filter_map(|h| h.retry_at)
            .min();
        Due {
            events: Vec::new(),
            work,
            next_ms,
        }
    }

    fn problem(&self) -> Option<String> {
        (!self.problems.is_empty()).then(|| {
            self.problems
                .values()
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}

#[cfg(test)]
mod tests;
