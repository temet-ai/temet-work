//! GitHub's REST API, as temet-work's GitHub services call it ([`Api`]). Reads go with
//! an ETag and a 304 is answered from what was kept, writes are sent once, nothing goes
//! on the token during a rate limit, and the token never goes to another host.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, ETAG, HeaderMap, HeaderValue,
    IF_NONE_MATCH, LINK, LOCATION,
};
use reqwest::{Method, StatusCode};
use serde_json::Value;

/// The host GitHub is on when `GH_HOST` names none.
pub const GITHUB: &str = "github.com";

/// How many answers are kept with their ETags; the one used least recently goes
/// first.
pub const KEPT: usize = 512;

/// The most a JSON answer may hold.
pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// The most a job's log may hold.
pub const MAX_LOG_BYTES: usize = 32 * 1024 * 1024;

/// The most pages one list is read to.
pub const MAX_PAGES: usize = 20;

const API_VERSION: &str = "2022-11-28";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(20);
const LOG_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(30);
/// How long the token is held after a rate limit whose answer gives no time, in
/// milliseconds.
const HOLD_MS: u64 = 60_000;
/// The longest the token is held, in milliseconds.
const MOST_HOLD_MS: u64 = 3_600_000;

/// What kind of failure a call met.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// No such repository, issue, pull request, job or log (404, 410).
    NotFound,
    /// Signed out or not allowed (401, 403 not for a rate limit).
    Denied,
    /// A rate limit, primary or secondary (429, or 403 saying so).
    RateLimit,
    /// GitHub would not do it as asked (405, 409, 422 and other 4xx), as a
    /// merge of a pull request that is not mergeable.
    Refused,
    /// GitHub failed (5xx).
    Unavailable,
    /// The request did not get an answer: no connection, a timeout, a reset.
    Network,
    /// An answer that is not what was asked for: not JSON, too large, a
    /// redirect where none is followed.
    Invalid,
    /// A list changed while it was read, twice running.
    Changed,
    /// No API to call, as in the sandbox.
    Unconfigured,
}

/// A failed call: its kind, GitHub's status when it answered, and what went
/// wrong in words, with GitHub's own message when it gave one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// What kind of failure.
    pub kind: Kind,
    /// GitHub's status, when it answered.
    pub status: Option<u16>,
    /// What went wrong.
    pub message: String,
}

impl Error {
    pub(crate) fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            status: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "{} (HTTP {status})", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for Error {}

/// One answer as it arrived.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

/// The answers kept with their ETags, at most `most`, in the order they were
/// last used, the least recent first.
struct Kept {
    answers: HashMap<String, (String, Value, Option<String>)>,
    order: VecDeque<String>,
    /// The addresses kept or dropped since [`Api::take_kept`] last asked.
    changed: BTreeSet<String>,
    most: usize,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            answers: HashMap::new(),
            order: VecDeque::new(),
            changed: BTreeSet::new(),
            most: KEPT,
        }
    }
}

impl Kept {
    /// The ETag, the answer and its next page's address, kept for `url`.
    fn get(&self, url: &str) -> Option<&(String, Value, Option<String>)> {
        self.answers.get(url)
    }

    /// The answer kept for `url`, marked as used now, so it goes last.
    fn used(&mut self, url: &str) -> Option<&(String, Value, Option<String>)> {
        if self.answers.contains_key(url) {
            self.last_used(url);
        }
        self.answers.get(url)
    }

    /// Puts `url` at the end of the order, as the one used last.
    fn last_used(&mut self, url: &str) {
        if let Some(at) = self.order.iter().position(|u| u == url) {
            self.order.remove(at);
        }
        self.order.push_back(url.to_string());
    }

    fn keep(&mut self, url: &str, etag: String, value: Value, next: Option<String>) {
        self.changed.insert(url.to_string());
        self.put(url, etag, value, next);
    }

