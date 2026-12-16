//! herdr-core terminals, reached over its JSON-RPC socket, one JSON message per
//! line. A reader thread keeps the subscription's events for the runner part's feed
//! ([`Runner::feed`]); in the sandbox nothing opens without [`Herdr::socket`].

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ::runner::{
    Delivery, Feed, Program, Runner, RunnerError, Seen, Start, Status, TerminalId, Update, Wake,
};
use serde_json::{Value, json};

/// The label every terminal this client starts carries, and the subscription's filter.
const OWNER: (&str, &str) = ("owner", "temet-work");

/// The label holding the first word of the argv a terminal was started with.
const PROGRAM: &str = "program";

/// The socket herdr-core listens on: `HC_TERMINAL_SOCKET`, else the default
/// under `XDG_RUNTIME_DIR`.
pub fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HC_TERMINAL_SOCKET").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| !p.is_empty())
        .map(|d| PathBuf::from(d).join("herdr-core").join("default.sock"))
}

fn sandboxed() -> bool {
    std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty())
}

/// An error the core reported, with its stable kind.
#[derive(Debug)]
struct RpcError {
    kind: String,
    message: String,
}

/// The kind of an [`RpcError`] for a request that never reached the core: the
/// connection could not be opened, or the request's line could not be
/// written. It becomes [`RunnerError::Unreached`].
const UNSENT: &str = "unsent";

/// An `UNSENT` error saying why nothing was sent.
fn unsent(e: &RunnerError) -> RpcError {
    RpcError {
        kind: UNSENT.into(),
        message: e.to_string(),
    }
}

/// One connection to the core.
struct Conn {
    core: Option<String>,
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    next: u64,
}

