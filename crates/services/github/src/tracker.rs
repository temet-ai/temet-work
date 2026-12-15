//! GitHub issues and milestones, through GitHub's REST API with temet-work's own
//! client ([`crate::rest`]). A project's `webhook_channel` says when to sync it
//! ([`Deliveries`]); in the sandbox it calls nothing.

use std::sync::Arc;

use crate::rest::{GITHUB, Kind, web_host};
use crate::{Api, Channels};
use ::tracker::{
    Call, Channel, Draft, Heard, TextFrom, TrackedIssue, TrackedMilestone, Tracker, TrackerError,
    Wake, is_date,
};
use serde_json::{Value, json};

/// The most open issues read from one repository.
const LIMIT: usize = 1000;

/// GitHub's REST API as the tracker calls it, with its answers in the
/// tracker's errors.
struct Calls(Arc<Api>);

impl Calls {
    async fn all(
        &self,
        route: &str,
        query: &[(&str, &str)],
        most: usize,
    ) -> Result<Vec<Value>, TrackerError> {
        let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let route = format!("{route}?{}", query.join("&"));
        self.0.list(&route, None, most).await.map_err(error)
    }

    async fn get(&self, route: &str) -> Result<Value, TrackerError> {
        self.0.get(route).await.map_err(error)
    }

    async fn post(&self, route: &str, body: &Value) -> Result<Value, TrackerError> {
        self.0.post(route, body).await.map_err(error)
    }

    async fn patch(&self, route: &str, body: &Value) -> Result<Value, TrackerError> {
        self.0.patch(route, body).await.map_err(error)
    }

    async fn graphql(&self, query: &str, variables: &Value) -> Result<Value, TrackerError> {
        self.0.graphql(query, variables).await.map_err(error)
    }
}

/// What GitHub's answer means for the tracker: no such repository or issue,
/// not allowed, or anything else, with GitHub's message and status.
fn error(e: crate::rest::Error) -> TrackerError {
    let why = e.to_string();
    match e.kind {
        Kind::NotFound => TrackerError::NotFound(why),
        Kind::Denied => TrackerError::Denied(why),
        _ => TrackerError::Other(why),
    }
}

/// The GitHub service.
pub struct GitHub {
    #[cfg(feature = "mirror")]
    listings: Option<Arc<dyn crate::Listings>>,
    /// The API, or why there is none, as in the sandbox.
    api: Result<Calls, String>,
    /// The host the web addresses name.
    host: String,
    /// Where it hears that a project changed; none follows no channel.
    deliveries: Option<Arc<Deliveries>>,
}

impl Default for GitHub {
    /// GitHub as the daemon's environment names it, with its channels
    /// ([`crate::GitHub::from_env`]). In the sandbox it calls nothing.
    fn default() -> Self {
        crate::GitHub::from_env().tracker()
    }
}

impl GitHub {
    #[cfg(feature = "mirror")]
    pub(super) fn listings(mut self, listings: Arc<dyn crate::Listings>) -> Self {
        self.listings = Some(listings);
        self
    }

    /// A GitHub tracker that calls `api`, whose web addresses are on github.com,
    /// and that follows no channel.
    pub fn with(api: Api) -> Self {
        Self::on(Ok(Arc::new(api)), None)
    }

    /// A GitHub tracker that calls `api`, or says why it cannot, following
    /// channels on `channels` when given, with web addresses on github.com.
    pub fn on(api: Result<Arc<Api>, String>, channels: Option<Arc<Channels>>) -> Self {
        Self {
            #[cfg(feature = "mirror")]
            listings: None,
            api: api.map(Calls),
            host: GITHUB.into(),
            deliveries: channels.map(|c| Arc::new(Deliveries(c))),
        }
    }

    /// The same tracker, following each project's channel on `channels`.
    #[must_use]
    pub fn channels(mut self, channels: Arc<Channels>) -> Self {
        self.deliveries = Some(Arc::new(Deliveries(channels)));
        self
    }

    /// The same tracker with web addresses on `host`, such as a GitHub
    /// Enterprise server: a name, or an address whose scheme is dropped. An
    /// empty one leaves it as it was.
    pub fn host(mut self, host: &str) -> Self {
        if !host.trim().is_empty() {
            self.host = web_host(host);
        }
        self
    }

    fn api(&self) -> Result<&Calls, TrackerError> {
        self.api
            .as_ref()
            .map_err(|why| TrackerError::Other(why.clone()))
    }
}

fn timestamp(value: &Value) -> Option<u64> {
    value
        .as_str()?
        .parse::<jiff::Timestamp>()
        .ok()?
        .as_millisecond()
        .try_into()
        .ok()
}

/// An issue as GitHub's REST API lists it, with what it is blocked by left for
/// [`blocked_by`] to fill; `None` for a pull request, which the same list holds.
fn issue_of(i: &Value) -> Option<TrackedIssue> {
    if i.get("pull_request").is_some() {
        return None;
    }
    let number = i.get("number")?.as_u64()?;
    let body = i
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some(TrackedIssue {
        meta: Some(tracker::IssueMeta {
            labels: i["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| {
                    Some(tracker::Label {
                        name: l["name"].as_str()?.into(),
                        colour: l["color"].as_str().unwrap_or_default().into(),
                    })
                })
                .collect(),
            assignees: i["assignees"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["login"].as_str().map(String::from))
                .collect(),
            author: i
                .pointer("/user/login")
                .and_then(Value::as_str)
                .map(String::from),
            opened_ms: timestamp(&i["created_at"]),
            closed_ms: timestamp(&i["closed_at"]),
            comments: i["comments"].as_u64(),
        }),
        key: number.to_string(),
        title: i
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        depends_on: Vec::new(),
        body,
        milestone: i
            .pointer("/milestone/title")
            .and_then(Value::as_str)
            .map(String::from),
        order: number,
        from_outside: !matches!(
            i["author_association"].as_str(),
            Some("OWNER" | "MEMBER" | "COLLABORATOR")
        ),
        closed: i.get("state").and_then(Value::as_str) == Some("closed"),
    })
}