    /// Keeps an answer without marking it changed, as used now, dropping the
    /// least recently used past `most`, each marked.
    fn put(&mut self, url: &str, etag: String, value: Value, next: Option<String>) {
        self.answers.insert(url.to_string(), (etag, value, next));
        self.last_used(url);
        while self.order.len() > self.most {
            if let Some(oldest) = self.order.pop_front() {
                self.answers.remove(&oldest);
                self.changed.insert(oldest);
            }
        }
    }

    /// Drops the answer kept for `url`, marked, if one is.
    fn forget(&mut self, url: &str) {
        if self.answers.remove(url).is_some() {
            self.order.retain(|u| u != url);
            self.changed.insert(url.to_string());
        }
    }
}

/// Where the GitHub service's futures run: the runtime it was made in, as the
/// daemon's, or, made outside any, a small one of its own, started when first
/// needed.
pub struct Rt {
    given: Option<tokio::runtime::Handle>,
    own: OnceLock<Result<tokio::runtime::Runtime, String>>,
}

impl Rt {
    /// The runtime this is called in, if any.
    pub fn here() -> Self {
        Self {
            given: tokio::runtime::Handle::try_current().ok(),
            own: OnceLock::new(),
        }
    }

    /// The runtime's handle, starting one of its own when it was made outside
    /// any.
    pub fn handle(&self) -> Result<tokio::runtime::Handle, String> {
        if let Some(given) = &self.given {
            return Ok(given.clone());
        }
        self.own
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .thread_name("github")
                    .enable_all()
                    .build()
                    .map_err(|e| format!("cannot start a runtime: {e}"))
            })
            .as_ref()
            .map(|r| r.handle().clone())
            .map_err(Clone::clone)
    }

    /// `f`, polled with the runtime entered, so its network and timers are
    /// that runtime's wherever it is polled.
    pub async fn within<T>(&self, f: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        let handle = self
            .handle()
            .map_err(|e| Error::new(Kind::Unconfigured, e))?;
        let mut f = std::pin::pin!(f);
        std::future::poll_fn(|cx| {
            let _entered = handle.enter();
            f.as_mut().poll(cx)
        })
        .await
    }
}

impl Drop for Rt {
    /// Lets a runtime of its own go without waiting on it, so it can be
    /// dropped anywhere, as inside another runtime.
    fn drop(&mut self) {
        if let Some(Ok(runtime)) = self.own.take() {
            runtime.shutdown_background();
        }
    }
}

/// GitHub's REST API at one address, signed in with one token.
pub struct Api {
    http: reqwest::Client,
    /// Where requests go: `https://api.github.com`, or `https://HOST/api/v3`.
    base: String,
    token: Option<String>,
    kept: Mutex<Kept>,
    rt: Arc<Rt>,
    /// The time, in ms since 1970, before which nothing is sent on the token,
    /// set by an answer that refused a request for a rate limit.
    held: Mutex<Option<u64>>,
    /// The clock, in ms since 1970.
    now: Arc<dyn Fn() -> u64 + Send + Sync>,
}

/// One read's answer: its JSON, its ETag and the address of its next page,
/// all from the same answer.
struct Got {
    value: Value,
    etag: Option<String>,
    next: Option<String>,
}

/// A bounded list read: the items collected and whether another page remained when the cap stopped it.
#[derive(Clone, Debug)]
pub struct Listed {
    pub items: Vec<Value>,
    pub truncated: bool,
}

