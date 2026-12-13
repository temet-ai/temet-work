use serde_json::json;

use crate::command::{Command, Request};
use crate::event::Event;
use crate::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{IssueWorkflow, Role, WORKFLOW_BYTES, WORKFLOW_UNTIL_CHARS, WorkflowStages};
use crate::reply::{Reply, news};
use crate::sender::{Peer, Sender};
use crate::version::Version;
use crate::world::World;

fn issue(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

/// Issues 6 and 7 of ankh and 1 of quirm, synced, with author-1 on ankh#6.
fn world() -> World {
    let mut events = Vec::new();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        events.push(Event::IssueSynced {
            labels: None,
            issue: issue(project, key),
            title: format!("The lamp on Treacle Mine Road {key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
    }
    events.push(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(issue("ankh", "6")),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    World::replay(&events).0
}

fn stages() -> Vec<serde_json::Value> {
    vec![
        json!({"name": "plan", "brief": "Sam Vimes plans the rota"}),
        json!({"name": "build", "after": ["plan"]}),
    ]
}

fn set(on: &IssueId, stages: Option<Vec<serde_json::Value>>, runs: bool, at_ms: u64) -> Command {
    Command::SetWorkflow {
        force: true,
        issue: on.clone(),
        stages,
        planned: false,
        runs,
        until: None,
        at_ms,
        expect: None,
    }
}

/// Runs `command` from a person on `w`, applying the event it makes, if any.
fn run(w: &mut World, command: &Command) -> Result<Option<Event>, String> {
    let event = w.check(None, command)?;
    if let Some(e) = &event {
        w.apply(e);
    }
    Ok(event)
}

fn read(w: &World, on: &IssueId) -> Vec<IssueWorkflow> {
    w.workflows_of(Some(on), None)
}

#[test]
fn a_set_is_kept_with_its_until_and_stages_read_back_per_project_and_a_second_replaces_it() {
    let mut w = world();
    let six = issue("ankh", "6");
    let first = set(&six, Some(stages()), true, 1_764_770_000_000);
    let event = run(&mut w, &first).expect("taken").expect("an event");
    let kept = IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: six.clone(),
        stages: Some(WorkflowStages::from_values(stages())),
        planned: false,
        runs: true,
        until: None,
        at_ms: 1_764_770_000_000,
    };
    assert_eq!(
        event,
        Event::WorkflowSet {
            workflow: kept.clone()
        }
    );
    assert_eq!(read(&w, &six), vec![kept]);

    let second = Command::SetWorkflow {
        force: true,
        issue: six.clone(),
        stages: Some(vec![json!({"name": "review"})]),
        planned: true,
        runs: false,
        until: None,
        at_ms: 1_764_770_000_500,
        expect: None,
    };
    run(&mut w, &second).expect("taken").expect("an event");
    assert_eq!(
        read(&w, &six),
        vec![IssueWorkflow {
            agents: Default::default(),
            agents_commit: None,
            issue: six.clone(),
            stages: Some(WorkflowStages::from_values(vec![json!({"name": "review"})])),
            planned: false,
            runs: false,
            until: None,
            at_ms: 1_764_770_000_500,
        }]
    );

    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), false, 10)).expect("taken");
    run(&mut w, &set(&six, None, true, 20)).expect("taken");
    let kept = read(&w, &six);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].stages, None,
        "the issue follows its project's workflow"
    );
    assert!(kept[0].runs);

    let mut w = world();
    let six = issue("ankh", "6");
    let event = run(&mut w, &until(set(&six, Some(stages()), true, 10), "plan"))
        .expect("taken")
        .expect("an event");
    let kept = IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: six.clone(),
        stages: Some(WorkflowStages::from_values(stages())),
        planned: false,
        runs: true,
        until: Some("plan".into()),
        at_ms: 10,
    };
    assert_eq!(
        event,
        Event::WorkflowSet {
            workflow: kept.clone()
        },
        "the set's event carries the stop"
    );
    assert_eq!(read(&w, &six), vec![kept]);

    run(&mut w, &until(set(&six, Some(stages()), false, 20), "plan")).expect("taken");
    let off = read(&w, &six);
    assert_eq!(
        (off[0].runs, off[0].until.as_deref()),
        (false, Some("plan"))
    );

    run(
        &mut w,
        &until(set(&six, Some(stages()), false, 20), "build"),
    )
    .expect("taken")
    .expect("an event");
    assert_eq!(read(&w, &six)[0].until.as_deref(), Some("build"));

    run(&mut w, &set(&six, Some(stages()), true, 30)).expect("taken");
    assert_eq!(read(&w, &six)[0].until, None);

    let mut w = world();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        run(&mut w, &set(&issue(project, key), None, true, 1)).expect("taken");
    }
    let ankh = w.workflows_of(None, Some(&ProjectId::new("ankh")));
    assert_eq!(
        ankh.iter().map(|s| s.issue.clone()).collect::<Vec<_>>(),
        vec![issue("ankh", "6"), issue("ankh", "7")]
    );
    assert!(
        w.workflows_of(None, Some(&ProjectId::new("pseudopolis")))
            .is_empty()
    );
    let both = Command::Workflow {
        issue: Some(issue("ankh", "6")),
        project: Some(ProjectId::new("ankh")),
    };
    assert!(w.check(None, &both).is_err());
    let neither = Command::Workflow {
        issue: None,
        project: None,
    };
    assert!(w.check(None, &neither).is_err());
}

