//! What a stop and a send take from the event subscription instead of asking
//! the core again, and what an Enter press asks of it, against a stand-in core
//! on a Unix socket in a temporary folder.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use herdr::runner::Herdr;
use runner::{Delivery, Runner, RunnerError, Seen, Status, TerminalId};
use serde_json::{Value, json};

/// What the stand-in has been asked, and how it answers.
#[derive(Default)]
struct Core {
    methods: Mutex<Vec<String>>,
    refuse_status: std::sync::atomic::AtomicBool,
    /// Each `terminal.get`.
    gets: AtomicUsize,
    /// Each `terminal.rm`.
    rms: AtomicUsize,
    /// Each `terminal.send`.
    sends: AtomicUsize,
    /// The event connection, once `events.subscribe` has come in on it.
    events: Mutex<Option<UnixStream>>,
    /// What the stand-in does after it first refuses `terminal.rm` as live.
    after_live: Mutex<Option<Ending>>,
    /// The params of each `terminal.keys`.
    keys: Mutex<Vec<Value>>,
    /// The machine and argv of each `machine.exec`.
    execs: Mutex<Vec<(Value, Value)>>,
    /// What `hc get` prints on the other machine; none while that machine is lost.
    there: Mutex<Option<Value>>,
}

#[derive(Clone, Copy)]
enum Ending {
    /// Pushes a `finished` event for t7 on the subscription.
    Event,
    /// Closes the subscription.
    Closes,
}

/// An agent's t7 on the machine `lancre`, as its own core gives it.
fn remote(state: &str, turn: u64, agent: &str) -> Value {
    json!({"address": "t7", "labels": {"agent": agent, "log": "5f3a"}, "state": "live",
           "argv": ["claude", "Mend the clock"], "status": {"state": state}, "turn": turn})
}

fn base64(text: &str) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    text.as_bytes()
        .chunks(3)
        .flat_map(|c| {
            let n = (0..3).fold(0, |n, i| (n << 8) | usize::from(*c.get(i).unwrap_or(&0)));
            (0..=c.len()).map(move |i| char::from(SET[(n >> (18 - 6 * i)) & 63]))
        })
        .collect()
}

fn terminal(address: &str, state: &str) -> Value {
    json!({"address": address, "labels": {"temet.owner": "x"}, "state": "live",
           "status": {"state": state}})
}

fn answer(stream: UnixStream, core: &Core) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap_or_default();
        let method = request["method"].as_str().unwrap_or_default();
        core.methods.lock().expect("methods").push(method.into());
        let result = match method {
            "server.status" if core.refuse_status.load(Ordering::SeqCst) => {
                let refusal = json!({"jsonrpc": "2.0", "id": request["id"],
                    "error": {"code": -32000, "message": "unavailable"}});
                let _ = writeln!(writer, "{refusal}");
                continue;
            }
            "events.subscribe" => {
                *core.events.lock().expect("lock") = writer.try_clone().ok();
                let mut far = remote("working", 4, "author-1");
                far["address"] = json!("lancre/t7");
                let here = [terminal("t7", "working"), terminal("t8", "done"), far];
                json!({"seq": 0, "terminals": here})
            }
            "terminal.get" => {
                core.gets.fetch_add(1, Ordering::SeqCst);
                let mut facts = terminal("t9", "working");
                facts["turn"] = json!(3);
                facts
            }
            "machine.exec" => {
                let params = &request["params"];
                core.execs
                    .lock()
                    .expect("execs")
                    .push((params["on"].clone(), params["argv"].clone()));
                let Some(facts) = core.there.lock().expect("there").clone() else {
                    let refusal = json!({"jsonrpc": "2.0", "id": request["id"],
                        "error": {"code": -32000, "message": "lancre is not connected",
                                  "data": {"kind": "unavailable"}}});
                    let _ = writeln!(writer, "{refusal}");
                    continue;
                };
                json!({"code": 0, "signal": null, "stderr": "", "timed_out": false,
                       "stdout": base64(&facts.to_string())})
            }
            "terminal.send" => {
                core.sends.fetch_add(1, Ordering::SeqCst);
                json!({"status": "idle", "turn": 0, "started": true})
            }
            "terminal.keys" => {
                core.keys
                    .lock()
                    .expect("lock")
                    .push(request["params"].clone());
                json!({})
            }
            "terminal.rm" => {
                let ending = core.after_live.lock().expect("lock").take();
                let first = core.rms.fetch_add(1, Ordering::SeqCst) == 0;
                if let (true, Some(ending)) = (first, ending) {
                    let refusal = json!({"jsonrpc": "2.0", "id": request["id"],
                        "error": {"code": -32000, "message": "live", "data": {"kind": "live"}}});
                    let _ = writeln!(writer, "{refusal}");
                    let mut events = core.events.lock().expect("lock");
                    match (ending, events.take()) {
                        (Ending::Event, Some(mut events)) => {
                            let event = json!({"jsonrpc": "2.0", "method": "event",
                                "params": {"terminal": "t7", "type": "finished", "data": {}}});
                            let _ = writeln!(events, "{event}");
                            std::mem::forget(events);
                        }
                        (Ending::Closes, Some(events)) => {
                            let _ = events.shutdown(std::net::Shutdown::Both);
                        }
                        _ => {}
                    }
                    continue;
                }
                json!({})
            }
            _ => json!({}),
        };
        let reply = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        if writeln!(writer, "{reply}").is_err() {
            return;
        }
    }
}

