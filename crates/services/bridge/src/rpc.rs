//! The transport every bridge speaks: one child process per extension, and
//! JSON-RPC 2.0 lines over its standard input and output.
//!
//! A request names its method as `FAMILY.METHOD` (`harness.program`), the
//! method as the family's wire `Request` tags it, and carries that request's
//! params with `_meta` added: the protocol the host speaks
//! (`harness/1.0`) and the features it uses. The answer's `result` is the
//! wire `Reply`'s; a failure is a JSON-RPC error whose `data` is the family's
//! error type. Requests are stateless: there is no handshake, and `discover`,
//! the first request, only asks the extension what it is. Unknown fields and
//! features are ignored, missing ones take their defaults.
//!
//! The child is started when the bridge is made, and again on the next call
//! after it exits. Calls may run at once: each waits for the answer with its
//! own id. A line on standard output that is not JSON-RPC is skipped and
//! named on the daemon's standard error; the child's own standard error is
//! the daemon's. The child's standard input closes when the bridge is dropped
//! or the daemon's process ends, however it ends, and an extension exits at
//! the end of its input; the bridge also kills it when it is dropped.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

/// How long a call waits for its answer, unless it says otherwise.
pub const WAIT: Duration = Duration::from_secs(10);

/// How many children a call writes to before it gives up, when each it finds
/// has exited before the line reached it.
const TRIES: u32 = 3;

/// A running child's input, its calls waiting for answers, and whether it
/// has exited.
type Handles = (
    Arc<Mutex<ChildStdin>>,
    Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    Arc<AtomicBool>,
);

/// The variables an extension's program is started with, when the daemon has
/// them; every other variable of the daemon's is left out.
pub const PASSED_ON: &[&str] = &["PATH", "HOME", "LANG", "TMPDIR", "XDG_RUNTIME_DIR"];

/// What `discover` answers: what the extension is.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Discovered {
    /// Its family, as the family's schema folder names it: `harness`,
    /// `runner` or `tracker`.
    pub family: String,
    /// The contract it speaks, as `FAMILY/MAJOR.MINOR` (`harness/1.0`).
    pub protocol: String,
    /// The features it has; one this build does not know is ignored.
    #[serde(default)]
    pub features: Vec<String>,
}

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// The extension answered with an error: its message, and its `data`, the
    /// family's error type, when it gave one.
    Answered {
        /// The error's message.
        message: String,
        /// The error's `data`.
        data: Option<Value>,
    },
    /// No answer came: the program could not be started or did not answer in
    /// time. The text says which.
    Unanswered(String),
    /// The program was not running, or exited before it answered, and the
    /// call was not to start it again. The text says which.
    Stopped(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Answered { message, .. } | Self::Unanswered(message) | Self::Stopped(message) => {
                f.write_str(message)
            }
        }
    }
}

/// One extension's child process and the calls waiting on it. Cloning shares
/// the child.
#[derive(Clone)]
pub struct Rpc {
    inner: Arc<Inner>,
}

struct Inner {
    id: &'static str,
    family: &'static str,
    major: u32,
    minor: u32,
    command: Vec<String>,
    live: Mutex<Option<Live>>,
    next: AtomicU64,
    exits: Arc<AtomicU64>,
    /// How many children have been started: the generation of the newest.
    spawns: AtomicU64,
    recorded: Mutex<Option<Vec<Value>>>,
}

/// The running child.
struct Live {
    /// Which child it is, counting from 1: child `g` has exited once
    /// [`Rpc::exits`] reaches `g`, since each is stopped before the next starts.
    generation: u64,
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    gone: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `id` as a `&'static str`, which the runtime and runner traits give as their
/// id. Each distinct id is kept once for the life of the process; the ids come
/// from the machine file at start, a handful at most.
pub fn intern(id: &str) -> &'static str {
    static IDS: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut ids = lock(&IDS);
    if let Some(found) = ids.get(id) {
        return found;
    }
    let leaked: &'static str = Box::leak(id.to_string().into_boxed_str());
    ids.insert(leaked);
    leaked
}

