use serde_json::json;

use super::{Set, unchanged};
use crate::command::{Command, Request};
use crate::event::Event;
use crate::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{IssueWorkflow, Role, WORKFLOW_BYTES, WORKFLOW_UNTIL_CHARS};
use crate::reply::{Reply, news};
use crate::sender::{Peer, Sender};
use crate::world::World;

fn issue(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

/// Issues 6 and 7 of ankh and 1 of quirm, synced, with author-1 on ankh#6.
fn world() -> World {
    let mut events = Vec::new();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        events.push(Event::IssueSynced {
            issue: issue(project, key),
            title: format!("The lamp on Treacle Mine Road {key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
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
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    World::replay(&events).0
}

fn stages() -> Vec<serde_json::Value> {
    vec![
        json!({"key": "plan", "prompt": "Sam Vimes plans the rota"}),
        json!({"key": "build", "after": ["plan"]}),
    ]
}

fn set(on: &IssueId, stages: Option<Vec<serde_json::Value>>, runs: bool, at_ms: u64) -> Command {
    Command::SetWorkflow {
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
fn a_set_is_kept_and_read_back_and_a_second_replaces_it() {
    let mut w = world();
    let six = issue("ankh", "6");
    let first = set(&six, Some(stages()), true, 1_764_770_000_000);
    let event = run(&mut w, &first).expect("taken").expect("an event");
    let kept = IssueWorkflow {
        issue: six.clone(),
        stages: Some(stages()),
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
        issue: six.clone(),
        stages: Some(vec![json!({"key": "review"})]),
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
            issue: six.clone(),
            stages: Some(vec![json!({"key": "review"})]),
            planned: true,
            runs: false,
            until: None,
            at_ms: 1_764_770_000_500,
        }]
    );
}

#[test]
fn a_set_with_no_stages_keeps_only_whether_it_runs() {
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
}

#[test]
fn an_older_set_changes_nothing_and_says_so() {
    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), true, 20)).expect("taken");
    let before = read(&w, &six);
    let older = set(&six, None, false, 10);
    assert_eq!(
        run(&mut w, &older).expect("answered as kept"),
        None,
        "no event"
    );
    assert_eq!(read(&w, &six), before);
    let answer = w.set_workflow(None, &older).expect("taken");
    assert_eq!(answer, Set::Older { kept_ms: 20 });
    let text = unchanged(&six, 10, &answer);
    assert!(text.contains("nothing changed"), "{text}");
    // The same set again makes no event either.
    let same = set(&six, Some(stages()), true, 20);
    assert_eq!(run(&mut w, &same).expect("taken"), None);
    // An older event applied, as from another daemon, does not replace it.
    w.apply(&Event::WorkflowSet {
        workflow: IssueWorkflow {
            issue: six.clone(),
            stages: None,
            planned: false,
            runs: false,
            until: None,
            at_ms: 5,
        },
    });
    assert_eq!(read(&w, &six), before);
    // An older set that read the kept one is refused: it is not newer than
    // what it read.
    let read_older = expecting(older, 20);
    assert_eq!(
        run(&mut w, &read_older).expect_err("refused"),
        "the set of ankh#6 at 10 is not after the workflow it read, set at 20"
    );
    assert_eq!(read(&w, &six), before);
}

#[test]
fn a_compare_and_set_at_the_time_it_read_or_at_0_is_refused() {
    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), true, 20)).expect("kept");
    let before = read(&w, &six);
    // At the same time as the kept one: without `expect` it would replace it.
    let same = expecting(set(&six, None, false, 20), 20);
    assert_eq!(
        run(&mut w, &same).expect_err("refused"),
        "the set of ankh#6 at 20 is not after the workflow it read, set at 20"
    );
    assert_eq!(read(&w, &six), before);
    // No set is made at 0, which `expect` says for none, with it or without.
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
fn a_set_that_expects_the_kept_workflow_is_kept_and_one_that_read_another_is_refused() {
    let mut w = world();
    let six = issue("ankh", "6");
    // None kept: a set that read none is kept.
    run(&mut w, &expecting(set(&six, Some(stages()), true, 20), 0)).expect("kept");
    let first = read(&w, &six);
    assert_eq!(first[0].at_ms, 20);

    // A set that read the kept one replaces it.
    let second = expecting(set(&six, None, false, 30), 20);
    run(&mut w, &second).expect("kept").expect("an event");
    let kept = read(&w, &six);
    assert_eq!((kept[0].at_ms, kept[0].runs), (30, false));

    // One that read the first, since replaced, is refused and changes nothing,
    // newer though it is.
    let stale = expecting(set(&six, Some(stages()), true, 40), 20);
    let why = run(&mut w, &stale).expect_err("refused");
    assert_eq!(why, "the workflow of ankh#6 was set at 30, not at 20");
    assert_eq!(read(&w, &six), kept);
    assert_eq!(
        serde_json::to_string(&Reply::Refused { why }).expect("json"),
        r#"{"reply":"refused","why":"the workflow of ankh#6 was set at 30, not at 20"}"#
    );

    // One that read none, while one is kept, is refused too.
    let none = expecting(set(&six, Some(stages()), true, 50), 0);
    assert_eq!(
        run(&mut w, &none).expect_err("refused"),
        "the workflow of ankh#6 was set at 30, not at 0"
    );
    // And one that read a workflow where none is kept.
    let seven = issue("ankh", "7");
    assert_eq!(
        run(&mut w, &expecting(set(&seven, None, true, 60), 30)).expect_err("refused"),
        "the workflow of ankh#7 was set at 0, not at 30"
    );
    assert_eq!(read(&w, &six), kept);
    assert!(read(&w, &seven).is_empty());
}

