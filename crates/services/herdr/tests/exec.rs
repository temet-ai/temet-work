//! The time a program run to its end is given, against a stand-in core on a
//! Unix socket in a temporary folder that answers every `machine.exec` at once.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use herdr::runner::Herdr;
use runner::{Program, Runner};
use serde_json::{Value, json};

/// The `timeout` and `on` of each `machine.exec` the stand-in was sent.
type Asked = Arc<Mutex<Vec<(Value, Value)>>>;

/// `done` and a line break, in base64.
const DONE: &str = "ZG9uZQo=";

fn answer(stream: UnixStream, asked: &Asked) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap_or_default();
        let result = match request["method"].as_str().unwrap_or_default() {
            "events.subscribe" => json!({"seq": 0, "terminals": []}),
            "machine.exec" => {
                let params = &request["params"];
                asked
                    .lock()
                    .expect("lock")
                    .push((params["timeout"].clone(), params["on"].clone()));
                json!({"code": 0, "signal": null, "stderr": "", "stdout": DONE,
                       "timed_out": false, "truncated": false, "ms": 9})
            }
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
fn a_program_given_longer_is_sent_that_time_within_the_cores_600_seconds() {
    let (folder, asked, herdr) = stand_in("within");
    let program = Program {
        argv: ["sh", "-c", "echo done"].map(String::from).to_vec(),
        env: vec![],
    };
    let answers = [
        herdr.exec_within(Some("mac"), &program, Duration::from_secs(600)),
        herdr.exec_within(None, &program, Duration::from_secs(3600)),
        herdr.exec_within(None, &program, Duration::from_secs(1)),
        // On a connection a longer wait was set on, a plain exec as before.
        herdr.exec(None, &program),
    ];
    let _ = std::fs::remove_dir_all(&folder);
    for a in &answers {
        assert_eq!(a, &Ok("done\n".to_string()));
    }
    assert_eq!(
        *asked.lock().expect("lock"),
        [
            (json!(600), json!("mac")),
            (json!(600), Value::Null),
            (json!(8), Value::Null),
            (json!(8), Value::Null),
        ]
    );
}
