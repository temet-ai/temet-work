//! A runner from outside the repository: a program that answers the runner
//! contract (`runner::wire`) over JSON-RPC lines ([`crate::rpc`]). A thread polls
//! its feed every [`POLL`] and keeps what it answers for the part.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use runner::wire::{self, Reply, Request};
use runner::{
    Delivery, Feed, Program, Runner, RunnerError, Seen, Start, Status, TerminalId, Update, Wake,
};

use crate::launch::Launch;
use crate::rpc::{self, Failed, Rpc};

/// How often the feed's thread asks for updates.
pub const POLL: Duration = Duration::from_millis(250);

/// How long a send, which may wait for a turn to start, waits for its answer.
const SEND_WAIT: Duration = Duration::from_secs(60);

/// How long a program run to its end may take when its call names no limit.
const EXEC_WAIT: Duration = Duration::from_secs(120);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A bridged runner. Cloning shares its program and its feed.
#[derive(Clone)]
pub struct Bridged {
    inner: Arc<Inner>,
}

struct Inner {
    rpc: Rpc,
    fed: Arc<Fed>,
    /// The minor version of the contract the program says it speaks: the
    /// bridge calls no method added after it (`docs/extensions.md`).
    minor: u32,
}

/// A live terminal's labels, and the generation of the program that holds it.
type Held = (BTreeMap<String, String>, u64);

/// What the feed holds between the poll that fills it and the part that
/// reads it.
#[derive(Default)]
struct Fed {
    updates: Mutex<Vec<Update>>,
    listed: Mutex<Option<Vec<Update>>>,
    problem: Mutex<Option<String>>,
    following: AtomicBool,
    polling: AtomicBool,
    wake: Mutex<Wake>,
    /// The terminals reported and not reported ended, with their labels and
    /// the generation of the program that reported them ([`Rpc::generation`]).
    live: Mutex<BTreeMap<TerminalId, Held>>,
    /// Held for a whole poll, and by a start, so polls run one at a time and a start's
    /// terminal is not dropped by a list asked for before it.
    polling_now: Mutex<()>,
    retry: Mutex<(u32, Option<Instant>)>,
}

/// Starts the runner extension `id` as `launch` says and asks it what it is: an
/// extension of another family or another major version is refused, naming
/// both.
pub fn start(id: &str, launch: impl Into<Launch>) -> Result<Bridged, String> {
    let rpc = Rpc::new(id, wire::FAMILY, wire::MAJOR, wire::MINOR, launch);
    let minor = rpc
        .discover()?
        .protocol
        .rsplit_once('.')
        .and_then(|(_, m)| m.parse().ok())
        .unwrap_or(0);
    Ok(Bridged {
        inner: Arc::new(Inner {
            rpc,
            fed: Arc::default(),
            minor,
        }),
    })
}

/// A runner error as the extension's answer gives it.
fn runner_error(failed: Failed) -> RunnerError {
    match failed {
        Failed::Answered { message, data } => data
            .and_then(|d| serde_json::from_value::<RunnerError>(d).ok())
            .unwrap_or(RunnerError::Other(message)),
        Failed::Unanswered(why) | Failed::Stopped(why) => RunnerError::Other(why),
        Failed::Refused(why) => RunnerError::Unreached(why),
    }
}

impl Bridged {
    /// The transport, for a test that records what crosses it.
    pub fn rpc(&self) -> &Rpc {
        &self.inner.rpc
    }

    /// Its calls that change something ([`Rpc::acts`]).
    pub fn acts(&self) -> std::collections::BTreeSet<String> {
        self.inner.rpc.acts()
    }