impl Api {
    fn client(https: bool) -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .https_only(https)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_idle_timeout(IDLE)
            .user_agent(concat!("temet-work/", env!("CARGO_PKG_VERSION")))
    }

    /// Checks the authenticated user and discards the identity. False means no token.
    pub async fn sign_in_probe(&self) -> Result<bool, Error> {
        let Some(token) = &self.token else {
            return Ok(false);
        };
        if let Some(held) = self.holding() {
            return Err(held);
        }
        let mut auth = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| Error::new(Kind::Denied, "invalid token"))?;
        auth.set_sensitive(true);
        let url = format!("{}/user", self.base);
        self.rt
            .within(async {
                let client = Self::client(self.base.starts_with("https://"))
                    .retry(reqwest::retry::never())
                    .build()
                    .map_err(|_| Error::new(Kind::Unconfigured, "cannot make a client"))?;
                let sent = client
                    .get(&url)
                    .header(AUTHORIZATION, auth)
                    .header(ACCEPT, "application/vnd.github+json")
                    .header("x-github-api-version", API_VERSION)
                    .timeout(TIMEOUT)
                    .send()
                    .await;
                let answer = self.answer(sent, &url, MAX_BODY_BYTES, true).await?;
                if answer.status != StatusCode::OK {
                    return Err(failed(&answer));
                }
                if !serde_json::from_slice::<Value>(&answer.body).is_ok_and(|user| {
                    user["login"]
                        .as_str()
                        .is_some_and(|login| !login.trim().is_empty())
                }) {
                    return Err(Error::new(Kind::Invalid, "missing GitHub login"));
                }
                Ok(true)
            })
            .await
    }

    /// The API at `base` (`https://api.github.com`, `https://HOST/api/v3` on a
    /// GitHub Enterprise server, or a local test server's `http://` address),
    /// signed in with `token` when there is one.
    pub fn new(base: &str, token: Option<&str>) -> Result<Self, Error> {
        let base = base.trim_end_matches('/').to_string();
        let https = base.starts_with("https://");
        if !https && !base.starts_with("http://") {
            return Err(Error::new(
                Kind::Unconfigured,
                format!("{base} is not an address GitHub's API is at"),
            ));
        }
        let http = Self::client(https)
            .build()
            .map_err(|e| Error::new(Kind::Unconfigured, format!("cannot make a client: {e}")))?;
        Ok(Self {
            http,
            base,
            token: token.filter(|t| !t.is_empty()).map(String::from),
            kept: Mutex::default(),
            rt: Arc::new(Rt::here()),
            held: Mutex::default(),
            now: Arc::new(now_ms),
        })
    }

    pub fn held_until_ms(&self) -> Option<u64> {
        let now = (self.now)();
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .filter(|until| *until > now)
    }

    /// The refusal a request to the API meets while a rate limit holds the
    /// token, or none once the time has passed, which it then forgets.
    fn holding(&self) -> Option<Error> {
        let now = (self.now)();
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match *held {
            Some(until) if until > now => Some(Error::new(
                Kind::RateLimit,
                format!(
                    "GitHub's rate limit on this token lifts at {} (in {} s); the request was \
                     not sent",
                    iso(until),
                    (until - now).div_ceil(1000)
                ),
            )),
            Some(_) => {
                *held = None;
                None
            }
            None => None,
        }
    }

    /// Holds the token until the time a rate-limited `answer` gives, or longer
    /// when another answer already held it longer.
    fn hold_after(&self, answer: &Answer) {
        let until = hold_until(answer, (self.now)());
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        *held = Some(held.unwrap_or(0).max(until));
    }

    /// The HTTP client, which the webhook channel shares.
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Where its futures run, which the webhook channel shares.
    pub fn rt(&self) -> Arc<Rt> {
        Arc::clone(&self.rt)
    }

    /// The API the daemon's environment names: the host `GH_HOST` names, or
    /// github.com, with the token in `GITHUB_TOKEN` or `GH_TOKEN`. Refused in
    /// the sandbox.
    pub fn from_env() -> Result<Self, Error> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        if var("TEMET_WORK_SANDBOX").is_some() {
            return Err(Error::new(
                Kind::Unconfigured,
                "TEMET_WORK_SANDBOX is set: GitHub is not called",
            ));
        }
        let host = web_host(&var("GH_HOST").unwrap_or_default());
        let base = if host == GITHUB {
            "https://api.github.com".to_string()
        } else {
            format!("https://{host}/api/v3")
        };
        let token = var("GITHUB_TOKEN").or_else(|| var("GH_TOKEN"));
        Self::new(&base, token.as_deref())
    }

    /// The same API keeping at most `most` answers with their ETags.
    #[must_use]
    pub fn keeping(self, most: usize) -> Self {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .most = most;
        self
    }

    /// Drops the answer kept for `route`, as for a commit no head is at any more.
    pub fn forget(&self, route: &str) {
        let url = format!("{}{route}", self.base);
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget(&url);
    }

    /// The JSON at `route` (`/repos/OWNER/NAME/...`, with its query), asked with
    /// the ETag of the last answer kept for it.
    pub async fn get(&self, route: &str) -> Result<Value, Error> {
        let url = format!("{}{route}", self.base);
        self.rt
            .within(self.read(&url, true))
            .await
            .map(|got| got.value)
    }

    /// The JSON at `route`, asked with no ETag and kept nowhere.
    pub async fn get_once(&self, route: &str) -> Result<Value, Error> {
        let url = format!("{}{route}", self.base);
        self.rt
            .within(self.read_with_timeout(&url, false, TIMEOUT))
            .await
            .map(|got| got.value)
    }

    /// The JSON at `route`, asked with no ETag and kept nowhere, within `timeout`.
    pub async fn get_once_with_timeout(
        &self,
        route: &str,
        timeout: Duration,
    ) -> Result<Value, Error> {
        let url = format!("{}{route}", self.base);
        self.rt
            .within(self.read_with_timeout(&url, false, timeout))
            .await
            .map(|got| got.value)
    }

    /// Raw bytes at `route`, asked with `application/vnd.github.raw+json`, no ETag
    /// and kept nowhere, capped at `cap` bytes within `timeout`.
    pub async fn get_raw_once(
        &self,
        route: &str,
        cap: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, Error> {
        let url = format!("{}{route}", self.base);
        self.rt
            .within(async {
                let mut headers = HeaderMap::new();
                headers.insert(
                    ACCEPT,
                    HeaderValue::from_static("application/vnd.github.raw+json"),
                );
                let answer = self
                    .send(Method::GET, &url, headers, None, cap, timeout)
                    .await?;
                if !answer.status.is_success() {
                    return Err(failed(&answer));
                }
                Ok(answer.body)
            })
            .await
    }

    /// Every item of the list at `route`, page by page, up to `most`: the answer's
    /// array, or the array under `key` when the answer is an object.
    pub async fn list(
        &self,
        route: &str,
        key: Option<&str>,
        most: usize,
    ) -> Result<Vec<Value>, Error> {
        self.list_kept(route, key, most, true).await
    }

    /// The list at `route` as [`Api::list`] reads it, reporting whether another page remained when `most` stopped it.
    pub async fn list_bounded(
        &self,
        route: &str,
        key: Option<&str>,
        most: usize,
    ) -> Result<Listed, Error> {
        self.list_kept_bounded(route, key, most, true).await
    }

    /// The list at `route` as [`Api::list`] reads it, asked with no ETag and kept
    /// nowhere.
    pub async fn list_once(
        &self,
        route: &str,
        key: Option<&str>,
        most: usize,
    ) -> Result<Vec<Value>, Error> {
        self.list_kept(route, key, most, false).await
    }

    async fn list_kept(
        &self,
        route: &str,
        key: Option<&str>,
        most: usize,
        keep: bool,
    ) -> Result<Vec<Value>, Error> {
        self.list_kept_bounded(route, key, most, keep)
            .await
            .map(|listed| listed.items)
    }

    async fn list_kept_bounded(
        &self,
        route: &str,
        key: Option<&str>,
        most: usize,
        keep: bool,
    ) -> Result<Listed, Error> {
        let first = format!("{}{route}", self.base);
        self.rt
            .within(async {
                for _ in 0..2 {
                    let (items, pages, etag, truncated) =
                        self.pages(&first, key, most, keep).await?;
                    if pages < 2 {
                        return Ok(Listed { items, truncated });
                    }
                    let again = self.read(&first, keep).await?.etag;
                    if again == etag {
                        return Ok(Listed { items, truncated });
                    }
                }
                Err(Error::new(
                    Kind::Changed,
                    format!("{route} changed twice while it was read page by page"),
                ))
            })
            .await
    }

    /// Reads the pages of the list starting at `first`: the items, how many
    /// pages, the first page's ETag, and whether a continuation remained at `most`.
    async fn pages(
        &self,
        first: &str,
        key: Option<&str>,
        most: usize,
        keep: bool,
    ) -> Result<(Vec<Value>, usize, Option<String>, bool), Error> {
        let mut items = Vec::new();
        let mut url = Some(first.to_string());
        let mut pages = 0;
        let mut first_etag = None;
        let mut truncated = false;
        while let Some(at) = url.take() {
            if pages == MAX_PAGES {
                return Err(Error::new(
                    Kind::Invalid,
                    format!("{first} has more than {MAX_PAGES} pages"),
                ));
            }
            let Got { value, etag, next } = self.read(&at, keep).await?;
            if pages == 0 {
                first_etag = etag;
            }
            pages += 1;
            let page = match key {
                Some(key) => value.get(key).cloned().unwrap_or(Value::Null),
                None => value,
            };
            let Value::Array(page) = page else {
                return Err(Error::new(Kind::Invalid, format!("{at} is not a list")));
            };
            items.extend(page);
            let next_url = next.filter(|n| n.starts_with(&self.base));
            if items.len() >= most {
                truncated = next_url.is_some();
                break;
            }
            url = next_url;
        }
        Ok((items, pages, first_etag, truncated))
    }

    /// The answers kept or dropped since the last call, by address: each kept one as
    /// JSON text with its ETag and next page, a dropped one as none ([`Api::seed`]).
    pub fn take_kept(&self) -> Vec<(String, Option<String>)> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = std::mem::take(&mut kept.changed);
        changed
            .into_iter()
            .map(|url| {
                let body = kept.get(&url).map(|(etag, value, next)| {
                    serde_json::json!({ "etag": etag, "value": value, "next": next }).to_string()
                });
                (url, body)
            })
            .collect()
    }

    /// Keeps the answers [`Api::take_kept`] gave, as another daemon or an
    /// earlier start read them; one that does not parse is passed over.
    pub fn seed(&self, answers: &[(String, String)]) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        for (url, body) in answers {
            let Ok(v) = serde_json::from_str::<Value>(body) else {
                continue;
            };
            let (Some(etag), Some(value)) = (v.get("etag").and_then(Value::as_str), v.get("value"))
            else {
                continue;
            };
            let next = v.get("next").and_then(Value::as_str).map(str::to_string);
            kept.put(url, etag.to_string(), value.clone(), next);
        }
    }

    /// The JSON at `url` with its ETag, asked with the kept answer's ETag when
    /// `keep` asks, a 304 giving that answer; a 304 with nothing kept is asked
    /// again in full. Without `keep`, nothing is sent with it or kept of it.
    async fn read(&self, url: &str, keep: bool) -> Result<Got, Error> {
        self.read_with_timeout(url, keep, TIMEOUT).await
    }

    async fn read_with_timeout(
        &self,
        url: &str,
        keep: bool,
        timeout: Duration,
    ) -> Result<Got, Error> {
        let held = if keep {
            let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.get(url).map(|(etag, ..)| etag.clone())
        } else {
            None
        };
        let mut headers = HeaderMap::new();
        if let Some(etag) = &held
            && let Ok(value) = HeaderValue::from_str(etag)
        {
            headers.insert(IF_NONE_MATCH, value);
        }
        let answer = self
            .send(Method::GET, url, headers, None, MAX_BODY_BYTES, timeout)
            .await?;
        if answer.status == StatusCode::NOT_MODIFIED {
            let held = {
                let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
                kept.used(url).map(|(etag, value, next)| Got {
                    value: value.clone(),
                    etag: Some(etag.clone()),
                    next: next.clone(),
                })
            };
            if let Some(answer) = held {
                return Ok(answer);
            }
            let answer = self
                .send(
                    Method::GET,
                    url,
                    HeaderMap::new(),
                    None,
                    MAX_BODY_BYTES,
                    timeout,
                )
                .await?;
            return self.take(url, answer, keep);
        }
        self.take(url, answer, keep)
    }

    /// The JSON of a read's answer, kept with its ETag and next page when it
    /// came whole and parsed and `keep` asks; a failure is an error.
    fn take(&self, url: &str, answer: Answer, keep: bool) -> Result<Got, Error> {
        if !answer.status.is_success() {
            return Err(failed(&answer));
        }
        let value: Value = serde_json::from_slice(&answer.body)
            .map_err(|e| Error::new(Kind::Invalid, format!("{url} is not JSON: {e}")))?;
        let etag = answer
            .headers
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let next = next_page(&answer.headers);
        if keep && let Some(etag) = &etag {
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.keep(url, etag.clone(), value.clone(), next.clone());
        }
        Ok(Got { value, etag, next })
    }

    /// POSTs `body` to `route`, once, and gives GitHub's answer.
    pub async fn post(&self, route: &str, body: &Value) -> Result<Value, Error> {
        self.write(Method::POST, route, body, TIMEOUT).await
    }

    /// POSTs `body` to `route`, once, within `timeout`, and gives GitHub's answer.
    pub async fn post_with_timeout(
        &self,
        route: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        self.write(Method::POST, route, body, timeout).await
    }

    /// PATCHes `body` to `route`, once, and gives GitHub's answer.
    pub async fn patch(&self, route: &str, body: &Value) -> Result<Value, Error> {
        self.write(Method::PATCH, route, body, TIMEOUT).await
    }

    /// PUTs `body` to `route`, once, and gives GitHub's answer.
    pub async fn put(&self, route: &str, body: &Value) -> Result<Value, Error> {
        self.write(Method::PUT, route, body, TIMEOUT).await
    }

    /// PUTs `body` to `route`, once, within `timeout`, and gives GitHub's answer.
    pub async fn put_with_timeout(
        &self,
        route: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        self.write(Method::PUT, route, body, timeout).await
    }

    /// Sends a bodyless DELETE to `route`, once, and gives GitHub's answer.
    pub async fn delete(&self, route: &str) -> Result<Value, Error> {
        let url = format!("{}{route}", self.base);
        self.rt
            .within(async {
                let answer = self
                    .send(
                        Method::DELETE,
                        &url,
                        HeaderMap::new(),
                        None,
                        MAX_BODY_BYTES,
                        TIMEOUT,
                    )
                    .await?;
                if !answer.status.is_success() {
                    return Err(failed(&answer));
                }
                if answer.body.is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_slice(&answer.body)
                    .map_err(|e| Error::new(Kind::Invalid, format!("{url} answered no JSON: {e}")))
            })
            .await
    }

    /// Asks GitHub's GraphQL API `query` with `variables`, once, and gives its answer
    /// whole, `data` and `errors` as GitHub sent them.
    pub async fn graphql(&self, query: &str, variables: &Value) -> Result<Value, Error> {
        let url = match self.base.strip_suffix("/api/v3") {
            Some(host) => format!("{host}/api/graphql"),
            None => format!("{}/graphql", self.base),
        };
        let body = serde_json::json!({"query": query, "variables": variables});
        self.write_to(Method::POST, url, &body, TIMEOUT).await
    }

    async fn write(
        &self,
        method: Method,
        route: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        self.write_to(method, format!("{}{route}", self.base), body, timeout)
            .await
    }

    async fn write_to(
        &self,
        method: Method,
        url: String,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        let text = serde_json::to_vec(body)
            .map_err(|e| Error::new(Kind::Invalid, format!("cannot write the request: {e}")))?;
        self.rt
            .within(async {
                let answer = self
                    .send(
                        method,
                        &url,
                        HeaderMap::new(),
                        Some(text),
                        MAX_BODY_BYTES,
                        timeout,
                    )
                    .await?;
                if !answer.status.is_success() {
                    return Err(failed(&answer));
                }
                if answer.body.is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_slice(&answer.body)
                    .map_err(|e| Error::new(Kind::Invalid, format!("{url} answered no JSON: {e}")))
            })
            .await
    }

    /// The text at `route`, following one redirect to where GitHub keeps it, as
    /// a job's log is sent; the token goes only to the API's own host. Nothing
    /// is kept.
    pub async fn text(&self, route: &str) -> Result<String, Error> {
        let url = format!("{}{route}", self.base);
        self.rt
            .within(async {
                let mut answer = self
                    .send(
                        Method::GET,
                        &url,
                        HeaderMap::new(),
                        None,
                        MAX_LOG_BYTES,
                        LOG_TIMEOUT,
                    )
                    .await?;
                if answer.status.is_redirection() {
                    let to = answer
                        .headers
                        .get(LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .map(String::from)
                        .ok_or_else(|| {
                            Error::new(Kind::Invalid, format!("{url} redirected nowhere"))
                        })?;
                    let to = if to.starts_with('/') {
                        format!("{}{to}", origin(&url).trim_end_matches('/'))
                    } else {
                        to
                    };
                    if !(to.starts_with("https://") || to.starts_with(&origin(&self.base))) {
                        return Err(Error::new(
                            Kind::Invalid,
                            format!("{url} redirected to a plain address"),
                        ));
                    }
                    answer = self
                        .send(
                            Method::GET,
                            &to,
                            HeaderMap::new(),
                            None,
                            MAX_LOG_BYTES,
                            LOG_TIMEOUT,
                        )
                        .await?;
                }
                if !answer.status.is_success() {
                    return Err(failed(&answer));
                }
                let text = String::from_utf8_lossy(&answer.body);
                Ok(text.trim_start_matches('\u{feff}').to_string())
            })
            .await
    }

    /// Sends one request and reads its answer, up to `cap` bytes, within
    /// `timeout`.
    async fn send(
        &self,
        method: Method,
        url: &str,
        mut headers: HeaderMap,
        body: Option<Vec<u8>>,
        cap: usize,
        timeout: Duration,
    ) -> Result<Answer, Error> {
        headers
            .entry(ACCEPT)
            .or_insert_with(|| HeaderValue::from_static("application/vnd.github+json"));
        headers.insert(
            "x-github-api-version",
            HeaderValue::from_static(API_VERSION),
        );
        let ours = url.starts_with(&origin(&self.base));
        if ours && let Some(refused) = self.holding() {
            return Err(refused);
        }
        if ours
            && let Some(token) = &self.token
            && let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}"))
        {
            headers.insert(AUTHORIZATION, value);
        }
        let build = |headers: HeaderMap| {
            let mut request = self
                .http
                .request(method.clone(), url)
                .headers(headers)
                .timeout(timeout);
            if let Some(body) = &body {
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone());
            }
            request
        };
        let mut sent = build(headers.clone()).send().await;
        if method == Method::GET
            && let Err(e) = &sent
            && !e.is_connect()
            && !e.is_timeout()
        {
            sent = build(headers).send().await;
        }
        self.answer(sent, url, cap, ours).await
    }

    async fn answer(
        &self,
        sent: reqwest::Result<reqwest::Response>,
        url: &str,
        cap: usize,
        ours: bool,
    ) -> Result<Answer, Error> {
        let mut response = sent.map_err(|e| {
            let what = if e.is_timeout() {
                "no answer in time"
            } else if e.is_connect() {
                "cannot connect"
            } else {
                "the request failed"
            };
            Error::new(Kind::Network, format!("{url}: {what}: {}", causes(&e)))
        })?;
        let status = response.status();
        let headers = response.headers().clone();
        let too_large = || {
            Error::new(
                Kind::Invalid,
                format!("{url}: the answer is over {cap} bytes"),
            )
        };
        if headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok())
            .is_some_and(|len| len > cap)
        {
            return Err(too_large());
        }
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= cap => {
                    body.extend_from_slice(&chunk)
                }
                Ok(Some(_)) => return Err(too_large()),
                Ok(None) => break,
                Err(e) => {
                    return Err(Error::new(
                        Kind::Network,
                        format!("{url}: the answer was cut off: {e}"),
                    ));
                }
            }
        }
        let answer = Answer {
            status,
            headers,
            body,
        };
        if ours && !answer.status.is_success() && rate_limited(&answer) {
            self.hold_after(&answer);
        }
        Ok(answer)
    }
}

