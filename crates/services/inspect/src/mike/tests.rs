use super::*;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::net::TcpListener;
use std::sync::Arc;

const SESSION: &str = "5c1d6e2a-8b3f-4c7d-9e0a-1f2b3c4d5e6f";

/// Polls `future` on this thread until it is ready: the service runs its
/// network on a runtime of its own.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(out) => return out,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}

fn note() -> Written {
    Written {
        id: "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b".into(),
        issue: ::mike::IssueId::new("ankh", "1"),
        kind: ::mike::NoteKind::Handoff,
        by: None,
        stage: Some("implement".into()),
        round: Some(2),
        step: None,
        session: Some(SESSION.into()),
        heads: Default::default(),
        replaces: None,
        at: 0,
        at_ms: 0,
        text: "The tower clock runs; the chime does not".into(),
    }
}

/// A server that takes one request for each answer of `answers`, in order,
/// gives the status and body the router gives its path, and hands back each
/// request it got: its request line, then its body.
fn server(
    answers: usize,
    route: impl Fn(&str) -> (&'static str, Vec<u8>) + Send + 'static,
) -> (Inspect, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let got = std::thread::spawn(move || {
        let mut got = Vec::new();
        for _ in 0..answers {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut first = String::new();
            reader.read_line(&mut first).expect("a line");
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("a line");
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().expect("a length");
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("the body");
            let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
            let (status, answer) = route(&path);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                answer.len()
            )
            .and_then(|()| stream.write_all(&answer));
            got.push(
                first.trim_end().to_string() + "\n" + &String::from_utf8(body).expect("UTF-8"),
            );
        }
        got
    });
    let api = Inspect::at(&format!("http://127.0.0.1:{port}")).expect("an address");
    (api, got)
}

fn json(v: Value) -> Vec<u8> {
    v.to_string().into_bytes()
}

/// mike's three answers for a session a person corrected twice in, with one
/// turn accepted, one verdict and one lesson.
fn mike_answers(path: &str) -> (&'static str, Vec<u8>) {
    let tail = path.rsplit_once('/').map_or(path, |(_, t)| t);
    let body = match tail {
        "operator-turns" => json(serde_json::json!([
            {"turn_id": 41, "session_id": SESSION, "user_prompt": "No, the other clock tower",
             "final_assistant_text": "Mending it", "outcome": "corrected",
             "outcome_evidence": "the person named another tower"},
            {"turn_id": 42, "session_id": SESSION, "user_prompt": "Good",
             "final_assistant_text": "Done", "outcome": "accepted", "outcome_evidence": null},
            {"turn_id": 44, "session_id": SESSION, "user_prompt": "x".repeat(1_500),
             "final_assistant_text": "", "outcome": "corrected", "outcome_evidence": null},
        ])),
        "verdicts?limit=500" => json(serde_json::json!({
            "session_id": SESSION, "total": 1, "offset": 0, "limit": 500, "end": true,
            "verdicts": [{"id": 7, "outcome": "partial", "quality_score": 0.62,
                          "rationale": "It mended the wrong clock first",
                          "judge_model": "judge-model", "rubric_id": "session-end"}],
        })),
        "lessons" => json(serde_json::json!({
            "injected": [{"lesson_id": 3728, "lesson_text": "Read the issue before the code",
                          "kind": "correction", "injection_count": 2, "origins": []}],
            "injected_count": 1, "recorded": [], "recorded_count": 0, "arm": "mod",
        })),
        t if t == SESSION => json(serde_json::json!({
            "session_id": SESSION, "total_tokens": null,
            "token_usage": {"input_tokens": 100, "output_tokens": 200,
                            "cache_read_tokens": 3000, "cache_write_tokens": 40,
                            "response_count": 9, "by_model": []},
        })),
        t if t.starts_with("file-writes?") => json(serde_json::json!({
            "total_count": 2, "offset": 0, "limit": 500,
            "files": [{"file_path": "crates/clock/src/lib.rs", "write_count": 5},
                      {"file_path": "crates/clock/src/bell.rs", "write_count": 2}],
        })),
        t if t.starts_with("time_spent?") => json(serde_json::json!({
            "totals": {"wait_seconds": 3.383, "model_seconds": 79.88, "answers": 15},
            "by_kind": [], "slow_commands": [],
        })),
        _ => return ("404 Not Found", Vec::new()),
    };
    ("200 OK", body)
}

