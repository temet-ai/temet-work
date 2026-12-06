//! GitHub issues and milestones, through GitHub's REST API with temet-work's
//! own client ([`crate::rest`]), in the daemon's process. A read is sent with the
//! ETag of the last answer to it, so one of something unchanged comes back 304,
//! costs no rate limit and is answered from memory; a write is sent once. The
//! token is `GITHUB_TOKEN` (or `GH_TOKEN`). Tests run against a fake of the API
//! on a local socket; the live test reads a public repository and never writes.
//!
//! A project's `webhook_channel` is followed through [`crate::channel`]: an
//! `issues`, `issue_dependencies`, `milestone` or `label` delivery says to sync it ([`Deliveries`]).
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, the service that [`GitHub::default`] makes calls nothing.

use std::sync::Arc;

use crate::rest::{GITHUB, Kind, web_host};
use crate::{Api, Channels};
use ::tracker::{
    Call, Channel, Heard, TrackedIssue, TrackedMilestone, Tracker, TrackerError, Wake, is_date,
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
    /// A GitHub tracker that calls `api`, whose web addresses are on github.com,
    /// and that follows no channel.
    pub fn with(api: Api) -> Self {
        Self::on(Ok(Arc::new(api)), None)
    }

    /// A GitHub tracker that calls `api`, or says why it cannot, following
    /// channels on `channels` when given, with web addresses on github.com.
    pub fn on(api: Result<Arc<Api>, String>, channels: Option<Arc<Channels>>) -> Self {
        Self {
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
        closed: i.get("state").and_then(Value::as_str) == Some("closed"),
    })
}

/// The issues GitHub links `issue` of `project` as blocked by, as keys: the
/// number of one of `project`'s own, `owner/repo#N` for another repository's.
/// The list is asked for only when the issue's summary counts any, so a sync
/// sends no more than its issue list for an issue blocked by nothing.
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

/// A milestone as GitHub's REST API lists it.
fn milestone_of(m: &Value) -> TrackedMilestone {
    TrackedMilestone {
        title: m
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        open: m.get("open_issues").and_then(Value::as_u64).unwrap_or(0),
        // GitHub gives a time (`2026-12-12T08:00:00Z`); the date is its day.
        due: m
            .get("due_on")
            .and_then(Value::as_str)
            .and_then(|d| d.get(..10))
            .filter(|d| is_date(d))
            .map(String::from),
    }
}

/// A repository's webhook deliveries, as the tracker part hears them: an
/// `issues`, `issue_dependencies`, `milestone` or `label` delivery says its
/// issues, the links between them or its milestones changed. Every other event
/// is the code host's, or nobody's.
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
    fn id(&self) -> &'static str {
        "github"
    }

    /// The answers of GitHub's API kept with their ETags, the code host's
    /// among them, since the two share the API ([`crate::Api::take_kept`]).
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
            // A list cut short at the limit would read as issues closed.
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
            // The issues API answers for a pull request's number too, closed once
            // it has merged.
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
            // A pull request's number reads as an issue too, and is none.
            let api = self.api()?;
            let issue = api.get(&format!("/repos/{project}/issues/{key}")).await?;
            let Some(mut read) = issue_of(&issue) else {
                return Ok(None);
            };
            read.depends_on = blocked_by(api, project, &issue).await?;
            Ok(Some(read))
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

    /// Closing an issue already closed, as a pull request that said "Closes #N"
    /// closes it on merge, is not an error. A close sent while GitHub is closing
    /// the issue itself can still be refused, as it was with a 422 on 1 Dec
    /// 2026; the tracker part then asks `closed` and counts a closed issue as
    /// done.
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

    /// GitHub links an issue as blocked by another by the blocking issue's
    /// numeric id, not its number, so that issue is read first. GitHub
    /// refuses a link it has already with a 422 ("Target issue has already
    /// been taken"); the issue's blocked-by list then says whether it has it.
    fn block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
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
                Ok(_) => Ok(()),
                Err(e) if e.status == Some(422) => {
                    let listed = blocked_by_list(api, project, key).await?;
                    if listed
                        .iter()
                        .any(|b| b.get("id").and_then(Value::as_u64) == Some(id))
                    {
                        Ok(())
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
        Box::pin(async move {
            let api = self.api()?;
            let mut issue = json!({ "title": title, "body": body });
            // GitHub files an issue in a milestone by its number.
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
                key: number.to_string(),
                title: title.to_string(),
                body: body.to_string(),
                milestone: milestone.map(String::from),
                // A new issue is blocked by nothing until a link is added.
                depends_on: Vec::new(),
                order: number,
                closed: false,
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
    fn reads_number_title_milestone_and_order() {
        let fake = Fake::new();
        let issues = wait(fake.github().issues("temet-ai/radar")).expect("recorded issues");
        let first = issues.iter().find(|i| i.key == "44").expect("issue 44");
        assert_eq!(first.milestone.as_deref(), Some("Slack sign-in rework"));
        assert_eq!(first.order, 44);
        assert!(issues.iter().any(|i| i.milestone.is_none()));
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
        // Only the issue whose summary counts links has its list asked for.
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
        let created = wait(gh.create(
            "temet-ai/radar",
            "Mend the clock",
            "Depends on #44",
            Some("Slack sign-in rework"),
        ))
        .expect("created");
        // A Depends on line in its text links nothing.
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
            json!({ "title": "Mend the clock", "body": "Depends on #44", "milestone": milestone })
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
        // The same repository's issue may be named as owner/repo#N too.
        assert_eq!(
            wait(gh.block("temet-ai/radar", "44", "temet-ai/radar#12")),
            Ok(())
        );
        // A link GitHub has already is refused with a 422, and counts as made.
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
        // GitHub refusing the link, and an issue it has none of, are errors.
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
        // The daemon's runtime, as temet-workd builds it.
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
