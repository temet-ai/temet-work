//! The time a program run to its end is given, against a stand-in core on a
//! Unix socket in a temporary folder that answers every request at once.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use herdr::runner::Herdr;
use runner::{Program, Runner};
use serde_json::{Value, json};

/// The method, `timeout` and `on` of each request the stand-in was sent, with
/// the labels of a `terminal.run`.
type Asked = Arc<Mutex<Vec<(String, Value, Value, Value)>>>;

/// `done` and a line break, in base64.
const DONE: &str = "ZG9uZQo=";

fn answer(stream: UnixStream, asked: &Asked) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap_or_default();
        let method = request["method"].as_str().unwrap_or_default();
        let params = &request["params"];
        if !matches!(method, "events.subscribe" | "hello") {
            asked.lock().expect("lock").push((
                method.to_string(),
                params["timeout"].clone(),
                params["on"].clone(),
                params["labels"].clone(),
            ));
        }
        let result = match method {
            "events.subscribe" => json!({"seq": 0, "terminals": []}),
            "machine.exec" => {
                json!({"code": 0, "signal": null, "stderr": "", "stdout": DONE,
                       "timed_out": false, "truncated": false, "ms": 9})
            }
            "terminal.run" => json!({"address": "t7", "state": "live"}),
            "terminal.wait" => json!({"terminal": "t7", "ended": true, "reason": "exit",
                                      "exit_code": 0, "signal": null, "turn": 0, "children": []}),
            _ => json!({}),
        };
        let reply = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        if writeln!(writer, "{reply}").is_err() {
            return;
        }
    }
}

fn stand_in(case: &str) -> (PathBuf, Asked, Herdr) {
    // mike-keep: rust-temp-dir the folder is made new with mode 0700 below; a path that exists fails the test
    let folder = std::env::temp_dir().join(format!(
        "temet-work-herdr-exec-{case}-{}",
        std::process::id()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .expect("a new temporary folder");
    let socket: &Path = &folder.join("core.sock");
    let listener = UnixListener::bind(socket).expect("the stand-in's socket");
    let asked = Asked::default();
    let served = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let asked = Arc::clone(&served);
            std::thread::spawn(move || answer(stream, &asked));
        }
    });
    (folder, asked, Herdr::default().socket(socket))
}

#[test]
fn a_program_given_up_to_600_seconds_is_sent_that_time_and_one_given_longer_runs_in_a_terminal() {
    let (folder, asked, herdr) = stand_in("within");
    let program = Program {
        argv: ["sh", "-c", "echo done"].map(String::from).to_vec(),
        env: vec![("TEMET_WORK_COMMIT".into(), "c0ffee".into())],
    };
    let answers = [
        herdr.exec_within(Some("mac"), &program, Duration::from_secs(600)),
        herdr.exec_within(None, &program, Duration::from_secs(3600)),
        herdr.exec_within(None, &program, Duration::from_secs(1)),
        herdr.exec(None, &program),
    ];
    let _ = std::fs::remove_dir_all(&folder);
    for a in &answers {
        assert_eq!(a, &Ok("done\n".to_string()));
    }
    let exec =
        |timeout: u64, on: Value| ("machine.exec".to_string(), json!(timeout), on, Value::Null);
    let terminal = |method: &str, timeout: Value, labels: Value| {
        (method.to_string(), timeout, Value::Null, labels)
    };
    assert_eq!(
        *asked.lock().expect("lock"),
        [
            exec(600, json!("mac")),
            terminal(
                "terminal.run",
                Value::Null,
                json!({"exec": "sh", "commit": "c0ffee"})
            ),
            terminal("terminal.wait", json!(60.0), Value::Null),
            terminal("terminal.kill", Value::Null, Value::Null),
            terminal("terminal.rm", Value::Null, Value::Null),
            exec(8, Value::Null),
            exec(8, Value::Null),
            exec(8, Value::Null),
        ]
    );
}
