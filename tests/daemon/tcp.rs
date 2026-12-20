//! The daemon over TCP on loopback listeners: the token checked before any request,
//! the build check, a person's request known by its person token, and the same
//! answers as the socket's for every command.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use temet_work::socket::{self, Local, Pending, Reply, Tcp, Transport};
use temet_work::tls::{Files, Fingerprint};
use temet_work::token::TOKEN_VAR;
use temet_work_core::event::Verdict;
use temet_work_core::ids::{DecisionId, GroupId, ProjectId, RuleId};
use temet_work_core::model::Plan;
use temet_work_core::settings::Target;

use super::*;

/// A folder of the test's own: [`crate::short_dir::ShortDir`].
fn scratch() -> crate::short_dir::ShortDir {
    crate::socket_folder()
}

/// A token file made as `temet-work token` makes it, with `dir` as its
/// `XDG_CONFIG_HOME`, and the token it holds.
fn token_in(dir: &Path) -> (PathBuf, String) {
    let path = dir.join("temet-work/token");
    temet_work::token::make(&path, false).expect("made");
    let token = temet_work::token::read(&path).expect("read");
    (path, token)
}

/// A listener on 127.0.0.1, at a port the kernel picks, for the token file at
/// `token`, with the hello wait `within`: its address and its requests. Its
/// person-token file, beside the token file, holds [`PERSON`].
fn loopback_within(
    token: &Path,
    within: Duration,
    files: Option<Files>,
) -> (SocketAddr, Receiver<Pending>) {
    let mut tcp = socket::listen_tcp("127.0.0.1:0".parse().expect("an address"), token, files)
        .expect("it listens");
    tcp.hello_within = within;
    let at = tcp.listener.local_addr().expect("bound");
    let person = person_file(&token.with_file_name("tcp.sock"));
    (at, socket::listen_tcp_on(tcp, temet_work::BUILD, &person))
}

fn loopback(token: &Path) -> (SocketAddr, Receiver<Pending>) {
    loopback_within(token, socket::HELLO_WITHIN, None)
}

/// A hello line from the machine lancre.
fn hello(token: &str, build: Option<&str>) -> String {
    let mut hello = serde_json::json!({ "token": token, "host": "lancre" });
    if let Some(build) = build {
        hello["build"] = build.into();
    }
    format!("{hello}\n")
}

const STATUS: &str = "{\"by\":null,\"command\":{\"command\":\"status\"}}\n";

/// Writes `lines` on a new connection to `at` and reads until the daemon
/// closes it: what it sent back, or how the read failed.
fn sent_back(at: SocketAddr, lines: &str) -> Result<Vec<u8>, std::io::ErrorKind> {
    let mut stream = TcpStream::connect(at).expect("it connects");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    stream.write_all(lines.as_bytes()).expect("written");
    let mut back = Vec::new();
    stream
        .read_to_end(&mut back)
        .map(|_| back)
        .map_err(|e| e.kind())
}

/// The reply line the daemon sent back, read as a reply.
fn reply_in(back: &[u8]) -> Reply {
    serde_json::from_slice(back).unwrap_or_else(|e| {
        panic!("{e}: {}", String::from_utf8_lossy(back));
    })
}

/// Sends `request` through `transport` from a thread of its own, answers what
/// arrives on `requests` from `host`, and gives the reply the client read.
fn through<T: Transport + Send + 'static>(
    transport: T,
    request: &Request,
    requests: &Receiver<Pending>,
    host: &mut Host,
) -> Result<Reply, String> {
    let request = request.clone();
    let client = std::thread::spawn(move || transport.send(&request));
    let pending = requests
        .recv_timeout(Duration::from_secs(5))
        .expect("a request");
    let reply = socket::answer(host, 1, &pending.request, &pending.peer).expect("answered");
    pending.answer(reply);
    client.join().expect("the client")
}

fn tcp(at: SocketAddr, token: &str) -> Tcp {
    Tcp {
        address: at.to_string(),
        token: Some(token.to_string()),
        tls: None,
        deadline: socket::SSH_DEADLINE,
    }
}

fn make_token(dir: &Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("token")
        .args(args)
        .env("XDG_CONFIG_HOME", dir)
        .output()
        .expect("it runs")
}

fn certificate(dir: &Path, new: bool) -> String {
    let out = make_token(dir, if new { &["--tls", "--new"] } else { &["--tls"] });
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).expect("output");
    let (line, listen) = text.split_once("\n\n").expect("fingerprint and listen");
    let files = Files::beside(&dir.join("temet-work/token"));
    for path in [&files.certificate, &files.key] {
        assert_eq!(std::fs::metadata(path).expect("made").mode() & 0o777, 0o600);
    }
    let parsed = Config::parse(&listen.replace("HOST:PORT", "127.0.0.1:0")).expect("listen");
    assert_eq!(parsed.listen.expect("listener").tls, Some(files));
    line.strip_prefix("SHA-256 fingerprint: ")
        .expect("fingerprint")
        .to_owned()
}

fn loopback_tls(dir: &Path) -> (SocketAddr, Receiver<Pending>, String, String) {
    let (path, token) = token_in(dir);
    let pin = certificate(dir, false);
    let (at, requests) = loopback_within(&path, socket::HELLO_WITHIN, Some(Files::beside(&path)));
    (at, requests, token, pin)
}

fn pinned(at: SocketAddr, token: &str, pin: &str) -> Tcp {
    Tcp {
        tls: Some(Fingerprint::parse(pin).expect("valid fingerprint")),
        ..tcp(at, token)
    }
}

fn refused_pin(at: SocketAddr, token: &str, given: &str, seen: &str, requests: &Receiver<Pending>) {
    let error = pinned(at, token, given)
        .send(&Request::new(None, Command::Status))
        .expect_err("refused");
    assert!(
        error.contains(given) && error.contains(seen) && !error.contains(token),
        "{error}"
    );
    assert!(requests.try_recv().is_err(), "a request reached the loop");
}

