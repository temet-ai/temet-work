//! The daemon's event loop. One task owns the state and the event log and does
//! no I/O. Everything comes to it through one inbox: a request from the socket,
//! a part's work coming back, or a part's service saying it has news. The loop
//! takes whatever is queued, applies it, and ends the batch with
//! [`Host::flush`], which syncs the log once; only then does it send the
//! batch's replies and start the work the batch decided on, each as a task of
//! its own. With nothing queued it sleeps until the earliest time a part asked
//! for, and with nothing due it sleeps until something comes in.
//!
//! The view a front end draws is built once per batch that changed something,
//! and only while something follows it, and sent to every follower at once
//! ([`Daemon::views`]). The status page's public view is built the same way,
//! while the page's listener holds its receiver ([`Daemon::public_views`]).
//!
//! The configuration file is read again each time it is saved
//! ([`Daemon::watch_config`]): the kernel says it was, a thread of the watch's
//! own reads it, and the loop applies what changed
//! ([`crate::config::prepare`]).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use temet_work_core::host::{Finished, Flushed, Job, Ticket};
use temet_work_core::{Host, PublicView, Reply, View, Wake, Work};
use tokio::sync::{Semaphore, mpsc, watch};

use crate::socket::{self, Answered, Pending, Then};

/// What comes into the loop.
pub enum Input {
    /// A request from the socket, with where its reply goes.
    Request(Box<Pending>),
    /// A part's work came back.
    Finished(Finished),
    /// A part's service has news: the parts are asked what is due.
    Wake(&'static str),
    /// The configuration file was saved, or the watch on it began: its text,
    /// read away from the loop, or why it could not be read or watched. The
    /// loop applies what changed.
    Config(Result<String, String>),
    /// The socket stopped listening.
    Closed,
}

/// Where the loop lists a configuration file it refused on a reload.
pub const CONFIG_PROBLEM: &str = "config";

/// Where the daemon lists a person-token file it could not make or use at
/// start. The first request that proves it came from the person clears it.
pub const PERSON_TOKEN_PROBLEM: &str = "person-token";

/// The configuration file the loop applies again when it is saved, with the
/// text it last applied.
struct Watched {
    path: PathBuf,
    applied: String,
}

/// How many inputs wait in the inbox before their senders wait too.
const INBOX: usize = 1024;

/// The most inputs one batch takes, so a flood still ends in a sync.
const BATCH: usize = 256;

/// How many pieces of blocking work run at once, across every part and the
/// reads of code that socket requests ask for.
const BLOCKING: usize = 32;

/// Where a connection that follows the view subscribes to it: the latest view
/// as a reply line, for every follower at once; `None` until one is built.
#[derive(Clone)]
pub struct Views(Arc<watch::Sender<Option<Arc<str>>>>);

impl Views {
    /// A follower of the view from now on: any view built after this is sent
    /// to it, even one built before the follower's first reply is written.
    pub fn follow(&self) -> watch::Receiver<Option<Arc<str>>> {
        self.0.subscribe()
    }
}

/// What a view was built from: the events applied, the problems, and what the
/// parts gave that no event carries: the web addresses, and each live agent's
/// latest reading of its session, so a new reading sends a new view with no
/// event.
type Viewed = (
    u64,
    BTreeMap<String, String>,
    BTreeMap<temet_work_core::ids::ProjectId, temet_work_core::model::Addresses>,
    BTreeMap<temet_work_core::ids::AgentId, temet_work_core::model::Reading>,
);

/// The loop, with its host and inbox.
pub struct Daemon {
    host: Host,
    tx: mpsc::Sender<Input>,
    rx: mpsc::Receiver<Input>,
    /// Commands waiting on a part's work, by the ticket that answers them.
    waiting: BTreeMap<Ticket, (Pending, Then)>,
    /// Per part, whether a wake is already in the inbox.
    woken: BTreeMap<&'static str, Arc<AtomicBool>>,
    views: Arc<watch::Sender<Option<Arc<str>>>>,
    /// What the last view was built from: the events applied and the problems.
    viewed: Option<Viewed>,
    /// The status page's view: what anyone with the page's token sees.
    public: watch::Sender<Option<Arc<PublicView>>>,
    /// The problems last printed.
    shown: BTreeMap<String, String>,
    blocking: Arc<Semaphore>,
    clock: fn() -> u64,
    /// The configuration file, once [`Daemon::watch_config`] names it.
    config: Option<Watched>,
    /// Whether each save is held to this machine ([`true_here`]): outside the
    /// test sandbox, or when a test asks ([`Daemon::check_here`]).
    check_here: bool,
}

/// The time now, in milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

impl Daemon {
    /// The loop over `host`, which it makes defer its work, reading the time
    /// from `clock`.
    pub fn new(host: Host, clock: fn() -> u64) -> Self {
        let (tx, rx) = mpsc::channel(INBOX);
        let mut host = host.defer();
        let mut woken = BTreeMap::new();
        host.wake_with(|part| {
            let flag = Arc::new(AtomicBool::new(false));
            woken.insert(part, Arc::clone(&flag));
            let tx = tx.clone();
            Wake::new(move || {
                // One wake in the inbox is enough; a full inbox means the loop is
                // busy and asks every part what is due at the end of its batch.
                if !flag.swap(true, Ordering::SeqCst) && tx.try_send(Input::Wake(part)).is_err() {
                    flag.store(false, Ordering::SeqCst);
                }
            })
        });
        let views = Arc::new(watch::Sender::new(None));
        Self {
            host,
            tx,
            rx,
            waiting: BTreeMap::new(),
            woken,
            views,
            viewed: None,
            public: watch::Sender::new(None),
            shown: BTreeMap::new(),
            blocking: Arc::new(Semaphore::new(BLOCKING)),
            clock,
            config: None,
            check_here: crate::check::checks_here(),
        }
    }

