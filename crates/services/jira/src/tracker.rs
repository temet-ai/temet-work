//! Jira Cloud issues and fix versions, through the REST API v3 called with `curl`,
//! signed in from `JIRA_URL`, `JIRA_USER` and `JIRA_TOKEN`. Tests replay recorded
//! JSON through [`Transport`]; in the sandbox the real transport runs nothing.

use ::tracker::{
    BlockingTracker, Comment, Draft, Item, Recent, TrackedIssue, TrackedMilestone, TrackerError,
    depends_on, is_date, schedule_report,
};
use serde_json::{Value, json};

/// One call to the Jira REST API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// `GET`, `POST` or `PUT`.
    pub method: &'static str,
    /// The path and query after the site, such as `/rest/api/3/issue/KEY-1`.
    pub path: String,
    /// The JSON body, if any.
    pub body: Option<String>,
}

/// What Jira answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// The HTTP status.
    pub status: u16,
    /// The body.
    pub body: String,
}

/// Sends a request to Jira.
pub trait Transport: Send {
    /// Sends `request`. An error is a call that never got an answer.
    fn send(&mut self, request: &Request) -> Result<Reply, TrackerError>;
}

type Env = Box<dyn Fn(&str) -> Option<String> + Send>;

/// The real thing: `curl`, signed in from the environment.
pub struct Curl {
    env: Env,
}

impl Default for Curl {
    fn default() -> Self {
        Self::with_env(Box::new(|name| std::env::var(name).ok()))
    }
}

/// Quotes a value for a curl config file.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Curl {
    /// A transport that reads its settings through `env`.
    pub fn with_env(env: Env) -> Self {
        Self { env }
    }

    fn var(&self, name: &str) -> Result<String, TrackerError> {
        self.env(name)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| TrackerError::Denied(format!("{name} is not set")))
    }

    fn env(&self, name: &str) -> Option<String> {
        (self.env)(name)
    }
}

impl Transport for Curl {
    fn send(&mut self, request: &Request) -> Result<Reply, TrackerError> {
        use std::io::Write;
        use std::process::{Command, Stdio};

        if self
            .env("TEMET_WORK_SANDBOX")
            .is_some_and(|v| !v.is_empty())
        {
            return Err(TrackerError::Other(
                "TEMET_WORK_SANDBOX is set: curl is not run".into(),
            ));
        }
        let site = self.var("JIRA_URL")?;
        let user = self.var("JIRA_USER")?;
        let token = self.var("JIRA_TOKEN")?;
        let site = site.trim_end_matches('/');
        if !site.starts_with("https://") {
            return Err(TrackerError::Denied(
                "JIRA_URL must start with https://, so the token is never sent in the clear".into(),
            ));
        }
        let mut config = format!(
            "url = {}\nuser = {}\nrequest = {}\nheader = \"Accept: application/json\"\n",
            quote(&format!("{site}{}", request.path)),
            quote(&format!("{user}:{token}")),
            quote(request.method),
        );
        if let Some(body) = &request.body {
            config.push_str("header = \"Content-Type: application/json\"\n");
            config.push_str(&format!("data = {}\n", quote(body)));
        }
        let mut child = Command::new("curl")
            .args(["--silent", "--show-error", "--max-time", "30"])
            .args(["--write-out", "\n%{http_code}", "--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| TrackerError::Other(format!("cannot run curl: {e}")))?;
        child
            .stdin
            .take()
            .ok_or_else(|| TrackerError::Other("curl has no input".into()))?
            .write_all(config.as_bytes())
            .map_err(|e| TrackerError::Other(format!("cannot run curl: {e}")))?;
        let out = child
            .wait_with_output()
            .map_err(|e| TrackerError::Other(format!("cannot run curl: {e}")))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(TrackerError::Other(format!("curl: {err}")));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let (body, status) = text
            .rsplit_once('\n')
            .ok_or_else(|| TrackerError::Other("curl gave no status".into()))?;
        let status = status
            .trim()
            .parse()
            .map_err(|_| TrackerError::Other("curl gave no status".into()))?;
        Ok(Reply {
            status,
            body: body.to_string(),
        })
    }
}

/// The most open issues read from one project.
const LIMIT: usize = 1000;
/// Issues asked for in one page.
const PAGE: usize = 100;

const FIELDS: [&str; 7] = [
    "labels",
    "created",
    "summary",
    "description",
    "fixVersions",
    "issuelinks",
    "status",
];

/// The Jira service.
pub struct Jira {
    transport: Box<dyn Transport>,
    /// The site, from `JIRA_URL`, that the web addresses name; none when it is
    /// not set or not `https://`.
    site: Option<String>,
}

impl Default for Jira {
    /// Calls Jira with `curl` on the site `JIRA_URL` names.
    fn default() -> Self {
        Self::with(Box::new(Curl::default())).site(&std::env::var("JIRA_URL").unwrap_or_default())
    }
}

/// A project key is letters, digits and underscores; anything else is not one,
/// and never reaches a query.
fn valid_project(project: &str) -> Result<(), TrackerError> {
    if !project.is_empty()
        && project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Ok(())
    } else {
        Err(TrackerError::NotFound(format!("project {project}")))
    }
}

/// An issue key is a project key, a hyphen and a number.
fn valid_key(key: &str) -> Result<(), TrackerError> {
    match key.rsplit_once('-') {
        Some((p, n))
            if valid_project(p).is_ok()
                && !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit()) =>
        {
            Ok(())
        }
        _ => Err(TrackerError::NotFound(format!("issue {key}"))),
    }
}

