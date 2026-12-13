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
use runner::{Delivery, Runner, RunnerError, TerminalId};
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
}

#[derive(Clone, Copy)]
enum Ending {
    /// Pushes a `finished` event for t7 on the subscription.
    Event,
    /// Closes the subscription.
    Closes,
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
                json!({"seq": 0, "terminals": [terminal("t7", "working"), terminal("t8", "done")]})
            }
            "terminal.get" => {
                core.gets.fetch_add(1, Ordering::SeqCst);
                terminal("t9", "working")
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
