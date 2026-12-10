//! mike's inspect API as the mike part's [`Sessions`] service, at the address
//! `MIKE_INSPECT_URL` names. Each request has its own timeout ([`TIMEOUT`]), follows
//! no redirect and is sent once.

use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use ::mike::{
    Call, Correction, FEEDBACK_MOST, GivenLesson, NewLesson, Read, SessionFeedback, SessionVerdict,
    Sessions, StepOutcome, Written, feedback_text,
};
use serde_json::Value;

/// The variable that names mike's inspect API.
pub const VARIABLE: &str = "MIKE_INSPECT_URL";

/// How long one request may take, from connecting to the end of its answer.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The most bytes of one answer that are read.
pub const ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// Where mike's inspect API is: a host and port, with any path before `/api`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    host: String,
    port: u16,
    base: String,
}

/// mike's inspect API.
pub struct Inspect {
    address: Address,
    http: Result<reqwest::Client, String>,
    rt: Rt,
}

impl Inspect {
    /// The API the environment names, if it names one in a form this reads.
    pub fn from_env() -> Option<Self> {
        Self::at(&std::env::var(VARIABLE).ok()?)
    }

    /// The API at `url`: `http://HOST[:PORT][/PATH]`.
    pub fn at(url: &str) -> Option<Self> {
        let rest = url.trim().strip_prefix("http://")?;
        let (authority, base) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (authority, 80),
        };
        if host.is_empty() {
            return None;
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("temet-work/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("cannot make a client: {}", e.without_url()));
        Some(Self {
            address: Address {
                host: host.to_string(),
                port,
                base: base.trim_end_matches('/').to_string(),
            },
            http,
            rt: Rt::here(),
        })
    }

    /// Where it is.
    pub fn address(&self) -> &Address {
        &self.address
    }

    /// The address of `rest` under the session `session`, once the id is
    /// checked: a session id is letters, digits and hyphens.
    fn url(&self, session: &str, rest: &str) -> Result<String, String> {
        let session = session_id(session)?;
        Ok(self.api(&format!("sessions/{session}/{rest}")))
    }

    /// The address of `rest` under `/api`.
    fn api(&self, rest: &str) -> String {
        let Address { host, port, base } = &self.address;
        let base = if base.is_empty() {
            String::new()
        } else {
            format!("/{base}")
        };
        format!("http://{host}:{port}{base}/api/{rest}")
    }

    fn client(&self) -> Result<&reqwest::Client, String> {
        self.http.as_ref().map_err(Clone::clone)
    }

    /// The JSON answer to a GET of `url`; none for a 404.
    async fn get(&self, url: String) -> Result<Option<Value>, String> {
        let http = self.client()?;
        self.rt
            .within(|| async move {
                let mut answer = http
                    .get(url)
                    .timeout(TIMEOUT)
                    .send()
                    .await
                    .map_err(|e| kind(&e))?;
                let status = answer.status();
                if status == reqwest::StatusCode::NOT_FOUND {
                    return Ok(None);
                }
                if !status.is_success() {
                    return Err(format!("mike answered {}", status.as_u16()));
                }
                let mut body = Vec::new();
                while let Some(chunk) = answer.chunk().await.map_err(|e| kind(&e))? {
                    if body.len() + chunk.len() > ANSWER_BYTES {
                        return Err(format!(
                            "mike's answer is over {} MiB",
                            ANSWER_BYTES / (1024 * 1024)
                        ));
                    }
                    body.extend_from_slice(&chunk);
                }
                serde_json::from_slice(&body)
                    .map(Some)
                    .map_err(|e| format!("mike's answer is not JSON: {e}"))
            })
            .await?
    }

    /// POSTs `body` to `url`.
    async fn post(&self, url: String, body: String) -> Result<(), String> {
        let http = self.client()?;
        let status = self
            .rt
            .within(|| {
                http.post(url)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body)
                    .timeout(TIMEOUT)
                    .send()
            })
            .await?
            .map_err(|e| kind(&e))?
            .status();
        if status.is_success() {
            Ok(())
        } else {
            Err(format!("mike answered {}", status.as_u16()))
        }
    }
}

