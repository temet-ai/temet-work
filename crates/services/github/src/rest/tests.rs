//! The client against a fake of GitHub's API on a local socket: each test says
//! what the fake answers for each path, and reads back what it was asked.

use super::*;
use crate::wait;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// How the fake answers one path.
#[derive(Clone)]
enum Reply {
    /// This status and JSON, with an ETag made from the JSON and these extra
    /// headers; a request with the same ETag gets 304.
    Json(u16, Value, Vec<(String, String)>),
    /// Plain text.
    Text(String),
    /// A redirect to this address.
    Redirect(String),
    /// Each request gets the next of these, the last for any after.
    Turns(Vec<Reply>),
    /// Headers that promise a body, then a connection closed before it.
    Cut,
    Disconnect,
    /// 304, whatever was asked.
    NotModified,
}

/// One request the fake read.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    conditional: bool,
    authorized: bool,
    body: Value,
}

#[derive(Clone)]
struct Fake {
    replies: Arc<Mutex<BTreeMap<String, Reply>>>,
    turns: Arc<Mutex<BTreeMap<String, usize>>>,
    seen: Arc<Mutex<Vec<Seen>>>,
    base: String,
}

impl Fake {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let fake = Self {
            replies: Arc::default(),
            turns: Arc::default(),
            seen: Arc::default(),
            base: format!("http://{}", listener.local_addr().expect("address")),
        };
        let served = fake.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let fake = served.clone();
                std::thread::spawn(move || fake.answer(stream));
            }
        });
        fake
    }

    fn reply(&self, path: &str, reply: Reply) {
        self.replies
            .lock()
            .expect("replies")
            .insert(path.into(), reply);
    }

    fn json(&self, path: &str, value: Value) {
        self.reply(path, Reply::Json(200, value, Vec::new()));
    }

    fn api(&self) -> Api {
        Api::new(&self.base, Some("a-test-token")).expect("api")
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("seen").clone()
    }

    fn answer(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut words = line.split_whitespace();
        let method = words.next().unwrap_or_default().to_string();
        let path = words.next().unwrap_or_default().to_string();
        let (mut length, mut etag, mut authorized) = (0, None, false);
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap_or_default();
            match name.trim().to_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "if-none-match" => etag = Some(value.trim().to_string()),
                "authorization" => authorized = value.trim() == "Bearer a-test-token",
                _ => {}
            }
        }
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
        self.seen.lock().expect("seen").push(Seen {
            method,
            path: path.clone(),
            conditional: etag.is_some(),
            authorized,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        });
        let mut reply = self.replies.lock().expect("replies").get(&path).cloned();
        if let Some(Reply::Turns(turns)) = reply {
            let mut taken = self.turns.lock().expect("turns");
            let n = taken.entry(path.clone()).or_default();
            reply = turns.get(*n).or(turns.last()).cloned();
            *n += 1;
        }
        let mut stream = stream;
        let (status, extra, text) = match reply {
            Some(Reply::Json(status, v, extra)) => (status, extra, v.to_string()),
            Some(Reply::Text(text)) => (200, Vec::new(), text),
            Some(Reply::Redirect(to)) => (302, vec![("location".into(), to)], String::new()),
            Some(Reply::Disconnect) => return,
            Some(Reply::Cut) => {
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\netag: \"cut\"\r\n\
                     content-length: 100\r\nconnection: close\r\n\r\n{{\"half\":"
                );
                return;
            }
            Some(Reply::NotModified) => (304, Vec::new(), String::new()),
            Some(Reply::Turns(_)) | None => {
                (404, Vec::new(), json!({"message": "Not Found"}).to_string())
            }
        };
        let tag = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut h);
            format!("\"{:x}\"", h.finish())
        };
        let unchanged = status == 200 && etag.as_deref() == Some(tag.as_str());
        let (status, text) = if unchanged {
            (304, String::new())
        } else {
            (status, text)
        };
        let extra: String = extra.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             etag: {tag}\r\n{extra}connection: close\r\n\r\n{text}",
            text.len()
        );
    }
}