pub(super) fn tls_checks_the_fingerprint_and_reloads_the_certificate() {
    let dir = scratch();
    let (at, requests, token, pin) = loopback_tls(&dir);
    let (mut host, _) = host();
    host.advance(0).expect("advance");
    let file = dir.join("temet-work/tls-fingerprint");
    let address = format!("tcps://{at}");
    let missing = cli_to(&address, &dir, None, &["status"])
        .wait_with_output()
        .expect("exit");
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(
        error.contains("tls-fingerprint") && error.contains("?sha256="),
        "{error}"
    );
    std::fs::write(&file, "bogus").expect("bad file");
    let query = format!("{address}?sha256={pin}");
    answer_status(
        cli_to(&query, &dir, None, &["status"]),
        &requests,
        &mut host,
    );
    let pairs = pin
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| std::str::from_utf8(pair).unwrap())
        .collect::<Vec<_>>()
        .join(":");
    std::fs::write(&file, format!("{}\n", pairs.to_uppercase())).expect("pin file");
    answer_status(
        cli_to(&address, &dir, None, &["status"]),
        &requests,
        &mut host,
    );
    let wrong = pinned(at, "wrong", &pin)
        .send(&Request::new(None, Command::Status))
        .expect_err("wrong token");
    assert!(
        wrong.contains("check that the token") && !wrong.contains(&token),
        "{wrong}"
    );
    assert!(requests.try_recv().is_err());
    refused_pin(at, &token, &"ab".repeat(32), &pin, &requests);
    plain_tcp_is_refused(at, &token, &requests);

    let old = pin;
    let status = Request::new(None, Command::Status);
    let again = make_token(&dir, &["--tls"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&again.stderr).contains("--new"));
    let before = through(pinned(at, &token, &old), &status, &requests, &mut host).expect("status");
    assert!(
        matches!(&before, Reply::Done { text } if text.contains("ankh#1")),
        "{before:?}"
    );
    let new = certificate(&dir, true);
    assert_ne!(new, old);
    let after =
        through(pinned(at, &token, &new), &status, &requests, &mut host).expect("new certificate");
    assert_eq!(after, before);
    refused_pin(at, &token, &old, &new, &requests);
    let files = Files::beside(&dir.join("temet-work/token"));
    std::fs::set_permissions(&files.key, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(pinned(at, &token, &new).send(&status).is_err());
    assert!(requests.try_recv().is_err());
}

fn plain_tcp_is_refused(at: SocketAddr, token: &str, requests: &Receiver<Pending>) {
    let lines = format!("{}{STATUS}", hello(token, Some(temet_work::BUILD)));
    let mut stream = TcpStream::connect(at).expect("connected");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    stream.write_all(lines.as_bytes()).expect("written");
    let first = stream.read(&mut [0]).map_err(|e| e.kind());
    assert!(
        matches!(first, Ok(0) | Err(std::io::ErrorKind::ConnectionReset)),
        "{first:?}"
    );
    assert!(requests.try_recv().is_err(), "a request reached the loop");
}

pub(super) fn a_connection_without_the_right_token_first_is_closed_with_nothing_sent_or_delivered()
{
    let dir = scratch();
    let (path, token) = token_in(&dir);
    let (at, requests) = loopback(&path);
    let build = temet_work::BUILD;
    let wrong = "0".repeat(64);
    for (case, lines) in [
        ("a wrong token", hello(&wrong, Some(build))),
        ("an empty token", hello("", Some(build))),
        (
            "no token",
            format!(
                "{}\n",
                serde_json::json!({ "build": build, "host": "lancre" })
            ),
        ),
        ("a request first", STATUS.to_string()),
        ("a hello that is not JSON", format!("token {token}\n")),
        (
            "a hello with a request in it",
            format!(
                "{}\n",
                serde_json::json!({ "token": token, "build": build, "command": {"command": "status"} })
            ),
        ),
    ] {
        assert_eq!(sent_back(at, &lines), Ok(Vec::new()), "{case}");
    }
    let back = sent_back(at, &format!("{}{STATUS}", hello(&wrong, Some(build))));
    assert!(
        matches!(&back, Ok(b) if b.is_empty()) || back == Err(std::io::ErrorKind::ConnectionReset),
        "{back:?}"
    );
    let long = format!(
        "{{\"token\":\"{token}\",\"host\":\"{}\"}}\n{STATUS}",
        "a".repeat(socket::HELLO_LIMIT)
    );
    let back = sent_back(at, &long);
    assert!(
        matches!(&back, Ok(b) if b.is_empty()) || back == Err(std::io::ErrorKind::ConnectionReset),
        "{back:?}"
    );
    assert!(requests.try_recv().is_err(), "a request reached the loop");
}

pub(super) fn a_connection_that_sends_no_first_line_in_time_is_closed_with_nothing_sent() {
    let dir = scratch();
    let (path, _) = token_in(&dir);
    let (at, requests) = loopback_within(&path, Duration::from_millis(20), None);
    let started = Instant::now();
    let mut stream = TcpStream::connect(at).expect("it connects");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    let mut back = Vec::new();
    assert_eq!(stream.read_to_end(&mut back).map_err(|e| e.kind()), Ok(0));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(requests.try_recv().is_err());
}

