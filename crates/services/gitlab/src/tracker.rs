//! GitLab issues and milestones, through `glab api`, with a project named by its
//! full path (`ankh-morpork/watch`) and an issue by its `iid`. Tests replay
//! recorded `glab` output through [`Transport`] ([`crate::glab`]).

pub use crate::glab::{Cli, Transport};
use crate::glab::{Failure, classify, encode, host_name};
use crate::notes;
use ::tracker::{
    BlockingTracker, Draft, TrackedIssue, TrackedMilestone, TrackerError, depends_on, is_date,
};
use serde_json::Value;
use std::collections::BTreeMap;

/// The most open issues read from one project.
const LIMIT: usize = 1000;
/// Issues asked for in one page.
const PAGE: usize = 100;

/// The GitLab tracker.
pub struct GitLab {
    transport: Box<dyn Transport>,
    /// The host `glab` reaches, which the web addresses name.
    host: String,
    /// The last listing of each project's open issues that worked, from which
    /// each milestone's open issues are counted.
    listed: BTreeMap<String, Vec<TrackedIssue>>,
}

impl Default for GitLab {
    /// Runs the real `glab`, on the host `GITLAB_HOST` names when the daemon has
    /// it, as `glab` does.
    fn default() -> Self {
        Self::with(Box::new(Cli)).host(&std::env::var("GITLAB_HOST").unwrap_or_default())
    }
}

/// An issue's key is its number in the project; anything else is not one, and
/// never reaches an API path.
fn valid_key(key: &str) -> Result<(), TrackerError> {
    if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        Err(TrackerError::NotFound(format!("issue {key}")))
    }
}

fn parse_error(what: &str, e: impl std::fmt::Display) -> TrackerError {
    TrackerError::Other(format!("{what}: {e}"))
}

/// An issue as GitLab's API gives it: its key and order are its `iid`, so the
/// order is the project's numbering, oldest first.
fn parse_issue(issue: &Value) -> Option<TrackedIssue> {
    let iid = issue.get("iid")?.as_u64()?;
    let body = issue
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some(TrackedIssue {
        meta: ::tracker::listing_meta(issue.get("labels"), issue.get("created_at")),
        key: iid.to_string(),
        title: issue
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        depends_on: depends_on(&body),
        body,
        milestone: issue
            .pointer("/milestone/title")
            .and_then(Value::as_str)
            .map(String::from),
        order: iid,
        from_outside: false,
        closed: issue.get("state").and_then(Value::as_str) == Some("closed"),
    })
}

fn error(failure: Failure) -> TrackerError {
    match failure {
        Failure::NotFound(e) => TrackerError::NotFound(e),
        Failure::Denied(e) => TrackerError::Denied(e),
        Failure::Other(e) => TrackerError::Other(e),
    }
}