fn valid_comment(id: &str) -> Result<(), TrackerError> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        Err(TrackerError::NotFound(format!("comment {id}")))
    }
}

/// What Jira said went wrong, in a few words.
fn problem(reply: &Reply) -> String {
    let v: Value = serde_json::from_str(&reply.body).unwrap_or(Value::Null);
    let first = v
        .get("errorMessages")
        .and_then(Value::as_array)
        .and_then(|m| m.first())
        .and_then(Value::as_str)
        .map(String::from)
        .or_else(|| {
            v.get("errors")
                .and_then(Value::as_object)
                .and_then(|m| m.values().next())
                .and_then(Value::as_str)
                .map(String::from)
        });
    match first {
        Some(m) => format!("Jira answered {}: {m}", reply.status),
        None => format!("Jira answered {}", reply.status),
    }
}

impl Jira {
    /// A Jira tracker that calls the REST API through `transport`, with no site
    /// for its web addresses.
    pub fn with(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            site: None,
        }
    }

    /// The same tracker, its web addresses on `site` (`https://your-site.atlassian.net`).
    /// A site that is not `https://` gives none, as `curl` is not sent to one.
    pub fn site(mut self, site: &str) -> Self {
        let site = site.trim().trim_end_matches('/');
        self.site = site.starts_with("https://").then(|| site.to_string());
        self
    }

    /// Sends a request and returns the JSON Jira answered with (`null` for no body).
    fn call(
        &mut self,
        method: &'static str,
        path: String,
        body: Option<Value>,
    ) -> Result<Value, TrackerError> {
        let reply = self.transport.send(&Request {
            method,
            path,
            body: body.map(|b| b.to_string()),
        })?;
        match reply.status {
            200..=299 => {
                if reply.body.trim().is_empty() {
                    Ok(Value::Null)
                } else {
                    serde_json::from_str(&reply.body)
                        .map_err(|e| TrackerError::Other(format!("Jira gave bad JSON: {e}")))
                }
            }
            401 | 403 => Err(TrackerError::Denied(problem(&reply))),
            404 => Err(TrackerError::NotFound(problem(&reply))),
            _ => Err(TrackerError::Other(problem(&reply))),
        }
    }

    /// The raw open issues of a project, every page, failing at [`LIMIT`].
    fn open_issues(&mut self, project: &str) -> Result<Vec<Value>, TrackerError> {
        valid_project(project)?;
        let mut all: Vec<Value> = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut body = json!({
                "jql": format!("project = {project} AND statusCategory != Done ORDER BY key ASC"),
                "fields": FIELDS,
                "maxResults": PAGE,
            });
            if let Some(t) = &token {
                body["nextPageToken"] = json!(t);
            }
            let page = self.call("POST", "/rest/api/3/search/jql".into(), Some(body))?;
            let issues = page
                .get("issues")
                .and_then(Value::as_array)
                .ok_or_else(|| TrackerError::Other("Jira search: no issues list".into()))?;
            all.extend(issues.iter().cloned());
            if all.len() >= LIMIT {
                return Err(TrackerError::Other(format!(
                    "{project} has {LIMIT} or more open issues; temet-work reads at most {LIMIT}"
                )));
            }
            token = page
                .get("nextPageToken")
                .and_then(Value::as_str)
                .map(String::from);
            if page.get("isLast").and_then(Value::as_bool) == Some(true)
                || token.is_none()
                || issues.is_empty()
            {
                return Ok(all);
            }
        }
    }

    /// Runs the first of `key`'s transitions whose status category `leads`
    /// accepts. With none, fails with the transitions it has, saying it found
    /// none `wanted`.
    fn transition(
        &mut self,
        key: &str,
        leads: fn(&str) -> bool,
        wanted: &str,
    ) -> Result<(), TrackerError> {
        let path = format!("/rest/api/3/issue/{key}/transitions");
        let listed = self.call("GET", path.clone(), None)?;
        let transitions = listed
            .get("transitions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let found = transitions.iter().find(|t| {
            t.pointer("/to/statusCategory/key")
                .and_then(Value::as_str)
                .is_some_and(leads)
        });
        let Some(id) = found.and_then(|t| t.get("id")).and_then(Value::as_str) else {
            let names: Vec<&str> = transitions
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str))
                .collect();
            return Err(TrackerError::Other(format!(
                "{key} has no transition {wanted}; its transitions are: {}",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            )));
        };
        self.call("POST", path, Some(json!({"transition": {"id": id}})))
            .map(|_| ())
    }

    fn status_category(&mut self, key: &str) -> Result<String, TrackerError> {
        valid_key(key)?;
        let v = self.call(
            "GET",
            format!("/rest/api/3/issue/{key}?fields=status"),
            None,
        )?;
        v.pointer("/fields/status/statusCategory/key")
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| TrackerError::Other(format!("Jira gave {key} no status")))
    }
}