#[test]
fn a_forced_set_increases_the_version_and_an_older_event_cannot_replace_it() {
    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), true, 20)).expect("taken");
    run(&mut w, &set(&six, None, false, 10)).expect("forced");
    let before = read(&w, &six);
    assert_eq!(before[0].at_ms, 21);
    w.apply(&Event::WorkflowSet {
        workflow: IssueWorkflow {
            at_ms: 5,
            ..before[0].clone()
        },
    });
    assert_eq!(read(&w, &six), before);
    let read_older = expecting(set(&six, None, false, 10), 21);
    assert_eq!(
        run(&mut w, &read_older).expect_err("refused"),
        "the set of ankh#6 at 10 is not after the workflow it read, set at 21"
    );
    assert_eq!(read(&w, &six), before);

    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), true, 20)).expect("kept");
    let before = read(&w, &six);
    let same = expecting(set(&six, None, false, 20), 20);
    assert_eq!(
        run(&mut w, &same).expect_err("refused"),
        "the set of ankh#6 at 20 is not after the workflow it read, set at 20"
    );
    assert_eq!(read(&w, &six), before);
    let seven = issue("ankh", "7");
    for zero in [
        set(&seven, None, true, 0),
        expecting(set(&seven, None, true, 0), 0),
    ] {
        assert_eq!(
            run(&mut w, &zero).expect_err("refused"),
            "a workflow is set at a time after 1970: the set of ankh#7 says at_ms 0"
        );
    }
    assert!(read(&w, &seven).is_empty());

    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &expecting(set(&six, Some(stages()), true, 20), 0)).expect("kept");
    let first = read(&w, &six);
    assert_eq!(first[0].at_ms, 20);

    let second = expecting(set(&six, None, false, 30), 20);
    run(&mut w, &second).expect("kept").expect("an event");
    let kept = read(&w, &six);
    assert_eq!((kept[0].at_ms, kept[0].runs), (30, false));

    let stale = expecting(set(&six, Some(stages()), true, 40), 20);
    let refused = w.versioned_events(None, &stale).expect_err("refused");
    assert_eq!(refused.current, Some(Version::Revision(30)));
    assert_eq!(
        serde_json::to_value(Reply::version_refused(refused)).expect("json"),
        json!({"reply":"refused","code":"changed","current":30,"why":"the record changed since it was read"})
    );

    let none = expecting(set(&six, Some(stages()), true, 50), 0);
    assert_eq!(
        w.versioned_events(None, &none)
            .expect_err("refused")
            .current,
        Some(Version::Revision(30))
    );
    let seven = issue("ankh", "7");
    assert_eq!(
        w.versioned_events(None, &expecting(set(&seven, None, true, 60), 30))
            .expect_err("refused")
            .current,
        Some(Version::Revision(0))
    );
    assert_eq!(read(&w, &six), kept);
    assert!(read(&w, &seven).is_empty());
}

fn expecting(command: Command, read: u64) -> Command {
    match command {
        Command::SetWorkflow {
            issue,
            stages,
            planned,
            runs,
            until,
            at_ms,
            ..
        } => Command::SetWorkflow {
            force: false,
            issue,
            stages,
            planned,
            runs,
            until,
            at_ms,
            expect: Some(read),
        },
        other => other,
    }
}

#[test]
fn a_set_on_an_issue_not_held_from_an_agent_without_the_token_or_too_large_is_refused_and_a_read_admitted()
 {
    let mut w = world();
    let missing = set(&issue("ankh", "99"), Some(stages()), true, 1);
    assert_eq!(
        run(&mut w, &missing).expect_err("refused"),
        "there is no issue ankh#99"
    );

    let six = issue("ankh", "6");
    let why = w
        .check(Some(&AgentId::new("author-1")), &set(&six, None, true, 1))
        .expect_err("refused");
    assert!(why.contains("author-1 is an agent"), "{why}");

    let big = vec![json!({"key": "plan", "prompt": "x".repeat(WORKFLOW_BYTES)})];
    let bytes = serde_json::to_string(&big).expect("json").len();
    let why = run(&mut w, &set(&six, Some(big), true, 1)).expect_err("refused");
    assert!(why.contains(&bytes.to_string()), "{why}");
    assert!(why.contains(&WORKFLOW_BYTES.to_string()), "{why}");
    assert!(w.workflows.is_empty(), "nothing kept");

    let mut w = world();
    let six = issue("ankh", "6");
    let why = run(&mut w, &until(set(&six, None, true, 1), "")).expect_err("refused");
    assert_eq!(
        why,
        "an issue's workflow stops after a stage named in 1 to 64 characters, and the until \
         of ankh#6 has 0"
    );
    let long = "x".repeat(WORKFLOW_UNTIL_CHARS + 1);
    let why = run(&mut w, &until(set(&six, None, true, 1), &long)).expect_err("refused");
    assert!(why.contains("1 to 64 characters"), "{why}");
    assert!(why.contains("has 65"), "{why}");
    assert!(w.workflows.is_empty(), "nothing kept");

    let wide = "ü".repeat(WORKFLOW_UNTIL_CHARS);
    assert_eq!(wide.len(), 128);
    run(&mut w, &until(set(&six, None, true, 1), &wide)).expect("taken");
    assert_eq!(read(&w, &six)[0].until.as_deref(), Some(wide.as_str()));

    let w = world();
    let unproven = Sender {
        by: None,
        proof: None,
        peer: Peer::NONE,
    };
    let six = issue("ankh", "6");
    assert!(w.admit(&unproven, &set(&six, None, true, 1)).is_err());
    let read = Command::Workflow {
        issue: Some(six),
        project: None,
    };
    assert_eq!(w.admit(&unproven, &read), Ok(()));
    assert!(!read.changes());
}

