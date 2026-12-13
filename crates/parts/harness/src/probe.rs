use super::session::Targets;
use reqwest::{Client, Response, Url, header::HeaderMap};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::time::timeout;

const MAX: usize = 1 << 20;
const VERSION: &str = "2025-06-18";

pub fn effective(base: &str, get: impl Fn(&str) -> Option<String>) -> String {
    let Ok(url) = Url::parse(base) else {
        return base.into();
    };
    let host = url.host_str().unwrap_or_default();
    let bypass = get("NO_PROXY")
        .or_else(|| get("no_proxy"))
        .unwrap_or_default();
    if bypass.split(',').any(|item| {
        let item = item.trim().trim_start_matches("*.").trim_start_matches('.');
        let name = item
            .rsplit_once(':')
            .filter(|(_, p)| p.parse::<u16>().ok() == url.port_or_known_default())
            .map_or(item, |(n, _)| n);
        name == "*"
            || host.eq_ignore_ascii_case(name)
            || host
                .to_lowercase()
                .ends_with(&format!(".{}", name.to_lowercase()))
    }) {
        return base.into();
    }
    let variable = if url.scheme() == "http" {
        "HTTP_PROXY"
    } else {
        "HTTPS_PROXY"
    };
    get(variable)
        .or_else(|| get(&variable.to_lowercase()))
        .or_else(|| get("ALL_PROXY"))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| base.into())
}

trait Probe {
    async fn connect(&mut self, host: &str, port: u16) -> Result<(), ()>;
    async fn server(&mut self, entry: &Value) -> Result<(), ()>;
}

pub fn run(targets: &Targets, names: &[String], start: Instant) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "cannot run readiness check")?;
    let result = runtime.block_on(check(&mut Network, targets, names, start));
    runtime.shutdown_background();
    result
}

async fn check(
    probe: &mut impl Probe,
    targets: &Targets,
    names: &[String],
    start: Instant,
) -> Result<(), String> {
    let left = || Duration::from_secs(29).saturating_sub(start.elapsed());
    let url = Url::parse(&targets.endpoint).map_err(|_| "invalid endpoint")?;
    let host = url
        .host_str()
        .ok_or("invalid endpoint")?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or("invalid endpoint port")?;
    let target = format!("endpoint {host}:{port}");
    timeout(
        left().min(Duration::from_secs(1)),
        probe.connect(host, port),
    )
    .await
    .map_err(|_| format!("{target} timed out"))?
    .map_err(|_| format!("{target} did not answer"))?;
    let mut seen = BTreeSet::new();
    for name in names.iter().filter(|name| seen.insert(*name)) {
        let entry = targets
            .servers
            .get(name)
            .ok_or_else(|| format!("server {name} missing"))?;
        timeout(left().min(Duration::from_secs(10)), probe.server(entry))
            .await
            .map_err(|_| format!("server {name} timed out"))?
            .map_err(|_| format!("server {name} failed its handshake"))?;
    }
    Ok(())
}

struct Network;

impl Probe for Network {
    async fn connect(&mut self, host: &str, port: u16) -> Result<(), ()> {
        tokio::net::TcpStream::connect((host, port))
            .await
            .map(drop)
            .map_err(|_| ())
    }

    async fn server(&mut self, entry: &Value) -> Result<(), ()> {
        match entry
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or(if entry.get("url").is_some() {
                "http"
            } else {
                "stdio"
            }) {
            "stdio" => stdio(entry).await,
            "http" | "sse" => http(entry).await,
            _ => Err(()),
        }
    }
}