/// Plain text from Atlassian document format: blocks on their own lines, list
/// items after a dash, and nothing else of the formatting.
pub fn flatten(doc: &Value) -> String {
    fn end_line(out: &mut String) {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    fn walk(node: &Value, out: &mut String) {
        let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "text" => out.push_str(node.get("text").and_then(Value::as_str).unwrap_or_default()),
            "hardBreak" => out.push('\n'),
            "mention" | "emoji" => out.push_str(
                node.pointer("/attrs/text")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            "inlineCard" => out.push_str(
                node.pointer("/attrs/url")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            _ => {
                if !out.ends_with("- ") {
                    end_line(out);
                }
                if kind == "listItem" {
                    out.push_str("- ");
                }
                for child in node
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    walk(child, out);
                }
                end_line(out);
            }
        }
    }
    match doc {
        Value::String(s) => s.clone(),
        Value::Object(_) => {
            let mut out = String::new();
            walk(doc, &mut out);
            out.trim().to_string()
        }
        _ => String::new(),
    }
}

/// Atlassian document format for a plain comment: a paragraph per line.
fn document(text: &str) -> Value {
    let content: Vec<Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| json!({"type": "paragraph", "content": [{"type": "text", "text": l}]}))
        .collect();
    json!({"type": "doc", "version": 1, "content": content})
}

fn first_version(issue: &Value) -> Option<String> {
    issue
        .pointer("/fields/fixVersions/0/name")
        .and_then(Value::as_str)
        .map(String::from)
}

fn parse_issue(issue: &Value) -> Option<TrackedIssue> {
    let key = issue.get("key")?.as_str()?.to_string();
    let order = key.rsplit('-').next()?.parse().ok()?;
    let fields = issue.get("fields")?;
    let body = fields.get("description").map(flatten).unwrap_or_default();
    let mut depends = depends_on(&body);
    for link in fields
        .get("issuelinks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let blocked_by = link
            .pointer("/type/inward")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("is blocked by"));
        if let Some(other) = link.pointer("/inwardIssue/key").and_then(Value::as_str)
            && blocked_by
            && !depends.iter().any(|d| d == other)
        {
            depends.push(other.to_string());
        }
    }
    Some(TrackedIssue {
        meta: ::tracker::listing_meta(fields.get("labels"), fields.get("created")),
        title: fields
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        depends_on: depends,
        body,
        milestone: first_version(issue),
        order,
        from_outside: false,
        closed: false,
        key,
    })
}