#[test]
fn sign_in_probe_sends_at_most_one_authenticated_user_request() {
    let fake = Fake::new();
    for token in [None, Some(""), Some("bad\nheader")] {
        let api = Api::new(&fake.base, token).expect("api");
        let result = wait(api.sign_in_probe()).map_err(|e| e.kind);
        assert_eq!(
            result,
            if token == Some("bad\nheader") {
                Err(Kind::Denied)
            } else {
                Ok(false)
            }
        );
        assert!(fake.seen().is_empty());
    }
    for (case, reply, expected) in [
        (
            "signed in",
            Reply::Json(200, json!({"login":"vimes"}), vec![]),
            Ok(true),
        ),
        (
            "refused",
            Reply::Json(401, json!({}), vec![]),
            Err(Kind::Denied),
        ),
        (
            "limited",
            Reply::Json(403, json!({}), vec![("retry-after".into(), "5".into())]),
            Err(Kind::RateLimit),
        ),
        (
            "redirect",
            Reply::Redirect(format!("{}/elsewhere", fake.base)),
            Err(Kind::Invalid),
        ),
        ("unchanged", Reply::NotModified, Err(Kind::Invalid)),
        (
            "missing login",
            Reply::Json(200, json!({}), vec![]),
            Err(Kind::Invalid),
        ),
        ("malformed", Reply::Text("oops".into()), Err(Kind::Invalid)),
        ("disconnected", Reply::Disconnect, Err(Kind::Network)),
    ] {
        fake.reply("/user", reply);
        let before = fake.seen().len();
        assert_eq!(
            wait(fake.api().sign_in_probe()).map_err(|e| e.kind),
            expected,
            "{case}"
        );
        let seen = fake.seen();
        let [request] = &seen[before..] else {
            panic!("{case}: {seen:?}")
        };
        assert_eq!(request.method, "GET", "{case}");
        assert_eq!(request.path, "/user", "{case}");
        assert!(request.authorized && !request.conditional, "{case}");
    }
}

#[test]
fn a_read_is_asked_again_with_its_etag_and_a_304_gives_what_was_kept() {
    let fake = Fake::new();
    fake.json("/repos/ankh-morpork/watch", json!({"name": "watch"}));
    let api = fake.api();
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch")),
        Ok(json!({"name": "watch"}))
    );
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch")),
        Ok(json!({"name": "watch"}))
    );
    let seen = fake.seen();
    assert_eq!(
        seen.iter().map(|s| s.conditional).collect::<Vec<_>>(),
        [false, true]
    );
    assert!(seen.iter().all(|s| s.authorized), "signed in");
    fake.json("/repos/ankh-morpork/watch", json!({"name": "night watch"}));
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch")),
        Ok(json!({"name": "night watch"})),
        "a changed answer is taken"
    );
}

#[test]
fn an_answer_cut_off_is_not_kept() {
    let fake = Fake::new();
    fake.reply(
        "/repos/ankh-morpork/watch",
        Reply::Turns(vec![
            Reply::Cut,
            Reply::Json(200, json!({"whole": true}), Vec::new()),
        ]),
    );
    let api = fake.api();
    assert!(
        wait(api.get("/repos/ankh-morpork/watch")).is_err_and(|e| e.kind == Kind::Network),
        "a cut-off answer fails"
    );
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch")),
        Ok(json!({"whole": true}))
    );
    assert!(
        !fake.seen()[1].conditional,
        "nothing was kept from the cut-off answer, so no ETag is sent"
    );
}

#[test]
fn a_write_is_sent_once_with_no_etag_even_when_github_fails() {
    let fake = Fake::new();
    fake.json("/repos/ankh-morpork/watch/issues/1", json!({"number": 1}));
    fake.reply(
        "/repos/ankh-morpork/watch/issues",
        Reply::Json(502, json!({"message": "Server Error"}), Vec::new()),
    );
    let api = fake.api();
    wait(api.get("/repos/ankh-morpork/watch/issues/1")).expect("read");
    let filed = wait(api.post(
        "/repos/ankh-morpork/watch/issues",
        &json!({"title": "Mend the clock"}),
    ));
    assert!(filed.is_err_and(|e| e.kind == Kind::Unavailable && e.status == Some(502)));
    fake.reply(
        "/repos/ankh-morpork/watch/issues/1",
        Reply::Json(200, json!({"number": 1, "state": "closed"}), Vec::new()),
    );
    wait(api.patch(
        "/repos/ankh-morpork/watch/issues/1",
        &json!({"state": "closed"}),
    ))
    .expect("closed");
    let writes: Vec<Seen> = fake
        .seen()
        .into_iter()
        .filter(|s| s.method != "GET")
        .collect();
    assert_eq!(writes.len(), 2, "each write once: {writes:?}");
    assert!(writes.iter().all(|s| !s.conditional));
    assert_eq!(writes[0].body, json!({"title": "Mend the clock"}));
}