pub(super) fn listening_is_refused_in_one_line_naming_a_missing_token_file_an_open_one_or_a_taken_address()
 {
    let dir = scratch();
    let any: SocketAddr = "127.0.0.1:0".parse().expect("an address");
    let missing = dir.join("temet-work/token");
    let e = socket::listen_tcp(any, &missing, None)
        .err()
        .expect("refused");
    assert!(
        e.contains(&missing.display().to_string()) && e.contains("run temet-work token"),
        "{e}"
    );
    let (path, _) = token_in(&dir);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let open = socket::listen_tcp(any, &path, None).err().expect("refused");
    assert!(
        open.contains(&path.display().to_string()) && open.contains("0644"),
        "{open}"
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    let held = TcpListener::bind(any).expect("bound");
    let taken = held.local_addr().expect("its address");
    let busy = socket::listen_tcp(taken, &path, None)
        .err()
        .expect("refused");
    assert!(
        busy.starts_with(&format!("cannot listen on {taken}")),
        "{busy}"
    );
    let files = Files::beside(&path);
    let tls_error = || {
        socket::listen_tcp(any, &path, Some(files.clone()))
            .err()
            .expect("bad TLS files")
    };
    let missing_cert = tls_error();
    assert!(missing_cert.contains("tls.crt"), "{missing_cert}");
    certificate(&dir, false);
    std::fs::set_permissions(&files.key, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let open_key = tls_error();
    assert!(
        open_key.contains("tls.key") && open_key.contains("0644"),
        "{open_key}"
    );
    std::fs::remove_file(&files.key).expect("remove key");
    let missing_key = tls_error();
    assert!(missing_key.contains("tls.key"), "{missing_key}");
    assert_eq!(make_token(&dir, &["--tls"]).status.code(), Some(1));
    assert!(!files.key.exists());
    assert_eq!(
        make_token(&dir, &["--tls", "--person"]).status.code(),
        Some(2)
    );
    for line in [e, open, busy, missing_cert, open_key, missing_key] {
        assert!(!line.contains('\n'), "one line: {line}");
    }
}

pub(super) fn a_right_token_at_another_build_gets_the_relays_refusal_and_nothing_reaches_the_loop()
{
    let dir = scratch();
    let (path, token) = token_in(&dir);
    let (at, requests) = loopback(&path);
    let back = sent_back(at, &format!("{}{STATUS}", hello(&token, Some("other"))));
    assert_eq!(
        reply_in(&back.expect("an answer")),
        Reply::Refused {
            conflict: None,
            why: other_build_refusal()
        }
    );
    let back = sent_back(at, &format!("{}{STATUS}", hello(&token, None)));
    assert_eq!(
        reply_in(&back.expect("an answer")),
        Reply::Refused {
            conflict: None,
            why: format!(
                "temet-work on lancre is build unknown, the daemon is build {}: update it",
                temet_work::BUILD
            )
        }
    );
    let back = sent_back(at, &hello(&"0".repeat(64), Some("other")));
    assert_eq!(back, Ok(Vec::new()));
    assert!(requests.try_recv().is_err(), "a request reached the loop");
}

pub(super) fn a_tcp_request_is_a_persons_only_with_the_person_token() {
    let dir = scratch();
    let (path, token) = token_in(&dir);
    let (at, requests) = loopback(&path);
    let (mut host, starts) = host();
    host.advance(0).expect("advance");

    let hold = "{\"by\":null,\"command\":{\"command\":\"hold\"},\"relayed\":false}\n";
    let lines = format!("{}{hold}", hello(&token, Some(temet_work::BUILD)));
    let client = std::thread::spawn(move || {
        use std::io::BufRead;
        let mut stream = TcpStream::connect(at).expect("it connects");
        stream.write_all(lines.as_bytes()).expect("written");
        let mut line = String::new();
        std::io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("an answer");
        line
    });
    let pending = requests
        .recv_timeout(Duration::from_secs(5))
        .expect("a request");
    assert_eq!(pending.peer, Peer::NONE);
    assert!(pending.request.relayed);
    let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answered");
    pending.answer(reply);
    let refused = reply_in(client.join().expect("the client").as_bytes());
    assert!(
        matches!(&refused, Reply::Refused { why, .. }
            if why.starts_with("hold is a person's command and the request carries no person token")),
        "{refused:?}"
    );
    assert!(!host.world().held);
    let wrong = Request {
        person: Some("not-the-person-token".into()),
        ..Request::new(None, Command::Hold)
    };
    let refused = through(tcp(at, &token), &wrong, &requests, &mut host);
    assert!(
        matches!(&refused, Ok(Reply::Refused { why, .. }) if why.contains("it is not the token in the daemon's")),
        "{refused:?}"
    );
    assert!(!host.world().held);
    let person = Request {
        person: Some(PERSON.into()),
        ..Request::new(None, Command::Hold)
    };
    let held = through(tcp(at, &token), &person, &requests, &mut host);
    assert!(matches!(&held, Ok(Reply::Done { .. })), "{held:?}");
    assert!(host.world().held);
    let resume = Request {
        command: Command::Resume,
        ..person
    };
    let resumed = through(tcp(at, &token), &resume, &requests, &mut host);
    assert!(matches!(&resumed, Ok(Reply::Done { .. })), "{resumed:?}");
    assert!(!host.world().held);

    let status = from(&starts, Some("refiner-1"), Command::Status);
    let read = through(tcp(at, &token), &status, &requests, &mut host);
    assert!(
        matches!(&read, Ok(Reply::Done { text }) if text.contains("refiner-1 on ankh#1")),
        "{read:?}"
    );
    let chose = from(
        &starts,
        Some("refiner-1"),
        Command::Choose {
            issue: IssueId::new("ankh", "1"),
            question: "Which bell strikes noon?".into(),
            options: vec!["the big one".into(), "the small one".into()],
            took: "the big one".into(),
            why: "it is heard across the river".into(),
            cost: Some("low".into()),
        },
    );
    let chosen = through(tcp(at, &token), &chose, &requests, &mut host);
    assert_eq!(
        chosen,
        Ok(Reply::Done {
            text: "decision 1 is recorded".into()
        })
    );
    let forged = Request {
        secret: Some("not-the-secret".into()),
        ..status
    };
    let refused = through(tcp(at, &token), &forged, &requests, &mut host);
    assert!(
        matches!(&refused, Ok(Reply::Refused { why, .. })
            if why.contains("names refiner-1 but its secret is wrong")),
        "{refused:?}"
    );
}

/// `temet-work ARGS` over TCP to `at`, with `xdg` as its `XDG_CONFIG_HOME`,
/// as a person, and with the token in [`TOKEN_VAR`] when given.
fn cli(at: SocketAddr, xdg: &Path, token: Option<&str>, args: &[&str]) -> std::process::Child {
    cli_to(&format!("tcp://{at}"), xdg, token, args)
}

fn cli_to(address: &str, xdg: &Path, token: Option<&str>, args: &[&str]) -> std::process::Child {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"));
    command
        .args(args)
        .env("TEMET_WORK_DAEMON", address)
        .env("XDG_CONFIG_HOME", xdg)
        .env_remove(TOKEN_VAR)
        .env_remove("TEMET_WORK_AGENT")
        .env_remove(SECRET_VAR)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(token) = token {
        command.env(TOKEN_VAR, token);
    }
    command.spawn().expect("it runs")
}

fn answer_status(child: std::process::Child, requests: &Receiver<Pending>, host: &mut Host) {
    let pending = requests
        .recv_timeout(Duration::from_secs(5))
        .expect("a request");
    assert_eq!(pending.request.command, Command::Status);
    let reply = socket::answer(host, 1, &pending.request, &pending.peer).expect("answered");
    pending.answer(reply);
    let out = child.wait_with_output().expect("it ends");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("ankh#1"),
        "{out:?}"
    );
    assert!(out.stderr.is_empty(), "{out:?}");
}

pub(super) fn the_command_line_runs_status_over_tcp_with_the_token_from_its_file_or_its_variable() {
    let dir = scratch();
    let (path, token) = token_in(&dir);
    let (at, requests) = loopback(&path);
    let (mut host, _) = host();
    host.advance(0).expect("advance");
    let other = scratch();
    token_in(&other);
    for (xdg, variable) in [(&dir, None), (&other, Some(token.as_str()))] {
        let child = cli(at, xdg, variable, &["status"]);
        answer_status(child, &requests, &mut host);
    }

    let out = cli(at, &dir, Some(&"0".repeat(64)), &["status"])
        .wait_with_output()
        .expect("it ends");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "tcp://{at}: the daemon closed the connection without answering: check that the token \
             (TEMET_WORK_TOKEN, or the token file) is the one in the daemon's token file\n"
        )
    );

    let none = scratch();
    let silent = TcpListener::bind("127.0.0.1:0").expect("bound");
    silent.set_nonblocking(true).expect("non-blocking");
    let quiet = silent.local_addr().expect("its address");
    let out = cli(quiet, &none, None, &["status"])
        .wait_with_output()
        .expect("it ends");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.starts_with(&format!(
            "tcp://{quiet}: no token to reach the daemon over TCP: set TEMET_WORK_TOKEN"
        )) && said.lines().count() == 1,
        "{said}"
    );
    assert_eq!(
        silent.accept().map(|_| ()).map_err(|e| e.kind()),
        Err(std::io::ErrorKind::WouldBlock),
        "the client connected"
    );
    assert!(requests.try_recv().is_err(), "a request reached the loop");
}