impl Inspect {
    /// POSTs `body` to `url` and gives the JSON answer, read to at most
    /// [`ANSWER_BYTES`].
    async fn post_for(&self, url: String, body: String) -> Result<Value, String> {
        let http = self.client()?;
        self.rt
            .within(|| async move {
                let mut answer = http
                    .post(url)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body)
                    .timeout(TIMEOUT)
                    .send()
                    .await
                    .map_err(|e| kind(&e))?;
                let status = answer.status();
                if !status.is_success() {
                    return Err(format!("mike answered {}", status.as_u16()));
                }
                let mut body = Vec::new();
                while let Some(chunk) = answer.chunk().await.map_err(|e| kind(&e))? {
                    if body.len() + chunk.len() > ANSWER_BYTES {
                        return Err(format!(
                            "mike's answer is over {} MiB",
                            ANSWER_BYTES / (1024 * 1024)
                        ));
                    }
                    body.extend_from_slice(&chunk);
                }
                serde_json::from_slice(&body).map_err(|e| format!("mike's answer is not JSON: {e}"))
            })
            .await?
    }

    /// DELETEs `url`.
    async fn delete(&self, url: String) -> Result<(), String> {
        let http = self.client()?;
        let status = self
            .rt
            .within(|| http.delete(url).timeout(TIMEOUT).send())
            .await?
            .map_err(|e| kind(&e))?
            .status();
        if status.is_success() {
            Ok(())
        } else {
            Err(format!("mike answered {}", status.as_u16()))
        }
    }
}

/// The body of a lesson's POST, as mike's own MCP client sends it.
pub fn lesson_body(lesson: &NewLesson) -> String {
    serde_json::json!({
        "project_path": lesson.project_path,
        "kind": lesson.kind,
        "text": lesson.text,
        "session_id": lesson.session,
    })
    .to_string()
}

/// mike's id for the lesson its answer to a POST holds: the top-level `id`,
/// a number in mike, read as a string too.
fn lesson_id(answer: &Value) -> Result<String, String> {
    match answer.get("id") {
        Some(Value::Number(n)) => Ok(n.to_string()),
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err("mike's answer has no lesson id".into()),
    }
}

