//! A repository's webhook deliveries, streamed as server-sent events ([`smee`]) and checked
//! against the repository's secret. [`Channels`] keeps the delivery ID, normalized change
//! and the data used to wake reads.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::Notify;

use crate::rest::Rt;

/// The most one delivery may hold, in bytes.
pub const MAX_DELIVERY_BYTES: usize = 32 * 1024 * 1024;

/// How long a connection may bring nothing, not even the channel's own pings,
/// before it counts as lost.
pub const IDLE: Duration = Duration::from_secs(120);

/// How long a connection has to last, when it carries nothing after its first
/// event, before a drop waits only the first wait again.
pub const STEADY: Duration = Duration::from_secs(30);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const FIRST_WAIT: Duration = Duration::from_secs(1);
const MOST_WAIT: Duration = Duration::from_secs(60);

/// The name a service follows under (`tracker`, `codehost`), so each takes
/// its own deliveries from a channel both follow.
pub type Who = &'static str;

/// What a delivery says, as far as a service needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub id: String,
    pub change: Option<Value>,
    pub source: Option<Source>,
    /// The event, as `X-GitHub-Event` names it (`issues`, `check_run`).
    pub event: String,
    /// The pull requests it names, by number.
    pub pulls: Vec<u64>,
    /// For a push, whether it was to the repository's default branch.
    pub to_default_branch: bool,
    /// For CI (`check_suite`, `check_run`, `workflow_run`, `status`), whether
    /// it ran on the repository's default branch.
    pub default_branch_ci: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub number: u64,
    pub branch: String,
    pub closed: bool,
    pub merged: bool,
}

fn source(event: &str, repo: &str, body: &Value) -> Option<Source> {
    if event != "pull_request" {
        return None;
    }
    let item = &body["pull_request"];
    let number = item["number"]
        .as_u64()
        .or_else(|| body["number"].as_u64())?;
    let head = &item["head"];
    let branch = head["ref"].as_str()?;
    if number == 0
        || body["number"].as_u64().is_some_and(|n| n != number)
        || !head["repo"]["full_name"]
            .as_str()?
            .eq_ignore_ascii_case(repo)
        || branch.is_empty()
        || branch.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let merged = item["merged"] == true;
    let closed = match (body["action"].as_str(), item["state"].as_str()) {
        (Some("closed"), _) | (_, Some("closed")) => true,
        (Some("opened" | "reopened"), _) | (_, Some("open")) => false,
        _ => return None,
    };
    Some(Source {
        number,
        branch: branch.into(),
        closed,
        merged,
    })
}

/// What came in for one repository since the last take.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct News {
    /// Whether its channel is connected now.
    pub connected: bool,
    /// How many times it has connected since the repository was followed.
    pub connects: u64,
    /// The deliveries kept, oldest first.
    pub deliveries: Vec<Delivery>,
    /// Why the last delivery was refused, until one is kept.
    pub refused: Option<String>,
}

/// A wake a follower calls.
type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// The connections open, by channel address.
type Lines = Arc<Mutex<HashMap<String, Arc<Line>>>>;

fn lock<V>(m: &Mutex<V>) -> std::sync::MutexGuard<'_, V> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The channels GitHub's services follow, by service and repository, with
/// one connection per channel address.
pub struct Channels {
    /// The folder of the repositories' secrets, `OWNER/NAME` under it; none
    /// checks no signature.
    secrets: Option<PathBuf>,
    /// False in the sandbox: nothing is followed.
    on: bool,
    /// The wait after the first failed try, and the longest.
    waits: (Duration, Duration),
    /// Where its connections run.
    rt: Arc<Rt>,
    /// The HTTP client they use; none makes one per connection.
    http: Option<reqwest::Client>,
    lines: Lines,
    /// What each service follows each repository on, by service and the
    /// repository's name in lower case.
    follows: Mutex<HashMap<(Who, String), Arc<Follower>>>,
    /// Which service reports each repository's state, by its name in lower
    /// case.
    owners: Mutex<HashMap<String, Who>>,
    wakes: Arc<Mutex<HashMap<Who, WakeFn>>>,
}

impl Channels {
    /// Channels whose secrets are in `secrets`, one file per repository at `OWNER/NAME`
    /// readable by its owner only, a file others can read being refused; with none, no
    /// signature is checked. They share the REST API's client ([`Channels::sharing`]).
    pub fn new(secrets: Option<PathBuf>) -> Self {
        Self {
            secrets,
            on: true,
            waits: (FIRST_WAIT, MOST_WAIT),
            rt: Arc::new(Rt::here()),
            http: None,
            lines: Lines::default(),
            follows: Mutex::default(),
            owners: Mutex::default(),
            wakes: Arc::default(),
        }
    }