/// The issues GitHub links `issue` of `project` as blocked by, as keys: the number
/// of one of `project`'s own, `owner/repo#N` for another repository's. Asked for
/// only when the issue's summary counts any.
async fn blocked_by(
    api: &Calls,
    project: &str,
    issue: &Value,
) -> Result<Vec<String>, TrackerError> {
    let linked = issue
        .pointer("/issue_dependencies_summary/total_blocked_by")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let Some(number) = issue
        .get("number")
        .and_then(Value::as_u64)
        .filter(|_| linked > 0)
    else {
        return Ok(Vec::new());
    };
    Ok(blocked_by_list(api, project, &number.to_string())
        .await?
        .iter()
        .filter_map(|b| blocker_key(project, b))
        .collect())
}

/// The issues GitHub links issue `key` of `project` as blocked by, as it gives
/// them.
async fn blocked_by_list(
    api: &Calls,
    project: &str,
    key: &str,
) -> Result<Vec<Value>, TrackerError> {
    let route = format!("/repos/{project}/issues/{key}/dependencies/blocked_by");
    api.all(&route, &[("per_page", "100")], usize::MAX).await
}

/// The key of a blocking issue as GitHub gives it, by its repository.
fn blocker_key(project: &str, blocker: &Value) -> Option<String> {
    let number = blocker.get("number")?.as_u64()?;
    let url = blocker.get("repository_url")?.as_str()?;
    let mut tail = url.rsplit('/');
    let (name, owner) = (tail.next()?, tail.next()?);
    let repo = format!("{owner}/{name}");
    Some(if repo.eq_ignore_ascii_case(project) {
        number.to_string()
    } else {
        format!("{repo}#{number}")
    })
}

/// An issue's text and its edit history, which GitHub's REST API does not
/// give. Each edit's `diff` holds the whole text after that edit; the oldest,
/// made as the issue was filed, holds its first text.
const TEXT_AT: &str = "query($owner: String!, $name: String!, $number: Int!) { \
     repository(owner: $owner, name: $name) { issue(number: $number) { \
     body userContentEdits(first: 100) { totalCount nodes { editedAt diff } } } } }";

/// An issue's text as it stood at `at_ms`, from the issue as [`TEXT_AT`] reads it,
/// labelled [`TextFrom::Merge`]; or its text now, labelled [`TextFrom::Now`], when the
/// history cannot say.
fn text_at_time(issue: &Value, at_ms: u64) -> (String, TextFrom) {
    let body = issue
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(edits) = issue.get("userContentEdits").filter(|e| e.is_object()) else {
        return (body, TextFrom::Now);
    };
    let nodes = edits
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let total = edits.get("totalCount").and_then(Value::as_u64).unwrap_or(0);
    if at_ms == 0 || total > nodes.len() as u64 {
        return (body, TextFrom::Now);
    }
    let mut timed = Vec::with_capacity(nodes.len());
    for edit in nodes.iter().rev() {
        let Some(at) = edit
            .get("editedAt")
            .and_then(Value::as_str)
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .and_then(|t| u64::try_from(t.as_millisecond()).ok())
        else {
            return (body, TextFrom::Now);
        };
        timed.push((at, edit.get("diff").and_then(Value::as_str)));
    }
    timed.sort_by_key(|(at, _)| *at);
    if timed.iter().all(|(at, _)| *at <= at_ms) {
        return (body, TextFrom::Merge);
    }
    match timed.iter().rev().find(|(at, _)| *at <= at_ms) {
        Some((_, Some(text))) => ((*text).to_string(), TextFrom::Merge),
        _ => (body, TextFrom::Now),
    }
}

/// Why GitHub's GraphQL API gave no issue: `NotFound` for no such repository
/// or issue (a pull request's number among them), as its first error says.
fn graphql_error(answer: &Value, project: &str, key: &str) -> TrackerError {
    let first = answer.pointer("/errors/0");
    let message = first
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map_or_else(
            || format!("GitHub gave no issue {key} of {project}"),
            String::from,
        );
    match first.and_then(|e| e.get("type")).and_then(Value::as_str) {
        Some("NOT_FOUND") => TrackerError::NotFound(message),
        Some("FORBIDDEN") => TrackerError::Denied(message),
        _ => TrackerError::Other(message),
    }
}

/// A milestone as GitHub's REST API lists it.
fn milestone_of(m: &Value) -> TrackedMilestone {
    TrackedMilestone {
        title: m
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        open: m.get("open_issues").and_then(Value::as_u64).unwrap_or(0),
        due: m
            .get("due_on")
            .and_then(Value::as_str)
            .and_then(|d| d.get(..10))
            .filter(|d| is_date(d))
            .map(String::from),
        number: m.get("number").and_then(Value::as_u64),
    }
}

/// A repository's webhook deliveries, as the tracker part hears them: an `issues`,
/// `issue_dependencies`, `milestone` or `label` delivery says to sync.
pub struct Deliveries(Arc<Channels>);