#[test]
fn each_failure_has_its_kind() {
    let fake = Fake::new();
    let at = |code: u16, extra: Vec<(&str, &str)>, message: &str| {
        let path = format!("/x/{code}/{}", extra.len());
        fake.reply(
            &path,
            Reply::Json(
                code,
                json!({"message": message}),
                extra
                    .iter()
                    .map(|(k, v)| ((*k).into(), (*v).into()))
                    .collect(),
            ),
        );
        wait(fake.api().get(&path)).expect_err("fails")
    };
    assert_eq!(at(404, vec![], "Not Found").kind, Kind::NotFound);
    assert_eq!(at(410, vec![], "Gone").kind, Kind::NotFound);
    assert_eq!(at(401, vec![], "Bad credentials").kind, Kind::Denied);
    assert_eq!(
        at(403, vec![], "Resource not accessible").kind,
        Kind::Denied
    );
    let limited = at(
        403,
        vec![
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1795932535"),
        ],
        "API rate limit exceeded",
    );
    assert_eq!(limited.kind, Kind::RateLimit);
    assert!(limited.to_string().contains("1795932535"), "{limited}");
    assert_eq!(at(429, vec![], "Too many").kind, Kind::RateLimit);
    let refused = at(405, vec![], "Pull Request is not mergeable");
    assert_eq!(refused.kind, Kind::Refused);
    assert_eq!(
        refused.to_string(),
        "Pull Request is not mergeable (HTTP 405)"
    );
    assert_eq!(at(503, vec![], "Unavailable").kind, Kind::Unavailable);
    fake.json("/not-json", json!(null));
    fake.reply("/not-json", Reply::Text("<html>".into()));
    assert_eq!(
        wait(fake.api().get("/not-json"))
            .expect_err("not JSON")
            .kind,
        Kind::Invalid
    );
}

#[test]
fn a_list_follows_its_next_pages_and_stops_at_the_most_asked_for() {
    let fake = Fake::new();
    let page = |n: u64| format!("/repos/a/b/issues?state=open&per_page=2&page={n}");
    let next = |n: u64| {
        vec![(
            "link".to_string(),
            format!(
                "<{}{}>; rel=\"next\", <{}{}>; rel=\"last\"",
                fake.base,
                page(n),
                fake.base,
                page(3)
            ),
        )]
    };
    fake.reply(
        &page(1),
        Reply::Json(200, json!([{"n": 1}, {"n": 2}]), next(2)),
    );
    fake.reply(
        &page(2),
        Reply::Json(200, json!([{"n": 3}, {"n": 4}]), next(3)),
    );
    fake.reply(&page(3), Reply::Json(200, json!([{"n": 5}]), Vec::new()));
    let api = fake.api();
    let all = wait(api.list(&page(1), None, 100)).expect("all pages");
    assert_eq!(all.len(), 5);
    let reads = fake.seen().len();
    assert_eq!(reads, 4, "three pages, then the first again, unchanged");
    assert_eq!(
        wait(api.list(&page(1), None, 3)).expect("some").len(),
        4,
        "stops after the page that reached it"
    );
    assert!(
        fake.seen()[reads..].iter().all(|s| s.conditional),
        "asked again, each page goes with its ETag"
    );
}

