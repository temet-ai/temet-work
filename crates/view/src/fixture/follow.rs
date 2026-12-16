use crate::follow::Change;
use crate::follow::Following;
use crate::follow::Item;
use crate::follow::Key;
use crate::follow::Snapshot;
use crate::model;
use crate::view::View;
use std::collections::BTreeMap;
use temet_work_command::command::Commands as _;
use temet_work_model::event::Event;
use temet_work_model::follow::Followed;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::AgentState;
use temet_work_model::model::Role;
use temet_work_world::world::World;

pub const NOTE: &str = "Sam Vimes counted the spoons twice";

pub fn watch_12() -> IssueId {
    IssueId::new("watch", "12")
}

pub fn events() -> Vec<Event> {
    let added = |project: &str, name: &str| Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: "fake".into(),
        name: name.into(),
        code_host: None,
        repo: None,
    };
    let synced = |issue: IssueId, title: &str| Event::IssueSynced {
        labels: None,
        issue,
        title: title.into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    };
    vec![
        added("watch", "ankh-morpork/watch"),
        added("guild", "ankh-morpork/guild"),
        Event::GroupCreated {
            group: GroupId::new("night"),
            name: "Night shift".into(),
            projects: vec![ProjectId::new("watch"), ProjectId::new("guild")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
        synced(watch_12(), "A night shift rota"),
        synced(IssueId::new("watch", "13"), "Feed the swamp dragon"),
        synced(IssueId::new("guild", "3"), "Count the spoons"),
        Event::AgentStarted {
            agent: AgentId::new("vimes"),
            group: GroupId::new("night"),
            role: Role::Author,
            issue: Some(watch_12()),
            machine: MachineId::new("pseudopolis"),
            folder: Some(FolderId::new("w1")),
            fresh: None,
            secret_digest: None,
            runtime: Some("alpha".into()),
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        },
        Event::AgentChanged {
            agent: AgentId::new("vimes"),
            state: AgentState::Working {
                doing: "winding the clock".into(),
            },
            lost: false,
        },
        Event::NoteWritten {
            note: model::Note {
                id: "n1".into(),
                issue: watch_12(),
                kind: model::NoteKind::Result,
                by: Some(AgentId::new("vimes")),
                stage: None,
                round: None,
                step: None,
                session: None,
                heads: Default::default(),
                replaces: None,
                at: 0,
                at_ms: 0,
                text: NOTE.into(),
            },
        },
        Event::MessageSent {
            message: model::Message {
                n: 1,
                issue: watch_12(),
                from: AgentId::new("vimes"),
                from_role: Role::Author,
                to: Role::Reviewer,
                text: "Is the rota fair to Nobby?".into(),
                at: 0,
                heard_by: None,
                change: None,
                not_heard: None,
                peer: None,
            },
        },
    ]
}

pub fn view(extra: &[Event]) -> View {
    let mut all = events();
    all.extend_from_slice(extra);
    let (mut world, _) = World::replay(&all);
    world
        .issues
        .get_mut(&watch_12())
        .expect("synced")
        .reviews
        .push(model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: None,
            approve: false,
            points: vec!["Mend the clock first".into()],
            replies: Vec::new(),
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        });
    View::new(&world, &BTreeMap::new())
}

pub fn text(changes: &[Change]) -> String {
    serde_json::to_string(changes).expect("json")
}

pub fn compare_start(w: &World, id: &IssueId, name: &str, why: &str) {
    let mut following = Following::default();
    following.follow(&Followed::Issue(id.clone()));

    let view = View::new(w, &Default::default());
    let snapshot = Snapshot::for_followers(&view, w, 1).heard_by(&following);
    let Item::Detail(detail) = &snapshot.items[&Key::Detail(id.to_string())] else {
        unreachable!()
    };
    let row = detail.stages.iter().find(|s| s.stage == name).unwrap();
    let direct = crate::view::issue_view(w, &w.issues[id]);
    assert_eq!(row, direct.stages.iter().find(|s| s.stage == name).unwrap());
    let mut json = serde_json::to_value(row).unwrap();
    let command = temet_work_command::fixture::world::named(w, id, name);
    let result = w.events(None, &command);
    assert_eq!(json["can_start"], result.is_ok(), "{name} {why}");
    if why.is_empty() {
        assert!(result.is_ok(), "{result:?}");
        assert!(json.get("start_refusal").is_none());
        assert!(matches!(
            result.as_ref().unwrap().as_slice(),
            [Event::StageStartRequested { .. }]
        ));
    } else {
        let reason = result.unwrap_err();
        assert!(reason.contains(why), "{why}: {reason}");
        assert_eq!(json["start_refusal"], reason);
        assert!(!reason.contains("/srv") && !reason.contains("secret"));
        let mut forced = command;
        forced.set_guard(crate::version::Guard::FORCE).unwrap();
        assert_eq!(w.events(None, &forced), Err(reason));
    }
    json.as_object_mut().unwrap().remove("can_start");
    json.as_object_mut().unwrap().remove("start_refusal");
    let old: crate::view::StageRow = serde_json::from_value(json).unwrap();
    assert!(!old.can_start && old.start_refusal.is_none());
}