fn until(command: Command, stop: &str) -> Command {
    match command {
        Command::SetWorkflow {
            issue,
            stages,
            planned,
            runs,
            at_ms,
            expect,
            force,
            ..
        } => Command::SetWorkflow {
            force,
            issue,
            stages,
            planned,
            runs,
            until: Some(stop.into()),
            at_ms,
            expect,
        },
        other => other,
    }
}

fn plan_stages_follow_the_writer_across_control_changes_clear_and_replay() {
    use crate::command::{refining, staged, test_plan};
    let id = issue("ankh", "1");
    let sender = AgentId::new("refiner-1");
    let initial = vec![
        serde_json::json!({"name":"plan"}),
        serde_json::json!({"name":"build"}),
    ];
    let mut w = refining();
    let first = w
        .events(Some(&sender), &staged(Some(0), initial.clone()))
        .unwrap();
    assert!(
        matches!(first.as_slice(), [Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }] if workflow.planned && workflow.runs)
    );
    let mut history = Vec::new();
    let mut save = |w: &mut World, events: &[Event]| {
        for event in events {
            if matches!(event, Event::WorkflowSet { .. }) {
                w.apply(event);
                history.push(event.clone());
                let replayed = refining().replay_onto(&history).0;
                let loaded = World::from_loaded(replayed.objects(), Default::default());
                assert_eq!(replayed.workflows[&id], w.workflows[&id]);
                assert_eq!(loaded.workflows[&id], w.workflows[&id]);
            }
        }
    };
    save(&mut w, &first);
    let revised = vec![
        serde_json::json!({"name":"plan"}),
        serde_json::json!({"name":"build","brief":"Mend the clock"}),
    ];
    let next = staged(Some(w.workflows[&id].at_ms), revised.clone());
    assert!(
        w.events(Some(&sender), &next)
            .unwrap_err()
            .contains("result note")
    );
    let result = Command::Note {
        issue: id.clone(),
        id: "0193a1b2-7c3d-4e4f-8a5b-000000000123".into(),
        kind: "result".into(),
        text: "Update the clock stages".into(),
        replaces: None,
        step: None,
    };
    let note = w.events(Some(&sender), &result).unwrap();
    for event in &note {
        w.apply(event);
    }
    let revised_events = w.events(Some(&sender), &next).unwrap();
    save(&mut w, &revised_events);
    assert!(w.workflows[&id].planned);
    let person = |world: &World, stages, planned| {
        let version = world.workflows[&id].at_ms;
        world
            .events(
                None,
                &Command::SetWorkflow {
                    issue: id.clone(),
                    stages,
                    planned,
                    runs: true,
                    until: Some("build".into()),
                    at_ms: version + 1,
                    expect: Some(version),
                    force: false,
                },
            )
            .unwrap()
    };
    let controls = person(&w, Some(revised.clone()), false);
    save(&mut w, &controls);
    assert!(w.workflows[&id].planned && w.workflows[&id].runs);
    let changed = person(&w, Some(initial), true);
    save(&mut w, &changed);
    assert!(!w.workflows[&id].planned);
    let version = w.workflows[&id].at_ms;
    assert!(
        w.events(Some(&sender), &staged(Some(version), revised.clone()))
            .unwrap_err()
            .contains("person")
    );
    let plain = w.events(Some(&sender), &test_plan(&[])).unwrap();
    assert!(matches!(
        plain.as_slice(),
        [
            Event::StageEntered {
                source_note: Some(_),
                ..
            },
            Event::PlanWritten { .. }
        ]
    ));
    let mut ordinary = w.clone();
    for event in &plain {
        ordinary.apply(event);
    }
    assert_eq!(ordinary.workflows[&id], w.workflows[&id]);
    let clear = person(&w, None, true);
    save(&mut w, &clear);
    assert!(w.workflows[&id].stages.is_none() && !w.workflows[&id].planned);
    assert!(w.workflows[&id].runs);
    assert_eq!(w.workflows[&id].until.as_deref(), Some("build"));
    assert!(w.workflows[&id].agents.is_empty() && w.workflows[&id].agents_commit.is_none());
    assert_eq!(w.issue_flow(&id), w.project_flow(&id.project));
    let set_again = w
        .events(
            Some(&sender),
            &staged(Some(w.workflows[&id].at_ms), revised),
        )
        .unwrap();
    save(&mut w, &set_again);
    let kept = &w.workflows[&id];
    assert!(kept.planned && kept.runs);
    assert_eq!(kept.until.as_deref(), Some("build"));
}