impl GitLab {
    /// A GitLab tracker that runs `glab` through `transport`, on gitlab.com.
    pub fn with(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            host: "gitlab.com".into(),
            listed: BTreeMap::new(),
        }
    }

    /// The same tracker on `host`: a name, or an address whose scheme is
    /// dropped. An empty one leaves it as it was.
    pub fn host(mut self, host: &str) -> Self {
        if let Some(host) = host_name(host) {
            self.host = host;
        }
        self
    }

    fn run(&mut self, args: &[&str]) -> Result<String, TrackerError> {
        self.transport.glab(args).map_err(|e| error(classify(e)))
    }

    /// Runs `glab api args…` and reads the JSON it printed.
    fn api(&mut self, args: &[&str]) -> Result<Value, TrackerError> {
        let mut all = vec!["api"];
        all.extend_from_slice(args);
        let out = self.run(&all)?;
        serde_json::from_str(&out).map_err(|e| parse_error("glab api", e))
    }

    /// The API path of issue `key` of `project`, once the key is a number.
    fn issue_path(project: &str, key: &str) -> Result<String, TrackerError> {
        valid_key(key)?;
        Ok(format!("projects/{}/issues/{key}", encode(project)))
    }

    /// Sets one field of issue `key` with a PUT, and returns the issue as
    /// GitLab answered.
    fn put(&mut self, project: &str, key: &str, field: &str) -> Result<Value, TrackerError> {
        let path = Self::issue_path(project, key)?;
        self.api(&["-X", "PUT", &path, "--raw-field", field])
    }

    /// The open issues of a project, every page, failing at [`LIMIT`]: a list
    /// cut short would read as the issues left out being closed. Issues of
    /// other types, such as incidents and test cases, are left out.
    fn open_issues(&mut self, project: &str) -> Result<Vec<Value>, TrackerError> {
        let path = encode(project);
        let mut all: Vec<Value> = Vec::new();
        for page in 1.. {
            let listed = self.api(&[&format!(
                "projects/{path}/issues?state=opened&issue_type=issue&order_by=created_at\
                 &sort=asc&per_page={PAGE}&page={page}"
            )])?;
            let issues = listed
                .as_array()
                .ok_or_else(|| TrackerError::Other("glab api issues: not a list".into()))?;
            all.extend(issues.iter().cloned());
            if all.len() >= LIMIT {
                return Err(TrackerError::Other(format!(
                    "{project} has {LIMIT} or more open issues; temet-work reads at most {LIMIT}"
                )));
            }
            if issues.len() < PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// The active milestones a project's issues may take: its own and its
    /// groups', each title once.
    fn active_milestones(&mut self, project: &str) -> Result<Vec<Value>, TrackerError> {
        let listed = self.api(&[&format!(
            "projects/{}/milestones?state=active&include_ancestors=true&per_page=100",
            encode(project)
        )])?;
        let list = listed
            .as_array()
            .ok_or_else(|| TrackerError::Other("glab api milestones: not a list".into()))?;
        let mut seen = std::collections::BTreeSet::new();
        Ok(list
            .iter()
            .filter(|m| {
                m.get("title")
                    .and_then(Value::as_str)
                    .is_some_and(|t| seen.insert(t.to_string()))
            })
            .cloned()
            .collect())
    }
}

impl BlockingTracker for GitLab {
    fn changes(&self) -> ::tracker::feed::Offers {
        ::tracker::feed::Offers {
            reads: ::tracker::feed::ISSUES,
            channel: &[],
        }
    }
    fn id(&self) -> &'static str {
        "gitlab"
    }

    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        let issues: Vec<TrackedIssue> = self
            .open_issues(project)?
            .iter()
            .filter_map(parse_issue)
            .collect();
        self.listed.insert(project.to_string(), issues.clone());
        Ok(issues)
    }

    /// One `glab` run. Each milestone's open issues are counted from the last
    /// listing of the project's issues, 0 before there is one: the tracker part
    /// lists the issues before the milestones in each sync, and reads no count.
    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        let milestones = self.active_milestones(project)?;
        let listed = self.listed.get(project);
        Ok(milestones
            .iter()
            .filter_map(|m| {
                let title = m.get("title").and_then(Value::as_str)?;
                Some(TrackedMilestone {
                    title: title.to_string(),
                    open: listed.map_or(0, |issues| {
                        issues
                            .iter()
                            .filter(|i| i.milestone.as_deref() == Some(title))
                            .count() as u64
                    }),
                    due: m
                        .get("due_date")
                        .and_then(Value::as_str)
                        .filter(|d| is_date(d))
                        .map(String::from),
                    number: m.get("id").and_then(Value::as_u64),
                })
            })
            .collect())
    }

    fn address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/-/issues", self.host))
    }

    fn issue_address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/-/issues/{{}}", self.host))
    }

    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        let path = Self::issue_path(project, key)?;
        let issue = self.api(&[&path])?;
        Ok(issue.get("state").and_then(Value::as_str) == Some("closed"))
    }

    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        Ok(parse_issue(&self.api(&[&Self::issue_path(project, key)?])?))
    }
    fn add_labels(
        &mut self,
        project: &str,
        key: &str,
        labels: &[String],
    ) -> Result<(), TrackerError> {
        self.put(project, key, &format!("add_labels={}", labels.join(",")))
            .map(|_| ())
    }
    fn edit_lines(
        &mut self,
        project: &str,
        key: &str,
        document: &::tracker::Document,
        edit: &::tracker::LineEdit,
    ) -> Result<(), TrackerError> {
        let body = edit.apply(&document.issue.body)?;
        if body == document.issue.body {
            return Ok(());
        }
        self.put(project, key, &format!("description={body}"))
            .map(|_| ())
    }
    /// Adds a note. `--raw-field` sends the text as it is, where `--field`
    /// would read a text that starts with `@` as a file's name.
    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        let path = format!("{}/notes", Self::issue_path(project, key)?);
        self.api(&["-X", "POST", &path, "--raw-field", &format!("body={text}")])
            .map(|_| ())
    }

    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<String, TrackerError> {
        notes::post(&mut *self.transport, project, "issues", key, text).map_err(error)
    }

    fn find_comments(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<::tracker::Comment>, TrackerError> {
        notes::find(&mut *self.transport, project, "issues", key, marker, id).map_err(error)
    }

    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        id: &str,
        text: &str,
    ) -> Result<(), TrackerError> {
        notes::edit(&mut *self.transport, project, "issues", key, id, text).map_err(error)
    }

    fn recent(&mut self, project: &str, since_ms: u64) -> Result<::tracker::Recent, TrackerError> {
        notes::recent(&mut *self.transport, project, "issues", since_ms).map_err(error)
    }

    /// GitLab answers a close of a closed issue as it does any other, so one
    /// already closed counts as closed.
    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.put(project, key, "state_event=close").map(|_| ())
    }

    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.put(project, key, "state_event=reopen").map(|_| ())
    }

    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        self.put(project, key, &format!("title={title}"))
            .map(|_| ())
    }

    /// Files an issue, in the milestone of that title among the project's and
    /// its groups' active ones, and returns it as GitLab answered.
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        let id = match milestone {
            None => None,
            Some(m) => Some(
                self.active_milestones(project)?
                    .iter()
                    .find(|x| x.get("title").and_then(Value::as_str) == Some(m))
                    .and_then(|x| x.get("id").and_then(Value::as_u64))
                    .ok_or_else(|| TrackerError::NotFound(format!("milestone {m} in {project}")))?,
            ),
        };
        self.post(project, title, body, &[], id)
    }

    /// One POST with the milestone's id, and the issue as GitLab answered.
    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        if let Some(label) = draft.labels.iter().find(|l| l.contains(',')) {
            return Err(TrackerError::NotOffered(format!(
                "a GitLab label with a comma, as {label},"
            )));
        }
        let id = match &draft.milestone {
            None => None,
            Some(m) => Some(m.number.ok_or_else(|| {
                TrackerError::NotFound(format!("an id for milestone {} in {project}", m.title))
            })?),
        };
        self.post(project, &draft.title, &draft.body, &draft.labels, id)
    }
}