#[test]
fn the_reads_give_the_sessions_corrections_verdicts_lessons_tokens_rewrites_and_wait() {
    let (api, got) = server(6, mike_answers);
    let found = block_on(api.feedback(SESSION)).expect("read");
    let requests = got.join().expect("server");
    let lines: Vec<&str> = requests.iter().filter_map(|r| r.lines().next()).collect();
    assert_eq!(
        lines,
        [
            format!("GET /api/sessions/{SESSION}/operator-turns HTTP/1.1"),
            format!("GET /api/sessions/{SESSION}/verdicts?limit=500 HTTP/1.1"),
            format!("GET /api/sessions/{SESSION}/lessons HTTP/1.1"),
            format!("GET /api/sessions/{SESSION} HTTP/1.1"),
            format!("GET /api/file-writes?session_id={SESSION}&limit=500 HTTP/1.1"),
            format!("GET /api/time_spent?session_id={SESSION} HTTP/1.1"),
        ]
    );
    assert_eq!(
        (found.tokens, found.rewrites, found.waited_ms),
        (Some(3_340), Some(5), Some(3_383))
    );
    assert_eq!(found.read, Read::Found);
    assert!(found.judged);
    let turns: Vec<&str> = found.corrections.iter().map(|c| c.turn.as_str()).collect();
    assert_eq!(turns, ["41", "44"]);
    assert_eq!(
        found.corrections[0].evidence.as_deref(),
        Some("the person named another tower")
    );
    assert_eq!(found.corrections[1].prompt.chars().count(), 1_000);
    assert_eq!(
        found.verdicts,
        vec![SessionVerdict {
            judge: "judge-model".into(),
            rubric: Some("session-end".into()),
            verdict: "partial".into(),
            score_hundredths: Some(62),
            reason: "It mended the wrong clock first".into(),
        }]
    );
    assert_eq!(
        found.lessons,
        vec![GivenLesson {
            id: "3728".into(),
            text: "Read the issue before the code".into()
        }]
    );
    assert_eq!(found.arm.as_deref(), Some("mod"));
}

#[test]
fn each_list_keeps_twenty() {
    let turns: Vec<Value> = (0..25)
        .map(|n| serde_json::json!({"turn_id": n, "user_prompt": "No", "outcome": "corrected"}))
        .collect();
    let verdicts: Vec<Value> = (0..25)
        .map(|_| serde_json::json!({"outcome": "pass", "judge_model": "judge-model"}))
        .collect();
    let lessons: Vec<Value> = (0..25)
        .map(|n| serde_json::json!({"lesson_id": n, "lesson_text": "Read first"}))
        .collect();
    let found = feedback_of(
        &Value::Array(turns),
        &serde_json::json!({ "verdicts": verdicts }),
        &serde_json::json!({ "injected": lessons }),
        &Value::Null,
        &Value::Null,
        &Value::Null,
    );
    assert_eq!(
        (
            found.corrections.len(),
            found.verdicts.len(),
            found.lessons.len()
        ),
        (20, 20, 20)
    );
    assert_eq!(found.arm, None);
    assert_eq!(
        (found.tokens, found.rewrites, found.waited_ms),
        (None, None, None)
    );
}

#[test]
fn a_session_mike_does_not_hold_is_missing() {
    let (api, got) = server(1, |_| ("404 Not Found", b"unknown session".to_vec()));
    let found = block_on(api.feedback(SESSION)).expect("read");
    assert_eq!(got.join().expect("server").len(), 1);
    assert_eq!(found.read, Read::Missing);
    assert!(!found.judged);
}

#[test]
fn a_503_is_an_error() {
    let (api, got) = server(1, |_| ("503 Service Unavailable", Vec::new()));
    let why = block_on(api.feedback(SESSION)).expect_err("failed");
    got.join().expect("server");
    assert_eq!(why, "mike answered 503");
}

#[test]
fn an_answer_over_the_cap_is_an_error() {
    let (api, got) = server(1, |_| ("200 OK", vec![b' '; ANSWER_BYTES + 1]));
    let why = block_on(api.feedback(SESSION)).expect_err("too long");
    got.join().expect("server");
    assert_eq!(why, "mike's answer is over 4 MiB");
}