#[test]
fn the_workflows_are_kept_as_objects_and_their_wire_forms_are_the_contracts() {
    plan_stages_follow_the_writer_across_control_changes_clear_and_replay();
    let six = issue("ankh", "6");
    let docs = include_str!("../../../docs/commands.md")
        .split("## An issue's workflow")
        .nth(1)
        .unwrap();
    let line = docs
        .lines()
        .find(|line| line.starts_with(r#"{"by":null,"command":{"command":"set_workflow""#))
        .unwrap();
    let request: Request = serde_json::from_str(line).unwrap();
    let mut w = world();
    let event = run(&mut w, &request.command).unwrap().unwrap();
    let reply = docs
        .lines()
        .find(|line| line.starts_with(r#"{"reply":"workflow""#))
        .unwrap();
    assert_eq!(
        serde_json::to_value(news(&event)).unwrap(),
        serde_json::from_str::<serde_json::Value>(reply).unwrap()
    );
    assert_eq!(read(&w, &six)[0].at_ms, 1_764_770_000_000);
    for method in [
        json!(true),
        json!("squash"),
        json!("rebase"),
        json!("merge"),
    ] {
        let raw = vec![json!({"name":"land","kind":"merge","merge":method})];
        let saved = WorkflowStages::from_values(raw.clone());
        assert!(saved.checked().is_some(), "{method}");
        assert_eq!(saved.to_values(), raw, "{method}");
    }
    for raw in [
        json!(stages()),
        json!(null),
        json!([{"key":"plan","prompt":"Sam Vimes plans"}]),
        json!([{"name":"plan","after":"gone"}]),
        json!([{"name":"draft","key":"rota"},{"name":"rota"}]),
        json!([{"name":"land","merge":"bogus"}]),
        json!([{"name":"draft","kind":"review"}]),
        json!([{"name":"review","reviewers":["vimes"],"after_fix":"review"}]),
        json!([{"name":"draft","skills":["*","patrol"]}]),
        json!([{"name":"design","renamed_from":"plan"}]),
        json!([]),
        json!([42,{"bad":true}]),
        json!("broken"),
    ] {
        let record = json!({"issue":six,"stages":raw,"planned":false,"runs":true,"at_ms":1});
        let workflow: IssueWorkflow = serde_json::from_value(record.clone()).unwrap();
        assert_eq!(serde_json::to_value(&workflow).unwrap(), record);
        match &workflow.stages {
            None => assert!(raw.is_null()),
            Some(WorkflowStages::Checked(_)) => assert_eq!(raw, json!(stages())),
            Some(WorkflowStages::Legacy(value)) => {
                assert_ne!(raw, json!(stages()));
                assert_eq!(value, &raw);
            }
        }
        let event = Event::WorkflowSet {
            workflow: workflow.clone(),
        };
        let decoded: Event = serde_json::from_str(&serde_json::to_string(&event).unwrap()).unwrap();
        let replayed = world().replay_onto([&decoded]).0;
        let loaded = World::from_loaded(replayed.objects(), Default::default());
        assert_eq!(loaded.workflows, replayed.workflows);
        assert_eq!(read(&loaded, &six), [workflow]);
        let old = json!({"command":"set_workflow","issue":six,"stages":[{"key":"plan","prompt":"Sam Vimes plans"}],"at_ms":2,"expect":1});
        let command: Command = serde_json::from_value(old).unwrap();
        assert!(loaded.events(None, &command).unwrap_err().contains("name"));
        for replacement in [Some(stages()), None] {
            let mut corrected = loaded.clone();
            let edit = expecting(set(&six, replacement.clone(), true, 2), 1);
            run(&mut corrected, &edit).unwrap().unwrap();
            assert_eq!(
                serde_json::to_value(&read(&corrected, &six)[0].stages).unwrap(),
                json!(replacement)
            );
        }
    }

    let line = r#"{"by":null,"command":{"command":"set_workflow","issue":{"project":"p1","key":"6"},"stages":[{"key":"plan"}],"planned":false,"runs":true,"at_ms":1764770000000}}"#;
    let request: Request = serde_json::from_str(line).expect("a request");
    assert_eq!(
        request.command,
        Command::SetWorkflow {
            issue: issue("p1", "6"),
            stages: Some(vec![json!({"key": "plan"})]),
            planned: false,
            runs: true,
            until: None,
            at_ms: 1_764_770_000_000,
            expect: None,
            force: false,
        }
    );
    let none = r#"{"command":"set_workflow","issue":{"project":"p1","key":"6"},"stages":null,"planned":false,"runs":true,"at_ms":1}"#;
    let command: Command = serde_json::from_str(none).expect("a command");
    assert_eq!(serde_json::to_string(&command).expect("json"), none);
    let compared = r#"{"command":"set_workflow","issue":{"project":"p1","key":"6"},"stages":null,"planned":false,"runs":true,"at_ms":2,"expect":1}"#;
    let command: Command = serde_json::from_str(compared).expect("a command");
    assert!(matches!(
        command,
        Command::SetWorkflow {
            expect: Some(1),
            ..
        }
    ));
    assert_eq!(serde_json::to_string(&command).expect("json"), compared);
    let stopped = r#"{"command":"set_workflow","issue":{"project":"p1","key":"6"},"stages":null,"planned":false,"runs":false,"until":"plan","at_ms":3}"#;
    let command: Command = serde_json::from_str(stopped).expect("a command");
    assert!(matches!(
        &command,
        Command::SetWorkflow {
            until: Some(stop),
            ..
        } if stop == "plan"
    ));
    assert_eq!(serde_json::to_string(&command).expect("json"), stopped);
    for read in [
        r#"{"command":"workflow","issue":{"project":"p1","key":"6"}}"#,
        r#"{"command":"workflow","project":"p1"}"#,
    ] {
        let command: Command = serde_json::from_str(read).expect("a read");
        assert_eq!(serde_json::to_string(&command).expect("json"), read);
    }
    let workflow = IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: issue("p1", "6"),
        stages: None,
        planned: false,
        runs: true,
        until: None,
        at_ms: 1,
    };
    let reply = Reply::Workflow {
        workflows: vec![workflow.clone()],
    };
    let text = r#"{"reply":"workflow","workflows":[{"issue":{"project":"p1","key":"6"},"stages":null,"planned":false,"runs":true,"at_ms":1}]}"#;
    assert_eq!(serde_json::to_string(&reply).expect("json"), text);
    assert_eq!(
        serde_json::to_string(&Reply::Workflow {
            workflows: Vec::new()
        })
        .expect("json"),
        r#"{"reply":"workflow","workflows":[]}"#
    );
    let stopped = IssueWorkflow {
        until: Some("plan".into()),
        ..workflow.clone()
    };
    assert_eq!(
        serde_json::to_string(&Reply::Workflow {
            workflows: vec![stopped]
        })
        .expect("json"),
        r#"{"reply":"workflow","workflows":[{"issue":{"project":"p1","key":"6"},"stages":null,"planned":false,"runs":true,"until":"plan","at_ms":1}]}"#
    );
    assert_eq!(news(&Event::WorkflowSet { workflow }), Some(reply));
    assert_eq!(news(&Event::Held), None);
}

fn submit(
    w: &mut World,
    by: Option<&AgentId>,
    command: &Command,
    logged: &mut Vec<Event>,
) -> Result<(), String> {
    for event in w.events(by, command)? {
        w.apply(&event);
        logged.push(event);
    }
    Ok(())
}

#[test]
fn refused_workflow_edits_leave_the_record_and_version_unchanged() {
    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), true, 10)).unwrap();
    let kept = read(&w, &six);
    let long = "x".repeat(WORKFLOW_BYTES / 2);
    let mut logged = Vec::new();
    for (stage, field, raw) in [
        ("plan", "name", json!([{"name":"plan"},{"name":"plan"}])),
        (
            "draft",
            "key",
            json!([{"name":"draft","key":"rota","after":[]},{"name":"rota","after":[]}]),
        ),
        (
            "draft",
            "key",
            json!([{"name":"draft","key":"rota","after":[]},{"name":"rota","key":"shift","after":[]}]),
        ),
        ("stage 1", "name", json!([{"kind":"session"}])),
        ("draft", "kind", json!([{"name":"draft","kind":"bogus"}])),
        (
            "draft",
            "kind",
            json!([{"name":"draft","kind":"session","reviewers":["vimes"]}]),
        ),
        (
            "review",
            "reviewers",
            json!([{"name":"review","kind":"review"}]),
        ),
        ("land", "merge", json!([{"name":"land","kind":"merge"}])),
        ("ring", "run", json!([{"name":"ring","kind":"run"}])),
        (
            "ring",
            "on",
            json!([{"name":"ring","kind":"run","run":"ring"}]),
        ),
        (
            "review",
            "after_fix",
            json!([{"name":"review","reviewers":["vimes"],"after_fix":0}]),
        ),
        (
            "review",
            "after_fix",
            json!([{"name":"review","reviewers":["vimes"],"after_fix":-1}]),
        ),
        (
            "review",
            "after_fix",
            json!([{"name":"review","reviewers":["vimes"],"after_fix":"review"}]),
        ),
        (
            "review",
            "after_fix",
            json!([{"name":"review","reviewers":["vimes"],"after_fix":true}]),
        ),
        (
            "review",
            "agent",
            json!([{"name":"review","reviewers":["vimes"],"agent":"angua"}]),
        ),
        ("land", "merge", json!([{"name":"land","merge":"bogus"}])),
        (
            "land",
            "agent",
            json!([{"name":"land","merge":true,"agent":"vimes"}]),
        ),
        (
            "land",
            "brief",
            json!([{"name":"land","merge":true,"brief":"Land"}]),
        ),
        (
            "land",
            "checkout",
            json!([{"name":"land","merge":true,"checkout":"worktree"}]),
        ),
        (
            "land",
            "program",
            json!([{"name":"land","merge":true,"program":"hex"}]),
        ),
        (
            "ring",
            "model",
            json!([{"name":"ring","run":"ring","on":"ankh","model":"hex"}]),
        ),
        (
            "ring",
            "effort",
            json!([{"name":"ring","run":"ring","on":"ankh","effort":"high"}]),
        ),
        (
            "ring",
            "skills",
            json!([{"name":"ring","run":"ring","on":"ankh","skills":["patrol"]}]),
        ),
        (
            "draft",
            "checkout",
            json!([{"name":"draft","checkout":"bogus"}]),
        ),
        ("draft", "color", json!([{"name":"draft","color":" "}])),
        ("draft", "mcp", json!([{"name":"draft","mcp":[" "]}])),
        (
            "draft",
            "plugins",
            json!([{"name":"draft","plugins":["bell","bell"]}]),
        ),
        (
            "draft",
            "skills",
            json!([{"name":"draft","skills":["*","patrol"]}]),
        ),
        (
            "draft",
            "kits",
            json!([{"name":"draft","kits":["watch","*"]}]),
        ),
        ("stage 1", "name", json!([{"brief":"plan"}])),
        ("stage 1", "name", json!([{"name":" "}])),
        ("stage 1", "stages", json!([42])),
        ("build", "after", json!([{"name":"build","after":"gone"}])),
        (
            "build",
            "after",
            json!([{"name":"plan"},{"name":"build","after":["plan","gone"]}]),
        ),
        ("plan", "after", json!([{"name":"plan","after":"plan"}])),
        (
            "plan",
            "after",
            json!([{"name":"plan","after":"build"},{"name":"build","after":["plan"]}]),
        ),
        (
            "plan",
            "after",
            json!([{"name":"plan","after":"build"},{"name":"build"}]),
        ),
        (
            "plan-review",
            "reviewers",
            json!([{"name":"plan-review","arbiter":"vimes"}]),
        ),
        (
            "plan-review",
            "reviewers",
            json!([{"name":"plan-review","reviewers":[]}]),
        ),
        (
            "plan-review",
            "agent",
            json!([{"name":"plan-review","reviewers":[{"model":"hex"}]}]),
        ),
        (
            "plan-review",
            "typo",
            json!([{"name":"plan-review","reviewers":[{"agent":"vimes","typo":true}]}]),
        ),
        (
            "plan-review",
            "reviewer_models",
            json!([{"name":"plan-review","reviewers":["vimes"],"reviewer_models":{"angua":"hex"}}]),
        ),
        (
            "plan-review",
            "rounds",
            json!([{"name":"plan-review","reviewers":["vimes"],"rounds":0}]),
        ),
        ("land", "merge", json!([{"name":"land","check":"ring"}])),
        ("land", "merge", json!([{"name":"land","merge":false}])),
        (
            "land",
            "merge",
            json!([{"name":"land","merge":true,"run":"ring","on":"ankh"}]),
        ),
        (
            "ring",
            "check",
            json!([{"name":"ring","run":"ring","on":"ankh","check":"make test"}]),
        ),
        ("ring", "run", json!([{"name":"ring","on":"ankh"}])),
        ("ring", "on", json!([{"name":"ring","run":"ring"}])),
        (
            "ring",
            "timeout_minutes",
            json!([{"name":"ring","run":"ring","on":"ankh","timeout_minutes":0}]),
        ),
        (
            "plan-review",
            "on_revise",
            json!([{"name":"plan-review","reviewers":["angua"],"on_revise":"gone"}]),
        ),
        (
            "plan-review",
            "on_revise",
            json!([{"name":"plan"},{"name":"plan-review","after":[],"reviewers":["angua"],"on_revise":"plan"}]),
        ),
        (
            "plan-review",
            "on_revise",
            json!([{"name":"plan","reviewers":["vimes"]},{"name":"plan-review","reviewers":["angua"],"on_revise":"plan"}]),
        ),
        (
            "plan",
            "name",
            json!([{"key":"plan","prompt":"Sam Vimes plans"}]),
        ),
        (
            "plan",
            "prompt",
            json!([{"name":"plan","prompt":"Sam Vimes plans"}]),
        ),
        ("plan", "extra", json!([{"name":"plan","extra":true}])),
        ("plan", "brief", json!([{"name":"plan","brief":null}])),
        ("plan", "skills", json!([{"name":"plan","skills":1}])),
        ("design", "key", json!([{"name":"design","key":""}])),
        (
            "second",
            "key",
            json!([{"name":"first","key":"x"},{"name":"second","key":"x"}]),
        ),
        (
            "design",
            "renamed_from",
            json!([{"name":"design","renamed_from":"gone"}]),
        ),
        (
            "design",
            "renamed_from",
            json!([{"name":"design","renamed_from":"plan","key":"build"}]),
        ),
        (
            "design",
            "key",
            json!([{"name":"design","key":"plan"},{"name":"plan"}]),
        ),
        (
            "second",
            "renamed_from",
            json!([{"name":"first","renamed_from":"plan"},{"name":"second","renamed_from":"plan"}]),
        ),
        ("stages", "null", json!([])),
        (
            "stages",
            "bytes",
            json!([{"name":"plan","brief":"x".repeat(WORKFLOW_BYTES)}]),
        ),
        (
            "stages",
            "bytes",
            json!([{"name":long,"key":"plan"},{"name":"build","after":"plan"}]),
        ),
        ("author-1", "agent", json!([{"name":"plan"}])),
        ("record", "changed", json!([{"name":"bad","after":"gone"}])),
    ] {
        let by = (field == "agent" && stage == "author-1").then(|| AgentId::new(stage));
        let version = if field == "changed" { 9 } else { 10 };
        let command = expecting(set(&six, raw.as_array().cloned(), false, 11), version);
        let why = submit(&mut w, by.as_ref(), &command, &mut logged).expect_err(stage);
        assert!(
            why.contains(stage) && why.contains(field),
            "{stage} {field}: {why}"
        );
        assert_eq!(logged.len(), 0, "{stage} {field}");
        assert_eq!(read(&w, &six), kept, "{stage} {field}");
    }
}