    /// Holds each save of the configuration to this machine, or not, whatever
    /// the sandbox says: for a test of the refusal.
    pub fn check_here(&mut self, on: bool) {
        self.check_here = on;
    }

    /// Applies the configuration at `path` again each time it is saved, from
    /// now on; `applied` is the text the start applied. A thread of the watch's
    /// own reads the file once the watch is in place, so a save made while the
    /// daemon started is not missed, and again on each save; its text comes in
    /// through the inbox ([`Input::Config`]). Without inotify or kqueue the file is not
    /// watched, and the error says why.
    pub fn watch_config(&mut self, path: PathBuf, applied: String) -> std::io::Result<()> {
        let tx = self.tx.clone();
        let file = path.clone();
        let check_here = self.check_here;
        crate::watch::watch(&path, move |heard| {
            let read = match heard {
                Ok(()) => std::fs::read_to_string(&file)
                    .map_err(|e| format!("{}: cannot read it: {e}", file.display()))
                    .and_then(|text| true_here(&file, text, check_here)),
                Err(why) => Err(format!(
                    "{}: the daemon stopped watching it, so a save is not applied until it \
                     starts again: {why}",
                    file.display()
                )),
            };
            tx.blocking_send(Input::Config(read)).is_ok()
        })?;
        self.config_applied(path, applied);
        Ok(())
    }

    /// Names the configuration file an [`Input::Config`] comes from, with the
    /// text already applied, without watching it: [`Daemon::watch_config`]'s
    /// second half, for a test that sends the inputs itself.
    pub fn config_applied(&mut self, path: PathBuf, applied: String) {
        self.config = Some(Watched { path, applied });
    }