#[test]
fn a_list_that_changes_while_it_is_read_is_read_again_then_refused() {
    let fake = Fake::new();
    let page = |n: u64| format!("/repos/a/b/issues?page={n}");
    let next = vec![(
        "link".to_string(),
        format!("<{}{}>; rel=\"next\"", fake.base, page(2)),
    )];
    let turns: Vec<Reply> = (0..10)
        .map(|n| Reply::Json(200, json!([{"n": 1}, {"turn": n}]), next.clone()))
        .collect();
    fake.reply(&page(1), Reply::Turns(turns));
    fake.json(&page(2), json!([{"n": 3}]));
    let refused = wait(fake.api().list(&page(1), None, 100)).expect_err("never still");
    assert_eq!(refused.kind, Kind::Changed);
    let still = Fake::new();
    let next = vec![(
        "link".to_string(),
        format!("<{}{}>; rel=\"next\"", still.base, page(2)),
    )];
    still.reply(
        &page(1),
        Reply::Turns(vec![
            Reply::Json(200, json!([{"n": 1}]), next.clone()),
            Reply::Json(200, json!([{"n": 1}, {"n": 2}]), next),
        ]),
    );
    still.json(&page(2), json!([{"n": 3}]));
    assert_eq!(
        wait(still.api().list(&page(1), None, 100))
            .expect("read again")
            .len(),
        3
    );
}

#[test]
fn a_list_under_a_key_reads_that_array() {
    let fake = Fake::new();
    fake.json(
        "/repos/a/b/commits/c0ffee/check-runs?per_page=100",
        json!({"total_count": 1, "check_runs": [{"name": "rust"}]}),
    );
    let runs = wait(fake.api().list(
        "/repos/a/b/commits/c0ffee/check-runs?per_page=100",
        Some("check_runs"),
        1000,
    ))
    .expect("runs");
    assert_eq!(runs, [json!({"name": "rust"})]);
}

#[test]
fn a_next_page_on_another_host_is_not_followed() {
    let fake = Fake::new();
    fake.reply(
        "/repos/a/b/issues",
        Reply::Json(
            200,
            json!([{"n": 1}]),
            vec![(
                "link".into(),
                "<https://elsewhere.invalid/x>; rel=\"next\"".into(),
            )],
        ),
    );
    assert_eq!(
        wait(fake.api().list("/repos/a/b/issues", None, 100))
            .expect("one page")
            .len(),
        1
    );
    let seen = fake.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/repos/a/b/issues");
}

#[test]
fn a_log_follows_one_redirect_and_a_missing_log_is_not_found() {
    let fake = Fake::new();
    fake.reply(
        "/repos/a/b/actions/jobs/12/logs",
        Reply::Redirect(format!("{}/blobs/12.txt", fake.base)),
    );
    fake.reply(
        "/blobs/12.txt",
        Reply::Text("\u{feff}2026-11-23T13:01:19Z one\n".into()),
    );
    let api = fake.api();
    assert_eq!(
        wait(api.text("/repos/a/b/actions/jobs/12/logs")).as_deref(),
        Ok("2026-11-23T13:01:19Z one\n")
    );
    assert!(
        wait(api.text("/repos/a/b/actions/jobs/13/logs")).is_err_and(|e| e.kind == Kind::NotFound)
    );
    fake.reply(
        "/repos/a/b/actions/jobs/15/logs",
        Reply::Redirect("/blobs/12.txt".into()),
    );
    assert_eq!(
        wait(api.text("/repos/a/b/actions/jobs/15/logs")).as_deref(),
        Ok("2026-11-23T13:01:19Z one\n"),
        "a relative address is on the same host"
    );
    fake.reply(
        "/repos/a/b/actions/jobs/14/logs",
        Reply::Redirect("http://elsewhere.invalid/14.txt".into()),
    );
    assert!(
        wait(api.text("/repos/a/b/actions/jobs/14/logs")).is_err_and(|e| e.kind == Kind::Invalid),
        "never to a plain address on another host"
    );
}

#[test]
fn a_read_that_redirects_is_not_followed() {
    let fake = Fake::new();
    fake.reply(
        "/repos/a/b",
        Reply::Redirect(format!("{}/repos/a/c", fake.base)),
    );
    assert_eq!(
        wait(fake.api().get("/repos/a/b"))
            .expect_err("no redirect")
            .kind,
        Kind::Invalid
    );
    assert_eq!(fake.seen().len(), 1);
}