    /// Sends `request`, starting the program again first when `restart` and
    /// it has exited, and gives the reply with the generation of the program
    /// that answered.
    fn ask_on(
        &self,
        request: &Request,
        wait: Duration,
        restart: bool,
    ) -> Result<(Reply, u64), Failed> {
        let id = self.inner.rpc.id();
        let (method, params) = rpc::split(request).map_err(Failed::Unanswered)?;
        let (result, generation) = self.inner.rpc.call_on(&method, params, wait, restart)?;
        let reply = rpc::joined(&method, result)
            .map_err(|e| Failed::Unanswered(format!("extension {id}: {e}")))?;
        Ok((reply, generation))
    }

    fn ask_within(&self, request: &Request, wait: Duration) -> Result<Reply, RunnerError> {
        self.ask_on(request, wait, true)
            .map(|(reply, _)| reply)
            .map_err(runner_error)
    }

    fn ask(&self, request: &Request) -> Result<Reply, RunnerError> {
        self.ask_within(request, rpc::WAIT)
    }

    fn wrong_text(&self, method: &str, reply: &Reply) -> String {
        format!(
            "extension {}: {method} was answered as another method: {reply:?}",
            self.inner.rpc.id()
        )
    }

    fn wrong(&self, method: &str, reply: &Reply) -> RunnerError {
        RunnerError::Other(self.wrong_text(method, reply))
    }

    /// Asks a running program for its feed and keeps each answer as it comes,
    /// so a program that exits part way loses none it gave. A program that is
    /// not running is not started again: that is [`Failed::Stopped`].
    fn ask_feed(&self, news: &mut bool) -> Result<(), Failed> {
        let fed = &self.inner.fed;
        let ask = |request: &Request| self.ask_on(request, rpc::WAIT, false);
        let (updates, generation) = match ask(&Request::Updates)? {
            (Reply::Updates(u), g) => (u, g),
            (other, _) => return Err(Failed::Unanswered(self.wrong_text("updates", &other))),
        };
        {
            let mut live = lock(&fed.live);
            for u in &updates {
                if matches!(u.status, Status::Gone | Status::Lost) {
                    live.remove(&u.terminal);
                } else {
                    live.insert(u.terminal.clone(), (u.labels.clone(), generation));
                }
            }
        }
        *news |= !updates.is_empty();
        lock(&fed.updates).extend(updates);
        let (listed, generation) = match ask(&Request::Listed)? {
            (Reply::Listed(l), g) => (l, g),
            (other, _) => return Err(Failed::Unanswered(self.wrong_text("listed", &other))),
        };
        if let Some(list) = &listed {
            let mut live = lock(&fed.live);
            live.retain(|_, (_, g)| *g != generation);
            live.extend(
                list.iter()
                    .map(|u| (u.terminal.clone(), (u.labels.clone(), generation))),
            );
            *news = true;
            *lock(&fed.listed) = listed;
        }
        let problem = match ask(&Request::Problem)? {
            (Reply::Problem(p), _) => p,
            (other, _) => return Err(Failed::Unanswered(self.wrong_text("problem", &other))),
        };
        let following = match ask(&Request::Following)? {
            (Reply::Following(f), _) => f,
            (other, _) => return Err(Failed::Unanswered(self.wrong_text("following", &other))),
        };
        *lock(&fed.problem) = problem;
        fed.following.store(following, Ordering::SeqCst);
        Ok(())
    }

    /// Asks the extension for its feed once and keeps what it answers. The terminals
    /// of each program that has exited are reported lost first. A program that is not
    /// running is not started again here.
    pub fn poll(&self) {
        self.poll_with_clock(Instant::now);
    }