    /// Applies the configuration file's text `read` when it differs from the
    /// text last applied. A file that could not be read, or that is refused
    /// ([`crate::config::prepare`]), changes nothing: the loop keeps what it has
    /// and lists why under [`CONFIG_PROBLEM`] until a good file is saved. Only
    /// an event that cannot be logged is an error.
    fn reload(&mut self, now_ms: u64, read: Result<String, String>) -> Result<(), String> {
        let Some(watched) = &self.config else {
            return Ok(());
        };
        let text = match read {
            Ok(text) if text == watched.applied => {
                self.host.set_problem(CONFIG_PROBLEM, None);
                return Ok(());
            }
            Ok(text) => text,
            Err(why) => {
                let why = format!("{why}; the daemon keeps the file it last read");
                self.host.set_problem(CONFIG_PROBLEM, Some(why));
                return Ok(());
            }
        };
        let path = watched.path.clone();
        let listened = crate::config::Config::parse(&watched.applied)
            .ok()
            .and_then(|c| c.listen);
        match crate::config::prepare(self.host.world(), &path, &text) {
            Ok(prepared) => {
                if prepared.config().listen != listened {
                    eprintln!(
                        "temet-workd: listen changed in {}; it applies when the daemon starts again",
                        path.display()
                    );
                }
                prepared.apply(&mut self.host, &path, now_ms)?;
                self.host.set_problem(CONFIG_PROBLEM, None);
                self.config = Some(Watched {
                    path,
                    applied: text,
                });
            }
            Err(why) => {
                let why = format!("{why}; the daemon keeps the file it last read");
                self.host.set_problem(CONFIG_PROBLEM, Some(why));
            }
        }
        Ok(())
    }

    /// Where inputs go: the socket's requests and every part's work.
    pub fn inbox(&self) -> mpsc::Sender<Input> {
        self.tx.clone()
    }

    /// The latest view, for a connection that follows it (`watch`).
    pub fn views(&self) -> Views {
        Views(Arc::clone(&self.views))
    }

    /// The latest public view, for the status page ([`crate::web`]): it is
    /// built after each batch that changed it while this receiver, or a clone,
    /// is held. The receiver can send nothing to the loop.
    pub fn public_views(&self) -> crate::web::Views {
        self.public.subscribe()
    }

    /// The state, before the loop starts.
    pub fn host(&mut self) -> &mut Host {
        &mut self.host
    }