#[test]
fn the_newest_answers_are_kept_and_the_oldest_let_go() {
    let mut kept = Kept::default();
    for n in 0..=KEPT {
        kept.keep(&format!("u{n}"), format!("e{n}"), json!(n), None);
    }
    assert!(kept.get("u0").is_none(), "the oldest went");
    assert!(kept.get("u1").is_some());
    assert_eq!(kept.answers.len(), KEPT);
    kept.keep("u1", "again".into(), json!(1), None);
    assert_eq!(
        kept.order.len(),
        KEPT,
        "keeping one again does not count it twice"
    );
}

#[test]
fn the_answer_used_least_recently_goes_first() {
    let mut kept = Kept {
        most: 3,
        ..Kept::default()
    };
    for url in ["a", "b", "c"] {
        kept.keep(url, format!("e-{url}"), json!(url), None);
    }
    kept.changed.clear();
    assert!(kept.used("a").is_some());
    assert!(kept.changed.is_empty(), "a use is no change to store");
    kept.keep("d", "e-d".into(), json!("d"), None);
    assert!(kept.get("b").is_none(), "b was used least recently");
    for url in ["a", "c", "d"] {
        assert!(kept.get(url).is_some(), "{url}");
    }
    assert!(kept.changed.contains("b"), "the drop is marked");
    kept.forget("c");
    assert!(kept.get("c").is_none());
    assert_eq!(kept.order, ["a", "d"]);
    assert!(kept.changed.contains("c"));
}

#[test]
fn a_304_marks_its_answer_used_and_forget_drops_it() {
    let fake = Fake::new();
    for n in 0..3 {
        fake.json(&format!("/r/{n}"), json!(n));
    }
    let api = fake.api().keeping(2);
    wait(api.get("/r/0")).expect("read");
    wait(api.get("/r/1")).expect("read");
    wait(api.get("/r/0")).expect("a 304");
    wait(api.get("/r/2")).expect("read");
    let kept: Vec<String> = api
        .take_kept()
        .into_iter()
        .filter(|(_, b)| b.is_some())
        .map(|(u, _)| u)
        .collect();
    assert_eq!(
        kept,
        [format!("{}/r/0", fake.base), format!("{}/r/2", fake.base)]
    );
    api.forget("/r/0");
    assert_eq!(api.take_kept(), [(format!("{}/r/0", fake.base), None)]);
    wait(api.get("/r/0")).expect("read");
    assert!(
        !fake.seen().last().expect("seen").conditional,
        "asked in full"
    );
}

#[test]
fn a_read_once_sends_no_etag_and_keeps_nothing() {
    let fake = Fake::new();
    fake.json(
        "/repos/a/b/pulls/12/files?per_page=100",
        json!([{"filename": "bell.rs"}]),
    );
    fake.json("/repos/a/b/compare/main...c0ffee", json!({"ahead_by": 1}));
    let api = fake.api();
    for _ in 0..2 {
        assert_eq!(
            wait(api.list_once("/repos/a/b/pulls/12/files?per_page=100", None, 100)),
            Ok(vec![json!({"filename": "bell.rs"})])
        );
        assert_eq!(
            wait(api.get_once("/repos/a/b/compare/main...c0ffee")),
            Ok(json!({"ahead_by": 1}))
        );
    }
    assert!(fake.seen().iter().all(|s| !s.conditional), "no ETag sent");
    assert_eq!(api.take_kept(), Vec::new(), "nothing kept");
}

#[test]
fn a_304_with_nothing_kept_is_asked_again_in_full() {
    let fake = Fake::new();
    fake.reply(
        "/repos/a/b",
        Reply::Turns(vec![
            Reply::NotModified,
            Reply::Json(200, json!({"n": 1}), Vec::new()),
        ]),
    );
    assert_eq!(wait(fake.api().get("/repos/a/b")), Ok(json!({"n": 1})));
    assert_eq!(fake.seen().len(), 2);
}

#[test]
fn an_address_that_is_no_api_is_refused_and_the_sandbox_calls_nothing() {
    assert!(Api::new("ftp://example.com", None).is_err_and(|e| e.kind == Kind::Unconfigured));
    if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
        assert!(Api::from_env().is_err_and(|e| e.message.contains("TEMET_WORK_SANDBOX")));
    }
    assert_eq!(web_host(""), "github.com");
    assert_eq!(web_host("https://git.example.com/"), "git.example.com");
}