/// What went wrong with a request, by its kind alone.
fn kind(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return format!("no answer in {} s", TIMEOUT.as_secs());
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

/// The session note `note` becomes: its kind, a title naming the issue, its
/// text, and what else temet-work knows of it under `data`.
pub fn note_body(note: &Written) -> String {
    serde_json::json!({
        "kind": note.kind.name(),
        "title": format!("temet-work {} on {}", note.kind.name(), note.issue),
        "body": note.text,
        "tags": ["temet-work", note.issue.to_string()],
        "data": {
            "note_id": note.id,
            "issue": note.issue.to_string(),
            "stage": note.stage,
            "round": note.round,
            "heads": note.heads,
        },
    })
    .to_string()
}

/// The session note an outcome becomes: kind `outcome`, a title naming the
/// step and its issue, one line of what came of it, and the outcome whole
/// under `data`.
pub fn outcome_body(outcome: &StepOutcome) -> String {
    let line = format!(
        "step {} ({}) of {}: round {} of its stage, {}; the issue ran {} steps, {} again by a person, {} lost, stopped or failed",
        outcome.step,
        outcome.stage,
        outcome.issue,
        outcome.stage_round,
        if outcome.stage_ran_again {
            "its stage ran again after it"
        } else {
            "its stage's last"
        },
        outcome.stages.values().sum::<u32>(),
        outcome.run_again,
        outcome.unfinished,
    );
    serde_json::json!({
        "kind": "outcome",
        "title": format!("temet-work outcome of step {} of {}", outcome.step, outcome.issue),
        "body": line,
        "tags": ["temet-work", outcome.issue.to_string(), "outcome"],
        "data": outcome,
    })
    .to_string()
}

/// A text field of `v`, cut; empty when it is missing.
fn text(v: &Value, field: &str) -> String {
    v.get(field)
        .and_then(Value::as_str)
        .map(feedback_text)
        .unwrap_or_default()
}

/// A text field of `v`, cut, when it is there.
fn some_text(v: &Value, field: &str) -> Option<String> {
    v.get(field).and_then(Value::as_str).map(feedback_text)
}

/// An id field of `v`, a number or a text, as text.
fn id(v: &Value, field: &str) -> String {
    match v.get(field) {
        Some(Value::String(s)) => feedback_text(s),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The list under `field` of `v`, or `v` itself when it is the list.
fn list<'a>(v: &'a Value, field: Option<&str>) -> &'a [Value] {
    field
        .map_or(Some(v), |f| v.get(f))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `session` when it is a session id: letters, digits and hyphens.
fn session_id(session: &str) -> Result<&str, String> {
    if session.is_empty()
        || !session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(format!("{session:?} is not a session id"));
    }
    Ok(session)
}

/// The sum of the session's four token counts; none when it has none.
fn tokens_of(session: &Value) -> Option<u64> {
    let usage = session.get("token_usage")?;
    let counts = [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
    ]
    .map(|k| usage.get(k).and_then(Value::as_u64));
    counts
        .iter()
        .any(Option::is_some)
        .then(|| counts.iter().flatten().sum())
}

/// The most writes to one file in the file-writes answer; none when it lists
/// no file.
fn rewrites_of(writes: &Value) -> Option<u32> {
    list(writes, Some("files"))
        .iter()
        .filter_map(|f| f.get("write_count").and_then(Value::as_u64))
        .max()
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// The wait in the time-spent answer, in milliseconds; none when it gives none.
fn waited_of(time: &Value) -> Option<u64> {
    time.get("totals")?
        .get("wait_seconds")?
        .as_f64()
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| (s * 1000.0).round() as u64)
}

/// The feedback the answers give: the corrected turns, the verdicts, the
/// lessons with the arm, and from the session, its file writes and its time
/// spent the tokens, rewrites and wait.
pub fn feedback_of(
    turns: &Value,
    verdicts: &Value,
    lessons: &Value,
    session: &Value,
    writes: &Value,
    time: &Value,
) -> SessionFeedback {
    let verdicts = list(verdicts, Some("verdicts"));
    SessionFeedback {
        tokens: tokens_of(session),
        rewrites: rewrites_of(writes),
        waited_ms: waited_of(time),
        read: Read::Found,
        judged: !verdicts.is_empty(),
        corrections: list(turns, None)
            .iter()
            .filter(|t| t.get("outcome").and_then(Value::as_str) == Some("corrected"))
            .take(FEEDBACK_MOST)
            .map(|t| Correction {
                turn: id(t, "turn_id"),
                prompt: text(t, "user_prompt"),
                evidence: some_text(t, "outcome_evidence"),
            })
            .collect(),
        verdicts: verdicts
            .iter()
            .take(FEEDBACK_MOST)
            .map(|v| SessionVerdict {
                judge: text(v, "judge_model"),
                rubric: some_text(v, "rubric_id"),
                verdict: text(v, "outcome"),
                score_hundredths: v
                    .get("quality_score")
                    .and_then(Value::as_f64)
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .map(|s| (s * 100.0).round().min(f64::from(u32::MAX)) as u32),
                reason: text(v, "rationale"),
            })
            .collect(),
        lessons: list(lessons, Some("injected"))
            .iter()
            .take(FEEDBACK_MOST)
            .map(|l| GivenLesson {
                id: id(l, "lesson_id"),
                text: text(l, "lesson_text"),
            })
            .collect(),
        arm: some_text(lessons, "arm"),
        ..SessionFeedback::default()
    }
}

impl Sessions for Inspect {
    fn write<'a>(&'a self, session: &'a str, note: &'a Written) -> Call<'a, Result<(), String>> {
        Box::pin(async move {
            let url = self.url(session, "notes")?;
            self.post(url, note_body(note)).await
        })
    }

    fn feedback<'a>(&'a self, session: &'a str) -> Call<'a, Result<SessionFeedback, String>> {
        Box::pin(async move {
            let missing = || SessionFeedback {
                read: Read::Missing,
                ..SessionFeedback::default()
            };
            let Some(turns) = self.get(self.url(session, "operator-turns")?).await? else {
                return Ok(missing());
            };
            let Some(verdicts) = self.get(self.url(session, "verdicts?limit=500")?).await? else {
                return Ok(missing());
            };
            let Some(lessons) = self.get(self.url(session, "lessons")?).await? else {
                return Ok(missing());
            };
            let id = session_id(session)?;
            let usage = self.get(self.api(&format!("sessions/{id}"))).await;
            let writes = self
                .get(self.api(&format!("file-writes?session_id={id}&limit=500")))
                .await;
            let time = self
                .get(self.api(&format!("time_spent?session_id={id}")))
                .await;
            let absent = Value::Null;
            Ok(feedback_of(
                &turns,
                &verdicts,
                &lessons,
                usage
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .unwrap_or(&absent),
                writes
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .unwrap_or(&absent),
                time.as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .unwrap_or(&absent),
            ))
        })
    }

    fn post_outcome<'a>(
        &'a self,
        session: &'a str,
        outcome: &'a StepOutcome,
    ) -> Call<'a, Result<(), String>> {
        Box::pin(async move {
            let url = self.url(session, "notes")?;
            self.post(url, outcome_body(outcome)).await
        })
    }

    fn lesson<'a>(&'a self, lesson: &'a NewLesson) -> Call<'a, Result<String, String>> {
        Box::pin(async move {
            let answer = self
                .post_for(self.api("lessons"), lesson_body(lesson))
                .await?;
            lesson_id(&answer)
        })
    }

    fn forget<'a>(&'a self, id: &'a str) -> Call<'a, Result<(), String>> {
        Box::pin(async move {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
                return Err(format!("{id:?} is not a lesson id"));
            }
            self.delete(self.api(&format!("lessons/{id}"))).await
        })
    }
}

/// Where the service's futures run: the runtime it was made in, as the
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
                    .thread_name("inspect")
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

#[cfg(test)]
mod tests;
