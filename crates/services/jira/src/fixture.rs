//! Recorded Jira output for tests: this crate's own, and the conformance
//! crate's run of the tracker contract against [`crate::tracker::Jira`].
//! Behind the `fixture` feature, which no build of temet-work turns on.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use ::tracker::TrackerError;
use serde_json::{Value, json};

use crate::tracker::{Reply, Request, Transport};

/// The made-up site the recordings are of.
pub const SITE: &str = "https://demo.invalid";

const SEARCH: &str = include_str!("../tests/fixtures/demo-search.json");
const VERSIONS: &str = include_str!("../tests/fixtures/demo-versions.json");
const TRANSITIONS: &str = include_str!("../tests/fixtures/demo-transitions.json");
const DONE_TRANSITIONS: &str = include_str!("../tests/fixtures/demo-transitions-done.json");

/// An answer with `status` and `body`.
pub fn reply(status: u16, body: &str) -> Result<Reply, TrackerError> {
    Ok(Reply {
        status,
        body: body.into(),
    })
}

/// Replays Jira output recorded from a made-up project, DEMO, and notes each request.
/// An issue filed through it is listed afterwards, as Jira lists it.
#[derive(Clone, Default)]
pub struct Recorded {
    /// Every request it was sent, in order.
    pub sent: Arc<Mutex<Vec<Request>>>,
    /// Whether an open issue's transitions lead to no Done status.
    pub no_done_transition: bool,
    /// Whether DEMO-99, which is done, has no transition out of Done.
    pub no_way_out_of_done: bool,
    /// The fields of the issue filed, once one is.
    pub filed: Arc<Mutex<Option<Value>>>,
}