impl BlockingTracker for Jira {
    fn changes(&self) -> ::tracker::feed::Offers {
        ::tracker::feed::Offers {
            reads: ::tracker::feed::ISSUES,
            channel: &[],
        }
    }
    fn id(&self) -> &'static str {
        "jira"
    }

    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        Ok(self
            .open_issues(project)?
            .iter()
            .filter_map(parse_issue)
            .collect())
    }

    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        valid_project(project)?;
        let versions = self.call(
            "GET",
            format!("/rest/api/3/project/{project}/versions"),
            None,
        )?;
        let versions = versions
            .as_array()
            .ok_or_else(|| TrackerError::Other("Jira versions: not a list".into()))?;
        let issues = self.open_issues(project)?;
        Ok(versions
            .iter()
            .filter(|v| {
                v.get("released").and_then(Value::as_bool) != Some(true)
                    && v.get("archived").and_then(Value::as_bool) != Some(true)
            })
            .filter_map(|v| Some((v.get("name").and_then(Value::as_str)?, v)))
            .map(|(name, v)| TrackedMilestone {
                title: name.to_string(),
                open: issues
                    .iter()
                    .filter(|i| first_version(i).as_deref() == Some(name))
                    .count() as u64,
                due: v
                    .get("releaseDate")
                    .and_then(Value::as_str)
                    .filter(|d| is_date(d))
                    .map(String::from),
                number: v
                    .get("id")
                    .and_then(|id| id.as_u64().or_else(|| id.as_str()?.parse().ok())),
            })
            .collect())
    }

    fn address(&self, project: &str) -> Option<String> {
        valid_project(project).ok()?;
        Some(format!("{}/browse/{project}", self.site.as_ref()?))
    }

    fn issue_address(&self, project: &str) -> Option<String> {
        valid_project(project).ok()?;
        Some(format!("{}/browse/{{}}", self.site.as_ref()?))
    }

    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        let _ = project;
        Ok(self.status_category(key)? == "done")
    }

    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        let _ = project;
        valid_key(key)?;
        self.call(
            "POST",
            format!("/rest/api/3/issue/{key}/comment"),
            Some(json!({"body": document(text)})),
        )
        .map(|_| ())
    }

    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<String, TrackerError> {
        let _ = project;
        valid_key(key)?;
        self.call(
            "POST",
            format!("/rest/api/3/issue/{key}/comment"),
            Some(json!({"body": document(text)})),
        )?["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| TrackerError::Other("Jira gave the comment no id".into()))
    }

    fn find_comments(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, TrackerError> {
        let _ = project;
        valid_key(key)?;
        let at = format!("/rest/api/3/issue/{key}/comment");
        let listed = if let Some(id) = id {
            valid_comment(id)?;
            match self.call("GET", format!("{at}/{id}"), None) {
                Ok(one) => vec![one],
                Err(TrackerError::NotFound(_)) => Vec::new(),
                Err(e) => return Err(e),
            }
        } else {
            let mut all = Vec::new();
            for page in 0.. {
                let from = page * schedule_report::PAGE;
                let read = self.call(
                    "GET",
                    format!(
                        "{at}?orderBy=-created&maxResults={}&startAt={from}",
                        schedule_report::PAGE
                    ),
                    None,
                )?;
                let comments = read["comments"]
                    .as_array()
                    .ok_or_else(|| TrackerError::Other("Jira comments: no list".into()))?;
                all.extend(comments.iter().cloned());
                if comments.len() < schedule_report::PAGE {
                    break;
                }
                if page + 1 == schedule_report::PAGES {
                    return Err(TrackerError::Other(format!(
                        "{key} has more than {} comments",
                        all.len()
                    )));
                }
            }
            all
        };
        let found: Vec<(Value, String)> = listed
            .into_iter()
            .map(|c| {
                let text = flatten(&c["body"]);
                (c, text)
            })
            .filter(|(_, text)| schedule_report::has_line(text, marker))
            .collect();
        if found.is_empty() {
            return Ok(Vec::new());
        }
        let me = self.call("GET", "/rest/api/3/myself".into(), None)?;
        let me = me["accountId"]
            .as_str()
            .ok_or_else(|| TrackerError::Other("Jira did not say whose token it is".into()))?;
        Ok(found
            .into_iter()
            .filter(|(c, _)| c.pointer("/author/accountId").and_then(Value::as_str) == Some(me))
            .filter_map(|(c, text)| {
                Some(Comment {
                    id: c["id"].as_str()?.to_owned(),
                    text,
                })
            })
            .collect())
    }

    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        id: &str,
        text: &str,
    ) -> Result<(), TrackerError> {
        let _ = project;
        valid_key(key)?;
        valid_comment(id)?;
        self.call(
            "PUT",
            format!("/rest/api/3/issue/{key}/comment/{id}"),
            Some(json!({"body": document(text)})),
        )
        .map(|_| ())
    }

    fn recent(&mut self, project: &str, since_ms: u64) -> Result<Recent, TrackerError> {
        valid_project(project)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let minutes = now.saturating_sub(u128::from(since_ms)) / 60_000 + 1;
        let mut recent = Recent::default();
        let mut token = Value::Null;
        for _ in 0..schedule_report::PAGES {
            let mut body = json!({
                "jql": format!("project = {project} AND created >= -{minutes}m ORDER BY created DESC"),
                "fields": ["description", "created"],
                "maxResults": schedule_report::PAGE,
            });
            if !token.is_null() {
                body["nextPageToken"] = token;
            }
            let page = self.call("POST", "/rest/api/3/search/jql".into(), Some(body))?;
            let issues = page["issues"]
                .as_array()
                .ok_or_else(|| TrackerError::Other("Jira search: no issues list".into()))?;
            recent.items.extend(issues.iter().filter_map(|i| {
                let fields = &i["fields"];
                Some(Item {
                    key: i["key"].as_str()?.to_owned(),
                    created_ms: ::tracker::listing_meta(None, fields.get("created"))
                        .and_then(|m| m.opened_ms),
                    body: flatten(&fields["description"]),
                })
            }));
            token = page["nextPageToken"].clone();
            recent.more = !token.is_null() && page["isLast"] != true;
            if !recent.more {
                break;
            }
        }
        Ok(recent)
    }

    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        let _ = project;
        if self.status_category(key)? == "done" {
            return Ok(());
        }
        self.transition(key, |c| c == "done", "to a Done status")
    }

    /// Takes the first transition out of the Done status category, as the
    /// project's workflow lists them.
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        let _ = project;
        if self.status_category(key)? != "done" {
            return Ok(());
        }
        self.transition(key, |c| c != "done", "out of a Done status")
    }

    /// Sets the issue's summary, Jira's name for its title. Jira answers 204
    /// with no body.
    fn plan_issue(
        &mut self,
        _project: &str,
        key: &str,
    ) -> Result<::tracker::Document, TrackerError> {
        valid_key(key)?;
        let data = self.call("GET", format!("/rest/api/3/issue/{key}"), None)?;
        Ok(::tracker::Document {
            issue: parse_issue(&data).ok_or_else(|| TrackerError::NotFound(key.into()))?,
            rich: data.pointer("/fields/description").cloned(),
        })
    }
    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        self.plan_issue(project, key).map(|doc| Some(doc.issue))
    }
    fn add_labels(
        &mut self,
        _project: &str,
        key: &str,
        labels: &[String],
    ) -> Result<(), TrackerError> {
        valid_key(key)?;
        let additions = labels.iter().map(|l| json!({"add":l})).collect::<Vec<_>>();
        self.call(
            "PUT",
            format!("/rest/api/3/issue/{key}"),
            Some(json!({"update":{"labels":additions}})),
        )
        .map(|_| ())
    }
    fn edit_lines(
        &mut self,
        _project: &str,
        key: &str,
        read: &::tracker::Document,
        edit: &::tracker::LineEdit,
    ) -> Result<(), TrackerError> {
        valid_key(key)?;
        if edit.apply(&read.issue.body)? == read.issue.body {
            return Ok(());
        }
        let mut doc = match &read.rich {
            Some(v) if v.is_object() => v.clone(),
            _ => document(&read.issue.body),
        };
        let nodes = doc["content"]
            .as_array_mut()
            .ok_or_else(|| TrackerError::Other("unexpected description".into()))?;
        for line in &edit.remove {
            if let Some(at) = nodes.iter().position(|node| {
                node == &json!({"type":"paragraph","content":[{"type":"text","text":line}]})
            }) {
                nodes.remove(at);
            }
        }
        for line in &edit.add {
            if !read.issue.body.lines().any(|l| l == line) {
                nodes.push(json!({"type":"paragraph","content":[{"type":"text","text":line}]}));
            }
        }
        self.call(
            "PUT",
            format!("/rest/api/3/issue/{key}"),
            Some(json!({"fields":{"description":doc}})),
        )
        .map(|_| ())
    }
    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        let _ = project;
        valid_key(key)?;
        self.call(
            "PUT",
            format!("/rest/api/3/issue/{key}"),
            Some(json!({"fields": {"summary": title}})),
        )
        .map(|_| ())
    }

    /// Files a task with the milestone as its fix version.
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        let version = milestone.map(|m| (m, json!({"name": m})));
        self.post(project, title, body, version, &[])
    }

    /// One POST with the labels and the fix version's id. Jira refuses the issue when it cannot
    /// set one of them.
    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        if let Some(label) = draft
            .labels
            .iter()
            .find(|l| l.contains(char::is_whitespace))
        {
            return Err(TrackerError::NotOffered(format!(
                "a Jira label with a space, as {label},"
            )));
        }
        let version = draft.milestone.as_ref().map(|m| {
            let named = match m.number {
                Some(id) => json!({"id": id.to_string()}),
                None => json!({"name": m.title}),
            };
            (m.title.as_str(), named)
        });
        self.post(project, &draft.title, &draft.body, version, &draft.labels)
    }
}