fn messages() -> [Value; 3] {
    [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":VERSION,"capabilities":{},"clientInfo":{"name":"temet-work","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    ]
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn valid_tool(tool: &Value) -> bool {
    let schema = &tool["inputSchema"];
    nonempty(&tool["name"])
        && schema["type"] == "object"
        && schema.get("properties").is_none_or(Value::is_object)
        && schema
            .get("required")
            .is_none_or(|r| r.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
}

fn reply(body: &[u8], id: &Value) -> Result<Value, ()> {
    let mut value: Value = serde_json::from_slice(body).map_err(|_| ())?;
    if value["jsonrpc"] != "2.0" || value["id"] != *id || value.get("error").is_some() {
        return Err(());
    }
    let result = value["result"].take();
    let valid = match id.as_u64() {
        Some(1) => {
            result["protocolVersion"] == VERSION
                && result["capabilities"]["tools"].is_object()
                && nonempty(&result["serverInfo"]["name"])
                && nonempty(&result["serverInfo"]["version"])
        }
        Some(2) => result["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().all(valid_tool)),
        _ => false,
    };
    valid.then_some(result).ok_or(())
}

struct Server(tokio::process::Child);

impl Server {
    fn terminate(&mut self) {
        if let Some(id) = self.0.id() {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(id as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
            let _ = self.0.start_kill();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.terminate();
    }
}

async fn stdio(entry: &Value) -> Result<(), ()> {
    let mut command = tokio::process::Command::new(
        entry["command"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(())?,
    );
    if let Some(args) = entry.get("args") {
        for arg in args.as_array().ok_or(())? {
            command.arg(arg.as_str().ok_or(())?);
        }
    }
    if let Some(env) = entry.get("env") {
        for (k, v) in env.as_object().ok_or(())? {
            command.env(k, v.as_str().ok_or(())?);
        }
    }
    for key in [
        "TEMET_WORK_AGENT_TOKEN",
        "TEMET_WORK_READINESS",
        "TEMET_WORK_AGENT",
        "TEMET_WORK_CHECK_CWD",
    ] {
        command.env_remove(key);
    }
    command
        .env("TEMET_WORK_PERSON_TOKEN", "")
        .process_group(0)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = Server(command.spawn().map_err(|_| ())?);
    let mut input = child.0.stdin.take().ok_or(())?;
    let mut output = BufReader::new(child.0.stdout.take().ok_or(())?.take(MAX as u64));
    let exchange = async {
        for message in messages() {
            input
                .write_all(format!("{message}\n").as_bytes())
                .await
                .map_err(|_| ())?;
            if let Some(id) = message.get("id") {
                let mut line = Vec::new();
                output.read_until(b'\n', &mut line).await.map_err(|_| ())?;
                reply(&line, id)?;
            }
        }
        Ok(())
    };
    let result = exchange.await;
    drop(input);
    child.terminate();
    child.0.wait().await.map_err(|_| ())?;
    result
}

struct Stream {
    response: Response,
    bytes: Vec<u8>,
    read: usize,
}

impl Stream {
    fn new(response: Response) -> Self {
        Self {
            response,
            bytes: vec![],
            read: 0,
        }
    }

    async fn read(&mut self, events: bool) -> Result<Vec<u8>, ()> {
        loop {
            if events {
                while let Some(end) = self.bytes.iter().position(|b| *b == b'\n') {
                    let line: Vec<_> = self.bytes.drain(..=end).collect();
                    if let Some(value) = line.strip_prefix(b"data:") {
                        return Ok(value.to_vec());
                    }
                }
            }
            let Some(chunk) = self.response.chunk().await.map_err(|_| ())? else {
                return if events {
                    Err(())
                } else {
                    Ok(std::mem::take(&mut self.bytes))
                };
            };
            self.read += chunk.len();
            if self.read > MAX {
                return Err(());
            }
            self.bytes.extend_from_slice(&chunk);
        }
    }
}

async fn http(entry: &Value) -> Result<(), ()> {
    let mut url = Url::parse(entry["url"].as_str().ok_or(())?).map_err(|_| ())?;
    let mut headers = HeaderMap::new();
    if let Some(values) = entry.get("headers") {
        for (k, v) in values.as_object().ok_or(())? {
            headers.insert(
                k.parse::<reqwest::header::HeaderName>().map_err(|_| ())?,
                v.as_str().ok_or(())?.parse().map_err(|_| ())?,
            );
        }
    }
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| ())?;
    let mut events = None;
    if entry["type"] == "sse" {
        let response = client
            .get(url.clone())
            .headers(headers.clone())
            .header("accept", "text/event-stream")
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let mut stream = Stream::new(response);
        let bytes = stream.read(true).await?;
        let post = url
            .join(std::str::from_utf8(&bytes).map_err(|_| ())?.trim())
            .map_err(|_| ())?;
        if post.origin() != url.origin() {
            return Err(());
        }
        url = post;
        events = Some(stream);
    }
    for message in messages() {
        let response = client
            .post(url.clone())
            .headers(headers.clone())
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .body(message.to_string())
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let Some(id) = message.get("id") else {
            continue;
        };
        if let Some(session) = response.headers().get("mcp-session-id") {
            headers.insert("mcp-session-id", session.clone());
        }
        let sse = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"));
        let body = if let Some(stream) = &mut events {
            stream.read(true).await?
        } else {
            Stream::new(response).read(sse).await?
        };
        let result = reply(&body, id)?;
        if let Some(version) = result["protocolVersion"].as_str() {
            headers.insert("mcp-protocol-version", version.parse().map_err(|_| ())?);
        }
    }
    Ok(())
}

#[test]
fn readiness_checks_only_the_launch_targets() {
    #[derive(Default)]
    struct Fake {
        connects: usize,
        calls: Vec<String>,
        fail: bool,
    }
    impl Probe for Fake {
        async fn connect(&mut self, host: &str, port: u16) -> Result<(), ()> {
            assert_eq!((host, port), ("watch.invalid", 443));
            self.connects += 1;
            if self.fail { Err(()) } else { Ok(()) }
        }
        async fn server(&mut self, entry: &Value) -> Result<(), ()> {
            self.calls.push(entry["type"].as_str().unwrap().into());
            if entry["slow"] == true {
                return std::future::pending().await;
            }
            if let Some(replies) = entry["replies"].as_array() {
                for (index, body) in replies.iter().enumerate() {
                    reply(&serde_json::to_vec(body).unwrap(), &json!(index + 1))?;
                }
            }
            if entry["bad"] == true {
                Err(())
            } else {
                Ok(())
            }
        }
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut fake = Fake::default();
            let mut targets =
                Targets::endpoint("https://vimes:secret@watch.invalid/private?secret");
            targets
                .servers
                .insert("ask".into(), json!({"type":"stdio","command":"ask-kit"}));
            targets.servers.insert(
                "post".into(),
                json!({"type":"http","url":"https://post.invalid"}),
            );
            targets
                .servers
                .insert("extra".into(), json!({"type":"stdio","bad":true}));
            check(&mut fake, &targets, &[], Instant::now())
                .await
                .unwrap();
            assert!(fake.calls.is_empty());
            let names = ["ask", "post", "ask"].map(String::from);
            check(&mut fake, &targets, &names, Instant::now())
                .await
                .unwrap();
            assert_eq!(fake.calls, ["stdio", "http"]);
            for name in ["missing", "extra"] {
                let why = check(&mut fake, &targets, &[name.into()], Instant::now())
                    .await
                    .unwrap_err();
                assert!(why.contains(name) && !why.contains("secret"), "{why}");
            }
            targets
                .servers
                .insert("slow".into(), json!({"slow":true,"type":"sse"}));
            let why = check(
                &mut fake,
                &targets,
                &["slow".into()],
                Instant::now() - Duration::from_secs(30),
            )
            .await
            .unwrap_err();
            assert_eq!(why, "server slow timed out");
            fake.fail = true;
            let why = check(&mut fake, &targets, &names, Instant::now())
                .await
                .unwrap_err();
            assert_eq!(why, "endpoint watch.invalid:443 did not answer");
            assert_eq!((fake.connects, fake.calls.len()), (6, 4));
            assert!(
                reply(
                    br#"{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}"#,
                    &json!(2)
                )
                .is_ok()
            );
            assert!(
                reply(
                    br#"{"jsonrpc":"2.0","id":2,"error":{"message":"secret"}}"#,
                    &json!(2)
                )
                .is_err()
            );
            fake.fail = false;
            let init = json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":VERSION,"capabilities":{"tools":{}},"serverInfo":{"name":"watch","version":"1"}}});
            let list = json!({"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"bell","inputSchema":{"type":"object"}}]}});
            let cases = [
                ("/0/result/protocolVersion", json!("")),
                ("/0/result/protocolVersion", json!("unknown")),
                ("/0/result/capabilities", json!({})),
                ("/0/result/serverInfo", Value::Null),
                ("/0/result/serverInfo/version", json!(3)),
                ("/0/result/serverInfo/name", json!("")),
                ("/1/result/tools/0", Value::Null),
                ("/1/result/tools/0/name", json!("")),
                ("/1/result/tools/0/inputSchema", json!({})),
                ("/1/result/tools/0/inputSchema/type", json!("array")),
            ];
            let count = cases.len();
            let replies = json!([init, list]);
            fake.calls.clear();
            for (path, bad) in cases.into_iter().chain([("", Value::Null)]) {
                let mut responses = replies.clone();
                if !path.is_empty() {
                    *responses.pointer_mut(path).unwrap() = bad;
                }
                targets.servers.insert("watch".into(), json!({"type":"http","replies":responses}));
                let checked = check(&mut fake, &targets, &["watch".into()], Instant::now()).await;
                if path.is_empty() {
                    checked.unwrap();
                } else {
                    assert_eq!(checked.unwrap_err(), "server watch failed its handshake", "{path}");
                }
            }
            assert_eq!(fake.calls.len(), count + 1);
            assert_eq!(messages().len(), 3);
        });
}