#[test]
fn a_call_from_one_of_the_daemons_work_threads_is_answered() {
    let fake = Fake::new();
    fake.json("/repos/a/b", json!({"n": 1}));
    let api = fake.api();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_time()
        .build()
        .expect("runtime");
    let got = runtime
        .block_on(async { tokio::task::spawn_blocking(move || wait(api.get("/repos/a/b"))).await })
        .expect("the work ran");
    assert_eq!(got, Ok(json!({"n": 1})));
}

/// A server that answers each request on a kept-alive connection, then closes
/// that connection a moment later while the client is idle, as a proxy or GitHub
/// does with an idle connection. Counts the connections it took.
fn closes_idle_connections() -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let taken = Arc::new(Mutex::new(0));
    let counted = Arc::clone(&taken);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            *counted.lock().expect("count") += 1;
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    return;
                }
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                        break;
                    }
                }
                let body = r#"{"n":1}"#;
                let mut out = stream.try_clone().expect("clone");
                let _ = write!(
                    out,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\n\r\n{body}",
                    body.len()
                );
                std::thread::sleep(std::time::Duration::from_millis(50));
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    (base, taken)
}

#[test]
fn a_kept_alive_connection_closed_while_idle_is_not_used_again() {
    let (base, taken) = closes_idle_connections();
    let api = Api::new(&base, None).expect("api");
    assert_eq!(wait(api.get("/a")), Ok(json!({"n": 1})));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(
        wait(api.get("/b")),
        Ok(json!({"n": 1})),
        "the next read works"
    );
    assert_eq!(*taken.lock().expect("count"), 2, "on a new connection");
}

#[test]
fn the_api_can_be_dropped_inside_a_runtime() {
    let api = Api::new("http://127.0.0.1:9", None).expect("api");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_time()
        .build()
        .expect("runtime");
    runtime.block_on(async move { drop(api) });
}

/// A fixed time, in ms since 1970, the rate-limit tests start at.
const T: u64 = 1_795_932_415_000;

/// The fake's Api on a clock the test moves, starting at [`T`].
fn on_clock(fake: &Fake) -> (Api, Arc<std::sync::atomic::AtomicU64>) {
    let clock = Arc::new(std::sync::atomic::AtomicU64::new(T));
    let mut api = fake.api();
    let read = Arc::clone(&clock);
    api.now = Arc::new(move || read.load(std::sync::atomic::Ordering::SeqCst));
    (api, clock)
}

fn set(clock: &std::sync::atomic::AtomicU64, ms: u64) {
    clock.store(ms, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn a_rate_limit_holds_every_request_until_its_reset() {
    let fake = Fake::new();
    let reset = (T / 1000 + 120).to_string();
    fake.reply(
        "/repos/ankh-morpork/watch/issues",
        Reply::Json(
            403,
            json!({"message": "API rate limit exceeded"}),
            vec![
                ("x-ratelimit-remaining".into(), "0".into()),
                ("x-ratelimit-reset".into(), reset),
            ],
        ),
    );
    let (api, clock) = on_clock(&fake);
    let first = wait(api.get("/repos/ankh-morpork/watch/issues")).expect_err("limited");
    assert_eq!(first.kind, Kind::RateLimit);

    let api = Arc::new(api);
    #[cfg(feature = "tracker")]
    let tracker = crate::tracker::GitHub::on(Ok(api.clone()), None);
    #[cfg(feature = "tracker")]
    assert_eq!(
        ::tracker::Tracker::held_until_ms(&tracker),
        Some(T + 120_000)
    );
    assert_eq!(api.held_until_ms(), Some(T + 120_000));
    set(&clock, T + 60_000);
    let held = wait(api.get("/repos/ankh-morpork/watch/pulls")).expect_err("held");
    assert_eq!(held.kind, Kind::RateLimit);
    assert_eq!(held.status, None);
    assert!(held.message.contains(&iso(T + 120_000)), "{held}");
    assert!(held.message.contains("in 60 s"), "{held}");
    assert_eq!(fake.seen().len(), 1);

    set(&clock, T + 121_000);
    assert_eq!(api.held_until_ms(), None);
    #[cfg(feature = "tracker")]
    assert_eq!(::tracker::Tracker::held_until_ms(&tracker), None);
    fake.json("/repos/ankh-morpork/watch/pulls", json!([]));
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch/pulls")),
        Ok(json!([]))
    );
    assert_eq!(fake.seen().len(), 2);
}

#[test]
fn a_429_holds_requests_for_its_retry_after() {
    let fake = Fake::new();
    fake.reply(
        "/repos/ankh-morpork/watch/issues",
        Reply::Json(
            429,
            json!({"message": "Too many requests"}),
            vec![("retry-after".into(), "30".into())],
        ),
    );
    let (api, clock) = on_clock(&fake);
    let first = wait(api.get("/repos/ankh-morpork/watch/issues")).expect_err("limited");
    assert_eq!(first.kind, Kind::RateLimit);

    set(&clock, T + 20_000);
    let held = wait(api.post(
        "/repos/ankh-morpork/watch/issues",
        &json!({"title": "Vimes"}),
    ))
    .expect_err("held");
    assert_eq!(held.kind, Kind::RateLimit);
    assert!(held.message.contains(&iso(T + 30_000)), "{held}");
    assert_eq!(fake.seen().len(), 1);

    set(&clock, T + 31_000);
    fake.json("/repos/ankh-morpork/watch/pulls", json!([]));
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch/pulls")),
        Ok(json!([]))
    );
    assert_eq!(fake.seen().len(), 2);
}