    fn poll_with_clock(&self, clock: impl Fn() -> Instant) {
        let fed = &self.inner.fed;
        let _turn = lock(&fed.polling_now);
        let mut news = false;
        let exits = self.inner.rpc.exits();
        {
            let mut live = lock(&fed.live);
            let ended: Vec<TerminalId> = live
                .iter()
                .filter(|(_, (_, g))| *g <= exits)
                .map(|(t, _)| t.clone())
                .collect();
            let mut updates = lock(&fed.updates);
            for terminal in ended {
                if let Some((labels, _)) = live.remove(&terminal) {
                    news = true;
                    updates.push(Update {
                        terminal,
                        labels,
                        status: Status::Lost,
                        doing: None,
                        turns: None,
                    });
                }
            }
        }
        if lock(&fed.retry).1.is_some_and(|at| clock() < at) {
            if news {
                lock(&fed.wake).wake();
            }
            return;
        }
        let result = self.ask_feed(&mut news);
        let delay = {
            let mut retry = lock(&fed.retry);
            if result.is_ok() {
                *retry = (0, None);
                None
            } else {
                retry.0 = retry.0.saturating_add(1);
                let delay = POLL
                    .saturating_mul(1u32 << retry.0.saturating_sub(1).min(31))
                    .min(Duration::from_secs(60));
                retry.1 = Some(clock() + delay);
                Some((retry.0, delay))
            }
        };
        match result {
            Ok(()) => {}
            Err(Failed::Stopped(_)) => {
                news |= fed.following.swap(false, Ordering::SeqCst);
                let mut problem = lock(&fed.problem);
                if problem.is_none() {
                    *problem = Some(format!(
                        "runner {}: its program is not running; it is started again when the \
                         runner is followed again",
                        self.inner.rpc.id()
                    ));
                    news = true;
                }
            }
            Err(e) => {
                *lock(&fed.problem) = Some(format!("runner {}: {e}", self.inner.rpc.id()));
                fed.following.store(false, Ordering::SeqCst);
                news = true;
            }
        }
        if let Some((failures, delay)) = delay {
            let mut problem = lock(&fed.problem);
            if let Some(why) = problem.as_mut() {
                if let Some(at) = why.find("; feed failed ") {
                    why.truncate(at);
                }
                why.push_str(&format!(
                    "; feed failed {failures} time(s), retry in {} ms",
                    delay.as_millis()
                ));
            }
        }
        if news {
            lock(&fed.wake).wake();
        }
    }

    /// Starts the feed's thread, once. It holds the runner weakly and ends
    /// when the runner is dropped.
    fn keep_polling(&self) {
        if self.inner.fed.polling.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let spawned = std::thread::Builder::new()
            .name(format!("extension {} feed", self.inner.rpc.id()))
            .spawn(move || {
                while let Some(inner) = weak.upgrade() {
                    Bridged { inner }.poll();
                    std::thread::sleep(POLL);
                }
            });
        if spawned.is_err() {
            self.inner.fed.polling.store(false, Ordering::SeqCst);
        }
    }
}