#[test]
fn a_set_is_refused_on_an_issue_not_held_from_an_agent_or_over_64_kb() {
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
            ..
        } => Command::SetWorkflow {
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

#[test]
fn a_set_with_until_is_read_back_with_it_and_a_set_without_clears_it() {
    let mut w = world();
    let six = issue("ankh", "6");
    let event = run(&mut w, &until(set(&six, Some(stages()), true, 10), "plan"))
        .expect("taken")
        .expect("an event");
    let kept = IssueWorkflow {
        issue: six.clone(),
        stages: Some(stages()),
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

    // Auto switched off keeps the stop.
    run(&mut w, &until(set(&six, Some(stages()), false, 20), "plan")).expect("taken");
    let off = read(&w, &six);
    assert_eq!(
        (off[0].runs, off[0].until.as_deref()),
        (false, Some("plan"))
    );

    // A set that differs only in its stop is kept, not taken as the same.
    run(
        &mut w,
        &until(set(&six, Some(stages()), false, 20), "build"),
    )
    .expect("taken")
    .expect("an event");
    assert_eq!(read(&w, &six)[0].until.as_deref(), Some("build"));

    // A set without one replaces the whole record, so the stop goes.
    run(&mut w, &set(&six, Some(stages()), true, 30)).expect("taken");
    assert_eq!(read(&w, &six)[0].until, None);
}

#[test]
fn an_empty_until_or_one_over_64_characters_is_refused() {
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

    // The limit counts characters: 64 of two bytes each are taken.
    let wide = "ü".repeat(WORKFLOW_UNTIL_CHARS);
    assert_eq!(wide.len(), 128);
    run(&mut w, &until(set(&six, None, true, 1), &wide)).expect("taken");
    assert_eq!(read(&w, &six)[0].until.as_deref(), Some(wide.as_str()));
}

#[test]
fn a_set_without_the_person_token_is_refused_and_a_read_is_admitted() {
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

#[test]
fn a_projects_workflows_are_read_in_one_answer_and_none_is_an_empty_list() {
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
fn the_workflows_are_kept_as_objects_and_a_loaded_world_holds_them() {
    let mut w = world();
    let six = issue("ankh", "6");
    run(&mut w, &set(&six, Some(stages()), true, 3)).expect("taken");
    let loaded = World::from_loaded(w.objects(), Default::default());
    assert_eq!(loaded.workflows, w.workflows);
}

#[test]
fn the_wire_forms_are_the_contracts() {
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
    // A follower hears each set kept as the same reply, with the set alone.
    assert_eq!(news(&Event::WorkflowSet { workflow }), Some(reply));
    assert_eq!(news(&Event::Held), None);
}