impl Conn {
    /// Connects and says hello. A read waits at most `timeout`, so a core that
    /// stops answering cannot hang the daemon. Every failure here is
    /// [`RunnerError::Unreached`]: no request of the caller's was sent.
    fn open(path: &PathBuf, timeout: Duration) -> Result<Self, RunnerError> {
        let stream = UnixStream::connect(path).map_err(|e| {
            RunnerError::Unreached(format!(
                "cannot reach herdr-core at {}: {e}",
                path.display()
            ))
        })?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| RunnerError::Unreached(e.to_string()))?;
        let reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|e| RunnerError::Unreached(e.to_string()))?,
        );
        let mut conn = Self {
            writer: stream,
            reader,
            next: 0,
            core: None,
        };
        let hello = conn.call("hello", json!({})).map_err(unreached)?;
        conn.core = hello
            .pointer("/core/id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from);
        Ok(conn)
    }

    /// Whether the core has closed this connection, so nothing sent on it arrives.
    fn closed(&mut self) -> bool {
        if self.writer.set_nonblocking(true).is_err() {
            return true;
        }
        let ended = match self.reader.fill_buf() {
            Ok(read) => read.is_empty(),
            Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
        };
        self.writer.set_nonblocking(false).is_err() || ended
    }

    /// Makes a read on this connection, and on its reader, wait at most `wait`.
    fn wait_at_most(&self, wait: Duration) -> std::io::Result<()> {
        self.writer.set_read_timeout(Some(wait))
    }

    /// Sends one request and returns its result, skipping notifications. A
    /// line that cannot be written is an [`UNSENT`] error; a failure after it
    /// was written is `io`, as the core may have acted on it.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.next += 1;
        let id = self.next;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let io = |e: std::io::Error| RpcError {
            kind: "io".into(),
            message: e.to_string(),
        };
        writeln!(self.writer, "{line}").map_err(|e| RpcError {
            kind: UNSENT.into(),
            message: format!("cannot send {method} to herdr-core: {e}"),
        })?;
        let mut buf = String::new();
        loop {
            buf.clear();
            if self.reader.read_line(&mut buf).map_err(io)? == 0 {
                return Err(RpcError {
                    kind: "io".into(),
                    message: "herdr-core closed the connection".into(),
                });
            }
            let Ok(msg) = serde_json::from_str::<Value>(&buf) else {
                continue;
            };
            if msg.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                return Err(RpcError {
                    kind: err
                        .pointer("/data/kind")
                        .and_then(Value::as_str)
                        .unwrap_or("error")
                        .to_string(),
                    message: err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                });
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

fn rpc(e: RpcError) -> RunnerError {
    if e.kind == UNSENT {
        return RunnerError::Unreached(e.message);
    }
    let why = format!("herdr-core: {} ({})", e.message, e.kind);
    if e.kind == "unavailable" {
        return RunnerError::Unreached(why);
    }
    RunnerError::Other(why)
}

/// A failure while a connection was being opened, before any request of the
/// caller's was sent.
fn unreached(e: RpcError) -> RunnerError {
    match rpc(e) {
        RunnerError::Other(why) => RunnerError::Unreached(why),
        e => e,
    }
}

/// `text` as part of a space or tab id: `-` for every character other than A-Z,
/// a-z, 0-9 and `-`, as mike makes the space ids of its fleet seats.
fn id_part(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The labels that put an agent's terminal on the herdr app's screens: a space per
/// group, a tab per issue (`ankh#WATCH-12`), and the agent's name. A start without
/// a `group` and an `agent` label gets none.
fn app_labels(labels: &BTreeMap<String, String>) -> Option<[(&'static str, String); 3]> {
    let (group, agent) = (labels.get("group")?, labels.get("agent")?);
    let (tab, about) = match labels.get("issue") {
        Some(issue) => (issue, issue),
        None => (labels.get("role")?, group),
    };
    let space = id_part(group);
    Some([
        ("herdr.space", format!("sptemet-work-{space}")),
        (
            "herdr.tab",
            format!("tbtemet-work-{space}-{}", id_part(tab)),
        ),
        ("herdr.name", format!("{agent} {about}")),
    ])
}

/// The `terminal.run` parameters for a start: `on` names the machine, and is left
/// out for a terminal on this one. The `program` label keeps the first word of the argv.
fn run_params(start: &Start) -> Value {
    let mut labels = start.labels.clone();
    labels.insert(OWNER.0.into(), OWNER.1.into());
    if let Some(program) = start.program.argv.first() {
        labels.insert(PROGRAM.into(), program.clone());
    }
    for (key, value) in app_labels(&start.labels).into_iter().flatten() {
        labels.insert(key.into(), value);
    }
    let mut params = json!({
        "argv": start.program.argv,
        "cwd": start.cwd,
        "labels": labels,
        "no_notify": true,
        "no_parent": true,
    });
    if !start.program.env.is_empty() {
        params["env"] = Value::Object(
            start
                .program
                .env
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        );
    }
    if let Some(machine) = &start.machine {
        params["on"] = Value::String(machine.clone());
    }
    params
}

/// The `machine.exec` parameters for running `program` to its end: its
/// arguments as given, no shell, a timeout, and `on` for another machine.
fn exec_params(machine: Option<&str>, program: &Program, limit: Duration) -> Value {
    let mut params = json!({
        "argv": program.argv,
        "timeout": limit.as_secs(),
    });
    if !program.env.is_empty() {
        params["env"] = Value::Object(
            program
                .env
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        );
    }
    if let Some(machine) = machine {
        params["on"] = Value::String(machine.to_string());
    }
    params
}

/// Where a program ran, in words.
fn place(machine: Option<&str>) -> String {
    machine.map_or_else(|| "this machine".to_string(), String::from)
}

/// Why a program could not run, when the shell's or the core's answer means
/// it is not on the `PATH` there. herdr-core runs it with that machine's core's
/// own environment, which can differ from an SSH session's.
fn not_on_path(machine: Option<&str>, program: &str) -> String {
    let (whose, on) = match machine {
        Some(m) => (format!("{m}'s"), format!(" --on {m}")),
        None => ("this machine's".to_string(), String::new()),
    };
    format!(
        "{program} is not on {whose} PATH for programs herdr-core runs there; \
         `hc exec{on} which {program}` checks it"
    )
}

/// What `machine.exec` answered for `argv`: an exit of 0 is done, with the program's
/// standard output; anything else is an error ending with the first line of its
/// standard error, or saying to update a program older than `build`.
fn exec_outcome(
    build: Option<&str>,
    machine: Option<&str>,
    argv: &[String],
    limit: Duration,
    result: Result<Value, RpcError>,
) -> Result<String, RunnerError> {
    let program = argv.first().map_or("the program", String::as_str);
    let result = match result {
        Ok(r) => r,
        Err(e) if e.kind == "spawn_failed" && e.message.contains("No such file") => {
            return Err(RunnerError::Other(not_on_path(machine, program)));
        }
        Err(e) => return Err(rpc(e)),
    };
    let stderr = String::from_utf8_lossy(&unbase64(
        result
            .get("stderr")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    ))
    .into_owned();
    let first = stderr.lines().map(str::trim).find(|l| !l.is_empty());
    let no_command = argv.get(1).is_some_and(|command| {
        first.and_then(|l| l.strip_prefix("no command ")) == Some(command.as_str())
    });
    let said = first.map_or_else(String::new, |l| format!(": {l}"));
    if result.get("timed_out").and_then(Value::as_bool) == Some(true) {
        return Err(RunnerError::Other(format!(
            "{program} did not finish on {} within {} s{said}",
            place(machine),
            limit.as_secs()
        )));
    }
    match result.get("code").and_then(Value::as_i64) {
        Some(0) => Ok(String::from_utf8_lossy(&unbase64(
            result
                .get("stdout")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ))
        .into_owned()),
        Some(127) => Err(RunnerError::Other(format!(
            "{} (exit 127){said}",
            not_on_path(machine, program)
        ))),
        Some(2) if no_command => Err(RunnerError::Other(format!(
            "{program} on {} is older than this daemon{}: update it",
            place(machine),
            build.map_or_else(String::new, |b| format!(" (build {b})"))
        ))),
        Some(code) => Err(RunnerError::Other(format!(
            "{program} exited {code} on {}{said}",
            place(machine)
        ))),
        None => Err(RunnerError::Other(format!(
            "{program} was ended by signal {} on {}{said}",
            result
                .get("signal")
                .and_then(Value::as_i64)
                .map_or_else(|| "?".to_string(), |s| s.to_string()),
            place(machine)
        ))),
    }
}

/// Decodes standard base64, as herdr-core sends a program's output. Padding,
/// line breaks and anything else outside the alphabet are skipped.
fn unbase64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).unwrap_or_default());
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// A terminal's status from herdr-core's `state`, `kind` and `msg`. `error` is a
/// turn that ended in an error, such as a usage limit; its `msg`, when the core
/// sends one, says which.
fn status_of(state: Option<&str>, kind: Option<&str>, msg: Option<&str>) -> Status {
    match state {
        Some("idle" | "done") => Status::Between,
        Some("working") => Status::Working,
        Some("blocked") => Status::Blocked {
            kind: kind.unwrap_or("prompt").to_string(),
        },
        Some("error") => Status::Error {
            message: msg.filter(|m| !m.trim().is_empty()).map(String::from),
        },
        _ => Status::Unknown,
    }
}

fn labels_of(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a terminal that has not finished lost its program: it carries the `reason` the
/// program ended for, its argv no longer starts with the `program` label, or, started before
/// that label, it is an agent's with a one-word argv. Not when no argv is listed.
fn lost(t: &Value, labels: &BTreeMap<String, String>) -> bool {
    if t.get("reason")
        .and_then(Value::as_str)
        .is_some_and(|r| !r.is_empty())
    {
        return true;
    }
    let Some(argv) = t
        .get("argv")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    else {
        return false;
    };
    match labels.get(PROGRAM) {
        Some(program) => argv[0].as_str() != Some(program.as_str()),
        None => labels.contains_key("agent") && argv.len() == 1,
    }
}

/// A terminal's status from its facts, as herdr-core lists them.
fn status_in(t: &Value, labels: &BTreeMap<String, String>) -> Status {
    if t.get("state").and_then(Value::as_str) == Some("finished") {
        Status::Gone
    } else if lost(t, labels) {
        Status::Lost
    } else {
        status_of(
            t.pointer("/status/state").and_then(Value::as_str),
            t.pointer("/status/kind").and_then(Value::as_str),
            t.pointer("/status/msg").and_then(Value::as_str),
        )
    }
}

/// What herdr-core last reported of one terminal, which a `turn` event, carrying
/// no status of its own, is reported with.
#[derive(Clone, Debug)]
struct Last {
    status: Status,
    doing: Option<String>,
    /// The turns it has finished: `turn` in its listing and in its `created`
    /// and `turn` events. herdr-core counts one each time the status leaves
    /// working, and sends no turn with a status.
    turns: Option<u64>,
}

/// What the event reader shares with the client and its feed. Nothing holds
/// its lock while it waits on the core.
#[derive(Default)]
struct Shared {
    updates: Vec<Update>,
    labels: BTreeMap<String, BTreeMap<String, String>>,
    /// What each known terminal last reported.
    last: BTreeMap<String, Last>,
    alive: bool,
    /// The last full list of terminals, with their labels, until it is asked for.
    listed: Option<Vec<Update>>,
    /// Why the event subscription could not be opened, at the last try.
    unreachable: Option<String>,
    /// Whether there is nothing to follow: the sandbox is on and no socket of
    /// its own was given ([`Herdr::socket`]).
    quiet: bool,
    /// What the reader calls once it has taken something in.
    wake: Wake,
    /// Signalled under this lock on a terminal update, a list or the end
    /// of the subscription. [`Herdr::stop`] waits here for the end of the
    /// terminal it killed.
    changed: Arc<std::sync::Condvar>,
}

/// The client's feed: what the event reader has taken in.
struct Events(Arc<Mutex<Shared>>);

impl Events {
    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Feed for Events {
    fn updates(&self) -> Vec<Update> {
        std::mem::take(&mut self.shared().updates)
    }

    fn listed(&self) -> Option<Vec<Update>> {
        self.shared().listed.take()
    }

    /// Read from what herdr-core has sent since the last `updates`: an event,
    /// or a snapshot after a missed stretch, that the reader has turned into
    /// updates. They stay for the next `updates`.
    fn latest(&self, terminal: &TerminalId) -> Option<Status> {
        ::runner::latest_of(&self.shared().updates, terminal)
    }

    fn problem(&self) -> Option<String> {
        self.shared()
            .unreachable
            .as_ref()
            .map(|e| format!("agents' states are not coming in: {e}"))
    }

    fn following(&self) -> bool {
        let s = self.shared();
        s.alive || s.quiet
    }

    fn wake_with(&self, wake: Wake) {
        self.shared().wake = wake;
    }
}

/// Where a full list of terminals comes from, which says what a terminal this
/// client knew and the list leaves out has become.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    /// The first list of a subscription: a kept terminal it leaves out reads as lost,
    /// with the labels it had.
    Subscribed,
    /// A list sent on the same subscription after the reader fell behind
    /// (`missed`). The core did not restart, so a terminal it leaves out was
    /// removed, and reads as gone.
    Missed,
}

/// Turns a snapshot of terminals (from subscribing, or after a missed stretch)
/// into one update each, so terminals started before the daemon are known again.
fn take_snapshot(terminals: &Value, s: &mut Shared, list: List) {
    let left_out = match list {
        List::Subscribed => Status::Lost,
        List::Missed => Status::Gone,
    };
    let listed: std::collections::BTreeSet<&str> = terminals
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("address").and_then(Value::as_str))
        .collect();
    let vanished: Vec<String> = s
        .labels
        .keys()
        .filter(|a| !listed.contains(a.as_str()))
        .cloned()
        .collect();
    for addr in vanished {
        let labels = s.labels.remove(&addr).unwrap_or_default();
        let turns = s.last.remove(&addr).and_then(|l| l.turns);
        s.updates.push(Update {
            terminal: TerminalId(addr),
            labels,
            status: left_out.clone(),
            doing: None,
            turns,
        });
    }
    let first = s.updates.len();
    for t in terminals.as_array().into_iter().flatten() {
        let Some(addr) = t.get("address").and_then(Value::as_str) else {
            continue;
        };
        let mut labels = labels_of(t.get("labels"));
        if labels.is_empty()
            && let Some(previous) = s.labels.get(addr).filter(|l| l.contains_key("schedule"))
        {
            labels.clone_from(previous);
        }
        s.labels.insert(addr.to_string(), labels.clone());
        let status = status_in(t, &labels);
        let doing = t
            .pointer("/status/msg")
            .and_then(Value::as_str)
            .map(String::from);
        let turns = t.get("turn").and_then(Value::as_u64);
        report(s, addr, labels, status, doing, turns);
    }
    s.listed = Some(s.updates[first..].to_vec());
}

/// Records what a terminal reports and adds it to the updates.
fn report(
    s: &mut Shared,
    terminal: &str,
    labels: BTreeMap<String, String>,
    status: Status,
    doing: Option<String>,
    turns: Option<u64>,
) {
    s.last.insert(
        terminal.to_string(),
        Last {
            status: status.clone(),
            doing: doing.clone(),
            turns,
        },
    );
    s.updates.push(Update {
        terminal: TerminalId(terminal.to_string()),
        labels,
        status,
        doing,
        turns,
    });
}

/// Turns one event into its terminal's update, when it changes one's status or its
/// turn count, and keeps the labels the later events of that terminal are read
/// with. A terminal that has ended takes no turn.
fn take_event(p: &Value, s: &mut Shared) {
    let Some(t) = p.get("terminal").and_then(Value::as_str) else {
        return;
    };
    let data = &p["data"];
    let kind = p.get("type").and_then(Value::as_str).unwrap_or_default();
    if kind == "created" || kind == "labels" || data.get("labels").is_some() {
        let labels = labels_of(data.get("labels"));
        if !labels.is_empty() {
            if let Some(held) = s.labels.get_mut(t).filter(|m| m.contains_key("schedule")) {
                held.extend(labels);
            } else {
                s.labels.insert(t.to_string(), labels);
            }
        }
    }
    let last = s.last.get(t).cloned();
    let doing = || {
        data.pointer("/status/msg")
            .and_then(Value::as_str)
            .map(String::from)
    };
    let turns = last.as_ref().and_then(|l| l.turns);
    let (status, doing, turns) = match kind {
        "created" => (
            Status::Unknown,
            doing(),
            data.get("turn").and_then(Value::as_u64),
        ),
        "status" => (
            status_of(
                data.pointer("/status/state").and_then(Value::as_str),
                data.pointer("/status/kind").and_then(Value::as_str),
                data.pointer("/status/msg").and_then(Value::as_str),
            ),
            doing(),
            turns,
        ),
        "turn" => {
            let Some(turns) = data.get("turn").and_then(Value::as_u64) else {
                return;
            };
            let (status, doing) = last.map_or((Status::Unknown, None), |l| (l.status, l.doing));
            if matches!(status, Status::Gone | Status::Lost) {
                return;
            }
            (status, doing, Some(turns))
        }
        "finished" | "removed" => (Status::Gone, doing(), turns),
        "lost" => (Status::Lost, doing(), turns),
        _ => return,
    };
    let labels = if kind == "removed" {
        s.labels.remove(t)
    } else {
        s.labels.get(t).cloned()
    }
    .unwrap_or_default();
    report(s, t, labels, status, doing, turns);
    if kind == "removed" {
        s.last.remove(t);
    }
}

/// Reads the event subscription on `conn` until it ends, taking each event and list
/// into `shared`. Wake the runner for an update, a full list (even an empty
/// one), or a disconnect. Title changes have no work for it.
fn read_events(mut conn: Conn, shared: Arc<Mutex<Shared>>) {
    let mut buf = String::new();
    loop {
        buf.clear();
        match conn.reader.read_line(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(msg) = serde_json::from_str::<Value>(&buf) else {
            continue;
        };
        let wake = {
            let Ok(mut s) = shared.lock() else { break };
            match msg.get("method").and_then(Value::as_str) {
                Some("event") => {
                    let before = s.updates.len();
                    take_event(&msg["params"], &mut s);
                    if s.updates.len() == before {
                        continue;
                    }
                }
                Some("missed") => {
                    let Some(terminals) = msg.pointer("/params/terminals") else {
                        continue;
                    };
                    take_snapshot(terminals, &mut s, List::Missed);
                }
                _ => continue,
            }
            s.changed.notify_all();
            s.wake.clone()
        };
        wake.wake();
    }
    let wake = shared.lock().ok().map(|mut s| {
        s.alive = false;
        s.changed.notify_all();
        s.wake.clone()
    });
    if let Some(wake) = wake {
        wake.wake();
    }
}

/// The herdr service. Each request takes a control connection of its own,
/// one left idle by an earlier request or a new one, so requests run at once:
/// five agents' starts do not wait on each other.
#[derive(Default)]
pub struct Herdr {
    /// Control connections no request is using, kept for the next ones.
    idle: Mutex<Vec<Conn>>,
    /// Held while the event subscription is being opened, so two calls that
    /// find it closed do not open two.
    subscribing: Mutex<()>,
    shared: Arc<Mutex<Shared>>,
    /// The build of the daemon this runner is part of.
    build: Option<String>,
    /// The socket to reach instead of [`socket_path`]'s.
    socket: Option<PathBuf>,
}

/// How long a stop waits for the subscription to report the end of the
/// terminal it killed, when the core still lists it live.
const END_WAIT: Duration = Duration::from_secs(2);

/// Locks `m`, whatever a thread that panicked left in it.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How long a request waits for its answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// How many idle control connections are kept for later requests; one more
/// that comes free is closed.
const IDLE_KEPT: usize = 4;

/// How long a program run to its end may take. Under [`REQUEST_TIMEOUT`], so the
/// core ends it and answers before the request stops waiting.
const EXEC_TIMEOUT: Duration = Duration::from_secs(8);

/// The most time a program run to its end may be given
/// ([`Runner::exec_within`]).
const EXEC_TIMEOUT_MAX: Duration = Duration::from_secs(600);

/// How long the event connection may stay silent, heartbeats included, before
/// it counts as dead.
const EVENTS_TIMEOUT: Duration = Duration::from_secs(45);

/// The longest single `terminal.wait` while a program runs in a terminal of its own.
const WAIT_SLICE: Duration = Duration::from_secs(60);

/// Runs the program after `$1` with closed input, its output and errors in
/// `$1.out` and `$1.err`, made new and readable by its owner only.
const IN_FILES: &str =
    r#"umask 077; set -C; f=$1; shift; exec "$@" </dev/null >"$f.out" 2>"$f.err""#;

/// Prints `$1.out`, sends `$1.err` to standard error, and removes both.
const READ_FILES: &str = r#"cat -- "$1.err" >&2 2>/dev/null; cat -- "$1.out" 2>/dev/null; rm -f -- "$1.out" "$1.err"; exit 0"#;

/// A path under `/tmp` no other run of this daemon uses, for a program's output files.
fn output_files() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "/tmp/temet-work-exec-{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

/// The `terminal.run` parameters for running `program` with its output in
/// `files`: an `exec` label with its first word and one per `TEMET_WORK_*`
/// variable, and no `owner` label, so the feed leaves it out.
fn in_terminal_params(machine: Option<&str>, program: &Program, files: &str) -> Value {
    let mut argv = vec![
        "sh".to_string(),
        "-c".to_string(),
        IN_FILES.to_string(),
        "sh".to_string(),
        files.to_string(),
    ];
    argv.extend(program.argv.iter().cloned());
    let mut labels = serde_json::Map::new();
    if let Some(first) = program.argv.first() {
        labels.insert("exec".into(), Value::String(first.clone()));
    }
    for (key, value) in &program.env {
        if let Some(name) = key.strip_prefix("TEMET_WORK_") {
            labels.insert(name.to_lowercase(), Value::String(value.clone()));
        }
    }
    let mut params = exec_params(
        machine,
        &Program {
            argv,
            env: program.env.clone(),
        },
        Duration::ZERO,
    );
    if let Some(p) = params.as_object_mut() {
        p.remove("timeout");
        p.insert("labels".into(), Value::Object(labels));
        p.insert("no_notify".into(), Value::Bool(true));
        p.insert("no_parent".into(), Value::Bool(true));
    }
    params
}

impl Herdr {
    /// Runs `program` in a terminal of its own for up to `limit`, as
    /// `machine.exec` refuses more than `EXEC_TIMEOUT_MAX`. It kills the program at
    /// `limit`, then removes the terminal and the output files on every outcome.
    fn exec_in_terminal(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: Duration,
    ) -> Result<String, RunnerError> {
        let files = output_files();
        let started = self
            .request("terminal.run", in_terminal_params(machine, program, &files))
            .map_err(rpc)
            .and_then(|r| {
                r.get("address")
                    .and_then(Value::as_str)
                    .map(|a| TerminalId(a.to_string()))
                    .ok_or_else(|| {
                        RunnerError::Other(
                            "herdr-core gave no address for the program's terminal".into(),
                        )
                    })
            });
        let ended = match &started {
            Ok(terminal) => {
                let ended = self.wait_for_exit(terminal, limit);
                let removed = self.stop(terminal);
                ended.and_then(|exit| removed.map(|()| exit))
            }
            Err(_) => Ok(None),
        };
        let read = exec_params(
            machine,
            &Program {
                argv: ["sh", "-c", READ_FILES, "sh", &files]
                    .map(String::from)
                    .to_vec(),
                env: Vec::new(),
            },
            EXEC_TIMEOUT,
        );
        let read = self.request("machine.exec", read);
        started?;
        let exit = ended?;
        let read = read.map_err(rpc)?;
        let answer = json!({
            "code": exit.as_ref().and_then(|e| e.get("exit_code")).cloned().unwrap_or(Value::Null),
            "signal": exit.as_ref().and_then(|e| e.get("signal")).cloned().unwrap_or(Value::Null),
            "stdout": read.get("stdout").cloned().unwrap_or_default(),
            "stderr": read.get("stderr").cloned().unwrap_or_default(),
            "timed_out": exit.is_none(),
        });
        exec_outcome(
            self.build.as_deref(),
            machine,
            &program.argv,
            limit,
            Ok(answer),
        )
    }

    /// Waits up to `limit` for the program in `terminal` to exit, in check-ins of
    /// at most [`WAIT_SLICE`]: the core's answer, or `None` once `limit` passed.
    fn wait_for_exit(
        &self,
        terminal: &TerminalId,
        limit: Duration,
    ) -> Result<Option<Value>, RunnerError> {
        let deadline = std::time::Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let slice = left.min(WAIT_SLICE);
            let answer = self
                .request_within(
                    "terminal.wait",
                    json!({"terminal": terminal.0, "timeout": slice.as_secs_f64()}),
                    slice + REQUEST_TIMEOUT,
                )
                .map_err(rpc)?;
            if answer.get("reason").and_then(Value::as_str) == Some("exit") {
                return Ok(Some(answer));
            }
            if answer.get("ended").and_then(Value::as_bool) == Some(true) {
                std::thread::sleep(Duration::from_secs(1).min(left));
            }
        }
    }

    /// Blocks until the subscription has reported `terminal` ended, removed or
    /// not known, until it ends itself, or until `limit` has passed.
    fn wait_for_end(&self, terminal: &str, limit: Duration) {
        let changed = Arc::clone(&lock(&self.shared).changed);
        let guard = lock(&self.shared);
        let _ = changed.wait_timeout_while(guard, limit, |s| {
            s.alive
                && s.last
                    .get(terminal)
                    .is_some_and(|l| !matches!(l.status, Status::Gone | Status::Lost))
        });
    }

    /// Names `build` as the daemon's, in the error for a program on a machine
    /// that is older than it.
    #[must_use]
    pub fn build(mut self, build: &str) -> Self {
        self.build = Some(build.to_string());
        self
    }

    /// Reaches the core listening at `path` instead of the one the environment
    /// names, sandbox or not: how a test puts a stand-in core in its place.
    #[must_use]
    pub fn socket(mut self, path: impl Into<PathBuf>) -> Self {
        self.socket = Some(path.into());
        self
    }

    /// Checks the local core on a separate connection without following events.
    pub fn ready(&self) -> Result<(), RunnerError> {
        let mut conn = Conn::open(&self.path()?, REQUEST_TIMEOUT)?;
        let status = conn.call("server.status", json!({})).map_err(rpc)?;
        if !status.is_object() {
            return Err(RunnerError::Unreached("missing herdr-core status".into()));
        }
        Ok(())
    }

    fn path(&self) -> Result<PathBuf, RunnerError> {
        if let Some(path) = &self.socket {
            return Ok(path.clone());
        }
        if sandboxed() {
            return Err(RunnerError::Unreached(
                "TEMET_WORK_SANDBOX is set: herdr-core is not reached".into(),
            ));
        }
        socket_path().ok_or_else(|| {
            RunnerError::Unreached(
                "no herdr-core socket: set HC_TERMINAL_SOCKET or XDG_RUNTIME_DIR".into(),
            )
        })
    }

    /// Opens the event subscription when it is not open, turning its snapshot into one
    /// update per terminal ([`List::Subscribed`]). Every failure here is
    /// [`RunnerError::Unreached`].
    fn subscribe(&self) -> Result<(), RunnerError> {
        let alive = || self.shared.lock().map(|s| s.alive).unwrap_or(false);
        if alive() {
            return Ok(());
        }
        let _one = self
            .subscribing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if alive() {
            return Ok(());
        }
        let mut events = Conn::open(&self.path()?, EVENTS_TIMEOUT)?;
        let snapshot = events
            .call("events.subscribe", json!({"labels": {OWNER.0: OWNER.1}}))
            .map_err(unreached)?;
        let wake = self.shared.lock().ok().map(|mut s| {
            s.alive = true;
            if let Some(terminals) = snapshot.get("terminals") {
                take_snapshot(terminals, &mut s, List::Subscribed);
            }
            s.wake.clone()
        });
        let shared = Arc::clone(&self.shared);
        std::thread::spawn(move || read_events(events, shared));
        if let Some(wake) = wake {
            wake.wake();
        }
        Ok(())
    }

    /// Sends one request on a control connection of its own, an idle one or a new one,
    /// and sends it once more on a new connection when the line cannot be written on a
    /// kept one. A request that could not be sent fails with [`UNSENT`].
    fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.request_within(method, params, REQUEST_TIMEOUT)
    }

    /// [`Herdr::request`], waiting up to `wait` for the answer: for a request
    /// the core takes longer to answer, as a program given more time than
    /// [`EXEC_TIMEOUT`] ([`Runner::exec_within`]).
    fn request_within(
        &self,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<Value, RpcError> {
        self.subscribe().map_err(|e| unsent(&e))?;
        let kept = self
            .idle()
            .pop()
            .and_then(|mut conn| (!conn.closed()).then_some(conn));
        let had = kept.is_some();
        let result = self.control_call(kept, method, &params, wait);
        if had && matches!(&result, Err(e) if e.kind == UNSENT) {
            return self.control_call(None, method, &params, wait);
        }
        result
    }

    fn idle(&self) -> std::sync::MutexGuard<'_, Vec<Conn>> {
        self.idle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Sends one request on `conn`, or on a new connection, waiting up to
    /// `wait` for its answer, and keeps the connection for later, waiting
    /// [`REQUEST_TIMEOUT`] again, unless it broke.
    fn control_call(
        &self,
        conn: Option<Conn>,
        method: &str,
        params: &Value,
        wait: Duration,
    ) -> Result<Value, RpcError> {
        let mut conn = match conn {
            Some(conn) => conn,
            None => {
                let path = self.path().map_err(|e| unsent(&e))?;
                Conn::open(&path, REQUEST_TIMEOUT).map_err(|e| unsent(&e))?
            }
        };
        let longer = wait != REQUEST_TIMEOUT;
        if longer {
            conn.wait_at_most(wait).map_err(|e| RpcError {
                kind: UNSENT.into(),
                message: format!("cannot wait {} s for herdr-core: {e}", wait.as_secs()),
            })?;
        }
        let mut result = conn.call(method, params.clone());
        let mut reusable = true;
        if method == "terminal.run"
            && let Ok(reply) = &mut result
            && let Some(launch) = params.pointer("/labels/launch").and_then(Value::as_str)
            && let Some(address) = reply["address"].as_str()
        {
            let core = if let Some(machine) = params["on"].as_str() {
                match conn.call("terminal.list", json!({"labels":{"launch":launch}})) {
                    Ok(list) => tidy::remote_core(&list, machine, address, launch),
                    Err(_) => {
                        reusable = false;
                        None
                    }
                }
            } else {
                conn.core.clone()
            };
            reply["_launch_core"] = json!(core);
        }
        let kept = reusable && (!longer || conn.wait_at_most(REQUEST_TIMEOUT).is_ok());
        if kept && !matches!(&result, Err(e) if e.kind == "io" || e.kind == UNSENT) {
            let mut idle = self.idle();
            if idle.len() < IDLE_KEPT {
                idle.push(conn);
            }
        }
        result
    }
}

/// What a terminal's facts say it is doing.
fn seen_in(facts: &Value, labels: &BTreeMap<String, String>) -> Seen {
    Seen {
        status: status_in(facts, labels),
        turns: facts.get("turn").and_then(Value::as_u64),
    }
}

/// What a `terminal.send` reply says the program did: `started` true when it went
/// working within herdr-core's wait, false when it did not, and null or missing
/// when the program reports no status.
fn delivery(reply: &Value) -> Delivery {
    match reply.get("started").and_then(Value::as_bool) {
        Some(true) => Delivery::Started,
        Some(false) => Delivery::NotStarted,
        None => Delivery::Unknown,
    }
}

fn mapped(terminal: &TerminalId, e: RpcError) -> RunnerError {
    match e.kind.as_str() {
        "blocked" => RunnerError::Blocked,
        "status_mismatch" => RunnerError::Busy,
        "finished" => RunnerError::Gone,
        "not_found" => RunnerError::Unknown(terminal.clone()),
        _ => rpc(e),
    }
}

/// `e` for a call that failed after its `terminal.kill` reached herdr-core:
/// the kill may have ended the program, so nothing that follows is
/// [`RunnerError::Unreached`].
fn after_kill(e: RunnerError) -> RunnerError {
    match e {
        RunnerError::Unreached(why) => RunnerError::Other(why),
        e => e,
    }
}

mod tidy;
impl Runner for Herdr {
    fn tracks_terminals(&self) -> bool {
        true
    }
    fn tidy_terminals(
        &self,
        on: Option<&str>,
        terminals: &[::runner::tidy::Terminal],
        dry_run: bool,
    ) -> Result<::runner::tidy::Terminals, RunnerError> {
        self.clean(on, terminals, dry_run)
    }

    fn id(&self) -> &'static str {
        "herdr"
    }

    fn is_default(&self) -> bool {
        true
    }

    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        self.start_with_core(start).map(|(terminal, _)| terminal)
    }

    fn start_with_core(&self, start: &Start) -> Result<(TerminalId, Option<String>), RunnerError> {
        let params = run_params(start);
        let result = self.request("terminal.run", params.clone()).map_err(rpc)?;
        result
            .get("address")
            .and_then(Value::as_str)
            .map(|a| {
                if start.labels.contains_key("schedule") {
                    let mut shared = self
                        .shared
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let labels = labels_of(params.get("labels"));
                    shared
                        .labels
                        .entry(a.into())
                        .or_insert_with(|| labels.clone());
                    if let Some(list) = &mut shared.listed
                        && !list.iter().any(|u| u.terminal.0 == a)
                    {
                        list.push(Update {
                            terminal: TerminalId(a.to_owned()),
                            labels: labels.clone(),
                            status: Status::Unknown,
                            doing: None,
                            turns: None,
                        });
                    }
                    for u in &mut shared.updates {
                        if u.terminal.0 == a && u.labels.is_empty() {
                            u.labels.clone_from(&labels);
                        }
                    }
                }
                (
                    TerminalId(a.to_string()),
                    result["_launch_core"].as_str().map(String::from),
                )
            })
            .ok_or_else(|| {
                RunnerError::Other("herdr-core gave no address for the new terminal".into())
            })
    }

    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        let result = self.request("machine.exec", exec_params(machine, program, EXEC_TIMEOUT));
        exec_outcome(
            self.build.as_deref(),
            machine,
            &program.argv,
            EXEC_TIMEOUT,
            result,
        )
    }

    /// Gives the program up to `limit`, at least `EXEC_TIMEOUT`, through
    /// `machine.exec`; a limit over the core's `EXEC_TIMEOUT_MAX` runs it in a
    /// terminal of its own ([`Herdr::exec_in_terminal`]).
    fn exec_within(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: Duration,
    ) -> Result<String, RunnerError> {
        if limit > EXEC_TIMEOUT_MAX {
            return self.exec_in_terminal(machine, program, limit);
        }
        let limit = limit.max(EXEC_TIMEOUT);
        let wait = limit + (REQUEST_TIMEOUT - EXEC_TIMEOUT);
        let result =
            self.request_within("machine.exec", exec_params(machine, program, limit), wait);
        exec_outcome(self.build.as_deref(), machine, &program.argv, limit, result)
    }

    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        if only_if_idle {
            let _ = self.subscribe();
            let held = {
                let s = lock(&self.shared);
                s.alive
                    .then(|| s.last.get(&terminal.0).map(|l| l.status.clone()))
                    .flatten()
                    .filter(|status| *status != Status::Unknown)
            };
            let working = match held {
                Some(status) => status == Status::Working,
                None => {
                    let facts = self
                        .request("terminal.get", json!({"terminal": terminal.0}))
                        .map_err(|e| mapped(terminal, e))?;
                    facts.pointer("/status/state").and_then(Value::as_str) == Some("working")
                }
            };
            if working {
                return Err(RunnerError::Busy);
            }
        }
        self.request(
            "terminal.send",
            json!({"terminal": terminal.0, "text": text}),
        )
        .map(|reply| delivery(&reply))
        .map_err(|e| mapped(terminal, e))
    }

    /// `terminal.keys` with the one key `enter`.
    fn enter(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        self.request(
            "terminal.keys",
            json!({"terminal": terminal.0, "keys": ["enter"]}),
        )
        .map(|_| ())
        .map_err(|e| mapped(terminal, e))
    }

    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        let result = self
            .request("terminal.read", json!({"terminal": terminal.0, "lines": 0}))
            .map_err(|e| mapped(terminal, e))?;
        Ok(result
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    /// `terminal.get` for a terminal of this core. One on another machine is read by `hc get`
    /// run on that machine, so a lost machine answers nothing, and counts only when it
    /// carries the agent and log labels this client knows it by.
    fn status(&self, terminal: &TerminalId) -> Result<Seen, RunnerError> {
        let Some((machine, there)) = terminal.0.split_once('/') else {
            let facts = self
                .request("terminal.get", json!({"terminal": terminal.0}))
                .map_err(|e| mapped(terminal, e))?;
            return Ok(seen_in(&facts, &labels_of(facts.get("labels"))));
        };
        let program = Program {
            argv: ["hc", "get", there, "--json"].map(String::from).to_vec(),
            env: Vec::new(),
        };
        let facts: Value = serde_json::from_str(&self.exec(Some(machine), &program)?)
            .map_err(|e| RunnerError::Other(format!("hc get on {machine}: {e}")))?;
        let labels = labels_of(facts.get("labels"));
        let known = lock(&self.shared).labels.get(&terminal.0).cloned();
        let known = known.unwrap_or_default();
        let named = |l: &BTreeMap<String, String>| (l.get("agent").cloned(), l.get("log").cloned());
        if !known.contains_key("agent") || named(&labels) != named(&known) {
            return Err(RunnerError::Other(format!(
                "{there} on {machine} is not the terminal known as {terminal}"
            )));
        }
        Ok(seen_in(&facts, &labels))
    }

    /// A stop that sent nothing is [`RunnerError::Unreached`]; any failure after the
    /// `terminal.kill` line was written is [`RunnerError::Other`].
    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        match self.request("terminal.kill", json!({"terminal": terminal.0})) {
            Ok(_) => {}
            Err(e) if e.kind == "finished" => {}
            Err(e) => return Err(mapped(terminal, e)),
        }
        let mut waited = false;
        loop {
            match self.request("terminal.rm", json!({"terminal": terminal.0})) {
                Ok(_) => return Ok(()),
                Err(e) if e.kind == "live" && !waited => {
                    waited = true;
                    self.wait_for_end(&terminal.0, END_WAIT);
                }
                Err(e) if e.kind == "live" => {
                    return Err(RunnerError::Other(format!(
                        "{terminal} is still live after kill"
                    )));
                }
                Err(e) if e.kind == "not_found" => return Ok(()),
                Err(e) => return Err(after_kill(mapped(terminal, e))),
            }
        }
    }

    /// Opens the event subscription, so states keep coming when nothing is being
    /// started or sent. In the sandbox, with no socket of its own, there is nothing to follow.
    fn follow(&self) -> Result<(), RunnerError> {
        if self.socket.is_none() && sandboxed() {
            if let Ok(mut s) = self.shared.lock() {
                s.quiet = true;
            }
            return Ok(());
        }
        let result = self.subscribe();
        if let Ok(mut s) = self.shared.lock() {
            s.unreachable = result.as_ref().err().map(ToString::to_string);
        }
        result
    }

    fn feed(&self) -> Arc<dyn Feed> {
        Arc::new(Events(Arc::clone(&self.shared)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start_on(machine: Option<&str>) -> Start {
        Start {
            machine: machine.map(String::from),
            ..Start::default()
        }
    }

    #[test]
    fn a_sends_reply_says_whether_the_program_started_a_turn() {
        let reply = |started: Value| json!({"status": "idle", "turn": 3, "started": started});
        assert_eq!(delivery(&reply(json!(true))), Delivery::Started);
        assert_eq!(delivery(&reply(json!(false))), Delivery::NotStarted);
        assert_eq!(delivery(&reply(Value::Null)), Delivery::Unknown);
        assert_eq!(delivery(&json!({"status": "idle"})), Delivery::Unknown);
    }

    #[test]
    fn a_start_on_another_machine_sends_on_and_a_local_one_does_not() {
        assert_eq!(run_params(&start_on(Some("mac")))["on"], "mac");
        assert!(run_params(&start_on(None)).get("on").is_none());
    }

    /// A start as the runner part labels one, on this machine.
    fn start_of(group: &str, issue: &str, agent: &str, role: &str) -> Start {
        Start {
            labels: [
                ("agent", agent),
                ("group", group),
                ("issue", issue),
                ("role", role),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into(),
            ..Start::default()
        }
    }

    #[test]
    fn a_start_on_another_machine_carries_the_same_app_labels_as_one_here() {
        let here = start_of("watch", "ankh-morpork#12", "author-22", "author");
        let there = Start {
            machine: Some("lancre".into()),
            ..here.clone()
        };
        let (here, there) = (run_params(&here), run_params(&there));
        assert_eq!(there["on"], "lancre");
        assert_eq!(there["labels"], here["labels"]);
        assert_eq!(there["labels"]["herdr.space"], "sptemet-work-watch");
        assert_eq!(
            there["labels"]["herdr.tab"],
            "tbtemet-work-watch-ankh-morpork-12"
        );
        assert_eq!(there["labels"]["herdr.name"], "author-22 ankh-morpork#12");
    }

    #[test]
    fn a_group_shares_a_space_and_an_issues_agents_share_a_tab() {
        let labels = |group, issue, agent, role| {
            let params = run_params(&start_of(group, issue, agent, role));
            let label = |key: &str| params["labels"][key].as_str().map(String::from);
            (label("herdr.space"), label("herdr.tab"))
        };
        let author = labels("watch", "ankh-morpork#12", "author-22", "author");
        let reviewer = labels("watch", "ankh-morpork#12", "reviewer-3", "reviewer");
        let other_project = labels("watch", "pseudopolis#12", "author-23", "author");
        let other_group = labels("guild", "ankh-morpork#12", "author-24", "author");
        assert!(author.0.is_some() && author.1.is_some());
        assert_eq!(reviewer, author);
        assert_eq!(other_project.0, author.0);
        assert_ne!(other_project.1, author.1);
        assert_ne!(other_group.0, author.0);
        assert_ne!(other_group.1, author.1);
    }

    #[test]
    fn space_and_tab_ids_keep_to_letters_digits_and_hyphens() {
        let ids = |group, issue| {
            let params = run_params(&start_of(group, issue, "author-1", "author"));
            ["herdr.space", "herdr.tab", "herdr.name"].map(|key| {
                params["labels"][key]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
        };
        assert_eq!(
            ids("watch", "ankh#WATCH-12"),
            [
                "sptemet-work-watch",
                "tbtemet-work-watch-ankh-WATCH-12",
                "author-1 ankh#WATCH-12"
            ]
        );
        assert_eq!(
            ids("watch", "ankh-morpork#12")[1],
            "tbtemet-work-watch-ankh-morpork-12"
        );
        assert_eq!(
            ids("watch", "ankh-morpork/watch#12")[1],
            "tbtemet-work-watch-ankh-morpork-watch-12"
        );
        assert_eq!(
            ids("night watch_2", "unseen.university#7"),
            [
                "sptemet-work-night-watch-2",
                "tbtemet-work-night-watch-2-unseen-university-7",
                "author-1 unseen.university#7"
            ]
        );
    }

    #[test]
    fn an_investigator_gets_its_groups_space_and_a_tab_of_its_own() {
        let labels = [
            ("agent", "investigator-1"),
            ("group", "watch"),
            ("role", "investigator"),
        ];
        let params = run_params(&Start {
            labels: labels.map(|(k, v)| (k.to_string(), v.to_string())).into(),
            ..Start::default()
        });
        assert_eq!(params["labels"]["herdr.space"], "sptemet-work-watch");
        assert_eq!(
            params["labels"]["herdr.tab"],
            "tbtemet-work-watch-investigator"
        );
        assert_eq!(params["labels"]["herdr.name"], "investigator-1 watch");
    }

    #[test]
    fn a_start_without_a_group_gets_no_app_labels() {
        let app_keys = |labels: &[(&str, &str)]| {
            let params = run_params(&Start {
                labels: labels
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                ..Start::default()
            });
            params["labels"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| k.starts_with("herdr."))
                .count()
        };
        assert_eq!(app_keys(&[("item", "contract-1"), ("role", "contract")]), 0);
        assert_eq!(app_keys(&[("agent", "author-1"), ("issue", "ankh#1")]), 0);
    }

    fn trust_on_mac() -> Program {
        Program {
            argv: ["temet-work", "trust-folder", "claude", "/Users/vimes/watch"]
                .map(String::from)
                .to_vec(),
            env: vec![(
                "CLAUDE_CONFIG_DIR".into(),
                "/Users/vimes/.claude-watch".into(),
            )],
        }
    }

    #[test]
    fn exec_sends_its_arguments_as_given_with_the_machine_and_the_environment() {
        let params = exec_params(Some("mac"), &trust_on_mac(), EXEC_TIMEOUT);
        assert_eq!(params["on"], "mac");
        assert_eq!(
            params["argv"],
            json!(["temet-work", "trust-folder", "claude", "/Users/vimes/watch"])
        );
        assert_eq!(
            params["env"],
            json!({"CLAUDE_CONFIG_DIR": "/Users/vimes/.claude-watch"})
        );
        assert!(params.get("line").is_none(), "no shell");
        assert!(
            params["timeout"]
                .as_u64()
                .is_some_and(|t| t < REQUEST_TIMEOUT.as_secs())
        );
        let here = exec_params(None, &Program::default(), EXEC_TIMEOUT);
        assert!(
            here.get("on").is_none() && here.get("env").is_none(),
            "{here}"
        );
    }

    /// `machine.exec`'s answer for a program that exited `code` having written
    /// `stderr`, base64 as the core sends it.
    fn exited(code: Option<i64>, stderr: &str) -> Result<Value, RpcError> {
        Ok(
            json!({"code": code, "signal": null, "stderr": stderr, "stdout": "",
                  "timed_out": false, "truncated": false, "ms": 9}),
        )
    }

    /// `/Users/vimes/.claude.json is not a JSON object` and a line break, in base64.
    const NOT_JSON: &str = "L1VzZXJzL3ZpbWVzLy5jbGF1ZGUuanNvbiBpcyBub3QgYSBKU09OIG9iamVjdAo=";

    /// `sh: 1: temet-work: not found` and a line break, in base64.
    const NOT_FOUND: &str = "c2g6IDE6IHRlbWV0LXdvcms6IG5vdCBmb3VuZAo=";

    /// `error: unexpected argument '--x'`, a blank line and a `Usage:` line, in
    /// base64.
    const BAD_ARGUMENT: &str =
        "ZXJyb3I6IHVuZXhwZWN0ZWQgYXJndW1lbnQgJy0teCcKClVzYWdlOiB0ZW1ldC13b3JrIFtPUFRJT05TXQo=";

    /// `no command trust-folder`, a blank line and the end of the usage text, in
    /// base64.
    const NO_COMMAND: &str = "bm8gY29tbWFuZCB0cnVzdC1mb2xkZXIKCnVzYWdlOiB0ZW1ldC13b3JrIENPTU1BTkQKCkFnZW50cyBhcmUga25vd24KdGhyb3VnaCBURU1FVF9XT1JLX0FHRU5ULCB3aGljaCB0aGUgZGFlbW9uIHNldHMgd2hlbiBpdCBzdGFydHMgdGhlbS4K";

    /// A reading as `temet-work agent-usage` prints it, and a line break, in
    /// base64.
    const READING: &str = "eyJjb250ZXh0X3Rva2VucyI6ODQwMDAsImNvbnRleHRfd2luZG93IjoyMDAwMDAsInRvdGFsX3Rva2VucyI6MTI1MDAwMH0K";

    #[test]
    fn exec_answers_with_what_the_program_wrote_to_standard_output() {
        let argv = vec![
            "temet-work".to_string(),
            "agent-usage".to_string(),
            "claude".to_string(),
        ];
        let answer = Ok(
            json!({"code": 0, "signal": null, "stderr": "", "stdout": READING,
                              "timed_out": false, "truncated": false, "ms": 9}),
        );
        assert_eq!(
            exec_outcome(None, Some("lancre"), &argv, EXEC_TIMEOUT, answer),
            Ok(
                "{\"context_tokens\":84000,\"context_window\":200000,\"total_tokens\":1250000}\n"
                    .to_string()
            )
        );
    }

    #[test]
    fn exec_maps_an_exit_of_zero_to_done_and_any_other_to_its_first_error_line() {
        let argv = trust_on_mac().argv;
        let run = |code, stderr| {
            exec_outcome(
                None,
                Some("mac"),
                &argv,
                EXEC_TIMEOUT,
                exited(Some(code), stderr),
            )
        };
        assert_eq!(run(0, ""), Ok(String::new()));
        assert_eq!(
            run(1, NOT_JSON),
            Err(RunnerError::Other(
                "temet-work exited 1 on mac: /Users/vimes/.claude.json is not a JSON object".into()
            ))
        );
        assert_eq!(
            run(1, BAD_ARGUMENT),
            Err(RunnerError::Other(
                "temet-work exited 1 on mac: error: unexpected argument '--x'".into()
            ))
        );
    }

    #[test]
    fn exec_says_a_temet_work_without_the_command_is_older_than_the_daemon() {
        let argv = trust_on_mac().argv;
        let run = |build| {
            exec_outcome(
                build,
                Some("mac"),
                &argv,
                EXEC_TIMEOUT,
                exited(Some(2), NO_COMMAND),
            )
        };
        assert_eq!(
            run(Some("v0.4-1-gdeadbee")),
            Err(RunnerError::Other(
                "temet-work on mac is older than this daemon (build v0.4-1-gdeadbee): update it"
                    .into()
            ))
        );
        assert_eq!(
            run(None),
            Err(RunnerError::Other(
                "temet-work on mac is older than this daemon: update it".into()
            ))
        );
    }

    #[test]
    fn exec_maps_exit_127_and_a_missing_program_to_not_on_the_other_machines_path() {
        let argv = trust_on_mac().argv;
        let Err(RunnerError::Other(why)) = exec_outcome(
            None,
            Some("mac"),
            &argv,
            EXEC_TIMEOUT,
            exited(Some(127), NOT_FOUND),
        ) else {
            panic!("not an error");
        };
        assert!(
            why.starts_with("temet-work is not on mac's PATH") && why.contains("exit 127"),
            "{why}"
        );
        let missing = Err(RpcError {
            kind: "spawn_failed".into(),
            message: "cannot start temet-work: No such file or directory (os error 2)".into(),
        });
        let Err(RunnerError::Other(why)) =
            exec_outcome(None, Some("mac"), &argv, EXEC_TIMEOUT, missing)
        else {
            panic!("not an error");
        };
        assert!(why.starts_with("temet-work is not on mac's PATH"), "{why}");
    }

    #[test]
    fn exec_reports_a_timeout_a_signal_and_an_unknown_machine() {
        let argv = trust_on_mac().argv;
        let timed_out = Ok(
            json!({"code": null, "signal": 9, "stderr": "", "stdout": "",
                                  "timed_out": true, "truncated": false, "ms": 8000}),
        );
        let Err(RunnerError::Other(why)) =
            exec_outcome(None, Some("mac"), &argv, EXEC_TIMEOUT, timed_out)
        else {
            panic!("not an error");
        };
        assert!(why.contains("did not finish on mac within 8 s"), "{why}");
        let timed_out = Ok(
            json!({"code": null, "signal": 9, "stderr": "", "stdout": "",
                   "timed_out": true, "truncated": false, "ms": 600_000}),
        );
        let Err(RunnerError::Other(why)) =
            exec_outcome(None, Some("mac"), &argv, EXEC_TIMEOUT_MAX, timed_out)
        else {
            panic!("not an error");
        };
        assert!(why.contains("did not finish on mac within 600 s"), "{why}");
        let Err(RunnerError::Other(why)) =
            exec_outcome(None, Some("mac"), &argv, EXEC_TIMEOUT, exited(None, ""))
        else {
            panic!("not an error");
        };
        assert!(why.contains("ended by signal"), "{why}");
        let unknown = Err(RpcError {
            kind: "machine_unknown".into(),
            message: "unknown machine \"lancre\"".into(),
        });
        let Err(RunnerError::Other(why)) =
            exec_outcome(None, Some("lancre"), &argv, EXEC_TIMEOUT, unknown)
        else {
            panic!("not an error");
        };
        assert!(why.contains("unknown machine \"lancre\""), "{why}");
    }

    #[test]
    fn decodes_base64_with_and_without_padding() {
        assert_eq!(unbase64("Ygo="), b"b\n");
        assert_eq!(unbase64("aGVsbG8"), b"hello");
        assert_eq!(unbase64("aGVs\nbG8="), b"hello");
        assert_eq!(unbase64(""), b"");
    }

    #[test]
    fn maps_idle_and_done_to_between_turns() {
        assert_eq!(status_of(Some("idle"), None, None), Status::Between);
        assert_eq!(status_of(Some("done"), None, None), Status::Between);
        assert_eq!(status_of(Some("working"), None, None), Status::Working);
        assert_eq!(
            status_of(Some("blocked"), Some("question"), None),
            Status::Blocked {
                kind: "question".into()
            }
        );
        assert_eq!(
            status_of(
                Some("error"),
                None,
                Some("You've hit your 5-hour limit · resets 5:40pm")
            ),
            Status::Error {
                message: Some("You've hit your 5-hour limit · resets 5:40pm".into())
            }
        );
        assert_eq!(
            status_of(Some("error"), None, None),
            Status::Error { message: None }
        );
        assert_eq!(
            status_of(Some("error"), None, Some("  ")),
            Status::Error { message: None },
            "a blank message is none"
        );
        assert_eq!(status_of(None, None, None), Status::Unknown);
    }

    #[test]
    fn maps_core_errors_to_runner_errors() {
        let t = TerminalId("t7".into());
        let e = |kind: &str| RpcError {
            kind: kind.into(),
            message: String::new(),
        };
        assert_eq!(mapped(&t, e("blocked")), RunnerError::Blocked);
        assert_eq!(mapped(&t, e("status_mismatch")), RunnerError::Busy);
        assert_eq!(mapped(&t, e("finished")), RunnerError::Gone);
        assert_eq!(mapped(&t, e("not_found")), RunnerError::Unknown(t.clone()));
        assert_eq!(
            mapped(&t, e(UNSENT)),
            RunnerError::Unreached(String::new()),
            "nothing was sent"
        );
        assert_eq!(
            after_kill(mapped(&t, e(UNSENT))),
            RunnerError::Other(String::new()),
            "after the kill was sent"
        );
        assert!(matches!(mapped(&t, e("io")), RunnerError::Other(_)));
        let starting = RpcError {
            kind: "unavailable".into(),
            message: "t7 is still starting: its output has not settled".into(),
        };
        assert_eq!(
            mapped(&t, starting),
            RunnerError::Unreached(
                "herdr-core: t7 is still starting: its output has not settled (unavailable)".into()
            ),
            "a terminal still starting typed nothing, so the send is tried again"
        );
    }

    #[test]
    fn a_snapshot_becomes_one_update_per_terminal_with_its_labels() {
        let mut s = Shared::default();
        let snapshot = json!([
            {"address": "t3", "labels": {"agent": "author-1", "owner": "temet-work"},
             "status": {"state": "working", "msg": "running the tests"}},
            {"address": "t4", "labels": {"agent": "refiner-1"}, "status": {"state": "done"}},
            {"address": "t5", "labels": {"agent": "author-2"}, "state": "finished",
             "status": {"state": "done"}},
            {"address": "t6", "labels": {"agent": "author-3"}, "status": {"state": "error"}},
            {"labels": {"agent": "no-address"}}
        ]);
        take_snapshot(&snapshot, &mut s, List::Subscribed);
        assert_eq!(s.updates.len(), 4);
        assert_eq!(s.updates[3].labels["agent"], "author-3");
        assert_eq!(
            s.updates[3].status,
            Status::Error { message: None },
            "an agent whose turn ended in an error before the daemon started"
        );
        assert_eq!(s.updates[0].labels["agent"], "author-1");
        assert_eq!(s.updates[0].status, Status::Working);
        assert_eq!(s.updates[0].doing.as_deref(), Some("running the tests"));
        assert_eq!(s.updates[1].status, Status::Between);
        assert_eq!(s.updates[2].status, Status::Gone, "finished, not removed");
        s.updates.clear();
        take_snapshot(
            &json!([{"address": "t4", "labels": {"agent": "refiner-1"}}]),
            &mut s,
            List::Missed,
        );
        let gone: Vec<&str> = s
            .updates
            .iter()
            .filter(|u| u.status == Status::Gone)
            .map(|u| u.terminal.0.as_str())
            .collect();
        assert_eq!(gone, ["t3", "t5", "t6"]);
    }

    /// Each update's terminal, status and turn count.
    fn turns_of(s: &Shared) -> Vec<(&str, Status, Option<u64>)> {
        s.updates
            .iter()
            .map(|u| (u.terminal.0.as_str(), u.status.clone(), u.turns))
            .collect()
    }

    #[test]
    fn a_snapshot_terminal_carries_its_turn_count() {
        let mut s = Shared::default();
        let snapshot = json!([
            {"address": "t7", "labels": {"agent": "refiner-1"}, "turn": 0,
             "status": {"app": "claude-code", "state": "idle"}},
            {"address": "t8", "labels": {"agent": "author-1"}, "turn": 2,
             "status": {"app": "claude-code", "state": "idle"}},
            {"address": "t9", "labels": {"agent": "author-2"},
             "status": {"app": "claude-code", "state": "idle"}}
        ]);
        take_snapshot(&snapshot, &mut s, List::Subscribed);
        assert_eq!(
            turns_of(&s),
            [
                ("t7", Status::Between, Some(0)),
                ("t8", Status::Between, Some(2)),
                ("t9", Status::Between, None),
            ]
        );
        assert_eq!(
            s.listed
                .as_ref()
                .map(|l| l.iter().map(|u| u.turns).collect()),
            Some(vec![Some(0), Some(2), None])
        );
        s.updates.clear();
        take_snapshot(
            &json!([{"address": "t7", "labels": {"agent": "refiner-1"}, "turn": 1,
                     "status": {"state": "done"}}]),
            &mut s,
            List::Missed,
        );
        assert_eq!(
            turns_of(&s),
            [
                ("t8", Status::Gone, Some(2)),
                ("t9", Status::Gone, None),
                ("t7", Status::Between, Some(1)),
            ]
        );
    }

    #[test]
    fn a_turn_event_gives_its_count_with_the_status_the_terminal_last_reported() {
        let mut s = Shared::default();
        let event = |kind: &str, data: Value| json!({"type": kind, "terminal": "t7", "data": data});
        for e in [
            event("created", json!({"labels": agent_labels(true), "turn": 0})),
            event(
                "status",
                json!({"status": {"app": "claude-code", "state": "idle"}}),
            ),
            event(
                "status",
                json!({"status": {"app": "claude-code", "state": "working"}}),
            ),
            event(
                "status",
                json!({"status": {"app": "claude-code", "state": "done"}}),
            ),
            event("turn", json!({"state": "done", "turn": 1})),
            event(
                "status",
                json!({"status": {"app": "claude-code", "state": "done", "msg": "mended"}}),
            ),
            event(
                "status",
                json!({"status": {"app": "claude-code", "state": "working"}}),
            ),
            event("turn", json!({"state": "done", "turn": 2})),
        ] {
            take_event(&e, &mut s);
        }
        assert_eq!(
            turns_of(&s),
            [
                ("t7", Status::Unknown, Some(0)),
                ("t7", Status::Between, Some(0)),
                ("t7", Status::Working, Some(0)),
                ("t7", Status::Between, Some(0)),
                ("t7", Status::Between, Some(1)),
                ("t7", Status::Between, Some(1)),
                ("t7", Status::Working, Some(1)),
                ("t7", Status::Working, Some(2)),
            ]
        );
        assert_eq!(s.updates[5].doing.as_deref(), Some("mended"));
        assert!(s.updates.iter().all(|u| u.labels["agent"] == "author-1"));
        s.updates.clear();
        take_event(&event("finished", json!({})), &mut s);
        take_event(&event("turn", json!({"state": "done", "turn": 3})), &mut s);
        assert_eq!(turns_of(&s), [("t7", Status::Gone, Some(2))]);
    }

    #[test]
    fn a_known_terminal_left_out_of_a_new_subscriptions_list_is_lost_and_of_a_missed_one_gone() {
        let t7 = json!({"address": "t7", "state": "live", "labels": agent_labels(true),
                        "argv": ["claude", "--permission-mode", "auto", "Mend the clock"],
                        "status": {"state": "idle"}});
        let left_out = |list| {
            let mut s = Shared::default();
            take_snapshot(&json!([t7.clone()]), &mut s, List::Subscribed);
            assert_eq!(s.updates[0].status, Status::Between);
            s.updates.clear();
            take_snapshot(&json!([]), &mut s, list);
            assert_eq!(s.listed.as_deref(), Some(&[][..]), "{list:?}");
            s.updates
        };
        let after_resubscribing = left_out(List::Subscribed);
        assert_eq!(after_resubscribing.len(), 1);
        assert_eq!(after_resubscribing[0].terminal, TerminalId("t7".into()));
        assert_eq!(after_resubscribing[0].status, Status::Lost);
        assert_eq!(after_resubscribing[0].labels["agent"], "author-1");
        let after_missing = left_out(List::Missed);
        assert_eq!(after_missing.len(), 1);
        assert_eq!(after_missing[0].status, Status::Gone);
        assert_eq!(after_missing[0].labels["agent"], "author-1");
    }

    #[test]
    fn a_removed_terminal_is_not_reported_again_by_a_later_list() {
        let mut start = start_on(Some("tower"));
        start.labels = [
            ("schedule".into(), "bell".into()),
            ("attempt".into(), "0".into()),
            ("log".into(), "yard".into()),
        ]
        .into();
        let params = run_params(&start);
        let labels = &params["labels"];
        assert_eq!(labels["schedule"], "bell");
        assert!(labels.get("herdr.tab").is_none());
        assert_eq!(params["on"], "tower");
        for kind in ["removed", "lost", "reconnect"] {
            let mut state = Shared::default();
            take_event(
                &json!({"type":"created","terminal":"t8","data":{"labels":labels}}),
                &mut state,
            );
            state.updates.clear();
            if kind == "reconnect" {
                take_snapshot(&json!([]), &mut state, List::Subscribed);
            } else {
                take_event(
                    &json!({"type":kind,"terminal":"t8","data":{"labels":{}}}),
                    &mut state,
                );
            }
            assert_eq!(state.updates.len(), 1, "{kind}");
            assert_eq!(state.updates[0].labels["schedule"], "bell");
            assert_eq!(
                state.updates[0].status,
                if kind == "removed" {
                    Status::Gone
                } else {
                    Status::Lost
                }
            );
        }
        let mut s = Shared::default();
        take_event(
            &json!({"type": "created", "terminal": "t7", "data": {"labels": agent_labels(true)}}),
            &mut s,
        );
        take_event(
            &json!({"type": "removed", "terminal": "t7", "data": {}}),
            &mut s,
        );
        assert_eq!(s.updates[1].status, Status::Gone);
        assert_eq!(
            s.updates[1].labels["agent"], "author-1",
            "it keeps its labels"
        );
        s.updates.clear();
        take_snapshot(&json!([]), &mut s, List::Subscribed);
        assert_eq!(s.updates, []);
    }

    /// An author's start as the runner part makes it, with the program a
    /// Claude agent runs.
    fn claude_start() -> Start {
        Start {
            program: Program {
                argv: ["claude", "--permission-mode", "auto", "Mend the clock"]
                    .map(String::from)
                    .to_vec(),
                env: Vec::new(),
            },
            ..start_of("watch", "ankh#1", "author-1", "author")
        }
    }

    #[test]
    fn run_params_give_every_terminal_a_program_label_with_its_first_word() {
        let params = run_params(&claude_start());
        assert_eq!(params["labels"]["program"], "claude");
        assert_eq!(params["labels"]["agent"], "author-1");
        let contract = Start {
            program: Program {
                argv: vec!["cat".into()],
                env: Vec::new(),
            },
            ..Start::default()
        };
        assert_eq!(run_params(&contract)["labels"]["program"], "cat");
        assert!(
            run_params(&Start::default())["labels"]
                .get("program")
                .is_none(),
            "nothing to name"
        );
    }

    /// The labels an author's terminal carries in herdr-core, as `run_params`
    /// gives them and the herdr app adds to them.
    fn agent_labels(program: bool) -> Value {
        let mut labels = run_params(&claude_start())["labels"].clone();
        labels["log"] = json!("1a21e7fd7475c954");
        labels["where"] = json!("watch / 1");
        if !program {
            labels.as_object_mut().map(|m| m.remove("program"));
        }
        labels
    }

    /// The status `take_snapshot` gives the one terminal `terminal` lists.
    fn snapshot_status(terminal: Value) -> Status {
        let mut s = Shared::default();
        take_snapshot(&json!([terminal]), &mut s, List::Subscribed);
        assert_eq!(s.updates.len(), 1, "{:?}", s.updates);
        s.updates[0].status.clone()
    }

    /// The issue's first snapshot: a kept agent terminal whose program was
    /// killed, before herdr-core has put a shell in its place.
    fn recovering(labels: Value) -> Value {
        json!({"address": "t7", "state": "live", "reason": "signaled", "status": null,
               "pid": null, "keep": true, "labels": labels,
               "argv": ["claude", "--permission-mode", "auto", "Mend the clock"]})
    }

    /// The issue's second snapshot: the same terminal once the shell is in place.
    fn recovered(labels: Value) -> Value {
        json!({"address": "t7", "state": "live", "reason": null, "status": null,
               "pid": 3377947, "keep": true, "labels": labels, "argv": ["/usr/bin/zsh"]})
    }

    #[test]
    fn a_lost_program_is_lost_while_recovering_and_once_a_shell_has_replaced_it() {
        assert_eq!(
            snapshot_status(recovering(agent_labels(true))),
            Status::Lost
        );
        assert_eq!(snapshot_status(recovered(agent_labels(true))), Status::Lost);
        let contract = json!({"item": "contract-1", "role": "contract", "owner": "temet-work",
                              "program": "cat"});
        assert_eq!(
            snapshot_status(recovered(contract.clone())),
            Status::Lost,
            "the program label does not need an agent"
        );
        assert_eq!(
            snapshot_status(json!({"address": "t8", "state": "live", "labels": contract,
                                   "argv": ["cat"], "status": null})),
            Status::Unknown,
            "the program still runs"
        );
    }

    #[test]
    fn a_lost_program_without_label_is_lost_once_a_shell_has_replaced_it() {
        assert_eq!(
            snapshot_status(recovered(agent_labels(false))),
            Status::Lost
        );
        assert_eq!(
            snapshot_status(recovering(agent_labels(false))),
            Status::Lost
        );
        let mut no_argv = recovered(agent_labels(false));
        no_argv.as_object_mut().map(|m| m.remove("argv"));
        assert_eq!(snapshot_status(no_argv), Status::Unknown);
        assert_eq!(
            snapshot_status(json!({"address": "t8", "state": "live", "status": null,
                                   "labels": {"item": "contract-1", "owner": "temet-work"},
                                   "argv": ["cat"]})),
            Status::Unknown
        );
    }

    #[test]
    fn a_lost_event_reports_lost_and_finished_and_removed_events_report_gone() {
        let mut s = Shared::default();
        take_event(
            &json!({"type": "created", "terminal": "t7",
                    "data": {"labels": agent_labels(true)}}),
            &mut s,
        );
        for kind in ["lost", "finished", "removed"] {
            take_event(&json!({"type": kind, "terminal": "t7", "data": {}}), &mut s);
        }
        let statuses: Vec<Status> = s.updates.iter().map(|u| u.status.clone()).collect();
        assert_eq!(
            statuses,
            [Status::Unknown, Status::Lost, Status::Gone, Status::Gone]
        );
        assert!(s.updates.iter().all(|u| u.labels["agent"] == "author-1"));
    }

    #[test]
    fn a_loss_sent_after_the_updates_were_read_is_the_latest_status_and_stays_for_the_next_read() {
        let t7 = TerminalId("t7".into());
        let feed =
            |h: &Herdr, event: Value| take_event(&event, &mut h.shared.lock().expect("lock"));
        let statuses = |updates: Vec<Update>| -> Vec<(String, Status)> {
            updates
                .into_iter()
                .map(|u| (u.terminal.0, u.status))
                .collect()
        };

        let h = Herdr::default();
        let events = h.feed();
        feed(
            &h,
            json!({"type": "created", "terminal": "t7", "data": {"labels": agent_labels(true)}}),
        );
        feed(
            &h,
            json!({"type": "status", "terminal": "t7", "data": {"status": {"state": "idle"}}}),
        );
        assert_eq!(events.updates().len(), 2, "the part's read");
        assert_eq!(events.latest(&t7), None, "nothing since");
        feed(&h, json!({"type": "lost", "terminal": "t7", "data": {}}));
        assert_eq!(events.latest(&t7), Some(Status::Lost));
        assert_eq!(events.latest(&TerminalId("t8".into())), None, "not t8's");
        assert_eq!(
            statuses(events.updates()),
            [("t7".to_string(), Status::Lost)],
            "the next read still has it"
        );

        let h = Herdr::default();
        let events = h.feed();
        let mut idle = recovering(agent_labels(true));
        idle["reason"] = Value::Null;
        idle["status"] = json!({"state": "idle"});
        take_snapshot(
            &json!([idle]),
            &mut h.shared.lock().expect("lock"),
            List::Subscribed,
        );
        assert_eq!(
            statuses(events.updates()),
            [("t7".to_string(), Status::Between)]
        );
        take_snapshot(
            &json!([recovering(agent_labels(true))]),
            &mut h.shared.lock().expect("lock"),
            List::Missed,
        );
        assert_eq!(events.latest(&t7), Some(Status::Lost));
        assert_eq!(
            statuses(events.updates()),
            [("t7".to_string(), Status::Lost)],
            "the next read still has it"
        );
    }

    #[test]
    fn the_reader_wakes_the_part_after_each_event_it_takes_in_and_when_it_ends() {
        let (ours, mut core) = UnixStream::pair().expect("a pair of sockets");
        let conn = Conn {
            core: None,
            writer: ours.try_clone().expect("a second handle"),
            reader: BufReader::new(ours),
            next: 0,
        };
        let h = Herdr::default();
        let events = h.feed();
        let (woke, woken) = std::sync::mpsc::channel();
        events.wake_with(Wake::new(move || {
            let _ = woke.send(());
        }));
        h.shared.lock().expect("lock").alive = true;
        let shared = Arc::clone(&h.shared);
        let reader = std::thread::spawn(move || read_events(conn, shared));
        let wait = || woken.recv_timeout(Duration::from_secs(5));

        for title in 0..64 {
            writeln!(
                core,
                "{}",
                json!({"method": "event", "params": {"type": "title",
                       "terminal": "t7", "data": {"title": title.to_string()}}})
            )
            .expect("write");
        }
        writeln!(
            core,
            "{}",
            json!({"method": "event", "params": {"type": "labels",
                   "terminal": "t7", "data": {"labels": {"agent": "reviewer"}}}})
        )
        .expect("write");
        writeln!(core, "{}", json!({"jsonrpc": "2.0", "method": "heartbeat"})).expect("write");
        writeln!(
            core,
            "{}",
            json!({"jsonrpc": "2.0", "method": "event", "params": {"type": "status",
                   "terminal": "t7", "data": {"status": {"state": "working"}}}})
        )
        .expect("write");
        assert!(wait().is_ok(), "woken by the event");
        let updates = events.updates();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].labels["agent"], "reviewer");
        assert_eq!(
            updates.iter().map(|u| &u.status).collect::<Vec<_>>(),
            [&Status::Working],
            "taken in before the wake, and the heartbeat took nothing in"
        );
        let list = json!({"jsonrpc": "2.0", "method": "missed", "params": {"terminals": []}});
        for expected in [vec![Status::Gone], vec![]] {
            writeln!(core, "{list}").expect("write");
            assert!(
                wait().is_ok(),
                "woken by the list with updates {expected:?}"
            );
            assert_eq!(events.listed().map(|l| l.len()), Some(0));
            let statuses: Vec<_> = events.updates().into_iter().map(|u| u.status).collect();
            assert_eq!(statuses, expected);
            assert!(events.following());
        }

        drop(core);
        assert!(wait().is_ok(), "woken when the subscription ends");
        reader.join().expect("the reader ends");
        assert!(
            woken.try_recv().is_err(),
            "only an update, list or end wakes the loop"
        );
        assert!(!events.following(), "so the part opens it again");
    }

    #[test]
    fn in_the_sandbox_following_opens_nothing_and_says_nothing_is_wrong() {
        if !sandboxed() {
            return;
        }
        let h = Herdr::default();
        let events = h.feed();
        assert!(!events.following(), "not followed yet");
        assert_eq!(h.follow(), Ok(()));
        assert!(events.following(), "nothing to follow");
        assert_eq!(events.problem(), None);
    }

    #[test]
    fn a_just_started_agent_terminal_with_no_status_yet_is_unknown() {
        let started = |labels| {
            json!({"address": "t7", "state": "live", "reason": null, "status": null,
                   "pid": 3369541, "keep": false, "labels": labels,
                   "argv": ["claude", "--permission-mode", "auto", "Mend the clock"]})
        };
        assert_eq!(
            snapshot_status(started(agent_labels(true))),
            Status::Unknown
        );
        assert_eq!(
            snapshot_status(started(agent_labels(false))),
            Status::Unknown,
            "started by a build before the program label"
        );
        let mut working = started(agent_labels(true));
        working["status"] = json!({"state": "working", "msg": "reading the brief"});
        assert_eq!(snapshot_status(working), Status::Working);
    }

    #[test]
    fn opens_nothing_in_the_sandbox() {
        if !sandboxed() {
            return;
        }
        let h = Herdr::default();
        assert!(matches!(
            h.screen(&TerminalId("t1".into())),
            Err(RunnerError::Unreached(_))
        ));
    }
}