impl Runner for Bridged {
    fn id(&self) -> &'static str {
        self.inner.rpc.id()
    }

    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        let _turn = lock(&self.inner.fed.polling_now);
        match self
            .ask_on(&Request::Start(start.clone()), rpc::WAIT, true)
            .map_err(runner_error)?
        {
            (Reply::Start(t), generation) => {
                lock(&self.inner.fed.live).insert(t.clone(), (start.labels.clone(), generation));
                *lock(&self.inner.fed.retry) = (0, None);
                Ok(t)
            }
            (other, _) => Err(self.wrong("start", &other)),
        }
    }

    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        let request = Request::Exec {
            machine: machine.map(String::from),
            program: program.clone(),
            limit_ms: None,
        };
        match self.ask_within(&request, EXEC_WAIT)? {
            Reply::Exec(out) => Ok(out),
            other => Err(self.wrong("exec", &other)),
        }
    }

    fn exec_within(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: Duration,
    ) -> Result<String, RunnerError> {
        let request = Request::Exec {
            machine: machine.map(String::from),
            program: program.clone(),
            limit_ms: Some(u64::try_from(limit.as_millis()).unwrap_or(u64::MAX)),
        };
        match self.ask_within(&request, limit + rpc::WAIT)? {
            Reply::Exec(out) => Ok(out),
            other => Err(self.wrong("exec", &other)),
        }
    }

    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        let request = Request::Send {
            terminal: terminal.clone(),
            text: text.into(),
            only_if_idle,
        };
        match self.ask_within(&request, SEND_WAIT)? {
            Reply::Send(d) => Ok(d),
            other => Err(self.wrong("send", &other)),
        }
    }

    fn enter(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        match self.ask(&Request::Enter {
            terminal: terminal.clone(),
        })? {
            Reply::Enter => Ok(()),
            other => Err(self.wrong("enter", &other)),
        }
    }

    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        match self.ask(&Request::Screen {
            terminal: terminal.clone(),
        })? {
            Reply::Screen(s) => Ok(s),
            other => Err(self.wrong("screen", &other)),
        }
    }

    fn status(&self, terminal: &TerminalId) -> Result<Seen, RunnerError> {
        if self.inner.minor < 3 {
            return Err(RunnerError::NotBuilt("reading a terminal's status".into()));
        }
        match self.ask(&Request::Status {
            terminal: terminal.clone(),
        })? {
            Reply::Status(s) => Ok(s),
            other => Err(self.wrong("status", &other)),
        }
    }

    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        match self.ask(&Request::Stop {
            terminal: terminal.clone(),
        })? {
            Reply::Stop => Ok(()),
            other => Err(self.wrong("stop", &other)),
        }
    }

    /// Starts the program when it is not running, asks it to follow, and
    /// starts the feed's thread.
    fn follow(&self) -> Result<(), RunnerError> {
        let followed = match self.ask(&Request::Follow) {
            Ok(Reply::Follow) => Ok(()),
            Ok(other) => Err(self.wrong("follow", &other)),
            Err(e) => Err(e),
        };
        if followed.is_ok() {
            *lock(&self.inner.fed.retry) = (0, None);
        }
        self.keep_polling();
        self.poll();
        followed
    }

    fn feed(&self) -> Arc<dyn Feed> {
        Arc::new(Bridged {
            inner: Arc::clone(&self.inner),
        })
    }
}

impl Feed for Bridged {
    fn updates(&self) -> Vec<Update> {
        std::mem::take(&mut *lock(&self.inner.fed.updates))
    }

    fn listed(&self) -> Option<Vec<Update>> {
        lock(&self.inner.fed.listed).take()
    }

    fn latest(&self, terminal: &TerminalId) -> Option<Status> {
        runner::latest_of(&lock(&self.inner.fed.updates), terminal)
    }

    fn problem(&self) -> Option<String> {
        lock(&self.inner.fed.problem).clone()
    }

    fn following(&self) -> bool {
        self.inner.fed.following.load(Ordering::SeqCst)
    }

    fn wake_with(&self, wake: Wake) {
        *lock(&self.inner.fed.wake) = wake;
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn a_stopped_feed_backs_off_and_early_polls_do_not_repeat_the_failure() {
        let runner = Bridged {
            inner: Arc::new(Inner {
                rpc: Rpc::new(
                    "colon",
                    wire::FAMILY,
                    wire::MAJOR,
                    wire::MINOR,
                    vec!["false".into()],
                ),
                fed: Arc::default(),
                minor: wire::MINOR,
            }),
        };
        let mut now = Instant::now();
        for (n, ms) in [
            250, 500, 1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000,
        ]
        .into_iter()
        .enumerate()
        {
            runner.poll_with_clock(|| now);
            assert_eq!(
                *lock(&runner.inner.fed.retry),
                ((n + 1) as u32, Some(now + Duration::from_millis(ms)))
            );
            assert!(
                runner
                    .problem()
                    .expect("visible")
                    .contains(&format!("feed failed {} time(s)", n + 1))
            );
            runner.poll_with_clock(|| now + Duration::from_millis(ms - 1));
            assert_eq!(lock(&runner.inner.fed.retry).0, (n + 1) as u32);
            now += Duration::from_millis(ms);
        }
    }
}