impl Transport for Recorded {
    fn send(&mut self, r: &Request) -> Result<Reply, TrackerError> {
        self.sent.lock().expect("lock").push(r.clone());
        let path = r.path.as_str();
        match (r.method, path) {
            ("POST", "/rest/api/3/issue") => {
                let body: Value =
                    serde_json::from_str(r.body.as_deref().unwrap_or("{}")).expect("json");
                let mut fields = body["fields"].clone();
                let versions: Value = serde_json::from_str(VERSIONS).expect("json");
                for set in fields["fixVersions"].as_array_mut().into_iter().flatten() {
                    let id = set["id"].clone();
                    let mut known = versions.as_array().into_iter().flatten();
                    if let Some(version) = known.find(|v| !id.is_null() && v["id"] == id) {
                        *set = version.clone();
                    }
                }
                *self.filed.lock().expect("lock") = Some(fields);
                reply(201, r#"{"id":"10042","key":"DEMO-42"}"#)
            }
            ("POST", "/rest/api/3/search/jql") => {
                let Some(fields) = self.filed.lock().expect("lock").clone() else {
                    return reply(200, SEARCH);
                };
                let mut page: Value = serde_json::from_str(SEARCH).expect("json");
                if let Some(issues) = page["issues"].as_array_mut() {
                    issues.push(json!({"key": "DEMO-42", "fields": fields}));
                }
                reply(200, &page.to_string())
            }
            ("GET", "/rest/api/3/project/DEMO/versions") => reply(200, VERSIONS),
            ("GET", p) if p.starts_with("/rest/api/3/issue/DEMO-99?") => reply(
                200,
                r#"{"fields":{"status":{"statusCategory":{"key":"done"}}}}"#,
            ),
            ("GET", "/rest/api/3/issue/DEMO-99/transitions") => {
                if self.no_way_out_of_done {
                    reply(
                        200,
                        r#"{"transitions":[{"id":"51","name":"Archive","to":{"statusCategory":{"key":"done"}}}]}"#,
                    )
                } else {
                    reply(200, DONE_TRANSITIONS)
                }
            }
            ("GET", p)
                if p.starts_with("/rest/api/3/issue/DEMO-") && p.contains("/transitions") =>
            {
                if self.no_done_transition {
                    reply(
                        200,
                        r#"{"transitions":[{"id":"11","name":"Start","to":{"statusCategory":{"key":"indeterminate"}}}]}"#,
                    )
                } else {
                    reply(200, TRANSITIONS)
                }
            }
            ("GET", p)
                if ["41", "12", "20"]
                    .iter()
                    .any(|n| p.starts_with(&format!("/rest/api/3/issue/DEMO-{n}?"))) =>
            {
                reply(
                    200,
                    r#"{"fields":{"status":{"statusCategory":{"key":"new"}}}}"#,
                )
            }
            ("GET", _) => reply(404, r#"{"errorMessages":["Issue does not exist"]}"#),
            ("POST", _) => reply(201, "{}"),
            _ => reply(500, ""),
        }
    }
}

/// [`Recorded`], with a PUT of an issue's summary and the transitions of a
/// close and a reopen answered as Jira answers them, each change shown by
/// later reads and searches.
#[derive(Clone, Default)]
pub struct Writing {
    /// What it replays, and the requests it was sent.
    pub recorded: Recorded,
    /// The titles PUTs gave, by key.
    pub titles: Arc<Mutex<BTreeMap<String, String>>>,
    pub edits: Arc<Mutex<BTreeMap<String, Value>>>,
    /// The issues a transition closed.
    pub closed: Arc<Mutex<BTreeSet<String>>>,
    /// Each comment, with the key of the issue it is on.
    pub comments: Arc<Mutex<Vec<(String, Value)>>>,
    /// What a search by when an issue was made answers, page by page.
    pub recent: Arc<Mutex<Vec<Value>>>,
}

/// The account whose token the requests carry.
pub const ME: &str = "712020:carrot";

impl Writing {
    /// Keeps a comment that `author` wrote on `key`, and gives it back.
    pub fn comment(&self, key: &str, author: &str, body: &Value) -> Value {
        let mut all = self.comments.lock().expect("lock");
        let made = json!({
            "id": (20_001 + all.len()).to_string(),
            "author": { "accountId": author },
            "body": body,
        });
        all.push((key.into(), made.clone()));
        made
    }

    /// The answer to a request for a comment on `key`, whose path has `rest` after it.
    fn commented(&self, r: &Request, key: &str, rest: &str) -> Result<Reply, TrackerError> {
        let body: Value = serde_json::from_str(r.body.as_deref().unwrap_or("{}")).expect("json");
        if r.method == "POST" {
            return reply(201, &self.comment(key, ME, &body["body"]).to_string());
        }
        let mut all = self.comments.lock().expect("lock");
        let mut here = all.iter_mut().filter(|(k, _)| k == key).map(|(_, c)| c);
        let Some(id) = rest.strip_prefix('/') else {
            let of = |name: &str| {
                rest.split(['?', '&'])
                    .find_map(|q| q.strip_prefix(name)?.parse::<usize>().ok())
                    .unwrap_or(0)
            };
            let (from, size) = (of("startAt="), of("maxResults="));
            let page: Vec<_> = here.map(|c| c.clone()).skip(from).take(size).collect();
            return reply(200, &json!({ "comments": page }).to_string());
        };
        let Some(one) = here.find(|c| c["id"] == id) else {
            return reply(
                404,
                r#"{"errorMessages":["Can not find a comment for the id"]}"#,
            );
        };
        if r.method == "PUT" {
            one["body"] = body["body"].clone();
        }
        reply(200, &one.to_string())
    }
}

impl Transport for Writing {
    fn send(&mut self, r: &Request) -> Result<Reply, TrackerError> {
        let key = r
            .path
            .strip_prefix("/rest/api/3/issue/")
            .and_then(|rest| rest.split(['/', '?']).next())
            .unwrap_or_default()
            .to_string();
        let known = ["DEMO-41", "DEMO-12", "DEMO-20"].contains(&key.as_str());
        let closed = self.closed.lock().expect("lock").contains(&key);
        let comment = r.path.split_once("/comment").filter(|_| known);
        if r.path == "/rest/api/3/myself" || comment.is_some() {
            self.recorded.sent.lock().expect("lock").push(r.clone());
            return match comment {
                Some((_, rest)) => self.commented(r, &key, rest),
                None => reply(200, &json!({ "accountId": ME }).to_string()),
            };
        }
        match (r.method, r.path.as_str()) {
            ("POST", "/rest/api/3/search/jql")
                if r.body.as_deref().is_some_and(|b| b.contains("created >=")) =>
            {
                self.recorded.sent.lock().expect("lock").push(r.clone());
                let body: Value =
                    serde_json::from_str(r.body.as_deref().unwrap_or("{}")).expect("json");
                let at = body["nextPageToken"]
                    .as_str()
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(0_usize);
                let pages = self.recent.lock().expect("lock");
                let mut page = json!({ "issues": pages.get(at).cloned().unwrap_or(json!([])) });
                if at + 1 < pages.len() {
                    page["nextPageToken"] = json!((at + 1).to_string());
                }
                reply(200, &page.to_string())
            }
            ("PUT", _) => {
                self.recorded.sent.lock().expect("lock").push(r.clone());
                if !known {
                    return reply(
                        404,
                        r#"{"errorMessages":["Issue does not exist or you do not have permission to see it."],"errors":{}}"#,
                    );
                }
                let body: Value =
                    serde_json::from_str(r.body.as_deref().unwrap_or("{}")).expect("json");
                if let Some(summary) = body["fields"]["summary"].as_str() {
                    self.titles
                        .lock()
                        .expect("lock")
                        .insert(key, summary.into());
                } else {
                    let mut edits = self.edits.lock().unwrap();
                    let fields = edits.entry(key.clone()).or_insert_with(|| {
                        let data: Value = serde_json::from_str(SEARCH).unwrap();
                        data["issues"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|i| i["key"] == key)
                            .unwrap()["fields"]
                            .clone()
                    });
                    if let Some(updates) = body["update"]["labels"].as_array() {
                        if fields["labels"].is_null() {
                            fields["labels"] = json!([]);
                        }
                        fields["labels"]
                            .as_array_mut()
                            .unwrap()
                            .extend(updates.iter().map(|v| v["add"].clone()));
                    } else {
                        fields["description"] = body["fields"]["description"].clone();
                    }
                }
                reply(204, "")
            }
            ("GET", p) if known && p.ends_with(&key) => {
                self.recorded.sent.lock().unwrap().push(r.clone());
                let data: Value = serde_json::from_str(SEARCH).unwrap();
                let mut issue = data["issues"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["key"] == key)
                    .unwrap()
                    .clone();
                if let Some(fields) = self.edits.lock().unwrap().get(&key) {
                    issue["fields"] = fields.clone();
                }
                if let Some(title) = self.titles.lock().unwrap().get(&key) {
                    issue["fields"]["summary"] = json!(title);
                }
                reply(200, &issue.to_string())
            }
            ("GET", p) if closed && p.ends_with("?fields=status") => reply(
                200,
                r#"{"fields":{"status":{"statusCategory":{"key":"done"}}}}"#,
            ),
            ("POST", p) if known && p.ends_with("/transitions") => {
                let mut set = self.closed.lock().expect("lock");
                if !set.remove(&key) {
                    set.insert(key);
                }
                reply(204, "")
            }
            ("POST", "/rest/api/3/search/jql") => {
                let found = self.recorded.send(r)?;
                let mut page: Value = serde_json::from_str(&found.body).expect("json");
                let titles = self.titles.lock().expect("lock");
                let closed = self.closed.lock().expect("lock");
                if let Some(issues) = page["issues"].as_array_mut() {
                    issues.retain(|i| !closed.contains(i["key"].as_str().unwrap_or_default()));
                    for i in issues.iter_mut() {
                        if let Some(fields) = self
                            .edits
                            .lock()
                            .unwrap()
                            .get(i["key"].as_str().unwrap_or_default())
                        {
                            i["fields"] = fields.clone();
                        }
                        if let Some(t) = titles.get(i["key"].as_str().unwrap_or_default()) {
                            i["fields"]["summary"] = t.clone().into();
                        }
                    }
                }
                reply(200, &page.to_string())
            }
            _ => self.recorded.send(r),
        }
    }
}
