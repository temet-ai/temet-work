//! An hour in which nothing changes on GitHub costs only conditional checks: the
//! tracker and code-host parts, on GitHub's two services, against a fake of its
//! REST API that answers an unchanged read 304, on a clock the test moves.

#![cfg(all(feature = "tracker-github", feature = "codehost-github"))]

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use codehost::CodeHosts;
use temet_work_core::host::due_here;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::Stage;
use temet_work_core::{Event, Part, World};
use tracker::Trackers;

const REPO: &str = "/repos/ankh-morpork/watch";

/// One request the fake was sent: when on the test's clock, its path, whether
/// it carried an ETag to compare, and the status it was answered with.
#[derive(Clone, Debug)]
struct Seen {
    at_ms: u64,
    path: String,
    conditional: bool,
    status: u16,
}

/// What the fake answers at `path`: ankh-morpork/watch with issue 12, in review
/// with pull request 57, whose one check has passed, and issue 13, which
/// depends on issue 3, closed and so not listed.
fn answer(path: &str) -> Option<String> {
    let issues = serde_json::json!([
        { "number": 12, "title": "The night watch keeps the rota", "body": "",
          "state": "open", "milestone": { "title": "Hogswatch" } },
        { "number": 13, "title": "The day watch reads it", "body": "Depends on #3",
          "state": "open", "milestone": null },
        { "number": 57, "title": "Keep the rota", "state": "open", "pull_request": {} },
    ]);
    let body = match path.strip_prefix(REPO)? {
        "/issues?state=open&per_page=100" => issues,
        "/milestones?state=open&per_page=100" => serde_json::json!([
            { "title": "Hogswatch", "open_issues": 1, "due_on": "2026-12-31T08:00:00Z" },
        ]),
        "/issues/3" => serde_json::json!({ "number": 3, "state": "closed" }),
        "/pulls/57" => serde_json::json!({
            "number": 57, "state": "open", "merged": false, "draft": false,
            "mergeable_state": "clean",
            "head": { "sha": "c0ffee", "ref": "watch-12-night-rota" },
        }),
        "/commits/c0ffee/check-runs?per_page=100" => serde_json::json!({
            "total_count": 1,
            "check_runs": [{ "name": "rust", "status": "completed", "conclusion": "success" }],
        }),
        "/commits/c0ffee/status?per_page=100" => {
            serde_json::json!({ "state": "pending", "statuses": [] })
        }
        _ => return None,
    };
    Some(body.to_string())
}

/// The fake on a local socket: every answer has an ETag made from its body,
/// and a read that carries the same one gets 304 and no body, as GitHub does.
fn fake(now: Arc<AtomicU64>, seen: Arc<Mutex<Vec<Seen>>>) -> String {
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
            let mut etag = None;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.trim().eq_ignore_ascii_case("if-none-match")
                {
                    etag = Some(value.trim().to_string());
                }
            }
            let (mut status, mut body) = match answer(&path) {
                Some(body) => (200, body),
                None => (404, r#"{"message":"Not Found"}"#.to_string()),
            };
            let tag = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                body.hash(&mut h);
                format!("\"{:x}\"", h.finish())
            };
            if status == 200 && etag.as_deref() == Some(tag.as_str()) {
                status = 304;
                body.clear();
            }
            seen.lock().expect("seen").push(Seen {
                at_ms: now.load(Ordering::SeqCst),
                path: path.strip_prefix(REPO).unwrap_or(&path).to_string(),
                conditional: etag.is_some(),
                status,
            });
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
                 etag: {tag}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    base
}

fn api(base: &str) -> github::Api {
    github::Api::new(base, None).expect("api")
}

/// Asks `part` what is due at `now_ms`, runs its work here, and applies what
/// it reports.
fn due(part: &mut dyn Part, w: &mut World, now_ms: u64) {
    let reported = due_here(part, w, now_ms);
    assert_eq!(reported.problem, None, "at {now_ms} ms");
    for event in reported.events {
        w.apply(&event);
    }
}

#[test]
fn an_hour_with_nothing_changed_makes_no_full_read_after_the_first() {
    let (now, seen) = (Arc::new(AtomicU64::new(0)), Arc::default());
    let base = fake(Arc::clone(&now), Arc::clone(&seen));
    let mut trackers = Trackers::default();
    trackers.add(Box::new(github::tracker::GitHub::with(api(&base))));
    let mut code_hosts = CodeHosts::default();
    code_hosts.add(Box::new(github::codehost::GitHub::with(api(&base))));
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "github".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("github".into()),
        repo: Some("ankh-morpork/watch".into()),
    });
    let twelve = IssueId::new("watch", "12");
    // An hour on the default `sync_every` of a minute and `ci_every` of 30 s.
    for second in 0..=3600 {
        let at = second * 1000;
        now.store(at, Ordering::SeqCst);
        due(&mut trackers, &mut w, at);
        if second == 0 {
            let i = w.issues.get_mut(&twelve).expect("synced");
            i.stage = Stage::InReview { round: 1 };
            i.pulls.insert(ProjectId::new("watch"), "57".into());
        }
        due(&mut code_hosts, &mut w, at);
    }
    let three = &w.issues[&IssueId::new("watch", "3")];
    assert_eq!(three.stage, Stage::Done, "the dependency read as closed");
    assert_eq!(w.issues[&twelve].checks_ok, Some(true), "CI reported");
    let seen = seen.lock().expect("seen").clone();
    let first: Vec<(&str, bool, u16)> = seen
        .iter()
        .filter(|s| s.at_ms == 0)
        .map(|s| (s.path.as_str(), s.conditional, s.status))
        .collect();
    assert_eq!(
        first,
        [
            ("/issues?state=open&per_page=100", false, 200),
            ("/milestones?state=open&per_page=100", false, 200),
            ("/issues/3", false, 200),
            ("/pulls/57", false, 200),
            ("/commits/c0ffee/check-runs?per_page=100", false, 200),
            ("/commits/c0ffee/status?per_page=100", false, 200),
        ],
        "the first round reads everything once"
    );
    let full: Vec<&Seen> = seen
        .iter()
        .filter(|s| s.at_ms > 0 && (!s.conditional || s.status != 304))
        .collect();
    assert!(full.is_empty(), "full reads after the first: {full:?}");
    let count = |path: &str| seen.iter().filter(|s| s.path == path).count();
    assert_eq!(
        count("/issues?state=open&per_page=100"),
        61,
        "once a minute"
    );
    assert_eq!(count("/milestones?state=open&per_page=100"), 61);
    assert_eq!(
        count("/issues/3"),
        1,
        "a dependency is read until it is closed"
    );
    assert_eq!(count("/pulls/57"), 121, "every 30 s");
    assert_eq!(
        count("/commits/c0ffee/check-runs?per_page=100"),
        1,
        "CI is read only until it is reported"
    );
    assert_eq!(seen.len(), 61 * 2 + 1 + 121 + 2);
}