    /// Hands every request from `requests` to the loop, from a thread of its
    /// own, and says when the socket stops listening.
    pub fn take_requests(&self, requests: std::sync::mpsc::Receiver<Pending>) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for pending in requests {
                if tx.blocking_send(Input::Request(Box::new(pending))).is_err() {
                    return;
                }
            }
            let _ = tx.blocking_send(Input::Closed);
        });
    }

    /// Runs the loop until the socket stops or an event cannot be logged.
    pub async fn run(mut self) -> Result<(), String> {
        let mut replies: Vec<(Pending, Reply)> = Vec::new();
        loop {
            let Flushed { jobs, next_ms } = self.host.flush((self.clock)())?;
            // The batch is on disk: its view goes to every follower, then its
            // replies go out and its work starts. The view goes first, so a
            // follower whose first view is one of these replies is never sent an
            // older one after it.
            self.publish();
            for (pending, reply) in replies.drain(..) {
                answer(pending, reply);
            }
            for job in jobs {
                self.start(job);
            }
            self.print_problems();
            let first = match next_ms {
                Some(at) => {
                    let wait = Duration::from_millis(at.saturating_sub((self.clock)()).max(1));
                    tokio::select! {
                        input = self.rx.recv() => input,
                        () = tokio::time::sleep(wait) => None,
                    }
                }
                None => self.rx.recv().await,
            };
            let mut batch: Vec<Input> = first.into_iter().collect();
            while batch.len() < BATCH {
                match self.rx.try_recv() {
                    Ok(input) => batch.push(input),
                    Err(_) => break,
                }
            }
            let now = (self.clock)();
            for input in batch {
                self.take(now, input, &mut replies)?;
            }
        }
    }

    /// Applies one input, keeping the replies it makes for after the sync.
    fn take(
        &mut self,
        now_ms: u64,
        input: Input,
        replies: &mut Vec<(Pending, Reply)>,
    ) -> Result<(), String> {
        match input {
            Input::Request(pending) => {
                let pending = *pending;
                // The file was read and matched, so whatever was wrong with it
                // at start is fixed.
                if pending.peer == temet_work_core::Peer::Person {
                    self.host.set_problem(PERSON_TOKEN_PROBLEM, None);
                }
                let answered = socket::answer_or_defer(
                    &mut self.host,
                    now_ms,
                    &pending.request,
                    &pending.peer,
                )?;
                self.answered(pending, answered, replies);
            }
            Input::Finished(finished) => {
                for (ticket, result) in self.host.settle(now_ms, finished)? {
                    if let Some((pending, then)) = self.waiting.remove(&ticket) {
                        let answered = then(&mut self.host, now_ms, result)?;
                        self.answered(pending, answered, replies);
                    }
                }
            }
            Input::Wake(part) => {
                if let Some(flag) = self.woken.get(part) {
                    flag.store(false, Ordering::SeqCst);
                }
            }
            Input::Config(read) => self.reload(now_ms, read)?,
            Input::Closed => return Err("the socket stopped listening".into()),
        }
        Ok(())
    }

    /// Files an answer: a reply for after the sync, a read of code to run as a
    /// task of its own (it changes nothing, so it needs no sync), one that
    /// blocks under the same limit as the parts' blocking work, or a command
    /// that waits on a part's work.
    fn answered(
        &mut self,
        pending: Pending,
        answered: Answered,
        replies: &mut Vec<(Pending, Reply)>,
    ) {
        match answered {
            Answered::Now(reply) => replies.push((pending, reply)),
            Answered::Later(work) => {
                let permits = Arc::clone(&self.blocking);
                tokio::spawn(async move {
                    let _permit = permits.acquire_owned().await;
                    let reply = tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| {
                        Reply::Refused {
                            why: format!("the read ended without an answer: {e}"),
                        }
                    });
                    answer(pending, reply);
                });
            }
            Answered::Future(future) => {
                tokio::spawn(async move {
                    // A read that panics still answers.
                    let reply = temet_work_core::work::caught(future)
                        .await
                        .unwrap_or_else(|why| Reply::Refused {
                            why: format!("the read ended without an answer: {why}"),
                        });
                    answer(pending, reply);
                });
            }
            Answered::Waiting { ticket, then } => {
                self.waiting.insert(ticket, (pending, then));
            }
        }
    }

    /// Starts a job's work as a task of its own; what it brings back comes in
    /// through the inbox.
    fn start(&self, job: Job) {
        let tx = self.tx.clone();
        let (work, back) = job.split();
        match work {
            Work::Blocking(f) => {
                let permits = Arc::clone(&self.blocking);
                tokio::spawn(async move {
                    let _permit = permits.acquire_owned().await;
                    let part = back.part();
                    let note = match tokio::task::spawn_blocking(f).await {
                        Ok(note) => note,
                        Err(e) => Box::new(temet_work_core::work::Lost(format!(
                            "the work of {part} ended without an answer: {e}"
                        ))),
                    };
                    let _ = tx.send(Input::Finished(back.with(note))).await;
                });
            }
            Work::Future(f) => {
                tokio::spawn(async move {
                    let part = back.part();
                    // A future that panics still answers, so its part hears back.
                    let note = match temet_work_core::work::caught(f).await {
                        Ok(note) => note,
                        Err(why) => Box::new(temet_work_core::work::Lost(format!(
                            "the work of {part} ended without an answer: {why}"
                        ))),
                    };
                    let _ = tx.send(Input::Finished(back.with(note))).await;
                });
            }
        }
    }

    /// Builds the view and hands it to every follower, when something follows
    /// it and the state, the problems, the addresses or the readings changed
    /// since the last one. Each
    /// follower holds one receiver, so the count is the followers'.
    fn publish(&mut self) {
        if self.public.receiver_count() > 0 {
            let view = PublicView::new(self.host.world(), self.host.problems().keys());
            self.public.send_if_modified(|last| {
                if last.as_deref() == Some(&view) {
                    return false;
                }
                *last = Some(Arc::new(view));
                true
            });
        }
        if self.views.receiver_count() == 0 {
            return;
        }
        let world = self.host.world();
        let key = (
            world.applied,
            self.host.problems().clone(),
            world.addresses.clone(),
            world.readings.clone(),
        );
        if self.viewed.as_ref() == Some(&key) {
            return;
        }
        let reply = Reply::View {
            view: View::new(self.host.world(), self.host.problems()),
        };
        if let Ok(line) = serde_json::to_string(&reply) {
            self.views.send_replace(Some(line.into()));
        }
        self.viewed = Some(key);
    }

    /// Prints each problem that is new or changed since the last batch.
    fn print_problems(&mut self) {
        if self.host.problems() == &self.shown {
            return;
        }
        for (from, what) in self.host.problems() {
            if self.shown.get(from) != Some(what) {
                eprintln!("problem: {from}: {what}");
            }
        }
        self.shown = self.host.problems().clone();
    }
}

