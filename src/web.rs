//! The read-only status page (`docs/commands.md`, "The status page"): what the
//! people who filed the issues want to know, served over HTTP from inside the
//! daemon when the machine file sets `web = "ADDRESS:PORT"`.
//!
//! The listener is handed the receiver of the daemon's public view
//! ([`temet_work_core::PublicView`]) and the page's own token, and nothing
//! else: it holds no sender to the loop's inbox, so no request to it can reach
//! the loop. It reads only a request's first line and headers, never a body,
//! and answers a GET or HEAD of the page, its script, style and typeface, the
//! projection as JSON, and the page as a server-sent event stream that sends
//! the page's body again each time it changes.
//!
//! The token is its own file ([`token_path`]), made by `temet-work web-token`,
//! and read again for each request, so a token made anew with `--new` counts
//! at once and the old one is refused from then on: an event stream opened
//! with the old one ends at its next wake.
//! A request carries it as `Authorization: Bearer TOKEN`, or once as
//! `?token=TOKEN`, which is answered with a cookie that holds it and a
//! redirect to the same address without it. Any request without it gets 401,
//! a method other than GET or HEAD 405, and any other path, or a query other
//! than the token, 404.
//!
//! Every text on the page goes through [`escape`], and an address is a link
//! only when it is an `http` or `https` one ([`link`]).

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use temet_work_core::public::PublicView;
use tokio::sync::watch;

/// The latest public view, as the daemon publishes it; none before the first.
pub type Views = watch::Receiver<Option<Arc<PublicView>>>;

/// The cookie a first load with `?token=` sets.
const COOKIE: &str = "temet_work_web";

/// The most a request's first line and headers may take.
const HEAD_MAX: usize = 16 * 1024;

/// The most connections answered at once; event streams stay open, so
/// this is also the most pages followed at once.
const CONNECTIONS: usize = 64;

/// How long a client has to send its whole request head.
const HEAD_WITHIN: Duration = Duration::from_secs(10);

/// How long a write to a client may wait.
const WRITE_WITHIN: Duration = Duration::from_secs(10);

/// How long an event stream goes without sending anything: then it sends a
/// keepalive, and ends when the client has gone, the write fails or the token
/// it was opened with is no longer the page's.
const KEEPALIVE: Duration = Duration::from_secs(15);

/// How the page is served. [`Serving::new`] gives the daemon's.
#[derive(Clone, Debug)]
pub struct Serving {
    /// The page's token file, read again for each request ([`read_token`]).
    pub token: PathBuf,
    /// The most connections answered at once.
    pub connections: usize,
    /// How long a client has to send its whole request head.
    pub head_within: Duration,
    /// How long an event stream goes without sending anything before it
    /// sends a keepalive.
    pub keepalive: Duration,
    /// The time now, in milliseconds since 1970: each view is served as at it
    /// ([`PublicView::at`]).
    pub clock: fn() -> u64,
}

impl Serving {
    /// The page served with the token in the file at `token`, as the daemon
    /// serves it.
    pub fn new(token: PathBuf) -> Self {
        Self {
            token,
            connections: CONNECTIONS,
            head_within: HEAD_WITHIN,
            keepalive: KEEPALIVE,
            clock: crate::daemon::now_ms,
        }
    }
}

/// What every answer carries: nothing is kept, no address goes on to another
/// site, and only the page's own script and style run.
const HEADERS: &str = "Cache-Control: no-store\r\n\
Referrer-Policy: no-referrer\r\n\
X-Content-Type-Options: nosniff\r\n\
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; \
font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n";

/// The page's script: it swaps in each body the stream sends, writes each
/// time in the reader's own time zone, and marks the page stale while the
/// stream is down. The browser reconnects by itself.
pub const SCRIPT: &str = include_str!("web/page.js");

/// The page's style.
pub const STYLE: &str = include_str!("web/page.css");

/// Archivo, temet-work's typeface, as the desktop app ships it
/// (`app/assets/fonts/archivo`, SIL Open Font License 1.1).
const FONTS: [(&str, &[u8]); 2] = [
    (
        "/archivo-regular.ttf",
        include_bytes!("../app/assets/fonts/archivo/Archivo-Regular.ttf"),
    ),
    (
        "/archivo-semibold.ttf",
        include_bytes!("../app/assets/fonts/archivo/Archivo-SemiBold.ttf"),
    ),
];

