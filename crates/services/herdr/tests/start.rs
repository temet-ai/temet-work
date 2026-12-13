//! A start as herdr-core receives it, against a stand-in core on a Unix socket
//! in a temporary folder.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use herdr::runner::Herdr;
use runner::{Program, Runner, Start, TerminalId};
use serde_json::{Value, json};

/// Answers one client connection, and passes each `terminal.run` line on.
fn answer(stream: UnixStream, runs: &Sender<String>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap_or_default();
        let result = match request["method"].as_str() {
            Some("hello") => json!({"core":{"id":"watch"}}),
            Some("events.subscribe") => json!({"terminals": []}),
            Some("terminal.run") => {
                let _ = runs.send(line.clone());
                if request["params"]["on"] == "lancre" {
                    json!({"address":"lancre/t8"})
                } else {
                    json!({"address": "t7"})
                }
            }
            Some("terminal.list") => {
                let _ = runs.send(line.clone());
                json!({"machines":[{"name":"lancre","state":"connected","id":"guild"}],
                       "terminals":[{"address":"lancre/t8","labels":{"launch":"carrot"}}]})
            }
            _ => json!({}),
        };
        let reply = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        if writeln!(writer, "{reply}").is_err() {
            return;
        }
    }
}

#[test]
fn an_agents_terminal_run_carries_its_herdr_space_tab_and_name() {
    // mike-keep: rust-temp-dir the folder is made new with mode 0700 below; a path that exists fails the test
    let folder = std::env::temp_dir().join(format!("temet-work-herdr-{}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .expect("a new temporary folder");
    let socket = folder.join("core.sock");
    let listener = UnixListener::bind(&socket).expect("the stand-in's socket");
    let (runs, received) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let runs = runs.clone();
            std::thread::spawn(move || answer(stream, &runs));
        }
    });

    let given = [
        ("agent", "author-22"),
        ("group", "watch"),
        ("issue", "ankh-morpork#12"),
        ("role", "author"),
        ("log", "5f3a"),
        ("launch", "carrot"),
    ];
    let start = Start {
        program: Program {
            argv: vec!["agent".into()],
            env: Vec::new(),
        },
        cwd: folder.clone(),
        labels: given.map(|(k, v)| (k.to_string(), v.to_string())).into(),
        machine: None,
    };
    let herdr = Herdr::default().socket(&socket);
    let started = herdr.start_with_core(&start);
    let line = received.recv_timeout(Duration::from_secs(1));
    let remote = herdr.start_with_core(&Start {
        machine: Some("lancre".into()),
        ..start
    });
    let _ = std::fs::remove_dir_all(&folder);

    assert_eq!(started, Ok((TerminalId("t7".into()), Some("watch".into()))));
    assert_eq!(
        remote,
        Ok((TerminalId("lancre/t8".into()), Some("guild".into())))
    );
    let calls: Vec<Value> = received
        .try_iter()
        .map(|l| serde_json::from_str(&l).unwrap())
        .collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["method"], "terminal.run");
    assert_eq!(calls[1]["method"], "terminal.list");
    assert_eq!(calls[1]["params"], json!({"labels":{"launch":"carrot"}}));
    let request: Value =
        serde_json::from_str(&line.expect("a terminal.run line")).expect("a line of JSON");
    let labels: BTreeMap<String, String> =
        serde_json::from_value(request["params"]["labels"].clone()).expect("labels");
    let expected: BTreeMap<String, String> = given
        .into_iter()
        .chain([
            ("owner", "temet-work"),
            ("program", "agent"),
            ("herdr.space", "sptemet-work-watch"),
            ("herdr.tab", "tbtemet-work-watch-ankh-morpork-12"),
            ("herdr.name", "author-22 ankh-morpork#12"),
        ])
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(labels, expected);
}

/// Answers one connection of a stand-in core whose `terminal.run` waits, for a
/// few seconds at most, until `of` runs have arrived, and then gives each its
/// own address; one still waiting then is answered with an error.
fn answer_together(stream: UnixStream, of: usize, arrived: &(Mutex<usize>, Condvar)) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap_or_default();
        let reply = match request["method"].as_str() {
            Some("events.subscribe") => {
                json!({"jsonrpc": "2.0", "id": request["id"], "result": {"terminals": []}})
            }
            Some("terminal.run") => {
                let (count, all_in) = arrived;
                let mut n = count.lock().expect("count");
                *n += 1;
                let mine = *n;
                all_in.notify_all();
                let (n, waited) = all_in
                    .wait_timeout_while(n, Duration::from_secs(5), |n| *n < of)
                    .expect("count");
                drop(n);
                if waited.timed_out() {
                    json!({"jsonrpc": "2.0", "id": request["id"],
                           "error": {"code": -32000, "message": "the others never came",
                                     "data": {"kind": "alone"}}})
                } else {
                    json!({"jsonrpc": "2.0", "id": request["id"],
                           "result": {"address": format!("t{mine}")}})
                }
            }
            _ => json!({"jsonrpc": "2.0", "id": request["id"], "result": {}}),
        };
        if writeln!(writer, "{reply}").is_err() {
            return;
        }
    }
}

#[test]
fn five_starts_at_once_each_reach_the_core_without_waiting_for_the_others() {
    // mike-keep: rust-temp-dir the folder is made new with mode 0700 below; a path that exists fails the test
    let folder =
        std::env::temp_dir().join(format!("temet-work-herdr-together-{}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .expect("a new temporary folder");
    let socket = folder.join("core.sock");
    let listener = UnixListener::bind(&socket).expect("the stand-in's socket");
    let arrived = Arc::new((Mutex::new(0), Condvar::new()));
    let theirs = Arc::clone(&arrived);
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let arrived = Arc::clone(&theirs);
            std::thread::spawn(move || answer_together(stream, 5, &arrived));
        }
    });

    let herdr = Arc::new(Herdr::default().socket(&socket));
    let starts: Vec<_> = (1..=5)
        .map(|n| {
            let herdr = Arc::clone(&herdr);
            let folder = folder.clone();
            std::thread::spawn(move || {
                herdr.start(&Start {
                    program: Program {
                        argv: vec!["agent".into()],
                        env: Vec::new(),
                    },
                    cwd: folder,
                    labels: BTreeMap::from([("agent".to_string(), format!("author-{n}"))]),
                    machine: None,
                })
            })
        })
        .collect();
    let mut started: Vec<String> = starts
        .into_iter()
        .map(|s| s.join().expect("a start").expect("started").0)
        .collect();
    let _ = std::fs::remove_dir_all(&folder);
    started.sort();
    assert_eq!(started, ["t1", "t2", "t3", "t4", "t5"]);
}