/// Milliseconds since 1970, by this machine's clock.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The day `secs` after 1970 falls on, as `(year, month, day)`, in UTC.
pub(crate) fn civil(secs: u64) -> (i64, u64, u64) {
    let z = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u64::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u64::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// `ms` after 1970 as GitHub writes a time: `2026-12-02T08:41:31Z`.
pub(crate) fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let (y, m, d) = civil(secs);
    let t = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// A whole number in `answer`'s header `name`.
fn header_number(answer: &Answer, name: &str) -> Option<u64> {
    answer
        .headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

/// GitHub's message in a failed answer, or the status's reason.
fn answer_message(answer: &Answer) -> String {
    serde_json::from_slice::<Value>(&answer.body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| {
            answer
                .status
                .canonical_reason()
                .unwrap_or("no reason given")
                .to_string()
        })
}

/// Whether a failed answer refuses the request for a rate limit, primary or
/// secondary: 429, or 403 with no requests left, a `Retry-After`, or a
/// message that says so.
fn rate_limited(answer: &Answer) -> bool {
    match answer.status.as_u16() {
        429 => true,
        403 => {
            header_number(answer, "x-ratelimit-remaining") == Some(0)
                || header_number(answer, "retry-after").is_some()
                || answer_message(answer)
                    .to_ascii_lowercase()
                    .contains("rate limit")
        }
        _ => false,
    }
}

/// The time, in milliseconds since the Unix epoch, before which nothing goes out
/// on the token after the rate-limited `answer` at `now`: `Retry-After`, else
/// `x-ratelimit-reset`, else a minute from now, and at most an hour from now.
fn hold_until(answer: &Answer, now: u64) -> u64 {
    let until = header_number(answer, "retry-after")
        .map(|secs| now.saturating_add(secs.saturating_mul(1000)))
        .or_else(|| {
            header_number(answer, "x-ratelimit-reset")
                .map(|secs| secs.saturating_mul(1000))
                .filter(|&reset| reset > now)
        })
        .unwrap_or(now + HOLD_MS);
    until.min(now + MOST_HOLD_MS)
}

/// `e` and every error under it, as one line: reqwest's own message names no
/// cause, such as a refused connection or a certificate it did not trust.
fn causes(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut under = e.source();
    while let Some(cause) = under {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        under = cause.source();
    }
    out
}

/// `scheme://host[:port]` of `url`, with its last slash.
fn origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest.split('/').next().unwrap_or_default();
    format!("{scheme}://{host}/")
}

/// The address of the next page, from a `Link` header.
fn next_page(headers: &HeaderMap) -> Option<String> {
    let link = headers.get(LINK)?.to_str().ok()?;
    link.split(',').find_map(|part| {
        let (url, params) = part.split_once(';')?;
        params
            .split(';')
            .any(|p| p.trim() == r#"rel="next""#)
            .then(|| {
                url.trim()
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_string()
            })
    })
}

/// The error a failed answer is: its kind from the status, GitHub's message.
fn failed(answer: &Answer) -> Error {
    let message = answer_message(answer);
    let kind = match answer.status.as_u16() {
        404 | 410 => Kind::NotFound,
        429 | 403 if rate_limited(answer) => Kind::RateLimit,
        401 | 403 => Kind::Denied,
        300..=399 => Kind::Invalid,
        500..=599 => Kind::Unavailable,
        _ => Kind::Refused,
    };
    let message = match (kind, header_number(answer, "x-ratelimit-reset")) {
        (Kind::RateLimit, Some(reset)) => {
            format!("{message}; the limit resets at {reset} (Unix time)")
        }
        _ => message,
    };
    Error {
        kind,
        status: Some(answer.status.as_u16()),
        message,
    }
}

/// A host as a name, from a name or an address whose scheme and last slash are
/// dropped; github.com when it is empty.
pub fn web_host(host: &str) -> String {
    let host = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    if host.is_empty() {
        GITHUB.into()
    } else {
        host.into()
    }
}

#[cfg(test)]
mod tests;