/// Where the page's token is kept: `$XDG_CONFIG_HOME/temet-work/web-token`,
/// else `~/.config/temet-work/web-token`.
pub fn token_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("temet-work")
        .join("web-token")
}

/// Makes the token file at `path`: 256 random bits as hex, readable by its
/// user only. It refuses to replace a file that is there unless `new`.
pub fn make_token(path: &Path, new: bool) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    if path.exists() && !new {
        return Err(format!(
            "{} is there already; temet-work web-token --new replaces it, and every page \
             opened with the old one is refused",
            path.display()
        ));
    }
    let mut bits = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bits))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    let hex: String = bits.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Written beside it and renamed over it, so the file is never there with
    // another mode or half a token.
    let fresh = path.with_extension("new");
    let _ = std::fs::remove_file(&fresh);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&fresh)
        .and_then(|mut f| f.write_all(format!("{hex}\n").as_bytes()))
        .and_then(|()| std::fs::rename(&fresh, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&fresh);
        format!("{}: {e}", path.display())
    })
}

/// The token in the file at `path`, when the file is there, only its user
/// can read or write it, and it holds a token `web-token` made; else why not,
/// in one line.
pub fn read_token(path: &Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let shown = path.display();
    let meta = std::fs::metadata(path).map_err(|e| {
        format!(
            "the web page's token file {shown} cannot be read ({e}); temet-work web-token makes it"
        )
    })?;
    if meta.mode() & 0o077 != 0 {
        return Err(format!(
            "the web page's token file {shown} can be read by others (mode {:o}); chmod 600 it, \
             or make a new one with temet-work web-token --new",
            meta.mode() & 0o777
        ));
    }
    #[cfg(target_os = "linux")]
    if meta.uid() != rustix::process::getuid().as_raw() {
        return Err(format!(
            "the web page's token file {shown} belongs to another user"
        ));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
    let token = text.trim();
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "the web page's token file {shown} holds no token temet-work web-token made; \
             temet-work web-token --new makes one"
        ));
    }
    Ok(token.to_string())
}

/// Answers the page on `listener`, from a thread of its own and one for each
/// connection, as `serving` says, with the views `views` receives. Nothing it
/// is given can send to the daemon's loop.
pub fn serve(listener: TcpListener, serving: Serving, views: Views) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let serving = Arc::new(serving);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("web".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                // A connection past the limit is closed unanswered.
                if open.fetch_add(1, Ordering::SeqCst) >= serving.connections {
                    open.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let (serving, views, done) =
                    (Arc::clone(&serving), views.clone(), Arc::clone(&open));
                let spawned =
                    std::thread::Builder::new()
                        .name("web-client".into())
                        .spawn(move || {
                            // A second handle keeps the connection open until
                            // its place is freed, so a client that saw it close
                            // and comes back at once finds the place free.
                            let held = stream.try_clone();
                            answer(stream, &serving, views);
                            done.fetch_sub(1, Ordering::SeqCst);
                            drop(held);
                        });
                if spawned.is_err() {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })?;
    Ok(())
}

/// A request's first line and the headers the page reads.
#[derive(Debug, Default)]
struct Head {
    method: String,
    path: String,
    query: String,
    bearer: Option<String>,
    cookie: Option<String>,
}

/// Reads the first line and headers of a request, up to [`HEAD_MAX`] and for
/// at most `within` in all, however slowly the client sends them; what is not
/// a request by then reads as one with no method, path or token.
fn head(stream: &mut TcpStream, within: Duration) -> Head {
    let until = Instant::now() + within;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < HEAD_MAX {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    parse(&String::from_utf8_lossy(&buf))
}

fn parse(text: &str) -> Head {
    let mut lines = text.split("\r\n");
    let mut head = Head::default();
    let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
    if let [method, target, version] = first.as_slice()
        && version.starts_with("HTTP/1.")
    {
        head.method = (*method).to_string();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        head.path = path.to_string();
        head.query = query.to_string();
    } else {
        return Head::default();
    }
    for line in lines.take_while(|l| !l.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("authorization") {
            head.bearer = value.strip_prefix("Bearer ").map(|t| t.trim().to_string());
        } else if name.eq_ignore_ascii_case("cookie") {
            head.cookie = value
                .split(';')
                .filter_map(|c| c.trim().split_once('='))
                .find(|(n, _)| *n == COOKIE)
                .map(|(_, v)| v.to_string());
        }
    }
    head
}

/// Whether `given` is `token`, in a time that does not depend on where they
/// first differ.
fn same(given: &str, token: &str) -> bool {
    given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0u8, |d, (a, b)| d | (a ^ b))
            == 0
}