impl Rpc {
    /// The bridge to the extension `id` of `family`, whose contract this build
    /// speaks at `major.minor`, run as `command`. Nothing is started until the
    /// first call.
    pub fn new(
        id: &str,
        family: &'static str,
        major: u32,
        minor: u32,
        command: Vec<String>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                id: intern(id),
                family,
                major,
                minor,
                command,
                live: Mutex::new(None),
                next: AtomicU64::new(1),
                exits: Arc::new(AtomicU64::new(0)),
                spawns: AtomicU64::new(0),
                recorded: Mutex::new(None),
            }),
        }
    }

    /// The extension's id.
    pub fn id(&self) -> &'static str {
        self.inner.id
    }

    /// The protocol this build speaks for the family, as `_meta` names it.
    pub fn protocol(&self) -> String {
        format!(
            "{}/{}.{}",
            self.inner.family, self.inner.major, self.inner.minor
        )
    }

    /// How many times the child has exited since the bridge was made.
    pub fn exits(&self) -> u64 {
        self.inner.exits.load(Ordering::SeqCst)
    }

    /// Whether the child is running now.
    pub fn running(&self) -> bool {
        lock(&self.inner.live)
            .as_ref()
            .is_some_and(|l| !l.gone.load(Ordering::SeqCst))
    }

    /// From now on, keeps each call: its method, the params sent and what came
    /// back, for a test that checks them against the schema ([`Rpc::recorded`]).
    pub fn record(&self) {
        *lock(&self.inner.recorded) = Some(Vec::new());
    }

    /// The calls kept since [`Rpc::record`], each as `{"method", "params",
    /// "result"}` or `{"method", "params", "error"}`.
    pub fn recorded(&self) -> Vec<Value> {
        lock(&self.inner.recorded).clone().unwrap_or_default()
    }

    /// Asks the extension what it is, and refuses one of another family or of a
    /// major version this build does not speak, naming both.
    pub fn discover(&self) -> Result<Discovered, String> {
        let id = self.inner.id;
        let found = self.discovered()?;
        let (family, version) = found
            .protocol
            .split_once('/')
            .unwrap_or((found.protocol.as_str(), ""));
        if found.family != self.inner.family || family != self.inner.family {
            return Err(format!(
                "extension {id} is a {} extension speaking {}; it is configured as a {} \
                 extension, which this build speaks as {}/{}",
                found.family,
                found.protocol,
                self.inner.family,
                self.inner.family,
                self.inner.major
            ));
        }
        let major = version
            .split('.')
            .next()
            .and_then(|m| m.parse::<u32>().ok());
        if major != Some(self.inner.major) {
            return Err(format!(
                "extension {id} speaks {}; this build speaks {}/{}",
                found.protocol, self.inner.family, self.inner.major
            ));
        }
        Ok(found)
    }

    /// What the extension says it is, whatever its family and version: what
    /// `temet-work ext test` asks first, to pick the contract it runs.
    pub fn discovered(&self) -> Result<Discovered, String> {
        let id = self.inner.id;
        let answer = self
            .call("discover", Value::Null, WAIT)
            .map_err(|e| format!("extension {id}: discover: {e}"))?;
        serde_json::from_value(answer)
            .map_err(|e| format!("extension {id}: discover's answer is not what it gives: {e}"))
    }

    /// Calls the family's `method` with `params` and waits up to `wait` for
    /// the answer's `result`, starting the program again first when it has
    /// exited.
    pub fn call(&self, method: &str, params: Value, wait: Duration) -> Result<Value, Failed> {
        self.call_with(method, params, serde_json::Map::new(), wait)
    }

    /// [`Rpc::call`], with `meta`'s entries added to this one request's
    /// `_meta`, such as a tracker's secret. They are sent to the program and
    /// nowhere else: [`Rpc::record`] keeps the params without `_meta`.
    pub fn call_with(
        &self,
        method: &str,
        params: Value,
        meta: serde_json::Map<String, Value>,
        wait: Duration,
    ) -> Result<Value, Failed> {
        self.call_meta(method, params, meta, wait, true)
            .map(|(result, _)| result)
    }

    /// [`Rpc::call`], also giving which child answered ([`Rpc::generation`]).
    /// With `restart` false a program that has exited is not started again:
    /// the call fails as [`Failed::Stopped`].
    pub fn call_on(
        &self,
        method: &str,
        params: Value,
        wait: Duration,
        restart: bool,
    ) -> Result<(Value, u64), Failed> {
        self.call_meta(method, params, serde_json::Map::new(), wait, restart)
    }

    fn call_meta(
        &self,
        method: &str,
        params: Value,
        meta: serde_json::Map<String, Value>,
        wait: Duration,
        restart: bool,
    ) -> Result<(Value, u64), Failed> {
        let name = if method == "discover" {
            method.to_string()
        } else {
            format!("{}.{method}", self.inner.family)
        };
        let mut sent = match params {
            Value::Null => json!({}),
            Value::Object(o) => Value::Object(o),
            other => {
                return Err(Failed::Unanswered(format!(
                    "{name}: the params are not an object: {other}"
                )));
            }
        };
        let kept = sent.clone();
        let mut sent_meta = meta;
        sent_meta.insert("protocol".into(), self.protocol().into());
        sent_meta.insert("features".into(), json!([]));
        sent["_meta"] = Value::Object(sent_meta);
        let n = self.inner.next.fetch_add(1, Ordering::SeqCst);
        let line = json!({ "jsonrpc": "2.0", "id": n, "method": name, "params": sent });
        let answer = self.send(n, &line, wait, restart);
        if let Some(calls) = lock(&self.inner.recorded).as_mut() {
            let mut call = json!({ "method": method, "params": kept });
            if let Ok((v, _)) = &answer {
                match v.get("error") {
                    Some(e) => call["error"] = e.get("data").cloned().unwrap_or(Value::Null),
                    None => call["result"] = v.get("result").cloned().unwrap_or(Value::Null),
                }
            }
            calls.push(call);
        }
        let (answer, generation) = answer?;
        if let Some(error) = answer.get("error") {
            return Err(Failed::Answered {
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("the extension gave an error with no message")
                    .to_string(),
                data: error.get("data").cloned(),
            });
        }
        Ok((
            answer.get("result").cloned().unwrap_or(Value::Null),
            generation,
        ))
    }

    /// How many children have been started: the newest one's generation.
    pub fn generation(&self) -> u64 {
        self.inner.spawns.load(Ordering::SeqCst)
    }

    /// The running child's input, its calls waiting for answers, whether it
    /// has exited, and its generation. A child that has exited, though its
    /// reader may not have seen it yet, is replaced by a new one first, or,
    /// without `restart`, is [`Failed::Stopped`].
    fn running_child(&self, restart: bool) -> Result<(Handles, u64), Failed> {
        let mut live = lock(&self.inner.live);
        let fresh = match live.take() {
            Some(mut l) => {
                let exited =
                    l.gone.load(Ordering::SeqCst) || !matches!(l.child.try_wait(), Ok(None));
                if !exited {
                    l
                } else if restart {
                    let _ = l.child.kill();
                    let _ = l.child.wait();
                    self.spawn()?
                } else {
                    *live = Some(l);
                    return Err(self.not_running());
                }
            }
            None if restart => self.spawn()?,
            None => return Err(self.not_running()),
        };
        let handles = (
            Arc::clone(&fresh.stdin),
            Arc::clone(&fresh.pending),
            Arc::clone(&fresh.gone),
        );
        let generation = fresh.generation;
        *live = Some(fresh);
        Ok((handles, generation))
    }

    /// Writes `line` and waits for the answer with id `n`, giving it with the
    /// generation of the child that answered. A child found to have exited
    /// before the line reached it is started again and the line written to the
    /// new one, up to [`TRIES`] times; without `restart` the call fails.
    fn send(
        &self,
        n: u64,
        line: &Value,
        wait: Duration,
        restart: bool,
    ) -> Result<(Value, u64), Failed> {
        let (tx, rx) = mpsc::channel();
        let mut text = line.to_string();
        text.push('\n');
        let mut tried = 0;
        let (pending, generation) = loop {
            tried += 1;
            let ((stdin, pending, gone), generation) = self.running_child(restart)?;
            {
                // The reader marks the child gone and drops the waiting calls
                // under this lock, so a call put in after that never waits
                // for an answer no reader will give.
                let mut waiting = lock(&pending);
                if gone.load(Ordering::SeqCst) {
                    if restart && tried < TRIES {
                        continue;
                    }
                    return Err(self.exited());
                }
                waiting.insert(n, tx.clone());
            }
            let written = {
                let mut stdin = lock(&stdin);
                stdin
                    .write_all(text.as_bytes())
                    .and_then(|()| stdin.flush())
            };
            match written {
                Ok(()) => break (pending, generation),
                Err(e) => {
                    lock(&pending).remove(&n);
                    // Its input is closed: the next try starts it again.
                    gone.store(true, Ordering::SeqCst);
                    if !restart || tried >= TRIES {
                        return Err(Failed::Stopped(format!(
                            "extension {}: cannot write to its program: {e}",
                            self.inner.id
                        )));
                    }
                }
            }
        };
        // Only the waiting call's copy is left, so the reader dropping it on
        // the child's exit ends the wait.
        drop(tx);
        match rx.recv_timeout(wait) {
            Ok(answer) => Ok((answer, generation)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&pending).remove(&n);
                Err(Failed::Unanswered(format!(
                    "extension {}: no answer within {} s",
                    self.inner.id,
                    wait.as_secs()
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.exited()),
        }
    }

    fn exited(&self) -> Failed {
        Failed::Stopped(format!(
            "extension {}: its program exited before it answered",
            self.inner.id
        ))
    }

    fn not_running(&self) -> Failed {
        Failed::Stopped(format!(
            "extension {}: its program is not running",
            self.inner.id
        ))
    }

    /// Starts the child, with the variables [`PASSED_ON`] only, in the home
    /// folder, and the thread that reads its answers.
    fn spawn(&self) -> Result<Live, Failed> {
        let inner = &self.inner;
        let Some((program, args)) = inner.command.split_first() else {
            return Err(Failed::Unanswered(format!(
                "extension {}: its command is empty",
                inner.id
            )));
        };
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .envs(
                PASSED_ON
                    .iter()
                    .filter_map(|k| Some((*k, std::env::var_os(k)?))),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if let Some(home) = std::env::var_os("HOME") {
            command.current_dir(home);
        }
        let mut child = command.spawn().map_err(|e| {
            Failed::Unanswered(format!(
                "extension {}: cannot start {program}: {e}",
                inner.id
            ))
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(Failed::Unanswered(format!(
                "extension {}: its program has no pipes",
                inner.id
            )));
        };
        let pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>> = Arc::default();
        let gone = Arc::new(AtomicBool::new(false));
        let reader = Reader {
            id: inner.id,
            pending: Arc::clone(&pending),
            gone: Arc::clone(&gone),
            exits: Arc::clone(&self.inner.exits),
        };
        std::thread::Builder::new()
            .name(format!("extension {}", inner.id))
            .spawn(move || reader.read(stdout))
            .map_err(|e| Failed::Unanswered(format!("extension {}: {e}", inner.id)))?;
        Ok(Live {
            generation: inner.spawns.fetch_add(1, Ordering::SeqCst) + 1,
            child,
            stdin: Arc::new(Mutex::new(stdin)),
            pending,
            gone,
        })
    }
}

/// The thread that reads a child's standard output.
struct Reader {
    id: &'static str,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    gone: Arc<AtomicBool>,
    exits: Arc<AtomicU64>,
}

impl Reader {
    fn read(self, stdout: std::process::ChildStdout) {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let answer = serde_json::from_str::<Value>(&line).ok().filter(|v| {
                v.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
                    && (v.get("result").is_some() || v.get("error").is_some())
            });
            let Some(answer) = answer else {
                let first: String = line.chars().take(200).collect();
                eprintln!(
                    "extension {}: skipped a line that is not JSON-RPC: {first}",
                    self.id
                );
                continue;
            };
            let Some(n) = answer.get("id").and_then(Value::as_u64) else {
                eprintln!("extension {}: skipped an answer with no id", self.id);
                continue;
            };
            if let Some(tx) = lock(&self.pending).remove(&n) {
                let _ = tx.send(answer);
            }
        }
        // The exit is counted before the child reads as gone, so whoever sees
        // it gone also sees it counted. The calls still waiting hear that it
        // exited; marking it gone under the same lock keeps a call from being
        // put in after them.
        self.exits.fetch_add(1, Ordering::SeqCst);
        let mut waiting = lock(&self.pending);
        self.gone.store(true, Ordering::SeqCst);
        waiting.clear();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(mut live) = lock(&self.live).take() {
            let _ = live.child.kill();
            let _ = live.child.wait();
        }
    }
}

/// The method a wire request names and its params, as the family's `Request`
/// serializes: `{"method": M, "params": P}`, with no params for a method that
/// takes none.
pub fn split<T: serde::Serialize>(request: &T) -> Result<(String, Value), String> {
    let value = serde_json::to_value(request).map_err(|e| e.to_string())?;
    let method = match &value {
        Value::String(m) => m.clone(),
        v => v
            .get("method")
            .and_then(Value::as_str)
            .ok_or("a wire request names its method")?
            .to_string(),
    };
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    Ok((method, params))
}

/// The family's `Reply` to `method`, from the `result` it answered. A method
/// whose reply carries nothing answers `null`, which JSON-RPC needs, and is
/// read as the reply with no result.
pub fn joined<T: serde::de::DeserializeOwned>(method: &str, result: Value) -> Result<T, String> {
    let null = result.is_null();
    serde_json::from_value(json!({ "method": method, "result": result }))
        .or_else(|e| {
            if null {
                serde_json::from_value(json!({ "method": method }))
            } else {
                Err(e)
            }
        })
        .map_err(|e| format!("{method}'s answer is not what it gives: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_kept_once() {
        let a = intern("vimes-runtime");
        let b = intern(&String::from("vimes-runtime"));
        assert!(std::ptr::eq(a, b));
    }

    /// A call right after the program exited, before its reader has seen the
    /// end of its output, starts it again instead of writing to a closed pipe.
    #[test]
    fn a_call_just_after_the_program_exits_starts_it_again() {
        let nobby = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/ext/runtime/nobby"
        );
        let rpc = Rpc::new("nobby", "harness", 1, 0, vec![nobby.into()]);
        rpc.discover().expect("nobby discovers");
        for _ in 0..3 {
            {
                let mut live = lock(&rpc.inner.live);
                let l = live.as_mut().expect("running");
                l.child.kill().expect("killed");
                l.child.wait().expect("reaped");
            }
            rpc.discover()
                .expect("the call starts nobby again and is answered");
        }
    }

    #[test]
    fn a_program_that_cannot_start_is_named() {
        let rpc = Rpc::new("ghost", "harness", 1, 0, vec!["/nonexistent/ghost".into()]);
        let e = rpc.discover().expect_err("no such program");
        assert!(e.contains("cannot start /nonexistent/ghost"), "{e}");
    }
}