fn project_world(six: &IssueId, flow: &str) -> World {
    let mut w = world();
    w.apply(&Event::ProjectAdded {
        project: six.project.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: six.project.clone(),
        commit: "c0ffee".into(),
        text: None,
        briefs: [(crate::flow::FILE.into(), flow.into())].into(),
    });
    w
}

#[test]
fn workflow_renames_follow_identity_across_edits_and_preserve_the_submitted_form() {
    let six = issue("ankh", "6");
    for (identity, prior) in [("key", "plan"), ("renamed_from", "plan"), ("key", "rota")] {
        let mut w = if prior == "rota" {
            let w = project_world(&six, "[[stage]]\nname='plan'\nkey='rota'\nchek='ring'");
            let flow = w.project_flow(&six.project);
            assert_eq!(flow.stages[0].key.as_deref(), Some("rota"));
            assert_eq!(flow.unread, [("plan".into(), "chek".into())]);
            w
        } else {
            world()
        };
        runtimes(&mut w, "hex");
        let mut logged = Vec::new();
        let mut raw = vec![
            json!({
                "name":"design", "kind":"session", "agent":"vimes", "brief":"Plan the rota",
                "checkout":"folder",
                "program":"hex", "model":"octavo", "effort":"high", "color":"#286",
                "mcp":["watch"], "skills":["patrol"], "kits":["bell"], "plugins":[]
            }),
            json!({"name":"other","after":[],"checkout":"worktree","check":"make test"}),
            json!({
                "name":"plan-review", "kind":"review", "after":"plan", "on_revise":"plan",
                "rounds":2, "arbiter":"vimes", "after_fix":2, "skills":["*"],
                "reviewers":["carrot",{"agent":"angua","program":"hex","effort":"low"},{"agent":"nobby","model":"hex"}],
                "reviewer_models":{"angua":"octavo","nobby":"octavo"}
            }),
            json!({"name":"build","after":["plan","other"]}),
            json!({"name":"review","reviewers":["angua"],"after":"build","check":"make check","timeout_minutes":7}),
            json!({"name":"land","kind":"merge","merge":"squash","check":"make test","after":"review"}),
            json!({"name":"ring","kind":"run","run":"ring","on":"morpork","timeout_minutes":5}),
        ];
        raw[0][identity] = json!(prior);
        let mut save = |version,
                        submitted: Option<Vec<serde_json::Value>>,
                        expected: Option<&Vec<serde_json::Value>>| {
            let command = expecting(set(&six, submitted, true, version + 1), version);
            logged.clear();
            submit(&mut w, None, &command, &mut logged).unwrap();
            let [Event::WorkflowSet { workflow }] = logged.as_slice() else {
                panic!("{identity} {logged:?}")
            };
            assert_eq!(read(&w, &six), std::slice::from_ref(workflow));
            assert_eq!(workflow.at_ms, version + 1);
            assert_eq!(
                serde_json::to_value(&workflow.stages).unwrap(),
                json!(expected),
                "{identity} {version}"
            );
            assert_eq!(
                workflow
                    .stages
                    .as_ref()
                    .and_then(WorkflowStages::checked)
                    .map(<[_]>::len),
                expected.map(Vec::len)
            );
            assert_eq!(
                serde_json::from_value::<IssueWorkflow>(serde_json::to_value(workflow).unwrap())
                    .unwrap(),
                *workflow
            );
        };
        let mut expected = raw.clone();
        expected[0].as_object_mut().unwrap().remove("renamed_from");
        expected[2]["after"] = json!("design");
        expected[2]["on_revise"] = json!("design");
        expected[3]["after"] = json!(["design", "other"]);
        save(0, Some(raw.clone()), Some(&expected));
        let mut second = expected.clone();
        second[0]["name"] = json!("draft");
        if identity == "renamed_from" {
            second[0][identity] = json!("design");
        }
        let mut draft = expected.clone();
        draft[0]["name"] = json!("draft");
        draft[2]["after"] = json!("draft");
        draft[2]["on_revise"] = json!("draft");
        draft[3]["after"] = json!(["draft", "other"]);
        save(1, Some(second), Some(&draft));
        draft.swap(1, 3);
        save(2, Some(draft.clone()), Some(&draft));
        save(3, None, None);
        save(4, Some(raw), Some(&expected));
    }

    let mut w = project_world(&six, "[[stage]]\nname='draft'\n[[stage]]\nname='polish'");
    runtimes(&mut w, "hex");
    let swap = vec![
        json!({"name":"polish","renamed_from":"draft"}),
        json!({"name":"draft","renamed_from":"polish","after":"draft"}),
        json!({"name":"review","reviewers":["vimes"],"after":["draft","polish"],"on_revise":"draft"}),
    ];
    run(&mut w, &set(&six, Some(swap), true, 1)).unwrap();
    assert_eq!(
        serde_json::to_value(&read(&w, &six)[0].stages).unwrap(),
        json!([
            {"name":"polish"}, {"name":"draft","after":"polish"},
            {"name":"review","reviewers":["vimes"],"after":["polish","draft"],"on_revise":"polish"}
        ])
    );
}