/// Writes an answer with no body, or with `body` unless the request was a HEAD.
fn respond(
    stream: &mut TcpStream,
    status: &str,
    extra: &str,
    kind: &str,
    body: &[u8],
    head_only: bool,
) {
    let mut out = format!(
        "HTTP/1.1 {status}\r\n{HEADERS}{extra}Content-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    if !head_only {
        out.extend_from_slice(body);
    }
    let _ = stream.write_all(&out);
    let _ = stream.flush();
}

/// Answers one connection.
fn answer(mut stream: TcpStream, serving: &Serving, views: Views) {
    let _ = stream.set_write_timeout(Some(WRITE_WITHIN));
    let head = head(&mut stream, serving.head_within);
    // The file is read for each request: a token made anew counts at once. A
    // file that cannot be read, or is open to others, lets nobody in.
    let token = read_token(&serving.token).unwrap_or_default();
    // The token alone is the one query the page takes.
    let from_query = head
        .query
        .strip_prefix("token=")
        .filter(|t| !t.contains('&'));
    let carried = head.bearer.as_deref().or(head.cookie.as_deref());
    let plain = "text/plain; charset=utf-8";
    let right = |t: &str| !token.is_empty() && same(t, &token);
    if !carried.is_some_and(right) && !from_query.is_some_and(right) {
        respond(
            &mut stream,
            "401 Unauthorized",
            "WWW-Authenticate: Bearer\r\n",
            plain,
            b"",
            false,
        );
        return;
    }
    let head_only = head.method == "HEAD";
    if head.method != "GET" && !head_only {
        respond(
            &mut stream,
            "405 Method Not Allowed",
            "Allow: GET, HEAD\r\n",
            plain,
            b"",
            false,
        );
        return;
    }
    let font = FONTS.iter().find(|(path, _)| *path == head.path);
    let known = font.is_some()
        || matches!(
            head.path.as_str(),
            "/" | "/events" | "/view.json" | "/page.js" | "/page.css"
        );
    if !known || (!head.query.is_empty() && from_query.is_none()) {
        respond(&mut stream, "404 Not Found", "", plain, b"", head_only);
        return;
    }
    if from_query.is_some() {
        // The token goes into a cookie the page's script cannot read, and out
        // of the address, so it is not left in the history.
        let extra = format!(
            "Location: {}\r\nSet-Cookie: {COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/\r\n",
            head.path
        );
        respond(&mut stream, "303 See Other", &extra, plain, b"", head_only);
        return;
    }
    let view = views.borrow().as_deref().map(|v| v.at((serving.clock)()));
    match head.path.as_str() {
        "/" => {
            let page = page(view.as_ref());
            respond(
                &mut stream,
                "200 OK",
                "",
                "text/html; charset=utf-8",
                page.as_bytes(),
                head_only,
            );
        }
        "/view.json" => {
            let json = serde_json::to_string(&view.unwrap_or_default()).unwrap_or_default();
            respond(
                &mut stream,
                "200 OK",
                "",
                "application/json",
                json.as_bytes(),
                head_only,
            );
        }
        "/page.js" => respond(
            &mut stream,
            "200 OK",
            "",
            "text/javascript; charset=utf-8",
            SCRIPT.as_bytes(),
            head_only,
        ),
        "/page.css" => respond(
            &mut stream,
            "200 OK",
            "",
            "text/css; charset=utf-8",
            STYLE.as_bytes(),
            head_only,
        ),
        _ if font.is_some() => {
            let bytes = font.map_or(&[][..], |(_, b)| *b);
            respond(&mut stream, "200 OK", "", "font/ttf", bytes, head_only);
        }
        _ => stream_page(stream, serving, &token, views, head_only),
    }
}

