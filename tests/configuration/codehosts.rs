//! A project's `code_host` picks its service, whatever its tracker is, and a
//! GitLab project's repository is the full group path.

#![cfg(all(feature = "codehost-github", feature = "codehost-gitlab"))]

use crate::each;
use std::sync::{Arc, Mutex};

use codehost::CodeHosts;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::Stage;
use temet_work_core::{Effect, Event, Outcome, World};

type Seen = Arc<Mutex<Vec<String>>>;

/// GitHub's REST API for pull request 5 of ankh-morpork/watch, on a local
/// socket: open, with one check that passed. It notes the path of each request.
fn github(seen: Seen) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
            }
            seen.lock().expect("lock").push(path.clone());
            let body = match path.as_str() {
                "/repos/ankh-morpork/watch/pulls/5" => {
                    r#"{"number":5,"state":"open","mergeable_state":"clean","head":{"sha":"c0ffee"}}"#
                }
                "/repos/ankh-morpork/watch/commits/c0ffee/check-runs?per_page=100" => {
                    r#"{"total_count":1,"check_runs":[{"name":"rust","status":"completed","conclusion":"success"}]}"#
                }
                "/repos/ankh-morpork/watch/commits/c0ffee/status?per_page=100" => {
                    r#"{"state":"pending","statuses":[]}"#
                }
                _ => r#"{"message":"Not Found"}"#,
            };
            let status = if body.contains("Not Found") { 404 } else { 200 };
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    base
}

struct Gl(Seen);

impl gitlab::codehost::Transport for Gl {
    fn glab(&mut self, args: &[&str]) -> Result<String, String> {
        self.0.lock().expect("lock").push(args.join(" "));
        if args.iter().any(|a| a.contains("/jobs")) {
            return Ok(r#"[{"name":"unit-tests","status":"failed","allow_failure":false}]"#.into());
        }
        Ok(r#"{"iid":6,"state":"opened","has_conflicts":false,"pipeline":{"id":1,"status":"failed"},"head_pipeline":{"id":1,"status":"failed"}}"#.into())
    }
}

fn world() -> World {
    let mut w = World::default();
    for (id, tracker, host, repo) in [
        ("watch", "jira", "github", "ankh-morpork/watch"),
        ("guild", "github", "gitlab", "ankh-morpork/guilds/thieves"),
    ] {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(id),
            tracker: tracker.into(),
            name: "NAME".into(),
            code_host: Some(host.into()),
            repo: Some(repo.into()),
        });
        let issue = IssueId::new(id, "1");
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "an issue".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        if let Some(i) = w.issues.get_mut(&issue) {
            i.stage = Stage::InReview { round: 1 };
            let number = if id == "watch" { "5" } else { "6" };
            i.pulls.insert(ProjectId::new(id), number.into());
        }
    }
    w
}

fn each_project_reads_its_pull_request_through_the_adapter_its_code_host_names() {
    let (gh, gl) = (Seen::default(), Seen::default());
    let mut part = CodeHosts::default();
    let api = github::Api::new(&github(gh.clone()), None).expect("api");
    part.add_async(std::sync::Arc::new(github::codehost::GitHub::with(api)));
    part.add(Box::new(gitlab::codehost::GitLab::with(Box::new(Gl(
        gl.clone()
    )))));
    assert_eq!(part.ids(), ["github", "gitlab"]);
    let polled = temet_work_core::host::due_here(&mut part, &world(), 0);
    assert_eq!(polled.problem, None);
    let (baseline, work): (Vec<_>, Vec<_>) = polled
        .events
        .into_iter()
        .partition(|e| matches!(e, Event::RepositoryObserved { .. }));
    assert!(
        matches!(baseline.as_slice(), [Event::RepositoryObserved{project:g,..}, Event::RepositoryObserved{project:w,..}] if g == &ProjectId::new("guild") && w == &ProjectId::new("watch"))
    );
    assert_eq!(
        work,
        vec![
            Event::ChecksFinished {
                issue: IssueId::new("guild", "1"),
                passed: false,
                failing: vec!["unit-tests".into()],
                on_main: Vec::new(),
            },
            Event::PullHead {
                issue: IssueId::new("watch", "1"),
                repo: ProjectId::new("watch"),
                number: "5".into(),
                head: "c0ffee".into(),
            },
            Event::ChecksFinished {
                issue: IssueId::new("watch", "1"),
                passed: true,
                failing: vec![],
                on_main: Vec::new(),
            },
        ]
    );
    let gh = gh.lock().expect("lock").clone();
    let gl = gl.lock().expect("lock").clone();
    assert_eq!(
        gh,
        [
            "/repos/ankh-morpork/watch/pulls/5",
            "/repos/ankh-morpork/watch/commits/c0ffee/check-runs?per_page=100",
            "/repos/ankh-morpork/watch/commits/c0ffee/status?per_page=100"
        ]
    );
    assert_eq!(
        gl,
        [
            "api projects/ankh-morpork%2Fguilds%2Fthieves/merge_requests/6",
            "api projects/ankh-morpork%2Fguilds%2Fthieves/pipelines/1/jobs?scope[]=failed&per_page=100"
        ]
    );
}

/// A merged request whose main pipeline waits at a manual job.
struct Held;

impl gitlab::codehost::Transport for Held {
    fn glab(&mut self, args: &[&str]) -> Result<String, String> {
        Ok(if args[1].contains("/jobs") {
            "[]".into()
        } else if args[1].contains("/pipelines?") {
            r#"[{"id":9,"status":"manual"}]"#.into()
        } else {
            r#"{"iid":1,"state":"merged","merge_commit_sha":"abc","target_branch":"main"}"#.into()
        })
    }
}

fn a_main_pipeline_held_at_a_manual_job_is_listed_while_the_next_repository_waits() {
    let mut w = World::default();
    let (ui, api, area) = (
        ProjectId::new("ui"),
        ProjectId::new("api"),
        ProjectId::new("guild"),
    );
    w.apply(&Event::AreaDefined {
        area: area.clone(),
        name: "Guild".into(),
        projects: vec![ui.clone(), api.clone()],
        tracker: "jira".into(),
        tracker_name: "GLD".into(),
    });
    for id in [&ui, &api] {
        w.apply(&Event::ProjectAdded {
            project: id.clone(),
            tracker: String::new(),
            name: format!("guild/{id}"),
            code_host: Some("gitlab".into()),
            repo: None,
        });
    }
    let issue = IssueId::new("guild", "GLD-1");
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "an issue".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    if let Some(i) = w.issues.get_mut(&issue) {
        i.stage = Stage::Merging;
        i.plan = Some(temet_work_core::model::Plan {
            repos: vec![ui.clone(), api.clone()],
            ..Default::default()
        });
        i.pulls = [(ui.clone(), "1".to_string()), (api, "2".to_string())].into();
        i.merged.insert(ui);
    }
    let mut part = CodeHosts::default();
    part.add(Box::new(gitlab::codehost::GitLab::with(Box::new(Held))));
    let outcome = temet_work_core::host::carry_out_here(&mut part, &Effect::Merge { issue }, &w, 0);
    assert!(
        matches!(&outcome, Outcome::Failed(why) if why.contains("pipeline 9 on main is held at a manual job")),
        "{outcome:?}"
    );
}

#[test]
fn each_project_works_through_its_own_code_host() {
    each::cases!(
        each_project_reads_its_pull_request_through_the_adapter_its_code_host_names,
        a_main_pipeline_held_at_a_manual_job_is_listed_while_the_next_repository_waits,
    );
}
