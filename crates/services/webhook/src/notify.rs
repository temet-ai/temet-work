//! The notify part's poster: reads the address from the reference at each
//! post, so a changed secret needs no restart, and posts `{"text": ...}` with
//! `Content-Type: application/json`, the body Slack's incoming webhooks and
//! those made like them show as it is. `&`, `<` and `>` in the text are
//! escaped as Slack asks, so a title of `<!channel>` mentions no one.
//!
//! Each attempt has its own timeout ([`TIMEOUT`]) and is sent once: the part
//! tries again on its own timer. An error names the kind of failure or the
//! status, never the address.

use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use ::notify::{Call, Env, PostError, Poster, address, process_env};

/// How long one attempt may take, from connecting to the answer.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The poster.
pub struct Webhook {
    env: Env,
    timeout: Duration,
    http: Result<reqwest::Client, String>,
    rt: Rt,
}

impl Default for Webhook {
    fn default() -> Self {
        Self::with_env(process_env())
    }
}

impl Webhook {
    /// A poster that reads variables through `env`, not the process's: for
    /// tests, which may not change the process's environment.
    pub fn with_env(env: Env) -> Self {
        let http = reqwest::Client::builder()
            // A redirect would carry the body somewhere the reference does not name.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("temet-work/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("cannot make a client: {}", e.without_url()));
        Self {
            env,
            timeout: TIMEOUT,
            http,
            rt: Rt::here(),
        }
    }

    /// The same poster with another timeout for each attempt: for tests.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// `text` as Slack's text field takes it: `&`, `<` and `>` escaped.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The body of a post of `text`.
pub fn body(text: &str) -> String {
    serde_json::json!({ "text": escape(text) }).to_string()
}

/// What went wrong with a request, by its kind alone: reqwest's own words can
/// hold the address.
fn kind(e: &reqwest::Error, timeout: Duration) -> String {
    if e.is_timeout() {
        return format!("no answer in {} s", timeout.as_secs_f32());
    }
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        if let Some(io) = s.downcast_ref::<std::io::Error>() {
            return io.kind().to_string();
        }
        source = s.source();
    }
    if e.is_connect() {
        "cannot connect".into()
    } else {
        "the request failed".into()
    }
}

impl Poster for Webhook {
    fn id(&self) -> &'static str {
        "webhook"
    }

    fn post<'a>(&'a self, reference: &'a str, text: &'a str) -> Call<'a, Result<(), PostError>> {
        Box::pin(async move {
            let to = address(reference, &*self.env)?;
            let http = self
                .http
                .as_ref()
                .map_err(|e| PostError::Failed(e.clone()))?;
            let sent = self
                .rt
                .within(|| {
                    http.post(to.as_str())
                        .header(reqwest::header::CONTENT_TYPE, "application/json")
                        .body(body(text))
                        .timeout(self.timeout)
                        .send()
                })
                .await
                .map_err(PostError::Failed)?
                .map_err(|e| PostError::Failed(kind(&e, self.timeout)))?;
            let status = sent.status();
            if status.is_success() {
                Ok(())
            } else {
                Err(PostError::Failed(format!("status {}", status.as_u16())))
            }
        })
    }
}

/// Where the poster's futures run: the runtime it was made in, as the
/// daemon's, or, made outside any, a small one of its own, started when first
/// needed.
struct Rt {
    given: Option<tokio::runtime::Handle>,
    own: OnceLock<Result<tokio::runtime::Runtime, String>>,
}

impl Rt {
    fn here() -> Self {
        Self {
            given: tokio::runtime::Handle::try_current().ok(),
            own: OnceLock::new(),
        }
    }

    fn handle(&self) -> Result<tokio::runtime::Handle, String> {
        if let Some(given) = &self.given {
            return Ok(given.clone());
        }
        self.own
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .thread_name("webhook")
                    .enable_all()
                    .build()
                    .map_err(|e| format!("cannot start a runtime: {e}"))
            })
            .as_ref()
            .map(|r| r.handle().clone())
            .map_err(Clone::clone)
    }

    /// The future `make` gives, made and polled with the runtime entered, so
    /// its network and timers are that runtime's wherever it is polled.
    async fn within<F: Future>(&self, make: impl FnOnce() -> F) -> Result<F::Output, String> {
        let handle = self.handle()?;
        let f = {
            let _entered = handle.enter();
            make()
        };
        let mut f = std::pin::pin!(f);
        Ok(std::future::poll_fn(|cx| {
            let _entered = handle.enter();
            f.as_mut().poll(cx)
        })
        .await)
    }
}