/// The name the tracker follows a channel under.
const WHO: crate::channel::Who = "tracker";

/// The events that change what a sync reads. GitHub sends a blocked-by link
/// added or removed as `issue_dependencies`, not as `issues`.
pub const EVENTS: [&str; 4] = ["issues", "issue_dependencies", "milestone", "label"];

/// Whether a delivery of `event` changes what a sync reads.
fn syncs_on(event: &str) -> bool {
    EVENTS.contains(&event)
}

fn ticket_change(d: crate::channel::Delivery) -> Option<::tracker::feed::IssueNotice> {
    use ::tracker::feed::{Delivery, IssueNotice};
    if d.event != "issues" {
        return None;
    }
    let item = d.change?;
    if item["kind"] == "unlabelled" {
        return Some(IssueNotice::Removed {
            id: d.id,
            number: item["number"].as_str()?.into(),
            label: item["label"].as_str()?.into(),
        });
    }
    Some(IssueNotice::Change(Delivery {
        id: d.id,
        detail: serde_json::from_value(item).ok()?,
    }))
}

impl Channel for Deliveries {
    fn follow(&self, project: &str, url: &str) {
        self.0.follow(WHO, project, url);
    }

    fn take(&self, project: &str) -> Heard {
        let news = self.0.take(WHO, project);
        Heard {
            connected: news.connected,
            connects: news.connects,
            changed: news.deliveries.iter().any(|d| syncs_on(&d.event)),
            changes: news
                .deliveries
                .into_iter()
                .filter_map(ticket_change)
                .collect(),
            refused: news.refused,
        }
    }

    fn wake_with(&self, wake: Wake) {
        self.0.wake_with(WHO, move || wake.wake());
    }

    fn reports(&self, project: &str) -> bool {
        self.0.reports(WHO, project)
    }
}

impl Tracker for GitHub {
    fn held_until_ms(&self) -> Option<u64> {
        self.api.as_ref().ok()?.0.held_until_ms()
    }

