//! The webhook poster against a local listener: the notify contract, the body
//! it sends, and the address read again at each post.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use notify::contract::{self, Harness};
use notify::{PostError, Poster};
use webhook::notify::Webhook;

/// Polls `future` on this thread until it is ready: the poster runs its
/// network on a runtime of its own.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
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

/// One request the listener read.
#[derive(Clone, Debug)]
struct Request {
    method: String,
    content_type: String,
    body: String,
}

/// A local HTTP listener that keeps each request and answers each with the
/// next status of its list, then 200.
struct Listener {
    address: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

fn listen(statuses: &[u16]) -> Listener {
    let socket = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!(
        "http://{}/services/T0/B0/k3y",
        socket.local_addr().expect("address")
    );
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let kept = Arc::clone(&requests);
    let mut statuses: VecDeque<u16> = statuses.iter().copied().collect();
    std::thread::spawn(move || {
        for stream in socket.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let method = line
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string();
            let mut headers = BTreeMap::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    headers.insert(name.trim().to_lowercase(), value.trim().to_string());
                }
            }
            let length: usize = headers
                .get("content-length")
                .and_then(|l| l.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            kept.lock().expect("requests").push(Request {
                method,
                content_type: headers.get("content-type").cloned().unwrap_or_default(),
                body: String::from_utf8_lossy(&body).into_owned(),
            });
            let status = statuses.pop_front().unwrap_or(200);
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
            );
        }
    });
    Listener { address, requests }
}

/// An address nothing listens on: a socket bound and closed.
fn closed() -> String {
    let socket = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!("http://{}/hook", socket.local_addr().expect("address"));
    drop(socket);
    address
}

/// The text of each request's JSON body.
fn texts(requests: &[Request]) -> Vec<String> {
    requests
        .iter()
        .map(|r| {
            let body: serde_json::Value = serde_json::from_str(&r.body).expect("JSON");
            body["text"].as_str().expect("a text").to_string()
        })
        .collect()
}

type Vars = Arc<Mutex<BTreeMap<String, String>>>;

fn poster(vars: &Vars) -> Webhook {
    let vars = Arc::clone(vars);
    Webhook::with_env(Arc::new(move |name| {
        vars.lock().expect("vars").get(name).cloned()
    }))
}

struct Local {
    vars: Vars,
    open: Listener,
}

impl Harness for Local {
    fn reachable(&mut self) -> String {
        "env:WATCH_HOOK".into()
    }
    fn taken(&mut self) -> Vec<String> {
        texts(&self.open.requests.lock().expect("requests"))
    }
    fn refusing(&mut self) -> String {
        "env:CLOSED_HOOK".into()
    }
    fn address(&self, reference: &str) -> String {
        let name = reference.trim_start_matches("env:");
        self.vars.lock().expect("vars")[name].clone()
    }
    fn unset(&self) -> String {
        "NOBODY_SET_THIS".into()
    }
}

#[test]
fn passes_the_notify_contract_against_a_local_listener() {
    let open = listen(&[]);
    let vars: Vars = Arc::new(Mutex::new(BTreeMap::from([
        ("WATCH_HOOK".to_string(), open.address.clone()),
        ("CLOSED_HOOK".to_string(), closed()),
    ])));
    let webhook = poster(&vars);
    assert_eq!(contract::check(&webhook, &mut Local { vars, open }), Ok(()));
}

#[test]
fn posts_json_with_the_text_escaped_so_a_title_mentions_no_one() {
    let open = listen(&[]);
    let vars: Vars = Arc::new(Mutex::new(BTreeMap::from([(
        "HOOK".to_string(),
        open.address.clone(),
    )])));
    let webhook = poster(&vars);
    block_on(webhook.post("env:HOOK", "watch#12 <!channel> & co")).expect("posted");
    let requests = open.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].content_type, "application/json");
    assert_eq!(texts(&requests), ["watch#12 &lt;!channel&gt; &amp; co"]);
}

#[test]
fn reads_the_address_again_at_each_post() {
    let (first, second) = (listen(&[]), listen(&[]));
    let vars: Vars = Arc::new(Mutex::new(BTreeMap::from([(
        "HOOK".to_string(),
        first.address.clone(),
    )])));
    let webhook = poster(&vars);
    block_on(webhook.post("env:HOOK", "one")).expect("posted");
    vars.lock()
        .expect("vars")
        .insert("HOOK".into(), second.address.clone());
    block_on(webhook.post("env:HOOK", "two")).expect("posted");
    assert_eq!(texts(&first.requests.lock().expect("requests")), ["one"]);
    assert_eq!(texts(&second.requests.lock().expect("requests")), ["two"]);
}

#[test]
fn an_answer_that_is_not_a_success_fails_by_its_status_and_a_closed_port_by_its_kind() {
    let failing = listen(&[500]);
    let refusing = closed();
    let vars: Vars = Arc::new(Mutex::new(BTreeMap::from([
        ("FAILING".to_string(), failing.address.clone()),
        ("REFUSING".to_string(), refusing.clone()),
    ])));
    let webhook = poster(&vars);
    assert_eq!(
        block_on(webhook.post("env:FAILING", "one")),
        Err(PostError::Failed("status 500".into()))
    );
    let Err(PostError::Failed(why)) = block_on(webhook.post("env:REFUSING", "one")) else {
        panic!("a closed port took the post");
    };
    assert_eq!(why, "connection refused");
    assert!(!why.contains(&refusing));
}

#[test]
fn an_attempt_with_no_answer_in_time_fails_as_a_timeout() {
    // A listener that takes the connection and never answers.
    let socket = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!("http://{}/hook", socket.local_addr().expect("address"));
    std::thread::spawn(move || {
        let held: Vec<_> = socket.incoming().flatten().collect();
        drop(held);
    });
    let vars: Vars = Arc::new(Mutex::new(BTreeMap::from([("SLOW".to_string(), address)])));
    let webhook = poster(&vars).timeout(std::time::Duration::from_millis(200));
    assert_eq!(
        block_on(webhook.post("env:SLOW", "one")),
        Err(PostError::Failed("no answer in 0.2 s".into()))
    );
}