#[test]
fn an_outcome_is_one_post_of_kind_outcome_on_its_session() {
    let (api, got) = server(1, |_| ("201 Created", Vec::new()));
    let outcome = StepOutcome {
        issue: ::mike::IssueId::new("ankh", "1"),
        step: 3,
        stage: "plan".into(),
        seat: None,
        result: None,
        stage_round: 2,
        stage_ran_again: false,
        stages: [("plan".to_string(), 2)].into(),
        run_again: 0,
        unfinished: 0,
        loop_counts: None,
    };
    block_on(api.post_outcome(SESSION, &outcome)).expect("posted");
    let requests = got.join().expect("server");
    assert_eq!(requests.len(), 1);
    let (line, body) = requests[0].split_once('\n').expect("a body");
    assert_eq!(line, format!("POST /api/sessions/{SESSION}/notes HTTP/1.1"));
    let body: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(body["kind"], "outcome");
    assert_eq!(body["title"], "temet-work outcome of step 3 of ankh#1");
    assert_eq!(body["data"]["stage_round"], 2);
    assert_eq!(body["data"].get("loop_counts"), None);
}

#[test]
fn a_note_is_one_post_on_its_session_with_its_kind_title_and_text() {
    let (api, got) = server(1, |_| ("200 OK", Vec::new()));
    let note = note();
    block_on(api.write(SESSION, &note)).expect("written");
    let request = got.join().expect("server").remove(0);
    let (line, json) = request.split_once('\n').expect("a body");
    assert_eq!(line, format!("POST /api/sessions/{SESSION}/notes HTTP/1.1"));
    let json: Value = serde_json::from_str(json).expect("JSON");
    assert_eq!(json["kind"], "handoff");
    assert_eq!(json["title"], "temet-work handoff on ankh#1");
    assert_eq!(json["body"], "The tower clock runs; the chime does not");
    assert_eq!(json["data"]["round"], 2);
}

#[test]
fn an_answer_that_is_not_a_success_or_a_bad_session_id_is_an_error() {
    let (api, got) = server(1, |_| ("404 Not Found", Vec::new()));
    let why = block_on(api.write("5c1d6e2a", &note())).expect_err("unknown session");
    got.join().expect("server");
    assert!(why.contains("404"), "{why}");
    let why = block_on(api.write("../admin", &note())).expect_err("not an id");
    assert!(why.contains("not a session id"), "{why}");
}

#[test]
fn the_address_is_read_with_its_port_and_path() {
    assert_eq!(
        Inspect::at("http://127.0.0.1:9989/").map(|i| i.address().clone()),
        Some(Address {
            host: "127.0.0.1".into(),
            port: 9989,
            base: String::new()
        })
    );
    assert_eq!(
        Inspect::at("http://mike.invalid/inspect")
            .map(|i| (i.address.port, i.address.base.clone())),
        Some((80, "inspect".into()))
    );
    assert!(Inspect::at("https://mike.invalid").is_none());
    assert!(Inspect::at("http://:9989").is_none());
}

#[test]
fn the_lesson_post_and_delete_use_mikes_routes() {
    let (api, got) = server(2, |path| {
        if path == "/api/lessons" {
            (
                "201 Created",
                json(serde_json::json!({
                    "id": 3728, "kind": "convention", "text": "Wind the tower clock forwards",
                    "related_sessions": [], "neighbour_lessons": [], "near_lessons": [],
                })),
            )
        } else {
            ("204 No Content", Vec::new())
        }
    });
    let lesson = NewLesson {
        project_path: "/home/vimes/ankh-morpork/watch".into(),
        kind: "convention".into(),
        text: "Wind the tower clock forwards".into(),
        session: Some(SESSION.into()),
    };
    let id = block_on(api.lesson(&lesson)).expect("posted");
    assert_eq!(id, "3728");
    block_on(api.forget(&id)).expect("deleted");
    let requests = got.join().expect("server");
    let (line, body) = requests[0].split_once('\n').expect("a body");
    assert_eq!(line, "POST /api/lessons HTTP/1.1");
    let body: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(
        body,
        serde_json::json!({
            "project_path": "/home/vimes/ankh-morpork/watch",
            "kind": "convention",
            "text": "Wind the tower clock forwards",
            "session_id": SESSION,
        })
    );
    assert_eq!(
        requests[1].lines().next(),
        Some("DELETE /api/lessons/3728 HTTP/1.1")
    );
    let why = block_on(api.forget("../admin")).expect_err("not an id");
    assert!(why.contains("not a lesson id"), "{why}");
}