impl Jira {
    fn post(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        version: Option<(&str, Value)>,
        labels: &[String],
    ) -> Result<TrackedIssue, TrackerError> {
        valid_project(project)?;
        let mut fields = json!({
            "project": {"key": project},
            "summary": title,
            "issuetype": {"name": ISSUE_TYPE},
        });
        let doc = document(body);
        if doc["content"].as_array().is_some_and(|c| !c.is_empty()) {
            fields["description"] = doc.clone();
        }
        let milestone = version.map(|(title, named)| {
            fields["fixVersions"] = json!([named]);
            title.to_owned()
        });
        if !labels.is_empty() {
            fields["labels"] = json!(labels);
        }
        let made = self.call(
            "POST",
            "/rest/api/3/issue".into(),
            Some(json!({"fields": fields})),
        )?;
        let key = made
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| TrackerError::Other("Jira named no key for the new issue".into()))?;
        valid_key(key)?;
        let order = key
            .rsplit('-')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or_default();
        let body = flatten(&doc);
        Ok(TrackedIssue {
            meta: None,
            key: key.to_string(),
            title: title.to_string(),
            depends_on: depends_on(&body),
            body,
            milestone,
            order,
            from_outside: false,
            closed: false,
        })
    }
}

/// The issue type a filed issue gets: the one every Jira Cloud software
/// project has.
const ISSUE_TYPE: &str = "Task";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Recorded, SITE, Writing, reply};
    use std::sync::{Arc, Mutex};

    #[test]
    fn retitles_with_a_put_of_the_summary_and_lists_the_new_title_on_recorded_output() {
        let writing = Writing::default();
        let sent = writing.recorded.sent.clone();
        let mut jira = Jira::with(Box::new(writing)).site(SITE);
        assert_eq!(
            jira.retitle("DEMO", "DEMO-12", "Contract check: a new title"),
            Ok(())
        );
        assert!(
            jira.issues("DEMO")
                .expect("issues")
                .iter()
                .any(|i| i.key == "DEMO-12" && i.title == "Contract check: a new title")
        );
        let put = sent
            .lock()
            .expect("lock")
            .iter()
            .find(|r| r.method == "PUT")
            .cloned()
            .expect("a PUT");
        assert_eq!(put.path, "/rest/api/3/issue/DEMO-12");
        let body: Value = serde_json::from_str(put.body.as_deref().expect("body")).expect("json");
        assert_eq!(
            body,
            json!({"fields": {"summary": "Contract check: a new title"}})
        );
        assert!(matches!(
            jira.retitle("DEMO", "DEMO-999", "A lamp"),
            Err(TrackerError::NotFound(_))
        ));
        assert!(jira.retitle("DEMO", "not a key", "A lamp").is_err());
    }

    fn jira() -> (Jira, Arc<Mutex<Vec<Request>>>) {
        let t = Recorded::default();
        let sent = t.sent.clone();
        (Jira::with(Box::new(t)).site(SITE), sent)
    }

    #[test]
    fn creates_a_task_with_its_fix_version_on_recorded_output() {
        let (mut filing, sent) = jira();
        let created = filing
            .create(
                "DEMO",
                "Mend the clock",
                "Wind it.\n\nDepends on DEMO-41",
                Some("Later"),
            )
            .expect("created");
        assert_eq!(
            (created.key.as_str(), created.order, created.body.as_str()),
            ("DEMO-42", 42, "Wind it.\nDepends on DEMO-41")
        );
        assert_eq!(created.depends_on, ["DEMO-41"]);
        let all = sent.clone();
        let sent = sent.lock().expect("lock");
        let r = sent.last().expect("a request");
        assert_eq!((r.method, r.path.as_str()), ("POST", "/rest/api/3/issue"));
        let body: Value = serde_json::from_str(r.body.as_deref().expect("body")).expect("json");
        assert_eq!(body["fields"]["project"]["key"], "DEMO");
        assert_eq!(body["fields"]["summary"], "Mend the clock");
        assert_eq!(body["fields"]["issuetype"]["name"], "Task");
        assert_eq!(body["fields"]["fixVersions"][0]["name"], "Later");
        assert_eq!(body["fields"]["description"]["type"], "doc");
        let before = sent.len();
        drop(sent);
        let mut draft = Draft {
            title: "Oil the gate".into(),
            body: "It squeaks.".into(),
            labels: vec!["lamps".into()],
            milestone: Some(::tracker::DraftMilestone {
                title: "Later".into(),
                number: Some(10_002),
            }),
        };
        let opened = filing.open("DEMO", &draft).expect("opened");
        assert_eq!(opened.milestone.as_deref(), Some("Later"));
        draft.labels = vec!["night watch".into()];
        assert!(matches!(
            filing.open("DEMO", &draft),
            Err(TrackerError::NotOffered(_))
        ));
        let requests = all.lock().expect("lock").split_off(before);
        assert_eq!(
            requests.len(),
            1,
            "one request, and none for a refused label"
        );
        let body: Value =
            serde_json::from_str(requests[0].body.as_deref().expect("body")).expect("json");
        assert_eq!(body["fields"]["labels"], json!(["lamps"]));
        assert_eq!(body["fields"]["fixVersions"], json!([{"id": "10002"}]));
        let (mut refused, _) = jira();
        assert!(matches!(
            refused.create("not a key", "x", "", None),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn reads_keys_titles_bodies_milestones_order_and_dependencies() {
        let (mut jira, sent) = jira();
        let issues = jira.issues("DEMO").expect("recorded issues");
        assert_eq!(issues.len(), 3);
        let a = &issues[0];
        assert_eq!(a.meta.as_ref().unwrap().labels[0].name, "night");
        assert_eq!(a.key, "DEMO-41");
        assert_eq!(a.title, "Rework the sign-in page");
        assert_eq!(a.order, 41);
        assert_eq!(a.milestone.as_deref(), Some("Sign-in rework"));
        assert_eq!(
            a.body,
            "Replace the form with a single button.\nDepends on DEMO-7, DEMO-9\n- keep the old link\nfor a week"
        );
        assert_eq!(a.depends_on, ["DEMO-7", "DEMO-9"]);
        let b = &issues[1];
        assert_eq!(b.depends_on, ["DEMO-41"]);
        assert_eq!((b.body.as_str(), b.milestone.as_deref()), ("", None));
        assert_eq!(issues[2].depends_on, ["DEMO-12"]);
        assert_eq!(issues[2].milestone.as_deref(), Some("Sign-in rework"));
        let sent = sent.lock().expect("lock");
        let body: Value =
            serde_json::from_str(sent[0].body.as_deref().expect("body")).expect("json");
        assert_eq!(
            body["jql"],
            "project = DEMO AND statusCategory != Done ORDER BY key ASC"
        );
    }

    #[test]
    fn pages_past_a_hundred_and_stops_at_a_thousand() {
        struct Pages(usize);
        impl Transport for Pages {
            fn send(&mut self, r: &Request) -> Result<Reply, TrackerError> {
                let body: Value =
                    serde_json::from_str(r.body.as_deref().unwrap_or("{}")).expect("json");
                let page = body
                    .get("nextPageToken")
                    .and_then(Value::as_str)
                    .map_or(0, |t| t.parse::<usize>().expect("token"));
                let issues: Vec<Value> = (0..PAGE)
                    .map(|i| json!({"key": format!("BIG-{}", page * PAGE + i + 1), "fields": {"summary": "x"}}))
                    .collect();
                let last = page + 1 >= self.0;
                reply(200, &json!({"issues": issues, "nextPageToken": (page + 1).to_string(), "isLast": last}).to_string())
            }
        }
        let mut jira = Jira::with(Box::new(Pages(3)));
        assert_eq!(jira.issues("BIG").expect("three pages").len(), 300);
        let mut jira = Jira::with(Box::new(Pages(20)));
        let err = jira.issues("BIG").expect_err("too many");
        assert!(err.to_string().contains("1000"), "{err}");
    }

    #[test]
    fn flattens_atlassian_document_format() {
        let doc = json!({"type":"doc","content":[
            {"type":"heading","content":[{"type":"text","text":"Title"}]},
            {"type":"paragraph","content":[{"type":"text","text":"a"},{"type":"hardBreak"},{"type":"text","text":"b"}]},
            {"type":"orderedList","content":[{"type":"listItem","content":[{"type":"paragraph","content":[{"type":"text","text":"one"}]}]}]}
        ]});
        assert_eq!(flatten(&doc), "Title\na\nb\n- one");
        assert_eq!(flatten(&json!("plain")), "plain");
        assert_eq!(flatten(&Value::Null), "");
    }

    #[test]
    fn milestones_are_unreleased_versions_with_their_open_counts_and_release_dates() {
        let (mut jira, _) = jira();
        let m = jira.milestones("DEMO").expect("recorded versions");
        let m: Vec<(&str, u64, Option<&str>)> = m
            .iter()
            .map(|m| (m.title.as_str(), m.open, m.due.as_deref()))
            .collect();
        assert_eq!(
            m,
            [
                ("Sign-in rework", 2, Some("2026-12-12")),
                ("Later", 0, None)
            ]
        );
    }

    #[test]
    fn the_issues_address_is_on_the_jira_site_and_none_without_one() {
        let (jira, _) = jira();
        assert_eq!(
            jira.address("DEMO").as_deref(),
            Some("https://demo.invalid/browse/DEMO")
        );
        assert_eq!(jira.address("not a key"), None);
        let none = Jira::with(Box::new(Recorded::default()));
        assert_eq!(none.address("DEMO"), None, "no JIRA_URL");
        let plain = Jira::with(Box::new(Recorded::default())).site("http://demo.invalid");
        assert_eq!(plain.address("DEMO"), None, "not https");
        let trailing = Jira::with(Box::new(Recorded::default())).site("https://demo.invalid/");
        assert_eq!(
            trailing.address("DEMO").as_deref(),
            Some("https://demo.invalid/browse/DEMO")
        );
    }

    #[test]
    fn an_issue_is_on_the_jira_site_by_its_key_and_none_without_one() {
        let (jira, _) = jira();
        let template = jira.issue_address("WATCH").expect("a template");
        assert_eq!(template, "https://demo.invalid/browse/{}");
        assert_eq!(
            template.replace("{}", "WATCH-12"),
            "https://demo.invalid/browse/WATCH-12"
        );
        assert_eq!(jira.issue_address("not a key"), None);
        let none = Jira::with(Box::new(Recorded::default()));
        assert_eq!(none.issue_address("WATCH"), None, "no JIRA_URL");
    }

    #[test]
    fn closed_follows_the_status_category_and_an_unknown_key_is_not_found() {
        let (mut jira, _) = jira();
        assert_eq!(jira.closed("DEMO", "DEMO-41"), Ok(false));
        assert_eq!(jira.closed("DEMO", "DEMO-99"), Ok(true));
        assert!(matches!(
            jira.closed("DEMO", "DEMO-500"),
            Err(TrackerError::NotFound(_))
        ));
        assert!(matches!(
            jira.closed("DEMO", "not a key"),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn a_comment_is_posted_in_document_format() {
        let (mut jira, sent) = jira();
        jira.comment("DEMO", "DEMO-41", "merged\n\nin #5")
            .expect("posted");
        let sent = sent.lock().expect("lock");
        let r = sent.last().expect("a request");
        assert_eq!(
            (r.method, r.path.as_str()),
            ("POST", "/rest/api/3/issue/DEMO-41/comment")
        );
        let body: Value = serde_json::from_str(r.body.as_deref().expect("body")).expect("json");
        assert_eq!(body["body"]["type"], "doc");
        assert_eq!(body["body"]["content"].as_array().map(Vec::len), Some(2));
        assert_eq!(body["body"]["content"][1]["content"][0]["text"], "in #5");
    }

    #[test]
    fn close_takes_the_transition_that_leads_to_done() {
        let (mut jira, sent) = jira();
        jira.close("DEMO", "DEMO-41").expect("closed");
        let sent = sent.lock().expect("lock");
        let r = sent.last().expect("a request");
        assert_eq!(
            (r.method, r.path.as_str()),
            ("POST", "/rest/api/3/issue/DEMO-41/transitions")
        );
        assert_eq!(r.body.as_deref(), Some(r#"{"transition":{"id":"31"}}"#));
    }

    #[test]
    fn closing_a_done_issue_sends_nothing_more() {
        let (mut jira, sent) = jira();
        jira.close("DEMO", "DEMO-99").expect("already done");
        assert!(sent.lock().expect("lock").iter().all(|r| r.method == "GET"));
    }

    #[test]
    fn an_issue_with_no_done_transition_names_the_ones_it_has() {
        let mut jira = Jira::with(Box::new(Recorded {
            no_done_transition: true,
            ..Recorded::default()
        }));
        match jira.close("DEMO", "DEMO-41") {
            Err(TrackerError::Other(e)) => assert!(e.contains("Start"), "{e}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reopen_takes_the_first_transition_out_of_done() {
        let (mut jira, sent) = jira();
        jira.reopen("DEMO", "DEMO-99").expect("reopened");
        let sent = sent.lock().expect("lock");
        let r = sent.last().expect("a request");
        assert_eq!(
            (r.method, r.path.as_str()),
            ("POST", "/rest/api/3/issue/DEMO-99/transitions")
        );
        assert_eq!(r.body.as_deref(), Some(r#"{"transition":{"id":"41"}}"#));
    }

    #[test]
    fn reopening_an_open_issue_sends_nothing_more() {
        let (mut jira, sent) = jira();
        jira.reopen("DEMO", "DEMO-41").expect("already open");
        assert!(sent.lock().expect("lock").iter().all(|r| r.method == "GET"));
    }

    #[test]
    fn an_issue_with_no_way_out_of_done_names_the_transitions_it_has() {
        let mut jira = Jira::with(Box::new(Recorded {
            no_way_out_of_done: true,
            ..Recorded::default()
        }));
        match jira.reopen("DEMO", "DEMO-99") {
            Err(TrackerError::Other(e)) => assert_eq!(
                e,
                "DEMO-99 has no transition out of a Done status; its transitions are: Archive"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn statuses_map_to_errors() {
        struct Fixed(u16);
        impl Transport for Fixed {
            fn send(&mut self, _: &Request) -> Result<Reply, TrackerError> {
                reply(self.0, r#"{"errorMessages":["no"]}"#)
            }
        }
        let call = |status| Jira::with(Box::new(Fixed(status))).closed("DEMO", "DEMO-1");
        assert!(matches!(call(401), Err(TrackerError::Denied(_))));
        assert!(matches!(call(403), Err(TrackerError::Denied(_))));
        assert!(matches!(call(404), Err(TrackerError::NotFound(_))));
        assert!(matches!(call(500), Err(TrackerError::Other(_))));
    }

    fn env(pairs: &[(&str, &str)]) -> Curl {
        let map: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Curl::with_env(Box::new(move |name| {
            map.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
        }))
    }

    fn get() -> Request {
        Request {
            method: "GET",
            path: "/rest/api/3/myself".into(),
            body: None,
        }
    }

    #[test]
    fn runs_nothing_in_the_sandbox() {
        let mut curl = env(&[
            ("TEMET_WORK_SANDBOX", "1"),
            ("JIRA_URL", "https://x.invalid"),
            ("JIRA_USER", "a@example.com"),
            ("JIRA_TOKEN", "t"),
        ]);
        match curl.send(&get()) {
            Err(TrackerError::Other(e)) => assert!(e.contains("TEMET_WORK_SANDBOX"), "{e}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_missing_variable_is_denied_and_named() {
        for missing in ["JIRA_URL", "JIRA_USER", "JIRA_TOKEN"] {
            let all = [
                ("JIRA_URL", "https://x.invalid"),
                ("JIRA_USER", "a@example.com"),
                ("JIRA_TOKEN", "t"),
            ];
            let present: Vec<_> = all.iter().copied().filter(|(k, _)| *k != missing).collect();
            match env(&present).send(&get()) {
                Err(TrackerError::Denied(e)) => assert!(e.contains(missing), "{e}"),
                other => panic!("{missing}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_site_without_https_is_denied() {
        let mut curl = env(&[
            ("JIRA_URL", "http://x.invalid"),
            ("JIRA_USER", "a@example.com"),
            ("JIRA_TOKEN", "t"),
        ]);
        assert!(matches!(curl.send(&get()), Err(TrackerError::Denied(_))));
    }

    #[test]
    fn quotes_for_a_curl_config() {
        assert_eq!(quote("a\"b\\c\n"), r#""a\"b\\c\n""#);
    }
}