fn stand_in(case: &str) -> (PathBuf, Arc<Core>, Herdr) {
    // mike-keep: rust-temp-dir the folder is made new with mode 0700 below; a path that exists fails the test
    let folder = std::env::temp_dir().join(format!(
        "temet-work-herdr-held-{case}-{}",
        std::process::id()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .expect("a new temporary folder");
    let socket: &Path = &folder.join("core.sock");
    let listener = UnixListener::bind(socket).expect("the stand-in's socket");
    let core = Arc::new(Core::default());
    let served = Arc::clone(&core);
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let core = Arc::clone(&served);
            std::thread::spawn(move || answer(stream, &core));
        }
    });
    (folder, core, Herdr::default().socket(socket))
}

#[test]
fn readiness_checks_the_socket_without_subscribing() {
    let (folder, core, runner) = stand_in("ready");
    for refused in [false, true] {
        core.refuse_status.store(refused, Ordering::SeqCst);
        assert_eq!(runner.ready().is_err(), refused, "refused={refused}");
        assert_eq!(
            std::mem::take(&mut *core.methods.lock().expect("methods")),
            ["hello", "server.status"],
            "refused={refused}"
        );
    }
    std::fs::remove_dir_all(folder).expect("remove stand-in");
    assert!(runner.ready().is_err());
}

#[test]
fn a_stop_that_finds_the_terminal_live_waits_for_its_finished_event_then_removes_it() {
    let (folder, core, herdr) = stand_in("event");
    *core.after_live.lock().expect("lock") = Some(Ending::Event);
    let stopped = herdr.stop(&TerminalId("t7".into()));
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(stopped, Ok(()));
    assert_eq!(
        core.rms.load(Ordering::SeqCst),
        2,
        "refused once, then done"
    );
}

#[test]
fn a_stop_does_not_wait_on_a_subscription_that_has_ended() {
    let (folder, core, herdr) = stand_in("closed");
    *core.after_live.lock().expect("lock") = Some(Ending::Closes);
    let started = std::time::Instant::now();
    let stopped = herdr.stop(&TerminalId("t7".into()));
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(stopped, Ok(()));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn a_send_only_if_idle_reads_the_status_the_subscription_holds() {
    let (folder, core, herdr) = stand_in("send");
    let busy = herdr.send(&TerminalId("t7".into()), "go on", true);
    let idle = herdr.send(&TerminalId("t8".into()), "go on", true);
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(busy, Err(RunnerError::Busy));
    assert_eq!(idle, Ok(Delivery::Started));
    assert_eq!(core.sends.load(Ordering::SeqCst), 1);
    assert_eq!(core.gets.load(Ordering::SeqCst), 0, "no terminal.get");
}

#[test]
fn a_status_is_asked_of_the_core_that_holds_the_terminal_and_never_read_from_the_subscription() {
    let (folder, core, herdr) = stand_in("status");
    let seen = |status, turns| Seen { status, turns };
    let here = herdr.status(&TerminalId("t7".into()));
    let far = TerminalId("lancre/t7".into());
    let lost = herdr.status(&far);
    let read = |facts| {
        *core.there.lock().expect("there") = Some(facts);
        herdr.status(&far)
    };
    let working = read(remote("working", 4, "author-1"));
    let ended = read(remote("idle", 5, "author-1"));
    let another = read(remote("working", 4, "author-2"));
    let unreadable = read(json!("no such terminal"));
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(here, Ok(seen(Status::Working, Some(3))));
    assert_eq!(core.gets.load(Ordering::SeqCst), 1, "one terminal.get");
    assert!(
        lost.is_err(),
        "listed as working, on a lost machine: {lost:?}"
    );
    assert_eq!(working, Ok(seen(Status::Working, Some(4))));
    assert_eq!(ended, Ok(seen(Status::Between, Some(5))));
    assert!(another.is_err(), "another core's t7: {another:?}");
    assert!(unreadable.is_err(), "{unreadable:?}");
    let asked = (json!("lancre"), json!(["hc", "get", "t7", "--json"]));
    assert_eq!(*core.execs.lock().expect("execs"), vec![asked; 5]);
}

#[test]
fn an_enter_press_asks_the_core_for_the_one_key_enter_and_types_nothing() {
    let (folder, core, herdr) = stand_in("enter");
    let pressed = herdr.enter(&TerminalId("t8".into()));
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(pressed, Ok(()));
    assert_eq!(
        *core.keys.lock().expect("lock"),
        vec![json!({"terminal": "t8", "keys": ["enter"]})]
    );
    assert_eq!(core.sends.load(Ordering::SeqCst), 0, "no terminal.send");
}
