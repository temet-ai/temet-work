//! A runner from outside the repository: a program that answers the runner
//! contract (`runner::wire`) over JSON-RPC lines ([`crate::rpc`]).
//!
//! The contract carries the feed's methods as requests, so a thread of the
//! bridge's asks for them ([`Bridged::poll`]) every [`POLL`], from the first
//! `follow` on, and keeps what they answer for the part, which reads the feed
//! on the daemon's loop without waiting. When the program exits, each terminal
//! it reported and did not report ended is reported lost, since its program
//! went with it. The poll does not start it again: the feed reads as not
//! following, and the runner part's next `follow` (or any other call) does.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use runner::wire::{self, Reply, Request};
use runner::{
    Delivery, Feed, Program, Runner, RunnerError, Start, Status, TerminalId, Update, Wake,
};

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
}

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
    /// The terminals reported and not reported ended, with their labels.
    live: Mutex<BTreeMap<TerminalId, BTreeMap<String, String>>>,
    /// The program's exits already turned into lost terminals.
    exits: AtomicU64,
    /// Held for a whole poll, so polls run one at a time: a poll that returns
    /// has kept what any poll running when it began was answered.
    polling_now: Mutex<()>,
}

/// Starts the runner extension `id` as `command` and asks it what it is: an
/// extension of another family or another major version is refused, naming
/// both.
pub fn start(id: &str, command: Vec<String>) -> Result<Bridged, String> {
    let rpc = Rpc::new(id, wire::FAMILY, wire::MAJOR, wire::MINOR, command);
    rpc.discover()?;
    Ok(Bridged {
        inner: Arc::new(Inner {
            rpc,
            fed: Arc::default(),
        }),
    })
}

/// A runner error as the extension's answer gives it.
fn runner_error(failed: Failed) -> RunnerError {
    match failed {
        Failed::Answered { message, data } => data
            .and_then(|d| serde_json::from_value::<RunnerError>(d).ok())
            .unwrap_or(RunnerError::Other(message)),
        Failed::Unanswered(why) => RunnerError::Other(why),
    }
}

impl Bridged {
    /// The transport, for a test that records what crosses it.
    pub fn rpc(&self) -> &Rpc {
        &self.inner.rpc
    }

    fn ask_within(&self, request: &Request, wait: Duration) -> Result<Reply, RunnerError> {
        let id = self.inner.rpc.id();
        let (method, params) = rpc::split(request).map_err(RunnerError::Other)?;
        let result = self
            .inner
            .rpc
            .call(&method, params, wait)
            .map_err(runner_error)?;
        rpc::joined(&method, result).map_err(|e| RunnerError::Other(format!("extension {id}: {e}")))
    }

    fn ask(&self, request: &Request) -> Result<Reply, RunnerError> {
        self.ask_within(request, rpc::WAIT)
    }

    fn wrong(&self, method: &str, reply: &Reply) -> RunnerError {
        RunnerError::Other(format!(
            "extension {}: {method} was answered as another method: {reply:?}",
            self.inner.rpc.id()
        ))
    }

    /// Asks the extension for its feed once and keeps what it answers: what
    /// the feed's thread does every [`POLL`], and what a test calls to read
    /// what was just done. Terminals of a program that exited since the last
    /// poll are reported lost first. A program that is not running is not
    /// started again here: the feed reads as not following, and the runner
    /// part's next `follow`, with its backoff, starts it.
    pub fn poll(&self) {
        let fed = &self.inner.fed;
        // A test or the contract's settle polls beside the feed's thread; the
        // updates that thread was answered are kept before this poll returns.
        let _turn = lock(&fed.polling_now);
        let mut news = false;
        // Read before the exits: a program that reads as stopped has had its
        // exit counted.
        let running = self.inner.rpc.running();
        let exits = self.inner.rpc.exits();
        if fed.exits.swap(exits, Ordering::SeqCst) != exits {
            let lost = std::mem::take(&mut *lock(&fed.live));
            news |= !lost.is_empty();
            lock(&fed.updates).extend(lost.into_iter().map(|(terminal, labels)| Update {
                terminal,
                labels,
                status: Status::Lost,
                doing: None,
                turns: None,
            }));
        }
        if !running {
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
            drop(problem);
            if news {
                lock(&fed.wake).wake();
            }
            return;
        }
        let asked = (|| -> Result<(), RunnerError> {
            let updates = match self.ask(&Request::Updates)? {
                Reply::Updates(u) => u,
                other => return Err(self.wrong("updates", &other)),
            };
            let listed = match self.ask(&Request::Listed)? {
                Reply::Listed(l) => l,
                other => return Err(self.wrong("listed", &other)),
            };
            let problem = match self.ask(&Request::Problem)? {
                Reply::Problem(p) => p,
                other => return Err(self.wrong("problem", &other)),
            };
            let following = match self.ask(&Request::Following)? {
                Reply::Following(f) => f,
                other => return Err(self.wrong("following", &other)),
            };
            {
                let mut live = lock(&fed.live);
                if let Some(list) = &listed {
                    *live = list
                        .iter()
                        .map(|u| (u.terminal.clone(), u.labels.clone()))
                        .collect();
                }
                for u in &updates {
                    if matches!(u.status, Status::Gone | Status::Lost) {
                        live.remove(&u.terminal);
                    } else {
                        live.insert(u.terminal.clone(), u.labels.clone());
                    }
                }
            }
            news |= !updates.is_empty() || listed.is_some();
            lock(&fed.updates).extend(updates);
            if listed.is_some() {
                *lock(&fed.listed) = listed;
            }
            *lock(&fed.problem) = problem;
            fed.following.store(following, Ordering::SeqCst);
            Ok(())
        })();
        if let Err(e) = asked {
            *lock(&fed.problem) = Some(format!("runner {}: {e}", self.inner.rpc.id()));
            fed.following.store(false, Ordering::SeqCst);
            news = true;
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
        match self.ask(&Request::Start(start.clone()))? {
            Reply::Start(t) => {
                // Known at once, so a program that exits before the next poll
                // still reports this terminal lost.
                lock(&self.inner.fed.live).insert(t.clone(), start.labels.clone());
                Ok(t)
            }
            other => Err(self.wrong("start", &other)),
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
