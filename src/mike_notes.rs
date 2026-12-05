//! mike's inspect API as the mike part's [`SessionNotes`] service: each note
//! is one `POST /api/sessions/SESSION/notes` to the address `MIKE_INSPECT_URL`
//! names, as mike's own clients find it (`http://127.0.0.1:9989` there). With
//! the variable unset the daemon has no service, and the part writes nothing.
//! It speaks plain HTTP/1.1 over a TCP connection, which is all the inspect
//! API on the loopback address takes, so it needs no HTTP library.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use mike::SessionNotes;
use temet_work_core::model::Note;

/// The variable that names mike's inspect API.
pub const VARIABLE: &str = "MIKE_INSPECT_URL";

/// The longest a connection, a send or an answer may take.
const TIMEOUT: Duration = Duration::from_secs(5);

/// mike's inspect API at a host and port, with any path before `/api`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspect {
    host: String,
    port: u16,
    base: String,
}

impl Inspect {
    /// The API the environment names, if it names one in a form this reads.
    pub fn from_env() -> Option<Self> {
        Self::at(&std::env::var(VARIABLE).ok()?)
    }

    /// The API at `url`: `http://HOST[:PORT][/PATH]`.
    pub fn at(url: &str) -> Option<Self> {
        let rest = url.trim().strip_prefix("http://")?;
        let (authority, base) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (authority, 80),
        };
        (!host.is_empty()).then(|| Self {
            host: host.to_string(),
            port,
            base: base.trim_end_matches('/').to_string(),
        })
    }
}

/// The session note `note` becomes: its kind, a title naming the issue, its
/// text, and what else temet-work knows of it under `data`.
fn body(note: &Note) -> String {
    serde_json::json!({
        "kind": note.kind.name(),
        "title": format!("temet-work {} on {}", note.kind.name(), note.issue),
        "body": note.text,
        "tags": ["temet-work", note.issue.to_string()],
        "data": {
            "note_id": note.id,
            "issue": note.issue.to_string(),
            "stage": note.stage,
            "round": note.round,
            "heads": note.heads,
        },
    })
    .to_string()
}

impl SessionNotes for Inspect {
    fn write(&self, session: &str, note: &Note) -> Result<(), String> {
        if session.is_empty()
            || !session
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(format!("{session:?} is not a session id"));
        }
        let body = body(note);
        let path = if self.base.is_empty() {
            format!("/api/sessions/{session}/notes")
        } else {
            format!("/{}/api/sessions/{session}/notes", self.base)
        };
        let addr = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| format!("mike's address: {e}"))?
            .next()
            .ok_or("mike's address names no host")?;
        let mut stream =
            TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| format!("mike: {e}"))?;
        stream
            .set_read_timeout(Some(TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)))
            .map_err(|e| format!("mike: {e}"))?;
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.host,
            self.port,
            body.len()
        )
        .map_err(|e| format!("mike: {e}"))?;
        let mut status = String::new();
        BufReader::new(stream)
            .read_line(&mut status)
            .map_err(|e| format!("mike: {e}"))?;
        let status = status.trim_end();
        match status.split_whitespace().nth(1) {
            Some(code) if code.starts_with('2') => Ok(()),
            _ => Err(format!("mike answered {status:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use temet_work_core::ids::IssueId;
    use temet_work_core::model::NoteKind;

    fn note() -> Note {
        Note {
            id: "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b".into(),
            issue: IssueId::new("ankh", "1"),
            kind: NoteKind::Handoff,
            by: None,
            stage: Some("implement".into()),
            round: Some(2),
            step: None,
            session: Some("5c1d6e2a-8b3f-4c7d-9e0a-1f2b3c4d5e6f".into()),
            heads: Default::default(),
            replaces: None,
            at: 0,
            at_ms: 0,
            text: "The tower clock runs; the chime does not".into(),
        }
    }

    /// A server that takes one request and answers `status`, giving back the
    /// request it got.
    fn server(status: &'static str) -> (Inspect, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let got = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("a line");
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    length = n.trim().parse().expect("a length");
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("the body");
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").expect("answer");
            head + &String::from_utf8(body).expect("UTF-8")
        });
        let api = Inspect::at(&format!("http://127.0.0.1:{port}")).expect("an address");
        (api, got)
    }

    #[test]
    fn a_note_is_one_post_on_its_session_with_its_kind_title_and_text() {
        let (api, got) = server("200 OK");
        let note = note();
        api.write(note.session.as_deref().expect("a session"), &note)
            .expect("written");
        let request = got.join().expect("server");
        assert!(
            request.starts_with(
                "POST /api/sessions/5c1d6e2a-8b3f-4c7d-9e0a-1f2b3c4d5e6f/notes HTTP/1.1\r\n"
            ),
            "{request}"
        );
        let (_, json) = request.split_once("\r\n\r\n").expect("a body");
        let json: serde_json::Value = serde_json::from_str(json).expect("JSON");
        assert_eq!(json["kind"], "handoff");
        assert_eq!(json["title"], "temet-work handoff on ankh#1");
        assert_eq!(json["body"], "The tower clock runs; the chime does not");
        assert_eq!(json["data"]["round"], 2);
    }

    #[test]
    fn an_answer_that_is_not_a_success_or_a_bad_session_id_is_an_error() {
        let (api, got) = server("404 Not Found");
        let why = api.write("5c1d6e2a", &note()).expect_err("unknown session");
        got.join().expect("server");
        assert!(why.contains("404"), "{why}");
        let why = api.write("../admin", &note()).expect_err("not an id");
        assert!(why.contains("not a session id"), "{why}");
    }

    #[test]
    fn the_address_is_read_with_its_port_and_path() {
        assert_eq!(
            Inspect::at("http://127.0.0.1:9989/"),
            Some(Inspect {
                host: "127.0.0.1".into(),
                port: 9989,
                base: String::new()
            })
        );
        assert_eq!(
            Inspect::at("http://mike.invalid/inspect").map(|i| (i.port, i.base)),
            Some((80, "inspect".into()))
        );
        assert_eq!(Inspect::at("https://mike.invalid"), None);
        assert_eq!(Inspect::at("http://:9989"), None);
    }
}