impl GitLab {
    /// Files an issue in the milestone of that id, and returns it as GitLab answered.
    fn post(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        labels: &[String],
        milestone: Option<u64>,
    ) -> Result<TrackedIssue, TrackerError> {
        let path = format!("projects/{}/issues", encode(project));
        let (title, body) = (format!("title={title}"), format!("description={body}"));
        let mut args = vec![
            "-X",
            "POST",
            &path,
            "--raw-field",
            &title,
            "--raw-field",
            &body,
        ];
        let milestone = milestone.map(|id| format!("milestone_id={id}"));
        if let Some(m) = &milestone {
            args.extend(["--field", m]);
        }
        let labels = format!("labels={}", labels.join(","));
        if labels != "labels=" {
            args.extend(["--raw-field", &labels]);
        }
        let made = self.api(&args)?;
        parse_issue(&made)
            .ok_or_else(|| TrackerError::Other("glab api named no iid for the new issue".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    use crate::fixture::{BASE, Issues, LIST, MILESTONES, PROJECT};

    type Seen = Arc<Mutex<Vec<Vec<String>>>>;

    fn recorded() -> (GitLab, Issues) {
        let r = Issues::new();
        (GitLab::with(Box::new(r.clone())), r)
    }

    fn runs(r: &Issues) -> Vec<Vec<String>> {
        r.seen()
    }

    /// Remembers the arguments it was run with and answers with `reply`.
    struct Spy(Seen, Result<String, String>);

    impl Transport for Spy {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            self.0
                .lock()
                .expect("lock")
                .push(args.iter().map(ToString::to_string).collect());
            self.1.clone()
        }
    }

    #[test]
    fn writes_are_puts_and_posts_of_raw_fields_and_later_reads_show_them() {
        let (mut gitlab, r) = recorded();
        gitlab
            .retitle(PROJECT, "5", "Drill the recruits")
            .expect("retitled");
        gitlab.comment(PROJECT, "5", "merged in !4").expect("noted");
        gitlab.close(PROJECT, "5").expect("closed");
        assert_eq!(gitlab.closed(PROJECT, "5"), Ok(true));
        gitlab
            .close(PROJECT, "5")
            .expect("closing a closed issue counts as closed");
        gitlab.reopen(PROJECT, "5").expect("reopened");
        let listed = gitlab.issues(PROJECT).expect("recorded issues");
        assert!(
            listed
                .iter()
                .any(|i| i.key == "5" && i.title == "Drill the recruits" && !i.closed)
        );
        let path = format!("{BASE}/issues/5");
        let want = |method: &str, path: &str, field: &str| {
            vec![
                "api".to_string(),
                "-X".into(),
                method.into(),
                path.into(),
                "--raw-field".into(),
                field.into(),
            ]
        };
        let writes: Vec<Vec<String>> = runs(&r)
            .into_iter()
            .filter(|a| a.get(1).is_some_and(|f| f == "-X"))
            .collect();
        assert_eq!(
            writes,
            [
                want("PUT", &path, "title=Drill the recruits"),
                want("POST", &format!("{path}/notes"), "body=merged in !4"),
                want("PUT", &path, "state_event=close"),
                want("PUT", &path, "state_event=close"),
                want("PUT", &path, "state_event=reopen"),
            ]
        );
        assert!(matches!(
            gitlab.retitle(PROJECT, "999", "x"),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn reads_keys_titles_bodies_milestones_order_and_dependencies() {
        let (mut gitlab, r) = recorded();
        let issues = gitlab.issues(PROJECT).expect("recorded issues");
        let keys: Vec<(&str, u64)> = issues.iter().map(|i| (i.key.as_str(), i.order)).collect();
        assert_eq!(keys, [("3", 3), ("5", 5), ("8", 8)]);
        let a = &issues[0];
        assert_eq!(a.meta.as_ref().unwrap().labels[0].name, "night");
        assert_eq!(a.title, "Light the lamps on the Brass Bridge");
        assert_eq!(
            a.body,
            "The lamps on the Brass Bridge go out at midnight.\nDepends on #1"
        );
        assert_eq!(a.milestone.as_deref(), Some("Night shift"));
        assert_eq!(a.depends_on, ["1"]);
        assert!(!a.closed);
        let b = &issues[1];
        assert_eq!((b.body.as_str(), b.milestone.as_deref()), ("", None));
        assert!(b.depends_on.is_empty());
        assert_eq!(issues[2].milestone.as_deref(), Some("Hogswatch"));
        assert_eq!(
            runs(&r),
            [vec!["api".to_string(), format!("{BASE}/{LIST}1")]]
        );
    }

    #[test]
    fn reads_gitlab_references_in_depends_on_lines() {
        let (mut gitlab, _) = recorded();
        let issues = gitlab.issues(PROJECT).expect("recorded issues");
        assert_eq!(
            issues[2].depends_on,
            ["3", "ankh-morpork/watch#12", "ankh-morpork/watch/rota#7"]
        );
    }

    /// Answers `self.0` full pages, then an empty one, noting each page asked for.
    struct Pages(usize, Arc<Mutex<Vec<usize>>>);

    impl Transport for Pages {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            let page: usize = args[1]
                .rsplit_once("&page=")
                .and_then(|(_, n)| n.parse().ok())
                .expect("a page");
            self.1.lock().expect("lock").push(page);
            let issues: Vec<Value> = if page <= self.0 {
                (0..PAGE)
                    .map(|i| json!({"iid": (page - 1) * PAGE + i + 1, "title": "x"}))
                    .collect()
            } else {
                Vec::new()
            };
            Ok(Value::from(issues).to_string())
        }
    }

    #[test]
    fn pages_past_a_hundred_and_stops_at_a_thousand() {
        let asked = Arc::default();
        let mut gitlab = GitLab::with(Box::new(Pages(3, Arc::clone(&asked))));
        assert_eq!(gitlab.issues("big/one").expect("three pages").len(), 300);
        assert_eq!(*asked.lock().expect("lock"), [1, 2, 3, 4]);
        let asked = Arc::default();
        let mut gitlab = GitLab::with(Box::new(Pages(20, Arc::clone(&asked))));
        let err = gitlab.issues("big/one").expect_err("too many");
        assert!(err.to_string().contains("1000"), "{err}");
        assert_eq!(asked.lock().expect("lock").len(), 10);
    }

    #[test]
    fn milestones_include_the_groups_with_due_dates() {
        let (mut gitlab, r) = recorded();
        let m = gitlab.milestones(PROJECT).expect("recorded milestones");
        let m: Vec<(&str, Option<&str>)> = m
            .iter()
            .map(|m| (m.title.as_str(), m.due.as_deref()))
            .collect();
        assert_eq!(
            m,
            [
                ("Night shift", Some("2026-12-24")),
                ("Later", None),
                ("Hogswatch", None)
            ]
        );
        assert_eq!(
            runs(&r),
            [vec!["api".to_string(), format!("{BASE}/{MILESTONES}")]]
        );
    }

    #[test]
    fn a_milestone_title_the_group_and_the_project_share_is_listed_once() {
        let twice = json!([
            {"id": 11, "iid": 3, "project_id": 7, "title": "Hogswatch"},
            {"id": 12, "iid": 3, "group_id": 2, "title": "Hogswatch"},
            {"id": 13, "iid": 3, "group_id": 2, "title": "Soul Cake Day"},
        ]);
        let mut gitlab = GitLab::with(Box::new(Spy(Seen::default(), Ok(twice.to_string()))));
        let listed = gitlab.milestones(PROJECT).expect("parses");
        let numbers: Vec<_> = listed.iter().map(|m| m.number).collect();
        assert_eq!(
            numbers,
            [Some(11), Some(13)],
            "ids, as a group's iid may repeat"
        );
    }

    #[test]
    fn milestones_count_open_issues_from_the_last_listing_without_another_run() {
        let open = |gitlab: &mut GitLab| -> Vec<(String, u64)> {
            gitlab
                .milestones(PROJECT)
                .expect("recorded milestones")
                .into_iter()
                .map(|m| (m.title, m.open))
                .collect()
        };
        let (mut fresh, r) = recorded();
        assert_eq!(
            open(&mut fresh),
            [
                ("Night shift".to_string(), 0),
                ("Later".into(), 0),
                ("Hogswatch".into(), 0)
            ]
        );
        assert_eq!(runs(&r).len(), 1, "one run, and no listing of the issues");
        let (mut synced, r) = recorded();
        synced.issues(PROJECT).expect("recorded issues");
        assert_eq!(
            open(&mut synced),
            [
                ("Night shift".to_string(), 1),
                ("Later".into(), 0),
                ("Hogswatch".into(), 1)
            ]
        );
        assert_eq!(runs(&r).len(), 2, "the listing, then the milestones");
    }

    #[test]
    fn asks_with_the_path_encoded() {
        let seen = Seen::default();
        let mut gitlab = GitLab::with(Box::new(Spy(seen.clone(), Err("boom".into()))));
        let _ = gitlab.issues("group/sub/project");
        let _ = gitlab.closed("group/sub/project", "12");
        assert_eq!(
            *seen.lock().expect("lock"),
            [
                vec![
                    "api".to_string(),
                    format!("projects/group%2Fsub%2Fproject/{LIST}1")
                ],
                vec![
                    "api".to_string(),
                    "projects/group%2Fsub%2Fproject/issues/12".into()
                ]
            ]
        );
    }

    #[test]
    fn a_key_that_is_not_a_number_runs_nothing() {
        let (mut gitlab, r) = recorded();
        for key in ["", "WATCH-12", "3/notes", "../5", "5?state=closed", "-1"] {
            let not_found = |res: Result<(), TrackerError>| {
                assert!(matches!(res, Err(TrackerError::NotFound(_))), "{key}");
            };
            not_found(gitlab.closed(PROJECT, key).map(|_| ()));
            not_found(gitlab.comment(PROJECT, key, "x"));
            not_found(gitlab.close(PROJECT, key));
            not_found(gitlab.reopen(PROJECT, key));
            not_found(gitlab.retitle(PROJECT, key, "x"));
        }
        assert!(runs(&r).is_empty());
    }

    #[test]
    fn closed_follows_the_state_and_an_unknown_issue_is_not_found() {
        let (mut gitlab, _) = recorded();
        assert_eq!(gitlab.closed(PROJECT, "3"), Ok(false));
        assert_eq!(gitlab.closed(PROJECT, "1"), Ok(true));
        assert!(matches!(
            gitlab.closed(PROJECT, "999"),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn glab_errors_map_to_the_contract_errors() {
        let read = |msg: &str| {
            GitLab::with(Box::new(Spy(Seen::default(), Err(msg.into()))))
                .issues(PROJECT)
                .expect_err("fails")
        };
        for msg in [
            "glab: 404 Project Not Found (HTTP 404)",
            "glab: 404 Not found (HTTP 404)",
        ] {
            assert!(matches!(read(msg), TrackerError::NotFound(_)), "{msg}");
        }
        for msg in ["glab: 401 Unauthorized (HTTP 401)", "403 Forbidden"] {
            assert!(matches!(read(msg), TrackerError::Denied(_)), "{msg}");
        }
        let url = "Get https://gitlab.example.com/api/v4/projects/404/issues: timed out";
        assert!(matches!(read(url), TrackerError::Other(_)));
        let mut garbled = GitLab::with(Box::new(Spy(Seen::default(), Ok("<html>".into()))));
        assert!(matches!(
            garbled.issues(PROJECT),
            Err(TrackerError::Other(_))
        ));
    }

    #[test]
    fn the_issues_are_on_gitlab_or_the_host_gitlab_host_names() {
        let (gitlab, _) = recorded();
        assert_eq!(
            gitlab.address("ankh-morpork/watch/rota").as_deref(),
            Some("https://gitlab.com/ankh-morpork/watch/rota/-/issues")
        );
        for host in ["git.example.com", "https://git.example.com/"] {
            let gitlab = GitLab::with(Box::new(Issues::new())).host(host);
            let template = gitlab.issue_address(PROJECT).expect("a template");
            assert_eq!(
                template.replace("{}", "12"),
                "https://git.example.com/ankh-morpork/watch/-/issues/12"
            );
        }
    }

    #[test]
    fn a_comment_starting_with_an_at_sign_is_sent_as_text() {
        let (mut gitlab, r) = recorded();
        gitlab
            .comment(PROJECT, "3", "@/etc/passwd merged in !4")
            .expect("posted");
        assert_eq!(
            runs(&r),
            [vec![
                "api".to_string(),
                "-X".into(),
                "POST".into(),
                format!("{BASE}/issues/3/notes"),
                "--raw-field".into(),
                "body=@/etc/passwd merged in !4".into()
            ]]
        );
    }

    #[test]
    fn creates_an_issue_in_a_milestone_by_its_id() {
        let (mut gitlab, r) = recorded();
        let created = gitlab
            .create(
                PROJECT,
                "Feed Errol",
                "He eats coal.\nDepends on #5",
                Some("Hogswatch"),
            )
            .expect("created");
        assert_eq!(
            (created.key.as_str(), created.order, created.title.as_str()),
            ("9", 9, "Feed Errol")
        );
        assert_eq!(created.milestone.as_deref(), Some("Hogswatch"));
        assert_eq!(created.depends_on, ["5"]);
        let runs = runs(&r);
        assert_eq!(runs[0], ["api", &format!("{BASE}/{MILESTONES}")]);
        assert_eq!(
            runs[1],
            [
                "api",
                "-X",
                "POST",
                &format!("{BASE}/issues"),
                "--raw-field",
                "title=Feed Errol",
                "--raw-field",
                "description=He eats coal.\nDepends on #5",
                "--field",
                "milestone_id=202"
            ]
        );
        let (mut plain, r) = recorded();
        plain
            .create(PROJECT, "Feed Errol", "", None)
            .expect("created");
        assert_eq!(
            runs_of(&r).len(),
            1,
            "no milestone read without a milestone"
        );
        let (mut opening, r) = recorded();
        let mut draft = Draft {
            title: "Feed Errol".into(),
            body: "Coal.".into(),
            labels: vec!["dragons".into(), "night watch".into()],
            milestone: Some(::tracker::DraftMilestone {
                title: "Hogswatch".into(),
                number: Some(202),
            }),
        };
        let opened = opening.open(PROJECT, &draft).expect("opened");
        assert_eq!(opened.milestone.as_deref(), Some("Hogswatch"));
        assert_eq!(opened.meta.expect("labels").labels.len(), 2);
        assert_eq!(runs_of(&r).len(), 1, "one request");
        assert_eq!(
            runs_of(&r)[0][8..],
            [
                "--field",
                "milestone_id=202",
                "--raw-field",
                "labels=dragons,night watch"
            ]
        );
        draft.labels = vec!["a,b".into()];
        assert!(matches!(
            opening.open(PROJECT, &draft),
            Err(TrackerError::NotOffered(_))
        ));
        assert_eq!(runs_of(&r).len(), 1, "a refused label sends nothing");
    }

    fn runs_of(r: &Issues) -> Vec<Vec<String>> {
        runs(r)
    }

    #[test]
    fn creating_in_a_milestone_it_does_not_list_is_not_found() {
        let (mut gitlab, r) = recorded();
        assert_eq!(
            gitlab.create(PROJECT, "Feed Errol", "", Some("Soul Cake Day")),
            Err(TrackerError::NotFound(
                "milestone Soul Cake Day in ankh-morpork/watch".into()
            ))
        );
        assert_eq!(runs_of(&r).len(), 1, "nothing is filed");
    }

    #[test]
    fn runs_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            match GitLab::default().issues(PROJECT) {
                Err(TrackerError::Other(e)) => assert!(e.contains("TEMET_WORK_SANDBOX"), "{e}"),
                other => panic!("{other:?}"),
            }
        }
    }
}
