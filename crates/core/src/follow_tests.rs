use super::*;
use crate::event::Event;
use crate::ids::{FolderId, MachineId};
use crate::model::{self, AgentState, Role};
use crate::world::World;

const NOTE: &str = "Sam Vimes counted the spoons twice";

fn watch_12() -> IssueId {
    IssueId::new("watch", "12")
}

fn events() -> Vec<Event> {
    let added = |project: &str, name: &str| Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: "fake".into(),
        name: name.into(),
        code_host: None,
        repo: None,
    };
    let synced = |issue: IssueId, title: &str| Event::IssueSynced {
        issue,
        title: title.into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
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
                not_heard: None,
            },
        },
    ]
}

fn view(extra: &[Event]) -> View {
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
        });
    View::new(&world, &BTreeMap::new())
}

fn blocked() -> Event {
    Event::AgentChanged {
        agent: AgentId::new("vimes"),
        state: AgentState::Blocked {
            reason: "the lamp is out".into(),
        },
        lost: false,
    }
}

fn text(changes: &[Change]) -> String {
    serde_json::to_string(changes).expect("json")
}

#[test]
fn a_summary_holds_a_line_per_project_and_a_change_names_only_what_changed() {
    let view = view(&[]);
    let all = Snapshot::of(&view, 1);
    let first = all.heard_by(&Following::default());
    let keys: Vec<&Key> = first.items.keys().collect();
    let projects = keys.iter().filter(|k| matches!(k, Key::Project(_))).count();
    assert_eq!(projects, 2, "{keys:?}");
    assert!(
        keys.iter()
            .all(|k| !matches!(k, Key::Issue(_) | Key::Detail(_))),
        "{keys:?}"
    );
    let sent = text(&first.puts());
    assert!(
        !sent.contains(NOTE) && !sent.contains("rota fair"),
        "{sent}"
    );
    assert!(
        sent.contains("watch#12"),
        "the issue at work is named: {sent}"
    );

    let after = Snapshot::of(&view_after_vimes_is_blocked(), 2);
    let changes = first.diff(&after.heard_by(&Following::default()));
    let Some(Item::Agent(vimes)) = after.items.get(&Key::Agent(AgentId::new("vimes"))) else {
        panic!("vimes is held");
    };
    assert_eq!(changes, vec![Change::Put(Item::Agent(vimes.clone()))]);
    assert_eq!(
        all.diff(&after),
        changes,
        "the whole state changed the same"
    );
    assert_eq!(
        Snapshot::of(&view, 3).view(),
        view,
        "a whole snapshot reads back as its view"
    );
}

fn view_after_vimes_is_blocked() -> View {
    view(&[blocked()])
}

#[test]
fn notes_messages_and_reviews_are_heard_only_while_their_issue_is_followed() {
    let all = Snapshot::of(&view(&[]), 1);
    let mut following = Following::default();
    let mut sent = all.heard_by(&following);
    let detail = Key::Detail("watch#12".into());

    following.follow(&Followed::Issue(watch_12()));
    assert!(following.hears(&detail));
    assert!(
        !following.hears(&Key::Issue("watch#12".into())),
        "an issue line comes with its project"
    );
    let want = all.heard_by(&following);
    let changes = sent.diff(&want);
    let heard = text(&changes);
    assert!(
        heard.contains(NOTE) && heard.contains("rota fair") && heard.contains("Mend the clock"),
        "{heard}"
    );
    assert_eq!(sent.apply(&changes), vec![detail.clone()]);
    assert_eq!(sent, want, "applying the changes gives the new snapshot");

    following.follow(&Followed::Project(ProjectId::new("watch")));
    let changes = sent.diff(&all.heard_by(&following));
    let keys: Vec<Key> = changes.iter().map(Change::key).collect();
    assert_eq!(
        keys,
        vec![Key::Issue("watch#12".into()), Key::Issue("watch#13".into())],
        "the followed project's issues and none of guild's"
    );
    sent.apply(&changes);
    let view = sent.view();
    let issue = view
        .issues
        .iter()
        .find(|i| i.id == "watch#12")
        .expect("held");
    assert_eq!(issue.notes.len(), 1);
    assert!(
        !view.issues.iter().any(|i| i.id == "guild#3"),
        "an unfollowed project lists only its issues at work"
    );

    following.unfollow(&Followed::Issue(watch_12()));
    assert!(!following.hears(&detail));
    let changes = sent.diff(&all.heard_by(&following));
    assert_eq!(changes, vec![Change::Gone(detail)]);
    sent.apply(&changes);
    assert_eq!(sent, all.heard_by(&following));
    assert!(
        !text(&sent.puts()).contains(NOTE),
        "nothing about the issue's notes stays after it stops being followed"
    );
}