/// Sends `reply` to whoever asked, and logs it when it says something changed.
fn answer(pending: Pending, reply: Reply) {
    if let Some(line) = socket::request_line(&pending.request, &reply) {
        eprintln!("{line}");
    }
    pending.answer(reply);
}

/// `text`, the machine file at `file`, when every value in it is true of this
/// machine; else why not, as `temet-work check` names it. Run where the file is
/// read, away from the loop, since it asks git and each runtime's program.
fn true_here(file: &std::path::Path, text: String, check_here: bool) -> Result<String, String> {
    if !check_here {
        return Ok(text);
    }
    let Ok(config) = crate::config::Config::parse(&text) else {
        // The loop's own check says why it does not parse.
        return Ok(text);
    };
    let untrue = crate::check::untrue(&config, &crate::check::Local, &crate::agent_program);
    if untrue.is_empty() {
        Ok(text)
    } else {
        Err(format!(
            "{}: not true of this machine: {}",
            file.display(),
            untrue.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::World;
    use temet_work_core::host::Memory;
    use temet_work_core::ids::{FolderId, GroupId};
    use temet_work_core::model::FolderKind;

    /// One project worked in one worktree, and a group that refines it. The
    /// group comes last.
    const WATCH: &str = r#"
[[project]]
id = "ankh"
repo = "fake:city/ankh"
path = "/srv/ankh"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"

[[group]]
id = "watch"
projects = ["ankh"]
does = ["refine"]
agent = "clerk"
"#;

    /// [`WATCH`] without its group.
    fn without_group() -> String {
        WATCH
            .split("[[group]]")
            .next()
            .expect("the file before its group")
            .to_string()
    }

    const PATH: &str = "config.toml";

    /// A loop over `text`, applied.
    fn daemon(text: &str) -> Daemon {
        let path = PathBuf::from(PATH);
        let world = World {
            worktrees: Some("/srv/worktrees".into()),
            ..World::default()
        };
        let mut host = Host::new(world, Vec::new(), Box::new(Memory::default()));
        crate::config::prepare(host.world(), &path, text)
            .expect("prepared")
            .apply(&mut host, &path, 0)
            .expect("applied");
        let mut daemon = Daemon::new(host, || 0);
        daemon.config_applied(path, text.into());
        daemon
    }

    /// The loop takes one read of the saved file.
    fn saved(daemon: &mut Daemon, read: Result<&str, &str>) {
        let read = read.map(String::from).map_err(String::from);
        daemon
            .take(0, Input::Config(read), &mut Vec::new())
            .expect("taken");
    }

    #[test]
    fn a_saved_file_is_applied() {
        let mut d = daemon(WATCH);
        assert!(d.host.world().groups.contains_key(&GroupId::new("watch")));
        saved(&mut d, Ok(&without_group()));
        assert!(!d.host.world().groups.contains_key(&GroupId::new("watch")));
    }

    #[test]
    fn a_saved_daemon_host_is_the_one_agents_get_without_a_restart() {
        let mut d = daemon(WATCH);
        assert_eq!(d.host.world().daemon_host, None);
        saved(&mut d, Ok(&format!("daemon_host = \"omit\"\n{WATCH}")));
        assert_eq!(d.host.world().daemon_host.as_deref(), Some("omit"));
        assert_eq!(d.host.problems().get(CONFIG_PROBLEM), None);
    }

    #[test]
    fn a_bad_file_is_a_problem_until_a_good_one_is_saved() {
        let mut d = daemon(WATCH);
        let applied = d.host.world().applied;
        saved(&mut d, Ok(&format!("{WATCH}\nnight_shift = true\n")));
        let problem = d
            .host
            .problems()
            .get(CONFIG_PROBLEM)
            .cloned()
            .unwrap_or_default();
        assert!(
            problem.starts_with("config.toml: ")
                && problem.contains("night_shift")
                && problem.ends_with("the daemon keeps the file it last read"),
            "{problem}"
        );
        assert_eq!(d.host.world().applied, applied, "nothing applied");
        let good = WATCH.replace("path = \"/srv/ankh\"", "path = \"/srv/ankh-morpork\"");
        saved(&mut d, Ok(&good));
        assert_eq!(d.host.problems().get(CONFIG_PROBLEM), None);
        assert_eq!(
            d.host.world().folders[&FolderId::new("ankh/1")].kind,
            FolderKind::Worktree {
                checkout: "/srv/ankh-morpork".into()
            }
        );
    }

    #[test]
    fn the_same_text_again_applies_nothing() {
        let mut d = daemon(WATCH);
        let more = WATCH.replace(
            "path = \"/srv/ankh\"\n",
            "path = \"/srv/ankh\"\nauthors = 2\n",
        );
        saved(&mut d, Ok(&more));
        let applied = d.host.world().applied;
        assert!(
            d.host
                .world()
                .folders
                .contains_key(&FolderId::new("ankh/2"))
        );
        // An editor's save says so more than once.
        saved(&mut d, Ok(&more));
        assert_eq!(d.host.world().applied, applied);
    }

    #[test]
    fn a_file_it_cannot_read_is_a_problem_and_changes_nothing() {
        let mut d = daemon(WATCH);
        let applied = d.host.world().applied;
        saved(
            &mut d,
            Err("config.toml: cannot read it: No such file or directory"),
        );
        let problem = d.host.problems().get(CONFIG_PROBLEM).cloned();
        assert_eq!(
            problem.as_deref(),
            Some(
                "config.toml: cannot read it: No such file or directory; the daemon keeps the \
                 file it last read"
            )
        );
        assert_eq!(d.host.world().applied, applied);
        assert!(
            d.host
                .world()
                .folders
                .contains_key(&FolderId::new("ankh/1"))
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_first_read_after_the_watch_begins_applies_a_save_made_during_the_start() {
        let dir = std::env::temp_dir().join(format!(
            "temet-work-daemon-config-{}-start",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test folder");
        let path = dir.join(PATH);
        let mut d = daemon(WATCH);
        // Saved after the start read the file, before the watch began.
        let later = format!("daemon_host = \"omit\"\n{WATCH}");
        std::fs::write(&path, &later).expect("write");
        d.watch_config(path, WATCH.into()).expect("watched");
        let input = d.rx.blocking_recv().expect("the first read");
        d.take(0, input, &mut Vec::new()).expect("taken");
        assert_eq!(d.host.world().daemon_host.as_deref(), Some("omit"));
    }
}
