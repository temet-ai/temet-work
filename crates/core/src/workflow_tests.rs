use serde_json::json;

use super::{Set, unchanged};
use crate::command::{Command, Request};
use crate::event::Event;
use crate::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{IssueWorkflow, Role, WORKFLOW_BYTES};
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
        at_ms,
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
        at_ms: 1_764_770_000_500,
    };
    run(&mut w, &second).expect("taken").expect("an event");
    assert_eq!(
        read(&w, &six),
        vec![IssueWorkflow {
            issue: six.clone(),
            stages: Some(vec![json!({"key": "review"})]),
            planned: true,
            runs: false,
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
            at_ms: 5,
        },
    });
    assert_eq!(read(&w, &six), before);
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
            at_ms: 1_764_770_000_000,
        }
    );
    let none = r#"{"command":"set_workflow","issue":{"project":"p1","key":"6"},"stages":null,"planned":false,"runs":true,"at_ms":1}"#;
    let command: Command = serde_json::from_str(none).expect("a command");
    assert_eq!(serde_json::to_string(&command).expect("json"), none);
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
    // A follower hears each set kept as the same reply, with the set alone.
    assert_eq!(news(&Event::WorkflowSet { workflow }), Some(reply));
    assert_eq!(news(&Event::Held), None);
}