fn runtimes(w: &mut World, default: &str) {
    w.native_agents.insert("hex".into());
    w.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["hex".into(), "octavo".into()],
            default: Some(default.into()),
            takes: Default::default(),
            accounts: vec![],
            resumes: vec![],
        },
    );
}

#[test]
fn workflow_roles_follow_the_selected_program_and_survive_reload() {
    let six = issue("ankh", "6");
    let mut w = project_world(&six, "[[stage]]\nname='plan'");
    runtimes(&mut w, "octavo");
    w.apply(&Event::ProjectFileRead {
        project: six.project.clone(),
        commit: "c0ffee".into(),
        text: None,
        briefs: [
            (
                crate::flow::FILE.into(),
                "[project]\nagents='roles'\n[[stage]]\nname='inspect'\nreviewers=['carrot']".into(),
            ),
            ("roles/carrot.md".into(), "Check the rota".into()),
        ]
        .into(),
    });
    let edit = |stage| set(&six, Some(vec![stage]), true, 1);
    for (name, stage) in [
        ("vimes", json!({"name":"draft","agent":"vimes"})),
        ("vimes", json!({"name":"draft","reviewers":["vimes"]})),
        (
            "vimes",
            json!({"name":"draft","program":"hex","reviewers":[{"agent":"vimes","program":"octavo"}]}),
        ),
        (
            "vimes",
            json!({"name":"draft","reviewers":["carrot"],"arbiter":"vimes"}),
        ),
        ("../rota", json!({"name":"draft","agent":"../rota"})),
        ("a/b", json!({"name":"draft","reviewers":["a/b"]})),
        (
            "-bell",
            json!({"name":"draft","reviewers":["carrot"],"arbiter":"-bell"}),
        ),
    ] {
        let mut logged = vec![];
        let why = submit(&mut w, None, &edit(stage.clone()), &mut logged).unwrap_err();
        assert!(
            why.contains("draft") && why.contains(name) && logged.is_empty(),
            "{stage}: {why}"
        );
    }
    for stage in [
        json!({"name":"draft","agent":"carrot"}),
        json!({"name":"draft","agent":"plan-architect"}),
        json!({"name":"draft","program":"hex","agent":"vimes"}),
        json!({"name":"draft","reviewers":[{"agent":"vimes","program":"hex"}],"arbiter":"arbiter"}),
    ] {
        let command = edit(stage.clone());
        assert!(w.workflow_read(&command).unwrap().is_none(), "{stage}");
        assert_eq!(w.events(None, &command).unwrap().len(), 1, "{stage}");
    }
    let mut grouped = w.clone();
    grouped.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Watch".into(),
        projects: vec![six.project.clone()],
        areas: vec![],
        milestones: vec![],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: [(
            Role::Reviewer,
            crate::model::AgentSpec {
                id: "watch".into(),
                runtime: "hex".into(),
                model: "octavo".into(),
                effort: None,
                escalate_to: None,
            },
        )]
        .into(),
    });
    assert!(
        grouped
            .workflow_read(&edit(json!({"name":"inspect","reviewers":["vimes"]})))
            .unwrap()
            .is_none()
    );
    assert!(
        grouped
            .workflow_read(&edit(
                json!({"name":"inspect","reviewers":[{"agent":"vimes","program":"octavo"}]})
            ))
            .unwrap()
            .is_some()
    );
    let roles = |count| {
        edit(
            json!({"name":"inspect","reviewers":(0..count).map(|n|format!("watch-{n}")).collect::<Vec<_>>()}),
        )
    };
    assert!(w.workflow_read(&roles(33)).unwrap_err().contains("32"));
    let many = w.workflow_read(&roles(5)).unwrap().unwrap();
    let large = many
        .files
        .keys()
        .map(|n| (n.clone(), "x".repeat(crate::workflow::ROLE_BYTES)))
        .collect();
    assert!(many.finish(&w, large).unwrap_err().contains("262144"));
    let command = edit(json!({"name":"draft","agent":"vimes","brief":"Plan the shift"}));
    let read = w.workflow_read(&command).unwrap().unwrap();
    assert_eq!(read.files["vimes"].path, "roles/vimes.md");
    for text in [String::new(), "x".repeat(crate::workflow::ROLE_BYTES + 1)] {
        assert!(read.finish(&w, [("vimes".into(), text)].into()).is_err());
    }
    let raw = "---\nname: Watch\n---\nRead the ledger";
    let event = read
        .finish(&w, [("vimes".into(), raw.into())].into())
        .unwrap();
    let [event] = &event[..] else {
        panic!("one workflow set")
    };
    let event: Event = serde_json::from_value(serde_json::to_value(event).unwrap()).unwrap();
    let replayed = w.replay_onto([&event]).0;
    let mut loaded = World::from_loaded(replayed.objects(), Default::default());
    assert_eq!(loaded.workflows, replayed.workflows);
    assert_eq!(loaded.workflows[&six].agents["vimes"], raw);
    assert!(loaded.workflow_read(&command).unwrap().is_none());
    let notes = loaded.brief_notes_on(&six, std::slice::from_ref(&six.project), Role::Refiner);
    assert!(
        notes[0].1.contains("Read the ledger\n\nPlan the shift")
            && !notes[0].1.contains("name: Watch"),
        "{notes:?}"
    );
    run(&mut loaded, &set(&six, None, false, 2)).unwrap();
    assert!(
        loaded.workflows[&six].agents.is_empty() && loaded.workflows[&six].agents_commit.is_none()
    );
}

