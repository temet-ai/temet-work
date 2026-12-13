use super::{has_session, usage};
use ::harness::transcript::{Adapter, Scan};
use serde_json::Value;

pub(super) fn adapter() -> Adapter {
    Adapter {
        home: usage::home,
        files: |home, dir, id| {
            let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
            [dir, &resolved]
                .into_iter()
                .map(|d| usage::project_dir(home, d).join(format!("{id}.jsonl")))
                .collect()
        },
        record,
        verify: has_session,
    }
}

fn record(scan: &mut Scan<'_>, v: &mut Value) -> Result<(), String> {
    if let Some(id) = v["sessionId"].as_str() {
        if id != scan.source.session {
            return Err("foreign session id".into());
        }
        if let Some(cwd) = v["cwd"].as_str() {
            if !scan.identified && !scan.cwd(cwd) {
                return Err("wrong session folder".into());
            }
            scan.identified = true;
        }
        if let Some(new) = scan.new_id {
            v["sessionId"] = new.into();
            scan.rewritten = true;
        }
    }
    if v["isSidechain"] == true
        || v["isMeta"] == true
        || v["isCompactSummary"] == true
        || v["isReplay"] == true
    {
        return Ok(());
    }
    if let Some(uuid) = v["uuid"].as_str()
        && !scan.seen.insert(uuid.into())
    {
        return Ok(());
    }
    let content = &v["message"]["content"];
    let blocks = content.as_array().into_iter().flatten();
    match v["type"].as_str() {
        Some("assistant") => {
            for block in blocks.filter(|b| b["type"] == "tool_use") {
                let Some(id) = block["id"].as_str() else {
                    continue;
                };
                let args = &block["input"];
                let name = block["name"].as_str().unwrap_or_default();
                let agent = matches!(name, "Task" | "Agent").then(|| {
                    (
                        args["subagent_type"].as_str().unwrap_or("general-purpose"),
                        args["prompt"]
                            .as_str()
                            .or_else(|| args["description"].as_str())
                            .unwrap_or_default(),
                    )
                });
                let file = match name {
                    "Write" | "Edit" | "MultiEdit" => args["file_path"].as_str(),
                    "NotebookEdit" => args["notebook_path"].as_str(),
                    _ => None,
                };
                scan.call(id, agent, file);
            }
        }
        Some("user") => {
            let mut result = false;
            let mut text = content.as_str().unwrap_or_default().to_owned();
            for block in blocks {
                if block["type"] == "tool_result" {
                    result = true;
                    if let Some(id) = block["tool_use_id"].as_str() {
                        scan.result(id, block["is_error"] != true)
                    }
                } else if block["type"] == "text" {
                    text.push_str(block["text"].as_str().unwrap_or_default());
                }
            }
            if !result
                && v["toolUseResult"].is_null()
                && v["sourceToolAssistantUUID"].is_null()
                && ![
                    "<system-reminder>",
                    "<local-command-",
                    "<command-name>",
                    "<task-notification>",
                ]
                .iter()
                .any(|s| text.trim_start().starts_with(s))
            {
                scan.prompt(&text);
            }
        }
        Some("attachment") if v["attachment"]["type"] == "queued_command" => {
            let a = &v["attachment"];
            if a["priority"] != "notification"
                && let Some(text) = a["prompt"].as_str()
            {
                scan.prompt(text)
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
fn step_session_fixture_lists_and_cuts() {
    use ::harness::{
        MachineId, Role,
        transcript::{Action, Kind, Location, Row, Source},
    };
    use serde_json::json;
    use std::fs;
    let home = super::tests::temp_home("step");
    let dir = home.canonicalize().unwrap();
    let id = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
    let new = "1b4e28ba-2fa1-41d2-883f-0016d3cca428";
    let folder = usage::project_dir(&home, &dir);
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{id}.jsonl"));
    let source = Source {
        step: "watch#12:4".parse().unwrap(),
        runtime: "claude".into(),
        session: id.into(),
        machine: MachineId::new("local"),
        role: Role::Author,
        location: Location {
            cwd: dir.clone(),
            home: Some(home.clone()),
        },
        alternatives: vec![],
        started_ms: 0,
        ended_ms: None,
    };
    let time = "2026-12-02T07:15:00Z";
    let mut records = vec![
        json!({"type":"user","message":{"content":"Start the watch"}}),
        json!({"type":"user","isSidechain":true,"message":{"content":"Side prompt"}}),
        json!({"type":"user","message":{"content":[{"type":"text","text":"Find the bell"}]}}),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Agent","id":"a","input":{"subagent_type":"scout","prompt":"\n\u{1b}[35mCheck Broad Way\u{1b}[0m\nReport back"}},{"type":"tool_use","name":"Write","id":"b","input":{"file_path":"watch.rs"}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a"}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b"}]}}),
        json!({"type":"attachment","attachment":{"type":"queued_command","prompt":"Try again"}}),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Task","id":"c","input":{"subagent_type":"reader","prompt":"Read the roster\ncarefully"}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c"}]}}),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","id":"d","input":{"file_path":"unfinished.rs"}}]}}),
    ];
    for (n, v) in records.iter_mut().enumerate() {
        v["cwd"] = json!(dir);
        v["sessionId"] = id.into();
        v["timestamp"] = time.into();
        v["uuid"] = format!("watch-{n}").into();
    }
    let encode = |rows: &[Value]| rows.iter().map(|v| format!("{v}\n")).collect::<String>();
    let raw = encode(&records) + "{";
    fs::write(&path, &raw).unwrap();
    let read = |action| adapter().run(&source, &action);
    assert_eq!(
        read(Action::Called).unwrap(),
        vec![
            Row::Called {
                agent_type: "scout".into(),
                text: "Check Broad Way".into()
            },
            Row::Called {
                agent_type: "reader".into(),
                text: "Read the roster".into()
            }
        ]
    );
    let points = read(Action::Points).unwrap();
    let ids: Vec<_> = points
        .iter()
        .map(|r| {
            let Row::Point {
                id,
                event,
                time: at,
                text,
            } = r
            else {
                panic!()
            };
            assert_eq!(at, time);
            (id.clone(), *event, text.as_str())
        })
        .collect();
    assert_eq!(
        ids.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>(),
        [
            (Kind::Prompt, "Find the bell"),
            (Kind::Agent, "scout  Check Broad Way"),
            (Kind::File, "watch.rs"),
            (Kind::Prompt, "Try again"),
            (Kind::Agent, "reader  Read the roster")
        ]
    );
    let cut = |at: String| {
        read(Action::Cut {
            at,
            id: new.into(),
            home: None,
        })
    };
    for (case, data, point) in [
        ("foreign", raw.clone(), ids[1].0.replace("4-", "5-")),
        ("changed", raw.replace("Broad", "Short"), ids[1].0.clone()),
        ("incomplete", encode(&records[..5]), ids[1].0.clone()),
    ] {
        fs::write(&path, &data).unwrap();
        assert!(cut(point).is_err(), "{case}");
        assert_eq!(fs::read_to_string(&path).unwrap(), data, "{case}");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "{case}");
    }
    fs::write(&path, &raw).unwrap();
    cut(ids[1].0.clone()).unwrap();
    has_session(&home, &dir, new).unwrap();
    let dest = folder.join(format!("{new}.jsonl"));
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        encode(&records[..6]).replace(id, new)
    );
    assert!(cut(ids[0].0.clone()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    fs::remove_dir_all(home).unwrap();
}