#[test]
fn a_later_answer_never_shortens_a_hold() {
    let fake = Fake::new();
    let reset = (T / 1000 + 40 * 60).to_string();
    fake.reply(
        "/repos/ankh-morpork/watch/issues",
        Reply::Json(
            403,
            json!({"message": "API rate limit exceeded"}),
            vec![
                ("x-ratelimit-remaining".into(), "0".into()),
                ("x-ratelimit-reset".into(), reset),
            ],
        ),
    );
    let (api, clock) = on_clock(&fake);
    wait(api.get("/repos/ankh-morpork/watch/issues")).expect_err("limited");

    set(&clock, T + 1_000);
    api.hold_after(&Answer {
        status: StatusCode::FORBIDDEN,
        headers: HeaderMap::new(),
        body: br#"{"message":"You have exceeded a secondary rate limit"}"#.to_vec(),
    });

    set(&clock, T + 61_000);
    let held = wait(api.get("/repos/ankh-morpork/watch/pulls")).expect_err("held");
    assert_eq!(held.kind, Kind::RateLimit);
    assert!(held.message.contains(&iso(T + 40 * 60_000)), "{held}");
    assert_eq!(fake.seen().len(), 1);
}

#[test]
fn a_rate_limit_that_gives_no_time_holds_for_a_minute() {
    let fake = Fake::new();
    fake.reply(
        "/repos/ankh-morpork/watch/issues",
        Reply::Json(
            403,
            json!({"message": "You have exceeded a secondary rate limit"}),
            Vec::new(),
        ),
    );
    let (api, clock) = on_clock(&fake);
    let first = wait(api.get("/repos/ankh-morpork/watch/issues")).expect_err("limited");
    assert_eq!(first.kind, Kind::RateLimit);

    set(&clock, T + 50_000);
    let held = wait(api.get("/repos/ankh-morpork/watch/pulls")).expect_err("held");
    assert_eq!(held.kind, Kind::RateLimit);
    assert_eq!(fake.seen().len(), 1);

    set(&clock, T + 61_000);
    fake.json("/repos/ankh-morpork/watch/pulls", json!([]));
    assert_eq!(
        wait(api.get("/repos/ankh-morpork/watch/pulls")),
        Ok(json!([]))
    );
    assert_eq!(fake.seen().len(), 2);
}

#[test]
fn a_hold_is_at_most_an_hour_and_a_past_reset_holds_a_minute() {
    let answer = |headers: &[(&'static str, &str)]| {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.insert(*name, HeaderValue::from_str(value).expect("header"));
        }
        Answer {
            status: StatusCode::FORBIDDEN,
            headers: map,
            body: Vec::new(),
        }
    };
    assert_eq!(
        hold_until(&answer(&[("retry-after", "86400")]), T),
        T + 3_600_000
    );
    let past = (T / 1000 - 10).to_string();
    assert_eq!(
        hold_until(&answer(&[("x-ratelimit-reset", past.as_str())]), T),
        T + 60_000
    );
}