#[test]
fn workflow_controls_default_to_automatic_and_only_a_saved_false_waits() {
    let on = issue("ankh", "6");
    let mut request = serde_json::to_value(set(&on, None, true, 1)).unwrap();
    request.as_object_mut().unwrap().remove("runs");
    let command: Command = serde_json::from_value(request).unwrap();
    assert_eq!(command, set(&on, None, true, 1));
    let mut w = world();
    run(&mut w, &command).unwrap();
    let mut raw = serde_json::to_value(&w.workflows[&on]).unwrap();
    raw.as_object_mut().unwrap().remove("runs");
    assert!(serde_json::from_value::<IssueWorkflow>(raw).unwrap().runs);
    assert!(!w.controlled(&on));
    let mut held = set(&on, None, false, 2);
    let Command::SetWorkflow { until, .. } = &mut held else {
        unreachable!()
    };
    *until = Some("retired".into());
    run(&mut w, &held).unwrap();
    assert_eq!(read(&w, &on)[0].until.as_deref(), Some("retired"));
    let flow = w.issue_flow(&on);
    assert_eq!(flow.control.until(), None);
    assert!(!flow.control.allows(flow.first_name()));
    let mut pass = super::Pass::default();
    let mut resolutions = 0;
    for stage in &flow.stages {
        let def = pass
            .resolve_with(&w, &on, || {
                resolutions += 1;
                w.issue_flow(&on)
            })
            .unwrap();
        assert!(!def.control.allows(&stage.name), "{}", stage.name);
    }
    assert!(!pass.author_allowed(&w, &w.issues[&on]));
    assert!(!pass.permits(&w, &crate::Effect::Merge { issue: on.clone() }));
    assert_eq!(resolutions, 1);
    assert!(
        w.versioned_events(None, &expecting(set(&on, None, true, 3), 1))
            .is_err()
    );
    assert!(!w.workflows[&on].runs);
    run(&mut w, &expecting(set(&on, None, true, 3), 2)).unwrap();
    assert!(w.issue_flow(&on).control.allows(flow.first_name()));
}
