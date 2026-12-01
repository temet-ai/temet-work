//! A repository's webhook deliveries, read from a channel: an address that
//! streams each delivery GitHub posted to it as a server-sent event, as
//! smee.io and a smee server of one's own do. It knows nothing of temet-work:
//! the tracker and code-host services for GitHub each hold [`Channels`] and say
//! what a delivery means to them.
//!
//! - One connection per channel address, made from the daemon's own process
//!   with its own HTTP client, is shared by every service that follows it. It
//!   runs on a thread of its own and connects again after a drop, waiting
//!   longer after each failed try, up to a minute.
//! - A delivery is checked against the repository's secret, when it has one:
//!   HMAC-SHA256 of the body as the channel carries it, against
//!   `X-Hub-Signature-256`. smee keeps the body GitHub sent byte for byte
//!   (compact JSON, its key order, UTF-8 unescaped), so the check holds. One
//!   that fails is refused and logged.
//! - Of a delivery, only its event, its repository, the numbers of the pull
//!   requests it names and the branch it pushed to are kept, and only until the
//!   service takes them: they say what to read, and the read asks GitHub.
//! - Each delivery kept, each connect and each drop calls the follower's wake.
//!
//! The channel's protocol is in [`smee`]. Another source of deliveries, such
//! as GitHub's own event streams, would replace that module and keep the rest.
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, [`Channels::from_env`] follows nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The most one delivery may hold. GitHub sends no payload over 25 MB.
pub const MAX_DELIVERY_BYTES: usize = 32 * 1024 * 1024;

/// How long a connection may bring nothing, not even the channel's own pings,
/// before it counts as lost. smee pings about every 30 seconds.
pub const IDLE: Duration = Duration::from_secs(120);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const FIRST_WAIT: Duration = Duration::from_secs(1);
const MOST_WAIT: Duration = Duration::from_secs(60);
/// How often a connection that brings nothing checks whether anyone still
/// follows it.
const LOOK: Duration = Duration::from_millis(200);

/// What a delivery says, as far as a service needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    /// The event, as `X-GitHub-Event` names it (`issues`, `check_run`).
    pub event: String,
    /// The pull requests it names, by number.
    pub pulls: Vec<u64>,
    /// For a push, whether it was to the repository's default branch.
    pub to_default_branch: bool,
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

/// The channels one service follows, by repository.
pub struct Channels {
    /// The folder of the repositories' secrets, `OWNER/NAME` under it; none
    /// checks no signature.
    secrets: Option<PathBuf>,
    /// False in the sandbox: nothing is followed.
    on: bool,
    /// The wait after the first failed try, and the longest.
    waits: (Duration, Duration),
    /// What each repository is followed on, by its name in lower case.
    follows: Mutex<HashMap<String, Arc<Follower>>>,
    wake: Arc<Mutex<Option<WakeFn>>>,
}