    /// Channels with the secrets in `$XDG_CONFIG_HOME/temet-work/webhook-secrets`
    /// (`~/.config` when it is not set). In the sandbox they follow nothing.
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let config = var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".config")));
        Self {
            on: var("TEMET_WORK_SANDBOX").is_none(),
            ..Self::new(config.map(|c| c.join("temet-work").join("webhook-secrets")))
        }
    }

    /// The same channels, on `api`'s HTTP client and runtime.
    #[must_use]
    pub fn sharing(mut self, api: &crate::Api) -> Self {
        self.http = Some(api.http().clone());
        self.rt = api.rt();
        self
    }

    /// The same channels, waiting `first` after a failed try and doubling up to
    /// `most`: for a test that drops a connection.
    #[must_use]
    pub fn waits(mut self, first: Duration, most: Duration) -> Self {
        self.waits = (first, most);
        self
    }

    /// Takes the wake each connect, drop and kept delivery for `who` calls.
    pub fn wake_with(&self, who: Who, wake: impl Fn() + Send + Sync + 'static) {
        lock(&self.wakes).insert(who, Arc::new(wake));
    }

    /// Follows the channel at `url` for `repo` (`OWNER/NAME`) as `who`. The
    /// same address again changes nothing; another starts over; an empty one
    /// stops.
    pub fn follow(&self, who: Who, repo: &str, url: &str) {
        let key = repo.to_lowercase();
        let mut follows = lock(&self.follows);
        let follows_it = |follows: &HashMap<(Who, String), Arc<Follower>>, w: Who| {
            follows.contains_key(&(w, key.clone()))
        };
        if url.is_empty() || !self.on {
            follows.remove(&(who, key.clone()));
            let mut owners = lock(&self.owners);
            if owners.get(&key) == Some(&who)
                && let Some((other, _)) = follows.keys().find(|(w, k)| *k == key && *w != who)
            {
                owners.insert(key, *other);
            }
            return;
        }
        if follows
            .get(&(who, key.clone()))
            .is_none_or(|f| f.line.url != url)
        {
            let follower = self.join(url, |line| {
                Arc::new(Follower {
                    who,
                    repo: repo.to_string(),
                    secret: self.secrets.as_ref().map(|dir| dir.join(repo)),
                    wakes: Arc::clone(&self.wakes),
                    inbox: Mutex::default(),
                    line,
                })
            });
            follows.insert((who, key.clone()), follower);
        }
        let mut owners = lock(&self.owners);
        let owner = owners.get(&key).copied();
        if owner.is_none_or(|o| !follows_it(&follows, o)) {
            owners.insert(key, who);
        }
    }

    /// What came in for `repo` for `who` since the last take, and its state now.
    pub fn take(&self, who: Who, repo: &str) -> News {
        let follows = lock(&self.follows);
        let Some(follower) = follows.get(&(who, repo.to_lowercase())) else {
            return News::default();
        };
        let mut inbox = lock(&follower.inbox);
        News {
            connected: inbox.connected,
            connects: inbox.connects,
            deliveries: std::mem::take(&mut inbox.deliveries),
            refused: inbox.refused.clone(),
        }
    }

    /// Whether `who` reports `repo`'s state: the service that followed it
    /// first while it is followed, else the first to ask.
    pub fn reports(&self, who: Who, repo: &str) -> bool {
        *lock(&self.owners).entry(repo.to_lowercase()).or_insert(who) == who
    }

    /// The follower `make` makes on the connection to `url`, joined to it under the
    /// registry's lock, with the connection started now when there is none.
    fn join(&self, url: &str, make: impl FnOnce(Arc<Line>) -> Arc<Follower>) -> Arc<Follower> {
        let mut lines = lock(&self.lines);
        if let Some(line) = lines.get(url) {
            let follower = make(Arc::clone(line));
            follower.line.join(&follower);
            return follower;
        }
        let line = Arc::new(Line {
            url: url.to_string(),
            followers: Mutex::default(),
            connected: Mutex::new(false),
            stop: Notify::new(),
        });
        let follower = make(Arc::clone(&line));
        line.join(&follower);
        let http = match &self.http {
            Some(http) => Ok(http.clone()),
            None => reqwest::Client::builder()
                .https_only(url.starts_with("https://"))
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(CONNECT_TIMEOUT)
                .user_agent(concat!("temet-work/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|e| format!("cannot make a client: {e}")),
        };
        match (http, self.rt.handle()) {
            (Ok(http), Ok(handle)) => {
                lines.insert(url.to_string(), Arc::clone(&line));
                handle.spawn(run(Arc::clone(&self.lines), line, http, self.waits));
            }
            (Err(why), _) | (_, Err(why)) => {
                eprintln!("webhook channel: cannot follow {}: {why}", host(url));
            }
        }
        follower
    }
}

/// One service's following of one repository on one channel.
struct Follower {
    /// The service.
    who: Who,
    /// The repository as the service names it.
    repo: String,
    /// Its secret's file, when secrets are kept.
    secret: Option<PathBuf>,
    wakes: Arc<Mutex<HashMap<Who, WakeFn>>>,
    inbox: Mutex<Inbox>,
    /// The connection it is on; it ends when no follower holds it.
    line: Arc<Line>,
}

#[derive(Default)]
struct Inbox {
    connected: bool,
    connects: u64,
    deliveries: Vec<Delivery>,
    refused: Option<String>,
}

impl Drop for Follower {
    /// The last follower to go stops its connection.
    fn drop(&mut self) {
        if self.line.live().is_empty() {
            self.line.stop.notify_one();
        }
    }
}

impl Follower {
    fn wake(&self) {
        let wake = lock(&self.wakes).get(self.who).cloned();
        if let Some(wake) = wake {
            wake();
        }
    }

    fn connected(&self, now: bool) {
        {
            let mut inbox = lock(&self.inbox);
            if inbox.connected == now {
                return;
            }
            inbox.connected = now;
            if now {
                inbox.connects += 1;
            }
        }
        self.wake();
    }

    /// The repository's secret, read from its file away from the runtime's
    /// workers: none when no secret is kept.
    async fn key(&self) -> Option<Result<Option<Vec<u8>>, String>> {
        let path = self.secret.clone()?;
        Some(
            tokio::task::spawn_blocking(move || secret(&path))
                .await
                .unwrap_or_else(|e| Err(format!("reading the secret failed: {e}"))),
        )
    }

    /// Takes in `envelope` for this follower's repository: kept when its
    /// signature holds under `key`, the secret [`Follower::key`] read, or no
    /// secret is set, else refused.
    fn take_in(
        &self,
        envelope: &smee::Envelope,
        delivery: &Delivery,
        key: Option<Result<Option<Vec<u8>>, String>>,
    ) {
        let refused = match key {
            None | Some(Ok(None)) => None,
            Some(Ok(Some(key))) => {
                let signed = envelope
                    .signature
                    .as_deref()
                    .and_then(|s| s.strip_prefix("sha256="))
                    .is_some_and(|s| same(s, &hex(&hmac_sha256(&key, envelope.body.as_bytes()))));
                (!signed).then(|| {
                    eprintln!(
                        "webhook channel: refused {} delivery {} for {}",
                        checked(&envelope.event, 40, |c| c.is_ascii_lowercase() || c == '_'),
                        checked(&envelope.id, 64, |c| c.is_ascii_hexdigit() || c == '-'),
                        self.repo
                    );
                    format!(
                        "a delivery's signature does not match the secret of {}",
                        self.repo
                    )
                })
            }
            Some(Err(why)) => Some(why),
        };
        {
            let mut inbox = lock(&self.inbox);
            match &refused {
                Some(why) => {
                    eprintln!("webhook channel: refused: {why}");
                    inbox.refused = Some(why.clone());
                }
                None => {
                    inbox.refused = None;
                    inbox.deliveries.push(delivery.clone());
                }
            }
        }
        self.wake();
    }
}

/// `text` when it is at most `most` characters, each one `ok`; else a stand-in
/// that says it was not.
fn checked(text: &str, most: usize, ok: impl Fn(char) -> bool) -> &str {
    if !text.is_empty() && text.len() <= most && text.chars().all(ok) {
        text
    } else {
        "(malformed)"
    }
}

/// The secret in `path`: none when there is no such file, an error when it
/// cannot be read or others may read it.
fn secret(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{} may be read by others than its owner; make it 0600",
                path.display()
            ));
        }
    }
    let _ = meta;
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(Some(text.trim().as_bytes().to_vec()))
}