    fn changes(&self) -> ::tracker::feed::Offers {
        ::tracker::feed::Offers {
            reads: ::tracker::feed::ISSUES,
            channel: ::tracker::feed::ISSUES,
        }
    }
    fn id(&self) -> &'static str {
        "github"
    }

    /// The answers of GitHub's API kept with their ETags, the code host's
    /// among them ([`crate::Api::take_kept`]).
    fn kept(&self) -> Vec<(String, Option<String>)> {
        self.api
            .as_ref()
            .map(|c| c.0.take_kept())
            .unwrap_or_default()
    }

    fn seed(&self, kept: &[(String, String)]) {
        if let Ok(c) = &self.api {
            c.0.seed(kept);
        }
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.deliveries.clone().map(|d| d as Arc<dyn Channel>)
    }

    fn issues<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedIssue>> {
        Box::pin(async move {
            let listed = self
                .api()?
                .all(
                    &format!("/repos/{project}/issues"),
                    &[("state", "open"), ("per_page", "100")],
                    LIMIT,
                )
                .await?;
            if listed.len() >= LIMIT {
                return Err(TrackerError::Other(format!(
                    "{project} has {LIMIT} or more open issues and pull requests; temet-work \
                     reads at most {LIMIT}"
                )));
            }
            let api = self.api()?;
            let mut out = Vec::new();
            for i in &listed {
                if let Some(mut issue) = issue_of(i) {
                    issue.depends_on = blocked_by(api, project, i).await?;
                    out.push(issue);
                }
            }
            #[cfg(feature = "mirror")]
            if let Some(sink) = &self.listings {
                sink.issues(project, &listed);
            }
            Ok(out)
        })
    }

    fn milestones<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedMilestone>> {
        Box::pin(async move {
            let listed = self
                .api()?
                .all(
                    &format!("/repos/{project}/milestones"),
                    &[("state", "open"), ("per_page", "100")],
                    usize::MAX,
                )
                .await?;
            #[cfg(feature = "mirror")]
            if let Some(sink) = &self.listings {
                sink.milestones(project, &listed);
            }
            Ok(listed.iter().map(milestone_of).collect())
        })
    }

    fn address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/issues", self.host))
    }

    fn issue_address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/issues/{{}}", self.host))
    }

    fn closed<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, bool> {
        Box::pin(async move {
            let issue = self
                .api()?
                .get(&format!("/repos/{project}/issues/{key}"))
                .await?;
            match issue.get("state").and_then(Value::as_str) {
                Some("closed") => Ok(true),
                Some(_) => Ok(false),
                None => Err(TrackerError::Other(format!(
                    "GitHub gave no state for issue {key} of {project}"
                ))),
            }
        })
    }

    fn issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, Option<TrackedIssue>> {
        Box::pin(async move {
            let api = self.api()?;
            let issue = api.get(&format!("/repos/{project}/issues/{key}")).await?;
            let Some(mut read) = issue_of(&issue) else {
                return Ok(None);
            };
            read.depends_on = blocked_by(api, project, &issue).await?;
            Ok(Some(read))
        })
    }

    /// Read from the issue's edit history through GitHub's GraphQL API, which
    /// keeps the whole text after each edit ([`text_at_time`]).
    fn issue_text_at<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        at_ms: u64,
    ) -> Call<'a, (String, TextFrom)> {
        Box::pin(async move {
            let (owner, name) = project.split_once('/').ok_or_else(|| {
                TrackerError::NotFound(format!("{project} is not named as owner/repo"))
            })?;
            let number: u64 = key.parse().map_err(|_| {
                TrackerError::NotFound(format!("{key} is not an issue number of {project}"))
            })?;
            let answer = self
                .api()?
                .graphql(
                    TEXT_AT,
                    &json!({ "owner": owner, "name": name, "number": number }),
                )
                .await?;
            match answer.pointer("/data/repository/issue") {
                Some(issue) if issue.is_object() => Ok(text_at_time(issue, at_ms)),
                _ => Err(graphql_error(&answer, project, key)),
            }
        })
    }

    fn comment<'a>(&'a self, project: &'a str, key: &'a str, text: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .post(
                    &format!("/repos/{project}/issues/{key}/comments"),
                    &json!({ "body": text }),
                )
                .await
                .map(|_| ())
        })
    }

    fn post_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        Box::pin(async move {
            crate::conversation::post(&self.api()?.0, project, key, false, text)
                .await
                .map_err(error)
        })
    }

    fn find_comments<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<::tracker::Comment>> {
        Box::pin(async move {
            crate::conversation::find(&self.api()?.0, project, key, marker, id)
                .await
                .map_err(error)
        })
    }

    fn edit_comment<'a>(
        &'a self,
        project: &'a str,
        _key: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        Box::pin(async move {
            crate::conversation::edit(&self.api()?.0, project, id, text)
                .await
                .map_err(error)
        })
    }

    fn recent<'a>(&'a self, project: &'a str, since_ms: u64) -> Call<'a, ::tracker::Recent> {
        Box::pin(async move {
            crate::conversation::recent(&self.api()?.0, project, false, since_ms)
                .await
                .map_err(error)
        })
    }

    /// Closes an issue. Closing an issue already closed is not an error.
    fn close<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({ "state": "closed" }),
                )
                .await
                .map(|_| ())
        })
    }

    /// Reopening an issue already open, as one a person reopened first, is not
    /// an error.
    fn reopen<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({ "state": "open" }),
                )
                .await
                .map(|_| ())
        })
    }

    fn retitle<'a>(&'a self, project: &'a str, key: &'a str, title: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({ "title": title }),
                )
                .await
                .map(|_| ())
        })
    }

    fn links(&self) -> bool {
        true
    }

    /// Links an issue as blocked by another, reading the blocking issue first for its
    /// numeric id. A link GitHub already has is not an error.
    fn block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.plan_block(project, key, on).await.map(|_| ()) })
    }
    fn add_labels<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        labels: &'a [String],
    ) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .post(
                    &format!("/repos/{project}/issues/{key}/labels"),
                    &json!({"labels":labels}),
                )
                .await
                .map(|_| ())
        })
    }
    fn edit_lines<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        document: &'a tracker::Document,
        edit: &'a tracker::LineEdit,
    ) -> Call<'a, ()> {
        Box::pin(async move {
            let body = edit.apply(&document.issue.body)?;
            if body == document.issue.body {
                return Ok(());
            }
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({"body":body}),
                )
                .await
                .map(|_| ())
        })
    }
    fn unblock<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            let api = self.api()?;
            let (repo, number) = on.split_once('#').unwrap_or((project, on));
            let blocking = api.get(&format!("/repos/{repo}/issues/{number}")).await?;
            let id = blocking["id"]
                .as_u64()
                .ok_or_else(|| TrackerError::Other(format!("missing id for {on}")))?;
            let route = format!("/repos/{project}/issues/{key}/dependencies/blocked_by/{id}");
            match api.0.delete(&route).await {
                Ok(_) => Ok(()),
                Err(e)
                    if e.status == Some(404)
                        && !blocked_by_list(api, project, key)
                            .await?
                            .iter()
                            .any(|b| b["id"] == id) =>
                {
                    Ok(())
                }
                Err(e) => Err(error(e)),
            }
        })
    }
    fn plan_block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, bool> {
        Box::pin(async move {
            let api = self.api()?;
            let (repo, number) = on.split_once('#').unwrap_or((project, on));
            let blocking = api.get(&format!("/repos/{repo}/issues/{number}")).await?;
            let id = blocking.get("id").and_then(Value::as_u64).ok_or_else(|| {
                TrackerError::Other(format!("GitHub named no id for issue {number} of {repo}"))
            })?;
            let posted = api
                .0
                .post(
                    &format!("/repos/{project}/issues/{key}/dependencies/blocked_by"),
                    &json!({ "issue_id": id }),
                )
                .await;
            match posted {
                Ok(_) => Ok(true),
                Err(e) if e.status == Some(422) => {
                    let listed = blocked_by_list(api, project, key).await?;
                    if listed
                        .iter()
                        .any(|b| b.get("id").and_then(Value::as_u64) == Some(id))
                    {
                        Ok(false)
                    } else {
                        Err(error(e))
                    }
                }
                Err(e) => Err(error(e)),
            }
        })
    }

    fn create<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
    ) -> Call<'a, TrackedIssue> {
        self.create_labelled(project, title, body, milestone, &[])
    }

    fn sets_labels(&self) -> bool {
        true
    }

    fn create_labelled<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
        labels: &'a [String],
    ) -> Call<'a, TrackedIssue> {
        Box::pin(async move {
            let api = self.api()?;
            let mut issue = json!({ "title": title, "body": body });
            if !labels.is_empty() {
                issue["labels"] = json!(labels);
            }
            if let Some(m) = milestone {
                let listed = api
                    .all(
                        &format!("/repos/{project}/milestones"),
                        &[("state", "all"), ("per_page", "100")],
                        usize::MAX,
                    )
                    .await?;
                let number = listed
                    .iter()
                    .find(|l| l.get("title").and_then(Value::as_str) == Some(m))
                    .and_then(|l| l.get("number").and_then(Value::as_u64))
                    .ok_or_else(|| {
                        TrackerError::NotFound(format!("no milestone {m} in {project}"))
                    })?;
                issue["milestone"] = number.into();
            }
            let filed = api
                .post(&format!("/repos/{project}/issues"), &issue)
                .await?;
            let number = filed.get("number").and_then(Value::as_u64).ok_or_else(|| {
                TrackerError::Other("GitHub named no number for the new issue".into())
            })?;
            Ok(TrackedIssue {
                meta: None,
                key: number.to_string(),
                title: title.to_string(),
                body: body.to_string(),
                milestone: milestone.map(String::from),
                depends_on: Vec::new(),
                order: number,
                from_outside: false,
                closed: false,
            })
        })
    }

    /// One POST with the milestone's number. The answer has the labels and milestone GitHub set,
    /// which it leaves out for a token that may not set them.
    fn open<'a>(&'a self, project: &'a str, draft: &'a Draft) -> Call<'a, TrackedIssue> {
        Box::pin(async move {
            let mut issue = json!({ "title": draft.title, "body": draft.body });
            if !draft.labels.is_empty() {
                issue["labels"] = json!(draft.labels);
            }
            if let Some(m) = &draft.milestone {
                let number = m.number.ok_or_else(|| {
                    TrackerError::NotFound(format!("a number for milestone {}", m.title))
                })?;
                issue["milestone"] = number.into();
            }
            let filed = self
                .api()?
                .post(&format!("/repos/{project}/issues"), &issue)
                .await?;
            let made = issue_of(&filed).ok_or_else(|| {
                TrackerError::Other("GitHub named no number for the new issue".into())
            })?;
            Ok(TrackedIssue {
                from_outside: false,
                ..made
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Issues as Fake;
    use crate::wait;

    #[test]
    fn an_issue_is_on_github_by_its_number() {
        let fake = Fake::new();
        let gh = fake.github().host("git.example.com");
        let template = gh.issue_address("ankh-morpork/watch").expect("a template");
        assert_eq!(
            template,
            "https://git.example.com/ankh-morpork/watch/issues/{}"
        );
        assert_eq!(
            template.replace("{}", "12"),
            "https://git.example.com/ankh-morpork/watch/issues/12"
        );
    }

    #[test]
    fn a_milestones_due_date_is_the_day_of_github_due_on_and_none_without_one() {
        let due = |listed: Value| -> Vec<(String, Option<String>)> {
            listed
                .as_array()
                .expect("a list")
                .iter()
                .map(milestone_of)
                .map(|m| (m.title, m.due))
                .collect()
        };
        assert_eq!(
            due(
                serde_json::from_str(include_str!("../tests/fixtures/radar-milestones-rest.json"))
                    .expect("recorded")
            ),
            [("Slack sign-in rework".to_string(), None)]
        );
        assert_eq!(
            due(json!([
                { "title": "The Clacks", "open_issues": 3, "due_on": "2026-12-12T08:00:00Z" },
                { "title": "Snuff", "open_issues": 1, "due_on": null },
            ])),
            [
                ("The Clacks".to_string(), Some("2026-12-12".to_string())),
                ("Snuff".to_string(), None)
            ]
        );
    }

    #[test]
    fn the_issues_address_is_on_github_or_the_host_gh_host_names() {
        let fake = Fake::new();
        assert_eq!(
            fake.github().address("ankh-morpork/watch").as_deref(),
            Some("https://github.com/ankh-morpork/watch/issues")
        );
        for host in ["git.example.com", "https://git.example.com/"] {
            assert_eq!(
                fake.github()
                    .host(host)
                    .address("ankh-morpork/watch")
                    .as_deref(),
                Some("https://git.example.com/ankh-morpork/watch/issues")
            );
        }
        assert_eq!(
            fake.github()
                .host("")
                .address("ankh-morpork/watch")
                .as_deref(),
            Some("https://github.com/ankh-morpork/watch/issues")
        );
    }

    #[test]
    fn reads_number_title_milestone_order_and_whether_an_issue_is_from_outside() {
        let fake = Fake::new();
        let issues = wait(fake.github().issues("temet-ai/radar")).expect("recorded issues");
        let first = issues.iter().find(|i| i.key == "44").expect("issue 44");
        assert_eq!(first.milestone.as_deref(), Some("Slack sign-in rework"));
        assert_eq!(first.order, 44);
        assert!(issues.iter().any(|i| i.milestone.is_none()));
        let outside: Vec<_> = issues
            .iter()
            .filter(|i| i.from_outside)
            .map(|i| i.key.as_str())
            .collect();
        assert_eq!(outside, ["19"]);
        assert_eq!(fake.seen().len(), 1);
        for (association, outside) in [
            ("MEMBER", false),
            ("COLLABORATOR", false),
            ("CONTRIBUTOR", true),
            ("UNKNOWN", true),
        ] {
            let issue = issue_of(&json!({"number": 12, "author_association": association}))
                .expect("an issue");
            assert_eq!(issue.from_outside, outside, "{association}");
        }
    }

    #[test]
    fn a_pull_request_in_the_issues_list_is_not_an_issue() {
        let fake = Fake::new();
        fake.state.lock().expect("state").issues.push(json!({
            "number": 46, "title": "Mend the clock", "body": "", "state": "open",
            "milestone": null, "pull_request": {},
        }));
        let issues = wait(fake.github().issues("temet-ai/radar")).expect("issues");
        assert!(issues.iter().all(|i| i.key != "46"), "{issues:?}");
        assert_eq!(issues.len(), 5);
    }

    #[test]
    fn a_second_read_of_an_unchanged_list_is_conditional_and_answered_304() {
        let fake = Fake::new();
        let gh = fake.github();
        let first = wait(gh.issues("temet-ai/radar")).expect("first read");
        let again = wait(gh.issues("temet-ai/radar")).expect("second read");
        assert_eq!(
            first, again,
            "the same issues, from what the first read kept"
        );
        let reads: Vec<(bool, u16)> = fake
            .seen()
            .iter()
            .filter(|s| s.method == "GET")
            .map(|s| (s.conditional, s.status))
            .collect();
        assert_eq!(reads, [(false, 200), (true, 304)]);
    }

    /// What one daemon's API kept, given to another's, makes the other's first
    /// read conditional, and the answer it kept stands for a 304.
    #[test]
    fn an_api_seeded_with_what_another_kept_reads_with_its_etag() {
        let fake = Fake::new();
        let first = fake.github();
        let issues = wait(first.issues("temet-ai/radar")).expect("first read");
        let kept: Vec<(String, String)> = Tracker::kept(&first)
            .into_iter()
            .filter_map(|(url, body)| Some((url, body?)))
            .collect();
        assert!(!kept.is_empty());
        assert!(Tracker::kept(&first).is_empty(), "each is given once");
        let taking = fake.github();
        Tracker::seed(&taking, &kept);
        assert_eq!(wait(taking.issues("temet-ai/radar")).expect("read"), issues);
        let reads: Vec<(bool, u16)> = fake
            .seen()
            .iter()
            .filter(|s| s.method == "GET")
            .map(|s| (s.conditional, s.status))
            .collect();
        assert_eq!(reads, [(false, 200), (true, 304)]);
    }

    #[test]
    fn closed_reads_the_issue_and_a_merged_pull_request_counts_as_closed() {
        let fake = Fake::new();
        fake.state.lock().expect("state").issues.push(json!({
            "number": 46, "title": "Mend the clock", "body": "", "state": "closed",
            "milestone": null, "pull_request": {},
        }));
        let gh = fake.github();
        assert_eq!(wait(gh.closed("temet-ai/radar", "46")), Ok(true), "merged");
        assert_eq!(wait(gh.closed("temet-ai/radar", "44")), Ok(false), "open");
        assert!(matches!(
            wait(gh.closed("temet-ai/radar", "999999999")),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn a_blocked_by_link_added_or_removed_syncs_as_an_issue_change_does() {
        for event in ["issues", "issue_dependencies", "milestone", "label"] {
            assert!(syncs_on(event), "{event}");
        }
        for event in ["pull_request", "push", "check_run", "ping"] {
            assert!(!syncs_on(event), "{event}");
        }
    }

    /// The fake, holding issue 12's text and edit history as GitHub's GraphQL API gives
    /// it, from `tests/fixtures/issue-edits-graphql.json`, changed by `edit`.
    fn edited(edit: impl FnOnce(&mut Value)) -> Fake {
        let recorded: Value =
            serde_json::from_str(include_str!("../tests/fixtures/issue-edits-graphql.json"))
                .expect("recorded");
        let mut issue = recorded["data"]["repository"]["issue"].clone();
        edit(&mut issue);
        let fake = Fake::new();
        fake.state.lock().expect("state").edits.insert(12, issue);
        fake
    }

    /// A time as GitHub gives one, in milliseconds since 1970.
    fn ms(at: &str) -> u64 {
        let at: jiff::Timestamp = at.parse().expect("a time");
        u64::try_from(at.as_millisecond()).expect("after 1970")
    }

    const FILED: &str = "Wind the clock.";
    const TWELVE: &str = "Wind the clock in the Watch House.\nDone when it strikes twelve.";
    const THIRTEEN: &str = "Wind the clock in the Watch House.\nDone when it strikes thirteen.";

    #[test]
    fn the_text_at_a_merge_is_the_last_edit_made_by_then() {
        let fake = edited(|_| {});
        let gh = fake.github();
        let at =
            |time: &str| wait(gh.issue_text_at("temet-ai/radar", "12", ms(time))).expect("read");
        let merge = |text: &str| (text.to_string(), TextFrom::Merge);
        assert_eq!(
            at("2026-12-05T12:00:00Z"),
            merge(TWELVE),
            "between two edits"
        );
        assert_eq!(
            at("2026-12-05T10:00:51Z"),
            merge(TWELVE),
            "as an edit was made"
        );
        assert_eq!(
            at("2026-12-05T09:50:00Z"),
            merge(FILED),
            "before any edit after filing"
        );
        assert_eq!(
            at("2026-12-06T08:00:00Z"),
            merge(THIRTEEN),
            "after every edit"
        );
        assert_eq!(
            at("2026-12-05T09:00:00Z"),
            (THIRTEEN.to_string(), TextFrom::Now),
            "before the history starts, it cannot say"
        );
        let asked = &fake.seen()[0];
        assert_eq!(
            (asked.method.as_str(), asked.path.as_str()),
            ("POST", "/graphql")
        );
        assert_eq!(
            asked.body["variables"],
            json!({ "owner": "temet-ai", "name": "radar", "number": 12 })
        );
    }

    #[test]
    fn an_issue_never_edited_had_its_text_now_at_the_merge() {
        let fake = edited(|issue| {
            issue["userContentEdits"] = json!({ "totalCount": 0, "nodes": [] });
        });
        assert_eq!(
            wait(
                fake.github()
                    .issue_text_at("temet-ai/radar", "12", ms("2026-12-05T12:00:00Z"))
            ),
            Ok((THIRTEEN.to_string(), TextFrom::Merge))
        );
    }

    #[test]
    fn with_no_merge_time_or_more_edits_than_were_read_the_text_is_the_one_now() {
        let now = Ok((THIRTEEN.to_string(), TextFrom::Now));
        let fake = edited(|_| {});
        assert_eq!(
            wait(fake.github().issue_text_at("temet-ai/radar", "12", 0)),
            now
        );
        let fake = edited(|issue| issue["userContentEdits"]["totalCount"] = 101.into());
        assert_eq!(
            wait(
                fake.github()
                    .issue_text_at("temet-ai/radar", "12", ms("2026-12-05T12:00:00Z"))
            ),
            now
        );
        assert!(matches!(
            wait(fake.github().issue_text_at("temet-ai/radar", "404", 1)),
            Err(TrackerError::NotFound(why)) if why.contains("number of 404")
        ));
    }

    /// A blocking issue as GitHub's blocked-by list gives it.
    fn blocker(repo: &str, number: u64) -> Value {
        json!({
            "number": number,
            "repository_url": format!("https://api.github.com/repos/{repo}"),
        })
    }

    #[test]
    fn an_issue_depends_on_the_issues_github_links_it_as_blocked_by_not_its_text() {
        let fake = Fake::new();
        {
            let mut state = fake.state.lock().expect("state");
            state.issues.push(json!({
                "number": 48, "title": "Oil the clock", "body": "Depends on #9",
                "state": "open", "milestone": null,
            }));
            state.blocked_by.insert(
                48,
                vec![blocker("temet-ai/radar", 44), blocker("ankh/morpork", 7)],
            );
        }
        let gh = fake.github();
        let listed = wait(gh.issues("temet-ai/radar")).expect("listed");
        let oil = listed.iter().find(|i| i.key == "48").expect("listed");
        assert_eq!(oil.depends_on, ["44", "ankh/morpork#7"]);
        let read = wait(gh.issue("temet-ai/radar", "48"))
            .expect("read")
            .expect("an issue");
        assert_eq!(read.depends_on, oil.depends_on);
        let asked: Vec<String> = fake
            .seen()
            .into_iter()
            .filter(|s| s.path.contains("/dependencies/blocked_by"))
            .map(|s| s.path)
            .collect();
        assert_eq!(
            asked,
            [
                "/repos/temet-ai/radar/issues/48/dependencies/blocked_by?per_page=100",
                "/repos/temet-ai/radar/issues/48/dependencies/blocked_by?per_page=100",
            ]
        );
    }

    #[test]
    fn reads_one_issue_closed_or_open_and_a_pull_requests_number_is_none() {
        let fake = Fake::new();
        {
            let mut state = fake.state.lock().expect("state");
            state.issues.push(json!({
                "number": 46, "title": "Mend the clock", "body": "Depends on #9",
                "state": "closed", "milestone": { "title": "Slack sign-in rework" },
            }));
            state
                .blocked_by
                .insert(46, vec![blocker("temet-ai/radar", 44)]);
            state.issues.push(json!({
                "number": 47, "title": "Wind the clock", "body": "", "state": "closed",
                "milestone": null, "pull_request": {},
            }));
        }
        let gh = fake.github();
        let read = wait(gh.issue("temet-ai/radar", "46"))
            .expect("read")
            .expect("an issue");
        assert!(read.from_outside, "no author association");
        assert_eq!(
            (
                read.key.as_str(),
                read.title.as_str(),
                read.closed,
                read.milestone.as_deref(),
                read.depends_on.as_slice()
            ),
            (
                "46",
                "Mend the clock",
                true,
                Some("Slack sign-in rework"),
                ["44".to_string()].as_slice()
            )
        );
        let open = wait(gh.issue("temet-ai/radar", "44"))
            .expect("read")
            .expect("an issue");
        assert!(!open.closed, "open");
        assert_eq!(
            wait(gh.issue("temet-ai/radar", "47")),
            Ok(None),
            "a pull request"
        );
        assert!(matches!(
            wait(gh.issue("temet-ai/radar", "999999999")),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn creates_an_issue_in_its_milestone_by_number_on_recorded_answers() {
        let fake = Fake::new();
        let gh = fake.github();
        assert!(gh.sets_labels());
        let created = wait(gh.create_labelled(
            "temet-ai/radar",
            "Mend the clock",
            "Depends on #44",
            Some("Slack sign-in rework"),
            &["boots".into()],
        ))
        .expect("created");
        assert_eq!(
            (
                created.key.as_str(),
                created.order,
                created.depends_on.as_slice()
            ),
            ("45", 45, [].as_slice())
        );
        let milestone = fake.state.lock().expect("state").milestones[0]["number"].clone();
        let filed = fake
            .seen()
            .into_iter()
            .rfind(|s| s.method == "POST")
            .expect("filed");
        assert_eq!(filed.path, "/repos/temet-ai/radar/issues");
        assert_eq!(
            filed.body,
            json!({ "title": "Mend the clock", "body": "Depends on #44", "milestone": milestone, "labels":["boots"] })
        );
        let before = fake.seen().len();
        let draft = Draft {
            title: "Oil the gate".into(),
            body: "It squeaks.".into(),
            labels: vec!["lamps".into()],
            milestone: Some(tracker::DraftMilestone {
                title: "Slack sign-in rework".into(),
                number: milestone.as_u64(),
            }),
        };
        let opened = wait(gh.open("temet-ai/radar", &draft)).expect("opened");
        assert_eq!(opened.milestone.as_deref(), Some("Slack sign-in rework"));
        assert_eq!(opened.meta.expect("labels").labels[0].name, "lamps");
        let sent = fake.seen().split_off(before);
        assert_eq!(sent.len(), 1, "one request");
        assert_eq!(
            (sent[0].method.as_str(), &sent[0].body),
            (
                "POST",
                &json!({ "title": "Oil the gate", "body": "It squeaks.", "milestone": milestone, "labels":["lamps"] })
            )
        );
        wait(gh.create("temet-ai/radar", "Mend the clock", "", None))
            .expect("created with no milestone");
        assert!(matches!(
            wait(gh.create("temet-ai/radar", "Mend the clock", "", Some("Snuff"))),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn block_posts_the_blocking_issues_id_and_the_issue_then_depends_on_it() {
        let fake = Fake::new();
        fake.state.lock().expect("state").denied.insert(19);
        let gh = fake.github();
        assert_eq!(wait(gh.block("temet-ai/radar", "44", "43")), Ok(()));
        let blocking_id = fake.state.lock().expect("state").issues[1]["id"].clone();
        let posted = fake
            .seen()
            .into_iter()
            .rfind(|s| s.method == "POST")
            .expect("posted");
        assert_eq!(
            (posted.path.as_str(), posted.body),
            (
                "/repos/temet-ai/radar/issues/44/dependencies/blocked_by",
                json!({ "issue_id": blocking_id })
            )
        );
        assert_eq!(
            wait(gh.block("temet-ai/radar", "44", "temet-ai/radar#12")),
            Ok(())
        );
        assert_eq!(wait(gh.block("temet-ai/radar", "44", "43")), Ok(()));
        let statuses: Vec<u16> = fake
            .seen()
            .into_iter()
            .filter(|s| s.method == "POST")
            .map(|s| s.status)
            .collect();
        assert_eq!(statuses, [201, 201, 422]);
        assert!(gh.links());
        let read = wait(gh.issue("temet-ai/radar", "44"))
            .expect("read")
            .expect("an issue");
        assert_eq!(read.depends_on, ["43", "12"]);
        assert!(matches!(
            wait(gh.block("temet-ai/radar", "19", "43")),
            Err(TrackerError::Denied(_))
        ));
        assert!(matches!(
            wait(gh.block("temet-ai/radar", "44", "999999999")),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn reopens_by_state_and_an_issue_already_open_counts_as_reopened() {
        let fake = Fake::new();
        fake.state.lock().expect("state").denied.insert(19);
        let gh = fake.github();
        assert_eq!(wait(gh.reopen("temet-ai/radar", "44")), Ok(()));
        let sent = fake
            .seen()
            .into_iter()
            .rfind(|s| s.method == "PATCH")
            .expect("sent");
        assert_eq!(
            (sent.path.as_str(), sent.body),
            (
                "/repos/temet-ai/radar/issues/44",
                json!({ "state": "open" })
            )
        );
        assert_eq!(
            wait(gh.reopen("temet-ai/radar", "12")),
            Ok(()),
            "already open"
        );
        assert!(matches!(
            wait(gh.reopen("temet-ai/radar", "19")),
            Err(TrackerError::Denied(_))
        ));
    }

    #[test]
    fn retitles_with_a_patch_of_the_title_and_lists_the_new_title_on_recorded_answers() {
        let fake = Fake::new();
        let gh = fake.github();
        assert_eq!(
            wait(gh.retitle("temet-ai/radar", "44", "Contract check: a new title")),
            Ok(())
        );
        assert!(
            wait(gh.issues("temet-ai/radar"))
                .expect("issues")
                .iter()
                .any(|i| i.key == "44" && i.title == "Contract check: a new title")
        );
        assert_eq!(wait(gh.close("temet-ai/radar", "44")), Ok(()));
        assert_eq!(wait(gh.reopen("temet-ai/radar", "44")), Ok(()));
        let first = fake
            .seen()
            .into_iter()
            .find(|s| s.method == "PATCH")
            .expect("sent");
        assert_eq!(
            (first.path.as_str(), first.body),
            (
                "/repos/temet-ai/radar/issues/44",
                json!({ "title": "Contract check: a new title" })
            )
        );
        assert!(
            fake.seen()
                .iter()
                .filter(|s| s.method != "GET")
                .all(|s| !s.conditional),
            "a write carries no ETag"
        );
        assert!(matches!(
            wait(gh.retitle("temet-ai/radar", "999999999", "A lamp")),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn a_call_from_one_of_the_daemons_work_threads_is_answered() {
        let fake = Fake::new();
        let gh = fake.github();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let issues = runtime
            .block_on(async {
                tokio::task::spawn_blocking(move || wait(gh.issues("temet-ai/radar"))).await
            })
            .expect("the work ran");
        assert_eq!(issues.map(|i| i.len()), Ok(5));
    }

    #[test]
    fn calls_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            let gh = GitHub::default();
            assert!(matches!(
                wait(gh.issues("temet-ai/radar")),
                Err(TrackerError::Other(why)) if why.contains("TEMET_WORK_SANDBOX")
            ));
        }
    }
}
