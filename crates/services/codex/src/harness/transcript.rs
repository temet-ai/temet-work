use super::{has_session, usage};
use ::harness::transcript::{Adapter, Scan};
use serde_json::Value;

pub(super) fn adapter() -> Adapter {
    Adapter {
        home: usage::home,
        files: |home, _, id| {
            let suffix = format!("-{id}.jsonl");
            usage::entries(&home.join("sessions"))
                .iter()
                .flat_map(|d| usage::entries(d))
                .flat_map(|d| usage::entries(&d))
                .flat_map(|d| usage::entries(&d))
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().ends_with(&suffix))
                })
                .collect()
        },
        record,
        verify: has_session,
    }
}

fn record(scan: &mut Scan<'_>, v: &mut Value) -> Result<(), String> {
    let ty = v["type"].as_str().unwrap_or_default().to_owned();
    let p = &mut v["payload"];
    if ty == "session_meta" {
        if scan.identified
            || p["id"] != scan.source.session
            || !p["cwd"].as_str().is_some_and(|s| scan.cwd(s))
            || !p["source"]["subagent"].is_null()
        {
            return Err("rollout is not the root session in this folder".into());
        }
        scan.identified = true;
        if let Some(id) = scan.new_id {
            p["id"] = id.into();
            scan.rewritten = true;
        }
        return Ok(());
    }
    if !scan.identified {
        return Err("missing rollout metadata".into());
    }
    let id = p["call_id"].as_str().unwrap_or_default();
    match (ty.as_str(), p["type"].as_str().unwrap_or_default()) {
        ("event_msg", "task_started" | "turn_started") => scan.turn(),
        ("response_item", "message") if p["role"] == "user" => scan.input(),
        ("event_msg", "item_completed") if p["item"]["type"] == "UserMessage" => {
            let item = &p["item"];
            if let Some(id) = item["id"].as_str()
                && !scan.seen.insert(id.into())
            {
                return Ok(());
            }
            let text: String = item["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["text"].as_str())
                .collect();
            scan.user(&text, true);
        }
        ("event_msg", "user_message") => {
            scan.user(p["message"].as_str().unwrap_or_default(), false)
        }
        ("response_item", "function_call" | "custom_tool_call" | "local_shell_call") => {
            let args: Value = serde_json::from_str(p["arguments"].as_str().unwrap_or_default())
                .unwrap_or(Value::Null);
            let agent = (p["name"] == "spawn_agent").then(|| {
                (
                    args["agent_type"].as_str().unwrap_or("default"),
                    args["message"]
                        .as_str()
                        .or_else(|| args["items"][0]["text"].as_str())
                        .unwrap_or_default(),
                )
            });
            scan.call(id, agent, None);
        }
        ("event_msg", "patch_apply_end") if p["success"] == true || p["status"] == "completed" => {
            if let Some(files) = p["changes"].as_object() {
                scan.changes(id, files.keys().cloned().collect());
            }
        }
        ("response_item", "function_call_output" | "custom_tool_call_output") => {
            scan.result(id, p["status"] != "failed")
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
    let home = super::trust_tests::temp("step");
    let dir = home.join("watch").canonicalize().unwrap();
    let id = "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55";
    let new = "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d56";
    let folder = home.join("sessions/2026/12/02");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("rollout-2026-12-02T07-15-00-{id}.jsonl"));
    let source = Source {
        step: "watch#12:4".parse().unwrap(),
        runtime: "codex".into(),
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
    let records=[
        ("session_meta",json!({"id":id,"cwd":dir,"source":"cli"})),
        ("event_msg",json!({"type":"user_message","message":"Start the watch"})),
        ("event_msg",json!({"type":"task_started"})),
        ("response_item",json!({"type":"message","role":"user","content":[{"type":"input_text","text":"Ring the bell"}]})),
        ("event_msg",json!({"type":"item_completed","item":{"type":"UserMessage","id":"u2","content":[{"type":"text","text":"Ring the bell"}]}})),
        ("event_msg",json!({"type":"user_message","message":"Ring the bell"})),
        ("response_item",json!({"type":"function_call","call_id":"a","name":"spawn_agent","arguments":json!({"agent_type":"scout","message":"Check Broad Way\nReport back"}).to_string()})),
        ("response_item",json!({"type":"function_call_output","call_id":"a","output":"{}"})),
        ("response_item",json!({"type":"custom_tool_call","name":"apply_patch","call_id":"b","input":"patch"})),
        ("event_msg",json!({"type":"patch_apply_end","call_id":"b","success":true,"changes":{"watch.rs":{"type":"update","unified_diff":"change"}}})),
        ("response_item",json!({"type":"custom_tool_call_output","call_id":"b","output":"done"})),
        ("response_item",json!({"type":"function_call","name":"shell","call_id":"c","arguments":"{}"})),
        ("response_item",json!({"type":"function_call_output","call_id":"c","output":"wrote another file"})),
    ].map(|(ty,p)|json!({"timestamp":time,"type":ty,"payload":p}));
    let encode = |rows: &[Value]| rows.iter().map(|v| format!("{v}\n")).collect::<String>();
    let raw = encode(&records) + "{";
    fs::write(&path, &raw).unwrap();
    let read = |action| adapter().run(&source, &action);
    assert_eq!(
        read(Action::Called).unwrap(),
        vec![Row::Called {
            agent_type: "scout".into(),
            text: "Check Broad Way".into()
        }]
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
            (Kind::Prompt, "Ring the bell"),
            (Kind::Agent, "scout  Check Broad Way"),
            (Kind::File, "watch.rs")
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
        ("foreign", raw.clone(), ids[2].0.replace("4-", "5-")),
        (
            "changed",
            raw.replace("watch.rs", "bell.rs"),
            ids[2].0.clone(),
        ),
        ("incomplete", encode(&records[..10]), ids[2].0.clone()),
    ] {
        fs::write(&path, &data).unwrap();
        assert!(cut(point).is_err(), "{case}");
        assert_eq!(fs::read_to_string(&path).unwrap(), data, "{case}");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "{case}");
    }
    fs::write(&path, &raw).unwrap();
    for (i, end) in [(0, 3), (1, 8), (2, 11)] {
        cut(ids[i].0.clone()).unwrap();
        has_session(&home, &dir, new).unwrap();
        let dest = usage::rollout_of(&home, &dir, new).unwrap();
        assert_eq!(
            fs::read_to_string(&dest).unwrap(),
            encode(&records[..end]).replace(id, new)
        );
        fs::remove_file(dest).unwrap();
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);

    let mut parallel = records[..8].to_vec();
    for (second, payload) in [
        (
            1,
            json!({"type":"custom_tool_call","name":"apply_patch","call_id":"p"}),
        ),
        (
            2,
            json!({"type":"custom_tool_call","name":"apply_patch","call_id":"q"}),
        ),
        (
            3,
            json!({"type":"patch_apply_end","call_id":"p","success":true,"changes":{"watch.rs":{"type":"update"}}}),
        ),
        (
            4,
            json!({"type":"patch_apply_end","call_id":"q","success":true,"changes":{"bell.rs":{"type":"add"}}}),
        ),
        (
            5,
            json!({"type":"custom_tool_call_output","call_id":"q","output":"done"}),
        ),
        (
            6,
            json!({"type":"custom_tool_call_output","call_id":"p","output":"done"}),
        ),
    ] {
        let ty = if payload["type"] == "patch_apply_end" {
            "event_msg"
        } else {
            "response_item"
        };
        parallel.push(
            json!({"timestamp":format!("2026-12-02T07:15:0{second}Z"),"type":ty,"payload":payload}),
        );
    }
    let complete = encode(&parallel);
    parallel.extend_from_slice(&records[11..]);
    fs::write(&path, encode(&parallel)).unwrap();
    let second =
        |n: u64| time.parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64 + n * 1000;
    for (start, end, expected) in [
        (
            3,
            6,
            vec![
                ("watch.rs", "2026-12-02T07:15:03Z"),
                ("bell.rs", "2026-12-02T07:15:04Z"),
            ],
        ),
        (4, 5, vec![("bell.rs", "2026-12-02T07:15:04Z")]),
        (5, 6, vec![]),
    ] {
        let slice = Source {
            started_ms: second(start),
            ended_ms: Some(second(end)),
            ..source.clone()
        };
        let rows = adapter().run(&slice, &Action::Points).unwrap();
        assert_eq!(rows.len(), expected.len(), "{start}..{end}: {rows:?}");
        for (row, (file, when)) in rows.iter().zip(expected) {
            let Row::Point {
                id: point,
                text,
                time,
                event: Kind::File,
            } = row
            else {
                panic!("{row:?}")
            };
            assert_eq!(
                (text.as_str(), time.as_str()),
                (file, when),
                "{start}..{end}"
            );
            adapter()
                .run(
                    &slice,
                    &Action::Cut {
                        id: new.into(),
                        at: point.clone(),
                        home: None,
                    },
                )
                .unwrap();
            let dest = usage::rollout_of(&home, &dir, new).unwrap();
            assert_eq!(
                fs::read_to_string(&dest).unwrap(),
                complete.replace(id, new),
                "{file}"
            );
            fs::remove_file(dest).unwrap();
        }
    }
    parallel[12]["payload"]["status"] = "failed".into();
    fs::write(&path, encode(&parallel)).unwrap();
    let rows = read(Action::Points).unwrap();
    assert!(
        matches!(&rows[2..], [Row::Point { text, .. }] if text == "watch.rs"),
        "{rows:?}"
    );
    fs::remove_dir_all(home).unwrap();
}