/// HMAC-SHA256 of `message` under `key` (RFC 2104).
fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    use sha2::{Digest as _, Sha256};
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let hashed = Sha256::digest(key);
        block[..hashed.len()].copy_from_slice(&hashed);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

/// The `X-Hub-Signature-256` GitHub sends with `body` under `secret`.
pub fn sign(secret: &[u8], body: &[u8]) -> String {
    format!("sha256={}", hex(&hmac_sha256(secret, body)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `a` and `b` are the same, compared in a time that does not depend
/// on where they first differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// One connection to one channel, shared by its followers.
struct Line {
    url: String,
    followers: Mutex<Vec<Weak<Follower>>>,
    connected: Mutex<bool>,
    /// Told when its last follower goes.
    stop: Notify,
}

impl Line {
    fn join(&self, follower: &Arc<Follower>) {
        lock(&self.followers).push(Arc::downgrade(follower));
        if *lock(&self.connected) {
            follower.connected(true);
        }
    }

    /// The followers still following.
    fn live(&self) -> Vec<Arc<Follower>> {
        let mut followers = lock(&self.followers);
        followers.retain(|f| f.strong_count() > 0);
        followers.iter().filter_map(Weak::upgrade).collect()
    }

    fn set_connected(&self, now: bool) {
        *lock(&self.connected) = now;
        for f in self.live() {
            f.connected(now);
        }
    }

    /// Hands one event's data to the followers of the repository it is for.
    async fn deliver(&self, data: &str) {
        let Some(envelope) = smee::envelope(data) else {
            return;
        };
        let Some((repo, delivery)) = read(&envelope) else {
            return;
        };
        for f in self.live() {
            if f.repo.to_lowercase() == repo {
                let key = f.key().await;
                f.take_in(&envelope, &delivery, key);
            }
        }
    }
}

/// The repository a delivery is for, in lower case, and what it says; none
/// for one that names no repository.
fn read(envelope: &smee::Envelope) -> Option<(String, Delivery)> {
    let body: Value = serde_json::from_str(&envelope.body).ok()?;
    let repo = body
        .pointer("/repository/full_name")
        .and_then(Value::as_str)?
        .to_lowercase();
    let mut pulls: Vec<u64> = ["/number", "/pull_request/number"]
        .iter()
        .filter(|_| envelope.event.starts_with("pull_request"))
        .filter_map(|p| body.pointer(p).and_then(Value::as_u64))
        .collect();
    for at in [
        "/check_run/pull_requests",
        "/check_suite/pull_requests",
        "/workflow_run/pull_requests",
    ] {
        if let Some(list) = body.pointer(at).and_then(Value::as_array) {
            pulls.extend(list.iter().filter_map(|p| p.get("number")?.as_u64()));
        }
    }
    pulls.sort_unstable();
    pulls.dedup();
    let default = body
        .pointer("/repository/default_branch")
        .and_then(Value::as_str);
    let to_default_branch = envelope.event == "push"
        && default.is_some_and(|d| {
            body.get("ref").and_then(Value::as_str) == Some(&format!("refs/heads/{d}"))
        });
    let on = |at: &str| body.pointer(at).and_then(Value::as_str);
    let default_branch_ci = default.is_some_and(|d| {
        [
            "/check_suite/head_branch",
            "/check_run/check_suite/head_branch",
            "/workflow_run/head_branch",
        ]
        .iter()
        .any(|at| on(at) == Some(d))
            || (envelope.event == "status"
                && body
                    .get("branches")
                    .and_then(Value::as_array)
                    .is_some_and(|b| {
                        b.iter()
                            .any(|b| b.get("name").and_then(Value::as_str) == Some(d))
                    }))
    });
    let source = source(&envelope.event, &repo, &body);
    Some((
        repo,
        Delivery {
            source,
            id: envelope.id.clone(),
            change: change(&envelope.event, &body),
            event: envelope.event.clone(),
            pulls,
            to_default_branch,
            default_branch_ci,
        },
    ))
}

/// The host of `url`, for a log line that leaves out the channel's own path,
/// which is what lets anyone read it.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

/// Whether anyone follows `line`. Once no one does, it is taken out of the
/// registry, under the registry's lock, so [`Channels::join`] cannot hand it to
/// a new follower after this says it is done.
fn followed(lines: &Lines, line: &Arc<Line>) -> bool {
    let mut lines = lock(lines);
    if line.live().is_empty() {
        lines.retain(|_, l| !Arc::ptr_eq(l, line));
        false
    } else {
        true
    }
}

/// Runs the connection of `line` until no one follows it: it waits on the
/// stream, on its stop and on the idle deadline at once, so it does nothing
/// until one of them comes.
async fn run(
    lines: Lines,
    line: Arc<Line>,
    http: reqwest::Client,
    (first, most): (Duration, Duration),
) {
    let mut wait = first;
    loop {
        if !followed(&lines, &line) {
            return;
        }
        let (steady, why) = smee::listen(&http, &line).await;
        line.set_connected(false);
        if steady {
            wait = first;
        }
        let Some(why) = why else {
            continue;
        };
        eprintln!(
            "webhook channel {}: {why}; connecting again in {} ms",
            host(&line.url),
            wait.as_millis()
        );
        let sleep = tokio::time::sleep(wait);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => break,
                () = line.stop.notified() => {
                    if !followed(&lines, &line) {
                        return;
                    }
                }
            }
        }
        wait = (wait * 2).min(most);
    }
}

/// The smee protocol: a GET with `Accept: text/event-stream`, each event's data a
/// JSON object of the delivery's headers and its body under `body`. The `ready` and
/// `ping` events carry no delivery.
pub mod smee {
    use std::collections::HashMap;

    use serde_json::value::RawValue;
    use tokio::time::Instant;

    use super::{IDLE, Line, MAX_DELIVERY_BYTES, STEADY};

    /// One delivery as the channel carries it.
    pub struct Envelope {
        /// `X-GitHub-Event`.
        pub event: String,
        /// `X-GitHub-Delivery`, for the log.
        pub id: String,
        /// `X-Hub-Signature-256`.
        pub signature: Option<String>,
        /// The body, byte for byte as it is in the event.
        pub body: String,
    }

    /// The delivery in one event's `data`; none for an event that holds none.
    pub fn envelope(data: &str) -> Option<Envelope> {
        let fields: HashMap<&str, &RawValue> = serde_json::from_str(data).ok()?;
        let text =
            |name: &str| -> Option<String> { serde_json::from_str(fields.get(name)?.get()).ok() };
        Some(Envelope {
            event: text("x-github-event")?,
            id: text("x-github-delivery").unwrap_or_default(),
            signature: text("x-hub-signature-256"),
            body: fields.get("body")?.get().to_string(),
        })
    }

    /// Reads the channel of `line` and hands each event's data to it, until the
    /// connection ends or no one follows it. Says whether the connection was steady
    /// ([`STEADY`]) and why it ended.
    pub(super) async fn listen(client: &reqwest::Client, line: &Line) -> (bool, Option<String>) {
        let asked = client
            .get(&line.url)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send();
        let asked = tokio::select! {
            asked = asked => asked,
            () = line.stop.notified() => return (false, None),
            () = tokio::time::sleep(IDLE) => {
                return (false, Some(format!("no answer within {} s", IDLE.as_secs())));
            }
        };
        let mut answer = match asked {
            Ok(a) if a.status().is_success() => a,
            Ok(a) => return (false, Some(format!("the channel answered {}", a.status()))),
            Err(e) => return (false, Some(format!("cannot connect: {e}"))),
        };
        line.set_connected(true);
        let opened = Instant::now();
        let mut events = 0_u64;
        let steady = |events: u64| events > 1 || opened.elapsed() >= STEADY;
        let mut buffer: Vec<u8> = Vec::new();
        let mut data = String::new();
        let mut fields = false;
        let idle = tokio::time::sleep(IDLE);
        tokio::pin!(idle);
        loop {
            let chunk = tokio::select! {
                chunk = answer.chunk() => chunk,
                () = line.stop.notified() => {
                    if line.live().is_empty() {
                        return (steady(events), None);
                    }
                    continue;
                }
                () = &mut idle => {
                    return (steady(events), Some("nothing came for two minutes".into()));
                }
            };
            let chunk = match chunk {
                Ok(Some(chunk)) => chunk,
                Ok(None) => {
                    return (
                        steady(events),
                        Some("the channel closed the connection".into()),
                    );
                }
                Err(e) => return (steady(events), Some(format!("the connection broke: {e}"))),
            };
            idle.as_mut().reset(Instant::now() + IDLE);
            buffer.extend_from_slice(&chunk);
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let taken: Vec<u8> = buffer.drain(..=end).collect();
                let text = String::from_utf8_lossy(&taken);
                let text = text.trim_end_matches(['\n', '\r']);
                if text.is_empty() {
                    if fields {
                        events += 1;
                        fields = false;
                    }
                    if !data.is_empty() {
                        line.deliver(&data).await;
                        data.clear();
                    }
                } else {
                    fields = true;
                    if let Some(more) = text.strip_prefix("data:") {
                        if !data.is_empty() {
                            data.push('\n');
                        }
                        data.push_str(more.strip_prefix(' ').unwrap_or(more));
                    }
                }
            }
            if buffer.len() + data.len() > MAX_DELIVERY_BYTES {
                return (
                    steady(events),
                    Some(format!("an event over {MAX_DELIVERY_BYTES} bytes")),
                );
            }
        }
    }
}

