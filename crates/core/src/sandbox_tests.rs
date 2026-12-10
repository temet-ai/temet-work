//! The sandbox a launch names: what it may write and reach.

use super::*;
use crate::event::Event;
use crate::ids::{GroupId, IssueId, MachineId, MilestoneId};
use crate::model::AgentSpec;

fn rota12() -> IssueId {
    IssueId::new("rota", "12")
}

fn watch() -> GroupId {
    GroupId::new("watch")
}

fn worktree() -> FolderId {
    FolderId::new("rota@local/1")
}

/// A world with issue rota#12, a group whose every role runs claude, a
/// worktree of `/home/vimes/src/rota`, and rota's clone address on GitHub.
fn world() -> World {
    let mut w = World::default();
    let spec = AgentSpec {
        id: "deep".into(),
        runtime: "claude".into(),
        model: "opus".into(),
        effort: None,
        escalate_to: None,
    };
    for event in [
        Event::ProjectAdded {
            project: ProjectId::new("rota"),
            tracker: "github".into(),
            name: "ankh-morpork/rota".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: watch(),
            name: "The Watch".into(),
            projects: vec![ProjectId::new("rota")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("m1")],
            refining_at_once: 1,
            model: None,
            queue_low: Some(0),
            investigate_every: None,
            does: None,
            agents: [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
                .into_iter()
                .map(|r| (r, spec.clone()))
                .collect(),
        },
        Event::IssueSynced {
            issue: rota12(),
            title: "Keep the night watch's rota".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        },
        Event::FolderAdded {
            folder: worktree(),
            project: ProjectId::new("rota"),
            machine: MachineId::new("local"),
            path: "/home/vimes/worktrees/rota/1".into(),
            kind: FolderKind::Worktree {
                checkout: "/home/vimes/src/rota".into(),
            },
        },
    ] {
        w.apply(&event);
    }
    w.clone_addresses.insert(
        ProjectId::new("rota"),
        "https://github.com/ankh-morpork/rota.git".into(),
    );
    w
}

fn set(w: &mut World, role: Option<Role>, key: &str, value: Value) {
    w.apply(&Event::SettingSet {
        scope: Scope::Global,
        role,
        key: key.into(),
        value,
        by: "file".into(),
    });
}

fn sandbox_of(w: &World, role: Role) -> Option<Sandbox> {
    let folder = (role == Role::Author).then(worktree);
    w.launch(&watch(), role, &rota12(), folder.as_ref())
        .expect("a launch")
        .brief
        .sandbox
}

#[test]
fn an_author_in_a_worktree_may_write_it_and_its_checkouts_git_folder_and_reach_its_code_host() {
    let mut w = world();
    assert_eq!(sandbox_of(&w, Role::Author), None, "off unless set");
    set(&mut w, Some(Role::Author), SANDBOX, Value::Flag(true));
    assert_eq!(
        sandbox_of(&w, Role::Author),
        Some(Sandbox {
            write: vec![
                "/home/vimes/worktrees/rota/1".into(),
                "/home/vimes/src/rota/.git".into(),
            ],
            hosts: vec!["github.com".into(), "*.github.com".into()],
        })
    );
    // Set for authors, it leaves the reviewer out.
    assert_eq!(sandbox_of(&w, Role::Reviewer), None);
}

#[test]
fn the_listed_hosts_replace_the_code_hosts_and_the_listed_folders_are_added() {
    let mut w = world();
    set(&mut w, None, SANDBOX, Value::Flag(true));
    set(
        &mut w,
        None,
        SANDBOX_HOSTS,
        Value::Text("example.com, *.example.com".into()),
    );
    set(&mut w, None, SANDBOX_WRITE, Value::Text("~/.cargo".into()));
    let sandbox = sandbox_of(&w, Role::Author).expect("on");
    assert_eq!(sandbox.hosts, ["example.com", "*.example.com"]);
    assert_eq!(
        sandbox.write,
        [
            "/home/vimes/worktrees/rota/1",
            "/home/vimes/src/rota/.git",
            "~/.cargo"
        ]
    );
    // A reviewer writes its own readers' folder only, and the listed ones.
    let reviewer = sandbox_of(&w, Role::Reviewer).expect("on for every role");
    assert_eq!(reviewer.write.last().map(String::as_str), Some("~/.cargo"));
    assert!(!reviewer.write.iter().any(|f| f.contains("worktrees")));
}

#[test]
fn a_clone_address_gives_its_host_without_user_or_port() {
    for (address, host) in [
        (
            "https://github.com/ankh-morpork/rota.git",
            Some("github.com"),
        ),
        (
            "https://vimes@Git.Example.com:8443/watch/rota",
            Some("git.example.com"),
        ),
        (
            "ssh://git@gitlab.example.com:2222/watch/rota.git",
            Some("gitlab.example.com"),
        ),
        ("git@github.com:ankh-morpork/rota.git", Some("github.com")),
        ("/srv/git/rota.git", None),
        ("file:///srv/git/rota.git", None),
    ] {
        assert_eq!(host_of(address).as_deref(), host, "{address}");
    }
}

#[test]
fn a_list_is_split_at_commas_and_trimmed() {
    assert_eq!(
        list(" a.example.com,, b.example.com ,"),
        ["a.example.com", "b.example.com"]
    );
}