/// Sends the page's body now, and again each time the view changes it, until
/// the connection goes. A body the same as the last one sent is not sent
/// again, and a follower that reads slowly misses the views built meanwhile
/// and gets the latest. When [`Serving::keepalive`] has passed since the
/// stream last sent anything, however many views that left the body the same
/// came meanwhile, it sends a keepalive event, so a dead connection is
/// found by its failed write and the page's script sees a silent one, and it
/// ends when the client has gone or `token`, the token it was opened with, is
/// no longer the page's. Each view is sent as at the time it is sent, so an
/// issue done more than fourteen days ago leaves an idle page too.
fn stream_page(
    mut stream: TcpStream,
    serving: &Serving,
    token: &str,
    mut views: Views,
    head_only: bool,
) {
    let start = format!(
        "HTTP/1.1 200 OK\r\n{HEADERS}Content-Type: text/event-stream\r\nConnection: keep-alive\r\n\r\n"
    );
    if stream.write_all(start.as_bytes()).is_err() || head_only {
        return;
    }
    let alive = format!("event: alive\ndata: {}\n\n", serving.keepalive.as_millis());
    let mut last = String::new();
    // When the stream was last written to: a keepalive goes once
    // `serving.keepalive` has passed since then, however often a view that
    // leaves the body the same has woken the stream meanwhile.
    let mut written = Instant::now();
    loop {
        if closed(&stream) || !read_token(&serving.token).is_ok_and(|t| same(&t, token)) {
            return;
        }
        let view = views.borrow_and_update().clone();
        let body = body(view.map(|v| v.at((serving.clock)())).as_ref());
        let sent = if body != last {
            let out = event(&body);
            last = body;
            out
        } else if written.elapsed() >= serving.keepalive {
            alive.clone()
        } else {
            String::new()
        };
        if !sent.is_empty() {
            if stream.write_all(sent.as_bytes()).is_err() || stream.flush().is_err() {
                return;
            }
            written = Instant::now();
        }
        let left = serving.keepalive.saturating_sub(written.elapsed());
        if let Some(Err(_)) = within(views.changed(), left) {
            return;
        }
    }
}

/// Runs `future` on this thread for at most `wait`: its output, or none when
/// it was not ready in time.
fn within<F: std::future::Future>(future: F, wait: Duration) -> Option<F::Output> {
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let until = Instant::now() + wait;
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return Some(out);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        std::thread::park_timeout(left);
    }
}

/// Whether the client has closed the connection, found without writing to it.
fn closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0u8; 1];
    let gone = match stream.peek(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
    };
    gone || stream.set_nonblocking(false).is_err()
}

/// `body` as one server-sent event named `page`.
fn event(body: &str) -> String {
    let mut out = String::from("retry: 2000\nevent: page\n");
    for line in body.lines() {
        let _ = writeln!(out, "data: {line}");
    }
    out.push('\n');
    out
}

pub use page::{body, escape, link, page, utc};

mod page;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_as_its_utc_date_and_minute() {
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(1_795_000_000_000), "2026-11-18 11:06 UTC");
        assert_eq!(utc(951_782_400_000), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn a_request_head_is_read_for_its_method_path_and_token() {
        let h = parse(
            "GET /events?x=1 HTTP/1.1\r\nHost: a\r\nauthorization: Bearer abc\r\n\
Cookie: other=1; temet_work_web=def\r\n\r\n",
        );
        assert_eq!(
            (h.method.as_str(), h.path.as_str(), h.query.as_str()),
            ("GET", "/events", "x=1")
        );
        assert_eq!(h.bearer.as_deref(), Some("abc"));
        assert_eq!(h.cookie.as_deref(), Some("def"));
        let line = parse("{\"command\":\"hold\"}\n");
        assert!(line.method.is_empty() && line.bearer.is_none());
    }

    #[test]
    fn only_the_same_token_is_the_same() {
        assert!(same("abc", "abc"));
        assert!(!same("abd", "abc"));
        assert!(!same("ab", "abc"));
    }
}