fn change(event: &str, body: &Value) -> Option<Value> {
    use serde_json::json;
    let action = body["action"].as_str().unwrap_or_default();
    match event {
        "issues" => {
            let item = &body["issue"];
            let number = item["number"].as_u64()?.to_string();
            let milestone = item["milestone"]["title"].as_str();
            let kind = match action {
                "opened" | "reopened" | "closed" => action,
                "labeled" => "labelled",
                "unlabeled" => "unlabelled",
                _ => return None,
            };
            let mut change = json!({"kind":kind,"number":number,"milestone":milestone});
            if matches!(kind, "labelled" | "unlabelled") {
                change["label"] = json!(body["label"]["name"].as_str()?);
            }
            Some(change)
        }
        "pull_request" => {
            let item = &body["pull_request"];
            let kind = match action {
                "opened" | "reopened" => "pull_opened",
                "closed" if item["merged"] == true => "merged",
                "closed" => "pull_closed",
                _ => return None,
            };
            let number = item["number"]
                .as_u64()
                .or_else(|| body["number"].as_u64())?;
            let mut change = json!({"kind":kind,"number":number.to_string()});
            if kind == "merged"
                && let Some(branch) = item["head"]["ref"].as_str()
            {
                change["branch"] = json!(branch);
            }
            Some(change)
        }
        "check_run" if body["check_run"]["status"] == "completed" => {
            check_change(&body["check_run"], None)
        }
        "push" if body["deleted"] != true => {
            let branch = body["ref"].as_str()?.strip_prefix("refs/heads/")?;
            let before = body["before"].as_str()?;
            let after = body["after"].as_str()?;
            let commits: Vec<_> = body["commits"]
                .as_array()
                .into_iter()
                .flatten()
                .take(100)
                .filter_map(|c| c["id"].as_str())
                .collect();
            let complete = body["size"].as_u64() == Some(commits.len() as u64);
            Some(
                json!({"kind":"push","branch":branch,"before":before,"after":after,"commits":commits,"complete":complete}),
            )
        }
        _ => None,
    }
}