pub(super) fn temet_work_token_makes_a_file_only_its_user_reads_refuses_a_second_and_new_replaces_it()
 {
    let dir = scratch();
    let path = dir.join("temet-work/token");
    let token = |args: &[&str]| make_token(&dir, args);
    let mode = || std::fs::metadata(&path).expect("there").mode() & 0o777;
    let out = token(&[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let first = std::fs::read_to_string(&path).expect("written");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains(&path.display().to_string()), "{said}");
    assert!(
        !said.contains(first.trim()),
        "the token was printed: {said}"
    );
    assert_eq!(mode(), 0o600);
    assert_eq!(first.trim().len(), 64);
    assert!(
        first.trim().chars().all(|c| c.is_ascii_hexdigit()),
        "{first}"
    );

    let out = token(&[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--new"),
        "{out:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).expect("kept"), first);

    let out = token(&["--new"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_ne!(std::fs::read_to_string(&path).expect("written"), first);
    assert_eq!(mode(), 0o600);

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let nobody = TcpListener::bind("127.0.0.1:0").expect("bound");
    let at = nobody.local_addr().expect("its address");
    let out = cli(at, &dir, None, &["status"])
        .wait_with_output()
        .expect("it ends");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains(&path.display().to_string()) && said.contains("0644"),
        "{said}"
    );
}

/// The number of each variant of [`Command`]. A variant added to the core
/// fails to compile here until it has a number, and then fails
/// [`one_of_each`]'s count until it has an example there.
fn variant(command: &Command) -> usize {
    match command {
        Command::ReadRepo { .. } => 0,
        Command::AddProject { .. } => 1,
        Command::Status => 2,
        Command::View => 3,
        Command::Watch => 4,
        Command::Issue { .. } => 5,
        Command::Closed { .. } => 6,
        Command::Screen { .. } => 7,
        Command::Change { .. } => 8,
        Command::Docs { .. } => 111,
        Command::Sessions { .. } => 112,
        Command::Show { .. } => 9,
        Command::Search { .. } => 10,
        Command::Ci { .. } => 11,
        Command::Plan { .. } => 12,
        Command::Ready { .. } => 13,
        Command::Review { .. } => 14,
        Command::Set { .. } => 15,
        Command::Unset { .. } => 16,
        Command::Version { .. } | Command::Settings { .. } => 17,
        Command::Rule { .. } => 18,
        Command::Choose { .. } => 19,
        Command::Overturn { .. } => 20,
        Command::Proposal { .. } => 21,
        Command::File { .. } => 22,
        Command::Investigated { .. } => 23,
        Command::Refine { .. } => 24,
        Command::Hold => 25,
        Command::Resume => 26,
        Command::Move { .. } => 27,
        Command::Stop { .. } => 28,
        Command::Start { .. } => 29,
        Command::Assign { .. } => 30,
        Command::Unassign { .. } => 31,
        Command::Repo { .. } => 32,
        Command::Write { .. } => 33,
        Command::Trial { .. } => 34,
        Command::Note { .. } => 35,
        Command::Notes { .. } => 36,
        Command::Timeline { .. } => 37,
        Command::Decisions { .. } => 38,
        Command::SetWorkflow { .. } => 39,
        Command::Workflow { .. } => 40,
        Command::StartStep { .. } => 41,
        Command::ChangeStep { .. } => 42,
        Command::EndStep { .. } => 43,
        Command::RenewSteps { .. } => 44,
        Command::Steps { .. } => 45,
        Command::ImportSteps { .. } => 46,
        Command::SetRecord { .. } => 47,
        Command::RemoveRecord { .. } => 48,
        Command::Records { .. } => 49,
        Command::KeepText { .. } => 50,
        Command::Text { .. } => 51,
        Command::TakeLease { .. } => 52,
        Command::RenewLease { .. } => 53,
        Command::GiveLease { .. } => 54,
        Command::Leases { .. } => 55,
        Command::Depend { .. } => 56,
        Command::Tell { .. } => 57,
        Command::Scores { .. } => 58,
        Command::ExperimentStart { .. } => 59,
        Command::Experiments => 60,
        Command::BuildCases { .. } => 61,
        Command::Cases { .. } => 62,
        Command::Health => 63,
        Command::ReportProblem { .. } => 64,
        Command::Offer { .. } => 65,
        Command::Analysed { .. } => 66,
        Command::Offerings => 67,
        Command::OverturnOffering { .. } => 68,
        Command::Pull { .. } => 69,
        Command::RunMilestone { .. } => 70,
        Command::PauseMilestone { .. } => 71,
        Command::ResumeMilestone { .. } => 72,
        Command::StopMilestone { .. } => 73,
        Command::CancelMilestoneAt { .. } => 74,
        Command::Hear => 76,
        Command::Heard { .. } => 77,
        Command::WatchSummary => 78,
        Command::Follow { .. } => 79,
        Command::Unfollow { .. } => 80,
        Command::Machine { .. } => 81,
        Command::Arbitrate { .. } => 82,
        Command::BriefParts { .. } => 75,
        Command::Runs { .. } => 83,
        Command::ResumeAgent { .. } => 84,
        Command::Code { .. } => 85,
        Command::ProjectOf { .. } => 86,
        Command::Changes { .. } => 87,
        Command::Emit { .. } => 88,
        Command::SearchIssues { .. } => 89,
        Command::Offers { .. } => 90,
        Command::List { .. } => 91,
        Command::ClosedMilestone { .. } => 92,
        Command::ReadTracker { .. } => 93,
        Command::Pulls { .. } => 94,
        Command::PlanStages { .. } => 95,
        Command::Order { .. } => 96,
        Command::Ask { .. } => 97,
        Command::Answer { .. } => 98,
        Command::Questions { .. } => 99,
        Command::Preview { .. } => 100,
        Command::NotesAsRead { .. } => 101,
        Command::Refusal => 102,
        Command::Merged { .. } => 103,
        Command::Called { .. } => 104,
        Command::Points { .. } => 105,
        Command::PreviewWorkflow { .. } => 106,
        Command::ApplyWorkflow { .. } => 107,
        Command::StartStage { .. } => 108,
        Command::RunNote { .. } => 109,
        Command::Tidy { .. } => 110,
        Command::Functions { .. } => 113,
        Command::Schedule { .. } => 114,
        Command::Notices { .. } => 115,
        Command::DismissNotice { .. } => 116,
        Command::Warm { .. } => 117,
        Command::PauseProject { .. } => 118,
        Command::StartProject { .. } => 119,
    }
}

/// How many variants [`variant`] numbers.
const VARIANTS: usize = 120;

/// One command of each variant, in [`variant`]'s order, each answered the same way
/// when sent twice: a read, or a change refiner-1 may not make or that is incomplete.
fn one_of_each() -> Vec<Command> {
    let ankh_1 = IssueId::new("ankh", "1");
    let ankh = ProjectId::new("ankh");
    let watch = GroupId::new("watch");
    let refiner = AgentId::new("refiner-1");
    let edit = temet_work_core::workflow::Edit {
        issue: IssueId::new("watch", "12"),
        runs: true,
        chain: true,
        stop: Default::default(),
    };
    let all = vec![
        Command::ReadRepo {
            source: "fake:city/ankh".into(),
            path: None,
        },
        Command::AddProject {
            answers: temet_work_core::files::AddAnswers::default(),
            print: true,
        },
        Command::Status,
        Command::View,
        Command::Watch,
        Command::Issue {
            json: false,
            issue: ankh_1.clone(),
        },
        Command::Closed {
            group: watch.clone(),
        },
        Command::Screen {
            agent: refiner.clone(),
        },
        Command::Change {
            json: false,
            issue: ankh_1.clone(),
            project: None,
            by_commit: false,
            hide: Vec::new(),
        },
        Command::Show {
            on: None,
            project: ankh.clone(),
            path: "README.md".into(),
            at: None,
        },
        Command::Search {
            project: ankh.clone(),
            pattern: "clock".into(),
            at: None,
            hide: Vec::new(),
        },
        Command::Ci {
            json: false,
            issue: ankh_1.clone(),
        },
        Command::Plan {
            issue: IssueId::new("ankh", "2"),
            plan: Plan::default(),
        },
        Command::Ready {
            issue: ankh_1.clone(),
            pull: Some("1".into()),
            pulls: Default::default(),
            replies: vec![],
        },
        Command::Review {
            issue: ankh_1.clone(),
            verdict: Verdict::Approve,
            failed: vec![],
            open: vec![],
        },
        Command::Set {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::Global,
            role: None,
            key: "sync_every".into(),
            value: "30".into(),
        },
        Command::Unset {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::Global,
            role: None,
            key: "sync_every".into(),
        },
        Command::Settings {
            json: false,
            target: Target::Global,
            role: None,
        },
        Command::Rule {
            issue: ankh_1.clone(),
            approve: true,
            reason: "it keeps time".into(),
            question: None,
        },
        Command::Choose {
            issue: ankh_1.clone(),
            question: "Which bell strikes noon?".into(),
            options: vec!["the big one".into()],
            took: "the big one".into(),
            why: String::new(),
            cost: None,
        },
        Command::Overturn {
            decision: DecisionId(1),
            option: 2,
            reason: "the small one is louder".into(),
        },
        Command::Proposal {
            rule: RuleId(1),
            keep: true,
        },
        Command::File {
            labels: Vec::new(),
            part_of: None,
            project: ankh.clone(),
            title: "Mend the bell".into(),
            body: String::new(),
            milestone: None,
            depends_on: Vec::new(),
        },
        Command::Investigated {
            group: watch.clone(),
        },
        Command::Refine {
            issue: ankh_1.clone(),
            title: None,
            checks: None,
            send: false,
        },
        Command::Hold,
        Command::Resume,
        Command::Move {
            guard: temet_work_core::version::Guard::FORCE,
            issue: ankh_1.clone(),
            stage: "new".into(),
        },
        Command::Stop {
            agent: refiner.clone(),
        },
        Command::Start {
            issue: ankh_1.clone(),
        },
        Command::Assign {
            issue: ankh_1.clone(),
            agent: refiner.clone(),
        },
        Command::Unassign {
            issue: ankh_1.clone(),
            agent: refiner,
        },
        Command::Repo {
            repo: "ankh-morpork/watch".into(),
        },
        Command::Write {
            guard: temet_work_core::version::Guard::FORCE,
            repo: "ankh-morpork/watch".into(),
            id: "morpork-1".into(),
            write: temet_work_core::write::Write::Labels {
                issue: 1,
                labels: Vec::new(),
            },
        },
        Command::Trial { rule: RuleId(1) },
        Command::Note {
            issue: IssueId::new("ankh", "1"),
            id: "0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b".into(),
            kind: "finding".into(),
            text: "The lamp on Treacle Mine Road is dry".into(),
            replaces: None,
            step: None,
        },
        Command::Notes {
            issue: Some(IssueId::new("ankh", "1")),
            kind: None,
            stage: None,
            search: None,
            project: None,
            after: None,
        },
        Command::Timeline {
            json: false,
            before: None,
            issue: IssueId::new("ankh", "1"),
            after: None,
        },
        Command::Decisions {
            issue: IssueId::new("ankh", "1"),
            after: None,
        },
        Command::SetWorkflow {
            force: false,
            issue: IssueId::new("ankh", "1"),
            stages: None,
            planned: false,
            runs: true,
            until: None,
            at_ms: 1,
            expect: None,
        },
        Command::Workflow {
            issue: Some(IssueId::new("ankh", "1")),
            project: None,
        },
        Command::StartStep {
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            agent: None,
            base: None,
            issue: IssueId::new("ankh", "1"),
            stage: "plan".into(),
            seat: None,
            kind: temet_work_core::model::StepKind::Session,
            machine: temet_work_core::ids::MachineId::new("morpork"),
            body: serde_json::Map::new(),
            again: false,
            expect: None,
        },
        Command::ChangeStep {
            issue: IssueId::new("ankh", "1"),
            step: 1,
            set: serde_json::Map::new(),
            expect: None,
        },
        Command::EndStep {
            issue: IssueId::new("ankh", "1"),
            step: 1,
            result: temet_work_core::model::StepResult::Stopped(()),
            expect: None,
        },
        Command::RenewSteps {
            machine: temet_work_core::ids::MachineId::new("morpork"),
            steps: Vec::new(),
        },
        Command::Steps {
            before: None,
            issue: None,
            project: Some(ProjectId::new("ankh")),
            open: true,
        },
        Command::ImportSteps {
            issue: IssueId::new("ankh", "1"),
            machine: temet_work_core::ids::MachineId::new("morpork"),
            steps: Vec::new(),
        },
        Command::SetRecord {
            project: ankh.clone(),
            kind: "order".into(),
            key: "milestones".into(),
            body: serde_json::json!({"milestones": ["Hogswatch"]}),
            version: Some(0),
        },
        Command::RemoveRecord {
            project: ankh.clone(),
            kind: "order".into(),
            key: "milestones".into(),
            version: Some(1),
        },
        Command::Records {
            project: ankh.clone(),
            kind: "order".into(),
            prefix: None,
            after: None,
        },
        Command::KeepText {
            project: ankh.clone(),
            key: "step/6/1/gathered".into(),
            text: "The bell rang".into(),
            version: Some(0),
        },
        Command::Text {
            project: ankh.clone(),
            key: "step/6/1/gathered".into(),
        },
        Command::TakeLease {
            project: ProjectId::new("ankh"),
            kind: "drive".into(),
            key: "morpork".into(),
            holder: temet_work_core::model::LeaseHolder {
                machine: temet_work_core::ids::MachineId::new("morpork"),
                pid: 4242,
            },
            for_ms: 180_000,
        },
        Command::RenewLease {
            project: ProjectId::new("ankh"),
            kind: "drive".into(),
            key: "morpork".into(),
            epoch: 1,
            for_ms: 180_000,
        },
        Command::GiveLease {
            project: ProjectId::new("ankh"),
            kind: "drive".into(),
            key: "morpork".into(),
            epoch: 1,
        },
        Command::Leases {
            project: ProjectId::new("ankh"),
        },
        Command::Depend {
            issue: IssueId::new("ankh", "1"),
            on: vec![IssueId::new("ankh", "1")],
        },
        Command::Tell {
            issue: IssueId::new("ankh", "1"),
            role: "author".into(),
            text: "Does the rota cover Pseudopolis Yard?".into(),
        },
        Command::Scores {
            by: Some(temet_work_core::scores::By::Brief),
            since: Some("2026-12-01".into()),
        },
        Command::ExperimentStart {
            start: Box::new(temet_work_core::experiment::Start {
                project: temet_work_core::ids::ProjectId::new("rota"),
                variant: temet_work_core::experiment::Variant::Stages {
                    stages: vec![serde_json::json!({"name": "plan"})],
                },
                share: 50,
                judge: temet_work_core::experiment::Judge {
                    score: "rounds".into(),
                    better: temet_work_core::experiment::Better::Lower,
                },
                size: 5,
                budget: Default::default(),
                origin: temet_work_core::experiment::Origin::Person("Sam Vimes".into()),
                replay: Vec::new(),
            }),
        },
        Command::Experiments,
        Command::BuildCases {
            project: ProjectId::new("ankh"),
        },
        Command::Cases {
            project: ProjectId::new("ankh"),
            holdout: true,
            case: None,
            json: false,
        },
        Command::Health,
        Command::ReportProblem {
            project: ankh.clone(),
            key: "git/mac".into(),
            problem: Some("120 git processes a minute".into()),
        },
        Command::Offer {
            offer: Box::new(temet_work_core::offering::Offer {
                project: ProjectId::new("ankh"),
                role: temet_work_core::model::Role::Author,
                pattern: "authors miss the rota's edge cases".into(),
                change: temet_work_core::offering::Change::Agent {
                    runtime: None,
                    model: Some("opus".into()),
                    effort: None,
                },
                expects_fix: vec!["7".into()],
                expects_break: Vec::new(),
            }),
        },
        Command::Analysed {
            group: watch.clone(),
        },
        Command::Offerings,
        Command::OverturnOffering {
            id: temet_work_core::ids::OfferingId(1),
            gate: temet_work_core::offering::Gate::Working,
            reason: "the replay ran on the wrong clock".into(),
        },
        Command::Pull {
            project: None,
            repo: "ankh-morpork/watch".into(),
            number: 12,
            sha: "c0ffee1".into(),
        },
        Command::RunMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: ankh.clone(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            until: None,
            at_ms: None,
        },
        Command::PauseMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: ankh.clone(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            at_ms: None,
        },
        Command::ResumeMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: ankh.clone(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            at_ms: None,
        },
        Command::StopMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: ankh.clone(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            at_ms: None,
        },
        Command::CancelMilestoneAt {
            guard: temet_work_core::version::Guard::FORCE,
            project: ankh.clone(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            action: temet_work_core::milestone_run::Action::Pause,
        },
        Command::BriefParts {
            project: temet_work_core::ids::ProjectId::new("ankh"),
            issue: None,
            files: Default::default(),
        },
        Command::Hear,
        Command::Heard {
            messages: Vec::new(),
        },
        Command::WatchSummary,
        Command::Follow {
            what: temet_work_core::follow::Followed::Project(ankh.clone()),
        },
        Command::Unfollow {
            what: temet_work_core::follow::Followed::Project(ankh.clone()),
        },
        Command::Machine {
            change: temet_work_core::machine::MachineChange::ProjectRemove { id: "watch".into() },
        },
        Command::Arbitrate {
            issue: IssueId::new("ankh", "999"),
            text: "Which bell?".into(),
            options: Vec::new(),
        },
        Command::Runs {
            issue: IssueId::new("ankh", "1"),
        },
        Command::ResumeAgent {
            at: None,
            agent: AgentId::new("carrot"),
        },
        Command::Code {
            project: ankh.clone(),
            query: "ring".into(),
            callers: true,
            at: Some("beef".into()),
            hide: Vec::new(),
        },
        Command::ProjectOf {
            machine: temet_work_core::ids::MachineId::new("pseudopolis"),
            path: "/srv/watch".into(),
        },
        Command::Changes {
            project: ankh.clone(),
            after: None,
            kind: None,
        },
        Command::Emit {
            project: ankh.clone(),
            detail: temet_work_core::repository_change::Detail::parse(
                "opened",
                &["number=12".into()],
            )
            .unwrap(),
        },
        Command::SearchIssues {
            project: ProjectId::new("watch"),
            words: "lamp".into(),
            hide: Default::default(),
        },
        Command::Offers {
            project: ProjectId::new("watch"),
            hide: Vec::new(),
        },
        Command::List {
            project: ProjectId::new("ankh"),
        },
        Command::ClosedMilestone {
            project: ankh.clone(),
            milestone: 2,
            days: temet_work_core::closed::DEFAULT_DAYS,
        },
        Command::ReadTracker { project: ankh },
        Command::Pulls {
            project: ProjectId::new("watch"),
        },
        Command::PlanStages {
            issue: IssueId::new("ankh", "2"),
            plan: Default::default(),
            stages: vec![serde_json::json!({"name":"implement"})],
            expect: Some(0),
        },
        Command::Order {
            project: ProjectId::new("ankh"),
            edit: temet_work_core::records::Order {
                milestone: 2,
                issue: None,
                position: temet_work_core::records::Position::End,
                members: vec![2],
            },
            expect: Some(0),
        },
        Command::Ask {
            issue: IssueId::new("ankh", "1"),
            role: "refiner".into(),
            text: "Which bell?".into(),
        },
        Command::Answer {
            issue: IssueId::new("ankh", "1"),
            question: 1,
            text: "The first.".into(),
        },
        Command::Questions {
            issue: IssueId::new("ankh", "1"),
            before: None,
        },
        Command::Preview {
            issue: "#1".into(),
            stage: "review".into(),
            json: true,
        },
        Command::NotesAsRead {
            issue: IssueId::new("ankh", "1"),
            step: 2,
        },
        Command::Refusal,
        Command::Merged {
            project: ProjectId::new("ankh"),
            label: None,
            file: None,
        },
        Command::Called {
            step: temet_work_core::model::StepRef {
                issue: ankh_1.clone(),
                step: 1,
            },
        },
        Command::Points {
            step: temet_work_core::model::StepRef {
                issue: ankh_1.clone(),
                step: 1,
            },
        },
        Command::PreviewWorkflow { edit: edit.clone() },
        Command::ApplyWorkflow {
            edit,
            members: Vec::new(),
            force: false,
        },
        Command::StartStage {
            issue: IssueId::new("ankh", "1"),
            stage: "plan".into(),
            guard: Default::default(),
        },
        Command::RunNote {
            run: "bell".into(),
            text: "Lanterns are ready".into(),
        },
        Command::Tidy {
            project: None,
            dry_run: true,
        },
        Command::Docs {
            project: ProjectId::new("ankh"),
        },
        Command::Sessions {
            project: ProjectId::new("ankh"),
        },
        Command::Functions {
            issue: IssueId::new("ankh", "1"),
        },
        Command::Schedule {
            project: ProjectId::new("ankh"),
            verb: temet_work_core::schedule::Verb::List,
        },
        Command::Notices { json: false },
        Command::DismissNotice {
            id: "c0ffee-1".into(),
            guard: Default::default(),
        },
        Command::Warm {
            project: ProjectId::new("ankh"),
            stage: "plan".into(),
            guard: Default::default(),
        },
        Command::PauseProject {
            project: ankh_1.project.clone(),
        },
        Command::StartProject {
            project: ankh_1.project.clone(),
        },
    ];
    assert_eq!(
        all.iter().map(variant).collect::<Vec<_>>(),
        (0..VARIANTS).collect::<Vec<_>>(),
        "one example of each variant, in order"
    );
    all
}

pub(super) fn the_same_request_gets_equal_replies_through_the_socket_and_through_tcp() {
    let dir = scratch();
    let (path, token) = token_in(&dir);
    let (at, over_tcp) = loopback(&path);
    let sock = dir.join("d.sock");
    let local = socket::listen(&sock, &person_file(&sock)).expect("listen");
    let (mut host, starts) = host();
    host.advance(0).expect("advance");

    let socket = Local { path: sock };
    let remote = tcp(at, &token);
    let commands = one_of_each();
    let pairs = 2 * commands.len() + 1;
    let server = std::thread::spawn(move || {
        for _ in 0..pairs {
            for requests in [&local, &over_tcp] {
                let pending = requests
                    .recv_timeout(Duration::from_secs(5))
                    .expect("a request");
                let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer)
                    .expect("answered");
                pending.answer(reply);
            }
        }
        host.world().held
    });

    let mut compared = Vec::new();
    for command in commands {
        let name = command.name();
        let named = from(&starts, Some("refiner-1"), command.clone());
        let by_socket = socket.send(&named);
        let by_tcp = remote.send(&named);
        assert_eq!(by_socket, by_tcp, "{name} as refiner-1");
        let unnamed = Request::new(None, command.clone());
        let by_socket = socket.send(&unnamed);
        let by_tcp = remote.send(&unnamed);
        assert_eq!(by_socket, by_tcp, "{name} from no agent");
        if matches!(command, Command::RunNote { .. }) {
            assert!(
                matches!(&by_tcp,Ok(Reply::Refused{why,..}) if why=="no live session accepts this result")
            );
        } else if command.changes() {
            assert!(
                matches!(&by_tcp, Ok(Reply::Refused { why, .. })
                    if why.starts_with(&format!("{name} is a person's command and the request carries no person token"))),
                "{name}: {by_tcp:?}"
            );
        }
        compared.push((name, by_tcp));
    }
    for read in ["status", "view", "watch", "issue", "settings"] {
        assert!(
            compared.iter().any(|(name, reply)| *name == read
                && !matches!(reply, Ok(Reply::Refused { .. }) | Err(_))),
            "{read}: {compared:?}"
        );
    }
    let hold = Request {
        relayed: true,
        ..Request::new(None, Command::Hold)
    };
    let by_socket = socket.send(&hold);
    let by_tcp = remote.send(&hold);
    assert_eq!(by_socket, by_tcp);
    assert!(
        matches!(&by_tcp, Ok(Reply::Refused { why, .. }) if why.contains("carries no person token")),
        "{by_tcp:?}"
    );
    assert!(!server.join().expect("the server"));
}

/// A `temet-workd` on an empty machine file but `extra`, keeping its state in
/// the database at `url`, with its socket in `dir` and `dir` as its
/// `XDG_CONFIG_HOME`.
#[cfg(feature = "store-postgres")]
fn second_daemon(url: &str, dir: &Path, extra: &str) -> std::process::Child {
    std::fs::write(
        dir.join("config.toml"),
        crate::with_database::with_store(extra),
    )
    .expect("a config");
    std::process::Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .env(crate::with_database::VAR, url)
        .arg("--config")
        .arg(dir.join("config.toml"))
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .env("TEMET_WORK_SOCKET", dir.join("d.sock"))
        .env("XDG_CONFIG_HOME", dir)
        .env("TEMET_WORK_SANDBOX", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the daemon runs")
}

#[cfg(feature = "store-postgres")]
#[test]
fn a_daemon_with_listen_and_no_token_file_does_not_start_and_says_to_run_temet_work_token() {
    let dir = scratch();
    let out = {
        let daemon = second_daemon(
            crate::with_database::NOWHERE,
            &dir,
            "listen = \"127.0.0.1:0\"\n",
        );
        daemon.wait_with_output().expect("it ends")
    };
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(
        said.starts_with(
            "temet-workd: listen is set to 127.0.0.1:0, but there is no token file at"
        ) && said.contains("run temet-work token"),
        "{said}"
    );
}