impl Channels {
    /// Channels whose secrets are in `secrets`, one file per repository at
    /// `OWNER/NAME`, readable by its owner only; none checks no signature.
    pub fn new(secrets: Option<PathBuf>) -> Self {
        Self {
            secrets,
            on: true,
            waits: (FIRST_WAIT, MOST_WAIT),
            follows: Mutex::default(),
            wake: Arc::default(),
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

    /// The same channels, waiting `first` after a failed try and doubling up to
    /// `most`: for a test that drops a connection.
    #[must_use]
    pub fn waits(mut self, first: Duration, most: Duration) -> Self {
        self.waits = (first, most);
        self
    }

    /// Takes the wake each connect, drop and kept delivery calls.
    pub fn wake_with(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(wake));
    }

    /// Follows the channel at `url` for `repo` (`OWNER/NAME`). The same address
    /// again changes nothing; another starts over; an empty one stops.
    pub fn follow(&self, repo: &str, url: &str) {
        let key = repo.to_lowercase();
        let mut follows = self.follows.lock().unwrap_or_else(PoisonError::into_inner);
        if url.is_empty() || !self.on {
            follows.remove(&key);
            return;
        }
        if follows.get(&key).is_some_and(|f| f.line.url == url) {
            return;
        }
        let follower = Line::to(url, self.waits, |line| {
            Arc::new(Follower {
                repo: repo.to_string(),
                secret: self.secrets.as_ref().map(|dir| dir.join(repo)),
                wake: Arc::clone(&self.wake),
                inbox: Mutex::default(),
                line,
            })
        });
        follows.insert(key, follower);
    }

    /// What came in for `repo` since the last take, and its state now.
    pub fn take(&self, repo: &str) -> News {
        let follows = self.follows.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(follower) = follows.get(&repo.to_lowercase()) else {
            return News::default();
        };
        let mut inbox = follower
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        News {
            connected: inbox.connected,
            connects: inbox.connects,
            deliveries: std::mem::take(&mut inbox.deliveries),
            refused: inbox.refused.clone(),
        }
    }
}

/// One service's following of one repository on one channel.
struct Follower {
    /// The repository as the service names it.
    repo: String,
    /// Its secret's file, when secrets are kept.
    secret: Option<PathBuf>,
    wake: Arc<Mutex<Option<WakeFn>>>,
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

impl Follower {
    fn wake(&self) {
        let wake = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    fn connected(&self, now: bool) {
        {
            let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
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

    /// Takes in `envelope` for this follower's repository: kept when its
    /// signature holds or no secret is set, else refused.
    fn take_in(&self, envelope: &smee::Envelope, delivery: &Delivery) {
        let refused = match self.secret.as_deref().map(secret) {
            None | Some(Ok(None)) => None,
            Some(Ok(Some(key))) => {
                let signed = envelope
                    .signature
                    .as_deref()
                    .and_then(|s| s.strip_prefix("sha256="))
                    .is_some_and(|s| same(s, &hex(&hmac_sha256(&key, envelope.body.as_bytes()))));
                (!signed).then(|| {
                    // The event and the delivery id come from a delivery no one
                    // vouched for: they go to stderr only, and only in GitHub's form.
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
            let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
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

/// The connections open in this process, by channel address.
fn lines() -> &'static Mutex<HashMap<String, Weak<Line>>> {
    static LINES: OnceLock<Mutex<HashMap<String, Weak<Line>>>> = OnceLock::new();
    LINES.get_or_init(Mutex::default)
}

/// One connection to one channel, shared by its followers.
struct Line {
    url: String,
    followers: Mutex<Vec<Weak<Follower>>>,
    connected: Mutex<bool>,
}

impl Line {
    /// The follower `make` makes on the connection to `url`, joined to it
    /// before the connection's thread can look for followers: the connection
    /// is started now when there is none. Under the registry's lock, so a
    /// connection never ends while it is handed to a new follower ([`followed`]).
    fn to(
        url: &str,
        waits: (Duration, Duration),
        make: impl FnOnce(Arc<Self>) -> Arc<Follower>,
    ) -> Arc<Follower> {
        let mut lines = lines().lock().unwrap_or_else(PoisonError::into_inner);
        lines.retain(|_, l| l.strong_count() > 0);
        if let Some(line) = lines.get(url).and_then(Weak::upgrade) {
            let follower = make(line);
            follower.line.join(&follower);
            return follower;
        }
        let line = Arc::new(Self {
            url: url.to_string(),
            followers: Mutex::default(),
            connected: Mutex::new(false),
        });
        lines.insert(url.to_string(), Arc::downgrade(&line));
        let weak = Arc::downgrade(&line);
        let follower = make(line);
        follower.line.join(&follower);
        let started = std::thread::Builder::new()
            .name("github-channel".into())
            .spawn(move || run(&weak, waits));
        if let Err(e) = started {
            eprintln!(
                "webhook channel: cannot start a thread for {}: {e}",
                host(url)
            );
            forget(&mut lines, &Arc::downgrade(&follower.line));
        }
        follower
    }

    fn join(&self, follower: &Arc<Follower>) {
        self.followers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::downgrade(follower));
        if *self
            .connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            follower.connected(true);
        }
    }

    /// The followers still following.
    fn live(&self) -> Vec<Arc<Follower>> {
        let mut followers = self
            .followers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        followers.retain(|f| f.strong_count() > 0);
        followers.iter().filter_map(Weak::upgrade).collect()
    }

    fn set_connected(&self, now: bool) {
        *self
            .connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = now;
        for f in self.live() {
            f.connected(now);
        }
    }

    /// Hands one event's data to the followers of the repository it is for.
    fn deliver(&self, data: &str) {
        let Some(envelope) = smee::envelope(data) else {
            return;
        };
        let Some((repo, delivery)) = read(&envelope) else {
            return;
        };
        for f in self.live() {
            if f.repo.to_lowercase() == repo {
                f.take_in(&envelope, &delivery);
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
    Some((
        repo,
        Delivery {
            event: envelope.event.clone(),
            pulls,
            to_default_branch,
        },
    ))
}

/// The host of `url`, for a log line that leaves out the channel's own path,
/// which is what lets anyone read it.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

/// `line`, while anyone follows it. Once no one does, it is taken out of the
/// registry, under the registry's lock, so [`Line::to`] cannot hand it to a
/// new follower after this says it is done.
fn followed(line: &Weak<Line>) -> Option<Arc<Line>> {
    let mut lines = lines().lock().unwrap_or_else(PoisonError::into_inner);
    match line.upgrade() {
        Some(l) if !l.live().is_empty() => Some(l),
        _ => {
            forget(&mut lines, line);
            None
        }
    }
}

/// Takes `line` out of the registry, so the next follower of its address
/// starts a connection of its own.
fn forget(lines: &mut HashMap<String, Weak<Line>>, line: &Weak<Line>) {
    lines.retain(|_, l| !l.ptr_eq(line) && l.strong_count() > 0);
}

/// Takes `line` out of the registry: its thread ends without connecting.
fn give_up(line: &Weak<Line>) {
    forget(
        &mut lines().lock().unwrap_or_else(PoisonError::into_inner),
        line,
    );
}

/// Runs the connection of `line` until no one follows it.
fn run(line: &Weak<Line>, (first, most): (Duration, Duration)) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("webhook channel: cannot start a runtime: {e}");
            give_up(line);
            return;
        }
    };
    let url = match line.upgrade() {
        Some(l) => l.url.clone(),
        None => return,
    };
    let client = reqwest::Client::builder()
        .https_only(url.starts_with("https://"))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(concat!("temet-work/", env!("CARGO_PKG_VERSION")))
        .build();
    let client = match client {
        Ok(client) => client,
        Err(e) => {
            eprintln!("webhook channel: cannot make a client: {e}");
            give_up(line);
            return;
        }
    };
    let mut wait = first;
    loop {
        let Some(l) = followed(line) else {
            return;
        };
        let (connected, why) = runtime.block_on(smee::listen(&client, &l));
        l.set_connected(false);
        if connected {
            wait = first;
        }
        // No one followed it when it looked: the loop's first check, under
        // the registry's lock, says whether someone has since.
        let Some(why) = why else {
            continue;
        };
        eprintln!(
            "webhook channel {}: {why}; connecting again in {} ms",
            host(&url),
            wait.as_millis()
        );
        drop(l);
        // Waits in short steps, so a channel no one follows any more ends soon.
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if followed(line).is_none() {
                return;
            }
            std::thread::sleep(LOOK.min(until.saturating_duration_since(Instant::now())));
        }
        wait = (wait * 2).min(most);
    }
}

/// The smee protocol: a GET with `Accept: text/event-stream`, each event's
/// data one JSON object holding the delivery's headers by their lower-case
/// names and its body under `body`. The first event is `ready`, and `ping`
/// events keep the connection open; neither has a delivery.
pub mod smee {
    use std::collections::HashMap;
    use std::time::Instant;

    use serde_json::value::RawValue;

    use super::{IDLE, LOOK, Line, MAX_DELIVERY_BYTES};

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
    /// connection ends or no one follows it. Says whether it connected, and why
    /// it ended; no reason when no one follows it any more.
    pub(super) async fn listen(client: &reqwest::Client, line: &Line) -> (bool, Option<String>) {
        let asked = client
            .get(&line.url)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await;
        let mut answer = match asked {
            Ok(a) if a.status().is_success() => a,
            Ok(a) => return (false, Some(format!("the channel answered {}", a.status()))),
            Err(e) => return (false, Some(format!("cannot connect: {e}"))),
        };
        line.set_connected(true);
        let mut buffer: Vec<u8> = Vec::new();
        let mut data = String::new();
        let mut heard = Instant::now();
        loop {
            let chunk = match tokio::time::timeout(LOOK, answer.chunk()).await {
                Err(_) => {
                    if line.live().is_empty() {
                        return (true, None);
                    }
                    if heard.elapsed() > IDLE {
                        return (true, Some("nothing came for two minutes".into()));
                    }
                    continue;
                }
                Ok(Ok(Some(chunk))) => chunk,
                Ok(Ok(None)) => return (true, Some("the channel closed the connection".into())),
                Ok(Err(e)) => return (true, Some(format!("the connection broke: {e}"))),
            };
            heard = Instant::now();
            buffer.extend_from_slice(&chunk);
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let taken: Vec<u8> = buffer.drain(..=end).collect();
                let text = String::from_utf8_lossy(&taken);
                let text = text.trim_end_matches(['\n', '\r']);
                if text.is_empty() {
                    if !data.is_empty() {
                        line.deliver(&data);
                        data.clear();
                    }
                } else if let Some(more) = text.strip_prefix("data:") {
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(more.strip_prefix(' ').unwrap_or(more));
                }
            }
            if buffer.len() + data.len() > MAX_DELIVERY_BYTES {
                return (
                    true,
                    Some(format!("an event over {MAX_DELIVERY_BYTES} bytes")),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_sha256_gives_the_rfc_4231_answers() {
        // RFC 4231, test cases 2 and 6.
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
            repo: "ankh-morpork/watch".into(),
            secret: Some(dir.join("ankh-morpork/watch")),
            wake: Arc::default(),
            inbox: Mutex::default(),
            line: Arc::new(Line {
                url: "https://channel.example.com/watch".into(),
                followers: Mutex::default(),
                connected: Mutex::new(false),
            }),
        };
        let envelope = smee::Envelope {
            event: format!("issues<script>{}", "x".repeat(4096)),
            id: "not-a-delivery-id\n".into(),
            signature: Some("sha256=00".into()),
            body: r#"{"repository":{"full_name":"ankh-morpork/watch"}}"#.into(),
        };
        let (_, delivery) = read(&envelope).expect("delivery");
        follower.take_in(&envelope, &delivery);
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

    /// A channel on a local socket that answers each connection with a `ready`
    /// event and holds it open; how many connections it took.
    fn channel_server() -> (String, Arc<Mutex<usize>>) {
        use std::io::{BufRead as _, BufReader, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/watch", listener.local_addr().expect("addr"));
        let taken = Arc::new(Mutex::new(0));
        let count = Arc::clone(&taken);
        std::thread::spawn(move || {
            let mut open = Vec::new();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                    line.clear();
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: ready\ndata: {}\n\n",
                );
                *count.lock().expect("count") += 1;
                open.push(stream);
            }
        });
        (url, taken)
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < until, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_follower_is_on_its_connection_before_the_connection_looks_and_one_no_one_follows_leaves_the_registry()
     {
        let (url, taken) = channel_server();
        let registered = || {
            lines()
                .lock()
                .expect("lines")
                .get(&url)
                .and_then(Weak::upgrade)
                .map(|l| l.live().len())
        };
        let tracker = Channels::new(None);
        let code_host = Channels::new(None);
        tracker.follow("ankh-morpork/watch", &url);
        assert_eq!(registered(), Some(1), "joined before its thread started");
        code_host.follow("ankh-morpork/watch", &url);
        assert_eq!(registered(), Some(2), "one connection, shared");
        wait_until("connected", || {
            tracker.take("ankh-morpork/watch").connected
                && code_host.take("ankh-morpork/watch").connected
        });
        assert_eq!(*taken.lock().expect("count"), 1);
        tracker.follow("ankh-morpork/watch", "");
        code_host.follow("ankh-morpork/watch", "");
        wait_until("taken out of the registry", || {
            !lines().lock().expect("lines").contains_key(&url)
        });
        tracker.follow("ankh-morpork/watch", &url);
        wait_until("connected again", || {
            tracker.take("ankh-morpork/watch").connected
        });
        assert_eq!(*taken.lock().expect("count"), 2);
        tracker.follow("ankh-morpork/watch", "");
    }
}