pub(crate) fn check_change(run: &Value, branch: Option<&str>) -> Option<Value> {
    use serde_json::json;
    let kind = match run["conclusion"].as_str()? {
        "success" => "check_passed",
        "failure" | "timed_out" | "action_required" | "startup_failure" => "check_failed",
        _ => return None,
    };
    let branch = run["check_suite"]["head_branch"].as_str().or(branch)?;
    Some(
        json!({"kind":kind,"run":run["id"].as_u64()?.to_string(),"name":run["name"].as_str()?,
        "head":run["head_sha"].as_str()?,"branch":branch}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn hmac_sha256_gives_the_rfc_4231_answers() {
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn the_body_is_taken_byte_for_byte_as_the_event_holds_it() {
        let data = r#"{"x-github-event":"issues","x-github-delivery":"d-1","x-hub-signature-256":"sha256=ab","body":{"action":"opened","issue":{"title":"Vimes & “the Watch” <é> \\ 🦆"},"repository":{"full_name":"Ankh-Morpork/Watch"}},"query":{},"timestamp":1}"#;
        let e = smee::envelope(data).expect("a delivery");
        assert_eq!(e.event, "issues");
        assert_eq!(e.id, "d-1");
        assert_eq!(e.signature.as_deref(), Some("sha256=ab"));
        assert_eq!(
            e.body,
            r#"{"action":"opened","issue":{"title":"Vimes & “the Watch” <é> \\ 🦆"},"repository":{"full_name":"Ankh-Morpork/Watch"}}"#
        );
        let (repo, d) = read(&e).expect("a repository");
        assert_eq!(repo, "ankh-morpork/watch");
        assert_eq!(d.pulls, Vec::<u64>::new());
    }

    #[test]
    fn the_ready_and_ping_events_hold_no_delivery() {
        assert!(smee::envelope("{}").is_none());
        assert!(smee::envelope("not json").is_none());
    }

    #[test]
    fn a_delivery_names_its_pull_requests_and_a_push_to_the_default_branch() {
        let envelope = |event: &str, body: Value| smee::Envelope {
            event: event.into(),
            id: String::new(),
            signature: None,
            body: body.to_string(),
        };
        let repository =
            serde_json::json!({ "full_name": "ankh-morpork/watch", "default_branch": "main" });
        let cases = [
            (
                envelope(
                    "pull_request",
                    serde_json::json!({ "number": 57, "pull_request": { "number": 57 }, "repository": repository }),
                ),
                vec![57],
                false,
            ),
            (
                envelope(
                    "check_run",
                    serde_json::json!({ "check_run": { "pull_requests": [{ "number": 57 }, { "number": 58 }] }, "repository": repository }),
                ),
                vec![57, 58],
                false,
            ),
            (
                envelope(
                    "workflow_run",
                    serde_json::json!({ "workflow_run": { "pull_requests": [] }, "repository": repository }),
                ),
                vec![],
                false,
            ),
            (
                envelope(
                    "issues",
                    serde_json::json!({ "issue": { "number": 12 }, "repository": repository }),
                ),
                vec![],
                false,
            ),
            (
                envelope(
                    "push",
                    serde_json::json!({ "ref": "refs/heads/main", "repository": repository }),
                ),
                vec![],
                true,
            ),
            (
                envelope(
                    "push",
                    serde_json::json!({ "ref": "refs/heads/watch-12", "repository": repository }),
                ),
                vec![],
                false,
            ),
        ];
        for (e, pulls, to_default) in cases {
            let (_, d) = read(&e).expect("a repository");
            assert!(d.source.is_none());
            assert_eq!(
                (d.pulls, d.to_default_branch),
                (pulls, to_default),
                "{}",
                e.event
            );
        }
    }

    #[test]
    fn a_secret_others_may_read_is_refused() {
        let dir = std::env::temp_dir().join(format!("channel-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("watch");
        std::fs::write(&path, "the-secret\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");
            assert!(secret(&path).is_err_and(|e| e.contains("0600")));
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
        }
        assert_eq!(secret(&path), Ok(Some(b"the-secret".to_vec())));
        assert_eq!(secret(&dir.join("none")), Ok(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A secret file for `repo` under a folder of the test's own, readable by
    /// its owner only, with the folder.
    fn secret_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ankh-morpork")).expect("dir");
        let path = dir.join("ankh-morpork").join("watch");
        std::fs::write(&path, "the-patrician-knows").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
        }
        dir
    }

    #[test]
    fn a_refusal_names_the_repository_only_and_never_what_the_delivery_claims() {
        let dir = secret_dir("channel-refusal");
        let follower = Follower {
            who: "tracker",
            repo: "ankh-morpork/watch".into(),
            secret: Some(dir.join("ankh-morpork/watch")),
            wakes: Arc::default(),
            inbox: Mutex::default(),
            line: Arc::new(Line {
                url: "https://channel.example.com/watch".into(),
                followers: Mutex::default(),
                connected: Mutex::new(false),
                stop: Notify::new(),
            }),
        };
        let envelope = smee::Envelope {
            event: format!("issues<script>{}", "x".repeat(4096)),
            id: "not-a-delivery-id\n".into(),
            signature: Some("sha256=00".into()),
            body: r#"{"repository":{"full_name":"ankh-morpork/watch"}}"#.into(),
        };
        let (_, delivery) = read(&envelope).expect("delivery");
        let key = follower.secret.as_deref().map(secret);
        follower.take_in(&envelope, &delivery, key);
        let inbox = follower.inbox.lock().expect("inbox");
        assert_eq!(
            inbox.refused.as_deref(),
            Some("a delivery's signature does not match the secret of ankh-morpork/watch")
        );
        assert!(inbox.deliveries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_an_event_and_a_delivery_id_in_githubs_form_are_logged() {
        fn event(t: &str) -> &str {
            checked(t, 40, |c| c.is_ascii_lowercase() || c == '_')
        }
        fn id(t: &str) -> &str {
            checked(t, 64, |c| c.is_ascii_hexdigit() || c == '-')
        }
        let long = "a".repeat(41);
        assert_eq!(event("pull_request_review"), "pull_request_review");
        assert_eq!(event("Issues"), "(malformed)");
        assert_eq!(event(&long), "(malformed)");
        assert_eq!(event(""), "(malformed)");
        assert_eq!(
            id("72d3162e-cc78-11e3-81ab-4c9367dc0958"),
            "72d3162e-cc78-11e3-81ab-4c9367dc0958"
        );
        assert_eq!(id("72d3162e\nforged line"), "(malformed)");
    }

    /// A channel that answers each connection with a `ready` event and keeps it open;
    /// how many it took, and a line saying when one the client closed ended.
    fn channel_server() -> (String, Arc<Mutex<usize>>, std::sync::mpsc::Receiver<()>) {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/watch", listener.local_addr().expect("addr"));
        let taken = Arc::new(Mutex::new(0));
        let count = Arc::clone(&taken);
        let (closed, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                    line.clear();
                }
                *count.lock().expect("count") += 1;
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: ready\ndata: {}\n\n",
                );
                let closed = closed.clone();
                std::thread::spawn(move || {
                    let _ = reader.read_to_end(&mut Vec::new());
                    let _ = closed.send(());
                });
            }
        });
        (url, taken, ended)
    }

    /// Waits on `wakes` until `done`, failing with `what` after 5 s without one.
    fn wait_for(wakes: &std::sync::mpsc::Receiver<()>, what: &str, mut done: impl FnMut() -> bool) {
        while !done() {
            assert!(wakes.recv_timeout(Duration::from_secs(5)).is_ok(), "{what}");
        }
    }

    #[test]
    fn both_services_share_one_connection_one_reports_it_and_it_ends_with_its_last_follower() {
        let (url, taken, ended) = channel_server();
        let channels = Arc::new(Channels::new(None));
        let (woke, wakes) = std::sync::mpsc::channel();
        for who in ["tracker", "codehost"] {
            let woke = woke.clone();
            channels.wake_with(who, move || {
                let _ = woke.send(());
            });
        }
        let registered = || lock(&channels.lines).get(&url).map(|l| l.live().len());
        channels.follow("tracker", "ankh-morpork/watch", &url);
        assert_eq!(registered(), Some(1), "joined before its task started");
        channels.follow("codehost", "Ankh-Morpork/Watch", &url);
        assert_eq!(registered(), Some(2), "one connection, shared");
        wait_for(&wakes, "connected", || {
            channels.take("tracker", "ankh-morpork/watch").connected
                && channels.take("codehost", "ankh-morpork/watch").connected
        });
        assert_eq!(*lock(&taken), 1);
        assert!(
            channels.reports("tracker", "ankh-morpork/watch"),
            "it followed first"
        );
        assert!(!channels.reports("codehost", "ankh-morpork/watch"));
        #[cfg(all(feature = "tracker", feature = "codehost"))]
        {
            use ::codehost::CodeHost;
            use ::tracker::{Tracker, feed};
            let repo = "ankh-morpork/watch";
            let issue=smee::Envelope {
                event:"issues".into(),id:"0c3aa485-03de-4f16-9fcd-7bb57a739480".into(),signature:None,
                body:serde_json::json!({"action":"labeled","repository":{"full_name":repo},
                "issue":{"number":12,"title":"private text","milestone":{"title":"Spring"}},"label":{"name":"watch"}}).to_string(),
            };
            let (_, delivery) = read(&issue).expect("accepted");
            assert!(
                !delivery
                    .change
                    .as_ref()
                    .expect("normalized")
                    .to_string()
                    .contains("private text")
            );
            for who in ["tracker", "codehost"] {
                let follower = lock(&channels.follows)
                    .get(&(who, repo.into()))
                    .cloned()
                    .expect("following");
                follower.take_in(&issue, &delivery, None);
            }
            let tracker = crate::fixture::Issues::new()
                .github()
                .channels(channels.clone())
                .channel()
                .expect("tracker");
            let code = crate::fixture::Pulls::new()
                .github()
                .channels(channels.clone())
                .channel()
                .expect("code");
            let h = tracker.take(repo);
            assert!(h.changed);
            assert!(
                matches!(&h.changes[..],[feed::IssueNotice::Change(d)] if d.id==issue.id &&
                matches!(&d.detail,feed::Detail::Labelled{number,label,milestone} if number=="12" && label=="watch" && milestone.as_deref()==Some("Spring")))
            );
            assert!(code.take(repo).changes.is_empty());
            let follower = lock(&channels.follows)[&("codehost", repo.into())].clone();
            let (sent, received) = std::sync::mpsc::channel();
            channels.wake_with("codehost", move || sent.send(()).unwrap());
            use ::codehost::PullState;
            for (action, merged, from, refused, want) in [
                ("opened", false, repo, true, None),
                ("opened", false, "vimes/watch", false, None),
                (
                    "opened",
                    false,
                    "Ankh-Morpork/Watch",
                    false,
                    Some(PullState::Open),
                ),
                ("closed", false, repo, false, Some(PullState::Closed)),
                ("reopened", false, repo, false, Some(PullState::Open)),
                ("closed", true, repo, false, Some(PullState::Merged)),
            ] {
                let e = smee::Envelope {
                    event: "pull_request".into(),
                    id: action.into(),
                    signature: None,
                    body: serde_json::json!({"action":action,"repository":{"full_name":repo},
                        "pull_request":{"number":57,"merged":merged,
                            "head":{"ref":"issue-12","repo":{"full_name":from}}}})
                    .to_string(),
                };
                let (_, delivery) = read(&e).unwrap();
                follower.take_in(&e, &delivery, refused.then(|| Ok(Some(b"watch".to_vec()))));
                let heard = code.take(repo);
                assert_eq!(heard.refused.is_some(), refused);
                assert_eq!(heard.pulls.contains("57"), !refused);
                assert_eq!(
                    heard.sources.get("57").cloned(),
                    want.map(|s| (s, "issue-12".into())),
                    "{action} {from}"
                );
                if merged {
                    assert!(
                        heard.changes.iter().any(|change| matches!(&change.detail,
                            feed::Detail::Merged { number, branch: Some(branch) }
                            if number == "57" && branch == "issue-12")),
                        "{:?}",
                        heard.changes
                    );
                }
                assert!(code.take(repo).sources.is_empty());
                assert_eq!(received.try_iter().count(), 1);
            }
            channels.wake_with("codehost", || {});
            assert_eq!(*lock(&taken), 1);
            assert!(tracker.take(repo).changes.is_empty());
        }
        channels.follow("tracker", "ankh-morpork/watch", "");
        assert!(channels.reports("codehost", "ankh-morpork/watch"));
        channels.follow("codehost", "ankh-morpork/watch", "");
        assert!(
            ended.recv_timeout(Duration::from_secs(5)).is_ok(),
            "the connection ends with its last follower"
        );
        channels.follow("tracker", "ankh-morpork/watch", &url);
        wait_for(&wakes, "connected again", || {
            channels.take("tracker", "ankh-morpork/watch").connected
        });
        assert_eq!(*lock(&taken), 2);
        channels.follow("tracker", "ankh-morpork/watch", "");
    }

    /// A channel that answers each connection with a `ready` event and closes
    /// it at once; the times it was connected to.
    fn closes_at_once() -> (
        String,
        Arc<Mutex<Vec<Instant>>>,
        std::sync::mpsc::Receiver<()>,
    ) {
        use std::io::{BufRead as _, BufReader, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/watch", listener.local_addr().expect("addr"));
        let at = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&at);
        let (connected, connects) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                    line.clear();
                }
                lock(&seen).push(Instant::now());
                let _ = connected.send(());
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: ready\ndata: {}\n\n",
                );
            }
        });
        (url, at, connects)
    }

    #[test]
    fn a_channel_that_closes_at_once_waits_longer_before_each_connect() {
        let (url, at, connects) = closes_at_once();
        let channels =
            Channels::new(None).waits(Duration::from_millis(5), Duration::from_millis(80));
        channels.follow("tracker", "ankh-morpork/watch", &url);
        for _ in 0..4 {
            assert!(
                connects.recv_timeout(Duration::from_secs(5)).is_ok(),
                "four connects"
            );
        }
        channels.follow("tracker", "ankh-morpork/watch", "");
        let at = lock(&at).clone();
        let gaps: Vec<Duration> = at.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps[2] >= Duration::from_millis(20), "{gaps:?}");
    }
}
